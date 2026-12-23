//! 分享链接：成品生成只读链接，对方用浏览器打开，不用装囤囤鼠。
//! 本机用随机钥匙 AES-256-GCM 加密后上传，钥匙随内容存官网（用真短链：链接只带编号，官网能看到内容）。
//! 本机记录存设置 `share_links`：`{<编号>: {piece | obj, title, url, key, ttl, comments, h, created, expires}}`。
//! 一起用：对象（主题 / 在做 / 群的今天）也能分享成链接，随对象更新（后台 10 分钟看一次，内容变了就重传、链接不变）；
//! 可选允许评论：看的人在分享页用同一把钥匙加密后留言，官网只存密文，分享人在囤囤鼠里看。
//! 分享给别人的内容里不放微信聊天的原话：主题只带公开平台的原话，在做只带事项与状态，群的今天只带话题名与条数。

use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::store::{self, Shared};

const KEY: &str = "share_links";
const MAX: usize = 1024 * 1024; // 官网单个密文上限
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// 加密：12 字节随机 IV + 密文（含 16 字节校验），与查看页的 WebCrypto AES-GCM 同一格式
pub(crate) fn seal(plain: &[u8], key: &[u8]) -> Result<Vec<u8>, String> {
    let mut iv = [0u8; 12];
    SystemRandom::new().fill(&mut iv).map_err(|_| "随机数生成失败")?;
    let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).map_err(|_| "密钥无效")?);
    let mut buf = plain.to_vec();
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut buf).map_err(|_| "加密失败")?;
    Ok([iv.as_slice(), &buf].concat())
}

/// 私密来源：分享出去的主题不带它们的原话（微信、飞书群、邮件、本机文件；自检：原来只排除了微信）
fn private_platform(p: &str) -> bool {
    ["wechat", "feishu", "mail", "files"].iter().any(|x| p.starts_with(x))
}

