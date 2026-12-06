//! 账号：邮箱验证码登录。基础功能不用登录；
//! 桌面端的功能都不要求登录；登录只用于要经过服务器的功能：分享链接、手机配对、云端中继、团队、设置跟着账号走。
//! 授权是官网用 Ed25519 签的一段 JSON（账号、安装编号、档位、有效期 7 天），这里用编进应用的公钥离线验签：
//! 改了本机存的授权、拷到别的安装、过了期，都按没登录处理。登录凭证在系统凭据管理器（同模型 Key），授权与邮箱在设置键 account。

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use base64::Engine;
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

/// 授权签名公钥（私钥只在签发授权的服务器上）
pub(crate) const PUBLIC_KEY: &str = "b25153122509fa85114b9f1b26126134768fd3b59dd88066122fa35bf814be89";
/// 服务地址 = 本包的服务器（service.rs）；设置键 account_endpoint 可覆盖（本地 wrangler dev 测试用，同反馈）
const KEY_SERVICE: &str = "dev.nuttle.desktop";
#[cfg(not(test))]
const KEY_USER: &str = "account_token";
/// 单测不碰本机真的登录凭证：那是正式版应用存的，测试程序签名不同，一读就弹钥匙串授权、测试卡住等人点（实测）
#[cfg(test)]
const KEY_USER: &str = "account_token_unit_test";
/// 没登录时付费接口与 llm::chat 回的话；界面见 401 + need_login 就弹登录
pub const NEED_LOGIN: &str = "这个功能要用到囤囤鼠的服务器，请先登录";
/// 本机授权有效到哪一刻（0 = 没登录）。llm::chat 每次调用都看它，不查库
static UNTIL: AtomicI64 = AtomicI64::new(0);

fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEY_SERVICE, KEY_USER).map_err(|e| e.to_string())
}

pub(crate) fn token() -> Option<String> {
    read_token().ok().flatten()
}
fn read_token()->Result<Option<String>,String> {
    match entry()?.get_password(){Ok(token)=>Ok((!token.is_empty()).then_some(token)),Err(keyring::Error::NoEntry)=>Ok(None),Err(error)=>Err(error.to_string())}
}
trait TokenVault {fn read(&self)->Result<Option<String>,String>;fn write(&self,token:Option<&str>)->Result<(),String>;}
struct SystemToken;
impl TokenVault for SystemToken {
    fn read(&self)->Result<Option<String>,String>{read_token()}
    fn write(&self,token:Option<&str>)->Result<(),String>{set_token(token.unwrap_or(""))}
}

fn set_token(t: &str) -> Result<(), String> {
    let e = entry()?;
    if t.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(t).map_err(|x| x.to_string())
}

pub(crate) fn base(db: &Connection) -> String {
    let b = store::setting(db, "account_endpoint", "");
    if b.trim().is_empty() { crate::service::base().into() } else { b.trim().trim_end_matches('/').into() }
}

fn saved(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "account", "{}")).unwrap_or_else(|_| json!({}))
}

/// 验一张授权：签名对、是这台安装的、没过期 → 授权内容
pub(crate) fn check(lic: &Value, install: &str, at: i64, key: &[u8]) -> Option<Value> {
    let payload = lic["payload"].as_str()?;
    let sig = base64::engine::general_purpose::STANDARD.decode(lic["sig"].as_str()?).ok()?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(payload.as_bytes(), &sig).ok()?;
    let p: Value = serde_json::from_str(payload).ok()?;
    (p["install"] == install && p["exp"].as_i64()? > at).then_some(p)
}

/// 验本机存的授权并刷新缓存：启动、登录、退出、换授权后各调一次
pub fn load(db: &Connection) -> Option<Value> {
    let p = check(&saved(db)["license"], &crate::feedback::install_id(db), now(), &hex::decode(PUBLIC_KEY).unwrap_or_default());
    UNTIL.store(p.as_ref().and_then(|p| p["exp"].as_i64()).unwrap_or(0), Ordering::Relaxed);
    p
}

/// 现在是不是登录着（授权没过期）
pub fn active() -> bool {
    UNTIL.load(Ordering::Relaxed) > now()
}

