//! 云端 AI 的本地数据中继：云端的 AI（Grok Bot、云端 Claude…）够不着你电脑上的囤囤鼠，
//! 打开后囤囤鼠主动连到官网的中继（WebSocket 长连接），云端 AI 访问 `https://nuttle.dev/relay/<编号>/mcp` + 密钥，
//! 请求在程序里直接交给云端 AI 专用的那套 MCP 会话（调用方定死为云端 AI，按它的档位判权限），回复再转回去。
//! 中继只转发不存；传输中经过官网服务器。
//! 编号在设置里，密钥在系统凭据管理器；换一把就让旧地址失效。默认关；演示模式不连。
//! 两把密钥：应用连中继用自己的一把（只在本机），交给云端 AI 的是另一把——拿着 AI 那把的人顶不掉应用、冒充不了本机。
//! 关掉、换一把即刻断开（不等下一次心跳）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rusqlite::Connection;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

use sha2::{Digest, Sha256};

use rmcp::transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService};

use crate::mcp::McpServer;
use crate::store::{self, Shared};

/// 云端 AI 专用的 MCP：和本机 /mcp 各用一套会话（这边建的会话那边用不了），调用方定死为云端 AI 的某一把密钥。
/// 每把密钥一套，在 run 里留着，中继断开重连时会话还在
pub(crate) type CloudMcp = StreamableHttpService<McpServer, LocalSessionManager>;
type Mcps = std::sync::Arc<Mutex<std::collections::HashMap<String, CloudMcp>>>;

fn cloud_mcp(app: &Shared, client: &str) -> CloudMcp {
    let (a, c) = (app.clone(), client.to_string());
    StreamableHttpService::new(move || Ok(McpServer::for_cloud(a.clone(), &c)), LocalSessionManager::default().into(), StreamableHttpServerConfig::default())
}

/// 设备互访（devlink.rs）：来访的那台电脑一套，调用方定死为它
pub(crate) fn device_mcp(app: &Shared, install: &str) -> CloudMcp {
    let (a, c) = (app.clone(), install.to_string());
    StreamableHttpService::new(move || Ok(McpServer::for_device(a.clone(), &c)), LocalSessionManager::default().into(), StreamableHttpServerConfig::default())
}

