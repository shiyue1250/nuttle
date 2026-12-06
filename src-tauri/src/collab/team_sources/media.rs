//! Durable encrypted media, separate from message packets and from the original native files.
use base64::Engine;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use crate::{carry, store::{self, Shared}};
use super::{hash, parse, wire_id};
use super::client::{Context, Failure, Result, rows, string, guard_provider};

const B64:base64::engine::GeneralPurpose=base64::engine::general_purpose::STANDARD;
const PART:usize=128*1024;
const MAX_RAW:usize=90*1024*1024;
const MAX_CIPHER:usize=128*1024*1024;
const MAX_PENDING:i64=512*1024*1024;

pub(crate) enum MediaReply { List(Value), File{bytes:Vec<u8>,name:String,mime:String,inline:bool} }

fn live(db:&Connection,local:&Value)->Result<()> {
    let ok=store::count(db,"SELECT COUNT(*) FROM team_source_local WHERE id=?1 AND owner=?2 AND version=?3 AND state='active' AND binding_lost=0 AND provider_id IS ?4",
        params![local["id"].as_str(),local["owner"].as_i64(),local["version"].as_i64(),local["provider_id"].as_str()])?;
    if ok!=1{return Err(Failure::at(409,"附件来源已暂停或授权已改变"))}Ok(())
}
pub(super) fn kind(locator:&Value)->Option<&'static str> {
    match locator["type"].as_str().unwrap_or("") {
        "图片"=>Some("images"),"语音"=>Some("audio"),"视频"|"小视频"=>Some("video"),"文件"=>Some("files"),
        _ if locator["img"].is_string()=>Some("images"),_ if locator["voice"].is_string()=>Some("audio"),
        _ if locator["video"].is_string()=>Some("video"),_ if locator["file"].is_object()=>Some("files"),_=>None,
    }
}
fn safe_name(name:&str)->String {
    if name.is_empty()||name=="."||name==".."||name.chars().count()>255||name.contains(['/', '\\', ':', '\0', '\r', '\n']){"attachment.bin".into()}else{name.into()}
}
fn safe_mime(kind:&str,mime:&str)->Option<&'static str> {
    match (kind,mime) {
        ("images","image/png")=>Some("image/png"),("images","image/jpeg")=>Some("image/jpeg"),
        ("images","image/gif")=>Some("image/gif"),("images","image/webp")=>Some("image/webp"),
        ("images","image/avif")=>Some("image/avif"),
        ("audio","audio/wav")=>Some("audio/wav"),("video","video/mp4")=>Some("video/mp4"),
        ("files",_)=>Some("application/octet-stream"),_=>None,
    }
}
fn body(local:&Value,object:&str)->Value {json!({"team":local["team_id"],"obj":local["object_id"],"id":local["id"],"version":local["version"],"object":object})}

