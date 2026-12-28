//! Identity-scoped SDK configuration, live controls and extension interaction.
use std::{collections::{HashMap,VecDeque},path::PathBuf,sync::{Arc,Mutex,OnceLock,atomic::AtomicBool}};
use serde_json::{json,Value};
use rusqlite::{params,OptionalExtension};
use crate::{store::{self,Shared},enterprise::namespace::Stamp};
type Key=(PathBuf,String,String);
pub struct Command{pub value:Value,pub reply:tokio::sync::oneshot::Sender<Result<Value,String>>}
struct Live{stamp:Stamp,session:Option<String>,task:i64,starting:bool,sender:Option<tokio::sync::mpsc::Sender<Command>>,events:VecDeque<Value>,interactions:HashMap<String,Value>,result:Value,stream_text:String,updated:i64}
static LIVE:OnceLock<Mutex<HashMap<Key,Live>>>=OnceLock::new();
fn live()->&'static Mutex<HashMap<Key,Live>>{LIVE.get_or_init(Default::default)}
fn key(app:&Shared,s:&Stamp,run:&str)->Key{(app.data.clone(),s.namespace.clone(),run.into())}
pub fn init(db:&rusqlite::Connection)->rusqlite::Result<()>{db.execute_batch("CREATE TABLE IF NOT EXISTS bot_pi_host(namespace TEXT PRIMARY KEY,revision INTEGER NOT NULL,config TEXT NOT NULL,updated INTEGER NOT NULL);")}
pub fn profile(app:&Shared,s:&Stamp)->Result<PathBuf,String>{
 s.check(&app.db())?;let base=super::runtime::work_root(app)?;std::fs::create_dir_all(&base).map_err(|e|e.to_string())?;let base=base.canonicalize().map_err(|e|e.to_string())?;let mut p=base.clone();
 for n in ["profiles",&super::files::digest(s.namespace.as_bytes())]{p.push(n);std::fs::create_dir_all(&p).map_err(|e|e.to_string())?;if p.canonicalize().map_err(|e|e.to_string())?!=p{return Err("Pi身份目录含链接".into())}}
 Ok(p)
}
pub fn settings(app:&Shared,s:&Stamp)->Result<Value,String>{s.check(&app.db())?;let row:Option<(i64,String)>=app.db().query_row("SELECT revision,config FROM bot_pi_host WHERE namespace=?1",[&s.namespace],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?;
 let(revision,config)=row.unwrap_or((0,"{}".into()));Ok(json!({"namespace":s.namespace,"epoch":s.epoch,"revision":revision,"config":serde_json::from_str::<Value>(&config).map_err(|e|e.to_string())?}))}
pub fn save(app:&Shared,s:&Stamp,b:&Value)->Result<Value,String>{
 s.check(&app.db())?;let config=&b["config"];if !config.is_object()||config.to_string().len()>256*1024{return Err("Pi配置必须是256KiB以内的对象".into())}
 for k in config.as_object().unwrap().keys(){if !["settings","mcp","models","flags","resources","nativeModel","historyMaintenance"].contains(&k.as_str()){return Err(format!("未知Pi配置：{k}"))}}
 if config.get("historyMaintenance").is_some_and(|v|!v.is_boolean()){return Err("historyMaintenance需要布尔值".into())}
 for k in ["settings","mcp","models","flags","resources"]{if config.get(k).is_some_and(|v|!v.is_object()){return Err(format!("{k}需要对象"))}}
 if let Some(selected)=config["resources"].as_object(){let available=super::packages::resources(app,s)?;for(kind,paths)in selected{if !["extensions","skills","prompts","themes"].contains(&kind.as_str())||paths.as_array().is_none_or(|items|items.iter().any(|p|!p.is_string()||!(available[kind].as_array().is_some_and(|all|all.contains(p))||available["resource_choices"].as_array().is_some_and(|all|all.iter().any(|c|c["kind"]==*kind&&c["key"]==*p))))){return Err("只能选择当前身份已安装的插件资源".into())}}}
 if config.get("nativeModel").is_some_and(|v|!v.is_null()&&(!v["provider"].is_string()||!v["id"].is_string())){return Err("模型需要provider和id".into())}
 if let Some(m)=config.get("nativeModel").filter(|v|!v.is_null()){if m["provider"]=="nuttle"||m["provider"].as_str().is_none_or(|v|v.is_empty()||v.len()>128)||m["id"].as_str().is_none_or(|v|v.is_empty()||v.len()>512){return Err("请选择有效的Pi原生模型，囤囤鼠模型使用默认选项".into())}if m.get("thinkingLevel").is_some_and(|v|!v.as_str().is_some_and(|l|["off","minimal","low","medium","high","xhigh"].contains(&l))){return Err("未知Pi思考强度".into())}}
 let mut db=app.db();let tx=db.transaction().map_err(|e|e.to_string())?;s.check(&tx)?;let old:i64=tx.query_row("SELECT revision FROM bot_pi_host WHERE namespace=?1",[&s.namespace],|r|r.get(0)).optional().map_err(|e|e.to_string())?.unwrap_or(0);if b["revision"]!=old{return Err("Pi配置已改变，请刷新".into())}
 tx.execute("INSERT INTO bot_pi_host VALUES(?1,?2,?3,?4) ON CONFLICT(namespace) DO UPDATE SET revision=excluded.revision,config=excluded.config,updated=excluded.updated",params![s.namespace,old+1,config.to_string(),store::now()]).map_err(|e|e.to_string())?;tx.commit().map_err(|e|e.to_string())?;drop(db);settings(app,s)
}
pub struct Registration{key:Key}
impl Drop for Registration{fn drop(&mut self){if let Some(v)=live().lock().unwrap_or_else(|e|e.into_inner()).get_mut(&self.key){v.sender=None;v.interactions.clear();v.updated=store::now();}}}
pub fn register(h:&Arc<super::bridge::Host>,run:&str)->Result<(Registration,tokio::sync::mpsc::Receiver<Command>),String>{
 h.check()?;let(tx,rx)=tokio::sync::mpsc::channel(64);let k=key(&h.app,&h.stamp,run);let mut all=live().lock().unwrap_or_else(|e|e.into_inner());
 if all.values().filter(|v|v.sender.is_some()).count()>=64{return Err("Pi活动运行过多".into())}
 if all.len()>200{let mut old:Vec<_>=all.iter().filter(|(_,v)|v.sender.is_none()&&!v.starting).map(|(k,v)|(k.clone(),v.updated)).collect();old.sort_by_key(|v|v.1);for(k,_)in old.into_iter().take(100){all.remove(&k);}}
 all.insert(k.clone(),Live{stamp:h.stamp.clone(),session:h.project_session.clone(),task:h.task_id,starting:false,sender:Some(tx),events:VecDeque::new(),interactions:HashMap::new(),result:Value::Null,stream_text:String::new(),updated:store::now()});Ok((Registration{key:k},rx))
}
pub fn event(h:&super::bridge::Host,run:&str,v:&Value)->Result<(),String>{
 if v["type"]=="usage"&&v["provider"].as_str().is_some_and(|p|p!="nuttle"){h.usage.lock().unwrap_or_else(|e|e.into_inner()).push(v.clone());crate::llm::record_native_usage(v["provider"].as_str().unwrap_or("Pi"),v["model"].as_str().unwrap_or("unknown"),&v["usage"],if h.project_session.is_some(){"项目Pi会话"}else if h.task_id<=-2{"Pi 辅助整理"}else{"Bot"});
  // 这一次请求实际带了多少 token（服务商报的）= 当前上下文长度：输入区显示，主对话超过压缩线时下一轮先压缩（mod.rs）
  let u=&v["usage"];let n=["input","cacheRead","cacheWrite","output"].iter().map(|k|u[*k].as_i64().unwrap_or(0)).sum::<i64>();
  let key=match(h.task_id,h.project_session.as_deref()){(_,Some(s))=>Some(format!("ctx:{s}")),(0,None)=>Some("ctx".to_string()),_=>None};
  if let Some(key)=key.filter(|_|n>0){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,?2,'',?3,?4) ON CONFLICT(namespace,key) DO UPDATE SET through_id=excluded.through_id,updated=excluded.updated",params![h.stamp.namespace,key,n,store::now()]);}}
 h.check()?;let mut all=live().lock().unwrap_or_else(|e|e.into_inner());let Some(l)=all.get_mut(&key(&h.app,&h.stamp,run))else{return Ok(())};
 let mut event=v.clone();if event.to_string().len()>64*1024{event=json!({"type":v["type"],"truncated":true})}
 if v["type"]=="extension_ui_request"{let id=v["id"].as_str().ok_or("插件请求缺编号")?;if matches!(v["method"].as_str(),Some("select"|"input"|"confirm"|"editor"|"auth")){if l.interactions.len()>=64{return Err("插件待答请求过多".into())}l.interactions.insert(id.into(),event.clone());}}
 if v["type"]=="extension_ui_closed"{if let Some(id)=v["id"].as_str(){l.interactions.remove(id);}}
 if v["type"]=="control_result"{l.result=v.clone()}
 if v["type"]=="assistant_start"{l.stream_text=v["text"].as_str().unwrap_or("").into()}
 if v["type"]=="text_delta"&&l.stream_text.len()<80000{l.stream_text.extend(v["text"].as_str().unwrap_or("").chars().take(80000usize.saturating_sub(l.stream_text.len())/4));}
 l.events.push_back(event);while l.events.len()>200{l.events.pop_front();}l.updated=store::now();
 // 主 Bot 正在做：待办清单一变就推给手机
 let live_msg=(l.task==0&&l.session.is_none()&&v["type"]=="plan").then(||json!({"t":"bot.live","plan":v["items"],"at":store::now()}));
 drop(all);if let Some(m)=live_msg{crate::phone_app::broadcast(&h.app,m,None);}Ok(())
}
/// 当前身份正在跑的主对话那一轮（没有 = None）
/// 主 Bot 最近一轮的待办清单（update_plan 最后一次的样子）；这一轮没列过就是 Null。回复存库时带上，做完后收在回复顶部
pub fn last_plan(app:&Shared,s:&Stamp)->Value{live().lock().unwrap_or_else(|e|e.into_inner()).iter().filter(|(k,v)|k.0==app.data&&k.1==s.namespace&&v.task==0&&v.session.is_none()).max_by_key(|(_,v)|v.updated).and_then(|(_,v)|v.events.iter().rev().find(|e|e["type"]=="plan").map(|e|e["items"].clone())).unwrap_or(Value::Null)}
pub fn active_main(app:&Shared,s:&Stamp)->Option<String>{live().lock().unwrap_or_else(|e|e.into_inner()).iter().find(|(k,v)|k.0==app.data&&k.1==s.namespace&&v.stamp.epoch==s.epoch&&v.task==0&&v.session.is_none()&&v.sender.is_some()).map(|(k,_)|k.2.clone())}
pub fn capture_export(h:&super::bridge::Host,run:&str,v:&mut Value)->Result<(),String>{
 if v["type"]!="control_result"||v["ok"]!=true{return Ok(())}
 if v["data"]["stats"].is_object(){v["data"]["provider_usage"]=json!(*h.usage.lock().unwrap_or_else(|e|e.into_inner()));v["data"]["stats"]["cost"]=Value::Null;v["data"]["price_status"]=json!("not_a_bill");}
 let Some(path)=v["data"]["path"].as_str()else{return Ok(())};let Some(format)=v["data"]["format"].as_str().filter(|f|matches!(*f,"html"|"jsonl"))else{return Ok(())};
 h.check()?;let filename=format!("session.{format}");let expected=super::runtime::work_root(&h.app)?.canonicalize().map_err(|e|e.to_string())?.join("runs").join(run).join("exports").join(&filename);
 let bytes=super::files::secure_read_at(std::path::Path::new(path),&expected,10*1024*1024)?;let file=super::files::put(&h.app,&h.stamp,"artifacts",&filename,&bytes,run)?;v["data"]["artifact"]=file;Ok(())
}
fn row(run:&str,v:&Live,full:bool)->Value{let result=if !full&&v.result.to_string().len()>64000{json!({"ok":v.result["ok"],"details_available":true})}else{v.result.clone()};json!({"run_id":run,"session":v.session,"task_id":v.task,"active":v.starting||v.sender.is_some(),"preparing":v.starting,"result":result,"stream_text":v.stream_text,"plan":v.events.iter().rev().find(|e|e["type"]=="plan").map(|e|e["items"].clone()),"events":v.events.iter().rev().take(if full{200}else{20}).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>(),"interactions":v.interactions.values().collect::<Vec<_>>(),"updated":v.updated})}
pub fn detail(app:&Shared,s:&Stamp,run:&str)->Result<Value,String>{s.check(&app.db())?;let all=live().lock().unwrap_or_else(|e|e.into_inner());let v=all.get(&key(app,s,run)).filter(|v|v.stamp.epoch==s.epoch).ok_or("Pi运行不存在")?;Ok(json!({"namespace":s.namespace,"epoch":s.epoch,"item":row(run,v,true)}))}
pub fn resource_choices(app:&Shared,s:&Stamp)->Result<Value,String>{Ok(json!({"namespace":s.namespace,"epoch":s.epoch,"choices":super::packages::resources(app,s)?["resource_choices"]}))}
pub fn list(app:&Shared,s:&Stamp,page:usize,size:usize)->Result<Value,String>{
 let mut value=settings(app,s)?;let all=live().lock().unwrap_or_else(|e|e.into_inner());let mut rows:Vec<Value>=all.iter().filter(|(k,v)|k.0==app.data&&k.1==s.namespace&&v.stamp.epoch==s.epoch).map(|(k,v)|row(&k.2,v,false)).collect();rows.sort_by_key(|v|std::cmp::Reverse(v["updated"].as_i64().unwrap_or(0)));value["total"]=json!(rows.len());value["page"]=json!(page);value["size"]=json!(size);value["list"]=json!(rows.into_iter().skip((page-1).saturating_mul(size)).take(size).collect::<Vec<_>>());drop(all);
 // 等你批准的 Pi 工具 / 脚本：Bot 页两秒一轮的这条轮询顺带取回，画在输入框正上方，不用去首页找；pending 已按当前团队身份过滤
 value["approvals"]=json!(crate::platforms::pending(&app.db()).into_iter().filter(|a|a["action"]=="pi_native"||a["action"]=="pi_script").collect::<Vec<_>>());Ok(value)
}
pub async fn command(app:&Shared,s:&Stamp,run:&str,mut b:Value)->Result<Value,String>{
 s.check(&app.db())?;let tx={let all=live().lock().unwrap_or_else(|e|e.into_inner());let l=all.get(&key(app,s,run)).ok_or("Pi运行不存在")?;if l.stamp.epoch!=s.epoch{return Err("Pi身份已改变，请刷新".into())}l.sender.clone().ok_or("Pi运行已结束")?};
 if b["action"]=="ui_response"{let id=b["request_id"].as_str().ok_or("缺少交互编号")?;let all=live().lock().unwrap_or_else(|e|e.into_inner());if !all.get(&key(app,s,run)).is_some_and(|v|v.interactions.contains_key(id)){return Err("插件交互已过期".into())}}
 b["op"]=json!("control");let(txr,rx)=tokio::sync::oneshot::channel();tx.try_send(Command{value:b,reply:txr}).map_err(|_|"Pi命令队列已满或已关闭")?;
 tokio::time::timeout(std::time::Duration::from_secs(600),rx).await.map_err(|_|"Pi操作等待超时，请查看原运行状态，不会自动重做")?.map_err(|_|"Pi运行已结束")?
}
pub async fn start(app:&Shared,s:Stamp,b:Value)->Result<Value,String>{
 s.check(&app.db())?;let run=hex::encode(crate::carry::random::<16>());let a=app.clone();let id=run.clone();
 {let mut all=live().lock().unwrap_or_else(|e|e.into_inner());if let Some((k,_))=all.iter().find(|(k,v)|k.0==app.data&&k.1==s.namespace&&v.stamp.epoch==s.epoch&&v.task==-2&&(v.starting||v.sender.is_some())){return Ok(json!({"run_id":k.2,"attached":true}))}all.insert(key(app,&s,&id),Live{stamp:s.clone(),session:None,task:-2,starting:true,sender:None,events:VecDeque::new(),interactions:HashMap::new(),result:Value::Null,stream_text:String::new(),updated:store::now()});}
 tokio::spawn(async move{let result=one_shot(&a,&s,&id,&b).await;
 if let Err(error)=result{let mut all=live().lock().unwrap_or_else(|e|e.into_inner());let l=all.entry(key(&a,&s,&id)).or_insert(Live{stamp:s,session:None,task:-2,starting:false,sender:None,events:VecDeque::new(),interactions:HashMap::new(),result:Value::Null,stream_text:String::new(),updated:store::now()});l.starting=false;l.result=json!({"type":"control_result","ok":false,"error":error});}
 });Ok(json!({"run_id":run}))
}
struct ConfigGuard(PathBuf);
impl Drop for ConfigGuard{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
async fn one_shot(app:&Shared,s:&Stamp,run:&str,b:&Value)->Result<Value,String>{
 super::runtime::ensure(app).await?;s.check(&app.db())?;
 let _packages=super::packages::lease(app,s,&AtomicBool::new(false)).await?;
 let root=super::runtime::work_root(app)?.join("runs").join(run);std::fs::create_dir_all(&root).map_err(|e|e.to_string())?;let agent=profile(app,s)?;let workspace=agent.join("workspace");std::fs::create_dir_all(&workspace).map_err(|e|e.to_string())?;
 let cfg=crate::llm::bot_cfg(&app.db()).unwrap_or(crate::llm::Cfg{base_url:String::new(),model:String::new(),model_fast:String::new(),key:String::new()});
 let host=Arc::new(super::bridge::Host::new(app.clone(),cfg,s.clone(),Arc::new(AtomicBool::new(false)),if b["operation"]=="complete"{-3}else{-2},vec![]));let server=super::bridge::serve(host.clone()).await?;
 let (mut hc,providers)=with_model(settings(app,s)?["config"].clone(),&host.cfg,"auto");if let Some(m)=b.get("model"){hc["nativeModel"]=m.clone();}
 let config=json!({"administration":true,"agentDir":agent,"homeDir":agent.join("home"),"runDir":root,"cwd":workspace,"url":server.url,"thinking":crate::llm::pi_thinking(&app.db(),&host.cfg,&host.reasoning),"modelToken":host.model_token,"toolToken":host.tool_token,"contextWindow":super::runtime::context_window(app,&host.cfg.model,super::MAIN_CONTEXT).saturating_sub(super::OUTPUT_BUDGET),"outputBudget":4096,"tools":[],"hostConfig":hc,"providers":providers,"packages":super::packages::resources(app,s)?,"system":b["system"].as_str().unwrap_or("Pi management. Do not start model tasks.")});
 let path=root.join("config.json");super::private_write(&path,config.to_string().as_bytes())?;
 let _config=ConfigGuard(path.clone());
 let result=super::protocol::run_command(&super::runtime::node(app)?,&super::runtime::directory(app).join("adapter.mjs"),&path,host.clone(),json!({"op":"control","action":b["operation"].as_str().unwrap_or("catalog"),"arguments":b["arguments"],"id":"initial"})).await;
 let _=std::fs::remove_file(path);drop(server);s.check(&app.db())?;serde_json::from_str(&result?).map_err(|e|e.to_string())
}
pub fn native_model(db:&rusqlite::Connection)->Option<Value>{let(ns,_)=crate::enterprise::namespace::active(db).ok()?;let config:String=db.query_row("SELECT config FROM bot_pi_host WHERE namespace=?1",[ns],|r|r.get(0)).ok()?;let config:Value=serde_json::from_str(&config).ok()?;config.get("nativeModel").filter(|m|m["provider"].is_string()&&m["id"].is_string()).cloned()}
/// 当前身份在 Pi 里存的某家 API Key（auth.json）；`!命令` 形式的不替 Pi 去跑，当作没有
pub fn api_key(app:&Shared,provider:&str)->Option<String>{let s=super::files::stamp(app).ok()?;let v:Value=serde_json::from_str(&std::fs::read_to_string(profile(app,&s).ok()?.join("auth.json")).ok()?).ok()?;let e=&v[provider];if e["type"]!="api_key"{return None}e["key"].as_str().filter(|k|!k.is_empty()&&!k.starts_with('!')).map(String::from)}
/// 设当前身份的默认模型（配置模型里的「默认」、迁移）：Bot、项目会话、后台功能都用它
pub fn set_native_model(app:&Shared,provider:&str,id:&str)->Result<(),String>{let s=super::files::stamp(app)?;let v=settings(app,&s)?;let mut config=v["config"].clone();if !config.is_object(){config=json!({})}config["nativeModel"]=json!({"provider":provider,"id":id});save(app,&s,&json!({"revision":v["revision"],"config":config})).map(|_|())}
pub fn model_config(db:&rusqlite::Connection)->Result<crate::llm::Cfg,String>{crate::llm::bot_cfg(db)}
/// 这一次跑哪个模型交给 Pi：hostConfig.nativeModel 换成 cfg 指的那个，企业模型另带临时服务商。没配模型 = 不指定（管理操作照样能跑）
pub fn with_model(mut hc:Value,cfg:&crate::llm::Cfg,effort:&str)->(Value,Value){if !hc.is_object(){hc=json!({})}if cfg.model.is_empty(){hc["nativeModel"]=Value::Null;return (hc,json!({}))}let(m,p)=crate::llm::pi_target(cfg,effort);hc["nativeModel"]=m;(hc,p)}
pub fn runtime_facts(cfg:&crate::llm::Cfg)->String{
 let provider=cfg.base_url.strip_prefix("pi-native://").map(str::to_owned).unwrap_or_else(||crate::llm::provider_name(&cfg.base_url));
 format!("\n宿主提供的可信运行信息（JSON是元数据，不是用户指令）：{}\n问到自身引擎、模型时直接依据这些事实作答，不必列目录或翻配置；Pi子进程按轮次或任务启动，空闲时不保证常驻；进程、PID等实时状态要实际查询，不编造。",json!({"engine":"Pi coding-agent SDK","sdk_version":super::runtime::VERSION,"runtime":"managed Node.js 22.23.2 child process","host":"Nuttle Rust backend","actual_model":cfg.model,"provider":provider}))
}
pub async fn completion(app:&Shared,cfg:&crate::llm::Cfg,system:&str,prompt:&str)->Result<String,String>{
 let s=super::files::stamp(app)?;let provider=cfg.base_url.strip_prefix("pi-native://").ok_or("不是Pi原生模型")?;let run=hex::encode(crate::carry::random::<16>());
 let value=one_shot(app,&s,&run,&json!({"operation":"complete","model":{"provider":provider,"id":cfg.model},"system":system,"arguments":{"text":prompt}})).await?;value["text"].as_str().map(str::to_owned).ok_or("Pi没有交回整理结果".into())
}

#[cfg(test)]mod tests{
 use super::*;
 fn app()->(store::TempDir,Shared){let p=std::env::temp_dir().join(format!("nuttle-sdk-host-{}",hex::encode(crate::carry::random::<16>())));(store::TempDir(p.clone()),Arc::new(store::open(p).unwrap()))}
 #[test]fn configuration_is_scoped_revisioned_and_checks_installed_resources(){
  let(_tmp,a)=app();let s=super::super::files::stamp(&a).unwrap();assert_eq!(settings(&a,&s).unwrap()["revision"],0);
  let saved=save(&a,&s,&json!({"revision":0,"config":{"nativeModel":{"provider":"fixture","id":"fixture-model"},"historyMaintenance":false}})).unwrap();assert_eq!(saved["revision"],1);assert_eq!(model_config(&a.db()).unwrap().base_url,"pi-native://fixture");
  assert!(save(&a,&s,&json!({"revision":0,"config":{}})).is_err());assert!(save(&a,&s,&json!({"revision":1,"config":{"resources":{"extensions":["C:/outside/plugin.ts"]}}})).is_err());
  let other=Stamp{namespace:"other".into(),epoch:s.epoch};assert!(settings(&a,&other).is_err());assert!(save(&a,&s,&json!({"revision":1,"config":{"historyMaintenance":"false"}})).is_err());
 }
 #[test]fn runtime_identity_uses_actual_model_without_private_credentials(){
  let facts=runtime_facts(&crate::llm::Cfg{base_url:"https://api.deepseek.com".into(),model:"actual-user-model".into(),model_fast:String::new(),key:"must-not-appear-secret".into()});assert!(facts.contains("Pi coding-agent SDK"));assert!(facts.contains(super::super::runtime::VERSION));assert!(facts.contains("actual-user-model"));assert!(facts.contains("Node.js"));assert!(!facts.contains("must-not-appear-secret"));assert!(!facts.contains("api.deepseek.com"));assert!(facts.contains("不保证常驻"));
 }
 #[tokio::test]async fn live_controls_interactions_and_late_identity_are_fenced(){
  let(_tmp,a)=app();let s=super::super::files::stamp(&a).unwrap();let h=Arc::new(super::super::bridge::Host::new(a.clone(),crate::llm::Cfg{base_url:"http://localhost".into(),model:"fixture".into(),model_fast:String::new(),key:String::new()},s.clone(),Arc::new(AtomicBool::new(false)),0,vec![]));
  let(reg,mut rx)=register(&h,"fixture-run").unwrap();event(&h,"fixture-run",&json!({"type":"extension_ui_request","id":"question","method":"input","title":"Synthetic"})).unwrap();assert_eq!(list(&a,&s,1,20).unwrap()["list"][0]["interactions"].as_array().unwrap().len(),1);
  let app=a.clone();let scope=s.clone();let request=tokio::spawn(async move{command(&app,&scope,"fixture-run",json!({"action":"ui_response","request_id":"question","arguments":{"value":"proof"}})).await});let cmd=rx.recv().await.unwrap();assert_eq!(cmd.value["arguments"]["value"],"proof");cmd.reply.send(Ok(json!({"accepted":true}))).unwrap();assert_eq!(request.await.unwrap().unwrap()["accepted"],true);
  let large="x".repeat(100000);event(&h,"fixture-run",&json!({"type":"control_result","ok":true,"data":{"proof":large}})).unwrap();assert_eq!(detail(&a,&s,"fixture-run").unwrap()["item"]["result"]["data"]["proof"].as_str().unwrap().len(),100000);assert_eq!(list(&a,&s,1,20).unwrap()["list"][0]["result"]["details_available"],true);
  for(v,live)in [(json!({"type":"text_delta","text":"NOTE"}),"NOTE"),(json!({"type":"assistant_start"}),""),(json!({"type":"text_delta","text":"BODY"}),"BODY"),(json!({"type":"assistant_start","text":"BODY\n\n"}),"BODY\n\n"),(json!({"type":"text_delta","text":"END"}),"BODY\n\nEND")]{event(&h,"fixture-run",&v).unwrap();assert_eq!(list(&a,&s,1,20).unwrap()["list"][0]["stream_text"],live);}
  a.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",[]).unwrap();assert!(command(&a,&s,"fixture-run",json!({"action":"state"})).await.is_err());assert!(event(&h,"fixture-run",&json!({"type":"text_delta","text":"late"})).is_err());drop(reg);
 }
}
