use super::*;
use crate::store;
use std::time::Duration;
fn app()->(store::TempDir,Shared){let p=std::env::temp_dir().join(format!("nuttle-project-pi-{}",hex8()));(store::TempDir(p.clone()),Arc::new(store::open(p).unwrap()))}
fn configure(a:&Shared,url:&str){let d=a.db();store::set_setting(&d,"llm_base_url",url).unwrap();store::set_setting(&d,"llm_model","fixture-a").unwrap();}
fn session(a:&Shared,id:&str){let d=a.db();d.execute("INSERT INTO agent_projects(id,name,dir,agents,created) VALUES('dir','fixture','C:/fixture','[\"pi\"]',1)",[]).unwrap();d.execute("INSERT INTO agent_sessions(id,project,agent,title,st,created,updated) VALUES(?1,'dir','pi','fixture','idle',1,1)",[id]).unwrap();let ns=crate::bot_memory::namespace(&d).unwrap();d.execute("INSERT INTO agent_pi_sessions(session,namespace,created) VALUES(?1,?2,1)",params![id,ns]).unwrap();}

#[tokio::test]async fn project_pi_owner_guards_all_history_and_cached_decisions(){
    let(_temp,a)=app();let id="0011223344556677";session(&a,id);emit(&a,id,"text",Some("PRIVATE_PROJECT_TEXT"),None,None);assert!(hist(&a.db(),id,None,10).is_some());
    a.db().execute("INSERT INTO agent_asks(rid,session,kind,body,result,created) VALUES('asked',?1,'perm','{}','allowed',1)",[id]).unwrap();
    a.db().execute("UPDATE team_namespace_active SET namespace_id='other',epoch=epoch+1",[]).unwrap();
    assert!(hist(&a.db(),id,None,10).is_none());assert!(agent_of(&a.db(),id).is_none());assert!(super::super::decide(&a,"asked","allow",&json!([]),None,"test").is_err());assert!(rename(&a,id,"leak").is_err());assert!(remove_session(&a,id).is_err());assert_eq!(view(&a).await["sessions"],json!([]));assert_eq!(pending(&a.db()),json!([]));
}
#[test]fn project_pi_model_config_is_checked_without_silent_fallback(){
    let(_temp,a)=app();assert!(pick(&a.db(),None,None).is_err());configure(&a,"http://127.0.0.1:1");assert!(pick(&a.db(),Some(""),Some("auto")).is_ok());assert!(pick(&a.db(),Some(""),Some("")).is_ok());assert_eq!(catalog(&a.db())["models"][0]["defaultEffort"],"auto");assert!(pick(&a.db(),Some("missing"),None).is_err());assert!(pick(&a.db(),None,Some("max")).is_err());
    assert_eq!(catalog(&a.db())["installed"],false);assert_eq!(catalog(&a.db())["configured"],true);
}
#[tokio::test]async fn project_pi_recovers_stale_requests_and_preserves_history(){
    let(_temp,a)=app();let id="0011223344556677";session(&a,id);a.db().execute("UPDATE agent_sessions SET st='waiting' WHERE id=?1",[id]).unwrap();a.db().execute("INSERT INTO agent_asks(rid,session,kind,body,created) VALUES('stale',?1,'perm','{}',1)",[id]).unwrap();recover(&a);assert_eq!(a.db().query_row("SELECT st FROM agent_sessions WHERE id=?1",[id],|r|r.get::<_,String>(0)).unwrap(),"stopped");assert_eq!(a.db().query_row("SELECT result FROM agent_asks WHERE rid='stale'",[],|r|r.get::<_,String>(0)).unwrap(),"expired");assert!(hist(&a.db(),id,None,10).is_some());
}
#[tokio::test]async fn project_pi_rejects_session_files_outside_owned_history(){
    let(_temp,a)=app();let ns=crate::bot_memory::namespace(&a.db()).unwrap();let id="0011223344556677";let root=sdk::project::session_root(&a,&ns,id).unwrap();std::fs::create_dir_all(&root).unwrap();let _work_cleanup=store::TempDir(sdk::runtime::work_root(&a).unwrap());std::fs::write(root.join("owned.jsonl"),"{}\n").unwrap();std::fs::write(a.data.join("outside.jsonl"),"secret").unwrap();assert!(sdk::project::check_session_file(&a,&ns,id,root.join("owned.jsonl").to_str().unwrap()).is_ok());assert!(sdk::project::check_session_file(&a,&ns,id,a.data.join("outside.jsonl").to_str().unwrap()).is_err());
}

