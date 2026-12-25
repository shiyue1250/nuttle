//! 小红书专辑下载：在小红书页面上点某个专辑的「下载」（或在下载页粘贴专辑链接），把这一个专辑的笔记存成文件夹。
//! 专辑列表和笔记由浏览器扩展在用户自己登录的 Chrome 里读（browser::run，by = "album"），图片直接向小红书的图片服务器取原图。
//! 一次只下一个专辑，一篇一篇来，每篇隔 8～15 秒（用户 2026-12-22：「中间不要操作太快，会触发小红书风控」）；
//! 要登录 / 要验证 / 太频繁就停下告诉用户，不重试、不绕过。
//! 落地：<下载目录>/小红书专辑/<博主>/<专辑>/<笔记标题>/{01.jpg…, 正文.txt[, 视频.mp4]}。
//! 每篇先写进 .part 再改名：有 正文.txt 的文件夹 = 这篇下好了，重试、更新时跳过。
//! 下载任务的 bytes / total 对专辑来说是篇数，不是字节。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::task::block_in_place;

use crate::downloads;
use crate::plugins::{self, Plugin};
use crate::store::{now, Shared};

pub const PLUGIN: &str = "xhs-album";
pub const TOP: &str = "小红书专辑";
const SITE: &str = "https://www.xiaohongshu.com";
const TEXT: &str = "正文.txt";
const VIDEO: &str = "视频.mp4";
/// 连着这么多篇读不到，多半是小红书不让读了：停下
const BAD_ROW: usize = 5;
/// 剩余空间不到这么多就停：下载目录默认和数据库在同一个盘，写满了囤囤鼠自己也存不了东西
const DISK_MIN: u64 = 1024 * 1024 * 1024;
const OFFLINE: &str = "没连上 Chrome：打开装了囤囤鼠扩展的 Chrome，再点「重试」";
const LOGIN: &str = "小红书未登录：请在 Chrome 中登录小红书，再点击「重试」";
const CANCELLED: &str = "已取消";

/// 专辑一个一个下（普通下载同时 3 个）：同一个账号并着读最容易被风控
pub fn slot() -> &'static tokio::sync::Semaphore {
    static S: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    S.get_or_init(|| tokio::sync::Semaphore::new(1))
}

/// 专辑网址里的专辑编号：https://www.xiaohongshu.com/board/<24 位>
pub fn board_id(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?;
    if host != "xiaohongshu.com" && !host.ends_with(".xiaohongshu.com") {
        return None;
    }
    let id = u.path().strip_prefix("/board/")?.trim_end_matches('/');
    (id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_ascii_lowercase())
}

fn cdn() -> String {
    #[cfg(test)]
    {
        if let Some(u) = tests::CDN.get() {
            return u.clone();
        }
    }
    "https://sns-img-bd.xhscdn.com".into()
}

/// 笔记里记下的图片地址（带水印，带签名、会过期）→ 图片服务器上的原图地址（没有水印，不过期）。
/// 形如 https://sns-webpic-qc.xhscdn.com/<12 位时间>/<32 位签名>/<图片编号>!nd_dft_…；不是这种地址返回 None
fn original(url: &str) -> Option<String> {
    let (host, path) = url.split_once("://")?.1.split_once('/')?;
    let mut p = path.splitn(3, '/');
    let (time, sign, id) = (p.next()?, p.next()?, p.next()?.split(['!', '?']).next()?);
    let ok = host.starts_with("sns-webpic") && host.ends_with(".xhscdn.com") && time.len() == 12 && time.bytes().all(|b| b.is_ascii_digit()) && sign.len() == 32 && !id.is_empty();
    ok.then(|| format!("{}/{id}", cdn()))
}

/// 原图的 JPG 版，w = 宽度（给原始宽度就是原尺寸）：原图一半左右是 HEIC / WebP，很多软件打不开
pub fn original_jpg(url: &str, w: i64) -> Option<String> {
    let size = if w > 0 { format!("/w/{w}") } else { String::new() };
    original(url).map(|u| format!("{u}?imageView2/2{size}/format/jpg/q/90"))
}

/// 下载列表、页面按钮要用的专辑信息（存在 resources.data 里）
pub fn brief(data: &str) -> Value {
    let v: Value = serde_json::from_str(data).unwrap_or(Value::Null);
    let m = &v["metadata"];
    json!({ "id": m["boardId"], "url": v["source"]["pageUrl"], "owner": m["owner"], "videos": m["videos"], "video": m["video"] == true })
}

