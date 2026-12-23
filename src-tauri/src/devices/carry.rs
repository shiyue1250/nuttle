//! 设置跟着人走。
//! 关注的人和群、平台开关、主题、行业包、AI 权限、简报设置、界面语言，登录同一个账号的电脑之间同步；
//! 二期加收藏、知识方案、成品，按条合并。
//! 端到端加密：设置用一把同步钥匙加密后放官网，官网只存密文。钥匙不让人记：新电脑登录后在官网登记一个公钥，
//! 已有钥匙的电脑下次开着时把钥匙用 X25519 加密递给它（官网只转交）——递之前两边显示同一串 6 位数字，在旧电脑上点「允许」才递
//! （照蓝牙数字比对先承诺再算，官网或偷了登录凭证的人登记一台假电脑也凑不出同一串数字）。旧电脑全没了就取不回，只能重设（备用同步码是过度设计，去掉）。
//! 跟电脑走的不同步：本机路径、凭据、微信数据目录、邮箱账号、本机微信 / 邮箱 / 文件夹这类开关。
//! 同步来的在这台用不上（微信是另一个号、平台包没装）照样存着、不生效、不删、不覆盖本机已有的

use std::collections::{BTreeMap, BTreeSet, HashSet};

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, now, Shared};

type Items = BTreeMap<String, Value>;
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const KEY_SERVICE: &str = "dev.nuttle.desktop";

// ── 加密：同步钥匙（AES-256-GCM）加密设置；X25519 把钥匙递给另一台 ──

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("系统随机数不可用");
    b
}

fn seal(key: &[u8; 32], plain: &[u8]) -> String {
    let n = random::<12>();
    let ct = Aes256Gcm::new(key.into()).encrypt(Nonce::from_slice(&n), plain).expect("加密失败");
    B64.encode([n.as_slice(), &ct].concat())
}

fn open(key: &[u8; 32], s: &str) -> Result<Vec<u8>, String> {
    let b = B64.decode(s.trim()).map_err(|_| "密文格式无效")?;
    if b.len() < 13 {
        return Err("密文过短".into());
    }
    Aes256Gcm::new(key.into()).decrypt(Nonce::from_slice(&b[..12]), &b[12..]).map_err(|_| "无法解密：同步密钥不匹配".into())
}

/// 放官网的密文：先压缩再加密，前面标「z:」（二期起设置连知识一起有几百 KB）；没标的是一期的未压缩密文
pub(crate) fn pack(key: &[u8; 32], v: &Value) -> Result<String, String> {
    Ok(format!("z:{}", seal(key, &zstd::encode_all(v.to_string().as_bytes(), 9).map_err(|e| e.to_string())?)))
}

pub(crate) fn unpack(key: &[u8; 32], d: &str) -> Result<Vec<u8>, String> {
    match d.strip_prefix("z:") {
        Some(z) => zstd::decode_all(open(key, z)?.as_slice()).map_err(|e| e.to_string()),
        None => open(key, d),
    }
}

/// Untrusted shared envelopes must not expand into an unbounded allocation.
pub(crate) fn unpack_bounded(key: &[u8; 32], d: &str, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let plain = match d.strip_prefix("z:") {
        Some(z) => {
            let compressed = open(key, z)?;
            let decoder = zstd::stream::read::Decoder::new(compressed.as_slice()).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            decoder.take(limit as u64 + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
            out
        }
        None => open(key, d)?,
    };
    if plain.len() > limit { return Err("共享内容解压后超过上限".into()) }
    Ok(plain)
}

/// 用对方公钥把同步钥匙包起来：{from: 我的公钥, box: 密文}；共享密钥过一次 SHA-256 再当 AES 钥匙
pub(crate) fn wrap(me: &x25519_dalek::StaticSecret, to_pub: &[u8; 32], key: &[u8; 32]) -> Value {
    let shared = me.diffie_hellman(&x25519_dalek::PublicKey::from(*to_pub));
    let k: [u8; 32] = Sha256::digest(shared.as_bytes()).into();
    json!({ "from": B64.encode(x25519_dalek::PublicKey::from(me).as_bytes()), "box": seal(&k, key) })
}

pub(crate) fn unwrap(me: &x25519_dalek::StaticSecret, w: &Value) -> Result<[u8; 32], String> {
    let from: [u8; 32] = B64.decode(w["from"].as_str().unwrap_or("")).ok().and_then(|v| v.try_into().ok()).ok_or("对方公钥无效")?;
    let shared = me.diffie_hellman(&x25519_dalek::PublicKey::from(from));
    let k: [u8; 32] = Sha256::digest(shared.as_bytes()).into();
    open(&k, w["box"].as_str().unwrap_or(""))?.try_into().map_err(|_| "密钥长度无效".into())
}

// ── 递钥匙前核对 6 位数字（才递」）──
// 新电脑 N 先交承诺 commit = H(nb)，有钥匙的电脑 O 回 na，N 再公开 nb，O 核对承诺；两边按 (N 公钥, O 公钥, na, nb) 算数字。
// 只按公钥算的话，偷了登录凭证的人能反复生成密钥凑出同一串数字（一百万种，几秒）；先承诺再交换，每次只有百万分之一

fn commit_of(nb: &str) -> String {
    B64.encode(Sha256::digest([b"nuttle-sync-commit:".as_slice(), nb.as_bytes()].concat()))
}

fn digits(pub_n: &str, pub_o: &str, na: &str, nb: &str) -> String {
    let h = Sha256::digest(format!("nuttle-sync-sas:{pub_n}:{pub_o}:{na}:{nb}").as_bytes());
    format!("{:06}", u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000)
}

/// 配对还在进行（等对面、等你点允许）：后台改成 10 秒一轮，最多 10 分钟
fn pairing(st: &Value) -> bool {
    let fresh = |v: &Value| now() - v["at"].as_i64().unwrap_or(0) < 600;
    (st["wait"] == true && fresh(&st["pair"])) || st["asks"].as_object().is_some_and(|m| m.values().any(fresh))
}

/// 列表里这台叫什么：「Windows · 机器名」「Mac · 机器名」
pub(crate) fn device_name() -> String {
    // 只算一次：Mac 上拿不到 COMPUTERNAME / HOSTNAME，要起 hostname 进程；每轮同步都起一次就是每 30 秒一个进程
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let os = match std::env::consts::OS { "windows" => "Windows", "macos" => "Mac", "linux" => "Linux", o => o };
        let host = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok().filter(|h| !h.is_empty()).or_else(|| {
            std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".local").to_string())
        });
        match host.filter(|h| !h.is_empty()) { Some(h) => format!("{os} · {}", h.chars().take(40).collect::<String>()), None => os.to_string() }
    })
    .clone()
}

/// 叫醒后台同步：打开开关、点允许后不等下一轮
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// 同步状态的「读 → 改 → 存」一次只走一个（验证：点「立即同步」与后台那轮同时跑，后存的盖掉先存的——
/// 新电脑的配对请求丢了、点过的「允许」没了，新电脑一直等）。要再走一轮的先放开再调 round，免得自己等自己
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// ── 钥匙放系统凭据：按安装区分（同一台电脑上的测试实例不串） ──

fn secret(install: &str, what: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEY_SERVICE, &format!("carry:{install}:{what}")).map_err(|e| e.to_string())
}

fn get32(install: &str, what: &str) -> Option<[u8; 32]> {
    B64.decode(secret(install, what).ok()?.get_password().ok()?).ok()?.try_into().ok()
}

fn put32(install: &str, what: &str, v: &[u8; 32]) -> Result<(), String> {
    secret(install, what)?.set_password(&B64.encode(v)).map_err(|e| e.to_string())
}

/// 团队（team.rs）也用这对：团队钥匙、项目钥匙按它的公钥包
pub(crate) fn device(install: &str) -> Result<x25519_dalek::StaticSecret, String> {
    if let Some(b) = get32(install, "device") {
        return Ok(x25519_dalek::StaticSecret::from(b));
    }
    let b = random::<32>();
    put32(install, "device", &b)?;
    Ok(x25519_dalek::StaticSecret::from(b))
}

/// 设备通道（devlink.rs）用的那对钥匙：和递同步钥匙的 device 分开
pub(crate) fn chan(install: &str) -> Result<x25519_dalek::StaticSecret, String> {
    if let Some(b) = get32(install, "chan") {
        return Ok(x25519_dalek::StaticSecret::from(b));
    }
    let b = random::<32>();
    put32(install, "chan", &b)?;
    Ok(x25519_dalek::StaticSecret::from(b))
}

/// 设备名册：开着同步的每台电脑一条 {name, pub（递同步钥匙用的公钥）, chan（设备通道公钥）}，
/// 放在同步数据里（端到端加密）——官网改不了、也加不进假设备。本机存一份 carry_roster = {设备编号: 那一条}，每轮把自己那条写进去
/// 官网上列着的同步中的电脑：(设备编号, 最后一次来同步的时间)（「我的设备」里离线的写上次同步是多久前）
pub(crate) fn listed(db: &Connection) -> Vec<(String, Value)> {
    state(db)["list"].as_array().into_iter().flatten().filter_map(|d| Some((d["id"].as_str()?.to_string(), d["seen"].clone()))).collect()
}

pub(crate) fn roster(db: &Connection) -> serde_json::Map<String, Value> {
    json_setting(db, "carry_roster").and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

// ── 本机状态：setting carry = {on, off, ver, items: {名: {h, t}}, missing: [平台模块], last, err, wait} ──

fn state(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "carry", "{}")).unwrap_or_else(|_| json!({}))
}

fn save_state(db: &Connection, s: &Value) {
    let _ = store::set_setting(db, "carry", &s.to_string());
}

