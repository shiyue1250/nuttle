//! 设备互访：配过多端同步的自己的电脑之间，
//! 一台的 AI 经这台的 MCP 读另一台的囤囤鼠（工具多一个 device 参数）。消息经官网 SyncHub 按设备编号转交（同一账号），
//! 内容用 Noise KK 加密：双方公钥都取自设备名册（carry.rs，放在端到端加密的同步数据里，官网改不了），官网只看到密文。
//! 每次请求一次握手：请求在第一条里，回复在第二条及之后的分块里。被读的那台按自己的访问表判权限（只存这台、不同步）；
//! 没允许时在那台「待处理」里出一条申请，点允许后对方重试就通。

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

const PATTERN: &str = "Noise_KK_25519_ChaChaPoly_BLAKE2s";
/// 每块明文多大：Noise 一条最长 65535 字节，留出认证码的余量
const CHUNK: usize = 60_000;
/// 回复最大多少：超了回一句让 AI 缩小范围（官网转交也有单条大小上限，分块后一块约 80 KB）
const MAX_REPLY: usize = 8 * 1024 * 1024;
#[cfg(not(test))]
const WAIT: Duration = Duration::from_secs(60);
#[cfg(test)]
const WAIT: Duration = Duration::from_secs(3);
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

// ── 访问表：设置 device_access = {设备编号: {level: read | full, scope: all | no_wechat}}；没有 = 不允许（新配对的默认） ──

fn table(db: &Connection) -> serde_json::Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, "device_access", "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// 这台给那台的 (完全信任, 范围含微信聊天)；None = 不允许
pub fn grant(db: &Connection, install: &str) -> Option<(bool, bool)> {
    let t = table(db);
    let g = t.get(install)?;
    matches!(g["level"].as_str(), Some("read" | "full")).then(|| (g["level"] == "full", g["scope"] != "no_wechat"))
}

/// 改这台给那台的权限：level = none 删掉（不允许）；scope 不给就留原来的（新允许的默认全部）
pub fn set_grant(db: &Connection, install: &str, level: &str, scope: Option<&str>) -> Result<Value, String> {
    if !matches!(level, "none" | "read" | "full") || scope.is_some_and(|s| !matches!(s, "all" | "no_wechat")) {
        return Err("档位只能是 none / read / full，范围只能是 all / no_wechat".into());
    }
    if !crate::carry::roster(db).contains_key(install) {
        return Err("设备名册里没有这台电脑".into());
    }
    let mut t = table(db);
    if level == "none" {
        t.remove(install);
    } else {
        let scope = scope.map(str::to_string).or_else(|| t.get(install).and_then(|g| g["scope"].as_str().map(str::to_string))).unwrap_or_else(|| "all".into());
        t.insert(install.into(), json!({ "level": level, "scope": scope }));
    }
    store::set_setting(db, "device_access", &Value::Object(t).to_string()).map_err(|e| e.to_string())?;
    awake_sync(db);
    Ok(view(db))
}

/// 保持唤醒（默认关）：开着「让这台保持唤醒」、且有别处能来读（云端 AI 中继开着或允许了某台电脑）时，
/// 插着电源就不让系统睡（macOS 用系统自带的 caffeinate -s，跟着囤囤鼠退出）。笔记本合上盖子照样会睡，系统不让应用拦。
/// Windows：SetThreadExecutionState 只在调它的那个线程活着时有效——开着时起一个常驻线程，每分钟按是否插电调一次、等关掉的信号，关掉时清回去再退出
static AWAKE: Mutex<Option<std::process::Child>> = Mutex::new(None);
#[cfg(windows)]
static AWAKE_WIN: Mutex<Option<std::sync::mpsc::Sender<()>>> = Mutex::new(None);

