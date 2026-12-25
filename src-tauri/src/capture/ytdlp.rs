//! 视频下载组件：yt-dlp（目录版）+ QuickJS-ng（yt-dlp 解 YouTube 校验要的 JS 运行环境）。
//! 宿主自带的基础能力，不是插件：YouTube 视频（看过的资源带 youtube.videoId）和「粘贴链接下载」都走它。
//! 不打进安装包：第一次用到时从 GitHub 发布页下载，按发布接口给的 SHA256（digest）核对，解压到 `<数据目录>/components/`；
//! 之后每 3 天在下载时顺带查一次新版（YouTube 常变，yt-dlp 要跟着更新）。状态与手动更新在「设置 → 关于 → 组件」。
//! 实测（Apple 芯片）：单文件版每次启动约 18 秒（每次自解压、系统每次重新扫描），目录版首次 17 秒、之后 0.3 秒；
//! QuickJS-ng 1.3 MB 能解 YouTube 校验（Deno 要 40 MB）；画面、声音分开下再用 mp4merge 合成，不用 ffmpeg。

use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::store::Shared;

const YTDLP_REPO: &str = "yt-dlp/yt-dlp";
const QJS_REPO: &str = "quickjs-ng/quickjs";
/// 多久查一次新版
const CHECK_EVERY: i64 = 3 * 86400;

#[cfg(target_os = "macos")]
const YTDLP_ASSET: &str = "yt-dlp_macos.zip";
#[cfg(not(target_os = "macos"))]
const YTDLP_ASSET: &str = "yt-dlp_win.zip";
#[cfg(target_os = "macos")]
const YTDLP_EXE: &str = "yt-dlp_macos";
#[cfg(not(target_os = "macos"))]
const YTDLP_EXE: &str = "yt-dlp.exe";
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const QJS_ASSET: &str = "qjs-darwin-arm64";
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
const QJS_ASSET: &str = "qjs-darwin-x86_64";
#[cfg(not(target_os = "macos"))]
const QJS_ASSET: &str = "qjs-windows-x86_64.exe";
#[cfg(target_os = "macos")]
const QJS_EXE: &str = "qjs";
#[cfg(not(target_os = "macos"))]
const QJS_EXE: &str = "qjs.exe";

fn root(data: &Path) -> PathBuf {
    data.join("components")
}
fn ytdlp_exe(data: &Path) -> PathBuf {
    root(data).join("yt-dlp").join(YTDLP_EXE)
}
fn qjs_exe(data: &Path) -> PathBuf {
    root(data).join("quickjs").join(QJS_EXE)
}
fn state_file(data: &Path) -> PathBuf {
    root(data).join("components.json")
}
fn state(data: &Path) -> Value {
    std::fs::read_to_string(state_file(data)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}))
}
fn save_state(data: &Path, v: &Value) -> Result<(), String> {
    std::fs::write(state_file(data), v.to_string()).map_err(|e| format!("组件记录无法写入：{e}"))
}

fn installed(data: &Path) -> bool {
    ytdlp_exe(data).is_file() && qjs_exe(data).is_file()
}

/// 同一时间只装 / 更新一次（下载触发与设置页手动更新可能撞上）
fn lock() -> &'static tokio::sync::Mutex<()> {
    static L: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// 设置页显示：装没装、两个组件的版本、上次查新版的时间、正在装 / 更新
pub fn status(data: &Path) -> Value {
    let s = state(data);
    json!({
        "installed": installed(data),
        "ytdlp": s["yt-dlp"], "quickjs": s["quickjs"], "checked": s["checked"],
        // 新版已下好，等正在进行的下载用完再换
        "ready": s["ready"]["yt-dlp"].is_string() || s["ready"]["quickjs"].is_string(),
        "busy": lock().try_lock().is_err(),
    })
}

fn client(prev: &str, timeout: Duration) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).timeout(timeout).user_agent("Nuttle");
    match crate::proxy::upstream(prev) {
        Some(p) if !p.is_empty() => b = b.proxy(reqwest::Proxy::all(&p).map_err(|e| e.to_string())?),
        _ => {}
    }
    b.build().map_err(|e| e.to_string())
}

