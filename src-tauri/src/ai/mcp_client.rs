//! 外部 MCP 服务：填地址 + 令牌接入任意 MCP 服务，自动列出它的全部工具，不按服务写适配。
//! 囤囤鼠的 AI 按需调用（只读的直接调、会改动的先经人批准）；定时调用选定的「我的数据」类工具囤下来（自动囤，本文件末尾）。
//! 配置存 settings `mcp_servers`：`{<id>: {name, url, tools: [{name, title, desc, schema, read_only}], last: {at, ok, err}}}`；
//! 令牌只进系统凭据管理器。工具返回的文本按数据处理，不当指令。

use std::sync::Mutex;
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, ClientCapabilities, ClientInfo, Implementation};
use rmcp::transport::streamable_http_client::{StreamableHttpClientTransport, StreamableHttpClientTransportConfig};
use rmcp::ServiceExt;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::store;

const KEY: &str = "mcp_servers";

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn lock(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

fn all(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn put(db: &Connection, id: &str, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut m = all(db);
    let mut v = m.get(id).cloned().unwrap_or_else(|| json!({}));
    f(&mut v);
    m.insert(id.into(), v);
    store::set_setting(db, KEY, &Value::Object(m).to_string()).map_err(ie)
}

// 测试用另一个凭据名：测试里删服务会连令牌一起删，不能碰到本机真实的令牌（测试删掉过真实的 mcp:scys）
pub(crate) const SERVICE: &str = if cfg!(test) { "dev.nuttle.desktop.test" } else { "dev.nuttle.desktop" };

fn entry(id: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(SERVICE, &format!("mcp:{id}")).ok()
}

pub(crate) fn token(id: &str) -> String {
    entry(id).and_then(|e| e.get_password().ok()).unwrap_or_default()
}

pub(crate) fn set_token(id: &str, t: &str) -> Result<(), String> {
    entry(id).ok_or("系统凭据管理器不可用")?.set_password(t).map_err(ie)
}

/// 一个服务的配置（不存在给 Null）
pub(crate) fn server(db: &Connection, id: &str) -> Value {
    all(db).get(id).cloned().unwrap_or(Value::Null)
}

/// 改服务配置里的 `oauth`（见 mcp_oauth.rs）
pub(crate) fn put_oauth(db: &Connection, id: &str, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    if !all(db).contains_key(id) {
        return Err("该服务不存在".into());
    }
    put(db, id, |v| {
        if !v["oauth"].is_object() {
            v["oauth"] = json!({});
        }
        f(&mut v["oauth"]);
    })
}

/// 对方因为令牌拒绝了连接（rmcp 的报错文字里认）
fn auth_err(e: &str) -> bool {
    ["Auth required", "401", "Unauthorized", "invalid_token"].iter().any(|k| e.contains(k))
}

/// 界面：每个服务的名字、地址、有没有令牌、工具（只读的排前面）、上次连接结果
pub fn list(db: &Connection) -> Value {
    let items: Vec<Value> = all(db).into_iter().map(|(id, v)| {
        // need_auth：OAuth 续不上了，或令牌被对方拒绝——界面给「重新授权」
        let need = v["oauth"]["need"] == true || (v["last"]["ok"] == false && auth_err(v["last"]["err"].as_str().unwrap_or("")));
        json!({ "id": id, "name": v["name"], "url": v["url"], "has_token": !token(&id).is_empty(), "oauth": crate::mcp_oauth::is_oauth(&v), "need_auth": need,
            "tools": v["tools"], "last": v["last"], "collect": v["collect"] })
    }).collect();
    json!({ "items": items })
}

/// 用名字（或域名）生成 id：小写字母数字与连字符
fn slug(name: &str, url: &str) -> String {
    let base = if name.trim().is_empty() { url.split("//").nth(1).unwrap_or(url).split('/').next().unwrap_or("") } else { name };
    let s: String = base.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { format!("mcp-{}", store::now()) } else { s.chars().take(32).collect() }
}

/// 新增或修改：{id?, name, url, token?}。token 空串 = 不改，"-" = 删；粘了整段「Bearer xxx」也认
pub fn save(db: &Connection, b: &Value) -> Result<String, String> {
    let url = b["url"].as_str().unwrap_or("").trim().to_string();
    let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
    if !(url.starts_with("https://") || local) {
        return Err("地址要以 https:// 开头".into());
    }
    let name = b["name"].as_str().unwrap_or("").trim().to_string();
    // 新增（不带 id）时名字撞了已有服务就加后缀，不静默覆盖原服务的地址
    let id = match b["id"].as_str().filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => {
            let base = slug(&name, &url);
            let have = all(db);
            (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|k| !have.contains_key(k)).unwrap_or(base)
        }
    };
    put(db, &id, |v| {
        v["name"] = json!(if name.is_empty() { id.clone() } else { name.clone() });
        v["url"] = json!(url);
    })?;
    match b["token"].as_str().map(str::trim) {
        Some("-") => { entry(&id).map(|e| e.delete_credential()); }
        Some(t) if !t.is_empty() => {
            let t = t.strip_prefix("Bearer ").or_else(|| t.strip_prefix("bearer ")).unwrap_or(t).trim();
            set_token(&id, t)?;
            // 手填了令牌就改回令牌方式：OAuth 的续期令牌和配置一并清掉，免得之后拿旧续期令牌覆盖手填的
            crate::mcp_oauth::forget(&id);
            put(db, &id, |v| { v.as_object_mut().map(|o| o.remove("oauth")); })?;
        }
        _ => {}
    }
    Ok(id)
}

pub fn remove(db: &Connection, id: &str) -> Result<(), String> {
    let mut m = all(db);
    m.remove(id);
    entry(id).map(|e| e.delete_credential());
    crate::mcp_oauth::forget(id);
    store::set_setting(db, KEY, &Value::Object(m).to_string()).map_err(ie)
}

type Client = rmcp::service::RunningService<rmcp::RoleClient, ClientInfo>;

async fn connect(url: &str, tok: &str) -> Result<Client, String> {
    let mut cfg = StreamableHttpClientTransportConfig::with_uri(url.to_string());
    if !tok.is_empty() {
        cfg = cfg.auth_header(tok.to_string());
    }
    let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(90)).build().map_err(ie)?;
    let t = StreamableHttpClientTransport::with_client(http, cfg);
    // 对方看到的客户端名：囤囤鼠自己的服务据此把操作记成 agent:nuttle-bot（AI 权限、申请记录里显示）
    let me = ClientInfo::new(ClientCapabilities::default(), Implementation::new("nuttle-bot", env!("CARGO_PKG_VERSION")));
    tokio::time::timeout(Duration::from_secs(30), me.serve(t)).await.map_err(|_| "连接超时".to_string())?.map_err(|e| format!("无法连接：{e}"))
}

