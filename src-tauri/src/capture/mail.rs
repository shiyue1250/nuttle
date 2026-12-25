//! 邮箱：IMAP 连接器，按协议写、不按品牌写。
//! 一个「邮箱」平台、多个账户（像 Mac 的邮件应用，统一在一处，也方便以后的 mailbot）。
//! 服务商（QQ、网易、Gmail……的服务器地址、端口、开通说明）列在平台包 platform.json 的 `connector.providers`，加服务商只推包；
//! 列表外的选「其他」自己填服务器。
//! 每个账户的授权码 / 应用专用密码存系统凭据管理器，不进库。只读：BODY.PEEK 取信（不改已读），不发信、不删信、不动文件夹。
//! 首次同步每个文件夹取最近 7 天，之后按 UID 增量；交回 /nuttle/mail/messages（每封带 account），由平台包的映射卡解析。
//! 附件 ≤ 20MB 的存到 <数据目录>/mail/<账户>/<信>/ 下，记录里写文件名、大小、类型和相对路径。
//! 为 mailbot 留的字段（同意先补，原始邮件不留存、事后补不回来）：抄送、会话（In-Reply-To / References 串成 thread）、
//! 分类信号（List-Id、退订链接、Precedence、Auto-Submitted）、标记（已读 / 已回复 / 星标，最近 7 天每轮刷新）。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::TryStreamExt;
use mail_parser::{MessageParser, MimeHeaders};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::store::{self, now, Shared};

const KEY_SERVICE: &str = "dev.nuttle.desktop";
/// 第一次同步一个文件夹往回取几天
const FIRST_BACK_DAYS: i64 = 7;
/// 每个文件夹每次最多取几封，剩下的下一轮接着取（第一次同步取最新的这些、更早的不补；之后从旧到新，一封不漏）
const MAX_PER_SYNC: usize = 200;
/// 一个账户一次同步最长多久：睡眠唤醒后旧连接半开，读会一直等，后台同步就此停掉。超时算这次失败，下一轮重来
const SYNC_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 600 });
const ATTACH_MAX: usize = 20 * 1024 * 1024;
const CONTENT_MAX: usize = 20_000;
/// 一个附件读出的文字最多存这么多字（详情、拆解用）
const ATT_TEXT_MAX: usize = 20_000;
const LOGIN_FAILED: &str = "登录失败";
/// 已收下的信里，最近几天的每轮再看一次标记（已读 / 已回复 / 星标），变了就重取那封（增量同步不会再碰旧信）
const FLAG_DAYS: i64 = 7;
/// 往前补拉：一次每个文件夹最多补多少封（从近往远），要更早的再点一次
const BACK_MAX: usize = 1000;
/// 补拉一次最长多久：一千封带附件比平常的增量慢得多
const BACK_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 3600 });
/// 列表外的服务商：自己填服务器与端口
const CUSTOM: &str = "custom";

thread_local! {
    // 单测不碰系统凭据管理器；测试里连本机假服务器（不走 TLS）
    static TEST_SECRET: std::cell::RefCell<HashMap<String, String>> = std::cell::RefCell::new(HashMap::new());
}

fn key_user(user: &str) -> String {
    format!("mail:{user}")
}

fn secret(user: &str) -> Option<String> {
    if cfg!(test) {
        return TEST_SECRET.with(|s| s.borrow().get(user).cloned());
    }
    keyring::Entry::new(KEY_SERVICE, &key_user(user)).ok()?.get_password().ok().filter(|k| !k.is_empty())
}

fn set_secret(user: &str, k: &str) -> Result<(), String> {
    if cfg!(test) {
        TEST_SECRET.with(|s| {
            let mut s = s.borrow_mut();
            if k.is_empty() { s.remove(user) } else { s.insert(user.to_string(), k.to_string()) }
        });
        return Ok(());
    }
    let e = keyring::Entry::new(KEY_SERVICE, &key_user(user)).map_err(|e| e.to_string())?;
    if k.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(k).map_err(|e| e.to_string())
}

/// 装着的平台包里的 IMAP 连接器（按包 id 排）
fn connectors(db: &Connection) -> Vec<Value> {
    let all: Map<String, Value> = serde_json::from_str(&store::setting(db, "pack_connectors", "{}")).unwrap_or_default();
    let seeded: Map<String, Value> = serde_json::from_str(&store::setting(db, "seeded_packs", "{}")).unwrap_or_default();
    let mut ids = all.keys().filter(|id| seeded.contains_key(*id) && all[*id]["kind"] == "imap").cloned().collect::<Vec<_>>();
    ids.sort();
    ids.iter().map(|id| all[id].clone()).collect()
}

/// 装着的平台包里 IMAP 连接器列的服务商：[{id, name, domains, host, port, help, secret_label, folders}]
pub fn providers(db: &Connection) -> Vec<Value> {
    let mut seen = HashSet::new();
    connectors(db)
        .iter()
        .flat_map(|c| {
            c["providers"].as_array().cloned().unwrap_or_default().into_iter().map(|mut p| {
                if !p["folders"].is_array() {
                    p["folders"] = c["folders"].clone();
                }
                p
            })
        })
        .filter(|p| p["host"].as_str().is_some_and(|h| !h.is_empty()) && p["id"].as_str().is_some_and(|id| id != CUSTOM && seen.insert(id.to_string())))
        .collect()
}

/// 分类规则：平台包 connector.classify，从上往下第一条条件全满足的定类型
fn rules(db: &Connection) -> Vec<Value> {
    connectors(db).iter().flat_map(|c| c["classify"].as_array().cloned().unwrap_or_default()).collect()
}

/// 「往来要有证据」用的（真实 QQ 邮箱 15 封「往来」全是银行、店铺通知，「等你回」让人回对账单）：
/// 这个账户写过信的地址、发过言的会话。从库里这个账户自己发的信算（同步了「已发送」或抄送了自己时才有）
#[derive(Default)]
struct Known {
    addrs: HashSet<String>,
    threads: HashSet<String>,
}

fn known(db: &Connection, user: &str) -> Known {
    let mut k = Known::default();
    let sql = "SELECT json_extract(data, '$.to'), json_extract(data, '$.cc'), json_extract(data, '$.thread') FROM entities
               WHERE platform = 'mail' AND kind = 'mail' AND lower(json_extract(data, '$.account')) = ?1 AND lower(json_extract(data, '$.from')) = ?1";
    if let Ok(mut st) = db.prepare(sql) {
        let rows = st.query_map([user], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)));
        for (to, cc, th) in rows.into_iter().flatten().flatten() {
            for a in [to, cc].into_iter().flatten() {
                k.addrs.extend(a.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()));
            }
            k.threads.extend(th);
        }
    }
    k
}

/// 往来信 / 通知 / 订阅 / 广告；都不满足是往来信（personal，平台包 0.2.0 起用一条无条件规则兜底成通知）。规则里不认识的条件 = 这条不满足
fn category(r: &Value, rules: &[Value], known: &Known) -> String {
    let low = |k: &str| r[k].as_str().unwrap_or("").to_lowercase();
    let any = |v: &Value, hay: &str| v.as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|x| !x.is_empty() && hay.contains(&x.to_lowercase()))));
    let hit = |rule: &Map<String, Value>| {
        rule.iter().filter(|(k, _)| *k != "category").all(|(k, v)| match k.as_str() {
            "subject" => any(v, &low("subject")),
            "from" => any(v, &low("from")),
            "precedence" => v.as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(&low("precedence")))),
            "list" => *v == json!(!low("list_id").is_empty() || r["unsubscribe"] == true),
            "auto" => *v == json!(!matches!(low("auto_submitted").as_str(), "" | "no")),
            "answered" => *v == r["answered"],
            "own" => *v == json!(!low("from").is_empty() && low("from") == low("account")),
            "known" => *v == json!(known.addrs.contains(&low("from")) || r["thread"].as_str().is_some_and(|t| known.threads.contains(t))),
            "to_me" => *v == json!(low("to").split(',').any(|x| x.trim() == low("account"))),
            _ => false,
        })
    };
    rules.iter().filter_map(|x| x.as_object()).find(|x| hit(x)).and_then(|x| x["category"].as_str()).unwrap_or("personal").to_string()
}

/// 装了邮箱平台包（有 IMAP 连接器）
fn installed(db: &Connection) -> bool {
    !connectors(db).is_empty()
}

/// 按地址后缀认服务商（qq.com → QQ 邮箱）
fn detect(providers: &[Value], user: &str) -> Option<String> {
    let dom = user.rsplit_once('@')?.1.to_lowercase();
    providers.iter().find(|p| p["domains"].as_array().into_iter().flatten().any(|d| d.as_str() == Some(&dom))).and_then(|p| p["id"].as_str().map(String::from))
}

/// 账户：键是小写的邮箱地址
fn accounts(db: &Connection) -> Map<String, Value> {
    serde_json::from_str(&store::setting(db, "mail_accounts", "{}")).unwrap_or_default()
}

fn account(db: &Connection, user: &str) -> Value {
    accounts(db).get(user).cloned().unwrap_or(Value::Null)
}

fn save_accounts(db: &Connection, a: &Map<String, Value>) -> rusqlite::Result<()> {
    store::set_setting(db, "mail_accounts", &Value::Object(a.clone()).to_string())
}

/// 登录被服务器拒绝：后台不再自动试（反复错会被服务商锁号）。
/// 0.5.21 及更早把登录途中断线也记成这个，邮箱从此不再同步；那些按当时留下的错误文字放行
fn refused(a: &Value) -> bool {
    a["auth_failed"] == true && !a["last_sync"]["error"].as_str().is_some_and(|e| e.contains("：io: ") || e.ends_with("connection lost"))
}

