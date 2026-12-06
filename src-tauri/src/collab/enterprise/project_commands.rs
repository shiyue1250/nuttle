//! Confirmed corporate commands survive uncertain network outcomes, never auto-replay.
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use crate::store::{self,Shared};
use super::{identity::VerifiedIdentity,projects,session::Auth,transport::{Failure,Result}};
static SERIAL:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
pub(crate) fn init_schema(db:&Connection)->rusqlite::Result<()> {db.execute_batch(include_str!("project_commands.sql"))}
fn db_error(e:impl std::fmt::Display)->Failure {Failure::at(500,e.to_string())}
fn id(s:&str,len:usize)->bool {s.len()==len&&s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c))}
fn canonical(v:&Value,depth:usize)->Result<String> {
    if depth>32{return Err(Failure::at(400,"项目请求嵌套过深"))}
    match v {
        Value::Array(a)=>Ok(format!("[{}]",a.iter().map(|v|canonical(v,depth+1)).collect::<Result<Vec<_>>>()?.join(","))),
        Value::Object(m)=>{let mut keys=m.keys().collect::<Vec<_>>();keys.sort();Ok(format!("{{{}}}",keys.into_iter().map(|k|Ok(format!("{}:{}",serde_json::to_string(k).unwrap(),canonical(&m[k],depth+1)?))).collect::<Result<Vec<_>>>()?.join(",")))},
        _=>Ok(v.to_string()),
    }
}
pub(super) fn digest(v:&Value)->Result<String>{Ok(hex::encode(Sha256::digest(canonical(v,0)?.as_bytes())))}
pub(crate) fn writable(identity:&VerifiedIdentity)->bool {
    if identity.role=="guest"||identity.license_status!="valid"||identity.entitled_until<=store::now(){return false}
    identity.license["payload"].as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).is_some_and(|p|
        ["team","enterprise"].iter().all(|f|p["features"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(*f)))))
}
pub(crate) fn pending(db:&Connection,namespace:&str)->Value {
    if super::session::private_identity(db).ok().flatten().is_none(){return json!([])}
    let rows=store::rows(db,"SELECT request_id,team_id,object_id,action,state,error,created,updated FROM enterprise_project_pending WHERE namespace_id=?1 AND state IN ('pending','rejected') ORDER BY updated DESC LIMIT 128",[namespace]).unwrap_or_default();json!(rows)
}
pub(crate) fn operations(db:&Connection,namespace:&str)->Value {
    if super::session::private_identity(db).ok().flatten().is_none(){return json!([])}
    json!(store::rows(db,"SELECT request_id,team_id,object_id,action,state,error,created,updated FROM enterprise_project_pending WHERE namespace_id=?1 ORDER BY updated DESC LIMIT 128",[namespace]).unwrap_or_default())
}
fn inspect(db:&Connection,namespace:&str,key:&str)->Result<Value> {
    let result=db.query_row("SELECT team_id,object_id,action,state,receipt,error FROM enterprise_project_pending WHERE namespace_id=?1 AND request_id=?2",params![namespace,key],|r|{
        let receipt:Option<String>=r.get(4)?;Ok(json!({"found":true,"team":r.get::<_,String>(0)?,"id":r.get::<_,Option<String>>(1)?,"action":r.get::<_,String>(2)?,"state":r.get::<_,String>(3)?,"receipt":receipt.and_then(|s|serde_json::from_str::<Value>(&s).ok()),"error":r.get::<_,Option<String>>(5)?}))
    }).optional().map(|r|r.unwrap_or(json!({"found":false}))).map_err(db_error)?;
    if result["state"]=="done" {
        let receipt=&result["receipt"];
        let valid=receipt["ok"]==true&&id(receipt["id"].as_str().unwrap_or(""),24)&&if super::project_transfers::action(result["action"].as_str().unwrap_or("")) {
            id(receipt["transfer"].as_str().unwrap_or(""),24)&&matches!(receipt["state"].as_str(),Some("collecting"|"ready"|"committed"|"rejected"|"cancelled"|"expired"|"stale"))
        }else{receipt["ver"].as_i64().is_some_and(|n|n>0&&n<=9_007_199_254_740_991)};
        if !valid{return Err(Failure::at(500,"本机原回执校验失败，未重新执行"))}
    }
    Ok(result)
}
pub(crate) fn retain_teams(db:&Connection,namespace:&str,teams:&[String])->rusqlite::Result<usize> {
    db.execute("UPDATE enterprise_project_pending SET state='rejected',payload='{}',error='已离开团队，原操作停止发送' WHERE namespace_id=?1 AND state='pending' AND team_id NOT IN (SELECT value FROM json_each(?2))",params![namespace,json!(teams).to_string()])
}
pub(crate) fn known(db:&Connection,namespace:&str,key:&str)->Result<bool> {db.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_project_pending WHERE namespace_id=?1 AND request_id=?2)",params![namespace,key],|r|r.get(0)).map_err(db_error)}
pub(crate) fn retain_objects(db:&Connection,namespace:&str,team:&str,objects:&[String])->rusqlite::Result<usize> {
    db.execute("UPDATE enterprise_project_pending SET state='rejected',payload='{}',error='项目阅读权限已变化，原操作停止发送' WHERE namespace_id=?1 AND team_id=?2 AND state='pending' AND object_id IS NOT NULL AND action!='convert' AND action NOT LIKE 'transfer_%' AND object_id NOT IN (SELECT value FROM json_each(?3))",params![namespace,team,json!(objects).to_string()])
}
struct Stored {intent:String,payload:String,hash:String,state:String,receipt:Option<String>,team:String,action:String,object:Option<String>}
fn load(db:&Connection,ns:&str,key:&str)->Result<Option<Stored>> {
    db.query_row("SELECT intent,payload,payload_hash,state,receipt,team_id,action,object_id FROM enterprise_project_pending WHERE namespace_id=?1 AND request_id=?2",params![ns,key],|r|Ok(Stored{intent:r.get(0)?,payload:r.get(1)?,hash:r.get(2)?,state:r.get(3)?,receipt:r.get(4)?,team:r.get(5)?,action:r.get(6)?,object:r.get(7)?})).optional().map_err(db_error)
}
fn prepare(db:&Connection,user:i64,b:&Value)->Result<Value> {
    let action=b["action"].as_str().unwrap_or("");
    if !["create","convert","edit","item_add","status","assign","hand_back","accept","ack","members","handoff","handoff_accept","handoff_cancel","recover","archive"].contains(&action){return Err(Failure::at(400,"不认识的企业项目操作"))}
    let allowed=["action","team","id","base","item","user","to","name","goal","status","members","kind","title","due","summary","links","request_id","confirm","source_project","access_request_guard"];
    if b.as_object().is_none_or(|m|m.keys().any(|k|!allowed.contains(&k.as_str()))){return Err(Failure::at(400,"项目请求包含不适用字段"))}
    let mut payload=b.clone();payload.as_object_mut().unwrap().remove("source_project");
    if action=="convert" {
        let project=b["source_project"].as_i64().filter(|n|*n>0).ok_or_else(||Failure::at(400,"请选择原个人项目"))?;
        payload["data"]=crate::team::corporate_projection(db,b["team"].as_str().unwrap_or(""),b["id"].as_str().unwrap_or(""),project,user).map_err(|e|Failure::at(409,e))?;
        payload["source_ref"]=json!(format!("project:{project}"));
    }
    if payload.to_string().len()>16*1024*1024{return Err(Failure::at(413,"项目协作内容超过本机提交上限"))}
    Ok(payload)
}
#[cfg(test)]
fn remember(db:&Connection,ns:&str,user:i64,b:&Value,key:&str)->Result<(Option<Value>,Value)> {
    remember_with(db,ns,user,b,key,None)
}
fn remember_with(db:&Connection,ns:&str,user:i64,b:&Value,key:&str,prepared:Option<(Value,String)>)->Result<(Option<Value>,Value)> {
    let retry=b["action"]=="retry";let intent=if retry{String::new()}else{digest(b)?};
    if let Some(saved)=load(db,ns,key)? {
        if !retry&&saved.intent!=intent{return Err(Failure::at(409,"操作编号已用于其它内容"))}
        if saved.state=="done" {return Ok((Some(serde_json::from_str(&saved.receipt.unwrap_or_default()).map_err(db_error)?),json!({"team":saved.team,"action":saved.action})))}
        if saved.state!="pending"{return Err(Failure::at(409,"原操作已结束，请重新读取后确认"))}
        let payload:Value=serde_json::from_str(&saved.payload).map_err(db_error)?;
        if digest(&payload)?!=saved.hash{return Err(Failure::at(500,"本机原操作校验失败，未发送"))}
        return Ok((None,payload))
    }
    if retry{return Err(Failure::at(404,"没有待核对的原操作"))}
    let team=b["team"].as_str().filter(|s|id(s,24)).ok_or_else(||Failure::at(400,"团队编号不正确"))?;
    let (payload,object)=if let Some((payload,root))=prepared{(payload,Some(root))}else{let payload=prepare(db,user,b)?;let object=payload["id"].as_str().map(str::to_owned);(payload,object)};
    if payload.to_string().len()>16*1024*1024{return Err(Failure::at(413,"项目协作内容超过本机提交上限"))}
    let tx=db.unchecked_transaction().map_err(db_error)?;
    let waiting:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_project_pending WHERE namespace_id=?1 AND team_id=?2 AND object_id IS ?3 AND state='pending')",params![ns,team,object],|r|r.get(0)).map_err(db_error)?;
    if waiting{return Err(Failure::at(409,"该项目已有结果待核对的操作，请先用原编号核对"))}
    let count:i64=tx.query_row("SELECT count(*) FROM enterprise_project_pending WHERE namespace_id=?1 AND state='pending'",[ns],|r|r.get(0)).map_err(db_error)?;
    if count>=128{return Err(Failure::at(429,"待核对操作过多，请先处理原操作"))}
    let bytes:i64=tx.query_row("SELECT COALESCE(SUM(LENGTH(CAST(payload AS BLOB))),0) FROM enterprise_project_pending WHERE namespace_id=?1 AND state='pending'",[ns],|r|r.get(0)).map_err(db_error)?;
    if bytes.saturating_add(payload.to_string().len() as i64)>64*1024*1024{return Err(Failure::at(413,"待核对内容过多，请先核对原操作"))}
    tx.execute("INSERT INTO enterprise_project_pending(namespace_id,request_id,team_id,object_id,action,intent,payload,payload_hash,state,created,updated) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'pending',?9,?9)",params![ns,key,team,object,payload["action"].as_str(),intent,payload.to_string(),digest(&payload)?,store::now()]).map_err(db_error)?;
    tx.commit().map_err(db_error)?;Ok((None,payload))
}
async fn send(app:&Shared,auth:&Auth,key:&str,payload:&Value)->Result<Value> {
    let transfer=super::project_transfers::action(payload["action"].as_str().unwrap_or(""));
    let root=if transfer{tokio::task::block_in_place(||load(&app.db(),&auth.namespace,key))?.and_then(|s|s.object)}else{None};
    let reply=projects::request(&auth.base,&auth.token,payload.clone()).await;
    let receipt=match reply {
        Ok(v) if transfer&&super::project_transfers::receipt(payload,root.as_deref(),&v).is_some()=>super::project_transfers::receipt(payload,root.as_deref(),&v).unwrap(),
        Ok(v) if !transfer&&v["ok"]==true&&id(v["id"].as_str().unwrap_or(""),24)&&(payload["action"]=="create"||v["id"]==payload["id"])&&v["ver"].as_i64().is_some_and(|n|n>0&&n<=9_007_199_254_740_991)&&matches!(v["state"].as_str(),Some("active"|"handoff"|"unassigned"|"archived"))=>json!({"ok":true,"id":v["id"],"ver":v["ver"],"state":v["state"],"already_applied":v["already_applied"]==true}),
        result=>{
            let e=result.err().unwrap_or_else(||Failure::at(502,"回执未能核验，操作结果待核对"));
            let rejected=(400..500).contains(&e.status)&&e.status!=429;
            tokio::task::block_in_place(||app.db().execute("UPDATE enterprise_project_pending SET state=?3,payload=CASE WHEN ?4 THEN '{}' ELSE payload END,error=?5,updated=?6 WHERE namespace_id=?1 AND request_id=?2",params![auth.namespace,key,if rejected{"rejected"}else{"pending"},rejected,e.message,store::now()]).map_err(db_error))?;
            return Err(Failure::at(e.status,if rejected{e.message}else{format!("{}；结果待核对，请用原操作重试",e.message)}))
        }
    };
    tokio::task::block_in_place(||{
        let db=app.db();let tx=db.unchecked_transaction().map_err(db_error)?;
        tx.execute("UPDATE enterprise_project_pending SET state='done',object_id=?3,receipt=?4,payload='{}',error=NULL,updated=?5 WHERE namespace_id=?1 AND request_id=?2",params![auth.namespace,key,receipt["id"].as_str(),receipt.to_string(),store::now()]).map_err(db_error)?;
        if payload["action"]=="convert" {crate::team::mark_corporate_conversion(&tx,payload["source_ref"].as_str().unwrap_or(""),payload["team"].as_str().unwrap_or(""),receipt["id"].as_str().unwrap_or("")).map_err(db_error)?;}
        tx.execute("DELETE FROM enterprise_project_pending WHERE namespace_id=?1 AND state!='pending' AND request_id NOT IN (SELECT request_id FROM enterprise_project_pending WHERE namespace_id=?1 AND state!='pending' ORDER BY updated DESC LIMIT 512)",[&auth.namespace]).map_err(db_error)?;
        tx.commit().map_err(db_error)
    })?;Ok(receipt)
}
pub(crate) async fn act(app:&Shared,auth:&Auth,b:&Value)->Result<Value> {
    let _one=SERIAL.lock().await;
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.ok_or_else(||Failure::at(403,"请先连接企业服务"))?;
    if identity.namespace!=auth.namespace{return Err(Failure::at(409,"企业身份已改变，请刷新"))}
    if b["action"]=="inspect" {
        let key=b["request_id"].as_str().filter(|s|id(s,64)).ok_or_else(||Failure::at(400,"需要原操作编号"))?;
        return tokio::task::block_in_place(||{let db=app.db();let mut v=crate::team::view(&db);v["corporate_inspection"]=inspect(&db,&auth.namespace,key)?;Ok(v)})
    }
    let original=if b["action"]=="retry" {
        let key=b["request_id"].as_str().filter(|s|id(s,64)).ok_or_else(||Failure::at(400,"需要原操作编号"))?;
        tokio::task::block_in_place(||load(&app.db(),&auth.namespace,key))?.map(|s|s.action)
    }else{None};
    let action=original.as_deref().unwrap_or_else(||b["action"].as_str().unwrap_or(""));
    let transfer=super::project_transfers::action(action)||matches!(action,"transfer_list"|"transfer_get");
    let supported=if transfer{super::project_transfers::supported(app,auth).await?}else{projects::commands_supported(app,&auth.base).await?};
    if !supported{return Err(Failure::at(503,"企业服务尚未支持此版本项目命令，请升级企业服务"))}
    if matches!(action,"transfer_list"|"transfer_get"){return super::project_transfers::query(app,auth,b).await}
    if b["action"]=="governance" {return projects::request(&auth.base,&auth.token,json!({"action":"governance","team":b["team"],"page":b["page"].as_u64().unwrap_or(1),"size":b["size"].as_u64().unwrap_or(200)})).await}
    if b["confirm"]!=true{return Err(Failure::at(400,"请确认此次企业项目操作"))}
    if !writable(&identity)&&!super::project_transfers::withdraw(action){return Err(Failure::at(403,"当前身份或企业许可只允许阅读"))}
    let key=b["request_id"].as_str().filter(|s|id(s,64)).ok_or_else(||Failure::at(400,"需要唯一操作编号"))?;
    let exists=tokio::task::block_in_place(||known(&app.db(),&auth.namespace,key))?;
    let prepared=if transfer&&!exists&&b["action"]!="retry"{Some(super::project_transfers::prepare(app,auth,b).await?)}else{None};
    let (completed,payload)=tokio::task::block_in_place(||remember_with(&app.db(),&auth.namespace,auth.user,b,key,prepared))?;
    let receipt=if let Some(v)=completed{v}else{send(app,auth,key,&payload).await?};
    let team=if payload.is_null(){b["team"].as_str().map(str::to_owned).unwrap_or_default()}else{payload["team"].as_str().unwrap_or("").to_owned()};
    let mut refresh=if team.is_empty()||payload["action"]=="recover"||transfer&&receipt["state"]!="committed"{Ok(())}else{
        projects::refresh(app,&auth.base,&auth.token,&team).await
    };
    if transfer&&receipt["state"]=="committed"&&refresh.is_ok(){tokio::task::block_in_place(||crate::team::mark_cached_corporate_conversions(&app.db(),&team)).map_err(db_error)?;}
    if transfer&&!team.is_empty(){if let Err(e)=super::project_transfers::refresh_pending(app,auth,&team).await{if refresh.is_ok(){refresh=Err(e);}}}
    tokio::task::block_in_place(||{let mut v=crate::team::view(&app.db());v["corporate_result"]=receipt;v["refresh_error"]=json!(refresh.err().map(|e|e.message));Ok(v)})
}

#[cfg(test)]
mod tests;

