//! 使用统计（默认开、不弹窗，定不带安装编号）：按天汇总各功能用了几次，
//! 界面上没有开关；关掉走 `POST /api/usage {"enabled":false}`。计数三类：本机接口按路由模板（`GET /api/work`，不带参数和 id，api.rs 一处中间件）、
//! 页面打开（`page:wk`）、MCP 工具（`mcp:add_mapping`）。每天最多发一次已经过完的日子，报文只有版本、首次运行日期、
//! 每天的计数和「本周 / 本月第一次活跃」两个标记——不带安装编号、内容、标题、网址、账号。服务端按（首次运行日, 天）累加，
//! 日活、周活、留存照算。
//!
//! 心跳（推翻上面「不带安装编号」）：另发一份，每天最多一次，只有一个随机编号、本地日期、版本、平台，
//! 服务端按编号去重出日活 / 周活 / 留存 / 版本分布。编号单独生成，不是账号与反馈用的 install_id，也不随上面的计数一起发，
//! 所以统计端连不到账号。跟着同一个开关，关了就不发。
//!
//! （推翻上面「不随计数一起发」）：心跳多带 used（这天真的用了：浏览采到、检索、MCP）；
//! 使用统计也带上心跳编号，官网按设备记各功能次数（usage_dev），好看每台电脑用了什么。仍连不到账号与 install_id。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use chrono::Datelike;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::store::{self, Shared};

/// 服务地址；设置键 usage_endpoint 可覆盖（本地 wrangler dev 测试用，同账号、反馈；只能直接写库）
pub fn endpoint() -> String { crate::service::url("/api/v1/usage") }
pub fn ping() -> String { crate::service::url("/api/v1/ping") }
const KEY: &str = "usage_stats"; // "0" = 关；默认开
static ON: AtomicBool = AtomicBool::new(true);
// ponytail: 计数先攒在内存，每 10 分钟写一次库；直接退出最多丢最后 10 分钟，够看趋势
static PENDING: Mutex<Option<HashMap<(String, String), i64>>> = Mutex::new(None);

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

// 今天有没有真的用（有效活跃）：浏览时采到了数据、检索、MCP 调用。后台自己跑的（微信本机、邮箱、飞书、文件夹、多端同步）不算
static USED: Mutex<String> = Mutex::new(String::new());

/// 记下今天真的用了；下一次心跳（10 分钟内）带上
pub fn used() {
    let d = today();
    let mut g = USED.lock().unwrap_or_else(|p| p.into_inner());
    if *g != d {
        *g = d;
    }
}

fn used_today() -> bool {
    *USED.lock().unwrap_or_else(|p| p.into_inner()) == today()
}

/// 记一次（关着时什么都不做）
pub fn hit(key: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    if key.starts_with("mcp:") || key == "GET /api/find" {
        used();
    }
    let mut g = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    *g.get_or_insert_with(HashMap::new).entry((today(), key.to_string())).or_insert(0) += 1;
}

pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

/// 启动时按设置开关
pub fn load(db: &Connection) {
    ON.store(store::setting(db, KEY, "1") != "0", Ordering::Relaxed);
}

/// 关掉：不再计、不再发，还没发出的计数一起清掉
pub fn set(db: &Connection, on: bool) -> rusqlite::Result<()> {
    store::set_setting(db, KEY, if on { "1" } else { "0" })?;
    ON.store(on, Ordering::Relaxed);
    if !on {
        PENDING.lock().unwrap_or_else(|p| p.into_inner()).take();
        db.execute("DELETE FROM usage_counts", [])?;
    }
    Ok(())
}

/// 内存里的计数写进库
pub fn flush(db: &Connection) -> rusqlite::Result<()> {
    let m = PENDING.lock().unwrap_or_else(|p| p.into_inner()).take().unwrap_or_default();
    for ((day, key), n) in m {
        db.execute("INSERT INTO usage_counts (day, key, n) VALUES (?1, ?2, ?3) ON CONFLICT(day, key) DO UPDATE SET n = n + excluded.n", params![day, key, n])?;
    }
    Ok(())
}

/// 首次运行日期：第一次算出来就记下。老用户按库里最早进来的一条内容算，库是空的就是今天
fn first_run(db: &Connection) -> String {
    let v = store::setting(db, "first_run", "");
    if !v.is_empty() {
        return v;
    }
    let ts: Option<i64> = db.query_row("SELECT MIN(first_seen) FROM entities", [], |r| r.get(0)).ok().flatten();
    let d = ts
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(today);
    store::set_setting(db, "first_run", &d).ok();
    d
}

