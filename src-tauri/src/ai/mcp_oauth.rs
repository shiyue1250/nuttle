//! 外部 MCP 服务的 OAuth 登录：按 MCP 授权规范走「发现授权服务器 → 动态注册 → 授权码 + PKCE → 换令牌」，
//! 回调落在囤囤鼠自己的端口（`/api/mcp-oauth/callback`），不用另起监听。访问令牌过期前自动续；续不上（如生财「最长 30 天」到期）
//! 就标记「要重新授权」，设置行和 Bot 都给一句可操作的话，不再丢原始报错。
//! 存放：访问令牌沿用 `mcp:<id>`（与手填令牌同一个凭据，连接代码不用分两套）；续期令牌 `mcp-oauth:<id>`；
//! 不是秘密的（client_id、各端点、过期时间、要不要重新授权）存服务配置的 `oauth` 里。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store;

pub const CALLBACK: &str = "/api/mcp-oauth/callback";
pub const NEED: &str = "授权已过期，请到「设置 → AI 与用量 → 外部服务与技能」重新授权";
/// 提前这么多秒就续，免得调用到一半过期
const EARLY: i64 = 120;

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn redirect() -> String {
    format!("http://{}{CALLBACK}", crate::ADDR)
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn form(kv: &[(&str, &str)]) -> String {
    kv.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

/// `https://host/a/b` → (`https://host`, `/a/b`)；路径是 `/` 时为空
fn split(url: &str) -> (String, String) {
    let rest = url.split_once("//").map(|x| x.1).unwrap_or(url);
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
    let scheme = url.split_once("//").map(|x| x.0).unwrap_or("https:");
    (format!("{scheme}//{host}"), path.trim_end_matches('/').to_string())
}

fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(30)).build().map_err(ie)
}

async fn get_json(url: &str) -> Option<Value> {
    let r = http().ok()?.get(url).header("Accept", "application/json").send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    serde_json::from_slice(&r.bytes().await.ok()?).ok()
}

/// POST，回 (状态码, JSON)；对方回的不是 JSON 时给 Null
async fn post(url: &str, ctype: &str, body: String) -> Result<(u16, Value), String> {
    let r = http()?.post(url).header("Content-Type", ctype).header("Accept", "application/json").body(body).send().await.map_err(|e| format!("无法连接授权服务：{}", crate::downloads::net_why(e)))?;
    let st = r.status().as_u16();
    Ok((st, serde_json::from_slice(&r.bytes().await.map_err(ie)?).unwrap_or(Value::Null)))
}

