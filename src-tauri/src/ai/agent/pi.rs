//! Pi is a project conversation driver; Bot orchestration is not involved here.
use super::*;
use std::{path::PathBuf,sync::{Arc,OnceLock,atomic::{AtomicBool,Ordering}}};
use crate::{bot_chat::pi::{self as sdk,bridge::Host},enterprise::namespace::Stamp};
#[cfg(test)] mod tests;

pub fn init_schema(db:&Connection)->rusqlite::Result<()>{db.execute_batch("CREATE TABLE IF NOT EXISTS agent_pi_sessions(session TEXT PRIMARY KEY,namespace TEXT NOT NULL,session_file TEXT NOT NULL DEFAULT '',created INTEGER NOT NULL);CREATE INDEX IF NOT EXISTS agent_pi_owner ON agent_pi_sessions(namespace);")}
pub fn recover(app:&Shared){
    let ids:Vec<String>={let db=app.db();db.prepare("SELECT id FROM agent_sessions WHERE agent='pi' AND st IN ('running','waiting')").and_then(|mut s|s.query_map([],|r|r.get(0))?.collect()).unwrap_or_default()};
    for s in ids{if !lives().lock().unwrap_or_else(|e|e.into_inner()).contains_key(&key(app,&s)){expire_asks(app,&s);let _=app.db().execute("UPDATE agent_sessions SET st='stopped' WHERE id=?1",[s]);}}
}
pub fn check_owner(db:&Connection,session:&str)->Result<(),String>{
    let ns=crate::bot_memory::namespace(db)?;
    if db.query_row("SELECT 1 FROM agent_pi_sessions p JOIN agent_sessions s ON s.id=p.session WHERE p.session=?1 AND p.namespace=?2 AND s.agent='pi'",params![session,ns],|_|Ok(())).is_err(){return Err("Pi会话不属于当前身份".into())}Ok(())
}
pub fn visible(db:&Connection,session:&str)->bool{
    match db.query_row("SELECT agent FROM agent_sessions WHERE id=?1",[session],|r|r.get::<_,String>(0)){Ok(a) if a=="pi"=>check_owner(db,session).is_ok(),Ok(_)=>true,Err(_)=>false}
}
pub fn catalog(db:&Connection)->Value{
    let view=crate::llm::more_view(db);let mut models:Vec<Value>=view["items"].as_array().into_iter().flatten().map(|m|json!({"id":m["id"],"name":m["model"].as_str().filter(|s|!s.is_empty()).unwrap_or("默认模型（未配置）"),"available":m["available"],"efforts":m["reasoning_levels"],"defaultEffort":m["reasoning_effort"]})).collect();
    let native=sdk::host::native_model(db);let configured=native.is_some()||models.iter().any(|m|m["available"]==true);
    let installed=db.path().and_then(|p|std::path::Path::new(p).parent()).is_some_and(sdk::runtime::installed_at);
    let cfg=crate::llm::bot_cfg(db);let def=view["bot"].as_str().unwrap_or("");
    let (efforts,effort)=cfg.as_ref().map(|c|(crate::llm::bot_reasoning_levels(db,&c.base_url,&c.model),crate::llm::bot_reasoning(db,&c.base_url,&c.model))).unwrap_or_default();
    json!({"id":"pi","name":"Pi","kind":"pi","version":sdk::runtime::VERSION,"custom":false,"installed":installed,"configured":configured,"ready":installed&&configured,"models":models,"efforts":efforts,"defModel":def,"defEffort":effort,"reason":if !installed{"请先准备Pi执行组件"}else if !configured{"请先配置模型"}else{""}})
}
pub fn add_catalog(db:&Connection,agents:&mut Vec<Value>){let v=catalog(db);if v["ready"]==true{agents.insert(0,v);}}
pub fn pick(db:&Connection,model:Option<&str>,effort:Option<&str>)->Result<(crate::llm::Cfg,String),String>{
    let view=crate::llm::more_view(db);let id=model.unwrap_or_else(||view["bot"].as_str().unwrap_or(""));
    if !id.is_empty()&&!view["items"].as_array().into_iter().flatten().any(|m|m["id"]==id&&m["available"]==true){return Err("该模型未配置或已移除，请重新选择".into())}
    let cfg=crate::llm::cfg_of(db,id)?;let reasoning=effort.filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||crate::llm::bot_reasoning(db,&cfg.base_url,&cfg.model));
    if reasoning!="auto"&&!crate::llm::bot_reasoning_levels(db,&cfg.base_url,&cfg.model).iter().any(|l|l==&reasoning){return Err("该模型不支持此思考强度".into())}Ok((cfg,reasoning))
}
type Key=(PathBuf,String);
struct Pending{stamp:Stamp,sender:tokio::sync::oneshot::Sender<bool>}
struct Live{cancel:Arc<AtomicBool>,queue:Mutex<VecDeque<(Option<String>,String)>>,pending:Mutex<HashMap<String,Pending>>,namespace:String}
static LIVE:OnceLock<Mutex<HashMap<Key,Arc<Live>>>>=OnceLock::new();
static SLOTS:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(3);
fn lives()->&'static Mutex<HashMap<Key,Arc<Live>>>{LIVE.get_or_init(Default::default)}
fn key(app:&Shared,s:&str)->Key{(app.data.clone(),s.into())}
fn current(app:&Shared,s:&str,live:&Arc<Live>)->bool{lives().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,s)).is_some_and(|p|Arc::ptr_eq(p,live))}
fn clear_queue(app:&Shared,session:&str,live:&Live){
    let queued:Vec<_>=live.queue.lock().unwrap_or_else(|e|e.into_inner()).drain(..).collect();
    if check_owner(&app.db(),session).is_ok(){for(cid,_)in queued{if let Some(cid)=cid{emit(app,session,"unqueued",None,None,Some(&cid));}}}
}

