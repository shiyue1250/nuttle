//! Browser authentication is a temporary flow, never an activated desktop session.
use std::sync::{Arc,Mutex,Weak};
use serde_json::{json,Value};
use crate::store::{self,App,Shared};
use super::{identity::{self,VerifiedIdentity},namespace::{self,Stamp},session::{self,Secrets},transport::{self,Failure,Result}};

static SERIAL:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
static FLOWS:Mutex<Vec<Flow>>=Mutex::new(Vec::new());
#[derive(Clone)]
struct Flow {
    handle:String,owner:Weak<App>,address:String,instance:String,pin:String,install:String,
    stamp:Stamp,id:String,secret:String,expires:i64,email:bool,saml:bool,preview:Option<VerifiedIdentity>,
}
fn failed(e:impl std::fmt::Display)->Failure{Failure::at(500,e.to_string())}
fn owned(flow:&Flow,app:&Shared)->bool{flow.owner.upgrade().is_some_and(|owner|Arc::ptr_eq(&owner,app))}
fn get(app:&Shared,body:&Value)->Result<Flow>{
    let handle=body["handle"].as_str().filter(|s|session::valid_token(s)).ok_or_else(||Failure::at(400,"登录请求编号不正确"))?;
    FLOWS.lock().map_err(failed)?.iter().find(|f|f.handle==handle&&owned(f,app)).cloned().ok_or_else(||Failure::at(404,"登录请求已结束，请重新登录"))
}
fn remove(handle:&str)->Result<()>{FLOWS.lock().map_err(failed)?.retain(|f|f.handle!=handle);Ok(())}
fn check(app:&Shared,stamp:&Stamp,flow:Option<&Flow>)->Result<()>{
    tokio::task::block_in_place(||{let db=app.db();stamp.check(&db).map_err(|e|Failure::at(409,e))?;
        if let Some(flow)=flow{flow.stamp.check(&db).map_err(|e|Failure::at(409,e))?;if flow.expires<=store::now(){return Err(Failure::at(401,"登录请求已过期，请重新登录"))}}Ok(())})
}
async fn post(flow:&Flow,path:&str,extra:Value)->Result<Value>{
    pin(flow).await?;
    let mut body=json!({"flow_id":flow.id,"poll_secret":flow.secret,"install_id":flow.install});
    if let Some(extra)=extra.as_object(){body.as_object_mut().unwrap().extend(extra.clone());}
    let path=if flow.email{path.replace("/sso/","/email/")}else if flow.saml{path.replace("/sso/","/saml/")}else{path.to_owned()};let(status,reply)=transport::request(&flow.address,reqwest::Method::POST,&path,None,Some(body),65536).await?;
    transport::success(status,reply)
}
async fn cancel(flow:&Flow){let _=post(flow,"/enterprise/v1/sso/cancel",json!({})).await;}
async fn logout(flow:&Flow,token:&str){if pin(flow).await.is_ok(){let _=transport::request(&flow.address,reqwest::Method::POST,"/enterprise/v1/logout",Some(token),None,65536).await;}}
async fn pin(flow:&Flow)->Result<Value>{
    let value=session::probe(&flow.address).await?;
    if value["instance_id"]!=flow.instance||value["server_public_key"]!=flow.pin{return Err(Failure::at(409,"企业实例或公钥已改变，请重新核对"))}Ok(value)
}
fn authorization_url(value:&str,address:&str)->Result<()> {
    let url=reqwest::Url::parse(value).map_err(|_|Failure::at(502,"统一登录地址不正确"))?;
    let local=|u:&reqwest::Url|u.host_str().is_some_and(|h|h=="localhost"||h.trim_matches(['[',']']).parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback()));
    let base=reqwest::Url::parse(address).map_err(failed)?;
    let authority=value.split_once("://").map(|(_,s)|s.split('/').next().unwrap_or("")).unwrap_or("");
    if value.len()>8192||url.host_str().is_none()||!url.username().is_empty()||url.password().is_some()||authority.contains('@')||url.fragment().is_some()
        ||!(url.scheme()=="https"||url.scheme()=="http"&&base.scheme()=="http"&&local(&base)&&local(&url)){
        return Err(Failure::at(502,"统一登录需使用HTTPS地址或本机测试地址"))
    }Ok(())
}
fn safe(identity:&VerifiedIdentity)->Value{json!({"uid":identity.user_id,"email":identity.email,"role":identity.role,"license_status":identity.license_status})}

