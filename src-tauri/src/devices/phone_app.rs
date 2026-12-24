//! 手机 App 的电脑这头（字段）。
//! 配对：二维码里放配对编号、电脑临时 P-256 公钥和一次性密钥 s；手机的 hello 经官网 SyncHub 到这里，两头各自算出上下行钥匙与核对码。
//! 之后每条消息都是信封（AES-256-GCM，附加校验带编号 / 方向 / 序号），经推送通道（`carry::live_loop`）收发，官网只见密文。
//! 本次只做配对与连接：开会话 / 说话 / 答请求要的项目与驱动，先回 `error`，一览回空表。

use std::collections::HashMap;
use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use hmac::{Hmac, Mac};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{now, Shared};

const B64U: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
const V: &str = "nuttle-phone-v2";
const PROTO: i64 = 2;
/// 二维码 10 分钟有效；刚配上的那部在抽屉里显示核对码多久
const TTL: i64 = 600;
const SERVICE: &str = "dev.nuttle.desktop";
const KEYS_USER: &str = "phone_keys";

// ── 加密（06 第二、三节）──

fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let mut x = <Hmac<Sha256> as Mac>::new_from_slice(salt).expect("HMAC 任意长度的钥匙都行");
    x.update(ikm);
    let prk = x.finalize().into_bytes();
    let (mut out, mut t, mut i) = (Vec::new(), Vec::new(), 1u8);
    while out.len() < len {
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&prk).expect("HMAC");
        m.update(&t);
        m.update(info);
        m.update(&[i]);
        t = m.finalize().into_bytes().to_vec();
        out.extend_from_slice(&t);
        i += 1;
    }
    out.truncate(len);
    out
}

#[derive(Clone, Copy)]
struct Keys {
    up: [u8; 32],
    down: [u8; 32],
}

/// 电脑一侧推导：Z = ECDH(d_pc, Qph) 的 x 坐标；OKM = HKDF(Z, s, "nuttle-phone-v2" ‖ id ‖ Qpc ‖ Qph, 64)；核对码 = SHA-256("… code" ‖ OKM) 前 4 字节大端 mod 10000
fn derive(d: &SecretKey, id: &[u8], qpc: &[u8], s: &[u8], qph: &[u8]) -> Result<(Keys, String), String> {
    let ph = PublicKey::from_sec1_bytes(qph).map_err(|_| "手机公钥无效")?;
    let z = p256::ecdh::diffie_hellman(d.to_nonzero_scalar(), ph.as_affine());
    let okm = hkdf(z.raw_secret_bytes().as_slice(), s, &[V.as_bytes(), id, qpc, qph].concat(), 64);
    let h = Sha256::digest([format!("{V} code").as_bytes(), &okm].concat());
    let code = format!("{:04}", u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 10000);
    let (mut up, mut down) = ([0u8; 32], [0u8; 32]);
    up.copy_from_slice(&okm[..32]);
    down.copy_from_slice(&okm[32..]);
    Ok((Keys { up, down }, code))
}

/// 配对口令 a = HKDF(s, 空, "nuttle-phone-v2 auth", 32)；官网只存 SHA-256(a)
fn auth(s: &[u8]) -> Vec<u8> {
    hkdf(s, &[], format!("{V} auth").as_bytes(), 32)
}

fn aad(p: &str, d: &str, s: i64) -> String {
    format!("{V}|{p}|{d}|{s}")
}

fn seal_iv(key: &[u8; 32], iv: &[u8; 12], aad: &str, plain: &[u8]) -> String {
    let ct = Aes256Gcm::new(key.into()).encrypt(Nonce::from_slice(iv), Payload { msg: plain, aad: aad.as_bytes() }).expect("加密失败");
    B64U.encode([iv.as_slice(), &ct].concat())
}

fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> String {
    seal_iv(key, &crate::carry::random::<12>(), aad, plain)
}

fn open(key: &[u8; 32], aad: &str, c: &str) -> Option<Vec<u8>> {
    let b = B64U.decode(c).ok()?;
    if b.len() < 28 {
        return None;
    }
    Aes256Gcm::new(key.into()).decrypt(Nonce::from_slice(&b[..12]), Payload { msg: &b[12..], aad: aad.as_bytes() }).ok()
}

// ── 本机状态：等扫码的只在内存；钥匙在钥匙串（读一次留在内存，不拿着库锁读） ──

struct Pending {
    id: [u8; 16],
    p: String,
    s: [u8; 32],
    d: SecretKey,
    qpc: Vec<u8>,
    url: String,
    expires: i64,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// 刚配上的：配对编号、核对码、什么时候（抽屉那一行显示核对码）
static JUST: Mutex<Option<(String, String, i64)>> = Mutex::new(None);
/// 最近一次没配上的原因（版本对不上）；抽屉显示 10 分钟或到下一次配对
static PAIR_ERR: Mutex<Option<(String, i64)>> = Mutex::new(None);
/// 此刻连着官网的手机（官网 peer 帧）
static ONLINE: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
static KEYS: Mutex<Option<HashMap<String, Keys>>> = Mutex::new(None);

/// 带通知、官网还没回「收到」的信封。连接断着时发不出去、或发进了已经断掉的连接，重新连上先按原信封补发
/// （官网按序号去重，06 第三节）。原来直接丢：2026-12 有 8 天丢了 150 条，含「等你批准」「做完了」
struct Held { data: String, p: String, s: i64, about: String, at: i64, frame: String }
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());
/// 最多留几条、留多久
const HELD_MAX: usize = 50;
const HELD_SECS: i64 = 12 * 3600;

