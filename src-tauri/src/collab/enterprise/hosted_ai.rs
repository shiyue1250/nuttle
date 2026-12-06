//! Owner-consented AI projections. Original E2E source keys never leave this device.
use aes_gcm::{Aes256Gcm,KeyInit,Nonce,aead::{Aead,Payload}};
use base64::Engine;
use rusqlite::params;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use x25519_dalek::{PublicKey,StaticSecret};
use crate::store::Shared;
use super::{session::Auth,transport::{self,Failure,Result}};
const B64:base64::engine::GeneralPurpose=base64::engine::general_purpose::STANDARD;
static PAGE:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
const FIELDS:&[&str]=&["name","title","goal","status","need","summary","summary_at","claims","detail","basis","valid_from","adopted","items","note","description","text","kind","due","hand_back","progress","ai_result","accepted","delivered","open","done","raised","current","plan","scheme","content","conclusion","decisions"];
pub(crate) fn remember(app:&Shared,auth:&Auth,p:&Value,enabled:bool)->Result<()> {remember_mode(app,auth,p,enabled,false)}
fn remember_mode(app:&Shared,auth:&Auth,p:&Value,enabled:bool,observed:bool)->Result<()> {tokio::task::block_in_place(||{
    if !matches!(p["kind"].as_str(),Some("group"|"material"))||p["id"].as_str().is_none_or(|s|s.len()!=24||!s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))||p["version"].as_i64().is_none_or(|n|n<1)||p["revision"].as_i64().is_none_or(|n|n<0){return Err(Failure::at(400,"本机AI同意范围不正确"))}
    let db=app.db();let mut all:Value=serde_json::from_str(&crate::store::setting(&db,"team_ai_consents","{}")).map_err(|_|Failure::at(500,"本机AI同意记录不正确"))?;
    if !all.is_object(){return Err(Failure::at(500,"本机AI同意记录不是对象"))}let key=format!("{}:{}",p["kind"].as_str().unwrap_or(""),p["id"].as_str().unwrap_or(""));if observed&&all[&key]["revision"].as_i64().unwrap_or(-1)>p["revision"].as_i64().unwrap_or(-1){return Ok(())}let next=json!({"owner":auth.user,"version":p["version"],"revision":p["revision"],"enabled":enabled});if all[&key]==next{return Ok(())}all[key]=next;crate::store::set_setting(&db,"team_ai_consents",&all.to_string()).map_err(|e|Failure::at(500,e.to_string()))?;Ok(())
})}
pub(crate) fn consented(app:&Shared,auth:&Auth,p:&Value)->bool {tokio::task::block_in_place(||{
    let db=app.db();let all:Value=serde_json::from_str(&crate::store::setting(&db,"team_ai_consents","{}")).unwrap_or(Value::Null);let c=&all[format!("{}:{}",p["kind"].as_str().unwrap_or(""),p["id"].as_str().unwrap_or(""))];
    permits(c,p,auth.user)
})}
fn permits(c:&Value,p:&Value,user:i64)->bool {
    if c["enabled"]!=true||c["owner"]!=user{return false;}if p["kind"]=="group"{return c["version"]==p["version"]&&c["revision"]==p["revision"]}
    let versions=p["version"].as_i64().zip(c["version"].as_i64());let revisions=p["revision"].as_i64().zip(c["revision"].as_i64());matches!((versions,revisions),(Some((v,cv)),Some((r,cr))) if v>=cv&&r>=cr&&v-cv==r-cr)
}
fn sync_status(app:&Shared,auth:&Auth,p:&Value,error:Option<&Failure>){
    let _result=tokio::task::block_in_place(||->Result<()>{
        let db=app.db();let mut all:Value=serde_json::from_str(&crate::store::setting(&db,"team_ai_consents","{}")).map_err(|_|Failure::at(500,"本机AI同意记录不正确"))?;
        let key=format!("{}:{}",p["kind"].as_str().unwrap_or(""),p["id"].as_str().unwrap_or(""));if !permits(&all[&key],p,auth.user){return Ok(())}
        let next=error.map(|e|json!({"version":p["version"],"revision":p["revision"],"error":e.message.chars().take(300).collect::<String>()})).unwrap_or(Value::Null);
        if all[&key]["sync_status"]==next{return Ok(())}all[&key]["sync_status"]=next;crate::store::set_setting(&db,"team_ai_consents",&all.to_string()).map_err(|e|Failure::at(500,e.to_string()))?;Ok(())
    });
}
pub(crate) fn sync_error(app:&Shared,auth:&Auth,p:&Value)->Option<String>{tokio::task::block_in_place(||{
    let db=app.db();let all:Value=serde_json::from_str(&crate::store::setting(&db,"team_ai_consents","{}")).ok()?;let key=format!("{}:{}",p["kind"].as_str()?,p["id"].as_str()?);let c=&all[&key];if !permits(c,p,auth.user){return None}let status=&c["sync_status"];if status["version"]!=p["version"]||status["revision"]!=p["revision"]{return None}status["error"].as_str().map(str::to_owned)
})}
fn filter(v:&Value,depth:usize)->Result<Value>{if depth>12{return Err(Failure::at(413,"AI资料层级过深"))}Ok(match v{Value::Array(a)=>Value::Array(a.iter().map(|x|filter(x,depth+1)).collect::<Result<Vec<_>>>()?),Value::Object(m)=>Value::Object(m.iter().filter(|(k,_)|FIELDS.contains(&k.as_str())).map(|(k,v)|Ok((k.clone(),filter(v,depth+1)?))).collect::<Result<_>>()?),_=>v.clone()})}
pub(crate) fn capsule(public:&str,p:&Value,item:&str,part:usize,parts:usize,value:&Value)->Result<Value>{
    let public:[u8;32]=B64.decode(public).ok().and_then(|b|b.try_into().ok()).ok_or_else(||Failure::at(502,"企业AI公钥不正确"))?;
    let secret=StaticSecret::from(crate::carry::random::<32>());let shared=secret.diffie_hellman(&PublicKey::from(public));if shared.as_bytes().iter().all(|b|*b==0){return Err(Failure::at(502,"企业AI公钥不能用于封装"))}
    let mut digest=Sha256::new();digest.update(b"nuttle-hosted-ai-box/v1:");digest.update(shared.as_bytes());let key=digest.finalize();let cipher=Aes256Gcm::new_from_slice(&key).map_err(|_|Failure::at(500,"AI封装初始化失败"))?;
    let aad=json!(["nuttle-hosted-ai/v1",p["kind"],p["id"],p["version"],p["revision"],item,part,parts]).to_string();let plain=value.to_string();if plain.len()>256*1024{return Err(Failure::at(413,"AI投影片过大"))}
    let nonce=crate::carry::random::<12>();let ct=cipher.encrypt(Nonce::from_slice(&nonce),Payload{msg:plain.as_bytes(),aad:aad.as_bytes()}).map_err(|_|Failure::at(500,"AI封装失败"))?;
    let mut bytes=nonce.to_vec();bytes.extend_from_slice(&ct);Ok(json!({"digest":hex::encode(Sha256::digest(plain.as_bytes())),"capsule":json!({"from":B64.encode(PublicKey::from(&secret).as_bytes()),"box":B64.encode(bytes)}).to_string()}))
}
async fn call(auth:&Auth,mut value:Value)->Result<Value>{
    if value["action"].is_null(){value["action"]=json!("publish");}let(status,v)=transport::request(&auth.base,reqwest::Method::POST,"/enterprise/v1/hosted-ai",Some(&auth.token),Some(value),4*1024*1024).await?;transport::success(status,v)
}
async fn group(app:&Shared,auth:&Auth,p:&Value,public:&str,left:&mut usize)->Result<()> {
    let id=p["id"].as_str().ok_or_else(||Failure::at(502,"AI来源编号不正确"))?;
    let row=tokio::task::block_in_place(||{let db=app.db();crate::store::rows(&db,"SELECT * FROM team_source_local WHERE id=?1 AND owner=?2 AND version=?3 AND binding_lost=0 AND state<>'revoked'",params![id,auth.user,p["version"].as_i64()]).map_err(|e|Failure::at(500,e.to_string()))?.into_iter().next().map(Value::Object).ok_or_else(||Failure::at(409,"等待原来源电脑与钥匙"))})?;
    if row["platform"]=="wechat-local"{let valid=tokio::task::block_in_place(||{let db=app.db();let dir=crate::store::setting(&db,"wechat_local_dir","");crate::wechat_local::provider_identity((!dir.is_empty()).then_some(dir.as_str())).is_ok_and(|actual|row["provider_id"]==actual)});if !valid{return Err(Failure::at(409,"原微信来源已变化，AI投影未发送"))}}
    let secret=super::session::device(app).map_err(|_|Failure::at(401,"原来源设备钥匙不可用"))?;if row["own_pub"]!=B64.encode(PublicKey::from(&secret).as_bytes()){return Err(Failure::at(409,"来源设备钥匙已变化"))}
    let wrap:Value=serde_json::from_str(row["key_wrap"].as_str().unwrap_or("{}")).map_err(|_|Failure::at(500,"来源钥匙封套不正确"))?;let key=crate::carry::unwrap(&secret,&wrap).map_err(|_|Failure::at(409,"无法解开原来源钥匙"))?;
    let mut cursor=p["cursor"].as_u64().unwrap_or(0);
    for _ in 0..10{if *left==0||!consented(app,auth,p){break;}let size=(*left).min(50);let(status,value)=transport::request(&auth.base,reqwest::Method::POST,"/api/v1/team/source/messages",Some(&auth.token),Some(json!({"team":p["team"],"obj":p["project"],"id":id,"page":1,"size":size,"after_seq":cursor})),4*1024*1024).await?;let value=transport::success(status,value)?;if value["grant"]["version"]!=p["version"]{return Err(Failure::at(409,"原来源授权版本已变化"))}
        let rows=value["list"].as_array().filter(|a|a.len()<=size).ok_or_else(||Failure::at(502,"来源消息列表不正确"))?;if rows.is_empty(){break;}let meta=crate::carry::unpack_bounded(&key,value["grant"]["meta_ct"].as_str().unwrap_or(""),8192).ok().and_then(|s|serde_json::from_slice::<Value>(&s).ok()).unwrap_or(Value::Null);let mut records=vec![];
        for r in rows{let plain=crate::carry::unpack_bounded(&key,r["ct"].as_str().unwrap_or(""),128*1024).map_err(|_|Failure::at(409,"无法解开已共享消息"))?;let v:Value=serde_json::from_slice(&plain).map_err(|_|Failure::at(409,"共享消息投影不正确"))?;if v["message_id"]!=r["message_id"]||v["ts"]!=r["ts"]{return Err(Failure::at(409,"已共享消息的身份或时间与密文不符"))}let projection=json!({"name":meta["name"].as_str().unwrap_or("共享群消息"),"sender":v["nickname"].as_str().unwrap_or(""),"text":v["text"].as_str().unwrap_or(""),"type":v["type"].as_str().unwrap_or("其他"),"ts":r["ts"]});if projection.to_string().len()>65536{return Err(Failure::at(413,"消息超过AI单条上限，未跳过消息游标"))}
            let mut record=capsule(public,p,r["message_id"].as_str().ok_or_else(||Failure::at(502,"消息编号不正确"))?,0,1,&projection)?;record["item_key"]=r["message_id"].clone();record["seq"]=r["seq"].clone();record["ts"]=r["ts"].clone();record["part"]=json!(0);record["parts"]=json!(1);records.push(record);
        }
        if !consented(app,auth,p){return Err(Failure::at(409,"本机已停止此来源的AI同步"))}let result=call(auth,json!({"kind":"group","id":id,"version":p["version"],"revision":p["revision"],"records":records})).await?;let next=result["cursor"].as_u64().filter(|n|*n>=cursor).ok_or_else(||Failure::at(502,"AI消息确认游标不正确"))?;if next==cursor{return Err(Failure::at(409,"AI消息游标未前进"))}cursor=next;*left=left.saturating_sub(rows.len());
    }Ok(())
}
async fn material(app:&Shared,auth:&Auth,p:&Value,public:&str,left:&mut usize)->Result<()> {
    if p["cursor"]==1||*left==0{return Ok(())}let raw=tokio::task::block_in_place(||{let db=app.db();db.query_row("SELECT data FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND sharer=?3 AND ver=?4 AND readable=1",params![p["team"].as_str(),p["id"].as_str(),auth.user,p["version"].as_i64()],|r|r.get::<_,Option<String>>(0)).ok().flatten().ok_or_else(||Failure::at(409,"等待原贡献者的当前资料投影"))})?;
    let v:Value=serde_json::from_str(&raw).map_err(|_|Failure::at(500,"共享资料投影不正确"))?;let text=filter(&v,0)?.to_string();if text.len()>32*1024*1024{return Err(Failure::at(413,"AI资料超过32MiB上限"))}let digest=hex::encode(Sha256::digest(text.as_bytes()));if p["item_key"].as_str().is_some_and(|old|old!=digest){return Err(Failure::at(409,"同一资料版本的AI投影已变化，请重新同步同意"))}
    let mut chunks=vec![];let mut start=0;while start<text.len(){let mut end=(start+65536).min(text.len());while !text.is_char_boundary(end){end-=1;}chunks.push(&text[start..end]);start=end;}if chunks.len()>512{return Err(Failure::at(413,"AI资料片数超出上限"))}
    for(part,chunk)in chunks.iter().enumerate(){if *left==0||!consented(app,auth,p){break;}if p["received_parts"].as_array().is_some_and(|a|a.iter().any(|v|v.as_u64()==Some(part as u64))){continue;}let mut record=capsule(public,p,&digest,part,chunks.len(),&json!({"text":chunk}))?;record["item_key"]=json!(digest);record["seq"]=json!(0);record["ts"]=json!(crate::store::now());record["part"]=json!(part);record["parts"]=json!(chunks.len());if !consented(app,auth,p){return Err(Failure::at(409,"本机已停止此来源的AI同步"))}call(auth,json!({"kind":"material","id":p["id"],"version":p["version"],"revision":p["revision"],"records":[record]})).await?;*left-=1;
    }Ok(())
}
fn validate_list(value:&Value,public:&str)->Result<()> {if value["hosted_ai_version"]!=1||value["public_key"]!=public||value["total"].as_u64().is_none_or(|n|n>2000)||value["list"].as_array().is_none_or(|a|a.len()>200){return Err(Failure::at(502,"企业AI来源响应与实例不符"))}Ok(())}
async fn round(app:&Shared)->Result<()> {
    let _lease=super::namespace::read_lease().await;let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?;let Some(identity)=identity.filter(super::project_commands::writable)else{return Ok(())};let auth=Auth::load(app)?;
    let deployment=super::session::probe(&auth.base).await?;if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业AI实例已改变"))}if deployment["hosted_ai_version"]!=1{return Ok(())}let public=deployment["hosted_ai_public_key"].as_str().ok_or_else(||Failure::at(502,"缺少企业AI公钥"))?;
    let first=call(&auth,json!({"action":"owner_list","page":1,"size":200})).await?;validate_list(&first,public)?;let pages=(first["total"].as_u64().unwrap_or(0).min(2000).div_ceil(200)).max(1) as usize;let offset=PAGE.fetch_add(1,std::sync::atomic::Ordering::Relaxed)%pages;let(mut messages,mut parts)=(500,16);
    for n in 0..pages{let page=(offset+n)%pages+1;let value=if page==1{first.clone()}else{call(&auth,json!({"action":"owner_list","page":page,"size":200})).await?};validate_list(&value,public)?;for p in value["list"].as_array().into_iter().flatten(){if p["owner"]!=auth.user{continue;}if p["enabled"]!=true{let _=remember_mode(app,&auth,p,false,true);continue;}if !consented(app,&auth,p){continue;}let _result=if p["kind"]=="group"&&messages>0{group(app,&auth,p,public,&mut messages).await}else if p["kind"]=="material"&&parts>0{material(app,&auth,p,public,&mut parts).await}else{Ok(())};sync_status(app,&auth,p,_result.as_ref().err());}if messages==0&&parts==0{break;}}
    Ok(())
}
pub(crate) async fn run(app:Shared){loop{let _result=tokio::time::timeout(std::time::Duration::from_secs(45),round(&app)).await;tokio::time::sleep(std::time::Duration::from_secs(10)).await;}}

