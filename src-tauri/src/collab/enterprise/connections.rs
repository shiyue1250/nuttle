//! Local enterprise connection management. Tokens and signed envelopes never enter views.
use std::sync::Arc;
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use crate::store::{self,Shared};
use super::{identity,namespace::{self,Stamp},session::{self,Keyring,Secrets},transport::{self,Failure,Result}};

fn failed(error:impl std::fmt::Display)->Failure{Failure::at(500,error.to_string())}
pub(crate) fn view(db:&Connection)->Result<Value>{
    let(ns,epoch)=namespace::active(db).map_err(failed)?;
    let rows=store::rows(db,"SELECT namespace_id,endpoint,instance_id,user_id,email,role,server_pub,auth_state,updated FROM enterprise_connections ORDER BY updated DESC,namespace_id",[]).map_err(failed)?;
    let connections=rows.into_iter().map(|row|{
        let mut row=Value::Object(row);let id=row["namespace_id"].as_str().unwrap_or("").to_owned();
        let verified=session::saved_identity(db,&id,false).ok().map(|v|v.0);
        row["selected"]=json!(id==ns);row["license_status"]=json!(verified.as_ref().map(|v|v.license_status).unwrap_or("unknown"));
        row["needs_renewal"]=json!(row["auth_state"]=="active"&&verified.is_none());row
    }).collect::<Vec<_>>();
    let public=crate::account::load(db);
    Ok(json!({"namespace":ns,"epoch":epoch,"connections":connections,"public":{"signed_in":public.is_some(),"email":public.as_ref().and_then(|v|v["email"].as_str())}}))
}
pub(crate) async fn act(app:&Shared,body:&Value,stamp:Option<&Stamp>)->Result<Value>{
    act_with(app,body,stamp,Arc::new(Keyring)).await
}
pub(super) async fn act_with(app:&Shared,body:&Value,stamp:Option<&Stamp>,secrets:Arc<dyn Secrets>)->Result<Value>{
    let action=body["action"].as_str().unwrap_or("");
    if action=="probe"{return session::probe(body["address"].as_str().unwrap_or("")).await}
    let stamp=stamp.ok_or_else(||Failure::at(409,"团队页面身份缺失，请刷新"))?;
    if matches!(action,"sso_start"|"sso_poll"|"sso_confirm"|"sso_cancel"|"email_start"|"email_verify"|"email_poll"|"email_confirm"|"email_cancel"|"saml_start"|"saml_poll"|"saml_confirm"|"saml_cancel"){return super::sso::act(app,body,stamp,secrets).await}
    if matches!(action,"identity_info"|"identity_save"|"identity_link"|"saml_info"|"saml_save"|"saml_link"){return identity_action(app,body,stamp,secrets).await}
    if action=="login"{
        return session::connect_checked(app,body["address"].as_str().unwrap_or(""),body["instance"].as_str().unwrap_or(""),body["pin"].as_str().unwrap_or(""),body["email"].as_str().unwrap_or(""),body["password"].as_str().unwrap_or(""),secrets.as_ref(),Some(stamp)).await
    }
    if !matches!(action,"public"|"select"|"disconnect"){return Err(Failure::at(400,"不认识的企业连接操作"))}
    let lease=namespace::write_lease().await;
    tokio::task::block_in_place(||stamp.check(&app.db())).map_err(|e|Failure::at(409,e))?;
    if action=="public"{
        tokio::task::block_in_place(||->Result<()>{
            let db=app.db();let target=match crate::account::load(&db){Some(p)=>namespace::Target::public(&crate::account::base(&db),p["uid"].as_i64().unwrap_or(0)).map_err(failed)?,None=>namespace::Target::signed_out()};
            let tx=db.unchecked_transaction().map_err(failed)?;namespace::select_public_in(&tx,&target,&lease).map_err(failed)?;tx.commit().map_err(failed)
        })?;
    }else{
        let ns=body["namespace"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))).ok_or_else(||Failure::at(400,"企业连接编号不正确"))?;
        let (version,install)=tokio::task::block_in_place(||->Result<(String,String)>{
            let db=app.db();let version=db.query_row("SELECT session_version FROM enterprise_connections WHERE namespace_id=?1",[ns],|r|r.get::<_,String>(0)).optional().map_err(failed)?.ok_or_else(||Failure::at(404,"没有这个企业连接"))?;
            Ok((version,crate::feedback::install_id(&db)))
        })?;
        let token_name=session::key(&install,ns,"token")?;
        if action=="disconnect"{
            let token=tokio::task::block_in_place(||secrets.read(&token_name)).ok().flatten();
            let (address,instance,pin)=tokio::task::block_in_place(||app.db().query_row("SELECT endpoint,instance_id,server_pub FROM enterprise_connections WHERE namespace_id=?1",[ns],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))).map_err(failed)?;
            let scope=super::lifecycle::Snapshot::saved(app,ns.into(),version,stamp.epoch,install,secrets);
            super::lifecycle::invalidate_under_lease(&scope,&lease,true).await?;
            // Locally invalid before attempting remote logout. A network failure cannot
            // reactivate this connection; report whether remote logout was confirmed.
            let remote=match token{Some(token) if session::probe_pinned(&address,&instance,&pin).await.is_ok()=>transport::request(&address,reqwest::Method::POST,"/enterprise/v1/logout",Some(&token),None,65536).await.is_ok_and(|(s,_)|matches!(s,200|401)),_=>false};
            crate::team::wake();super::lifecycle::wake();
            let mut result=tokio::task::block_in_place(||view(&app.db()))?;result["remote_logout"]=json!(remote);return Ok(result)
        }
        let old=tokio::task::block_in_place(||session::saved_identity(&app.db(),ns,true))?.0;
        session::probe_pinned(&old.endpoint,&old.instance_id,&old.server_pub).await?;
        let token=tokio::task::block_in_place(||secrets.read(&token_name)).map_err(failed)?.filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or_else(||Failure::at(401,"企业登录凭证缺失，请重新连接"))?;
        let scope=super::lifecycle::Snapshot::saved(app,ns.into(),version.clone(),stamp.epoch,install.clone(),secrets);
        super::lifecycle::register(&old.endpoint,&token,&scope);
        let(status,reply)=transport::request(&old.endpoint,reqwest::Method::GET,"/enterprise/v1/me",Some(&token),None,65536).await?;
        let reply=transport::success(status,reply)?;
        let verified=identity::verify_session(&reply,&old.endpoint,&old.instance_id,&old.server_pub,&install,Some(&old.email),store::now()).map_err(|e|Failure::at(401,e))?;
        if verified.namespace!=ns||verified.user_id!=old.user_id{return Err(Failure::at(401,"企业服务返回了另一身份，未切换"))}
        tokio::task::block_in_place(||->Result<()>{
            let db=app.db();let tx=db.unchecked_transaction().map_err(failed)?;
            let updated=tx.execute("UPDATE enterprise_connections SET credential=?3,license=?4,role=?5,email=?6,updated=?7 WHERE namespace_id=?1 AND session_version=?2 AND auth_state='active'",params![ns,version,verified.credential.to_string(),(!verified.license.is_null()).then(||verified.license.to_string()),verified.role,verified.email,store::now()]).map_err(failed)?;
            if updated!=1{return Err(Failure::at(409,"企业会话已改变，请重新连接"))}
            namespace::switch_in(&tx,&namespace::Target::enterprise(&verified),&lease).map_err(failed)?;tx.commit().map_err(failed)
        })?;
    }
    crate::team::wake();super::lifecycle::wake();tokio::task::block_in_place(||view(&app.db()))
}