/// 粘贴专辑链接时给用户确认的信息；只查本机，不访问小红书
pub async fn preview(app: &Shared, id: &str) -> Result<Value, String> {
    let (data, url) = (app.data.clone(), format!("{SITE}/board/{id}"));
    crate::store::with_reader(app, move |db| {
        let row: Option<(i64, String)> = db.query_row("SELECT id, ifnull(title,'') FROM resources WHERE plugin=?1 AND gkey=?2", [PLUGIN, url.as_str()], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        let existing = row.as_ref().and_then(|(rid, _)| downloads::usable(db, *rid)).map(|j| json!({ "id": j["id"], "state": j["state"] }));
        let title = row.map(|(_, t)| t).filter(|t| !t.is_empty()).unwrap_or_else(|| TOP.into());
        json!({ "title": title, "extension": "", "bytes": 0, "existing": existing, "dir": downloads::dir(&data, db).join(TOP).to_string_lossy() })
    })
    .await
    .map_err(|e| e.to_string())
}

/// 登记一个专辑并排进下载。下过的再来一次 = 只补还没有的
pub async fn add(app: &Shared, id: &str, title: &str) -> Result<Value, String> {
    let url = format!("{SITE}/board/{id}");
    let title: String = title.trim().chars().take(80).collect();
    let title = if title.is_empty() { TOP.to_string() } else { title };
    let data = json!({ "kind": "media.collection", "title": title, "source": { "pageUrl": url, "domain": "www.xiaohongshu.com" }, "metadata": { "boardId": id } });
    let a = app.clone();
    let rid: i64 = tokio::task::spawn_blocking(move || {
        a.db().query_row(
            "INSERT INTO resources (plugin, gkey, kind, title, data, first_seen, last_seen) VALUES (?1,?2,'media.collection',?3,?4,?5,?5)
             ON CONFLICT(plugin, gkey) DO UPDATE SET last_seen=excluded.last_seen RETURNING id",
            rusqlite::params![PLUGIN, url, title, data.to_string(), now()],
            |r| r.get(0),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("无法登记该专辑：{e}"))?;
    downloads::start(app, rid).await
}

/// 这个专辑的视频笔记连视频一起下（默认只存封面和正文）
pub fn want_video(db: &rusqlite::Connection, rid: i64) -> rusqlite::Result<usize> {
    db.execute("UPDATE resources SET data=json_set(data, '$.metadata.video', json('true')) WHERE id=?1 AND plugin=?2", rusqlite::params![rid, PLUGIN])
}

/// 下载一个专辑，返回专辑文件夹。keep = 上次下到的文件夹（第一次是空的）
pub async fn run(app: &Shared, did: i64, rid: i64, keep: &Path) -> Result<PathBuf, String> {
    let mut tab = Value::Null;
    let r = album(app, did, rid, keep, &mut tab).await;
    if tab.is_i64() {
        // 收掉读专辑用的标签页。不等它：Chrome 刚被关掉时要一分多钟才知道没成（扩展自己也会收没用到的标签页）
        let a = app.clone();
        tokio::spawn(async move { crate::browser::run(&a, &json!({ "action": "close", "tab": tab }), "album").await.ok() });
    }
    r
}

/// 只是这一篇没成，还是整个得停下
enum Fail {
    One(String),
    All(String),
}

async fn album(app: &Shared, did: i64, rid: i64, keep: &Path, tab: &mut Value) -> Result<PathBuf, String> {
    let data: String = crate::store::with_db(app, move |db| db.query_row("SELECT data FROM resources WHERE id=?1", [rid], |r| r.get(0))).await.map_err(|e| e.to_string())?;
    let mut data: Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
    // 视频由小红书插件挑最高清的一路：没有它先说，不等下到一半
    let film = match data["metadata"]["video"] == true {
        true => Some(plugins::loaded().iter().find(|p| p.id == "nuttle.xiaohongshu").cloned().ok_or("下载视频需先在「设置 → 采集」中开启小红书，再点击「重试」")?),
        false => None,
    };
    if !pace(app, did).await {
        return Err(CANCELLED.into());
    }
    let l = match ask(app, json!({ "action": "album", "url": data["source"]["pageUrl"] })).await {
        Err(e) if e == OFFLINE => return Err(stop(app, e).await),
        r => r?,
    };
    *tab = l["tab"].clone();
    if let Some(why) = blocked(&l) {
        return Err(stop(app, why.into()).await);
    }
    let notes = l["notes"].as_array().cloned().unwrap_or_default();
    if notes.is_empty() {
        return Err(match l["code"].as_i64().unwrap_or(0) {
            -9208 => "这个专辑没有公开，读不到".into(),
            0 if l["total"] == 0 => "这个专辑里没有笔记".into(),
            code => format!("未读取到该专辑的笔记（{code}），请在 Chrome 中打开该专辑确认后点击「重试」"),
        });
    }

    let total = notes.len() as i64;
    let name = [&l["name"], &data["title"]].into_iter().filter_map(Value::as_str).find(|s| !s.trim().is_empty()).unwrap_or(TOP).to_string();
    let owner = l["owner"].as_str().unwrap_or("").to_string();
    let cover = notes.iter().find_map(|n| original_jpg(n["cover"].as_str()?, 360)).unwrap_or_default();
    data["title"] = json!(name);
    data["metadata"]["owner"] = json!(owner);
    data["metadata"]["videos"] = json!(notes.iter().filter(|n| n["type"] == "video").count());
    let (a, keep) = (app.clone(), keep.to_path_buf());
    let (dir, have) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        // 接着上次的文件夹下；那个盘快满了就按现在的下载目录重新建（用户换了目录再点重试）
        let dir = if keep.is_dir() && free(&keep) >= DISK_MIN {
            keep
        } else {
            let db = a.db();
            nth(&downloads::dir(&a.data, &db).join(TOP).join(short(&owner, "未知博主")), &short(&name, TOP), |p| !downloads::path_taken(&db, p, rid))
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建下载目录（{}）：{e}", dir.display()))?;
        let db = a.db();
        db.execute("UPDATE resources SET title=?1, cover=?2, data=?3 WHERE id=?4", rusqlite::params![name, cover, data.to_string(), rid]).map_err(|e| e.to_string())?;
        db.execute("UPDATE downloads SET title=?1, cover=?2, total=?3, path=?4 WHERE id=?5", rusqlite::params![name, cover, total, dir.to_string_lossy(), did]).map_err(|e| e.to_string())?;
        drop(db);
        let have = saved(&dir);
        Ok((dir, have))
    })
    .await
    .map_err(|e| e.to_string())??;

    let (mut ok, mut bad, mut row) = (0, Vec::<String>::new(), 0);
    for n in &notes {
        let id = n["id"].as_str().unwrap_or("");
        let old = have.get(id);
        let film = film.as_ref().filter(|_| n["type"] == "video");
        if old.is_some_and(|d| film.is_none() || block_in_place(|| d.join(VIDEO).exists())) {
            ok += 1;
            progress(app, did, ok).await;
            continue;
        }
        if !pace(app, did).await {
            return Err(CANCELLED.into());
        }
        if block_in_place(|| free(&dir)) < DISK_MIN {
            return Err("磁盘空间不足：剩余不到 1 GB，已停止".into());
        }
        match note(app, n, tab, &dir, old, film).await {
            Ok(true) => {
                ok += 1;
                row = 0;
                progress(app, did, ok).await;
            }
            // 博主删了、设成仅自己可见的：跳过，任务里「N 篇已看不到」数得出来
            Ok(false) => {}
            Err(Fail::One(e)) => {
                crate::elog!("[nuttle] 小红书专辑里的笔记 {id} 没下成：{e}");
                bad.push(e);
                row += 1;
            }
            Err(Fail::All(e)) => return Err(stop(app, e).await),
        }
        if row >= BAD_ROW {
            return Err(stop(app, format!("连续 {BAD_ROW} 篇无法读取，已停止；请在 Chrome 中打开小红书确认后点击「重试」")).await);
        }
    }
    if l["more"] == true {
        return Err(format!("专辑未完整读取，本次读取 {total} 篇；点击「重试」继续下载"));
    }
    if !bad.is_empty() {
        return Err(format!("{} 篇下载失败（{}）；点击「重试」仅补这些", bad.len(), bad[0]));
    }
    if ok == 0 {
        return Err("该专辑中的笔记均已无法查看".into());
    }
    Ok(dir)
}

/// 下一篇笔记。Ok(false) = 这篇现在看不到；old = 以前下好的文件夹（只差视频）；film = 这篇要连视频一起下
async fn note(app: &Shared, n: &Value, tab: &mut Value, dir: &Path, old: Option<&PathBuf>, film: Option<&Arc<Plugin>>) -> Result<bool, Fail> {
    let (id, token) = (n["id"].as_str().unwrap_or(""), n["token"].as_str().unwrap_or(""));
    let v = ask(app, json!({ "action": "note", "tab": tab, "ref": id, "text": token })).await.map_err(|e| if e == OFFLINE { Fail::All(e) } else { Fail::One(e) })?;
    if v["tab"].is_i64() {
        *tab = v["tab"].clone();
    }
    if let Some(why) = blocked(&v) {
        return Err(Fail::All(why.into()));
    }
    let html = format!("<script>{}</script>", v["state"].as_str().unwrap_or(""));
    let Some(body) = block_in_place(|| note_in(&html, id)) else {
        // 跳去了「当前笔记暂时无法浏览」= 看不到了；别的 = 这次没读到
        let gone = v["page"].as_str().is_some_and(|p| p.contains("error_code=") || p.contains("/404"));
        return if gone { Ok(false) } else { Err(Fail::One("未读取到笔记内容".into())) };
    };
    if let (Some(old), Some(p)) = (old, film) {
        return video(app, p, id, html, &old.join(VIDEO)).await.map(|_| true);
    }
    let desc = body["desc"].as_str().unwrap_or("").replace("[话题]#", "");
    let title = [body["title"].as_str(), n["title"].as_str(), desc.lines().next()].into_iter().flatten().map(str::trim).find(|t| !t.is_empty()).unwrap_or("").to_string();
    let words = text(&body, &title, &desc, &format!("{SITE}/explore/{id}?xsec_token={token}&xsec_source=pc_board"));
    let stem = short(&title, &format!("笔记 {id}"));
    let work = dir.join(format!("{stem}.part"));
    let r = async {
        block_in_place(|| {
            if work.exists() {
                std::fs::remove_dir_all(&work)?;
            }
            std::fs::create_dir_all(&work)
        })
        .map_err(io)?;
        for (i, im) in body["imageList"].as_array().into_iter().flatten().enumerate() {
            picture(app, im["urlDefault"].as_str().unwrap_or(""), im["width"].as_i64().unwrap_or(0), &work, i + 1).await.map_err(Fail::One)?;
        }
        if let Some(p) = film {
            video(app, p, id, html, &work.join(VIDEO)).await?;
        }
        block_in_place(|| {
            std::fs::write(work.join(TEXT), words)?;
            // 同名的文件夹是别的笔记（这一篇下好过的话前面就跳过了）
            rename(&work, &nth(dir, &stem, |p| !p.exists()))
        })
        .map_err(io)
    }
    .await;
    if r.is_err() {
        block_in_place(|| std::fs::remove_dir_all(&work)).ok();
    }
    r.map(|_| true)
}

/// 资源管理器、杀毒软件正看着这个文件夹时改名会被拒，等一下就好
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    std::fs::rename(from, to)
}

fn io(e: std::io::Error) -> Fail {
    Fail::One(e.to_string())
}

/// 第一个能用的名字：「名字」「名字 (2)」「名字 (3)」…
fn nth(dir: &Path, stem: &str, ok: impl Fn(&Path) -> bool) -> PathBuf {
    let mut p = dir.join(stem);
    let mut i = 2;
    while !ok(&p) {
        p = dir.join(format!("{stem} ({i})"));
        i += 1;
    }
    p
}

/// 笔记页里的 window.__INITIAL_STATE__ → 这篇笔记；没有返回 None
fn note_in(html: &str, id: &str) -> Option<Value> {
    let (_, json) = crate::proxy::embedded_json(html).into_iter().find(|(k, _)| k == "__INITIAL_STATE__")?;
    let v: Value = serde_json::from_str(&json).ok()?;
    let n = v["note"]["noteDetailMap"][id]["note"].clone();
    n["imageList"].is_array().then_some(n)
}

/// 一张图存成 <序号>.jpg / .png：原图是 JPG / PNG 就原样存，HEIC / WebP 换成同尺寸的 JPG
async fn picture(app: &Shared, url: &str, w: i64, dir: &Path, n: usize) -> Result<(), String> {
    let raw = original(url).ok_or_else(|| format!("第 {n} 张图的地址无法识别"))?;
    let tmp = dir.join(format!("{n:02}.part"));
    let from = format!("{SITE}/"); // 图片服务器认来源：写成别的网站一律 403
    let mut err = String::new();
    for i in 0..3 {
        if i > 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let r = async {
            downloads::fetch(app, 0, &json!({ "url": raw, "headers": { "Referer": from, "Range": "bytes=0-15" } }), &tmp).await?;
            let head = block_in_place(|| std::fs::read(&tmp)).map_err(|e| e.to_string())?;
            let ext = if head.starts_with(&[0xff, 0xd8, 0xff]) { "jpg" } else if head.starts_with(b"\x89PNG") { "png" } else { "" };
            let full = if ext.is_empty() { original_jpg(url, w).unwrap_or_default() } else { raw.clone() };
            downloads::fetch(app, 0, &json!({ "url": full, "headers": { "Referer": from } }), &tmp).await?;
            block_in_place(|| rename(&tmp, &dir.join(format!("{n:02}.{}", if ext.is_empty() { "jpg" } else { ext })))).map_err(|e| e.to_string())
        };
        match r.await {
            Ok(()) => return Ok(()),
            Err(e) => err = if e.starts_with(downloads::EXPIRED) { "图片服务器未提供原图".into() } else { e },
        }
    }
    Err(format!("第 {n} 张图下载失败：{err}"))
}

/// 视频笔记的视频（画面、声音分开的会合成一个）
async fn video(app: &Shared, p: &Arc<Plugin>, id: &str, html: String, target: &Path) -> Result<(), Fail> {
    let (q, id) = (p.clone(), id.to_string());
    let (plan, input) = tokio::task::spawn_blocking(move || video_plan(&q, &id, &html)).await.map_err(|e| Fail::One(e.to_string()))?.map_err(Fail::One)?;
    downloads::run(app, 0, p, &plan, &input, target).await.map_err(Fail::One)
}

fn video_plan(p: &Plugin, id: &str, html: &str) -> Result<(Value, Value), String> {
    let path = format!("/explore/{id}");
    let url = format!("{SITE}{path}");
    let r = plugins::Req { method: "GET", url: &url, host: "www.xiaohongshu.com", path: &path };
    let obs = plugins::observation(p, "response", &r, &json!({}), None, Some((200, &json!({}), "text/html", Some((html, false)))));
    let (_, list) = plugins::observe(p, &obs)?;
    let v = list.iter().find(|v| v["kind"] == "media.video").ok_or("未读取到视频地址")?;
    let plan = downloads::plan_for(p, v)?;
    let input = downloads::check_plan(p, &plan)?;
    Ok((plan, input))
}

fn text(n: &Value, title: &str, desc: &str, link: &str) -> String {
    let s = |v: &Value| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())).unwrap_or_else(|| "0".into());
    let i = &n["interactInfo"];
    let time = n["time"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    format!(
        "{title}\n\n{}\n\n作者：{}\n时间：{time}\n赞 {} · 收藏 {} · 评论 {} · 分享 {}\n链接：{link}\n",
        desc.trim(),
        n["user"]["nickname"].as_str().unwrap_or(""),
        s(&i["likedCount"]),
        s(&i["collectedCount"]),
        s(&i["commentCount"]),
        s(&i["shareCount"])
    )
}

