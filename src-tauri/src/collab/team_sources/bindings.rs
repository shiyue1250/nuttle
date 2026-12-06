//! Corporate source bindings never create a personal project or change participation.
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use crate::store;
pub(super) const MAX_ID:i64=9_007_199_254_740_991;
pub(super) fn valid_anchor(n:i64)->bool {n!=0&&(-MAX_ID..=MAX_ID).contains(&n)}
fn error(e:impl std::fmt::Display)->String{format!("本机绑定存储失败：{e}")}
pub(super) fn corporate(db:&Connection,user:i64,team:&str,obj:&str)->Result<Value,String>{
 if [team,obj].iter().any(|s|s.len()!=24||!s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c))){return Err("企业项目编号不正确".into())}
 let p=crate::team::object(db,team,obj).ok_or("企业项目已不可见")?;
 if p["me"]!=user||p["meta"]["authority"]!="enterprise"||p["meta"]["readable"]!=true{return Err("你不是该企业项目的参与人".into())}Ok(p)
}
pub(super) fn scope(db:&Connection,anchor:i64,user:i64)->Result<Value,String>{
 if !valid_anchor(anchor)||anchor>=0{return Err("企业来源编号不正确".into())}
 let (team,obj):(String,String)=db.query_row("SELECT team_id,object_id FROM team_project_sources WHERE id=?1 AND owner=?2 AND enabled=1",params![-anchor,user],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|"企业来源绑定已停止或不属于当前身份")?;
 corporate(db,user,&team,&obj)?;Ok(json!({"team":team,"obj":obj,"project":anchor}))
}
pub(super) fn bound(db:&Connection,anchor:i64,platform:&str,chat:&str)->Result<(),String>{
 if !valid_anchor(anchor)||anchor>=0{return Err("企业来源编号不正确".into())}
 let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM team_project_sources WHERE id=?1 AND platform=?2 AND chat_id=?3 AND enabled=1)",params![-anchor,platform,chat],|r|r.get(0)).map_err(error)?;
 if !exists{return Err("企业来源已解绑，请重新确认共享范围".into())}Ok(())
}
pub(super) fn check_install(db:&Connection,cfg:&Value)->Result<(),String>{
 let anchor=cfg["project_id"].as_i64().ok_or("缺少来源编号")?;
 if anchor>=0{return Ok(())}if !valid_anchor(anchor){return Err("企业来源编号不正确".into())}
 let row:Option<(i64,String,String,String)>=db.query_row("SELECT owner,team_id,object_id,provider_id FROM team_project_sources WHERE id=?1 AND enabled=1",[-anchor],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(error)?;
 let Some((owner,team,obj,provider))=row else{return Err("企业来源已解绑".into())};
 if cfg["owner"]!=owner||cfg["team_id"]!=team||cfg["object_id"]!=obj||cfg["provider_id"]!=provider{return Err("企业来源账号或所属项目已改变".into())}Ok(())
}
pub(super) fn entries(db:&Connection,user:i64,team:&str,obj:&str)->Result<Vec<Value>,String>{
 corporate(db,user,team,obj)?;let mut out=Vec::new();
 let shares:Value=serde_json::from_str(&store::setting(db,"team_shares","{}")).map_err(error)?;
 for (source,sh) in shares.as_object().into_iter().flatten(){
  if sh["team"]!=team||sh["parent"].as_str().unwrap_or(sh["obj"].as_str().unwrap_or(""))!=obj{continue}
  let Some(project)=source.strip_prefix("project:").and_then(|s|s.parse::<i64>().ok()).filter(|n|*n>0&&valid_anchor(*n)) else{continue};
  let raw:Option<String>=db.query_row("SELECT convos FROM work_projects WHERE id=?1",[project],|r|r.get(0)).optional().map_err(error)?;
  let convos:Value=raw.and_then(|s|serde_json::from_str(&s).ok()).unwrap_or(json!([]));
  for c in convos.as_array().into_iter().flatten(){if c["platform"].as_str().is_none()||c["chat_id"].as_str().is_none(){continue}
   let name:Option<String>=db.query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2",params![c["platform"].as_str(),c["chat_id"].as_str()],|r|r.get(0)).optional().map_err(error)?;
   out.push(json!({"anchor":project,"platform":c["platform"],"chat_id":c["chat_id"],"name":name.unwrap_or_else(||c["chat_id"].as_str().unwrap_or("").into())}));
  }
 }
 for row in store::rows(db,"SELECT -id AS anchor,platform,chat_id,name,enabled AS bound FROM team_project_sources WHERE owner=?1 AND team_id=?2 AND object_id=?3 ORDER BY id",params![user,team,obj]).map_err(error)?{
  out.push(Value::Object(row));
 }
 // An invalidated identity loses its binding rows, but keeps stopped grants. Show an
 // owned, disabled placeholder so a later personal alias cannot hide the original ID.
 for row in store::rows(db,"SELECT l.project_id AS anchor,l.platform,l.chat_id,l.chat_id AS name,0 AS bound FROM team_source_local l WHERE l.owner=?1 AND l.team_id=?2 AND l.object_id=?3 AND l.project_id<0 AND NOT EXISTS(SELECT 1 FROM team_project_sources b WHERE b.id=-l.project_id)",params![user,team,obj]).map_err(error)?{
  let mut v=Value::Object(row);if let Some(named)=out.iter().find(|r|r["platform"]==v["platform"]&&r["chat_id"]==v["chat_id"]){v["name"]=named["name"].clone()}out.push(v);
 }
 let mut index=std::collections::HashMap::new();let mut unique:Vec<Value>=vec![];
 for v in out{
  let pair=(v["platform"].to_string(),v["chat_id"].to_string());
  let pinned:Option<i64>=db.query_row("SELECT project_id FROM team_source_local WHERE owner=?1 AND team_id=?2 AND object_id=?3 AND platform=?4 AND chat_id=?5 ORDER BY version DESC LIMIT 1",params![user,team,obj,v["platform"].as_str(),v["chat_id"].as_str()],|r|r.get(0)).optional().map_err(error)?;
  if let Some(&i)=index.get(&pair){if pinned.is_some()&&v["anchor"].as_i64()==pinned{unique[i]=v}}else{index.insert(pair,unique.len());unique.push(v)}
 }Ok(unique)
}
pub(super) fn bind(db:&Connection,user:i64,b:&Value,provider:&str)->Result<Value,String>{
 let team=b["team"].as_str().ok_or("缺少团队")?;let obj=b["obj"].as_str().ok_or("缺少项目")?;
 let project=corporate(db,user,team,obj)?;if project["meta"]["enterprise"]["state"]=="archived"{return Err("项目已归档".into())}
 let chat=b["chat_id"].as_str().filter(|s|!s.trim().is_empty()&&s.chars().count()<=300).ok_or("群聊编号不正确")?;
 let name=b["name"].as_str().filter(|s|!s.trim().is_empty()&&s.chars().count()<=300).ok_or("群聊名称不正确")?;
 if provider.len()!=64||!provider.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)){return Err("微信来源账号不可用".into())}
 let pinned_negative:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM team_source_local WHERE owner=?1 AND team_id=?2 AND object_id=?3 AND platform='wechat-local' AND chat_id=?4 AND project_id<0)",params![user,team,obj,chat],|r|r.get(0)).map_err(error)?;
 if !pinned_negative {if let Some(old)=entries(db,user,team,obj)?.into_iter().find(|r|r["anchor"].as_i64().is_some_and(|n|n>0)&&r["platform"]=="wechat-local"&&r["chat_id"]==chat){return Ok(json!({"ok":true,"anchor":old["anchor"],"reused":true}))}}
 let tx=db.unchecked_transaction().map_err(error)?;
 let old:Option<i64>=tx.query_row("SELECT id FROM team_project_sources WHERE owner=?1 AND team_id=?2 AND object_id=?3 AND platform='wechat-local' AND chat_id=?4",params![user,team,obj,chat],|r|r.get(0)).optional().map_err(error)?;
 if let Some(id)=old{
  tx.execute("UPDATE team_project_sources SET enabled=1,name=?2,provider_id=?3,updated=?4 WHERE id=?1",params![id,name,provider,store::now()]).map_err(error)?;tx.commit().map_err(error)?;return Ok(json!({"ok":true,"anchor":-id,"reused":true}))
 }
 let count:i64=tx.query_row("SELECT count(*) FROM team_project_sources",[],|r|r.get(0)).map_err(error)?;
 let scoped:i64=tx.query_row("SELECT count(*) FROM team_project_sources WHERE owner=?1 AND team_id=?2 AND object_id=?3",params![user,team,obj],|r|r.get(0)).map_err(error)?;
 if count>=2000||scoped>=500{return Err("企业来源绑定数量已达上限".into())}
 // Revocation clears bindings but keeps stopped source intents. Explicit rebind may
 // reconstruct that exact owned anchor, never replace another source's binding.
 let previous:Option<i64>=tx.query_row("SELECT project_id FROM team_source_local WHERE owner=?1 AND team_id=?2 AND object_id=?3 AND platform='wechat-local' AND chat_id=?4 AND project_id<0 ORDER BY version DESC LIMIT 1",params![user,team,obj,chat],|r|r.get(0)).optional().map_err(error)?;
 let chosen=previous.filter(|n|valid_anchor(*n)).map(|n|-n);
 if let Some(id)=chosen{let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM team_project_sources WHERE id=?1)",[id],|r|r.get(0)).map_err(error)?;if exists{return Err("原来源编号冲突，未替换其它绑定".into())}}
 tx.execute("INSERT INTO team_project_sources(id,owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (?1,?2,?3,?4,'wechat-local',?5,?6,?7,?8,?8)",params![chosen,user,team,obj,chat,name,provider,store::now()]).map_err(error)?;
 let id=tx.last_insert_rowid();tx.commit().map_err(error)?;Ok(json!({"ok":true,"anchor":-id,"reused":chosen.is_some()}))
}
pub(super) fn unbind(db:&Connection,user:i64,anchor:i64)->Result<Value,String>{
 if !valid_anchor(anchor)||anchor>=0{return Err("企业来源编号不正确".into())}
 let changed=db.execute("UPDATE team_project_sources SET enabled=0,updated=?3 WHERE id=?1 AND owner=?2",params![-anchor,user,store::now()]).map_err(error)?;
 if changed==0{return Err("没有属于当前身份的企业来源绑定".into())}Ok(json!({"ok":true,"sync_pending":true}))
}

#[cfg(test)] mod tests;
