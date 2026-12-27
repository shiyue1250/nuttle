//! 用户反馈：插件页每张平台卡上的「反馈」。
//! 先存本机 feedback 表，再 POST 到反馈服务器；服务器不通就留在本机，启动时和下次提交时重试。
//! 诊断信息只含版本、插件状态与最近报错、映射命中计数、各类数据条数——不含任何采集到的内容、网址参数或 cookie。
use crate::store::{self, Obj, Shared};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::time::Duration;

/// 服务器上线前就写好的默认地址；设置项 feedback_endpoint 可覆盖（测试 / 自建）
pub fn default_endpoint() -> String { crate::service::url("/api/v1/feedback") }
const TEXT_MAX: usize = 4000;
const CONTACT_MAX: usize = 200;

fn hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).ok();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 匿名安装 id：只用来让服务器把同一台机器的几条反馈归到一起，与账号、设备信息无关
pub(crate) fn install_id(db: &Connection) -> String {
    let id = store::setting(db, "install_id", "");
    if !id.is_empty() {
        return id;
    }
    let id = hex(12);
    store::set_setting(db, "install_id", &id).ok();
    id
}

/// 一个平台的诊断信息。packs / plugins 是插件页平台卡上列出的组件 id
pub fn diag(db: &Connection, platform: &str, packs: &[String], plugins: &[String]) -> Value {
    let cards: Vec<Value> = packs
        .iter()
        .flat_map(|p| {
            store::rows(db, "SELECT origin, version, hits, produced, last_hit, status FROM mappings WHERE origin LIKE ?1", [format!("market:{p}/%")])
                .unwrap_or_default()
        })
        .map(Value::Object)
        .collect();
    let plugs: Vec<Value> = crate::plugins::list(std::path::Path::new(""))
        .into_iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| plugins.iter().any(|x| x == id)))
        .map(|p| json!({ "id": p["id"], "version": p["version"], "enabled": p["enabled"], "paused": p["paused"], "errors": p["errors"] }))
        .collect();
    let counts: Vec<Value> = packs
        .iter()
        .flat_map(|p| store::rows(db, "SELECT platform, kind, COUNT(*) AS n FROM entities WHERE platform=?1 GROUP BY kind", [p]).unwrap_or_default())
        .map(Value::Object)
        .collect();
    json!({
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "ui_lang": store::setting(db, "ui_lang", ""),
        "paused": store::setting(db, "paused", "0") == "1",
        "platform": platform,
        "packs": packs,
        "cards": cards,
        "plugins": plugs,
        "entity_counts": counts,
    })
}

/// 整机健康：内测时，靠这些分清是没采到、没写进库，还是代理 / 扩展断了。
/// 只有时间、开关、错误原因与网站域名，不含采到的内容；反馈框勾「附带诊断」时先给用户看
pub fn health(app: &Shared) -> Value {
    let now = store::now();
    let ago = |t: i64| (t > 0).then(|| now - t);
    // 实际系统设置（别的软件可能把系统代理改走了），不是我们自己记的
    crate::proxy::refresh_system_status(app);
    let proxy = app.proxy.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let db = app.db();
    let set = |k: &str| store::setting(&db, k, "");
    // 最近 7 天各来源、各网站最后一次采到（走 ts 开头的索引，不读正文）
    let last = store::rows(
        &db,
        "SELECT source, host, MAX(ts) AS last, COUNT(*) AS n FROM raw WHERE ts > ?1 GROUP BY source, host ORDER BY last DESC LIMIT 30",
        [now - 7 * 86400],
    )
    .map(|rs| rs.into_iter().map(|mut r| {
        let t = r.get("last").and_then(Value::as_i64).unwrap_or(0);
        r.insert("ago_s".into(), json!(now - t));
        r.remove("last");
        Value::Object(r)
    }).collect::<Vec<_>>())
    .unwrap_or_default();
    let newest = db.query_row("SELECT MAX(ts) FROM raw", [], |r| r.get::<_, Option<i64>>(0)).ok().flatten().unwrap_or(0);
    // 库写得进去吗（磁盘满、文件被占、库损坏时这里报错）
    let db_write = store::set_setting(&db, "health_probe", &now.to_string()).err().map(|e| e.to_string());
    // 数据目录还能写 1 MB 吗（磁盘满）
    let probe = app.data.join(".health-probe");
    let disk = std::fs::write(&probe, vec![0u8; 1 << 20]).err().map(|e| e.to_string());
    std::fs::remove_file(&probe).ok();
    json!({
        "paused": set("paused") == "1",
        "proxy": { "running": proxy["running"], "system_on": proxy["system_on"], "system_wanted": set("proxy_system_want") == "1",
                   "cert_installed": proxy["cert_installed"], "error": proxy["error"], "guard": proxy["guard"],
                   "conns": hudsucker::tunnels::active_conns(), "fds": crate::netguard::fd_usage().map(|(u, l)| json!({ "used": u, "limit": l })) },
        "extension": { "version": app.ext_ver.lock().unwrap_or_else(|p| p.into_inner()).0.clone(), "config_ago_s": ago(app.last_config.load(std::sync::atomic::Ordering::Relaxed)),
                       "ingest_ago_s": ago(app.last_ingest.load(std::sync::atomic::Ordering::Relaxed)),
                       "scripts": app.ext_scripts.load(std::sync::atomic::Ordering::Relaxed), "error": app.ext_err.lock().unwrap_or_else(|p| p.into_inner()).clone() },
        "wechat_local": { "enabled": set("wechat_local_enabled") == "1", "key_saved": !set("wechat_local_key_saved").is_empty(),
                          "last_sync_ago_s": set("wechat_local_last_sync").parse::<i64>().ok().and_then(ago), "last_error": set("wechat_local_last_error") },
        "newest_raw_ago_s": ago(newest),
        "last_by_source": last,
        "db_write_error": db_write,
        "disk_write_error": disk,
    })
}

