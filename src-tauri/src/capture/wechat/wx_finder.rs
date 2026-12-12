//! 微信 4.2 视频号短视频回到网页播放。
//!
//! 微信按账号下发 `engineConfig.json`，`featureSwitch.handleFinder = true` 时视频号短视频改由本地 liteapp 原生播放，
//! 不再加载 channels.weixin.qq.com 的网页脚本，代理注入失效（只剩 report-perf 埋点）。改成 false、重开微信后回到网页，
//! 官方视频号插件与 nuttle.wechat-extra 照常采集（实测：改前一条没有，改后标题、作者、解密钥匙齐全）。
//! 依据：res-downloader #412 社区回复；作者表示新版不再适配。
//!
//! 时机：只在视频号平台卡片开着时——启动时一次 + 代理看到 channels.weixin.qq.com 请求时（60 秒内最多一次），
//! 微信下发新配置（目录 15→16）也能改回来。关着卡片不碰微信文件。
//! ponytail: 只处理 Windows 路径；Mac 的配置位置未核实，查到后在 config_files 里加。
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

use serde_json::Value;

use crate::store::Shared;

/// 所有账号、所有 liteapp 包、所有配置版本下的 engineConfig.json
fn config_files() -> Vec<PathBuf> {
    let Some(ad) = std::env::var_os("APPDATA") else { return vec![] };
    let users = PathBuf::from(ad).join("Tencent").join("xwechat").join("radium").join("users");
    let mut out = vec![];
    let dirs = |p: &PathBuf| std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>()).unwrap_or_default();
    for u in dirs(&users) {
        for pkg in dirs(&u.join("xworker").join("liteapp").join("local").join("packages")) {
            for ver in dirs(&pkg.join("engineConfig")) {
                let f = ver.join("dist").join("engineConfig.json");
                if f.is_file() {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// handleFinder 为 true 就改成 false；返回改了没有
fn fix_text(s: &str) -> Option<String> {
    let mut v: Value = serde_json::from_str(s).ok()?;
    let sw = v.get_mut("featureSwitch")?.get_mut("handleFinder")?;
    if sw != &Value::Bool(true) {
        return None;
    }
    *sw = Value::Bool(false);
    serde_json::to_string_pretty(&v).ok()
}

/// 扫一遍、该改的改掉；返回改了几个
fn fix_all() -> usize {
    let mut n = 0;
    for f in config_files() {
        let Ok(s) = std::fs::read_to_string(&f) else { continue };
        let Some(new) = fix_text(&s) else { continue };
        match std::fs::write(&f, new) {
            Ok(()) => {
                crate::slog!("[nuttle] 视频号：已把 {} 的 handleFinder 改成 false", f.display());
                n += 1;
            }
            Err(e) => crate::elog!("[nuttle] 视频号：改 {} 失败：{e}", f.display()),
        }
    }
    n
}

static LAST: AtomicI64 = AtomicI64::new(0);

/// 检查一次（60 秒内重复调用直接返回）。改了就弹一条系统通知：微信只在启动时读这个文件，下次重开才生效
/// （2026-12-12：微信重启时下发第 18 版配置、又打开了原生播放，囤囤鼠启动后才改回来，这一次重启里视频号采不到，用户不知道要再重开一次）
pub fn check(app: &Shared) {
    let now = chrono::Utc::now().timestamp();
    if now - LAST.load(Relaxed) < 60 {
        return;
    }
    LAST.store(now, Relaxed);
    // 只在视频号平台卡片开着（或视频号插件启用）时动微信的文件
    const HOST: &str = "channels.weixin.qq.com";
    let on = crate::store::enabled_hosts(&app.db()).map(|h| crate::store::platform_of(&h, HOST).is_some()).unwrap_or(false);
    if on || crate::plugins::wants_host(HOST) {
        if fix_all() > 0 {
            if let Err(e) = crate::win::notify("视频号采集需重启微信", "微信更新了视频号设置，已改回。完全退出微信再打开后，视频号可以照常采集。") {
                crate::elog!("[nuttle] 视频号：重启微信的通知没弹出来：{e}");
            }
        }
    }
}

#[test]
fn fix_text_flips_only_true() {
    let on = r#"{"featureSwitch":{"handleFinder":true,"handleFinderLive":false},"msgAppIdWhiteList":[]}"#;
    let v: Value = serde_json::from_str(&fix_text(on).unwrap()).unwrap();
    assert_eq!(v["featureSwitch"]["handleFinder"], false);
    assert_eq!(v["featureSwitch"]["handleFinderLive"], false);
    assert!(v["msgAppIdWhiteList"].is_array());
    assert!(fix_text(r#"{"featureSwitch":{"handleFinder":false}}"#).is_none());
    assert!(fix_text(r#"{"featureSwitch":{}}"#).is_none());
    assert!(fix_text("not json").is_none());
}
