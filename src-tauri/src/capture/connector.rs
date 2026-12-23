//! 声明式 HTTP 连接器：
//! 平台包 platform.json 里写 `connector: {kind: "http", inputs, requests, auth?, page?, rate?}`，基座按声明定时请求、
//! 响应原样按真实地址入库（`raw`），由同一个包里的映射卡解析——和浏览器采集到的走同一条路，包里不写代码。
//! 只读：只发 GET。密钥只进系统凭据管理器（`http:<包 id>`），且只发给请求模板里写死的域名（输入拼出来的域名不带密钥）。
//! 设置 `http_connectors` = {<包 id>: {on, inputs: {<id>: 值 | [值]}, due: {<请求 id>: 下次时间}, last: {at, requests, error?}}}。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::store::{self, now, Shared};

const KEY: &str = "http_connectors";
/// 一个请求模板最多展开成几个地址（列表输入 × 分页）
const URLS_MAX: usize = 50;
const BODY_MAX: usize = 5 * 1024 * 1024;
const EVERY_MIN: i64 = 600;

/// oauth_client 换来的令牌：包 id → (令牌, 过期时间)，只在内存
static TOKENS: Mutex<Option<HashMap<String, (String, i64)>>> = Mutex::new(None);

/// OAuth2 client credentials（标准协议）：应用 id（普通输入）+ 应用密钥（凭据管理器）换令牌，提前 60 秒当过期
async fn oauth_token(client: &reqwest::Client, pid: &str, d: &Value, inputs: &Value, secret: &str) -> Result<String, String> {
    if let Some((t, exp)) = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(pid) {
        if *exp > now() + 60 {
            return Ok(t.clone());
        }
    }
    let url = d["auth"]["token_url"].as_str().filter(|u| u.starts_with("https://") || (cfg!(test) && u.starts_with("http://127.0.0.1"))).ok_or("token_url 要以 https:// 开头")?;
    // 带着应用密钥去 POST：不许指向本机或内网（原来只查开头，社区包能把密钥发到局域网地址）
    if !public_url(url).await {
        return Err("token_url 不能指向本机或内网地址".into());
    }
    let id = inputs[d["auth"]["id_input"].as_str().unwrap_or("client_id")].as_str().filter(|s| !s.is_empty()).ok_or("未填写应用 id")?;
    let r = client.post(url).basic_auth(id, Some(secret)).header("content-type", "application/x-www-form-urlencoded").body("grant_type=client_credentials").send().await
        .map_err(|e| format!("换令牌失败：{}", e.without_url()))?;
    if !r.status().is_success() {
        return Err(format!("获取令牌失败：{}（应用 ID 或密钥不正确）", r.status().as_u16()));
    }
    let v: Value = r.json().await.map_err(ie)?;
    let t = v["access_token"].as_str().ok_or("换令牌失败：返回里没有 access_token")?.to_string();
    let exp = now() + v["expires_in"].as_i64().unwrap_or(3600);
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(pid.to_string(), (t.clone(), exp));
    Ok(t)
}

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 本机、局域网、链路本地、运营商内网段：社区包不能让本机去请求这些
fn private_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        std::net::IpAddr::V6(v) => {
            let s0 = v.segments()[0];
            v.is_loopback() || v.is_unspecified() || (s0 & 0xfe00) == 0xfc00 || (s0 & 0xffc0) == 0xfe80 || v.to_ipv4_mapped().is_some_and(|m| private_ip(&std::net::IpAddr::V4(m)))
        }
    }
}

/// 地址解析出来的每个 IP 都是公网的才发。单测里放行（假服务在 127.0.0.1）
// ponytail: 查完到真正连接之间域名可能被改指（DNS rebinding）；要堵死再把解析结果钉进请求
async fn public_url(url: &str) -> bool {
    if cfg!(test) {
        return true;
    }
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let (Some(host), Some(port)) = (u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()), u.port_or_known_default()) else { return false };
    let ips = tokio::net::lookup_host(format!("{host}:{port}")).await;
    match ips {
        Ok(a) => {
            let ips: Vec<std::net::IpAddr> = a.map(|s| s.ip()).collect();
            !ips.is_empty() && !ips.iter().any(private_ip)
        }
        Err(_) => false,
    }
}