#[cfg(test)]mod tests{use super::*;
fn peer(value:Value)->std::process::Output {
    use std::io::Write;
    let script=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support/hosted-native-fixture.mjs");
    let mut child=std::process::Command::new("node").arg(script).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().expect("Node fixture must be available");
    child.stdin.take().unwrap().write_all(value.to_string().as_bytes()).unwrap();child.wait_with_output().unwrap()
}
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
#[test]fn native_capsule_opens_with_the_real_node_receiver_and_rejects_scope_change(){
    let output=peer(json!({"action":"key"}));assert!(output.status.success());let key:Value=serde_json::from_slice(&output.stdout).unwrap();
    let p=json!({"kind":"group","id":"aaaaaaaaaaaaaaaaaaaaaaaa","version":1,"revision":2});let item="b".repeat(64);let mut record=capsule(key["public"].as_str().unwrap(),&p,&item,0,1,&json!({"name":"群聊","sender":"张三","text":"获准消息","type":"text","ts":200})).unwrap();record["item_key"]=json!(item);record["part"]=json!(0);record["parts"]=json!(1);
    let output=peer(json!({"action":"open","private":key["private"],"policy":p,"record":record}));assert!(output.status.success(),"Node receiver rejected Native capsule: {}",String::from_utf8_lossy(&output.stderr));let plain:Value=serde_json::from_slice(&output.stdout).unwrap();assert_eq!(plain["text"],"获准消息");
    let mut changed=p.clone();changed["revision"]=json!(3);assert!(!peer(json!({"action":"open","private":key["private"],"policy":changed,"record":record})).status.success());
}
#[test]fn local_consent_is_required_and_only_material_version_updates_may_follow(){
    let c=json!({"enabled":true,"owner":7,"version":2,"revision":4});let mut p=json!({"kind":"group","version":2,"revision":4});assert!(permits(&c,&p,7));assert!(!permits(&Value::Null,&p,7));assert!(!permits(&c,&p,8));p["version"]=json!(3);p["revision"]=json!(5);assert!(!permits(&c,&p,7));p["kind"]=json!("material");assert!(permits(&c,&p,7));p["revision"]=json!(6);assert!(!permits(&c,&p,7));let mut off=c.clone();off["enabled"]=json!(false);assert!(!permits(&off,&p,7));
}
#[test]fn semantic_projection_excludes_private_fields(){let v=filter(&json!({"name":"Team","chat_id":"private","claims":[{"title":"Claim","detail":"Allowed","evidence":[{"quote":"Private"}]}],"local_path":"C:/private","token":"secret"}),0).unwrap();assert_eq!(v["claims"][0]["detail"],"Allowed");assert!(!v.to_string().contains("private"));assert!(!v.to_string().contains("Private"));assert!(!v.to_string().contains("secret"));}}