fn iso_week(day: &str) -> Option<(i32, u32)> {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok().map(|d| (d.iso_week().year(), d.iso_week().week()))
}

/// 要发的内容：今天以前、还没发过的日子（最多最近 31 天），按日期从早到晚。
/// week_first / month_first：这一天是不是这一周 / 这个月里第一次活跃（和上次发过的最后一天比）
pub fn payload(db: &Connection, today: &str) -> rusqlite::Result<Value> {
    let mut days: Vec<String> = db
        .prepare("SELECT DISTINCT day FROM usage_counts WHERE day < ?1 ORDER BY day DESC LIMIT 31")?
        .query_map([today], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    days.reverse();
    let mut last = store::setting(db, "usage_last_day", "");
    let mut out = vec![];
    for d in days {
        let counts: Map<String, Value> = db
            .prepare("SELECT key, n FROM usage_counts WHERE day = ?1 ORDER BY n DESC LIMIT 300")?
            .query_map([&d], |r| Ok((r.get::<_, String>(0)?, json!(r.get::<_, i64>(1)?))))?
            .collect::<Result<_, _>>()?;
        out.push(json!({ "day": d, "week_first": iso_week(&d) != iso_week(&last), "month_first": d.get(..7) != last.get(..7), "counts": counts }));
        last = d;
    }
    // id：心跳的随机编号，好按设备看用了哪些功能
    Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "first_run": first_run(db), "id": ping_id(db), "days": out }))
}

/// 开着、今天还没试过、有过完的日子才发；发成功才删、才记最后一天。发不出去明天再试
pub async fn maybe_send(app: &Shared) {
    let day = today();
    let d = day.clone();
    let body = store::with_db(app, move |db| {
        flush(db).ok();
        if !enabled() || store::setting(db, "usage_last_try", "") == d {
            return None;
        }
        // 开发版不往线上发（同查更新），免得自测混进统计；要测就配 usage_endpoint
        let url = store::setting(db, "usage_endpoint", &if cfg!(debug_assertions) { String::new() } else { endpoint() });
        if url.is_empty() {
            return None;
        }
        payload(db, &d).ok().filter(|p| p["days"].as_array().is_some_and(|a| !a.is_empty())).map(|p| (p, url))
    })
    .await;
    let Some((body, url)) = body else { return };
    let last = body["days"].as_array().and_then(|a| a.last()).and_then(|x| x["day"].as_str()).unwrap_or("").to_string();
    let req = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().ok().map(|c| c.post(&url).json(&body).send());
    let sent = match req {
        Some(f) => matches!(f.await, Ok(r) if r.status().is_success()),
        None => false,
    };
    store::with_db(app, move |db| {
        store::set_setting(db, "usage_last_try", &day).ok();
        if sent {
            store::set_setting(db, "usage_last_day", &last).ok();
            db.execute("DELETE FROM usage_counts WHERE day <= ?1", [&last]).ok();
        }
    })
    .await;
    if !sent {
        crate::elog!("[nuttle] 使用统计今天没发出去，明天再试");
    }
}

/// 心跳编号：第一次用时随机生成，与 install_id 无关
fn ping_id(db: &Connection) -> String {
    let id = store::setting(db, "ping_id", "");
    if !id.is_empty() {
        return id;
    }
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok();
    let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
    store::set_setting(db, "ping_id", &id).ok();
    id
}