/// 这条说的是哪件事：同一件事有了更新的消息（已在电脑上批准、任务已往下走），旧通知就不补发
fn about(msg: &Value) -> String {
    msg["rid"].as_str().map(String::from).or_else(|| msg["card"]["id"].as_i64().map(|i| format!("task{i}"))).unwrap_or_default()
}

/// 要补发的，按原来的顺序。推送通道一连上、登记发送口之前取（官网不收比已收过的更小的序号）
pub(crate) fn unsent(app: &Shared) -> Vec<String> {
    let dir = app.data.display().to_string();
    let mut g = lock(&HELD);
    g.retain(|h| now() - h.at < HELD_SECS);
    g.iter().filter(|h| h.data == dir).map(|h| h.frame.clone()).collect()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn keys_all() -> HashMap<String, Keys> {
    let mut g = lock(&KEYS);
    if g.is_none() {
        let raw = keyring::Entry::new(SERVICE, KEYS_USER).ok().and_then(|e| e.get_password().ok()).unwrap_or_default();
        let v: Value = serde_json::from_str(&raw).unwrap_or(json!({}));
        let k = |x: &Value| hex::decode(x.as_str().unwrap_or("")).ok().and_then(|b| <[u8; 32]>::try_from(b).ok());
        let m = v.as_object().into_iter().flatten().filter_map(|(p, x)| Some((p.clone(), Keys { up: k(&x["up"])?, down: k(&x["down"])? }))).collect();
        *g = Some(m);
    }
    g.clone().unwrap_or_default()
}

fn keys_save(m: HashMap<String, Keys>) -> Result<(), String> {
    let v: serde_json::Map<String, Value> = m.iter().map(|(p, k)| (p.clone(), json!({ "up": hex::encode(k.up), "down": hex::encode(k.down) }))).collect();
    keyring::Entry::new(SERVICE, KEYS_USER).map_err(|e| e.to_string())?.set_password(&Value::Object(v).to_string()).map_err(|e| format!("密钥无法存入钥匙串：{e}"))?;
    *lock(&KEYS) = Some(m);
    Ok(())
}

fn pending_live() -> bool {
    lock(&PENDING).as_ref().is_some_and(|p| p.expires > now())
}

/// 配着 App 手机或在等扫码：推送通道要连着
pub fn on(db: &Connection) -> bool {
    pending_live() || db.query_row("SELECT 1 FROM phone_pairs LIMIT 1", [], |_| Ok(())).is_ok()
}

fn qr(url: &str) -> Option<String> {
    let c = qrcode::QrCode::new(url.as_bytes()).ok()?;
    Some(c.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build())
}

/// 设置抽屉要的：phones 和 pairing
pub fn view(db: &Connection) -> Value {
    let online = lock(&ONLINE).clone().unwrap_or_default();
    let just = lock(&JUST).clone().filter(|j| j.2 + TTL > now());
    let phones: Vec<Value> = db
        .prepare("SELECT id, name, platform, model, app, paired_at, seen FROM phone_pairs ORDER BY paired_at")
        .and_then(|mut s| {
            s.query_map([], |r| {
                let id: String = r.get(0)?;
                Ok(json!({ "id": id, "name": r.get::<_, String>(1)?, "platform": r.get::<_, String>(2)?, "model": r.get::<_, Option<String>>(3)?,
                    "app": r.get::<_, String>(4)?, "paired_at": r.get::<_, i64>(5)?, "seen": r.get::<_, Option<i64>>(6)?,
                    "on": online.get(&id).copied().unwrap_or(false),
                    "code": just.as_ref().filter(|j| j.0 == id).map(|j| j.1.clone()) }))
            })?
            .collect()
        })
        .unwrap_or_default();
    let pairing = lock(&PENDING).as_ref().filter(|p| p.expires > now()).map(|p| json!({ "qr": qr(&p.url), "url": p.url, "expires": p.expires }));
    let pair_err = lock(&PAIR_ERR).clone().filter(|e| e.1 + TTL > now()).map(|e| e.0);
    json!({ "phones": phones, "pairing": pairing, "pair_err": pair_err })
}

fn sha_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// 配一部手机：在官网登记口令摘要（10 分钟），回二维码。已有在等的先取消
pub async fn pair(app: &Shared) -> Result<Value, String> {
    let tok = crate::account::token().ok_or(crate::account::NEED_LOGIN)?;
    cancel(app).await.ok();
    *lock(&PAIR_ERR) = None;
    let id = crate::carry::random::<16>();
    let s = crate::carry::random::<32>();
    let d = loop {
        if let Ok(k) = SecretKey::from_slice(&crate::carry::random::<32>()) {
            break k;
        }
    };
    let qpc = d.public_key().to_encoded_point(true).as_bytes().to_vec();
    let (base, install) = {
        let db = app.db();
        (crate::account::base(&db), crate::feedback::install_id(&db))
    };
    let p = B64U.encode(id);
    let (st, r) = crate::account::call(&base, "/api/v1/phone/pair/start", json!({ "token": tok, "install_id": install, "id": p, "auth": sha_hex(&auth(&s)) })).await?;
    if st != 200 {
        return Err(crate::account::fail(&r, "官网登记配对失败，稍后重试"));
    }
    let url = format!("{base}/p#2.{p}.{}.{}", B64U.encode(&qpc), B64U.encode(s));
    let expires = r["expires"].as_i64().unwrap_or(now() + TTL);
    *lock(&PENDING) = Some(Pending { id, p, s, d, qpc, url: url.clone(), expires });
    // 推送通道要连着，等手机的 hello
    crate::carry::live_kick();
    Ok(json!({ "qr": qr(&url), "url": url, "expires": expires }))
}

/// 取消等扫码：官网那条也删掉（收回接口对等扫码的同样有效）
pub async fn cancel(app: &Shared) -> Result<Value, String> {
    let Some(p) = lock(&PENDING).take().map(|x| x.p) else { return Ok(json!({ "ok": true })) };
    crate::carry::live_kick();
    if let Some(tok) = crate::account::token() {
        let base = crate::account::base(&app.db());
        let _ = crate::account::call(&base, "/api/v1/phone/revoke", json!({ "token": tok, "id": p })).await;
    }
    Ok(json!({ "ok": true }))
}

fn forget(db: &Connection, p: &str) -> Result<(), String> {
    db.execute("DELETE FROM phone_pairs WHERE id = ?1", [p]).map_err(|e| e.to_string())?;
    lock(&ONLINE).get_or_insert_with(HashMap::new).remove(p);
    Ok(())
}

fn drop_keys(p: &str) {
    let mut m = keys_all();
    if m.remove(p).is_some() {
        if let Err(e) = keys_save(m) {
            crate::elog!("[nuttle] 手机：{e}");
        }
    }
}

/// 收回一部：本机先删钥匙（这部手机发来的再也解不开），再叫官网断开、清队列；官网失败记下来，下次打开抽屉再试
pub async fn revoke(app: &Shared, p: &str) -> Result<Value, String> {
    {
        let db = app.db();
        if db.query_row("SELECT 1 FROM phone_pairs WHERE id = ?1", [p], |_| Ok(())).optional().map_err(|e| e.to_string())?.is_none() {
            return Err("没有该手机".into());
        }
        forget(&db, p)?;
    }
    drop_keys(p);
    crate::carry::live_kick();
    match revoke_remote(app, p).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => {
            let db = app.db();
            let mut left: Vec<String> = serde_json::from_str(&crate::store::setting(&db, "phone_revoke_retry", "[]")).unwrap_or_default();
            left.push(p.to_string());
            crate::store::set_setting(&db, "phone_revoke_retry", &json!(left).to_string()).map_err(|e| e.to_string())?;
            Err(format!("本机已作废，稍后自动重试收回：{e}"))
        }
    }
}