fn hash(v: &Value) -> String {
    hex::encode(&Sha256::digest(v.to_string().as_bytes())[..8])
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

fn json_setting(db: &Connection, k: &str) -> Option<Value> {
    let s = store::setting(db, k, "");
    if s.trim().is_empty() { None } else { serde_json::from_str(&s).ok() }
}

/// 收本机要同步的各项。第二个返回值：哪些项本机从没设过（第一次合并时让给另一台）
/// keys = false：不读钥匙串（每分钟记改动时间那次用，名册里本机那条用库里存的）
/// 原文在不在本机：只有采到它的那台才把出处标成自己（以前同步来、还没标来源的，不能被这台冒认）
fn has_local(db: &Connection, p: &str, k: &str, id: &str) -> bool {
    db.query_row("SELECT 1 FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, id], |_| Ok(())).is_ok()
}
/// 成品引用里原文在本机的 nuttle:… 写成 nuttle@<本机>:…，别的电脑据此回这台读原文；回到本机再还原（只换字符串，不重排 JSON，免得每轮都算「改过」）
fn tag_refs(db: &Connection, refs: &str, me: &str) -> String {
    let list: Vec<Value> = serde_json::from_str(refs).unwrap_or_default();
    let mut out = refs.to_string();
    for r in list.iter().filter_map(|r| r["ref"].as_str()) {
        let Some(rest) = r.strip_prefix("nuttle:") else { continue };
        let mut it = rest.splitn(3, '/');
        let (p, k, id) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        if has_local(db, p, k, id) {
            out = out.replace(&format!("\"{r}\""), &format!("\"nuttle@{me}:{rest}\""));
        }
    }
    out
}
fn untag_refs(refs: &str, me: &str) -> String {
    refs.replace(&format!("\"nuttle@{me}:"), "\"nuttle:")
}
/// 同步来的知识出处：本机自己的去掉设备标记（原文就在本机）
fn untag_ev(ev: &Value, me: &str) -> Value {
    let mut ev = ev.clone();
    for e in ev.as_array_mut().into_iter().flatten() {
        if e["device"] == me {
            e.as_object_mut().map(|o| o.remove("device"));
        }
    }
    ev
}

fn collect(app: &Shared, missing: &[String], keys: bool) -> (Items, HashSet<&'static str>) {
    let (on, have) = crate::platforms::carry_state(app).unwrap_or_default();
    // 设备名册里本机那条：先读钥匙串再拿库锁——读钥匙串可能弹授权框等人点，拿着库锁等会卡住整个应用（实测）
    let install = crate::feedback::install_id(&app.db());
    let p = |k: &x25519_dalek::StaticSecret| B64.encode(x25519_dalek::PublicKey::from(k).as_bytes());
    let mine = match keys.then(|| (device(&install), chan(&install))) {
        Some((Ok(me), Ok(c))) => Some(json!({ "name": device_name(), "pub": p(&me), "chan": p(&c) })),
        _ => None,
    };
    // Bot 技能：元信息 + 文字文件
    let skills = crate::bot_skills::carry_out(app);
    // 名字表变了要写库，先做；之后全是读，还有几项整表读（成品带正文、逐条查原文在不在本机）：走只读连接，不占全局库锁。
    // 只读连接打不开才退回全局锁——不能少读，少了合并会当成这台删掉了
    let names = crate::follows::sync_names(&app.db(), &serde_json::Map::new());
    let reader = app.reader().ok();
    let guard;
    let db: &Connection = match &reader {
        Some(c) => c,
        None => {
            guard = app.db();
            &guard
        }
    };
    let mut fresh = HashSet::new();
    let mut it = Items::new();
    it.insert("skills".into(), Value::Object(skills));
    it.insert(
        "follows".into(),
        json!({
            "wechat": json_setting(&db, "follows_wechat").unwrap_or(json!([])),
            "authors": json_setting(&db, "follows_authors").unwrap_or(json!([])),
            "keywords": json_setting(&db, "follows_keywords").unwrap_or(json!([])),
            "interval": store::setting(&db, "follows_interval", ""),
            // 关注的会话在哪台电脑
            "names": names,
        }),
    );
    // 这台没装、另一台要的模块也算进来：不然这台会把它从同步里抹掉
    let plats: BTreeSet<String> = on.into_iter().chain(missing.iter().filter(|m| !have.contains(*m)).cloned()).collect();
    it.insert("platforms".into(), json!(plats));
    let topics: BTreeMap<String, Value> = store::rows(&db, "SELECT name, need, keywords FROM kb_topics", [])
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            let name = r.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let kws: Value = r.get("keywords").and_then(|v| v.as_str()).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(json!([]));
            (name.clone(), json!({ "name": name, "need": r.get("need").cloned().unwrap_or(json!("")), "keywords": kws }))
        })
        .collect();
    it.insert("topics".into(), json!(topics.into_values().collect::<Vec<_>>()));
    it.insert("industry".into(), json!(store::setting(&db, "industry", "")));
    if store::setting(&db, "industry", "").is_empty() {
        fresh.insert("industry");
    }
    // 审批规则不同步：另一台能把这台「读微信要问我」改成「直接做」，每台自己定
    // 简报：只同步怎么出（开没开、频率、时间、关键词、平台），上次跑到哪是这台自己的
    let mut dg = json_setting(&db, "digest").unwrap_or(json!({}));
    if let Some(o) = dg.as_object_mut() {
        o.retain(|k, _| !k.starts_with("last_"));
    }
    if dg.as_object().map_or(true, |o| o.is_empty()) {
        fresh.insert("digest");
    }
    it.insert("digest".into(), dg);
    it.insert("lang".into(), json!(store::setting(&db, "ui_lang", "")));
    // 设备名册：不在管理抽屉的开关里，总是同步
    let mut ro = roster(&db);
    if let Some(m) = mine {
        ro.insert(install.clone(), m);
    }
    it.insert("roster".into(), Value::Object(ro));
    // 二期：处理好的东西——收藏、知识方案、成品。原始采集不同步；
    // 在做的事项都出自微信聊天，按「微信本机读取的聊天内容默认不进云端」不同步；知识出处里微信的原话去掉，只留出处
    let rows = |sql: &str| store::rows(&db, sql, []).unwrap_or_default();
    let s = |r: &store::Obj, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let favs: serde_json::Map<String, Value> = rows("SELECT platform, kind, id, coalesce(note, '') AS note, coalesce(ts, 0) AS ts FROM entity_tags WHERE tag='收藏'")
        .into_iter()
        .map(|r| (format!("{}/{}/{}", s(&r, "platform"), s(&r, "kind"), s(&r, "id")), json!({ "note": r.get("note"), "ts": r.get("ts") })))
        .collect();
    it.insert("favs".into(), Value::Object(favs));
    let claims: serde_json::Map<String, Value> = rows(
        "SELECT t.name AS topic, c.title, c.detail, c.basis, c.valid_from, c.evidence, c.created FROM kb_claims c JOIN kb_topics t ON t.id = c.topic_id WHERE c.status = 'current'",
    )
    .into_iter()
    .map(|r| {
        let ev: Vec<Value> = serde_json::from_str::<Vec<Value>>(&s(&r, "evidence")).unwrap_or_default().into_iter().map(|mut e| {
            if e["platform"].as_str().is_some_and(|p| p.starts_with("wechat")) {
                e.as_object_mut().map(|o| o.remove("quote"));
            }
            // 原文只在采到它的那台：标上是哪台，别的电脑点「查看原文」去那台读（双机实测：笔记本上点不开）
            if e.get("device").is_none() && has_local(&db, e["platform"].as_str().unwrap_or(""), e["kind"].as_str().unwrap_or(""), e["id"].as_str().unwrap_or("")) {
                e.as_object_mut().map(|o| o.insert("device".into(), json!(install)));
            }
            e
        }).collect();
        (format!("{}\u{1}{}", s(&r, "topic"), s(&r, "title")),
         json!({ "topic": s(&r, "topic"), "title": s(&r, "title"), "detail": s(&r, "detail"), "basis": s(&r, "basis"), "valid_from": r.get("valid_from"), "created": r.get("created"), "evidence": ev }))
    })
    .collect();
    it.insert("claims".into(), Value::Object(claims));
    let pieces: serde_json::Map<String, Value> = rows("SELECT kind, title, body, status, refs, coalesce(url, '') AS url, created FROM pieces")
        .into_iter()
        .map(|r| (format!("{}/{}", s(&r, "kind"), r.get("created").and_then(Value::as_i64).unwrap_or(0)),
                  json!({ "kind": s(&r, "kind"), "title": s(&r, "title"), "body": s(&r, "body"), "status": s(&r, "status"), "refs": tag_refs(&db, &s(&r, "refs"), &install), "url": s(&r, "url"), "created": r.get("created") })))
        .collect();
    it.insert("pieces".into(), Value::Object(pieces));
    (it, fresh)
}

/// 按条合并的项（二期）：值是 {键: 记录}，两台改了不同的记录都留下
const COLL: [&str; 5] = ["favs", "claims", "pieces", "roster", "skills"];

/// 本机每项 / 每条最后一次改动的时间（精确到分钟）。原来按「同步这轮才发现改了」算时间，同步 30 分钟一轮，
/// 两台都改过时总是后同步的那台赢；后台每分钟在本机比一次指纹（只读库、不连网）记下改动时间，合并按真实先后（统一按改动时间）
fn note_changes(st: &mut Value, local: &Items, t: i64) {
    let seen = st["items"].clone();
    let mut since = st["since"].as_object().cloned().unwrap_or_default();
    since.retain(|n, _| local.contains_key(n));
    for (n, l) in local {
        let h = hash(l);
        if seen[n]["h"] == h.as_str() {
            since.remove(n);
            continue;
        }
        let e = since.entry(n.clone()).or_insert_with(|| json!({}));
        if e["h"] != h.as_str() {
            e["h"] = json!(h);
            e["t"] = json!(t);
        }
        if let Some(m) = l.as_object().filter(|_| COLL.contains(&n.as_str())) {
            let mut ks = e["keys"].as_object().cloned().unwrap_or_default();
            ks.retain(|k, _| m.contains_key(k));
            for (k, r) in m {
                let kh = hash(r);
                if seen[n]["keys"][k] == kh.as_str() {
                    ks.remove(k);
                } else if ks.get(k).map_or(true, |x| x["h"] != kh.as_str()) {
                    ks.insert(k.clone(), json!({ "h": kh, "t": t }));
                }
            }
            e["keys"] = Value::Object(ks);
        }
    }
    st["since"] = Value::Object(since);
}

/// 按条的三方合并：本机、官网、上次同步时每条的指纹。都有且不同 → 谁没改过用另一边的，都改过按改动时间、新的赢（同时刻本机赢）；
/// 只本机有 → 上次同步过且官网已没有（另一台删了）就删，否则留；只官网有 → 上次同步过且本机已没有（本机删了）就不要，否则拿来。
/// 每条的改动时间：本机的看 since（note_changes 记的），官网的看 kt（旧版本没交就用整项的 t）；返回（合并结果, 每条时间）
#[allow(clippy::too_many_arguments)]
fn merge_map(l: &Value, r: &Value, keys: &Value, remote_has: bool, since: &Value, rkt: &Value, r_t: i64, t_now: i64) -> (Value, Value) {
    let empty = serde_json::Map::new();
    let (lm, rm) = (l.as_object().unwrap_or(&empty), r.as_object().unwrap_or(&empty));
    let (mut out, mut kt) = (serde_json::Map::new(), serde_json::Map::new());
    let all: BTreeSet<&String> = lm.keys().chain(rm.keys()).collect();
    for k in all {
        let sv = keys[k.as_str()].as_str();
        let lt = |h: &str| if since[k.as_str()]["h"] == h { since[k.as_str()]["t"].as_i64().unwrap_or(t_now) } else { t_now };
        let rt = rkt[k.as_str()].as_i64().unwrap_or(r_t);
        let (v, t) = match (lm.get(k), rm.get(k)) {
            (Some(a), Some(b)) => {
                let (ha, hb) = (hash(a), hash(b));
                if ha == hb || sv == Some(hb.as_str()) {
                    (a, if ha == hb { rt } else { lt(&ha) })
                } else if sv == Some(ha.as_str()) || lt(&ha) < rt {
                    (b, rt)
                } else {
                    (a, lt(&ha))
                }
            }
            (Some(a), None) => if remote_has && sv == Some(hash(a).as_str()) { continue } else { (a, lt(&hash(a))) },
            (None, Some(b)) => if sv == Some(hash(b).as_str()) { continue } else { (b, rt) },
            (None, None) => continue,
        };
        out.insert(k.clone(), v.clone());
        kt.insert(k.clone(), json!(t));
    }
    (Value::Object(out), Value::Object(kt))
}

/// 第一次合并（这台刚加入）：列表取并集、本机已有的不覆盖；本机从没设过的单项让给另一台
fn join(name: &str, l: &Value, r: &Value, fresh: bool) -> Value {
    let union = |a: &Value, b: &Value| {
        let mut out: Vec<Value> = a.as_array().cloned().unwrap_or_default();
        for x in b.as_array().into_iter().flatten() {
            if !out.contains(x) {
                out.push(x.clone());
            }
        }
        json!(out)
    };
    match name {
        "follows" => json!({
            "wechat": union(&l["wechat"], &r["wechat"]),
            "authors": union(&l["authors"], &r["authors"]),
            "keywords": union(&l["keywords"], &r["keywords"]),
            "interval": if l["interval"].as_str().unwrap_or("").is_empty() { r["interval"].clone() } else { l["interval"].clone() },
        }),
        "platforms" => json!(strs(l).into_iter().chain(strs(r)).collect::<BTreeSet<_>>()),
        "topics" => {
            let have: HashSet<String> = l.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from)).collect();
            let mut out = l.as_array().cloned().unwrap_or_default();
            out.extend(r.as_array().into_iter().flatten().filter(|t| !have.contains(t["name"].as_str().unwrap_or(""))).cloned());
            out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            json!(out)
        }
        // 界面语言跟着这台电脑的人第一次的选择走
        "lang" => if l.as_str().unwrap_or("").is_empty() { r.clone() } else { l.clone() },
        _ => if fresh { r.clone() } else { l.clone() },
    }
}

