use std::{path::Path,sync::Arc,time::Duration};
use tokio::io::{AsyncBufReadExt,AsyncReadExt,AsyncWriteExt,BufReader};
use serde_json::{json,Value};
use super::bridge::Host;
pub async fn run(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,prompt:&str)->Result<String,String>{
    run_inner(node,adapter,config,h,json!({"op":"prompt","text":prompt})).await
}
pub async fn run_command(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,command:Value)->Result<String,String>{run_inner(node,adapter,config,h,command).await}
/// 一个跑着的 Pi 进程。Bot 主对话一轮结束后留着它（WARM），下一轮直接发消息，省掉每轮重新加载 SDK、插件和 MCP
struct Proc{child:tokio::process::Child,input:tokio::process::ChildStdin,rx:tokio::sync::mpsc::Receiver<Result<Value,String>>,reader_task:tokio::task::JoinHandle<()>,stderr_task:tokio::task::JoinHandle<Vec<u8>>,root:std::path::PathBuf,
    #[cfg(windows)]_job:super::process_job::Job,key:String,session:Option<String>}
/// 空闲多久关掉留着的进程
const KEEP:Duration=Duration::from_secs(600);
static WARM:std::sync::Mutex<Option<(u64,Proc)>>=std::sync::Mutex::new(None);
static WARM_GEN:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
/// 每轮都会变的配置（网关地址、令牌、运行目录、系统提示、要不要先压缩、会话文件）不算；其余（身份、模型、工具、插件、Pi 设置、登录凭据）有一项变了就重起
fn warm_key(h:&Host,config:&Value)->String{
    let mut k=config.clone();if let Some(m)=k.as_object_mut(){for f in ["url","modelToken","toolToken","runDir","system","compactFirst","sessionFile"]{m.remove(f);}}
    // Key 在 auth.json、自定义服务商（含它的 Key）在 models.json：任一改过就换新进程
    let auth=config["agentDir"].as_str().map(|d|["auth.json","models.json"].iter().filter_map(|f|std::fs::metadata(Path::new(d).join(f)).ok()).map(|m|format!("{:?}{}",m.modified().ok(),m.len())).collect::<String>()).unwrap_or_default();
    super::files::digest(format!("{}|{}|{auth}|{k}",h.stamp.namespace,h.stamp.epoch).as_bytes())
}
/// 退出囤囤鼠时结束留着的 Pi 进程（std::process::exit 不会替它收尾，Mac / Linux 上会留成孤儿）
pub fn kill_warm(){if let Some((_,mut p))=WARM.lock().unwrap_or_else(|e|e.into_inner()).take(){let _=p.child.start_kill();}}
#[cfg(test)] pub(super) fn warm_pid()->Option<u32>{WARM.lock().unwrap_or_else(|e|e.into_inner()).as_ref().and_then(|(_,p)|p.child.id())}
fn take_warm(key:&str,session:Option<&str>)->Option<Proc>{
    let (_,mut p)=WARM.lock().unwrap_or_else(|e|e.into_inner()).take()?;
    if p.key==key&&p.session.as_deref()==session&&matches!(p.child.try_wait(),Ok(None)){
        while p.rx.try_recv().is_ok(){} // 空闲期间 Pi 自己发的事件不归这一轮
        return Some(p)
    }
    tokio::spawn(async move{let _=shutdown(p,false).await;});None
}
fn park(p:Proc){
    let generation=WARM_GEN.fetch_add(1,std::sync::atomic::Ordering::Relaxed)+1;
    if let Some((_,old))=WARM.lock().unwrap_or_else(|e|e.into_inner()).replace((generation,p)){tokio::spawn(async move{let _=shutdown(old,false).await;});}
    tokio::spawn(async move{tokio::time::sleep(KEEP).await;
        let p={let mut w=WARM.lock().unwrap_or_else(|e|e.into_inner());if w.as_ref().is_some_and(|(g,_)|*g==generation){w.take().map(|(_,p)|p)}else{None}};
        if let Some(p)=p{let _=shutdown(p,false).await;}});
}
/// 正常关掉：发 close，8 秒没退就结束整棵进程树；返回退出状态和 stderr 摘要
async fn shutdown(mut p:Proc,cancel:bool)->(Result<Result<std::process::ExitStatus,std::io::Error>,tokio::time::error::Elapsed>,Vec<u8>){
    if cancel{let _=p.input.write_all(b"{\"op\":\"cancel\"}\n").await;}
    let _=p.input.write_all(b"{\"op\":\"close\"}\n").await;drop(p.input);
    let ended=tokio::time::timeout(Duration::from_secs(8),p.child.wait()).await;
    if !matches!(ended,Ok(Ok(_))){
        #[cfg(windows)]if let Some(pid)=p.child.id(){let mut c=tokio::process::Command::new("taskkill.exe");c.args(["/PID",&pid.to_string(),"/T","/F"]).creation_flags(0x08000000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());let _=c.status().await;}
        let _=p.child.start_kill();let _=p.child.wait().await;
    }
    p.reader_task.abort();
    let bytes=match tokio::time::timeout(Duration::from_millis(250),&mut p.stderr_task).await{Ok(Ok(b))=>b,_=>{p.stderr_task.abort();Vec::new()}};
    (ended,bytes)
}
/// 项目进程先绑定并校验会话，才发首条消息。启动期间收到停止时，不能把消息和取消一起塞进输入管道。
fn take_project_prompt<'a>(pending:&mut Option<&'a Value>,frame:&Value,check:impl FnOnce()->Result<(),String>)->Result<Option<&'a Value>,String>{
    if pending.is_none(){return Ok(None)}
    match frame["type"].as_str(){
        Some("ready")=>{let prompt=pending.take();check()?;Ok(prompt)}
        Some("done")=>Err("Pi尚未就绪，项目消息未发送".into()),
        _=>Ok(None)
    }
}
async fn run_inner(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,initial:Value)->Result<String,String>{
    // Pi inherits the user's environment . It used to be cleared down to 11 variables: with no APPDATA / LOCALAPPDATA /
    // proxy settings, the user's command-line tools ran half-broken (npm created a literal "${APPDATA}" folder in the workspace).
    // HOME / USERPROFILE are the user's real ones too (identities separate account data, not the device —
    // whichever account is signed in, Pi has full access to this computer). Only Pi's own credentials and sessions stay
    // per identity (PI_CODING_AGENT_DIR).
    let root=config.parent().ok_or("Pi配置目录无效")?;
    let run=root.file_name().and_then(|n|n.to_str()).ok_or("Pi运行编号无效")?;
    let (_registration,mut commands)=super::host::register(&h,run)?;let mut pending=std::collections::HashMap::new();
    let main=h.task_id==0&&h.project_session.is_none();
    // 只有 Bot 主对话的一轮对话留进程；管理命令、执行任务、项目会话照旧用完就关
    let keep=main&&initial["op"]=="prompt";
    let settings:Value=if keep{serde_json::from_slice(&std::fs::read(config).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?}else{Value::Null};
    let key=if keep{warm_key(&h,&settings)}else{String::new()};
    let warm=if keep{take_warm(&key,settings["sessionFile"].as_str())}else{None};
    let reused=warm.is_some();
    let mut p=match warm{Some(p)=>p,None=>{
    let mut cmd=tokio::process::Command::new(node);
    let profile=super::host::profile(&h.app,&h.stamp)?;std::fs::create_dir_all(profile.join("home")).map_err(|e|e.to_string())?;
    cmd.args([adapter.as_os_str(),config.as_os_str()]).current_dir(root).env("PI_CODING_AGENT_DIR",&profile)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]cmd.creation_flags(0x08000000);
    let mut child=cmd.spawn().map_err(|e|format!("Pi无法启动：{e}"))?;
    #[cfg(windows)]let job=super::process_job::Job::attach(&child)?;
    let stderr=child.stderr.take().ok_or("Pi错误通道缺失")?;
    let stderr_task=tokio::spawn(async move{let mut bytes=Vec::new();let _=stderr.take(65536).read_to_end(&mut bytes).await;bytes});
    let input=child.stdin.take().ok_or("Pi输入通道缺失")?;let mut reader=BufReader::new(child.stdout.take().ok_or("Pi输出通道缺失")?);
    let (tx,rx)=tokio::sync::mpsc::channel(32);
    let reader_task=tokio::spawn(async move{loop{
        let mut bytes=Vec::new();let n=tokio::io::AsyncReadExt::take(&mut reader,2*1024*1024+1).read_until(b'\n',&mut bytes).await;
        let v=match n{Ok(0)=>break,Ok(_) if bytes.len()<=2*1024*1024=>serde_json::from_slice::<Value>(&bytes).map_err(|_|"Pi事件JSON无效".to_string()),_=>Err("Pi事件过大或通道中断".into())};
        let bad=v.is_err();if tx.send(v).await.is_err()||bad{break}
    }});
    Proc{child,input,rx,reader_task,stderr_task,root:root.to_path_buf(),#[cfg(windows)]_job:job,key:key.clone(),session:None}
    }};
    // 接着用留下的进程：这一轮的网关地址、令牌、运行目录、系统提示随消息一起换过去（adapter.mjs nextTurn）
    let initial=if reused{let mut v=initial;v["turn"]=json!({"url":settings["url"],"modelToken":settings["modelToken"],"toolToken":settings["toolToken"],"runDir":settings["runDir"],"system":settings["system"],"compactFirst":settings["compactFirst"],"providers":settings["providers"]});v}else{initial};
    let mut project_prompt=(h.project_session.is_some()&&initial["op"]=="prompt").then_some(&initial);
    if project_prompt.is_none(){p.input.write_all(format!("{initial}\n").as_bytes()).await.map_err(|e|e.to_string())?;}
    let mut start=tokio::time::Instant::now();let mut events=0;let mut sent_cancel=false;let mut ready=reused;
    let result=loop{
        let frame=tokio::select!{
            Some(mut c)=commands.recv()=>{
                let id=hex::encode(crate::carry::random::<16>());c.value["id"]=json!(id);
                if pending.len()>=64{let _=c.reply.send(Err("Pi待答命令过多".into()));continue}
                match p.input.write_all(format!("{}\n",c.value).as_bytes()).await{Ok(_)=>{pending.insert(id,c.reply);},Err(e)=>{let _=c.reply.send(Err(e.to_string()));}}continue
            },
            _=tokio::time::sleep(Duration::from_millis(100))=>{
                if h.check().is_err()||start.elapsed()>Duration::from_secs(900){
                    let _=p.input.write_all(b"{\"op\":\"cancel\"}\n").await;sent_cancel=true;break Err("执行已取消、身份改变或超时".into());
                }continue
            },
            r=p.rx.recv()=>r
        };
        let mut v:Value=match frame{Some(Ok(v))=>v,Some(Err(e))=>break Err(e),None=>break Err("Pi提前退出".into())};events+=1;if events>2_000_000{break Err("Pi事件超过限制".into())}
        // 不限一轮总时长（原来整轮 15 分钟就取消）：只在 15 分钟一点动静都没有时才当作卡死
        start=tokio::time::Instant::now();
        if let Err(e)=super::host::capture_export(&h,run,&mut v){break Err(e)}
        if let Err(e)=super::host::event(&h,run,&v){break Err(e)}
        if v["type"]=="control_result"{
            let id=v["id"].as_str().unwrap_or("");let result=if v["ok"]==true{Ok(v["data"].clone())}else{Err(v["error"].as_str().unwrap_or("Pi控制失败").to_owned())};
            if let Some(reply)=pending.remove(id){let _=reply.send(result.clone());}
            if initial["op"]=="control"&&id==initial["id"].as_str().unwrap_or("initial"){break result.map(|v|v.to_string())}
        }
        if let Some(session)=&h.project_session{
            let _lease=crate::enterprise::namespace::read_lease().await;
            if let Err(e)=h.check().and_then(|_|crate::agent::pi::event(&h.app,session,&h.stamp,&v)){break Err(e)}
        }
        if project_prompt.is_some(){
            match take_project_prompt(&mut project_prompt,&v,||h.check()){
                Ok(Some(prompt))=>if let Err(e)=p.input.write_all(format!("{prompt}\n").as_bytes()).await{break Err(e.to_string())},
                Ok(None)=>{},
                Err(e)=>break Err(e)
            }
        }
        if main&&v["type"]=="ready"{ready=true;if let Some(file)=v["sessionFile"].as_str(){p.session=Some(file.to_owned());let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,'session',?2,0,?3) ON CONFLICT(namespace,key) DO UPDATE SET summary=excluded.summary,updated=excluded.updated",rusqlite::params![h.stamp.namespace,file,crate::store::now()]);}}
        if v["type"]=="error"{break Err(v["message"].as_str().unwrap_or("Pi执行失败").chars().take(800).collect())}
        if v["type"]=="done"{
            // 会话的最后使用时间：原来每轮新起进程时由 ready 写，进程留着时没有 ready，在这里写（12 小时没用过才先压缩，见 mod.rs main_session）
            if main{let _=h.app.db().execute("UPDATE bot_contexts SET updated=?2 WHERE namespace=?1 AND key='session'",rusqlite::params![h.stamp.namespace,crate::store::now()]);}
            if main{if let Some(steps)=v["steps"].as_str().filter(|s|!s.is_empty()){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,'steps',?2,0,?3) ON CONFLICT(namespace,key) DO UPDATE SET summary=excluded.summary,updated=excluded.updated",rusqlite::params![h.stamp.namespace,steps,crate::store::now()]);}}
            // 后台任务被停下（同一个错误连着出现、步数用完）没有结果：按失败记，说明写停在哪；对话里照旧把说明发给用户
            let text=v["text"].as_str().unwrap_or("").to_owned();
            if h.task_id!=0&&h.project_session.is_none()&&v["stopped"]==true{break Err(text)}
            break h.check().map(|_|text)}
    };
    if result.is_ok(){super::runtime::remove_retired(&h.app);}
    // 旧会话文件打不开时不能每轮都卡在它上面：没等到 ready 就失败，下一轮开新会话
    // 连着 3 次都起不来才换新会话：原来失败一次就丢，一次和会话文件无关的启动错误（工具重名）让 Bot 丢了此前的全部会话上下文
    static STARTS_FAILED:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(0);
    if main&&ready{STARTS_FAILED.store(0,std::sync::atomic::Ordering::Relaxed);}
    if main&&!ready&&result.is_err()&&STARTS_FAILED.fetch_add(1,std::sync::atomic::Ordering::Relaxed)>=2{STARTS_FAILED.store(0,std::sync::atomic::Ordering::Relaxed);let _=h.app.db().execute("DELETE FROM bot_contexts WHERE namespace=?1 AND key='session'",[&h.stamp.namespace]);}
    // 这一轮顺利结束：进程留着等下一句（KEEP 后自动关）；出错、取消就照旧关掉
    // 指纹按这一轮结束时重算：Pi 自己在这一轮里写过的登录凭据（首次启动建 auth.json、刷新令牌）不算「配置变了」
    if keep&&result.is_ok()&&!sent_cancel&&p.session.is_some()&&matches!(p.child.try_wait(),Ok(None)){p.key=warm_key(&h,&settings);park(p);return result}
    let root=p.root.clone();
    let (ended,bytes)=shutdown(p,!sent_cancel&&result.is_err()).await;
    let diagnostic=String::from_utf8_lossy(&bytes).replace(&h.model_token,"[redacted]").replace(&h.tool_token,"[redacted]");
    let diagnostic=if h.cfg.key.is_empty(){diagnostic}else{diagnostic.replace(&h.cfg.key,"[redacted]")};
    if !diagnostic.is_empty(){let _=super::private_write(&root.join("stderr.log"),diagnostic.as_bytes());}
    let result=result.map_err(|e|if diagnostic.is_empty(){e}else{format!("{e}：{}",diagnostic.chars().take(1200).collect::<String>())});
    if result.is_ok()&&!matches!(ended,Ok(Ok(s)) if s.success()){return Err("Pi未正常关闭，未确认任务完成".into())}result
}

#[test]
fn project_prompt_waits_for_ready_and_honors_stop(){
    let prompt=json!({"op":"prompt","text":"first"});
    let ready=json!({"type":"ready"});
    let done=json!({"type":"done"});
    let mut pending=Some(&prompt);
    assert_eq!(take_project_prompt(&mut pending,&json!({"type":"control_result"}),||panic!()),Ok(None));
    assert_eq!(take_project_prompt(&mut pending,&ready,||Ok(())),Ok(Some(&prompt)));
    assert_eq!(take_project_prompt(&mut pending,&ready,||panic!()),Ok(None));
    assert_eq!(take_project_prompt(&mut pending,&done,||panic!()),Ok(None));
    pending=Some(&prompt);
    assert_eq!(take_project_prompt(&mut pending,&ready,||Err("stopped".into())),Err("stopped".into()));
    assert!(pending.is_none());
    pending=Some(&prompt);
    assert!(take_project_prompt(&mut pending,&done,||panic!()).is_err());
}