pub fn dismiss(db: &Connection) {
    store::set_setting(db, "account_skipped", "").ok();
}

/// GET /api/account：登录没有、邮箱、档位、显示用到期日
pub fn status(db: &Connection) -> Value {
    let p = load(db);
    json!({ "signed_in": p.is_some(), "email": p.as_ref().map(|p| p["email"].clone()).unwrap_or(Value::Null),
            "tier": p.as_ref().map(|p| p["tier"].clone()).unwrap_or(Value::Null), "until": p.as_ref().map(|p| p["until"].clone()).unwrap_or(Value::Null),
            "skipped": false })
}

pub(crate) async fn call(base: &str, path: &str, body: Value) -> Result<(u16, Value), String> {
    let mut c = reqwest::Client::builder().timeout(Duration::from_secs(20));
    // 本机的登录服务（wrangler dev 测试）不走系统代理：采集开着时系统代理指向囤囤鼠自己，到不了 127.0.0.1 上的别的端口
    if base.contains("://127.0.0.1") || base.contains("://localhost") {
        c = c.no_proxy();
    }
    let c = c.build().map_err(|e| e.to_string())?;
    let r = c.post(format!("{base}{path}")).header("content-type", "application/json").body(body.to_string()).send().await
        .map_err(|e| format!("无法连接登录服务（{}）：{e}", crate::service::host()))?;
    let s = r.status().as_u16();
    let t = r.text().await.map_err(|e| e.to_string())?;
    Ok((s, serde_json::from_str(&t).unwrap_or_else(|_| json!({ "error": format!("登录服务回了 HTTP {s}") }))))
}