/// 三方合并：本机现值、官网上的（各项带改动时间 t）、上次同步时记下的指纹。
/// 返回（要写回本机的项，合并后要放官网的）。本机这项自上次同步没改过 → 用官网的；两边都改过 → 新的赢；
/// 这台第一次加入（没有指纹）→ join。本机的改动时间看 since（note_changes 记的），没记到就算 t_now
fn merge(local: &Items, fresh: &HashSet<&str>, remote: &Value, seen: &Value, since: &Value, t_now: i64) -> (Items, Items) {
    let (mut apply, mut out) = (Items::new(), Items::new());
    let names: BTreeSet<String> = local.keys().cloned().chain(remote.as_object().into_iter().flatten().map(|(k, _)| k.clone())).collect();
    for n in names {
        let r = &remote[&n];
        let Some(l) = local.get(&n) else {
            // 本机没有这一项：用官网的
            apply.insert(n.clone(), r["v"].clone());
            out.insert(n.clone(), r.clone());
            continue;
        };
        if COLL.contains(&n.as_str()) {
            let r_t = r["t"].as_i64().unwrap_or(0);
            let (m, kt) = merge_map(l, &r["v"], &seen[&n]["keys"], !r.is_null(), &since[&n]["keys"], &r["kt"], r_t, t_now);
            if &m != l {
                apply.insert(n.clone(), m.clone());
            }
            let t = if !r.is_null() && m == r["v"] { r["t"].as_i64().unwrap_or(t_now) } else { t_now };
            out.insert(n, json!({ "t": t, "v": m, "kt": kt }));
            continue;
        }
        let lh = hash(l);
        let s = &seen[&n];
        let same = s["h"].as_str() == Some(lh.as_str());
        let t_local = if same { s["t"].as_i64().unwrap_or(0) } else if since[&n]["h"] == lh.as_str() { since[&n]["t"].as_i64().unwrap_or(t_now) } else { t_now };
        let v = if r.is_null() {
            json!({ "t": t_local, "v": l })
        } else if hash(&r["v"]) == lh {
            json!({ "t": t_local.max(r["t"].as_i64().unwrap_or(0)), "v": l })
        } else if s.is_null() {
            let m = join(&n, l, &r["v"], fresh.contains(n.as_str()));
            if &m != l {
                apply.insert(n.clone(), m.clone());
            }
            json!({ "t": t_now, "v": m })
        } else if same || r["t"].as_i64().unwrap_or(0) > t_local {
            // 本机自上次同步没改过 → 用官网的；两边都改过 → 新的赢
            apply.insert(n.clone(), r["v"].clone());
            r.clone()
        } else {
            json!({ "t": t_local, "v": l })
        };
        out.insert(n, v);
    }
    (apply, out)
}

