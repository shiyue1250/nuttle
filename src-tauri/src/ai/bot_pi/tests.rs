use super::*;
use std::sync::{Mutex,atomic::AtomicUsize};
use axum::{Router,routing::post,Json};

/// 假模型按 OpenAI 流式格式回（Pi 自己的 openai-completions 只认流式）：把一条 chat.completion 拆成增量 + 结束帧
pub(crate) fn sse(v:Value)->axum::response::Response{
    use axum::response::IntoResponse;
    let mut d=v["choices"][0]["message"].clone();let tools=d["tool_calls"].as_array().is_some_and(|t|!t.is_empty());
    if let Some(cs)=d["tool_calls"].as_array_mut(){for(i,c)in cs.iter_mut().enumerate(){c["index"]=json!(i)}}
    let a=json!({"id":"f","object":"chat.completion.chunk","model":"fixture","choices":[{"index":0,"delta":d,"finish_reason":null}]});
    let b=json!({"id":"f","object":"chat.completion.chunk","model":"fixture","choices":[{"index":0,"delta":{},"finish_reason":if tools{"tool_calls"}else{"stop"}}],"usage":v["usage"]});
    ([("content-type","text/event-stream")],format!("data: {a}\n\ndata: {b}\n\ndata: [DONE]\n\n")).into_response()
}