pub fn awake_sync(db: &Connection) {
    let want = store::setting(db, "keep_awake", "") == "1" && (store::setting(db, "relay_on", "") == "1" || !table(db).is_empty());
    #[cfg(windows)]
    {
        let mut w = AWAKE_WIN.lock().unwrap_or_else(|e| e.into_inner());
        match (want, w.is_some()) {
            (true, false) => {
                let (tx, rx) = std::sync::mpsc::channel::<()>();
                let spawned = std::thread::Builder::new().name("keep-awake".into()).spawn(move || {
                    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SYSTEM_POWER_STATUS};
                    // 和 Mac 的 caffeinate -s 一样只在插着电源时生效（M107）：每分钟看一次，拔了电就放开
                    loop {
                        // SAFETY: 传入本线程栈上的结构体；SetThreadExecutionState 只改本线程的执行状态标志
                        let mut ps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
                        let ac = unsafe { GetSystemPowerStatus(&mut ps) } != 0 && ps.ACLineStatus == 1;
                        unsafe { SetThreadExecutionState(if ac { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
                        // 发送端丢掉（关掉 / 囤囤鼠退出）时返回 Disconnected
                        if rx.recv_timeout(std::time::Duration::from_secs(60)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                            break;
                        }
                    }
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                });
                match spawned {
                    Ok(_) => *w = Some(tx),
                    Err(e) => crate::elog!("[nuttle] 保持唤醒没开成：{e}"),
                }
            }
            (false, true) => *w = None,
            _ => {}
        }
        return;
    }
    #[allow(unreachable_code)]
    let mut g = AWAKE.lock().unwrap_or_else(|e| e.into_inner());
    // 子进程自己退了（被人结束）就当没开
    if g.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_some()) {
        *g = None;
    }
    match (want, g.is_some()) {
        (true, false) => {
            #[cfg(target_os = "macos")]
            match std::process::Command::new("/usr/bin/caffeinate").args(["-s", "-w", &std::process::id().to_string()]).spawn() {
                Ok(c) => *g = Some(c),
                Err(e) => crate::elog!("[nuttle] 保持唤醒没开成：{e}"),
            }
        }
        (false, true) => {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        _ => {}
    }
}

pub fn set_awake(db: &Connection, on: bool) -> Result<Value, String> {
    store::set_setting(db, "keep_awake", if on { "1" } else { "" }).map_err(|e| e.to_string())?;
    awake_sync(db);
    Ok(view(db))
}

/// 每台来访的电脑同时最多几个请求，多了回一句（不让别处把这台拖慢）
const BUSY: usize = 4;
static RUNNING: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// 占一个名额；离开作用域时还回去
struct Slot(String);

impl Slot {
    fn take(key: String) -> Option<Self> {
        let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        let n = g.get_or_insert_with(HashMap::new).entry(key.clone()).or_insert(0);
        if *n >= BUSY {
            return None;
        }
        *n += 1;
        Some(Slot(key))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = g.get_or_insert_with(HashMap::new).get_mut(&self.0) {
            *n = n.saturating_sub(1);
        }
    }
}

/// 「我的设备 → 谁能访问这台」与 list_devices 用：名册里除本机外的每台，这台给它的权限，有没有在等的申请，最近一次来读是什么时候
pub fn view(db: &Connection) -> Value {
    let me = crate::feedback::install_id(db);
    let t = table(db);
    // 在等的申请：设备编号 → 审批编号（详情页里直接允许 / 拒绝）
    let asks: HashMap<String, i64> = store::rows(db, "SELECT id, payload FROM approvals WHERE action = 'device_access' AND state = 'pending'", [])
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            let p: Value = serde_json::from_str(r.get("payload")?.as_str()?).ok()?;
            Some((p["install"].as_str()?.to_string(), r.get("id")?.as_i64()?))
        })
        .collect();
    let devices: Vec<Value> = crate::carry::roster(db)
        .iter()
        .filter(|(id, _)| **id != me)
        .map(|(id, r)| {
            let g = t.get(id);
            json!({
                "id": id,
                "name": r["name"],
                "level": g.and_then(|g| g["level"].as_str()).unwrap_or("none"),
                "scope": g.and_then(|g| g["scope"].as_str()).unwrap_or("all"),
                "asking": asks.contains_key(id),
                "ask_id": asks.get(id),
                "last": db.query_row("SELECT MAX(ts) FROM mcp_calls WHERE caller = ?1", [format!("device:{id}")], |r| r.get::<_, Option<i64>>(0)).ok().flatten(),
            })
        })
        .collect();
    json!({ "devices": devices, "keep_awake": store::setting(db, "keep_awake", "") == "1" })
}

// ── 发出去：经多端同步的推送通道（carry::live_session 连着时登记发送口） ──

/// 按数据目录分开（单测里一个进程有两台）
static HUB: Mutex<Option<HashMap<String, tokio::sync::mpsc::UnboundedSender<String>>>> = Mutex::new(None);

