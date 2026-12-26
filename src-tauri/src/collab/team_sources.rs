//! Explicitly authorized project sources. Durable ciphertext envelopes are separate from
//! collection and from the ordinary project projection. No binding implicitly opens a grant.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(crate) use super::team_sources_schema::init_schema;
mod client;
mod media;
mod bindings;
pub(crate) use client::{run, wake, Failure};
pub(crate) use client::{act_scoped,directory_scoped,messages_scoped,media_get_scoped,refresh_scoped};
pub(crate) use media::MediaReply;

const MAX_BATCH: usize = 240 * 1024; // leave space for the transport/session envelope
const MAX_CIPHER: usize = 64 * 1024;
const MAX_MESSAGES: usize = 200;

fn error(e: impl ToString) -> String { e.to_string() }
fn hash(bytes: impl AsRef<[u8]>) -> String { hex::encode(Sha256::digest(bytes.as_ref())) }
pub(super) fn wire_id(platform:&str,provider:Option<&str>,chat:&str,entity:&str,server:Option<&str>)->String {
    hash(match server {Some(svr)=>format!("{platform}:{}:{chat}:svr:{svr}",provider.unwrap_or("")),None=>format!("{platform}:{chat}:{entity}")})
}
fn parse(s: &str) -> Result<Value, String> { serde_json::from_str(s).map_err(error) }
pub(super) fn check_provider(db:&Connection,grant:&str,owner:i64,current:Option<&str>,require_active:bool)->Result<(),String> {
    let (platform,pinned,lost,state):(String,Option<String>,bool,String)=db.query_row(
        "SELECT platform,provider_id,binding_lost,state FROM team_source_local WHERE id=?1 AND owner=?2",params![grant,owner],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(error)?;
    if platform!="wechat-local"{return Ok(())}
    if pinned.as_deref()!=current||current.is_none(){
        let tx=db.unchecked_transaction().map_err(error)?;
        tx.execute("UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='微信来源账号已变化或不可用，请重新确认共享范围' WHERE id=?1 AND owner=?2 AND state<>'revoked'",params![grant,owner]).map_err(error)?;
        tx.execute("DELETE FROM team_source_outbox WHERE grant_id=?1",[grant]).map_err(error)?;tx.commit().map_err(error)?;
        return Err("微信来源账号已变化或不可用，来源已停发，请重新确认共享范围".into())
    }
    if lost{return Err("来源账号或绑定已改变，请重新确认共享范围".into())}
    if require_active&&state!="active"{return Err("来源已暂停或撤销".into())}
    Ok(())
}
fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("缺少来源字段：{key}"))
}
fn id(v: &Value, key: &str, length: usize) -> Result<String, String> {
    let s = text(v, key)?;
    if s.len() != length || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("来源字段格式不正确：{key}"));
    }
    Ok(s.to_string())
}

/// Reads the existing binding; this module never creates or changes a project binding.
pub(crate) fn bound(db: &Connection, project: i64, platform: &str, chat: &str) -> Result<(), String> {
    if !bindings::valid_anchor(project){return Err("来源编号不正确".into())}
    if project<0{return bindings::bound(db,project,platform,chat)}
    let convos: Option<String> = db.query_row("SELECT convos FROM work_projects WHERE id=?1", [project], |r| r.get(0)).optional().map_err(error)?;
    let Some(convos) = convos else { return Err("该个人项目不存在".into()) };
    let v = parse(&convos)?;
    if !v.as_array().into_iter().flatten().any(|c| c["platform"] == platform && c["chat_id"] == chat) {
        return Err("此来源没有绑定到该项目，请重新核对共享范围".into());
    }
    Ok(())
}