/// 囤囤鼠自己的 MCP 服务也当一个服务（id = nuttle）：Bot 用同一套客户端调本机数据与外部服务，本机那边的 AI 权限照常生效
pub const SELF_ID: &str = "nuttle";

fn target(db: &Mutex<Connection>, id: &str) -> Result<String, String> {
    if id == SELF_ID {
        return Ok(format!("http://{}/mcp", crate::ADDR));
    }
    let m = all(&lock(db));
    m.get(id).and_then(|v| v["url"].as_str()).map(String::from).ok_or_else(|| "该服务不存在".to_string())
}

/// 本机服务的工具清单（每次运行取一次）
pub async fn self_tools() -> Result<Vec<Value>, String> {
    static T: tokio::sync::OnceCell<Vec<Value>> = tokio::sync::OnceCell::const_new();
    T.get_or_try_init(|| async {
        let c = connect(&format!("http://{}/mcp", crate::ADDR), "").await?;
        let tools = c.list_all_tools().await.map_err(ie);
        let _ = c.cancel().await;
        // external_service 是给外部 agent 的口子：Bot 自己直接带着外部服务的工具（按只读 / 改动分别过闸门），不从这里再绕一遍
        Ok(tools?.into_iter().filter(|t| !["external_service", "get_memory", "suggest_memory", "get_skill", "delegate"].contains(&&*t.name)).map(|t| json!({ "name": t.name, "desc": t.description, "schema": t.input_schema.as_ref(), "read_only": true })).collect())
    }).await.cloned()
}