/// 按流读响应，超过 max 就停（原来整块读进内存再比大小）。超了返回 None
pub(crate) async fn read_capped(mut res: reqwest::Response, max: usize) -> Result<Option<Vec<u8>>, String> {
    let mut buf = vec![];
    while let Some(c) = res.chunk().await.map_err(crate::downloads::net_why)? {
        if buf.len() + c.len() > max {
            return Ok(None);
        }
        buf.extend_from_slice(&c);
    }
    Ok(Some(buf))
}

/// 密钥要发往的域名：oauth 换令牌的域名，或第一个请求模板里写死的域名
fn secret_host(d: &Value) -> String {
    d["auth"]["token_url"].as_str().map(host_of).or_else(|| d["requests"][0]["url"].as_str().and_then(literal_host)).unwrap_or_default()
}

/// 装着的包里 kind = http 的声明：[(包 id, 声明)]
fn decls(db: &Connection) -> Vec<(String, Value)> {
    let all: Map<String, Value> = serde_json::from_str(&store::setting(db, "pack_connectors", "{}")).unwrap_or_default();
    let seeded: Map<String, Value> = serde_json::from_str(&store::setting(db, "seeded_packs", "{}")).unwrap_or_default();
    let mut v: Vec<(String, Value)> = all.into_iter().filter(|(id, c)| seeded.contains_key(id) && c["kind"] == "http").collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn decl(db: &Connection, pid: &str) -> Result<Value, String> {
    decls(db).into_iter().find(|(id, _)| id == pid).map(|x| x.1).ok_or_else(|| format!("没有装带连接器的平台包 {pid}"))
}

fn all_cfg(db: &Connection) -> Map<String, Value> {
    serde_json::from_str(&store::setting(db, KEY, "{}")).unwrap_or_default()
}

fn put(db: &Connection, pid: &str, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut all = all_cfg(db);
    let mut c = all.get(pid).cloned().unwrap_or_else(|| json!({}));
    f(&mut c);
    all.insert(pid.into(), c);
    store::set_setting(db, KEY, &Value::Object(all).to_string()).map_err(ie)
}

fn entry(pid: &str) -> Option<keyring::Entry> {
    #[cfg(test)]
    return Some(keyring::Entry::new_with_credential(Box::new(tests::MemKey(pid.to_string()))));
    #[cfg(not(test))]
    keyring::Entry::new("dev.nuttle.desktop", &format!("http:{pid}")).ok()
}

fn secret(pid: &str) -> String {
    entry(pid).and_then(|e| e.get_password().ok()).unwrap_or_default()
}

/// 开着的包（平台页模块开关用）
pub fn enabled_packs(db: &Connection) -> HashSet<String> {
    all_cfg(db).into_iter().filter(|(_, c)| c["on"] == true).map(|(k, _)| k).collect()
}

pub fn set_enabled(db: &Connection, pid: &str, on: bool) -> Result<(), String> {
    put(db, pid, |c| c["on"] = json!(on))
}

/// 抽屉：每个带 http 连接器的包——说明、要填的输入（带当前值）、要不要密钥、开没开、上次结果
pub fn view(db: &Connection) -> Value {
    let cfg = all_cfg(db);
    let items: Vec<Value> = decls(db).into_iter().map(|(pid, d)| {
        let c = cfg.get(&pid).cloned().unwrap_or(Value::Null);
        let inputs: Vec<Value> = d["inputs"].as_array().into_iter().flatten().map(|i| {
            let mut i = i.clone();
            i["value"] = c["inputs"][i["id"].as_str().unwrap_or("")].clone();
            i
        }).collect();
        json!({ "pack": pid, "label": d["label"], "help": d["help"], "inputs": inputs, "secret_label": d["auth"]["label"],
                "needs_secret": d["auth"].is_object(), "has_secret": d["auth"].is_object() && !secret(&pid).is_empty(),
                "on": c["on"] == true, "last": c["last"], "every": d["requests"][0]["every"] })
    }).collect();
    json!({ "items": items })
}

/// 存输入（按声明的 pattern 校验，list 的拆成数组）与密钥（空串 = 不改，"-" = 删）
pub fn save(db: &Connection, pid: &str, b: &Value) -> Result<Value, String> {
    let d = decl(db, pid)?;
    let mut vals = Map::new();
    for i in d["inputs"].as_array().into_iter().flatten() {
        let id = i["id"].as_str().unwrap_or("");
        // 校验：chars = "word" 只许字母数字下划线连字符；max 最长几个字
        let check = |s: &str| -> Result<String, String> {
            let s = s.trim().to_string();
            let word = i["chars"] != "word" || s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            let len = i["max"].as_u64().is_none_or(|m| s.chars().count() as u64 <= m);
            if word && len { Ok(s) } else { Err(format!("「{}」格式无效：{s}", i["label"].as_str().unwrap_or(id))) }
        };
        let raw = &b["inputs"][id];
        let v = if i["list"] == true {
            let parts: Vec<String> = match raw {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                Value::String(s) => s.split([',', '，', '\n', ' ']).map(String::from).collect(),
                _ => vec![],
            };
            let mut seen = HashSet::new();
            json!(parts.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(check).collect::<Result<Vec<_>, _>>()?.into_iter().filter(|s| seen.insert(s.clone())).collect::<Vec<_>>())
        } else {
            json!(check(raw.as_str().unwrap_or(""))?)
        };
        vals.insert(id.into(), v);
    }
    if let Some(s) = b["secret"].as_str().filter(|s| !s.is_empty()) {
        let e = entry(pid).ok_or("无法打开系统凭据管理器")?;
        if s == "-" {
            match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(x) => return Err(x.to_string()),
            }
        } else {
            e.set_password(s.trim()).map_err(|e| format!("密钥无法存入系统凭据管理器：{e}"))?;
        }
    }
    let fresh = b["secret"].as_str().is_some_and(|s| !s.is_empty() && s != "-");
    let host = secret_host(&d);
    put(db, pid, |c| {
        c["inputs"] = Value::Object(vals);
        c["due"] = json!({});
        // 用户填密钥时这个包要把它发往哪个域名，记下来；之后包更新把域名改了要重新填一次才发
        if fresh {
            c["secret_host"] = json!(host);
        }
    })?;
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).remove(pid);
    Ok(view(db))
}

