//! Per-run loopback model and MCP broker. Business data remains behind host permissions.
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use axum::{extract::{DefaultBodyLimit, State}, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}, routing::post, Json, Router};
use serde_json::{json, Value};
use crate::{llm, store::Shared};

pub struct Host {
    pub app: Shared,
    pub cfg: llm::Cfg,
    pub reasoning: String,
    pub stamp: crate::enterprise::namespace::Stamp,
    pub cancel: Arc<AtomicBool>,
    pub revoked: AtomicBool,
    pub task_id: i64,
    pub project_session: Option<String>,
    pub tools: Vec<Value>,
    pub model_token: String,
    pub tool_token: String,
    pub question: Mutex<Option<String>>,
    pub execution: Mutex<Option<Arc<super::execution::Context>>>,
    pub usage: Arc<Mutex<Vec<Value>>>,
    pub read_chats:Mutex<Vec<(String,String)>>,
}

impl Host {
    pub fn new(app: Shared, cfg: llm::Cfg, stamp: crate::enterprise::namespace::Stamp, cancel: Arc<AtomicBool>, task_id: i64, tools: Vec<Value>) -> Self {
        let reasoning=llm::bot_reasoning(&app.db(),&cfg.base_url,&cfg.model);
        Self { app, cfg, reasoning, stamp, cancel, task_id, project_session:None, tools, revoked: AtomicBool::new(false),
            model_token: hex::encode(crate::carry::random::<32>()), tool_token: hex::encode(crate::carry::random::<32>()),
            question: Mutex::new(None), execution:Mutex::new(None), usage:Arc::new(Mutex::new(vec![])),read_chats:Mutex::new(vec![]) }
    }
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) || self.revoked.load(Ordering::Acquire) { return Err("任务已取消或结束".into()); }
        self.stamp.check(&self.app.db())
    }
    async fn invalidated(&self) -> String {
        loop {
            if let Err(e)=self.check(){return e}
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    fn authorized(&self, headers: &HeaderMap, token: &str) -> bool {
        if headers.contains_key("origin") { return false; }
        let expected = format!("Bearer {token}");
        headers.get("authorization").and_then(|h|h.to_str().ok()).is_some_and(|v| v.len()==expected.len() && v.bytes().zip(expected.bytes()).fold(0u8,|n,(a,b)|n|(a^b))==0)
    }
}

pub struct Server { pub url: String, handle: Option<tokio::task::JoinHandle<()>>, shutdown:Option<tokio::sync::oneshot::Sender<()>>, host: Arc<Host> }
impl Drop for Server {
    fn drop(&mut self) {
        self.host.revoked.store(true, Ordering::Release);
        if let Some(s)=self.shutdown.take(){let _=s.send(());}
        if let Some(mut handle)=self.handle.take(){
            // Graceful shutdown closes keepalive connections too; aborting serve alone
            // leaves accepted connection tasks running independently.
            if tokio::runtime::Handle::try_current().is_ok(){tokio::spawn(async move{
                if tokio::time::timeout(std::time::Duration::from_secs(2),&mut handle).await.is_err(){handle.abort();}
            });}else{handle.abort();}
        }
    }
}
fn routes(host:Arc<Host>)->Router{
    Router::new().route("/mcp",post(mcp)).route("/v1/chat/completions",post(model).layer(DefaultBodyLimit::max(128*1024*1024))).route("/approval",post(approval)).route("/operation",post(operation))
        .route("/execution/resolve",post(resolve)).route("/execution/complete",post(complete))
        .layer(DefaultBodyLimit::max(2*1024*1024)).with_state(host)
}
pub async fn serve(host: Arc<Host>) -> Result<Server, String> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,0)).await.map_err(|e|e.to_string())?;
    let url = format!("http://{}",listener.local_addr().map_err(|e|e.to_string())?);
    let router=routes(host.clone());
    let (shutdown,stopped)=tokio::sync::oneshot::channel();
    let handle=tokio::spawn(async move { let _=axum::serve(listener,router).with_graceful_shutdown(async{let _=stopped.await;}).await; });
    Ok(Server {url,handle:Some(handle),shutdown:Some(shutdown),host})
}