/// 文件夹名：标题去掉非法字符，最长 40 字（博主 / 专辑 / 标题三层加起来不能太长）；空的用 or
fn short(s: &str, or: &str) -> String {
    let t: String = if s.trim().is_empty() { String::new() } else { downloads::file_name(s, 0).chars().take(40).collect() };
    let t = t.trim_end_matches(['.', ' ']);
    if t.is_empty() || t == "resource-0" { or.to_string() } else { t.to_string() }
}

/// 已经下好的笔记：编号 → 文件夹。编号在 正文.txt 最后的链接里（正文里也可能贴着别的笔记链接，所以从后往前找）
fn saved(dir: &Path) -> HashMap<String, PathBuf> {
    let one = |p: PathBuf| {
        let t = std::fs::read_to_string(p.join(TEXT)).ok()?;
        let at = t.rfind("/explore/")? + 9;
        Some((t.get(at..at + 24)?.to_string(), p))
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_none_or(|e| e != "part")).filter_map(one).collect()
}

/// 让扩展做一步。那边的报错是写给 AI 看的（「先 tabs / read 看现状」），这里换成给人看的，原话进日志
async fn ask(app: &Shared, cmd: Value) -> Result<Value, String> {
    crate::browser::run(app, &cmd, "album").await.map_err(|e| {
        crate::elog!("[nuttle] 小红书专辑 {}：{e}", cmd["action"]);
        // 扩展不在线 / 一直没来取指令
        if e.starts_with("浏览器扩展") { OFFLINE.into() } else { "Chrome 里的小红书页面没有回应".into() }
    })
}