/// 请求模板里写死的域名（`https://host/...` 里 host 不含 `{`）：密钥只发给这些
fn literal_host(tpl: &str) -> Option<String> {
    let rest = tpl.split_once("://")?.1;
    let h = rest.split(['/', '?']).next()?;
    (!h.contains('{')).then(|| h.to_lowercase())
}

fn host_of(url: &str) -> String {
    url.split_once("://").map_or("", |x| x.1).split(['/', '?']).next().unwrap_or("").to_lowercase()
}

/// 按输入展开一个模板：`{id}` 换成输入的值（查询串里的转义），列表输入每个值一个地址
fn expand(tpl: &str, inputs: &Value) -> Result<Vec<String>, String> {
    let mut out = vec![tpl.to_string()];
    let names: Vec<String> = tpl.split('{').skip(1).filter_map(|s| s.split_once('}').map(|x| x.0.to_string())).collect();
    for n in names {
        let vals: Vec<String> = match &inputs[&n] {
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            Value::String(s) if !s.is_empty() => vec![s.clone()],
            _ => return Err(format!("未填写 {n}")),
        };
        if vals.is_empty() {
            return Err(format!("未填写 {n}"));
        }
        let ph = format!("{{{n}}}");
        out = out.iter().flat_map(|u| vals.iter().map(|v| u.replace(&ph, &enc(v)))).collect();
        if out.len() > URLS_MAX {
            out.truncate(URLS_MAX);
        }
    }
    Ok(out)
}

/// 查询串 / 路径里的百分号转义（只留 RFC 3986 不需转义的字符）
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn at<'a>(v: &'a Value, path: &str) -> &'a Value {
    path.split('.').filter(|s| !s.is_empty()).fold(v, |v, k| match k.parse::<usize>() {
        Ok(i) if v.is_array() => &v[i],
        _ => &v[k],
    })
}

fn with_param(url: &str, k: &str, v: &str) -> String {
    format!("{url}{}{k}={}", if url.contains('?') { '&' } else { '?' }, enc(v))
}