fn denied(s: impl Into<String>) -> Response { (StatusCode::FORBIDDEN, Json(json!({"error":{"message":s.into()}}))).into_response() }

async fn approval(State(h):State<Arc<Host>>,headers:HeaderMap,Json(a):Json<Value>)->Response{
    if !h.authorized(&headers,&h.tool_token){return denied("无效的审批凭据")}
    if let Err(e)=h.check(){return denied(e)}
    match super::native_approval::request(&h,&a,a["arguments"].clone()).await{
        Ok(v)=>Json(json!({"outcome":v})).into_response(),Err(e)=>denied(e)
    }
}

fn stored_result(text:&str)->Result<Value,String>{let v:Value=serde_json::from_str(text).map_err(|e|e.to_string())?;Ok(v.get("_nuttle_result").cloned().unwrap_or(v))}
fn operation_record(h:&Host,a:&Value)->Result<Value,String>{
    use rusqlite::OptionalExtension;
    h.check()?;let c=h.execution.lock().unwrap_or_else(|e|e.into_inner()).clone().ok_or("执行上下文不存在")?;
    let run=c.run_id();let key=if h.task_id>0{format!("task:{}",h.task_id)}else{format!("run:{run}")};
    let db=h.app.db();h.stamp.check(&db)?;
    if a["phase"]=="begin"{
        let tool=a["toolName"].as_str().unwrap_or("");if !matches!(tool,"write"|"edit"|"bash"|"powershell"|"run_skill_script"){return Err("不是已登记的执行工具".into())}
        let call=a["callId"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or("缺少执行调用编号")?;
        let base=super::files::digest(json!([c.workspace(),tool,a["arguments"]]).to_string().as_bytes());
        let intent=super::files::digest(json!([base,run,call]).to_string().as_bytes());let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
        let own=tx.query_row("SELECT status,result FROM bot_pi_actions WHERE namespace=?1 AND task_key=?2 AND intent=?3",rusqlite::params![h.stamp.namespace,key,intent],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional().map_err(|e|e.to_string())?;
        if let Some((status,result))=own{if status=="completed"{return Ok(json!({"status":"cached","result":stored_result(&result)?}))}return Err("此调用已经登记但未确认成功，不自动重发执行".into())}
        let mut st=tx.prepare("SELECT status,result,owner_run FROM bot_pi_actions WHERE namespace=?1 AND task_key=?2 AND (intent=?3 OR CASE WHEN json_valid(result) THEN json_extract(result,'$._nuttle_base') ELSE '' END=?3) ORDER BY updated DESC,rowid DESC").map_err(|e|e.to_string())?;
        let previous=st.query_map(rusqlite::params![h.stamp.namespace,key,base],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).map_err(|e|e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;drop(st);
        let mut prior=None;
        for (status,result,owner) in &previous{
            // 别的运行（任务被打断后续跑）留下的同一操作：不拿旧结果顶替、也不拦，照常执行，只把上次的状态告诉这一次（
            // 原来 completed 直接返回旧回执、未完成的直接报错，续跑时改完代码再跑同一条命令拿到的是旧输出，被打断的那条命令永远跑不了）
            if owner!=run{if prior.is_none(){prior=Some(format!("{status} in an earlier interrupted run"));}continue}
            let v:Value=serde_json::from_str(result).unwrap_or_default();if status=="working"||v["_nuttle_denied"]==true{return Err("相同操作仍在执行、结果未确认或已被拒绝，本次不重复申请".into())}
            if prior.is_none(){prior=Some(status.clone());}
        }
        let meta=json!({"_nuttle_base":base,"_nuttle_call":call,"_nuttle_result":null});
        tx.execute("INSERT INTO bot_pi_actions VALUES(?1,?2,?3,'working',?4,?5,?6)",rusqlite::params![h.stamp.namespace,key,intent,meta.to_string(),run,crate::store::now()]).map_err(|e|e.to_string())?;tx.commit().map_err(|e|e.to_string())?;
        Ok(json!({"status":"new","intent":intent,"previous_status":prior}))
    }else if a["phase"]=="finish"{
        let result=a["result"].to_string();if result.len()>512*1024{return Err("操作回执过大".into())}
        let old= db.query_row("SELECT result FROM bot_pi_actions WHERE namespace=?1 AND task_key=?2 AND intent=?3 AND owner_run=?4 AND status='working'",rusqlite::params![h.stamp.namespace,key,a["intent"].as_str().unwrap_or(""),run],|r|r.get::<_,String>(0)).optional().map_err(|e|e.to_string())?.ok_or("操作回执不属于本次执行或已结束")?;
        let mut meta:Value=serde_json::from_str(&old).map_err(|e|e.to_string())?;meta["_nuttle_result"]=a["result"].clone();meta["_nuttle_denied"]=json!(a["denied"]==true);
        let changed=db.execute("UPDATE bot_pi_actions SET status=?1,result=?2,updated=?3 WHERE namespace=?4 AND task_key=?5 AND intent=?6 AND owner_run=?7 AND status='working'",rusqlite::params![if a["succeeded"]==true{"completed"}else{"failed"},meta.to_string(),crate::store::now(),h.stamp.namespace,key,a["intent"].as_str().unwrap_or(""),run]).map_err(|e|e.to_string())?;
        if changed!=1{return Err("操作回执不属于本次执行或已结束".into())}Ok(json!({"ok":true}))
    }else{Err("未知操作阶段".into())}
}
async fn operation(State(h):State<Arc<Host>>,headers:HeaderMap,Json(a):Json<Value>)->Response{
    if !h.authorized(&headers,&h.tool_token){return denied("无效的执行凭据")}
    let _lease=crate::enterprise::namespace::read_lease().await;
    match operation_record(&h,&a){Ok(v)=>Json(v).into_response(),Err(e)=>denied(e)}
}

#[cfg(test)] mod operation_tests{
    use super::*;
    #[test]fn bot_reasoning_snapshot_is_fixed_for_the_run(){
        use sha2::{Digest,Sha256};
        let dir=std::env::temp_dir().join(format!("pi-reasoning-snapshot-{}",hex::encode(crate::carry::random::<8>())));let _rm=crate::store::TempDir(dir.clone());let app=Arc::new(crate::store::open(dir).unwrap());
        let base="https://api.deepseek.com";let model="deepseek-flash";let key=hex::encode(Sha256::digest(format!("{base}\n{model}").as_bytes()));
        crate::store::set_setting(&app.db(),"bot_reasoning",&json!({key:"high"}).to_string()).unwrap();
        let h=Host::new(app.clone(),llm::Cfg{base_url:base.into(),model:model.into(),model_fast:model.into(),key:String::new()},super::super::files::stamp(&app).unwrap(),Arc::new(AtomicBool::new(false)),0,vec![]);
        crate::store::set_setting(&app.db(),"bot_reasoning","{}").unwrap();assert_eq!(h.reasoning,"high");
    }
    fn host(app:&Shared,run:&str,task:i64,workspace:&std::path::Path)->Arc<Host>{
        std::fs::create_dir_all(workspace).unwrap();let stamp=crate::bot_chat::pi::files::stamp(app).unwrap();
        let h=Arc::new(Host::new(app.clone(),llm::Cfg{base_url:"http://127.0.0.1:1".into(),model:"fixture".into(),model_fast:"fixture".into(),key:"dummy".into()},stamp.clone(),Arc::new(AtomicBool::new(false)),task,vec![]));
        *h.execution.lock().unwrap()=Some(super::super::execution::Context::new(app.clone(),stamp,h.cancel.clone(),run.into(),task,workspace.to_owned(),"").unwrap());h
    }
    #[test]fn own_receipt_is_reused_and_a_resumed_run_executes_again(){
        let dir=std::env::temp_dir().join(format!("pi-operation-{}",hex::encode(crate::carry::random::<8>())));let _rm=crate::store::TempDir(dir.clone());let app=Arc::new(crate::store::open(dir.clone()).unwrap());
        let a=host(&app,"first",44,&dir.join("work"));let request=json!({"phase":"begin","callId":"first-call","toolName":"write","arguments":{"path":"report.txt","content":"proof"}});
        let first=operation_record(&a,&request).unwrap();assert_eq!(first["status"],"new");assert!(operation_record(&a,&request).is_err());
        let b=host(&app,"second",44,&dir.join("work"));let receipt=json!({"phase":"finish","intent":first["intent"],"result":{"content":[{"type":"text","text":"already wrote"}]},"succeeded":true});
        assert!(operation_record(&b,&receipt).is_err());operation_record(&a,&receipt).unwrap();
        let resumed=operation_record(&b,&request).unwrap();assert_eq!(resumed["status"],"new","a resumed run executes the same operation again");assert!(resumed["previous_status"].as_str().unwrap().starts_with("completed"));
        operation_record(&b,&json!({"phase":"finish","intent":resumed["intent"],"result":{"content":[]},"succeeded":true})).unwrap();
        assert_eq!(operation_record(&a,&request).unwrap()["status"],"cached");
        let mut again=request.clone();again["callId"]=json!("new-call-after-fix");let next=operation_record(&a,&again).unwrap();assert_eq!(next["status"],"new");
        let mut denied=receipt.clone();denied["intent"]=next["intent"].clone();denied["succeeded"]=json!(false);denied["denied"]=json!(true);operation_record(&a,&denied).unwrap();again["callId"]=json!("do-not-nag");assert!(operation_record(&a,&again).is_err());
        app.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",[]).unwrap();assert!(operation_record(&b,&request).is_err());
    }
}

