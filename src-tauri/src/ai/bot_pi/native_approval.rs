//! One-shot native SDK approvals, scoped to a living task and identity epoch.
use std::{collections::HashMap,path::PathBuf,sync::{Arc,Mutex,OnceLock}};
use serde_json::{json,Value};
use crate::{store::{self,Shared},enterprise::namespace::{self,Stamp}};
use super::bridge::Host;
struct Pending {payload:Value,stamp:Stamp,app_data:PathBuf,decision:Mutex<Option<bool>>}
type PendingKey=(PathBuf,i64);
static PENDING:OnceLock<Mutex<HashMap<PendingKey,Arc<Pending>>>>=OnceLock::new();
fn pending()->&'static Mutex<HashMap<PendingKey,Arc<Pending>>>{PENDING.get_or_init(Default::default)}
struct Guard<'a>{host:&'a Host,id:i64}
impl Drop for Guard<'_>{fn drop(&mut self){pending().lock().unwrap_or_else(|e|e.into_inner()).remove(&(self.host.app.data.clone(),self.id));let _=self.host.app.db().execute("UPDATE approvals SET state='rejected',note='原生请求已结束或取消',decided=?1 WHERE id=?2 AND state='pending'",rusqlite::params![store::now(),self.id]);}}
/// 系统通知：窗口不在前台时也知道 Bot 停着等批准；写法同项目会话的 agent::desk_note
fn desk_note(h:&Host,tool:&str){
    use tauri_plugin_notification::NotificationExt;
    let en=store::setting(&h.app.db(),"ui_lang","zh")=="en";
    let (title,body)=match (h.task_id==0,en){
        (true,false)=>("囤囤鼠 Bot 等你批准".to_string(),format!("要执行 {tool}
回到 Bot 对话里批准或拒绝，5 分钟内未处理将自动拒绝")),
        (true,true)=>("Nuttle Bot needs your approval".to_string(),format!("Wants to run {tool}
Approve or reject it in the Bot chat; it is rejected automatically after 5 minutes")),
        (false,false)=>("执行任务等你批准".to_string(),format!("要执行 {tool}
回到囤囤鼠 Bot 页批准或拒绝，5 分钟内未处理将自动拒绝")),
        (false,true)=>("A task needs your approval".to_string(),format!("Wants to run {tool}
Approve or reject it on the Bot page; it is rejected automatically after 5 minutes")),
    };
    if let Some(w)=crate::win::handle(){if let Err(e)=w.notification().builder().title(title).body(body).show(){crate::elog!("[nuttle] Bot 等批准的通知没弹出来：{e}");}}
}
fn allowed_tools(db:&rusqlite::Connection)->Vec<String>{serde_json::from_str(&store::setting(db,"pi_allow_tools","[]")).unwrap_or_default()}
/// 批准卡片上的「始终允许」：把这张批准单里的工具名记进 pi_allow_tools
pub fn allow_always(app:&Shared,id:i64)->Result<(),String>{
    let db=app.db();let payload:String=db.query_row("SELECT payload FROM approvals WHERE id=?1 AND action='pi_native' AND state='pending'",[id],|r|r.get(0)).map_err(|_|"这条批准已处理或不是 Bot 工具".to_string())?;
    let tool=serde_json::from_str::<Value>(&payload).ok().and_then(|v|v["toolName"].as_str().map(str::to_owned)).filter(|t|!t.is_empty()&&t.len()<=256).ok_or("批准单缺少工具名")?;
    let mut list=allowed_tools(&db);if !list.contains(&tool){list.push(tool);}
    store::set_setting(&db,"pi_allow_tools",&serde_json::to_string(&list).map_err(|e|e.to_string())?).map_err(|e|e.to_string())
}
pub async fn request(h:&Host,params:&Value,args:Value)->Result<&'static str,String>{
    h.check()?;
    if let Some(session)=&h.project_session{return crate::agent::pi::request(h,session,params,args).await}
    let tool=params["toolName"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or("原生审批未提供工具名称")?;
    // 全部放行（审批规则「Bot 执行工具 = 直接执行」）或这个工具已设为始终允许：不建批准单，直接放行
    {let db=h.app.db();if crate::platforms::policy(&db)["pi_native"]=="auto"||allowed_tools(&db).iter().any(|t|t==tool){return Ok("allowed-once")}}
    let run=h.execution.lock().unwrap_or_else(|e|e.into_inner()).as_ref().map(|c|c.run_id().to_owned()).unwrap_or_default();
    let payload=json!({"namespace":h.stamp.namespace,"epoch":h.stamp.epoch,"task_id":h.task_id,"run_id":run,
        "toolName":tool,"callId":params["callId"],"arguments":args,"reason":params["reason"],"expires":store::now()+300});
    let id={let db=h.app.db();h.stamp.check(&db)?;db.execute("INSERT INTO approvals(action,payload,reason,created) VALUES('pi_native',?1,'Bot请求执行操作',?2)",rusqlite::params![payload.to_string(),store::now()]).map_err(|e|e.to_string())?;db.last_insert_rowid()};
    let ticket=Arc::new(Pending{payload,stamp:h.stamp.clone(),app_data:h.app.data.clone(),decision:Mutex::new(None)});
    pending().lock().unwrap_or_else(|e|e.into_inner()).insert((h.app.data.clone(),id),ticket.clone());let _guard=Guard{host:h,id};
    desk_note(h,tool);
    loop {
        h.check()?;
        if store::now()>ticket.payload["expires"].as_i64().unwrap_or(0){return Ok("cancelled")}
        let decision=*ticket.decision.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(allowed)=decision{
            h.check()?;return Ok(if allowed{"allowed-once"}else{"rejected"})
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool,Ordering};
    fn app()->(store::TempDir,Shared){let p=std::env::temp_dir().join(format!("nuttle-native-approval-{}",hex::encode(crate::carry::random::<16>())));let a=Arc::new(store::open(p.clone()).unwrap());crate::platforms::set_policy(&a.db(),&json!({"pi_native":"ask"})).unwrap();(store::TempDir(p),a)}
    fn host(app:&Shared)->Arc<Host>{Arc::new(Host::new(app.clone(),crate::llm::Cfg{base_url:"http://127.0.0.1:1".into(),model:"fixture".into(),model_fast:"fixture".into(),key:"never-sent".into()},super::super::files::stamp(app).unwrap(),Arc::new(AtomicBool::new(false)),-700,vec![]))}
    async fn wait_id(a:&Shared)->i64{tokio::time::timeout(std::time::Duration::from_secs(3),async{loop{if let Some(v)=crate::platforms::pending(&a.db()).into_iter().find(|v|v["action"]=="pi_native"){break v["id"].as_i64().unwrap()}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}}).await.unwrap()}
    #[tokio::test]
    async fn native_approval_is_one_shot_and_routes_separately_from_platform_installs(){
        let (_d,a)=app();let h=host(&a);let job=tokio::spawn(async move{request(&h,&json!({"toolName":"write","callId":"call-proof"}),json!({"path":"output.txt","content":"proof"})).await});
        let id=wait_id(&a).await;let row=crate::platforms::approval(&a.db(),id).unwrap();assert_eq!(row["payload"]["arguments"]["path"],"output.txt");
        crate::platforms::decide(&a,id,true,"").await.unwrap();assert_eq!(job.await.unwrap().unwrap(),"allowed-once");assert!(crate::platforms::decide(&a,id,true,"").await.is_err());
    }
    #[tokio::test]
    async fn cancellation_revokes_pending_native_request_and_orphans_cannot_be_approved(){
        let (_d,a)=app();let h=host(&a);let h2=h.clone();let job=tokio::spawn(async move{request(&h2,&json!({"toolName":"bash"}),Value::Null).await});
        let id=wait_id(&a).await;h.cancel.store(true,Ordering::Release);assert!(job.await.unwrap().is_err());assert!(crate::platforms::decide(&a,id,true,"").await.is_err());assert_eq!(crate::platforms::approval(&a.db(),id).unwrap()["state"],"rejected");
    }
    #[tokio::test]
    async fn namespace_epoch_change_hides_and_revokes_native_approvals(){
        let (_d,a)=app();let h=host(&a);let job=tokio::spawn(async move{request(&h,&json!({"toolName":"plugin_manager"}),json!({"action":"install"})).await});
        let id=wait_id(&a).await;a.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",[]).unwrap();assert!(crate::platforms::approval(&a.db(),id).is_none());assert!(crate::platforms::pending(&a.db()).is_empty());assert!(job.await.unwrap().is_err());
    }
    #[tokio::test]
    async fn equal_sqlite_ids_in_two_instances_cannot_share_an_approval(){
        let (_da,a)=app();let (_db,b)=app();let ha=host(&a);let hb=host(&b);
        let ja=tokio::spawn(async move{request(&ha,&json!({"toolName":"write"}),json!({"path":"A"})).await});
        let jb=tokio::spawn(async move{request(&hb,&json!({"toolName":"write"}),json!({"path":"B"})).await});
        let ia=wait_id(&a).await;let ib=wait_id(&b).await;assert_eq!(ia,ib);
        crate::platforms::decide(&a,ia,true,"").await.unwrap();assert_eq!(ja.await.unwrap().unwrap(),"allowed-once");
        assert_eq!(crate::platforms::approval(&b.db(),ib).unwrap()["state"],"pending");
        crate::platforms::decide(&b,ib,false,"").await.unwrap();assert_eq!(jb.await.unwrap().unwrap(),"rejected");
    }
}
pub async fn decide(app:&Shared,id:i64,approve:bool,note:&str)->Result<Value,crate::api::Fail>{
    let fail=|s:String|(axum::http::StatusCode::CONFLICT,s);
    let _lease=namespace::read_lease().await;
    let row=crate::platforms::approval(&app.db(),id).ok_or_else(||fail("审批不存在或已切换身份".into()))?;
    let ticket=pending().lock().unwrap_or_else(|e|e.into_inner()).get(&(app.data.clone(),id)).cloned();
    if row["action"]!="pi_native"||row["state"]!="pending"{return Err(fail("审批已处理".into()))}
    if let Some(t)=ticket {
        t.stamp.check(&app.db()).map_err(fail)?;
        if t.app_data!=app.data||t.payload!=row["payload"]||t.payload["expires"].as_i64().unwrap_or(0)<store::now(){return Err(fail("审批已失效".into()))}
        let mut decision=t.decision.lock().unwrap_or_else(|e|e.into_inner());if decision.is_some(){return Err(fail("审批已处理".into()))}
        app.db().execute("UPDATE approvals SET state=?1,note=?2,decided=?3 WHERE id=?4 AND state='pending'",rusqlite::params![if approve{"approved"}else{"rejected"},note.chars().take(1000).collect::<String>(),store::now(),id]).map_err(|e|fail(e.to_string()))?;
        *decision=Some(approve);
    }else{
        if approve{return Err(fail("任务已结束，不能批准旧请求".into()))}
        app.db().execute("UPDATE approvals SET state='rejected',note='拒绝已结束任务的旧申请',decided=?1 WHERE id=?2 AND state='pending'",rusqlite::params![store::now(),id]).map_err(|e|fail(e.to_string()))?;
    }
    Ok(json!({"ok":true,"id":id,"state":if approve{"approved"}else{"rejected"}}))
}
