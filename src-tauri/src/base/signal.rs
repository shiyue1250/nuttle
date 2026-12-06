//! 平台需求信号：用户同意后，每天最多一次把「开启了发现的网站主域名」与「已连接的平台」计数发给官网，
//! 用来决定下一个支持哪个平台（方案 v4 第六节）。只发域名级信息：不发路径、参数、内容、账号。默认不发，第一次打开「发现」时问一次。

use std::collections::BTreeSet;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, Shared};

pub fn endpoint() -> String { crate::service::url("/api/v1/signal") }

/// 两段式公共后缀：主域名要多取一段（example.com.cn → example.com.cn，不是 com.cn）
const TWO_LEVEL: &[&str] = &["com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "co.uk", "org.uk", "co.jp", "com.au", "com.br", "com.hk", "com.tw", "co.kr", "com.sg"];

/// 主域名：去掉 *. 前缀与端口，取最后两段（两段式后缀取三段）。IP 与 localhost 不报
pub fn registrable(host: &str) -> Option<String> {
    let h = host.trim().trim_start_matches("*.").split(':').next().unwrap_or("").to_ascii_lowercase();
    if h.is_empty() || h == "localhost" || h.parse::<std::net::IpAddr>().is_ok() || !h.contains('.') {
        return None;
    }
    let parts: Vec<&str> = h.split('.').filter(|p| !p.is_empty()).collect();
    let tail2 = parts[parts.len().saturating_sub(2)..].join(".");
    let n = if TWO_LEVEL.contains(&tail2.as_str()) { 3 } else { 2 };
    (parts.len() >= n).then(|| parts[parts.len() - n..].join("."))
}

/// 要发的内容（也是给用户预览的内容，二者一字不差）
pub fn payload(app: &Shared) -> Value {
    let db = app.db();
    let cat = crate::platforms::catalog(&db);
    // 平台清单里的平台包域名不算「发现」：那些是已经支持的
    let known: BTreeSet<String> = cat
        .iter()
        .flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default())
        .flat_map(|m| m["packs"].as_array().cloned().unwrap_or_default())
        .filter_map(|p| p.as_str().map(String::from))
        .flat_map(|pack| crate::registry::bundled_index()["packs"].as_array().cloned().unwrap_or_default().into_iter().filter(move |x| x["id"] == pack.as_str()))
        .flat_map(|x| x["hosts"].as_array().cloned().unwrap_or_default())
        .filter_map(|h| h.as_str().and_then(registrable))
        // 靠插件采集的平台（Reddit、X…）平台包里没有域名，要看插件声明的域名
        .chain(
            cat.iter()
                .flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default())
                .flat_map(|m| m["plugins"].as_array().cloned().unwrap_or_default())
                .filter_map(|p| p.as_str().map(String::from))
                .flat_map(|id| {
                    crate::plugins::bundled_plugins().into_iter().chain(crate::plugins::list(&app.data)).filter(move |x| x["id"] == id.as_str()).collect::<Vec<_>>()
                })
                .flat_map(|x| x["domains"].as_array().cloned().unwrap_or_default())
                .filter_map(|h| h.as_str().and_then(registrable)),
        )
        .collect();
    let discovered: BTreeSet<String> = store::platform_list(&db)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r.get("host").and_then(Value::as_str).and_then(registrable))
        .filter(|d| !known.contains(d))
        .take(50)
        .collect();
    drop(db);
    let connected: Vec<Value> = crate::platforms::list(app).unwrap_or_default().into_iter().filter(|p| p["installed"] == true).map(|p| p["id"].clone()).collect();
    json!({ "install_id": install_id(&app.db()), "discovered": discovered, "connected": connected, "app_version": env!("CARGO_PKG_VERSION") })
}

fn install_id(db: &Connection) -> String {
    // 与反馈共用同一个匿名安装 id（feedback.rs）：只用来按安装去重，与账号、设备无关
    let id = store::setting(db, "install_id", "");
    if !id.is_empty() {
        return id;
    }
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).ok();
    let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
    store::set_setting(db, "install_id", &id).ok();
    id
}

pub fn state(app: &Shared) -> Value {
    let db = app.db();
    let consent = store::setting(&db, "signal_consent", "");
    let last = store::setting(&db, "signal_last_sent", "");
    drop(db);
    json!({ "consent": consent, "last_sent": last, "endpoint": endpoint(), "payload": payload(app) })
}

pub fn set_consent(db: &Connection, yes: bool) -> rusqlite::Result<()> {
    store::set_setting(db, "signal_consent", if yes { "yes" } else { "no" })
}

/// 同意了、今天没发过才发；发不出去（官网还没上这个接口、断网）明天再试
pub async fn maybe_send(app: &Shared) {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let t2 = today.clone();
    if !store::with_db(app, move |db| store::setting(db, "signal_consent", "") == "yes" && store::setting(db, "signal_last_sent", "") != t2).await {
        return;
    }
    let a = app.clone();
    let Ok(body) = tokio::task::spawn_blocking(move || payload(&a)).await else { return };
    let ok = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
        .map(|c| c.post(endpoint()).json(&body).send());
    let sent = match ok {
        Some(f) => matches!(f.await, Ok(r) if r.status().is_success()),
        None => false,
    };
    // 不管成没成功都记今天：一天最多试一次，不反复打官网
    store::with_db(app, move |db| store::set_setting(db, "signal_last_sent", &today).ok()).await;
    if !sent {
        crate::elog!("[nuttle] 平台需求信号今天没发出去，明天再试");
    }
}

/// 后台：每小时看一次（同意了、今天没发过才真的发）
pub async fn run(app: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        maybe_send(&app).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrable_domain_only() {
        assert_eq!(registrable("*.weixin.qq.com").as_deref(), Some("qq.com"));
        assert_eq!(registrable("www.example.com.cn:8443").as_deref(), Some("example.com.cn"));
        assert_eq!(registrable("shop.example.co.uk").as_deref(), Some("example.co.uk"));
        assert_eq!(registrable("Feiyushuju.COM").as_deref(), Some("feiyushuju.com"));
        assert_eq!(registrable("localhost"), None);
        assert_eq!(registrable("127.0.0.1"), None);
        assert_eq!(registrable("intranet"), None);
    }

    #[test]
    fn payload_has_domains_only_and_skips_supported() {
        let dir = std::env::temp_dir().join(format!("nuttle-signal-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        app.db().execute("INSERT INTO platforms (host,label,enabled,created) VALUES ('shop.newsite.com','x',1,0), ('www.newsite.com','y',1,0), ('www.reddit.com','r',1,0)", []).unwrap();
        let p = payload(&app);
        let d: Vec<&str> = p["discovered"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(d, vec!["newsite.com"], "同一主域名只报一次；已支持平台的域名不报（平台包域名如 xiaohongshu.com，插件域名如 reddit.com）");
        assert_eq!(p["install_id"].as_str().unwrap().len(), 24);
        let keys: BTreeSet<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["app_version", "connected", "discovered", "install_id"].into_iter().collect(), "只有这四样");
        assert_eq!(state(&app)["consent"], "", "默认没问过");
    }
}