/// 存一条反馈，返回本机 id 与 uid
pub fn save(db: &Connection, body: &Value) -> Result<Value, String> {
    let s = |k: &str| body[k].as_str().unwrap_or("").trim().to_string();
    let (platform, kind, text) = (s("platform"), s("kind"), s("text"));
    if platform.is_empty() || platform.len() > 64 {
        return Err("缺少平台".into());
    }
    if !matches!(kind.as_str(), "request" | "problem") {
        return Err("类型只能是 request / problem".into());
    }
    if text.is_empty() {
        return Err("写点内容再提交".into());
    }
    let text: String = text.chars().take(TEXT_MAX).collect();
    let contact: String = s("contact").chars().take(CONTACT_MAX).collect();
    let diag = body["diag"].is_object().then(|| body["diag"].to_string());
    let uid = hex(16);
    db.execute(
        "INSERT INTO feedback (uid, created, platform, kind, text, contact, diag) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![uid, store::now(), platform, kind, text, (!contact.is_empty()).then_some(contact), diag],
    )
    .map_err(|e| format!("{DB_FAIL}{e}"))?;
    Ok(json!({ "id": db.last_insert_rowid(), "uid": uid }))
}

pub fn list(db: &Connection) -> Value {
    let items = store::rows(
        db,
        "SELECT id, created, platform, kind, text, status, attempts, last_error, sent_at, server_status, reply, replied_at, reply_seen FROM feedback ORDER BY id DESC LIMIT 50",
        [],
    )
    .unwrap_or_default();
    let pending: i64 = db.query_row("SELECT COUNT(*) FROM feedback WHERE status='pending'", [], |r| r.get(0)).unwrap_or(0);
    json!({ "items": items, "pending": pending, "unread": unread(db), "endpoint": store::setting(db, "feedback_endpoint", &default_endpoint()) })
}

/// 有回复、还没在囤囤鼠里看过的（首页「要你处理」）
pub fn unread(db: &Connection) -> i64 {
    db.query_row("SELECT COUNT(*) FROM feedback WHERE COALESCE(reply, '') <> '' AND reply_seen = 0", [], |r| r.get(0)).unwrap_or(0)
}

pub fn mark_seen(db: &Connection) {
    db.execute("UPDATE feedback SET reply_seen = 1 WHERE COALESCE(reply, '') <> ''", []).ok();
}