/// 发布页最新版：(版本号, 下载地址, sha256)
async fn latest(c: &reqwest::Client, repo: &str, asset: &str) -> Result<(String, String, String), String> {
    let r: Value = c
        .get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("查不到 {repo} 的新版本（{e}）"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let tag = r["tag_name"].as_str().ok_or("发布信息里没有版本号")?.to_string();
    let a = r["assets"].as_array().and_then(|l| l.iter().find(|a| a["name"] == asset)).ok_or(format!("{repo} {tag} 没有 {asset}"))?;
    let sha = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or(format!("{asset} 没有校验值，不安装"))?.to_string();
    Ok((tag, a["browser_download_url"].as_str().unwrap_or("").to_string(), sha))
}

async fn fetch_checked(c: &reqwest::Client, url: &str, sha: &str) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let b = c.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("组件下载失败：{}", crate::downloads::net_why(e)))?.bytes().await.map_err(|e| format!("组件下载中断：{}", crate::downloads::net_why(e)))?;
    let got: String = Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect();
    if got != sha {
        return Err(format!("组件校验不通过（{url}），不安装"));
    }
    Ok(b.to_vec())
}

/// 解压到 dir（先清空）。保留可执行权限；路径越界的条目跳过
fn unzip(bytes: &[u8], dir: &Path) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("压缩包损坏：{e}"))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = f.enclosed_name() else { continue };
        let out = dir.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut buf = vec![];
        f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, buf).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(m) = f.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(m & 0o755)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// 组件运行期间拿读锁；换新版只在没人用的时候（try_write），不让下载排队等。
/// 正在运行的 exe 删不掉：2026-12-20 查新版和下载同时起，每次都换不上、每次重下 18 MB，版本停在 12-06
static USING: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// 新版先装在旁边（`<目录>.new`），装到一半失败就清掉
fn stage(dir: &Path, fill: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let new = dir.with_extension("new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    fill(&new).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&new);
    })
}