/// 外部服务的工具清单（refresh 时存下的）：[(id, 名字, 工具们)]
pub fn external(db: &Connection) -> Vec<(String, String, Vec<Value>)> {
    all(db).into_iter().map(|(id, v)| {
        let name = v["name"].as_str().unwrap_or(&id).to_string();
        (id, name, v["tools"].as_array().cloned().unwrap_or_default())
    }).collect()
}

/// 只读判断：服务标了（readOnlyHint）以服务为准；没标按工具名拆成词判断——有改动类动词（add / like / submit / set / start…）算会改动，
/// 否则有读取类词（list / search / detail / get / page / toc…）算只读，都没有的当会改动（宁可多问一次）。
/// 生财 58 个工具一个都没标（实测），不兜底就全要批准
fn read_only_by_name(name: &str) -> bool {
    const WRITE: &[&str] = &["add", "like", "submit", "supplement", "set", "start", "report", "install", "create", "update", "delete", "remove", "send", "post", "publish", "follow", "coin", "pay", "buy", "favorite", "write", "edit", "upload", "invite", "join"];
    const READ: &[&str] = &["list", "get", "search", "query", "read", "fetch", "detail", "page", "toc", "history", "find", "lookup", "view", "count", "stat", "stats", "info", "menu", "section"];
    let mut words = vec![];
    let mut w = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() || !c.is_ascii_alphanumeric() {
            if !w.is_empty() { words.push(std::mem::take(&mut w)); }
        }
        if c.is_ascii_alphanumeric() { w.push(c.to_ascii_lowercase()); }
    }
    if !w.is_empty() { words.push(w); }
    !words.iter().any(|w| WRITE.contains(&w.as_str())) && words.iter().any(|w| READ.contains(&w.as_str()))
}

/// 连上一个外部服务：OAuth 的先按需续期；对方说令牌无效时强制续一次再连，还不行就标记要重新授权
async fn open(db: &Mutex<Connection>, id: &str, url: &str) -> Result<Client, String> {
    if id == SELF_ID {
        return connect(url, "").await;
    }
    let tok = crate::mcp_oauth::bearer(db, id).await?;
    match connect(url, &tok).await {
        Err(e) if auth_err(&e) && crate::mcp_oauth::is_oauth(&server(&lock(db), id)) => {
            crate::mcp_oauth::renew(db, id, true).await?;
            match connect(url, &token(id)).await {
                Err(e) if auth_err(&e) => Err(crate::mcp_oauth::mark_need(db, id)),
                r => r,
            }
        }
        r => r,
    }
}

/// 连上、取全部工具存下来；ro_by 说明只读是谁判的（service / name），界面上标出来
pub async fn refresh(db: &Mutex<Connection>, id: &str) -> Result<Value, String> {
    let url = target(db, id)?;
    let r = async {
        let c = open(db, id, &url).await?;
        let tools = c.list_all_tools().await.map_err(ie);
        let _ = c.cancel().await;
        tools
    }.await;
    let now = store::now();
    let db = lock(db);
    match r {
        Ok(tools) => {
            let mut list: Vec<Value> = tools.into_iter().map(|t| {
                let hint = t.annotations.as_ref().and_then(|a| a.read_only_hint);
                let ro = hint.unwrap_or_else(|| read_only_by_name(&t.name));
                json!({ "name": t.name, "title": t.title, "desc": t.description, "schema": t.input_schema.as_ref(), "read_only": ro, "ro_by": if hint.is_some() { "service" } else { "name" } })
            }).collect();
            list.sort_by_key(|t| t["read_only"] != true);
            let n = list.len();
            put(&db, id, |v| { v["tools"] = json!(list); v["last"] = json!({ "at": now, "ok": true }); })?;
            Ok(json!({ "tools": n }))
        }
        Err(e) => {
            put(&db, id, |v| v["last"] = json!({ "at": now, "ok": false, "err": e }))?;
            Err(e)
        }
    }
}

