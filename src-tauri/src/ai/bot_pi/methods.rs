//! Versioned methods are separate from memories and installed capabilities.
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use crate::{store::{self,Shared},enterprise::namespace::Stamp};

pub fn init(db:&Connection)->rusqlite::Result<()>{db.execute_batch("CREATE TABLE IF NOT EXISTS bot_methods(id INTEGER PRIMARY KEY,namespace TEXT NOT NULL,project_id TEXT NOT NULL DEFAULT '',name TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,active_version INTEGER NOT NULL DEFAULT 0,revision INTEGER NOT NULL DEFAULT 1,deleted INTEGER NOT NULL DEFAULT 0,created INTEGER NOT NULL,updated INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS bot_methods_scope ON bot_methods(namespace,project_id,enabled,deleted);
CREATE TABLE IF NOT EXISTS bot_method_versions(method_id INTEGER NOT NULL,version INTEGER NOT NULL,recipe TEXT NOT NULL,digest TEXT NOT NULL,state TEXT NOT NULL,candidate_source TEXT NOT NULL,validation TEXT NOT NULL DEFAULT '{}',created INTEGER NOT NULL,PRIMARY KEY(method_id,version));
CREATE TABLE IF NOT EXISTS bot_method_uses(id INTEGER PRIMARY KEY,namespace TEXT NOT NULL,method_id INTEGER NOT NULL,version INTEGER NOT NULL,run_id TEXT NOT NULL,status TEXT NOT NULL,created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS bot_method_uses_run ON bot_method_uses(namespace,run_id);
CREATE VIRTUAL TABLE IF NOT EXISTS bot_methods_fts USING fts5(name,tokens);")}
fn e(v:impl std::fmt::Display)->String{v.to_string()}
fn recipe()->Value{json!({"template":"builtin:table_report","input":"one CSV or XLSX file from the current task","preconditions":["User requested a table report","Exactly one CSV/XLSX input","Python 3 available"],"steps":["list_task_files to obtain this task's exact input id","run_skill_script: skill=builtin:table_report, script=table_report.py, input_ids=[current id], args=[]; request a fresh exact approval","Check the completed host receipt and four published files; report verified results only"],"outputs":["report.html","summary.json","table.csv","table.xlsx"],"script_sha256":super::files::digest(include_bytes!("table_report.py")),"validator_sha256":super::files::digest(include_bytes!("method_validator.py")),"permissions":"Existing per-operation approval; no earlier input, path or approval is reused"})}
fn one(db:&Connection,ns:&str,id:i64)->Result<Value,String>{
    db.query_row("SELECT m.id,m.project_id,m.name,m.enabled,m.active_version,m.revision,v.version,v.recipe,v.state,v.candidate_source,v.validation FROM bot_methods m JOIN bot_method_versions v ON v.method_id=m.id WHERE m.namespace=?1 AND m.id=?2 AND m.deleted=0 ORDER BY v.version DESC LIMIT 1",params![ns,id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"project_id":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,"enabled":r.get::<_,bool>(3)?,"active_version":r.get::<_,i64>(4)?,"revision":r.get::<_,i64>(5)?,"version":r.get::<_,i64>(6)?,"recipe":serde_json::from_str::<Value>(&r.get::<_,String>(7)?).unwrap_or(Value::Null),"state":r.get::<_,String>(8)?,"source":r.get::<_,String>(9)?,"validation":serde_json::from_str::<Value>(&r.get::<_,String>(10)?).unwrap_or(Value::Null)}))).optional().map_err(e)?.ok_or("方法不存在".into())
}
pub fn list(app:&Shared,s:&Stamp,q:&std::collections::HashMap<String,String>)->Result<Value,String>{
    let db=app.db();s.check(&db)?;
    if q.contains_key("id")&&q.get("id").and_then(|v|v.parse::<i64>().ok()).is_none_or(|id|id<=0){return Err("方法编号无效".into())}
    if let Some(id)=q.get("id").and_then(|v|v.parse::<i64>().ok()){
        let mut m=one(&db,&s.namespace,id)?;
        let mut st=db.prepare("SELECT version,recipe,digest,state,validation,created FROM bot_method_versions WHERE method_id=?1 ORDER BY version DESC").map_err(e)?;
        m["versions"]=json!(st.query_map([id],|r|Ok(json!({"version":r.get::<_,i64>(0)?,"recipe":serde_json::from_str::<Value>(&r.get::<_,String>(1)?).unwrap_or(Value::Null),"digest":r.get::<_,String>(2)?,"state":r.get::<_,String>(3)?,"validation":serde_json::from_str::<Value>(&r.get::<_,String>(4)?).unwrap_or(Value::Null),"created":r.get::<_,i64>(5)?}))).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?);
        let mut st=db.prepare("SELECT version,run_id,status,created FROM bot_method_uses WHERE namespace=?1 AND method_id=?2 ORDER BY id DESC LIMIT 50").map_err(e)?;
        m["uses"]=json!(st.query_map(params![s.namespace,id],|r|Ok(json!({"version":r.get::<_,i64>(0)?,"run_id":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?}))).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?);
        return Ok(json!({"item":m,"namespace":s.namespace,"epoch":s.epoch}))
    }
    let query=q.get("q").map(String::as_str).unwrap_or("");if query.chars().count()>100{return Err("搜索最多100字".into())}
    let page=q.get("page").and_then(|v|v.parse::<i64>().ok()).unwrap_or(1).max(1);let size=q.get("size").and_then(|v|v.parse::<i64>().ok()).unwrap_or(20).clamp(1,50);
    let total:i64=db.query_row("SELECT count(*) FROM bot_methods WHERE namespace=?1 AND deleted=0 AND (?2='' OR instr(name,?2)>0)",params![s.namespace,query],|r|r.get(0)).map_err(e)?;
    let mut st=db.prepare("SELECT id FROM bot_methods WHERE namespace=?1 AND deleted=0 AND (?2='' OR instr(name,?2)>0) ORDER BY updated DESC,id DESC LIMIT ?3 OFFSET ?4").map_err(e)?;
    let ids=st.query_map(params![s.namespace,query,size,(page-1).saturating_mul(size)],|r|r.get::<_,i64>(0)).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
    let items=ids.into_iter().map(|id|one(&db,&s.namespace,id)).collect::<Result<Vec<_>,_>>()?;
    Ok(json!({"list":items,"total":total,"page":page,"size":size,"namespace":s.namespace,"epoch":s.epoch}))
}
pub async fn mutate(app:&Shared,s:Stamp,b:&Value)->Result<Value,String>{
    let action=b["action"].as_str().unwrap_or("");let id=b["id"].as_i64().unwrap_or(0);
    if action=="validate"{return validate(app,s,b).await}
    let _identity=crate::enterprise::namespace::read_lease().await;let db=app.db();s.check(&db)?;let tx=db.unchecked_transaction().map_err(e)?;let t=store::now();
    let new_id=if action=="create"{
        if b.get("template").is_some_and(|v|v!="builtin:table_report"){return Err("当前仅支持内置表格报告方法".into())}
        let name=b["name"].as_str().unwrap_or("表格报告").trim();if name.is_empty()||name.chars().count()>80{return Err("方法名称需要1至80字".into())}
        let project=b["project_id"].as_str().unwrap_or("");if !project.is_empty(){let exists=if let Some(id)=project.strip_prefix("work:").and_then(|v|v.parse::<i64>().ok()){tx.query_row("SELECT count(*) FROM work_projects WHERE id=?1",[id],|r|r.get::<_,i64>(0)).map_err(e)?>0}else{tx.query_row("SELECT count(*) FROM agent_projects WHERE id=?1",[project],|r|r.get::<_,i64>(0)).map_err(e)?>0};if !exists{return Err("项目不存在".into())}}
        let task=b["task_id"].as_i64().unwrap_or(0);if task>0{let found:i64=tx.query_row("SELECT count(*) FROM bot_pi_runs WHERE namespace=?1 AND task_id=?2 AND status='completed' AND table_ok=1",params![s.namespace,task],|r|r.get(0)).map_err(e)?;if found==0{return Err("只能从当前身份下用内置表格报告脚本成功出过报告的任务保存模板".into())}}
        tx.execute("INSERT INTO bot_methods(namespace,project_id,name,created,updated) VALUES(?1,?2,?3,?4,?4)",params![s.namespace,project,name,t]).map_err(e)?;let id=tx.last_insert_rowid();
        let r=recipe().to_string();tx.execute("INSERT INTO bot_method_versions(method_id,version,recipe,digest,state,candidate_source,created) VALUES(?1,1,?2,?3,'candidate',?4,?5)",params![id,r,super::files::digest(r.as_bytes()),if task>0{format!("task:{task}")}else{"user:template".into()},t]).map_err(e)?;
        tx.execute("INSERT INTO bot_methods_fts(rowid,name,tokens) VALUES(?1,?2,?3)",params![id,name,crate::bot_memory::tokenize(&format!("{name} 表格报告 CSV XLSX table report"))]).map_err(e)?;id
    }else{
        let old=one(&tx,&s.namespace,id)?;if b["revision"]!=old["revision"]{return Err("方法已改变，请刷新".into())}
        match action{
            "publish"=>{if old["validation"]["passed"]!=true||old["recipe"]!=recipe(){return Err("方法必须通过当前版本独立验证后才能启用".into())}tx.execute("UPDATE bot_methods SET enabled=1,active_version=?1,revision=revision+1,updated=?2 WHERE id=?3",params![old["version"].as_i64(),t,id]).map_err(e)?;tx.execute("UPDATE bot_method_versions SET state='verified' WHERE method_id=?1 AND version=?2",params![id,old["version"].as_i64()]).map_err(e)?;},
            "disable"|"delete"=>{tx.execute("UPDATE bot_methods SET enabled=0,deleted=?1,revision=revision+1,updated=?2 WHERE id=?3",params![action=="delete",t,id]).map_err(e)?;},
            "revise"=>{let version=old["version"].as_i64().ok_or("方法版本错误")?+1;let r=recipe().to_string();tx.execute("INSERT INTO bot_method_versions(method_id,version,recipe,digest,state,candidate_source,created) VALUES(?1,?2,?3,?4,'candidate','user:new-version',?5)",params![id,version,r,super::files::digest(r.as_bytes()),t]).map_err(e)?;tx.execute("UPDATE bot_methods SET revision=revision+1,updated=?1 WHERE id=?2",params![t,id]).map_err(e)?;},
            _=>return Err("方法操作无效".into())
        }id
    };
    tx.commit().map_err(e)?;Ok(json!({"id":new_id,"namespace":s.namespace,"epoch":s.epoch}))
}
async fn validate(app:&Shared,s:Stamp,b:&Value)->Result<Value,String>{
    let id=b["id"].as_i64().unwrap_or(0);let old=one(&app.db(),&s.namespace,id)?;if b["revision"]!=old["revision"]{return Err("方法已改变，请刷新".into())}
    let dir=super::runtime::work_root(app)?.join("method-validations").join(super::files::digest(s.namespace.as_bytes())).join(hex::encode(crate::carry::random::<16>()));std::fs::create_dir_all(&dir).map_err(e)?;let dir=dir.canonicalize().map_err(e)?;
    let script=dir.join("table_report.py");let validator=dir.join("validator.py");super::private_write(&script,include_bytes!("table_report.py"))?;super::private_write(&validator,include_bytes!("method_validator.py"))?;
    let mut cmd=tokio::process::Command::new(super::execution::python()?);cmd.args(["-I","-B"]).arg(&validator).arg(&script).arg(&dir).kill_on_drop(true).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    #[cfg(windows)]cmd.creation_flags(0x08000000);
    let mut child=cmd.spawn().map_err(e)?;
    #[cfg(windows)]let _job=super::process_job::Job::attach(&child)?;
    let result=tokio::time::timeout(std::time::Duration::from_secs(90),child.wait_with_output()).await.map_err(|_|"方法验证超时")?.map_err(e)?;
    let mut validation:Value=serde_json::from_slice(&result.stdout).unwrap_or(json!({"passed":false,"error":"验证没有返回有效回执"}));
    if !result.status.success(){validation["passed"]=json!(false)}validation["at"]=json!(store::now());validation["script_sha256"]=recipe()["script_sha256"].clone();validation["validator_sha256"]=recipe()["validator_sha256"].clone();
    super::private_write(&dir.join("result.json"),validation.to_string().as_bytes())?;
    let _identity=crate::enterprise::namespace::read_lease().await;let db=app.db();s.check(&db)?;let tx=db.unchecked_transaction().map_err(e)?;let current=one(&tx,&s.namespace,id)?;if current["revision"]!=old["revision"]{return Err("验证期间方法已改变，请刷新".into())}
    tx.execute("UPDATE bot_method_versions SET validation=?1,state=?2 WHERE method_id=?3 AND version=?4",params![validation.to_string(),if validation["passed"]==true{"verified"}else if old["active_version"]==old["version"]{"paused"}else{"candidate"},id,old["version"].as_i64()]).map_err(e)?;tx.execute("UPDATE bot_methods SET enabled=CASE WHEN ?3 THEN enabled ELSE 0 END,revision=revision+1,updated=?1 WHERE id=?2",params![store::now(),id,validation["passed"]==true||old["active_version"]!=old["version"]]).map_err(e)?;tx.commit().map_err(e)?;
    Ok(json!({"id":id,"validation":validation,"namespace":s.namespace,"epoch":s.epoch}))
}
pub fn select(app:&Shared,s:&Stamp,project:&str,prompt:&str,inputs:&[Value],run:&str)->Result<String,String>{
    if super::execution::python().is_err(){return Ok(String::new())}
    if inputs.len()!=1||!inputs[0]["name"].as_str().is_some_and(|n|{let n=n.to_lowercase();n.ends_with(".csv")||n.ends_with(".xlsx")}){return Ok(String::new())}
    let lower=prompt.to_lowercase();if !["表格","报表","报告","csv","xlsx","table","report"].iter().any(|w|lower.contains(w)){return Ok(String::new())}
    let db=app.db();s.check(&db)?;let keys=json!(crate::bot_memory::project_keys(&db,project)).to_string();
    let mut terms=crate::bot_memory::tokenize(prompt).split_whitespace().filter(|s|s.chars().count()>1).take(24).map(|w|format!("\"{w}\"")).collect::<Vec<_>>();
    // Attachment envelopes and UUIDs may precede the user's actual report request.
    // The input/intent checks above establish this template's type before FTS ranking.
    terms.extend(["表格","报告","table","report"].iter().map(|w|format!("\"{w}\"")));let terms=terms.join(" OR ");
    let mut st=db.prepare("SELECT m.id,v.version,v.recipe FROM bot_methods m JOIN bot_method_versions v ON v.method_id=m.id AND v.version=m.active_version WHERE m.namespace=?1 AND m.enabled=1 AND m.deleted=0 AND v.state='verified' AND json_extract(v.validation,'$.passed')=1 AND (m.project_id='' OR m.project_id IN (SELECT value FROM json_each(?2))) AND m.id IN (SELECT rowid FROM bot_methods_fts WHERE bot_methods_fts MATCH ?3) ORDER BY m.updated DESC LIMIT 3").map_err(e)?;
    let candidates=st.query_map(params![s.namespace,keys,terms],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?))).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
    for (id,version,text) in candidates{if serde_json::from_str::<Value>(&text).ok()!=Some(recipe()){continue}db.execute("INSERT INTO bot_method_uses(namespace,method_id,version,run_id,status,created) VALUES(?1,?2,?3,?4,'unknown',?5)",params![s.namespace,id,version,run,store::now()]).map_err(e)?;return Ok(format!("\n已验证的可复用方法（编号{id}，固定版本{version}；仅在符合当前要求时采用，不能代替批准）：\n{text}"))}Ok(String::new())
}
pub fn finish(app:&Shared,s:&Stamp,run:&str,status:&str)->Result<(),String>{let db=app.db();s.check(&db)?;let tx=db.unchecked_transaction().map_err(e)?;tx.execute("UPDATE bot_method_uses SET status=?1 WHERE namespace=?2 AND run_id=?3",params![status,s.namespace,run]).map_err(e)?;if status=="failed"{
    tx.execute("UPDATE bot_methods SET enabled=0,revision=revision+1 WHERE namespace=?1 AND EXISTS(SELECT 1 FROM bot_method_uses u WHERE u.namespace=?1 AND u.run_id=?2 AND u.method_id=bot_methods.id AND u.version=bot_methods.active_version)",params![s.namespace,run]).map_err(e)?;
    tx.execute("UPDATE bot_method_versions SET state='paused' WHERE EXISTS(SELECT 1 FROM bot_method_uses u WHERE u.namespace=?1 AND u.run_id=?2 AND u.method_id=bot_method_versions.method_id AND u.version=bot_method_versions.version)",params![s.namespace,run]).map_err(e)?;
}tx.commit().map_err(e)}

