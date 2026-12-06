use super::*;
use crate::enterprise::{identity::VerifiedIdentity,namespace::{self,Target}};
use std::sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}};
#[derive(Default)]
struct Vault {token:Mutex<Option<String>>,fail:AtomicBool}
impl TokenVault for Vault {
    fn read(&self)->Result<Option<String>,String>{Ok(self.token.lock().unwrap().clone())}
    fn write(&self,value:Option<&str>)->Result<(),String>{if self.fail.load(Ordering::Relaxed){return Err("fixture credential failure".into())}*self.token.lock().unwrap()=value.map(str::to_string);Ok(())}
}
fn app()->(Shared,store::TempDir){let path=std::env::temp_dir().join(format!("nuttle-account-scope-{}",hex::encode(crate::carry::random::<12>())));eprintln!("ED2B2A app: {}",path.display());(Arc::new(store::open(path.clone()).unwrap()),store::TempDir(path))}
fn private_target()->Target {
    // Storage-only fixture: never treated as a signed or authenticated enterprise session.
    Target::enterprise(&VerifiedIdentity{endpoint:"https://company.example".into(),instance_id:"770816ec-a88c-4b9e-9c5c-5ab48ce94191".into(),user_id:1,email:"fixture@example.test".into(),role:"member".into(),install:"fixture-install".into(),server_pub:"a".repeat(64),namespace:"b".repeat(64),credential:Value::Null,license:Value::Null,license_status:"missing",entitled_until:0})
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn personal_mutations_preserve_the_selected_enterprise_cache_and_approvals(){
    let scope=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(app);let vault=Vault::default();
    tokio::task::block_in_place(||{
        let target=private_target();{let db=app.db();namespace::switch(&db,&target,&scope).unwrap();store::set_setting(&db,"team_notes","{\"company\":true}").unwrap();db.execute("INSERT INTO approvals(action,payload,created) VALUES ('team_hand_back','{}',1)",[]).unwrap();}
        let before=namespace::active(&app.db()).unwrap();let public=Target::public("https://nuttle.dev",2).unwrap();
        persist_account(&app,&json!({"fixture_account":2}),Some("fixture-token"),&public,&scope,&vault).unwrap();
        persist_account(&app,&json!({}),None,&Target::signed_out(),&scope,&vault).unwrap();
        let db=app.db();assert_eq!(namespace::active(&db).unwrap(),before);assert_eq!(store::setting(&db,"team_notes",""),"{\"company\":true}");assert_eq!(db.query_row("SELECT COUNT(*) FROM approvals WHERE action='team_hand_back'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        store::set_setting(&db,"account_endpoint","not a service URL").unwrap();
        restore_public_namespace(&db,Some(&json!({"uid":2})),&scope).unwrap();
        assert_eq!(namespace::active(&db).unwrap(),before);assert_eq!(store::setting(&db,"team_notes",""),"{\"company\":true}");
    });drop(scope);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn personal_sign_out_and_another_user_never_share_notes_or_encrypted_pending_packets(){
    let scope=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(app);let vault=Vault::default();
    tokio::task::block_in_place(||{
        let(a,b)=(Target::public("https://nuttle.dev",1).unwrap(),Target::public("https://nuttle.dev",2).unwrap());
        persist_account(&app,&json!({"fixture_account":1}),Some("fixture-a"),&a,&scope,&vault).unwrap();
        let packet=crate::carry::pack(&[9;32],&json!({"private":"A"})).unwrap();
        {let db=app.db();store::set_setting(&db,"team_notes","{\"owner\":\"A\"}").unwrap();db.execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES ('fixture-grant',1,'batch',?1,8,1)",[&packet]).unwrap();}
        persist_account(&app,&json!({}),None,&Target::signed_out(),&scope,&vault).unwrap();
        persist_account(&app,&json!({"fixture_account":2}),Some("fixture-b"),&b,&scope,&vault).unwrap();
        {let db=app.db();assert_eq!(store::setting(&db,"team_notes","{}"),"{}");assert_eq!(db.query_row("SELECT COUNT(*) FROM team_source_outbox",[],|r|r.get::<_,i64>(0)).unwrap(),0);store::set_setting(&db,"team_notes","{\"owner\":\"B\"}").unwrap();}
        persist_account(&app,&json!({"fixture_account":1}),Some("fixture-a2"),&a,&scope,&vault).unwrap();
        assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"owner\":\"A\"}");assert_eq!(app.db().query_row("SELECT payload FROM team_source_outbox",[],|r|r.get::<_,String>(0)).unwrap(),packet);
    });drop(scope);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn account_and_namespace_rollback_together_and_restore_the_old_token(){
    let scope=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(app);let vault=Vault::default();vault.write(Some("old-token")).unwrap();
    tokio::task::block_in_place(||{
        {let db=app.db();store::set_setting(&db,"account","{\"old\":true}").unwrap();store::set_setting(&db,"team_notes","{\"old\":true}").unwrap();db.execute_batch("CREATE TRIGGER fixture_account_rollback BEFORE UPDATE ON team_namespace_active BEGIN SELECT RAISE(ABORT,'fixture failure'); END;").unwrap();}
        let before=namespace::active(&app.db()).unwrap();let target=Target::public("https://nuttle.dev",1).unwrap();
        assert!(persist_account(&app,&json!({"new":true}),Some("new-token"),&target,&scope,&vault).is_err());assert_eq!(vault.read().unwrap().as_deref(),Some("old-token"));
        let db=app.db();assert_eq!(namespace::active(&db).unwrap(),before);assert_eq!(store::setting(&db,"account",""),"{\"old\":true}");assert_eq!(store::setting(&db,"team_notes",""),"{\"old\":true}");assert_eq!(db.query_row("SELECT COUNT(*) FROM team_namespace_rows",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    });drop(scope);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn failed_credential_write_does_not_change_the_database(){
    let scope=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(app);let vault=Vault::default();vault.write(Some("old-token")).unwrap();vault.fail.store(true,Ordering::Relaxed);
    tokio::task::block_in_place(||{
        let before=namespace::active(&app.db()).unwrap();assert!(persist_account(&app,&json!({"new":true}),Some("new"),&Target::public("https://nuttle.dev",1).unwrap(),&scope,&vault).is_err());
        assert_eq!(namespace::active(&app.db()).unwrap(),before);assert_eq!(store::setting(&app.db(),"account","{}"),"{}");assert_eq!(vault.read().unwrap().as_deref(),Some("old-token"));
    });drop(scope);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn invalid_signature_at_startup_quarantines_legacy_instead_of_claiming_it(){
    let(app,clean)=tokio::task::block_in_place(app);tokio::task::block_in_place(||{
        {let db=app.db();store::set_setting(&db,"teams","{\"me\":1}").unwrap();store::set_setting(&db,"team_notes","{\"legacy\":true}").unwrap();store::set_setting(&db,"account","{\"license\":{\"payload\":\"{}\",\"sig\":\"AA==\"}}").unwrap();}
    });
    // Exact signature rejection is asserted by account::tests; reconciliation receives no
    // verified identity here, as initialize_team_namespace does on failed account::load.
    let scope=namespace::write_lease().await;tokio::task::block_in_place(||{
        let db=app.db();assert!(load(&db).is_none());let tx=db.unchecked_transaction().unwrap();namespace::reconcile_public_in(&tx,&Target::signed_out(),&scope).unwrap();tx.commit().unwrap();
        assert_eq!(namespace::active(&db).unwrap().0,Target::signed_out().id());assert_eq!(store::setting(&db,"team_notes","{}"),"{}");assert_eq!(db.query_row("SELECT user_id FROM team_namespaces WHERE id='legacy-unassigned'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(db.query_row("SELECT json_extract(row_json,'$.v') FROM team_namespace_rows WHERE namespace_id='legacy-unassigned' AND table_name='settings' AND json_extract(row_json,'$.k')='team_notes'",[],|r|r.get::<_,String>(0)).unwrap(),"{\"legacy\":true}");
    });drop(scope);tokio::task::block_in_place(||drop((app,clean)));
}
#[test]
fn public_team_identity_requires_a_positive_safe_integer(){for uid in [json!(0),json!(-1),json!(9007199254740992_i64),json!(1.5),json!("1")]{assert!(public_uid(&json!({"uid":uid})).is_err());}assert_eq!(public_uid(&json!({"uid":1})).unwrap(),1);}