async fn idle(a:&Shared,id:&str){tokio::time::timeout(Duration::from_secs(45),async{loop{let state=a.db().query_row("SELECT st FROM agent_sessions WHERE id=?1",[id],|r|r.get::<_,String>(0)).unwrap();if matches!(state.as_str(),"idle"|"error"|"stopped")&&!lives().lock().unwrap().contains_key(&key(a,id)){assert_ne!(state,"error","{}",hist(&a.db(),id,None,100).unwrap());break}tokio::time::sleep(Duration::from_millis(50)).await}}).await.expect("Pi conversation did not settle");}
async fn approval(a:&Shared,id:&str)->String{tokio::time::timeout(Duration::from_secs(15),async{loop{if let Ok(rid)=a.db().query_row("SELECT rid FROM agent_asks WHERE session=?1 AND result IS NULL ORDER BY created DESC LIMIT 1",[id],|r|r.get::<_,String>(0)){break rid}tokio::time::sleep(Duration::from_millis(30)).await}}).await.unwrap()}
fn texts(a:&Shared,id:&str)->String{hist(&a.db(),id,None,100).unwrap()["events"].as_array().unwrap().iter().filter(|e|e["kind"]=="text").filter_map(|e|e["text"].as_str()).collect::<Vec<_>>().join("\n")}