fn all(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save_all(db: &Connection, m: Map<String, Value>) -> Result<(), String> {
    store::set_setting(db, KEY, &Value::Object(m).to_string()).map_err(|e| e.to_string())
}

/// 本机分享过的（新的在前）；钥匙不往界面给，链接里已经带着
pub fn list(db: &Connection) -> Value {
    let now = store::now();
    let mut items: Vec<Value> = all(db)
        .into_iter()
        .map(|(id, v)| {
            let exp = v["expires"].as_i64();
            json!({ "id": id, "piece": v["piece"], "obj": v["obj"], "comments": v["comments"] == true, "title": v["title"], "url": v["url"], "ttl": v["ttl"], "created": v["created"], "expires": exp, "expired": exp.is_some_and(|e| e < now) })
        })
        .collect();
    items.sort_by_key(|v| std::cmp::Reverse(v["created"].as_i64().unwrap_or(0)));
    json!({ "items": items })
}

/// 分享一篇成品（这篇分享过就用原编号和钥匙更新内容，链接不变）
pub async fn create(app: &Shared, piece: i64, ttl: i64) -> Result<Value, String> {
    let tok = crate::account::token().ok_or(crate::account::NEED_LOGIN)?;
    let base = crate::account::base(&app.db());
    create_with(app, piece, ttl, &tok, &base).await
}

async fn create_with(app: &Shared, piece: i64, ttl: i64, tok: &str, base: &str) -> Result<Value, String> {
    let (p, old) = {
        let db = app.db();
        (crate::pieces::get(&db, piece)?, all(&db).into_iter().find(|(_, v)| v["piece"].as_i64() == Some(piece)))
    };
    let (html, media) = piece_page(&p, &crate::pieces::media_dir(&app.data, piece));
    if html.trim().is_empty() {
        return Err("该篇尚无正文".into());
    }
    if let Some(m) = media.iter().find(|m| m.bytes > MEDIA_FILE_MAX) {
        return Err(format!("「{}」超过 40 MB，无法分享", m.path.file_name().and_then(|n| n.to_str()).unwrap_or("")));
    }
    let total: u64 = media.iter().map(|m| m.bytes).sum();
    if total > MEDIA_MAX {
        return Err(format!("该成品的图片和视频合计 {} MB，超过分享上限 50 MB", total / 1024 / 1024));
    }
    let hashes: Vec<&str> = media.iter().map(|m| m.hash.as_str()).collect();
    // 成品分享一律开评论（匿名、不用登录）
    let r = upload(app, tok, base, old, p["title"].as_str().unwrap_or(""), &html, ttl, true, false, json!({ "piece": piece, "media": hashes })).await?;
    // 官网已有的不再传（按原文件内容的哈希认）；压缩和加密只对要传的做
    let id = r["id"].as_str().unwrap_or("").to_string();
    let key = all(&app.db()).get(&id).and_then(|v| B64URL.decode(v["key"].as_str()?).ok()).ok_or("密钥无效")?;
    let have: Vec<&str> = r["have"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    for m in media.into_iter().filter(|m| !have.contains(&m.hash.as_str())) {
        let (k, hash) = (key.clone(), m.hash.clone());
        let ext = video_ext(m.mime);
        let blob = tokio::task::spawn_blocking(move || pack(&m, &k)).await.map_err(|e| e.to_string())??;
        put_media(base, tok, &id, &hash, ext, blob).await?;
    }
    Ok(r)
}

// ── 成品正文引用的图片 / 视频：图片跟正文同一把钥匙加密后传官网（sharem/<编号>/<哈希>），分享页解开显示；
// 视频不加密、原样传（sharem/<编号>/<哈希>.<扩展名>，点开就能边下边播）。
// 文件按原文件内容的哈希命名：更新内容、重新分享时官网已有的不再传。
// 压缩是真无损：PNG 转无损 WebP，变小才用；JPEG、视频本身已经压过，原样传
struct Media {
    hash: String,
    path: std::path::PathBuf,
    mime: &'static str,
    bytes: u64,
}
const MEDIA_FILE_MAX: u64 = 40 * 1024 * 1024; // 同 worker SHARE_FILE_MAX
const MEDIA_MAX: u64 = 50 * 1024 * 1024; // 同 worker SHARE_MEDIA_MAX
/// 图片取到之前先占位的 1×1 透明图
const BLANK: &str = "data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==";

fn mime_of(f: &str) -> Option<&'static str> {
    Some(match f.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

/// 视频在官网上的扩展名（不加密，官网按它回类型）；图片没有
fn video_ext(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        _ => return None,
    })
}

/// PNG 的宽高（文件头里），分享页拿它先把位置留出来，图到了不跳
fn png_size(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut b = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    (&b[..8] == b"\x89PNG\r\n\x1a\n").then(|| (u32::from_be_bytes([b[16], b[17], b[18], b[19]]), u32::from_be_bytes([b[20], b[21], b[22], b[23]]))).filter(|(w, h)| *w > 0 && *h > 0)
}

/// 成品 → 分享页正文 + 它引用的文件。图片是 `<img data-m=哈希 data-r=宽/高>`，视频是 `<video data-v=哈希.扩展名 data-p=封面哈希>`（封面用这篇的封面图）；
/// 文件不在了、不是图片视频的照配图位画
fn piece_page(p: &Value, dir: &std::path::Path) -> (String, Vec<Media>) {
    use sha2::Digest;
    let list = p["media"].as_array().cloned().unwrap_or_default();
    let found = std::cell::RefCell::new(Vec::<Media>::new());
    let add = |f: &str| -> Option<String> {
        let (mime, path) = (mime_of(f)?, dir.join(f));
        let b = std::fs::read(&path).ok()?;
        let hash = hex::encode(&sha2::Sha256::digest(&b)[..16]);
        let mut v = found.borrow_mut();
        if !v.iter().any(|m| m.hash == hash) {
            v.push(Media { hash: hash.clone(), path, mime, bytes: b.len() as u64 });
        }
        Some(hash)
    };
    let img = |src: &str| -> Option<String> {
        let m = list.iter().rev().find(|x| x["file"] == src || x["name"] == src)?;
        Some(format!("m:{}", add(m["file"].as_str()?)?))
    };
    let mut html = crate::pieces::to_wechat_with(crate::pieces::public_part(p["body"].as_str().unwrap_or("")), &img);
    let poster = if found.borrow().iter().any(|m| m.mime.starts_with("video/")) { list.iter().rev().find(|x| x["role"] == "cover").and_then(|x| add(x["file"].as_str()?)) } else { None };
    let media = found.into_inner();
    for m in &media {
        let new = if let Some(ext) = video_ext(m.mime) {
            format!("playsinline data-v=\"{}.{ext}\"{}", m.hash, poster.as_ref().map(|p| format!(" data-p=\"{p}\"")).unwrap_or_default())
        } else {
            format!("src=\"{BLANK}\" data-m=\"{}\"{}", m.hash, png_size(&m.path).map(|(w, h)| format!(" data-r=\"{w}/{h}\"")).unwrap_or_default())
        };
        html = html.replace(&format!("src=\"m:{}\"", m.hash), &new);
    }
    (html, media)
}

/// 一个文件 → 要传的内容。图片是密文，明文开头 1 字节类型长度 + 类型（分享页按它显示）；视频原样
fn pack(m: &Media, key: &[u8]) -> Result<Vec<u8>, String> {
    let raw = std::fs::read(&m.path).map_err(|e| format!("无法读取 {}：{e}", m.path.display()))?;
    if video_ext(m.mime).is_some() {
        return Ok(raw);
    }
    let (mime, data) = match (m.mime == "image/png").then(|| webp_lossless(&raw)).flatten() {
        Some(w) if w.len() < raw.len() => ("image/webp", w),
        _ => (m.mime, raw),
    };
    seal(&[&[mime.len() as u8], mime.as_bytes(), &data].concat(), key)
}

// ponytail: 动图 PNG（APNG）转完只剩第一帧；真遇到了再按 acTL 块跳过
fn webp_lossless(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgba8();
    Some(webp::Encoder::from_rgba(&img, img.width(), img.height()).encode_lossless().to_vec())
}

async fn put_media(base: &str, tok: &str, id: &str, hash: &str, ext: Option<&str>, blob: Vec<u8>) -> Result<(), String> {
    let mut c = reqwest::Client::builder().timeout(std::time::Duration::from_secs(600));
    if base.contains("://127.0.0.1") || base.contains("://localhost") {
        c = c.no_proxy();
    }
    let r = c.build().map_err(|e| e.to_string())?.post(format!("{base}/api/v1/share/media?id={id}&h={hash}{}", ext.map(|x| format!("&x={x}")).unwrap_or_default())).header("x-token", tok).header("content-type", "application/octet-stream").body(blob).send().await.map_err(|e| format!("图片或视频上传失败：{e}"))?;
    let s = r.status();
    if !s.is_success() {
        let v: Value = r.json().await.unwrap_or(Value::Null);
        return Err(crate::account::fail(&v, &format!("图片或视频上传失败（官网返回 {}）", s.as_u16())));
    }
    Ok(())
}

/// 加密上传（新建或沿用原编号与钥匙更新），记进本机；extra 是这条分享是什么（piece / obj）
#[allow(clippy::too_many_arguments)]
/// keep：后台刷新用，沿用官网记的到期时间；原来每次重传都从现在起重算 7 / 30 天，内容常变的分享永远不到期。
/// 官网那边已经没了（过期删了、停掉了）也不换新编号重发
async fn upload(app: &Shared, tok: &str, base: &str, old: Option<(String, Value)>, title: &str, html: &str, ttl: i64, comments: bool, keep: bool, extra: Value) -> Result<Value, String> {
    if ![0, 7, 30].contains(&ttl) {
        return Err("有效期只能是 7 天、30 天或不过期".into());
    }
    let key = match old.as_ref().and_then(|(_, v)| B64URL.decode(v["key"].as_str()?).ok()).filter(|k| k.len() == 32) {
        Some(k) => k,
        None => {
            let mut k = vec![0u8; 32];
            SystemRandom::new().fill(&mut k).map_err(|_| "随机数生成失败")?;
            k
        }
    };
    // 伙伴页：分享页把评论框换成「提需求」
    let ask = extra["obj"].as_str().is_some_and(|o| o.starts_with("partner:"));
    let blob = seal(json!({ "v": 1, "title": title, "html": html, "at": store::now(), "ask": ask }).to_string().as_bytes(), &key)?;
    if blob.len() > MAX {
        return Err("内容过大（上限 1 MB），请删减后分享".into());
    }
    let data = base64::engine::general_purpose::STANDARD.encode(&blob);
    let mut id = old.as_ref().map(|(id, _)| id.clone());
    let (s, v) = loop {
        let (s, v) = crate::account::call(base, "/api/v1/share", json!({ "token": tok, "id": id, "ttl": ttl, "data": data, "comments": comments, "keep": keep, "key": B64URL.encode(&key), "media": extra["media"] })).await?;
        if s == 404 && keep {
            return Err("官网上已过期或已停止".into());
        }
        // 官网那边已经没有了（停掉过、过期删了）：换新编号重发一次
        if s == 404 && id.is_some() {
            id = None;
            continue;
        }
        break (s, v);
    };
    if s != 200 {
        return Err(crate::account::fail(&v, "分享失败，稍后重试"));
    }
    let new_id = v["id"].as_str().unwrap_or("").to_string();
    // 短链：钥匙随内容存官网，链接不带 # 钥匙
    let url = format!("{base}/s/{new_id}");
    let db = app.db();
    let mut m = all(&db);
    let created = old.as_ref().filter(|(oid, _)| *oid == new_id).and_then(|(_, v)| v["created"].as_i64()).unwrap_or_else(store::now);
    if let Some((oid, _)) = &old {
        m.remove(oid);
    }
    let mut rec = json!({ "title": title, "url": url, "key": B64URL.encode(&key), "ttl": ttl, "comments": comments, "h": short_hash(html), "created": created, "expires": v["expires"] });
    for (k, x) in extra.as_object().into_iter().flatten() {
        rec[k] = x.clone();
    }
    m.insert(new_id.clone(), rec);
    save_all(&db, m)?;
    Ok(json!({ "id": new_id, "url": url, "expires": v["expires"], "have": v["have"] }))
}

/// 停止分享：官网删掉密文与记录，再删本机记录。没登录或登录失效时报错、本机记录留着——
/// 官网那份还能打开（选了「不过期」的永远能打开），以前只删本机、提示「到期后失效」是错的
pub async fn stop(app: &Shared, id: &str) -> Result<Value, String> {
    let base = crate::account::base(&app.db());
    let tok = crate::account::token().ok_or("需要登录后才能停止分享，链接目前仍可打开")?;
    let (s, v) = crate::account::call(&base, "/api/v1/share/stop", json!({ "token": tok, "id": id })).await?;
    if s == 401 {
        return Err("登录已失效，重新登录后再停止分享，链接目前仍可打开".into());
    }
    if s != 200 {
        return Err(crate::account::fail(&v, "停止分享失败，稍后重试"));
    }
    let db = app.db();
    let mut m = all(&db);
    m.remove(id);
    save_all(&db, m)?;
    Ok(json!({ "ok": true, "remote": true }))
}

fn short_hash(s: &str) -> String {
    use sha2::Digest;
    hex::encode(&sha2::Sha256::digest(s.as_bytes())[..8])
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 对象 → 分享页的标题与正文 HTML。不放微信聊天原话（见文件头）
pub fn render(db: &Connection, data: &std::path::Path, r: &str) -> Result<(String, String), String> {
    if let Some(pid) = r.strip_prefix("partner:") {
        return render_partner(db, pid);
    }
    if let Some(id) = r.strip_prefix("live:") {
        return render_live(db, data, id);
    }
    let (t, id) = crate::objects::parse(r).ok_or("对象引用无效")?;
    let mut h = String::new();
    let title;
    match t {
        "topic" => {
            let pg = crate::kb::topic_page(db, id.parse().map_err(|_| "主题编号无效")?)?;
            let tp = &pg["topic"];
            title = tp["name"].as_str().unwrap_or("").to_string();
            if let Some(n) = tp["need"].as_str().filter(|n| !n.is_empty()) {
                h += &format!("<p style=\"color:#555\">{}</p>", esc(n));
            }
            if let Some(sm) = tp["summary"].as_str().filter(|n| !n.is_empty()) {
                h += &format!("<h2>现状</h2><p style=\"white-space:pre-wrap\">{}</p>", esc(sm));
            }
            h += "<h2>方案</h2>";
            for c in pg["claims"].as_array().into_iter().flatten().filter(|c| c["status"] == "current") {
                h += &format!("<h3>{}</h3>", esc(c["title"].as_str().unwrap_or("")));
                if let Some(d) = c["detail"].as_str().filter(|d| !d.is_empty()) {
                    h += &format!("<p>{}</p>", esc(d));
                }
                for e in c["evidence"].as_array().into_iter().flatten().filter(|e| !private_platform(e["platform"].as_str().unwrap_or(""))) {
                    if let Some(q) = e["quote"].as_str().filter(|q| !q.is_empty()) {
                        h += &format!("<blockquote style=\"color:#555;border-left:3px solid #ddd;margin:4px 0;padding-left:10px\">{}</blockquote>", esc(q));
                    }
                }
            }
        }
        "project" => {
            let pid: i64 = id.parse().map_err(|_| "项目编号无效")?;
            let (name, goal): (String, String) = db.query_row("SELECT name, goal FROM work_projects WHERE id=?1", [pid], |x| Ok((x.get(0)?, x.get(1)?))).map_err(|_| "这件在做不在了")?;
            title = name;
            if !goal.is_empty() {
                h += &format!("<p style=\"color:#555\">{}</p>", esc(&goal));
            }
            let items = store::rows(db, "SELECT kind, title, status, owner, due FROM work_items WHERE project_id=?1 AND dismissed=0 ORDER BY kind, updated DESC", [pid]).map_err(|e| e.to_string())?;
            for (k, label) in [("need", "需求"), ("todo", "待办"), ("block", "卡点"), ("decision", "决定")] {
                let l: Vec<&store::Obj> = items.iter().filter(|x| x.get("kind").and_then(Value::as_str) == Some(k)).collect();
                if l.is_empty() {
                    continue;
                }
                h += &format!("<h2>{label} {}</h2><ul>", l.len());
                for x in l {
                    let g = |f: &str| x.get(f).and_then(Value::as_str).unwrap_or("").to_string();
                    let extra = [g("owner"), g("due")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                    h += &format!("<li>{} <small style=\"color:#888\">{}{}</small></li>", esc(&g("title")), esc(&g("status")), if extra.is_empty() { String::new() } else { format!(" · {}", esc(&extra)) });
                }
                h += "</ul>";
            }
        }
        "chat" => {
            let c = id.split_once('/').map_or(id, |(_, c)| c);
            // 会话 id 来自请求：带路径分隔或 .. 的不读（同 对 objects.rs 的修复）
            if c.is_empty() || c.contains(['/', '\\']) || c.contains("..") {
                return Err("会话编号无效".into());
            }
            let g: Value = std::fs::read_to_string(data.join("group_today").join(format!("{c}.json"))).ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or("该会话尚无「今天」的整理")?;
            title = format!("{} · {}", crate::objects::one(db, data, r).map(|o| o["name"].as_str().unwrap_or("").to_string()).unwrap_or_default(), g["date"].as_str().unwrap_or(""));
            h += "<h2>今天聊了什么</h2><ul>";
            for tp in g["topics"].as_array().into_iter().flatten() {
                h += &format!("<li>{} <small style=\"color:#888\">{} 条</small></li>", esc(tp["title"].as_str().unwrap_or("")), tp["count"]);
            }
            h += "</ul>";
            if let Some(o) = g["other"]["summary"].as_str().filter(|s| !s.is_empty()) {
                h += &format!("<p style=\"color:#555\">另外：{}</p>", esc(o));
            }
        }
        _ => return Err("这类对象还不能分享".into()),
    }
    h += "<p style=\"color:#999;font-size:13px;margin-top:24px\">由囤囤鼠整理，随原内容更新</p>";
    Ok((title, h))
}

/// 分享一个对象（分享过就沿用原链接，按新的有效期与评论设置更新）
pub async fn create_obj(app: &Shared, r: &str, ttl: i64, comments: bool) -> Result<Value, String> {
    let tok = crate::account::token().ok_or(crate::account::NEED_LOGIN)?;
    let (base, (title, html), old) = {
        let db = app.db();
        (crate::account::base(&db), render(&db, &app.data, r)?, all(&db).into_iter().find(|(_, v)| v["obj"] == r))
    };
    upload(app, &tok, &base, old, &title, &html, ttl, comments, false, json!({ "obj": r })).await
}

/// 后台：每 10 分钟把分享出去的对象重画一遍，内容变了就重传（链接不变）；没登录不传
pub async fn run_refresh(app: Shared) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        let Some(tok) = crate::account::token() else { continue };
        if let Err(e) = partner_pull(&app).await {
            crate::elog!("[nuttle] 伙伴需求拉取失败：{e}");
        }
        let (base, list) = {
            let db = app.db();
            let now = store::now();
            (crate::account::base(&db), all(&db).into_iter().filter(|(_, v)| v["obj"].is_string() && v["expires"].as_i64().is_none_or(|e| e > now)).collect::<Vec<_>>())
        };
        for (id, v) in list {
            let r = v["obj"].as_str().unwrap_or("").to_string();
            let rendered = { let db = app.db(); render(&db, &app.data, &r) };
            let Ok((title, html)) = rendered else { continue };
            if v["h"].as_str() == Some(short_hash(&html).as_str()) {
                continue;
            }
            let ttl = v["ttl"].as_i64().unwrap_or(30);
            if let Err(e) = upload(&app, &tok, &base, Some((id.clone(), v.clone())), &title, &html, ttl, v["comments"] == true, true, json!({ "obj": r })).await {
                crate::elog!("[nuttle] 分享 {id} 更新失败：{e}");
                store::with_db(&app, move |db| {
                    let mut m = all(db);
                    let Some(v) = m.get_mut(&id) else { return };
                    let mut l = json!({ "at": store::now(), "error": e });
                    store::keep_since(&v["fail"], &mut l);
                    v["fail"] = l;   // 更新成功时整条记录重写，这里就没了
                    if let Err(e) = save_all(db, m) {
                        crate::elog!("[nuttle] 分享 {id} 的失败记录没存下：{e}");
                    }
                })
                .await;
            }
        }
    }
}

/// 一直更新不了的分享：链接还打得开，看的人看到的是旧内容（顶栏「N 待重连」用）
pub fn down(db: &Connection) -> Vec<Value> {
    let live = |v: &Value| v["expires"].as_i64().is_none_or(|e| e > store::now());
    let named = |k: &str, v: &Value, name: &Value| store::stuck(k, v).map(|mut x| { x["name"] = name.clone(); x });
    // 伙伴网页的留言拉不回来也算：需求进不了「待处理」
    all(db).values().filter(|v| live(v)).filter_map(|v| named("share", &v["fail"], &v["title"])).chain(partners(db).values().filter_map(|p| named("partner", p, &p["name"]))).collect()
}

// ── 伙伴网页：每个伙伴一条允许评论、不过期的分享。伙伴在页面上留言提需求，本机拉回来进首页「待处理」；
// 用户把改好的「需求评估」发给伙伴，评估的对外部分（「## 内部依据」之前）并进这个页面，链接不变。
// 本机记录存设置 `partners`：`{<编号>: {name, created, sent: [成品编号，新的在前], seen: 处理到的评论时间}}`
const PARTNERS: &str = "partners";

fn partners(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, PARTNERS, "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save_partners(db: &Connection, m: Map<String, Value>) -> Result<(), String> {
    store::set_setting(db, PARTNERS, &Value::Object(m).to_string()).map_err(|e| e.to_string())
}

fn partner_share(links: &Map<String, Value>, pid: &str) -> Option<(String, Value)> {
    let r = format!("partner:{pid}");
    links.iter().find(|(_, v)| v["obj"].as_str() == Some(r.as_str())).map(|(k, v)| (k.clone(), v.clone()))
}

/// 直播总结：
/// 分享页就是界面里总结页签的快照（连同样式，图、商品、正文都在里面；分享页不跑脚本，时间点不了），点分享、重新总结时界面写进来。
/// 没有快照（没生成过总结、没在界面里打开过）不给分享
fn render_live(db: &Connection, data: &std::path::Path, id: &str) -> Result<(String, String), String> {
    let html = crate::live::share_html_path(data, id).and_then(|p| std::fs::read_to_string(p).ok()).filter(|h| !h.trim().is_empty()).ok_or("该场直播尚无总结，请先生成总结")?;
    let live: Value = db
        .query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id, crate::live::platform(id)], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(Value::Null);
    let s = |k: &str| live[k].as_str().unwrap_or("").to_string();
    let t = [s("author"), s("title")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
    Ok((format!("{} 直播总结", if t.is_empty() { "这场".into() } else { t }), html))
}

fn render_partner(db: &Connection, pid: &str) -> Result<(String, String), String> {
    let p = partners(db).get(pid).cloned().ok_or("该伙伴已不存在")?;
    let mut h = "<p style=\"color:#555\">在下方写需求：要做什么、给谁用、现在怎么做、希望什么时候用上。评估好后会出现在这个页面。</p>".to_string();
    for id in p["sent"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
        let Ok(x) = crate::pieces::get(db, id) else { continue };
        h += &format!("<h2 style=\"margin:32px 0 8px;font-size:20px\">{}</h2>", esc(x["title"].as_str().unwrap_or("")));
        h += &crate::pieces::to_wechat(crate::pieces::public_part(x["body"].as_str().unwrap_or("")));
    }
    h += "<p style=\"color:#999;font-size:13px;margin-top:24px\">评估由 AI 初步整理、经人工确认；工作量为参考区间，不是报价</p>";
    Ok((format!("{} · 需求评估", p["name"].as_str().unwrap_or("")), h))
}

pub fn partner_list(db: &Connection) -> Value {
    let links = all(db);
    let mut items: Vec<Value> = partners(db)
        .into_iter()
        .map(|(id, p)| {
            let sh = partner_share(&links, &id);
            json!({ "id": id, "name": p["name"], "created": p["created"], "sent": p["sent"].as_array().map_or(0, |a| a.len()), "url": sh.as_ref().map(|(_, v)| v["url"].clone()), "error": p["error"] })
        })
        .collect();
    items.sort_by_key(|v| std::cmp::Reverse(v["created"].as_i64().unwrap_or(0)));
    json!({ "items": items })
}

/// 新建一个伙伴：记下名字，生成它的页面（要登录；生成失败不留记录）
pub async fn partner_add(app: &Shared, name: &str) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("伙伴名称限 1～40 个字".into());
    }
    let mut b = [0u8; 6];
    SystemRandom::new().fill(&mut b).map_err(|_| "随机数生成失败")?;
    let id = hex::encode(b);
    {
        let db = app.db();
        let mut m = partners(&db);
        m.insert(id.clone(), json!({ "name": name, "created": store::now(), "sent": [], "seen": 0 }));
        save_partners(&db, m)?;
    }
    match create_obj(app, &format!("partner:{id}"), 0, true).await {
        Ok(v) => Ok(json!({ "id": id, "url": v["url"] })),
        Err(e) => {
            let db = app.db();
            let mut m = partners(&db);
            m.remove(&id);
            save_partners(&db, m)?;
            Err(e)
        }
    }
}

