//! 应用内更新：控制台经本机 HTTP 调（不放宽 IPC 权限）。到本包的服务器（service.rs）查最新版本，下载、校验签名后
//! 交给安装包静默覆盖安装，安装完由安装包重新打开囤囤鼠。发布方法
//! 自动下载更新（设置 update_auto，默认开）——后台查到新版本就下载到 <数据目录>/updates/，
//! 卡住自动续传；下好不装，等用户点「重启更新」或下次打开囤囤鼠时再装
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

static APP: OnceLock<AppHandle> = OnceLock::new();
static PENDING: Mutex<Option<Update>> = Mutex::new(None);
static GOT: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
static PAUSE: Mutex<Option<String>> = Mutex::new(None);
static MANUAL: AtomicBool = AtomicBool::new(false);

fn paused(version: &str) -> bool {
    PAUSE.lock().unwrap_or_else(|p| p.into_inner()).as_deref() == Some(version)
}

/// Download the checked version into the normal signed cache. There is no
/// install or restart path in this request, including after a resume.
pub async fn prepare_download(version: &str, pause: bool) -> Result<Value, (bool, String)> {
    if cfg!(debug_assertions) {
        return Err((true, "开发版不安装正式包 / Updates are disabled in development".into()));
    }
    let update = PENDING.lock().unwrap_or_else(|p| p.into_inner()).clone()
        .filter(|u| u.version == version)
        .ok_or_else(|| (true, "待更新版本已变化 / Check for updates again".to_owned()))?;
    MANUAL.store(true, Relaxed);
    if pause {
        *PAUSE.lock().unwrap_or_else(|p| p.into_inner()) = Some(version.to_owned());
        return Ok(json!({"paused":true}));
    }
    *PAUSE.lock().unwrap_or_else(|p| p.into_inner()) = None;
    match fetch(&update).await {
        Ok(_) => Ok(json!({"ready":true,"version":version})),
        Err(_) if paused(version) => Ok(json!({"paused":true})),
        Err(e) => Err((false, e)),
    }
}


pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

fn app() -> Result<&'static AppHandle, String> {
    APP.get().ok_or_else(|| "更新只在桌面应用里可用".to_string())
}

/// 查有没有新版本；有就记下来，等用户点「更新」
pub async fn check() -> Result<Value, String> {
    let app = app()?;
    let current = app.package_info().version.to_string();
    // 开发版：从源码编出来就是最新代码，不查更新——查了会提示「有新版本」，点了装上的是正式安装版
    if cfg!(debug_assertions) {
        return Ok(json!({ "available": false, "current": current, "dev": true, "auto": auto() }));
    }
    // 更新地址跟着本包的服务器走（service.rs）；tauri.conf.json 里那条只是海外包的同一个地址
    let endpoint = crate::service::url("/update/{{target}}-{{arch}}/{{current_version}}").parse().map_err(|e| format!("更新地址无效：{e}"))?;
    let found = app.updater_builder().endpoints(vec![endpoint]).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())?
        .check().await.map_err(|e| format!("检查更新失败：{e}"))?;
    let v = match &found {
        Some(u) => json!({ "available": true, "current": current, "version": u.version, "notes": u.body, "notes_en": u.raw_json["notes_en"], "date": u.date.map(|d| d.to_string()),
                          "ready": ready_file(&u.version).is_some_and(|f| f.exists()), "downloading": BUSY.load(Relaxed), "auto": auto() }),
        None => json!({ "available": false, "current": current, "auto": auto() }),
    };
    *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = found;
    Ok(v)
}

/// 下载进度（控制台轮询）
pub fn progress() -> Value {
    let paused_now = PAUSE.lock().unwrap_or_else(|p| p.into_inner()).is_some();
    json!({ "downloaded": GOT.load(Relaxed), "total": TOTAL.load(Relaxed), "downloading": BUSY.load(Relaxed), "paused": paused_now })
}

fn state() -> Option<crate::store::Shared> {
    APP.get()?.try_state::<crate::store::Shared>().map(|s| s.inner().clone())
}

/// 自动下载更新开着没有（默认开）
pub fn auto() -> bool {
    state().is_none_or(|s| crate::store::setting(&s.db(), "update_auto", "1") != "0")
}

pub fn set_auto(on: bool) -> Result<(), String> {
    let s = state().ok_or("更新只在桌面应用里可用")?;
    let r = crate::store::set_setting(&s.db(), "update_auto", if on { "1" } else { "0" });
    r.map_err(|e| e.to_string())
}

fn dir() -> Option<PathBuf> {
    Some(state()?.data.join("updates"))
}

/// 下好并校验过的更新包；`.part` 是没下完的
fn ready_file(version: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{version}.bin")))
}