/// 跑一遍到期的请求（force = 全部）：一个请求模板展开出的每个地址，按声明分页，每页原样入库。返回 {requests, pages, error?}
pub async fn run_once(app: &Shared, pid: &str, force: bool) -> Result<Value, String> {
    let (d, c) = store::with_db(app, {
        let pid = pid.to_string();
        move |db| decl(db, &pid).map(|d| (d, all_cfg(db).get(&pid).cloned().unwrap_or(Value::Null)))
    })
    .await?;
    let key = if d["auth"].is_object() {
        let p = pid.to_string();
        let k = tokio::task::spawn_blocking(move || secret(&p)).await.unwrap_or_default();
        if k.is_empty() {
            return Err(format!("请先填写{}", d["auth"]["label"].as_str().unwrap_or("密钥")));
        }
        // 密钥只发往填它时那个域名：平台包更新后改了域名，不自动带过去
        let host = secret_host(&d);
        match c["secret_host"].as_str() {
            Some(h) if h != host => return Err(format!("该平台包要将密钥发往 {host}（填写密钥时为 {h}），确认无误后请重新填写密钥")),
            Some(_) => {}
            None => {
                let (p, h) = (pid.to_string(), host.clone());
                store::with_db(app, move |db| put(db, &p, |c| c["secret_host"] = json!(h))).await?;
            }
        }
        Some(k)
    } else {
        None
    };
    let ua = format!("Nuttle/{} (desktop; read-only connector)", env!("CARGO_PKG_VERSION"));
    // 跳转也不许跳到本机 / 局域网的字面地址
    let redirect = reqwest::redirect::Policy::custom(|a| {
        let bad = a.url().host_str().is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| private_ip(&ip)));
        if bad && !cfg!(test) || a.previous().len() >= 5 { a.stop() } else { a.follow() }
    });
    let client = reqwest::Client::builder().user_agent(ua).timeout(Duration::from_secs(30)).redirect(redirect).build().map_err(ie)?;
    // oauth_client：先换令牌，之后按 bearer 带
    let key = match (&key, d["auth"]["type"].as_str()) {
        (Some(k), Some("oauth_client")) => Some(oauth_token(&client, pid, &d, &c["inputs"], k).await?),
        _ => key,
    };
    let gap = Duration::from_millis(d["rate"]["min_interval_ms"].as_u64().unwrap_or(1000).max(200));
    let t = now();
    let (mut pages, mut ran, mut errors) = (0usize, 0usize, vec![]);
    let mut due = c["due"].clone();
    for r in d["requests"].as_array().into_iter().flatten() {
        let rid = r["id"].as_str().unwrap_or("main").to_string();
        if !force && due[&rid].as_i64().is_some_and(|x| x > t) {
            continue;
        }
        let tpl = r["url"].as_str().unwrap_or("");
        if !(tpl.starts_with("https://") || tpl.starts_with("http://")) {
            errors.push(format!("{rid}：地址要以 http(s):// 开头"));
            continue;
        }
        let trusted = literal_host(tpl);
        let urls = match expand(tpl, &c["inputs"]) {
            Ok(u) => u,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        ran += 1;
        let page = &r["page"];
        for u in urls {
            let mut cursor: Option<String> = page["start"].as_i64().map(|s| s.to_string());
            for n in 0..page["max"].as_u64().unwrap_or(1).clamp(1, 10) {
                let mut url = u.clone();
                if let (Some(p), Some(cv)) = (page["param"].as_str(), &cursor) {
                    url = with_param(&url, p, cv);
                }
                // 密钥只给模板里写死的域名；query 方式拼进发出去的地址，入库的 url 不带
                let k = key.as_ref().filter(|_| trusted.as_deref() == Some(host_of(&url).as_str()));
                let mut req = match (k, d["auth"]["type"].as_str()) {
                    (Some(k), Some("query")) => client.get(with_param(&url, d["auth"]["name"].as_str().unwrap_or("key"), k)),
                    _ => client.get(&url),
                };
                match (k, d["auth"]["type"].as_str()) {
                    (Some(k), Some("bearer" | "oauth_client")) => req = req.bearer_auth(k),
                    (Some(k), Some("header")) => req = req.header(d["auth"]["name"].as_str().unwrap_or("X-Api-Key"), k),
                    _ => {}
                }
                if n > 0 || pages > 0 {
                    tokio::time::sleep(gap).await;
                }
                if !public_url(&url).await {
                    errors.push(format!("{}：不请求本机或局域网地址", host_of(&url)));
                    break;
                }
                let res = match req.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        errors.push(format!("{}：{}", host_of(&url), e.without_url()));
                        break;
                    }
                };
                let status = res.status();
                if !status.is_success() {
                    errors.push(format!("{} 返回 {}", host_of(&url), status.as_u16()));
                    break;
                }
                let body = match read_capped(res, BODY_MAX).await {
                    Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
                    Ok(None) => {
                        errors.push(format!("{} 返回太大，跳过", host_of(&url)));
                        break;
                    }
                    Err(e) => {
                        errors.push(format!("{} 读取不完整：{e}", host_of(&url)));
                        break;
                    }
                };
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                // 入库用不带密钥的地址（query 方式的密钥不进库）
                let rec = json!({ "url": url, "source": format!("connector:{pid}"), "ts": now(), "body": body });
                store::with_db(app, move |db| store::ingest_batch(db, &[rec]).map(|_| ())).await.map_err(ie)?;
                pages += 1;
                // 分页：next 给游标（取不到 = 到底）；没有 next 的按页码加 1，items 为空就停
                if let Some(np) = page["next"].as_str() {
                    cursor = at(&v, np).as_str().map(String::from).or_else(|| at(&v, np).as_i64().map(|x| x.to_string()));
                    if cursor.is_none() {
                        break;
                    }
                } else if page["param"].is_string() {
                    let empty = page["items"].as_str().is_some_and(|p| at(&v, p).as_array().is_none_or(Vec::is_empty));
                    if empty {
                        break;
                    }
                    cursor = Some((cursor.as_deref().and_then(|s| s.parse::<i64>().ok()).unwrap_or(1) + 1).to_string());
                } else {
                    break;
                }
            }
        }
        due[&rid] = json!(t + r["every"].as_i64().unwrap_or(3600).max(EVERY_MIN));
    }
    let last = if errors.is_empty() { json!({ "at": t, "requests": ran, "pages": pages }) } else { json!({ "at": t, "requests": ran, "pages": pages, "error": errors.join("；") }) };
    let (p, l) = (pid.to_string(), last.clone());
    store::with_db(app, move |db| put(db, &p, |c| {
        c["due"] = due;
        let mut l = l;
        store::keep_since(&c["last"], &mut l);
        c["last"] = l;
    }))
    .await?;
    Ok(last)
}