/// 调一个工具：返回 {text, data, error}。text 是各段文字拼起来，data 是结构化结果（有的话）
pub async fn call(db: &Mutex<Connection>, id: &str, tool: &str, args: Value) -> Result<Value, String> {
    // 对方限流（如生财有术 MCP_RATE_LIMITED … retryAfterSeconds=1）：按它说的等一会儿再调，最多 3 次，单次最多等 30 秒；
    // 之前直接当失败，定时任务就「没做成」
    let mut tries = 0;
    loop {
        let r = call_once(db, id, tool, args.clone()).await;
        let wait = match &r {
            Ok(v) if v["error"] == true => retry_after(v["text"].as_str().unwrap_or("")),
            Err(e) => retry_after(e),
            _ => None,
        };
        match wait {
            Some(s) if tries < 3 => {
                tries += 1;
                tokio::time::sleep(Duration::from_secs(s.clamp(1, 30))).await;
            }
            _ => return r,
        }
    }
}

/// 限流回复里要等几秒：认 `MCP_RATE_LIMITED` 和 `retryAfterSeconds=N`；不是限流返回 None
fn retry_after(text: &str) -> Option<u64> {
    if !text.contains("RATE_LIMITED") {
        return None;
    }
    let n = text.split("retryAfterSeconds=").nth(1).map(|t| t.chars().take_while(|c| c.is_ascii_digit()).collect::<String>());
    Some(n.and_then(|n| n.parse().ok()).unwrap_or(1))
}