/// 校验更新包签名（与更新插件同一把公钥，编译时取自 tauri.conf.json）。
/// ponytail: 只验签名，不比签名里写的版本号（插件的 install 也不比）；要防「新版本号配旧包」时再补
fn verify(data: &[u8], sig_b64: &str) -> Result<(), String> {
    use base64::Engine;
    let conf: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).map_err(|e| e.to_string())?;
    let dec = |b: &str| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok().and_then(|v| String::from_utf8(v).ok());
    let pk = dec(conf["plugins"]["updater"]["pubkey"].as_str().unwrap_or("")).ok_or("更新公钥无法读取")?;
    let pk = minisign_verify::PublicKey::decode(&pk).map_err(|e| format!("更新公钥无效：{e}"))?;
    let sig = minisign_verify::Signature::decode(&dec(sig_b64).ok_or("签名无法读取")?).map_err(|e| format!("签名无效：{e}"))?;
    pk.verify(data, &sig, true).map_err(|e| format!("更新包签名无效：{e}"))
}

/// 下载更新包：已下好就直接读；没下完从断开处续（官网 /download 支持 Range）。
/// 30 秒收不到数据算卡住，断开重连接着下——内测用户 5 小时只下了 5%，原来一卡就一直卡着。
/// 进度留在 .part 里，关掉再开也接着下。同时只有一路在下：自动下载进行中时点「更新」，等它下完
async fn fetch(u: &Update) -> Result<Vec<u8>, String> {
    while BUSY.swap(true, Relaxed) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            BUSY.store(false, Relaxed);
        }
    }
    let _done = Done;
    if paused(&u.version) { return Err("已暂停 / Paused".into()); }
    download_to(&dir().ok_or("更新只在桌面应用里可用")?, &u.version, u.download_url.as_str(), &u.signature).await
}

async fn download_to(d: &std::path::Path, version: &str, url: &str, sig: &str) -> Result<Vec<u8>, String> {
    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    let (done, part) = (d.join(format!("{version}.bin")), d.join(format!("{version}.part")));
    // 别的版本留下的包没用了
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        if e.path() != done && e.path() != part {
            std::fs::remove_file(e.path()).ok();
        }
    }
    if let Ok(b) = std::fs::read(&done) {
        if verify(&b, sig).is_ok() {
            GOT.store(b.len() as u64, Relaxed);
            TOTAL.store(b.len() as u64, Relaxed);
            return Ok(b);
        }
        std::fs::remove_file(&done).ok();
    }
    let c = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    let mut fails = 0u64;
    loop {
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if paused(version) { return Err("已暂停 / Paused".into()); }
        GOT.store(have, Relaxed);
        let mut rq = c.get(url).header("accept", "application/octet-stream");
        if have > 0 {
            rq = rq.header("range", format!("bytes={have}-"));
        }
        let mut finished = false;
        match rq.send().await {
            // 续传的起点已经是整包长度（上次其实下完了、还没改名）：从头再来
            Ok(r) if r.status().as_u16() == 416 => {
                std::fs::remove_file(&part).ok();
            }
            Ok(mut r) if r.status().is_success() => {
                let resume = r.status().as_u16() == 206;
                if !resume {
                    GOT.store(0, Relaxed);
                }
                TOTAL.store(r.content_length().unwrap_or(0) + if resume { have } else { 0 }, Relaxed);
                let mut f = std::fs::OpenOptions::new().create(true).write(true).append(resume).truncate(!resume).open(&part).map_err(|e| e.to_string())?;
                finished = loop {
                    if paused(version) { return Err("已暂停 / Paused".into()); }
                    match r.chunk().await {
                        Ok(Some(b)) => {
                            f.write_all(&b).map_err(|e| e.to_string())?;
                            GOT.fetch_add(b.len() as u64, Relaxed);
                            fails = 0;
                        }
                        Ok(None) => break true,
                        Err(_) => break false,
                    }
                };
            }
            Ok(r) => crate::elog!("[nuttle] 下载更新：服务返回 {}", r.status()),
            Err(e) => crate::elog!("[nuttle] 下载更新连接失败：{e}"),
        }
        if finished {
            break;
        }
        fails += 1;
        if fails >= 20 {
            return Err("网络不稳定，下载多次中断；已下载的部分保留，稍后自动继续".into());
        }
        for _ in 0..(5 * fails).min(60) {
            if paused(version) { return Err("已暂停 / Paused".into()); }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    let b = std::fs::read(&part).map_err(|e| e.to_string())?;
    if paused(version) { return Err("已暂停 / Paused".into()); }
    if let Err(e) = verify(&b, sig) {
        std::fs::remove_file(&part).ok();
        return Err(e);
    }
    std::fs::rename(&part, &done).map_err(|e| e.to_string())?;
    Ok(b)
}

/// 后台：启动 1 分钟后查一次，之后每 6 小时一次。上次已下好的新版本，这次打开就先装（用户自己关掉再打开 = 同意更新）；
/// 开着自动下载就把新版本下好放着，不装
pub fn spawn_auto() {
    if cfg!(debug_assertions) {
        return;
    }
    tauri::async_runtime::spawn(async {
        let mut first = true;
        loop {
            tokio::time::sleep(Duration::from_secs(if first { 60 } else { 6 * 3600 })).await;
            if let Ok(v) = check().await {
                let u = PENDING.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if let (true, Some(u)) = (v["available"] == true, u) {
                    if first && v["ready"] == true && !MANUAL.load(Relaxed) {
                        crate::slog!("[nuttle] 上次已下好 {}，启动时安装", u.version);
                        if let Err(e) = install().await {
                            crate::elog!("[nuttle] 启动时安装更新失败：{e}");
                        }
                    } else if auto() && v["ready"] != true && !paused(&u.version) {
                        match fetch(&u).await {
                            Ok(_) => crate::slog!("[nuttle] 新版本 {} 已在后台下好，等用户重启更新", u.version),
                            Err(e) => crate::elog!("[nuttle] 后台下载更新：{e}"),
                        }
                    }
                }
            }
            first = false;
        }
    });
}

#[cfg(test)]
#[tokio::test]
async fn developer_build_never_downloads_or_restarts() {
    if cfg!(debug_assertions) {
        for pause in [false, true] {
            assert!(prepare_download("9.9.9", pause).await.unwrap_err().0);
        }
    }
}

/// 版本说明：仓库根目录 CHANGELOG.md（英文界面用 CHANGELOG.en.md）编译时嵌入，离线也能看。「## 版本 · 日期」一节，「- 」一条
pub fn changelog() -> Value {
    json!({ "current": env!("CARGO_PKG_VERSION"), "versions": parse_changelog(include_str!("../../../CHANGELOG.md")), "versions_en": parse_changelog(include_str!("../../../CHANGELOG.en.md")) })
}

fn parse_changelog(s: &str) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for line in s.lines().map(str::trim_end) {
        if let Some(h) = line.strip_prefix("## ") {
            let (v, d) = h.split_once('·').unwrap_or((h, ""));
            out.push(json!({ "version": v.trim(), "date": d.trim(), "items": [] }));
        } else if let (Some(it), Some(v)) = (line.strip_prefix("- "), out.last_mut()) {
            if let Some(a) = v["items"].as_array_mut() {
                a.push(json!(it.trim()));
            }
        }
    }
    out
}