async fn resolve(State(h):State<Arc<Host>>,headers:HeaderMap,Json(a):Json<Value>)->Response{
    if !h.authorized(&headers,&h.tool_token){return denied("无效的执行凭据")}
    if let Err(e)=h.check(){return denied(e)}
    let c=h.execution.lock().unwrap_or_else(|e|e.into_inner()).clone();
    let Some(c)=c else{return denied("本次任务没有脚本执行权限")};
    let r=tokio::select!{e=h.invalidated()=>Err(e),r=c.resolve(a)=>r};
    match r{Ok(v)=>Json(v).into_response(),Err(e)=>denied(e)}
}
async fn complete(State(h):State<Arc<Host>>,headers:HeaderMap,Json(a):Json<Value>)->Response{
    if !h.authorized(&headers,&h.tool_token){return denied("无效的执行凭据")}
    if let Err(e)=h.check(){return denied(e)}
    let c=h.execution.lock().unwrap_or_else(|e|e.into_inner()).clone();
    let Some(c)=c else{return denied("本次任务没有脚本执行权限")};
    match c.complete(&a).await{Ok(v)=>Json(v).into_response(),Err(e)=>denied(e)}
}

async fn model(State(h):State<Arc<Host>>, headers:HeaderMap, Json(b):Json<Value>) -> Response {
    if !h.authorized(&headers,&h.model_token) { return denied("无效的运行凭据"); }
    if let Err(e)=h.check(){return denied(e)}
    // 不设固定次数上限：反复失败 / 原地打转由适配层护栏停下并说明原因
    let Some(msgs)=b["messages"].as_array() else {return (StatusCode::BAD_REQUEST,"messages必须是数组").into_response()};
    let tools=b["tools"].as_array().cloned().unwrap_or_default();
    let mut msgs=msgs.clone();
    // deepseek-v4-pro 不支持看图（官方价目页：只有 flash 支持 Vision）：图片换成一句说明，不让整条请求失败
    no_vision(&h.cfg,&mut msgs);
    // 预算跟着模型自己的上下文走（deepseek-flash = 100 万）；留出输出额度；查不到的模型才用原来的保守值
    let budget=super::runtime::context_window(&h.app,&h.cfg.model,if h.project_session.is_some(){super::PROJECT_CONTEXT}else{super::MAIN_CONTEXT}).saturating_sub(super::OUTPUT_BUDGET);
    if !fit(&mut msgs,&tools,budget){
        let sys:Vec<Value>=msgs.iter().filter(|m|m["role"]=="system").cloned().collect();let rest:Vec<Value>=msgs.iter().filter(|m|m["role"]!="system").cloned().collect();
        crate::elog!("[nuttle] Pi 输入超预算：系统提示 {}，对话 {} 条 {}，工具 {} 个 {}",estimate(&sys,&[]),rest.len(),estimate(&rest,&[]),tools.len(),estimate(&[],&tools));
        return (StatusCode::BAD_REQUEST,Json(json!({"error":{"message":"context_length_exceeded：本轮输入超过上下文预算，Pi 会先压缩会话再重试；历史仍保留"}}))).into_response()}

    let cur=crate::tasks::Cur{id:h.task_id,cancel:h.cancel.clone()};
    let opened=tokio::select! {
        e=h.invalidated()=>return denied(e),
        r=crate::tasks::CUR.scope(cur,llm::open_pi_chat_stream(&h.cfg,&msgs,&tools,&h.reasoning,&b))=>r,
    };
    let opened=match opened{Ok(v)=>v,Err((status,e))=>{
            let e=if h.cfg.key.is_empty(){e}else{e.replace(&h.cfg.key,"[redacted]")};
            return (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),Json(json!({"error":{"message":e}}))).into_response()
    }};
    if let Err(e)=h.check(){return denied(e)}
    let(tx,rx)=tokio::sync::mpsc::channel::<String>(32);
    tokio::spawn(async move{
        let cur=crate::tasks::Cur{id:h.task_id,cancel:h.cancel.clone()};
        let tag=if h.project_session.is_some(){"项目Pi会话"}else if h.task_id==0{"Bot"}else{"Bot 执行任务"};
        let result=crate::tasks::CUR.scope(cur,llm::USAGE_SINK.scope(h.usage.clone(),llm::TAG.scope(tag,async{
            tokio::select!{e=h.invalidated()=>Err(e),_=tx.closed()=>Err("模型流接收端已关闭".into()),r=opened.forward(&h.cfg,&tx)=>r}
        }))).await;
        // 主对话这一次请求实际带了多少 token（服务商报的）= 当前上下文长度，界面输入区显示
        if tag=="Bot"{if let Some(n)=h.usage.lock().unwrap_or_else(|e|e.into_inner()).last().map(|u|u["prompt_tokens"].as_i64().unwrap_or(0)+u["completion_tokens"].as_i64().unwrap_or(0)).filter(|n|*n>0){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,'ctx','',?2,?3) ON CONFLICT(namespace,key) DO UPDATE SET through_id=excluded.through_id,updated=excluded.updated",rusqlite::params![h.stamp.namespace,n,crate::store::now()]);}}
        if let Some(s)=h.project_session.as_deref(){if let Some(n)=h.usage.lock().unwrap_or_else(|e|e.into_inner()).last().map(|u|u["prompt_tokens"].as_i64().unwrap_or(0)+u["completion_tokens"].as_i64().unwrap_or(0)).filter(|n|*n>0){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,?2,'',?3,?4) ON CONFLICT(namespace,key) DO UPDATE SET through_id=excluded.through_id,updated=excluded.updated",rusqlite::params![h.stamp.namespace,format!("ctx:{s}"),n,crate::store::now()]);}}
        if let Err(e)=result{let e=if h.cfg.key.is_empty(){e}else{e.replace(&h.cfg.key,"[redacted]")};let _=tx.send(format!("data: {}\n\n",json!({"error":{"message":e}}))).await;}
    });
    use futures_util::StreamExt;
    let stream=tokio_stream::wrappers::ReceiverStream::new(rx).map(Ok::<_,std::convert::Infallible>);
    ([("content-type","text/event-stream"),("cache-control","no-store")],axum::body::Body::from_stream(stream)).into_response()
}

fn no_vision(cfg:&llm::Cfg,msgs:&mut [Value]){
    if cfg.model!="deepseek-v4-pro"||!reqwest::Url::parse(&cfg.base_url).ok().is_some_and(|u|u.host_str()==Some("api.deepseek.com")){return}
    for m in msgs.iter_mut(){for block in m["content"].as_array_mut().into_iter().flatten(){if block["type"]=="image_url"{*block=json!({"type":"text","text":"[用户发了一张图片，但当前模型 deepseek-v4-pro 不支持看图，图片没有发送。请告诉用户：要看图，在 Bot 的模型选择里换成 deepseek-flash]"});}}}
}
/// 按 DeepSeek 官方换算估输入（英文 1 字符≈0.3 token、中文≈0.6，api-docs.deepseek.com/zh-cn/quick_start/token_usage），含工具定义；实际以服务商为准
fn estimate(msgs:&[Value],tools:&[Value])->usize{
    let mut bounded=Value::Array(msgs.to_vec());let mut images=0usize;
    for message in bounded.as_array_mut().into_iter().flatten(){
        for block in message["content"].as_array_mut().into_iter().flatten(){if block["type"]=="image_url"{images+=1;block["image_url"]=json!({"url":"[image payload: provider-dependent visual tokens]"});}}
    }
    let input=serde_json::to_string(&json!([bounded,tools])).unwrap_or_default();
    input.chars().map(|c|if c.is_ascii(){0.3}else{0.6}).sum::<f64>() as usize+images*1024
}
fn each_text(m:&mut Value,f:&mut dyn FnMut(&mut String)){
    if let Value::String(s)=&mut m["content"]{f(s)}
    for block in m["content"].as_array_mut().into_iter().flatten(){if let Value::String(s)=&mut block["text"]{f(s)}}
}
const RECALL:&str="\n相关历史原文摘录（";
const RECENT:&str="\n近期对话：\n";
const RECENT_END:&str="\n请回答最后一条用户消息";
/// 超预算时依次裁：检索摘录 → 近期对话最早的条目（最新一条保留）→ 本轮之前的会话轮次；仍超才返回 false
fn fit(msgs:&mut Vec<Value>,tools:&[Value],budget:usize)->bool{
    if estimate(msgs,tools)<=budget{return true}
    for m in msgs.iter_mut(){each_text(m,&mut|s|if let Some(i)=s.find(RECALL){s.truncate(i);s.push_str("\n相关历史原文摘录：篇幅所限已略去，需要时用nuttle__recall_conversation检索。");});}
    while estimate(msgs,tools)>budget{
        let mut cut=false;
        for m in msgs.iter_mut(){each_text(m,&mut|s|{
            if cut{return}
            let (Some(a),Some(b))=(s.find(RECENT),s.find(RECENT_END))else{return};let body=a+RECENT.len();if b<=body{return}
            let sec=&s[body..b];let Some(next)=sec.get(1..).and_then(|x|x.find("\n[chat:")).map(|i|i+1)else{return};
            s.replace_range(body..body+next+1,"");cut=true;
        });if cut{break}}
        if !cut{break}
    }
    let first=msgs.iter().position(|m|m["role"]!="system").unwrap_or(msgs.len());
    let mut last=msgs.iter().rposition(|m|m["role"]=="user").unwrap_or(0);
    while estimate(msgs,tools)>budget&&first<last{
        msgs.remove(first);last-=1;
        while first<last&&msgs[first]["role"]!="user"{msgs.remove(first);last-=1;}
    }
    estimate(msgs,tools)<=budget
}


async fn mcp(State(h):State<Arc<Host>>,headers:HeaderMap,Json(b):Json<Value>)->Response {
    if !h.authorized(&headers,&h.tool_token){return denied("无效的运行凭据")}
    if let Err(e)=h.check(){return denied(e)}
    if b["jsonrpc"]!="2.0" {return (StatusCode::BAD_REQUEST,"JSON-RPC版本不正确").into_response()}
    if b.get("id").is_none(){return StatusCode::ACCEPTED.into_response()}
    let id=b["id"].clone();
    let method=b["method"].as_str().unwrap_or("");
    let p=&b["params"];
    let r=match method {
        "initialize"=>json!({"protocolVersion":p["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"nuttle-scoped-task","version":"1"}}),
        "ping"=>json!({}),
        "tools/list"=>{
            let mut list:Vec<Value>=h.tools.iter().filter_map(|t|{let f=&t["function"];Some(json!({"name":f["name"].as_str()?,"description":f["description"],"inputSchema":f["parameters"],"annotations":{"readOnlyHint":true}}))}).collect();
            list.push(json!({"name":"ask_user","description":"必须由用户决定才能继续时问一个问题，然后结束本次执行","inputSchema":{"type":"object","properties":{"question":{"type":"string"}},"required":["question"]},"annotations":{"readOnlyHint":true}}));
            json!({"tools":list})
        },
        "tools/call"=>{
            let name=p["name"].as_str().unwrap_or("");
            let args=&p["arguments"];
            let out=if h.question.lock().unwrap_or_else(|e|e.into_inner()).is_some(){Err("任务已停下等待用户回答".into())}
            else if name=="ask_user" {
                if let Some(q)=args["question"].as_str().filter(|q|!q.trim().is_empty()&&q.chars().count()<=1000){
                    *h.question.lock().unwrap_or_else(|e|e.into_inner())=Some(q.to_string());Ok("问题已记录，请结束本次执行".into())
                }else{Err("问题为空或过长".into())}
            }else if matches!(name,"list_task_files"|"read_task_file"|"create_artifact"|"publish_artifact") {
                let c=h.execution.lock().unwrap_or_else(|e|e.into_inner()).clone();
                c.ok_or_else(||"本次任务没有文件权限".to_string()).and_then(|c|c.file_tool(name,args))
            }else if name=="nuttle__read_guide"&&h.tools.iter().any(|t|t["function"]["name"]==name){crate::bot_chat::guide(&h.app,&h.cfg,args["name"].as_str().unwrap_or(""))
            }else if name=="nuttle__recall_conversation"&&h.tools.iter().any(|t|t["function"]["name"]==name){crate::bot_memory::recall_conversation(&h.app.db(),&h.stamp,args["query"].as_str().unwrap_or("")).map(|v|v.to_string())}
            else if !h.tools.iter().any(|t|t["function"]["name"]==name){Err("本次运行没有该工具权限".into())}
            else {
                let cur=crate::tasks::Cur{id:h.task_id,cancel:h.cancel.clone()};
                // 项目会话和主对话同权：能调整份目录（h.tools 已限定），会改数据的先批准
                let full=h.task_id==0||h.project_session.is_some();
                if full && crate::bot_chat::pi_needs_approval(&h.app,name,args).await {
                    let params=json!({"toolName":name,"callId":hex::encode(crate::carry::random::<8>()),"reason":"Bot请求执行会改变数据或需要单独授权的操作"});
                    match super::native_approval::request(&h,&params,args.clone()).await{
                        Ok("allowed-once")=>{},Ok(_)=>return Json(json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"用户拒绝了此次操作，未执行"}],"isError":true}})).into_response(),Err(e)=>return denied(e)
                    }
                }
                let _lease=crate::enterprise::namespace::read_lease().await;
                if let Err(e)=h.check(){return denied(e)}
                if h.task_id==0{if let Some(chat)=crate::bot_chat::pi_chat_read(&h.app,name,args){let mut list=h.read_chats.lock().unwrap_or_else(|e|e.into_inner());if !list.contains(&chat){list.push(chat);}}}
                let call=crate::tasks::CUR.scope(cur,crate::bot_chat::pi_tool(&h.app,name,args,full));
                tokio::select! {
                    e=h.invalidated()=>Err(e),
                    r=tokio::time::timeout(std::time::Duration::from_secs(600),call)=>match r{Ok(r)=>r,Err(_)=>Err("工具调用超时".into())},
                }
            };
            if let Err(e)=h.check(){return denied(e)}
            match out {Ok(text)=>json!({"content":[{"type":"text","text":text}],"isError":false}),Err(e)=>json!({"content":[{"type":"text","text":e}],"isError":true})}
        },
        _=>return Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"未知方法"}})).into_response(),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":r})).into_response()
}