async fn revoke_remote(app: &Shared, p: &str) -> Result<(), String> {
    let tok = crate::account::token().ok_or("未登录")?;
    let base = crate::account::base(&app.db());
    let (st, r) = crate::account::call(&base, "/api/v1/phone/revoke", json!({ "token": tok, "id": p })).await?;
    // 404 = 官网上已经没有了，也算收回了
    if st == 200 || st == 404 { Ok(()) } else { Err(crate::account::fail(&r, "官网收回失败")) }
}

/// 上次官网没收回成功的，再试一次（打开设置抽屉时）
pub async fn retry_revokes(app: &Shared) {
    let left: Vec<String> = serde_json::from_str(&crate::store::setting(&app.db(), "phone_revoke_retry", "[]")).unwrap_or_default();
    if left.is_empty() {
        return;
    }
    let mut still = Vec::new();
    for p in left {
        if revoke_remote(app, &p).await.is_err() {
            still.push(p);
        }
    }
    let _ = crate::store::set_setting(&app.db(), "phone_revoke_retry", &json!(still).to_string());
}

// ── 收发（06 第三、四节）──

/// 发一条给手机：下一个序号、加密、经推送通道发出。推送通道没连上就报错（这条不留，手机上线会再要一览）
pub(crate) fn send(app: &Shared, p: &str, msg: Value) -> Result<(), String> {
    send_n(app, p, msg, None)
}

/// 发给每部配着的手机；note = 要通知时的预览 {title, body, cat, rid?, always?, session?}（信封 n = 1，预览用 k_down 加密进 w）
pub fn broadcast(app: &Shared, msg: Value, note: Option<Value>) {
    let a = about(&msg);
    if !a.is_empty() {
        lock(&HELD).retain(|h| h.about != a);
    }
    let ps: Vec<String> = app.db().prepare("SELECT id FROM phone_pairs").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).unwrap_or_default();
    for p in ps {
        if let Err(e) = send_n(app, &p, msg.clone(), note.as_ref()) {
            crate::elog!("[nuttle] 手机：发给 {p} 失败：{e}");
        }
    }
}

/// 一条消息的明文上限：官网整个信封限 64 KB（加密后 base64 涨三分之一，再加信封本身与通知预览）
const PLAIN_MAX: usize = 47_000;