#[cfg(test)]mod tests{
 use super::*;
 fn app()->(store::TempDir,Shared){let p=std::env::temp_dir().join(format!("nuttle-methods-{}",hex::encode(crate::carry::random::<16>())));(store::TempDir(p.clone()),std::sync::Arc::new(store::open(p).unwrap()))}
 #[tokio::test]async fn verified_method_lifecycle_reuse_failure_pause_and_versions(){
  let (_data,a)=app();let _runtime=store::TempDir(super::super::runtime::work_root(&a).unwrap());let s=super::super::files::stamp(&a).unwrap();
  let id=mutate(&a,s.clone(),&json!({"action":"create","name":"每周表格报告"})).await.unwrap()["id"].as_i64().unwrap();
  let initial=one(&a.db(),&s.namespace,id).unwrap();assert_eq!(initial["enabled"],false);
  assert!(mutate(&a,s.clone(),&json!({"action":"publish","id":id,"revision":1})).await.is_err());
  assert!(mutate(&a,s.clone(),&json!({"action":"revise","id":id,"revision":99})).await.is_err());
  let validated=mutate(&a,s.clone(),&json!({"action":"validate","id":id,"revision":1})).await.unwrap();assert_eq!(validated["validation"]["passed"],true,"{validated}");assert_eq!(validated["validation"]["cases"].as_array().unwrap().len(),5);
  mutate(&a,s.clone(),&json!({"action":"publish","id":id,"revision":2})).await.unwrap();
  let input=vec![json!({"id":"new-current-input","name":"new-business.csv"})];
  let text=select(&a,&s,"","生成表格报告",&input,"proof-run").unwrap();assert!(text.contains("固定版本1"));assert!(!text.contains("new-current-input"));
  let envelope="本次用户上传文件（只允许这些编号）：nuttle-input:12345678901234567890123456789012\n要求：只用内置table_report脚本生成CSV表格报告";assert!(!select(&a,&s,"",envelope,&input,"wrapped-request").unwrap().is_empty());
  assert!(select(&a,&s,"","ordinary chat",&input,"unrelated").unwrap().is_empty());
  assert!(select(&a,&s,"","表格报告",&[],"no-file").unwrap().is_empty());
  finish(&a,&s,"proof-run","unknown").unwrap();assert_eq!(one(&a.db(),&s.namespace,id).unwrap()["enabled"],true);
  finish(&a,&s,"proof-run","failed").unwrap();assert_eq!(one(&a.db(),&s.namespace,id).unwrap()["enabled"],false);
  let old_recipe:String=a.db().query_row("SELECT recipe FROM bot_method_versions WHERE method_id=?1 AND version=1",[id],|r|r.get(0)).unwrap();
  let revision=one(&a.db(),&s.namespace,id).unwrap()["revision"].as_i64().unwrap();mutate(&a,s.clone(),&json!({"action":"revise","id":id,"revision":revision})).await.unwrap();
  let next=one(&a.db(),&s.namespace,id).unwrap();assert_eq!(next["version"],2);assert_eq!(next["state"],"candidate");assert!(mutate(&a,s.clone(),&json!({"action":"publish","id":id,"revision":revision+1})).await.is_err());
  assert_eq!(old_recipe,a.db().query_row::<String,_,_>("SELECT recipe FROM bot_method_versions WHERE method_id=?1 AND version=1",[id],|r|r.get(0)).unwrap());
  mutate(&a,s.clone(),&json!({"action":"validate","id":id,"revision":next["revision"]})).await.unwrap();
  let next=one(&a.db(),&s.namespace,id).unwrap();mutate(&a,s.clone(),&json!({"action":"publish","id":id,"revision":next["revision"]})).await.unwrap();
  finish(&a,&s,"proof-run","failed").unwrap();let current=one(&a.db(),&s.namespace,id).unwrap();assert_eq!(current["enabled"],true,"old version failure must not disable newly published version");assert_eq!(current["active_version"],2);
  a.db().execute("UPDATE bot_method_versions SET state='candidate',validation='{\"passed\":false}' WHERE method_id=?1 AND version=2",[id]).unwrap();assert!(select(&a,&s,"","表格报告",&input,"invalidated-validation").unwrap().is_empty());
 }
 #[tokio::test]async fn methods_reject_other_identity_and_unproven_task(){
  let (_data,a)=app();let s=super::super::files::stamp(&a).unwrap();assert!(mutate(&a,s.clone(),&json!({"action":"create","task_id":999})).await.is_err());
  let id=mutate(&a,s.clone(),&json!({"action":"create"})).await.unwrap()["id"].as_i64().unwrap();assert!(one(&a.db(),"other-identity",id).is_err());
  let invalid=Stamp{namespace:"other-identity".into(),epoch:s.epoch};assert!(mutate(&a,invalid,&json!({"action":"create"})).await.is_err());
  a.db().execute("UPDATE team_namespace_active SET epoch=epoch+1",[]).unwrap();assert!(mutate(&a,s,&json!({"action":"disable","id":id,"revision":1})).await.is_err());
 }
}