/// 停了的连接器（顶栏「N 待重连」用）
pub fn down(db: &Connection) -> Vec<Value> {
    all_cfg(db).iter().filter(|(_, c)| c["on"] == true).filter_map(|(pid, c)| store::stuck("pack", &c["last"]).map(|mut x| { x["id"] = json!(pid); x })).collect()
}

/// 后台：每分钟看一眼开着的包有没有到期的请求（启动 30 秒后开始；演示模式不跑）
pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        let on: Vec<String> = store::with_db(&app, |db| {
            let ok: HashSet<String> = decls(db).into_iter().map(|x| x.0).collect();
            enabled_packs(db).into_iter().filter(|p| ok.contains(p)).collect()
        })
        .await;
        for pid in on {
            // 还没发请求就不成（缺密钥、域名变了）也记进结果：原来每分钟写一行日志，界面上看不到
            if let Err(e) = run_once(&app, &pid, false).await {
                store::with_db(&app, move |db| {
                    let r = put(db, &pid, |c| {
                        if c["last"]["error"] != e.as_str() {
                            crate::elog!("[nuttle] 连接器 {pid}：{e}");
                        }
                        let mut l = json!({ "at": now(), "requests": 0, "pages": 0, "error": e });
                        store::keep_since(&c["last"], &mut l);
                        c["last"] = l;
                    });
                    if let Err(e) = r {
                        crate::elog!("[nuttle] 连接器 {pid} 结果没存下：{e}");
                    }
                })
                .await;
            }
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 单测的密钥只放进程内存（查 oauth 测试偶发失败）：原来写系统凭据管理器——全机共享，两个 cargo test 同时跑
    /// 会删掉对方的条目；条目名加进程号后，并发时仍偶发「刚写进去就读不到」（NoEntry），所以测试干脆不碰它，也不往用户的凭据管理器里留东西
    pub struct MemKey(pub String);
    static MEM: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);
    impl keyring::credential::CredentialApi for MemKey {
        fn set_secret(&self, s: &[u8]) -> keyring::Result<()> {
            MEM.lock().unwrap().get_or_insert_with(HashMap::new).insert(self.0.clone(), s.to_vec());
            Ok(())
        }
        fn get_secret(&self) -> keyring::Result<Vec<u8>> {
            MEM.lock().unwrap().get_or_insert_with(HashMap::new).get(&self.0).cloned().ok_or(keyring::Error::NoEntry)
        }
        fn delete_credential(&self) -> keyring::Result<()> {
            MEM.lock().unwrap().get_or_insert_with(HashMap::new).remove(&self.0).map(|_| ()).ok_or(keyring::Error::NoEntry)
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[test]
    fn private_addresses_and_secret_host() {
        for ip in ["127.0.0.1", "10.0.0.8", "192.168.1.1", "172.20.0.1", "169.254.1.1", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.1"] {
            assert!(private_ip(&ip.parse().unwrap()), "{ip} 要挡");
        }
        for ip in ["1.1.1.1", "151.101.1.140", "2606:4700::1111"] {
            assert!(!private_ip(&ip.parse().unwrap()), "{ip} 是公网");
        }
        let d = json!({ "auth": { "type": "oauth_client", "token_url": "https://www.reddit.com/api/v1/access_token" }, "requests": [{ "url": "https://oauth.reddit.com/r/{sub}/new" }] });
        assert_eq!(secret_host(&d), "www.reddit.com", "oauth 的密钥发往换令牌的域名");
        assert_eq!(secret_host(&json!({ "auth": { "type": "bearer" }, "requests": [{ "url": "https://api.example.com/x" }] })), "api.example.com");
    }
    use axum::{extract::Query, routing::get, Router};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[test]
    fn expands_list_inputs_and_finds_literal_hosts() {
        let u = expand("https://www.reddit.com/r/{sub}/new.json?limit=100", &json!({ "sub": ["SaaS", "a b"] })).unwrap();
        assert_eq!(u, ["https://www.reddit.com/r/SaaS/new.json?limit=100", "https://www.reddit.com/r/a%20b/new.json?limit=100"]);
        assert!(expand("https://x.com/{q}", &json!({})).is_err());
        assert_eq!(literal_host("https://API.x.com/v1?a=1").as_deref(), Some("api.x.com"));
        assert_eq!(literal_host("https://{host}/v1"), None, "输入拼出来的域名不带密钥");
    }

    /// 假接口：要 X-Api-Key，按 after 游标给两页；声明从「装包」进来，开着就入库、映射卡出实体
    #[tokio::test(flavor = "multi_thread")]
    async fn fetches_declared_pages_with_secret_and_ingests_raw() {
        let seen = Arc::new(Mutex::new(vec![]));
        let s2 = seen.clone();
        let srv = Router::new().route("/r/{sub}/new.json", get(move |h: axum::http::HeaderMap, Query(q): Query<HashMap<String, String>>| {
            let s2 = s2.clone();
            async move {
                s2.lock().unwrap().push((h.get("x-api-key").and_then(|v| v.to_str().ok()).unwrap_or("").to_string(), q.get("after").cloned()));
                let (id, next) = if q.contains_key("after") { ("p2", Value::Null) } else { ("p1", json!("t3_p1")) };
                axum::Json(json!({ "data": { "after": next, "children": [{ "data": { "id": id, "title": format!("帖子 {id}") } }] } }))
            }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-conn-{}", std::process::id()));
        let _rm = store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(store::open(dir).unwrap());
        {
            let db = app.db();
            let d = json!({ "kind": "http", "label": "盯版块", "inputs": [{ "id": "sub", "label": "版块", "list": true, "chars": "word", "max": 21 }],
                "auth": { "type": "header", "name": "X-Api-Key", "label": "Key" },
                "requests": [{ "id": "new", "url": format!("http://127.0.0.1:{port}/r/{{sub}}/new.json?limit=2"), "every": 3600, "page": { "param": "after", "next": "data.after", "max": 3 } }],
                "rate": { "min_interval_ms": 200 } });
            store::set_setting(&db, "pack_connectors", &json!({ "demo-r": d }).to_string()).unwrap();
            store::set_setting(&db, "seeded_packs", &json!({ "demo-r": "0.1.0" }).to_string()).unwrap();
            assert!(save(&db, "demo-r", &json!({ "inputs": { "sub": "bad name!" } })).unwrap_err().contains("格式无效"));
            save(&db, "demo-r", &json!({ "inputs": { "sub": "SaaS, SaaS" }, "secret": "k-123" })).unwrap();
            assert_eq!(view(&db)["items"][0]["inputs"][0]["value"], json!(["SaaS"]), "去重");
        }
        let r = run_once(&app, "demo-r", false).await.unwrap();
        assert_eq!((r["requests"].as_u64(), r["pages"].as_u64(), r["error"].is_null()), (Some(1), Some(2), true), "{r}");
        assert_eq!(*seen.lock().unwrap(), [("k-123".to_string(), None), ("k-123".to_string(), Some("t3_p1".to_string()))]);
        let n = store::count(&app.db(), "SELECT COUNT(*) FROM raw WHERE source='connector:demo-r' AND path='/r/SaaS/new.json'", []).unwrap();
        assert_eq!(n, 2);
        let r = run_once(&app, "demo-r", false).await.unwrap();
        assert_eq!(r["requests"], 0, "没到期不再请求");
        save(&app.db(), "demo-r", &json!({ "inputs": { "sub": "SaaS" }, "secret": "-" })).unwrap();
        assert!(run_once(&app, "demo-r", true).await.unwrap_err().contains("请先填写Key"));
    }

    /// oauth_client：应用 id + 密钥换令牌（Basic 认证、client_credentials），再用 Bearer 取数；令牌缓存，第二次不再换
    #[tokio::test(flavor = "multi_thread")]
    async fn oauth_client_exchanges_a_token_then_uses_bearer() {
        let log = Arc::new(Mutex::new(vec![]));
        let (l1, l2) = (log.clone(), log.clone());
        let srv = Router::new()
            .route("/api/v1/access_token", axum::routing::post(move |h: axum::http::HeaderMap, body: String| {
                let l1 = l1.clone();
                async move {
                    l1.lock().unwrap().push(format!("token {} {body}", h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("")));
                    axum::Json(json!({ "access_token": "tok-1", "expires_in": 86400 }))
                }
            }))
            .route("/r/{sub}/new.json", get(move |h: axum::http::HeaderMap| {
                let l2 = l2.clone();
                async move {
                    l2.lock().unwrap().push(format!("get {}", h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("")));
                    axum::Json(json!({ "data": { "children": [] } }))
                }
            }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-conn-oauth-{}", std::process::id()));
        let _rm = store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(store::open(dir).unwrap());
        {
            let db = app.db();
            let d = json!({ "kind": "http", "inputs": [{ "id": "client_id", "label": "应用 id" }, { "id": "sub", "label": "版块", "list": true }],
                "auth": { "type": "oauth_client", "token_url": format!("http://127.0.0.1:{port}/api/v1/access_token"), "id_input": "client_id", "label": "应用密钥" },
                "requests": [{ "id": "new", "url": format!("http://127.0.0.1:{port}/r/{{sub}}/new.json"), "every": 600 }], "rate": { "min_interval_ms": 200 } });
            store::set_setting(&db, "pack_connectors", &json!({ "demo-o": d }).to_string()).unwrap();
            store::set_setting(&db, "seeded_packs", &json!({ "demo-o": "0.1.0" }).to_string()).unwrap();
            save(&db, "demo-o", &json!({ "inputs": { "client_id": "cid", "sub": "a" }, "secret": "sec" })).unwrap();
        }
        run_once(&app, "demo-o", true).await.unwrap();
        run_once(&app, "demo-o", true).await.unwrap();
        // Basic base64("cid:sec") = Y2lkOnNlYw==
        assert_eq!(*log.lock().unwrap(), ["token Basic Y2lkOnNlYw== grant_type=client_credentials", "get Bearer tok-1", "get Bearer tok-1"]);
        save(&app.db(), "demo-o", &json!({ "inputs": { "client_id": "cid", "sub": "a" }, "secret": "-" })).unwrap();
    }
}