/// 太大的官网整条拒收，手机上看到的一直是旧的（2026-12-22 真实数据：五份周报草稿加起来就超，待处理清单更新不了；
/// 长会话翻不开历史、1.6 万字的中文回复整条丢）。翻历史的先去掉最早几条（more：手机往上翻时再要，不丢）；
/// 其余把长文字截短，还放不下才去掉排在最后的。手机上的推送、改稿用的是电脑里的原文，截短只影响预览
fn fit(mut msg: Value) -> Value {
    let big = |m: &Value| m.to_string().len() > PLAIN_MAX;
    let list = ["events", "items", "sessions"].into_iter().find(|k| msg[*k].is_array()).unwrap_or("");
    let left = |m: &Value| m[list].as_array().map_or(0, Vec::len);
    let hist = msg["t"].as_str().is_some_and(|t| t.ends_with("hist"));
    while hist && left(&msg) > 1 && big(&msg) {
        if let Some(l) = msg[list].as_array_mut() { l.remove(0); }
        msg["more"] = json!(true);
    }
    for n in [12000, 8000, 4000, 2000, 1000, 500] {
        if !big(&msg) { return msg; }
        shorten(&mut msg, n);
    }
    while left(&msg) > 1 && big(&msg) {
        if let Some(l) = msg[list].as_array_mut() { l.pop(); }
    }
    msg
}

/// 超过 n 个字的文字都截到 n 个字（网址不动）
fn shorten(v: &mut Value, n: usize) {
    match v {
        Value::String(s) if !s.starts_with("http") => {
            if let Some((i, _)) = s.char_indices().nth(n) {
                s.truncate(i);
                s.push_str("…（完整内容在电脑上）");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| shorten(x, n)),
        Value::Object(o) => o.values_mut().for_each(|x| shorten(x, n)),
        _ => {}
    }
}

fn send_n(app: &Shared, p: &str, msg: Value, note: Option<&Value>) -> Result<(), String> {
    // 取序号到发出去不能被另一条插队：官网把比已收过的更小的序号当成重发，不再转给手机
    static ORDER: Mutex<()> = Mutex::new(());
    let (msg, about) = { let a = about(&msg); (fit(msg), a) };
    let _order = lock(&ORDER);
    let k = keys_all().get(p).copied().ok_or("没有该手机的密钥")?;
    let s: i64 = {
        let db = app.db();
        let s = db.query_row("SELECT down_next FROM phone_pairs WHERE id = ?1", [p], |r| r.get(0)).map_err(|_| "没有该手机")?;
        db.execute("UPDATE phone_pairs SET down_next = down_next + 1 WHERE id = ?1", [p]).map_err(|e| e.to_string())?;
        s
    };
    let c = seal(&k.down, &aad(p, "d", s), msg.to_string().as_bytes());
    let mut e = json!({ "v": 2, "p": p, "d": "d", "s": s, "n": 0, "c": c });
    if let Some(n) = note {
        // 预览明文 ≤ 1,000 字节：正文按字截短
        let mut n = n.clone();
        while n.to_string().len() > 1000 {
            let b = n["body"].as_str().unwrap_or("").chars().collect::<Vec<_>>();
            if b.is_empty() { break; }
            n["body"] = json!(b[..b.len() * 3 / 4].iter().collect::<String>());
        }
        e["n"] = json!(1);
        e["w"] = json!(seal(&k.down, &format!("{}|w", aad(p, "d", s)), n.to_string().as_bytes()));
    }
    let frame = json!({ "e": e }).to_string();
    if note.is_some() {
        let mut g = lock(&HELD);
        if g.len() >= HELD_MAX { g.remove(0); }
        g.push(Held { data: app.data.display().to_string(), p: p.into(), s, about, at: now(), frame: frame.clone() });
    }
    // 留着的连上后补发，不算失败
    crate::devlink::hub_raw(app, frame).or_else(|e| if note.is_some() { Ok(()) } else { Err(e) })
}

/// 推送通道上收到的手机帧（`carry::live_loop` 认出来交给这里）
pub fn is_frame(v: &Value) -> bool {
    ["hello", "e", "sent", "delivered", "expired", "peer", "bye", "err", "cancelled"].iter().any(|k| v.get(k).is_some())
}

pub fn incoming(app: &Shared, v: Value) {
    // 信封就在收信这一条线上按到达的先后认：每帧各开一个任务的话，后到的先跑完，先到的就被当成重发丢掉，
    // 手机上却照样是「已送达」（2026-12-24 真机：手机重连时先补发一句回复、紧跟着要一览，回复没了）
    if let (None, Some(e)) = (v.get("hello"), v.get("e")) {
        if let Err(e) = envelope(app, e) {
            crate::elog!("[nuttle] 手机：{e}");
        }
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(e) = handle(&app, &v).await {
            crate::elog!("[nuttle] 手机：{e}");
        }
    });
}

