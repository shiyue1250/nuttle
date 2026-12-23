//! Exact-script approvals and native sandbox adapter. Never a generic shell broker.
use std::{collections::{BTreeMap,HashMap},path::{Path,PathBuf},sync::{Arc,Mutex,Weak,OnceLock,atomic::{AtomicBool,Ordering}}};
use serde_json::{json,Value};
use crate::{store::{self,Shared},enterprise::namespace::{self,Stamp}};
use super::files;

static ACTIVE:OnceLock<Mutex<HashMap<String,Weak<Context>>>>=OnceLock::new();
fn active()->&'static Mutex<HashMap<String,Weak<Context>>>{ACTIVE.get_or_init(Default::default)}
struct Ticket {id:i64,request:Value,script_hash:String,input_hashes:Vec<String>,state:&'static str,expires:i64,output:PathBuf}
pub struct Context {
    app:Shared,stamp:Stamp,cancel:Arc<AtomicBool>,closed:AtomicBool,
    run:String,task:i64,workspace:PathBuf,pub inputs:Vec<Value>,
    tickets:Mutex<BTreeMap<String,Ticket>>,artifacts:Mutex<Vec<Value>>,script_failure:Mutex<Option<String>>,
    table_success:AtomicBool,
    table_failure:AtomicBool,
    started:std::time::SystemTime,
}
impl Context {
    pub fn new(app:Shared,stamp:Stamp,cancel:Arc<AtomicBool>,run:String,task:i64,workspace:PathBuf,prompt:&str)->Result<Arc<Self>,String>{
        let mut inputs=vec![];
        for word in prompt.split_whitespace(){if let Some(id)=word.strip_prefix("nuttle-input:"){
            if inputs.iter().any(|v:&Value|v["id"]==id){continue}
            if inputs.len()==4{return Err("一次最多4个文件".into())}
            let(mut meta,bytes)=files::get(&app,&stamp,"inputs",id)?;
            let rel=PathBuf::from("inputs").join(id).join(files::name(meta["name"].as_str().ok_or("文件名缺失")?)?);
            let path=workspace.join(&rel);std::fs::create_dir_all(path.parent().ok_or("输入目录无效")?).map_err(|e|e.to_string())?;
            super::private_write(&path,&bytes)?;
            meta["workspace_path"]=json!(rel.to_string_lossy().replace('\\',"/"));inputs.push(meta);
        }}
        let ctx=Arc::new(Self{app,stamp,cancel,closed:AtomicBool::new(false),run:run.clone(),task,workspace,inputs,tickets:Mutex::new(BTreeMap::new()),artifacts:Mutex::new(vec![]),script_failure:Mutex::new(None),table_success:AtomicBool::new(false),table_failure:AtomicBool::new(false),started:std::time::SystemTime::now()});
        active().lock().unwrap_or_else(|e|e.into_inner()).insert(run,Arc::downgrade(&ctx));Ok(ctx)
    }
    pub fn check(&self)->Result<(),String>{if self.closed.load(Ordering::Acquire)||self.cancel.load(Ordering::Acquire){return Err("任务已结束或取消".into())}self.stamp.check(&self.app.db())}
    pub fn run_id(&self)->&str{&self.run}
    pub fn workspace(&self)->&Path{&self.workspace}
    pub fn close(&self){
        self.closed.store(true,Ordering::Release);active().lock().unwrap_or_else(|e|e.into_inner()).remove(&self.run);
        let mut tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());
        for t in tickets.values_mut(){if matches!(t.state,"pending"|"approved"|"executing"){
            if let Some(base)=t.output.parent(){let _=std::fs::OpenOptions::new().write(true).create_new(true).open(base.join("stop"));}
            let state=if t.state=="pending"{"rejected"}else{"failed"};t.state=state;
            let _=self.app.db().execute("UPDATE approvals SET state=?1,note='任务已结束或取消，执行未确认完成',decided=COALESCE(decided,?2) WHERE id=?3",rusqlite::params![state,store::now(),t.id]);
        }}
    }
    /// 回答里点了名、又是这一轮写出来的文件，直接挂成附件（文件写好了对话里却没有可点的入口，「最好是不用问就发」）。
    /// 只认工作区里这一轮改过的文件，名字要在回答里原样出现；已经发布过的同名文件不重复挂；最多 8 个
    pub fn auto_publish(&self,answer:&str){
        fn walk(dir:&Path,depth:usize,out:&mut Vec<PathBuf>){
            let Ok(rd)=std::fs::read_dir(dir) else{return};
            for e in rd.flatten(){
                let name=e.file_name().to_string_lossy().into_owned();let Ok(t)=e.file_type() else{continue};
                if t.is_dir(){if depth<3&&!name.starts_with('.')&&!name.starts_with('$')&&!matches!(name.as_str(),"node_modules"|"AppData"|"npm-cache"|"execution"|"__pycache__"){walk(&e.path(),depth+1,out)}}
                else if t.is_file(){out.push(e.path())}
                if out.len()>5000{return}
            }
        }
        let mut found=vec![];walk(&self.workspace,0,&mut found);
        let mut all=self.artifacts.lock().unwrap_or_else(|e|e.into_inner());
        for path in found{
            if all.len()>=8{break}
            let Some(name)=path.file_name().and_then(|n|n.to_str()) else{continue};
            if name.chars().count()<5||!name.contains('.')||!answer.contains(name)||all.iter().any(|v|v["name"]==name){continue}
            let Ok(meta)=path.metadata() else{continue};
            if meta.len()==0||meta.len()>10*1024*1024||meta.modified().map(|m|m<self.started).unwrap_or(true){continue}
            let Ok(bytes)=std::fs::read(&path) else{continue};
            if check_quota(&all,bytes.len()).is_err(){break}
            if let Ok(v)=files::put(&self.app,&self.stamp,"artifacts",name,&bytes,&self.run){all.push(v);}
        }
    }
    pub fn artifact_links(&self)->String{self.artifacts.lock().unwrap_or_else(|e|e.into_inner()).iter().map(|v|format!("\n[下载 {}](/api/bot/artifacts?id={})",v["name"].as_str().unwrap_or("文件").replace('[',"［").replace(']',"］"),v["id"].as_str().unwrap_or(""))).collect()}
    pub fn file_tool(&self,name:&str,a:&Value)->Result<String,String>{
        self.check()?;
        let v=match name {
            "list_task_files"=>json!({"inputs":self.inputs,"artifacts":*self.artifacts.lock().unwrap_or_else(|e|e.into_inner())}),
            "read_task_file"=>{
                let id=a["id"].as_str().ok_or("缺少id")?;
                if !self.inputs.iter().any(|v|v["id"]==id){return Err("文件不属于本次任务".into())}
                let (m,b)=files::get(&self.app,&self.stamp,"inputs",id)?;
                if m["name"].as_str().unwrap_or("").to_lowercase().ends_with(".xlsx"){return Err("XLSX是二进制表格，请用内置table_report脚本读取".into())}
                let text=String::from_utf8(b).map_err(|_|"不是UTF-8文本；CSV可交给表格报告脚本按GB18030读取")?;
                json!({"file":m,"text":text.chars().take(12000).collect::<String>(),"truncated":text.chars().count()>12000})
            },
            "publish_artifact"=>{
                let rel=a["path"].as_str().ok_or("缺少工作区相对路径")?;
                if rel.is_empty()||rel.len()>1024||rel.contains('\\')||rel.contains(':')||!Path::new(rel).components().all(|c|matches!(c,std::path::Component::Normal(_))){return Err("只允许本任务工作区内的相对文件路径".into())}
                let base=self.workspace.canonicalize().map_err(|e|e.to_string())?;let path=base.join(rel);
                let expected=path.canonicalize().map_err(|e|e.to_string())?;
                if !expected.starts_with(&base)||expected!=path{return Err("不能发布链接或工作区外文件".into())}
                let bytes=files::secure_read_at(&path,&expected,10*1024*1024)?;
                let name=a["name"].as_str().unwrap_or_else(||rel.rsplit('/').next().unwrap_or("output"));files::name(name)?;
                let mut all=self.artifacts.lock().unwrap_or_else(|e|e.into_inner());check_quota(&all,bytes.len())?;
                let v=files::put(&self.app,&self.stamp,"artifacts",name,&bytes,&self.run)?;all.push(v.clone());v
            },
            "create_artifact"=>{
                let name=a["name"].as_str().ok_or("缺少name")?;files::name(name)?;
                let ext=name.rsplit('.').next().unwrap_or("").to_lowercase();
                if !["md","html","csv","txt","json"].contains(&ext.as_str()){return Err("只支持MD/HTML/CSV/TXT/JSON文本产物".into())}
                let text=a["text"].as_str().filter(|s|s.len()<=1024*1024).ok_or("文本为空或超过1MB")?;
                let mut all=self.artifacts.lock().unwrap_or_else(|e|e.into_inner());check_quota(&all,text.len())?;
                let v=files::put(&self.app,&self.stamp,"artifacts",name,text.as_bytes(),&self.run)?;all.push(v.clone());v
            },_=>return Err("没有此文件工具".into()),
        };self.check()?;Ok(v.to_string())
    }
    fn script(&self,a:&Value)->Result<Vec<u8>,String>{
        let skill=a["skill"].as_str().ok_or("缺少skill")?;let path=a["script"].as_str().ok_or("缺少script")?;
        if skill=="builtin:table_report" {if path!="table_report.py"{return Err("内置脚本不存在".into())}return Ok(include_bytes!("table_report.py").to_vec())}
        crate::bot_skills::execution_script(&self.app,skill,path)
    }
    pub fn script_failure(&self)->Option<String>{self.script_failure.lock().unwrap_or_else(|e|e.into_inner()).clone()}
    pub fn table_succeeded(&self)->bool{self.table_success.load(Ordering::Acquire)}
    pub fn table_failed(&self)->bool{self.table_failure.load(Ordering::Acquire)}
    pub async fn resolve(&self,a:Value)->Result<Value,String>{
        let result=self.resolve_inner(a).await;
        if let Err(e)=&result{if self.tickets.lock().unwrap_or_else(|e|e.into_inner()).values().any(|t|matches!(t.state,"approved"|"executing")){*self.script_failure.lock().unwrap_or_else(|e|e.into_inner())=Some(e.clone());}}
        result
    }
    async fn resolve_inner(&self,a:Value)->Result<Value,String>{
        self.check()?;
        if a["call_id"].as_str().filter(|s|!s.is_empty()&&s.len()<=128).is_none(){return Err("无效调用编号".into())}
        let script=self.script(&a)?;let hash=files::digest(&script);
        let ids=a["input_ids"].as_array().filter(|a|a.len()<=4).ok_or("input_ids最多4项")?;
        let args=a["args"].as_array().filter(|a|a.len()<=32).ok_or("args最多32项")?;
        for arg in args {let s=arg.as_str().ok_or("参数必须是字符串")?;if s.len()>1024||s.contains('\0'){return Err("脚本参数过长或含空字符".into())}}
        let mut selected=vec![];
        for id in ids {let id=id.as_str().ok_or("文件编号必须是字符串")?;if !self.inputs.iter().any(|v|v["id"]==id){return Err("文件不属于本次任务".into())} selected.push(files::info(&self.app,&self.stamp,"inputs",id)?);}
        if a["skill"]=="builtin:table_report"&&(ids.len()!=1||!args.is_empty()){return Err("内置表格报告需要一个输入文件、空args".into())}
        let intent=files::digest(json!([a["skill"],a["script"],ids,args]).to_string().as_bytes());
        let ticket=hex::encode(crate::carry::random::<16>());
        let expires=store::now()+300;
        let payload=json!({"run_id":self.run,"task_id":self.task,"namespace":self.stamp.namespace,"epoch":self.stamp.epoch,"skill":a["skill"],"script":a["script"],"sha256":hash,"inputs":selected,"args":args,"expires":expires,"call_id":a["call_id"],"intent":intent,"boundary":"脚本可读取本机文件及联网；命令以当前用户权限运行，cwd不是操作系统沙箱。仅批准可信来源。不会自动安装依赖。"});
        {
            let mut tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());
            if tickets.values().any(|t|t.request["intent"]==intent&&(t.request["call_id"]==a["call_id"]||matches!(t.state,"pending"|"approved"|"executing"|"rejected"))){return Err("相同脚本调用仍在执行、已拒绝或已经登记，不会重复执行".into())}
            if tickets.len()>=8{return Err("本次任务最多申请8次脚本执行".into())}
            let db=self.app.db();self.stamp.check(&db)?;
            db.execute("INSERT INTO approvals (action,payload,reason,created) VALUES ('pi_script',?1,'Bot请求运行技能脚本',?2)",rusqlite::params![payload.to_string(),store::now()]).map_err(|e|e.to_string())?;
            tickets.insert(ticket.clone(),Ticket{id:db.last_insert_rowid(),request:payload,script_hash:hash.clone(),input_hashes:selected.iter().map(|v|v["sha256"].as_str().unwrap_or("").to_string()).collect(),state:"pending",expires,output:self.workspace.join("execution").join(&ticket).join("output")});
        }
        loop {
            if let Err(e)=self.check(){self.reject_ticket(&ticket,&e);return Err(e)}
            let state={let tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());tickets[&ticket].state};
            if state=="approved"{break}
            if state!="pending"{return Err("用户未批准脚本执行".into())}
            if store::now()>expires{self.reject_ticket(&ticket,"审批已过期");return Err("脚本审批已过期".into())}
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let _lease=namespace::read_lease().await;self.check()?;
        if files::digest(&self.script(&a)?)!=hash{return Err("审批后脚本已改变，请重新发起任务".into())}
        let python=python()?;
        let base=self.workspace.join("execution").join(&ticket);let output=base.join("output");
        std::fs::create_dir_all(&output).map_err(|e|e.to_string())?;
        let script_path=base.join("script.py");super::private_write(&script_path,&script)?;
        let runner=base.join("runner.py");super::private_write(&runner,include_bytes!("script-runner.py"))?;
        let mut paths=HashMap::new();
        for m in &selected {let id=m["id"].as_str().unwrap();let (current,bytes)=files::get(&self.app,&self.stamp,"inputs",id)?;if current["sha256"]!=m["sha256"]{return Err("审批后输入文件已改变".into())}let input_dir=base.join("inputs").join(id);std::fs::create_dir_all(&input_dir).map_err(|e|e.to_string())?;let p=input_dir.join(files::name(m["name"].as_str().ok_or("输入文件名缺失")?)?);super::private_write(&p,&bytes)?;paths.insert(id.to_string(),p.canonicalize().map_err(|e|e.to_string())?);}
        let mut argv=vec![python.to_string_lossy().to_string(),"-I".into(),"-B".into(),runner.canonicalize().map_err(|e|e.to_string())?.to_string_lossy().to_string(),script_path.canonicalize().map_err(|e|e.to_string())?.to_string_lossy().to_string()];
        if a["skill"]=="builtin:table_report"{argv.extend(["--input".into(),paths[ids[0].as_str().unwrap()].to_string_lossy().to_string(),"--output".into(),output.canonicalize().map_err(|e|e.to_string())?.to_string_lossy().to_string()]);}
        else {for arg in args {let s=arg.as_str().unwrap();argv.push(if let Some(id)=s.strip_prefix("input:"){paths.get(id).ok_or("参数引用了未批准的输入")?.to_string_lossy().to_string()}else if let Some(n)=s.strip_prefix("output:"){output.canonicalize().map_err(|e|e.to_string())?.join(files::name(n)?).to_string_lossy().to_string()}else{s.into()});}}
        let command=command(&argv);
        {let mut tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());let t=tickets.get_mut(&ticket).ok_or("执行票据失效")?;if t.state!="approved"{return Err("执行票据已使用".into())}t.state="executing";}
        self.check()?;Ok(json!({"ticket":ticket,"command":command,"cwd":base}))
    }
    fn reject_ticket(&self,key:&str,note:&str){let mut tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());if let Some(t)=tickets.get_mut(key){if t.state=="pending"{t.state="rejected";let _=self.app.db().execute("UPDATE approvals SET state='rejected',note=?1,decided=?2 WHERE id=?3 AND state='pending'",rusqlite::params![note,store::now(),t.id]);}}}
    pub async fn complete(&self,a:&Value)->Result<Value,String>{
        let table=a["ticket"].as_str().is_some_and(|key|self.tickets.lock().unwrap_or_else(|e|e.into_inner()).get(key).is_some_and(|t|t.request["skill"]=="builtin:table_report"));
        let result=self.complete_inner(a).await;
        if table{self.table_failure.store(result.is_err(),Ordering::Release);}
        *self.script_failure.lock().unwrap_or_else(|e|e.into_inner())=result.as_ref().err().cloned();
        result
    }
    async fn complete_inner(&self,a:&Value)->Result<Value,String>{
        self.check()?;let key=a["ticket"].as_str().ok_or("缺少ticket")?;
        let receipt_path={let tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());let t=tickets.get(key).ok_or("无效执行票据")?;if t.state!="executing"{return Err("执行票据已结束或未批准".into())}t.output.parent().ok_or("执行路径无效")?.join("receipt.json")};
        let start=tokio::time::Instant::now();
        let receipt=loop {
            self.check()?;
            if let Ok(bytes)=files::secure_read(&receipt_path,200_000){break serde_json::from_slice::<Value>(&bytes).map_err(|_|"执行完成回执损坏")?;}
            if a["exit_code"]!=0||a["timed_out"]==true||a["aborted"]==true||start.elapsed()>std::time::Duration::from_secs(65){
                if let Some(base)=receipt_path.parent(){let _=std::fs::OpenOptions::new().write(true).create_new(true).open(base.join("stop"));}
                return Err(format!("脚本没有完成回执，未发布产物：{}",a["stderr"].as_str().unwrap_or("").chars().take(500).collect::<String>()));
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        let _lease=namespace::read_lease().await;self.check()?;
        let mut tickets=self.tickets.lock().unwrap_or_else(|e|e.into_inner());let t=tickets.get_mut(key).ok_or("无效执行票据")?;
        if t.state!="executing"{return Err("执行票据已结束或未批准".into())}t.state="finished";
        let ok=receipt["exit_code"]==0&&a["exit_code"]==0&&a["timed_out"]!=true&&a["aborted"]!=true&&a["sandbox"]["denied"]!=true&&a["sandbox"]["runnerFailed"]!=true&&a["sandbox"]["mode"]=="host-approved";
        let mut out=vec![];
        let result=(||{if !ok{return Err(format!("脚本失败、超时或执行未确认；没有发布产物：{}",receipt["stderr"].as_str().unwrap_or("").chars().take(1000).collect::<String>()))}
            let root=t.output.canonicalize().map_err(|e|e.to_string())?;
            if root!=self.workspace.canonicalize().map_err(|e|e.to_string())?.join("execution").join(key).join("output"){return Err("产物目录发生改变".into())}
            let mut all=self.artifacts.lock().unwrap_or_else(|e|e.into_inner());let mut pending=vec![];
            for entry in std::fs::read_dir(&t.output).map_err(|e|e.to_string())?{let entry=entry.map_err(|e|e.to_string())?;let name=entry.file_name().into_string().map_err(|_|"文件名编码错误")?;files::name(&name)?;let bytes=files::secure_read_at(&entry.path(),&root.join(&name),files::MAX)?;check_quota(&all,bytes.len()+pending.iter().map(|(_,b):&(String,Vec<u8>)|b.len()).sum::<usize>())?;if all.len()+pending.len()>=16{return Err("产物最多16个".into())}pending.push((name,bytes));}
            if t.request["skill"]=="builtin:table_report"&&!["report.html","summary.json","table.csv","table.xlsx"].iter().all(|n|pending.iter().any(|(p,_)|p==n)){return Err("表格报告产物不完整，未发布".into())}
            for (name,bytes) in pending {let v=files::put(&self.app,&self.stamp,"artifacts",&name,&bytes,&self.run)?;out.push(v.clone());all.push(v);}Ok(())})();
        let note=result.as_ref().err().cloned().unwrap_or_else(||"脚本执行完成".into());
        self.app.db().execute("UPDATE approvals SET state=?1,note=?2 WHERE id=?3",rusqlite::params![if result.is_ok(){"approved"}else{"failed"},note,t.id]).map_err(|e|e.to_string())?;
        result?;if t.request["skill"]=="builtin:table_report"{self.table_success.store(true,Ordering::Release);}Ok(json!({"ok":true,"artifacts":out,"stdout":receipt["stdout"],"stderr":receipt["stderr"]}))
    }
}
impl Drop for Context{fn drop(&mut self){self.close();}}
fn check_quota(all:&[Value],extra:usize)->Result<(),String>{if all.len()>=16||all.iter().map(|v|v["bytes"].as_u64().unwrap_or(0)).sum::<u64>()+extra as u64>25*1024*1024{return Err("本次任务产物超过16个或25MB".into())}Ok(())}
pub async fn decide(app:&Shared,id:i64,approve:bool,note:&str)->Result<Value,crate::api::Fail>{
    use axum::http::StatusCode;
    let err=|e:String|(StatusCode::CONFLICT,e);
    let _lease=namespace::read_lease().await;
    let row=crate::platforms::approval(&app.db(),id).ok_or_else(||err("审批不存在".into()))?;
    let run=row["payload"]["run_id"].as_str().unwrap_or("");
    let ctx=active().lock().unwrap_or_else(|e|e.into_inner()).get(run).and_then(Weak::upgrade);
    let Some(ctx)=ctx else {
        if approve||row["action"]!="pi_script"||row["state"]!="pending" {return Err(err("任务已结束，不能再批准".into()))}
        let changed=app.db().execute("UPDATE approvals SET state='rejected',note='原任务已不在运行，已拒绝旧申请',decided=?1 WHERE id=?2 AND state='pending'",rusqlite::params![store::now(),id]).map_err(|e|err(e.to_string()))?;
        if changed!=1{return Err(err("审批已处理".into()))}return Ok(json!({"ok":true,"id":id,"state":"rejected"}));
    };
    if !Arc::ptr_eq(&ctx.app,app){return Err(err("审批不属于当前实例".into()))}ctx.check().map_err(err)?;
    let mut tickets=ctx.tickets.lock().unwrap_or_else(|e|e.into_inner());let t=tickets.values_mut().find(|t|t.id==id).ok_or_else(||err("审批已失效".into()))?;
    if row["action"]!="pi_script"||row["state"]!="pending"||t.state!="pending"||t.request!=row["payload"]||t.expires<store::now(){return Err(err("审批已处理、过期或改变".into()))}
    if approve {if files::digest(&ctx.script(&t.request).map_err(err)?)!=t.script_hash{return Err(err("脚本已改变，不能批准旧操作".into()))}for (i,m) in t.request["inputs"].as_array().unwrap().iter().enumerate(){let(_,b)=files::get(app,&ctx.stamp,"inputs",m["id"].as_str().unwrap()).map_err(err)?;if files::digest(&b)!=t.input_hashes[i]{return Err(err("输入文件已改变".into()))}}}
    let changed=app.db().execute("UPDATE approvals SET state=?1,note=?2,decided=?3 WHERE id=?4 AND state='pending'",rusqlite::params![if approve{"approved"}else{"rejected"},note.chars().take(1000).collect::<String>(),store::now(),id]).map_err(|e|err(e.to_string()))?;
    if changed!=1{return Err(err("审批已经处理".into()))}t.state=if approve{"approved"}else{"rejected"};Ok(json!({"ok":true,"id":id,"state":t.state}))
}
pub(super) fn python()->Result<PathBuf,String>{
    let mut candidates=vec![];
    #[cfg(windows)] if let Some(local)=std::env::var_os("LOCALAPPDATA"){for v in ["Python313","Python312","Python311","Python310"]{candidates.push(PathBuf::from(&local).join("Programs/Python").join(v).join("python.exe"));}}
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()){for n in if cfg!(windows){vec!["python.exe","python3.exe"]}else{vec!["python3"]}{candidates.push(dir.join(n));}}
    candidates.into_iter().find(|p|p.is_file()&&!p.to_string_lossy().contains("WindowsApps")).ok_or("未找到 Python 3，请先安装 Python；不会自动下载或安装依赖".into())
}
fn command(args:&[String])->String{
    #[cfg(windows)] {format!("& {}",args.iter().map(|s|format!("'{}'",s.replace('\'',"''"))).collect::<Vec<_>>().join(" "))}
    #[cfg(not(windows))] {args.iter().map(|s|format!("'{}'",s.replace('\'',"'\"'\"'"))).collect::<Vec<_>>().join(" ")}
}
pub fn tool_definitions()->Vec<Value>{
    [ ("run_skill_script","运行已安装或内置Python脚本，等待确切源码与输入审批后执行",json!({"type":"object","properties":{"skill":{"type":"string"},"script":{"type":"string"},"input_ids":{"type":"array","description":"纯32位文件编号；不要带nuttle-input前缀或路径","items":{"type":"string","pattern":"^[0-9a-f]{32}$"}},"args":{"type":"array","items":{"type":"string"}}},"required":["skill","script","input_ids","args"]})),
      ("list_task_files","列出本次任务输入及产物",json!({"type":"object","properties":{}})),
      ("read_task_file","读取本次任务UTF-8文本文件，最多12000字",json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"]})),
      ("publish_artifact","将本次执行生成的本任务工作区相对文件发布为可下载附件，支持二进制文件",json!({"type":"object","properties":{"path":{"type":"string"},"name":{"type":"string"}},"required":["path"]})),
      ("create_artifact","生成可下载文本产物；不代表已运行脚本",json!({"type":"object","properties":{"name":{"type":"string"},"text":{"type":"string"}},"required":["name","text"]})) ]
      .into_iter().map(|(n,d,p)|json!({"type":"function","function":{"name":n,"description":d,"parameters":p}})).collect()
}

#[cfg(all(test,windows))]mod long_path_tests{
    use super::*;
    #[tokio::test]async fn approved_python_reads_long_paths_and_publishes_real_reports(){
        let folder=std::env::temp_dir().join(format!("nuttle-python-long-{}",hex::encode(crate::carry::random::<8>())));let _cleanup=store::TempDir(folder.clone());let app=Arc::new(store::open(folder).unwrap());
        let input=files::upload(&app,"fixture.csv",b"name,amount\nA,10\nB,20\n").unwrap();let root=super::super::runtime::work_root(&app).unwrap();let _work=store::TempDir(root.clone());let workspace=root.join("nested").join("x".repeat(64)).join("workspace");std::fs::create_dir_all(&workspace).unwrap();
        let context=Context::new(app.clone(),files::stamp(&app).unwrap(),Arc::new(AtomicBool::new(false)),"1".repeat(32),451,workspace.clone(),&format!("nuttle-input:{}",input["id"].as_str().unwrap())).unwrap();
        let copy=context.clone();let args=json!({"call_id":"long-path-fixture","skill":"builtin:table_report","script":"table_report.py","input_ids":[input["id"]],"args":[]});
        let pending=tokio::spawn(async move{copy.resolve(args).await});
        let id=tokio::time::timeout(std::time::Duration::from_secs(5),async{loop{if let Some(row)=crate::platforms::pending(&app.db()).into_iter().find(|r|r["action"]=="pi_script"){break row["id"].as_i64().unwrap()}tokio::time::sleep(std::time::Duration::from_millis(10)).await}}).await.unwrap();
        decide(&app,id,true,"controlled long-path fixture").await.unwrap();let ticket=pending.await.unwrap().unwrap();let command=ticket["command"].as_str().unwrap();
        let input_path=workspace.join("execution").join(ticket["ticket"].as_str().unwrap()).join("inputs").join(input["id"].as_str().unwrap()).join("fixture.csv");assert!(input_path.to_string_lossy().len()>260);
        let mut process=tokio::process::Command::new("powershell.exe");process.args(["-NoProfile","-NonInteractive","-Command",command]).current_dir(&workspace).creation_flags(0x08000000).kill_on_drop(true).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());let child=process.spawn().unwrap();let _job=super::super::process_job::Job::attach(&child).unwrap();let output=tokio::time::timeout(std::time::Duration::from_secs(75),child.wait_with_output()).await.unwrap().unwrap();
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));let result=context.complete(&json!({"ticket":ticket["ticket"],"exit_code":0,"sandbox":{"mode":"host-approved"}})).await.unwrap();assert_eq!(result["artifacts"].as_array().unwrap().len(),4);assert!(context.script_failure().is_none());
        let artifact=result["artifacts"].as_array().unwrap().iter().find(|v|v["name"]=="summary.json").unwrap();let (_,bytes)=files::get(&app,&files::stamp(&app).unwrap(),"artifacts",artifact["id"].as_str().unwrap()).unwrap();let summary:Value=serde_json::from_slice(&bytes).unwrap();assert_eq!(summary["rows"],2);assert_eq!(summary["statistics"][1]["sum"],"30");
    }
}