pub async fn send(app:&Shared,session:&str,text:String,cid:Option<String>,expected:Option<Stamp>)->Result<(),Fail>{
    let stamp=match expected{Some(s)=>s,None=>sdk::files::stamp(app).map_err(|e|("bad",e))?};
    let _lease=crate::enterprise::namespace::read_lease().await;
    stamp.check(&app.db()).map_err(|e|("bad",e))?;
    {let db=app.db();check_owner(&db,session).map_err(|e|("no_session",e))?;let (m,e)=picked(&db,session);pick(&db,m.as_deref(),e.as_deref()).map_err(|e|("bad",e))?;}
    let (live,start)={let mut map=lives().lock().unwrap_or_else(|e|e.into_inner());
        let old=map.get(&key(app,session)).filter(|p|!p.cancel.load(Ordering::Acquire)&&p.namespace==stamp.namespace).cloned();
        if let Some(p)=old{p.queue.lock().unwrap_or_else(|e|e.into_inner()).push_back((cid.clone(),text.clone()));(p,false)}else{
            let p=Arc::new(Live{cancel:Arc::new(AtomicBool::new(false)),queue:Mutex::new(VecDeque::from([(cid.clone(),text.clone())])),pending:Mutex::new(HashMap::new()),namespace:stamp.namespace.clone()});map.insert(key(app,session),p.clone());(p,true)
        }};
    emit(app,session,"me",Some(&text),None,cid.as_deref());set_st(app,session,"running");
    if !start{emit(app,session,"queued",None,None,cid.as_deref());return Ok(())}
    let app=app.clone();let session=session.to_owned();tokio::spawn(async move{drive(app,session,live).await});Ok(())
}
async fn drive(app:Shared,session:String,live:Arc<Live>){
    let slot=tokio::select!{p=SLOTS.acquire()=>p.ok(),_=async{while !live.cancel.load(Ordering::Acquire){tokio::time::sleep(std::time::Duration::from_millis(100)).await}}=>None};
    if slot.is_none(){let mut map=lives().lock().unwrap_or_else(|e|e.into_inner());if map.get(&key(&app,&session)).is_some_and(|p|Arc::ptr_eq(p,&live)){map.remove(&key(&app,&session));}return}
    loop{
        if live.cancel.load(Ordering::Acquire)||!current(&app,&session,&live){break}
        let next={
            let mut map=lives().lock().unwrap_or_else(|e|e.into_inner());let mut q=live.queue.lock().unwrap_or_else(|e|e.into_inner());
            match q.pop_front(){Some(v)=>Some(v),None=>{if map.get(&key(&app,&session)).is_some_and(|p|Arc::ptr_eq(p,&live)){map.remove(&key(&app,&session));if check_owner(&app.db(),&session).is_ok(){set_st(&app,&session,"idle")}}None}}
        };let Some((cid,text))=next else{return};
        let stamp=match sdk::files::stamp(&app){Ok(s) if s.namespace==live.namespace=>s,_=>break};
        let chosen={let db=app.db();let(m,e)=picked(&db,&session);check_owner(&db,&session).and_then(|_|pick(&db,m.as_deref(),e.as_deref()))};
        let result=match chosen{Ok((cfg,effort))=>{emit(&app,&session,"got",None,None,cid.as_deref());item_note(&app,&session,"ai_start");sdk::project::run(&app,&session,stamp.clone(),live.cancel.clone(),cfg,effort,&text).await},Err(e)=>Err(e)};
        let _lease=crate::enterprise::namespace::read_lease().await;
        if live.cancel.load(Ordering::Acquire)||!current(&app,&session,&live)||stamp.check(&app.db()).is_err(){break}
        match result{Ok(extra)=>{if !extra.is_empty(){emit(&app,&session,"text",Some(&extra),None,None)}emit(&app,&session,"done",None,None,None);},Err(e)=>{emit(&app,&session,"error",Some(&e),None,None);set_st(&app,&session,"error");clear_queue(&app,&session,&live);break}}
    }
    let _lease=crate::enterprise::namespace::read_lease().await;
    let mut map=lives().lock().unwrap_or_else(|e|e.into_inner());
    if map.get(&key(&app,&session)).is_some_and(|p|Arc::ptr_eq(p,&live)){
        map.remove(&key(&app,&session));drop(map);
        if !live.cancel.load(Ordering::Acquire)&&check_owner(&app.db(),&session).is_ok(){let state=app.db().query_row("SELECT st FROM agent_sessions WHERE id=?1",[&session],|r|r.get::<_,String>(0)).unwrap_or_default();if state!="error"{set_st(&app,&session,"idle")}}else{let _=app.db().execute("UPDATE agent_sessions SET st='stopped' WHERE id=?1",[&session]);}
    }
}
pub fn cancel(app:&Shared,session:&str){
    let live=lives().lock().unwrap_or_else(|e|e.into_inner()).remove(&key(app,session));
    if let Some(p)=live{p.cancel.store(true,Ordering::Release);clear_queue(app,session,&p);p.pending.lock().unwrap_or_else(|e|e.into_inner()).clear();}
    expire_asks(app,session);
}
/// 立即发送：停掉正在跑的这一轮，排着的话原样交给新的一轮（排队在 Live.queue，不在通用 procs 里）
pub fn send_now(app:&Shared,session:&str)->Result<(),Fail>{
    let old=lives().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,session)).cloned().ok_or(("no_queue","没有排着的话".to_string()))?;
    let queued:VecDeque<_>=old.queue.lock().unwrap_or_else(|e|e.into_inner()).drain(..).collect();
    if queued.is_empty(){return Err(("no_queue","没有排着的话".into()))}
    let live=Arc::new(Live{cancel:Arc::new(AtomicBool::new(false)),queue:Mutex::new(queued),pending:Mutex::new(HashMap::new()),namespace:old.namespace.clone()});
    // 先换成新的一轮再取消旧的：旧 drive 看到 current()==false 就退出，不会把会话置成 idle，也不会回 unqueued
    lives().lock().unwrap_or_else(|e|e.into_inner()).insert(key(app,session),live.clone());
    old.cancel.store(true,Ordering::Release);old.pending.lock().unwrap_or_else(|e|e.into_inner()).clear();expire_asks(app,session);
    emit(app,session,"stopped",None,None,None);
    let (app,session)=(app.clone(),session.to_owned());
    tokio::spawn(async move{
        // 等旧的一轮真正退出再开新一轮，免得两轮同时写同一个会话文件；8 秒还没退按挂住处理
        for _ in 0..40{if Arc::strong_count(&old)<=1{break}tokio::time::sleep(std::time::Duration::from_millis(200)).await}
        drop(old);drive(app,session,live).await
    });
    Ok(())
}
pub fn shutdown(app:&Shared){let ids:Vec<String>=lives().lock().unwrap_or_else(|e|e.into_inner()).keys().filter(|(p,_)|p==&app.data).map(|(_,s)|s.clone()).collect();for s in ids{cancel(app,&s);if check_owner(&app.db(),&s).is_ok(){set_st(app,&s,"stopped")}else{let _=app.db().execute("UPDATE agent_sessions SET st='stopped' WHERE id=?1",[s]);}}}
pub fn unsay(app:&Shared,session:&str,cid:&str)->bool{
    let p=lives().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,session)).cloned();p.is_some_and(|p|{let mut q=p.queue.lock().unwrap_or_else(|e|e.into_inner());let n=q.len();q.retain(|(c,_)|c.as_deref()!=Some(cid));q.len()!=n})
}