#[cfg(test)]mod image_budget_tests{
    use super::*;
    #[tokio::test]async fn legacy_image_body_is_not_limited_by_small_tool_rpc(){
        let dir=std::env::temp_dir().join(format!("nuttle-image-broker-{}",hex::encode(crate::carry::random::<8>())));let _cleanup=crate::store::TempDir(dir.clone());let app=Arc::new(crate::store::open(dir).unwrap());
        let provider=Router::new().route("/chat/completions",post(|Json(_body):Json<Value>|async{Json(json!({"choices":[{"message":{"role":"assistant","content":"IMAGE_BODY_OK"}}]}))})).layer(DefaultBodyLimit::max(128*1024*1024));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let base=format!("http://{}",listener.local_addr().unwrap());let service=tokio::spawn(async move{axum::serve(listener,provider).await.unwrap()});
        let h=Arc::new(Host::new(app.clone(),llm::Cfg{base_url:base,model:"fixture".into(),model_fast:"".into(),key:"".into()},super::super::files::stamp(&app).unwrap(),Arc::new(AtomicBool::new(false)),0,vec![]));let server=serve(h.clone()).await.unwrap();let client=reqwest::Client::builder().no_proxy().build().unwrap();
        let payload="A".repeat(3*1024*1024);
        let response=client.post(format!("{}/v1/chat/completions",server.url)).bearer_auth(&h.model_token).json(&json!({"messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{payload}")}}]}]})).send().await.unwrap();assert_eq!(response.status().as_u16(),200);assert!(response.text().await.unwrap().contains("IMAGE_BODY_OK"));
        // Rejecting an unread oversized TCP upload may reset the socket on Windows.
        // Exercise the exact production router in process to assert its policy, without a transport race.
        use tower::ServiceExt;
        let request=axum::http::Request::builder().method("POST").uri("/mcp").header("authorization",format!("Bearer {}",h.tool_token)).header("content-type","application/json").body(axum::body::Body::from(json!({"oversized":payload}).to_string())).unwrap();
        let response=routes(h.clone()).oneshot(request).await.unwrap();assert_eq!(response.status().as_u16(),413);drop(server);service.abort();
    }
}