pub(super) async fn act(app:&Shared,body:&Value,stamp:&Stamp,secrets:Arc<dyn Secrets>)->Result<Value>{
    let requested=body["action"].as_str().unwrap_or("");let email=requested.starts_with("email_");let saml=requested.starts_with("saml_");let normalized=if email{requested.replacen("email_","sso_",1)}else if saml{requested.replacen("saml_","sso_",1)}else{requested.to_owned()};let action=normalized.as_str();
    if action=="sso_cancel"{let _serial=SERIAL.lock().await;let flow=get(app,body)?;if flow.email!=email||flow.saml!=saml{return Err(Failure::at(400,"登录方式与当前请求不符"))}remove(&flow.handle)?;cancel(&flow).await;return Ok(json!({"ok":true}))}
    if action=="sso_confirm"{return confirm(app,body,stamp,secrets).await}
    let _lease=namespace::read_lease().await;
    let _serial=SERIAL.lock().await;
    check(app,stamp,None)?;
    if action=="sso_start"{
        let address=identity::endpoint(body["address"].as_str().unwrap_or("")).map_err(|e|Failure::at(400,e))?;
        let mut flow=Flow{handle:hex::encode(crate::carry::random::<32>()),owner:Arc::downgrade(app),address,
            instance:body["instance"].as_str().unwrap_or("").into(),pin:body["pin"].as_str().unwrap_or("").to_ascii_lowercase(),
            install:tokio::task::block_in_place(||crate::feedback::install_id(&app.db())),stamp:stamp.clone(),id:String::new(),secret:String::new(),expires:0,email,saml,preview:None};
        let probe=pin(&flow).await?;
        if probe["sso_preview"]!=true||email&&probe["email_login_version"]!=1||saml&&probe["saml_version"]!=1||!probe["login_methods"].as_array().is_some_and(|a|a.iter().any(|m|m==if email{"email"}else if saml{"saml"}else{"oidc"})){return Err(Failure::at(503,"此企业服务尚未支持桌面统一登录"))}
        let old={let mut flows=FLOWS.lock().map_err(failed)?;let old=flows.iter().filter(|f|owned(f,app)||f.owner.strong_count()==0||f.expires<=store::now()).cloned().collect::<Vec<_>>();flows.retain(|f|!old.iter().any(|o|o.handle==f.handle));if flows.len()>=16{return Err(Failure::at(429,"等待登录的请求过多，请稍后重试"))}old};
        for old in old{cancel(&old).await;}
        let mut start=json!({"install_id":flow.install,"version":env!("CARGO_PKG_VERSION")});if email{let address=body["email"].as_str().filter(|v|v.len()<=254&&!v.contains(['\r','\n'])).ok_or_else(||Failure::at(400,"工作邮箱不正确"))?;start["email"]=json!(address);}let(status,reply)=transport::request(&flow.address,reqwest::Method::POST,if email{"/enterprise/v1/email/begin"}else if saml{"/enterprise/v1/saml/begin"}else{"/enterprise/v1/sso/begin"},None,Some(start),16384).await?;
        let reply=transport::success(status,reply)?;
        flow.id=reply["flow_id"].as_str().unwrap_or("").into();flow.secret=reply["poll_secret"].as_str().unwrap_or("").into();flow.expires=reply["expires"].as_i64().unwrap_or(0);
        let result=(||{if !session::valid_token(&flow.id)||!session::valid_token(&flow.secret)||flow.expires<=store::now()||flow.expires>store::now()+610{return Err(Failure::at(502,"统一登录请求不正确"))}
            if email{return Ok(())}let url=reply["authorization_url"].as_str().ok_or_else(||Failure::at(502,"统一登录地址缺失"))?;
            authorization_url(url,&flow.address)?;
            tokio::task::block_in_place(||crate::api::open_url(url)).map_err(|_|Failure::at(500,"无法打开系统浏览器，请重试"))?;Ok(())})();
        if let Err(error)=result{cancel(&flow).await;return Err(error)}
        let result=json!({"handle":flow.handle,"expires":flow.expires,"status":"pending"});
        FLOWS.lock().map_err(failed)?.push(flow);return Ok(result)
    }
    if !matches!(action,"sso_poll"|"sso_verify"){return Err(Failure::at(400,"不认识的统一登录操作"))}
    let mut flow=get(app,body)?;
    if let Err(error)=check(app,stamp,Some(&flow)){remove(&flow.handle)?;cancel(&flow).await;return Err(error)}
    if flow.email!=email||flow.saml!=saml{return Err(Failure::at(400,"登录方式与当前请求不符"))}if action=="sso_verify"{if !email{return Err(Failure::at(400,"此登录方式不使用邮箱验证码"))}let code=body["code"].as_str().filter(|v|v.len()==8&&v.bytes().all(|b|b.is_ascii_digit())).ok_or_else(||Failure::at(400,"请输入8位验证码"))?;post(&flow,"/enterprise/v1/email/verify",json!({"code":code})).await?;}
    let reply=post(&flow,"/enterprise/v1/sso/result",json!({"preview":true})).await?;
    if let Some(token)=reply["token"].as_str(){if session::valid_token(token){logout(&flow,token).await;}remove(&flow.handle)?;cancel(&flow).await;return Err(Failure::at(502,"企业服务不支持安全身份预览，请升级服务"))}
    match reply["status"].as_str(){
        Some("pending")=>Ok(json!({"status":"pending","expires":flow.expires})),
        Some("ready")=>{
            let verified=match identity::verify_session(&reply,&flow.address,&flow.instance,&flow.pin,&flow.install,None,store::now()){
                Ok(identity)=>identity,Err(error)=>{remove(&flow.handle)?;cancel(&flow).await;return Err(Failure::at(401,error))}
            };
            let result=json!({"status":"ready","identity":safe(&verified),"expires":flow.expires});flow.preview=Some(verified);
            let mut flows=FLOWS.lock().map_err(failed)?;let slot=flows.iter_mut().find(|f|f.handle==flow.handle).ok_or_else(||Failure::at(404,"登录请求已结束"))?;*slot=flow;Ok(result)
        },
        _=>{remove(&flow.handle)?;cancel(&flow).await;Err(Failure::at(401,"统一登录未完成，请重新登录"))}
    }
}
async fn confirm(app:&Shared,body:&Value,stamp:&Stamp,secrets:Arc<dyn Secrets>)->Result<Value>{
    let lease=namespace::write_lease().await;let _serial=SERIAL.lock().await;
    let flow=get(app,body)?;
    if let Err(error)=check(app,stamp,Some(&flow)){remove(&flow.handle)?;cancel(&flow).await;return Err(error)}
    if flow.email!=body["action"].as_str().unwrap_or("").starts_with("email_")||flow.saml!=body["action"].as_str().unwrap_or("").starts_with("saml_"){return Err(Failure::at(400,"登录方式与当前请求不符"))}let preview=flow.preview.as_ref().ok_or_else(||Failure::at(409,"请先预览登录账号"))?;
    pin(&flow).await?;
    let reply=match post(&flow,"/enterprise/v1/sso/result",json!({"expected_user":preview.user_id,"expected_email":preview.email,"expected_role":preview.role})).await{
        Ok(reply)=>reply,Err(error)=>{if error.status==409{if let Some(f)=FLOWS.lock().map_err(failed)?.iter_mut().find(|f|f.handle==flow.handle){f.preview=None;}}return Err(error)}
    };
    remove(&flow.handle)?;
    let token=reply["token"].as_str().filter(|t|session::valid_token(t)).ok_or_else(||Failure::at(502,"企业登录凭证不正确"))?;
    let result=(||{
        let verified=identity::verify_session(&reply,&flow.address,&flow.instance,&flow.pin,&flow.install,Some(&preview.email),store::now()).map_err(|e|Failure::at(401,e))?;
        if verified.user_id!=preview.user_id||verified.role!=preview.role{return Err(Failure::at(409,"登录账号或角色已改变，请重新登录"))}
        let epoch=tokio::task::block_in_place(||session::commit(app,&verified,token,secrets.as_ref(),&lease))?;
        Ok(json!({"status":"connected","namespace":verified.namespace,"epoch":epoch,"identity":safe(&verified)}))
    })();
    if result.is_err(){logout(&flow,token).await;}else{crate::team::wake();super::lifecycle::wake();}result
}