#[tokio::test]
#[ignore="Explicit full SDK test; requires pinned local SDK and Node fixtures, never downloads"]
async fn project_pi_full_sdk_persistence_isolation_permissions_model_and_stop(){
    use axum::{routing::post,Json,Router};
    let(_temp,a)=app();let _work_cleanup=store::TempDir(sdk::runtime::work_root(&a).unwrap());
    let source=std::env::var_os("NUTTLE_PI_TEST_SDK").map(PathBuf::from).unwrap_or_else(||PathBuf::from("F:/CCProjects/Nuttle/data/pi/runtime/1.9.1"));
    let node=PathBuf::from(std::env::var_os("NUTTLE_PI_TEST_NODE").expect("Set pinned NUTTLE_PI_TEST_NODE"));sdk::runtime::seed_test_runtime(&a,&source,&node).unwrap();
    let requests=Arc::new(Mutex::new(Vec::<Value>::new()));let release=Arc::new(AtomicBool::new(false));let captured=requests.clone();let wait=release.clone();
    let router=Router::new().route("/chat/completions",post(move|Json(b):Json<Value>|{let captured=captured.clone();let wait=wait.clone();async move{
        captured.lock().unwrap().push(b.clone());let messages=b["messages"].as_array().unwrap();let at=messages.iter().rposition(|m|m["role"]=="user").unwrap_or(0);let user=messages[at]["content"].as_str().map(str::to_owned).unwrap_or_else(||messages[at]["content"].to_string());let tools=messages[at+1..].iter().filter(|m|m["role"]=="tool").count();
        if user.contains("WAIT_MODEL"){while !wait.load(Ordering::Acquire){tokio::time::sleep(Duration::from_millis(30)).await;}}
        if user.contains("WAIT_STOP"){tokio::time::sleep(Duration::from_secs(30)).await;}
        if user.contains("WAIT_ERROR"){while !wait.load(Ordering::Acquire){tokio::time::sleep(Duration::from_millis(30)).await;}return Json(json!({"error":{"message":"EXPECTED_MODEL_FAILURE"}}))}
        let write=user.contains("WRITE_");let command=user.contains("RUN_COMMAND");
        let message=if (write||command)&&tools==0{
            let(name,args)=if command{(if cfg!(windows){"powershell"}else{"bash"},json!({"command":if cfg!(windows){"Set-Content -LiteralPath command-proof.txt -Value proof -Encoding utf8"}else{"printf proof > command-proof.txt"}}))}else{("write",json!({"path":if user.contains("ESCAPE"){ "../escaped.txt" }else if user.contains("DENIED"){ "denied.txt" }else{ "proof.txt" },"content":"verified"}))};
            json!({"role":"assistant","content":null,"tool_calls":[{"id":format!("call-{}",hex8()),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
        }else if user.contains("WRITE_ARTIFACT")&&tools==1{json!({"role":"assistant","content":null,"tool_calls":[{"id":format!("pub-{}",hex8()),"type":"function","function":{"name":"publish_artifact","arguments":"{\"path\":\"proof.txt\"}"}}]})}
        else{let response=if user.contains("RECALL_SECRET"){if messages.iter().any(|m|m["content"].to_string().contains("ALPHA_SECRET_42")){"ALPHA_SECRET_42"}else{"NO_SECRET"}}else if user.contains("BETA_ONLY"){"BETA_ONLY_OK"}else if user.contains("WRITE_DENIED"){"DENIED_ACK"}else if user.contains("WRITE_ESCAPE"){"ESCAPE_ACK"}else if user.contains("WRITE_"){"WRITE_OK"}else{"TURN_OK"};json!({"role":"assistant","content":response})};
        Json(json!({"choices":[{"message":message}],"usage":{"prompt_tokens":120,"completion_tokens":12,"total_tokens":132}}))
    }}));let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let url=format!("http://{}",listener.local_addr().unwrap());let server=tokio::spawn(async move{axum::serve(listener,router).await.unwrap()});configure(&a,&url);
    {let d=a.db();store::set_setting(&d,"llm_more",&json!([{"id":"second","base_url":url,"model":"fixture-b"}]).to_string()).unwrap();}
    let work=a.data.join("workspace");std::fs::create_dir_all(&work).unwrap();std::fs::write(work.join("AGENTS.md"),"PROJECT_RULE_ONLY").unwrap();
    let project=add_project(&a,&json!({"dir":work,"name":"Pi fixture","agents":["pi"],"mode":"all"})).await.unwrap()["id"].as_str().unwrap().to_owned();
    let first=open(&a,&project,"pi","ALPHA_SECRET_42",None,(Some(""),Some("auto"))).await.unwrap();idle(&a,&first).await;
    say(&a,&first,"RECALL_SECRET",None).await.unwrap();idle(&a,&first).await;assert!(texts(&a,&first).contains("ALPHA_SECRET_42"));let native=a.db().query_row("SELECT session_file FROM agent_pi_sessions WHERE session=?1",[&first],|r|r.get::<_,String>(0)).unwrap();assert!(std::path::Path::new(&native).is_file());
    let second=open(&a,&project,"pi","BETA_ONLY",None,(Some(""),None)).await.unwrap();idle(&a,&second).await;assert!(!texts(&a,&second).contains("ALPHA_SECRET_42"));assert!(requests.lock().unwrap().iter().filter(|r|r["messages"].to_string().contains("BETA_ONLY")).all(|r|!r["messages"].to_string().contains("ALPHA_SECRET_42")));
    let reopened=Arc::new(store::open(a.data.clone()).unwrap());say(&reopened,&first,"RECALL_SECRET",None).await.unwrap();idle(&reopened,&first).await;assert!(texts(&reopened,&first).matches("ALPHA_SECRET_42").count()>=2);
    say(&a,&first,"WRITE_ARTIFACT",None).await.unwrap();idle(&a,&first).await;assert_eq!(std::fs::read_to_string(work.join("proof.txt")).unwrap(),"verified");assert!(texts(&a,&first).contains("/api/bot/artifacts?id="));assert_eq!(a.db().query_row("SELECT count(*) FROM bot_chat",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    say(&a,&first,"WRITE_ESCAPE",None).await.unwrap();idle(&a,&first).await;assert!(!a.data.join("escaped.txt").exists());
    update_project(&a,&json!({"id":project,"mode":"ask"})).await.unwrap();say(&a,&first,"WRITE_DENIED",None).await.unwrap();let rid=approval(&a,&first).await;assert_eq!(super::super::decide(&a,&rid,"deny",&json!([]),None,"test").unwrap(),"denied");assert_eq!(super::super::decide(&a,&rid,"allow",&json!([]),None,"test").unwrap(),"denied");idle(&a,&first).await;assert!(!work.join("denied.txt").exists());
    say(&a,&first,"WRITE_APPROVED",None).await.unwrap();let rid=approval(&a,&first).await;assert_eq!(super::super::decide(&a,&rid,"allow",&json!([]),None,"test").unwrap(),"allowed");idle(&a,&first).await;assert_eq!(std::fs::read_to_string(work.join("proof.txt")).unwrap(),"verified");
    update_project(&a,&json!({"id":project,"mode":"edits"})).await.unwrap();say(&a,&first,"WRITE_EDITS",None).await.unwrap();idle(&a,&first).await;assert!(pending(&a.db()).as_array().unwrap().is_empty());say(&a,&first,"RUN_COMMAND",None).await.unwrap();let rid=approval(&a,&first).await;super::super::decide(&a,&rid,"allow",&json!([]),None,"test").unwrap();idle(&a,&first).await;assert!(std::fs::read_to_string(work.join("command-proof.txt")).unwrap().contains("proof"));
    say(&a,&first,"WAIT_MODEL",None).await.unwrap();tokio::time::timeout(Duration::from_secs(10),async{while !requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("WAIT_MODEL")){tokio::time::sleep(Duration::from_millis(20)).await;}}).await.unwrap();set(&a,&first,Some("second"),Some("auto")).unwrap();say(&a,&first,"NEXT_MODEL",None).await.unwrap();release.store(true,Ordering::Release);idle(&a,&first).await;let all=requests.lock().unwrap().clone();assert!(all.iter().any(|r|r["model"]=="fixture-a"&&r["messages"].to_string().contains("WAIT_MODEL")));assert!(all.iter().any(|r|r["model"]=="fixture-b"&&r["messages"].to_string().contains("NEXT_MODEL")));
    say(&a,&first,"WAIT_STOP",None).await.unwrap();tokio::time::sleep(Duration::from_millis(200)).await;say(&a,&first,"SHOULD_NOT_RUN",Some("queued-stop")).await.unwrap();stop(&a,&first).unwrap();tokio::time::sleep(Duration::from_secs(2)).await;assert!(!requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("SHOULD_NOT_RUN")));assert!(hist(&a.db(),&first,None,100).unwrap()["events"].as_array().unwrap().iter().any(|e|e["kind"]=="unqueued"&&e["cid"]=="queued-stop"));
    release.store(false,Ordering::Release);say(&a,&second,"WAIT_ERROR",None).await.unwrap();tokio::time::timeout(Duration::from_secs(10),async{while !requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("WAIT_ERROR")){tokio::time::sleep(Duration::from_millis(20)).await;}}).await.unwrap();say(&a,&second,"ERROR_QUEUE_MUST_NOT_RUN",Some("error-queue")).await.unwrap();release.store(true,Ordering::Release);
    tokio::time::timeout(Duration::from_secs(15),async{while lives().lock().unwrap().contains_key(&key(&a,&second)){tokio::time::sleep(Duration::from_millis(30)).await;}}).await.unwrap();assert_eq!(a.db().query_row("SELECT st FROM agent_sessions WHERE id=?1",[&second],|r|r.get::<_,String>(0)).unwrap(),"error");assert!(hist(&a.db(),&second,None,100).unwrap()["events"].as_array().unwrap().iter().any(|e|e["kind"]=="unqueued"&&e["cid"]=="error-queue"));assert!(!requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("ERROR_QUEUE_MUST_NOT_RUN")));
    a.db().execute("UPDATE team_namespace_active SET namespace_id='other',epoch=epoch+1",[]).unwrap();assert!(hist(&a.db(),&first,None,100).is_none());assert!(say(&a,&first,"PRIVATE_READ",None).await.is_err());assert!(view(&a).await["sessions"].as_array().unwrap().is_empty());
    server.abort();
}