async fn handle(app: &Shared, v: &Value) -> Result<(), String> {
    if let Some(h) = v.get("hello") {
        return hello(app, h["pub"].as_str().unwrap_or(""), &v["e"]).await;
    }
    if let Some(x) = v.get("peer") {
        let p = x["p"].as_str().unwrap_or("").to_string();
        let on = x["on"] == true;
        lock(&ONLINE).get_or_insert_with(HashMap::new).insert(p.clone(), on);
        if on {
            let known = app.db().execute("UPDATE phone_pairs SET seen = ?1 WHERE id = ?2", params![now(), p]).unwrap_or(0) > 0;
            // 手机上线就发一览
            if known {
                send(app, &p, state(app))?;
            }
        }
        return Ok(());
    }
    if let Some(x) = v.get("bye") {
        let p = x["p"].as_str().unwrap_or("");
        forget(&app.db(), p)?;
        drop_keys(p);
        crate::carry::live_kick();
        return Ok(());
    }
    if let Some(x) = v.get("err") {
        // 官网说这条配对不在了（发给已收回的）：本机也删掉
        if x["code"] == "revoked" {
            if let Some(p) = x["p"].as_str() {
                forget(&app.db(), p)?;
                drop_keys(p);
            }
        }
        return Err(format!("官网：{} {}", x["code"].as_str().unwrap_or(""), x["msg"].as_str().unwrap_or("")));
    }
    if let Some(x) = v.get("sent") {
        lock(&HELD).retain(|h| x["p"] != h.p.as_str() || x["s"] != h.s);
        return Ok(());
    }
    if let Some(x) = v.get("expired") {
        crate::elog!("[nuttle] 手机：发往 {} 的第 {} 条排队超时作废", x["p"].as_str().unwrap_or(""), x["s"]);
    }
    Ok(())
}

/// 等扫码时手机发来 hello：推导钥匙、解开 hello、发通行证、记下这部手机
async fn hello(app: &Shared, qph_b64: &str, e: &Value) -> Result<(), String> {
    let p = e["p"].as_str().unwrap_or("").to_string();
    let (keys, code, s1) = {
        let g = lock(&PENDING);
        let Some(pd) = g.as_ref().filter(|x| x.p == p && x.expires > now()) else { return Err("收到不是当前二维码的 hello，丢掉".into()) };
        let qph = B64U.decode(qph_b64).map_err(|_| "手机公钥格式无效")?;
        let (k, code) = derive(&pd.d, &pd.id, &pd.qpc, &pd.s, &qph)?;
        (k, code, e["s"].as_i64().unwrap_or(0))
    };
    if e["v"] != 2 || e["d"] != "u" || s1 < 1 {
        return Err("hello 信封格式无效".into());
    }
    let plain = open(&keys.up, &aad(&p, "u", s1), e["c"].as_str().unwrap_or("")).ok_or("hello 无法解密（密钥不匹配），已丢弃")?;
    let m: Value = serde_json::from_slice(&plain).map_err(|_| "hello 不是 JSON")?;
    if m["t"] != "hello" {
        return Err("第一条不是 hello".into());
    }
    let cut = |k: &str, n: usize| m[k].as_str().map(|s| s.chars().take(n).collect::<String>());
    // 版本不对（06 第二节「版本对不上」②）：不发 welcome、不确认配对，用这把下行钥匙发一条 error proto 带上电脑的版本，
    // 手机比大小决定提示更新哪一边；这张二维码作废（等 5 秒让手机读完再叫官网删），抽屉里写一行原因
    if m["proto"].as_i64() != Some(PROTO) {
        let theirs = m["proto"].as_i64().unwrap_or(0);
        let fix = if theirs > PROTO { "请更新电脑上的囤囤鼠" } else { "请更新手机上的囤囤鼠 App" };
        let msg = json!({ "t": "error", "code": "proto", "proto": PROTO, "msg": if theirs > PROTO { "请更新电脑上的囤囤鼠" } else { "请更新 App" }, "at": now() });
        let c = seal(&keys.down, &aad(&p, "d", 1), msg.to_string().as_bytes());
        crate::devlink::hub_raw(app, json!({ "e": { "v": 2, "p": p, "d": "d", "s": 1, "n": 0, "c": c } }).to_string())?;
        *lock(&PENDING) = None;
        *lock(&PAIR_ERR) = Some((format!("配对未完成：手机 App 的协议版本是 {theirs}，本机是 {PROTO}。{fix}"), now()));
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let _ = revoke_remote(&app, &p).await;
            crate::carry::live_kick();
        });
        return Ok(());
    }
    let platform = cut("platform", 16).filter(|x| x == "ios" || x == "android").ok_or("hello 未注明手机类型")?;
    let c = crate::carry::random::<32>();
    let tok = crate::account::token().ok_or(crate::account::NEED_LOGIN)?;
    let base = crate::account::base(&app.db());
    let (st, r) = crate::account::call(&base, "/api/v1/phone/pair/done", json!({ "token": tok, "id": p, "cred": sha_hex(&c) })).await?;
    if st != 200 {
        return Err(crate::account::fail(&r, "官网确认配对失败"));
    }
    let mut all = keys_all();
    all.insert(p.clone(), keys);
    keys_save(all)?;
    {
        let db = app.db();
        db.execute(
            "INSERT OR REPLACE INTO phone_pairs (id, name, platform, model, app, paired_at, seen, up_last, down_next) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, 1)",
            params![p, cut("name", 60).unwrap_or_else(|| "手机".into()), platform, cut("model", 60), cut("app", 20).unwrap_or_default(), now(), s1],
        )
        .map_err(|e| e.to_string())?;
    }
    *lock(&PENDING) = None;
    *lock(&JUST) = Some((p.clone(), code, now()));
    lock(&ONLINE).get_or_insert_with(HashMap::new).insert(p.clone(), true);
    let pc = crate::carry::device_name();
    send(app, &p, json!({ "t": "welcome", "cred": B64U.encode(c), "pc": { "name": pc, "os": std::env::consts::OS }, "proto": PROTO, "at": now() }))?;
    crate::devlink::hub_raw(app, json!({ "ack": { "p": p, "d": "u", "s": s1 } }).to_string())?;
    send(app, &p, state(app))
}