pub(crate) async fn run(app:Shared){
    loop{
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        sweep(&app).await;
    }
}
async fn sweep(app:&Shared){
    let _serial=SERIAL.lock().await;
    let active=tokio::task::block_in_place(||namespace::active(&app.db()));
    let stale={let Ok(mut flows)=FLOWS.lock() else{return};let stale=flows.iter().filter(|f|f.expires<=store::now()||f.owner.strong_count()==0||owned(f,app)&&active.as_ref().map_or(true,|(ns,epoch)|ns!=&f.stamp.namespace||epoch!=&f.stamp.epoch)).cloned().collect::<Vec<_>>();flows.retain(|f|!stale.iter().any(|s|s.handle==f.handle));stale};
    for flow in stale{cancel(&flow).await;}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn browser_urls_reject_unsafe_targets(){
        for url in ["javascript:alert(1)","file:///c:/secret","http://idp.example/authorize","https://user@idp.example/a","https://idp.example/a#state","https://@idp.example/a"]{assert!(authorization_url(url,"https://enterprise.example").is_err(),"{url}");}
        assert!(authorization_url("https://idp.example/authorize?state=opaque","https://enterprise.example").is_ok());
        assert!(authorization_url("http://127.0.0.1:3456/a","http://localhost:8789").is_ok());
        assert!(authorization_url("http://127.0.0.1:3456/a","https://enterprise.example").is_err());
    }
}