pub(crate) fn fail(v: &Value, fallback: &str) -> String {
    v["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(fallback).to_string()
}

/// 要验证码：consent = 单独同意账号信息存放在境外服务器（个保法第 39 条），不勾不发
pub async fn request_code(app: &Shared, email: &str, consent: bool) -> Result<Value, String> {
    let (b, lang) = {
        let db = app.db();
        (base(&db), store::setting(&db, "ui_lang", "zh"))
    };
    let (s, v) = call(&b, "/api/v1/auth/code", json!({ "email": email, "consent": consent, "lang": lang })).await?;
    if s != 200 {
        return Err(fail(&v, "验证码获取失败，稍后重试"));
    }
    Ok(v)
}

/// 填验证码登录：授权先验过再存；新邮箱第一次验证通过就算注册
pub async fn verify(app: &Shared, email: &str, code: &str) -> Result<Value, String> {
    let scope=crate::enterprise::namespace::write_lease().await;
    let (b, lang, install) = tokio::task::block_in_place(||{
        let db = app.db();
        (base(&db), store::setting(&db, "ui_lang", "zh"), crate::feedback::install_id(&db))
    });
    let (s, v) = call(&b, "/api/v1/auth/verify", json!({ "email": email, "code": code.trim(), "install_id": install, "version": env!("CARGO_PKG_VERSION"), "lang": lang })).await?;
    if s != 200 {
        return Err(fail(&v, "登录失败，稍后重试"));
    }
    let token = v["token"].as_str().filter(|s|!s.is_empty()&&s.len()<=4096).ok_or("登录服务回的内容不对")?;
    let payload=check(&v["license"], &install, now(), &hex::decode(PUBLIC_KEY).unwrap_or_default()).ok_or("登录服务返回的授权未通过验签")?;
    let target=crate::enterprise::namespace::Target::public(&b,public_uid(&payload)?)?;
    let result=tokio::task::block_in_place(||persist_account(app,&json!({"email":v["email"],"license":v["license"]}),Some(token),&target,&scope,&SystemToken));
    if result.is_err(){let _=call(&b,"/api/v1/auth/logout",json!({"token":token})).await;}
    result
}

fn public_uid(payload:&Value)->Result<i64,String> {payload["uid"].as_i64().filter(|uid|*uid>0&&*uid<=9007199254740991).ok_or_else(||"登录身份编号不正确".into())}
fn persist_account(app:&Shared,record:&Value,next:Option<&str>,target:&crate::enterprise::namespace::Target,scope:&crate::enterprise::namespace::WriteLease,vault:&dyn TokenVault)->Result<Value,String> {
    let previous=vault.read()?;vault.write(next)?;
    let result:Result<Value,String>=(||{
        let db=app.db();let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
        store::set_setting(&tx,"account",&record.to_string()).map_err(|e|e.to_string())?;
        if next.is_some(){dismiss(&tx);}
        crate::enterprise::namespace::reconcile_public_in(&tx,target,scope)?;
        tx.commit().map_err(|e|e.to_string())?;crate::enterprise::lifecycle::wake();Ok(status(&db))
    })();
    if result.is_err()&&vault.write(previous.as_deref()).is_err(){return Err("账号未保存，系统登录凭据恢复失败，请重新登录".into())}
    result
}
/// Runs before any background task or the HTTP listener starts. It never waits on an
/// async lock from a blocking thread; an unexpected existing user makes startup fail closed.
pub(crate) fn initialize_team_namespace(app:&Shared)->Result<(),String> {
    tokio::task::block_in_place(||{
        let scope=crate::enterprise::namespace::startup_lease()?;let db=app.db();
        restore_public_namespace(&db,load(&db).as_ref(),&scope)
    })
}
/// `identity` was verified by load; it is not an HTTP-supplied identity. An enterprise
/// selection is independent of the public account's endpoint and account state.
fn restore_public_namespace(db:&Connection,identity:Option<&Value>,scope:&crate::enterprise::namespace::WriteLease)->Result<(),String> {
    let kind:String=db.query_row("SELECT n.kind FROM team_namespace_active a JOIN team_namespaces n ON n.id=a.namespace_id WHERE a.id=1",[],|r|r.get(0)).map_err(|e|e.to_string())?;
    if kind=="enterprise"{return Ok(())}
    let target=match identity{Some(payload)=>crate::enterprise::namespace::Target::public(&base(db),public_uid(payload)?)?,None=>crate::enterprise::namespace::Target::signed_out()};
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    crate::enterprise::namespace::reconcile_public_in(&tx,&target,scope)?;tx.commit().map_err(|e|e.to_string())
}

/// 换一张新授权（每天一次）。服务端说登录已失效（退出、注销、别的安装）就清掉本机的
pub async fn renew(app: &Shared) -> Result<(), String> {
    let scope=crate::enterprise::namespace::write_lease().await;
    let Some(tok)=tokio::task::block_in_place(read_token)? else{return Ok(())};
    let (b, install,old_uid) = tokio::task::block_in_place(||{
        let db = app.db();
        let install=crate::feedback::install_id(&db);
        let old_uid=check(&saved(&db)["license"],&install,0,&hex::decode(PUBLIC_KEY).unwrap_or_default()).and_then(|p|p["uid"].as_i64());
        (base(&db),install,old_uid)
    });
    let (s, v) = call(&b, "/api/v1/license", json!({ "token": tok, "install_id": install, "version": env!("CARGO_PKG_VERSION") })).await?;
    if s == 401 {
        return tokio::task::block_in_place(||persist_account(app,&json!({}),None,&crate::enterprise::namespace::Target::signed_out(),&scope,&SystemToken)).map(|_|());
    }
    if s != 200 || check(&v["license"], &install, now(), &hex::decode(PUBLIC_KEY).unwrap_or_default()).is_none() {
        return Err(fail(&v, "授权更新失败"));
    }
    let payload=check(&v["license"],&install,now(),&hex::decode(PUBLIC_KEY).unwrap_or_default()).ok_or("授权更新失败")?;
    let uid=public_uid(&payload)?;if old_uid.is_some_and(|old|old!=uid){return Err("续约返回了另一账号，原身份未改变".into())}
    let target=crate::enterprise::namespace::Target::public(&b,uid)?;
    tokio::task::block_in_place(||persist_account(app,&json!({"email":v["email"],"license":v["license"]}),Some(&tok),&target,&scope,&SystemToken)).map(|_|())
}

/// 退出登录：服务端删掉这台的登录；连不上也先清本机的（凭证在服务端留着无害，下次换授权就失效）
pub async fn logout(app: &Shared) -> Result<Value, String> {
    let scope=crate::enterprise::namespace::write_lease().await;
    if let Some(tok) = tokio::task::block_in_place(read_token)? {
        let b = tokio::task::block_in_place(||base(&app.db()));
        let _ = call(&b, "/api/v1/auth/logout", json!({ "token": tok })).await;
    }
    tokio::task::block_in_place(||persist_account(app,&json!({}),None,&crate::enterprise::namespace::Target::signed_out(),&scope,&SystemToken))
}

/// 注销账号：服务端删掉账号和它的全部登录；必须服务端删成了才算
pub async fn delete(app: &Shared) -> Result<Value, String> {
    let scope=crate::enterprise::namespace::write_lease().await;
    let tok = tokio::task::block_in_place(read_token)?.ok_or("未登录")?;
    let b = tokio::task::block_in_place(||base(&app.db()));
    let (s, v) = call(&b, "/api/v1/account/delete", json!({ "token": tok })).await?;
    if s != 200 {
        return Err(fail(&v, "注销失败，稍后重试"));
    }
    tokio::task::block_in_place(||persist_account(app,&json!({}),None,&crate::enterprise::namespace::Target::signed_out(),&scope,&SystemToken))
}

/// 后台：启动时验一次本机授权；之后每 6 小时看一次，签发满一天就换一张（断网换不成不要紧，授权 7 天内都有效）
pub async fn run(app: Shared) {
    let _ = store::with_db(&app, |db| load(db)).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        let iat = store::with_db(&app, |db| saved(db)["license"]["payload"].as_str().and_then(|p| serde_json::from_str::<Value>(p).ok()).and_then(|p| p["iat"].as_i64()).unwrap_or(0)).await;
        if token().is_some() && now() - iat >= 86400 {
            if let Err(e) = renew(&app).await {
                crate::elog!("[nuttle] 授权更新失败（{e}），授权到期前还能用");
            }
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

#[cfg(test)]
#[path="account_scope_tests.rs"]
mod scope_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// TC-AC-01：授权验签——对的能过；改了内容、换了安装、过了期、换了公钥都不过
    #[test]
    fn license_check() {
        let rng = ring::rand::SystemRandom::new();
        let kp = Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&rng).unwrap().as_ref()).unwrap();
        let sign = |payload: &str| json!({ "payload": payload, "sig": base64::engine::general_purpose::STANDARD.encode(kp.sign(payload.as_bytes()).as_ref()) });
        let pub_key = kp.public_key().as_ref();
        let payload = json!({ "v": 1, "uid": 1, "email": "a@b.co", "install": "aa", "tier": "promo", "until": null, "exp": 2000, "iat": 1000 }).to_string();
        let lic = sign(&payload);
        assert_eq!(check(&lic, "aa", 1500, pub_key).unwrap()["tier"], "promo");
        let mut bad = lic.clone();
        bad["payload"] = json!(payload.replace("promo", "pro00"));
        assert!(check(&bad, "aa", 1500, pub_key).is_none(), "改了内容");
        assert!(check(&lic, "bb", 1500, pub_key).is_none(), "拷到别的安装");
        assert!(check(&lic, "aa", 2000, pub_key).is_none(), "过期");
        assert!(check(&lic, "aa", 1500, &hex::decode(PUBLIC_KEY).unwrap()).is_none(), "不是官网的私钥签的");
        assert!(check(&json!({}), "aa", 1500, pub_key).is_none());
    }

    /// 没登录：本机没有授权时 load 为空、active 为假；status 写着跳过过
    #[test]
    fn status_without_login() {
        let dir = std::env::temp_dir().join(format!("nuttle-account-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let _rm = store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        store::set_setting(&db, "account", &json!({ "email": "a@b.co", "license": { "payload": "{}", "sig": "AA==" } }).to_string()).unwrap();
        assert!(load(&db).is_none() && !active(), "签名不对按没登录");
        assert_eq!(status(&db)["signed_in"], false);
    }
}