/// 在程序里对一套 MCP 会话调一次工具（设备互访用）：初始化 → 已初始化 → 调用 → 关掉会话；回工具结果（CallToolResult 的 JSON）
pub(crate) async fn call_once(mcp: &CloudMcp, tool: &str, args: Value) -> Value {
    let hdr = json!({ "content-type": "application/json", "accept": "application/json, text/event-stream" });
    let post = |h: &Value, body: Value| json!({ "id": 0, "method": "POST", "headers": h, "body": body.to_string() });
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "nuttle-device", "version": "1" } } });
    let r = forward(mcp, &post(&hdr, init)).await;
    let Some(sid) = r["headers"]["mcp-session-id"].as_str().map(String::from) else {
        return json!({ "content": [{ "type": "text", "text": "该电脑的 MCP 未启动" }], "isError": true });
    };
    let mut h = hdr.clone();
    h["mcp-session-id"] = json!(sid);
    forward(mcp, &post(&h, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))).await;
    let r = forward(mcp, &post(&h, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": tool, "arguments": args } }))).await;
    forward(mcp, &json!({ "id": 0, "method": "DELETE", "headers": h, "body": "" })).await;
    let body = r["body"].as_str().unwrap_or("");
    let v: Value = body.lines().filter_map(|l| l.strip_prefix("data: ")).find_map(|l| serde_json::from_str(l).ok()).or_else(|| serde_json::from_str(body).ok()).unwrap_or(Value::Null);
    match (&v["result"], v["error"]["message"].as_str()) {
        (r, _) if r.is_object() => r.clone(),
        (_, Some(e)) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
        _ => json!({ "content": [{ "type": "text", "text": format!("该电脑的 MCP 返回异常：{}", body.chars().take(200).collect::<String>()) }], "isError": true }),
    }
}

fn mcp_of(app: &Shared, mcps: &Mcps, client: &str) -> CloudMcp {
    let mut m = mcps.lock().unwrap_or_else(|e| e.into_inner());
    m.entry(client.to_string()).or_insert_with(|| cloud_mcp(app, client)).clone()
}

/// 每个云端 AI 一把密钥：默认那个编号为空，用原来的 relay_ai_key、relay_level、relay_scope；
/// 新加的记在设置 relay_clients = [{id, name, level, scope, at}]，密钥在系统凭据管理器 relay_ai_key:<编号>
fn extras(db: &Connection) -> Vec<Value> {
    serde_json::from_str(&store::setting(db, "relay_clients", "[]")).unwrap_or_default()
}

fn ai_user(client: &str) -> String {
    if client.is_empty() {
        KEY_AI.to_string()
    } else {
        format!("{KEY_AI}:{client}")
    }
}

/// 新加的那把的名字（默认那把没有名字）
pub fn client_name(db: &Connection, client: &str) -> Option<String> {
    extras(db).iter().find(|c| c["id"] == client).and_then(|c| c["name"].as_str().map(String::from))
}

/// 这把密钥的 (完全信任, 范围含微信聊天)；删掉了的按只读、不含微信聊天
pub fn grant(db: &Connection, client: &str) -> (bool, bool) {
    if client.is_empty() {
        return (crate::mcp::cloud_full(db), crate::mcp::cloud_all(db));
    }
    extras(db).iter().find(|c| c["id"] == client).map_or((false, false), |c| (c["level"] == "full", c["scope"] == "all"))
}

/// 这把密钥的档位，两档：pieces = 读 + 写成品（默认：读是拿走数据，写成品是交回产出，只能改自己建的），full = 完全信任。
/// 原来的 read（只读）和没设过的都按 pieces
pub fn level_of(db: &Connection, client: &str) -> String {
    let l = if client.is_empty() { store::setting(db, "relay_level", "") } else { extras(db).iter().find(|c| c["id"] == client).and_then(|c| c["level"].as_str().map(String::from)).unwrap_or_default() };
    if l == "full" { l } else { "pieces".into() }
}

/// 旧官网只认一个摘要：带编号的格式被拒（400）后这一轮只交默认那一把，等新加 / 删掉云端 AI 或重启时再试
static OLD_RELAY: AtomicBool = AtomicBool::new(false);
/// 加 / 删 / 换了云端 AI 的密钥：开关和编号都没变，但要重连一次把新的摘要交给中继
static REDO: AtomicBool = AtomicBool::new(false);

/// 从云端带进来的请求头只收 MCP 协议要的这几个，其余（包括 Host、Authorization）一律不收
const PASS: &[&str] = &["content-type", "accept", "mcp-session-id", "mcp-protocol-version", "last-event-id"];

fn endpoint() -> String { crate::service::base().replacen("https://", "wss://", 1) }
/// 应用连中继用的密钥（不交出去）
const KEY_USER: &str = "relay_key";
/// 交给云端 AI 的密钥
const KEY_AI: &str = "relay_ai_key";

static ONLINE: AtomicBool = AtomicBool::new(false);
static LAST_ERR: Mutex<String> = Mutex::new(String::new());
/// 从什么时候起一直没连上；0 = 连着、或没开
static OFF_SINCE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// 记下没连上的原因与起点
fn fail(why: String) {
    OFF_SINCE.compare_exchange(0, store::now(), Ordering::Relaxed, Ordering::Relaxed).ok();
    if let Ok(mut e) = LAST_ERR.lock() {
        *e = why;
    }
}

/// 开着却超过 6 小时没连上（顶栏「N 待重连」用）
pub fn down(db: &Connection) -> Option<Value> {
    let since = OFF_SINCE.load(Ordering::Relaxed);
    let stuck = store::setting(db, "relay_on", "") == "1" && since > 0 && store::now() - since > 6 * 3600;
    stuck.then(|| json!({ "k": "relay", "since": since, "err": LAST_ERR.lock().map(|e| e.clone()).unwrap_or_default() }))
}
/// 开关、换一把时叫醒正在连着的会话，马上按新设置断开
static KICK: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// 最近一小时的断开时刻（Clash 等代理把 nuttle.dev 分到海外节点时，长连接每小时断好几次，报 cannot decrypt peer's message）
static DROPS: Mutex<Vec<std::time::Instant>> = Mutex::new(Vec::new());
/// 一小时断开几次算不稳定：真实日志里正常的日子每小时最多 1～3 次，走代理节点出问题的日子 4～8 次（中继加推送通道合计：正常 ≤ 3，出问题 8～15）
pub(crate) const FLAKY: usize = 4;

/// 记一次断开，回最近一小时的次数（推送通道 carry.rs 也记进来：两条长连接走同一条路去 nuttle.dev）
pub(crate) fn drop_count(add: bool) -> usize {
    let Ok(mut d) = DROPS.lock() else { return 0 };
    let now = std::time::Instant::now();
    d.retain(|t| now.duration_since(*t) < Duration::from_secs(3600));
    if add {
        d.push(now);
    }
    d.len()
}

/// 随机数取不到就报错，不生成一把全 0 的密钥
fn rand_hex(n: usize) -> Result<String, String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| format!("无法获取随机数：{e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn entry(user: &str) -> Option<keyring::Entry> {
    keyring::Entry::new("dev.nuttle.desktop", user).ok()
}

fn key_of(user: &str) -> String {
    entry(user).and_then(|e| e.get_password().ok()).unwrap_or_default()
}

/// 中继只存这个摘要：应用连上时把 AI 那把的摘要交给中继，中继拿它核对云端 AI 的请求
fn digest(k: &str) -> String {
    format!("{:x}", Sha256::digest(format!("relay:{k}").as_bytes()))
}

fn http_base(db: &Connection) -> String {
    store::setting(db, "relay_endpoint", &endpoint()).replacen("wss://", "https://", 1).replacen("ws://", "http://", 1)
}

/// 访问记录里的调用方：默认那把 cloud，新加的 cloud:<编号>
pub fn caller_tag(client: &str) -> String {
    if client.is_empty() {
        "cloud".into()
    } else {
        format!("cloud:{client}")
    }
}

fn calls_of(db: &Connection, client: &str) -> Vec<store::Obj> {
    store::rows(db, "SELECT ts, tool, ok, err FROM mcp_calls WHERE caller = ?1 ORDER BY id DESC LIMIT 20", [caller_tag(client)]).unwrap_or_default()
}

/// 设置页：开没开、地址、密钥（要给云端 AI 填，所以整把给）、在不在线、档位、范围、最近的访问记录；clients 是每把密钥一项（默认那把在最前）。
/// 密钥在放开库锁之后才从钥匙串读：Mac 钥匙串弹授权框时原来整个应用跟着卡住等人点（同 M104）
pub fn view(app: &crate::store::Shared) -> Value {
    let (mut v, users) = view_db(&app.db());
    for (i, u) in users.iter().enumerate() {
        let k = key_of(u);
        if i == 0 {
            v["key"] = json!(k);
        }
        v["clients"][i]["key"] = json!(k);
    }
    v
}

/// view 的库部分：密钥留空，另回每把密钥在钥匙串里的用户名（关着时为空）
fn view_db(db: &Connection) -> (Value, Vec<String>) {
    let calls = calls_of(db, "");
    let id = store::setting(db, "relay_id", "");
    let on = store::setting(db, "relay_on", "") == "1" && !id.is_empty();
    let sc = |all: bool| if all { "all" } else { "no_wechat" };
    let (_, all) = grant(db, "");
    let mut users = if on { vec![KEY_AI.to_string()] } else { vec![] };
    let mut clients = vec![json!({ "id": "", "name": "", "key": "", "level": level_of(db, ""), "scope": sc(all), "calls": calls })];
    for c in extras(db) {
        let cid = c["id"].as_str().unwrap_or("").to_string();
        let (_, all) = grant(db, &cid);
        if on {
            users.push(ai_user(&cid));
        }
        clients.push(json!({ "id": cid, "name": c["name"], "key": "", "level": level_of(db, &cid), "scope": sc(all), "calls": calls_of(db, &cid) }));
    }
    let v = json!({
        "on": on,
        "url": if id.is_empty() { String::new() } else { format!("{}/relay/{id}/mcp", http_base(db)) },
        "key": "",
        "online": on && ONLINE.load(Ordering::Relaxed),
        "error": LAST_ERR.lock().map(|e| e.clone()).unwrap_or_default(),
        // 最近一小时断开几次；≥ FLAKY 时界面提示把 nuttle.dev 设为直连
        "drops": if on { drop_count(false) } else { 0 },
        "flaky": on && drop_count(false) >= FLAKY,
        "level": level_of(db, ""),
        "scope": sc(all),
        "calls": calls,
        "clients": clients,
        "old_relay": OLD_RELAY.load(Ordering::Relaxed),
    });
    (v, users)
}

/// 改一把密钥的档位 / 范围（默认那把写原来的 relay_level / relay_scope）
fn set_grant(db: &Connection, client: &str, key: &str, val: &str) -> Result<Value, String> {
    if client.is_empty() {
        store::set_setting(db, if key == "level" { "relay_level" } else { "relay_scope" }, val).map_err(|e| e.to_string())?;
        return Ok(view_db(db).0);
    }
    let mut list = extras(db);
    let c = list.iter_mut().find(|c| c["id"] == client).ok_or("没有该云端 AI")?;
    c[key] = json!(val);
    store::set_setting(db, "relay_clients", &json!(list).to_string()).map_err(|e| e.to_string())?;
    Ok(view_db(db).0)
}

/// 加一个云端 AI：新编号 + 新密钥，默认只读、不含微信聊天；重连一次让中继认得它
pub fn add_client(db: &Connection, name: &str) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 30 {
        return Err("给它起个名字（30 个字以内），如「云端开发机」".into());
    }
    let mut list = extras(db);
    if list.len() >= 19 {
        return Err("最多 20 个云端 AI".into());
    }
    let id = rand_hex(4)?;
    entry(&ai_user(&id)).ok_or("无法打开系统凭据管理器")?.set_password(&rand_hex(32)?).map_err(|e| format!("密钥无法存入系统凭据管理器：{e}"))?;
    list.push(json!({ "id": id, "name": name, "level": "pieces", "scope": "no_wechat", "at": store::now() }));
    store::set_setting(db, "relay_clients", &json!(list).to_string()).map_err(|e| e.to_string())?;
    OLD_RELAY.store(false, Ordering::Relaxed);
    REDO.store(true, Ordering::Relaxed);
    KICK.notify_waiters();
    Ok(view_db(db).0)
}