/// 收不到信的账户（顶栏「N 待重连」用）：登录被拒立刻算；连不上满 6 小时才算，短时断网会自己好
pub fn down(db: &Connection) -> Vec<Value> {
    if !enabled(db) {
        return vec![];
    }
    let late = |a: &Value| a["fail_since"].as_i64().is_some_and(|t| now() - t > 6 * 3600);
    let list = accounts(db);
    list.iter().filter(|(_, a)| a["enabled"] != false && (refused(a) || late(a))).map(|(u, a)| json!({ "k": "mail", "name": u, "refused": refused(a), "since": a["fail_since"] })).collect()
}

/// 平台页「邮件」的开关：总开关开着，且至少有一个开着的账户
pub fn enabled(db: &Connection) -> bool {
    store::setting(db, "mail_on", "1") == "1" && accounts(db).values().any(|a| a["enabled"] != false)
}

/// 总开关（平台页）；各账户自己的开关在设置抽屉里
pub fn set_enabled(db: &Connection, on: bool) -> Result<(), String> {
    store::set_setting(db, "mail_on", if on { "1" } else { "0" }).map_err(|e| e.to_string())
}

/// 没选过就是收件箱（「其他」服务商没有包里的默认值）
fn labels(v: &Value) -> Vec<Value> {
    let l: Vec<Value> = v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|f| json!({ "name": f, "label": folder_label(f) })).collect();
    if l.is_empty() { vec![json!({ "name": "INBOX", "label": "INBOX" })] } else { l }
}

/// 控制台看的配置：服务商列表 + 每个账户（不回授权码本身）
pub fn config(db: &Connection) -> Value {
    let ps = providers(db);
    // 每个账户各类信多少封：{账户: {personal: n, ...}}
    let mut counts: Map<String, Value> = Map::new();
    if let Ok(mut st) = db.prepare("SELECT json_extract(data, '$.account'), COALESCE(json_extract(data, '$.category'), 'personal'), COUNT(*) FROM entities WHERE platform = 'mail' GROUP BY 1, 2") {
        let rows = st.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, String>(1)?, r.get::<_, i64>(2)?)));
        for (a, c, n) in rows.into_iter().flatten().flatten() {
            counts.entry(a).or_insert_with(|| json!({}))[c] = json!(n);
        }
    }
    let list: Vec<Value> = accounts(db)
        .iter()
        .map(|(user, a)| {
            let p = ps.iter().find(|p| p["id"] == a["provider"]).cloned().unwrap_or(Value::Null);
            let custom = a["provider"] == CUSTOM;
            json!({
                "user": user, "provider": a["provider"],
                "provider_name": if custom { json!("") } else { p["name"].clone() },
                "host": if custom { a["host"].clone() } else { p["host"].clone() },
                "port": if custom { a["port"].clone() } else { p["port"].clone() },
                "folders": labels(if a["folders"].is_array() { &a["folders"] } else { &p["folders"] }),
                "has_secret": secret(user).is_some(), "enabled": a["enabled"] != false, "last_sync": a["last_sync"],
                "counts": counts.get(user).cloned().unwrap_or(json!({})),
            })
        })
        .collect();
    json!({ "installed": installed(db), "on": enabled(db), "providers": ps, "accounts": list })
}

/// 添加 / 修改一个账户：{user, provider?, host?, port?, folders?, secret?, enabled?}
/// provider 不传按地址后缀认；"custom" 要带 host。secret 不传 = 不改
pub fn save(db: &Connection, b: &Value) -> Result<Value, String> {
    if !installed(db) {
        return Err("请先在「设置 → 采集」中开启邮箱".into());
    }
    let user = b["user"].as_str().unwrap_or("").trim().to_lowercase();
    if !(user.contains('@') && user.len() <= 254 && !user.contains(char::is_whitespace)) {
        return Err("邮箱地址格式无效".into());
    }
    let ps = providers(db);
    let provider = match b["provider"].as_str().filter(|p| !p.is_empty()) {
        Some(p) if p == CUSTOM || ps.iter().any(|x| x["id"] == p) => p.to_string(),
        Some(_) => return Err("没有该服务商".into()),
        None => detect(&ps, &user).ok_or("无法识别该邮箱的服务商，请选择服务商，或选「其他」填写服务器")?,
    };
    let host = b["host"].as_str().unwrap_or("").trim().to_lowercase();
    let port = b["port"].as_u64().unwrap_or(993);
    if provider == CUSTOM && (host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '/') || !(1..=65535).contains(&port)) {
        return Err("填写 IMAP 服务器地址和端口（一般是 993）".into());
    }
    let folders: Vec<String> = b["folders"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).filter(|f| !f.is_empty() && f.len() <= 256).map(String::from).collect();
    if let Some(s) = b["secret"].as_str() {
        set_secret(&user, s.trim())?;
    }
    let mut a = accounts(db);
    let new = !a.contains_key(&user);
    let acct = a.entry(user.clone()).or_insert_with(|| json!({ "enabled": true }));
    let server = |x: &Value| (x["provider"].clone(), x["host"].clone(), x["port"].clone());
    let before = server(acct);
    acct["provider"] = json!(provider);
    if provider == CUSTOM {
        acct["host"] = json!(host);
        acct["port"] = json!(port);
    } else if let Some(o) = acct.as_object_mut() {
        o.remove("host");
        o.remove("port");
    }
    // 换了服务器：之前的同步进度作废
    if server(acct) != before {
        acct["state"] = json!({});
    }
    // 改了服务器或授权码：上次「登录失败」作废，后台恢复自动同步
    if b["secret"].is_string() || server(acct) != before {
        acct["auth_failed"] = json!(false);
        acct["fail_since"] = Value::Null;
    }
    if let Some(on) = b["enabled"].as_bool() {
        acct["enabled"] = json!(on);
    }
    if !folders.is_empty() {
        acct["folders"] = json!(folders);
    }
    save_accounts(db, &a).map_err(|e| e.to_string())?;
    // 加了第一个账户就算要用：平台页的开关随之打开
    if new {
        set_enabled(db, true)?;
    }
    Ok(config(db))
}

/// 删掉一个账户和它的授权码；已同步的邮件与附件保留（与卸载平台同一口径）
pub fn remove(db: &Connection, user: &str) -> Result<Value, String> {
    let mut a = accounts(db);
    if a.remove(user).is_none() {
        return Err("没有该账户".into());
    }
    set_secret(user, "")?;
    save_accounts(db, &a).map_err(|e| e.to_string())?;
    Ok(config(db))
}

// ── IMAP ──

trait Stream: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send> Stream for T {}
type Session = async_imap::Session<Box<dyn Stream>>;

thread_local! {
    static TEST_PLAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

async fn connect(host: &str, port: u16) -> Result<Box<dyn Stream>, String> {
    let tcp = tokio::time::timeout(Duration::from_secs(20), tokio::net::TcpStream::connect((host, port)))
        .await
        .map_err(|_| format!("连接 {host}:{port} 超时"))?
        .map_err(|e| format!("无法连接 {host}:{port}：{e}"))?;
    if cfg!(test) && TEST_PLAIN.with(|p| p.get()) {
        return Ok(Box::new(tcp));
    }
    use tokio_rustls::rustls;
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| format!("服务器地址无效：{e}"))?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp).await.map_err(|e| format!("加密连接失败：{e}"))?;
    Ok(Box::new(tls))
}

async fn login(host: &str, port: u16, user: &str, pass: &str) -> Result<Session, String> {
    let mut c = async_imap::Client::new(connect(host, port).await?);
    c.read_response().await.map_err(|e| format!("服务器没有应答：{e}"))?.ok_or("服务器没有应答")?;
    let mut s = c.login(user, pass).await.map_err(|(e, _)| match e {
        // 只有服务器明确拒绝才是登录失败（后台不再自动试）；登录途中断线照常重试
        async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => format!("{LOGIN_FAILED}（检查邮箱地址与授权码，并确认已开启 IMAP）：{}", imap_err(&e)),
        e => {
            crate::elog!("[nuttle] 邮箱登录时断线：{e}");
            "登录时连接中断，稍后重试".to_string()
        }
    })?;
    // 报上客户端名字（RFC 2971）：网易系（Coremail）不认识的客户端会拦下（Unsafe Login）；不支持 ID 的服务器回 BAD，不影响
    s.id([("name", Some("Nuttle")), ("version", Some(env!("CARGO_PKG_VERSION")))]).await.ok();
    Ok(s)
}

/// 服务器拒绝时 async-imap 的错误是 `no response: code: None, info: Some("…")`，只留服务器那句话
fn imap_err(e: &async_imap::error::Error) -> String {
    let s = e.to_string();
    s.split_once("info: Some(\"").and_then(|(_, r)| r.rsplit_once("\")")).map(|(m, _)| m.to_string()).unwrap_or(s)
}

fn creds(db: &Connection, user: &str) -> Result<(String, u16, String, Vec<String>), String> {
    let a = account(db, user);
    if a.is_null() {
        return Err("没有该账户".into());
    }
    let c = if a["provider"] == CUSTOM { a.clone() } else { providers(db).into_iter().find(|p| p["id"] == a["provider"]).ok_or("该账户的服务商已不在邮箱平台包中，请重新选择")? };
    let pass = secret(user).ok_or("请先填写授权码")?;
    let folders = a["folders"].as_array().or(c["folders"].as_array()).into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect::<Vec<_>>();
    let folders = if folders.is_empty() { vec!["INBOX".to_string()] } else { folders };
    Ok((c["host"].as_str().unwrap_or("").to_string(), c["port"].as_u64().unwrap_or(993) as u16, pass, folders))
}