fn hub<R>(f: impl FnOnce(&mut HashMap<String, tokio::sync::mpsc::UnboundedSender<String>>) -> R) -> R {
    let mut g = HUB.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

pub(crate) fn hub_up(app: &Shared, tx: tokio::sync::mpsc::UnboundedSender<String>) {
    hub(|h| h.insert(app.data.display().to_string(), tx));
}

pub(crate) fn hub_down(app: &Shared) {
    hub(|h| h.remove(&app.data.display().to_string()));
}

/// 手机 App 的帧原样发出去，不包 {to, d}
pub(crate) fn hub_raw(app: &Shared, frame: String) -> Result<(), String> {
    hub(|h| {
        let tx = h.get(&app.data.display().to_string()).ok_or("推送通道没连上")?;
        tx.send(frame).map_err(|_| "推送通道断开了".to_string())
    })
}

fn send(app: &Shared, to: &str, d: Value) -> Result<(), String> {
    hub(|h| {
        let tx = h.get(&app.data.display().to_string()).ok_or("推送通道没连上：要开着多端同步、登录着")?;
        tx.send(json!({ "to": to, "d": d }).to_string()).map_err(|_| "推送通道断开了".to_string())
    })
}

/// 在等回复的请求：编号 → 已收到的分块（序号 → 内容）、共几块、收齐了交给谁
struct Wait {
    got: BTreeMap<usize, String>,
    tx: Option<tokio::sync::oneshot::Sender<Result<Vec<String>, String>>>,
}

static PENDING: Mutex<Option<HashMap<String, Wait>>> = Mutex::new(None);

fn pending<R>(f: impl FnOnce(&mut HashMap<String, Wait>) -> R) -> R {
    let mut g = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn noise(sk: &[u8; 32], pk: &[u8], initiator: bool) -> Result<snow::HandshakeState, String> {
    let b = snow::Builder::new(PATTERN.parse().map_err(|e| format!("{e:?}"))?).local_private_key(sk).remote_public_key(pk);
    if initiator { b.build_initiator() } else { b.build_responder() }.map_err(|e| format!("加密握手建不起来：{e:?}"))
}

/// 名册里的一台：按编号找，找不到再按名字找（同名的要给编号）
fn find(db: &Connection, device: &str) -> Result<(String, Value), String> {
    let ro = crate::carry::roster(db);
    if let Some(r) = ro.get(device) {
        return Ok((device.to_string(), r.clone()));
    }
    let same: Vec<_> = ro.iter().filter(|(_, r)| r["name"] == device).collect();
    match same.len() {
        1 => Ok((same[0].0.clone(), same[0].1.clone())),
        0 => Err(format!("没有叫「{device}」的电脑：用 list_devices 看有哪几台")),
        _ => Err(format!("有几台都叫「{device}」：改用 list_devices 给的 id")),
    }
}

fn chan_pub(r: &Value) -> Result<Vec<u8>, String> {
    B64.decode(r["chan"].as_str().unwrap_or("")).map_err(|_| "名册里那台没有设备通道公钥（还是旧版本）".to_string())
}

/// 问另一台：调它的一个工具，回（那台的设备编号, 工具结果 CallToolResult 的 JSON：content、isError）。device 是名册里的编号或名字
pub async fn call(app: &Shared, device: &str, tool: &str, args: Value) -> Result<(String, Value), String> {
    let (me, peer, r) = {
        let db = app.db();
        let me = crate::feedback::install_id(&db);
        let (peer, r) = find(&db, device)?;
        (me, peer, r)
    };
    if peer == me {
        return Err("这就是本机：不用填 device".into());
    }
    let name = r["name"].as_str().unwrap_or(&peer).to_string();
    let pk = chan_pub(&r)?;
    let m2 = me.clone();
    let sk = tokio::task::spawn_blocking(move || crate::carry::chan(&m2)).await.map_err(|e| e.to_string())??.to_bytes();
    let mut hs = noise(&sk, &pk, true)?;
    // at 在密文里：对方据此拒收重放的旧请求
    let req = json!({ "tool": tool, "args": args, "at": crate::store::now() }).to_string();
    if req.len() > CHUNK {
        return Err("请求太大".into());
    }
    let mut buf = vec![0u8; 65535];
    let n = hs.write_message(req.as_bytes(), &mut buf).map_err(|e| format!("{e:?}"))?;
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| format!("取不到随机数：{e}"))?;
    let rid = hex::encode(b);
    let (tx, rx) = tokio::sync::oneshot::channel();
    pending(|p| p.insert(rid.clone(), Wait { got: BTreeMap::new(), tx: Some(tx) }));
    if let Err(e) = send(app, &peer, json!({ "t": "q", "rid": rid, "m": B64.encode(&buf[..n]) })) {
        pending(|p| p.remove(&rid));
        return Err(e);
    }
    let chunks = match tokio::time::timeout(WAIT, rx).await {
        Ok(Ok(r)) => r?,
        _ => {
            pending(|p| p.remove(&rid));
            return Err(format!("「{name}」没有回：可能没开机、睡着了，或囤囤鼠没开着"));
        }
    };
    let mut out = vec![];
    let mut p = vec![0u8; 65535];
    let first = B64.decode(chunks.first().ok_or("回复是空的")?).map_err(|e| e.to_string())?;
    let n = hs.read_message(&first, &mut p).map_err(|_| format!("「{name}」的回复解不开（设备名册对不上）"))?;
    out.extend_from_slice(&p[..n]);
    let mut t = hs.into_transport_mode().map_err(|e| format!("{e:?}"))?;
    for c in &chunks[1..] {
        let n = t.read_message(&B64.decode(c).map_err(|e| e.to_string())?, &mut p).map_err(|_| "回复解不开".to_string())?;
        out.extend_from_slice(&p[..n]);
    }
    Ok((peer, serde_json::from_slice(&out).map_err(|e| format!("回复不是 JSON：{e}"))?))
}

/// 推送通道收到另一台的消息：q = 它来问这台，r = 这台问它的回复（分块），gone = 官网说那台不在线
pub(crate) fn incoming(app: &Shared, from: &str, d: &Value) {
    match d["t"].as_str() {
        Some("q") => {
            let (app, from, d) = (app.clone(), from.to_string(), d.clone());
            tokio::spawn(async move { serve(&app, &from, &d).await });
        }
        Some("r") => {
            let (rid, i, n) = (d["rid"].as_str().unwrap_or(""), d["i"].as_u64().unwrap_or(0) as usize, d["n"].as_u64().unwrap_or(1) as usize);
            pending(|p| {
                let Some(w) = p.get_mut(rid) else { return };
                w.got.insert(i, d["m"].as_str().unwrap_or("").to_string());
                if w.got.len() >= n {
                    let w = p.remove(rid).expect("刚取过");
                    if let Some(tx) = w.tx {
                        let _ = tx.send(Ok(w.got.into_values().collect()));
                    }
                }
            });
        }
        // 谁在线：官网回此刻连着推送通道的设备编号
        Some("who") => pending(|p| {
            if let Some(tx) = p.remove(d["rid"].as_str().unwrap_or("")).and_then(|w| w.tx) {
                let ids = d["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let _ = tx.send(Ok(ids));
            }
        }),
        Some("gone") => pending(|p| {
            if let Some(tx) = p.remove(d["rid"].as_str().unwrap_or("")).and_then(|w| w.tx) {
                let _ = tx.send(Err("那台电脑现在不在线（囤囤鼠没开着、没登录，或没开多端同步）".into()));
            }
        }),
        _ => {}
    }
}

/// 此刻哪几台连着推送通道：问官网一句，2 秒没回（推送通道没连上、官网还是旧版）就是不知道
pub async fn online(app: &Shared) -> Option<std::collections::HashSet<String>> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).ok()?;
    let rid = hex::encode(b);
    let (tx, rx) = tokio::sync::oneshot::channel();
    pending(|p| p.insert(rid.clone(), Wait { got: BTreeMap::new(), tx: Some(tx) }));
    let sent = hub(|h| h.get(&app.data.display().to_string()).is_some_and(|t| t.send(json!({ "who": true, "rid": rid }).to_string()).is_ok()));
    match sent {
        true => match tokio::time::timeout(Duration::from_secs(2), rx).await {
            Ok(Ok(Ok(ids))) => Some(ids.into_iter().collect()),
            _ => {
                pending(|p| p.remove(&rid));
                None
            }
        },
        false => {
            pending(|p| p.remove(&rid));
            None
        }
    }
}