/// 收回伙伴：先停掉页面（停不掉就报错、记录留着），再删本机记录
pub async fn partner_remove(app: &Shared, id: &str) -> Result<Value, String> {
    let sh = partner_share(&all(&app.db()), id);
    if let Some((sid, _)) = sh {
        stop(app, &sid).await?;
    }
    let db = app.db();
    let mut m = partners(&db);
    m.remove(id);
    save_partners(&db, m)?;
    Ok(json!({ "ok": true }))
}

/// 把一篇成品发给伙伴：并进它的页面（发过的挪到最前），马上重传
pub async fn partner_send(app: &Shared, id: &str, piece: i64) -> Result<Value, String> {
    {
        let db = app.db();
        crate::pieces::get(&db, piece)?;
        let mut m = partners(&db);
        let p = m.get_mut(id).ok_or("该伙伴已不存在")?;
        let mut sent: Vec<Value> = p["sent"].as_array().cloned().unwrap_or_default();
        sent.retain(|x| x.as_i64() != Some(piece));
        sent.insert(0, json!(piece));
        p["sent"] = json!(sent);
        save_partners(&db, m)?;
    }
    create_obj(app, &format!("partner:{id}"), 0, true).await
}

/// 伙伴页上新留的需求 → 首页「待处理」（approvals 里 action = partner_ask）。返回新进了几条
pub async fn partner_pull(app: &Shared) -> Result<usize, String> {
    let list: Vec<(String, String, String, i64)> = {
        let db = app.db();
        let links = all(&db);
        partners(&db)
            .into_iter()
            .filter_map(|(id, p)| {
                let sid = partner_share(&links, &id)?.0;
                Some((id, sid, p["name"].as_str().unwrap_or("").to_string(), p["seen"].as_i64().unwrap_or(0)))
            })
            .collect()
    };
    let mut n = 0;
    for (id, sid, name, seen) in list {
        // 一个伙伴出错不挡别的；错误记在伙伴上，设置里看得到（M107）
        let c = match comments(app, &sid).await {
            Ok(c) => c,
            Err(e) => {
                set_partner_error(app, &id, Some(&e))?;
                continue;
            }
        };
        let items = c["items"].as_array().cloned().unwrap_or_default();
        let fresh: Vec<&Value> = items.iter().filter(|x| x["at"].as_i64().unwrap_or(0) > seen).collect();
        if let Some(last) = fresh.iter().filter_map(|x| x["at"].as_i64()).max() {
            let db = app.db();
            for x in &fresh {
                let text = x["text"].as_str().unwrap_or("").trim();
                if text.is_empty() {
                    continue;
                }
                let payload = json!({ "partner": id, "partner_name": name, "who": x["name"], "text": text, "at": x["at"] });
                let reason: String = text.chars().take(200).collect();
                db.execute("INSERT INTO approvals (action, payload, reason, created) VALUES ('partner_ask', ?1, ?2, ?3)", rusqlite::params![payload.to_string(), reason, store::now()]).map_err(|e| e.to_string())?;
                n += 1;
            }
            let mut m = partners(&db);
            if let Some(p) = m.get_mut(&id) {
                p["seen"] = json!(last);
            }
            save_partners(&db, m)?;
        }
        // 已收进待处理的从官网删掉，免得攒满 200 条后伙伴提不了；删不掉（旧版官网、没登录）又满了时要提示
        let mut cleared = Ok(());
        if let Some(top) = items.iter().filter_map(|x| x["at"].as_i64()).max() {
            cleared = clear_comments(app, &sid, top).await;
            if let Err(e) = &cleared {
                crate::elog!("[nuttle] 伙伴页留言没删掉：{e}");
            }
        }
        set_partner_error(app, &id, (items.len() >= COMMENTS_MAX && cleared.is_err()).then_some(FULL_MSG))?;
    }
    Ok(n)
}