/// 邮箱里的文件夹（给界面勾选）：{name: 原名（SELECT 用）, label: 显示名}
pub async fn folders(app: &Shared, user: &str) -> Result<Vec<Value>, String> {
    let (host, port, pass, _) = tokio::task::block_in_place(|| creds(&app.db(), user))?;
    let mut s = login(&host, port, user, &pass).await?;
    let names: Vec<async_imap::types::Name> = s.list(Some(""), Some("*")).await.map_err(|e| e.to_string())?.try_collect().await.map_err(|e| e.to_string())?;
    let out = names
        .iter()
        .filter(|n| !n.attributes().iter().any(|a| matches!(a, async_imap::types::NameAttribute::NoSelect)))
        .map(|n| json!({ "name": n.name(), "label": folder_label(n.name()) }))
        .collect();
    s.logout().await.ok();
    Ok(out)
}

/// IMAP 文件夹名是「修改过的 UTF-7」（RFC 3501 5.1.3）：中文文件夹在线上是 &ZeVO9g- 这种
pub fn folder_label(name: &str) -> String {
    use base64::Engine;
    let mut out = String::new();
    let mut rest = name;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let Some(j) = rest.find('-') else {
            out.push('&');
            out.push_str(rest);
            return out;
        };
        let enc = &rest[..j];
        rest = &rest[j + 1..];
        if enc.is_empty() {
            out.push('&');
            continue;
        }
        let b = base64::engine::general_purpose::STANDARD_NO_PAD.decode(enc.replace(',', "/")).unwrap_or_default();
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        out.push_str(&String::from_utf16_lossy(&u));
    }
    out.push_str(rest);
    out
}

fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let n = n.trim().trim_start_matches('.').to_string();
    if n.is_empty() { "附件".into() } else { n.chars().take(120).collect() }
}

/// 一封信 → 交给映射卡的一条记录（附件存盘）
/// IMAP 标记里 mailbot 用得上的三个
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Flags {
    read: bool,
    answered: bool,
    flagged: bool,
}

impl Flags {
    fn of(f: &async_imap::types::Fetch) -> Self {
        use async_imap::types::Flag;
        f.flags().fold(Flags::default(), |mut x, fl| {
            match fl {
                Flag::Seen => x.read = true,
                Flag::Answered => x.answered = true,
                Flag::Flagged => x.flagged = true,
                _ => {}
            }
            x
        })
    }
    /// 存进同步进度的短写法："rAf" 这种，大写 = 有
    fn code(self) -> String {
        [(self.read, 'R'), (self.answered, 'A'), (self.flagged, 'F')].iter().map(|(on, c)| if *on { *c } else { c.to_ascii_lowercase() }).collect()
    }
}

/// 信头里的一串 Message-ID（References 可能有多个）
fn id_list(h: &mail_parser::HeaderValue) -> Vec<String> {
    match h.as_text_list() {
        Some(l) => l.iter().map(|x| x.to_string()).collect(),
        None => h.as_text().map(|x| vec![x.to_string()]).unwrap_or_default(),
    }
}

/// 有些发信方的纯文本里漏着整张样式表（1633 封真实邮件里 105 封，Ozon、Udacity、微软等）：成串的样式块（≥3 段）连同前面的选择器去掉，
/// 正文里零星的花括号（代码、模板）不动；预览文字后面垫的看不见的占位符（U+034F、零宽、软连字符、盲文空格）一串收成一个空格
pub fn clean_text(s: &str) -> String {
    // 花括号配对一次扫完；嵌套只看三层：成千上万层的花括号（恶意邮件）不会递归到栈溢出
    let (mut pair, mut open) = (HashMap::new(), vec![]);
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'{' => open.push(i),
            b'}' => { open.pop().map(|a| pair.insert(a, i)); }
            _ => {}
        }
    }
    // s[from..to] 里全是「属性: 值」，或（@media）全是这样的规则
    fn css(s: &str, pair: &HashMap<usize, usize>, mut from: usize, to: usize, depth: u8) -> bool {
        if !s[from..to].contains('{') {
            return bare(&s[from..to]).split(';').map(str::trim).filter(|p| !p.is_empty())
                .all(|p| p.split_once(':').is_some_and(|(k, _)| { let k = k.trim_end(); !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') }));
        }
        while let Some(a) = s[from..to].find('{').map(|k| from + k) {
            match pair.get(&a) {
                Some(&b) if depth < 3 && css(s, pair, a + 1, b, depth + 1) => from = b + 1,
                _ => return false,
            }
        }
        s[from..to].trim().is_empty()
    }
    // 选择器从哪开始：有 @media 这类就从它起；否则从 { 往前，一个词一个词地认（. # @ * : 开头，或 HTML 标签名），碰到别的字就停——前面紧贴着的英文正文不带走
    const AT: &[&str] = &["media", "font-face", "viewport", "-ms-viewport", "import", "supports", "keyframes", "-webkit-keyframes", "page", "charset"];
    const TAG: &[&str] = &["html", "body", "a", "p", "td", "th", "tr", "table", "tbody", "div", "span", "img", "h1", "h2", "h3", "h4", "h5", "h6", "u", "ul", "ol", "li", "strong", "b", "i", "em", "center", "blockquote", "font", "button", "input", "sup", "sub"];
    fn selector(s: &str, lo: usize, a: usize) -> usize {
        let seg = &s[lo..a];
        let at = seg.rmatch_indices('@').find(|(k, _)| (*k == 0 || seg.as_bytes()[k - 1].is_ascii_whitespace()) && AT.iter().any(|x| seg[k + 1..].starts_with(x)));
        if let Some((k, _)) = at {
            return lo + k;
        }
        let mut i = a;
        loop {
            let t = s[lo..i].trim_end();
            if let Some(k) = t.ends_with("*/").then(|| t.rfind("/*")).flatten() {
                i = lo + k;
                continue;
            }
            let from = t.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(k, c)| k + c.len_utf8());
            let word = &t[from..];
            let base = word.split(['.', '#', ':', '[', ',', '>', '+', '~']).next().unwrap_or("").to_ascii_lowercase();
            if word.is_empty() || !(TAG.contains(&base.as_str()) || (word != "..." && word.starts_with(['.', '#', '*', ':', '>', '+', '~', '[', ',']))) {
                return i;
            }
            i = lo + from;
        }
    }
    // 声明之间的注释不算数
    fn bare(s: &str) -> String {
        let (mut out, mut rest) = (String::new(), s);
        while let Some((a, b)) = rest.split_once("/*") {
            out.push_str(a);
            rest = b.split_once("*/").map_or("", |x| x.1);
        }
        out + rest
    }
    let (mut cuts, mut i, mut lo) = (vec![], 0, 0);
    while let Some(a) = s[i..].find('{').map(|k| i + k) {
        i = match pair.get(&a) {
            Some(&b) if css(s, &pair, a + 1, b, 0) => {
                cuts.push((selector(s, lo, a), b + 1));
                lo = b + 1;
                lo
            }
            _ => a + 1,
        };
    }
    let mut out = String::with_capacity(s.len());
    let mut p = 0;
    // 至少三段写着样式属性才算样式表：信里连着几个 JS 对象 / 空函数不动
    let styled = |c: &&(usize, usize)| ["color", "font", "margin", "padding", "width", "height", "display", "text-", "background", "border", "content:"].iter().any(|k| s[c.0..c.1].contains(k));
    if cuts.iter().filter(styled).count() >= 3 {
        for (a, b) in cuts {
            if p == 0 || !s[p..a].trim().is_empty() {
                out.push_str(&s[p..a]);
            }
            p = b;
        }
    }
    out.push_str(&s[p..]);
    let hid = |c: char| matches!(c, '\u{34f}' | '\u{200b}'..='\u{200d}' | '\u{ad}' | '\u{2007}' | '\u{feff}' | '\u{2800}');
    let (mut done, mut run) = (String::with_capacity(out.len()), String::new());
    for c in out.chars().chain(['\0']) {
        if hid(c) || c == ' ' || c == '\u{a0}' {
            run.push(c);
            continue;
        }
        if run.chars().count() >= 4 && run.chars().filter(|c| hid(*c)).count() >= 2 { done.push(' ') } else { done.push_str(&run) }
        run.clear();
        if c != '\0' {
            done.push(c);
        }
    }
    done.trim().to_string()
}

/// 以前收下的信补清一遍（一次就够）：只读连接上算，改的那几封一个事务写完
fn clean_old(app: &Shared) {
    if app.read(|db| store::setting(db, "mail_clean", "")) == "1" {
        return;
    }
    let list: Vec<(String, String)> = app.read(|db| {
        db.prepare("SELECT id, json_extract(data, '$.content') FROM entities WHERE platform = 'mail' AND kind = 'mail'")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())))?.collect::<rusqlite::Result<Vec<(String, String)>>>())
            .unwrap_or_default()
    }).into_iter().filter_map(|(id, t)| { let c = clean_text(&t); (c != t.trim()).then_some((id, c)) }).collect();
    let db = app.db();
    let Ok(tx) = db.unchecked_transaction() else { return };
    for (id, t) in &list {
        let _ = tx.execute("UPDATE entities SET data = json_set(data, '$.content', ?1) WHERE platform = 'mail' AND kind = 'mail' AND id = ?2", rusqlite::params![t, id]);
    }
    if store::set_setting(&tx, "mail_clean", "1").is_ok() && tx.commit().is_ok() && !list.is_empty() {
        crate::elog!("[nuttle] 邮件正文补清：{} 封", list.len());
    }
}

