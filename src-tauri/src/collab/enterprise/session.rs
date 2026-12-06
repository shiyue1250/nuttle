//! Internal connection path. No activation HTTP/UI is exposed until the remaining D2b
//! account, approval, scoped-reference and event consumers are integrated.
use base64::Engine;
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use x25519_dalek::StaticSecret;
use crate::{carry,store::{self,Shared}};
use super::{identity::{self,VerifiedIdentity},namespace,transport::{self,Failure,Result}};

const B64:base64::engine::GeneralPurpose=base64::engine::general_purpose::STANDARD;
static DEVICE_CREATION:std::sync::Mutex<()>=std::sync::Mutex::new(());
pub(super) trait Secrets:Send+Sync {
    fn read(&self,name:&str)->std::result::Result<Option<String>,String>;
    fn write(&self,name:&str,value:Option<&str>)->std::result::Result<(),String>;
}
pub(super) struct Keyring;
impl Secrets for Keyring {
    fn read(&self,name:&str)->std::result::Result<Option<String>,String> {
        let entry=keyring::Entry::new("dev.nuttle.desktop",name).map_err(|_|"无法打开系统凭据管理器")?;
        match entry.get_password(){Ok(value)=>Ok(Some(value)),Err(keyring::Error::NoEntry)=>Ok(None),Err(_)=>Err("无法读取企业系统凭据".into())}
    }
    fn write(&self,name:&str,value:Option<&str>)->std::result::Result<(),String> {
        let entry=keyring::Entry::new("dev.nuttle.desktop",name).map_err(|_|"无法打开系统凭据管理器")?;
        match value {
            Some(value)=>entry.set_password(value).map_err(|_|"无法保存企业系统凭据".into()),
            None=>match entry.delete_credential(){Ok(())|Err(keyring::Error::NoEntry)=>Ok(()),Err(_)=>Err("无法清理企业系统凭据".into())},
        }
    }
}
pub(super) fn key(install:&str,namespace:&str,purpose:&str)->Result<String> {
    if !(4..=64).contains(&install.len())||!install.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'-')
        ||namespace.len()!=64||!namespace.bytes().all(|b|b.is_ascii_hexdigit())||!matches!(purpose,"token"|"device"){
        return Err(Failure::at(400,"企业凭据命名空间不正确"))
    }
    Ok(format!("enterprise:{install}:{namespace}:{purpose}"))
}
fn db_error(error:impl std::fmt::Display)->Failure {Failure::at(500,error.to_string())}
pub(crate) fn is_private(db:&Connection)->bool {
    // Fail closed: a broken namespace registry must not make carry use the official account.
    kind(db).map_or(true,|kind|kind=="enterprise")
}
fn kind(db:&Connection)->Result<String> {
    db.query_row("SELECT n.kind FROM team_namespace_active a JOIN team_namespaces n ON n.id=a.namespace_id WHERE a.id=1",[],|r|r.get(0)).map_err(db_error)
}
pub(crate) fn private_identity(db:&Connection)->Result<Option<VerifiedIdentity>> {
    if kind(db)?!="enterprise" {return Ok(None)}
    let (ns,_) = namespace::active(db).map_err(db_error)?;
    saved_identity(db,&ns,false).map(|(identity,_)|Some(identity))
}
pub(crate) fn validate_realm(db:&Connection)->Result<()> {
    let(ns,_)=namespace::active(db).map_err(db_error)?;
    if kind(db)?=="enterprise"{saved_identity(db,&ns,true)?;return Ok(())}
    let target=match crate::account::load(db){
        Some(payload)=>namespace::Target::public(&crate::account::base(db),payload["uid"].as_i64().unwrap_or(0)).map_err(|e|Failure::at(409,e))?,
        None=>namespace::Target::signed_out(),
    };
    if ns!=target.id(){return Err(Failure::at(409,"团队身份尚未恢复，请重新选择个人或企业服务"))}Ok(())
}
/// Binding-only verification permits renewal after credential expiry, but never grants
/// paid entitlement or serves as the authorization for a team operation.
pub(super) fn saved_identity(db:&Connection,ns:&str,binding_only:bool)->Result<(VerifiedIdentity,String)> {
    let row:Option<(String,String,i64,String,String,String,String,Option<String>,String,String)>=db.query_row(
        "SELECT endpoint,instance_id,user_id,email,role,server_pub,credential,license,auth_state,session_version FROM enterprise_connections WHERE namespace_id=?1",[ns],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?))).optional().map_err(db_error)?;
    let (endpoint,instance,user,email,role,pin,credential,license,state,version)=row.ok_or_else(||Failure::at(401,"企业连接尚未保存，请重新连接"))?;
    if state!="active"{return Err(Failure::at(401,"企业登录已失效，请重新连接"))}
    if !valid_token(&version){return Err(Failure::at(401,"企业会话版本缺失，请重新连接"))}
    let credential:Value=serde_json::from_str(&credential).map_err(|_|Failure::at(401,"企业设备凭据损坏"))?;
    let license:Value=license.map(|s|serde_json::from_str(&s)).transpose().map_err(|_|Failure::at(401,"企业许可证损坏"))?.unwrap_or(Value::Null);
    let install=crate::feedback::install_id(db);
    let reply=json!({"server_public_key":pin,"credential":credential,"license":license,"identity":{"realm":instance,"uid":user,"email":email,"role":role,"install":install}});
    let at=if binding_only {credential["payload"].as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).and_then(|p|p["iat"].as_i64()).ok_or_else(||Failure::at(401,"企业设备凭据时间不正确"))?}else{store::now()};
    let mut verified=identity::verify_session(&reply,&endpoint,&instance,&pin,&install,Some(&email),at).map_err(|e|Failure::at(401,e))?;
    if verified.namespace!=ns{return Err(Failure::at(401,"企业缓存与身份不一致"))}
    if binding_only{verified.entitled_until=0;}
    Ok((verified,version))
}
#[derive(Clone)]
pub(crate) struct Auth {pub base:String,pub token:String,pub user:i64,pub namespace:String,pub(super) scope:Option<super::lifecycle::Snapshot>}
impl Auth {
    /// Caller holds a namespace read lease until all network and cache work is complete.
    pub(crate) fn load(app:&Shared)->Result<Self> {Self::with_owned_secrets(app,std::sync::Arc::new(Keyring))}
    pub(super) fn with_owned_secrets(app:&Shared,secrets:std::sync::Arc<dyn Secrets>)->Result<Self> {
        Self::read_auth(app,secrets.as_ref(),Some(secrets.clone()))
    }
    fn read_auth(app:&Shared,secrets:&dyn Secrets,cleanup:Option<std::sync::Arc<dyn Secrets>>)->Result<Self> {
        tokio::task::block_in_place(||{
            let (private,public,ns,version,epoch)={let db=app.reader().map_err(db_error)?;validate_realm(&db)?;let private=private_identity(&db)?;
                let public=if private.is_none(){crate::account::load(&db).map(|p|(crate::account::base(&db),p["uid"].as_i64().unwrap_or(0)))}else{None};
                let (ns,epoch)=namespace::active(&db).map_err(db_error)?;
                let version=if private.is_some(){db.query_row("SELECT session_version FROM enterprise_connections WHERE namespace_id=?1",[&ns],|r|r.get::<_,String>(0)).map_err(db_error)?}else{String::new()};
                (private,public,ns,version,epoch)};
            if let Some(identity)=private {
                let token=secrets.read(&key(&identity.install,&ns,"token")?).map_err(db_error)?.filter(|t|valid_token(t)).ok_or_else(||Failure::at(401,"企业登录凭证缺失，请重新连接"))?;
                let snapshot=super::lifecycle::Snapshot::new(app,&identity,version,epoch,cleanup);
                super::lifecycle::register(&identity.endpoint,&token,&snapshot);
                return Ok(Self{base:identity.endpoint,token,user:identity.user_id,namespace:ns,scope:Some(snapshot)})
            }
            let (base,user)=public.filter(|(_,uid)|*uid>0).ok_or_else(||Failure::at(401,"登录后才能使用团队"))?;
            let token=crate::account::token().ok_or_else(||Failure::at(401,"登录后才能使用团队"))?;
            Ok(Self{base,token,user,namespace:ns,scope:None})
        })
    }
}
pub(super) fn valid_token(token:&str)->bool {token.len()==64&&token.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
fn private_device(secrets:&dyn Secrets,install:&str,ns:&str)->Result<StaticSecret> {
    let name=key(install,ns,"device")?;
    let _creation=DEVICE_CREATION.lock().map_err(|_|Failure::at(500,"企业设备钥匙初始化锁不可用"))?;
    if let Some(raw)=secrets.read(&name).map_err(db_error)? {
        let bytes:[u8;32]=B64.decode(raw).ok().and_then(|b|b.try_into().ok()).ok_or_else(||Failure::at(409,"企业设备钥匙损坏，未替换原钥匙"))?;
        return Ok(StaticSecret::from(bytes))
    }
    let bytes=carry::random::<32>();secrets.write(&name,Some(&B64.encode(bytes))).map_err(db_error)?;Ok(StaticSecret::from(bytes))
}
pub(crate) fn device(app:&Shared)->std::result::Result<StaticSecret,String> {
    tokio::task::block_in_place(||{
        let (private,install)={let db=app.reader().map_err(|e|e.to_string())?;(private_identity(&db).map_err(|e|e.message)?,store::setting(&db,"install_id",""))};
        let install=if install.is_empty(){crate::feedback::install_id(&app.db())}else{install};
        match private {Some(identity)=>private_device(&Keyring,&install,&identity.namespace).map_err(|e|e.message),None=>carry::device(&install)}
    })
}
pub(crate) fn signed_in(db:&Connection)->bool {
    match private_identity(db){Ok(Some(_))=>true,Ok(None)=>crate::account::active(),Err(_)=>false}
}

pub(crate) async fn probe(address:&str)->Result<Value> {
    let (status,value)=transport::request(address,reqwest::Method::GET,"/enterprise/v1/deployment",None,None,65536).await?;
    let value=transport::success(status,value)?;
    let instance=value["instance_id"].as_str().unwrap_or("");
    if !super::identity::uuid(instance)||value["server_public_key"].as_str().is_none_or(|s|s.len()!=64||!s.bytes().all(|b|b.is_ascii_hexdigit()))
        ||value["version"].as_str().is_none_or(|s|s.is_empty()||s.len()>40){return Err(Failure::at(502,"企业服务部署信息不正确"))}
    Ok(value)
}
pub(super) async fn probe_pinned(address:&str,instance:&str,pin:&str)->Result<Value> {
    let deployment=probe(address).await?;
    if deployment["instance_id"]!=instance||deployment["server_public_key"]!=pin{return Err(Failure::at(409,"企业实例或公钥已改变，未发送登录凭证"))}
    Ok(deployment)
}
pub(super) async fn connect_checked(app:&Shared,address:&str,instance:&str,pin:&str,email:&str,password:&str,secrets:&dyn Secrets,stamp:Option<&namespace::Stamp>)->Result<Value> {
    let address=identity::endpoint(address).map_err(|e|Failure::at(400,e))?;
    if password.is_empty()||password.chars().count()>256||email.len()>254{return Err(Failure::at(400,"邮箱或密码不正确"))}
    let lease=namespace::write_lease().await;
    if let Some(stamp)=stamp{tokio::task::block_in_place(||stamp.check(&app.db())).map_err(|e|Failure::at(409,e))?;}
    let deployment=probe(&address).await?;
    if deployment["instance_id"]!=instance||deployment["server_public_key"]!=pin.to_ascii_lowercase(){return Err(Failure::at(409,"企业实例或公钥已改变，尚未发送登录信息，请重新核对"))}
    let install=tokio::task::block_in_place(||crate::feedback::install_id(&app.db()));
    let (status,reply)=transport::request(&address,reqwest::Method::POST,"/enterprise/v1/session",None,
        Some(json!({"email":email,"password":password,"install_id":install,"version":env!("CARGO_PKG_VERSION")})),65536).await?;
    let reply=transport::success(status,reply)?;
    let token=reply["token"].as_str().filter(|s|valid_token(s)).ok_or_else(||Failure::at(502,"企业服务返回的登录凭证不正确"))?;
    let result:Result<(i64,String,&'static str)>=(||{
        let verified=identity::verify_session(&reply,&address,instance,pin,&install,Some(email),store::now()).map_err(|e|Failure::at(401,e))?;
        let epoch=tokio::task::block_in_place(||commit(app,&verified,token,secrets,&lease))?;
        Ok((epoch,verified.namespace,verified.license_status))
    })();
    match result {
        Ok((epoch,namespace,license_status))=>{crate::team::wake();super::lifecycle::wake();Ok(json!({"namespace":namespace,"epoch":epoch,"identity":reply["identity"],"license_status":license_status}))}
        Err(error)=>{let _=transport::request(&address,reqwest::Method::POST,"/enterprise/v1/logout",Some(token),None,65536).await;Err(error)}
    }
}
pub(super) fn commit(app:&Shared,verified:&VerifiedIdentity,token:&str,secrets:&dyn Secrets,lease:&namespace::WriteLease)->Result<i64> {
    let name=key(&verified.install,&verified.namespace,"token")?;
    let previous=secrets.read(&name).map_err(db_error)?;
    secrets.write(&name,Some(token)).map_err(db_error)?;
    let result:Result<i64>=(||{
        let db=app.db();let tx=db.unchecked_transaction().map_err(db_error)?;
        tx.execute("INSERT INTO enterprise_connections(namespace_id,endpoint,instance_id,user_id,email,role,server_pub,credential,license,auth_state,updated,session_version)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'active',?10,?11) ON CONFLICT(namespace_id) DO UPDATE SET
            endpoint=excluded.endpoint,instance_id=excluded.instance_id,user_id=excluded.user_id,email=excluded.email,role=excluded.role,server_pub=excluded.server_pub,
            credential=excluded.credential,license=excluded.license,auth_state='active',updated=excluded.updated,session_version=excluded.session_version",
            params![verified.namespace,verified.endpoint,verified.instance_id,verified.user_id,verified.email,verified.role,verified.server_pub,verified.credential.to_string(),
                (!verified.license.is_null()).then(||verified.license.to_string()),store::now(),hex::encode(carry::random::<32>())]).map_err(db_error)?;
        let same=namespace::active(&tx).map_err(db_error)?.0==verified.namespace;
        let epoch=namespace::switch_in(&tx,&namespace::Target::enterprise(verified),lease).map_err(db_error)?;
        let epoch=if same{namespace::advance_epoch(&tx).map_err(db_error)?}else{epoch};
        tx.commit().map_err(db_error)?;Ok(epoch)
    })();
    if result.is_err()&&secrets.write(&name,previous.as_deref()).is_err(){return Err(Failure::at(500,"本机连接未保存，系统凭据回滚失败，请重新连接"))}
    result
}

#[cfg(test)]
mod tests;