/// 下载并安装。Windows 上安装包接手后本进程直接退出，所以先把系统代理还原（否则安装那几秒浏览器上不了网）
pub async fn install() -> Result<(), String> {
    let app = app()?;
    *PAUSE.lock().unwrap_or_else(|p| p.into_inner()) = None;
    let update = PENDING.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("没有待安装的新版本，需先检查更新")?;
    let bytes = fetch(&update).await.map_err(|e| format!("下载更新失败：{e}"))?;
    if let Some(state) = app.try_state::<crate::store::Shared>() {
        let state = state.inner().clone();
        // 还原系统代理要起 reg.exe，放阻塞线程
        tokio::task::spawn_blocking(move || {
            crate::proxy::restore_if_ours(&state.db());
            // 界面跟着刷新：安装失败留在原版本时，不再显示「系统代理已开」而实际已停
            crate::proxy::refresh_system_status(&state);
        })
        .await
        .ok();
    }
    // 代理守护进程（powershell）在主进程结束后会起本 exe 做还原，先撤掉，免得安装时占着文件
    crate::proxy::disarm_guard();
    update.install(bytes).map_err(|e| format!("安装更新失败：{e}"))?;
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一节一个版本，标题前的说明与空行不算；仓库里那份必须有当前版本的一节（发版改了版本号就得写说明）
    #[test]
    fn changelog_sections_and_current_version() {
        let v = parse_changelog("# 更新说明\n- 这行在第一节之前，不算\n\n## 0.5.0 · 2026-11-01\n- 设置：版本说明\n- 修复 \n\n## 0.4.0\n- 平台页\n");
        assert_eq!(
            v,
            vec![
                json!({ "version": "0.5.0", "date": "2026-11-01", "items": ["设置：版本说明", "修复"] }),
                json!({ "version": "0.4.0", "date": "", "items": ["平台页"] })
            ]
        );
        let c = changelog();
        assert!(c["versions"].as_array().unwrap().iter().any(|x| x["version"] == c["current"]), "CHANGELOG.md 要有当前版本 {} 的一节", c["current"]);
        // 英文版逐条对应：版本、条数、每条的动作都一样，漏译一条就不过
        let shape = |k: &str| -> Vec<(String, Vec<String>)> {
            let act = |x: &Value| x.as_str().unwrap_or("").split(['：', ':']).next().unwrap_or("").replace("New", "新增").replace("Improved", "优化").replace("Fixed", "修复");
            c[k].as_array().unwrap().iter().map(|v| (v["version"].as_str().unwrap().into(), v["items"].as_array().unwrap().iter().map(act).collect())).collect()
        };
        assert_eq!(shape("versions"), shape("versions_en"), "CHANGELOG.en.md 与 CHANGELOG.md 对不上");
    }
}