/// existing：按 id 查库里那封的内容指纹（没有这封 / 老记录没存指纹 = None）
#[allow(clippy::too_many_arguments)]
fn record(raw: &[u8], user: &str, folder: &str, key: &str, flags: Flags, data: &Path, rules: &[Value], known: &Known, existing: &dyn Fn(&str) -> Option<String>) -> Option<Value> {
    let m = MessageParser::default().parse(raw)?;
    let addr = |a: Option<&mail_parser::Address>| -> Vec<Value> {
        a.map(|a| a.iter().map(|x| json!({ "name": x.name().unwrap_or(""), "address": x.address().unwrap_or("") })).collect()).unwrap_or_default()
    };
    let from = addr(m.from());
    let mid = m.message_id().map(|s| s.to_string()).unwrap_or_else(|| key.to_string());
    // 同一封信可能在两个账户里（自己发给自己），id 带上账户
    let mut id = format!("{:x}", Sha256::digest(format!("{user}\n{mid}").as_bytes()))[..24].to_string();
    // Message-ID 是发信方随便写的：别人照抄一封已有信的 Message-ID 发来，原来会盖掉那封信和它的附件。
    // 内容指纹（主题、发件人、正文、附件内容）不同就当另一封、换 id；同一封信在不同文件夹（收件箱 / 已发送 / 移动过）内容相同，照旧合成一条
    let mut fp = Sha256::new();
    let body0 = m.body_text(0).unwrap_or_default();
    for part in [m.subject().unwrap_or(""), m.from().and_then(|a| a.first()).and_then(|a| a.address()).unwrap_or(""), &body0] {
        fp.update(part.as_bytes());
        fp.update([0]);
    }
    for a in m.attachments() {
        fp.update(a.contents());
        fp.update([0]);
    }
    let fp = format!("{:x}", fp.finalize())[..24].to_string();
    if existing(&id).is_some_and(|old| old != fp) {
        id = format!("{:x}", Sha256::digest(format!("{user}\n{mid}\n{fp}").as_bytes()))[..24].to_string();
    }
    let mut text = m.body_text(0).map(|t| clean_text(&t)).unwrap_or_default();
    if text.chars().count() > CONTENT_MAX {
        text = text.chars().take(CONTENT_MAX).collect::<String>() + "…";
    }
    let mut atts: Vec<Value> = vec![];
    for a in m.attachments() {
        let mut name = safe_name(a.attachment_name().unwrap_or("附件"));
        // 同一封信里同名附件：后面的加 (2)、(3)，不互相覆盖
        let base = name.clone();
        let mut k = 1;
        while atts.iter().any(|x| x["name"] == name) {
            k += 1;
            name = match base.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({k}).{ext}"),
                _ => format!("{base} ({k})"),
            };
        }
        let body = a.contents();
        let ctype = a.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or(""))).unwrap_or_default();
        let mut file = Value::Null;
        let (mut atext, mut astate) = (String::new(), "too_large");
        if body.len() <= ATTACH_MAX {
            let rel = format!("mail/{}/{id}/{name}", safe_name(user));
            let p = data.join(&rel);
            if p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&p, body).is_ok() {
                file = json!(rel);
                (atext, astate) = att_text(&p);
            } else {
                crate::elog!("[nuttle] 邮件附件没存下：{name}");
                astate = "failed";
            }
        }
        atts.push(json!({ "name": name, "size": body.len(), "type": ctype, "file": file, "text": atext, "text_state": astate }));
    }
    let list = |a: Option<&mail_parser::Address>| addr(a).iter().filter_map(|x| x["address"].as_str().filter(|s| !s.is_empty()).map(String::from)).collect::<Vec<_>>().join(", ");
    let to = list(m.to());
    let (in_reply_to, references) = (id_list(m.in_reply_to()), id_list(m.references()));
    // 会话：References 的第一封是开头那封；没有就看回复的是哪封；都没有就是自己开的头
    let root = references.first().or(in_reply_to.first()).cloned().unwrap_or_else(|| mid.clone());
    let thread = format!("{:x}", Sha256::digest(format!("{user}\n{root}").as_bytes()))[..24].to_string();
    let head = |n: &str| m.header_raw(n).map(|v| v.trim().to_string()).unwrap_or_default();
    let mut r = json!({
        "id": id, "message_id": mid, "account": user, "fp": fp,
        "subject": m.subject().unwrap_or(""),
        "from_name": from.first().map(|f| f["name"].clone()).unwrap_or(json!("")),
        "from": from.first().map(|f| f["address"].clone()).unwrap_or(json!("")),
        "to": to,
        "cc": list(m.cc()),
        "in_reply_to": in_reply_to.first().cloned().unwrap_or_default(),
        "references": references,
        "thread": thread,
        "list_id": head("List-Id"),
        "unsubscribe": m.header_raw("List-Unsubscribe").is_some(),
        "precedence": head("Precedence").to_lowercase(),
        "auto_submitted": head("Auto-Submitted").to_lowercase(),
        "read": flags.read, "answered": flags.answered, "flagged": flags.flagged,
        "date": m.date().map(|d| d.to_timestamp()).unwrap_or_else(now),
        "folder": folder_label(folder),
        "text": text,
        "attachments": atts,
    });
    r["category"] = json!(category(&r, rules, known));
    Some(r)
}

/// 附件转文字（20c 后半）：同文件夹连接器那套（txt / md / csv / html / docx / pptx / xlsx / pdf）；状态 ok / unsupported / too_large / failed
fn att_text(p: &Path) -> (String, &'static str) {
    let (t, st) = crate::files::extract(p);
    (crate::insights::cut(&t, ATT_TEXT_MAX), st)
}