/// 取回已发出反馈的处理状态和回复：启动时一次、看「我提交过的反馈」时一次，不轮询。
/// 带上安装 id，服务器两个都对上才回；连不上就保留上次的
pub async fn sync_status(app: Shared) {
    let (endpoint, install, uids) = store::with_db(&app, |db| {
        let uids: Vec<String> = db
            .prepare("SELECT uid FROM feedback WHERE status='sent' ORDER BY id DESC LIMIT 50")
            .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        (store::setting(db, "feedback_endpoint", &default_endpoint()), install_id(db), uids)
    })
    .await;
    if uids.is_empty() {
        return;
    }
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(5)).build() else { return };
    let res = client.post(format!("{}/status", endpoint.trim_end_matches('/'))).json(&json!({ "install_id": install, "uids": uids })).send().await;
    let Ok(v) = (match res {
        Ok(r) if r.status().is_success() => r.json::<Value>().await,
        _ => return,
    }) else {
        return;
    };
    store::with_db(&app, move |db| {
        for it in v["items"].as_array().into_iter().flatten() {
            let reply = it["reply"].as_str().map(str::trim).filter(|r| !r.is_empty());
            // 回复变了才算新的（服务器改状态但没写回复，不打扰）
            db.execute(
                "UPDATE feedback SET reply_seen = CASE WHEN COALESCE(reply, '') = COALESCE(?2, '') THEN reply_seen ELSE 0 END,
                                     server_status = ?1, reply = ?2, replied_at = ?3 WHERE uid = ?4",
                params![it["status"].as_str(), reply, it["updated"].as_i64(), it["uid"].as_str()],
            )
            .ok();
        }
    })
    .await;
}

/// 存本机失败（库坏了、磁盘满——正是最需要反馈的时候）的前缀：这种情况不存，直接发一次
pub const DB_FAIL: &str = "反馈存本机失败：";

/// 不经本机库直接发一条；安装 id 也读不到时留空
pub async fn send_direct(app: Shared, body: Value) -> Value {
    let (endpoint, install) = store::with_db(&app, |db| (store::setting(db, "feedback_endpoint", &default_endpoint()), store::setting(db, "install_id", ""))).await;
    let mut r = Obj::new();
    for k in ["platform", "kind", "text", "contact"] {
        r.insert(k.into(), body[k].clone());
    }
    r.insert("uid".into(), json!(hex(16)));
    r.insert("created".into(), json!(store::now()));
    r.insert("diag".into(), json!(body["diag"].is_object().then(|| body["diag"].to_string())));
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(10)).build() else { return json!({ "sent": 0 }) };
    match client.post(&endpoint).header("content-type", "application/json").body(payload(&r, &install).to_string()).send().await {
        Ok(x) if x.status().is_success() => json!({ "sent": 1, "direct": true }),
        Ok(x) => json!({ "sent": 0, "error": format!("服务器返回 {}", x.status()) }),
        Err(e) => json!({ "sent": 0, "error": format!("无法连接反馈服务器：{e}") }),
    }
}

/// 发给服务器的一条（契约）
fn payload(r: &Obj, install: &str) -> Value {
    let diag: Value = r.get("diag").and_then(Value::as_str).and_then(|d| serde_json::from_str(d).ok()).unwrap_or(Value::Null);
    json!({
        "uid": r["uid"], "install_id": install, "created": r["created"], "platform": r["platform"], "kind": r["kind"],
        "text": r["text"], "contact": r.get("contact").cloned().unwrap_or(Value::Null), "diag": diag,
        "app_version": env!("CARGO_PKG_VERSION"),
    })
}