/// 小红书不让往下读了：给用户的一句话。只认明确的信号；某一篇看不了（error_code=300031）不算。
/// 太频繁、帐号 / 网络 / 浏览器异常时它跳到 /website-login/error?error_code=…（2026-12-22 用它的真脚本实测）
fn blocked(v: &Value) -> Option<&'static str> {
    let (status, code, page) = (v["status"].as_i64().unwrap_or(200), v["code"].as_i64().unwrap_or(0), v["page"].as_str().unwrap_or(""));
    if status == 429 || code == 300013 || page.contains("error_code=300013") {
        Some("小红书提示访问太频繁，先停下了：过几个小时再点「重试」")
    } else if matches!(code, 300011 | 300012 | 300015) || page.contains("/website-login/error") {
        Some("小红书暂时不让读了，先停下了：在 Chrome 里打开小红书看一眼，过几个小时再点「重试」")
    } else if matches!(status, 403 | 461 | 471) || page.contains("captcha") {
        Some("小红书要验证：在 Chrome 里打开小红书完成验证，再点「重试」")
    } else if status == 401 || matches!(code, 401 | -100 | -101) || page.contains("/login") {
        Some(LOGIN)
    } else {
        None
    }
}

/// 停下：排着的其它专辑也一起停（接着读只会更糟），弹一条系统通知
async fn stop(app: &Shared, why: String) -> String {
    let (a, e) = (app.clone(), why.clone());
    tokio::task::spawn_blocking(move || {
        if let Err(x) = a.db().execute("UPDATE downloads SET state='failed', error=?1, updated=?2 WHERE plugin=?3 AND state='queued'", rusqlite::params![e, now(), PLUGIN]) {
            crate::elog!("[nuttle] 排着的专辑没停下：{x}");
        }
        let en = crate::store::setting(&a.db(), "ui_lang", "zh") == "en";
        let (title, body) = if en { ("Xiaohongshu album stopped", "Open Downloads in Nuttle for the reason.".into()) } else { ("小红书专辑停下了", e) };
        if let Err(x) = crate::win::notify(title, body) {
            crate::elog!("[nuttle] 专辑停下的通知没弹出来：{x}");
        }
    })
    .await
    .ok();
    why
}