/// The caller must have verified the remote grant and current account identity. Only a
/// self-wrapped source key enters this row; the private device key stays in the OS keyring.
pub(crate) fn install_local(db: &Connection, cfg: &Value) -> Result<(), String> {
    let grant = id(cfg, "id", 24)?;
    let team = id(cfg, "team_id", 24)?;
    let object = id(cfg, "object_id", 24)?;
    let project = cfg["project_id"].as_i64().filter(|n| bindings::valid_anchor(*n)).ok_or("缺少有效来源编号")?;
    let owner = cfg["owner"].as_i64().filter(|n| *n > 0).ok_or("缺少来源所有者")?;
    let version = cfg["version"].as_i64().filter(|n| *n > 0).ok_or("授权版本不正确")?;
    let since = cfg["since"].as_i64().filter(|n| *n >= 0).ok_or("历史起点不正确")?;
    let platform = text(cfg, "platform")?;
    let provider=if platform=="wechat-local"{Some(id(cfg,"provider_id",64)?)}else{None};
    let chat = text(cfg, "chat_id")?;
    let state = text(cfg, "state")?;
    if !matches!(state, "active" | "paused" | "revoked") { return Err("来源状态不正确".into()) }
    let own_pub = text(cfg, "own_pub")?;
    let key_wrap = &cfg["key_wrap"];
    if !key_wrap.is_object() || key_wrap["from"].as_str().is_none() || key_wrap["box"].as_str().is_none() {
        return Err("缺少按本机公钥封装的来源钥匙".into());
    }
    bound(db, project, platform, chat)?;
    bindings::check_install(db,cfg)?;
    let tx = db.unchecked_transaction().map_err(error)?;
    let old: Option<(i64, i64, String, String, i64, String, String, i64, String, String, String)> = tx.query_row(
        "SELECT owner,version,team_id,object_id,project_id,platform,chat_id,since,own_pub,key_wrap,state FROM team_source_local WHERE id=?1", [&grant],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?))).optional().map_err(error)?;
    if let Some(old) = old {
        if old.0 != owner || old.2 != team || old.3 != object || old.5 != platform || old.6 != chat {
            return Err("此授权已绑定到另一项目、来源或账号".into());
        }
        if old.4!=project {
            let lost:bool=tx.query_row("SELECT binding_lost FROM team_source_local WHERE id=?1",[&grant],|r|r.get(0)).map_err(error)?;
            if !(old.4>0&&project<0&&version>old.1&&lost&&bound(&tx,old.4,platform,chat).is_err()) {return Err("原来源锚点仍有效或版本未更新，未替换绑定".into())}
        }
        if version < old.1 { return Err("授权版本已更新，不能写回旧版本".into()) }
        if version == old.1 {
            let pinned:Option<String>=tx.query_row("SELECT provider_id FROM team_source_local WHERE id=?1",[&grant],|r|r.get(0)).map_err(error)?;
            if pinned!=provider{return Err("同一版本不能更换微信来源账号，请重新确认共享范围".into())}
            let lost:bool=tx.query_row("SELECT binding_lost FROM team_source_local WHERE id=?1",[&grant],|r|r.get(0)).map_err(error)?;
            if lost && state=="active" { return Err("群聊绑定已改变，须重新确认共享范围并使用新版本".into()) }
            if old.10 == "revoked" && state != "revoked" { return Err("撤销后的来源必须重新确认并使用新授权版本".into()) }
            if old.7 != since || old.8 != own_pub || parse(&old.9)? != *key_wrap { return Err("同一授权版本不能替换历史范围或钥匙".into()) }
            tx.execute("UPDATE team_source_local SET state=?1 WHERE id=?2", params![state, grant]).map_err(error)?;
            if state == "revoked" { tx.execute("DELETE FROM team_source_outbox WHERE grant_id=?1", [&grant]).map_err(error)?; }
            return tx.commit().map_err(error);
        }
    }
    tx.execute("DELETE FROM team_source_outbox WHERE grant_id=?1", [&grant]).map_err(error)?;
    tx.execute("INSERT INTO team_source_local(id,team_id,object_id,project_id,platform,chat_id,owner,version,since,state,own_pub,key_wrap,provider_id)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
        ON CONFLICT(id) DO UPDATE SET project_id=excluded.project_id,version=excluded.version,since=excluded.since,state=excluded.state,
        own_pub=excluded.own_pub,key_wrap=excluded.key_wrap,provider_id=excluded.provider_id,capture_ready=0,media_cursor=0,scan_cursor=0,acked_cursor=0,heartbeat=NULL,last_error=NULL,binding_lost=0,pending_state=NULL",
        params![grant,team,object,project,platform,chat,owner,version,since,state,own_pub,key_wrap.to_string(),provider]).map_err(error)?;
    tx.commit().map_err(error)
}

/// Shared semantic projection for estimates and the actual encrypted upload.
fn message_projection(data:&Value,message_id:&str,ts:i64,captured:Option<i64>)->Value {
    json!({"message_id":message_id,"ts":ts,"captured_at":captured.filter(|n|*n>=0&&*n<=crate::store::now()),"text":data["content"].as_str().unwrap_or(""),
            "nickname":data["nickname"].as_str().unwrap_or(""),"self":data["self"]==1 || data["self"]==true,
            "type":data["type"].as_str().filter(|s|s.chars().count()<=20).unwrap_or("其他"),
            "url":data["url"].as_str().and_then(crate::wechat_local::safe_message_url),
            "link_source":data["link_source"].as_str().filter(|s|s.chars().count()<=200)})
}

