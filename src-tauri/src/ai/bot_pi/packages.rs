//! Namespace-owned immutable Pi packages. Installs do not block SDK turns; retired generations wait for their readers.
use std::{collections::{HashMap,HashSet},path::PathBuf,sync::{Arc,Mutex,OnceLock,atomic::{AtomicBool,Ordering}}};
use rusqlite::{params,OptionalExtension};
use serde_json::{json,Value};
use tokio::io::{AsyncBufReadExt,AsyncReadExt,BufReader};
use crate::{store::{self,Shared},enterprise::namespace::Stamp};

static INSTALLING:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
type Key=(PathBuf,String);
static READERS:OnceLock<Mutex<HashMap<Key,usize>>>=OnceLock::new();
fn readers()->&'static Mutex<HashMap<Key,usize>>{READERS.get_or_init(Default::default)}
pub struct RunLease{key:Key}
impl Drop for RunLease{fn drop(&mut self){let mut readers=readers().lock().unwrap_or_else(|e|e.into_inner());if let Some(n)=readers.get_mut(&self.key){*n-=1;if *n==0{readers.remove(&self.key);}}}}
pub async fn lease(app:&Shared,s:&Stamp,cancel:&AtomicBool)->Result<RunLease,String>{
    s.check(&app.db())?;if cancel.load(Ordering::Acquire){return Err("任务已取消".into())}
    let key=key(app,s);*readers().lock().unwrap_or_else(|e|e.into_inner()).entry(key.clone()).or_insert(0)+=1;kick_gc(app,s);Ok(RunLease{key})
}
fn idle(app:&Shared,s:&Stamp)->bool{readers().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,s)).copied().unwrap_or(0)==0}
struct Job {value:Value,cancel:Arc<AtomicBool>}
static JOBS:OnceLock<Mutex<HashMap<Key,Job>>>=OnceLock::new();
fn jobs()->&'static Mutex<HashMap<Key,Job>>{JOBS.get_or_init(Default::default)}
pub fn init(db:&rusqlite::Connection)->rusqlite::Result<()> {db.execute_batch("CREATE TABLE IF NOT EXISTS bot_pi_packages(namespace TEXT NOT NULL,source TEXT NOT NULL,enabled INTEGER NOT NULL,revision INTEGER NOT NULL DEFAULT 1,manifest TEXT NOT NULL,created INTEGER NOT NULL,updated INTEGER NOT NULL,PRIMARY KEY(namespace,source));")}
fn key(app:&Shared,s:&Stamp)->Key{(app.data.clone(),s.namespace.clone())}
fn state(app:&Shared,s:&Stamp)->Value{jobs().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,s)).map(|j|j.value.clone()).unwrap_or(Value::Null)}
fn progress(app:&Shared,s:&Stamp,message:&str){if let Some(j)=jobs().lock().unwrap_or_else(|e|e.into_inner()).get_mut(&key(app,s)){j.value["message"]=json!(message);j.value["updated"]=json!(store::now());if let Some(log)=j.value["log"].as_array_mut(){log.push(json!(message));if log.len()>80{log.remove(0);}}}}
fn generation_root(app:&Shared,s:&Stamp,m:&Value)->Result<PathBuf,String>{
    let raw=PathBuf::from(m["root"].as_str().ok_or("插件安装目录缺失")?);let base=super::runtime::work_root(app)?.canonicalize().map_err(|e|e.to_string())?;
    let expected=base.join("packages").join(super::files::digest(s.namespace.as_bytes()));let parent=expected.canonicalize().map_err(|e|e.to_string())?;
    if parent!=expected{return Err("插件安装目录含越界链接，缓存已保留供核对".into())}
    let root=raw.canonicalize().map_err(|e|e.to_string())?;
    let name=raw.file_name().and_then(|v|v.to_str()).filter(|v|super::files::valid_id(v)).ok_or("插件安装编号无效")?;
    if root!=parent.join(name){return Err("插件安装目录不属于当前身份或含链接".into())}Ok(root)
}
fn cleanup(app:&Shared,s:&Stamp,m:&Value)->Result<(),String>{
    let root=generation_root(app,s,m)?;
    fn check(p:&std::path::Path)->Result<(),String>{let metadata=std::fs::symlink_metadata(p).map_err(|e|e.to_string())?;if metadata.file_type().is_symlink(){return Err("插件缓存含链接，已保留供核对".into())}
        #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if metadata.file_attributes()&0x400!=0{return Err("插件缓存含重解析点，已保留供核对".into())}}
        if metadata.is_dir(){for entry in std::fs::read_dir(p).map_err(|e|e.to_string())?{check(&entry.map_err(|e|e.to_string())?.path())?}}Ok(())}
    check(&root)?;std::fs::remove_dir_all(&root).map_err(|e|e.to_string())
}
fn ownership(app:&Shared,s:&Stamp,id:&str)->Value{json!({"namespace":s.namespace,"profile":super::files::digest(app.data.to_string_lossy().as_bytes()),"job":id})}
fn mark_owned(app:&Shared,s:&Stamp,m:&Value)->Result<(),String>{
    use std::io::Write;
    let root=generation_root(app,s,m)?;let id=root.file_name().and_then(|v|v.to_str()).ok_or("插件代次无效")?;let expected=ownership(app,s,id);let path=root.join(".nuttle-package");
    let mut file=match std::fs::OpenOptions::new().write(true).create_new(true).open(&path){Ok(f)=>f,Err(e)if e.kind()==std::io::ErrorKind::AlreadyExists=>{let v:Value=serde_json::from_slice(&super::files::secure_read(&path,4096)?).map_err(|_|"插件缓存所有权标记损坏")?;return if v==expected{Ok(())}else{Err("插件缓存所有权未知，已保留".into())}},Err(e)=>return Err(e.to_string())};
    file.write_all(expected.to_string().as_bytes()).map_err(|e|e.to_string())
}
fn collect_scope(app:&Shared,s:&Stamp)->Result<(),String>{
    let parent=super::runtime::work_root(app)?.join("packages").join(super::files::digest(s.namespace.as_bytes()));if !parent.is_dir(){return Ok(())}
    let base=super::runtime::work_root(app)?.canonicalize().map_err(|e|e.to_string())?;if parent.canonicalize().map_err(|e|e.to_string())?!=base.join("packages").join(super::files::digest(s.namespace.as_bytes())){return Err("插件缓存目录含越界链接，未进行回收".into())}
    let referenced={let db=app.db();let mut st=db.prepare("SELECT manifest FROM bot_pi_packages WHERE namespace=?1").map_err(|e|e.to_string())?;let rows=st.query_map([&s.namespace],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;let mut roots=HashSet::new();for row in rows{let manifest:Value=serde_json::from_str(&row).map_err(|_|"插件配置引用未知，缓存未回收")?;roots.insert(generation_root(app,s,&manifest)?);}roots};
    for entry in std::fs::read_dir(parent).map_err(|e|e.to_string())?{let entry=entry.map_err(|e|e.to_string())?;let id=entry.file_name().to_string_lossy().into_owned();if !super::files::valid_id(&id){continue}let m=json!({"root":entry.path()});let Ok(root)=generation_root(app,s,&m)else{continue};if referenced.contains(&root){continue}
        let marker=super::files::secure_read(&root.join(".nuttle-package"),4096).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok());if marker.as_ref()!=Some(&ownership(app,s,&id)){continue}let _=cleanup(app,s,&m);
    }Ok(())
}
fn kick_gc(app:&Shared,s:&Stamp){
    static ACTIVE:OnceLock<Mutex<HashSet<Key>>>=OnceLock::new();let active=ACTIVE.get_or_init(Default::default);let key=key(app,s);
    if !super::runtime::work_root(app).is_ok_and(|p|p.join("packages").join(super::files::digest(s.namespace.as_bytes())).is_dir()){return}
    if !active.lock().unwrap_or_else(|e|e.into_inner()).insert(key.clone()){return}let weak=Arc::downgrade(app);let stamp=s.clone();
    tokio::spawn(async move{loop{let Some(app)=weak.upgrade()else{break};let mut finished=false;
        if let Ok(_install)=INSTALLING.try_lock(){if idle(&app,&stamp){let _=collect_scope(&app,&stamp);finished=true}}
        drop(app);if finished{break}tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }active.lock().unwrap_or_else(|e|e.into_inner()).remove(&key);});
}
fn reclaim(app:&Shared,s:&Stamp,m:&Value)->Result<bool,String>{
    // Called while INSTALLING is held: no new generation or configuration can race cleanup.
    if idle(app,s){cleanup(app,s,m)?;Ok(true)}else{mark_owned(app,s,m)?;kick_gc(app,s);Ok(false)}
}
pub fn list(app:&Shared,s:&Stamp)->Result<Value,String>{
    let db=app.db();s.check(&db)?;let mut st=db.prepare("SELECT source,enabled,revision,manifest FROM bot_pi_packages WHERE namespace=?1 ORDER BY updated DESC,source").map_err(|e|e.to_string())?;
    let list=st.query_map([&s.namespace],|r|{let text:String=r.get(3)?;Ok(json!({"source":r.get::<_,String>(0)?,"enabled":r.get::<_,bool>(1)?,"revision":r.get::<_,i64>(2)?,"manifest":serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)}))}).map_err(|e|e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;
    Ok(json!({"total":list.len(),"list":list,"namespace":s.namespace,"epoch":s.epoch,"job":state(app,s)}))
}
pub fn resources(app:&Shared,s:&Stamp)->Result<Value,String>{
    let v=list(app,s)?;let mut resources=json!({"extensions":[],"skills":[],"prompts":[],"themes":[],"packages":[],"read_roots":[],"resource_choices":[]});
    for p in v["list"].as_array().into_iter().flatten().filter(|p|p["enabled"]==true){
        let m=&p["manifest"];
        let root=generation_root(app,s,m)?;
        resources["read_roots"].as_array_mut().unwrap().push(json!(root));
        for f in m["hashes"].as_array().into_iter().flatten(){
            let path=PathBuf::from(f["path"].as_str().ok_or("插件资源路径缺失")?);
            if !path.canonicalize().map_err(|e|e.to_string())?.starts_with(&root){return Err("插件资源越出安装目录".into())}
            let bytes=super::files::secure_read(&path,8*1024*1024)?;
            if super::files::digest(&bytes)!=f["sha256"].as_str().unwrap_or(""){return Err(format!("插件资源已改变，请重新安装：{}",p["source"]))}
        }
        for k in ["extensions","skills","prompts","themes"]{for f in m[k].as_array().into_iter().flatten(){resources[k].as_array_mut().unwrap().push(f.clone());if let(Some(path),Some(base))=(f.as_str(),m["root"].as_str()){if let Ok(rel)=std::path::Path::new(path).strip_prefix(base){resources["resource_choices"].as_array_mut().unwrap().push(json!({"key":format!("{}:{k}:{}",super::files::digest(identity(p["source"].as_str().unwrap_or("")).as_bytes()),rel.to_string_lossy().replace('\\',"/")),"kind":k,"path":path,"name":rel.to_string_lossy(),"package":m["name"]}));}}}}
        resources["packages"].as_array_mut().unwrap().push(json!({"source":p["source"],"version":m["version"]}));
    }Ok(resources)
}
pub async fn discover(q:&str,page:i64,size:i64)->Result<Value,String>{
    if q.chars().count()>100{return Err("搜索最多100字".into())}
    let page=page.max(1);let size=size.clamp(1,50);
    let url=reqwest::Url::parse_with_params("https://registry.npmjs.org/-/v1/search",[("text",format!("keywords:pi-package {q}")),("size",size.to_string()),("from",((page-1).saturating_mul(size)).to_string())]).map_err(|e|e.to_string())?;
    let response=reqwest::Client::builder().timeout(std::time::Duration::from_secs(40)).build().map_err(|e|e.to_string())?.get(url).send().await.and_then(|r|r.error_for_status()).map_err(|e|format!("Pi 包目录读取失败：{}",crate::downloads::net_why(e)))?;
    if response.content_length().is_some_and(|n|n>2*1024*1024){return Err("包目录响应过大".into())}
    let b=response.bytes().await.map_err(crate::downloads::net_why)?;if b.len()>2*1024*1024{return Err("包目录响应过大".into())}
    let v:Value=serde_json::from_slice(&b).map_err(|e|e.to_string())?;
    let list:Vec<Value>=v["objects"].as_array().ok_or("包目录格式不正确")?.iter().filter_map(|v|{let p=&v["package"];let name=p["name"].as_str()?;let version=p["version"].as_str()?;Some(json!({"name":name,"version":version,"description":p["description"],"source":format!("npm:{name}@{version}"),"url":format!("https://www.npmjs.com/package/{name}")}))}).collect();
    Ok(json!({"list":list,"total":v["total"],"page":page,"size":size,"catalog":"https://pi.dev/packages"}))
}
fn valid_source(s:&str)->bool {
    if s.is_empty()||s.len()>1000||s.chars().any(|c|c.is_control()){return false}
    if let Some(n)=s.strip_prefix("npm:"){
        let Some((name,version))=n.rsplit_once('@') else{return false};
        let component=|p:&str|!p.is_empty()&&p.as_bytes()[0].is_ascii_alphanumeric()&&p.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||b"_.-".contains(&c));
        let valid_name=if let Some(scoped)=name.strip_prefix('@'){scoped.split_once('/').is_some_and(|(scope,name)|component(scope)&&component(name))}else{component(name)};
        let (base,pre)=version.split_once('-').unwrap_or((version,""));let fields:Vec<_>=base.split('.').collect();
        return valid_name&&fields.len()==3&&fields.iter().all(|p|!p.is_empty()&&p.bytes().all(|c|c.is_ascii_digit()))&&pre.bytes().all(|c|c.is_ascii_alphanumeric()||b".-".contains(&c))&&!version.ends_with('-')
    }
    if let Some(g)=s.strip_prefix("git:https://"){return !g.contains([' ','?','#'])&&!g.split('/').next().unwrap_or("").contains('@')&&g.contains('/')}
    std::path::Path::new(s).is_absolute()&&std::path::Path::new(s).is_dir()
}
fn identity(source:&str)->String{
    if let Some(spec)=source.strip_prefix("npm:"){return format!("npm:{}",spec.rsplit_once('@').map(|(name,_)|name).filter(|n|!n.is_empty()).unwrap_or(spec))}
    if let Some(spec)=source.strip_prefix("git:"){return format!("git:{}",spec.split('@').next().unwrap_or(spec).trim_end_matches('/').trim_end_matches(".git"))}
    let value=std::fs::canonicalize(source).unwrap_or_else(|_|PathBuf::from(source)).to_string_lossy().into_owned();if cfg!(windows){value.to_lowercase()}else{value}
}
pub async fn mutate(app:&Shared,s:Stamp,b:&Value)->Result<Value,String>{
    let action=b["action"].as_str().unwrap_or("");
    if action=="cancel"{if let Some(j)=jobs().lock().unwrap_or_else(|e|e.into_inner()).get(&key(app,&s)){if b["job_id"]!=j.value["id"]{return Err("插件作业已改变，请刷新".into())}j.cancel.store(true,Ordering::Release);}return list(app,&s)}
    let source=b["source"].as_str().unwrap_or("");
    if !matches!(action,"install"|"update"|"enable"|"remove"){return Err("插件操作无效".into())}
    if matches!(action,"install"|"update")&&(!valid_source(source)||b["trust"]!=true){return Err("请指定准确npm版本、HTTPS Git仓库或本机包目录，并确认允许包及依赖运行本机代码".into())}
    let existing:Option<i64>=app.db().query_row("SELECT revision FROM bot_pi_packages WHERE namespace=?1 AND source=?2",params![s.namespace,source],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    if action!="install"&&existing!=b["revision"].as_i64(){return Err("插件状态已改变，请刷新".into())}
    if action!="install"&&existing.is_none(){return Err("插件不存在".into())}
    let id=hex::encode(crate::carry::random::<16>());let cancel=Arc::new(AtomicBool::new(false));
    {let mut j=jobs().lock().unwrap_or_else(|e|e.into_inner());if j.get(&key(app,&s)).is_some_and(|j|j.value["state"]=="running"){drop(j);return list(app,&s)}j.insert(key(app,&s),Job{value:json!({"id":id,"state":"running","action":action,"source":source,"message":"等待插件管理作业；Bot可继续使用","error":"","log":[],"updated":store::now()}),cancel:cancel.clone()});}
    let a=app.clone();let b=b.clone();let s2=s.clone();tokio::spawn(async move{
        let result=perform(&a,&s2,&b,&id,cancel).await;
        if let Some(j)=jobs().lock().unwrap_or_else(|e|e.into_inner()).get_mut(&key(&a,&s2)){j.value["state"]=json!(if result.is_ok(){"completed"}else{"failed"});j.value["error"]=json!(result.err().unwrap_or_default());j.value["updated"]=json!(store::now());}
    });list(app,&s)
}
async fn perform(app:&Shared,s:&Stamp,b:&Value,id:&str,cancel:Arc<AtomicBool>)->Result<(),String>{
    let _install=tokio::select!{l=INSTALLING.lock()=>l,_=async{loop{if cancel.load(Ordering::Acquire)||s.check(&app.db()).is_err(){break}tokio::time::sleep(std::time::Duration::from_millis(100)).await}}=>return Err("插件操作已取消或身份已改变".into())};
    s.check(&app.db())?;if cancel.load(Ordering::Acquire){return Err("插件操作已取消".into())}
    let source=b["source"].as_str().unwrap_or("");let action=b["action"].as_str().unwrap_or("");
    if matches!(action,"enable"|"remove"){
        let _identity=crate::enterprise::namespace::read_lease().await;let db=app.db();s.check(&db)?;
        let previous:Value=db.query_row("SELECT manifest FROM bot_pi_packages WHERE namespace=?1 AND source=?2",params![s.namespace,source],|r|r.get::<_,String>(0)).map_err(|e|e.to_string()).and_then(|v|serde_json::from_str(&v).map_err(|e|e.to_string()))?;
        let sql=if action=="remove"{"DELETE FROM bot_pi_packages WHERE namespace=?1 AND source=?2 AND revision=?3"}else{"UPDATE bot_pi_packages SET enabled=?4,revision=revision+1,updated=?5 WHERE namespace=?1 AND source=?2 AND revision=?3"};
        let n=if action=="remove"{db.execute(sql,params![s.namespace,source,b["revision"].as_i64()])}else{db.execute(sql,params![s.namespace,source,b["revision"].as_i64(),b["enabled"].as_bool().ok_or("缺少启用状态")?,store::now()])}.map_err(|e|e.to_string())?;
        if n!=1{return Err("插件状态已改变，请刷新".into())}drop(db);if action=="remove"{match reclaim(app,s,&previous){Ok(false)=>{progress(app,s,"插件已卸载；旧任务结束后回收缓存，本机来源目录未删除");return Ok(())},Err(e)=>{progress(app,s,&format!("插件已卸载；缓存保留：{e}"));return Ok(())},_=>{}}}progress(app,s,if action=="remove"{"插件已卸载并清理安装缓存；本机来源目录未删除"}else{"插件状态已保存，新任务生效"});return Ok(())
    }
    progress(app,s,"检查Pi组件");super::runtime::ensure(app).await?;s.check(&app.db())?;
    let dir=super::runtime::work_root(app)?.join("packages").join(super::files::digest(s.namespace.as_bytes())).join(id);std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;mark_owned(app,s,&json!({"root":dir}))?;
    let node=super::runtime::node(app)?;let root=node.parent().ok_or("Node目录不存在")?;let npm=if cfg!(windows){root.join("node_modules/npm/bin/npm-cli.js")}else{root.parent().ok_or("Node目录不存在")?.join("lib/node_modules/npm/bin/npm-cli.js")};
    let config=dir.join("request.json");super::private_write(&config,json!({"packageAction":"install","update":action=="update","source":source,"runDir":dir,"npmCli":npm}).to_string().as_bytes())?;
    let mut cmd=tokio::process::Command::new(&node);cmd.env_clear();for k in ["SystemRoot","WINDIR","TEMP","TMP","PATH","ProgramFiles","LANG"]{if let Some(v)=std::env::var_os(k){cmd.env(k,v);}}
    let mut paths=vec![root.to_owned()];paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));cmd.env("PATH",std::env::join_paths(paths).map_err(|e|e.to_string())?).env("HOME",&dir).env("USERPROFILE",&dir).env("NPM_CONFIG_CACHE",super::runtime::work_root(app)?.join("npm-cache"));
    cmd.arg(super::runtime::directory(app).join("adapter.mjs")).arg(&config).current_dir(&dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]cmd.creation_flags(0x08000000);
    let mut child=cmd.spawn().map_err(|e|e.to_string())?;
    #[cfg(windows)]let _job=super::process_job::Job::attach(&child)?;
    let mut stderr=child.stderr.take().ok_or("包管理错误通道缺失")?;let errtask=tokio::spawn(async move{let mut b=vec![];let mut chunk=[0u8;4096];loop{match stderr.read(&mut chunk).await{Ok(0)|Err(_)=>break,Ok(n)=>{let remaining=65536usize.saturating_sub(b.len());b.extend_from_slice(&chunk[..n.min(remaining)]);}}}b});
    let mut output=BufReader::new(child.stdout.take().ok_or("包管理输出通道缺失")?);let mut result=None;let mut failure=None;let mut line=Vec::new();
    loop{let mut bounded=(&mut output).take((2*1024*1024+1usize).saturating_sub(line.len())as u64);let read=tokio::select!{r=bounded.read_until(b'\n',&mut line)=>r,_=tokio::time::sleep(std::time::Duration::from_millis(200))=>{if cancel.load(Ordering::Acquire)||s.check(&app.db()).is_err(){failure=Some("插件操作已取消或身份已改变".to_string());break}continue}};
        match read{Ok(0)=>break,Err(e)=>{failure=Some(e.to_string());break},_=>{}}
        if line.len()>2*1024*1024{failure=Some("包管理事件过大".into());break}
        if let Ok(v)=serde_json::from_slice::<Value>(&line){if v["type"]=="result"{result=Some(v["manifest"].clone())}else if v["type"]=="error"{failure=Some(v["message"].as_str().unwrap_or("包管理失败").to_owned())}else{progress(app,s,v["message"].as_str().unwrap_or("正在安装插件"));}}line.clear();
    }
    if failure.is_some(){let _=child.start_kill();}let status=child.wait().await.map_err(|e|e.to_string())?;let _=std::fs::remove_file(config);
    #[cfg(windows)]drop(_job);
    let diagnostic=errtask.await.unwrap_or_default();if let Some(e)=failure{return Err(e)}if !status.success(){return Err(format!("插件安装失败：{}",String::from_utf8_lossy(&diagnostic).chars().take(1200).collect::<String>()))}
    let manifest=result.ok_or("插件安装没有返回资源清单")?;let _identity=crate::enterprise::namespace::read_lease().await;let db=app.db();s.check(&db)?;if cancel.load(Ordering::Acquire){return Err("插件操作已取消".into())}
    let revision:Option<i64>=db.query_row("SELECT revision FROM bot_pi_packages WHERE namespace=?1 AND source=?2",params![s.namespace,source],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let previous:Option<String>=db.query_row("SELECT manifest FROM bot_pi_packages WHERE namespace=?1 AND source=?2",params![s.namespace,source],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    if action=="update"&&revision!=b["revision"].as_i64(){return Err("插件状态已改变，请刷新".into())}
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let rows={let mut st=tx.prepare("SELECT source,manifest FROM bot_pi_packages WHERE namespace=?1").map_err(|e|e.to_string())?;let rows=st.query_map([&s.namespace],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).map_err(|e|e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;rows};
    let family=identity(source);let mut retired=vec![];
    for(old_source,old_manifest)in rows{if old_source!=source&&identity(&old_source)==family{tx.execute("DELETE FROM bot_pi_packages WHERE namespace=?1 AND source=?2",params![s.namespace,old_source]).map_err(|e|e.to_string())?;if let Ok(m)=serde_json::from_str::<Value>(&old_manifest){retired.push(m);}}}
    tx.execute("INSERT INTO bot_pi_packages(namespace,source,enabled,manifest,created,updated) VALUES(?1,?2,1,?3,?4,?4) ON CONFLICT(namespace,source) DO UPDATE SET manifest=excluded.manifest,enabled=1,revision=revision+1,updated=excluded.updated",params![s.namespace,source,manifest.to_string(),store::now()]).map_err(|e|e.to_string())?;tx.commit().map_err(|e|e.to_string())?;
    drop(db);if let Some(previous)=previous.and_then(|v|serde_json::from_str::<Value>(&v).ok()){retired.push(previous)}for previous in retired{if previous["root"]!=manifest["root"]{if let Err(e)=reclaim(app,s,&previous){progress(app,s,&format!("旧版缓存保留：{e}"));}}}kick_gc(app,s);progress(app,s,"插件已安装并启用，新任务生效");Ok(())
}

#[cfg(test)]mod tests{
 use super::*;
 fn app()->(store::TempDir,Shared){let p=std::env::temp_dir().join(format!("nuttle-packages-{}",hex::encode(crate::carry::random::<16>())));(store::TempDir(p.clone()),Arc::new(store::open(p).unwrap()))}
 async fn settled(a:&Shared,s:&Stamp)->Value{tokio::time::timeout(std::time::Duration::from_secs(5),async{loop{let v=state(a,s);if v["state"]!="running"{return v}tokio::time::sleep(std::time::Duration::from_millis(20)).await}}).await.unwrap()}
 #[test]fn package_sources_require_exact_versions_and_no_credentials(){assert!(valid_source("npm:@example/tools@1.2.3"));assert!(!valid_source("npm:tools"));assert!(!valid_source("npm:tools@latest"));assert!(!valid_source("npm:--exec@1.2.3"));assert!(!valid_source("git:https://user:password@github.com/a/b"));assert!(valid_source("git:https://github.com/a/b@v1"));}
 #[tokio::test]async fn package_job_deduplicates_and_cancels_before_install(){
  let (_data,a)=app();let s=super::super::files::stamp(&a).unwrap();let lease=INSTALLING.lock().await;
  assert!(mutate(&a,s.clone(),&json!({"action":"install","source":"npm:fixture@1.0.0","trust":false})).await.is_err());
  let request=json!({"action":"install","source":"npm:fixture@1.0.0","trust":true});let first=mutate(&a,s.clone(),&request).await.unwrap();let second=mutate(&a,s.clone(),&request).await.unwrap();assert_eq!(first["job"]["id"],second["job"]["id"]);
  mutate(&a,s.clone(),&json!({"action":"cancel","job_id":first["job"]["id"]})).await.unwrap();drop(lease);assert_eq!(settled(&a,&s).await["state"],"failed");assert!(list(&a,&s).unwrap()["list"].as_array().unwrap().is_empty());
 }
 #[tokio::test]async fn package_resource_integrity_disable_and_safe_uninstall(){
  let (_data,a)=app();let s=super::super::files::stamp(&a).unwrap();let work=super::super::runtime::work_root(&a).unwrap();let _runtime=store::TempDir(work.clone());
  let root=work.join("packages").join(super::super::files::digest(s.namespace.as_bytes())).join(hex::encode(crate::carry::random::<16>()));std::fs::create_dir_all(&root).unwrap();let file=root.join("proof.js");std::fs::write(&file,b"proof").unwrap();
  let source=a.data.join("user-original");std::fs::create_dir_all(&source).unwrap();std::fs::write(source.join("keep.txt"),b"keep").unwrap();let source=source.to_string_lossy().to_string();
  let manifest=json!({"root":root,"extensions":[file],"hashes":[{"path":file,"sha256":super::super::files::digest(b"proof")}],"version":"1.0.0"});
  a.db().execute("INSERT INTO bot_pi_packages VALUES(?1,?2,1,1,?3,1,1)",params![s.namespace,source,manifest.to_string()]).unwrap();assert_eq!(resources(&a,&s).unwrap()["extensions"].as_array().unwrap().len(),1);
  std::fs::write(&file,b"changed dependency").unwrap();assert!(resources(&a,&s).is_err());
  assert!(mutate(&a,s.clone(),&json!({"action":"enable","source":source,"revision":99,"enabled":false})).await.is_err());
  mutate(&a,s.clone(),&json!({"action":"enable","source":source,"revision":1,"enabled":false})).await.unwrap();assert_eq!(settled(&a,&s).await["state"],"completed");assert!(resources(&a,&s).unwrap()["extensions"].as_array().unwrap().is_empty());
  mutate(&a,s.clone(),&json!({"action":"remove","source":source,"revision":2})).await.unwrap();assert_eq!(settled(&a,&s).await["state"],"completed");assert!(!root.exists());assert!(std::path::Path::new(&source).join("keep.txt").exists());assert!(list(&a,&s).unwrap()["list"].as_array().unwrap().is_empty());
 }
 #[tokio::test]async fn installing_packages_does_not_block_new_sdk_turns(){
  let (_data,a)=app();let s=super::super::files::stamp(&a).unwrap();let install=INSTALLING.lock().await;let cancel=AtomicBool::new(false);
  let run=tokio::time::timeout(std::time::Duration::from_millis(500),lease(&a,&s,&cancel)).await.expect("package installation blocked foreground SDK").unwrap();drop(run);drop(install);
 }
 #[tokio::test]async fn retiring_a_package_preserves_live_generations_and_unknown_directories(){
  let (_data,a)=app();let s=super::super::files::stamp(&a).unwrap();let work=super::super::runtime::work_root(&a).unwrap();let _work=store::TempDir(work.clone());let parent=work.join("packages").join(super::super::files::digest(s.namespace.as_bytes()));
  let root=parent.join(hex::encode(crate::carry::random::<16>()));std::fs::create_dir_all(&root).unwrap();let file=root.join("tool.js");std::fs::write(&file,b"fixture").unwrap();let m=json!({"root":root,"extensions":[file],"hashes":[{"path":file,"sha256":super::super::files::digest(b"fixture")} ]});mark_owned(&a,&s,&m).unwrap();
  let unknown=parent.join(hex::encode(crate::carry::random::<16>()));std::fs::create_dir_all(&unknown).unwrap();std::fs::write(unknown.join("keep.txt"),b"unknown owner").unwrap();
  a.db().execute("INSERT INTO bot_pi_packages VALUES(?1,'fixture-live',1,1,?2,1,1)",params![s.namespace,m.to_string()]).unwrap();let cancel=AtomicBool::new(false);let run=lease(&a,&s,&cancel).await.unwrap();
  mutate(&a,s.clone(),&json!({"action":"remove","source":"fixture-live","revision":1})).await.unwrap();assert_eq!(settled(&a,&s).await["state"],"completed");assert!(file.exists(),"uninstall deleted a generation used by a running SDK");
  let next=tokio::time::timeout(std::time::Duration::from_millis(500),lease(&a,&s,&cancel)).await.expect("queued cache cleanup blocked a new SDK turn").unwrap();drop(next);drop(run);
  tokio::time::timeout(std::time::Duration::from_secs(5),async{while root.exists(){tokio::time::sleep(std::time::Duration::from_millis(20)).await}}).await.expect("retired generation was not reclaimed after readers ended");assert!(unknown.join("keep.txt").exists());
 }
}