/// 官网每条分享最多留几条评论（worker/index.js shareComments）
const COMMENTS_MAX: usize = 200;
const FULL_MSG: &str = "网页留言已满 200 条，伙伴暂时无法提交新需求";

fn set_partner_error(app: &Shared, id: &str, e: Option<&str>) -> Result<(), String> {
    let db = app.db();
    let mut m = partners(&db);
    let Some(p) = m.get_mut(id) else { return Ok(()) };
    if p.get("error").and_then(Value::as_str) == e {
        return Ok(());
    }
    match e {
        Some(e) => {
            if p.get("since").is_none() {
                p["since"] = json!(store::now());
            }
            p["error"] = json!(e);
        }
        None => _ = p.as_object_mut().map(|o| (o.remove("error"), o.remove("since"))),
    }
    save_partners(&db, m)
}

/// 删掉官网上这条分享 before 之前的评论（只有分享的主人能删；同一秒的留到下次，seen 挡住重复）
async fn clear_comments(app: &Shared, id: &str, before: i64) -> Result<(), String> {
    let base = crate::account::base(&app.db());
    let tok = crate::account::token().ok_or("未登录")?;
    let (s, v) = crate::account::call(&base, "/api/v1/share/comments/clear", json!({ "token": tok, "id": id, "before": before })).await?;
    if s != 200 {
        return Err(crate::account::fail(&v, &format!("官网返回 {s}")));
    }
    Ok(())
}