/// 旧版先挪开再换上新版：哪一步不成，旧版都完整地还在
fn swap(dir: &Path) -> Result<(), String> {
    let (new, old) = (dir.with_extension("new"), dir.with_extension("old"));
    let why = |e: std::io::Error| format!("无法更换组件：{e}");
    let _ = std::fs::remove_dir_all(&old);
    if dir.exists() {
        std::fs::rename(dir, &old).map_err(why)?;
    }
    if let Err(e) = std::fs::rename(&new, dir) {
        let _ = std::fs::rename(&old, dir);
        return Err(why(e));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// 下好的新版换上；有下载正在用就先不换，下次用之前再换
fn apply(data: &Path) -> Result<(), String> {
    let mut st = state(data);
    let ready = st["ready"].as_object().cloned().unwrap_or_default();
    if ready.is_empty() {
        return Ok(());
    }
    let Ok(_idle) = USING.try_write() else { return Ok(()) };
    for (name, tag) in ready {
        let dir = root(data).join(&name);
        // 新版的目录不在了（被清理掉）：只去掉「已下好」，下次查新版时重下
        if dir.with_extension("new").is_dir() {
            swap(&dir)?;
            st[name.as_str()] = tag;
        }
        st["ready"].as_object_mut().map(|o| o.remove(&name));
        save_state(data, &st)?;
    }
    Ok(())
}

/// 装上或更新到最新版；已是最新的不重下。返回新的状态
pub async fn update(app: &Shared) -> Result<Value, String> {
    let _one = lock().lock().await;
    let data = app.data.clone();
    std::fs::create_dir_all(root(&data)).map_err(|e| format!("无法创建组件目录：{e}"))?;
    let prev = tokio::task::block_in_place(|| crate::proxy::prev_setting(&app.db()));
    let c = tokio::task::block_in_place(|| client(&prev, Duration::from_secs(600)))?;
    let mut st = state(&data);
    let (ytag, yurl, ysha) = latest(&c, YTDLP_REPO, YTDLP_ASSET).await?;
    let need = |st: &Value, name: &str, tag: &str, exe: PathBuf| st["ready"][name] != tag && (st[name] != tag || !exe.is_file());
    if need(&st, "yt-dlp", &ytag, ytdlp_exe(&data)) {
        let b = fetch_checked(&c, &yurl, &ysha).await?;
        stage(&root(&data).join("yt-dlp"), |d| unzip(&b, d))?;
        st["ready"]["yt-dlp"] = json!(ytag);
        save_state(&data, &st)?;
    }
    let (qtag, qurl, qsha) = latest(&c, QJS_REPO, QJS_ASSET).await?;
    if need(&st, "quickjs", &qtag, qjs_exe(&data)) {
        let b = fetch_checked(&c, &qurl, &qsha).await?;
        stage(&root(&data).join("quickjs"), |d| {
            let p = d.join(QJS_EXE);
            std::fs::write(&p, &b).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
        st["ready"]["quickjs"] = json!(qtag);
    }
    st["checked"] = json!(crate::store::now());
    save_state(&data, &st)?;
    apply(&data)?;
    drop(_one);
    Ok(status(&data))
}

/// 下载前：没装就装；装了且到了该查新版的时候，后台查，不耽误这次下载
async fn ensure(app: &Shared) -> Result<(), String> {
    if !installed(&app.data) {
        update(app).await?;
        return Ok(());
    }
    // 上次下好、当时有下载正在用着没换上的
    if let Ok(_one) = lock().try_lock() {
        if let Err(e) = apply(&app.data) {
            crate::elog!("[nuttle] 视频下载组件更新失败：{e}");
        }
    }
    if state(&app.data)["checked"].as_i64().unwrap_or(0) + CHECK_EVERY < crate::store::now() {
        let a = app.clone();
        tokio::spawn(async move {
            if let Err(e) = update(&a).await {
                crate::elog!("[nuttle] 视频下载组件更新失败：{e}");
            }
        });
    }
    Ok(())
}

/// 公共参数：代理（见 proxy::upstream）、JS 运行环境、单视频、超时
fn base_args(app: &Shared) -> Vec<String> {
    // --encoding：中文 Windows 默认按 GBK 输出，路径里有中文时界面读不了
    let mut a: Vec<String> = vec!["--no-playlist".into(), "--socket-timeout".into(), "30".into(), "--no-warnings".into(), "--encoding".into(), "utf-8".into()];
    a.extend(["--js-runtimes".into(), format!("quickjs:{}", qjs_exe(&app.data).display())]);
    let prev = tokio::task::block_in_place(|| crate::proxy::prev_setting(&app.db()));
    if let Some(p) = tokio::task::block_in_place(|| crate::proxy::upstream(&prev)) {
        a.extend(["--proxy".into(), p]);
    }
    a
}

fn command(app: &Shared) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(ytdlp_exe(&app.data));
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW：不弹黑框
    c
}

/// yt-dlp 的报错 → 给人看的一句。连不上外网单独说（多半是没开能访问该网站的代理）
fn readable(stderr: &str) -> String {
    let last = stderr.lines().rev().find(|l| l.contains("ERROR")).unwrap_or_else(|| stderr.lines().last().unwrap_or("")).trim();
    let net = ["timed out", "Connection refused", "Network is unreachable", "getaddrinfo", "Connection reset", "Unable to connect", "CERTIFICATE_VERIFY_FAILED"];
    if net.iter().any(|k| stderr.contains(k)) {
        return format!("无法连接该网站，需要可访问该网站的网络环境（说明见 {}）。{}", crate::service::url("/help/#network"), last.chars().take(160).collect::<String>());
    }
    if last.contains("Unsupported URL") {
        return "这个网址暂不支持下载".into();
    }
    let msg = last.trim_start_matches("ERROR:").trim();
    if msg.is_empty() { "视频下载组件运行失败".into() } else { msg.chars().take(300).collect() }
}

/// 取视频信息（-J）：标题、封面、格式表。YouTube 一次要 8 秒左右：粘贴链接时先取一次建资源，紧接着下载时再要，
/// 所以按网址缓存 5 分钟（格式里的播放地址几小时内有效）
pub async fn info(app: &Shared, url: &str) -> Result<Value, String> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, (i64, Value)>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let now = crate::store::now();
    if let Some((_, v)) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(url).filter(|(t, _)| now - t < 300) {
        return Ok(v.clone());
    }
    ensure(app).await?;
    let _using = USING.read().await;
    let out = command(app).args(base_args(app)).args(["-J", "--", url]).output().await.map_err(|e| format!("视频下载组件启动失败：{e}"))?;
    if !out.status.success() {
        return Err(readable(&String::from_utf8_lossy(&out.stderr)));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("视频信息无法解析：{e}"))?;
    let mut c = cache.lock().unwrap_or_else(|p| p.into_inner());
    c.retain(|_, (t, _)| now - *t < 300);
    c.insert(url.to_string(), (now, v.clone()));
    Ok(v)
}

fn checked_link(value: &str) -> Result<&str, String> {
    let raw = value.trim();
    let bad = "请填写不含账号密码的 HTTP 或 HTTPS 网页链接";
    if raw.len() > 2000 || raw.chars().any(char::is_control) || !(raw.starts_with("https://") || raw.starts_with("http://")) {
        return Err(bad.into());
    }
    let parsed = reqwest::Url::parse(raw).map_err(|_| bad)?;
    if parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(bad.into());
    }
    Ok(raw)
}

// 只交给界面确认用的字段。不把格式表、播放地址、请求头或 cookie 传给前端。
fn preview_format(info: &Value) -> Result<(String, u64), String> {
    if info["_type"] == "playlist" {
        return Err("这是一个列表页，请粘贴单个视频的网址".into());
    }
    let (v, a) = pick(info).ok_or("没有可下载的视频格式")?;
    let ext = if a.is_some() { "mp4" } else {
        v["ext"].as_str().filter(|e| (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("mp4")
    };
    let bytes = match a {
        None => size_of(&v),
        Some(a) if size_of(&a) > 0 && size_of(&v) > 0 => size_of(&v).saturating_add(size_of(&a)),
        _ => 0,
    };
    Ok((ext.to_string(), bytes))
}

pub async fn preview_link(app: &Shared, url: &str) -> Result<Value, String> {
    let url = checked_link(url)?;
    if let Some(id) = crate::xhs_album::board_id(url) {
        return crate::xhs_album::preview(app, &id).await;
    }
    let dy = douyin_id(url);
    let (page, mut title, extension, bytes) = if let Some(id) = &dy {
        (format!("douyin:{id}:video"), String::new(), String::new(), 0)
    } else {
        if !installed(&app.data) {
            return Err("缺少视频下载组件，请先在「设置 → 关于 → 组件」中安装".into());
        }
        let meta = info(app, url).await?;
        let (ext, bytes) = preview_format(&meta)?;
        let page = meta["webpage_url"].as_str().unwrap_or(url);
        (page.to_string(), meta["title"].as_str().filter(|s| !s.is_empty()).unwrap_or(page).to_string(), ext, bytes)
    };
    let data = app.data.clone();
    crate::store::with_reader(app, move |db| {
        use rusqlite::OptionalExtension;
        let row: Option<(i64, Option<String>)> = db.query_row(
            "SELECT id, title FROM resources WHERE gkey=?1 AND (?2 OR plugin=?3) ORDER BY id LIMIT 1",
            rusqlite::params![page, dy.is_some(), LINK_PLUGIN], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(|e| e.to_string())?;
        if dy.is_some() {
            let Some((_, name)) = &row else {
                return Err("抖音视频需先在浏览器中打开，采集后再粘贴".to_string());
            };
            title = name.clone().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "抖音视频".to_string());
        }
        let existing = row.and_then(|(id, _)| crate::downloads::usable(db, id))
            .map(|j| json!({ "id": j["id"], "state": j["state"] }));
        Ok(json!({ "title": title, "extension": extension, "bytes": bytes,
            "existing": existing, "dir": crate::downloads::dir(&data, db).to_string_lossy() }))
    }).await.map_err(|e| e.to_string())?
}

/// 粘贴链接下载：先取信息，按页面地址建（或更新）一条资源，再照常排进下载队列。
/// 资源记在 LINK_PLUGIN 名下；只收 http(s) 网址。小红书专辑的链接按专辑下（title = 页面上看到的专辑名，可空）
pub async fn add_link(app: &Shared, url: &str, title: &str) -> Result<Value, String> {
    let url = checked_link(url)?;
    if let Some(id) = crate::xhs_album::board_id(url) {
        return crate::xhs_album::add(app, &id, title).await;
    }
    // 抖音不给没有新鲜 cookie 的请求视频信息，组件下不了；浏览时插件已采到的就按那条资源下
    if let Some(id) = douyin_id(url) {
        let (a, gkey) = (app.clone(), format!("douyin:{id}:video"));
        let rid: Option<i64> = tokio::task::spawn_blocking(move || {
            a.db().query_row("SELECT id FROM resources WHERE gkey = ?1", [&gkey], |r| r.get(0)).ok()
        })
        .await
        .map_err(|e| e.to_string())?;
        return match rid {
            Some(rid) => crate::downloads::start(app, rid).await,
            None => Err("抖音视频需先在浏览器中打开，采集后再粘贴（或在详情中点击下载）".into()),
        };
    }
    let info = info(app, url).await?;
    if info["_type"] == "playlist" {
        return Err("这是一个列表页，请粘贴单个视频的网址".into());
    }
    let page = info["webpage_url"].as_str().unwrap_or(url).to_string();
    let title = info["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(&page).to_string();
    let cover = info["thumbnail"].as_str().unwrap_or("").to_string();
    let data = json!({
        "kind": "media.video", "title": title, "coverUrl": cover,
        "source": { "pageUrl": page, "domain": info["webpage_url_domain"] },
        "metadata": { "link.extractor": info["extractor_key"], "link.duration": info["duration"] },
    });
    // 同一个网址再粘一次：沿用那条资源（下过就直接给已有的任务）
    let (a, url2) = (app.clone(), url.to_string());
    let rid: i64 = tokio::task::spawn_blocking(move || {
        a.db().query_row(
            "INSERT INTO resources (plugin, gkey, kind, title, cover, data, first_seen, last_seen) VALUES (?1,?2,'media.video',?3,?4,?5,?6,?6)
             ON CONFLICT(plugin, gkey) DO UPDATE SET title=excluded.title, cover=excluded.cover, data=excluded.data, last_seen=excluded.last_seen RETURNING id",
            rusqlite::params![LINK_PLUGIN, page, title, cover, data.to_string(), crate::store::now()],
            |r| r.get(0),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("无法登记该链接（{url2}）：{e}"))?;
    crate::downloads::start(app, rid).await
}

/// 抖音视频网址里的作品 id：/video/<id>、/note/<id>，或精选、搜索页弹层的 ?modal_id=<id>
fn douyin_id(url: &str) -> Option<String> {
    let host = url.split("://").nth(1)?.split(['/', '?', '#']).next()?;
    if !(host == "douyin.com" || host.ends_with(".douyin.com")) {
        return None;
    }
    let after = |k: &str| url.split(k).nth(1).map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>());
    [after("modal_id="), after("/video/"), after("/note/")].into_iter().flatten().find(|id| id.len() >= 15)
}

/// 选格式。返回 (画面, 声音)；声音为 None 时是一个带声音的完整格式。
/// 优先 H.264 画面（≤1080p，mp4）+ AAC 声音（m4a）两路，下完 mp4merge 合成——两个平台都能直接播；
/// 没有就挑带声音的 mp4，再没有就随便一个带声音的（多半是别的网站）
pub fn pick(info: &Value) -> Option<(Value, Option<Value>)> {
    let fs: Vec<&Value> = info["formats"].as_array()?.iter().filter(|f| f["protocol"].as_str().is_some_and(|p| p.starts_with("http"))).collect();
    let s = |f: &Value, k: &str| f[k].as_str().unwrap_or("").to_string();
    let n = |f: &Value, k: &str| f[k].as_f64().unwrap_or(0.0);
    let video = fs
        .iter()
        .filter(|f| s(f, "vcodec").starts_with("avc1") && s(f, "acodec") == "none" && s(f, "ext") == "mp4" && n(f, "height") <= 1080.0)
        .max_by(|a, b| (n(a, "height"), n(a, "tbr")).partial_cmp(&(n(b, "height"), n(b, "tbr"))).unwrap_or(std::cmp::Ordering::Equal));
    // 去掉动态范围压缩（DRC）版本，同码率时选原版
    let audio = fs
        .iter()
        .filter(|f| s(f, "acodec").starts_with("mp4a") && s(f, "vcodec") == "none" && s(f, "ext") == "m4a")
        .max_by(|a, b| (!s(a, "format_id").contains("drc"), n(a, "abr")).partial_cmp(&(!s(b, "format_id").contains("drc"), n(b, "abr"))).unwrap_or(std::cmp::Ordering::Equal));
    if let (Some(v), Some(a)) = (video, audio) {
        return Some(((*v).clone(), Some((*a).clone())));
    }
    let both = |f: &&&Value| s(f, "vcodec") != "none" && s(f, "acodec") != "none" && !s(f, "vcodec").is_empty();
    let best = |l: Vec<&&Value>| l.into_iter().max_by(|a, b| (n(a, "height"), n(a, "tbr")).partial_cmp(&(n(b, "height"), n(b, "tbr"))).unwrap_or(std::cmp::Ordering::Equal)).map(|f| (*f).clone());
    // 带声音的 mp4 里先挑 H.264（TikTok 同一清晰度有 H.264 / H.265 两份，H.265 在部分 Windows 上放不了）
    let h264 = |f: &&&Value| s(f, "vcodec").starts_with("avc1") || s(f, "vcodec").starts_with("h264");
    best(fs.iter().filter(both).filter(|f| s(f, "ext") == "mp4").filter(h264).collect())
        .or_else(|| best(fs.iter().filter(both).filter(|f| s(f, "ext") == "mp4").collect()))
        .or_else(|| best(fs.iter().filter(both).collect()))
        .or_else(|| fs.last().map(|f| (*f).clone()))
        .map(|f| (f, None))
}

fn size_of(f: &Value) -> u64 {
    f["filesize"].as_u64().or_else(|| f["filesize_approx"].as_u64()).unwrap_or(0)
}

/// 下一个格式到 out（yt-dlp 的进度一行一条，按字节回报 on_bytes(已下)）。info 用 -J 取过的，不再重新解析网页
async fn fetch_format(app: &Shared, info_json: &Path, format_id: &str, out: &Path, on_bytes: &(dyn Fn(u64) + Sync)) -> Result<(), String> {
    let _using = USING.read().await;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let mut child = command(app)
        .args(base_args(app))
        .args(["--load-info-json".as_ref(), info_json.as_os_str()])
        // 不加 --quiet：安静模式下进度改打到 stderr。stdout 里只认 NUTTLE 开头的进度行
        .args(["-f", format_id, "--newline", "--no-continue", "--progress-template", "download:NUTTLE %(progress.downloaded_bytes)s"])
        // 本机装了 ffmpeg 时 yt-dlp 会把 m4a 声音「修正」成非分片 MP4（去掉 mvex），mp4merge 就合不了（2026-12-20 四条 YouTube 全败）；合并归我们，原样下
        .args(["--fixup", "never"])
        .args(["-o".as_ref(), out.as_os_str()])
        .spawn()
        .map_err(|e| format!("视频下载组件启动失败：{e}"))?;
    let mut err = child.stderr.take().map(tokio::io::BufReader::new);
    // 按字节读到底：碰到非 UTF-8 也不能提前停——停了管道就关了，yt-dlp 再写就报 Errno 22
    let errs = tokio::spawn(async move {
        let mut s = Vec::new();
        if let Some(e) = err.as_mut() {
            e.read_to_end(&mut s).await.ok();
        }
        String::from_utf8_lossy(&s).into_owned()
    });
    if let Some(o) = child.stdout.take() {
        let mut lines = tokio::io::BufReader::new(o).split(b'\n');
        while let Ok(Some(l)) = lines.next_segment().await {
            if let Some(n) = String::from_utf8_lossy(&l).trim().strip_prefix("NUTTLE ").and_then(|x| x.trim().parse::<f64>().ok()) {
                on_bytes(n as u64);
            }
        }
    }
    let st = child.wait().await.map_err(|e| e.to_string())?;
    let stderr = errs.await.unwrap_or_default();
    if !st.success() || !out.is_file() {
        return Err(readable(&stderr));
    }
    Ok(())
}

/// 下载一个视频页面到 target（扩展名以实际格式为准，返回最终路径）。
/// set_total：知道总大小后回报；on_bytes：累计已下字节；processing：开始合成时回调
pub async fn download(
    app: &Shared,
    url: &str,
    target: &Path,
    set_total: impl Fn(Option<i64>),
    on_bytes: &(dyn Fn(u64) + Sync),
    processing: impl Fn(),
    on_info: impl Fn(&Value),
) -> Result<PathBuf, String> {
    let info = info(app, url).await?;
    on_info(&info);
    let (v, a) = pick(&info).ok_or("该页面中没有可下载的视频")?;
    let tmp_info = target.with_extension("info.json");
    std::fs::write(&tmp_info, info.to_string()).map_err(|e| e.to_string())?;
    let r = async {
        match a {
            Some(a) => {
                let total = size_of(&v) + size_of(&a);
                set_total((total > 0).then_some(total as i64));
                let (pv, pa) = (target.with_extension("v.part"), target.with_extension("a.part"));
                let r = async {
                    fetch_format(app, &tmp_info, v["format_id"].as_str().unwrap_or(""), &pv, on_bytes).await?;
                    let done = std::fs::metadata(&pv).map(|m| m.len()).unwrap_or(0);
                    fetch_format(app, &tmp_info, a["format_id"].as_str().unwrap_or(""), &pa, &|n| on_bytes(done + n)).await?;
                    processing();
                    let part = target.with_extension("part");
                    let (pv2, pa2, part2) = (pv.clone(), pa.clone(), part.clone());
                    tokio::task::spawn_blocking(move || crate::mp4merge::merge_files(&pv2, &pa2, &part2)).await.map_err(|e| e.to_string())??;
                    std::fs::rename(&part, target).map_err(|e| e.to_string())?;
                    Ok::<_, String>(target.to_path_buf())
                }
                .await;
                std::fs::remove_file(&pv).ok();
                std::fs::remove_file(&pa).ok();
                r
            }
            None => {
                set_total((size_of(&v) > 0).then_some(size_of(&v) as i64));
                let ext = v["ext"].as_str().filter(|e| (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("mp4");
                let out = target.with_extension(ext);
                let part = target.with_extension("part");
                fetch_format(app, &tmp_info, v["format_id"].as_str().unwrap_or(""), &part, on_bytes).await?;
                std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
                Ok(out)
            }
        }
    }
    .await;
    std::fs::remove_file(&tmp_info).ok();
    r
}

/// 资源该不该交给 yt-dlp、交的话页面地址是什么：YouTube 视频（不看轨道——播放地址要页面现场的校验令牌，拿到也下不了），
/// 和「粘贴链接下载」建的资源（插件名 link）
pub fn url_for(plugin: &str, resource: &Value) -> Option<String> {
    if plugin == LINK_PLUGIN {
        return resource["source"]["pageUrl"].as_str().map(str::to_string);
    }
    let meta = &resource["metadata"];
    // TikTok：作品 id 是纯数字，作者用户名只含字母数字、点、下划线（插件 nuttle.tiktok 交回）
    if let (Some(id), Some(who)) = (meta["tiktok.videoId"].as_str(), meta["tiktok.author"].as_str()) {
        let ok = (15..=25).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) && !who.is_empty() && who.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
        return ok.then(|| format!("https://www.tiktok.com/@{who}/video/{id}"));
    }
    let id = meta["youtube.videoId"].as_str().filter(|v| v.len() == 11 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))?;
    Some(format!("https://www.youtube.com/watch?v={id}"))
}

/// 粘贴链接下载的资源记在这个「插件」名下（不是真插件，只为资源表与下载目录分组）
pub const LINK_PLUGIN: &str = "link";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_preview_rejects_credentials_and_lists() {
        for link in ["ftp://example.org/a", "https://me:pw@example.org", "https://a@b.test/", "https://", "file:///x"] {
            assert!(checked_link(link).is_err());
        }
        assert_eq!(checked_link(" https://example.org/watch ").unwrap(), "https://example.org/watch");
        assert!(preview_format(&json!({"_type":"playlist"})).is_err());
        let v = f("v", "mp4", "avc1.1", "none", 720., json!({"filesize":90}));
        let a = f("a", "m4a", "none", "mp4a.40.2", 0., json!({"filesize_approx":8}));
        assert_eq!(preview_format(&json!({"formats":[v,a]})).unwrap(), ("mp4".into(),98));
    }

    fn f(id: &str, ext: &str, v: &str, a: &str, h: f64, extra: Value) -> Value {
        let mut x = json!({ "format_id": id, "ext": ext, "vcodec": v, "acodec": a, "height": h, "protocol": "https", "tbr": h });
        for (k, val) in extra.as_object().unwrap() {
            x[k] = val.clone();
        }
        x
    }

    /// YouTube 实测格式表的形态：H.264 画面最高 1080、VP9 / AV1 不要、4K 不要；AAC 选非 DRC；没有分离格式时退到带声音的 mp4
    #[test]
    fn picks_h264_and_aac_streams() {
        let info = json!({ "formats": [
            f("18", "mp4", "avc1.42001E", "mp4a.40.2", 360.0, json!({})),
            f("140-drc", "m4a", "none", "mp4a.40.2", 0.0, json!({ "abr": 130.0 })),
            f("140", "m4a", "none", "mp4a.40.2", 0.0, json!({ "abr": 130.0 })),
            f("251", "webm", "none", "opus", 0.0, json!({ "abr": 160.0 })),
            f("137", "mp4", "avc1.640028", "none", 1080.0, json!({})),
            f("248", "webm", "vp9", "none", 1080.0, json!({})),
            f("401", "mp4", "av01.0.12M.08", "none", 2160.0, json!({})),
            f("299", "mp4", "avc1.64002a", "none", 2160.0, json!({})),
            f("234", "mp4", "none", "mp4a.40.2", 0.0, json!({ "protocol": "m3u8_native" })),
        ]});
        let (v, a) = pick(&info).unwrap();
        assert_eq!(v["format_id"], "137");
        assert_eq!(a.unwrap()["format_id"], "140");
        let only_muxed = json!({ "formats": [f("18", "mp4", "avc1", "mp4a", 360.0, json!({})), f("22", "webm", "vp8", "vorbis", 720.0, json!({}))] });
        let (v, a) = pick(&only_muxed).unwrap();
        assert!(a.is_none());
        assert_eq!(v["format_id"], "18", "带声音的里优先 mp4");
        // TikTok：同为 720p 时 H.265 码率可能更高，仍挑 H.264
        let tiktok = json!({ "formats": [f("bytevc1_720p", "mp4", "h265", "aac", 1280.0, json!({ "tbr": 3000.0 })), f("h264_720p", "mp4", "h264", "aac", 1280.0, json!({}))] });
        assert_eq!(pick(&tiktok).unwrap().0["format_id"], "h264_720p");
        assert!(pick(&json!({ "formats": [] })).is_none());
    }

    /// 新版下好时旧版正在用：不动旧版；用完换上，不留残余；换不上旧版还完整
    #[test]
    fn new_version_waits_until_the_old_one_is_idle() {
        let d = crate::store::TempDir(std::env::temp_dir().join(format!("nuttle-comp-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&d.0);
        let dir = root(&d.0).join("yt-dlp");
        std::fs::create_dir_all(dir.join("_internal")).unwrap();
        std::fs::write(dir.join("v"), "旧").unwrap();
        stage(&dir, |n| std::fs::write(n.join("v"), "新").map_err(|e| e.to_string())).unwrap();
        save_state(&d.0, &json!({ "yt-dlp": "1", "ready": { "yt-dlp": "2" } })).unwrap();
        let v = || std::fs::read_to_string(dir.join("v")).unwrap();
        {
            let _using = USING.try_read().unwrap();
            apply(&d.0).unwrap();
            assert_eq!((v().as_str(), state(&d.0)["yt-dlp"].as_str()), ("旧", Some("1")));
        }
        apply(&d.0).unwrap();
        assert_eq!((v().as_str(), state(&d.0)["yt-dlp"].as_str(), status(&d.0)["ready"].as_bool()), ("新", Some("2"), Some(false)));
        assert!(!dir.with_extension("old").exists() && !dir.with_extension("new").exists());
        assert!(swap(&dir).is_err(), "没有新版可换");
        assert_eq!(v(), "新", "换不上时原来的还在");
        save_state(&d.0, &json!({ "yt-dlp": "2", "ready": { "yt-dlp": "3" } })).unwrap();
        apply(&d.0).unwrap();
        assert_eq!((state(&d.0)["yt-dlp"].as_str(), status(&d.0)["ready"].as_bool()), (Some("2"), Some(false)), "新版的目录丢了：重下，不卡住");
    }

    #[test]
    fn youtube_and_link_resources_go_to_ytdlp() {
        assert_eq!(url_for("official.youtube", &json!({ "metadata": { "youtube.videoId": "jNQXAC9IVRw" } })).as_deref(), Some("https://www.youtube.com/watch?v=jNQXAC9IVRw"));
        assert!(url_for("official.youtube", &json!({ "metadata": { "youtube.videoId": "x/../y" } })).is_none());
        let tt = |id: &str, who: &str| url_for("nuttle.tiktok", &json!({ "metadata": { "tiktok.videoId": id, "tiktok.author": who } }));
        assert_eq!(tt("7682622732160257311", "andrew.d_ngle").as_deref(), Some("https://www.tiktok.com/@andrew.d_ngle/video/7682622732160257311"));
        assert!(tt("7682622732160257311", "a/../b").is_none());
        assert!(tt("12ab", "a").is_none());
        assert!(url_for("official.douyin", &json!({ "metadata": {} })).is_none());
        assert_eq!(url_for(LINK_PLUGIN, &json!({ "source": { "pageUrl": "https://vimeo.com/1" } })).as_deref(), Some("https://vimeo.com/1"));
    }

    #[test]
    fn explains_network_failures() {
        let e = readable("WARNING: x\nERROR: [youtube] abc: Unable to download webpage: <urlopen error [Errno 60] Operation timed out>");
        assert!(e.starts_with("无法连接该网站"), "{e}");
        assert_eq!(readable("ERROR: [generic] Unsupported URL: https://a.b/"), "这个网址暂不支持下载");
    }

    #[test]
    fn finds_douyin_video_id() {
        assert_eq!(douyin_id("https://www.douyin.com/jingxuan?modal_id=7689731341721564658").as_deref(), Some("7689731341721564658"));
        assert_eq!(douyin_id("https://www.douyin.com/video/7689731341721564658?x=1").as_deref(), Some("7689731341721564658"));
        assert_eq!(douyin_id("https://www.youtube.com/watch?v=abc&modal_id=7689731341721564658"), None);
    }
}