/// 写回本机。返回这台用不上的平台模块（没装的），照样记着
fn apply(app: &Shared, items: &Items) -> Result<Vec<String>, String> {
    let mut missing = vec![];
    // 主题先写：知识方案按主题名挂
    let mut order: Vec<(&String, &Value)> = items.iter().collect();
    order.sort_by_key(|(n, _)| n.as_str() != "topics");
    for (n, v) in order {
        let r: Result<(), String> = (|| {
            match n.as_str() {
                "follows" => {
                    let db = app.db();
                    for (k, f) in [("follows_wechat", "wechat"), ("follows_authors", "authors"), ("follows_keywords", "keywords")] {
                        store::set_setting(&db, k, &v[f].to_string()).map_err(|e| e.to_string())?;
                    }
                    if let Some(i) = v["interval"].as_str().filter(|i| !i.is_empty()) {
                        store::set_setting(&db, "follows_interval", i).map_err(|e| e.to_string())?;
                    }
                    crate::follows::sync_names(&db, &v["names"].as_object().cloned().unwrap_or_default());
                }
                "platforms" => {
                    let want: HashSet<String> = strs(v).into_iter().collect();
                    let (on, have) = crate::platforms::carry_state(app).map_err(|e| e.1)?;
                    let on: HashSet<String> = on.into_iter().collect();
                    for k in want.iter().filter(|k| !on.contains(*k)) {
                        if !have.contains(k) {
                            missing.push(k.clone());
                            continue;
                        }
                        let (p, m) = k.split_once('/').unwrap_or((k, ""));
                        if let Err(e) = crate::platforms::set_part(app, p, m, true) {
                            crate::elog!("[nuttle] 同步来的平台模块 {k} 没开成：{}", e.1);
                        }
                    }
                    // ponytail: 这一支现在走不到（run 里永远跳过 platforms）。别的设备旧版本还在发这一项，协议先留着；
                    // 原来这里还会把「本机开着、对方没开」的模块关掉——已删，同步永远不关采集。整支随 清掉
                }
                "topics" => {
                    // 只加、只改，不删：主题下面挂着归类和方案（「不删」）
                    let db = app.db();
                    for t in v.as_array().into_iter().flatten() {
                        let name = t["name"].as_str().unwrap_or("");
                        let id: Option<i64> = db.query_row("SELECT id FROM kb_topics WHERE name=?1", params![name], |r| r.get(0)).ok();
                        let mut b = t.clone();
                        if let Some(id) = id {
                            b["id"] = json!(id);
                        }
                        crate::kb::save_topic(&db, &b)?;
                    }
                }
                "industry" => crate::industry::set(&app.db(), v.as_str().unwrap_or(""))?,
                // 旧版本电脑同步上来的审批规则：不收（见 collect）
                "policy" => {}
                "roster" => crate::devlink::replace_roster(app, &app.db(), v)?,
                "digest" => {
                    let db = app.db();
                    let mut d = json_setting(&db, "digest").unwrap_or(json!({}));
                    for (k, x) in v.as_object().into_iter().flatten() {
                        d[k] = x.clone();
                    }
                    store::set_setting(&db, "digest", &d.to_string()).map_err(|e| e.to_string())?;
                }
                "favs" => {
                    let db = app.db();
                    let want = v.as_object().cloned().unwrap_or_default();
                    let have: Vec<String> = db.prepare("SELECT platform || '/' || kind || '/' || id FROM entity_tags WHERE tag='收藏'")
                        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).map_err(|e| e.to_string())?;
                    for k in have.iter().filter(|k| !want.contains_key(*k)) {
                        let mut it = k.splitn(3, '/');
                        let (p, kd, id) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
                        db.execute("DELETE FROM entity_tags WHERE platform=?1 AND kind=?2 AND id=?3 AND tag='收藏'", params![p, kd, id]).map_err(|e| e.to_string())?;
                    }
                    // 这台没有那条内容（原始采集不同步）也照样记着，内容采到了就显示收藏
                    for (k, f) in &want {
                        let mut it = k.splitn(3, '/');
                        let (p, kd, id) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
                        db.execute("INSERT OR IGNORE INTO entity_tags (platform, kind, id, tag, note, by, ts) VALUES (?1,?2,?3,'收藏',?4,'human',?5)",
                                   params![p, kd, id, f["note"].as_str().filter(|n| !n.is_empty()), f["ts"].as_i64()]).map_err(|e| e.to_string())?;
                    }
                }
                "claims" => {
                    // 只加、只改；另一台已不是当前的（被新方案取代）这台标成历史，不删
                    let db = app.db();
                    let me = crate::feedback::install_id(&db);
                    let want = v.as_object().cloned().unwrap_or_default();
                    let have: Vec<(i64, String, String)> = db.prepare("SELECT c.id, t.name || char(1) || c.title, c.evidence FROM kb_claims c JOIN kb_topics t ON t.id = c.topic_id WHERE c.status='current'")
                        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()).map_err(|e| e.to_string())?;
                    for (id, k, ev) in &have {
                        match want.get(k) {
                            None => { db.execute("UPDATE kb_claims SET status='superseded', invalid_at=?2, updated=?2 WHERE id=?1", params![id, now()]).map_err(|e| e.to_string())?; }
                            Some(c) => {
                                db.execute("UPDATE kb_claims SET detail=?2, updated=?3 WHERE id=?1 AND detail<>?2", params![id, c["detail"].as_str().unwrap_or(""), now()]).map_err(|e| e.to_string())?;
                                // 以前同步来、还没标来源的出处：按平台 / 类型 / 编号对上，只补 device，不动本机的原话
                                let theirs = untag_ev(&c["evidence"], &me);
                                let mut mine: Value = serde_json::from_str(ev).unwrap_or(json!([]));
                                let mut changed = false;
                                for e in mine.as_array_mut().into_iter().flatten().filter(|e| e.get("device").is_none()) {
                                    let d = theirs.as_array().into_iter().flatten()
                                        .find(|t| t["platform"] == e["platform"] && t["kind"] == e["kind"] && t["id"] == e["id"])
                                        .and_then(|t| t.get("device").cloned());
                                    if let Some(d) = d {
                                        e.as_object_mut().map(|o| o.insert("device".into(), d));
                                        changed = true;
                                    }
                                }
                                if changed {
                                    db.execute("UPDATE kb_claims SET evidence=?2 WHERE id=?1", params![id, mine.to_string()]).map_err(|e| e.to_string())?;
                                }
                            }
                        }
                    }
                    for (k, c) in want.iter().filter(|(k, _)| !have.iter().any(|(_, h, _)| h == *k)) {
                        let Ok(tid) = db.query_row("SELECT id FROM kb_topics WHERE name=?1", [c["topic"].as_str().unwrap_or("")], |r| r.get::<_, i64>(0)) else { continue };
                        let _ = k;
                        db.execute(
                            "INSERT INTO kb_claims (topic_id, title, detail, basis, relation, status, valid_from, evidence, created, updated) VALUES (?1,?2,?3,?4,'new','current',?5,?6,?7,?8)",
                            params![tid, c["title"].as_str().unwrap_or(""), c["detail"].as_str().unwrap_or(""), c["basis"].as_str().unwrap_or("extracted"),
                                    c["valid_from"].as_i64().unwrap_or(0), untag_ev(&c["evidence"], &me).to_string(), c["created"].as_i64().unwrap_or_else(now), now()],
                        ).map_err(|e| e.to_string())?;
                    }
                }
                "pieces" => {
                    // 只加、只改（按类型 + 新建时间认同一篇）
                    let db = app.db();
                    let me = crate::feedback::install_id(&db);
                    for (_, p) in v.as_object().into_iter().flatten() {
                        let (kind, created) = (p["kind"].as_str().unwrap_or("other"), p["created"].as_i64().unwrap_or(0));
                        let refs = untag_refs(p["refs"].as_str().unwrap_or("[]"), &me);
                        let n = db.execute("UPDATE pieces SET title=?3, body=?4, status=?5, refs=?6, updated=?7 WHERE kind=?1 AND created=?2 AND (title<>?3 OR body<>?4 OR status<>?5 OR refs<>?6)",
                                           params![kind, created, p["title"].as_str().unwrap_or(""), p["body"].as_str().unwrap_or(""), p["status"].as_str().unwrap_or("draft"), refs, now()])
                            .map_err(|e| e.to_string())?;
                        let exists: bool = db.query_row("SELECT 1 FROM pieces WHERE kind=?1 AND created=?2", params![kind, created], |_| Ok(true)).unwrap_or(false);
                        if n == 0 && !exists {
                            db.execute("INSERT INTO pieces (kind, title, body, status, refs, url, created, updated) VALUES (?1,?2,?3,?4,?5,?6,?7,?7)",
                                       params![kind, p["title"].as_str().unwrap_or(""), p["body"].as_str().unwrap_or(""), p["status"].as_str().unwrap_or("draft"), &refs,
                                               p["url"].as_str().filter(|u| !u.is_empty()), created]).map_err(|e| e.to_string())?;
                        }
                    }
                }
                "skills" => crate::bot_skills::carry_in(app, &v.as_object().cloned().unwrap_or_default())?,
                "lang" => {
                    if let Some(l) = v.as_str().filter(|l| !l.is_empty()) {
                        store::set_setting(&app.db(), "ui_lang", l).map_err(|e| e.to_string())?;
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = r {
            if n == "roster" {
                // 本轮不能把未撤回的授权当成已经同步完成。
                return Err(e);
            }
            crate::elog!("[nuttle] 同步来的设置「{n}」没写成：{e}");
        }
    }
    Ok(missing)
}

// ── 一轮：登记这台 → 拿钥匙 / 递钥匙 → 取官网的 → 合并 → 写回本机、放回官网 ──

async fn call(base: &str, path: &str, body: Value) -> Result<Value, String> {
    let (s, v) = crate::account::call(base, path, body).await?;
    match s {
        200 => Ok(v),
        409 => Err("conflict".into()),
        403 if v["removed"] == true => Err(REMOVED.into()),
        _ => Err(crate::account::fail(&v, &format!("同步服务返回 HTTP {s}"))),
    }
}

/// 官网说这台已被别的电脑移出同步
const REMOVED: &str = "removed";

/// 被移出了：关掉开关，删掉本机的同步钥匙和这台的密钥对——想回来得重新打开开关、生成新的密钥对、再核对一次数字
fn kicked(app: &Shared, install: &str) -> Result<Value, String> {
    let db = app.db();
    crate::devlink::replace_roster(app, &db, &json!({}))?;
    let mut st = state(&db);
    for k in ["list", "asks", "items", "pair", "kv"] {
        st.as_object_mut().map(|o| o.remove(k));
    }
    st["on"] = json!(false);
    st["off"] = json!(true);
    st["wait"] = json!(false);
    st["code"] = json!("");
    st["err"] = json!("");
    st["removed"] = json!(true);
    save_state(&db, &st);
    drop(db);
    for w in ["key", "device", "chan"] {
        if let Ok(e) = secret(install, w) {
            let _ = e.delete_credential();
        }
    }
    LIVE.notify_one();
    crate::slog!("[nuttle] 多端同步：这台电脑已被其他电脑移出，已关闭同步并删除本机钥匙");
    Ok(st)
}

/// 这份钥匙的版本：移除电脑时换一把新的、版本加一；没记过的是第一把
fn kv(st: &Value) -> i64 {
    st["kv"].as_i64().unwrap_or(1)
}

/// 跑一轮。没登录、或用户关掉了的不跑。返回新的状态
pub async fn round(app: &Shared) -> Result<Value, String> {
    let Some(tok) = crate::account::token() else { return Ok(state(&app.db())) };
    let base = crate::account::base(&app.db());
    round_with(app, &base, &tok).await
}

async fn round_with(app: &Shared, base: &str, tok: &str) -> Result<Value, String> {
    let _g = LOCK.lock().await;
    match round_in(app, base, tok).await {
        Err(e) if e == REMOVED => {
            // 先取安装编号、放掉库锁：kicked 里要再拿库锁（写在一个表达式里，临时的锁要到语句结束才放，自己等自己）
            let install = crate::feedback::install_id(&app.db());
            kicked(app, &install)
        }
        r => r,
    }
}

async fn round_in(app: &Shared, base: &str, tok: &str) -> Result<Value, String> {
    let (install, mut st) = {
        let db = app.db();
        (crate::feedback::install_id(&db), state(&db))
    };
    if st["off"] == true {
        return Ok(st);
    }
    // 没开的这台只问一句账号有没有同步的设置，不登记自己；有 = 别的电脑开了，这台自动加入
    let joining = st["on"] != true;
    if joining {
        if call(base, "/api/v1/sync/get", json!({ "token": tok, "install_id": install })).await?["data"].is_null() {
            return Ok(st);
        }
        st["on"] = json!(true);
    }
    let me = device(&install)?;
    let my_pub = B64.encode(x25519_dalek::PublicKey::from(&me).as_bytes());
    let mut key = get32(&install, "key");
    // 没钥匙：这次配对的随机数 nb 先只交承诺；公钥换了就重来
    if key.is_none() && st["pair"]["pub"] != my_pub.as_str() {
        st["pair"] = json!({ "pub": my_pub, "nb": B64.encode(random::<16>()), "at": now() });
        st["code"] = json!("");
    }
    let commit = key.is_none().then(|| commit_of(st["pair"]["nb"].as_str().unwrap_or("")));
    // 电脑名用同步钥匙加密后才交给官网（主机名常含真名）：
    // 还没钥匙的这台不交名字（配对弹窗里不写名字），配好后下一轮就显示真名
    let name = key.as_ref().map(|k| seal(k, device_name().as_bytes())).unwrap_or_default();
    let hello = call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": install, "pub": my_pub, "keyed": key.is_some(), "commit": commit, "name": name })).await?;
    // 转交来的钥匙：没钥匙的这台拿来用；有钥匙的这台只认版本更新的（别的电脑移除了某台、换了钥匙）
    let wkv = hello["wrapped"]["kv"].as_i64().unwrap_or(1);
    if hello["wrapped"].is_object() && (key.is_none() || wkv > kv(&st)) {
        match unwrap(&me, &hello["wrapped"]) {
            Ok(k) => {
                // 第一次拿到钥匙：这轮的 hello 交的还是「没钥匙、没名字」，马上再走一轮报上去，不然另一台列表里要等 30 分钟才有名字（实测）
                if key.is_none() {
                    WAKE.notify_one();
                }
                put32(&install, "key", &k)?;
                key = Some(k);
                st["kv"] = json!(wkv);
            }
            Err(e) if key.is_none() => return Err(e),
            Err(_) => {}
        }
    }
    let others_keyed = hello["devices"].as_array().into_iter().flatten().any(|d| d["install_id"] != install.as_str() && d["keyed"] == true);
    if key.is_none() && !others_keyed && hello["has_data"] != true {
        // 第一台：自己生成钥匙
        let k = random::<32>();
        put32(&install, "key", &k)?;
        key = Some(k);
    }
    let devices: Vec<Value> = hello["devices"].as_array().cloned().unwrap_or_default();
    // 账号卡里列出同步中的电脑：本机用自己的名字，别的电脑有钥匙才解得开
    let name_of = |d: &Value| -> String {
        if d["install_id"] == install.as_str() {
            return device_name();
        }
        let raw = d["name"].as_str().unwrap_or("");
        key.as_ref().and_then(|k| open(k, raw).ok()).and_then(|b| String::from_utf8(b).ok())
            // 对面还是旧版本，交的是明文名字「Windows · 机器名」：照样显示
            .or_else(|| raw.contains(" · ").then(|| raw.to_string()))
            .unwrap_or_default()
    };
    // 名字为空：界面写「未命名设备」
    st["list"] = json!(devices.iter().map(|d| json!({ "id": d["install_id"], "name": name_of(d), "me": d["install_id"] == install.as_str(), "seen": d["seen"] })).collect::<Vec<_>>());
    // 自动加入没有经过 set_on。状态落库后再唤醒实时连接，否则另一端可见已配对却一直离线。
    let save_join = |st: &Value| {
        save_state(&app.db(), st);
        if joining {
            live_kick();
        }
    };
    let Some(key) = key else {
        // 有钥匙的电脑回了 na：公开 nb，按两边公钥与两个随机数算出数字，显示给你去旧电脑上核对
        let mine = devices.iter().find(|d| d["install_id"] == install.as_str()).map(|d| d["pair"].clone()).unwrap_or(Value::Null);
        let nb = st["pair"]["nb"].as_str().unwrap_or("").to_string();
        let pub_o = devices.iter().find(|d| d["install_id"] == mine["na_from"]).and_then(|d| d["pub"].as_str());
        st["code"] = json!("");
        if let (Some(na), Some(pub_o)) = (mine["na"].as_str(), pub_o) {
            if mine["commit"] == commit_of(&nb).as_str() {
                if mine["nb"].is_null() {
                    call(base, "/api/v1/sync/pair", json!({ "token": tok, "install_id": install, "nb": nb })).await?;
                }
                st["code"] = json!(digits(&my_pub, pub_o, na, &nb));
                st["code_on"] = json!("");   // 这台还没钥匙，解不开对面的名字：弹窗里不写名字
            }
        }
        st["wait"] = json!(true);
        // 已开着同步的其他电脑此刻在线几台（官网的推送通道数的；旧版官网没有这个数就是 null）：弹窗据此说「已通知」还是「都没打开」
        st["online"] = hello["online"].clone();
        save_join(&st);
        return Ok(st);
    };
    st["wait"] = json!(false);
    st["pair"] = Value::Null;
    st["code"] = json!("");
    // 还没钥匙的电脑：交过承诺的回 na；对方公开 nb、承诺对得上，算出数字等你点允许；点了才递（官网只转交，看不到钥匙）
    let mut asks = st["asks"].as_object().cloned().unwrap_or_default();
    let denied = strs(&st["denied"]);
    let want: Vec<&Value> = devices.iter().filter(|d| d["install_id"] != install.as_str() && d["keyed"] != true && d["pair"].is_object()).collect();
    asks.retain(|id, _| want.iter().any(|d| d["install_id"] == id.as_str()));
    for d in want {
        let (id, pr) = (d["install_id"].as_str().unwrap_or("").to_string(), &d["pair"]);
        let commit = pr["commit"].as_str().unwrap_or("");
        if denied.iter().any(|c| c == commit) {
            continue;
        }
        let same = asks.get(&id).is_some_and(|a| a["commit"] == commit && a["pub"] == d["pub"] && a["na"] == pr["na"]);
        if !same {
            asks.remove(&id);
            // 别的老设备先回了 na 也照样记下：na、nb 和回 na 那台的公钥都在官网上，算得出同一串数字，
            // 每台老设备都弹「允许」、在哪台点都行（Mac 先回了 na，这台 Windows 就不弹）
            let na = match pr["na"].as_str() {
                Some(na) => na.to_string(),
                None => {
                    let na = B64.encode(random::<16>());
                    if call(base, "/api/v1/sync/pair", json!({ "token": tok, "install_id": id, "na": na, "from": install })).await?["ok"] != true {
                        continue;
                    }
                    na
                }
            };
            asks.insert(id.clone(), json!({ "pub": d["pub"], "commit": commit, "na": na, "code": "", "at": now(), "name": "" }));   // 新电脑还没钥匙，不交名字
            if pr["na"].is_null() {
                continue;
            }
        }
        let a = asks.get_mut(&id).expect("刚判过在");
        let Some(nb) = pr["nb"].as_str().filter(|nb| commit_of(nb) == commit) else { continue };
        // 数字按回 na 的那台的公钥算（新电脑也是这么算的）；是这台自己回的就是自己的公钥
        let pub_o = devices.iter().find(|x| x["install_id"] == pr["na_from"]).and_then(|x| x["pub"].as_str()).unwrap_or(&my_pub);
        a["code"] = json!(digits(d["pub"].as_str().unwrap_or(""), pub_o, a["na"].as_str().unwrap_or(""), nb));
        if a["ok"] != true {
            continue;
        }
        let Some(p) = B64.decode(d["pub"].as_str().unwrap_or("")).ok().and_then(|v| <[u8; 32]>::try_from(v).ok()) else { continue };
        let mut w = wrap(&me, &p, &key);
        w["kv"] = json!(kv(&st));
        call(base, "/api/v1/sync/wrap", json!({ "token": tok, "install_id": id, "wrapped": w })).await?;
        asks.remove(&id);
    }
    st["asks"] = Value::Object(asks);
    save_join(&st);
    // 管理抽屉里关掉的项：本机不收也不发；官网上别的电脑的这项原样留着
    // 平台开关永远不跨设备（定）：采集本来就是每台各装各的（扩展、证书、模块都不随同步安装），开关跟着设备走。
    // 事故：03:36 另一台设备的列表同步过来，这台 11 个采集模块被静默关掉，5 天没采到，没有任何记录
    let skip: HashSet<String> = strs(&st["skip"]).into_iter().chain(["platforms".to_string()]).collect();
    // 官网那份没换版本、本机也没变：到此为止。那份带着全部成品正文，原来每台每 30 分钟都整份下载、解密、合并一遍
    if hello["ver"].is_i64() && hello["ver"] == st["ver"] {
        let (a, missing) = (app.clone(), strs(&st["missing"]));
        let (local, _) = tokio::task::spawn_blocking(move || collect(&a, &missing, true)).await.map_err(|e| e.to_string())?;
        if settled(&st["items"], &local, &skip) {
            st["last"] = json!(now());
            st["err"] = json!("");
            st["applied"] = json!([]);
            let keep = st.clone();
            store::with_db(app, move |db| save_state(db, &keep)).await;
            return Ok(st);
        }
    }
    let got = call(base, "/api/v1/sync/get", json!({ "token": tok, "install_id": install })).await?;
    let remote: Value = match got["data"].as_str() {
        Some(d) => serde_json::from_slice(&unpack(&key, d)?).map_err(|e| e.to_string())?,
        None => json!({}),
    };
    let missing = strs(&st["missing"]);
    let a = app.clone();
    let (mut local, fresh) = tokio::task::spawn_blocking(move || collect(&a, &missing, true)).await.map_err(|e| e.to_string())?;
    local.retain(|n, _| !skip.contains(n));
    let mut shared = remote.clone();
    if let Some(o) = shared.as_object_mut() {
        o.retain(|n, _| !skip.contains(n));
    }
    note_changes(&mut st, &local, now());
    let (todo, mut out) = merge(&local, &fresh, &shared, &st["items"], &st["since"], now());
    for n in &skip {
        if !remote[n].is_null() {
            out.insert(n.clone(), remote[n].clone());
        }
    }
    let a = app.clone();
    let todo2 = todo.clone();
    let missing = tokio::task::spawn_blocking(move || apply(&a, &todo2)).await.map_err(|e| e.to_string())??;
    // 指纹按写回后的本机值算
    let a = app.clone();
    let missing2 = missing.clone();
    let (after, _) = tokio::task::spawn_blocking(move || collect(&a, &missing2, true)).await.map_err(|e| e.to_string())?;
    let seen_of = |n: &String| {
        let mut s = json!({ "h": hash(&after[n]), "t": out.get(n).and_then(|o| o["t"].as_i64()).unwrap_or(0) });
        if COLL.contains(&n.as_str()) {
            s["keys"] = Value::Object(after[n].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), json!(hash(v)))).collect());
        }
        s
    };
    // 写回了本机的先记下指纹：放回官网失败（被抢先 / 断网）时，下一轮不会把它们当成本机刚改的、盖掉别的电脑更新的
    if !todo.is_empty() {
        for n in todo.keys().filter(|n| after.contains_key(*n)) {
            st["items"][n] = seen_of(n);
        }
        st["missing"] = json!(missing);
        save_state(&app.db(), &st);
    }
    let out_v = json!(out);
    let mut ver = got["ver"].as_i64().unwrap_or(0);
    if out_v != remote {
        match call(base, "/api/v1/sync/put", json!({ "token": tok, "install_id": install, "base": ver, "data": pack(&key, &out_v)? })).await {
            Ok(v) => ver = v["ver"].as_i64().unwrap_or(ver + 1),
            // 别的电脑刚放了新的：这轮写回本机的照留，下一轮再合
            Err(e) if e == "conflict" => return Ok(st),
            Err(e) => return Err(e),
        }
    }
    // 记下这次同步后的指纹
    // 关掉的项不记指纹：再打开时按第一次合并来（列表取并集、本机设过的不让）
    let seen: serde_json::Map<String, Value> = after.keys().filter(|n| !skip.contains(*n)).map(|n| (n.clone(), seen_of(n))).collect();
    st["items"] = Value::Object(seen);
    st["missing"] = json!(missing);
    st["ver"] = json!(ver);
    st["last"] = json!(now());
    st["err"] = json!("");
    st["applied"] = json!(todo.keys().collect::<Vec<_>>());
    save_state(&app.db(), &st);
    Ok(st)
}