/// 删掉一个云端 AI（它的密钥立即失效）/ 给它换一把（旧的立即失效）
pub fn drop_client(db: &Connection, id: &str, renew: bool) -> Result<Value, String> {
    let mut list = extras(db);
    if !list.iter().any(|c| c["id"] == id) {
        return Err("没有该云端 AI".into());
    }
    let e = entry(&ai_user(id)).ok_or("无法打开系统凭据管理器")?;
    if renew {
        e.set_password(&rand_hex(32)?).map_err(|e| format!("密钥无法存入系统凭据管理器：{e}"))?;
    } else {
        let _ = e.delete_credential();
        list.retain(|c| c["id"] != id);
        store::set_setting(db, "relay_clients", &json!(list).to_string()).map_err(|e| e.to_string())?;
    }
    OLD_RELAY.store(false, Ordering::Relaxed);
    REDO.store(true, Ordering::Relaxed);
    KICK.notify_waiters();
    Ok(view_db(db).0)
}

/// 连上时交给中继的云端 AI 密钥摘要：只有默认那把（或旧官网）交一个摘要，否则「编号:摘要」用逗号连起来。
/// 读钥匙串，别拿着库锁调
fn ai_header(ids: &[String], ai: &str) -> String {
    let more: Vec<String> = ids
        .iter()
        .filter_map(|id| Some(format!("{id}:{}", digest(&Some(key_of(&ai_user(id))).filter(|k| !k.is_empty())?))))
        .collect();
    if more.is_empty() || OLD_RELAY.load(Ordering::Relaxed) {
        return digest(ai);
    }
    std::iter::once(format!(":{}", digest(ai))).chain(more).collect::<Vec<_>>().join(",")
}