/// 按 MCP 授权规范找授权服务器：先读资源元数据（路径插入式优先），再读授权服务器元数据（同样两种位置，最后 OpenID 兜底）。
/// 回 (授权服务器元数据, 资源声明的 scope)
async fn discover(server: &str) -> Result<(Value, String), String> {
    let (o, p) = split(server);
    let mut res = Value::Null;
    for u in [format!("{o}/.well-known/oauth-protected-resource{p}"), format!("{o}/.well-known/oauth-protected-resource")] {
        if let Some(v) = get_json(&u).await.filter(|v| v["authorization_servers"].is_array()) {
            res = v;
            break;
        }
    }
    let issuer = res["authorization_servers"][0].as_str().map(String::from).unwrap_or_else(|| o.clone());
    let (io, ip) = split(&issuer);
    let mut tried = vec![];
    for u in [
        format!("{io}/.well-known/oauth-authorization-server{ip}"),
        format!("{issuer}/.well-known/oauth-authorization-server"),
        format!("{io}/.well-known/openid-configuration{ip}"),
        format!("{issuer}/.well-known/openid-configuration"),
    ] {
        if tried.contains(&u) {
            continue;
        }
        if let Some(v) = get_json(&u).await.filter(|v| v["authorization_endpoint"].is_string() && v["token_endpoint"].is_string()) {
            let scope = res["scopes_supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
            return Ok((v, scope));
        }
        tried.push(u);
    }
    Err("该服务未提供 OAuth 授权，只能填写令牌".into())
}

struct Pending {
    id: String,
    verifier: String,
    client_id: String,
    token_endpoint: String,
    resource: String,
    at: i64,
}

static PENDING: Mutex<Option<HashMap<String, Pending>>> = Mutex::new(None);
/// 同一时间只续一个，免得两处同时拿旧的续期令牌去换（换过一次旧的就作废）
static RENEW: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn lock(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

fn conf(db: &Mutex<Connection>, id: &str) -> Value {
    crate::mcp_client::server(&lock(db), id)
}

fn refresh_entry(id: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(crate::mcp_client::SERVICE, &format!("mcp-oauth:{id}")).ok()
}

pub fn forget(id: &str) {
    refresh_entry(id).map(|e| e.delete_credential());
}

/// 开始授权：发现、（必要时）动态注册、生成 PKCE，回浏览器要打开的授权页地址
pub async fn start(db: &Mutex<Connection>, id: &str) -> Result<String, String> {
    let s = conf(db, id);
    let server = s["url"].as_str().ok_or("该服务不存在")?.to_string();
    let (meta, scope) = discover(&server).await?;
    let issuer = meta["issuer"].as_str().unwrap_or("").to_string();
    let token_endpoint = meta["token_endpoint"].as_str().unwrap_or("").to_string();
    // 同一个授权服务器注册过就沿用 client_id，不每次都注册一个新客户端（对方后台会多出一堆「未命名连接」）
    let old = &s["oauth"];
    let client_id = match old["client_id"].as_str().filter(|_| old["issuer"] == issuer.as_str() && old["redirect"] == redirect().as_str()) {
        Some(c) => c.to_string(),
        None => {
            let reg = meta["registration_endpoint"].as_str().ok_or("该服务不支持自动注册客户端，只能填写令牌")?;
            let mut body = json!({ "client_name": "囤囤鼠 Nuttle", "redirect_uris": [redirect()], "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"], "token_endpoint_auth_method": "none" });
            if !scope.is_empty() {
                body["scope"] = json!(scope);
            }
            let (st, v) = post(reg, "application/json", body.to_string()).await?;
            v["client_id"].as_str().map(String::from).ok_or_else(|| format!("注册客户端失败（{st}）：{}", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("")))?
        }
    };
    let verifier = b64(&crate::carry::random::<32>());
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let state = hex::encode(crate::carry::random::<16>());
    let ae = meta["authorization_endpoint"].as_str().unwrap_or("");
    let q = form(&[("response_type", "code"), ("client_id", &client_id), ("redirect_uri", &redirect()), ("scope", &scope), ("state", &state),
        ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("resource", &server)]);
    let url = format!("{ae}{}{q}", if ae.contains('?') { '&' } else { '?' });
    crate::mcp_client::put_oauth(&lock(db), id, |o| {
        o["client_id"] = json!(client_id);
        o["issuer"] = json!(issuer);
        o["redirect"] = json!(redirect());
        o["token_endpoint"] = json!(token_endpoint);
    })?;
    let now = store::now();
    let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let m = p.get_or_insert_with(HashMap::new);
    m.retain(|_, v| now - v.at < 900);
    m.insert(state, Pending { id: id.into(), verifier, client_id, token_endpoint, resource: server, at: now });
    Ok(url)
}

/// 存下换来的令牌：访问令牌进 `mcp:<id>`，续期令牌（有就换新的）进 `mcp-oauth:<id>`，过期时间进配置
fn keep(db: &Mutex<Connection>, id: &str, v: &Value) -> Result<(), String> {
    let access = v["access_token"].as_str().ok_or("授权服务没有给访问令牌")?;
    crate::mcp_client::set_token(id, access)?;
    if let Some(r) = v["refresh_token"].as_str() {
        refresh_entry(id).ok_or("系统凭据管理器不可用")?.set_password(r).map_err(ie)?;
    }
    let exp = store::now() + v["expires_in"].as_i64().unwrap_or(3600);
    crate::mcp_client::put_oauth(&lock(db), id, |o| {
        o["expires_at"] = json!(exp);
        o["need"] = json!(false);
    })
}

/// 浏览器回调：核对 state、用授权码换令牌，回服务 id
pub async fn finish(db: &Mutex<Connection>, state: &str, code: &str) -> Result<String, String> {
    let p = PENDING.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(state)).ok_or("授权请求已失效，请回到囤囤鼠重新点一次授权")?;
    let body = form(&[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &redirect()), ("client_id", &p.client_id),
        ("code_verifier", &p.verifier), ("resource", &p.resource)]);
    let (st, v) = post(&p.token_endpoint, "application/x-www-form-urlencoded", body).await?;
    if !(200..300).contains(&st) {
        return Err(format!("换取令牌失败（{st}）：{}", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("")));
    }
    keep(db, &p.id, &v)?;
    crate::mcp_client::put_oauth(&lock(db), &p.id, |o| o["authorized_at"] = json!(store::now()))?;
    Ok(p.id)
}