pub fn event(app:&Shared,session:&str,stamp:&Stamp,v:&Value)->Result<(),String>{
    stamp.check(&app.db())?;check_owner(&app.db(),session)?;
    match v["type"].as_str(){
        Some("ready")=>{let path=v["sessionFile"].as_str().ok_or("SDK未提供持久会话位置")?;let root=sdk::project::session_root(app,&stamp.namespace,session)?.canonicalize().map_err(|e|e.to_string())?;let p=PathBuf::from(path);let parent=p.parent().ok_or("SDK会话位置无效")?.canonicalize().map_err(|e|e.to_string())?;
            if parent!=root||p.extension().is_none_or(|e|e!="jsonl"){return Err("SDK会话位置越界".into())}if p.exists(){sdk::project::check_session_file(app,&stamp.namespace,session,path)?;}
            let db=app.db();stamp.check(&db)?;db.execute("UPDATE agent_pi_sessions SET session_file=?1 WHERE session=?2 AND namespace=?3",params![path,session,stamp.namespace]).map_err(|e|e.to_string())?;db.execute("UPDATE agent_sessions SET native=?1 WHERE id=?2",params![path,session]).map_err(|e|e.to_string())?;},
        Some("text")=>{if let Some(s)=v["text"].as_str(){let _=app.db().execute("DELETE FROM agent_events WHERE session=?1 AND kind='delta'",[session]);emit(app,session,"text",Some(s),None,None)}},
        Some("text_delta")=>{if let Some(s)=v["text"].as_str(){emit(app,session,"delta",Some(s),None,None)}},
        Some("tool")=>emit(app,session,"tool",None,Some(json!({"name":v["name"],"ok":v["ok"],"sum":v["sum"]})),None),
        // 待办清单（项目会话要和 Bot 一样先列待办再逐项做）：整份清单记成一条事件，界面取每轮最后一份
        Some("plan")=>emit(app,session,"plan",None,Some(json!({"items":v["items"]})),None),_=>{}
    }Ok(())
}
struct RequestGuard{app:Shared,rid:String,live:Arc<Live>}
impl Drop for RequestGuard{fn drop(&mut self){self.live.pending.lock().unwrap_or_else(|e|e.into_inner()).remove(&self.rid);let _=self.app.db().execute("UPDATE agent_asks SET result='expired' WHERE rid=?1 AND result IS NULL",[&self.rid]);}}
pub async fn request(h:&Host,session:&str,params:&Value,args:Value)->Result<&'static str,String>{
    h.check()?;check_owner(&h.app.db(),session)?;
    let tool=params["toolName"].as_str().ok_or("缺少工具名称")?;
    let mode=agent_of(&h.app.db(),session).ok_or("项目会话不存在")?.2;
    if mode=="all"||(mode=="edits"&&matches!(tool,"write"|"edit")){return Ok("allowed-once")}
    let live=lives().lock().unwrap_or_else(|e|e.into_inner()).get(&key(&h.app,session)).cloned().ok_or("项目执行已结束")?;
    if !Arc::ptr_eq(&live.cancel,&h.cancel){return Err("批准请求不属于当前执行".into())}
    let rid=hex8();let(tx,mut rx)=tokio::sync::oneshot::channel();let body=json!({"sum":format!("Pi · {tool}"),"risk":if matches!(tool,"write"|"edit"){"write"}else{"exec"},"preview":args.to_string(),"tool":tool,"arguments":args,"call_id":params["callId"],"namespace":h.stamp.namespace,"epoch":h.stamp.epoch});
    {let db=h.app.db();h.stamp.check(&db)?;db.execute("INSERT INTO agent_asks(rid,session,kind,body,created) VALUES(?1,?2,'perm',?3,?4)",params![rid,session,body.to_string(),now()]).map_err(|e|e.to_string())?;}
    live.pending.lock().unwrap_or_else(|e|e.into_inner()).insert(rid.clone(),Pending{stamp:h.stamp.clone(),sender:tx});let _guard=RequestGuard{app:h.app.clone(),rid:rid.clone(),live:live.clone()};set_st(&h.app,session,"waiting");
    let(who,_)=titles(&h.app,session);
    // 和其他 AI 的批准请求一样带手机通知（原来只有 Pi 不带，手机不亮、5 分钟后按拒绝算）
    let note=json!({"title":who,"body":cut(body["sum"].as_str().unwrap_or(""),120),"cat":"perm","rid":rid,"always":false,"session":session});
    crate::phone_app::broadcast(&h.app,ask_msg(&rid,session,"perm",&body,now()),Some(note));state_soon(&h.app);
    desk_note(&h.app,&who,"perm",body["sum"].as_str().unwrap_or("Pi请求批准"));
    let started=tokio::time::Instant::now();let answer=loop{h.check()?;if started.elapsed()>std::time::Duration::from_secs(300){break false}tokio::select!{v=&mut rx=>break v.unwrap_or(false),_=tokio::time::sleep(std::time::Duration::from_millis(100))=>{}}};
    h.check()?;if current(&h.app,session,&live){set_st(&h.app,session,"running")}Ok(if answer{"allowed-once"}else{"rejected"})
}
pub fn decide(app:&Shared,session:&str,rid:&str,choice:&str,by:&str)->Result<String,Fail>{
    check_owner(&app.db(),session).map_err(|e|("no_session",e))?;
    if choice=="leave"{app.db().execute("UPDATE agent_asks SET by='left' WHERE rid=?1 AND result IS NULL",[rid]).map_err(|e|("bad",e.to_string()))?;return Ok("left".into())}
    if !matches!(choice,"allow"|"deny"){return Err(("bad","此请求只能允许一次或拒绝".into()))}
    let live=lives().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,session)).cloned();
    let pending=live.as_ref().and_then(|p|p.pending.lock().unwrap_or_else(|e|e.into_inner()).remove(rid));
    let Some(p)=pending else{app.db().execute("UPDATE agent_asks SET result='expired' WHERE rid=?1 AND result IS NULL",[rid]).ok();return Ok("expired".into())};
    if p.stamp.check(&app.db()).is_err(){return Ok("expired".into())}
    let result=if choice=="allow"{"allowed"}else{"denied"};app.db().execute("UPDATE agent_asks SET result=?1,by=?2 WHERE rid=?3 AND result IS NULL",params![result,by,rid]).map_err(|e|("bad",e.to_string()))?;let _=p.sender.send(choice=="allow");
    crate::phone_app::broadcast(app,json!({"t":"decided","rid":rid,"result":result,"at":now()}),None);Ok(result.into())
}