/// 范围：no_wechat = 不含微信聊天（默认），all = 全部。改了下一次调用就按新的
pub fn set_scope(db: &Connection, client: &str, scope: &str) -> Result<Value, String> {
    if !matches!(scope, "no_wechat" | "all") {
        return Err("范围只能是 no_wechat（不含微信聊天）或 all（全部）".into());
    }
    set_grant(db, client, "scope", scope)
}

/// 档位：pieces = 读 + 写成品（默认），full = 完全信任。改了下一次调用就按新的
pub fn set_level(db: &Connection, client: &str, level: &str) -> Result<Value, String> {
    if !matches!(level, "pieces" | "full") {
        return Err("档位只能是 pieces（读 + 写成品）或 full（完全信任）".into());
    }
    set_grant(db, client, "level", level)
}

/// 打开（第一次自动生成编号与密钥）/ 关上；renew = 换新编号与密钥，旧地址立即失效
pub fn set(db: &Connection, on: bool, renew: bool) -> Result<Value, String> {
    if crate::demo::on() {
        return Err("演示模式里不能开中继".into());
    }
    if on && (renew || store::setting(db, "relay_id", "").is_empty() || key_of(KEY_USER).is_empty() || key_of(KEY_AI).is_empty()) {
        for user in [KEY_USER, KEY_AI] {
            entry(user).ok_or("无法打开系统凭据管理器")?.set_password(&rand_hex(32)?).map_err(|e| format!("密钥无法存入系统凭据管理器：{e}"))?;
        }
        store::set_setting(db, "relay_id", &rand_hex(12)?).map_err(|e| e.to_string())?;
    }
    store::set_setting(db, "relay_on", if on { "1" } else { "" }).map_err(|e| e.to_string())?;
    crate::devlink::awake_sync(db);
    // 关掉、换一把：正在连着的会话马上断开（换一把后用新编号重连，旧地址的实例没人连了即失效）
    KICK.notify_waiters();
    Ok(view_db(db).0)
}

/// 把中继交来的一个请求交给云端 AI 那套 MCP，回 {id, status, headers, body}
/// 每把密钥同时最多几个请求
const BUSY: usize = 4;
static RUNNING: Mutex<Option<std::collections::HashMap<String, usize>>> = Mutex::new(None);

/// 按中继标的是哪一把密钥（client，默认那把为空）交给对应那套会话；全部暂停时一律挡下（MCP 那边也挡）；同时来得太多回 429
async fn route(app: &Shared, mcps: &Mcps, m: &Value) -> Value {
    let client = m["client"].as_str().unwrap_or("").to_string();
    let busy = |id: &Value, msg: &str, status: u16| json!({ "id": id, "status": status, "headers": { "content-type": "application/json" }, "body": json!({ "error": msg }).to_string() });
    {
        let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        let n = g.get_or_insert_with(Default::default).entry(client.clone()).or_insert(0);
        if *n >= BUSY {
            return busy(&m["id"], "too many requests at once, wait for the earlier ones", 429);
        }
        *n += 1;
    }
    let mcp = mcp_of(app, mcps, &client);
    let r = forward(&mcp, m).await;
    let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = g.get_or_insert_with(Default::default).get_mut(&client) {
        *n = n.saturating_sub(1);
    }
    r
}

async fn forward(mcp: &CloudMcp, m: &Value) -> Value {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let id = m["id"].clone();
    let fail = |e: String| json!({ "id": id, "status": 502, "headers": { "content-type": "application/json" }, "body": json!({ "error": e }).to_string() });
    // Host 写本机：MCP 服务只认本机地址（挡 DNS 重绑定那道）
    let mut b = axum::http::Request::builder()
        .method(if m["method"] == "DELETE" { "DELETE" } else { "POST" })
        .uri("/mcp")
        .header("host", format!("127.0.0.1:{}", crate::PORT));
    for (k, v) in m["headers"].as_object().into_iter().flatten() {
        if let (Some(v), true) = (v.as_str(), PASS.contains(&k.to_ascii_lowercase().as_str())) {
            b = b.header(k.as_str(), v);
        }
    }
    let req = match b.body(axum::body::Body::from(m["body"].as_str().unwrap_or("").to_string())) {
        Ok(r) => r,
        Err(e) => return fail(format!("请求无效：{e}")),
    };
    let run = async {
        let Ok(res) = mcp.clone().oneshot(req).await;
        let status = res.status().as_u16();
        let mut headers = serde_json::Map::new();
        for k in ["content-type", "mcp-session-id"] {
            if let Some(v) = res.headers().get(k).and_then(|v| v.to_str().ok()) {
                headers.insert(k.into(), json!(v));
            }
        }
        let Ok(body) = res.into_body().collect().await;
        (status, headers, String::from_utf8_lossy(&body.to_bytes()).into_owned())
    };
    match tokio::time::timeout(Duration::from_secs(55), run).await {
        Ok((status, headers, body)) => json!({ "id": id, "status": status, "headers": headers, "body": body }),
        Err(_) => fail("本机 MCP 55 秒内未返回".into()),
    }
}

/// 现在的设置还是不是这一次连上时的（开着、同一个编号）
async fn still(app: &Shared, id: &str) -> bool {
    let id = id.to_string();
    crate::account::active() && store::with_db(app, move |db| store::setting(db, "relay_on", "") == "1" && store::setting(db, "relay_id", "") == id).await
}