/// 补扫：这个账户里附件还没读过文字（没有 text_state）的信，读一遍写回。先在锁外读文件，再一次写回
pub fn fill_attachment_text(db: &std::sync::Mutex<Connection>, data: &Path, user: &str) -> usize {
    let rows: Vec<(String, String)> = {
        let db = db.lock().unwrap_or_else(|e| e.into_inner());
        db.prepare("SELECT id, data FROM entities WHERE platform = 'mail' AND kind = 'mail' AND lower(json_extract(data, '$.account')) = ?1                     AND EXISTS (SELECT 1 FROM json_each(data, '$.attachments') WHERE json_extract(value, '$.text_state') IS NULL)")
            .and_then(|mut st| st.query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .unwrap_or_default()
    };
    let mut done = vec![];
    for (id, d) in rows {
        let Ok(v) = serde_json::from_str::<Value>(&d) else { continue };
        let atts: Vec<Value> = v["attachments"].as_array().into_iter().flatten().map(|a| {
            let mut a = a.clone();
            if a["text_state"].is_null() {
                let (t, st) = match a["file"].as_str() {
                    Some(f) => att_text(&data.join(f)),
                    None => (String::new(), "too_large"),
                };
                a["text"] = json!(t);
                a["text_state"] = json!(st);
            }
            a
        }).collect();
        done.push((id, Value::Array(atts).to_string()));
    }
    let db = db.lock().unwrap_or_else(|e| e.into_inner());
    done.iter().filter(|(id, a)| {
        db.execute("UPDATE entities SET data = json_set(data, '$.attachments', json(?1)) WHERE platform = 'mail' AND kind = 'mail' AND id = ?2", rusqlite::params![a, id]).is_ok()
    }).count()
}

fn imap_date(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%d-%b-%Y").to_string()).unwrap_or_default()
}

/// 按 UID 取整封信（带标记）交给映射卡，记下每封的标记；返回（入库封数，解析不了的封数）
async fn fetch_into(app: &Shared, s: &mut Session, user: &str, folder: &str, validity: u32, uids: &[u32], marks: &mut Map<String, Value>) -> Result<(usize, usize), String> {
    let (mut n, mut bad) = (0, 0);
    let (rules, known) = tokio::task::block_in_place(|| app.read(|db| (rules(db), known(db, user))));
    for chunk in uids.chunks(20) {
        let set = chunk.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let fetched: Vec<async_imap::types::Fetch> = s.uid_fetch(&set, "(UID FLAGS BODY.PEEK[])").await.map_err(|e| format!("取邮件失败：{e}"))?.try_collect().await.map_err(|e| format!("取邮件失败：{e}"))?;
        // 解析整封信、抽附件文字、按编号查库都是阻塞活
        let recs: Vec<Value> = tokio::task::block_in_place(|| fetched
            .iter()
            .filter_map(|f| {
                let uid = f.uid?;
                let flags = Flags::of(f);
                marks.insert(uid.to_string(), json!(flags.code()));
                let r = f.body().and_then(|b| record(b, user, folder, &format!("{folder}:{validity}:{uid}"), flags, &app.data, &rules, &known, &|id| fp_of(app, id)));
                // 解析不了的信：进度照样越过它（重取也一样解析不了），但要留痕、记进这次结果
                if r.is_none() {
                    bad += 1;
                    crate::elog!("[nuttle] 邮箱 {user} 文件夹 {} 第 {uid} 封解析不了，已跳过", folder_label(folder));
                }
                r
            })
            .collect());
        if !recs.is_empty() {
            n += recs.len();
            let body = json!({ "messages": recs }).to_string();
            let url = "https://mail.local/nuttle/mail/messages";
            tokio::task::block_in_place(|| store::ingest_batch(&app.db(), &[json!({ "url": url, "source": "mail", "ts": now(), "body": body })])).map_err(|e| e.to_string())?;
        }
    }
    Ok((n, bad))
}

fn fp_of(app: &Shared, id: &str) -> Option<String> {
    app.db().query_row("SELECT json_extract(data, '$.fp') FROM entities WHERE platform = 'mail' AND kind = 'mail' AND id = ?1", [id], |r| r.get::<_, Option<String>>(0)).ok().flatten()
}

/// 一个文件夹的进度写回（每个文件夹做完就写：后面的文件夹出错或超时，前面的不白做）。同步途中账户被删了就不写
fn save_state(app: &Shared, user: &str, folder: &str, st: Value) -> Result<(), String> {
    let db = app.db();
    let mut a = accounts(&db);
    if let Some(acct) = a.get_mut(user) {
        if !acct["state"].is_object() {
            acct["state"] = json!({});
        }
        acct["state"][folder] = st;
        save_accounts(&db, &a).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 同步结果：新进来几封、解析不了几封、哪些文件夹出错
#[derive(Default)]
struct Synced {
    new: usize,
    bad: usize,
    errors: Vec<String>,
}

/// 这一轮取哪些 UID（升序）
fn pick(found: HashSet<u32>, last: Option<u64>) -> Vec<u32> {
    let mut uids: Vec<u32> = found.into_iter().filter(|u| last.is_none_or(|l| *u as u64 > l)).collect();
    uids.sort_unstable();
    if uids.len() > MAX_PER_SYNC {
        if last.is_none() {
            // 第一次：取最新的，更早的不补（免得第一次同步拉很久）
            uids.drain(..uids.len() - MAX_PER_SYNC);
        } else {
            // 之后：从旧到新取一批，进度只到这批的最大编号，剩下的下一轮接着（原来出差几天来 300 封会漏掉较早的 100 封）
            uids.truncate(MAX_PER_SYNC);
        }
    }
    uids
}

/// 同步一个文件夹：出错只影响这个文件夹，由调用方记下后接着下一个
async fn sync_folder(app: &Shared, s: &mut Session, user: &str, folder: &str, out: &mut Synced) -> Result<(), String> {
    let mb = s.select(folder).await.map_err(|e| format!("无法打开：{e}"))?;
    let validity = mb.uid_validity.unwrap_or(0);
    let st = tokio::task::block_in_place(|| account(&app.db(), user)["state"][folder].clone());
    // 文件夹被重建过（UIDVALIDITY 变了）：编号全换了，从头按日期取
    let last = st["v"].as_u64().filter(|v| *v == validity as u64).and(st["last"].as_u64());
    let query = match last {
        Some(l) => format!("UID {}:*", l + 1),
        None => format!("SINCE {}", imap_date(now() - FIRST_BACK_DAYS * 86400)),
    };
    let found: HashSet<u32> = s.uid_search(&query).await.map_err(|e| format!("搜索邮件失败：{e}"))?;
    let uids = pick(found, last);
    let mut marks: Map<String, Value> = if last.is_some() { st["flags"].as_object().cloned().unwrap_or_default() } else { Map::new() };
    let (n, bad) = fetch_into(app, s, user, folder, validity, &uids, &mut marks).await?;
    out.new += n;
    out.bad += bad;
    let max_uid = uids.iter().fold(last.unwrap_or(0), |m, u| m.max(*u as u64));
    // 旧信的标记刷新：最近 FLAG_DAYS 天里已收下的，标记和上次记的不一样就整封重取（重入库是整条覆盖）
    if let Some(l) = last {
        let recent: HashSet<u32> = s.uid_search(format!("SINCE {}", imap_date(now() - FLAG_DAYS * 86400))).await.map_err(|e| format!("搜索邮件失败：{e}"))?;
        let old: Vec<u32> = recent.iter().copied().filter(|u| *u as u64 <= l).collect();
        let mut changed = vec![];
        for chunk in old.chunks(200) {
            let set = chunk.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            let fl: Vec<async_imap::types::Fetch> = s.uid_fetch(&set, "(UID FLAGS)").await.map_err(|e| format!("取标记失败：{e}"))?.try_collect().await.map_err(|e| format!("取标记失败：{e}"))?;
            for f in &fl {
                let Some(uid) = f.uid else { continue };
                let code = Flags::of(f).code();
                // 没记过的（升级前收的）只记下，不重取
                match marks.get(&uid.to_string()).and_then(Value::as_str) {
                    Some(c) if c != code => changed.push(uid),
                    None => {
                        marks.insert(uid.to_string(), json!(code));
                    }
                    _ => {}
                }
            }
        }
        changed.sort_unstable();
        out.bad += fetch_into(app, s, user, folder, validity, &changed, &mut marks).await?.1;
        marks.retain(|u, _| u.parse::<u32>().is_ok_and(|u| recent.contains(&u) || uids.contains(&u)));
    }
    tokio::task::block_in_place(|| save_state(app, user, folder, json!({ "v": validity, "last": max_uid, "flags": marks })))
}

/// 往前补拉一个文件夹（第一次只取 7 天，用来补更早的）：取 back 天内、早于已收下最早那封（含当天，重取是整条覆盖）的信，
/// 从近往远最多 BACK_MAX 封；不动增量进度。再点一次，「已收下最早那封」已经往前挪了，就接着往更早补
async fn backfill_folder(app: &Shared, s: &mut Session, user: &str, folder: &str, back: i64, out: &mut Synced) -> Result<(), String> {
    let mb = s.select(folder).await.map_err(|e| format!("无法打开：{e}"))?;
    let validity = mb.uid_validity.unwrap_or(0);
    let earliest: Option<i64> = tokio::task::block_in_place(|| {
        app.db()
            .query_row("SELECT MIN(json_extract(data, '$.create_time')) FROM entities WHERE platform = 'mail' AND kind = 'mail' AND json_extract(data, '$.account') = ?1 AND json_extract(data, '$.folder') = ?2", [user, folder], |r| r.get(0))
            .ok()
            .flatten()
    });
    let mut q = format!("SINCE {}", imap_date(now() - back * 86400));
    if let Some(e) = earliest {
        q += &format!(" BEFORE {}", imap_date(e + 86400));
    }
    let mut uids: Vec<u32> = s.uid_search(&q).await.map_err(|e| format!("搜索邮件失败：{e}"))?.into_iter().collect();
    uids.sort_unstable();
    if uids.len() > BACK_MAX {
        uids.drain(..uids.len() - BACK_MAX);
    }
    let (n, bad) = fetch_into(app, s, user, folder, validity, &uids, &mut Map::new()).await?;
    out.new += n;
    out.bad += bad;
    Ok(())
}

/// 同步一个账户的全部所选文件夹。登录失败整个算失败；单个文件夹出错记下、接着下一个。back = 往前补拉几天（不走增量）
async fn sync_one(app: &Shared, user: &str, out: &mut Synced, back: Option<i64>) -> Result<(), String> {
    let (host, port, pass, folders) = tokio::task::block_in_place(|| creds(&app.db(), user))?;
    let mut s = login(&host, port, user, &pass).await?;
    for folder in &folders {
        let r = match back {
            Some(d) => backfill_folder(app, &mut s, user, folder, d, out).await,
            None => sync_folder(app, &mut s, user, folder, out).await,
        };
        if let Err(e) = r {
            crate::elog!("[nuttle] 邮箱 {user} 文件夹 {} 没同步完：{e}", folder_label(folder));
            out.errors.push(format!("{}：{e}", folder_label(folder)));
        }
    }
    s.logout().await.ok();
    Ok(())
}

/// 库里这个账户的信按当前规则重新定类：规则随平台包更新、写过信的人会变多，原来定下就不再改（老信一直挂着旧类型）。
/// 实体里主题字段叫 title。返回改了几封
/// ponytail: 每轮全量过一遍这个账户的信（几千封是毫秒级）；多到慢了改成只在规则或 known 变了时过
fn reclassify(db: &Connection, user: &str) -> usize {
    reclass_apply(db, &reclass_plan(db, user))
}

/// 要改类的信（id, 新类别）：只读，后台同步时用只读连接算，不占全局库锁（几千封逐封解析曾在锁里跑 3.7 秒）
fn reclass_plan(db: &Connection, user: &str) -> Vec<(String, String)> {
    let rules = rules(db);
    if rules.is_empty() {
        return vec![];
    }
    let k = known(db, user);
    let rows: Vec<(String, String)> = db
        .prepare("SELECT id, data FROM entities WHERE platform = 'mail' AND kind = 'mail' AND lower(json_extract(data, '$.account')) = ?1")
        .and_then(|mut st| st.query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(id, d)| {
            let mut v = serde_json::from_str::<Value>(&d).ok()?;
            v["subject"] = v["title"].clone();
            let c = category(&v, &rules, &k);
            (v["category"].as_str() != Some(&c)).then_some((id, c))
        })
        .collect()
}

/// 一个事务写完（原来逐封自动提交，每封落一次盘）
fn reclass_apply(db: &Connection, list: &[(String, String)]) -> usize {
    if list.is_empty() {
        return 0;
    }
    let Ok(tx) = db.unchecked_transaction() else { return 0 };
    let n = list
        .iter()
        .filter(|(id, c)| tx.execute("UPDATE entities SET data = json_set(data, '$.category', ?1) WHERE platform = 'mail' AND kind = 'mail' AND id = ?2", rusqlite::params![c, id]).is_ok())
        .count();
    if tx.commit().is_ok() { n } else { 0 }
}

/// 正在同步的账户：后台与手动「立即同步」不同时登同一个账户（两次登录易被限频，进度后写覆盖先写）
static SYNCING: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);

/// 同步完从 SYNCING 里拿掉（Drop：请求断开、超时、出错都会走到）
struct Syncing(String);
impl Drop for Syncing {
    fn drop(&mut self) {
        if let Some(s) = SYNCING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            s.remove(&self.0);
        }
    }
}

/// 同步账户（only 给了就只同步那一个），每个账户记下这次结果。
/// auto（后台定时）时只同步总开关和账户开关都开着的，并跳过上次登录失败的：授权码错了还每 10 分钟去登，
/// 邮箱会限频甚至判账号异常（QQ 的报错原话就有 login frequency limited）；用户重新保存服务器 / 授权码，或手动点「立即同步」才再试
pub async fn sync(app: &Shared, auto: bool, only: Option<&str>) -> Value {
    sync_with(app, auto, only, None).await
}

/// back = Some(天数)：不走增量，往前补拉这么多天内还没收下的信
pub async fn sync_with(app: &Shared, auto: bool, only: Option<&str>, back: Option<i64>) -> Value {
    let list: Vec<String> = tokio::task::block_in_place(|| {
        clean_old(app);
        let db = app.db();
        let on = !auto || store::setting(&db, "mail_on", "1") == "1";
        accounts(&db)
            .into_iter()
            .filter(|(u, a)| on && only.is_none_or(|o| o == u) && (only.is_some() || a["enabled"] != false) && !(auto && refused(a)))
            .map(|(u, _)| u)
            .collect()
    });
    let mut out = Map::new();
    for p in list {
        if !SYNCING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(p.clone()) {
            out.insert(p, json!({ "busy": true }));
            continue;
        }
        let mut got = Synced::default();
        let r = {
            // 用 Drop 拿掉：手动同步的请求中途断开时 future 被丢弃，后面的 remove 不会执行，这个账户就一直 busy 到重启（同 group_today::Running）
            let _syncing = Syncing(p.clone());
            let limit = if back.is_some() { BACK_TIMEOUT } else { SYNC_TIMEOUT };
            match tokio::time::timeout(limit, sync_one(app, &p, &mut got, back)).await {
                Ok(r) => r,
                Err(_) => Err(format!("同步超过 {} 分钟未完成（网络可能中断过），已停止，下一轮重试", limit.as_secs() / 60)),
            }
        };
        let mut last = match &r {
            Ok(()) => json!({ "at": now(), "messages": got.new }),
            Err(e) => {
                crate::elog!("[nuttle] 邮箱 {p} 同步失败：{e}");
                json!({ "at": now(), "messages": got.new, "error": e })
            }
        };
        // 部分没成：哪些文件夹出错、几封解析不了，界面上照样说出来
        let mut warn = got.errors.clone();
        if got.bad > 0 {
            warn.push(format!("{} 封无法解析，已跳过", got.bad));
        }
        if !warn.is_empty() {
            last["warn"] = json!(warn.join("；"));
        }
        // 抽附件文字（解 PDF / Office）和等库锁都是阻塞活：原来直接在 tokio 工作线程上做（规范 R1）
        tokio::task::block_in_place(|| {
            let filled = fill_attachment_text(&app.db, &app.data, &p);
            if filled > 0 {
                crate::slog!("[nuttle] 邮箱 {p}：补读 {filled} 封信的附件文字");
            }
            let plan = app.reader().ok().map(|r| reclass_plan(&r, &p));
            let db = app.db();
            let moved = match plan {
                Some(l) => reclass_apply(&db, &l),
                None => reclassify(&db, &p),
            };
            if moved > 0 {
                crate::slog!("[nuttle] 邮箱 {p}：按当前规则重新定类 {moved} 封");
            }
            let mut a = accounts(&db);
            if let Some(acct) = a.get_mut(&p) {
                acct["last_sync"] = last.clone();
                acct["auth_failed"] = json!(r.as_ref().err().is_some_and(|e| e.starts_with(LOGIN_FAILED)));
                acct["fail_since"] = if r.is_ok() { Value::Null } else { json!(acct["fail_since"].as_i64().unwrap_or_else(now)) };
                save_accounts(&db, &a).ok();
            }
        });
        out.insert(p, last);
    }
    Value::Object(out)
}

/// 后台：启动 2 分钟后同步一次，之后每 10 分钟；没有开着的账户只做一次轻查询
pub async fn run(app: Shared) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        sync(&app, true, None).await;
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    const EML: &str = "Message-ID: <a1@example.com>\r\nFrom: =?UTF-8?B?5byg5LiJ?= <zhang@example.com>\r\nTo: me@example.com\r\nSubject: =?GBK?B?suLK1A==?=\r\nDate: Thu, 29 Oct 2026 10:00:00 +0800\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n报价单见附件\r\n--b\r\nContent-Type: text/csv; name=\"quote.csv\"\r\nContent-Disposition: attachment; filename=\"quote.csv\"\r\n\r\na,b\r\n1,2\r\n--b--\r\n";

    #[test]
    fn cleans_leaked_css() {
        let css = "@viewport {width: device-width; zoom: auto;} :root { color-scheme: light dark; } @media (max-width: 480px) { .a, td > b { color: #fff !important; } .c{margin:0} } body { background-color: #ffffff; }";
        assert_eq!(clean_text(&format!("{css} 你好，订单已发货")), "你好，订单已发货");
        assert_eq!(clean_text(&format!("Save $125/month today. {css}")), "Save $125/month today.");
        let css = "img { border: 0; /*display: block;*/ margin: 0; } a:hover, .x { color: red; } /* note */ .y > td{padding:0} sup, sub { font-size: 75%; }";
        assert_eq!(clean_text(&format!("Hello John... {css} See you.")), "Hello John...  See you.");
        let code = "示例：fn main() { println!(\"a: b\"); } 和 {name: 小明}";
        assert_eq!(clean_text(code), code, "零星的花括号不动");
        let js = "const a = {x: 1}; const b = {y: 2}; const c = {z: 3}; function f() {}";
        assert_eq!(clean_text(js), js, "代码不动");
        let deep = "{".repeat(200_000) + &"}".repeat(200_000);
        assert_eq!(clean_text(&deep), deep);
        assert_eq!(clean_text("预览\u{34f} \u{200c}\u{a0}\u{2007}\u{ad} \u{34f} \u{200c}正文  两个空格"), "预览 正文  两个空格");
    }

    #[test]
    fn decodes_folder_names() {
        assert_eq!(folder_label("INBOX"), "INBOX");
        assert_eq!(folder_label("&UXZO1mWHTvZZOQ-"), "其他文件夹");
        assert_eq!(folder_label("[Gmail]/All Mail"), "[Gmail]/All Mail");
        assert_eq!(folder_label("A&-B"), "A&B");
    }

    #[test]
    fn parses_mail_with_gbk_subject_and_attachment() {
        let dir = std::env::temp_dir().join(format!("nuttle-mail-rec-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let r = record(EML.as_bytes(), "me@example.com", "INBOX", "INBOX:1:1", Flags::default(), &dir, &[], &Known::default(), &|_| None).unwrap();
        assert_eq!(r["account"], "me@example.com");
        assert_eq!((r["cc"].as_str(), r["list_id"].as_str(), r["unsubscribe"].as_bool()), (Some(""), Some(""), Some(false)));
        // 照抄 Message-ID、内容不同：换 id，不盖掉已有那封和它的附件；内容相同（同一封在另一个文件夹）：同一个 id
        let fp = r["fp"].as_str().unwrap().to_string();
        let same = record(EML.as_bytes(), "me@example.com", "Sent", "Sent:1:1", Flags::default(), &dir, &[], &Known::default(), &|_| Some(fp.clone())).unwrap();
        assert_eq!(same["id"], r["id"]);
        let fake = EML.replace("报价单见附件", "请按新账户付款");
        let f = record(fake.as_bytes(), "me@example.com", "INBOX", "INBOX:1:5", Flags::default(), &dir, &[], &Known::default(), &|_| Some(fp.clone())).unwrap();
        assert_ne!(f["id"], r["id"], "Message-ID 撞了、内容不同就是另一封");
        // 回信：会话跟着 References 的第一封走，和原信同一个 thread
        let reply = EML.replace("Message-ID: <a1@example.com>\r\n", "Message-ID: <a2@example.com>\r\nIn-Reply-To: <a1@example.com>\r\nReferences: <a1@example.com>\r\nCc: Li <li@example.com>, x@example.com\r\nList-Id: <news.example.com>\r\nList-Unsubscribe: <mailto:u@example.com>\r\nAuto-Submitted: auto-generated\r\n");
        let r2 = record(reply.as_bytes(), "me@example.com", "INBOX", "INBOX:1:2", Flags { answered: true, ..Default::default() }, &dir, &[], &Known::default(), &|_| None).unwrap();
        assert_eq!(r2["thread"], r["thread"]);
        assert_eq!(r2["in_reply_to"], "a1@example.com");
        assert_eq!((r2["cc"].as_str(), r2["list_id"].as_str(), r2["unsubscribe"].as_bool(), r2["auto_submitted"].as_str()), (Some("li@example.com, x@example.com"), Some("<news.example.com>"), Some(true), Some("auto-generated")));
        assert_eq!((r2["read"].as_bool(), r2["answered"].as_bool()), (Some(false), Some(true)));
        assert_eq!(r["subject"], "测试");
        assert_eq!((r["from_name"].as_str(), r["from"].as_str()), (Some("张三"), Some("zhang@example.com")));
        assert_eq!(r["text"].as_str().map(str::trim), Some("报价单见附件"));
        assert_eq!(r["date"], 1_793_239_200);
        let a = &r["attachments"][0];
        assert_eq!((a["name"].as_str(), a["type"].as_str()), (Some("quote.csv"), Some("text/csv")));
        assert_eq!(std::fs::read_to_string(dir.join(a["file"].as_str().unwrap())).unwrap().trim(), "a,b\r\n1,2");
        assert_eq!((a["text_state"].as_str(), a["text"].as_str().map(|t| t.contains("1,2"))), (Some("ok"), Some(true)), "同步时就读出附件文字");
        // 补扫：以前同步的信附件没有 text_state，补读一遍；再跑不重复；没存下文件的记 too_large
        let db = Connection::open_in_memory().unwrap();
        crate::store::init_schema(&db).unwrap();
        let mut old = r.clone();
        for k in ["text", "text_state"] {
            old["attachments"][0].as_object_mut().unwrap().remove(k);
        }
        old["attachments"].as_array_mut().unwrap().push(json!({ "name": "big.bin", "size": 1, "file": null }));
        db.execute("INSERT INTO entities (platform, kind, id, source, data) VALUES ('mail','mail','m1','t',?1)", [old.to_string()]).unwrap();
        let db = std::sync::Mutex::new(db);
        assert_eq!(fill_attachment_text(&db, &dir, "me@example.com"), 1);
        assert_eq!(fill_attachment_text(&db, &dir, "me@example.com"), 0, "读过的不再读");
        let d: Value = serde_json::from_str(&db.lock().unwrap().query_row("SELECT data FROM entities WHERE id='m1'", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((d["attachments"][0]["text_state"].as_str(), d["attachments"][1]["text_state"].as_str()), (Some("ok"), Some("too_large")));
    }

    #[test]
    fn picks_newest_first_time_then_catches_up_in_order() {
        let all: HashSet<u32> = (1..=300).collect();
        let first = pick(all.clone(), None);
        assert_eq!((first.len(), first[0], *first.last().unwrap()), (MAX_PER_SYNC, 101, 300), "第一次取最新的 200 封");
        let inc = pick(all.clone(), Some(0));
        assert_eq!((inc.len(), inc[0], *inc.last().unwrap()), (MAX_PER_SYNC, 1, 200), "之后从旧到新，一封不漏");
        let rest = pick(all, Some(200));
        assert_eq!((rest.len(), rest[0]), (100, 201), "下一轮接着取剩下的");
    }

    #[test]
    fn same_name_attachments_do_not_overwrite() {
        let two = EML.replace("--b--", "--b\r\nContent-Type: text/csv; name=\"quote.csv\"\r\nContent-Disposition: attachment; filename=\"quote.csv\"\r\n\r\nc,d\r\n--b--");
        let dir = std::env::temp_dir().join(format!("nuttle-mail-att-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let r = record(two.as_bytes(), "me@example.com", "INBOX", "INBOX:1:9", Flags::default(), &dir, &[], &Known::default(), &|_| None).unwrap();
        let names: Vec<&str> = r["attachments"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["quote.csv", "quote (2).csv"]);
        let f = r["attachments"][1]["file"].as_str().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(f)).unwrap().trim(), "c,d");
    }

    /// 服务器连上了但不说话（睡眠唤醒后的半开连接），同步不能一直等
    #[tokio::test(flavor = "multi_thread")]
    async fn stalled_server_times_out() {
        TEST_PLAIN.with(|p| p.set(true));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut keep = vec![];
            while let Ok((s, _)) = l.accept().await {
                keep.push(s);
            }
        });
        let dir = std::env::temp_dir().join(format!("nuttle-mail-stall-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(store::open(dir).unwrap());
        save(&app.db(), &json!({ "user": "s@stall.org", "provider": "custom", "host": "127.0.0.1", "port": port, "secret": "x" })).unwrap();
        let r = sync(&app, false, Some("s@stall.org")).await;
        assert!(r["s@stall.org"]["error"].as_str().unwrap().contains("未完成"), "{r}");
        let again = sync(&app, false, Some("s@stall.org")).await;
        assert!(again["s@stall.org"]["busy"].is_null(), "超时后放开，下一次能再同步：{again}");
    }

    #[test]
    fn classifies_by_pack_rules() {
        let pack: Value = serde_json::from_str(include_str!("../../../registry/platforms/mail/platform.json")).unwrap();
        let rules = pack["connector"]["classify"].as_array().unwrap();
        // 直接写给我的一封普通来信
        let base = json!({ "account": "me@example.com", "from": "zhang@example.com", "to": "me@example.com", "subject": "报价", "list_id": "", "unsubscribe": false, "precedence": "", "auto_submitted": "", "answered": false, "thread": "t1" });
        let known = Known { addrs: ["li@partner.example.com".to_string()].into(), threads: ["t9".to_string()].into() };
        let cat = |patch: Value| {
            let mut r = base.clone();
            r.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
            category(&r, rules, &known)
        };
        assert_eq!(cat(json!({})), "personal");
        assert_eq!(cat(json!({ "subject": "双十一大促（广告）" })), "ad");
        assert_eq!(cat(json!({ "subject": "New arrivals (ad)" })), "ad");
        assert_eq!(cat(json!({ "auto_submitted": "auto-generated" })), "notification");
        assert_eq!(cat(json!({ "auto_submitted": "no" })), "personal");
        assert_eq!(cat(json!({ "from": "no-reply@bank.example.com" })), "notification");
        assert_eq!(cat(json!({ "list_id": "<news.example.com>" })), "subscription");
        assert_eq!(cat(json!({ "unsubscribe": true })), "subscription");
        assert_eq!(cat(json!({ "precedence": "bulk" })), "subscription");
        // 回过的、自己发的都算往来信，哪怕带着退订链接
        assert_eq!(cat(json!({ "unsubscribe": true, "answered": true })), "personal");
        assert_eq!(cat(json!({ "from": "me@example.com", "list_id": "<x>" })), "personal");
        // 真实 QQ 邮箱：银行、店铺、验证码这类系统账号直接写给我的，原来全算往来
        for f in ["ccsvc@message.cmbchina.com", "webmaster@icbc.com.cn", "netbanking@cmbwinglungbank.com", "tiktokshopseller@shop.tiktok.com", "login@nuttle.dev"] {
            assert_eq!(cat(json!({ "from": f })), "notification", "{f}");
        }
        // 促销词：系统账号或订阅信发的才算广告；同事发的「Q3 sales report」仍是往来
        assert_eq!(cat(json!({ "from": "tiktokshopseller@shop.tiktok.com", "subject": "11.11 超级直播大促" })), "ad");
        assert_eq!(cat(json!({ "from": "hello@udacity.com", "subject": "[Live Webinar] GEO workshop", "list_id": "<x>" })), "ad");
        assert_eq!(cat(json!({ "subject": "Q3 sales report" })), "personal");
        // 往来要证据：不是直接写给我（群发、密送）就不算
        assert_eq!(cat(json!({ "to": "all@example.com" })), "notification");
        assert_eq!(cat(json!({ "to": "x@example.com, Me@Example.com" })), "personal", "多个收件人里有我");
        // 写过信的人、自己发过言的会话：哪怕是系统账号、不是直接写给我，也算往来
        assert_eq!(cat(json!({ "from": "li@partner.example.com", "to": "all@example.com" })), "personal");
        assert_eq!(cat(json!({ "from": "support@vendor.example.com", "thread": "t9" })), "personal");
        // 规则里有不认识的条件 = 这条不满足；没有兜底规则时默认往来（老版本平台包）
        assert_eq!(category(&base, &[json!({ "category": "ad", "size": 1 })], &Known::default()), "personal");
    }

    /// 已在库里的信按当前规则重新定类；写过信的人从这个账户自己发的信里算
    #[test]
    fn reclassifies_stored_mail_with_known_senders() {
        let dir = std::env::temp_dir().join(format!("nuttle-mail-recls-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        store::set_setting(&db, "pack_connectors", &json!({ "mail": { "kind": "imap", "classify": [
            { "category": "personal", "known": true }, { "category": "notification", "from": ["svc@"] }, { "category": "personal", "to_me": true }, { "category": "notification" }
        ] } }).to_string()).unwrap();
        let mut seeded: Map<String, Value> = serde_json::from_str(&store::setting(&db, "seeded_packs", "{}")).unwrap();
        seeded.insert("mail".into(), json!("0.2.0"));
        store::set_setting(&db, "seeded_packs", &Value::Object(seeded).to_string()).unwrap();
        let put = |id: &str, d: Value| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES ('mail','mail',?1,'mail/message',?2,'mail/message',1,1)", rusqlite::params![id, d.to_string()]).unwrap();
        };
        let m = |from: &str, to: &str| json!({ "account": "me@example.com", "from": from, "to": to, "title": "x", "thread": from, "category": "personal" });
        put("bank", m("ccsvc@message.bank.com", "me@example.com"));
        put("vendor", m("svc@vendor.com", "me@example.com"));
        put("bulk", m("a@b.com", "list@b.com"));
        put("sent", m("me@example.com", "svc@vendor.com"));
        let cat = |id: &str| db.query_row("SELECT json_extract(data, '$.category') FROM entities WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(reclassify(&db, "me@example.com"), 2, "银行（ccsvc@ 是系统账号）与群发那封要改");
        assert_eq!((cat("bank"), cat("vendor"), cat("bulk"), cat("sent")), ("notification".into(), "personal".into(), "notification".into(), "personal".into()), "vendor 同是 svc@，但我写过信");
        assert_eq!(reclassify(&db, "me@example.com"), 0, "再跑一遍不变");
    }

    /// 本机假 IMAP 服务器：只认这次同步会发的几条命令，收到什么都记下来
    /// flags：每封信当前的标记（测试里可以改，模拟用户在别处回了信）
    async fn fake_imap(mails: Vec<(u32, String)>, flags: Arc<std::sync::Mutex<HashMap<u32, String>>>, log: Arc<std::sync::Mutex<Vec<String>>>) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                let (r, mut w) = s.into_split();
                let (mails, flags, log) = (mails.clone(), flags.clone(), log.clone());
                tokio::spawn(async move {
                    let mut r = BufReader::new(r);
                    w.write_all(b"* OK fake ready\r\n").await.unwrap();
                    let mut line = String::new();
                    while r.read_line(&mut line).await.unwrap_or(0) > 0 {
                        let l = line.trim_end().to_string();
                        line.clear();
                        log.lock().unwrap().push(l.clone());
                        let (tag, cmd) = l.split_once(' ').unwrap_or((&l, ""));
                        let up = cmd.to_uppercase();
                        let mut out = String::new();
                        if up.starts_with("LOGIN") && cmd.contains("cut@") {
                            return; // 登录途中断线
                        } else if up.starts_with("LOGIN") {
                            if !cmd.contains("\"right\"") && !cmd.ends_with(" right") {
                                out += &format!("{tag} NO bad password\r\n");
                            } else {
                                out += &format!("{tag} OK logged in\r\n");
                            }
                        } else if up.starts_with("SELECT") {
                            out += &format!("* {} EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n{tag} OK [READ-WRITE] done\r\n", mails.len());
                        } else if up.starts_with("UID SEARCH") {
                            let from = up.split("UID ").nth(2).and_then(|x| x.split(':').next()).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
                            let ids: Vec<String> = mails.iter().filter(|(u, _)| *u >= from).map(|(u, _)| u.to_string()).collect();
                            out += &format!("* SEARCH {}\r\n{tag} OK done\r\n", ids.join(" "));
                        } else if up.starts_with("UID FETCH") {
                            let set: Vec<u32> = cmd.split(' ').nth(2).unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
                            for (i, (u, m)) in mails.iter().enumerate().filter(|(_, (u, _))| set.contains(u)) {
                                let fl = flags.lock().unwrap().get(u).cloned().unwrap_or_default();
                                if up.contains("BODY") {
                                    out += &format!("* {} FETCH (UID {u} FLAGS ({fl}) BODY[] {{{}}}\r\n{m})\r\n", i + 1, m.len());
                                } else {
                                    out += &format!("* {} FETCH (UID {u} FLAGS ({fl}))\r\n", i + 1);
                                }
                            }
                            out += &format!("{tag} OK done\r\n");
                        } else if up.starts_with("LIST") {
                            out += "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\Noselect) \"/\" \"&UXZO1mWHTvZZOQ-\"\r\n* LIST () \"/\" \"&UXZO1mWHTvZZOQ-/x\"\r\n";
                            out += &format!("{tag} OK done\r\n");
                        } else if up.starts_with("LOGOUT") {
                            out += &format!("* BYE\r\n{tag} OK bye\r\n");
                        } else {
                            out += &format!("{tag} BAD unknown\r\n");
                        }
                        w.write_all(out.as_bytes()).await.unwrap();
                    }
                });
            }
        });
        port
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn syncs_incrementally_from_fake_server() {
        TEST_PLAIN.with(|p| p.set(true));
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        let second = EML.replace("<a1@example.com>", "<a2@example.com>").replace("=?GBK?B?suLK1A==?=", "Second");
        let flags = Arc::new(std::sync::Mutex::new(HashMap::from([(3, "\\Seen".to_string())])));
        let port = fake_imap(vec![(3, EML.to_string()), (5, second)], flags.clone(), log.clone()).await;
        let dir = std::env::temp_dir().join(format!("nuttle-mail-sync-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(store::open(dir).unwrap());
        {
            let db = app.db();
            store::set_setting(&db, "pack_connectors", &json!({ "mail": { "kind": "imap", "folders": ["INBOX"], "providers": [
                { "id": "qq", "name": "QQ 邮箱", "domains": ["example.com"], "host": "127.0.0.1", "port": port }
            ] } }).to_string()).unwrap();
            let mut seeded: Map<String, Value> = serde_json::from_str(&store::setting(&db, "seeded_packs", "{}")).unwrap();
            seeded.insert("mail".into(), json!("0.1.0"));
            store::set_setting(&db, "seeded_packs", &Value::Object(seeded).to_string()).unwrap();
            assert!(save(&db, &json!({ "user": "no-at" })).is_err());
            assert!(save(&db, &json!({ "user": "a@unknown.org" })).is_err(), "认不出服务商");
            assert!(save(&db, &json!({ "user": "a@unknown.org", "provider": "custom" })).is_err(), "其他要填服务器");
            let c = save(&db, &json!({ "user": "Me@Example.com", "secret": "wrong" })).unwrap();
            assert_eq!((c["accounts"][0]["user"].as_str(), c["accounts"][0]["provider"].as_str(), c["on"].as_bool()), (Some("me@example.com"), Some("qq"), Some(true)), "按后缀认出 QQ，地址转小写，加第一个账户即开启");
        }
        let me = "me@example.com";
        let r = sync(&app, true, None).await;
        let e = r[me]["error"].as_str().unwrap();
        assert!(e.contains("登录失败") && e.ends_with("bad password") && !e.contains("info:"), "只留服务器原话：{e}");
        assert_eq!(sync(&app, true, None).await, json!({}), "登录失败后后台不再自动试");
        assert_eq!(down(&app.db())[0]["refused"], true, "要让人看见");
        save(&app.db(), &json!({ "user": me, "secret": "right" })).unwrap();
        let f = folders(&app, me).await.unwrap();
        assert_eq!(f.iter().map(|x| x["label"].as_str().unwrap()).collect::<Vec<_>>(), ["INBOX", "其他文件夹/x"], "不能选的文件夹不列");
        let r = sync(&app, true, None).await;
        assert_eq!(r[me]["messages"], 2, "{r}");
        assert!(log.lock().unwrap().iter().any(|l| l.contains("UID SEARCH SINCE")));
        assert!(log.lock().unwrap().iter().any(|l| l.contains("ID (\"name\" \"Nuttle\"")), "登录后报客户端名字");
        assert!(log.lock().unwrap().iter().all(|l| !l.to_uppercase().contains("BODY[]") || l.to_uppercase().contains("BODY.PEEK[]")), "只用 PEEK，不改已读");
        assert_eq!(accounts(&app.db())[me]["state"]["INBOX"], json!({ "v": 7, "last": 5, "flags": { "3": "Raf", "5": "raf" } }));
        let raw = store::count(&app.db(), "SELECT COUNT(*) FROM raw WHERE path = '/nuttle/mail/messages'", []).unwrap();
        assert!(raw >= 1);
        assert_eq!(config(&app.db())["accounts"][0]["counts"], json!({ "personal": 2 }), "抽屉里显示各类信多少封");
        // 第二轮：只问 5 以后的，没有新信
        let r = sync(&app, true, None).await;
        assert_eq!(r[me]["messages"], 0);
        assert!(log.lock().unwrap().iter().any(|l| l.contains("UID SEARCH UID 6:*")));
        let fetched_3 = || log.lock().unwrap().iter().filter(|l| l.contains("BODY.PEEK[]") && l.split(' ').nth(3).is_some_and(|set| set.split(',').any(|u| u == "3"))).count();
        assert_eq!(fetched_3(), 1, "标记没变不重取");
        // 用户在别处回了第 3 封：下一轮看到标记变了，整封重取，实体上 answered 变 true
        flags.lock().unwrap().insert(3, "\\Seen \\Answered".into());
        let r = sync(&app, true, None).await;
        assert_eq!((r[me]["messages"].as_u64(), fetched_3()), (Some(0), 2), "{r}");
        let last: String = app.db().query_row("SELECT body FROM raw WHERE path = '/nuttle/mail/messages' ORDER BY id DESC LIMIT 1", [], |x| x.get(0)).unwrap();
        let m = &serde_json::from_str::<Value>(&last).unwrap()["messages"][0];
        assert_eq!((m["read"].as_bool(), m["answered"].as_bool(), m["subject"].as_str()), (Some(true), Some(true), Some("测试")), "{m}");
        // 登录途中断线不算授权码不对：后台下一轮照常重试；满 6 小时还不行才提示；旧版记错的放行
        let cut = "cut@example.com";
        save(&app.db(), &json!({ "user": cut, "secret": "right" })).unwrap();
        for _ in 0..2 {
            let r = sync(&app, true, None).await;
            assert_eq!(r[cut]["error"], "登录时连接中断，稍后重试", "{r}");
        }
        assert!(down(&app.db()).is_empty(), "刚断线不提示");
        let mut a = accounts(&app.db());
        a[cut]["fail_since"] = json!(now() - 7 * 3600);
        save_accounts(&app.db(), &a).unwrap();
        let d = down(&app.db());
        assert_eq!((d[0]["name"].as_str(), d[0]["refused"].as_bool()), (Some(cut), Some(false)));
        assert!(!refused(&json!({ "auth_failed": true, "last_sync": { "error": "登录失败（检查）：io: peer closed connection" } })));
        remove(&app.db(), cut).unwrap();
        // 第二个账户：列表外的服务商，自己填服务器；只同步它
        let other = "b@other.org";
        save(&app.db(), &json!({ "user": other, "provider": "custom", "host": "127.0.0.1", "port": port, "secret": "right" })).unwrap();
        let r = sync(&app, false, Some(other)).await;
        assert_eq!((r.as_object().unwrap().len(), r[other]["messages"].as_u64()), (1, Some(2)), "{r}");
        // 总开关关了：后台都不同步，手动点仍可
        set_enabled(&app.db(), false).unwrap();
        assert!(!enabled(&app.db()));
        assert_eq!(sync(&app, true, None).await, json!({}));
        remove(&app.db(), other).unwrap();
        assert!(secret(other).is_none(), "删账户连授权码一起删");
        assert_eq!(config(&app.db())["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(config(&app.db())["accounts"][0]["last_sync"]["messages"], 0);
    }
}