/// 一条分享收到的评论（解开后的）：[{name, text, at}]
pub async fn comments(app: &Shared, id: &str) -> Result<Value, String> {
    let (base, key) = {
        let db = app.db();
        let rec = all(&db).get(id).cloned().ok_or("该分享已不存在")?;
        (crate::account::base(&db), B64URL.decode(rec["key"].as_str().unwrap_or("")).map_err(|_| "密钥无效")?)
    };
    let mut c = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20));
    if base.contains("://127.0.0.1") || base.contains("://localhost") {
        c = c.no_proxy();
    }
    let r = c.build().map_err(|e| e.to_string())?.get(format!("{base}/s/{id}/comments")).send().await.map_err(|e| format!("无法连接官网：{}", crate::downloads::net_why(e)))?;
    // 404 = 分享没了或被举报隐藏（M107）：报出来，不当成「没有新评论」
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("网页已无法打开（已删除，或被举报后隐藏）".into());
    }
    if !r.status().is_success() {
        return Err(format!("官网返回 {}", r.status().as_u16()));
    }
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).map_err(|_| "密钥无效")?);
    let items: Vec<Value> = v["items"].as_array().into_iter().flatten().filter_map(|it| {
        let b = base64::engine::general_purpose::STANDARD.decode(it["data"].as_str()?).ok()?;
        if b.len() < 28 {
            return None;
        }
        let mut buf = b[12..].to_vec();
        let plain = k.open_in_place(Nonce::try_assume_unique_for_key(&b[..12]).ok()?, Aad::empty(), &mut buf).ok()?;
        let d: Value = serde_json::from_slice(plain).ok()?;
        Some(json!({ "name": d["name"], "text": d["text"], "at": it["created"] }))
    }).collect();
    Ok(json!({ "open": v["open"], "items": items }))
}