/// 连一次，直到断开或被关掉。k = 应用自己那把，ai = 交给云端 AI 那把（只把摘要交给中继）。返回断开原因；被关掉 / 换了一把返回空
async fn session(app: &Shared, mcps: &Mcps, url: &str, id: &str, k: &str, ai: &str) -> String {
    let mut req = match url.into_client_request() {
        Ok(r) => r,
        Err(e) => return e.to_string(),
    };
    if let Ok(v) = format!("Bearer {k}").parse() {
        req.headers_mut().insert("authorization", v);
    }
    let ids: Vec<String> = store::with_db(app, |db| extras(db).iter().filter_map(|c| c["id"].as_str().map(str::to_string)).collect()).await;
    let ai2 = ai.to_string();
    let header = tokio::task::spawn_blocking(move || ai_header(&ids, &ai2)).await.unwrap_or_default();
    let listed = header.contains(',');
    if let Ok(v) = header.parse() {
        req.headers_mut().insert("x-relay-ai", v);
    }
    let (ws, _) = match tokio::time::timeout(Duration::from_secs(20), tokio_tungstenite::connect_async(req)).await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => {
            // 旧官网不认带编号的格式：退回只交默认那把，新加的云端 AI 等官网升级
            if listed && e.to_string().contains("400") {
                OLD_RELAY.store(true, Ordering::Relaxed);
                return "官网中继尚未升级：新添加的云端 AI 暂时无法连接，默认的云端 AI 不受影响".into();
            }
            return format!("无法连接中继：{e}");
        }
        Err(_) => return "连中继超时".into(),
    };
    ONLINE.store(true, Ordering::Relaxed);
    OFF_SINCE.store(0, Ordering::Relaxed);
    crate::slog!("[nuttle] 中继已连上");
    if let Ok(mut e) = LAST_ERR.lock() {
        e.clear();
    }
    let (mut tx, mut rx) = ws.split();
    let (out, mut outq) = tokio::sync::mpsc::channel::<String>(64);
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    ping.tick().await; // 第一下是立刻的，跳过
    let why = loop {
        tokio::select! {
            m = rx.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                    if v.get("pong").is_some() { continue }
                    let (a, ms, o) = (app.clone(), mcps.clone(), out.clone());
                    tokio::spawn(async move { let r = route(&a, &ms, &v).await; let _ = o.send(r.to_string()).await; });
                }
                Some(Ok(Message::Close(f))) => break f.map(|f| format!("中继断开：{}", f.reason)).unwrap_or_else(|| "中继断开".into()),
                Some(Err(e)) => break format!("中继连接出错：{e}"),
                None => break "中继断开".into(),
                _ => {}
            },
            Some(s) = outq.recv() => if let Err(e) = tx.send(Message::Text(s.into())).await { break format!("发送失败：{e}") },
            _ = KICK.notified() => {
                if !still(app, id).await || REDO.swap(false, Ordering::Relaxed) { let _ = tx.send(Message::Close(None)).await; break String::new() }
            }
            _ = ping.tick() => {
                // 心跳时也核对编号（原来只看开关，换一把后旧连接还挂在旧编号上）
                if !still(app, id).await { let _ = tx.send(Message::Close(None)).await; break String::new() }
                if let Err(e) = tx.send(Message::Text(json!({ "ping": store::now() }).to_string().into())).await { break format!("发送失败：{e}") }
            }
        }
    };
    ONLINE.store(false, Ordering::Relaxed);
    why
}