/// 本机各项和上次同步完时一样（按指纹）
fn settled(seen: &Value, local: &Items, skip: &HashSet<String>) -> bool {
    let mine: Vec<_> = local.iter().filter(|(n, _)| !skip.contains(*n)).collect();
    seen.as_object().is_some_and(|o| o.len() == mine.len()) && mine.iter().all(|(n, v)| seen[n.as_str()]["h"] == hash(v).as_str())
}

/// 开着同步、却超过一天没成功过（顶栏「N 待重连」用）。
/// 2026-12 内容超过官网上限，三台设备停了 5 天没同步，只有设置页里一行红字
pub fn down(db: &Connection) -> Option<Value> {
    let st = state(db);
    let err = st["err"].as_str().filter(|e| !e.is_empty())?;
    let late = now() - st["last"].as_i64().unwrap_or(0) > 86400;
    (st["on"] == true && st["off"] != true && late).then(|| json!({ "k": "carry", "since": st["last"], "err": err }))
}

async fn round_logged(app: &Shared) {
    if let Err(e) = round(app).await {
        let _g = LOCK.lock().await;
        let db = app.db();
        let mut st = state(&db);
        st["err"] = json!(e);
        save_state(&db, &st);
    }
}

/// 每分钟在本机记一次各项的改动时间（见 note_changes）：只读库、不连网、不读钥匙串；没开同步或还在等钥匙就不做
async fn watch(app: crate::store::Shared) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let st = state(&app.db());
        if st["on"] != true || st["off"] == true || st["wait"] == true || !st["items"].is_object() {
            continue;
        }
        let _g = LOCK.lock().await;
        let missing = strs(&st["missing"]);
        // 逐条算指纹（成品带正文）不拿全局库锁、不占异步线程；只在写回时短暂拿锁，且重读最新状态只换 since，
        // 不覆盖这期间界面上改的开关（同步那一轮与这里同拿 LOCK，items 不会在中间变）
        let a = app.clone();
        let Ok(Some(since)) = tokio::task::spawn_blocking(move || {
            let (local, _) = collect(&a, &missing, false);
            let mut st = state(&a.db());
            let before = st["since"].clone();
            note_changes(&mut st, &local, now());
            (st["since"] != before).then(|| st["since"].clone())
        })
        .await
        else {
            continue;
        };
        let db = app.db();
        let mut st = state(&db);
        st["since"] = since;
        save_state(&db, &st);
    }
}

/// 后台：启动 20 秒后一轮，之后 30 分钟一轮；打开开关、点允许、点同步、改了某项开关，或推送通道来了配对的消息时立刻叫醒。
/// 配对中另按 10 秒（10 分钟内）/ 1 分钟（新电脑等了更久）补一轮，推送断了也能走完
pub async fn run(app: crate::store::Shared) {
    tokio::spawn(watch(app.clone()));
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    loop {
        round_logged(&app).await;
        // 统一 30 分钟一轮，着急就点同步按钮；
        // 只有配对那几分钟 3 秒一轮（两边来回交换数字）。打开开关、点允许、点同步、改了某项开关都会立刻叫醒
        let st = state(&app.db());
        let secs = if pairing(&st) { 10 } else if st["wait"] == true { 60 } else { 1800 };
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => {}
            _ = WAKE.notified() => {}
        }
    }
}

/// 配对弹窗要的（/api/state 每 3 秒带上，没有就是 null）：这台在等钥匙 → 验证码与去哪台核对；这台有钥匙 → 等你允许的新电脑
pub fn pair_view(db: &Connection) -> Value {
    let st = state(db);
    let asks: Vec<Value> = st["asks"].as_object().into_iter().flatten()
        .filter(|(_, a)| a["code"].as_str().is_some_and(|c| !c.is_empty()) && a["ok"] != true)
        .map(|(id, a)| json!({ "id": id, "code": a["code"], "name": a["name"] }))
        .collect();
    let code = st["code"].as_str().unwrap_or("");
    // 新电脑一打开开关就弹窗：
    // 还没验证码时说清楚在等谁——其他电脑在线就是「已通知」，都不在线就是「打开后会弹出」
    let waiting = st["wait"] == true && st["on"] == true && st["off"] != true;
    if asks.is_empty() && code.is_empty() && !waiting {
        return Value::Null;
    }
    json!({ "code": code, "on": st["code_on"], "asks": asks, "waiting": waiting, "online": st["online"] })
}

// ── 推送通道：开着同步就连着官网本账号的 SyncHub，配对的每一步对方都会推一句，收到就立刻走一轮 ──

/// 开关变了：让推送通道马上连上 / 断开
static LIVE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// 多端同步开着，或加入了团队（团队的「有变化」也走这条通道）
fn live_on(app: &Shared) -> bool {
    let db = app.db();
    let st = state(&db);
    // 配着手机 App 也连：手机发来的消息靠推送通道马上到
    (st["on"] == true && st["off"] != true) || (!crate::enterprise::session::is_private(&db) && crate::team::live(&db)) || crate::phone_app::on(&db)
}

/// 加入 / 离开团队后叫推送通道重新看要不要连着
pub(crate) fn live_kick() {
    LIVE.notify_one();
}

/// 连一次，直到断开或同步被关掉；返回断开原因（被关掉返回空）
pub(crate) async fn live_session(app: &Shared, url: &str, tok: &str, install: &str) -> String {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = match url.into_client_request() {
        Ok(r) => r,
        Err(e) => return e.to_string(),
    };
    for (k, v) in [("authorization", format!("Bearer {tok}")), ("x-install", install.to_string())] {
        if let Ok(v) = v.parse() {
            req.headers_mut().insert(k, v);
        }
    }
    let (ws, _) = match tokio::time::timeout(std::time::Duration::from_secs(20), tokio_tungstenite::connect_async(req)).await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return format!("推送通道无法连接：{e}"),
        Err(_) => return "推送通道连接超时".into(),
    };
    // 连上时补一轮：断开期间错过的配对消息
    WAKE.notify_one();
    let (mut tx, mut rx) = ws.split();
    // 设备互访：这条通道也转另一台电脑的请求与回复，devlink 经这里发出去
    let (out, mut outq) = tokio::sync::mpsc::unbounded_channel::<String>();
    crate::devlink::hub_up(app, out);
    let why = live_loop(app, &mut tx, &mut rx, &mut outq).await;
    crate::devlink::hub_down(app);
    why
}

async fn live_loop<S, R>(app: &Shared, tx: &mut S, rx: &mut R, outq: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> String
where
    S: futures_util::Sink<tokio_tungstenite::tungstenite::Message> + Unpin,
    S::Error: std::fmt::Display,
    R: futures_util::Stream<Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    // 心跳：官网直接回 pong、不叫醒对象；也借这时看同步还开着没有
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(50));
    ping.tick().await;
    loop {
        tokio::select! {
            m = rx.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    // 另一台电脑经官网转来的 {from, d}；其余是配对的消息
                    let v = serde_json::from_str::<Value>(&t).ok();
                    match v.filter(|v| v["from"].is_string() || crate::phone_app::is_frame(v)) {
                        // 手机 App 的帧：hello / e / peer / bye …
                        Some(v) if !v["from"].is_string() => crate::phone_app::incoming(app, v),
                        Some(v) => crate::devlink::incoming(app, v["from"].as_str().unwrap_or(""), &v["d"]),
                        None => if t.contains("\"pair\"") { WAKE.notify_one(); } else if t.contains("\"team\"") { crate::team::wake(); },
                    }
                }
                Some(Ok(Message::Close(f))) => return f.map(|f| format!("推送通道断开：{}", f.reason)).unwrap_or_else(|| "推送通道断开".into()),
                Some(Err(e)) => return format!("推送通道出错：{e}"),
                None => return "推送通道断开".into(),
                _ => {}
            },
            Some(s) = outq.recv() => if let Err(e) = tx.send(Message::Text(s.into())).await { return format!("推送通道发送失败：{e}") },
            _ = LIVE.notified() => if !live_on(app) { let _ = tx.send(Message::Close(None)).await; return String::new() },
            _ = ping.tick() => {
                if !live_on(app) { let _ = tx.send(Message::Close(None)).await; return String::new() }
                if let Err(e) = tx.send(Message::Text("ping".into())).await { return format!("推送通道发送失败：{e}") }
            }
        }
    }
}

/// 后台：同步开着且登录着就连，断了退避重连（5 秒起，最多 5 分钟）；关着就等开关，不连网
pub async fn live(app: Shared) {
    if crate::demo::on() {
        return;
    }
    // 依赖树里两种加密实现都在，不指定的话建 wss 时 panic（同 relay.rs）
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut wait = 5u64;
    loop {
        let tok = if live_on(&app) { crate::account::token() } else { None };
        let Some(tok) = tok else {
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => {}
                _ = LIVE.notified() => {}
            }
            continue;
        };
        let (base, install) = {
            let db = app.db();
            (crate::account::base(&db), crate::feedback::install_id(&db))
        };
        let url = format!("{}/api/v1/sync/live", base.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1));
        let t0 = now();
        let why = live_session(&app, &url, &tok, &install).await;
        if why.is_empty() {
            continue;
        }
        // 连上过一阵才断的（如网络切换）从 5 秒重新算
        if now() - t0 > 60 {
            wait = 5;
        }
        crate::elog!("[nuttle] {why}，{wait} 秒后重连");
        crate::relay::drop_count(true);
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(wait)) => {}
            _ = LIVE.notified() => {}
        }
        wait = (wait * 2).min(300);
    }
}

/// 管理抽屉里可单独开关的项（与 collect 收的一致，按这个顺序列）
pub const ITEMS: [&str; 10] = ["follows", "platforms", "topics", "claims", "favs", "pieces", "skills", "industry", "digest", "lang"];

/// 设置页要的：开没开、等不等钥匙、上次、出错、同步中的电脑、各项开没开
pub fn view(app: &Shared) -> Value {
    let db = app.db();
    let st = state(&db);
    let skip = strs(&st["skip"]);
    json!({
        "logged_in": crate::account::token().is_some(),
        "on": st["on"] == true && st["off"] != true,
        "wait": st["wait"] == true,
        // 这台在等钥匙时要去旧电脑上核对的数字；旧电脑上等你允许的新电脑（数字齐了才列）
        "code": st["code"].as_str().unwrap_or(""),
        "asks": st["asks"].as_object().into_iter().flatten().filter(|(_, a)| a["code"].as_str().is_some_and(|c| !c.is_empty())).map(|(id, a)| json!({ "id": id, "code": a["code"] })).collect::<Vec<_>>(),
        "last": st["last"], "err": st["err"], "list": st["list"], "removed": st["removed"] == true,
        // 最近一小时连 nuttle.dev 的长连接（推送通道 + 中继）断开几次；≥ relay::FLAKY 时界面提示设直连
        "drops": crate::relay::drop_count(false), "flaky": st["on"] == true && st["off"] != true && crate::relay::drop_count(false) >= crate::relay::FLAKY,
        "items": ITEMS.iter().filter(|n| **n != "platforms").map(|n| json!({ "id": n, "on": !skip.iter().any(|s| s == n) })).collect::<Vec<_>>(),
    })
}