/// 等到可以向小红书要下一篇：离上一次 8～15 秒，每 30 次歇 1～2 分半；所有专辑共用。队列暂停时一直等。
/// 每 2 秒看一眼任务还在不在，false = 用户取消了
async fn pace(app: &Shared, did: i64) -> bool {
    static LAST: AtomicI64 = AtomicI64::new(0);
    static COUNT: AtomicI64 = AtomicI64::new(0);
    let r = u16::from_le_bytes(crate::carry::random::<2>()) as i64;
    let gap = if cfg!(test) { 0 } else if COUNT.fetch_add(1, Relaxed) % 30 == 29 { 60 + r % 91 } else { 8 + r % 8 };
    let until = LAST.load(Relaxed) + gap;
    loop {
        let left = crate::store::with_db(app, move |db| db.query_row("SELECT COUNT(*) FROM downloads WHERE id=?1 AND state='downloading'", [did], |r| r.get::<_, i64>(0))).await;
        if left.is_ok_and(|n| n == 0) {
            return false;
        }
        if now() >= until && !downloads::paused() {
            LAST.store(now(), Relaxed);
            return true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// 下好了几篇：界面读内存里的，库里也记（退出再打开还看得到）
async fn progress(app: &Shared, did: i64, n: i64) {
    downloads::live().lock().unwrap_or_else(|x| x.into_inner()).insert(did, n as u64);
    let a = app.clone();
    tokio::task::spawn_blocking(move || downloads::update(&a, did, "bytes=?1", &[&n])).await.ok();
}

/// 这个文件夹所在的盘还剩多少字节；查不到当作够
pub(crate) fn free(dir: &Path) -> u64 {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut n = 0u64;
        if unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) } != 0 {
            return n;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) {
            let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
                return s.f_bavail as u64 * s.f_frsize as u64;
            }
        }
    }
    u64::MAX
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    pub static CDN: OnceLock<String> = OnceLock::new();
    const SIGNED: &str = "https://sns-webpic-qc.xhscdn.com/202612221234/0123456789abcdef0123456789abcdef";

    #[test]
    fn reads_album_links_and_original_addresses() {
        let id = "0123456789abcdef01234567";
        assert_eq!(board_id(&format!("https://www.xiaohongshu.com/board/{id}?source=web_user_page")).as_deref(), Some(id));
        assert!(board_id("https://www.xiaohongshu.com/explore/0123456789abcdef01234567").is_none());
        assert!(board_id(&format!("https://xiaohongshu.com.evil.cn/board/{id}")).is_none(), "只认小红书的域名");
        // 签名、水印样式去掉，图片编号里带目录的也对；视频地址、别的网站不动
        assert!(original(&format!("{SIGNED}/notes_pre_post/1040g3k!nd_dft_wlteh_webp_3")).unwrap().ends_with("/notes_pre_post/1040g3k"));
        assert!(original_jpg(&format!("{SIGNED}/1000g00!nd"), 1440).unwrap().ends_with("/1000g00?imageView2/2/w/1440/format/jpg/q/90"));
        assert!(original("https://sns-video-qc.xhscdn.com/stream/1/110/258/a.mp4").is_none());
        assert!(original("https://example.com/202612221234/0123456789abcdef0123456789abcdef/x").is_none());
        // 停下只看明确的信号：单篇看不了不算
        assert!(blocked(&json!({ "status": 200, "page": "https://www.xiaohongshu.com/404?source=/explore/x&error_code=300031" })).is_none());
        assert!(blocked(&json!({ "status": 461 })).unwrap().contains("验证"));
        assert!(blocked(&json!({ "status": 200, "code": 300013, "page": "https://www.xiaohongshu.com/board/x" })).unwrap().contains("太频繁"));
        assert!(blocked(&json!({ "page": "https://www.xiaohongshu.com/website-login/error?error_code=300011&redirectPath=https://www.xiaohongshu.com/board/x" })).unwrap().contains("暂时不让读"));
        assert!(blocked(&json!({ "page": "https://www.xiaohongshu.com/board/x", "code": -9208 })).is_none(), "不公开的专辑只停这一个");
        assert!(blocked(&json!({ "page": "https://www.xiaohongshu.com/website-login/captcha?x=1" })).unwrap().contains("验证"));
        assert_eq!(blocked(&json!({ "page": "https://www.xiaohongshu.com/login?redirectPath=x" })), Some(LOGIN));
        assert_eq!((short("  ", "笔记 1"), short("a/b: c.", "x")), ("笔记 1".into(), "a b c".into()));
    }

    /// 视频由小红书插件挑地址；平时单张下载的小红书图片也换成原图（记下的地址带水印、会过期）
    #[test]
    fn plugin_video_plan_and_single_picture_use_the_right_address() {
        let p = plugins::load_one(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins/nuttle.xiaohongshu"), true).unwrap();
        let state = json!({ "note": { "noteDetailMap": { "n1": { "note": { "noteId": "n1", "title": "早餐", "type": "video", "imageList": [],
            "video": { "media": { "stream": { "h264": [{ "masterUrl": "http://sns-video-qc.xhscdn.com/a.mp4", "width": 720, "height": 1280, "audioChannels": 2 }] } } } } } } } });
        let (_, input) = video_plan(&p, "n1", &format!("<script>window.__INITIAL_STATE__={state}</script>")).unwrap();
        assert_eq!(input["url"], "https://sns-video-qc.xhscdn.com/a.mp4");
        let pic = json!({ "kind": "media.image", "tracks": [{ "id": "image", "url": format!("{SIGNED}/1040g3k!nd_dft_wlteh_webp_3"), "extension": ".jpg", "width": 1080 }] });
        let plan = downloads::plan_for(&p, &pic).unwrap();
        assert!(plan["inputs"][0]["url"].as_str().unwrap().ends_with("/1040g3k?imageView2/2/w/1080/format/jpg/q/90"), "{plan}");
    }

    fn state_of(id: &str, title: &str, pics: &[&str]) -> String {
        let list: Vec<Value> = pics.iter().map(|p| json!({ "urlDefault": format!("{SIGNED}/{p}!nd_dft_wlteh_webp_3"), "width": 1080, "height": 1440 })).collect();
        let s = json!({ "note": { "noteDetailMap": { id: { "note": { "noteId": id, "title": title, "desc": "第一行 #露营[话题]#", "time": 1_700_000_000_000i64,
            "user": { "nickname": "阿青" }, "interactInfo": { "likedCount": "1.2万", "collectedCount": "3" }, "imageList": list } } } } });
        format!("window.__INITIAL_STATE__={}", s.to_string().replacen('{', "{\"user\":undefined,", 1))
    }

    /// 假扩展 + 假图片服务器走一遍：一个专辑四篇（两篇同名图文、一篇看不到、一篇视频）→ 文件夹、原图 / 转 JPG、正文；
    /// 再来一次一篇都不重下；中途移出就停；小红书要验证时连排着的一起停
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn downloads_one_album_note_by_note() {
        let ids: Vec<String> = (1..=5).map(|i| format!("{i:024x}")).collect();
        // 图片服务器：jpg-* 原图就是 JPG；heic-* 要带 format/jpg 才给 JPG；来源不是小红书网站、或带了两个的，和真的一样回 403
        let pics = axum::Router::new().fallback(|h: axum::http::HeaderMap, u: axum::http::Uri| async move {
            if h.get_all("referer").iter().collect::<Vec<_>>() != ["https://www.xiaohongshu.com/"] {
                return (axum::http::StatusCode::FORBIDDEN, vec![]);
            }
            let jpg = u.path().contains("jpg-") || u.query().is_some_and(|q| q.contains("format/jpg"));
            (axum::http::StatusCode::OK, if jpg { [b"\xff\xd8\xff\xe0".to_vec(), u.path().as_bytes().to_vec()].concat() } else { b"\0\0\0\x18ftypheic____".to_vec() })
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        CDN.set(format!("http://{}", l.local_addr().unwrap())).ok();
        let server = tokio::spawn(async move { axum::serve(l, pics).await.unwrap() });

        let dir = std::env::temp_dir().join(format!("nuttle-album-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app: Shared = Arc::new(crate::store::open(dir.clone()).unwrap());
        app.last_config.store(now(), Relaxed);
        // 扩展：专辑 b1 四篇，专辑 b2 一读就要验证；asked = 问过哪些笔记，hold = 先别回笔记
        let (asked, hold) = (Arc::new(Mutex::new(Vec::<String>::new())), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let (n, asked2, hold2) = (ids.clone(), asked.clone(), hold.clone());
        let ext = tokio::spawn(async move {
            loop {
                for c in crate::browser::take() {
                    let id = c["ref"].as_str().unwrap_or("").to_string();
                    let mut v = match c["action"].as_str().unwrap() {
                        "album" if c["url"].as_str().unwrap().ends_with('2') => json!({ "tab": 8, "page": "https://www.xiaohongshu.com/website-login/captcha", "notes": [] }),
                        "album" => json!({ "tab": 7, "page": c["url"], "name": "露营/清单", "owner": "阿青", "total": 4, "more": false, "notes": [
                            { "id": n[0], "token": "t=", "title": "帐篷", "type": "normal", "cover": format!("{SIGNED}/jpg-a!x") }, { "id": n[1], "token": "t", "title": "帐篷", "type": "normal" },
                            { "id": n[2], "token": "t", "title": "没了", "type": "normal" }, { "id": n[3], "token": "t", "title": "", "type": "video" }] }),
                        "note" => {
                            asked2.lock().unwrap().push(id.clone());
                            while hold2.load(Relaxed) { tokio::time::sleep(Duration::from_millis(20)).await; }
                            let state = if id == n[0] { state_of(&id, "帐篷", &["jpg-a", "heic-b"]) } else if id == n[1] { state_of(&id, "帐篷", &["jpg-c"]) } else if id == n[3] { state_of(&id, "", &["heic-d"]) } else { String::new() };
                            let page = if state.is_empty() { "https://www.xiaohongshu.com/404?error_code=300031" } else { "https://www.xiaohongshu.com/explore/x" };
                            json!({ "tab": 7, "status": 200, "page": page, "state": state })
                        }
                        _ => json!({}),
                    };
                    v["id"] = c["id"].clone();
                    v["ok"] = json!(true);
                    crate::browser::done(v);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let wait = |rid: i64| {
            let app = app.clone();
            async move {
                for _ in 0..1000 {
                    let j = downloads::job(&app.db(), rid);
                    if let Some(j) = j.filter(|j| j["state"] == "done" || j["state"] == "failed") { return j; }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                panic!("专辑一直没下完：{:?}", downloads::job(&app.db(), rid))
            }
        };

        let j = add(&app, &format!("{:0>24}", 1), "露营").await.unwrap();
        let rid = j["resource_id"].as_i64().unwrap();
        let j = wait(rid).await;
        assert_eq!((j["state"].as_str(), j["bytes"].as_i64(), j["total"].as_i64()), (Some("done"), Some(3), Some(4)), "{j}");
        assert_eq!(j["album"], json!({ "id": format!("{:0>24}", 1), "url": format!("{SITE}/board/{:0>24}", 1), "owner": "阿青", "videos": 1, "video": false }));
        let album = dir.join("media").join(TOP).join("阿青").join("露营 清单");
        assert_eq!(j["path"], album.to_string_lossy().as_ref());
        let names = |p: &Path| { let mut v: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect(); v.sort(); v };
        assert_eq!(names(&album), ["帐篷", "帐篷 (2)", "第一行 #露营"], "同名的分开放，看不到的跳过，不留 .part");
        assert_eq!(names(&album.join("帐篷")), ["01.jpg", "02.jpg", TEXT]);
        assert!(std::fs::read(album.join("帐篷/01.jpg")).unwrap().ends_with(b"/jpg-a"), "JPG 原图原样存");
        assert!(std::fs::read(album.join("帐篷/02.jpg")).unwrap().starts_with(&[0xff, 0xd8]), "HEIC 换成 JPG");
        let t = std::fs::read_to_string(album.join("帐篷").join(TEXT)).unwrap();
        assert!(t.starts_with("帐篷\n\n第一行 #露营\n\n作者：阿青\n时间：2023-11-1") && t.contains("赞 1.2万 · 收藏 3 · 评论 0") && t.contains(&format!("/explore/{}?xsec_token=t=&", ids[0])), "{t}");

        // 再来一次 = 更新：下好的不再问，只问看不到的那篇
        asked.lock().unwrap().clear();
        downloads::start(&app, rid).await.unwrap();
        let j = wait(rid).await;
        assert_eq!((j["state"].as_str(), j["bytes"].as_i64()), (Some("done"), Some(3)), "{j}");
        assert_eq!(*asked.lock().unwrap(), [ids[2].clone()]);
        assert_eq!(names(&album).len(), 3);

        // 下到一半移出列表 = 取消：不再问下一篇，文件留着
        std::fs::remove_dir_all(&album).unwrap();
        asked.lock().unwrap().clear();
        hold.store(true, Relaxed);
        let did = downloads::start(&app, rid).await.unwrap()["id"].as_i64().unwrap();
        while asked.lock().unwrap().is_empty() { tokio::time::sleep(Duration::from_millis(20)).await; } // 等第一篇真的读起来再取消，早一步就一篇都不读
        assert!(downloads::delete(&app, did, false).unwrap());
        hold.store(false, Relaxed);
        drop(slot().acquire().await.unwrap());
        assert_eq!(asked.lock().unwrap().len(), 1, "取消后不再读下一篇");
        assert!(downloads::job(&app.db(), rid).is_none() && album.join("帐篷").is_dir());

        // 要验证：这个专辑停，排着的也停，都说得清原因
        let first = slot().acquire().await.unwrap();
        let a = add(&app, &format!("{:0>24}", 2), "").await.unwrap()["resource_id"].as_i64().unwrap();
        let b = add(&app, &format!("{:0>24}", 12), "").await.unwrap()["resource_id"].as_i64().unwrap();
        drop(first);
        for rid in [a, b] {
            let j = wait(rid).await;
            assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains("验证"), "{j}");
        }
        ext.abort();
        server.abort();
    }
}