/// 后台：开着就连、断了退避重连（5 秒起，最多 60 秒）；关着每 10 秒看一眼开关
pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    // 依赖树里两种加密实现都在，不指定的话 tokio-tungstenite 建 wss 时 panic，整个中继任务悄悄死掉（官网部署后实测发现：只打印「连」，永远连不上也不报错）
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut wait = 5u64;
    let mcps: Mcps = Default::default();
    loop {
        let (on, id, url) = store::with_db(&app, |db| {
            let id = store::setting(db, "relay_id", "");
            (store::setting(db, "relay_on", "") == "1" && !id.is_empty(), id.clone(), format!("{}/relay/{id}/connect", store::setting(db, "relay_endpoint", &endpoint())))
        })
        .await;
        if !on {
            OFF_SINCE.store(0, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        }
        // 中继占官网资源，要登录；退出登录或授权过期就不连
        if !crate::account::active() {
            fail(crate::account::NEED_LOGIN.into());
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        }
        let (k, ai) = tokio::task::spawn_blocking(|| (key_of(KEY_USER), key_of(KEY_AI))).await.unwrap_or_default();
        if k.is_empty() || ai.is_empty() {
            fail("系统凭据管理器里读不到中继密钥，点「换一把」重新生成".into());
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        }
        crate::slog!("[nuttle] 中继：连 {}", url.split("/relay/").next().unwrap_or(""));
        let began = std::time::Instant::now();
        let why = session(&app, &mcps, &url, &id, &k, &ai).await;
        // 被关掉 / 换了一把，或者稳稳连了一阵才断：下次从 5 秒重连（原来稳定几小时后断一次也要等 60 秒）
        if why.is_empty() || began.elapsed() > Duration::from_secs(120) {
            wait = 5;
        }
        if why.is_empty() {
            continue;
        }
        crate::elog!("[nuttle] 中继：{why}");
        drop_count(true);
        fail(why);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(60);
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    /// 假中继发进来一个 MCP 初始化请求 → 交给云端 AI 那套 MCP → 回复带状态、会话头、正文送回中继
    #[tokio::test(flavor = "multi_thread")]
    async fn forwards_relay_requests_to_cloud_mcp() {
        // 假中继：收到连接先核对密钥，再发一个请求，把应用的回复交给测试
        let wl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let wport = wl.local_addr().unwrap().port();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<(String, Value)>();
        tokio::spawn(async move {
            let (s, _) = wl.accept().await.unwrap();
            let auth = std::sync::Arc::new(Mutex::new(String::new()));
            let a2 = auth.clone();
            let cb = move |req: &tokio_tungstenite::tungstenite::handshake::server::Request, res| {
                *a2.lock().unwrap() = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                Ok(res)
            };
            let mut ws = tokio_tungstenite::accept_hdr_async(s, cb).await.unwrap();
            ws.send(Message::Text(json!({ "id": 7, "method": "POST", "headers": HDR.clone(), "body": INIT }).to_string().into())).await.unwrap();
            while let Some(Ok(m)) = ws.next().await {
                if let Message::Text(t) = m {
                    let v: Value = serde_json::from_str(&t).unwrap();
                    if v["id"] == 7 {
                        let _ = done_tx.send((auth.lock().unwrap().clone(), v));
                        break;
                    }
                }
            }
        });
        let (app, _rm) = app("ws");
        store::set_setting(&app.db(), "relay_on", "1").unwrap();
        store::set_setting(&app.db(), "relay_id", "x").unwrap();
        let (a, mcps) = (app.clone(), Mcps::default());
        tokio::spawn(async move { session(&a, &mcps, &format!("ws://127.0.0.1:{wport}/relay/x/connect"), "x", &"k".repeat(40), &"a".repeat(40)).await });
        let (auth, r) = tokio::time::timeout(Duration::from_secs(10), done_rx).await.unwrap().unwrap();
        assert_eq!(auth, format!("Bearer {}", "k".repeat(40)));
        assert_eq!(r["status"].as_u64(), Some(200), "{r}");
        assert!(r["headers"]["mcp-session-id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(r["body"].as_str().unwrap().contains("serverInfo"));
    }

    const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
    static HDR: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!({ "content-type": "application/json", "accept": "application/json, text/event-stream" }));

    fn app(tag: &str) -> (Shared, store::TempDir) {
        let dir = std::env::temp_dir().join(format!("nuttle-relay-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let rm = store::TempDir(dir.clone());
        (std::sync::Arc::new(store::open(dir).unwrap()), rm)
    }

    /// 在同一个会话里发一个请求，回 SSE 里那条 JSON
    async fn rpc(mcp: &CloudMcp, sid: &str, body: Value) -> Value {
        let mut h = HDR.clone();
        h["mcp-session-id"] = json!(sid);
        let r = forward(mcp, &json!({ "id": 1, "method": "POST", "headers": h, "body": body.to_string() })).await;
        let text = r["body"].as_str().unwrap_or("");
        text.lines().filter_map(|l| l.strip_prefix("data: ")).filter_map(|l| serde_json::from_str(l).ok()).next().unwrap_or(json!({ "raw": r }))
    }

    /// 建一个会话（初始化 + 已初始化通知），回会话编号
    async fn open(mcp: &CloudMcp) -> String {
        let r = forward(mcp, &json!({ "id": 1, "method": "POST", "headers": HDR.clone(), "body": INIT })).await;
        let sid = r["headers"]["mcp-session-id"].as_str().unwrap().to_string();
        let mut h = HDR.clone();
        h["mcp-session-id"] = json!(sid);
        forward(mcp, &json!({ "id": 2, "method": "POST", "headers": h, "body": r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"# })).await;
        sid
    }

    /// 金丝雀：库里放一条带记号的微信聊天（消息、原始记录、在做的项目 / 事项 / 原话都带），
    /// 云端 AI 在默认范围（不含微信聊天）下把每个只读工具用三种参数各调一遍——空的、填普通值的、指向那条微信的——结果里都不许出现记号；
    /// 小红书的照常查得到；范围改成全部后能查到微信
    #[tokio::test(flavor = "multi_thread")]
    async fn cloud_never_sees_wechat_chat_by_default() {
        const BIRD: &str = "金丝雀XQ7";
        let (app, _rm) = app("canary");
        {
            let db = app.db();
            let ins = "INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES (?1, ?2, ?3, 't', ?4, 'c', 1, 1)";
            db.execute(ins, rusqlite::params!["wechat-local", "message", "m1", json!({ "text": BIRD, "chat": "g1@chatroom", "sender": "客户" }).to_string()]).unwrap();
            db.execute(ins, rusqlite::params!["wechat-local", "chat", "g1@chatroom", json!({ "name": format!("{BIRD}群") }).to_string()]).unwrap();
            db.execute(ins, rusqlite::params!["xiaohongshu", "note", "n1", json!({ "title": "小红书正常", "desc": "小红书正常" }).to_string()]).unwrap();
            db.execute("INSERT INTO raw (ts, source, host, path, url, body, bytes) VALUES (1, 'wechat-local', 'wechat.local', '/nuttle/wechat-local/messages', 'http://wechat.local/nuttle/wechat-local/messages', ?1, 10)", [json!({ "text": BIRD }).to_string()]).unwrap();
            db.execute("INSERT INTO work_projects (name, goal, convos, created, updated) VALUES (?1, ?1, '[]', 1, 1)", [format!("{BIRD}项目")]).unwrap();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, status, created, updated) VALUES (1, 'wechat-local', 'g1@chatroom', 'need', ?1, 'raised', 1, 1)", [format!("{BIRD}需求")]).unwrap();
            db.execute("INSERT INTO work_events (item_id, to_status, by, platform, kind, ref_id, quote, msg_ts, created) VALUES (1, 'raised', 'ai', 'wechat-local', 'message', 'm1', ?1, 1, 1)", [BIRD]).unwrap();
            // 知识：方案本身留着，出处里微信那条（带原话）去掉
            db.execute("INSERT INTO kb_topics (name, created, updated) VALUES ('选品', 1, 1)", []).unwrap();
            let ev = json!([{ "platform": "wechat-local", "kind": "message", "id": "m1", "quote": BIRD }, { "platform": "xiaohongshu", "kind": "note", "id": "n1", "quote": "小红书原话" }]);
            db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, created, updated) VALUES (1, '知识正常', 1, ?1, 1, 1)", [ev.to_string()]).unwrap();
        }
        let mcp = cloud_mcp(&app, "");
        // 先按全部拿到每个工具的参数说明，再切回默认范围
        set_scope(&app.db(), "", "all").unwrap();
        let sid = open(&mcp).await;
        let list = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).await;
        let tools: Vec<Value> = list["result"]["tools"].as_array().unwrap().clone();
        let all = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "query_entities", "arguments": { "platform": "wechat-local" } } })).await;
        assert!(all.to_string().contains(BIRD), "范围是全部时应能查到微信：{all}");
        store::set_setting(&app.db(), "relay_scope", "").unwrap();
        let fill = |schema: &Value, wechat: bool| -> Value {
            let mut a = serde_json::Map::new();
            let req: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            for (k, p) in schema["properties"].as_object().into_iter().flatten() {
                let targeted = ["platform", "ref", "id", "kind", "object", "host", "path_contains"].contains(&k.as_str());
                if !req.contains(&k.as_str()) && !(wechat && targeted) {
                    continue;
                }
                let ty = p["type"].as_str().or_else(|| p["type"].as_array().and_then(|t| t.iter().find_map(|x| x.as_str().filter(|x| *x != "null")))).unwrap_or("string");
                let v = match (k.as_str(), wechat) {
                    ("ref", true) => json!("nuttle:wechat-local/message/m1"),
                    ("platform", true) => json!("wechat-local"),
                    ("host" | "path_contains", true) => json!("wechat.local"),
                    ("object", true) => json!("chat:wechat-local/g1@chatroom"),
                    ("kind", _) => json!(if wechat { "message" } else { "note" }),
                    ("id", _) => json!(if wechat { "m1" } else { "n1" }),
                    ("platform", false) => json!("xiaohongshu"),
                    _ => match ty {
                        "integer" | "number" => json!(1),
                        "boolean" => json!(false),
                        "array" => json!([]),
                        "object" => json!({}),
                        _ => json!("测试"),
                    },
                };
                a.insert(k.clone(), v);
            }
            if schema["properties"].get("after_id").is_some() {
                a.insert("after_id".into(), json!(0));
            }
            Value::Object(a)
        };
        let mut n = 0;
        for t in tools.iter().filter(|t| crate::mcp::READ_TOOLS.contains(&t["name"].as_str().unwrap_or(""))) {
            let name = t["name"].as_str().unwrap();
            for mut args in [json!({}), fill(&t["inputSchema"], false), fill(&t["inputSchema"], true)] {
                if name == "wait_for_capture" {
                    args["timeout_secs"] = json!(1);
                }
                n += 1;
                let r = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 10 + n, "method": "tools/call", "params": { "name": name, "arguments": args } })).await;
                assert!(!r.to_string().contains(BIRD), "{name} {args} 漏出了微信聊天：{r}");
            }
        }
        // list_devices 只给本机的 AI（设备互访），云端 AI 看不到
        assert_eq!(n, (crate::mcp::READ_TOOLS.len() - 1) * 3, "每个只读工具都调到了");
        let tools = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list" })).await.to_string();
        assert!(!tools.contains("\"get_work_project\"") && tools.contains("\"query_entities\""));
        let xhs = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "query_entities", "arguments": {} } })).await;
        assert!(xhs.to_string().contains("小红书正常"), "不该多去掉：{xhs}");
        let kb = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "get_knowledge", "arguments": {} } })).await.to_string();
        assert!(kb.contains("知识正常") && kb.contains("小红书原话"), "知识与别的出处照常：{kb}");
        assert!(set_scope(&app.db(), "", "everything").is_err());
    }

    /// 每把密钥各管各的：中继标了 client 的请求进那一把的会话，按它的档位 / 范围判，访问记录记在 cloud:<编号> 下；
    /// 默认那把仍按 relay_level / relay_scope；删掉了的按只读
    #[tokio::test(flavor = "multi_thread")]
    async fn each_cloud_client_has_its_own_grant() {
        let (app, _rm) = app("clients");
        store::set_setting(&app.db(), "relay_clients", &json!([{ "id": "c1", "name": "云端开发机", "level": "full", "scope": "all" }, { "id": "c2", "name": "Grok 推结果", "level": "read", "scope": "no_wechat" }]).to_string()).unwrap();
        let mcps = Mcps::default();
        let call = |client: &'static str, sid: String, body: Value| {
            let (app, mcps) = (app.clone(), mcps.clone());
            async move {
                let mut h = HDR.clone();
                if !sid.is_empty() {
                    h["mcp-session-id"] = json!(sid);
                }
                route(&app, &mcps, &json!({ "id": 1, "method": "POST", "headers": h, "body": body.to_string(), "client": client })).await
            }
        };
        let mut names = vec![];
        for client in ["", "c1", "c2"] {
            let r = call(client, String::new(), serde_json::from_str(INIT).unwrap()).await;
            let sid = r["headers"]["mcp-session-id"].as_str().unwrap().to_string();
            call(client, sid.clone(), json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
            let l = call(client, sid.clone(), json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await;
            names.push((l["body"].as_str().unwrap().contains("\"write_piece\""), l["body"].as_str().unwrap().contains("\"get_work_project\"")));
            call(client, sid, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "stats", "arguments": {} } })).await;
        }
        assert_eq!(names, vec![(true, false), (true, true), (true, false)], "默认那把读 + 写成品、不含微信；c1 完全信任、全部；c2 旧的只读按读 + 写成品");
        // 读 + 写成品：能新建成品，不能调别的写工具，不能改别人建的成品
        let r = call("c2", String::new(), serde_json::from_str(INIT).unwrap()).await;
        let sid = r["headers"]["mcp-session-id"].as_str().unwrap().to_string();
        call("c2", sid.clone(), json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
        let tc = |name: &str, args: Value| json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let w = call("c2", sid.clone(), tc("write_piece", json!({ "title": "Grok 报告", "kind": "report", "body": "正文" }))).await;
        assert!(w["body"].as_str().unwrap().contains("Grok 报告"), "{w}");
        let mine = store::count(&app.db(), "SELECT id FROM pieces WHERE source = 'cloud:c2'", []).unwrap();
        let human = crate::pieces::save(&app.db(), &json!({ "title": "人写的", "body": "x" }), "human").unwrap()["id"].as_i64().unwrap();
        let e = call("c2", sid.clone(), tc("write_piece", json!({ "id": human, "body": "改掉" }))).await;
        assert!(e["body"].as_str().unwrap().contains("only change pieces it created"), "{e}");
        let ok2 = call("c2", sid.clone(), tc("write_piece", json!({ "id": mine, "append": "补一段" }))).await;
        assert!(!ok2["body"].as_str().unwrap().contains("error"), "{ok2}");
        let m = call("c2", sid, tc("add_mapping", json!({}))).await;
        assert!(!m["body"].as_str().unwrap().contains("\"isError\":false"), "别的写工具挡下：{m}");
        let n = |c: &str| store::count(&app.db(), "SELECT COUNT(*) FROM mcp_calls WHERE caller = ?1 AND tool = 'stats'", [c]).unwrap();
        assert_eq!((n("cloud"), n("cloud:c1")), (1, 1));
        assert_eq!(grant(&app.db(), "gone"), (false, false));
        let v = view(&app);
        assert_eq!(v["clients"].as_array().unwrap().len(), 3);
        assert_eq!(v["clients"][2]["level"], "pieces");
        assert_eq!(v["clients"][1]["name"], "云端开发机");
    }

    /// 云端 AI 默认读 + 写成品：除 write_piece 外的写工具不列、调了被挡并留访问记录；改成完全信任立刻能看到写工具；只限本机的永远不给。
    /// 远端带的 Host、Authorization 不进 MCP（Host 不是本机会被拒，能通说明用的是这边写的）
    #[tokio::test(flavor = "multi_thread")]
    async fn cloud_caller_reads_and_writes_pieces_by_default() {
        let (app, _rm) = app("gate");
        let mcp = cloud_mcp(&app, "");
        let mut h = HDR.clone();
        h["host"] = json!("evil.example.com");
        h["authorization"] = json!("Bearer whatever");
        let r = forward(&mcp, &json!({ "id": 1, "method": "POST", "headers": h, "body": INIT })).await;
        assert_eq!(r["status"].as_u64(), Some(200), "{r}");
        let sid = r["headers"]["mcp-session-id"].as_str().unwrap().to_string();
        let mut h = HDR.clone();
        h["mcp-session-id"] = json!(sid);
        forward(&mcp, &json!({ "id": 2, "method": "POST", "headers": h, "body": r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"# })).await;
        let names = |v: &Value| -> Vec<String> { v["result"]["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from)).collect() };
        let list = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).await;
        let tools = names(&list);
        assert!(tools.contains(&"get_thread".to_string()) && !tools.contains(&"get_work_project".to_string()), "默认不含微信聊天，在做不给：{list}");
        assert!(tools.contains(&"write_piece".to_string()) && !tools.contains(&"add_mapping".to_string()) && !tools.contains(&"export_all".to_string()), "{tools:?}");
        let t = list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "search").unwrap();
        assert_eq!(t["annotations"]["readOnlyHint"], true);
        let call = rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "add_mapping", "arguments": {} } })).await;
        assert_eq!(call["result"]["isError"], true, "{call}");
        assert!(call.to_string().contains("权限不够"));
        let n = store::count(&app.db(), "SELECT COUNT(*) FROM mcp_calls WHERE caller = 'cloud' AND tool = 'add_mapping' AND ok = 0", []).unwrap();
        assert_eq!(n, 1);
        set_level(&app.db(), "", "full").unwrap();
        let tools = names(&rpc(&mcp, &sid, json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list" })).await);
        assert!(tools.contains(&"add_mapping".to_string()) && !tools.contains(&"export_all".to_string()), "{tools:?}");
        assert!(set_level(&app.db(), "", "admin").is_err());
    }
}