/// 把待发送的推出去；成功（2xx）记为 sent，失败记次数和原因留着下次再推。一次最多 20 条
pub async fn flush(app: Shared) -> Value {
    let (endpoint, install, rows) = store::with_db(&app, |db| {
        let rows = store::rows(db, "SELECT id, uid, created, platform, kind, text, contact, diag FROM feedback WHERE status='pending' ORDER BY id LIMIT 20", [])
            .unwrap_or_default();
        (store::setting(db, "feedback_endpoint", &default_endpoint()), install_id(db), rows)
    })
    .await;
    if rows.is_empty() {
        return json!({ "sent": 0, "pending": 0 });
    }
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(10)).build() else {
        return json!({ "sent": 0, "pending": rows.len() });
    };
    let mut sent = 0;
    for r in &rows {
        let res = client
            .post(&endpoint)
            .header("content-type", "application/json")
            .body(payload(r, &install).to_string())
            .send()
            .await;
        let err = match res {
            Ok(x) if x.status().is_success() => None,
            // 这条本身被拒（格式/过大）：重试也不会过，标成 failed 跳过，不能堵住后面的反馈
            Ok(x) if matches!(x.status().as_u16(), 400 | 413 | 422) => {
                let (why, id) = (format!("服务器拒收 {}", x.status()), r["id"].as_i64().unwrap_or(0));
                store::with_db(&app, move |db| db.execute("UPDATE feedback SET status='failed', attempts=attempts+1, last_error=?1 WHERE id=?2", params![why, id]).ok()).await;
                continue;
            }
            Ok(x) => Some(format!("服务器返回 {}", x.status())),
            Err(e) => Some(format!("无法连接反馈服务器：{e}")),
        };
        let id = r["id"].as_i64().unwrap_or(0);
        if err.is_none() {
            sent += 1;
        }
        let e2 = err.clone();
        store::with_db(&app, move |db| match &e2 {
            None => db.execute("UPDATE feedback SET status='sent', sent_at=?1, attempts=attempts+1, last_error=NULL WHERE id=?2", params![store::now(), id]).ok(),
            Some(e) => db.execute("UPDATE feedback SET attempts=attempts+1, last_error=?1 WHERE id=?2", params![e, id]).ok(),
        })
        .await;
        if err.is_some() {
            // 服务器不通时后面的也不用再试了，等下次
            crate::elog!("[nuttle] 反馈暂未发出（已存本机，稍后重试）：{}", err.unwrap_or_default());
            break;
        }
    }
    let pending: i64 = store::with_db(&app, |db| db.query_row("SELECT COUNT(*) FROM feedback WHERE status='pending'", [], |r| r.get(0)).unwrap_or(0)).await;
    json!({ "sent": sent, "pending": pending })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_valid_feedback_and_rejects_bad_input() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        assert!(save(&db, &json!({ "platform": "reddit", "kind": "request", "text": "  " })).is_err());
        assert!(save(&db, &json!({ "platform": "reddit", "kind": "spam", "text": "x" })).is_err());
        let r = save(&db, &json!({ "platform": "reddit", "kind": "request", "text": "也想要投票数", "diag": { "os": "windows" } })).unwrap();
        assert_eq!(r["uid"].as_str().unwrap().len(), 32);
        let l = list(&db);
        assert_eq!(l["pending"], json!(1));
        assert_eq!(l["items"][0]["text"], json!("也想要投票数"));
        let row = store::rows(&db, "SELECT uid, created, platform, kind, text, contact, diag FROM feedback", []).unwrap().remove(0);
        let p = payload(&row, "abc");
        assert_eq!(p["diag"]["os"], json!("windows"));
        assert_eq!(p["contact"], Value::Null);
        assert_eq!(install_id(&db), install_id(&db));
    }

    /// 取回处理状态与回复；看过之后不算新的，回复改了又算新的
    #[tokio::test]
    async fn syncs_status_and_replies() {
        use axum::{routing::post, Json, Router};
        use std::sync::{Arc, Mutex};
        let reply = Arc::new(Mutex::new("下个版本支持".to_string()));
        let r2 = reply.clone();
        let stub = Router::new().route("/fb/status", post(move |Json(b): Json<Value>| {
            let r = r2.lock().unwrap().clone();
            async move { Json(json!({ "items": b["uids"].as_array().unwrap().iter().map(|u| json!({ "uid": u, "status": "已回复", "reply": r, "updated": 100 })).collect::<Vec<_>>() })) }
        }));
        // 用 localhost：客户端会读 Windows 系统代理，「127.*」例外它不认（同推送的测试）
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-fb-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let _rm = store::TempDir(dir.clone());
        let app: Shared = Arc::new(store::open(dir).unwrap());
        {
            let db = app.db();
            store::set_setting(&db, "feedback_endpoint", &format!("http://localhost:{port}/fb")).unwrap();
            save(&db, &json!({ "platform": "reddit", "kind": "request", "text": "想要投票数" })).unwrap();
            save(&db, &json!({ "platform": "reddit", "kind": "problem", "text": "还没发出去的" })).unwrap();
            db.execute("UPDATE feedback SET status='sent' WHERE text='想要投票数'", []).unwrap();
        }
        sync_status(app.clone()).await;
        let l = list(&app.db());
        assert_eq!((l["unread"].as_i64(), l["items"][1]["reply"].as_str(), l["items"][1]["server_status"].as_str()), (Some(1), Some("下个版本支持"), Some("已回复")));
        assert_eq!(l["items"][0]["reply"], Value::Null, "没发出去的不问");
        mark_seen(&app.db());
        sync_status(app.clone()).await;
        assert_eq!(unread(&app.db()), 0, "同一条回复看过就不再算新的");
        *reply.lock().unwrap() = "已经上线".into();
        sync_status(app.clone()).await;
        assert_eq!(unread(&app.db()), 1, "回复改了又算新的");
    }
}