async fn identity_action(app:&Shared,body:&Value,stamp:&Stamp,secrets:Arc<dyn Secrets>)->Result<Value>{
    let _lease=namespace::read_lease().await;
    let identity=tokio::task::block_in_place(||->Result<identity::VerifiedIdentity>{let db=app.db();stamp.check(&db).map_err(|e|Failure::at(409,e))?;
        let identity=session::private_identity(&db)?.ok_or_else(||Failure::at(403,"请先连接企业服务"))?;
        if identity.role!="admin"{return Err(Failure::at(403,"仅企业管理员可以配置统一身份"))}Ok(identity)})?;
    session::probe_pinned(&identity.endpoint,&identity.instance_id,&identity.server_pub).await?;
    let auth=session::Auth::with_owned_secrets(app,secrets)?;
    let action=body["action"].as_str().unwrap_or("");
    let saml=action.starts_with("saml_");
    let config_path=if saml{"/enterprise/v1/identity/saml"}else{"/enterprise/v1/identity"};
    if saml&&session::probe(&auth.base).await?["saml_version"]!=1{return Err(Failure::at(503,"此企业服务尚未支持SAML，请升级私有服务"))}
    if matches!(action,"identity_info"|"saml_info"){
        let page=body.get("page").map(|v|v.as_u64().filter(|n|(1..=1_000_000).contains(n)).ok_or_else(||Failure::at(400,"分页参数不正确"))).transpose()?.unwrap_or(1);
        let size=body.get("size").map(|v|v.as_u64().filter(|n|(1..=200).contains(n)).ok_or_else(||Failure::at(400,"分页参数不正确"))).transpose()?.unwrap_or(20);
        let(status,config)=transport::request(&auth.base,reqwest::Method::GET,config_path,Some(&auth.token),None,65536).await?;
        let config=transport::success(status,config)?;
        let query=vec![("page".into(),page.to_string()),("size".into(),size.to_string())];
        let(status,users)=transport::request_query(&auth.base,reqwest::Method::GET,"/enterprise/v1/users",Some(&auth.token),None,1048576,&query).await?;
        return Ok(json!({"config":config,"users":transport::success(status,users)?}))
    }
    let linking=matches!(action,"identity_link"|"saml_link");
    let keys:&[&str]=if linking{&["confirm","revision","user","subject","request_id"]}else if saml{&["confirm","revision","enabled","idp_issuer","entry_point","entity_id","acs_url","idp_cert","email_attribute","domains","auto_provision","request_id"]}else{&["confirm","revision","enabled","issuer","client_id","client_secret","clear_secret","domains","auto_provision"]};
    if saml&&body.as_object().is_none_or(|o|o.keys().any(|k|k!="action"&&!keys.contains(&k.as_str()))){return Err(Failure::at(400,"SAML设置包含不适用字段"))}
    let mut payload=serde_json::Map::new();for key in keys{if let Some(value)=body.get(*key){payload.insert((*key).into(),value.clone());}}
    let path=if linking{if saml{"/enterprise/v1/identity/saml/link"}else{"/enterprise/v1/identity/link"}}else{config_path};
    let(status,value)=transport::request(&auth.base,reqwest::Method::POST,path,Some(&auth.token),Some(Value::Object(payload)),65536).await?;
    let result=transport::success(status,value);super::lifecycle::wake();result
}