/// 项目与会话一览（项目会话模块）
fn state(app: &Shared) -> Value {
    crate::agent::state(&app.db())
}

/// 要按先后做的归一条道：同一个会话的几句（电脑关着时攒下的，开机后一起到）、一次分享的几块、重发的「开会话」（等前一次开完才认得出）。
/// 停止、批准这些不排，马上做
fn lane(m: &Value) -> Option<String> {
    let k = match m["t"].as_str()? {
        "say" | "set" | "live" => "session",
        "open" | "share_part" | "share" => "cid",
        _ => return None,
    };
    m[k].as_str().map(String::from)
}

/// 同一条道上，前一件做完再做后一件；不同的道互不等
fn in_turn(lane: Option<String>, job: impl std::future::Future<Output = ()> + Send + 'static) {
    static LAST: Mutex<Option<HashMap<String, tokio::task::JoinHandle<()>>>> = Mutex::new(None);
    let Some(k) = lane else {
        tokio::spawn(job);
        return;
    };
    let mut g = lock(&LAST);
    let last = g.get_or_insert_with(HashMap::new);
    last.retain(|_, h| !h.is_finished());
    let before = last.remove(&k);
    last.insert(k, tokio::spawn(async move {
        if let Some(h) = before {
            let _ = h.await;
        }
        job.await;
    }));
}

