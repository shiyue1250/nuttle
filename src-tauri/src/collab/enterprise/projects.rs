//! Corporate objects use the pinned service, independently of source-device E2E keys.
//! Callers hold the namespace read lease across the network and cache commit.
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use crate::store::Shared;
use super::transport::{self, Failure, Result};

fn bad()->Failure {Failure::at(502,"企业项目响应不正确，已保留原缓存")}
fn db_error(e:impl std::fmt::Display)->Failure {Failure::at(500,e.to_string())}
fn id(v:&Value)->bool {v.as_str().is_some_and(|s|s.len()==24&&s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)))}
fn positive(v:&Value)->bool {v.as_i64().is_some_and(|n|n>0&&n<=9_007_199_254_740_991)}
pub(super) async fn request(base:&str,token:&str,body:Value)->Result<Value> {
    let (status,value)=transport::request(base,reqwest::Method::POST,"/enterprise/v1/projects",Some(token),Some(body),32*1024*1024).await?;
    transport::success(status,value)
}
pub(crate) async fn supported(app:&Shared,base:&str)->Result<bool> {
    supported_contract(app,base,false).await
}
pub(super) async fn commands_supported(app:&Shared,base:&str)->Result<bool> {
    supported_contract(app,base,true).await
}
async fn supported_contract(app:&Shared,base:&str,commands:bool)->Result<bool> {
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?;
    let Some(identity)=identity else{return Ok(false)};
    if identity.endpoint!=base {return Err(Failure::at(409,"企业项目连接已改变，请刷新"))}
    let deployment=super::session::probe(base).await?;
    if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub {
        return Err(Failure::at(409,"企业服务实例或公钥已改变，未读取项目"))
    }
    Ok(deployment["project_authority"]==true&&(!commands||deployment["project_commands_version"]==1))
}
fn clear(app:&Shared,team:&str,object:Option<&str>)->Result<()> {
    tokio::task::block_in_place(||{
        let db=app.db();let tx=db.unchecked_transaction().map_err(db_error)?;
        // Resolve descendants before deleting the root cache row.
        let ids=crate::store::rows(&tx,"SELECT obj_id FROM team_cache WHERE team_id=?1 AND ((?2 IS NULL AND authority='enterprise') OR (?2 IS NOT NULL AND (obj_id=?2 OR parent=?2)))",params![team,object]).map_err(db_error)?;
        let mut ids=ids.iter().filter_map(|r|r["obj_id"].as_str().map(str::to_owned)).collect::<Vec<_>>();
        if let Some(object)=object {if !ids.iter().any(|s|s==object){ids.push(object.to_owned());}}
        let ids=json!(ids).to_string();
        tx.execute("DELETE FROM team_cache WHERE team_id=?1 AND obj_id IN (SELECT value FROM json_each(?2))",params![team,ids]).map_err(db_error)?;
        tx.execute("DELETE FROM team_project_sources WHERE team_id=?1 AND (?2 IS NULL OR object_id IN (SELECT value FROM json_each(?3)))",params![team,object,ids]).map_err(db_error)?;
        let ns=super::namespace::active(&tx).map_err(db_error)?.0;
        tx.execute("UPDATE enterprise_project_pending SET state='rejected',payload='{}',error='项目阅读权限已失效，原操作停止发送' WHERE namespace_id=?1 AND team_id=?2 AND state='pending' AND (?3 IS NULL OR object_id IN (SELECT value FROM json_each(?4)))",params![ns,team,object,ids]).map_err(db_error)?;
        tx.commit().map_err(db_error)
    })
}
fn checked_meta(meta:&Value,team:&str)->Result<()> {
    if !id(&meta["id"])||meta["team"]!=team||meta["authority"]!="enterprise"||!positive(&meta["owner"])||!positive(&meta["sharer"])||!positive(&meta["ver"])
        ||meta["name"].as_str().is_none_or(|s|s.chars().count()>300)||!matches!(meta["state"].as_str(),Some("active"|"handoff"|"unassigned"|"archived"))
        ||meta["updated"].as_i64().is_none_or(|n|n<0)||meta["members"].as_array().is_none_or(|ms|ms.iter().any(|m|!positive(&m["user"])))
        ||!meta["parent"].is_null()&&(!id(&meta["parent"])||meta["parent"]==meta["id"]) {return Err(bad())}
    if let Some(refs)=meta.get("material_refs") {
        let refs=refs.as_array().filter(|r|r.len()<=500).ok_or_else(bad)?;let mut ids=std::collections::HashSet::new();
        for r in refs {if !id(&r["id"])||!ids.insert(r["id"].as_str().unwrap())||!positive(&r["revision"])||!positive(&r["actor"])||!r["active"].is_boolean()||r["updated"].as_i64().is_none_or(|n|n<0){return Err(bad())}}
    }
    Ok(())
}
fn checked_body(response:&Value,team:&str,object:&str)->Result<()> {
    let m=&response["meta"];checked_meta(m,team)?;
    let d=&response["data"];
    if m["id"]!=object||d["authority"]!="enterprise"||!d["items"].is_array()||d["name"]!=m["name"] {return Err(bad())}
    Ok(())
}
fn checked_parent(db:&Connection,team:&str,m:&Value)->Result<()> {
    if let Some(parent)=m["parent"].as_str(){
        let root=db.query_row("SELECT EXISTS(SELECT 1 FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND authority='enterprise' AND parent IS NULL AND data IS NOT NULL)",params![team,parent],|r|r.get::<_,bool>(0)).map_err(db_error)?;
        if !root{return Err(bad())}
    }
    Ok(())
}
fn cache_row(db:&Connection,team:&str,object:&str,response:&Value)->Result<()> {
    checked_body(response,team,object)?;let m=&response["meta"];let d=&response["data"];checked_parent(db,team,m)?;
    let newer=db.query_row("SELECT EXISTS(SELECT 1 FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND authority='enterprise' AND ver>?3)",params![team,object,m["ver"].as_i64()],|r|r.get::<_,bool>(0)).map_err(db_error)?;
    if newer{return Err(Failure::at(409,"项目已有更新缓存，请重新读取"))}
    db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,count,ver,updated,authority,enterprise_meta,parent,material_refs)
        VALUES (?1,?2,'project',?3,?4,?5,?6,'participants',1,?7,?8,?9,?10,'enterprise',?11,?12,?13)
        ON CONFLICT(team_id,obj_id) DO UPDATE SET kind='project',title=excluded.title,data=excluded.data,owner=excluded.owner,sharer=excluded.sharer,
        visibility='participants',readable=1,members=excluded.members,count=excluded.count,ver=excluded.ver,updated=excluded.updated,authority='enterprise',enterprise_meta=excluded.enterprise_meta,
        parent=excluded.parent,base_seq=0,seq=0,ops='[]',material_refs=CASE WHEN ?14 THEN excluded.material_refs ELSE team_cache.material_refs END",
        params![team,object,m["name"].as_str(),d.to_string(),m["owner"].as_i64(),m["sharer"].as_i64(),m["members"].to_string(),m["members"].as_array().unwrap().len() as i64,m["ver"].as_i64(),m["updated"].as_i64(),m.to_string(),m["parent"].as_str(),json!(m["material_refs"].as_array().cloned().unwrap_or_default()).to_string(),m.get("material_refs").is_some()]).map_err(db_error)?;
    Ok(())
}
#[cfg(test)]
fn cache(db:&Connection,team:&str,object:&str,response:&Value)->Result<()> {
    let tx=db.unchecked_transaction().map_err(db_error)?;
    cache_row(&tx,team,object,response)?;
    tx.commit().map_err(db_error)
}
fn checked_graph(list:&[Value],team:&str)->Result<()> {
    let mut ids=std::collections::HashSet::new();
    for m in list{if !ids.insert(m["id"].as_str().unwrap_or("")){return Err(bad())}}
    for m in list {checked_meta(m,team)?;if let Some(parent)=m["parent"].as_str(){
        let root=list.iter().find(|r|r["id"]==parent).ok_or_else(bad)?;
        if !root["parent"].is_null()||root["members"]!=m["members"] {return Err(bad())}
    }}Ok(())
}
async fn listing(app:&Shared,base:&str,token:&str,team:&str)->Result<Vec<Value>> {
    let mut objects=Vec::<Value>::new();let mut total=None;
    for page in 1..=3 {
        let result=request(base,token,json!({"action":"list","team":team,"page":page,"size":200})).await;
        let v=match result {Ok(v)=>v,Err(e)=>{if matches!(e.status,403|404){clear(app,team,None)?;}return Err(e)}};
        let count=v["total"].as_u64().filter(|n|*n<=500).ok_or_else(bad)?;
        if total.is_some_and(|n|n!=count)||v["page"]!=page||v["size"]!=200 {return Err(bad())}total=Some(count);
        let list=v["list"].as_array().ok_or_else(bad)?;
        if list.len()>200 {return Err(bad())}
        for m in list {checked_meta(m,team)?;if objects.iter().any(|v|v["id"]==m["id"]){return Err(bad())}objects.push(m.clone());}
        if objects.len() as u64==count {break}
        if list.is_empty()||objects.len() as u64>count{return Err(bad())}
    }
    if Some(objects.len() as u64)!=total{return Err(bad())}
    checked_graph(&objects,team)?;
    Ok(objects)
}
const REFRESH_BYTES:usize=256*1024*1024;
pub(crate) async fn refresh(app:&Shared,base:&str,token:&str,team:&str)->Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(45),refresh_with_budget(app,base,token,team,REFRESH_BYTES)).await
        .map_err(|_|Failure::at(503,"企业项目刷新超时，请重试"))?
}
async fn refresh_with_budget(app:&Shared,base:&str,token:&str,team:&str,limit:usize)->Result<()> {
    if !id(&json!(team)){return Err(Failure::at(400,"团队编号不正确"))}
    let list=listing(app,base,token,team).await?;
    let mut replies=std::collections::HashMap::new();let mut bytes=0usize;
    for m in &list {
        let object=m["id"].as_str().unwrap();
        let unchanged=tokio::task::block_in_place(||app.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND authority='enterprise' AND ver=?3 AND data IS NOT NULL)",params![team,object,m["ver"].as_i64()],|r|r.get::<_,bool>(0)).map_err(db_error))?;
        if unchanged {continue;}
        let result=request(base,token,json!({"action":"get","team":team,"id":object})).await;
        let v=match result {Ok(v)=>v,Err(e)=>{if matches!(e.status,403|404){clear(app,team,Some(object))?;}return Err(e)}};
        checked_body(&v,team,object)?;
        if v["meta"]!=*m{return Err(Failure::at(409,"项目在刷新期间已改变，请重新读取"))}
        bytes=bytes.saturating_add(v.to_string().len());
        if bytes>limit{return Err(Failure::at(413,"企业项目本轮变更超过本机刷新缓冲上限，已保留原缓存"))}
        replies.insert(object.to_owned(),v);
    }
    let mut recheck=listing(app,base,token,team).await?;
    let mut expected=list.clone();let order=|a:&Value,b:&Value|a["id"].as_str().cmp(&b["id"].as_str());
    recheck.sort_by(order);expected.sort_by(order);
    if recheck!=expected{return Err(Failure::at(409,"项目在刷新期间已改变，请重新读取"))}
    commit_graph(app,team,&list,&replies)
}
fn commit_graph(app:&Shared,team:&str,list:&[Value],replies:&std::collections::HashMap<String,Value>)->Result<()> {
    checked_graph(list,team)?;
    tokio::task::block_in_place(||{
        let db=app.db();let tx=db.unchecked_transaction().map_err(db_error)?;
        for m in list.iter().filter(|m|m["parent"].is_null()).chain(list.iter().filter(|m|!m["parent"].is_null())) {
            let object=m["id"].as_str().unwrap();
            if let Some(v)=replies.get(object){if v["meta"]!=*m{return Err(bad())}cache_row(&tx,team,object,v)?;}
            else {
                checked_parent(&tx,team,m)?;
                let changed=tx.execute("UPDATE team_cache SET title=?4,owner=?5,sharer=?6,members=?7,count=?8,updated=?9,enterprise_meta=?10,parent=?11,readable=1 WHERE team_id=?1 AND obj_id=?2 AND authority='enterprise' AND ver=?3 AND data IS NOT NULL",params![team,object,m["ver"].as_i64(),m["name"].as_str(),m["owner"].as_i64(),m["sharer"].as_i64(),m["members"].to_string(),m["members"].as_array().unwrap().len() as i64,m["updated"].as_i64(),m.to_string(),m["parent"].as_str()]).map_err(db_error)?;
                if changed!=1{return Err(Failure::at(409,"项目缓存已改变，请重新读取"))}
            }
        }
        let objects=list.iter().map(|m|m["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        tx.execute("DELETE FROM team_cache WHERE team_id=?1 AND authority='enterprise' AND obj_id NOT IN (SELECT value FROM json_each(?2))",params![team,json!(objects).to_string()]).map_err(db_error)?;
        tx.execute("DELETE FROM team_project_sources WHERE team_id=?1 AND object_id NOT IN (SELECT value FROM json_each(?2))",params![team,json!(objects).to_string()]).map_err(db_error)?;
        let ns=super::namespace::active(&tx).map_err(db_error)?.0;super::project_commands::retain_objects(&tx,&ns,team,&objects).map_err(db_error)?;
        tx.commit().map_err(db_error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{BufRead,BufReader},process::{Child,Command,Stdio},sync::Arc};
    struct Service {child:Child,ready:Value}
    impl Service {
        fn start()->Self {Self::with_args(&[])}
        fn with_args(args:&[&str])->Self {
            let mut command=Command::new("node");
            command.arg(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support/native-projects.mjs")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
            command.args(args);
            #[cfg(windows)] {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
            let mut child=command.spawn().unwrap();let mut line=String::new();BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
            let ready:Value=serde_json::from_str(&line).unwrap();eprintln!("ED3B1 fixture: {}",ready["data"]);Self{child,ready}
        }
    }
    impl Drop for Service {fn drop(&mut self){drop(self.child.stdin.take());assert!(self.child.wait().unwrap().success());}}
    fn app()->(Shared,crate::store::TempDir) {
        let path=std::env::temp_dir().join(format!("nuttle-project-reader-{}",hex::encode(crate::carry::random::<12>())));
        eprintln!("ED3B1 isolated app: {}",path.display());(Arc::new(crate::store::open(path.clone()).unwrap()),crate::store::TempDir(path))
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn real_service_reads_and_revokes_without_device_keys_or_personal_data_copies() {
        let f=Service::start();let (app,cleanup)=app();let v=&f.ready;
        let (base,team,oid,admin,bob)=(v["url"].as_str().unwrap(),v["team"].as_str().unwrap(),v["project"].as_str().unwrap(),v["admin"].as_str().unwrap(),v["bob"].as_str().unwrap());
        let lease=super::super::namespace::read_lease().await;
        refresh(&app,base,bob,team).await.unwrap();
        tokio::task::block_in_place(||{
            let db=app.db();assert_eq!(db.query_row("SELECT count(*) FROM work_projects",[],|r|r.get::<_,i64>(0)).unwrap(),0);
            assert_eq!(db.query_row("SELECT title FROM team_cache WHERE obj_id=?1",[oid],|r|r.get::<_,String>(0)).unwrap(),"Independent service project");
            db.execute("INSERT INTO team_cache(team_id,obj_id,kind,owner,visibility,ver,updated,title) VALUES (?1,'personal','topic',1,'team',1,1,'Keep personal')",[team]).unwrap();
        });
        request(base,admin,json!({"action":"edit","team":team,"id":oid,"base":1,"name":"Updated by authority","request_id":hex::encode(crate::carry::random::<32>()),"confirm":true})).await.unwrap();
        refresh(&app,base,bob,team).await.unwrap();
        tokio::task::block_in_place(||assert_eq!(app.db().query_row("SELECT title FROM team_cache WHERE obj_id=?1",[oid],|r|r.get::<_,String>(0)).unwrap(),"Updated by authority"));
        request(base,admin,json!({"action":"members","team":team,"id":oid,"base":2,"members":[1],"request_id":hex::encode(crate::carry::random::<32>()),"confirm":true})).await.unwrap();
        refresh(&app,base,bob,team).await.unwrap();
        tokio::task::block_in_place(||{
            let db=app.db();assert_eq!(db.query_row("SELECT count(*) FROM team_cache WHERE authority='enterprise'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
            assert_eq!(db.query_row("SELECT title FROM team_cache WHERE obj_id='personal'",[],|r|r.get::<_,String>(0)).unwrap(),"Keep personal");
        });
        drop(lease);tokio::task::block_in_place(||drop((app,cleanup,f)));
    }
    #[test]
    fn malformed_body_cannot_replace_cached_corporate_project() {
        let (app,cleanup)=app();let team="a".repeat(24);let oid="b".repeat(24);
        let meta=json!({"id":oid,"team":team,"authority":"enterprise","owner":1,"sharer":1,"ver":1,"name":"Original","state":"active","updated":1,"members":[{"user":1}]});
        {let db=app.db();cache(&db,&team,&oid,&json!({"meta":meta,"data":{"authority":"enterprise","name":"Original","items":[]}})).unwrap();
        let result=cache(&db,&team,&oid,&json!({"meta":meta,"data":{"authority":"personal","name":"Wrong","items":[]}}));assert_eq!(result.unwrap_err().status,502);
        assert_eq!(db.query_row("SELECT title FROM team_cache WHERE obj_id=?1",[oid],|r|r.get::<_,String>(0)).unwrap(),"Original");}
        drop((app,cleanup));
    }
    fn response(team:&str,oid:&str,parent:Option<&str>,ver:i64)->Value {
        json!({"meta":{"id":oid,"team":team,"authority":"enterprise","parent":parent,"owner":1,"sharer":1,"ver":ver,"name":"Fixture","state":"active","updated":1,"members":[{"user":1}]},"data":{"authority":"enterprise","name":"Fixture","items":[]}})
    }
    #[test]
    fn material_reference_metadata_rejects_invalid_and_duplicate_associations(){
        let team="a".repeat(24);let project="b".repeat(24);let material="c".repeat(24);let mut r=response(&team,&project,None,1);
        let entry=json!({"id":material,"revision":1,"active":true,"actor":2,"updated":1});r["meta"]["material_refs"]=json!([entry.clone()]);checked_meta(&r["meta"],&team).unwrap();
        for bad_refs in [json!([entry.clone(),entry.clone()]),json!([{"id":material,"revision":0,"active":true,"actor":2,"updated":1}]),json!([{"id":material,"revision":1,"active":"yes","actor":2,"updated":1}])]{r["meta"]["material_refs"]=bad_refs;assert_eq!(checked_meta(&r["meta"],&team).unwrap_err().status,502);}
    }
    #[test]
    fn command_reply_without_refs_preserves_cache_but_explicit_empty_refs_clear_it(){
        let (app,_dir)=app();let db=app.db();let team="a".repeat(24);let project="b".repeat(24);let material="c".repeat(24);
        let refs=json!([{"id":material,"revision":1,"active":true,"actor":2,"updated":1}]);let mut first=response(&team,&project,None,1);first["meta"]["material_refs"]=refs.clone();cache(&db,&team,&project,&first).unwrap();
        cache(&db,&team,&project,&response(&team,&project,None,2)).unwrap();
        let read=||{let text:String=db.query_row("SELECT material_refs FROM team_cache WHERE obj_id=?1",[&project],|r|r.get(0)).unwrap();serde_json::from_str::<Value>(&text).unwrap()};
        assert_eq!(read(),refs);let mut current=response(&team,&project,None,3);current["meta"]["material_refs"]=json!([]);cache(&db,&team,&project,&current).unwrap();assert_eq!(read(),json!([]));
    }
    #[test]
    fn hierarchy_rejects_missing_root_self_cycles_second_level_and_cross_team(){
        let (t,a,b,c)=("a".repeat(24),"b".repeat(24),"c".repeat(24),"d".repeat(24));
        let root=response(&t,&a,None,1)["meta"].clone();let child=response(&t,&b,Some(&a),1)["meta"].clone();
        checked_graph(&[root.clone(),child.clone()],&t).unwrap();
        for rows in [vec![child.clone()],vec![root.clone(),response(&t,&b,Some(&b),1)["meta"].clone()],vec![response(&t,&a,Some(&b),1)["meta"].clone(),child.clone()],vec![root.clone(),child.clone(),response(&t,&c,Some(&b),1)["meta"].clone()],vec![root.clone(),response(&c,&b,Some(&a),1)["meta"].clone()],vec![root.clone(),root.clone()]]{
            assert_eq!(checked_graph(&rows,&t).unwrap_err().status,502);
        }
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn graph_commit_rolls_back_all_bodies_and_keeps_newer_versions(){
        let(app,cleanup)=app();let(t,a,b)=("a".repeat(24),"b".repeat(24),"c".repeat(24));
        let root=response(&t,&a,None,1);let child=response(&t,&b,Some(&a),1);
        let list=vec![root["meta"].clone(),child["meta"].clone()];let mut replies=std::collections::HashMap::from([(a.clone(),root.clone()),(b.clone(),child.clone())]);
        let mut broken=child.clone();broken["data"]["authority"]=json!("personal");replies.insert(b.clone(),broken);
        assert_eq!(commit_graph(&app,&t,&list,&replies).unwrap_err().status,502);
        assert_eq!(app.db().query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        replies.insert(b.clone(),child);commit_graph(&app,&t,&list,&replies).unwrap();
        {let db=app.db();cache(&db,&t,&a,&response(&t,&a,None,3)).unwrap();}
        assert_eq!(commit_graph(&app,&t,&list,&replies).unwrap_err().status,409);
        assert_eq!(app.db().query_row("SELECT ver FROM team_cache WHERE obj_id=?1",[&a],|r|r.get::<_,i64>(0)).unwrap(),3);
        tokio::task::block_in_place(||drop((app,cleanup)));
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn unchanged_body_refreshes_acl_metadata_and_root_loss_clears_descendant_bindings(){
        let(app,cleanup)=app();let(t,a,b)=("a".repeat(24),"b".repeat(24),"c".repeat(24));
        let root=response(&t,&a,None,1);let child=response(&t,&b,Some(&a),1);
        let mut list=vec![root["meta"].clone(),child["meta"].clone()];let replies=std::collections::HashMap::from([(a.clone(),root),(b.clone(),child)]);
        commit_graph(&app,&t,&list,&replies).unwrap();
        for m in &mut list {m["members"][0]["writable"]=json!(0);}
        commit_graph(&app,&t,&list,&std::collections::HashMap::new()).unwrap();
        {let db=app.db();let meta:String=db.query_row("SELECT enterprise_meta FROM team_cache WHERE obj_id=?1",[&b],|r|r.get(0)).unwrap();assert_eq!(serde_json::from_str::<Value>(&meta).unwrap()["members"][0]["writable"],0);
            db.execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,enabled,created,updated) VALUES (1,?1,?2,'wechat-local','fixture','Fixture',?3,1,1,1)",params![t,b,"d".repeat(64)]).unwrap();}
        clear(&app,&t,Some(&a)).unwrap();
        {let db=app.db();assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),0);assert_eq!(db.query_row("SELECT COUNT(*) FROM team_project_sources",[],|r|r.get::<_,i64>(0)).unwrap(),0);}
        tokio::task::block_in_place(||drop((app,cleanup)));
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn real_service_conversion_reads_root_parts_and_child_reference_without_personal_copies(){
        let f=Service::with_args(&["--hierarchy"]);let(app,cleanup)=app();let v=&f.ready;
        let(base,team,root,child)=(v["url"].as_str().unwrap(),v["team"].as_str().unwrap(),v["hierarchy"]["root"].as_str().unwrap(),v["hierarchy"]["child"].as_str().unwrap());
        let lease=super::super::namespace::read_lease().await;
        refresh(&app,base,v["bob"].as_str().unwrap(),team).await.unwrap();
        tokio::task::block_in_place(||{
            let db=app.db();crate::store::set_setting(&db,"teams",&json!({"me":2,"teams":[{"id":team,"name":"Fixture","members":[{"user":1,"nick":"Lead"},{"user":2,"nick":"Bob"}]}]}).to_string()).unwrap();
            let view=crate::team::view(&db);let projects=view["teams"][0]["projects"].as_array().unwrap();assert_eq!(projects.len(),2);assert!(!projects.iter().any(|p|p["obj"]==child));assert_eq!(projects.iter().find(|p|p["obj"]==root).unwrap()["parts"][0]["obj"],child);
            let r=crate::team::object(&db,team,root).unwrap();assert_eq!(r["data"]["items"].as_array().unwrap().len(),2);assert!(r["data"]["items"].as_array().unwrap().iter().any(|i|i["obj"]==child&&i["id"]==7&&i["part_owner"]==2));
            let p=crate::team::object(&db,team,child).unwrap();assert_eq!(p["meta"]["root_owner"],1);assert_eq!(p["meta"]["root_obj"],root);assert_eq!(p["data"]["items"].as_array().unwrap().len(),1);
            let reference=super::super::namespace::reference(&db,team,child).unwrap();assert_eq!(p["data"]["items"][0]["team_project"],reference);
            // This protocol fixture has no factory-verified desktop identity.
            assert!(crate::team::hand_back_request(&db,&reference,7,"Child deliverable",&[],"","Fixture AI","fixture-ai").unwrap_err().contains("团队身份尚未恢复"));
            assert_eq!(db.query_row("SELECT COUNT(*) FROM approvals",[],|r|r.get::<_,i64>(0)).unwrap(),0);
            assert_eq!(db.query_row("SELECT COUNT(*) FROM work_projects",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        });
        request(base,v["admin"].as_str().unwrap(),json!({"action":"assign","team":team,"id":child,"base":2,"item":7,"user":2,"request_id":hex::encode(crate::carry::random::<32>()),"confirm":true})).await.unwrap();
        refresh(&app,base,v["bob"].as_str().unwrap(),team).await.unwrap();
        assert_eq!(app.db().query_row("SELECT ver FROM team_cache WHERE obj_id=?1",[child],|r|r.get::<_,i64>(0)).unwrap(),3);
        drop(lease);tokio::task::block_in_place(||drop((app,cleanup,f)));
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn real_http_bad_child_and_changed_second_listing_preserve_the_whole_old_graph(){
        for mode in ["--bad-child-body","--change-list"]{
            let f=Service::with_args(&["--hierarchy",mode]);let(app,cleanup)=app();let v=&f.ready;let team=v["team"].as_str().unwrap();
            {let db=app.db();cache(&db,team,&"f".repeat(24),&response(team,&"f".repeat(24),None,1)).unwrap();}
            let lease=super::super::namespace::read_lease().await;
            let result=refresh(&app,v["url"].as_str().unwrap(),v["bob"].as_str().unwrap(),team).await;
            assert_eq!(result.unwrap_err().status,if mode=="--bad-child-body"{502}else{409});
            assert_eq!(app.db().query_row("SELECT COUNT(*) FROM team_cache WHERE authority='enterprise'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
            drop(lease);tokio::task::block_in_place(||drop((app,cleanup,f)));
        }
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn actual_response_byte_budget_fails_before_any_cache_commit(){
        let f=Service::start();let(app,cleanup)=app();let v=&f.ready;
        let lease=super::super::namespace::read_lease().await;
        assert_eq!(refresh_with_budget(&app,v["url"].as_str().unwrap(),v["bob"].as_str().unwrap(),v["team"].as_str().unwrap(),1).await.unwrap_err().status,413);
        assert_eq!(app.db().query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        drop(lease);tokio::task::block_in_place(||drop((app,cleanup,f)));
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn confirmed_root_loss_also_clears_preconversion_projection_but_keeps_unrelated_personal_cache(){
        let(app,cleanup)=app();let(t,a,b,c)=("a".repeat(24),"b".repeat(24),"c".repeat(24),"d".repeat(24));
        {let db=app.db();cache(&db,&t,&a,&response(&t,&a,None,1)).unwrap();cache(&db,&t,&b,&response(&t,&b,Some(&a),1)).unwrap();cache(&db,&t,&c,&response(&t,&c,None,1)).unwrap();db.execute("UPDATE team_cache SET authority='personal',data=json_remove(data,'$.authority')",[]).unwrap();}
        clear(&app,&t,Some(&a)).unwrap();
        {let db=app.db();assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),1);assert_eq!(db.query_row("SELECT obj_id FROM team_cache",[],|r|r.get::<_,String>(0)).unwrap(),c);}
        tokio::task::block_in_place(||drop((app,cleanup)));
    }
}
