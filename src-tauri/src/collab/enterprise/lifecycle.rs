//! Private-session renewal, scoped revocation and cancellable notifications. This module
//! does not expose a desktop activation route or reuse the public account's event channel.
use std::{collections::{HashSet,VecDeque},sync::{Arc,Mutex,Weak},time::{Duration,Instant}};
use rusqlite::params;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use crate::store::{self,Shared};
use super::{identity::VerifiedIdentity,namespace,session::{self,Auth,Secrets},transport::{self,Failure,Result}};

static WAKE:tokio::sync::Notify=tokio::sync::Notify::const_new();
static REQUESTS:Mutex<VecDeque<(String,Snapshot)>>=Mutex::new(VecDeque::new());
static PENDING:Mutex<Option<HashSet<String>>>=Mutex::new(None);
pub(crate) fn wake(){WAKE.notify_one();}
fn fail(error:impl std::fmt::Display)->Failure{Failure::at(500,error.to_string())}

#[derive(Clone)]
pub(super) struct Snapshot {
    app:Weak<store::App>,pub namespace:String,pub version:String,epoch:i64,install:String,
    cleanup:Option<Arc<dyn Secrets>>,
    #[cfg(test)] pub notifications:Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)] pub heartbeats:Arc<std::sync::atomic::AtomicUsize>,
}
impl Snapshot {
    pub(super) fn saved(app:&Shared,namespace:String,version:String,epoch:i64,install:String,cleanup:Arc<dyn Secrets>)->Self {
        Self{app:Arc::downgrade(app),namespace,version,epoch,install,cleanup:Some(cleanup),
            #[cfg(test)] notifications:Arc::default(),#[cfg(test)] heartbeats:Arc::default()}
    }
    pub(super) fn new(app:&Shared,identity:&VerifiedIdentity,version:String,epoch:i64,cleanup:Option<Arc<dyn Secrets>>)->Self {
        Self{app:Arc::downgrade(app),namespace:identity.namespace.clone(),version,epoch,install:identity.install.clone(),cleanup,
            #[cfg(test)] notifications:Arc::default(),#[cfg(test)] heartbeats:Arc::default()}
    }
    fn pending_key(&self)->String {format!("{:p}:{}:{}",self.app.as_ptr(),self.namespace,self.version)}
    pub(super) fn current(&self,db:&rusqlite::Connection)->bool {
        db.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_connections c JOIN team_namespace_active a ON a.namespace_id=c.namespace_id WHERE a.id=1 AND c.namespace_id=?1 AND c.session_version=?2 AND a.epoch=?3 AND c.auth_state='active')",params![self.namespace,self.version,self.epoch],|r|r.get(0)).unwrap_or(false)
    }
}
fn request_key(base:&str,token:&str)->String {format!("{base}:{}",hex::encode(Sha256::digest(token.as_bytes())))}
pub(super) fn register(base:&str,token:&str,snapshot:&Snapshot){
    let key=request_key(base,token);let mut requests=REQUESTS.lock().unwrap_or_else(|e|e.into_inner());
    requests.retain(|(existing,scope)|existing!=&key&&scope.app.strong_count()>0);
    requests.push_back((key,snapshot.clone()));while requests.len()>128{requests.pop_front();}
}
pub(super) fn request_context(base:&str,token:Option<&str>)->Option<Snapshot>{
    let key=request_key(base,token?);REQUESTS.lock().unwrap_or_else(|e|e.into_inner()).iter().rev().find(|(existing,_)|existing==&key).map(|(_,scope)|scope.clone())
}
struct Pending(String);
impl Drop for Pending {fn drop(&mut self){if let Some(pending)=PENDING.lock().unwrap_or_else(|e|e.into_inner()).as_mut(){pending.remove(&self.0);}}}
pub(super) fn notify_invalid(snapshot:Snapshot){
    let Ok(runtime)=tokio::runtime::Handle::try_current() else{return};
    let key=snapshot.pending_key();
    if !PENDING.lock().unwrap_or_else(|e|e.into_inner()).get_or_insert_with(HashSet::new).insert(key.clone()){return}
    let pending=Pending(key);
    // The finite task observes/logs its own Result. Its guard also releases de-duplication
    // if the runtime is stopped before it acquires the namespace writer.
    runtime.spawn(async move {let _pending=pending;if let Err(error)=invalidate(&snapshot).await{crate::elog!("[nuttle] 企业失效会话清理失败：{}",error.message);}});
}
pub(super) async fn invalidate(snapshot:&Snapshot)->Result<bool>{
    let lease=namespace::write_lease().await;
    invalidate_under_lease(snapshot,&lease,false).await
}
pub(super) async fn invalidate_under_lease(snapshot:&Snapshot,_lease:&namespace::WriteLease,explicit:bool)->Result<bool>{
    let Some(app)=snapshot.app.upgrade() else{return Ok(false)};
    let changed=tokio::task::block_in_place(||->Result<bool>{
        let db=app.db();let tx=db.unchecked_transaction().map_err(fail)?;
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_connections WHERE namespace_id=?1 AND session_version=?2 AND (auth_state='active' OR ?3))",params![snapshot.namespace,snapshot.version,explicit],|r|r.get(0)).map_err(fail)?;
        if !exists{return Ok(false)}
        tx.execute("DELETE FROM enterprise_project_pending WHERE namespace_id=?1",[&snapshot.namespace]).map_err(fail)?;
        tx.execute("UPDATE enterprise_connections SET auth_state='invalid',updated=?3 WHERE namespace_id=?1 AND session_version=?2",params![snapshot.namespace,snapshot.version,store::now()]).map_err(fail)?;
        if namespace::active(&tx).map_err(fail)?.0==snapshot.namespace {
            for table in ["team_cache","team_items","team_source_received","team_source_message_cache","team_source_watch","team_source_outbox","team_source_media_parts","team_source_media_upload"] {
                tx.execute(&format!("DELETE FROM {table}"),[]).map_err(fail)?;
            }
            tx.execute("DELETE FROM settings WHERE k IN ('teams','team_shares','team_devs','team_notes')",[]).map_err(fail)?;
            tx.execute("DELETE FROM team_project_sources",[]).map_err(fail)?;
            tx.execute("DELETE FROM approvals WHERE action IN ('team_reveal','team_hand_back')",[]).map_err(fail)?;
            // Run after setting deletion triggers; otherwise they would leave a pending
            // remote pause on a revoked login or replace its precise failure reason.
            tx.execute("UPDATE team_source_local SET binding_lost=1,state=CASE WHEN state='revoked' THEN 'revoked' ELSE 'paused' END,pending_state=NULL,last_error=CASE WHEN state='revoked' THEN last_error ELSE '企业登录已失效，重新共享须确认范围' END",[]).map_err(fail)?;
            tx.execute("UPDATE team_source_intents SET binding_lost=1",[]).map_err(fail)?;
            namespace::advance_epoch(&tx).map_err(fail)?;
        }else{
            tx.execute("DELETE FROM team_namespace_rows WHERE namespace_id=?1 AND (table_name NOT IN ('team_source_local','team_source_intents') OR NOT json_valid(row_json))",[&snapshot.namespace]).map_err(fail)?;
            tx.execute("UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1,'$.state',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN 'revoked' ELSE 'paused' END,'$.pending_state',NULL,'$.last_error',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN json_extract(row_json,'$.last_error') ELSE '企业登录已失效，重新共享须确认范围' END) WHERE namespace_id=?1 AND table_name='team_source_local'",[&snapshot.namespace]).map_err(fail)?;
            tx.execute("UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1) WHERE namespace_id=?1 AND table_name='team_source_intents'",[&snapshot.namespace]).map_err(fail)?;
        }
        tx.commit().map_err(fail)?;Ok(true)
    })?;
    if changed {
        if let Some(secrets)=&snapshot.cleanup {
            let result=tokio::task::block_in_place(||session::key(&snapshot.install,&snapshot.namespace,"token").and_then(|name|secrets.write(&name,None).map_err(fail)));
            if result.is_err(){crate::elog!("[nuttle] 企业登录已失效；本机已停发，系统凭据清理未完成");}
        }
        crate::team::wake();wake();
    }
    Ok(changed)
}

