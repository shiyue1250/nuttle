//! Project-scoped audio gateway. No personal ASR settings or credentials are changed.
use base64::Engine;
use serde_json::Value;
use crate::store::Shared;
use super::{session::Auth,transport::{self,Failure,Result}};
const B64:base64::engine::GeneralPurpose=base64::engine::general_purpose::STANDARD;
fn current(app:&Shared,auth:&Auth)->Result<()> {
    if !tokio::task::block_in_place(||auth.scope.as_ref().is_some_and(|s|s.current(&app.db()))){return Err(Failure::at(409,"企业身份已变化，语音结果已停止接收"))}Ok(())
}
fn validate(b:&Value)->Result<()> {
    let allowed=["team","project","mode","audio_b64","confirm","request_id"];
    if b.as_object().is_none_or(|o|o.keys().any(|k|!allowed.contains(&k.as_str())))||b["confirm"]!=true||!matches!(b["mode"].as_str(),Some("live"|"replay")){return Err(Failure::at(400,"请确认企业语音处理范围"))}
    for (field,len) in [("team",24),("project",24),("request_id",64)]{if b[field].as_str().is_none_or(|s|s.len()!=len||!s.bytes().all(|v|v.is_ascii_digit()||(b'a'..=b'f').contains(&v))){return Err(Failure::at(400,"企业语音范围或操作编号不正确"))}}
    let text=b["audio_b64"].as_str().filter(|s|s.len()<=2560060).ok_or_else(||Failure::at(413,"企业语音块编码超过上限"))?;
    let wav=B64.decode(text).map_err(|_|Failure::at(400,"企业语音编码不正确"))?;
    if wav.len()<=44||wav.len()>1920044||wav.len()%2!=0||B64.encode(&wav)!=text{return Err(Failure::at(400,"企业语音块长度不正确"))}
    let u16at=|at|u16::from_le_bytes(wav[at..at+2].try_into().unwrap());let u32at=|at|u32::from_le_bytes(wav[at..at+4].try_into().unwrap());
    if &wav[0..4]!=b"RIFF"||&wav[8..16]!=b"WAVEfmt "||u32at(4)as usize!=wav.len()-8||u32at(16)!=16||u16at(20)!=1||u16at(22)!=1||u32at(24)!=16000||u32at(28)!=32000||u16at(32)!=2||u16at(34)!=16||&wav[36..40]!=b"data"||u32at(40)as usize!=wav.len()-44{return Err(Failure::at(400,"企业语音只接受16kHz单声道PCM16标准WAV"))}Ok(())
}
/// Caller holds the short namespace lease while fixing identity and instance pin.
pub(crate) async fn prepare(app:&Shared,auth:&Auth,b:&Value)->Result<Value> {
    validate(b)?;current(app,auth)?;
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.filter(super::project_commands::writable).ok_or_else(||Failure::at(403,"企业语音需要当前可写企业身份"))?;
    if identity.namespace!=auth.namespace||identity.endpoint!=auth.base{return Err(Failure::at(409,"企业语音身份已改变"))}
    let d=super::session::probe(&auth.base).await?;
    if d["instance_id"]!=identity.instance_id||d["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业语音实例或公钥已改变"))}
    if d["speech_service_version"]!=1{return Err(Failure::at(503,"当前企业服务尚未提供语音处理"))}Ok(b.clone())
}
pub(crate) async fn transcribe(app:&Shared,auth:&Auth,body:Value)->Result<Value> {
    current(app,auth)?;let(base,client)=transport::client(&auth.base,Some(std::time::Duration::from_secs(310)))?;
    let pending=client.post(format!("{base}/enterprise/v1/speech")).bearer_auth(&auth.token).json(&body).send();tokio::pin!(pending);
    let mut pulse=tokio::time::interval(std::time::Duration::from_millis(200));
    let mut response=loop{tokio::select!{response=&mut pending=>break response.map_err(|_|Failure::at(502,"企业语音请求结果不确定，不会自动重发"))?,_=pulse.tick()=>current(app,auth)?,}};
    let status=response.status().as_u16();if status==401{if let Some(scope)=auth.scope.clone(){super::lifecycle::notify_invalid(scope)}}
    if response.content_length().is_some_and(|n|n>2*1024*1024){return Err(Failure::at(413,"企业语音响应超过上限"))}
    let mut bytes=Vec::new();loop{let chunk=tokio::select!{chunk=response.chunk()=>chunk.map_err(|_|Failure::at(502,"企业语音响应中断，不会自动重发"))?,_=pulse.tick()=>{current(app,auth)?;continue;}};let Some(chunk)=chunk else{break};current(app,auth)?;if chunk.len()>(2*1024*1024usize).saturating_sub(bytes.len()){return Err(Failure::at(413,"企业语音响应超过上限"))}bytes.extend_from_slice(&chunk);}
    current(app,auth)?;let value=serde_json::from_slice(&bytes).map_err(|_|Failure::at(502,"企业语音服务回复不是JSON"))?;transport::success(status,value)
}

#[cfg(test)]mod tests{use super::*;#[test]fn rejects_unscoped_or_unbounded_audio_before_any_network(){assert!(validate(&serde_json::json!({"confirm":true,"mode":"replay","team":"a".repeat(24),"project":"b".repeat(24),"request_id":"c".repeat(64),"audio_b64":B64.encode([0u8;45])})).is_err());assert!(validate(&serde_json::json!({"confirm":true,"mode":"replay","url":"http://arbitrary"})).is_err());}}