/// The originating device reads its canonical messages, not its uploaded copy.
/// The caller first verifies the current actor, project, binding and provider.
pub(super) fn local_page(db:&Connection,cfg:&Value,page:i64,size:i64,high:Option<i64>)->Result<Value,String> {
    if page<0||page>1_000_000||!(1..=200).contains(&size)||high.is_some_and(|n|n<0){return Err("分页或消息水位不正确".into())}
    let platform=text(cfg,"platform")?;let chat=text(cfg,"chat_id")?;let since=cfg["since"].as_i64().filter(|n|*n>=0).ok_or("历史起点不正确")?;
    let provider=cfg["provider_id"].as_str();if platform=="wechat-local"&&provider.is_none(){return Err("微信来源账号需要重新确认".into())}
    let filter="FROM entities e LEFT JOIN wechat_message_refs r ON e.platform='wechat-local' AND r.chat_id=?2 AND r.entity_id=e.id
        WHERE e.platform=?1 AND e.kind='message' AND json_extract(e.data,'$.chat_id')=?2
        AND CASE WHEN e.platform='wechat-local' THEN json_extract(r.locator,'$.create_time') ELSE json_extract(e.data,'$.create_time') END>=?3
        AND (e.platform<>'wechat-local' OR (r.provider_id=?4 AND ?4 IS NOT NULL))";
    let max:i64=db.query_row(&format!("SELECT COALESCE(MAX(e.rowid),0) {filter}"),params![platform,chat,since,provider],|r|r.get(0)).map_err(error)?;
    let high=high.unwrap_or(max);
    let total:i64=db.query_row(&format!("SELECT COUNT(*) {filter} AND e.rowid<=?5"),params![platform,chat,since,provider,high],|r|r.get(0)).map_err(error)?;
    let page=if page==0 {((total+size-1)/size).max(1)}else{page};
    let mut query=db.prepare(&format!("SELECT e.rowid,e.id,CASE WHEN e.platform='wechat-local' THEN r.locator ELSE e.data END,
        CASE WHEN e.platform='wechat-local' THEN r.captured_at ELSE e.first_seen END,r.server_id {filter} AND e.rowid<=?5 ORDER BY e.rowid LIMIT ?6 OFFSET ?7")).map_err(error)?;
    let rows=query.query_map(params![platform,chat,since,provider,high,size,(page-1)*size],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<i64>>(3)?,r.get::<_,Option<String>>(4)?))).map_err(error)?;
    let mut list=vec![];
    for row in rows {
        let (seq,id,raw,captured,server)=row.map_err(error)?;let data=parse(&raw)?;
        let ts=data["create_time"].as_i64().ok_or("本机消息时间不正确")?;
        let id=wire_id(platform,provider,chat,&id,server.as_deref());let mut message=message_projection(&data,&id,ts,captured);
        message["seq"]=json!(seq);message["server_at"]=Value::Null;message["received_at"]=Value::Null;
        list.push(message);
    }
    Ok(json!({"list":list,"total":total,"page":page,"size":size,"high_water_seq":high,"read_source":"local","offline":false,"error":null}))
}
/// Local-only estimates use exactly the outgoing message projection and never open media files.
pub(super) fn preview_estimate(db:&Connection,platform:&str,chat:&str,since:i64,provider:Option<&str>,media:&Value)->Result<Value,String>{
    if platform=="wechat-local"&&provider.is_none(){return Err("微信来源账号不可用，不能预估".into())}
    let mut query=db.prepare("SELECT e.id,CASE WHEN e.platform='wechat-local' THEN r.locator ELSE e.data END,CASE WHEN e.platform='wechat-local' THEN r.captured_at ELSE e.first_seen END,r.server_id FROM entities e LEFT JOIN wechat_message_refs r ON e.platform='wechat-local' AND r.chat_id=?2 AND r.entity_id=e.id WHERE e.platform=?1 AND e.kind='message' AND json_extract(e.data,'$.chat_id')=?2 AND json_extract(e.data,'$.create_time')>=?3 AND (e.platform<>'wechat-local' OR (r.provider_id=?4 AND ?4 IS NOT NULL))").map_err(error)?;
    let mut rows=query.query(params![platform,chat,since,provider]).map_err(error)?;
    let(mut count,mut message_bytes,mut known_media_bytes,mut selected_media_count,mut unknown_media_count)=(0u64,0u64,0u64,0u64,0u64);
    while let Some(row)=rows.next().map_err(error)?{let entity:String=row.get(0).map_err(error)?;let raw:String=row.get(1).map_err(error)?;let data=parse(&raw)?;let ts=data["create_time"].as_i64().filter(|n|*n>=since).ok_or("来源消息时间与预估范围不符")?;let captured:Option<i64>=row.get(2).map_err(error)?;let server:Option<String>=row.get(3).map_err(error)?;let id=wire_id(platform,provider,chat,&entity,server.as_deref());let bytes=message_projection(&data,&id,ts,captured).to_string().len() as u64;count+=1;message_bytes=message_bytes.checked_add(((bytes+80)*4).div_ceil(3)+96).ok_or("预估消息体积超过上限")?;
        if let Some(kind)=self::media::kind(&data).filter(|k|media[*k]==true){selected_media_count+=1;if let Some(size)=data["file"]["size"].as_u64().filter(|n|kind=="files"&&*n<=90*1024*1024){known_media_bytes=known_media_bytes.checked_add(size).ok_or("预估附件体积超过上限")?;}else{unknown_media_count+=1;}}
    }
    Ok(json!({"count":count,"estimated_message_bytes":message_bytes,"known_media_bytes":known_media_bytes,"selected_media_count":selected_media_count,"unknown_media_count":unknown_media_count,"at":crate::store::now()}))
}