/// 上行信封：只认解得开、序号更大的，所以必须按到达的先后一封封来（见 `incoming`）；认下就回 ack
fn envelope(app: &Shared, e: &Value) -> Result<(), String> {
    let p = e["p"].as_str().unwrap_or("").to_string();
    let s = e["s"].as_i64().unwrap_or(0);
    let Some(k) = keys_all().get(&p).copied() else { return Err(format!("{p} 不是配着的手机，丢掉")) };
    let last: i64 = app.db().query_row("SELECT up_last FROM phone_pairs WHERE id = ?1", [&p], |r| r.get(0)).map_err(|_| "没有该手机")?;
    if e["v"] != 2 || e["d"] != "u" {
        return Err("信封版本或方向无效，已丢弃".into());
    }
    // 重放 / 重发：收过的确认一下就行，不再做一次
    if s <= last {
        return crate::devlink::hub_raw(app, json!({ "ack": { "p": p, "d": "u", "s": last } }).to_string());
    }
    let plain = open(&k.up, &aad(&p, "u", s), e["c"].as_str().unwrap_or("")).ok_or("信封无法解密（序号或密钥不匹配），已丢弃")?;
    // 以「真的更新到了」为准：同一个信封几乎同时到两份时，两边都读到旧的 up_last，只有一边改得动
    let n = app.db().execute("UPDATE phone_pairs SET up_last = ?1 WHERE id = ?2 AND up_last < ?1", params![s, p]).map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    // 已经认下了，确认没发出去（推送通道刚断）也往下做：官网重连后再发来的，会被当成收过的
    if let Err(e) = crate::devlink::hub_raw(app, json!({ "ack": { "p": p, "d": "u", "s": s } }).to_string()) {
        crate::elog!("[nuttle] 手机：第 {s} 条的确认没发出去：{e}");
    }
    let m: Value = serde_json::from_slice(&plain).unwrap_or(Value::Null);
    // 交给项目会话模块：开会话要起进程，放到后台做；回给发来的这部手机
    let app = app.clone();
    in_turn(lane(&m), async move {
        let r = match crate::agent::from_phone(&app, &p, &m).await {
            Ok(Some(v)) => send(&app, &p, v),
            Ok(None) => Ok(()),
            Err((code, msg)) => send(&app, &p, json!({ "t": "error", "cid": m["cid"], "rid": m["rid"], "code": code, "msg": msg, "at": now() })),
        };
        if let Err(e) = r {
            crate::elog!("[nuttle] 手机：{e}");
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 发给手机的都放得进官网的信封：历史去掉最早的还能往上翻，草稿截短、卡片一张不少，长回复不丢
    #[test]
    fn messages_fit_the_relay_envelope() {
        let sealed = |m: &Value| json!({ "v": 2, "p": "A".repeat(22), "d": "d", "s": 99999, "n": 1, "c": seal(&[1; 32], "a", m.to_string().as_bytes()), "w": seal(&[1; 32], "a", &[b'x'; 1000]) }).to_string().len();
        let small = json!({ "t": "todo", "items": [{ "id": "a", "text": "短" }] });
        assert_eq!(fit(small.clone()), small, "放得下的一个字不动");
        let drafts: Vec<Value> = (0..5).map(|i| json!({ "id": format!("wd:{i}"), "text": "稿".repeat(12000), "url": format!("https://a.b/{}", "x".repeat(900)) })).collect();
        let m = fit(json!({ "t": "todo", "items": drafts }));
        assert!(sealed(&m) <= 64 * 1024);
        assert_eq!(m["items"].as_array().unwrap().len(), 5, "卡片一张不少");
        assert!(m["items"][0]["text"].as_str().unwrap().ends_with("（完整内容在电脑上）") && m["items"][0]["url"].as_str().unwrap().len() > 900, "只截文字，网址不动");
        let ev: Vec<Value> = (0..50).map(|i| json!({ "id": i, "kind": "text", "text": "话".repeat(1000) })).collect();
        let m = fit(json!({ "t": "hist", "events": ev, "more": false }));
        let l = m["events"].as_array().unwrap();
        assert!(sealed(&m) <= 64 * 1024 && m["more"] == true && l.len() > 10);
        assert_eq!((l.last().unwrap()["id"].as_i64(), l[0]["text"].as_str().unwrap().chars().count()), (Some(49), 1000), "留最新的，正文不截");
        let m = fit(json!({ "t": "event", "kind": "text", "text": "长".repeat(16000) }));
        assert!(sealed(&m) <= 64 * 1024 && m["text"].as_str().unwrap().chars().count() > 12000);
        let m = fit(json!({ "t": "todo", "items": (0..100).map(|i| json!({ "id": i, "text": "条".repeat(400) })).collect::<Vec<_>>() }));
        assert!(sealed(&m) <= 64 * 1024 && m["items"][0]["id"] == 0, "实在放不下才去掉排在最后的");
    }

    /// 断线时的通知：连上先按原顺序补发；官网回过收到的、电脑上已经处理过的、太久的不补
    #[tokio::test]
    async fn notes_wait_for_the_connection() {
        let d = crate::store::TempDir(std::env::temp_dir().join(format!("nuttle-held-{}", std::process::id())));
        let app = std::sync::Arc::new(crate::store::open(d.0.clone()).unwrap());
        let hold = |s: i64, about: &str, at: i64| lock(&HELD).push(Held { data: app.data.display().to_string(), p: "P".into(), s, about: about.into(), at, frame: format!("f{s}") });
        hold(1, "", now() - HELD_SECS - 1);
        for (s, a) in [(2, "r1"), (3, ""), (4, "task7"), (5, "r2")] { hold(s, a, now()); }
        handle(&app, &json!({ "sent": { "p": "P", "s": 3, "queued": true } })).await.unwrap();
        broadcast(&app, json!({ "t": "decided", "rid": "r1" }), None);
        broadcast(&app, json!({ "t": "task.card", "card": { "id": 7, "status": "done" } }), None);
        hold(6, "", now());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::devlink::hub_up(&app, tx);
        crate::devlink::hub_raw(&app, "新的".into()).unwrap();
        let got: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        crate::devlink::hub_down(&app);
        assert_eq!(got, ["f5", "f6", "新的"]);
        lock(&HELD).retain(|h| h.data != app.data.display().to_string());
    }

    /// 几封一起到（手机重连先补发一句、紧跟着要一览；电脑开机时攒着的几句）：一封不丢，同一条道上按先后做
    #[tokio::test(flavor = "multi_thread")]
    async fn a_burst_loses_nothing_and_keeps_order() {
        let d = crate::store::TempDir(std::env::temp_dir().join(format!("nuttle-burst-{}", std::process::id())));
        let app = std::sync::Arc::new(crate::store::open(d.0.clone()).unwrap());
        lock(&KEYS).get_or_insert_with(HashMap::new).insert("BURST".into(), Keys { up: [7; 32], down: [8; 32] });
        app.db().execute("INSERT INTO phone_pairs (id, name, platform, app, paired_at, seen, up_last, down_next) VALUES ('BURST', '手机', 'ios', '1', 1, 1, 0, 1)", []).unwrap();
        for s in 1..=100 {
            let m = if s % 5 == 1 { json!({ "t": "share", "cid": format!("c{s}"), "items": [{ "type": "text", "text": "一句" }] }) } else { json!({ "t": "hello" }) };
            incoming(&app, json!({ "e": { "v": 2, "p": "BURST", "d": "u", "s": s, "c": seal(&[7; 32], &aad("BURST", "u", s), m.to_string().as_bytes()) } }));
        }
        let order = std::sync::Arc::new(Mutex::new(vec![]));
        for i in 0..20u64 {
            let order = order.clone();
            in_turn(Some("会话".into()), async move {
                tokio::time::sleep(std::time::Duration::from_millis(20 - i)).await;
                lock(&order).push(i);
            });
        }
        let kept = || app.db().query_row("SELECT COUNT(*) FROM entities WHERE platform = 'phone'", [], |r| r.get::<_, i64>(0)).unwrap();
        for _ in 0..200 {
            if kept() == 20 && lock(&order).len() == 20 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(kept(), 20, "一封不丢");
        assert_eq!(*lock(&order), (0..20).collect::<Vec<_>>(), "前面的更慢，也等它做完");
    }

    /// 配对协议的测试向量，用 Node 22 的 node:crypto 独立算出；电脑端、App、通知扩展的单测都对同一组值
    const VECTORS: &str = r#"
# 输入
id     = 00 01 02 … 0f（16 字节）→ AAECAwQFBgcICQoLDA0ODw
s      = 20 21 22 … 3f（32 字节）→ ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8
d_pc   = 1111111111111111111111111111111111111111111111111111111111111111
d_ph   = 2222222222222222222222222222222222222222222222222222222222222222

# 输出
Qpc    = AgIX5hfwtkQ5KCePlpmeaaI6TywVK99tbN9m5bgCgtTt
Qph    = A9Zak5d8qj0bCBhS_1ennkZfFmBXcwS66tUF3TpIWJzz
Z      = ccfc261f58193c98ca4ad4a53bbac6f0ee29bc4d48438090446908622ca79af6
k_up   = 51bd6c0888e26e7cc31c9fb8defa72b7f47b07ea88fc1145ab7bac14fb948f0e
k_down = d26b049b4ba0dea3648aa975320461eecc1f262de1dde29a8397c332380bef48
code   = 0215
a      = tFfYtMWHAZE66rcYvpmLKCll5ax1yuWT_S-rpM4sCBs
a_hash = b92a5f5baba816b163a14ad61eb9c4a160bea1418fe08fed5f2ccc5a1cc02f0e
qr     = https://nuttle.dev/p#2.AAECAwQFBgcICQoLDA0ODw.AgIX5hfwtkQ5KCePlpmeaaI6TywVK99tbN9m5bgCgtTt.ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8

# hello：k_up，第 1 条上行
hello_iv  = 000102030405060708090a0b
hello_aad = nuttle-phone-v2|AAECAwQFBgcICQoLDA0ODw|u|1
hello_pt  = {"t":"hello","name":"iPhone 13 Pro","platform":"ios","app":"1.0.0","proto":2,"at":1793923200}
hello_c   = AAECAwQFBgcICQoLC1lktaiNNV55qe3cIUgnBKiLpSZ2fDEjpjraejTOZJTw-zvspwjFwV3THHdZjspphe4cvb1NXL9XaOESFVvhD2N4P7t34WW3hG5I8q8ECc6LENkCDx-k7ulBBnsYYxb9F6F4iXN9egznoAuuwg

# 通知预览：k_down，第 5 条下行
prev_iv   = 0c0d0e0f1011121314151617
prev_aad  = nuttle-phone-v2|AAECAwQFBgcICQoLDA0ODw|d|5|w
prev_pt   = {"title":"Claude Code","body":"要你批准：运行 git push","cat":"perm","rid":"r1","always":false}
prev_w    = DA0ODxAREhMUFRYXmkxah3sov0e712OJblcg8KK2QgLx1kLd5E2ZMoro_nrF6Jmkb4PQdsTOvj6NLBOpae5pcpG1wbBx_XwMzAFsD6A3mdO2wPl_gL58frIlaOJFs1QiHTBHqfjiMpi2U4Mc1wF53-qQWc5YNOGdL-PqZ_qczlYFwQ

# 反例：hello_aad 的序号改成 2 → 解密失败
"#;
    fn vector(k: &str) -> String {
        VECTORS.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.trim_start().strip_prefix('=')).map(|v| v.trim().to_string())).unwrap_or_else(|| panic!("没有 {k}"))
    }
    fn unhex(s: &str) -> Vec<u8> {
        hex::decode(s.replace(' ', "")).unwrap()
    }

    #[test]
    fn test_vectors() {
        let id: Vec<u8> = (0u8..16).collect();
        let s: Vec<u8> = (0x20u8..0x40).collect();
        assert_eq!(B64U.encode(&id), vector("id").rsplit("→ ").next().unwrap());
        let d_pc = SecretKey::from_slice(&unhex(&vector("d_pc"))).unwrap();
        let d_ph = SecretKey::from_slice(&unhex(&vector("d_ph"))).unwrap();
        let qpc = d_pc.public_key().to_encoded_point(true).as_bytes().to_vec();
        let qph = d_ph.public_key().to_encoded_point(true).as_bytes().to_vec();
        assert_eq!(B64U.encode(&qpc), vector("Qpc"));
        assert_eq!(B64U.encode(&qph), vector("Qph"));
        let (k, code) = derive(&d_pc, &id, &qpc, &s, &qph).unwrap();
        assert_eq!(hex::encode(k.up), vector("k_up"));
        assert_eq!(hex::encode(k.down), vector("k_down"));
        assert_eq!(code, vector("code"));
        let a = auth(&s);
        assert_eq!(B64U.encode(&a), vector("a"));
        assert_eq!(sha_hex(&a), vector("a_hash"));
        assert_eq!(format!("https://nuttle.dev/p#2.{}.{}.{}", B64U.encode(&id), B64U.encode(&qpc), B64U.encode(&s)), vector("qr"));
        // hello：固定 IV 封出来逐字节对上，再解开
        let p = B64U.encode(&id);
        assert_eq!(aad(&p, "u", 1), vector("hello_aad"));
        let iv: [u8; 12] = unhex(&vector("hello_iv")).try_into().unwrap();
        assert_eq!(seal_iv(&k.up, &iv, &aad(&p, "u", 1), vector("hello_pt").as_bytes()), vector("hello_c"));
        assert_eq!(open(&k.up, &aad(&p, "u", 1), &vector("hello_c")).unwrap(), vector("hello_pt").as_bytes());
        // 反例：序号改成 2 解不开；换成下行钥匙也解不开
        assert!(open(&k.up, &aad(&p, "u", 2), &vector("hello_c")).is_none());
        assert!(open(&k.down, &aad(&p, "u", 1), &vector("hello_c")).is_none());
        // 通知预览：k_down，第 5 条下行，AAD 末尾 |w
        assert_eq!(format!("{}|w", aad(&p, "d", 5)), vector("prev_aad"));
        assert_eq!(open(&k.down, &vector("prev_aad"), &vector("prev_w")).unwrap(), vector("prev_pt").as_bytes());
    }
}