/// view 加上在不在线（online：true / false，不知道是 null）与那台最后一次来同步的时间（seen，官网记的）
pub async fn view_live(app: &Shared) -> Value {
    let on = online(app).await;
    let db = app.db();
    let mut v = view(&db);
    let seen: HashMap<String, Value> = crate::carry::listed(&db).into_iter().collect();
    for d in v["devices"].as_array_mut().into_iter().flatten() {
        let id = d["id"].as_str().unwrap_or("").to_string();
        d["online"] = on.as_ref().map_or(Value::Null, |s| json!(s.contains(&id)));
        d["seen"] = seen.get(&id).cloned().unwrap_or(Value::Null);
    }
    v
}

/// 结果里的一句话（工具结果格式）
fn say(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// 这段密文见过，或带的时间离现在超过 2 分钟
fn replayed(m: &str, at: Option<i64>) -> bool {
    use std::hash::{Hash, Hasher};
    static SEEN: std::sync::Mutex<Option<HashMap<u64, i64>>> = std::sync::Mutex::new(None);
    let t = crate::store::now();
    if at.is_some_and(|a| (t - a).abs() > 120) {
        return true;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.hash(&mut h);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = g.get_or_insert_with(HashMap::new);
    seen.retain(|_, at| t - *at < 600);
    seen.insert(h.finish(), t).is_some()
}

/// 另一台来问：名册里认得它、解得开、这台允许它，才交给它那一套 MCP 会话去跑（按它的档位与范围判）；回复分块加密送回
async fn serve(app: &Shared, from: &str, d: &Value) {
    let (me, r) = {
        let db = app.db();
        (crate::feedback::install_id(&db), crate::carry::roster(&db).get(from).cloned())
    };
    // 名册里没有的（官网或别人冒充）不理：回复也加不了密
    let Some(r) = r else { return };
    let Ok(pk) = chan_pub(&r) else { return };
    let m2 = me.clone();
    let Ok(Ok(sk)) = tokio::task::spawn_blocking(move || crate::carry::chan(&m2)).await else { return };
    let Ok(mut hs) = noise(&sk.to_bytes(), &pk, false) else { return };
    let mut p = vec![0u8; 65535];
    let Some(n) = B64.decode(d["m"].as_str().unwrap_or("")).ok().and_then(|m| hs.read_message(&m, &mut p).ok()) else {
        crate::elog!("[nuttle] 设备互访：{from} 发来的请求解不开（设备名册对不上），没理");
        return;
    };
    let rid = d["rid"].as_str().unwrap_or("").to_string();
    let req: Value = serde_json::from_slice(&p[..n]).unwrap_or(Value::Null);
    // 防重放：Noise KK 的首帧本身不防重放，官网存下一帧原样再发，写工具就会再执行一次。
    // 同一段密文只认一次（记 10 分钟）；带时间的超过 2 分钟不认（重启后内存清了也挡得住）。旧版本不带 at 的只按密文去重
    if replayed(d["m"].as_str().unwrap_or(""), req["at"].as_i64()) {
        crate::elog!("[nuttle] 设备互访：{from} 发来的请求是重放的或已过期，没理");
        return;
    }
    let name = r["name"].as_str().unwrap_or(from).to_string();
    let allowed = store::with_db(app, {
        let from = from.to_string();
        move |db| grant(db, &from).is_some()
    })
    .await;
    let reply = if !allowed {
        ask(app, from, &name).await;
        say("这台电脑还没允许你读它的囤囤鼠：已在那台的「待处理」里发了申请，用户点「允许」后再试")
    } else if let Some(_slot) = Slot::take(format!("{}|{from}", app.data.display())) {
        let mcp = mcp_of(app, from);
        match tokio::time::timeout(Duration::from_secs(55), crate::relay::call_once(&mcp, req["tool"].as_str().unwrap_or(""), req["args"].clone())).await {
            Ok(r) => r,
            Err(_) => say("这一次 55 秒没做完：缩小范围再试"),
        }
    } else {
        say(&format!("同时来的请求太多（最多 {BUSY} 个）：等前面的回来再发"))
    };
    let mut bytes = reply.to_string().into_bytes();
    if bytes.len() > MAX_REPLY {
        bytes = say("结果太大（超过 8 MB）：缩小范围再试，比如加 limit、换更具体的条件").to_string().into_bytes();
    }
    let parts: Vec<&[u8]> = if bytes.is_empty() { vec![&[][..]] } else { bytes.chunks(CHUNK).collect() };
    let total = parts.len();
    let mut buf = vec![0u8; 65535];
    let Ok(n) = hs.write_message(parts[0], &mut buf) else { return };
    let _ = send(app, from, json!({ "t": "r", "rid": rid, "i": 0, "n": total, "m": B64.encode(&buf[..n]) }));
    let Ok(mut t) = hs.into_transport_mode() else { return };
    for (i, part) in parts.iter().enumerate().skip(1) {
        let Ok(n) = t.write_message(part, &mut buf) else { return };
        let _ = send(app, from, json!({ "t": "r", "rid": rid, "i": i, "n": total, "m": B64.encode(&buf[..n]) }));
    }
}

/// 每台来访的电脑一套 MCP 会话（调用方定死为它）：按数据目录 + 设备编号分开（单测里一个进程有两台）
static MCPS: Mutex<Option<HashMap<String, crate::relay::CloudMcp>>> = Mutex::new(None);

fn mcp_of(app: &Shared, from: &str) -> crate::relay::CloudMcp {
    let key = format!("{}|{from}", app.data.display());
    let mut g = MCPS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).entry(key).or_insert_with(|| crate::relay::device_mcp(app, from)).clone()
}

/// 没允许的那台来读：在「待处理」里出一条申请（同一台在等的只留一条，被拒后一小时内不再出），弹系统通知
async fn ask(app: &Shared, from: &str, name: &str) {
    let (from, name2) = (from.to_string(), name.to_string());
    let fresh = store::with_db(app, move |db| {
        let busy: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM approvals WHERE action = 'device_access' AND json_extract(payload, '$.install') = ?1 AND (state = 'pending' OR (state = 'rejected' AND decided > ?2))",
                params![from, now() - 3600],
                |r| r.get(0),
            )
            .unwrap_or(1);
        if busy > 0 {
            return false;
        }
        db.execute(
            "INSERT INTO approvals (action, payload, reason, created) VALUES ('device_access', ?1, ?2, ?3)",
            params![json!({ "install": from, "name": name2 }).to_string(), format!("「{name2}」想读这台的囤囤鼠（只读）"), now()],
        )
        .is_ok()
    })
    .await;
    if fresh {
        notify(app, name);
    }
}