fn ping_body(db: &Connection) -> Value {
    // day：本地日期，服务端按它记天（按 UTC 记，国内 23 点与次日 7 点两次启动落在同一天，少数一天）
    json!({ "id": ping_id(db), "day": today(), "used": used_today(), "version": env!("CARGO_PKG_VERSION"), "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH) })
}

/// 今天还没发成功就发一次；今天第一次真的用了再补发一次（带 used）；没发出去下一轮（10 分钟后）再试，失败一天只记一行日志
pub async fn maybe_ping(app: &Shared) {
    static LOGGED: Mutex<String> = Mutex::new(String::new());
    let day = today();
    let d = day.clone();
    let req = store::with_db(app, move |db| {
        let used_sent = store::setting(db, "ping_used", "") == d;
        if !enabled() || (store::setting(db, "ping_last", "") == d && (used_sent || !used_today())) {
            return None;
        }
        let url = store::setting(db, "ping_endpoint", &if cfg!(debug_assertions) { String::new() } else { ping() });
        (!url.is_empty()).then(|| (url, ping_body(db)))
    })
    .await;
    let Some((url, body)) = req else { return };
    let r = match reqwest::Client::builder().timeout(Duration::from_secs(15)).build() {
        Ok(c) => c.post(&url).json(&body).send().await.map_err(|e| e.to_string()).and_then(|r| r.error_for_status().map_err(|e| e.to_string())),
        Err(e) => Err(e.to_string()),
    };
    match r {
        Ok(_) => {
            let used = body["used"] == true;
            store::with_db(app, move |db| {
                store::set_setting(db, "ping_last", &day).ok();
                if used {
                    store::set_setting(db, "ping_used", &day).ok();
                }
            })
            .await;
        }
        Err(e) => {
            let mut g = LOGGED.lock().unwrap_or_else(|p| p.into_inner());
            if *g != day {
                crate::elog!("[nuttle] 心跳没发出去，过会儿再试：{e}");
                *g = day;
            }
        }
    }
}

/// 后台：启动 1 分钟后试一次，之后每 10 分钟写库并看要不要发
pub async fn run(app: Shared) {
    // 首次运行日期启动时就记下：新装的第一天计的数要落在这一天之后（服务端不收早于它的日子）
    store::with_db(&app, |db| {
        load(db);
        first_run(db);
        // 首日漏斗「装了」：每台只记一次；统计端以心跳编号为分母，这个只作对照
        if store::setting(db, "fn_install", "") != "1" && store::set_setting(db, "fn_install", "1").is_ok() && !crate::demo::on() {
            hit("f:install");
        }
    })
    .await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        maybe_ping(&app).await;
        maybe_send(&app).await;
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 有效活跃：检索 / MCP 算（「打开页面不算」没法断言：USED 是全局的，并行的入库测试也会置上）
    #[test]
    fn search_or_mcp_marks_used() {
        *USED.lock().unwrap() = String::new();
        hit("mcp:query_entities");
        assert!(used_today());
        *USED.lock().unwrap() = String::new();
        hit("GET /api/find");
        assert!(used_today());
    }

    #[test]
    fn payload_is_counts_only_and_flags_first_of_week_and_month() {
        let dir = std::env::temp_dir().join(format!("nuttle-usage-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        for (d, k, n) in [("2026-10-25", "GET /api/work", 3), ("2026-10-26", "page:wk", 2), ("2026-10-27", "mcp:add_mapping", 1), ("2026-11-02", "page:ov", 1)] {
            db.execute("INSERT INTO usage_counts (day, key, n) VALUES (?1, ?2, ?3)", params![d, k, n]).unwrap();
        }
        store::set_setting(&db, "usage_last_day", "2026-10-24").unwrap();
        let p = payload(&db, "2026-11-02").unwrap();
        let keys: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["days", "first_run", "id", "version"], "带心跳编号，没有安装编号");
        assert_eq!(p["id"], ping_id(&db), "是心跳的编号，不是 install_id");
        let days = p["days"].as_array().unwrap();
        assert_eq!(days.len(), 3, "今天的不发");
        assert_eq!(days[0]["counts"]["GET /api/work"], 3);
        // 10-24 是周六（第 43 周），10-25 周日也在第 43 周；10-26 周一进第 44 周；10-27 同周
        assert_eq!((days[0]["week_first"].as_bool(), days[1]["week_first"].as_bool(), days[2]["week_first"].as_bool()), (Some(false), Some(true), Some(false)));
        assert!(days.iter().all(|d| d["month_first"] == false), "都在 10 月，上次最后一天也在 10 月");
        drop(db);
        // 关掉：清空、不再计
        set(&app.db(), false).unwrap();
        hit("page:ov");
        assert_eq!(store::count(&app.db(), "SELECT COUNT(*) FROM usage_counts", []).unwrap(), 0);
        assert!(PENDING.lock().unwrap().as_ref().is_none_or(|m| m.is_empty()));
        set(&app.db(), true).unwrap();
    }

    #[test]
    fn ping_is_id_version_platform_only_and_not_install_id() {
        let dir = std::env::temp_dir().join(format!("nuttle-ping-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        let b = ping_body(&db);
        let keys: Vec<&str> = b.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["day", "id", "platform", "used", "version"]);
        let id = b["id"].as_str().unwrap();
        assert!(id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(ping_body(&db)["id"], id, "编号固定");
        assert_ne!(crate::feedback::install_id(&db), id, "不是账号 / 反馈用的那个");
    }
}