/// Repeated calls return the existing envelope exactly. Random encryption nonces are generated
/// once, inside the same transaction that advances the scan cursor, never on every retry.
pub(crate) fn prepare_batch(db: &Connection, grant: &str, owner: i64, key: &[u8;32]) -> Result<Option<Value>, String> {
    let tx = db.unchecked_transaction().map_err(error)?;
    let g = tx.query_row("SELECT team_id,object_id,project_id,platform,chat_id,version,since,state,scan_cursor,key_wrap,provider_id FROM team_source_local WHERE id=?1 AND owner=?2",
        params![grant,owner], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?,r.get::<_,i64>(6)?,r.get::<_,String>(7)?,r.get::<_,i64>(8)?,r.get::<_,String>(9)?,r.get::<_,Option<String>>(10)?)))
        .optional().map_err(error)?.ok_or("没有当前账号的来源授权")?;
    if g.7 != "active" { return Err("来源已暂停或撤销，不能发送消息".into()) }
    if g.3=="wechat-local"&&g.10.as_ref().is_none_or(|p|p.len()!=64){return Err("微信来源账号需要重新确认".into())}
    bound(&tx,g.2,&g.3,&g.4)?;
    let pending: Option<String> = tx.query_row("SELECT payload FROM team_source_outbox WHERE grant_id=?1 AND version=?2 ORDER BY created,batch_id LIMIT 1",params![grant,g.5],|r|r.get(0)).optional().map_err(error)?;
    if let Some(payload) = pending { return parse(&payload).map(Some) }
    let candidates: Vec<(i64,String,String,Option<i64>,Option<String>)> = {
        let mut s = tx.prepare("SELECT e.rowid,e.id,CASE WHEN e.platform='wechat-local' THEN r.locator ELSE e.data END,
            CASE WHEN e.platform='wechat-local' THEN r.captured_at ELSE e.first_seen END,r.server_id FROM entities e
            LEFT JOIN wechat_message_refs r ON e.platform='wechat-local' AND r.chat_id=?3 AND r.entity_id=e.id
            WHERE e.platform=?1 AND e.kind='message' AND e.rowid>?2 AND json_extract(e.data,'$.chat_id')=?3
            AND json_extract(e.data,'$.create_time')>=?4 AND (e.platform<>'wechat-local' OR (r.provider_id=?5 AND ?5 IS NOT NULL))
            ORDER BY e.rowid LIMIT 200").map_err(error)?;
        let rows = s.query_map(params![g.3,g.8,g.4,g.6,g.10],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(error)?
    };
    let mut messages = Vec::new();
    let mut through = g.8;
    let mut exhausted = candidates.len() < MAX_MESSAGES;
    let mut payload = json!({"team":g.0,"obj":g.1,"id":grant,"version":g.5,"batch_id":"0".repeat(64),"messages":[]});
    for (row,entity,raw,captured,server) in candidates {
        let data = parse(&raw)?;
        let ts = data["create_time"].as_i64().ok_or("来源消息缺少有效时间，未推进发送游标")?;
        if ts < g.6 { through=row;continue }
        let message_id=wire_id(&g.3,g.10.as_deref(),&g.4,&entity,server.as_deref());
        let projection=message_projection(&data,&message_id,ts,captured);
        if projection.to_string().len()>128*1024 { return Err("单条消息超过共享上限，未截断正文，请处理后重试".into()) }
        let ct=crate::carry::pack(key,&projection)?;
        if ct.len()>MAX_CIPHER { return Err("单条加密消息超过64 KiB，未推进发送游标".into()) }
        messages.push(json!({"message_id":message_id,"ts":ts,"ct":ct}));
        payload["messages"]=json!(messages);
        if payload.to_string().len()>MAX_BATCH {
            messages.pop();
            exhausted = false;
            break;
        }
        through=row;
        if messages.len()==MAX_MESSAGES { break }
    }
    if exhausted {
        // Skip all older rows in one scan, including historical records ingested late. Do not
        // do this when the packet filled up: an eligible message may still be waiting behind it.
        let last:i64=tx.query_row("SELECT COALESCE(MAX(rowid),0) FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2",params![g.3,g.4],|r|r.get(0)).map_err(error)?;
        through=through.max(last);
    }
    if messages.is_empty() {
        // Historical messages outside the authorization can be scanned without marking them sent.
        tx.execute("UPDATE team_source_local SET scan_cursor=?1 WHERE id=?2 AND version=?3",params![through,grant,g.5]).map_err(error)?;
        tx.commit().map_err(error)?;
        return Ok(None);
    }
    payload["messages"]=json!(messages);
    payload["batch_id"]=json!(hash(payload.to_string()));
    tx.execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES (?1,?2,?3,?4,?5,?6)",
        params![grant,g.5,payload["batch_id"].as_str(),payload.to_string(),through,crate::store::now()]).map_err(error)?;
    tx.execute("UPDATE team_source_local SET scan_cursor=?1,last_error=NULL WHERE id=?2 AND version=?3",params![through,grant,g.5]).map_err(error)?;
    tx.commit().map_err(error)?;
    Ok(Some(payload))
}