/// 有 AI 交回了结果（mcp.rs hand_back）：弹系统通知，去「待处理」确认
pub(crate) fn notify_hand_back(app: &Shared, who: &str, title: &str) {
    use tauri_plugin_notification::NotificationExt;
    let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
    let (t, b) = if en { ("A result was handed back".to_string(), format!("{who}: “{title}”. Confirm it under Pending in Nuttle.")) } else { ("有结果交回来了".to_string(), format!("{who} 交回了「{title}」，在囤囤鼠首页「待处理」里确认")) };
    if let Some(h) = crate::win::handle() {
        if let Err(e) = h.notification().builder().title(t).body(b).show() {
            crate::elog!("[nuttle] 交回结果的通知没弹出来：{e}");
        }
    }
}

fn notify(app: &Shared, name: &str) {
    use tauri_plugin_notification::NotificationExt;
    let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
    let (title, body) = if en {
        ("A computer wants to read this one".to_string(), format!("“{name}” asks to read Nuttle on this computer (read only). Allow it under Pending in Nuttle."))
    } else {
        ("有电脑想读这台".to_string(), format!("「{name}」想读这台的囤囤鼠（只读）。在囤囤鼠首页「待处理」里点「允许」"))
    };
    if let Some(h) = crate::win::handle() {
        if let Err(e) = h.notification().builder().title(title).body(body).show() {
            crate::elog!("[nuttle] 设备访问申请的通知没弹出来：{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};

    /// 同一段密文第二次不认、过期的不认、旧版本不带时间的只按密文去重
    #[test]
    fn replayed_requests_are_dropped() {
        let t = crate::store::now();
        assert!(!replayed("密文甲", Some(t)));
        assert!(replayed("密文甲", Some(t)), "原样再发一次");
        assert!(replayed("密文乙", Some(t - 1000)), "超过 2 分钟");
        assert!(!replayed("密文丙", None));
        assert!(replayed("密文丙", None));
    }
    use tokio_tungstenite::tungstenite::Message;

    /// 假官网的 SyncHub：按连上时的 x-install 认设备，{to, d} 转给那台并带上 from；那台不在线回 gone（同 worker/index.js）
    async fn fake_hub() -> String {
        type Peers = std::sync::Arc<Mutex<HashMap<String, tokio::sync::mpsc::UnboundedSender<String>>>>;
        let peers: Peers = Default::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/api/v1/sync/live", l.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                let peers = peers.clone();
                tokio::spawn(async move {
                    let id = std::sync::Arc::new(Mutex::new(String::new()));
                    let id2 = id.clone();
                    let cb = move |req: &tokio_tungstenite::tungstenite::handshake::server::Request, res| {
                        *id2.lock().unwrap() = req.headers().get("x-install").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                        Ok(res)
                    };
                    let ws = tokio_tungstenite::accept_hdr_async(s, cb).await.unwrap();
                    let me = id.lock().unwrap().clone();
                    let (mut tx, mut rx) = ws.split();
                    let (out, mut q) = tokio::sync::mpsc::unbounded_channel::<String>();
                    peers.lock().unwrap().insert(me.clone(), out);
                    tokio::spawn(async move {
                        while let Some(m) = q.recv().await {
                            if tx.send(Message::Text(m.into())).await.is_err() {
                                break;
                            }
                        }
                    });
                    while let Some(Ok(Message::Text(t))) = rx.next().await {
                        let Ok(m) = serde_json::from_str::<Value>(&t) else { continue };
                        if m["who"] == true {
                            let g = peers.lock().unwrap();
                            let ids: Vec<&String> = g.keys().collect();
                            let _ = g[&me].send(json!({ "from": "", "d": { "t": "who", "rid": m["rid"], "ids": ids } }).to_string());
                            continue;
                        }
                        let to = m["to"].as_str().unwrap_or("").to_string();
                        let g = peers.lock().unwrap();
                        match g.get(&to) {
                            Some(p) => {
                                let _ = p.send(json!({ "from": me, "d": m["d"] }).to_string());
                            }
                            None => {
                                let _ = g[&me].send(json!({ "from": to, "d": { "t": "gone", "rid": m["d"]["rid"] } }).to_string());
                            }
                        }
                    }
                    peers.lock().unwrap().remove(&me);
                });
            }
        });
        url
    }

    fn mk(n: &str) -> (Shared, store::TempDir, String) {
        let d = std::env::temp_dir().join(format!("nuttle-devlink-{n}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let app = std::sync::Arc::new(store::open(d.clone()).unwrap());
        let id = format!("test-devlink-{n}-{}", std::process::id());
        store::set_setting(&app.db(), "install_id", &id).unwrap();
        // 开着同步：别的单测改同步开关时会叫醒推送通道核对，没开着就自己断开了
        store::set_setting(&app.db(), "carry", r#"{"on":true}"#).unwrap();
        (app, store::TempDir(d), id)
    }

    fn text(v: &Value) -> String {
        v["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect()
    }

    /// 两台电脑互访走一遍：没允许 → 那台出申请；允许后能读；不含微信聊天时读不到微信；
    /// 经本机 MCP 带 device 读、出处带上设备、拿出处再查自动问回那台；只读时写被挡；名册对不上解不开；那台不在线立即知道
    #[tokio::test(flavor = "multi_thread")]
    async fn two_computers_read_each_other() {
        const BIRD: &str = "金丝雀DV9";
        let url = fake_hub().await;
        let (a, _da, ida) = mk("a");
        let (b, _db, idb) = mk("b");
        let p = |id: &str| B64.encode(x25519_dalek::PublicKey::from(&crate::carry::chan(id).unwrap()).as_bytes());
        let roster = json!({ ida.clone(): { "name": "办公室 Mac", "chan": p(&ida) }, idb.clone(): { "name": "家里 Windows", "chan": p(&idb) } });
        for app in [&a, &b] {
            store::set_setting(&app.db(), "carry_roster", &roster.to_string()).unwrap();
        }
        {
            let db = a.db();
            let ins = "INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES (?1, ?2, ?3, 't', ?4, 'c', 1, 1)";
            db.execute(ins, params!["xiaohongshu", "note", "n1", json!({ "title": "小红书正常" }).to_string()]).unwrap();
            db.execute(ins, params!["wechat-local", "message", "m1", json!({ "text": BIRD }).to_string()]).unwrap();
            db.execute("INSERT INTO work_projects (name, created, updated) VALUES ('官网改版项目', 1, 1)", []).unwrap();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, status, created, updated) VALUES (1, 'wechat-local', 'g1', 'need', '同一帖子只显示一次预览图', 'raised', 1, 1)", []).unwrap();
        }
        for (app, id) in [(a.clone(), ida.clone()), (b.clone(), idb.clone())] {
            let u = url.clone();
            tokio::spawn(async move { crate::carry::live_session(&app, &u, "t", &id).await });
        }
        // 两台都连上（发送口登记好）再开始
        for _ in 0..100 {
            if super::hub(|h| h.len() >= 2) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // 0. 谁在线：B 看得到 A 在线
        let v = view_live(&b).await;
        assert_eq!(v["devices"][0]["online"], true, "{v}");
        // 1. 没允许：回一句话，A 的「待处理」里有一条申请（再来一次不重复）
        let (_, r) = call(&b, "办公室 Mac", "stats", json!({})).await.unwrap();
        assert!(text(&r).contains("还没允许"), "{r}");
        call(&b, &ida, "stats", json!({})).await.unwrap();
        let asks = |app: &Shared| store::count(&app.db(), "SELECT COUNT(*) FROM approvals WHERE action = 'device_access' AND state = 'pending'", []).unwrap();
        assert_eq!(asks(&a), 1);
        assert_eq!(view(&a.db())["devices"][0]["asking"], true);

        // 2. 允许（只读、全部）：读得到，微信也在
        set_grant(&a.db(), &idb, "read", None).unwrap();
        let (id, r) = call(&b, &ida, "query_entities", json!({})).await.unwrap();
        assert_eq!(id, ida);
        assert!(text(&r).contains("小红书正常") && text(&r).contains(BIRD), "{r}");
        // 2b. 交回结果：B 交给 A 的事项 → A「待处理」里一条（再交一次是替换）；A 确认 → 事项已交付、历史里有结果；B 查得到结果
        let hb = json!({ "item": 1, "summary": "同一帖子同类图片只留第一张预览", "links": ["https://example.com/pr/1"], "reply": "已上线，刷新后同一帖子只显示一张预览图" });
        call(&b, &ida, "hand_back", hb.clone()).await.unwrap();
        let (_, r) = call(&b, &ida, "hand_back", hb).await.unwrap();
        let aid = serde_json::from_str::<Value>(&text(&r)).unwrap()["approval_id"].as_i64().unwrap();
        let n = store::count(&a.db(), "SELECT COUNT(*) FROM approvals WHERE action = 'hand_back' AND state = 'pending'", []).unwrap();
        assert_eq!(n, 1, "同一事项再交一次是替换");
        let ap = crate::platforms::approval(&a.db(), aid).unwrap();
        assert_eq!((ap["payload"]["by"].as_str(), ap["payload"]["reply"].as_str()), (Some("家里 Windows"), Some("已上线，刷新后同一帖子只显示一张预览图")));
        crate::platforms::decide(&a, aid, true, "").await.unwrap();
        let (st, q): (String, String) = a.db().query_row("SELECT i.status, e.quote FROM work_items i JOIN work_events e ON e.item_id = i.id WHERE i.id = 1 ORDER BY e.id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(st, "delivered");
        assert!(q.contains("家里 Windows 交回") && q.contains("https://example.com/pr/1"), "{q}");
        let (_, r) = call(&b, &ida, "get_approval", json!({ "approval_id": aid })).await.unwrap();
        assert!(text(&r).contains("approved"), "{r}");
        // 3. 不含微信聊天：读不到微信
        set_grant(&a.db(), &idb, "read", Some("no_wechat")).unwrap();
        let (_, r) = call(&b, &ida, "query_entities", json!({})).await.unwrap();
        assert!(text(&r).contains("小红书正常") && !text(&r).contains(BIRD), "{r}");

        // 4. 经 B 本机的 MCP：工具带 device 参数；结果里的出处带上设备；拿这个出处不填 device 再查，自动问回 A
        let local = rmcp::transport::streamable_http_server::StreamableHttpService::new(
            {
                let b = b.clone();
                move || Ok(crate::mcp::McpServer::new(b.clone()))
            },
            rmcp::transport::streamable_http_server::session::local::LocalSessionManager::default().into(),
            Default::default(),
        );
        let r = crate::relay::call_once(&local, "search", json!({ "device": "办公室 Mac", "q": "小红书正常" })).await;
        let t = text(&r);
        let want = format!("nuttle@{ida}:xiaohongshu/note/n1");
        assert!(t.contains(&want), "出处带上设备：{t}");
        let r = crate::relay::call_once(&local, "get_thread", json!({ "ref": want })).await;
        assert!(text(&r).contains("小红书正常"), "按出处自动问回 A：{r}");
        // 只限本机的工具不能问别的电脑
        let r = crate::relay::call_once(&local, "export_all", json!({ "device": ida })).await;
        assert!(text(&r).contains("只限本机"), "{r}");
        // 5. 只读时写被挡（说清去哪放开）；访问记录在 A 上记在 device:<B> 名下
        let (_, r) = call(&b, &ida, "write_piece", json!({ "title": "x" })).await.unwrap();
        assert!(text(&r).contains("只读") && text(&r).contains("我的设备"), "{r}");
        let n = store::count(&a.db(), "SELECT COUNT(*) FROM mcp_calls WHERE caller = ?1", [format!("device:{idb}")]).unwrap();
        assert!(n >= 4, "{n}");

        // 6. 名册对不上（A 以为 B 的公钥是另一把）：A 解不开、不理，B 等不到回复
        let mut bad = roster.clone();
        bad[&idb]["chan"] = json!(B64.encode(x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from([7u8; 32])).as_bytes()));
        store::set_setting(&a.db(), "carry_roster", &bad.to_string()).unwrap();
        let e = call(&b, &ida, "stats", json!({})).await.unwrap_err();
        assert!(e.contains("没有回"), "{e}");
        store::set_setting(&a.db(), "carry_roster", &roster.to_string()).unwrap();

        // 7. 名册里有、但不在线：官网回 gone，立即知道
        let mut more = roster.clone();
        more["test-devlink-off"] = json!({ "name": "关机的那台", "chan": p(&ida) });
        store::set_setting(&b.db(), "carry_roster", &more.to_string()).unwrap();
        let v = view_live(&b).await;
        let off = v["devices"].as_array().unwrap().iter().find(|d| d["name"] == "关机的那台").unwrap().clone();
        assert_eq!(off["online"], false, "{v}");
        let t0 = std::time::Instant::now();
        let e = call(&b, "关机的那台", "stats", json!({})).await.unwrap_err();
        assert!(e.contains("不在线") && t0.elapsed() < Duration::from_secs(2), "{e}");
        // 不允许了：又读不到
        set_grant(&a.db(), &idb, "none", None).unwrap();
        let (_, r) = call(&b, &ida, "stats", json!({})).await.unwrap();
        assert!(text(&r).contains("还没允许"), "{r}");

        for id in [&ida, &idb] {
            if let Ok(e) = keyring::Entry::new("dev.nuttle.desktop", &format!("carry:{id}:chan")) {
                let _ = e.delete_credential();
            }
        }
    }
}
