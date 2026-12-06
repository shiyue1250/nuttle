use super::*;
use std::sync::{Arc,Mutex,atomic::{AtomicUsize,Ordering}};
use axum::{Router,Json,routing::post,response::IntoResponse,body::Body};
use futures_util::StreamExt;

async fn start(router:Router)->(Cfg,tokio::task::JoinHandle<()>){
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let cfg=Cfg{base_url:format!("http://{}",listener.local_addr().unwrap()),model:"actual-fixture-model".into(),model_fast:String::new(),key:String::new()};
    (cfg,tokio::spawn(async move{axum::serve(listener,router).await.unwrap()}))
}
#[test]fn sse_decoder_handles_split_unicode_crlf_and_multiline(){
    let source=": ping\r\ndata: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"中文🦔\"},\"finish_reason\":\"stop\"}]}\r\n\r\n";
    let mut d=PiSseDecoder::default();let mut frames=Vec::new();for b in source.as_bytes(){frames.extend(d.feed(&[*b]).unwrap())}assert_eq!(frames.len(),1);let frame:Value=serde_json::from_str(&frames[0]).unwrap();assert_eq!(frame["choices"][0]["delta"]["content"],"中文🦔");assert!(d.feed(b"data: \xff\n").is_err());
}
#[tokio::test]async fn first_delta_arrives_before_completion_and_usage_is_recorded_once(){
    for cancel in [false,true]{
        let release=Arc::new(tokio::sync::Notify::new());let gate=release.clone();let requests=Arc::new(Mutex::new(Vec::new()));let captured=requests.clone();
        let router=Router::new().route("/chat/completions",post(move|Json(v):Json<Value>|{let gate=gate.clone();let captured=captured.clone();async move{
            captured.lock().unwrap().push(v);let(tx,rx)=tokio::sync::mpsc::channel::<String>(4);
            tokio::spawn(async move{
                let _=tx.send("data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"首段\"},\"finish_reason\":null}]}\n\n".into()).await;
                gate.notified().await;
                let _=tx.send("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"末段\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n".into()).await;
            });
            ([("content-type","text/event-stream")],Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx).map(Ok::<_,std::convert::Infallible>))).into_response()
        }}));
        let(cfg,server)=start(router).await;let opened=open_pi_chat_stream(&cfg,&[json!({"role":"user","content":"stream proof"})],&[],"off",&json!({"thinking":{"type":"disabled"},"not_forwarded":1})).await.unwrap();
        let sink=Arc::new(Mutex::new(Vec::new()));let usage=sink.clone();let(tx,mut rx)=tokio::sync::mpsc::channel(32);let worker=tokio::spawn(async move{USAGE_SINK.scope(usage,opened.forward(&cfg,&tx)).await});
        let first=tokio::time::timeout(Duration::from_secs(3),rx.recv()).await.unwrap().unwrap();assert!(first.contains("首段"));assert!(!worker.is_finished(),"must deliver content while final response is still blocked");
        if cancel{drop(rx);assert!(tokio::time::timeout(Duration::from_secs(3),worker).await.unwrap().unwrap().is_err());assert!(sink.lock().unwrap().is_empty());release.notify_one();}
        else{release.notify_one();let mut received=first;while let Some(s)=rx.recv().await{received.push_str(&s)}worker.await.unwrap().unwrap();assert!(received.contains("末段"));assert!(received.contains("[DONE]"));let entries=sink.lock().unwrap();assert_eq!(entries.len(),1);assert_eq!(entries[0]["prompt_tokens"],5);}
        let body=requests.lock().unwrap();assert_eq!(body.len(),1);assert_eq!(body[0]["model"],"actual-fixture-model");assert_eq!(body[0]["stream"],true);assert_eq!(body[0]["thinking"]["type"],"disabled");assert!(body[0].get("not_forwarded").is_none());server.abort();
    }
}
#[tokio::test]async fn json_only_provider_keeps_tool_reasoning_and_usage(){
    let router=Router::new().route("/chat/completions",post(||async{Json(json!({"choices":[{"message":{"role":"assistant","content":null,"reasoning_content":"private-reasoning","tool_calls":[{"id":"call-1","type":"function","function":{"name":"fixture","arguments":"{\"text\":\"中文\"}"}}]}}],"usage":{"prompt_tokens":8,"completion_tokens":3}}))}));
    let(cfg,server)=start(router).await;let stream=open_pi_chat_stream(&cfg,&[],&[],"auto",&serde_json::Value::Null).await.unwrap();let(tx,mut rx)=tokio::sync::mpsc::channel(32);stream.forward(&cfg,&tx).await.unwrap();drop(tx);let mut frames=String::new();while let Some(s)=rx.recv().await{frames.push_str(&s)}assert!(frames.contains("private-reasoning"));assert!(frames.contains("tool_calls"));assert!(frames.contains("\"index\":0"));assert!(frames.contains("中文"));assert!(frames.contains("prompt_tokens"));assert!(frames.contains("[DONE]"));server.abort();
}
#[tokio::test]async fn upstream_status_has_no_inner_retry_and_truncated_stream_fails(){
    let calls=Arc::new(AtomicUsize::new(0));let count=calls.clone();
    let router=Router::new().route("/chat/completions",post(move||{let count=count.clone();async move{count.fetch_add(1,Ordering::SeqCst);(axum::http::StatusCode::SERVICE_UNAVAILABLE,"fixture unavailable")}}));
    let(cfg,server)=start(router).await;let err=open_pi_chat_stream(&cfg,&[],&[],"auto",&serde_json::Value::Null).await.err().unwrap();assert_eq!(err.0,503);assert_eq!(calls.load(Ordering::SeqCst),1);server.abort();
    let router=Router::new().route("/chat/completions",post(||async{([( "content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n")}));
    let(cfg,server)=start(router).await;let stream=open_pi_chat_stream(&cfg,&[],&[],"auto",&serde_json::Value::Null).await.unwrap();let(tx,mut rx)=tokio::sync::mpsc::channel(32);assert!(stream.forward(&cfg,&tx).await.unwrap_err().contains("中断"));let part=rx.try_recv().unwrap();assert!(part.contains("partial"));assert!(!part.contains("[DONE]"));server.abort();
}