fn renewal_auth(app:&Shared,secrets:Arc<dyn Secrets>)->Result<Option<(Auth,VerifiedIdentity)>> {
    tokio::task::block_in_place(||{
        let identity={let db=app.db();if !session::is_private(&db){return Ok(None)}let(ns,epoch)=namespace::active(&db).map_err(fail)?;let(identity,version)=session::saved_identity(&db,&ns,true)?;(identity,version,epoch)};
        let (identity,version,epoch)=identity;
        let token=secrets.read(&session::key(&identity.install,&identity.namespace,"token")?).map_err(fail)?.filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or_else(||Failure::at(401,"企业登录凭证缺失，请重新连接"))?;
        let scope=Snapshot::new(app,&identity,version,epoch,Some(secrets));register(&identity.endpoint,&token,&scope);
        Ok(Some((Auth{base:identity.endpoint.clone(),token,user:identity.user_id,namespace:identity.namespace.clone(),scope:Some(scope)},identity)))
    })
}
pub(crate) async fn refresh(app:&Shared)->Result<Value>{refresh_with(app,Arc::new(session::Keyring)).await}
pub(super) async fn refresh_with(app:&Shared,secrets:Arc<dyn Secrets>)->Result<Value>{
    let _lease=namespace::read_lease().await;
    let (auth,old)=renewal_auth(app,secrets)?.ok_or_else(||Failure::at(400,"当前不是企业身份"))?;
    session::probe_pinned(&old.endpoint,&old.instance_id,&old.server_pub).await?;
    let (status,value)=transport::request(&auth.base,reqwest::Method::GET,"/enterprise/v1/me",Some(&auth.token),None,65536).await?;
    let reply=transport::success(status,value)?;
    let verified=super::identity::verify_session(&reply,&auth.base,&old.instance_id,&old.server_pub,&old.install,Some(&old.email),store::now()).map_err(|e|Failure::at(401,e))?;
    if verified.user_id!=old.user_id||verified.namespace!=old.namespace{return Err(Failure::at(401,"企业续约返回另一身份，原连接未改变"))}
    let scope=auth.scope.as_ref().ok_or_else(||Failure::at(409,"企业会话范围缺失"))?;
    tokio::task::block_in_place(||{
        let changed=app.db().execute("UPDATE enterprise_connections SET credential=?3,license=?4,role=?5,email=?6,updated=?7 WHERE namespace_id=?1 AND session_version=?2 AND auth_state='active'",params![scope.namespace,scope.version,verified.credential.to_string(),(!verified.license.is_null()).then(||verified.license.to_string()),verified.role,verified.email,store::now()]).map_err(fail)?;
        if changed!=1{return Err(Failure::at(409,"企业会话已改变，未保存旧续约"))}Ok(())
    })?;
    Ok(json!({"namespace":verified.namespace,"role":verified.role,"license_status":verified.license_status,"entitled_until":verified.entitled_until}))
}