/// Crypto happens without a DB guard. Small write batches allow collection/UI writes between
/// them. Preparing rows are not uploadable; a crash resumes their existing object and manifest.
pub(super) fn enqueue(app:&Shared,local:&Value,entity:&str,message:&str,ts:i64,kind:&str,key:&[u8;32],bytes:&[u8],name:&str,mime:&str)->Result<Value> {
    if bytes.len()>MAX_RAW{return Err(Failure::at(413,"附件超过本机共享大小上限"))}
    let mime=safe_mime(kind,mime).ok_or_else(||Failure::bad("附件格式不支持预览"))?;
    {live(&app.db(),local)?;}
    let existing=rows(app,"SELECT * FROM team_source_media_upload WHERE grant_id=?1 AND version=?2 AND message_id=?3 AND kind=?4",
        params![local["id"].as_str(),local["version"].as_i64(),message,kind])?.into_iter().next();
    if let Some(row)=existing.as_ref().filter(|r|r["state"]=="queued"||r["state"]=="ready"){return Ok(parse(row["manifest"].as_str().unwrap_or("{}"))?)}
    let object=existing.as_ref().and_then(|r|r["object_id"].as_str()).map(String::from).unwrap_or_else(||hash(carry::random::<32>()));
    let count=bytes.len().div_ceil(PART).max(1);
    let mut parts=Vec::with_capacity(count);
    for part in 0..count {
        let start=(part*PART).min(bytes.len());let end=((part+1)*PART).min(bytes.len());
        let ct=carry::pack(key,&json!({"format":1,"grant":local["id"],"version":local["version"],"object":object,
            "message_id":message,"kind":kind,"part":part,"data":B64.encode(&bytes[start..end])}))?;
        if ct.len()>192*1024{return Err(Failure::at(413,"附件分块超过共享上限"))}parts.push(ct);
    }
    let cipher_bytes:usize=parts.iter().map(String::len).sum();
    if cipher_bytes>MAX_CIPHER{return Err(Failure::at(413,"附件密文超过共享上限"))}
    let manifest=if let Some(row)=existing.as_ref().filter(|r|r["state"]=="preparing") {
        let manifest=parse(row["manifest"].as_str().unwrap_or("{}"))?;
        let meta:Value=serde_json::from_slice(&carry::unpack_bounded(key,string(&manifest,"meta_ct")?,16*1024)?).map_err(|_|Failure::at(409,"待传附件声明不正确"))?;
        if meta["sha256"]!=hash(bytes)||manifest["cipher_bytes"].as_u64()!=Some(cipher_bytes as u64){return Err(Failure::at(409,"原附件已变化，不能覆盖待传内容"))}
        manifest
    }else{
        let mut manifest=body(local,&object);
        manifest["message_id"]=json!(message);manifest["ts"]=json!(ts);manifest["kind"]=json!(kind);
        manifest["chunks"]=json!(count);manifest["cipher_bytes"]=json!(cipher_bytes);
        manifest["meta_ct"]=json!(carry::pack(key,&json!({"format":1,"grant":local["id"],"version":local["version"],"object":object,
            "message_id":message,"kind":kind,"bytes":bytes.len(),"chunks":count,"sha256":hash(bytes),"name":safe_name(name),"mime":mime}))?);manifest
    };
    // One producer per source (the caller's source SERIAL); aggregate on a reader, then
    // recheck the current epoch/state under the write lock before persisting the reservation.
    let quota=rows(app,"SELECT COUNT(*) AS total,COALESCE(SUM(CASE WHEN state IN ('preparing','queued') THEN COALESCE(json_extract(manifest,'$.cipher_bytes'),0) ELSE 0 END),0) AS reserved FROM team_source_media_upload WHERE grant_id=?1",[local["id"].as_str()])?.remove(0);
    {
        let db=app.db();live(&db,local)?;
        let reserved=quota["reserved"].as_i64().unwrap_or(0);let total=quota["total"].as_i64().unwrap_or(0);
        if existing.is_none()&&total>=4096||existing.as_ref().is_none_or(|r|r["state"]!="preparing")&&reserved+cipher_bytes as i64>MAX_PENDING{return Err(Failure::at(413,"本机附件待传队列已满"))}
        db.execute("INSERT INTO team_source_media_upload(owner,grant_id,version,provider_id,entity_id,message_id,kind,object_id,manifest,state,created)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'preparing',?10)
            ON CONFLICT(grant_id,version,message_id,kind) DO UPDATE SET object_id=excluded.object_id,manifest=excluded.manifest,state='preparing',last_error=NULL,retry_at=0 WHERE team_source_media_upload.state IN ('preparing','unavailable')",
            params![local["owner"].as_i64(),local["id"].as_str(),local["version"].as_i64(),local["provider_id"].as_str(),entity,message,kind,object,manifest.to_string(),store::now()])?;
    }
    for (index,batch) in parts.chunks(8).enumerate(){
        {let db=app.db();live(&db,local)?;let tx=db.unchecked_transaction()?;
            for (offset,ct) in batch.iter().enumerate(){tx.execute("INSERT OR IGNORE INTO team_source_media_parts(grant_id,version,object_id,part,ct,digest,bytes) VALUES (?1,?2,?3,?4,?5,?6,?7)",params![local["id"].as_str(),local["version"].as_i64(),object,(index*8+offset) as i64,ct,hash(ct.as_bytes()),ct.len() as i64])?;}
            tx.commit()?;
        }std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let staged=rows(app,"SELECT COUNT(*) AS n,COALESCE(SUM(bytes),0) AS size FROM team_source_media_parts WHERE grant_id=?1 AND version=?2 AND object_id=?3",params![local["id"].as_str(),local["version"].as_i64(),object])?.remove(0);
    {let db=app.db();live(&db,local)?;
        if staged["size"].as_u64()!=Some(cipher_bytes as u64)||staged["n"].as_u64()!=Some(count as u64){return Err(Failure::at(409,"附件暂存分块不完整"))}
        db.execute("UPDATE team_source_media_upload SET state='queued' WHERE grant_id=?1 AND version=?2 AND object_id=?3",params![local["id"].as_str(),local["version"].as_i64(),object])?;
    }Ok(manifest)
}

fn unavailable(app:&Shared,local:&Value,row:&Value,kind:&str,message:&str,error:&str)->Result<()> {
    let db=app.db();live(&db,local)?;
    let existing=store::count(&db,"SELECT COUNT(*) FROM team_source_media_upload WHERE grant_id=?1 AND version=?2 AND message_id=?3 AND kind=?4",params![local["id"].as_str(),local["version"].as_i64(),message,kind])?;
    if existing==0&&store::count(&db,"SELECT COUNT(*) FROM team_source_media_upload WHERE grant_id=?1",[local["id"].as_str()])?>=4096{return Err(Failure::at(413,"本机附件目录已达上限"))}
    db.execute("INSERT INTO team_source_media_upload(owner,grant_id,version,provider_id,entity_id,message_id,kind,state,retry_at,last_error,created)
        VALUES (?1,?2,?3,?4,?5,?6,?7,'unavailable',?8,?9,?10)
        ON CONFLICT(grant_id,version,message_id,kind) DO UPDATE SET retry_at=excluded.retry_at,last_error=excluded.last_error WHERE team_source_media_upload.state IN ('unavailable','preparing')",
        params![local["owner"].as_i64(),local["id"].as_str(),local["version"].as_i64(),local["provider_id"].as_str(),row["entity_id"].as_str(),message,kind,store::now()+60,error,store::now()])?;Ok(())
}

async fn prepare_one(app:&Shared,ctx:&Context,local:&Value,key:&[u8;32],grant:&Value)->Result<()> {
    if local["platform"]!="wechat-local"{return Ok(())}
    guard_provider(app,ctx,local,true)?;
    let retry=rows(app,"SELECT u.entity_id,r.locator,r.ts,r.server_id,NULL AS entity_row FROM team_source_media_upload u
        JOIN wechat_message_refs r ON r.entity_id=u.entity_id AND r.chat_id=?1 AND r.provider_id=u.provider_id
        WHERE u.grant_id=?2 AND u.version=?3 AND u.owner=?4 AND u.state IN ('unavailable','preparing') AND u.retry_at<=?5 LIMIT 1",
        params![local["chat_id"].as_str(),local["id"].as_str(),local["version"].as_i64(),ctx.user,store::now()])?;
    let candidates=if retry.is_empty(){rows(app,"SELECT e.rowid AS entity_row,e.id AS entity_id,r.locator,r.ts,r.server_id FROM entities e
        JOIN wechat_message_refs r ON r.chat_id=?1 AND r.entity_id=e.id AND r.provider_id=?2
        WHERE e.platform='wechat-local' AND e.kind='message' AND e.rowid>(SELECT media_cursor FROM team_source_local WHERE id=?3)
        AND r.ts>=?4 AND ((?5 AND json_extract(r.locator,'$.type')='图片') OR (?6 AND json_extract(r.locator,'$.type')='语音')
          OR (?7 AND json_extract(r.locator,'$.type') IN ('视频','小视频')) OR (?8 AND json_extract(r.locator,'$.type')='文件')) ORDER BY e.rowid LIMIT 20",
        params![local["chat_id"].as_str(),local["provider_id"].as_str(),local["id"].as_str(),local["since"].as_i64(),grant["media"]["images"]==true,grant["media"]["audio"]==true,grant["media"]["video"]==true,grant["media"]["files"]==true])?}else{retry};
    for row in candidates {
        let locator=parse(row["locator"].as_str().unwrap_or("{}"))?;
        if let Some(kind)=kind(&locator).filter(|kind|grant["media"][*kind]==true){
            let message=wire_id("wechat-local",local["provider_id"].as_str(),string(local,"chat_id")?,string(&row,"entity_id")?,row["server_id"].as_str());
            let existing=rows(app,"SELECT state FROM team_source_media_upload WHERE grant_id=?1 AND version=?2 AND message_id=?3 AND kind=?4",params![local["id"].as_str(),local["version"].as_i64(),message,kind])?;
            if existing.first().is_none_or(|r|r["state"]=="unavailable"||r["state"]=="preparing"){
                let app_copy=app.clone();let local_copy=local.clone();let locator_copy=locator.clone();
                let asset=tokio::task::spawn_blocking(move||->std::result::Result<_,String>{
                    let dir=store::setting(&app_copy.db(),"wechat_local_dir","");
                    let (directory,provider)=crate::wechat_local::provider_directory((!dir.is_empty()).then_some(dir.as_str()))?;
                    if local_copy["provider_id"]!=provider{return Err("微信来源账号已变化".into())}
                    crate::wechat_local::shared_asset(&app_copy.data,directory.to_str().ok_or("微信目录无法读取")?,local_copy["chat_id"].as_str().unwrap_or(""),&locator_copy,kind,MAX_RAW)
                }).await.map_err(|_|Failure::at(500,"附件读取任务中断"))?;
                guard_provider(app,ctx,local,true)?;
                match asset {
                    Ok((bytes,name,mime))=>{tokio::task::block_in_place(||enqueue(app,local,string(&row,"entity_id")?,&message,row["ts"].as_i64().unwrap_or(0),kind,key,&bytes,&name,&mime))?;}
                    Err(error)=>{tokio::task::block_in_place(||unavailable(app,local,&row,kind,&message,&error))?;}
                }
            }
        }
        if let Some(cursor)=row["entity_row"].as_i64(){tokio::task::block_in_place(||app.db().execute("UPDATE team_source_local SET media_cursor=MAX(media_cursor,?1) WHERE id=?2 AND version=?3",params![cursor,local["id"].as_str(),local["version"].as_i64()]))?;}
        // One newly read file per round; small/unshared rows do not require native reads.
        if kind(&locator).is_some_and(|k|grant["media"][k]==true){break}
    }Ok(())
}

async fn upload_due(app:&Shared,ctx:&Context,local:&Value,budget:&mut usize)->Result<()> {
    let pending=rows(app,"SELECT * FROM team_source_media_upload WHERE owner=?1 AND grant_id=?2 AND version=?3 AND state='queued' AND retry_at<=?4 ORDER BY created LIMIT 2",
        params![ctx.user,local["id"].as_str(),local["version"].as_i64(),store::now()])?;
    for row in pending {
        let object=string(&row,"object_id")?;let manifest=parse(row["manifest"].as_str().unwrap_or("{}"))?;
        let send=async {
            guard_provider(app,ctx,local,true)?;ctx.call("source/media/begin",manifest.clone()).await?;
            let status=ctx.call("source/media/status",body(local,object)).await?;
            let parts=rows(app,"SELECT part,digest FROM team_source_media_parts WHERE grant_id=?1 AND version=?2 AND object_id=?3 ORDER BY part",params![local["id"].as_str(),local["version"].as_i64(),object])?;
            for part in parts {
                let n=part["part"].as_i64().unwrap_or(-1);
                if let Some(ack)=status["list"].as_array().into_iter().flatten().find(|p|p["part"]==n){
                    if ack["digest"]!=part["digest"]{return Err(Failure::at(409,"已上传附件分块与本机队列不一致"))}continue
                }
                if *budget==0{return Ok(false)}
                let stored=rows(app,"SELECT ct FROM team_source_media_parts WHERE grant_id=?1 AND version=?2 AND object_id=?3 AND part=?4",params![local["id"].as_str(),local["version"].as_i64(),object,n])?.into_iter().next().ok_or_else(||Failure::at(409,"附件队列已改变"))?;
                let ct=string(&stored,"ct")?;
                if hash(ct.as_bytes())!=part["digest"]{return Err(Failure::at(409,"本机附件分块校验失败"))}
                guard_provider(app,ctx,local,true)?;let mut packet=body(local,object);packet["part"]=json!(n);packet["ct"]=json!(ct);
                ctx.call("source/media/chunk",packet).await?;*budget-=1;
            }
            guard_provider(app,ctx,local,true)?;ctx.call("source/media/commit",body(local,object)).await?;Ok(true)
        }.await;
        match send {
            Ok(true)=>{tokio::task::block_in_place(||->Result<()>{let db=app.db();live(&db,local)?;let tx=db.unchecked_transaction()?;
                tx.execute("UPDATE team_source_media_upload SET state='ready',last_error=NULL WHERE grant_id=?1 AND version=?2 AND object_id=?3",params![local["id"].as_str(),local["version"].as_i64(),object])?;
                tx.execute("DELETE FROM team_source_media_parts WHERE grant_id=?1 AND version=?2 AND object_id=?3",params![local["id"].as_str(),local["version"].as_i64(),object])?;tx.commit()?;Ok(())})?;}
            Ok(false)=>return Ok(()),
            Err(error)=>{tokio::task::block_in_place(||app.db().execute("UPDATE team_source_media_upload SET retry_at=?1,last_error=?2 WHERE grant_id=?3 AND version=?4 AND object_id=?5",params![store::now()+30,error.message,local["id"].as_str(),local["version"].as_i64(),object]))?;return Err(error)}
        }
    }Ok(())
}
pub(super) async fn pump(app:&Shared,ctx:&Context,local:&Value,key:&[u8;32],grant:&Value)->Result<()> {
    if !grant["media"].as_object().is_some_and(|m|m.values().any(|v|*v==true)){return Ok(())}
    let mut budget=16;upload_due(app,ctx,local,&mut budget).await?;
    prepare_one(app,ctx,local,key,grant).await?;
    if budget>0{upload_due(app,ctx,local,&mut budget).await?}Ok(())
}

fn metadata(key:&[u8;32],grant:&Value,record:&Value,message:&str)->Result<Value> {
    let meta:Value=serde_json::from_slice(&carry::unpack_bounded(key,string(record,"meta_ct")?,16*1024)?).map_err(|_|Failure::at(502,"附件声明无法读取"))?;
    if meta["format"]!=1||meta["grant"]!=grant["id"]||meta["version"]!=grant["version"]||meta["object"]!=record["object_id"]
        ||meta["message_id"]!=message||record["message_id"]!=message||meta["kind"]!=record["kind"]||grant["media"][meta["kind"].as_str().unwrap_or("")]!=true
        ||meta["chunks"]!=record["chunks"]||meta["bytes"].as_u64().is_none_or(|n|n>MAX_RAW as u64)
        ||meta["sha256"].as_str().is_none_or(|s|s.len()!=64||!s.bytes().all(|b|b.is_ascii_hexdigit())){return Err(Failure::at(403,"附件不符合当前原消息或授权范围"))}
    let mime=safe_mime(string(&meta,"kind")?,string(&meta,"mime")?).ok_or_else(||Failure::at(403,"附件格式不允许预览"))?;
    Ok(json!({"object":record["object_id"],"message_id":message,"kind":meta["kind"],"bytes":meta["bytes"],"chunks":meta["chunks"],"sha256":meta["sha256"],"name":safe_name(string(&meta,"name")?),"mime":mime}))
}
pub(super) async fn receive(ctx:&Context,team:&str,obj:&str,id:&str,message:&str,object:Option<&str>)->Result<MediaReply> {
    let grants=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
    let grant=grants["list"].as_array().into_iter().flatten().find(|g|g["id"]==id&&g["state"]!="revoked").ok_or_else(||Failure::at(403,"附件来源未共享给你或已撤销"))?;
    let key=carry::unwrap(&ctx.secret,&grant["wrapped"]).map_err(|_|Failure::at(409,"正在等待来源电脑递交附件钥匙"))?;
    let listed=ctx.call("source/media/list",json!({"team":team,"obj":obj,"id":id,"version":grant["version"],"message_id":message})).await?;
    let mut list=Vec::new();for record in listed["list"].as_array().ok_or_else(||Failure::at(502,"附件目录格式不正确"))?{
        list.push(tokio::task::block_in_place(||metadata(&key,grant,record,message))?);
    }
    let Some(object)=object else{return Ok(MediaReply::List(json!({"list":list,"state":grant["state"]})))};
    let meta=list.into_iter().find(|m|m["object"]==object).ok_or_else(||Failure::at(404,"附件尚未同步或没有读取权限"))?;
    let count=meta["chunks"].as_u64().filter(|n|*n>0&&*n<=2048).ok_or_else(||Failure::at(502,"附件分块数量不正确"))?;
    let mut bytes=Vec::with_capacity(meta["bytes"].as_u64().unwrap_or(0) as usize);
    for part in 0..count{
        let packet=ctx.call("source/media/read",json!({"team":team,"obj":obj,"id":id,"version":grant["version"],"object":object,"part":part})).await?;
        let chunk=tokio::task::block_in_place(||->Result<Vec<u8>>{
            let ct=string(&packet,"ct")?;if ct.len()>192*1024||packet["digest"]!=hash(ct.as_bytes()){return Err(Failure::at(502,"附件密文分块不完整"))}
            let data:Value=serde_json::from_slice(&carry::unpack_bounded(&key,ct,256*1024)?).map_err(|_|Failure::at(502,"附件分块无法读取"))?;
            if data["format"]!=1||data["grant"]!=id||data["version"]!=grant["version"]||data["object"]!=object||data["message_id"]!=message||data["kind"]!=meta["kind"]||data["part"]!=part{return Err(Failure::at(403,"附件分块不属于当前原消息"))}
            let decoded=B64.decode(string(&data,"data")?).map_err(|_|Failure::at(502,"附件分块内容不正确"))?;
            if decoded.len()>PART{return Err(Failure::at(413,"附件分块解密后超过上限"))}Ok(decoded)
        })?;
        if bytes.len()+chunk.len()>MAX_RAW||bytes.len()+chunk.len()>meta["bytes"].as_u64().unwrap_or(0) as usize{return Err(Failure::at(413,"附件超过声明大小"))}bytes.extend(chunk);
    }
    if bytes.len() as u64!=meta["bytes"].as_u64().unwrap_or(0)||tokio::task::block_in_place(||hash(&bytes))!=meta["sha256"]{return Err(Failure::at(502,"附件校验失败，未返回不完整内容"))}
    // A final current-epoch read also covers revocation after the last chunk response.
    ctx.call("source/media/read",json!({"team":team,"obj":obj,"id":id,"version":grant["version"],"object":object})).await?;
    Ok(MediaReply::File{bytes,name:string(&meta,"name")?.into(),mime:string(&meta,"mime")?.into(),inline:meta["kind"]!="files"})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_binds_message_epoch_type_and_size_without_exposing_extra_fields(){
        let key=[9;32];let grant=json!({"id":"a".repeat(24),"version":1,"media":{"files":true}});let object="b".repeat(64);let message="c".repeat(64);
        let data=json!({"format":1,"grant":grant["id"],"version":1,"object":object,"message_id":message,"kind":"files","chunks":1,"bytes":1,
            "sha256":hash(b"x"),"name":"../private.bin","mime":"text/html","local_path":"C:/private","credential":"do-not-expose"});
        let record=json!({"object_id":object,"message_id":message,"kind":"files","chunks":1,"meta_ct":carry::pack(&key,&data).unwrap()});
        let clean=metadata(&key,&grant,&record,&message).unwrap();assert_eq!(clean["name"],"attachment.bin");assert_eq!(clean["mime"],"application/octet-stream");
        assert!(!clean.to_string().contains("private"));assert!(!clean.to_string().contains("credential"));
        assert_eq!(metadata(&key,&grant,&record,&"d".repeat(64)).unwrap_err().status,403);
        let mut changed=grant.clone();changed["version"]=json!(2);assert_eq!(metadata(&key,&changed,&record,&message).unwrap_err().status,403);
        changed=grant.clone();changed["media"]["files"]=json!(false);assert_eq!(metadata(&key,&changed,&record,&message).unwrap_err().status,403);
        let mut oversized=data;oversized["bytes"]=json!(MAX_RAW+1);let mut record=record;record["meta_ct"]=json!(carry::pack(&key,&oversized).unwrap());
        assert_eq!(metadata(&key,&grant,&record,&message).unwrap_err().status,403);
    }
}
