use super::*;
// 测试用的切换与引用拼接（从 namespace.rs 挪进来；其他模块的测试经 namespace::switch / reference 用）
pub(crate) fn reference(db:&Connection,team:&str,object:&str)->Result<String,String> {
    let (scope,_)=active(db)?;Ok(format!("{scope}/{team}/{object}"))
}
/// Called under a namespace write lease and an existing blocking DB section. The legacy
/// tables are the materialized current namespace; their inactive copies stay unreachable
/// through those tables. No network operation or credential access occurs in this transaction.
pub(crate) fn switch(db:&Connection,target:&Target,lease:&WriteLease)->Result<i64,String> {
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let epoch=switch_in(&tx,target,lease)?;
    tx.commit().map_err(|e|e.to_string())?;Ok(epoch)
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn corporate_bindings_are_banked_without_switch_side_effects_and_old_archives_are_empty(){
 let lease=write_lease().await;tokio::task::block_in_place(||{
  let db=memory();let a=Target::public("https://source-a.example",1).unwrap();let b=Target::public("https://source-b.example",2).unwrap();switch(&db,&a,&lease).unwrap();
  db.execute("INSERT INTO team_project_sources(id,owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (1,1,'team','object','wechat-local','chat','A','provider',1,1)",[]).unwrap();
  db.execute("INSERT INTO team_source_local(id,team_id,object_id,project_id,platform,chat_id,owner,version,since,state,own_pub,key_wrap,provider_id) VALUES ('grant','team','object',-1,'wechat-local','chat',1,1,0,'active','pub','{}','provider')",[]).unwrap();
  switch(&db,&b,&lease).unwrap();assert_eq!(db.query_row("SELECT count(*) FROM team_project_sources",[],|r|r.get::<_,i64>(0)).unwrap(),0);
  db.execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (2,'team','object','wechat-local','chat','B','provider',1,1)",[]).unwrap();
  switch(&db,&a,&lease).unwrap();assert_eq!(db.query_row("SELECT name FROM team_project_sources",[],|r|r.get::<_,String>(0)).unwrap(),"A");assert_eq!(db.query_row("SELECT state,binding_lost FROM team_source_local",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).unwrap(),("active".into(),0));
  db.execute("DELETE FROM team_namespace_rows WHERE namespace_id=?1 AND table_name='team_project_sources'",[&b.id]).unwrap();db.execute("DELETE FROM team_namespace_tables WHERE namespace_id=?1 AND table_name='team_project_sources'",[&b.id]).unwrap();
  switch(&db,&b,&lease).unwrap();assert_eq!(db.query_row("SELECT count(*) FROM team_project_sources",[],|r|r.get::<_,i64>(0)).unwrap(),0);
 });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn corporate_cache_fields_are_isolated_and_old_archives_restore_personal_defaults(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();let a=Target::public("https://a.example",1).unwrap();let b=Target::public("https://b.example",2).unwrap();
        switch(&db,&a,&lease).unwrap();
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,owner,visibility,ver,updated,authority,enterprise_meta) VALUES ('t','corp','project',1,'participants',1,1,'enterprise','{\"state\":\"handoff\"}')",[]).unwrap();
        switch(&db,&b,&lease).unwrap();assert_eq!(db.query_row("SELECT count(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,owner,visibility,ver,updated) VALUES ('t','legacy','project',2,'participants',1,1)",[]).unwrap();
        switch(&db,&a,&lease).unwrap();assert_eq!(db.query_row("SELECT authority FROM team_cache WHERE obj_id='corp'",[],|r|r.get::<_,String>(0)).unwrap(),"enterprise");
        db.execute("UPDATE team_namespace_tables SET columns_json=(SELECT json_group_array(value) FROM json_each(columns_json) WHERE value NOT IN ('authority','enterprise_meta')) WHERE namespace_id=?1 AND table_name='team_cache'",[&b.id]).unwrap();
        db.execute("UPDATE team_namespace_rows SET row_json=json_remove(row_json,'$.authority','$.enterprise_meta') WHERE namespace_id=?1 AND table_name='team_cache'",[&b.id]).unwrap();
        switch(&db,&b,&lease).unwrap();assert_eq!(db.query_row("SELECT authority,enterprise_meta FROM team_cache WHERE obj_id='legacy'",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).unwrap(),("personal".into(),"{}".into()));
        assert_eq!(db.query_row("SELECT count(*) FROM team_cache WHERE obj_id='corp'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    });
}

#[test]
fn page_stamps_validate_shape_epoch_and_exact_active_generation(){
    let db=memory();let(ns,epoch)=active(&db).unwrap();
    assert!(Stamp::parse(&ns,&epoch.to_string()).unwrap().check(&db).is_ok());
    assert!(Stamp::parse(&ns,&(epoch+1).to_string()).unwrap().check(&db).is_err());
    for value in ["","-1","+1","1.0","9007199254740992"]{assert!(Stamp::parse(&ns,value).is_err(),"{value}");}
    assert!(Stamp::parse(&"A".repeat(64),"0").is_err());assert!(Stamp::parse("","0").is_err());
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn explicit_public_selection_recovers_legacy_from_enterprise_without_merging_its_bank(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let(packet,_,_)=seed(&db,"Legacy");
        let mut enterprise=Target::public("https://corp.example",9).unwrap();enterprise.kind="enterprise";
        switch(&db,&enterprise,&lease).unwrap();seed(&db,"Enterprise");let before=active(&db).unwrap();
        let target=Target::public("https://nuttle.dev",1).unwrap();
        let tx=db.unchecked_transaction().unwrap();reconcile_public_in(&tx,&target,&lease).unwrap();tx.commit().unwrap();assert_eq!(active(&db).unwrap(),before);
        let tx=db.unchecked_transaction().unwrap();select_public_in(&tx,&target,&lease).unwrap();tx.commit().unwrap();
        assert_eq!(text(&db,"SELECT title FROM team_cache"),"Legacy");assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);
        switch(&db,&enterprise,&lease).unwrap();assert_eq!(text(&db,"SELECT title FROM team_cache"),"Enterprise");
    });
}
use crate::{carry,store};
const KEY:[u8;32]=[29;32];
fn memory()->Connection {let db=Connection::open_in_memory().unwrap();store::init_schema(&db).unwrap();db}
fn personal(db:&Connection){
    db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (1,'Personal project',?1,1,1)",[json!([{"platform":"wechat-bot","chat_id":"fixture-chat"}]).to_string()]).unwrap();
    db.execute("INSERT INTO approvals(action,payload,created) VALUES ('visit','{}',1)",[]).unwrap();
    store::set_setting(db,"asr_local_model","sensevoice").unwrap();
}
fn seed(db:&Connection,label:&str)->(String,String,i64){
    let (team,obj,grant)=("a".repeat(24),"b".repeat(24),"c".repeat(24));
    for (key,value) in [("teams",json!({"me":1,"teams":[{"id":team,"name":label}]})),("team_shares",json!({"project:1":{"team":team,"obj":obj}})),("team_devs",json!({"fixture":label})),("team_notes",json!({"note":label}))]{store::set_setting(db,key,&value.to_string()).unwrap();}
    db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,visibility,readable,ver,updated) VALUES (?1,?2,'project',?3,?4,1,'participants',1,1,1)",params![team,obj,label,json!({"private":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_items(obj_id,item_id,hand_back) VALUES (?1,1,?2)",params![obj,label]).unwrap();
    crate::team_sources::install_local(db,&json!({"id":grant,"team_id":team,"object_id":obj,"project_id":1,"platform":"wechat-bot","chat_id":"fixture-chat","owner":1,"version":1,"since":0,"state":"active","own_pub":"fixture-public","key_wrap":{"from":"fixture","box":"sealed-key"}})).unwrap();
    db.execute("UPDATE team_source_local SET scan_cursor=17,acked_cursor=11,media_cursor=13 WHERE id=?1",[&grant]).unwrap();
    let cipher=carry::pack(&KEY,&json!({"text":label,"nonce_binding":"immutable fixture"})).unwrap();
    let packet=json!({"team":team,"obj":obj,"id":grant,"messages":[{"ct":cipher}]}).to_string();
    db.execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES (?1,1,?2,?3,17,1)",params![grant,"f".repeat(64),packet]).unwrap();
    db.execute("INSERT INTO team_source_intents(user_id,team_id,object_id,source,project_id,platform,chat_id,request,key_wrap,own_pub,created) VALUES (1,?1,?2,?3,1,'wechat-bot','fixture-chat',?4,'{}','fixture',1)",params![team,obj,"f".repeat(64),json!({"meta_ct":cipher}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_watch(user_id,team_id,object_id) VALUES (1,?1,?2)",params![team,obj]).unwrap();
    db.execute("INSERT INTO team_source_received(user_id,id,team_id,object_id,version,grant_json,meta_json,checked) VALUES (1,?1,?2,?3,1,'{}',?4,1)",params![grant,team,obj,json!({"name":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_message_cache VALUES (1,?1,1,1,?2,100,?3)",params![grant,"e".repeat(64),json!({"text":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_media_upload(owner,grant_id,version,entity_id,message_id,kind,object_id,manifest,state,created) VALUES (1,?1,1,'fixture-entity',?2,'files',?3,?4,'queued',1)",params![grant,"e".repeat(64),"d".repeat(64),json!({"meta_ct":cipher}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_media_parts(grant_id,version,object_id,part,digest,bytes,ct) VALUES (?1,1,?2,0,'fixture-digest',?3,?4)",params![grant,"d".repeat(64),cipher.len() as i64,cipher]).unwrap();
    db.execute("INSERT INTO approvals(action,payload,created) VALUES ('team_hand_back',?1,1)",[json!({"team":team,"obj":obj,"summary":label}).to_string()]).unwrap();
    (packet,cipher,db.last_insert_rowid())
}
fn text(db:&Connection,sql:&str)->String {db.query_row(sql,[],|r|Ok(match r.get_ref(0)?{
    rusqlite::types::ValueRef::Text(value)=>String::from_utf8_lossy(value).into_owned(),
    rusqlite::types::ValueRef::Integer(value)=>value.to_string(),_=>panic!("unexpected fixture column type"),
})).unwrap()}
fn count(db:&Connection,table:&str)->i64 {db.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get(0)).unwrap()}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn same_ids_in_distinct_endpoint_and_user_namespaces_restore_exact_packets_and_restart(){
    let path=std::env::temp_dir().join(format!("nuttle-namespace-{}",hex::encode(carry::random::<12>())));std::fs::create_dir(&path).unwrap();
    let cleanup=store::TempDir(path.clone());let mut app=store::open(path.clone()).unwrap();
    let lease=write_lease().await;let (a,b,c)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap(),Target::public("https://a.example",2).unwrap());
    let (packet,cipher,approval)=tokio::task::block_in_place(||{
        let db=app.db();personal(&db);switch(&db,&a,&lease).unwrap();let original=seed(&db,"Private A");
        switch(&db,&b,&lease).unwrap();assert_eq!(count(&db,"team_cache"),0);assert_eq!(count(&db,"team_source_outbox"),0);seed(&db,"Private B");
        switch(&db,&c,&lease).unwrap();assert_eq!(count(&db,"team_cache"),0);seed(&db,"Other user");
        switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT title FROM team_cache"),"Private A");original
    });
    drop(app);app=store::open(path.clone()).unwrap();
    tokio::task::block_in_place(||{
        let db=app.db();assert_eq!(active(&db).unwrap().0,a.id());assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);assert_eq!(text(&db,"SELECT ct FROM team_source_media_parts"),cipher);
        assert_eq!(db.query_row("SELECT id FROM approvals WHERE action='team_hand_back'",[],|r|r.get::<_,i64>(0)).unwrap(),approval);
        let clear:Value=serde_json::from_slice(&carry::unpack(&KEY,&cipher).unwrap()).unwrap();assert_eq!(clear["text"],"Private A");
        assert_eq!(text(&db,"SELECT scan_cursor||':'||acked_cursor||':'||media_cursor FROM team_source_local"),"17:11:13");
        assert_eq!(store::setting(&db,"asr_local_model",""),"sensevoice");assert_eq!(count(&db,"work_projects"),1);assert_eq!(db.query_row("SELECT COUNT(*) FROM approvals WHERE action='visit'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        for _ in 0..3{switch(&db,&b,&lease).unwrap();assert_eq!(text(&db,"SELECT title FROM team_cache"),"Private B");switch(&db,&c,&lease).unwrap();assert_eq!(text(&db,"SELECT title FROM team_cache"),"Other user");switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);}
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_namespace_rows WHERE namespace_id=?1",[a.id()],|r|r.get::<_,i64>(0)).unwrap(),0);
    });drop(app);drop(lease);drop(cleanup);assert!(!path.exists());eprintln!("ED2A removed: {}",path.display());
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn inactive_unbind_and_rebind_stays_paused_and_clears_only_its_cipher_queue(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        switch(&db,&a,&lease).unwrap();seed(&db,"A");switch(&db,&b,&lease).unwrap();seed(&db,"B");
        db.execute("UPDATE work_projects SET convos='[]' WHERE id=1",[]).unwrap();
        db.execute("UPDATE work_projects SET convos=?1 WHERE id=1",[json!([{"platform":"wechat-bot","chat_id":"fixture-chat"}]).to_string()]).unwrap();
        switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT state||':'||binding_lost||':'||pending_state FROM team_source_local"),"paused:1:paused");
        for t in ["team_source_outbox","team_source_media_upload","team_source_media_parts"]{assert_eq!(count(&db,t),0,"{t}");}
        assert_eq!(text(&db,"SELECT binding_lost FROM team_source_intents"),"1");
        assert!(crate::team_sources::prepare_batch(&db,&"c".repeat(24),1,&KEY).is_err());
        assert_eq!(text(&db,"SELECT title FROM team_cache"),"A");assert_eq!(count(&db,"team_source_message_cache"),1,"pausing is not history revocation");
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn inactive_deleted_project_reused_at_the_same_id_does_not_revive_source(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        switch(&db,&a,&lease).unwrap();seed(&db,"A");switch(&db,&b,&lease).unwrap();
        db.execute("DELETE FROM work_projects WHERE id=1",[]).unwrap();
        db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (1,'reused',?1,2,2)",[json!([{"platform":"wechat-bot","chat_id":"fixture-chat"}]).to_string()]).unwrap();
        switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT state||':'||binding_lost FROM team_source_local"),"paused:1");assert_eq!(count(&db,"team_source_outbox"),0);assert_eq!(count(&db,"team_source_media_parts"),0);
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn late_native_provider_identification_and_message_deletion_rewind_inactive_cursors(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        switch(&db,&a,&lease).unwrap();seed(&db,"A");
        db.execute("UPDATE team_source_local SET platform='wechat-local',chat_id='native-fixture',provider_id=?1",["9".repeat(64)]).unwrap();
        db.execute("UPDATE team_source_local SET scan_cursor=100,acked_cursor=100,media_cursor=100",[]).unwrap();
        switch(&db,&b,&lease).unwrap();
        db.execute("INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen) VALUES ('wechat-local','message','native-fixture-message','fixture',?1,1,1)",[json!({"chat_id":"native-fixture","create_time":1}).to_string()]).unwrap();
        db.execute("INSERT INTO wechat_message_refs(chat_id,entity_id,ts,locator) VALUES ('native-fixture','native-fixture-message',1,'{}')",[]).unwrap();
        db.execute("UPDATE wechat_message_refs SET provider_id=?1",["9".repeat(64)]).unwrap();
        switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT scan_cursor||':'||acked_cursor||':'||media_cursor FROM team_source_local"),"0:0:0");
        db.execute("UPDATE team_source_local SET scan_cursor=100,acked_cursor=100,media_cursor=100",[]).unwrap();switch(&db,&b,&lease).unwrap();
        db.execute("DELETE FROM entities WHERE id='native-fixture-message'",[]).unwrap();switch(&db,&a,&lease).unwrap();
        assert_eq!(text(&db,"SELECT scan_cursor||':'||acked_cursor||':'||media_cursor FROM team_source_local"),"0:0:0");
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn inactive_revoked_sources_keep_their_terminal_state_after_unbind_or_project_delete(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        for delete in [false,true] {
            let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
            switch(&db,&a,&lease).unwrap();seed(&db,"A");
            db.execute("UPDATE team_source_local SET state='revoked',pending_state=NULL,last_error='撤销记录'",[]).unwrap();
            switch(&db,&b,&lease).unwrap();
            if delete {db.execute("DELETE FROM work_projects WHERE id=1",[]).unwrap();}
            else {db.execute("UPDATE work_projects SET convos='[]' WHERE id=1",[]).unwrap();}
            switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT state||':'||COALESCE(pending_state,'none')||':'||last_error FROM team_source_local"),"revoked:none:撤销记录");
            assert_eq!(text(&db,"SELECT binding_lost FROM team_source_local"),"1");assert_eq!(count(&db,"team_source_outbox"),0);
            assert!(crate::team_sources::prepare_batch(&db,&"c".repeat(24),1,&KEY).is_err());
        }
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn newer_default_columns_and_failed_restore_preserve_the_original_atomic_bank(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        switch(&db,&a,&lease).unwrap();let (packet,_,_)=seed(&db,"A");switch(&db,&b,&lease).unwrap();seed(&db,"B");let old=active(&db).unwrap();
        db.execute("ALTER TABLE team_cache ADD COLUMN future_default INTEGER NOT NULL DEFAULT 9",[]).unwrap();
        db.execute_batch("CREATE TRIGGER fail_namespace_restore BEFORE INSERT ON team_cache WHEN NEW.title='A' BEGIN SELECT RAISE(ABORT,'fixture failed restore'); END;").unwrap();
        assert!(switch(&db,&a,&lease).is_err());assert_eq!(active(&db).unwrap(),old);assert_eq!(text(&db,"SELECT title FROM team_cache"),"B");
        assert_eq!(db.query_row("SELECT json_extract(row_json,'$.payload') FROM team_namespace_rows WHERE namespace_id=?1 AND table_name='team_source_outbox'",[a.id()],|r|r.get::<_,String>(0)).unwrap(),packet);
        db.execute("DROP TRIGGER fail_namespace_restore",[]).unwrap();switch(&db,&a,&lease).unwrap();assert_eq!(text(&db,"SELECT future_default FROM team_cache"),"9");assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn unknown_or_orphaned_archives_fail_without_changing_either_identity(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);let (a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        switch(&db,&a,&lease).unwrap();let (packet,_,_)=seed(&db,"A");switch(&db,&b,&lease).unwrap();seed(&db,"B");let before=active(&db).unwrap();
        db.execute("INSERT INTO team_namespace_rows VALUES (?1,'future_table','1','{}')",[a.id()]).unwrap();
        assert!(switch(&db,&a,&lease).is_err());assert_eq!(active(&db).unwrap(),before);assert_eq!(text(&db,"SELECT title FROM team_cache"),"B");
        db.execute("DELETE FROM team_namespace_rows WHERE table_name='future_table'",[]).unwrap();
        db.execute("DELETE FROM team_namespace_tables WHERE namespace_id=?1 AND table_name='team_source_outbox'",[a.id()]).unwrap();
        assert!(switch(&db,&a,&lease).is_err());assert_eq!(active(&db).unwrap(),before);
        assert_eq!(db.query_row("SELECT json_extract(row_json,'$.payload') FROM team_namespace_rows WHERE namespace_id=?1 AND table_name='team_source_outbox'",[a.id()],|r|r.get::<_,String>(0)).unwrap(),packet);
        db.execute("INSERT INTO team_namespace_rows VALUES (?1,'team_cache','999','{}')",[b.id()]).unwrap();
        assert!(switch(&db,&a,&lease).is_err());assert_eq!(active(&db).unwrap(),before);assert_eq!(text(&db,"SELECT title FROM team_cache"),"B");
    });
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn verified_official_identity_adopts_active_or_inactive_legacy_without_reencrypting(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        for inactive in [false,true] {
            let db=memory();personal(&db);let(packet,cipher,approval)=seed(&db,"Legacy");
            if inactive{switch(&db,&Target::signed_out(),&lease).unwrap();}
            let target=Target::public("https://nuttle.dev",1).unwrap();let tx=db.unchecked_transaction().unwrap();reconcile_public_in(&tx,&target,&lease).unwrap();tx.commit().unwrap();
            assert_eq!(active(&db).unwrap().0,target.id());assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);assert_eq!(text(&db,"SELECT ct FROM team_source_media_parts"),cipher);
            assert_eq!(text(&db,"SELECT scan_cursor||':'||acked_cursor||':'||media_cursor FROM team_source_local"),"17:11:13");
            let payload=crate::platforms::approval(&db,approval).unwrap()["payload"].clone();assert_eq!(payload["namespace"],target.id());approval_scope(&db,&payload).unwrap();
            assert_eq!(db.query_row("SELECT user_id FROM team_namespaces WHERE id=?1",[LEGACY],|r|r.get::<_,i64>(0)).unwrap(),1);
            assert_eq!(text(&db,"SELECT title FROM team_cache"),"Legacy");assert_eq!(store::setting(&db,"asr_local_model",""),"sensevoice");
        }
    });
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn wrong_endpoint_or_user_quarantines_legacy_but_correct_later_login_can_recover_it(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        for wrong in [Target::public("https://other.example",1).unwrap(),Target::public("https://nuttle.dev",2).unwrap()] {
            let db=memory();personal(&db);let(packet,_,_)=seed(&db,"Legacy");
            let tx=db.unchecked_transaction().unwrap();reconcile_public_in(&tx,&wrong,&lease).unwrap();tx.commit().unwrap();assert_eq!(count(&db,"team_cache"),0);
            assert_eq!(db.query_row("SELECT user_id FROM team_namespaces WHERE id=?1",[LEGACY],|r|r.get::<_,i64>(0)).unwrap(),0);
            let correct=Target::public("https://nuttle.dev",1).unwrap();let tx=db.unchecked_transaction().unwrap();reconcile_public_in(&tx,&correct,&lease).unwrap();tx.commit().unwrap();
            assert_eq!(text(&db,"SELECT payload FROM team_source_outbox"),packet);assert_eq!(text(&db,"SELECT title FROM team_cache"),"Legacy");
        }
    });
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn already_initialized_target_is_not_merged_with_unclaimed_legacy(){
    let lease=write_lease().await;tokio::task::block_in_place(||{
        let db=memory();personal(&db);seed(&db,"Legacy");let target=Target::public("https://nuttle.dev",1).unwrap();
        switch(&db,&target,&lease).unwrap();seed(&db,"Existing target");let before=active(&db).unwrap();
        let tx=db.unchecked_transaction().unwrap();reconcile_public_in(&tx,&target,&lease).unwrap();tx.commit().unwrap();
        assert_eq!(active(&db).unwrap(),before);assert_eq!(text(&db,"SELECT title FROM team_cache"),"Existing target");
        assert_eq!(db.query_row("SELECT user_id FROM team_namespaces WHERE id=?1",[LEGACY],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(db.query_row("SELECT json_extract(row_json,'$.title') FROM team_namespace_rows WHERE namespace_id=?1 AND table_name='team_cache'",[LEGACY],|r|r.get::<_,String>(0)).unwrap(),"Legacy");
    });
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn namespace_write_lease_waits_for_the_specific_inflight_reader(){
    let read=read_lease().await;let (send,receive)=tokio::sync::oneshot::channel();
    let mut writer=tokio::spawn(async move {send.send(()).unwrap();let _write=write_lease().await;true});
    receive.await.unwrap();assert!(tokio::time::timeout(std::time::Duration::from_millis(20),&mut writer).await.is_err());
    drop(read);assert!(tokio::time::timeout(std::time::Duration::from_secs(2),writer).await.unwrap().unwrap());
}