#[tokio::test]
#[ignore="Explicit full locked SDK integration; requires the independently installed Pi1.12.0/Node22 fixture"]
async fn full_sdk_main_child_artifacts_and_scoped_memory(){
    let dir=std::env::temp_dir().join(format!("nuttle-pi-e2e-{}",hex::encode(crate::carry::random::<8>())));
    let _data=store::TempDir(dir.clone());let app=Arc::new(store::open(dir).unwrap());
    let _work=store::TempDir(runtime::work_root(&app).unwrap());
    let sdk_dir=std::env::var_os("NUTTLE_PI_TEST_SDK_DIR").map(std::path::PathBuf::from).unwrap_or_else(||std::path::PathBuf::from("F:/CCProjects/Nuttle/data/pi/runtime/1.12.0"));let sdk=sdk_dir.as_path();
    let fixture_node=std::env::var_os("NUTTLE_PI_TEST_NODE").map(std::path::PathBuf::from).unwrap_or_else(||std::path::PathBuf::from("C:/Program Files/nodejs/node.exe"));let node=fixture_node.as_path();
    runtime::seed_test_runtime(&app,sdk,node).unwrap();
    let requests=Arc::new(Mutex::new(Vec::<Value>::new()));let captured=requests.clone();let bad_input=Arc::new(Mutex::new(String::new()));let bad=bad_input.clone();let inflight=Arc::new(AtomicUsize::new(0));let peak=Arc::new(AtomicUsize::new(0));let live=inflight.clone();let high=peak.clone();
    let route=Router::new().route("/chat/completions",post(move|Json(b):Json<Value>|{let captured=captured.clone();let live=live.clone();let high=high.clone();let bad=bad.clone();async move{
        let concurrent=live.fetch_add(1,Ordering::SeqCst)+1;high.fetch_max(concurrent,Ordering::SeqCst);tokio::time::sleep(std::time::Duration::from_millis(100)).await;live.fetch_sub(1,Ordering::SeqCst);
        captured.lock().unwrap().push(b.clone());
        // 只看这一轮（最后一条用户消息之后）：主 Bot 的 create_artifact 平时不加载，先 load_tools 再调用；同一会话的第二轮没有新工具调用就直接答
        let all=b["messages"].as_array().unwrap();let turn=&all[all.iter().rposition(|m|m["role"]=="user").unwrap_or(0)..];
        let called=|n:&str|turn.iter().any(|m|m["tool_calls"].as_array().is_some_and(|a|a.iter().any(|c|c["function"]["name"]==n)));
        let main_turn=b["messages"].to_string().contains("MAIN_SECRET_CONTEXT")&&!called("load_tools");
        if main_turn{return sse(json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"load","type":"function","function":{"name":"load_tools","arguments":"{\"names\":[\"create_artifact\"]}"}}]}}]}))}
        let done=called("create_artifact")||called("run_skill_script")||b["messages"].to_string().contains("WARM_SECOND_TURN");
        if b["messages"].to_string().contains("EXPECTED_SCRIPT_FAILURE")&&!done{
            return sse(json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"failure-proof","type":"function","function":{"name":"run_skill_script","arguments":json!({"skill":"builtin:table_report","script":"table_report.py","input_ids":[bad.lock().unwrap().clone()],"args":[]}).to_string()}}]}}]}))
        }
        sse(json!({"choices":[{"message":if done{json!({"role":"assistant","content":"HOST_AND_SDK_ROUNDTRIP_OK"})}else{json!({"role":"assistant","content":null,"reasoning_content":"SDK_PRIVATE_REASONING_PROOF","tool_calls":[{"id":"proof","type":"function","function":{"name":"create_artifact","arguments":"{\"name\":\"proof.txt\",\"text\":\"SDK_ARTIFACT_PROOF\"}"}}]})}}],"usage":{"prompt_tokens":12,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":4}}}))
    }}));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let server=tokio::spawn(async move{axum::serve(listener,route).await.unwrap()});
    // 模型都在 Pi：假模型按自定义服务商写进这个身份的 models.json，设成默认（与「配置模型」里加一家一样）
    std::fs::write(host::profile(&app,&files::stamp(&app).unwrap()).unwrap().join("models.json"),json!({"providers":{"fixture":{"name":"Fixture","baseUrl":format!("http://{address}"),"api":"openai-completions","apiKey":"fixture-key","compat":{"thinkingFormat":"deepseek","requiresReasoningContentOnAssistantMessages":true},"models":[{"id":"fixture","name":"fixture","reasoning":true,"input":["text","image"]}]}}}).to_string()).unwrap();
    crate::llm::set_pi_models(&app.db(),&json!([{"provider":"fixture","id":"fixture","name":"fixture","reasoning":true,"image":true}]));host::set_native_model(&app,"fixture","fixture").unwrap();
    {let db=app.db();store::set_setting(&db,"llm_consent","pi-native://fixture").unwrap();
        crate::bot_memory::save(&db,&json!({"content":"明确要求：只使用本次受管目录","source":"user:fixture"}),true).unwrap();}
    let old=app.data.join("pi/runtime/1.9.1");std::fs::create_dir_all(old.join("node_modules")).unwrap();
    let main_prompt=json!({"prompt":"MAIN_SECRET_CONTEXT: create the fixture report","images":[]}).to_string();
    let result=main(&app,&main_prompt,"Use create_artifact to produce the requested report.",vec![],files::stamp(&app).unwrap()).await.unwrap();assert!(result.0.contains("HOST_AND_SDK_ROUNDTRIP_OK"));assert!(result.0.contains("/api/bot/artifacts?id="));
    assert!(requests.lock().unwrap().iter().any(|r|r["messages"].as_array().unwrap().iter().any(|m|m["role"]=="assistant"&&m["reasoning_content"]=="SDK_PRIVATE_REASONING_PROOF")),"SDK must replay provider reasoning for tool continuation");
    assert!(!result.0.contains("SDK_PRIVATE_REASONING_PROOF"),"private reasoning is not the final answer");
    for _ in 0..100{if !old.exists(){break}tokio::time::sleep(std::time::Duration::from_millis(50)).await;}
    assert!(!old.exists(),"the older engine is removed once the new one has finished a turn");
    // 主对话一轮结束后进程留着，下一句用同一个进程接着答
    let first=protocol::warm_pid().expect("main Bot process kept after a finished turn");
    let again=main(&app,&json!({"prompt":"WARM_SECOND_TURN","latest_user_text":"WARM_SECOND_TURN","images":[]}).to_string(),"Use create_artifact to produce the requested report.",vec![],files::stamp(&app).unwrap()).await.unwrap();assert!(again.0.contains("HOST_AND_SDK_ROUNDTRIP_OK"));
    assert_eq!(protocol::warm_pid(),Some(first),"second main turn must reuse the kept process");
    assert!(requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("WARM_SECOND_TURN")));
    protocol::kill_warm();
    requests.lock().unwrap().clear();
    let result=execute(&app,"CHILD_TASK_ONLY: create a separate report","Use create_artifact.",vec![],77,Arc::new(AtomicBool::new(false)),None,None).await.unwrap();assert!(result.0.contains("SDK_ROUNDTRIP_OK"));
    assert!(requests.lock().unwrap().iter().all(|r|!r.to_string().contains("MAIN_SECRET_CONTEXT")));
    // 运行信息只给执行任务直接带上；主 Bot 用 nuttle__read_guide「运行信息」按需读
    assert!(requests.lock().unwrap().iter().any(|r|r["messages"].to_string().contains("Pi coding-agent SDK")&&r["messages"].to_string().contains("actual_model")),"host must provide runtime identity without scanning configuration files");
    let db=app.db();assert_eq!(db.query_row("SELECT count(*) FROM bot_pi_runs WHERE status='completed'",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    let files=std::fs::read_dir(app.data.join("pi/files/artifacts")).unwrap().count();assert_eq!(files,2);
    let run_directory=runtime::work_root(&app).unwrap().join("runs");assert_eq!(std::fs::read_dir(run_directory).unwrap().filter_map(Result::ok).filter(|e|e.path().join("usage.json").is_file()&&!e.path().join("config.json").exists()).count(),3);
    drop(db);
    let listed=runs(&app,&std::collections::HashMap::from([("task_id".into(),"77".into())])).unwrap();
    assert_eq!(listed["total"],1);
    let trace=runs(&app,&std::collections::HashMap::from([("run_id".into(),listed["list"][0]["run_id"].as_str().unwrap().into())])).unwrap();
    assert!(trace["list"][0]["trace"].as_array().unwrap().iter().any(|r|r["text"].as_str().unwrap_or("").contains("HOST_AND_SDK_ROUNDTRIP_OK")));
    // A dropped host future must reclaim its entire owned process tree.
    #[cfg(windows)]{
        let marker=app.data.join("late-write.txt");let ready=app.data.join("child-ready.txt");
        let delayed=format!("setTimeout(()=>require('fs').writeFileSync({},'late'),6000)",json!(marker));
        let program=format!("require('child_process').spawn(process.execPath,['-e',{}],{{detached:true,windowsHide:true,stdio:'ignore'}});require('fs').writeFileSync({},'ready');setInterval(()=>{{}},1000)",json!(delayed),json!(ready));
        let mut command=tokio::process::Command::new(runtime::node(&app).unwrap());command.args(["-e",&program]).kill_on_drop(true).creation_flags(0x08000000);
        let mut child=command.spawn().unwrap();let job=process_job::Job::attach(&child).unwrap();
        for _ in 0..100{if ready.exists(){break}tokio::time::sleep(std::time::Duration::from_millis(50)).await;}
        assert!(ready.exists());drop(job);let _=child.wait().await;
        tokio::time::sleep(std::time::Duration::from_secs(7)).await;assert!(!marker.exists(),"owned descendant survived host drop");
    }
    assert!(execute(&app,"task","system",vec![],78,Arc::new(AtomicBool::new(false)),Some("unknown"),None).await.is_err());
    let project=app.data.join("registered-project");std::fs::create_dir_all(&project).unwrap();
    app.db().execute("INSERT INTO agent_projects(id,name,dir,agents,mode,created) VALUES('fixture-project','Registered fixture',?1,'[]','ask',1)",[project.to_string_lossy()]).unwrap();
    peak.store(0,Ordering::SeqCst);
    let (a,b)=tokio::join!(execute(&app,"TASK_A","system",vec![],79,Arc::new(AtomicBool::new(false)),Some("fixture-project"),None),execute(&app,"TASK_B","system",vec![],80,Arc::new(AtomicBool::new(false)),Some("fixture-project"),None));
    assert!(a.is_ok(),"{a:?}");assert!(b.is_ok(),"{b:?}");assert_eq!(peak.load(Ordering::SeqCst),1,"same-directory workers overlapped");
    assert_eq!(runs(&app,&std::collections::HashMap::from([("project_id".into(),"fixture-project".into())])).unwrap()["total"],2);
    let invalid=files::upload(&app,"unsupported.txt",b"expected unsupported report input").unwrap();*bad_input.lock().unwrap()=invalid["id"].as_str().unwrap().into();let a=app.clone();let approved=Arc::new(AtomicBool::new(false));let accepted=approved.clone();
    let approval=tokio::spawn(async move{loop{let row={crate::platforms::pending(&a.db()).into_iter().find(|r|r["action"]=="pi_script"&&r["payload"]["task_id"]==81)};if let Some(row)=row{crate::platforms::decide(&a,row["id"].as_i64().unwrap(),true,"controlled failure proof").await.unwrap();accepted.store(true,Ordering::Release);break}tokio::time::sleep(std::time::Duration::from_millis(20)).await;}});
    let failure=execute(&app,&format!("EXPECTED_SCRIPT_FAILURE nuttle-input:{}",invalid["id"].as_str().unwrap()),"Run the fixture script once.",vec![],81,Arc::new(AtomicBool::new(false)),None,None).await;
    approval.abort();assert!(approved.load(Ordering::Acquire),"The controlled script must actually be approved and executed");assert!(failure.as_ref().unwrap_err().contains("已批准的脚本执行失败"));assert!(failure.is_err(),"Model success prose must not hide script failure");assert_eq!(runs(&app,&std::collections::HashMap::from([("task_id".into(),"81".into())])).unwrap()["list"][0]["status"],"failed");
    server.abort();
}

#[test]fn image_bytes_never_become_memory_search_text(){
    let input=json!({"prompt":"old summary plus current question","recall_query":"当前问题","images":[{"data":"MUST_NOT_INDEX_IMAGE_BYTES".repeat(10000)}]}).to_string();
    let(text,query)=working_text(&input,true).unwrap();assert_eq!(query,"当前问题");assert!(!text.contains("IMAGE_BYTES"));
    assert_eq!(working_text(&json!({"prompt":"legacy text","images":[]}).to_string(),true).unwrap().1,"legacy text");
}