/// 成品删掉时，它的分享一并停掉（后台做，不拖住删除）；没登录停不掉时本机记录留着、记日志
pub fn stop_for_piece(app: &Shared, piece: i64) {
    let ids: Vec<String> = all(&app.db()).into_iter().filter(|(_, v)| v["piece"].as_i64() == Some(piece)).map(|(id, _)| id).collect();
    for id in ids {
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = stop(&app, &id).await {
                crate::elog!("[nuttle] 停止分享 {id} 失败：{e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_round_trips_like_webcrypto() {
        let key = [7u8; 32];
        let b = seal("你好，分享".as_bytes(), &key).unwrap();
        assert_eq!(b.len(), 12 + "你好，分享".len() + 16);
        let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap());
        let mut buf = b[12..].to_vec();
        let plain = k.open_in_place(Nonce::try_assume_unique_for_key(&b[..12]).unwrap(), Aad::empty(), &mut buf).unwrap();
        assert_eq!(std::str::from_utf8(plain).unwrap(), "你好，分享");
        assert_ne!(seal(b"x", &key).unwrap()[..12], seal(b"x", &key).unwrap()[..12], "每次 IV 不同");
        assert_eq!(B64URL.encode([0u8; 32]).len(), 43, "查看页按 43 位认钥匙");
    }

    /// 带图分享：正文里引用的图片换成 data-m、视频换成 data-v 并带上封面；图片密文解开是「类型 + 文件」；没登记的文件照配图位画
    #[test]
    fn piece_page_collects_media_and_packs() {
        let dir = std::env::temp_dir().join(format!("nuttle-share-media-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(64, 32, image::Rgba([10, 120, 90, 255]))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::fs::write(dir.join("image-a.png"), &png).unwrap();
        std::fs::write(dir.join("cover-c.png"), &png).unwrap();
        std::fs::write(dir.join("video-v.mp4"), b"not really a video").unwrap();
        let p = json!({ "body": "第一段\n\n![图](a.png)\n\n![片](video-v.mp4)\n\n![没有](x.png)\n\n## 内部依据\n![内](a.png)", "media": [
            { "file": "image-a.png", "name": "a.png", "role": "image" }, { "file": "video-v.mp4", "name": "v.mp4", "role": "video" }, { "file": "cover-c.png", "name": "c.png", "role": "cover" }] });
        let (h, media) = piece_page(&p, &dir);
        assert_eq!(media.len(), 2, "封面和图片内容一样只算一份：{h}");
        let (img, vid) = (&media[0], &media[1]);
        assert!(h.contains(&format!("data-m=\"{}\" data-r=\"64/32\"", img.hash)) && h.contains(&format!("data-v=\"{}.mp4\" data-p=\"{}\"", vid.hash, img.hash)), "{h}");
        assert!(!h.contains("src=\"m:") && h.contains("▢ 没有") && !h.contains("内部依据"), "{h}");
        let key = [7u8; 32];
        let open = |b: Vec<u8>| {
            let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap());
            let mut buf = b[12..].to_vec();
            k.open_in_place(Nonce::try_assume_unique_for_key(&b[..12]).unwrap(), Aad::empty(), &mut buf).unwrap().to_vec()
        };
        assert_eq!(pack(vid, &key).unwrap(), b"not really a video", "视频不加密，原样传");
        let i = open(pack(img, &key).unwrap());
        let (mime, data) = (std::str::from_utf8(&i[1..1 + i[0] as usize]).unwrap(), &i[1 + i[0] as usize..]);
        assert!(data.len() <= png.len(), "压缩只会变小");
        let back = if mime == "image/webp" { webp::Decoder::new(data).decode().unwrap().to_image().to_rgba8() } else { image::load_from_memory(data).unwrap().to_rgba8() };
        assert_eq!(back.get_pixel(5, 5).0, [10, 120, 90, 255], "无损：像素不变");
    }

    /// 伙伴页：只放发给它的评估的对外部分，内部依据不出去；不存在的伙伴报错
    #[test]
    fn partner_page_shows_public_part_only() {
        let dir = std::env::temp_dir().join(format!("nuttle-share-pt-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir.clone()).unwrap();
        let db = app.db();
        let pc = crate::pieces::save(&db, &json!({ "kind": "assess", "title": "需求评估：导出订单", "body": "能做\n\n| 功能点 | 结论 |\n|---|---|\n| 导出 | ✓ 现成 |\n\n## 内部依据\n- 客户 Acme，仓库 acme/rpa" }), "human").unwrap();
        let mut m = Map::new();
        m.insert("p1".into(), json!({ "name": "王经理", "created": 1, "sent": [pc["id"], 999], "seen": 0 }));
        save_partners(&db, m).unwrap();
        let (t, h) = render(&db, &dir, "partner:p1").unwrap();
        assert_eq!(t, "王经理 · 需求评估");
        assert!(h.contains("需求评估：导出订单") && h.contains("<table") && !h.contains("Acme") && !h.contains("内部依据"), "{h}");
        assert!(render(&db, &dir, "partner:nope").is_err());
    }

    /// 一起用：主题带公开平台的原话、不带微信原话；在做只带事项与状态；群的今天只带话题名与条数
    #[test]
    fn renders_objects_without_wechat_text() {
        let dir = std::env::temp_dir().join(format!("nuttle-share-obj-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir.clone()).unwrap();
        let db = app.db();
        db.execute("INSERT INTO kb_topics (id, name, need, keywords, created, updated) VALUES (1,'编程工具','找稳定的组合','[]',1,1)", []).unwrap();
        db.execute("INSERT INTO kb_claims (topic_id, title, detail, valid_from, evidence, created, updated) VALUES (1,'先写 CLAUDE.md','细节 <b>',1,?1,7,7)",
            [json!([{ "platform": "wechat-local", "kind": "message", "id": "m1", "quote": "群里的原话" }, { "platform": "x", "kind": "post", "id": "p1", "quote": "公开的原话" }]).to_string()]).unwrap();
        db.execute("INSERT INTO work_projects (id, name, goal, created, updated) VALUES (1,'交付','月底上线',1,1)", []).unwrap();
        db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, status, created, updated) VALUES (1,'wechat-local','g1','todo','写接口文档','open',1,1)", []).unwrap();
        db.execute("INSERT INTO work_events (item_id, to_status, by, quote, msg_ts, created) VALUES (1,'open','ai','群里说的那句',1,1)", []).unwrap();
        std::fs::create_dir_all(dir.join("group_today")).unwrap();
        std::fs::write(dir.join("group_today").join("g1@chatroom.json"), json!({ "date": "2026-11-02", "topics": [{ "title": "额度不够用", "count": 3, "msgs": [{ "text": "群消息原文", "ts": 1 }] }] }).to_string()).unwrap();
        let (t, h) = render(&db, &dir, "topic:1").unwrap();
        assert_eq!(t, "编程工具");
        assert!(h.contains("公开的原话") && !h.contains("群里的原话") && h.contains("细节 &lt;b&gt;"), "{h}");
        let (t, h) = render(&db, &dir, "project:1").unwrap();
        assert_eq!(t, "交付");
        assert!(h.contains("写接口文档") && !h.contains("群里说的那句"), "{h}");
        let (_, h) = render(&db, &dir, "chat:wechat-local/g1@chatroom").unwrap();
        assert!(h.contains("额度不够用") && !h.contains("群消息原文"), "{h}");
        assert!(render(&db, &dir, "thing:1").is_err());
        assert!(render(&db, &dir, "chat:wechat-local/../group_today/g1@chatroom").is_err(), "会话 id 带路径的不读文件");
    }

    /// 带图分享连本地官网手动跑：把真实数据目录里的一篇成品（只读）连图带视频抄进临时目录再分享两次。
    /// NUTTLE_TEST_SHARE_BASE、NUTTLE_TEST_SHARE_TOKEN、NUTTLE_TEST_SHARE_DATA（数据目录）、NUTTLE_TEST_SHARE_PIECE（成品编号）
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_share_piece_with_media() {
        let env = |k: &str| std::env::var(k).ok();
        let (Some(base), Some(tok), Some(src), Some(pid)) = (env("NUTTLE_TEST_SHARE_BASE"), env("NUTTLE_TEST_SHARE_TOKEN"), env("NUTTLE_TEST_SHARE_DATA"), env("NUTTLE_TEST_SHARE_PIECE")) else { return };
        let src = std::path::PathBuf::from(src);
        let real = Connection::open_with_flags(src.join("nuttle.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let (title, body, media): (String, String, String) = real.query_row("SELECT title, body, COALESCE(media, '[]') FROM pieces WHERE id=?1", [&pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        let dir = std::env::temp_dir().join(format!("nuttle-share-live-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir.clone()).unwrap());
        let id = crate::pieces::save(&app.db(), &json!({ "title": title, "body": body }), "human").unwrap()["id"].as_i64().unwrap();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        for m in serde_json::from_str::<Vec<Value>>(&media).unwrap() {
            // 按原名抄一份再登记，正文里按原名引用的才对得上
            let tmp = dir.join("in").join(m["name"].as_str().unwrap());
            std::fs::copy(src.join("pieces").join(&pid).join(m["file"].as_str().unwrap()), &tmp).unwrap();
            crate::pieces::add_media(&app.db(), &dir, id, &tmp.to_string_lossy(), m["role"].as_str().unwrap()).unwrap();
        }
        let t = std::time::Instant::now();
        let a = create_with(&app, id, 7, &tok, &base).await.unwrap();
        println!("FIRST {:?} have={}", t.elapsed(), a["have"].as_array().map_or(0, |x| x.len()));
        let t = std::time::Instant::now();
        let b = create_with(&app, id, 7, &tok, &base).await.unwrap();
        println!("SECOND {:?} have={}", t.elapsed(), b["have"].as_array().map_or(0, |x| x.len()));
        assert_eq!(a["url"], b["url"], "更新内容链接不变");
        assert!(b["have"].as_array().is_some_and(|x| !x.is_empty()), "第二次官网已经有了，不再传");
        println!("SHARE_URL={}", b["url"].as_str().unwrap());
    }

    /// 连本地官网（wrangler dev）手动跑：NUTTLE_TEST_SHARE_BASE、NUTTLE_TEST_SHARE_TOKEN；
    /// 生成 → 同一链接更新 → 打印链接（拿去浏览器里打开核对解密）
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_create_and_update() {
        let (Ok(base), Ok(tok)) = (std::env::var("NUTTLE_TEST_SHARE_BASE"), std::env::var("NUTTLE_TEST_SHARE_TOKEN")) else { return };
        let dir = std::env::temp_dir().join(format!("nuttle-share-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir).unwrap());
        let id = crate::pieces::save(&app.db(), &json!({ "title": "分享测试 <标题>", "body": "# 小标题\n\n第一段，**加粗**。\n\n- 一条\n- 两条\n\n> 引用的原话" }), "human").unwrap()["id"].as_i64().unwrap();
        let a = create_with(&app, id, 7, &tok, &base).await.unwrap();
        crate::pieces::save(&app.db(), &json!({ "id": id, "body": "# 小标题\n\n改过的第一段。" }), "human").unwrap();
        let b = create_with(&app, id, 7, &tok, &base).await.unwrap();
        assert_eq!(a["url"], b["url"], "更新内容链接不变");
        assert_eq!(list(&app.db())["items"].as_array().unwrap().len(), 1);
        println!("SHARE_URL={}", b["url"].as_str().unwrap());
    }
}