async fn call_once(db: &Mutex<Connection>, id: &str, tool: &str, args: Value) -> Result<Value, String> {
    let url = target(db, id)?;
    let c = open(db, id, &url).await?;
    let mut p = CallToolRequestParams::new(tool.to_string());
    if let Value::Object(a) = args {
        p = p.with_arguments(a);
    }
    let r = tokio::time::timeout(Duration::from_secs(120), c.call_tool(p)).await.map_err(|_| "调用超时".to_string()).and_then(|r| r.map_err(ie));
    let _ = c.cancel().await;
    let v = serde_json::to_value(r?).map_err(ie)?;
    let text: Vec<&str> = v["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
    Ok(json!({ "text": text.join("\n"), "data": v["structuredContent"], "error": v["isError"] == true }))
}

// ── 自动囤（并入 22-A）：选定的只读工具按间隔调用，结果按 mcp://<服务>/<工具> 存进原始记录，
//    有映射卡的（如生财有术「我看过的帖子」）在素材库里成为内容。配置在服务的 `collect`：{<工具>: {every: 小时, last: {at, ok, err, n}}} ──

/// 间隔只给几档：1 / 6 / 24 小时（0 = 关）
pub const EVERY: [i64; 3] = [1, 6, 24];

/// 开 / 关一个工具的自动囤。只收只读工具（会改动数据的不能定时调）
pub fn set_collect(db: &Connection, id: &str, tool: &str, every: i64) -> Result<Value, String> {
    let v = all(db).get(id).cloned().ok_or("该服务不存在")?;
    let t = v["tools"].as_array().into_iter().flatten().find(|t| t["name"] == tool).ok_or("该服务不提供此工具，请重新连接")?;
    if t["read_only"] != true {
        return Err("只有只读的工具能自动囤".into());
    }
    if every != 0 && !EVERY.contains(&every) {
        return Err("间隔只能是 1、6 或 24 小时".into());
    }
    put(db, id, |v| {
        if !v["collect"].is_object() {
            v["collect"] = json!({});
        }
        if every == 0 {
            v["collect"].as_object_mut().map(|m| m.remove(tool));
        } else {
            let last = v["collect"][tool]["last"].clone();
            v["collect"][tool] = json!({ "every": every, "last": last });
        }
    })?;
    Ok(list(db))
}

/// 刚开的：让后台下一分钟就取一次
pub fn mark_due(db: &Connection, id: &str, tool: &str) -> Result<(), String> {
    put(db, id, |v| {
        if v["collect"][tool].is_object() {
            v["collect"][tool]["last"]["at"] = json!(0);
        }
    })
}

/// 默认参数：工具的参数里有翻页大小（pageSize / limit / size / count）就取 20 条，其余不填
fn default_args(schema: &Value) -> Value {
    let mut a = serde_json::Map::new();
    for k in ["pageSize", "page_size", "limit", "size", "count"] {
        if schema["properties"][k].is_object() {
            a.insert(k.into(), json!(20));
            break;
        }
    }
    Value::Object(a)
}

/// 到点的调用：[(服务, 工具, 参数)]
fn due(db: &Connection, now: i64) -> Vec<(String, String, Value)> {
    let mut out = vec![];
    for (id, v) in all(db) {
        for (tool, c) in v["collect"].as_object().into_iter().flatten() {
            // 上次没成的每小时再试，不等到下一天
            let every = c["every"].as_i64().unwrap_or(0).min(if c["last"]["ok"] == false { 1 } else { i64::MAX });
            if every > 0 && now - c["last"]["at"].as_i64().unwrap_or(0) >= every * 3600 {
                let schema = v["tools"].as_array().into_iter().flatten().find(|t| t["name"] == tool.as_str()).map(|t| t["schema"].clone()).unwrap_or(Value::Null);
                out.push((id.clone(), tool.clone(), default_args(&schema)));
            }
        }
    }
    out
}

/// 自动囤停了的外部服务（顶栏「N 待重连」用）：一个服务列一次
pub fn down(db: &Connection) -> Vec<Value> {
    let one = |(id, v): (String, Value)| {
        let mut x = v["collect"].as_object()?.values().find_map(|c| store::stuck("mcp", &c["last"]))?;
        (x["id"], x["name"]) = (json!(id), v["name"].clone());
        Some(x)
    };
    all(db).into_iter().filter_map(one).collect()
}

/// 调一次、存进原始记录；返回这次拿到几条（结果里第一个数组的长度，认不出就 1）
pub async fn collect_once(app: &crate::store::Shared, id: &str, tool: &str, args: Value) -> Result<usize, String> {
    let r = call(&app.db, id, tool, args).await?;
    if r["error"] == true {
        return Err(r["text"].as_str().unwrap_or("服务返回错误").chars().take(200).collect());
    }
    let body = if r["data"].is_null() { json!(r["text"]) } else { r["data"].clone() };
    let n = body.as_object().and_then(|o| o.values().find_map(|x| x.as_array().map(Vec::len))).unwrap_or(1);
    let rec = json!({ "url": format!("mcp://{id}/{tool}"), "source": "mcp", "body": body });
    store::ingest_rows(&app.db(), &[rec]).map_err(ie)?;
    Ok(n)
}

/// 后台：启动 2 分钟后起，每分钟看一次哪些到点了；一次只调一个，调完记下结果（失败也记，下个间隔再试）
pub async fn run_collect(app: crate::store::Shared) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        let jobs = due(&app.db(), store::now());
        for (id, tool, args) in jobs {
            let r = collect_once(&app, &id, &tool, args).await;
            let at = store::now();
            let mut last = match &r {
                Ok(n) => json!({ "at": at, "ok": true, "n": n }),
                Err(e) => json!({ "at": at, "ok": false, "err": e }),
            };
            if let Err(e) = &r {
                crate::elog!("[nuttle] 自动囤 {id}/{tool} 没成：{e}");
            }
            let _ = put(&app.db(), &id, |v| {
                if v["collect"][tool.as_str()].is_object() {
                    let c = &mut v["collect"][tool.as_str()];
                    store::keep_since(&c["last"], &mut last);
                    c["last"] = last;
                }
            });
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_wait() {
        // 对方限流时的真实报错原文
        assert_eq!(retry_after("scys 返回错误：MCP_RATE_LIMITED: dimension=TOOL_GLOBAL, retryAfterSeconds=1, toolName=searchTopic"), Some(1));
        assert_eq!(retry_after("MCP_RATE_LIMITED: retryAfterSeconds=12, x"), Some(12));
        assert_eq!(retry_after("MCP_RATE_LIMITED"), Some(1));
        assert_eq!(retry_after("授权已过期，请重新授权"), None);
    }

    #[test]
    fn collect_only_read_tools_and_runs_when_due() {
        let dir = std::env::temp_dir().join(format!("nuttle-mcpcol-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        save(&db, &json!({ "name": "scys", "url": "https://mcp.scys.com/x" })).unwrap();
        put(&db, "scys", |v| v["tools"] = json!([
            { "name": "listMyTopicFootprints", "read_only": true, "schema": { "properties": { "pageSize": {}, "page": {} } } },
            { "name": "addFavorite", "read_only": false, "schema": {} }
        ])).unwrap();
        assert!(set_collect(&db, "scys", "addFavorite", 6).is_err(), "会改动的不能定时调");
        assert!(set_collect(&db, "scys", "listMyTopicFootprints", 5).is_err(), "间隔只有三档");
        set_collect(&db, "scys", "listMyTopicFootprints", 6).unwrap();
        let d = due(&db, 100_000);
        assert_eq!(d, [("scys".to_string(), "listMyTopicFootprints".to_string(), json!({ "pageSize": 20 }))]);
        put(&db, "scys", |v| v["collect"]["listMyTopicFootprints"]["last"] = json!({ "at": 100_000, "ok": true })).unwrap();
        assert!(due(&db, 100_000 + 3600).is_empty(), "6 小时内不再调");
        assert_eq!(due(&db, 100_000 + 6 * 3600).len(), 1);
        set_collect(&db, "scys", "listMyTopicFootprints", 0).unwrap();
        assert!(due(&db, 99_999_999).is_empty());
        remove(&db, "scys").unwrap();
    }

    #[test]
    fn save_validates_url_and_slugs_name() {
        let dir = std::env::temp_dir().join(format!("nuttle-mcpc-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        assert!(save(&db, &json!({ "url": "ftp://x" })).is_err());
        assert_eq!(save(&db, &json!({ "name": "生财 有术 SCYS", "url": "https://mcp.scys.com/shengcai-web/mcp" })).unwrap(), "scys");
        assert_eq!(save(&db, &json!({ "url": "https://mcp.example.com/mcp" })).unwrap(), "mcp-example-com");
        assert_eq!(list(&db)["items"].as_array().unwrap().len(), 2);
        assert_eq!(save(&db, &json!({ "name": "生财 有术 SCYS", "url": "https://other.example.com/mcp" })).unwrap(), "scys-2", "重名不覆盖");
        assert_eq!(all(&db)["scys"]["url"], "https://mcp.scys.com/shengcai-web/mcp");
        remove(&db, "scys-2").unwrap();
        remove(&db, "scys").unwrap();
        for n in ["listMyTopicFootprints", "co-creation__getFeedback", "searchTopic", "contentSearch", "topicDetail", "activityManualToc", "qaHistoryList", "pageTopicComment", "tokenrank__queryMyTokenrank"] {
            assert!(read_only_by_name(n), "{n}");
        }
        for n in ["addCoinToTopic", "topicLike", "tokenrank__setFollowStatus", "startAiYiRenChat", "addFavorite", "co-creation__submitFeedback", "skillhubReportInstalled", "doSomething"] {
            assert!(!read_only_by_name(n), "{n}");
        }
        assert_eq!(list(&db)["items"].as_array().unwrap().len(), 1);
    }

    /// 真实服务（手动跑）：NUTTLE_TEST_MCP_URL / NUTTLE_TEST_MCP_TOKEN
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_lists_and_calls() {
        let (Ok(url), Ok(tok)) = (std::env::var("NUTTLE_TEST_MCP_URL"), std::env::var("NUTTLE_TEST_MCP_TOKEN")) else { return };
        let c = connect(&url, tok.trim_start_matches("Bearer ")).await.unwrap();
        let tools = c.list_all_tools().await.unwrap();
        let ro = tools.iter().filter(|t| t.annotations.as_ref().and_then(|a| a.read_only_hint) == Some(true)).count();
        println!("工具 {} 个，标了只读 {ro} 个", tools.len());
        let r = c.call_tool(CallToolRequestParams::new("listMyTopicFootprints").with_arguments(json!({ "pageSize": 1 }).as_object().unwrap().clone())).await.unwrap();
        println!("调用成功：{} 段内容", r.content.len());
        let _ = c.cancel().await;
    }
}