/// 管理抽屉：某一项同步 / 不同步。打开时立刻同步一轮
pub async fn set_item(app: &Shared, id: &str, on: bool) -> Result<Value, String> {
    if !ITEMS.contains(&id) || id == "platforms" {
        return Err("没有该项".into());
    }
    {
        let _g = LOCK.lock().await;
        let db = app.db();
        let mut st = state(&db);
        let mut skip: Vec<String> = strs(&st["skip"]).into_iter().filter(|s| s != id).collect();
        if !on {
            skip.push(id.to_string());
        }
        st["skip"] = json!(skip);
        save_state(&db, &st);
    }
    WAKE.notify_one();
    Ok(view(app))
}

/// 开 / 关这台的同步。关了只停这台，官网上的和别的电脑不动
pub async fn set_on(app: &Shared, on: bool) -> Result<Value, String> {
    {
        let _g = LOCK.lock().await;
        let db = app.db();
        let mut st = state(&db);
        st["on"] = json!(on);
        st["off"] = json!(!on);
        st["err"] = json!("");
        st.as_object_mut().map(|o| o.remove("removed"));
        save_state(&db, &st);
    }
    LIVE.notify_one();
    let tok = crate::account::token().ok_or("请先登录")?;
    if on {
        round(app).await?;
        WAKE.notify_one();
    } else {
        // 关了：从官网的电脑列表里退出（钥匙留在本机，再开不用重新配对）
        let _g = LOCK.lock().await;
        let (base, install) = {
            let db = app.db();
            (crate::account::base(&db), crate::feedback::install_id(&db))
        };
        call(&base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": install, "leave": true })).await?;
        let db = app.db();
        let mut st = state(&db);
        st["list"] = json!([]);
        st["wait"] = json!(false);
        st["code"] = json!("");
        save_state(&db, &st);
    }
    Ok(view(app))
}

/// 移除一台电脑：官网拉黑它；它拿过钥匙的话换一把新的——
/// 官网上的设置用新钥匙重新加密，新钥匙按其余每台（含本机，本机没存上时下一轮还能取回）的公钥各包一份，一次交给官网。
/// 被移除的那台旧钥匙解不开新数据，下次连上官网被拒、自己关掉同步
pub async fn remove(app: &Shared, target: &str) -> Result<Value, String> {
    let tok = crate::account::token().ok_or("请先登录")?;
    let base = crate::account::base(&app.db());
    {
        let _g = LOCK.lock().await;
        remove_with(app, &base, &tok, target).await?;
    }
    round_with(app, &base, &tok).await?;
    Ok(view(app))
}

async fn remove_with(app: &Shared, base: &str, tok: &str, target: &str) -> Result<(), String> {
    let (install, st) = {
        let db = app.db();
        (crate::feedback::install_id(&db), state(&db))
    };
    if target == install {
        return Err("不能移除本机：关掉同步开关即可".into());
    }
    let key = get32(&install, "key").ok_or("本机尚无同步密钥，不能移除其他电脑")?;
    let me = device(&install)?;
    let my_pub = B64.encode(x25519_dalek::PublicKey::from(&me).as_bytes());
    // 被别的电脑抢先放了新数据（409）就重读再来
    for _ in 0..3 {
        let hello = call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": install, "pub": my_pub, "keyed": true, "name": seal(&key, device_name().as_bytes()) })).await?;
        let devices: Vec<Value> = hello["devices"].as_array().cloned().unwrap_or_default();
        let Some(t) = devices.iter().find(|d| d["install_id"] == target) else { return Ok(()) };
        let mut body = json!({ "token": tok, "install_id": install, "target": target, "pub": t["pub"] });
        let mut fresh = None;
        // 那台拿过钥匙：换钥匙。还在等配对的不用换（它从没拿到过）
        if t["keyed"] == true {
            let k2 = random::<32>();
            let got = call(base, "/api/v1/sync/get", json!({ "token": tok, "install_id": install })).await?;
            if let Some(d) = got["data"].as_str() {
                let mut v: Value = serde_json::from_slice(&unpack(&key, d)?).map_err(|e| e.to_string())?;
                // 名册里那台一起去掉，设备通道立即不认它
                if let Some(o) = v["roster"]["v"].as_object_mut() {
                    o.remove(target);
                }
                body["data"] = json!(pack(&k2, &v)?);
                body["base"] = got["ver"].clone();
            }
            // 新钥匙只递给名册里的电脑、用名册里记的公钥：官网往设备列表里加一台假的、或换掉某台的公钥，都拿不到。
            // 不在名册里的（旧版本、还没写进去）这次不递，升级后要重新配对——不能为它退回按官网列表递，那样假的那台也能拿到
            let ro = roster(&app.db());
            for d in devices.iter().filter(|d| d["keyed"] == true && d["install_id"] != target && !ro.contains_key(d["install_id"].as_str().unwrap_or(""))) {
                crate::elog!("[nuttle] 多端同步：{} 不在设备名册里（旧版本或不认识），这次没递新钥匙，升级后要重新配对", d["install_id"].as_str().unwrap_or(""));
            }
            let wraps: serde_json::Map<String, Value> = devices
                .iter()
                .filter(|d| d["install_id"] != target && (d["keyed"] == true || d["install_id"] == install.as_str()))
                .filter_map(|d| {
                    let id = d["install_id"].as_str()?;
                    let p: [u8; 32] = B64.decode(ro.get(id)?["pub"].as_str()?).ok()?.try_into().ok()?;
                    let mut w = wrap(&me, &p, &k2);
                    w["kv"] = json!(kv(&st) + 1);
                    Some((d["install_id"].as_str()?.to_string(), w))
                })
                .collect();
            body["wraps"] = Value::Object(wraps);
            fresh = Some(k2);
        }
        match call(base, "/api/v1/sync/remove", body).await {
            Err(e) if e == "conflict" => continue,
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        if let Some(k2) = fresh {
            {
                let db = app.db();
                let mut ro = roster(&db);
                ro.remove(target);
                crate::devlink::replace_roster(app, &db, &Value::Object(ro))?;
            }
            put32(&install, "key", &k2)?;
            let db = app.db();
            let mut st = state(&db);
            st["kv"] = json!(kv(&st) + 1);
            save_state(&db, &st);
        }
        crate::slog!("[nuttle] 多端同步：已移除一台电脑{}", if fresh.is_some() { "，并换了新的同步钥匙" } else { "" });
        return Ok(());
    }
    Err("其他电脑正在同步，请稍后重试".into())
}

/// 旧电脑上：核对过数字后允许（下一轮把钥匙递过去）或拒绝（这次的请求不再出现）
pub async fn decide(app: &Shared, id: &str, ok: bool) -> Result<Value, String> {
    {
        let _g = LOCK.lock().await;
        mark(app, id, ok)?;
    }
    if ok {
        round(app).await?;
    }
    WAKE.notify_one();
    Ok(view(app))
}

/// 记下允许 / 拒绝；允许的下一轮递钥匙
fn mark(app: &Shared, id: &str, ok: bool) -> Result<(), String> {
    {
        let db = app.db();
        let mut st = state(&db);
        let Some(a) = st["asks"].get_mut(id).filter(|a| a["code"].as_str().is_some_and(|c| !c.is_empty())) else { return Err("本机的请求已不存在".into()) };
        if ok {
            a["ok"] = json!(true);
        } else {
            let c = a["commit"].clone();
            st["asks"].as_object_mut().map(|m| m.remove(id));
            let mut d = strs(&st["denied"]);
            d.push(c.as_str().unwrap_or("").to_string());
            let skip = d.len().saturating_sub(20);
            st["denied"] = json!(d[skip..]);
        }
        save_state(&db, &st);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(v: Value) -> Items {
        v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    use std::sync::Arc;

    #[test]
    fn key_passes_between_computers() {
        let (a, b) = (x25519_dalek::StaticSecret::from(random::<32>()), x25519_dalek::StaticSecret::from(random::<32>()));
        let key = random::<32>();
        let w = wrap(&a, x25519_dalek::PublicKey::from(&b).as_bytes(), &key);
        assert_eq!(unwrap(&b, &w).unwrap(), key);
        let c = x25519_dalek::StaticSecret::from(random::<32>());
        assert!(unwrap(&c, &w).is_err(), "别的电脑解不开");
        let s = seal(&key, b"hello");
        assert_eq!(open(&key, &s).unwrap(), b"hello");
        assert!(open(&random::<32>(), &s).is_err());
    }

    /// 先承诺再算：公开的随机数和承诺对不上，就算不出数字；数字由两边公钥与两个随机数一起定
    #[test]
    fn pairing_digits() {
        let nb = B64.encode(random::<16>());
        assert_eq!(commit_of(&nb), commit_of(&nb));
        assert_ne!(commit_of(&nb), commit_of(&B64.encode(random::<16>())));
        let d = digits("N", "O", "na", &nb);
        assert_eq!(d.len(), 6);
        assert!(d.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(d, digits("N", "O", "na", &nb));
        assert_ne!(digits("N", "O", "na", &nb), digits("N2", "O", "na", &nb), "换了公钥数字就变（百万分之一碰巧相同）");
    }

    #[test]
    fn merges_three_ways() {
        let local = items(json!({ "industry": "drama", "platforms": ["x/a"], "follows": { "wechat": ["g1"], "authors": [], "keywords": [], "interval": "5" } }));
        let remote = json!({ "industry": { "t": 100, "v": "shop" }, "platforms": { "t": 100, "v": ["y/b"] },
                             "follows": { "t": 100, "v": { "wechat": ["g2"], "authors": [], "keywords": ["k"], "interval": "" } }, "lang": { "t": 100, "v": "en" } });
        // 第一次加入：列表并集，本机设过的单项不让，本机没有的项拿过来
        let (ap, out) = merge(&local, &HashSet::new(), &remote, &json!(null), &json!(null), 200);
        assert_eq!(out["platforms"]["v"], json!(["x/a", "y/b"]));
        assert_eq!(out["follows"]["v"]["wechat"], json!(["g1", "g2"]));
        assert_eq!(out["follows"]["v"]["interval"], "5");
        assert_eq!(out["industry"]["v"], "drama");
        assert!(!ap.contains_key("industry"));
        assert_eq!(ap["lang"], "en");
        // 本机从没设过行业：让给另一台
        let (ap, _) = merge(&local, &HashSet::from(["industry"]), &remote, &json!(null), &json!(null), 200);
        assert_eq!(ap["industry"], "shop");
        // 之后：本机没改过 → 官网新的覆盖（含删掉关注）；本机改过且更新 → 本机赢
        let seen = json!({ "industry": { "h": hash(&json!("drama")), "t": 50 }, "platforms": { "h": "上次同步时是别的值", "t": 50 } });
        let (ap, out) = merge(&local, &HashSet::new(), &remote, &seen, &json!(null), 400);
        assert_eq!(ap["industry"], "shop");
        assert!(!ap.contains_key("platforms"), "本机这次改了（算 400），比官网 100 新");
        assert_eq!(out["platforms"]["v"], json!(["x/a"]));
        assert_eq!(out["follows"]["t"], 400, "没有指纹的项按本机刚改算");
        // 两边都改过：按改动时间（本机每分钟记下的，不是同步这轮才发现的时间），单项与按条一样
        let local = items(json!({ "industry": "drama", "favs": { "x/p/1": { "note": "L" }, "x/p/2": { "note": "L2" } } }));
        let remote = json!({ "industry": { "t": 300, "v": "shop" },
                             "favs": { "t": 300, "v": { "x/p/1": { "note": "R" }, "x/p/2": { "note": "R2" } }, "kt": { "x/p/1": 300 } } });
        let orig = |n: &str| hash(&json!({ "note": n }));
        let seen = json!({ "industry": { "h": hash(&json!("old")), "t": 50 }, "favs": { "h": "旧", "keys": { "x/p/1": orig("0"), "x/p/2": orig("0") } } });
        let since = |t: i64| json!({ "industry": { "h": hash(&json!("drama")), "t": t },
                                     "favs": { "keys": { "x/p/1": { "h": orig("L"), "t": t }, "x/p/2": { "h": orig("L2"), "t": t } } } });
        let (ap, out) = merge(&local, &HashSet::new(), &remote, &seen, &since(200), 1000);
        assert_eq!(ap["industry"], "shop", "本机 200 改的，另一台 300 改的：另一台赢，哪怕本机后同步");
        assert_eq!(ap["favs"]["x/p/1"]["note"], "R");
        assert_eq!(out["favs"]["kt"]["x/p/1"], 300);
        assert_eq!(ap["favs"]["x/p/2"]["note"], "R2", "官网没交每条时间（旧版本）按整项的 300 算");
        let (ap, out) = merge(&local, &HashSet::new(), &remote, &seen, &since(400), 1000);
        assert!(!ap.contains_key("industry") && !ap.contains_key("favs"), "本机 400 改的更新：本机赢");
        assert_eq!((out["industry"]["t"].clone(), out["favs"]["kt"]["x/p/1"].clone()), (json!(400), json!(400)));
        // note_changes：改了才记、再改记新时间、改回上次同步的样子就清掉
        let mut st = json!({ "items": { "industry": { "h": hash(&json!("old")) } } });
        note_changes(&mut st, &items(json!({ "industry": "drama" })), 10);
        note_changes(&mut st, &items(json!({ "industry": "drama" })), 20);
        assert_eq!(st["since"]["industry"]["t"], 10, "没再改，时间不动");
        note_changes(&mut st, &items(json!({ "industry": "shop" })), 30);
        assert_eq!(st["since"]["industry"]["t"], 30);
        note_changes(&mut st, &items(json!({ "industry": "old" })), 40);
        assert!(st["since"]["industry"].is_null());
    }

    /// 两台电脑走一遍：A 开同步 → B 登录后自动加入、等钥匙 → A 递钥匙 → B 拿到 A 的设置；B 改了再回到 A
    #[tokio::test(flavor = "multi_thread")]
    async fn two_computers() {
        use axum::{extract::State, routing::post, Json, Router};
        use std::sync::Mutex;
        // 假官网：一个账号，设备表 + 一份密文
        #[derive(Default)]
        struct Srv { gets: i64, devices: Vec<Value>, wrapped: BTreeMap<String, Value>, data: Option<String>, ver: i64, refuse: bool, pair: BTreeMap<String, Value>, removed: BTreeMap<String, Value> }
        type Res = (axum::http::StatusCode, Json<Value>);
        let srv = Arc::new(Mutex::new(Srv::default()));
        type S = Arc<Mutex<Srv>>;
        async fn hello(State(s): State<S>, Json(b): Json<Value>) -> Res {
            let mut g = s.lock().unwrap();
            let id = b["install_id"].as_str().unwrap().to_string();
            if let Some(p) = g.removed.get(&id).cloned() {
                if p != b["pub"] {
                    g.removed.remove(&id);
                } else {
                    return (axum::http::StatusCode::FORBIDDEN, Json(json!({ "removed": true })));
                }
            }
            let keyed = b["keyed"] == true || g.wrapped.contains_key(&id);
            g.devices.retain(|d| d["install_id"] != id.as_str());
            g.devices.push(json!({ "install_id": id, "pub": b["pub"], "keyed": keyed, "name": b["name"] }));
            if let Some(c) = b["commit"].as_str() {
                if g.pair.get(&id).is_none_or(|p| p["commit"] != c) {
                    g.pair.insert(id.clone(), json!({ "commit": c, "na": null, "na_from": null, "nb": null }));
                }
            }
            let devices: Vec<Value> = g.devices.iter().map(|d| { let mut d = d.clone(); d["pair"] = g.pair.get(d["install_id"].as_str().unwrap()).cloned().unwrap_or(Value::Null); d }).collect();
            (axum::http::StatusCode::OK, Json(json!({ "devices": devices, "wrapped": g.wrapped.get(&id).cloned(), "has_data": g.data.is_some(), "ver": g.ver })))
        }
        async fn wrap_(State(s): State<S>, Json(b): Json<Value>) -> Json<Value> {
            let mut g = s.lock().unwrap();
            let id = b["install_id"].as_str().unwrap().to_string();
            g.wrapped.insert(id.clone(), b["wrapped"].clone());
            g.pair.remove(&id);
            Json(json!({ "ok": true }))
        }
        async fn pair(State(s): State<S>, Json(b): Json<Value>) -> Json<Value> {
            let mut g = s.lock().unwrap();
            let Some(p) = g.pair.get_mut(b["install_id"].as_str().unwrap()) else { return Json(json!({ "ok": false })) };
            let ok = if b["na"].is_string() && p["na"].is_null() {
                p["na"] = b["na"].clone();
                p["na_from"] = b["from"].clone();
                true
            } else if b["nb"].is_string() && !p["na"].is_null() && p["nb"].is_null() {
                p["nb"] = b["nb"].clone();
                true
            } else {
                false
            };
            Json(json!({ "ok": ok }))
        }
        async fn get(State(s): State<S>, Json(b): Json<Value>) -> Res {
            let mut g = s.lock().unwrap();
            g.gets += 1;
            if b["install_id"].as_str().is_some_and(|i| g.removed.contains_key(i)) {
                return (axum::http::StatusCode::FORBIDDEN, Json(json!({ "removed": true })));
            }
            (axum::http::StatusCode::OK, Json(json!({ "ver": g.ver, "data": g.data })))
        }
        async fn remove(State(s): State<S>, Json(b): Json<Value>) -> Res {
            let mut g = s.lock().unwrap();
            let t = b["target"].as_str().unwrap().to_string();
            if b["data"].is_string() {
                if b["base"].as_i64() != Some(g.ver) {
                    return (axum::http::StatusCode::CONFLICT, Json(json!({})));
                }
                g.ver += 1;
                g.data = b["data"].as_str().map(String::from);
            }
            g.removed.insert(t.clone(), b["pub"].clone());
            g.devices.retain(|d| d["install_id"] != t.as_str());
            g.wrapped.remove(&t);
            g.pair.remove(&t);
            for (id, w) in b["wraps"].as_object().cloned().unwrap_or_default() {
                g.wrapped.insert(id, w);
            }
            (axum::http::StatusCode::OK, Json(json!({ "ok": true, "ver": g.ver })))
        }
        async fn put(State(s): State<S>, Json(b): Json<Value>) -> (axum::http::StatusCode, Json<Value>) {
            let mut g = s.lock().unwrap();
            if b["install_id"].as_str().is_some_and(|i| g.removed.contains_key(i)) {
                return (axum::http::StatusCode::FORBIDDEN, Json(json!({ "removed": true })));
            }
            if g.refuse {
                return (axum::http::StatusCode::CONFLICT, Json(json!({ "error": "别的电脑刚同步过" })));
            }
            g.ver += 1;
            g.data = b["data"].as_str().map(String::from);
            (axum::http::StatusCode::OK, Json(json!({ "ver": g.ver })))
        }
        let r = Router::new().route("/api/v1/sync/hello", post(hello)).route("/api/v1/sync/wrap", post(wrap_)).route("/api/v1/sync/get", post(get)).route("/api/v1/sync/put", post(put)).route("/api/v1/sync/pair", post(pair)).route("/api/v1/sync/remove", post(remove)).with_state(srv.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });

        let (a, b, guards, ids) = walk(&base, ["t", "t"]).await;
        // 官网上只有密文
        assert!(srv.lock().unwrap().data.as_deref().is_some_and(|d| !d.contains("drama")));
        // 电脑名：官网上是密文；配好后两边列表里都是真名（两台在同一个测试进程里，名字相同）
        let real = device_name();
        assert!(srv.lock().unwrap().devices.iter().all(|d| d["name"].as_str().is_some_and(|n| !n.contains(&real))), "官网看不到电脑名");
        round_with(&a, &base, "t").await.unwrap();
        let names: Vec<String> = state(&a.db())["list"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, [real.clone(), real.clone()], "配好后对面的名字解得开");
        // 两边都没变：不再整份下载；上次出的错也清掉
        round_with(&b, &base, "t").await.unwrap();
        round_with(&a, &base, "t").await.unwrap();
        let gets = srv.lock().unwrap().gets;
        {
            let db = a.db();
            let mut st = state(&db);
            (st["err"], st["last"]) = (json!("断网"), json!(now() - 2 * 86400));
            save_state(&db, &st);
            assert_eq!(down(&db).unwrap()["err"], "断网", "一天没成功要让人看见");
        }
        let st = round_with(&a, &base, "t").await.unwrap();
        assert_eq!((srv.lock().unwrap().gets, st["err"].as_str()), (gets, Some("")), "没变不取");
        assert!(down(&a.db()).is_none());
        // 第三台 E 来配对：A 先回了 na，B 照样算出同一串数字、在 B 上点允许，E 拿到钥匙
        {
            let (es, nb) = (x25519_dalek::StaticSecret::from(random::<32>()), B64.encode(random::<16>()));
            let (e, e_pub) = (format!("test-carry-e-{}", std::process::id()), B64.encode(x25519_dalek::PublicKey::from(&es).as_bytes()));
            call(&base, "/api/v1/sync/hello", json!({ "token": "t", "install_id": e, "pub": e_pub, "keyed": false, "commit": commit_of(&nb), "name": "" })).await.unwrap();
            round_with(&a, &base, "t").await.unwrap();
            call(&base, "/api/v1/sync/pair", json!({ "token": "t", "install_id": e, "nb": nb })).await.unwrap();
            round_with(&b, &base, "t").await.unwrap();
            let na = srv.lock().unwrap().pair[&e]["na"].as_str().unwrap().to_string();
            let a_pub = B64.encode(x25519_dalek::PublicKey::from(&device(&ids[0]).unwrap()).as_bytes());
            let ask = view(&b)["asks"][0].clone();
            assert_eq!(ask["code"], digits(&e_pub, &a_pub, &na, &nb).as_str(), "B 上的数字与 E 上的一样：{ask}");
            mark(&b, &e, true).unwrap();
            round_with(&b, &base, "t").await.unwrap();
            let w = srv.lock().unwrap().wrapped[&e].clone();
            assert_eq!(unwrap(&es, &w).ok(), get32(&ids[0], "key"), "E 解得开 B 递的钥匙");
            let mut g = srv.lock().unwrap();
            g.devices.retain(|d| d["install_id"] != e.as_str());
            g.wrapped.remove(&e);
        }
        // 放回官网被拒（409）：这轮写回本机的不能在下一轮被当成本机刚改的，盖掉别的电脑之后改的
        store::set_setting(&a.db(), "ui_lang", "en").unwrap();
        round_with(&a, &base, "t").await.unwrap();
        srv.lock().unwrap().refuse = true;
        store::set_setting(&b.db(), "follows_keywords", r#"["剪辑","短剧","运镜"]"#).unwrap();
        round_with(&b, &base, "t").await.unwrap();
        assert_eq!(store::setting(&b.db(), "ui_lang", ""), "en", "写回本机了，放回官网被拒");
        srv.lock().unwrap().refuse = false;
        store::set_setting(&a.db(), "ui_lang", "zh").unwrap();
        round_with(&a, &base, "t").await.unwrap();
        round_with(&b, &base, "t").await.unwrap();
        assert_eq!(store::setting(&b.db(), "ui_lang", ""), "zh", "A 之后改的赢");
        round_with(&a, &base, "t").await.unwrap();
        assert_eq!(store::setting(&a.db(), "ui_lang", ""), "zh");
        assert_eq!(store::setting(&a.db(), "follows_keywords", ""), r#"["剪辑","短剧","运镜"]"#, "B 被拒的那次改动下一轮补上");
        removal(&a, &b, &ids, &base, "t").await;
        forget(&ids);
        drop(guards);
    }

    /// 移除电脑（假官网与本地真官网共用，只走接口）：A、B 已配好。
    /// 造一台拿过钥匙的 C → A 移除 C：A、B 换到新钥匙照常同步，旧钥匙解不开官网上的新数据，C 再来被拒；
    /// A 再移除 B：B 下一轮自己关掉同步、删掉钥匙；B 重新打开同步 → 新密钥对、按新电脑等配对
    async fn removal(a: &Shared, b: &Shared, ids: &[String], base: &str, tok: &str) {
        let c_pub = B64.encode(x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(random::<32>())).as_bytes());
        let c = format!("test-carry-c-{}", std::process::id());
        call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": c, "pub": c_pub, "keyed": true, "name": "" })).await.unwrap();
        // 名册：A、B 都在、各带两把公钥；官网自己加的 D（说是有钥匙，其实谁都没递过）不在名册里，换钥匙时拿不到
        let ro = roster(&a.db());
        assert!(ids.iter().all(|id| ro.get(id).is_some_and(|r| r["pub"].is_string() && r["chan"].is_string())), "{ro:?}");
        assert_eq!(roster(&b.db()).len(), 2);
        let d = format!("test-carry-d-{}", std::process::id());
        call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": d, "pub": c_pub, "keyed": true, "name": "" })).await.unwrap();
        round_with(a, base, tok).await.unwrap();
        assert!(state(&a.db())["list"].as_array().unwrap().iter().any(|d| d["id"] == c.as_str()));
        let old = get32(&ids[0], "key").unwrap();
        remove_with(a, base, tok, &c).await.unwrap();
        let new = get32(&ids[0], "key").unwrap();
        assert_ne!(old, new, "换了钥匙");
        assert_eq!(kv(&state(&a.db())), 2);
        let got = call(base, "/api/v1/sync/get", json!({ "token": tok, "install_id": ids[0] })).await.unwrap();
        assert!(unpack(&old, got["data"].as_str().unwrap()).is_err(), "旧钥匙解不开新数据");
        assert_eq!(call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": c, "pub": c_pub, "keyed": true, "name": "" })).await.unwrap_err(), REMOVED);
        let hd = call(base, "/api/v1/sync/hello", json!({ "token": tok, "install_id": d, "pub": c_pub, "keyed": true, "name": "" })).await.unwrap();
        assert!(hd["wrapped"].is_null(), "不在名册里的 D 拿不到新钥匙：{hd}");
        // B 下一轮拿到新钥匙，照常同步
        round_with(b, base, tok).await.unwrap();
        assert_eq!(get32(&ids[1], "key"), Some(new));
        assert_eq!(kv(&state(&b.db())), 2);
        // 收掉 D（又换一次钥匙），B 下一轮照样接上
        remove_with(a, base, tok, &d).await.unwrap();
        round_with(b, base, tok).await.unwrap();
        assert_eq!(get32(&ids[1], "key"), get32(&ids[0], "key"));
        store::set_setting(&b.db(), "ui_lang", "en").unwrap();
        round_with(b, base, tok).await.unwrap();
        round_with(a, base, tok).await.unwrap();
        assert_eq!(store::setting(&a.db(), "ui_lang", ""), "en", "换钥匙后照常同步");
        assert!(state(&a.db())["list"].as_array().unwrap().iter().all(|d| d["id"] != c.as_str()), "列表里没有 C 了");
        // A 移除 B：B 下一轮被拒、自己关掉
        remove_with(a, base, tok, &ids[1]).await.unwrap();
        let st = round_with(b, base, tok).await.unwrap();
        assert_eq!((st["on"].clone(), st["removed"].clone()), (json!(false), json!(true)));
        assert!(get32(&ids[1], "key").is_none() && get32(&ids[1], "device").is_none(), "B 删掉了钥匙与密钥对");
        round_with(a, base, tok).await.unwrap();
        assert_eq!(state(&a.db())["list"].as_array().unwrap().len(), 1, "只剩 A");
        // B 重新打开：新密钥对，不再被拒，按新电脑等配对
        {
            let db = b.db();
            let mut st = state(&db);
            st["on"] = json!(true);
            st["off"] = json!(false);
            save_state(&db, &st);
        }
        let st = round_with(b, base, tok).await.unwrap();
        assert_eq!(st["wait"], true, "重新加入要配对：{st}");
        assert!(get32(&ids[1], "key").is_none());
    }

    /// 测完删掉按安装编号存的钥匙
    fn forget(ids: &[String]) {
        for id in ids {
            for w in ["device", "key", "chan"] {
                if let Ok(e) = secret(id, w) {
                    let _ = e.delete_credential();
                }
            }
        }
    }

    /// 两台电脑走一遍（假官网与本地真官网共用）：A 开同步 → B 登录后自动加入、等钥匙 → A 递钥匙 → B 拿到 A 的设置；B 改了再回到 A
    async fn walk(base: &str, toks: [&str; 2]) -> (Shared, Shared, (store::TempDir, store::TempDir), Vec<String>) {
        // 两台：各自的数据目录与安装编号（钥匙按安装编号存凭据，测完删掉）
        let mk = |n: &str| {
            let d = std::env::temp_dir().join(format!("nuttle-carry-{n}-{}-{}", std::process::id(), toks[0].len()));
            let app = std::sync::Arc::new(store::open(d.clone()).unwrap());
            let db = app.db();
            store::set_setting(&db, "account_endpoint", &base).unwrap();
            store::set_setting(&db, "install_id", &format!("test-carry-{n}-{}-{}", std::process::id(), toks[0].len())).unwrap();
            drop(db);
            (app, store::TempDir(d))
        };
        let (a, _da) = mk("a");
        let (b, _db) = mk("b");
        let ids: Vec<String> = [&a, &b].iter().map(|x| crate::feedback::install_id(&x.db())).collect();
        // 只测同步本身：不经真的登录，用 round_with 带上假官网与登录凭证
        store::set_setting(&a.db(), "industry", "drama").unwrap();
        store::set_setting(&a.db(), "follows_keywords", r#"["剪辑"]"#).unwrap();
        let go = |app: &Shared| {
            let app = app.clone();
            let base = base.to_string();
            let tok = if Arc::ptr_eq(&app, &a) { toks[0] } else { toks[1] };
            async move { round_with(&app, &base, tok).await }
        };
        // A 开了同步：第一台，自己生成钥匙、放上去
        {
            let db = a.db();
            save_state(&db, &json!({ "on": true }));
        }
        go(&a).await.unwrap();
                // B 登录了、没开：看到账号有同步，自动加入，等钥匙
        let st = go(&b).await.unwrap();
        assert_eq!(st["wait"], true);
        // 递钥匙前核对数字：A 回随机数 → B 公开随机数、显示数字 → A 也算出数字，两边一样；A 不点允许就不递
        go(&a).await.unwrap();
        go(&b).await.unwrap();
        go(&a).await.unwrap();
        let (va, vb) = (view(&a), view(&b));
        let code = vb["code"].as_str().unwrap().to_string();
        assert_eq!(code.len(), 6, "{vb}");
        assert_eq!(va["asks"][0]["code"], code.as_str(), "两边显示同一串数字");
        go(&a).await.unwrap();
        assert_eq!(go(&b).await.unwrap()["wait"], true, "没点允许不递");
        mark(&a, va["asks"][0]["id"].as_str().unwrap(), true).unwrap();
        go(&a).await.unwrap();
        let st = go(&b).await.unwrap();
        assert_eq!(st["wait"], false);
        assert!(view(&a)["asks"].as_array().unwrap().is_empty());
        assert_eq!(store::setting(&b.db(), "industry", ""), "drama");
        assert_eq!(store::setting(&b.db(), "follows_keywords", ""), r#"["剪辑"]"#);
        // B 改关注词 → A 拿到；官网上只有密文
        store::set_setting(&b.db(), "follows_keywords", r#"["剪辑","短剧"]"#).unwrap();
        go(&b).await.unwrap();
        go(&a).await.unwrap();
        assert_eq!(store::setting(&a.db(), "follows_keywords", ""), r#"["剪辑","短剧"]"#);
        // 二期：A 收藏一条、写一篇成品、主题下一条方案（出处里有微信原话）→ B 拿到，微信原话不出这台
        {
            let db = a.db();
            db.execute("INSERT INTO entity_tags (platform, kind, id, tag, note, by, ts) VALUES ('x','post','p1','收藏','好帖','human',5)", []).unwrap();
            // 原文在 A（出处标来源只认本机有的）
            for (p, k, id) in [("x", "post", "p1"), ("wechat-local", "message", "m1")] {
                db.execute("INSERT INTO entities (platform, kind, id, source, data) VALUES (?1,?2,?3,'t','{}')", params![p, k, id]).unwrap();
            }
            db.execute("INSERT INTO pieces (kind, title, body, status, refs, created, updated) VALUES ('article','标题','正文','draft','[{\"ref\":\"nuttle:x/post/p1\",\"label\":\"出处\"}]',100,100)", []).unwrap();
            db.execute("INSERT INTO kb_topics (name, need, keywords, created, updated) VALUES ('编程工具','','[]',1,1)", []).unwrap();
            let tid: i64 = db.query_row("SELECT id FROM kb_topics WHERE name='编程工具'", [], |r| r.get(0)).unwrap();
            db.execute("INSERT INTO kb_claims (topic_id, title, detail, valid_from, evidence, created, updated) VALUES (?1,'先写 CLAUDE.md','细节',1,?2,7,7)",
                params![tid, json!([{ "platform": "wechat-local", "kind": "message", "id": "m1", "quote": "群里的原话" }, { "platform": "x", "kind": "post", "id": "p1", "quote": "公开的原话" }]).to_string()]).unwrap();
        }
        go(&a).await.unwrap();
        go(&b).await.unwrap();
        {
            let db = b.db();
            assert_eq!(db.query_row("SELECT note FROM entity_tags WHERE id='p1' AND tag='收藏'", [], |r| r.get::<_, String>(0)).unwrap(), "好帖");
            assert_eq!(db.query_row("SELECT body FROM pieces WHERE kind='article' AND created=100", [], |r| r.get::<_, String>(0)).unwrap(), "正文");
            let ev: String = db.query_row("SELECT evidence FROM kb_claims WHERE title='先写 CLAUDE.md' AND status='current'", [], |r| r.get(0)).unwrap();
            assert!(!ev.contains("群里的原话") && ev.contains("公开的原话"), "{ev}");
            // 原文只在 A：B 上的出处标着 A，点开去 A 读（双机实测）
            let ia = crate::feedback::install_id(&a.db());
            let refs: String = db.query_row("SELECT refs FROM pieces WHERE created=100", [], |r| r.get(0)).unwrap();
            assert_eq!(refs, format!("[{{\"ref\":\"nuttle@{ia}:x/post/p1\",\"label\":\"出处\"}}]"));
            let ev: Value = serde_json::from_str(&ev).unwrap();
            assert!(ev.as_array().unwrap().iter().all(|e| e["device"] == ia.as_str()), "{ev}");
        }
        // 按条合并：B 取消收藏、A 改成品 → 两边各自的改动都到对面
        b.db().execute("DELETE FROM entity_tags WHERE id='p1'", []).unwrap();
        a.db().execute("UPDATE pieces SET body='改过的正文' WHERE created=100", []).unwrap();
        go(&b).await.unwrap();
        go(&a).await.unwrap();
        go(&b).await.unwrap();
        assert_eq!(a.db().query_row("SELECT count(*) FROM entity_tags WHERE id='p1'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "B 取消的收藏到了 A");
        assert_eq!(b.db().query_row("SELECT body FROM pieces WHERE created=100", [], |r| r.get::<_, String>(0)).unwrap(), "改过的正文", "A 改的成品到了 B");
        // B 上以前同步来、没标来源的旧数据：B 发出去不能把 A 的原文冒认成 B 的；A 下一轮把来源补给 B
        b.db().execute("UPDATE pieces SET refs=?1 WHERE created=100", [r#"[{"ref":"nuttle:x/post/p1","label":"出处"}]"#]).unwrap();
        b.db().execute("UPDATE kb_claims SET evidence=replace(evidence, ',\"device\":\"' || ?1 || '\"', '') WHERE title='先写 CLAUDE.md'", [crate::feedback::install_id(&a.db())]).unwrap();
        b.db().execute("UPDATE pieces SET body='B 改的正文' WHERE created=100", []).unwrap();
        go(&b).await.unwrap();
        go(&a).await.unwrap();
        go(&b).await.unwrap();
        let ia = crate::feedback::install_id(&a.db());
        let ev: String = b.db().query_row("SELECT evidence FROM kb_claims WHERE title='先写 CLAUDE.md' AND status='current'", [], |r| r.get(0)).unwrap();
        assert!(ev.matches(&format!("\"device\":\"{ia}\"")).count() == 2, "B 的旧出处补上了来源 A：{ev}");
        // 来回同步过后，A 自己的引用、出处原样（不带本机标记、微信原话还在）
        assert_eq!(a.db().query_row("SELECT refs FROM pieces WHERE created=100", [], |r| r.get::<_, String>(0)).unwrap(), r#"[{"ref":"nuttle:x/post/p1","label":"出处"}]"#);
        let ev: String = a.db().query_row("SELECT evidence FROM kb_claims WHERE title='先写 CLAUDE.md'", [], |r| r.get(0)).unwrap();
        assert!(ev.contains("群里的原话") && !ev.contains("device"), "{ev}");
        (a, b, (_da, _db), ids)
    }

    /// 对着本地的真官网（wrangler dev --local）走一遍：NUTTLE_SYNC_BASE、NUTTLE_SYNC_TOK_A / _B（同一账号两次登录的凭证）
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn two_computers_real_worker() {
        let v = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("缺 {k}"));
        let (base, ta, tb) = (v("NUTTLE_SYNC_BASE"), v("NUTTLE_SYNC_TOK_A"), v("NUTTLE_SYNC_TOK_B"));
        let (a, b, _guards, ids) = walk(&base, [&ta, &tb]).await;
        removal(&a, &b, &ids, &base, &ta).await;
        forget(&ids);
    }
}
