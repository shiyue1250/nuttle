use super::*;
use std::{io::{BufRead,BufReader},process::{Child,Command,Stdio},sync::Arc};
struct Service {child:Child,ready:Value}
impl Service {
    fn start()->Self {
        let mut command=Command::new("node");command.arg(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support/native-projects.mjs")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(windows)] {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
        let mut child=command.spawn().unwrap();let mut line=String::new();BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();let ready:Value=serde_json::from_str(&line).unwrap();eprintln!("ED3B2 fixture: {}",ready["data"]);Self{child,ready}
    }
    fn auth(&self,namespace:&str)->Auth {Auth{base:self.ready["url"].as_str().unwrap().into(),token:self.ready["admin"].as_str().unwrap().into(),user:1,namespace:namespace.into(),scope:None}}
}
impl Drop for Service {fn drop(&mut self){drop(self.child.stdin.take());assert!(self.child.wait().unwrap().success());}}
fn app()->(Shared,store::TempDir) {
    let path=std::env::temp_dir().join(format!("nuttle-project-commands-{}",hex::encode(crate::carry::random::<12>())));eprintln!("ED3B2 isolated app: {}",path.display());(Arc::new(store::open(path.clone()).unwrap()),store::TempDir(path))
}
fn command(team:&Value,key:&str)->Value {json!({"action":"create","team":team,"name":"Durable creation","members":[],"confirm":true,"request_id":key})}
#[test]
fn pending_is_immutable_partitioned_and_blocks_new_ids_until_the_outcome_is_known(){
    let (app,cleanup)=app();let (a,b,team,key)=("a".repeat(64),"b".repeat(64),json!("c".repeat(24)),"d".repeat(64));
    {let db=app.db();let body=command(&team,&key);let (_,first)=remember(&db,&a,1,&body,&key).unwrap();
    let mut changed=body.clone();changed["name"]=json!("Different");assert_eq!(remember(&db,&a,1,&changed,&key).err().unwrap().status,409);
    let key2="e".repeat(64);assert_eq!(remember(&db,&a,1,&command(&team,&key2),&key2).err().unwrap().status,409);
    remember(&db,&b,1,&body,&key).unwrap();let retry=json!({"action":"retry","request_id":key,"confirm":true});assert_eq!(remember(&db,&a,1,&retry,&key).unwrap().1,first);
    db.execute("UPDATE enterprise_project_pending SET payload='{}' WHERE namespace_id=?1",[&a]).unwrap();assert_eq!(remember(&db,&a,1,&retry,&key).err().unwrap().status,500);
    assert!(remember(&db,&b,1,&retry,&key).is_ok());}
    drop((app,cleanup));
}
#[test]
fn conversion_persists_only_collaboration_and_keeps_personal_originals_and_bindings(){
    let(app,cleanup)=app();let ns="a".repeat(64);let team="b".repeat(24);let obj="c".repeat(24);let key="d".repeat(64);
    {let db=app.db();db.execute("INSERT INTO work_projects(name,convos,created,updated) VALUES ('Source',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"bound-private"}]).to_string()]).unwrap();let project=db.last_insert_rowid();
    db.execute("INSERT INTO work_items(project_id,platform,chat_id,kind,title,owner,asker,status,created,updated) VALUES (?1,'wechat-local','bound-private','need','Shared task','me','Customer','raised',1,1)",[project]).unwrap();let item=db.last_insert_rowid();
    db.execute("INSERT INTO work_events(item_id,from_status,to_status,by,platform,kind,ref_id,quote,msg_ts,created) VALUES (?1,NULL,'raised','human','wechat-local','message','private-ref','DO_NOT_SEND_PRIVATE_QUOTE',1,1)",[item]).unwrap();
    db.execute("INSERT INTO team_items(obj_id,item_id,reveals) VALUES (?1,?2,?3)",params![obj,item,json!([{"quotes":[{"text":"DO_NOT_SEND_PRIVATE_QUOTE"}]}]).to_string()]).unwrap();
    let mut shares=serde_json::Map::new();shares.insert(format!("project:{project}"),json!({"team":team,"obj":obj,"members":[1]}));store::set_setting(&db,"team_shares",&Value::Object(shares).to_string()).unwrap();
    db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,owner,sharer,visibility,readable,ver,updated) VALUES (?1,?2,'project','Source',1,1,'participants',1,1,1)",params![team,obj]).unwrap();
    let body=json!({"action":"convert","team":team,"id":obj,"base":1,"source_project":project,"request_id":key,"confirm":true});let (_,payload)=remember(&db,&ns,1,&body,&key).unwrap();
    assert_eq!(payload["source_ref"],format!("project:{project}"));assert!(!payload.to_string().contains("DO_NOT_SEND"));assert!(!payload.to_string().contains("bound-private"));assert!(payload["data"]["items"][0].get("reveals").is_none());
    assert!(crate::team_sources::bound(&db,project,"wechat-local","bound-private").is_ok());assert_eq!(db.query_row("SELECT quote FROM work_events WHERE item_id=?1",[item],|r|r.get::<_,String>(0)).unwrap(),"DO_NOT_SEND_PRIVATE_QUOTE");
    assert!(crate::team::corporate_projection(&db,&team,&obj,project,2).is_err());assert!(crate::team::corporate_projection(&db,&team,&obj,project+100,1).is_err());
    db.execute("UPDATE work_projects SET status='done' WHERE id=?1",[project]).unwrap();assert_eq!(crate::team::corporate_projection(&db,&team,&obj,project,1).unwrap()["status"],"completed");assert_eq!(db.query_row("SELECT status FROM work_projects WHERE id=?1",[project],|r|r.get::<_,String>(0)).unwrap(),"done");
    crate::team::mark_corporate_conversion(&db,&format!("project:{project}"),&team,&obj).unwrap();assert!(crate::team_sources::bound(&db,project,"wechat-local","bound-private").is_ok());}
    drop((app,cleanup));
}
// These positive cases exercise the durable protocol below the authorization gate.
// Only the owned Node fixture accepts its temporary vendor key; desktop verification is unchanged.
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn crash_after_remote_commit_reuses_the_original_id_and_clears_the_durable_payload(){
    let f=Service::start();let (mut app,cleanup)=app();let ns="a".repeat(64);let auth=f.auth(&ns);let key=hex::encode(crate::carry::random::<32>());let body=command(&f.ready["team"],&key);
    let (_,payload)=tokio::task::block_in_place(||remember(&app.db(),&ns,1,&body,&key)).unwrap();
    let committed=projects::request(&auth.base,&auth.token,payload).await.unwrap();
    // Local acknowledgement was lost. Close and reopen the owned SQLite file.
    let path=cleanup.0.clone();tokio::task::block_in_place(||drop(app));app=tokio::task::block_in_place(||Arc::new(store::open(path).unwrap()));
    let retry=json!({"action":"retry","request_id":key,"confirm":true});let (_,original)=tokio::task::block_in_place(||remember(&app.db(),&ns,1,&retry,&key)).unwrap();
    let receipt=send(&app,&auth,&key,&original).await.unwrap();assert_eq!(receipt["id"],committed["id"]);assert_eq!(receipt["already_applied"],true);
    tokio::task::block_in_place(||{let db=app.db();let outcome=inspect(&db,&ns,&key).unwrap();assert_eq!(outcome["state"],"done");assert_eq!(outcome["receipt"]["id"],committed["id"]);assert!(outcome.get("payload").is_none());assert_eq!(inspect(&db,&"b".repeat(64),&key).unwrap()["found"],false);});
    let list=projects::request(&auth.base,&auth.token,json!({"action":"list","team":f.ready["team"]})).await.unwrap();assert_eq!(list["total"],2);
    tokio::task::block_in_place(||{let saved=load(&app.db(),&ns,&key).unwrap().unwrap();assert_eq!(saved.state,"done");assert_eq!(saved.payload,"{}");drop((app,cleanup,f));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn definitive_version_conflict_is_not_rebased_or_resent_and_drops_the_payload(){
    let f=Service::start();let (app,cleanup)=app();let ns="a".repeat(64);let auth=f.auth(&ns);let team=&f.ready["team"];let obj=&f.ready["project"];
    projects::request(&auth.base,&auth.token,json!({"action":"edit","team":team,"id":obj,"base":1,"name":"Concurrent update","confirm":true,"request_id":hex::encode(crate::carry::random::<32>())})).await.unwrap();
    let key=hex::encode(crate::carry::random::<32>());let body=json!({"action":"edit","team":team,"id":obj,"base":1,"name":"Do not overwrite","confirm":true,"request_id":key});
    let (_,payload)=tokio::task::block_in_place(||remember(&app.db(),&ns,1,&body,&key)).unwrap();assert_eq!(send(&app,&auth,&key,&payload).await.unwrap_err().status,409);
    tokio::task::block_in_place(||{let db=app.db();let saved=load(&db,&ns,&key).unwrap().unwrap();assert_eq!(saved.state,"rejected");assert_eq!(saved.payload,"{}");assert!(remember(&db,&ns,1,&json!({"action":"retry"}),&key).is_err());});
    assert_eq!(projects::request(&auth.base,&auth.token,json!({"action":"get","team":team,"id":obj})).await.unwrap()["data"]["name"],"Concurrent update");
    tokio::task::block_in_place(||drop((app,cleanup,f)));
}