/// Only call after the remote server durably acknowledged this exact batch/version.
pub(crate) fn acknowledge(db:&Connection,grant:&str,owner:i64,version:i64,batch:&str)->Result<(),String>{
    let tx=db.unchecked_transaction().map_err(error)?;
    let cursor:Option<i64>=tx.query_row("SELECT o.through_cursor FROM team_source_outbox o JOIN team_source_local g ON g.id=o.grant_id AND g.version=o.version
        WHERE o.grant_id=?1 AND o.version=?2 AND o.batch_id=?3 AND g.owner=?4",params![grant,version,batch,owner],|r|r.get(0)).optional().map_err(error)?;
    if let Some(cursor)=cursor{
        tx.execute("UPDATE team_source_local SET acked_cursor=MAX(acked_cursor,MIN(?1,scan_cursor)),heartbeat=?2,last_error=NULL WHERE id=?3 AND owner=?4 AND version=?5",params![cursor,crate::store::now(),grant,owner,version]).map_err(error)?;
        tx.execute("DELETE FROM team_source_outbox WHERE grant_id=?1 AND version=?2 AND batch_id=?3",params![grant,version,batch]).map_err(error)?;
    }
    tx.commit().map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup(db:&Connection)->Value {
        crate::store::init_schema(db).unwrap();
        crate::store::init_schema(db).unwrap();
        db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (1,'isolated source test',?1,1,1)",
            [json!([{"platform":"wechat-local","chat_id":"bound-a"},{"platform":"wechat-local","chat_id":"bound-b"}]).to_string()]).unwrap();
        json!({"id":"a".repeat(24),"team_id":"b".repeat(24),"object_id":"c".repeat(24),"project_id":1,
            "platform":"wechat-local","chat_id":"bound-a","provider_id":"d".repeat(64),"owner":7,"version":1,"since":100,"state":"active",
            "own_pub":"self-public-key","key_wrap":{"from":"public-key","box":"wrapped-source-secret"}})
    }
    fn message(db:&Connection,id:&str,chat:&str,ts:i64,text:&str){
        let data=json!({"chat_id":chat,"create_time":ts,"content":text,"nickname":"Test member","self":0,
            "type":"文本","local_path":"C:/must-not-share/private.file","credential":"must-not-share-secret"});
        db.execute("INSERT INTO entities(platform,kind,id,source,data) VALUES ('wechat-local','message',?1,'test',?2)",params![id,data.to_string()]).unwrap();
        db.execute("INSERT INTO wechat_message_refs(chat_id,entity_id,ts,locator,provider_id) VALUES (?1,?2,?3,?4,?5)",params![chat,id,ts,data.to_string(),"d".repeat(64)]).unwrap();
    }
    fn cursors(db:&Connection)->(i64,i64){db.query_row("SELECT scan_cursor,acked_cursor FROM team_source_local",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap()}

    #[test]
    fn local_origin_pages_use_canonical_scope_without_a_cloud_copy_or_upload_cursor(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);install_local(&db,&cfg).unwrap();
        message(&db,"old","bound-a",99,"excluded history");message(&db,"a","bound-a",100,"local first");
        message(&db,"other-group","bound-b",101,"private other group");message(&db,"other-provider","bound-a",102,"private other account");
        db.execute("UPDATE wechat_message_refs SET provider_id=?1 WHERE entity_id='other-provider'",["e".repeat(64)]).unwrap();
        message(&db,"b","bound-a",103,"local second");
        let before=cursors(&db);let first=local_page(&db,&cfg,1,1,None).unwrap();
        assert_eq!(first["total"],2);assert_eq!(first["list"][0]["text"],"local first");assert_eq!(first["read_source"],"local");
        assert!(first["list"][0]["server_at"].is_null());assert!(!first.to_string().contains("must-not-share"));
        let high=first["high_water_seq"].as_i64().unwrap();message(&db,"late","bound-a",104,"later local message");
        let next=local_page(&db,&cfg,2,1,Some(high)).unwrap();assert_eq!(next["total"],2);assert_eq!(next["list"][0]["text"],"local second");
        let latest=local_page(&db,&cfg,0,1,None).unwrap();assert_eq!(latest["total"],3);assert_eq!(latest["list"][0]["text"],"later local message");
        assert_eq!(cursors(&db),before);assert_eq!(db.query_row("SELECT COUNT(*) FROM team_source_outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn source_preview_estimates_only_selected_provider_chat_and_time_without_creating_state(){
        let db=Connection::open_in_memory().unwrap();setup(&db);
        message(&db,"old","bound-a",99,"not selected");message(&db,"a","bound-a",100,"Visible message");message(&db,"b","bound-b",100,"Other group");message(&db,"other","bound-a",101,"Other provider");message(&db,"file","bound-a",102,"Shared file");message(&db,"image","bound-a",103,"Shared image");
        db.execute("UPDATE wechat_message_refs SET provider_id=?1 WHERE entity_id='other'",["e".repeat(64)]).unwrap();
        db.execute("UPDATE wechat_message_refs SET locator=json_set(locator,'$.type','文件','$.file',json('{\"size\":1234}')) WHERE entity_id='file'",[]).unwrap();db.execute("UPDATE wechat_message_refs SET locator=json_set(locator,'$.type','图片') WHERE entity_id='image'",[]).unwrap();
        let before:i64=db.query_row("SELECT total_changes()",[],|r|r.get(0)).unwrap();let provider="d".repeat(64);let all=preview_estimate(&db,"wechat-local","bound-a",100,Some(&provider),&json!({"files":true,"images":true})).unwrap();assert_eq!(all["count"],3);assert_eq!(all["known_media_bytes"],1234);assert_eq!(all["selected_media_count"],2);assert_eq!(all["unknown_media_count"],1);assert!(all["estimated_message_bytes"].as_u64().unwrap()>100);assert!(!all.to_string().contains("Visible message"));assert!(!all.to_string().contains("private.file"));assert_eq!(db.query_row("SELECT total_changes()",[],|r|r.get::<_,i64>(0)).unwrap(),before);
        let without=preview_estimate(&db,"wechat-local","bound-a",100,Some(&provider),&json!({})).unwrap();assert_eq!(without["count"],3);assert_eq!(without["selected_media_count"],0);assert_eq!(without["known_media_bytes"],0);assert_eq!(without["estimated_message_bytes"],all["estimated_message_bytes"]);assert!(preview_estimate(&db,"wechat-local","bound-a",100,None,&json!({})).is_err());
        for table in ["team_source_local","team_source_intents","team_source_outbox","team_source_watch","team_source_media_upload"]{let n:i64=db.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get(0)).unwrap();assert_eq!(n,0);}
    }

    #[test]
    fn binding_and_source_projection_are_separate(){
        let db=Connection::open_in_memory().unwrap();let mut cfg=setup(&db);
        cfg["chat_id"]=json!("private-chat");assert!(install_local(&db,&cfg).is_err());
        cfg["chat_id"]=json!("bound-a");install_local(&db,&cfg).unwrap();
        message(&db,"old","bound-a",99,"earlier than permitted history");
        message(&db,"a1","bound-a",100,"Shared original text");
        message(&db,"a2","bound-a",100,"Second message at same second");
        message(&db,"b1","bound-b",101,"Other bound group stays private");
        message(&db,"c1","private-chat",102,"Private chat stays private");
        let key=[3;32];let grant=cfg["id"].as_str().unwrap();
        let batch=prepare_batch(&db,grant,7,&key).unwrap().unwrap();
        assert_eq!(batch["messages"].as_array().unwrap().len(),2);
        let raw=batch.to_string();
        for secret in ["Shared original text","Test member","must-not-share","bound-a","private-chat"]{assert!(!raw.contains(secret));}
        let plaintext=crate::carry::unpack(&key,batch["messages"][0]["ct"].as_str().unwrap()).unwrap();
        let decoded:Value=serde_json::from_slice(&plaintext).unwrap();
        assert_eq!(decoded["text"],"Shared original text");assert_eq!(decoded["ts"],100);
        assert_eq!(decoded["type"],"文本");
        assert!(decoded.get("local_path").is_none());assert!(decoded.get("credential").is_none());
        assert_eq!(cursors(&db),(3,0));
        assert_eq!(prepare_batch(&db,grant,7,&key).unwrap().unwrap(),batch);
        assert!(prepare_batch(&db,grant,8,&key).is_err());
        acknowledge(&db,grant,7,1,batch["batch_id"].as_str().unwrap()).unwrap();
        assert_eq!(cursors(&db),(3,3));assert!(prepare_batch(&db,grant,7,&key).unwrap().is_none());
    }

    #[test]
    fn authorization_versions_and_states_protect_pending_envelopes(){
        let db=Connection::open_in_memory().unwrap();let mut cfg=setup(&db);let grant=cfg["id"].as_str().unwrap().to_string();
        install_local(&db,&cfg).unwrap();message(&db,"a1","bound-a",100,"text");
        let batch=prepare_batch(&db,&grant,7,&[3;32]).unwrap().unwrap();
        install_local(&db,&cfg).unwrap();assert_eq!(cursors(&db),(1,0));
        let mut bad=cfg.clone();bad["since"]=json!(0);assert!(install_local(&db,&bad).is_err());
        bad=cfg.clone();bad["owner"]=json!(8);assert!(install_local(&db,&bad).is_err());
        cfg["state"]=json!("paused");install_local(&db,&cfg).unwrap();assert!(prepare_batch(&db,&grant,7,&[3;32]).is_err());
        cfg["state"]=json!("active");install_local(&db,&cfg).unwrap();assert_eq!(prepare_batch(&db,&grant,7,&[3;32]).unwrap().unwrap(),batch);
        cfg["version"]=json!(2);cfg["since"]=json!(101);install_local(&db,&cfg).unwrap();
        acknowledge(&db,&grant,7,1,batch["batch_id"].as_str().unwrap()).unwrap();assert_eq!(cursors(&db),(0,0));
        assert!(prepare_batch(&db,&grant,7,&[3;32]).unwrap().is_none());
        cfg["state"]=json!("revoked");install_local(&db,&cfg).unwrap();assert!(prepare_batch(&db,&grant,7,&[3;32]).is_err());
        cfg["state"]=json!("active");assert!(install_local(&db,&cfg).is_err());
    }

    #[test]
    fn unbinding_and_queue_write_failure_do_not_advance_cursors(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);let grant=cfg["id"].as_str().unwrap();
        install_local(&db,&cfg).unwrap();message(&db,"a1","bound-a",100,"text");
        db.execute_batch("CREATE TRIGGER refuse_outbox BEFORE INSERT ON team_source_outbox BEGIN SELECT RAISE(ABORT,'storage failed'); END;").unwrap();
        assert!(prepare_batch(&db,grant,7,&[3;32]).unwrap_err().contains("storage failed"));assert_eq!(cursors(&db),(0,0));
        db.execute_batch("DROP TRIGGER refuse_outbox").unwrap();
        let batch=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();
        db.execute("UPDATE work_projects SET convos='[]' WHERE id=1",[]).unwrap();
        assert!(prepare_batch(&db,grant,7,&[3;32]).is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_source_outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(!batch.is_null());
    }

    #[test]
    fn durable_retry_survives_database_reopen(){
        struct FileGuard(std::path::PathBuf);
        impl Drop for FileGuard{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let file=FileGuard(std::env::temp_dir().join(format!("nuttle-team-outbox-{}.db",hex::encode(crate::carry::random::<12>()))));
        eprintln!("TM-SB1 isolated SQLite target: {}",file.0.display());
        let (grant,batch)={
            let db=Connection::open(&file.0).unwrap();let cfg=setup(&db);install_local(&db,&cfg).unwrap();
            message(&db,"a1","bound-a",100,"persisted text");
            let grant=cfg["id"].as_str().unwrap().to_string();let batch=prepare_batch(&db,&grant,7,&[3;32]).unwrap().unwrap();(grant,batch)
        };
        {
            let db=Connection::open(&file.0).unwrap();
            assert_eq!(prepare_batch(&db,&grant,7,&[3;32]).unwrap().unwrap(),batch);
            acknowledge(&db,&grant,7,1,batch["batch_id"].as_str().unwrap()).unwrap();assert_eq!(cursors(&db),(1,1));
        }
        std::fs::remove_file(&file.0).unwrap();assert!(!file.0.exists());
        eprintln!("TM-SB1 isolated SQLite removed: {}",file.0.display());
    }

    #[test]
    fn batch_boundaries_and_oversized_messages_preserve_content(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);let grant=cfg["id"].as_str().unwrap();install_local(&db,&cfg).unwrap();
        for i in 0..201{message(&db,&i.to_string(),"bound-a",100,"same-second message");}
        let batch=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();assert_eq!(batch["messages"].as_array().unwrap().len(),200);
        assert!(batch.to_string().len()<=MAX_BATCH);acknowledge(&db,grant,7,1,batch["batch_id"].as_str().unwrap()).unwrap();
        let next=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();assert_eq!(next["messages"].as_array().unwrap().len(),1);
        acknowledge(&db,grant,7,1,next["batch_id"].as_str().unwrap()).unwrap();
        message(&db,"huge","bound-a",100,&"x".repeat(128*1024));
        assert!(prepare_batch(&db,grant,7,&[3;32]).is_err());assert_eq!(cursors(&db),(201,201));
    }

    #[test]
    fn late_start_skips_large_old_history_in_one_scan(){
        let db=Connection::open_in_memory().unwrap();let mut cfg=setup(&db);cfg["since"]=json!(1000);
        let grant=cfg["id"].as_str().unwrap();install_local(&db,&cfg).unwrap();
        for i in 0..1000 {message(&db,&i.to_string(),"bound-a",999,"history before grant");}
        assert!(prepare_batch(&db,grant,7,&[3;32]).unwrap().is_none());assert_eq!(cursors(&db),(1000,0));
        message(&db,"late-old","bound-a",999,"historical arrival");
        message(&db,"new","bound-a",1000,"allowed arrival");
        let batch=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();assert_eq!(batch["messages"].as_array().unwrap().len(),1);
        assert_eq!(cursors(&db),(1002,0));
        // 正式库里这条由 store::open 建（parent_fields 里的 chat_id）
        db.execute("CREATE INDEX idx_ent_p_chat_id ON entities(platform,kind,json_extract(data,'$.chat_id')) WHERE json_extract(data,'$.chat_id') IS NOT NULL",[]).unwrap();
        let plan=crate::store::rows(&db,"EXPLAIN QUERY PLAN SELECT rowid FROM entities WHERE platform=?1 AND kind='message' AND rowid>?2 AND json_extract(data,'$.chat_id')=?3",params!["wechat-local",0,"bound-a"]).unwrap();
        assert!(serde_json::to_string(&plan).unwrap().contains("idx_ent_p_chat_id"));
    }

    #[test]
    fn source_type_matches_actual_ingested_message_shape(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);let grant=cfg["id"].as_str().unwrap();install_local(&db,&cfg).unwrap();
        message(&db,"image","bound-a",100,"[图片]");
        db.execute("UPDATE entities SET data=json_set(data,'$.type','图片') WHERE id='image'",[]).unwrap();
        db.execute("UPDATE wechat_message_refs SET locator=json_set(locator,'$.type','图片') WHERE entity_id='image'",[]).unwrap();
        let batch=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();
        let raw=crate::carry::unpack(&[3;32],batch["messages"][0]["ct"].as_str().unwrap()).unwrap();
        let message:Value=serde_json::from_slice(&raw).unwrap();assert_eq!(message["type"],"图片");assert_eq!(message["text"],"[图片]");
    }

    #[test]
    fn deletion_and_rowid_reuse_cannot_skip_a_new_message_or_ack_old_cursor(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);let grant=cfg["id"].as_str().unwrap();install_local(&db,&cfg).unwrap();
        message(&db,"old","bound-a",100,"old message");let old=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();
        db.execute("DELETE FROM entities",[]).unwrap();assert_eq!(cursors(&db),(0,0));
        acknowledge(&db,grant,7,1,old["batch_id"].as_str().unwrap()).unwrap();assert_eq!(cursors(&db),(0,0));
        message(&db,"new","bound-a",101,"new message with reused rowid");
        let new=prepare_batch(&db,grant,7,&[3;32]).unwrap().unwrap();assert_ne!(new["messages"][0]["message_id"],old["messages"][0]["message_id"]);
        acknowledge(&db,grant,7,1,new["batch_id"].as_str().unwrap()).unwrap();assert_eq!(cursors(&db),(1,1));
    }

    #[test]
    fn unbind_rebind_and_delete_are_durable_stop_boundaries(){
        let db=Connection::open_in_memory().unwrap();let mut cfg=setup(&db);let grant=cfg["id"].as_str().unwrap().to_string();install_local(&db,&cfg).unwrap();
        let bindings:String=db.query_row("SELECT convos FROM work_projects WHERE id=1",[],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO team_source_intents(user_id,team_id,object_id,source,project_id,platform,chat_id,request,key_wrap,own_pub,created) VALUES (7,'t','o','s',1,'wechat-local','bound-a','{}','{}','pub',1)",[]).unwrap();
        db.execute("UPDATE work_projects SET convos='[]' WHERE id=1",[]).unwrap();
        db.execute("UPDATE work_projects SET convos=?1 WHERE id=1",[bindings]).unwrap();
        assert!(install_local(&db,&cfg).is_err());
        let state:(String,i64,String)=db.query_row("SELECT state,binding_lost,pending_state FROM team_source_local",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(state,("paused".into(),1,"paused".into()));
        assert_eq!(db.query_row("SELECT binding_lost FROM team_source_intents",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        cfg["version"]=json!(2);install_local(&db,&cfg).unwrap();
        assert_eq!(db.query_row("SELECT binding_lost FROM team_source_local",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        db.execute("DELETE FROM work_projects WHERE id=1",[]).unwrap();
        assert!(prepare_batch(&db,&grant,7,&[3;32]).is_err());
        assert_eq!(db.query_row("SELECT binding_lost FROM team_source_local",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }

    #[test]
    fn shared_envelope_decompression_is_bounded(){
        let key=[3;32];let ct=crate::carry::pack(&key,&json!({"text":"x".repeat(4096)})).unwrap();
        assert!(crate::carry::unpack_bounded(&key,&ct,100).is_err());
        assert!(crate::carry::unpack_bounded(&key,&ct,5000).is_ok());
    }

    #[test]
    fn native_identity_survives_entity_rebuild_without_sharing_local_locators(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);install_local(&db,&cfg).unwrap();let grant=cfg["id"].as_str().unwrap();
        let add=|entity:&str,nickname:&str|{
            message(&db,entity,"bound-a",100,"[图片]");
            db.execute("UPDATE entities SET first_seen=123 WHERE id=?1",[entity]).unwrap();
            db.execute("UPDATE wechat_message_refs SET server_id='777',captured_at=123,locator=?2 WHERE entity_id=?1",
                params![entity,json!({"svr":"777","img":"a".repeat(32),"nickname":nickname,"token":"private","create_time":100,"content":"[图片]","type":"图片"}).to_string()]).unwrap();
        };
        let key=[3;32];add("old-entity","旧名");
        let first=prepare_batch(&db,grant,7,&key).unwrap().unwrap();
        let decoded=parse(std::str::from_utf8(&crate::carry::unpack_bounded(&key,first["messages"][0]["ct"].as_str().unwrap(),128*1024).unwrap()).unwrap()).unwrap();
        assert_eq!(decoded["captured_at"],123);assert!(!decoded.to_string().contains("private"));assert!(decoded["img"].is_null());
        let stable=first["messages"][0]["message_id"].clone();
        acknowledge(&db,grant,7,1,first["batch_id"].as_str().unwrap()).unwrap();
        db.execute("DELETE FROM entities WHERE id='old-entity'",[]).unwrap();add("rebuilt-renamed-entity","新名");
        let second=prepare_batch(&db,grant,7,&key).unwrap().unwrap();assert_eq!(second["messages"][0]["message_id"],stable);
    }

    #[test]
    fn provider_scopes_native_snapshots_and_late_identification_rewinds_old_rows(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);install_local(&db,&cfg).unwrap();let grant=cfg["id"].as_str().unwrap();
        message(&db,"own","bound-a",100,"account A original");message(&db,"other","bound-a",100,"account B private");message(&db,"unknown","bound-a",100,"unidentified history");
        db.execute("UPDATE wechat_message_refs SET provider_id=?1 WHERE entity_id='other'",["e".repeat(64)]).unwrap();
        db.execute("UPDATE wechat_message_refs SET provider_id=NULL WHERE entity_id='unknown'",[]).unwrap();
        db.execute("UPDATE entities SET data=json_set(data,'$.content','overwritten global entity') WHERE id='own'",[]).unwrap();
        let key=[3;32];let packet=prepare_batch(&db,grant,7,&key).unwrap().unwrap();assert_eq!(packet["messages"].as_array().unwrap().len(),1);
        let decoded:Value=serde_json::from_slice(&crate::carry::unpack(&key,packet["messages"][0]["ct"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(decoded["text"],"account A original");
        acknowledge(&db,grant,7,1,packet["batch_id"].as_str().unwrap()).unwrap();assert_eq!(cursors(&db).0,3);
        // Only an actual native capture supplies the account marker; startup must not invent it.
        db.execute("UPDATE wechat_message_refs SET provider_id=?1 WHERE entity_id='unknown'",["d".repeat(64)]).unwrap();assert_eq!(cursors(&db),(0,0));
        let next=prepare_batch(&db,grant,7,&key).unwrap().unwrap();assert_eq!(next["messages"].as_array().unwrap().len(),2);
    }

    #[test]
    fn provider_change_is_a_durable_stop_even_after_switching_back(){
        let db=Connection::open_in_memory().unwrap();let mut cfg=setup(&db);install_local(&db,&cfg).unwrap();let grant=cfg["id"].as_str().unwrap().to_string();
        message(&db,"queued","bound-a",100,"pending account A");prepare_batch(&db,&grant,7,&[3;32]).unwrap();
        assert!(check_provider(&db,&grant,7,Some(&"e".repeat(64)),true).is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_source_outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(check_provider(&db,&grant,7,Some(&"d".repeat(64)),true).is_err());assert!(install_local(&db,&cfg).is_err());
        cfg["version"]=json!(2);install_local(&db,&cfg).unwrap();assert!(check_provider(&db,&grant,7,Some(&"d".repeat(64)),true).is_ok());
        assert!(check_provider(&db,&grant,7,None,true).is_err());
    }

    #[test]
    fn unscoped_schema_upgrade_preserves_unknown_history_and_pauses_old_grants(){
        let db=Connection::open_in_memory().unwrap();let cfg=setup(&db);install_local(&db,&cfg).unwrap();let grant=cfg["id"].as_str().unwrap();
        message(&db,"queued","bound-a",100,"legacy history");prepare_batch(&db,grant,7,&[3;32]).unwrap();
        db.execute("INSERT INTO team_source_intents(user_id,team_id,object_id,source,project_id,platform,chat_id,request,key_wrap,own_pub,created) VALUES (7,'t','o','s',1,'wechat-local','bound-a','{}','{}','pub',1)",[]).unwrap();
        // Reproduce the deployed predecessor's actual missing columns and unique index.
        db.execute_batch("DROP TRIGGER team_source_native_ref_added; DROP TRIGGER team_source_native_ref_identified; DROP TRIGGER team_source_media_invalidated; DROP TRIGGER team_source_message_deleted;
            DROP TRIGGER team_namespace_native_added; DROP TRIGGER team_namespace_native_identified;
            DROP INDEX idx_wechat_message_server;
            ALTER TABLE team_source_local DROP COLUMN provider_id;
            ALTER TABLE team_source_local DROP COLUMN capture_ready;
            ALTER TABLE team_source_local DROP COLUMN media_cursor;
            ALTER TABLE team_source_intents DROP COLUMN provider_id;
            ALTER TABLE wechat_message_refs DROP COLUMN provider_id;
            ALTER TABLE wechat_message_refs DROP COLUMN captured_at;
            CREATE UNIQUE INDEX idx_wechat_message_server ON wechat_message_refs(chat_id,server_id) WHERE server_id IS NOT NULL;").unwrap();
        init_schema(&db).unwrap();init_schema(&db).unwrap();
        assert_eq!(db.query_row("SELECT state,binding_lost FROM team_source_local",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).unwrap(),("paused".into(),true));
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_source_outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(db.query_row("SELECT provider_id FROM wechat_message_refs",[],|r|r.get::<_,Option<String>>(0)).unwrap().is_none());
        assert_eq!(db.query_row("SELECT binding_lost FROM team_source_intents",[],|r|r.get::<_,bool>(0)).unwrap(),true);
    }
}