#[derive(Default)]
struct Events {line:Vec<u8>,data:Vec<u8>,bytes:usize,heartbeats:usize}
impl Events {
    fn push(&mut self,chunk:&[u8])->Result<usize>{
        let mut notifications=0;
        for byte in chunk {
            self.bytes+=1;if self.bytes>65536{return Err(Failure::at(413,"企业事件帧超过上限"))}
            if *byte!=b'\n'{self.line.push(*byte);if self.line.len()>8192{return Err(Failure::at(413,"企业事件行超过上限"))}continue}
            let raw=std::mem::take(&mut self.line);let line=std::str::from_utf8(&raw).map_err(|_|Failure::at(502,"企业事件编码不正确"))?.trim_end_matches('\r');
            if line.is_empty(){
                if !self.data.is_empty(){let event:Value=serde_json::from_slice(&self.data).map_err(|_|Failure::at(502,"企业事件内容不正确"))?;if event["ev"]=="team"{notifications+=1}}
                self.data.clear();self.bytes=0;
            }else if line==": heartbeat" {self.heartbeats+=1;
            }else if let Some(data)=line.strip_prefix("data:") {
                if !self.data.is_empty(){self.data.push(b'\n');}self.data.extend_from_slice(data.strip_prefix(' ').unwrap_or(data).as_bytes());
            }
        }
        Ok(notifications)
    }
}
#[derive(Debug,PartialEq)]
pub(super) enum StreamEnd {Changed,Renew}
pub(super) async fn events(app:&Shared,auth:&Auth,duration:Duration)->Result<StreamEnd>{
    let scope=auth.scope.clone().ok_or_else(||Failure::at(409,"企业事件范围缺失"))?;
    let identity=tokio::task::block_in_place(||session::saved_identity(&app.db(),&auth.namespace,true))?.0;
    session::probe_pinned(&identity.endpoint,&identity.instance_id,&identity.server_pub).await?;
    if !tokio::task::block_in_place(||scope.current(&app.db())){return Ok(StreamEnd::Changed)}
    let(base,client)=transport::client(&auth.base,None)?;
    let request=client.get(format!("{base}/enterprise/v1/events")).bearer_auth(&auth.token).header("x-install",&scope.install);
    let mut response=tokio::time::timeout(Duration::from_secs(15),request.send()).await.map_err(|_|Failure::at(502,"企业事件连接超时"))?.map_err(|_|Failure::at(502,"无法连接企业事件服务"))?;
    if response.status().as_u16()==401 {notify_invalid(scope.clone());return Err(Failure::at(401,"企业登录已失效"))}
    if response.status()!=reqwest::StatusCode::OK||!response.headers().get("content-type").and_then(|s|s.to_str().ok()).is_some_and(|s|s.starts_with("text/event-stream")){return Err(Failure::at(502,"企业事件服务协议不正确"))}
    let start=Instant::now();let mut last=Instant::now();let mut parser=Events::default();
    loop {
        if start.elapsed()>=duration{return Ok(StreamEnd::Renew)}
        if last.elapsed()>Duration::from_secs(35){return Err(Failure::at(502,"企业事件心跳超时"))}
        let check=scope.clone();if !store::with_db(app,move|db|check.current(db)).await{return Ok(StreamEnd::Changed)}
        tokio::select! {
            chunk=response.chunk()=>{
                let chunk=chunk.map_err(|_|Failure::at(502,"企业事件流中断"))?.ok_or_else(||Failure::at(502,"企业事件流已关闭"))?;last=Instant::now();
                let notifications=parser.push(&chunk)?;
                #[cfg(test)] scope.heartbeats.store(parser.heartbeats,std::sync::atomic::Ordering::Relaxed);
                if notifications>0 {
                    let check=scope.clone();store::with_db(app,move|db|{if check.current(db){crate::team::wake();#[cfg(test)] check.notifications.fetch_add(notifications,std::sync::atomic::Ordering::Relaxed);}}).await;
                }
            },
            _=tokio::time::sleep(Duration::from_secs(1))=>{},
            _=WAKE.notified()=>{},
        }
    }
}
pub(crate) async fn run(app:Shared){
    if crate::demo::on(){return}
    let mut delay=1;
    loop {
        let result=refresh(&app).await;
        let next=if result.is_ok(){
            let lease=namespace::read_lease().await;let auth=Auth::load(&app);drop(lease);
            match auth{Ok(auth)=>events(&app,&auth,Duration::from_secs(900)).await,Err(error)=>Err(error)}
        }else{Err(result.err().unwrap_or_else(||Failure::at(502,"企业会话更新失败")))};
        let seconds=match next {Ok(_)=>{delay=1;0},Err(error) if matches!(error.status,400|401|409)=>{delay=1;5},Err(_)=>{let wait=delay;delay=(delay*2).min(30);wait}};
        if seconds>0{tokio::select!{_=tokio::time::sleep(Duration::from_secs(seconds))=>{},_=WAKE.notified()=>{}}}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_frames_handle_chunks_utf8_multiline_and_crlf_without_false_heartbeats(){
        let mut parser=Events::default();let bytes="data: {\"ev\":\r\ndata: \"team\",\"note\":\"消息\"}\r\n\r\n: heartbeat\r\n\r\n".as_bytes();
        let mut count=0;for chunk in bytes.chunks(1){count+=parser.push(chunk).unwrap();}assert_eq!(count,1);assert_eq!(parser.push(b"data: {\"ev\":\"other\"}\n\n").unwrap(),0);
    }
    #[test]
    fn event_buffers_are_bounded_and_invalid_json_is_rejected(){
        assert_eq!(Events::default().push(&vec![b'x';8193]).unwrap_err().status,413);
        assert_eq!(Events::default().push(b"data: invalid\n\n").unwrap_err().status,502);
        let mut parser=Events::default();let mut line=vec![b':';8000];line.push(b'\n');for _ in 0..8{parser.push(&line).unwrap();}assert_eq!(parser.push(&line).unwrap_err().status,413);
    }
}
