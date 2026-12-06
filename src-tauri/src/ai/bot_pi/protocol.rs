use std::{path::Path,sync::Arc,time::Duration};
use tokio::io::{AsyncBufReadExt,AsyncReadExt,AsyncWriteExt,BufReader};
use serde_json::{json,Value};
use super::bridge::Host;
pub async fn run(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,prompt:&str)->Result<String,String>{
    run_inner(node,adapter,config,h,json!({"op":"prompt","text":prompt})).await
}
pub async fn run_command(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,command:Value)->Result<String,String>{run_inner(node,adapter,config,h,command).await}
async fn run_inner(node:&Path,adapter:&Path,config:&Path,h:Arc<Host>,initial:Value)->Result<String,String>{
    // Pi inherits the user's environment . It used to be cleared down to 11 variables: with no APPDATA / LOCALAPPDATA /
    // proxy settings, the user's command-line tools ran half-broken (npm created a literal "${APPDATA}" folder in the workspace).
    // HOME / USERPROFILE are the user's real ones too (identities separate account data, not the device —
    // whichever account is signed in, Pi has full access to this computer). Only Pi's own credentials and sessions stay
    // per identity (PI_CODING_AGENT_DIR).
    let mut cmd=tokio::process::Command::new(node);
    let root=config.parent().ok_or("Pi配置目录无效")?;
    let profile=super::host::profile(&h.app,&h.stamp)?;std::fs::create_dir_all(profile.join("home")).map_err(|e|e.to_string())?;
    let run=root.file_name().and_then(|n|n.to_str()).ok_or("Pi运行编号无效")?;
    let (_registration,mut commands)=super::host::register(&h,run)?;let mut pending=std::collections::HashMap::new();
    cmd.args([adapter.as_os_str(),config.as_os_str()]).current_dir(root).env("PI_CODING_AGENT_DIR",&profile)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]cmd.creation_flags(0x08000000);
    let mut child=cmd.spawn().map_err(|e|format!("Pi无法启动：{e}"))?;
    #[cfg(windows)]let _process_job=super::process_job::Job::attach(&child)?;
    let stderr=child.stderr.take().ok_or("Pi错误通道缺失")?;
    let mut stderr_task=tokio::spawn(async move{let mut bytes=Vec::new();let _=stderr.take(65536).read_to_end(&mut bytes).await;bytes});
    let mut input=child.stdin.take().ok_or("Pi输入通道缺失")?;let mut reader=BufReader::new(child.stdout.take().ok_or("Pi输出通道缺失")?);
    let (tx,mut rx)=tokio::sync::mpsc::channel(32);
    let reader_task=tokio::spawn(async move{loop{
        let mut bytes=Vec::new();let n=tokio::io::AsyncReadExt::take(&mut reader,2*1024*1024+1).read_until(b'\n',&mut bytes).await;
        let v=match n{Ok(0)=>break,Ok(_) if bytes.len()<=2*1024*1024=>serde_json::from_slice::<Value>(&bytes).map_err(|_|"Pi事件JSON无效".to_string()),_=>Err("Pi事件过大或通道中断".into())};
        let bad=v.is_err();if tx.send(v).await.is_err()||bad{break}
    }});
    input.write_all(format!("{initial}\n").as_bytes()).await.map_err(|e|e.to_string())?;
    let mut start=tokio::time::Instant::now();let mut events=0;let mut sent_cancel=false;let main=h.task_id==0&&h.project_session.is_none();let mut ready=false;
    let result=loop{
        let frame=tokio::select!{
            Some(mut c)=commands.recv()=>{
                let id=hex::encode(crate::carry::random::<16>());c.value["id"]=json!(id);
                if pending.len()>=64{let _=c.reply.send(Err("Pi待答命令过多".into()));continue}
                match input.write_all(format!("{}\n",c.value).as_bytes()).await{Ok(_)=>{pending.insert(id,c.reply);},Err(e)=>{let _=c.reply.send(Err(e.to_string()));}}continue
            },
            _=tokio::time::sleep(Duration::from_millis(100))=>{
                if h.check().is_err()||start.elapsed()>Duration::from_secs(900){
                    let _=input.write_all(b"{\"op\":\"cancel\"}\n").await;sent_cancel=true;break Err("执行已取消、身份改变或超时".into());
                }continue
            },
            r=rx.recv()=>r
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
        if main&&v["type"]=="ready"{ready=true;if let Some(file)=v["sessionFile"].as_str(){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,'session',?2,0,?3) ON CONFLICT(namespace,key) DO UPDATE SET summary=excluded.summary,updated=excluded.updated",rusqlite::params![h.stamp.namespace,file,crate::store::now()]);}}
        if v["type"]=="error"{break Err(v["message"].as_str().unwrap_or("Pi执行失败").chars().take(800).collect())}
        if v["type"]=="done"{
            if main{if let Some(steps)=v["steps"].as_str().filter(|s|!s.is_empty()){let _=h.app.db().execute("INSERT INTO bot_contexts VALUES(?1,'steps',?2,0,?3) ON CONFLICT(namespace,key) DO UPDATE SET summary=excluded.summary,updated=excluded.updated",rusqlite::params![h.stamp.namespace,steps,crate::store::now()]);}}
            break h.check().map(|_|v["text"].as_str().unwrap_or("").to_owned())}
    };
    // 旧会话文件打不开时不能每轮都卡在它上面：没等到 ready 就失败，下一轮开新会话
    // 连着 3 次都起不来才换新会话：原来失败一次就丢，一次和会话文件无关的启动错误（工具重名）让 Bot 丢了此前的全部会话上下文
    static STARTS_FAILED:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(0);
    if main&&ready{STARTS_FAILED.store(0,std::sync::atomic::Ordering::Relaxed);}
    if main&&!ready&&result.is_err()&&STARTS_FAILED.fetch_add(1,std::sync::atomic::Ordering::Relaxed)>=2{STARTS_FAILED.store(0,std::sync::atomic::Ordering::Relaxed);let _=h.app.db().execute("DELETE FROM bot_contexts WHERE namespace=?1 AND key='session'",[&h.stamp.namespace]);}
    if !sent_cancel&&result.is_err(){let _=input.write_all(b"{\"op\":\"cancel\"}\n").await;}
    let _=input.write_all(b"{\"op\":\"close\"}\n").await;drop(input);
    let ended=tokio::time::timeout(Duration::from_secs(8),child.wait()).await;
    if !matches!(ended,Ok(Ok(_))){
        #[cfg(windows)]if let Some(pid)=child.id(){let mut c=tokio::process::Command::new("taskkill.exe");c.args(["/PID",&pid.to_string(),"/T","/F"]).creation_flags(0x08000000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());let _=c.status().await;}
        let _=child.start_kill();let _=child.wait().await;
    }
    reader_task.abort();
    let diagnostic=match tokio::time::timeout(Duration::from_millis(250),&mut stderr_task).await{Ok(Ok(b))=>String::from_utf8_lossy(&b).replace(&h.model_token,"[redacted]").replace(&h.tool_token,"[redacted]"),_=>{stderr_task.abort();String::new()}};
    let diagnostic=if h.cfg.key.is_empty(){diagnostic}else{diagnostic.replace(&h.cfg.key,"[redacted]")};
    if !diagnostic.is_empty(){let _=super::private_write(&root.join("stderr.log"),diagnostic.as_bytes());}
    let result=result.map_err(|e|if diagnostic.is_empty(){e}else{format!("{e}：{}",diagnostic.chars().take(1200).collect::<String>())});
    if result.is_ok()&&!matches!(ended,Ok(Ok(s)) if s.success()){return Err("Pi未正常关闭，未确认任务完成".into())}result
}