/// 标记「要重新授权」（续期令牌被拒、或带着新令牌仍被拒）
fn need(db: &Mutex<Connection>, id: &str) -> String {
    let _ = crate::mcp_client::put_oauth(&lock(db), id, |o| o["need"] = json!(true));
    NEED.to_string()
}

/// 用续期令牌换新的访问令牌。`force` = 不看过期时间（对方说令牌无效时用）
pub async fn renew(db: &Mutex<Connection>, id: &str, force: bool) -> Result<(), String> {
    let _g = RENEW.lock().await;
    let o = conf(db, id)["oauth"].clone();
    if !force && o["expires_at"].as_i64().unwrap_or(0) - EARLY > store::now() {
        return Ok(()); // 等锁期间别人已经续好了
    }
    let Some(rt) = refresh_entry(id).and_then(|e| e.get_password().ok()) else { return Err(need(db, id)) };
    let (te, cid) = (o["token_endpoint"].as_str().unwrap_or(""), o["client_id"].as_str().unwrap_or(""));
    let res = conf(db, id)["url"].as_str().unwrap_or("").to_string();
    let (st, v) = post(te, "application/x-www-form-urlencoded", form(&[("grant_type", "refresh_token"), ("refresh_token", &rt), ("client_id", cid), ("resource", &res)])).await?;
    match st {
        200..=299 => keep(db, id, &v),
        // 400 invalid_grant / 401：续期令牌失效（到期、被撤销）——只能请人重新授权；5xx、网络问题不算，下次再试
        400 | 401 => Err(need(db, id)),
        _ => Err(format!("续期失败（{st}），请稍后重试")),
    }
}

/// 连接前取令牌：OAuth 的按需续期；手填令牌的原样给
pub async fn bearer(db: &Mutex<Connection>, id: &str) -> Result<String, String> {
    let o = conf(db, id)["oauth"].clone();
    if o["token_endpoint"].is_string() && o["expires_at"].is_i64() {
        if o["need"] == true {
            return Err(NEED.into());
        }
        if o["expires_at"].as_i64().unwrap_or(0) - EARLY <= store::now() {
            renew(db, id, false).await?;
        }
    }
    Ok(crate::mcp_client::token(id))
}

pub fn is_oauth(s: &Value) -> bool {
    s["oauth"]["expires_at"].is_i64()
}

pub fn mark_need(db: &Mutex<Connection>, id: &str) -> String {
    need(db, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_form() {
        assert_eq!(split("https://mcp.scys.com/shengcai-web/mcp"), ("https://mcp.scys.com".into(), "/shengcai-web/mcp".into()));
        assert_eq!(split("https://a.com"), ("https://a.com".into(), "".into()));
        assert_eq!(split("https://a.com/x/"), ("https://a.com".into(), "/x".into()));
        assert_eq!(form(&[("a", "b c"), ("e", ""), ("u", "http://x/y?z=1")]), "a=b%20c&u=http%3A%2F%2Fx%2Fy%3Fz%3D1");
        // PKCE S256：RFC 7636 附录 B 的样例
        assert_eq!(b64(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