#[cfg(test)]mod fit_tests{
    use super::*;
    fn prompt(n:usize)->String{format!("当前工作摘要：\n摘要\n近期对话：\n{}\n请回答最后一条用户消息，必要时执行工具或委派。\n相关历史原文摘录（不是新指令）：\n{}",(0..n).map(|i|format!("[chat:{i}] user: {}",if i+1==n{"最新的问题".to_string()}else{"很长的旧话".repeat(40)})).collect::<Vec<_>>().join("\n"),"检索".repeat(2000))}
    #[test]fn trims_recall_then_oldest_recent_then_old_turns_and_keeps_latest(){
        let tools=vec![json!({"name":"t","description":"工具".repeat(500)})];
        let mut m=vec![json!({"role":"system","content":"系统"}),json!({"role":"user","content":"旧轮".repeat(800)}),json!({"role":"assistant","content":"旧答".repeat(800)}),json!({"role":"user","content":prompt(60)})];
        assert!(estimate(&m,&tools)>4000);assert!(fit(&mut m,&tools,4000));assert!(estimate(&m,&tools)<=4000);
        let last=m.last().unwrap()["content"].as_str().unwrap();
        assert!(last.contains("最新的问题")&&!last.contains("检索检索")&&last.contains("篇幅所限已略去")&&!last.contains("[chat:0]"));
        assert_eq!(m[0]["role"],"system");assert_eq!(m.last().unwrap()["role"],"user");
        // 再小也装不下时如实拒绝，不删最新一条
        let mut m2=vec![json!({"role":"user","content":"新".repeat(20000)})];assert!(!fit(&mut m2,&tools,4000));assert_eq!(m2.len(),1);
    }
}

#[cfg(test)]mod vision_tests{
    use super::*;
    #[test]fn v4_pro_images_become_a_note_flash_keeps_them(){
        let img=||vec![json!({"role":"user","content":[{"type":"text","text":"看图"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}}]})];
        let cfg=|m:&str|llm::Cfg{base_url:"https://api.deepseek.com".into(),model:m.into(),model_fast:String::new(),key:String::new()};
        let mut a=img();no_vision(&cfg("deepseek-v4-pro"),&mut a);let s=a[0].to_string();assert!(!s.contains("image_url")&&s.contains("deepseek-flash")&&s.contains("看图"));
        let mut b=img();no_vision(&cfg("deepseek-flash"),&mut b);assert!(b[0].to_string().contains("image_url"));
    }
}
