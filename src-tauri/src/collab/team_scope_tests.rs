use super::*;
use crate::enterprise::namespace::{self,Target};
fn seed(db:&Connection,label:&str){
    store::set_setting(db,"teams",&json!({"me":1,"teams":[{"id":"t","name":"Team","members":[{"user":1,"nick":"me","left":null},{"user":2,"nick":"owner","left":null}]}]}).to_string()).unwrap();
    db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated) VALUES ('t','o','project',?1,?2,2,2,'participants',1,'[1,2]',1,1)",params![label,json!({"name":label,"items":[{"id":1,"kind":"need","title":label,"status":"raised","assignee":1}]}).to_string()]).unwrap();
}
fn fixture()->(Shared,store::TempDir){
    let dir=std::env::temp_dir().join(format!("nuttle-team-scope-{}",hex::encode(carry::random::<12>())));eprintln!("ED2B2A app: {}",dir.display());
    (std::sync::Arc::new(store::open(dir.clone()).unwrap()),store::TempDir(dir))
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn repeated_ai_delivery_preserves_the_confirmation_command_id_but_changed_content_does_not(){
    let lease=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(fixture);
    tokio::task::block_in_place(||{let db=app.db();let target=Target::public("https://approval.example",1).unwrap();namespace::switch(&db,&target,&lease).unwrap();seed(&db,"Delivery");
        let reference=projects_for_agent_unchecked(&db)[0]["team_project"].as_str().unwrap().to_owned();
        let(id,_)=hand_back_request_unchecked(&db,&reference,1,"Same result",&[],"","agent","fixture").unwrap();let first=crate::platforms::approval(&db,id).unwrap()["payload"].clone();
        let(repeated,_)=hand_back_request_unchecked(&db,&reference,1,"Same result",&[],"","agent","fixture").unwrap();assert_eq!(id,repeated);assert_eq!(corporate_approval_key(&crate::platforms::approval(&db,id).unwrap()["payload"]),corporate_approval_key(&first));
        db.execute("UPDATE approvals SET payload=json_remove(payload,'$.command_id') WHERE id=?1",[id]).unwrap();let legacy=crate::platforms::approval(&db,id).unwrap()["payload"].clone();let stable=corporate_approval_key(&legacy);
        hand_back_request_unchecked(&db,&reference,1,"Same result",&[],"","agent","fixture").unwrap();assert_eq!(corporate_approval_key(&crate::platforms::approval(&db,id).unwrap()["payload"]),stable);
        hand_back_request_unchecked(&db,&reference,1,"Changed result",&[],"","agent","fixture").unwrap();assert_ne!(corporate_approval_key(&crate::platforms::approval(&db,id).unwrap()["payload"]),stable);
    });tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn identical_project_and_item_ids_cannot_reuse_another_identitys_agent_reference(){
    let lease=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(fixture);
    tokio::task::block_in_place(||{
        let db=app.db();let(a,b)=(Target::public("https://a.example",1).unwrap(),Target::public("https://b.example",1).unwrap());
        namespace::switch(&db,&a,&lease).unwrap();seed(&db,"A");let reference=projects_for_agent_unchecked(&db)[0]["team_project"].as_str().unwrap().to_string();
        assert_eq!(reference,format!("{}/t/o",a.id()));assert_eq!(project_for_agent_unchecked(&db,&reference).unwrap()["items"][0]["team_project"],reference);
        let(id,_)=hand_back_request_unchecked(&db,&reference,1,"A result",&[],"","agent","fixture").unwrap();let payload=crate::platforms::approval(&db,id).unwrap()["payload"].clone();assert_eq!(payload["namespace"],a.id());
        namespace::switch(&db,&b,&lease).unwrap();seed(&db,"B");assert!(project_for_agent_unchecked(&db,&reference).is_err());assert!(hand_back_request_unchecked(&db,&reference,1,"wrong identity",&[],"","agent","fixture").is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM approvals WHERE action='team_hand_back'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        let current=projects_for_agent_unchecked(&db)[0]["team_project"].as_str().unwrap().to_string();assert_ne!(current,reference);assert_eq!(project_for_agent_unchecked(&db,&current).unwrap()["name"],"B");
        assert!(project_for_agent_unchecked(&db,"t/o").is_err());assert!(namespace::approval_scope(&db,&payload).is_err());
        namespace::switch(&db,&a,&lease).unwrap();assert_eq!(crate::platforms::approval(&db,id).unwrap()["payload"]["summary"],"A result");
    });drop(lease);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn merged_parts_with_identical_item_ids_keep_distinct_scoped_references_and_approvals(){
    let lease=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(fixture);
    tokio::task::block_in_place(||{
        let db=app.db();let target=Target::public("https://a.example",1).unwrap();namespace::switch(&db,&target,&lease).unwrap();seed(&db,"Root item");
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,parent) VALUES ('t','part','project','Merged part',?1,1,1,'participants',1,'[1,2]',1,1,'o')",
            [json!({"name":"Merged part","items":[{"id":1,"kind":"need","title":"Part item","status":"raised","assignee":1}]}).to_string()]).unwrap();
        let root_ref=projects_for_agent_unchecked(&db)[0]["team_project"].as_str().unwrap().to_string();let root=project_for_agent_unchecked(&db,&root_ref).unwrap();
        let items=root["items"].as_array().unwrap();assert_eq!(items.len(),2);assert!(items.iter().all(|it|it["id"]==1));
        let part_ref=items.iter().find(|it|it["title"]=="Part item").unwrap()["team_project"].as_str().unwrap().to_string();assert_ne!(root_ref,part_ref);assert!(part_ref.starts_with(target.id()));
        assert_eq!(project_for_agent_unchecked(&db,&part_ref).unwrap()["items"][0]["title"],"Part item");
        let(root_approval,_)=hand_back_request_unchecked(&db,&root_ref,1,"Root result",&[],"","agent","fixture").unwrap();
        let(part_approval,_)=hand_back_request_unchecked(&db,&part_ref,1,"Part result",&[],"","agent","fixture").unwrap();assert_ne!(root_approval,part_approval);
        assert_eq!(crate::platforms::approval(&db,root_approval).unwrap()["payload"]["obj"],"o");assert_eq!(crate::platforms::approval(&db,part_approval).unwrap()["payload"]["obj"],"part");
    });drop(lease);tokio::task::block_in_place(||drop((app,clean)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn legacy_reference_compatibility_ends_when_an_identity_is_selected(){
    let lease=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(fixture);
    tokio::task::block_in_place(||{
        let db=app.db();seed(&db,"Legacy");assert_eq!(project_for_agent_unchecked(&db,"t/o").unwrap()["name"],"Legacy");
        let target=Target::public("https://nuttle.dev",1).unwrap();let tx=db.unchecked_transaction().unwrap();namespace::reconcile_public_in(&tx,&target,&lease).unwrap();tx.commit().unwrap();
        assert!(project_for_agent_unchecked(&db,"t/o").is_err());let new_ref=namespace::reference(&db,"t","o").unwrap();assert_eq!(project_for_agent_unchecked(&db,&new_ref).unwrap()["name"],"Legacy");
    });drop(lease);tokio::task::block_in_place(||drop((app,clean)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn corporate_child_approval_core_keeps_child_reference_and_part_owner_after_handoff(){
    let lease=namespace::write_lease().await;let(app,clean)=tokio::task::block_in_place(fixture);
    tokio::task::block_in_place(||{
        let db=app.db();let target=Target::public("https://corporate-protocol.example",1).unwrap();namespace::switch(&db,&target,&lease).unwrap();seed(&db,"Root");
        db.execute("UPDATE team_cache SET authority='enterprise',data=json_set(data,'$.authority','enterprise')",[]).unwrap();
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,parent,authority) VALUES ('t','part','project','Corporate child',?1,1,3,'participants',1,'[1,2]',7,1,'o','enterprise')",[json!({"authority":"enterprise","name":"Corporate child","items":[{"id":1,"kind":"need","title":"Child after handoff","status":"raised","proposer_user":3,"assignee":1}]}).to_string()]).unwrap();
        let root_ref=namespace::reference(&db,"t","o").unwrap();let root=project_for_agent_unchecked(&db,&root_ref).unwrap();
        let child_ref=namespace::reference(&db,"t","part").unwrap();
        let child=root["items"].as_array().unwrap().iter().find(|i|i["team_project"]==child_ref).unwrap();assert_eq!(child["part_owner"],1);assert!(child["obj"].is_null()&&child["origin"].is_null());
        let reference=child["team_project"].as_str().unwrap();let object=object(&db,"t","part").unwrap();assert_eq!(object["meta"]["root_owner"],2);assert_eq!(object["data"]["items"][0]["origin"],3);assert_eq!(object["data"]["items"][0]["part_owner"],1);
        let(id,_)=hand_back_request_unchecked(&db,reference,1,"Only child result",&[],"","agent","fixture").unwrap();let approval=crate::platforms::approval(&db,id).unwrap();
        assert_eq!(approval["payload"]["obj"],"part");assert_eq!(approval["payload"]["namespace"],target.id());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM work_projects",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    });drop(lease);tokio::task::block_in_place(||drop((app,clean)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn foreign_or_missing_approval_scope_is_rejected_even_when_the_person_rejects_it(){
    let(app,clean)=tokio::task::block_in_place(fixture);let lease=namespace::write_lease().await;
    let ids=tokio::task::block_in_place(||{
        let db=app.db();namespace::switch(&db,&Target::public("https://a.example",1).unwrap(),&lease).unwrap();
        [json!({"namespace":"another","obj":"o"}),json!({"obj":"o"})].map(|payload|{db.execute("INSERT INTO approvals(action,payload,created) VALUES ('team_hand_back',?1,1)",[payload.to_string()]).unwrap();db.last_insert_rowid()})
    });drop(lease);
    for id in ids {assert_eq!(crate::platforms::decide(&app,id,false,"").await.unwrap_err().0,axum::http::StatusCode::CONFLICT);}
    tokio::task::block_in_place(||{assert_eq!(app.db().query_row("SELECT COUNT(*) FROM approvals WHERE state='pending'",[],|r|r.get::<_,i64>(0)).unwrap(),2);drop((app,clean));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn concurrent_team_reveal_decisions_append_quotes_only_once(){
    let(app,clean)=tokio::task::block_in_place(fixture);let lease=namespace::write_lease().await;
    let id=tokio::task::block_in_place(||{
        let db=app.db();let target=Target::public("https://a.example",1).unwrap();namespace::switch(&db,&target,&lease).unwrap();
        store::set_setting(&db,"teams","{\"me\":1}").unwrap();store::set_setting(&db,"team_shares","{\"project:1\":{\"team\":\"t\",\"obj\":\"o\"}}").unwrap();
        db.execute("INSERT INTO work_projects(id,name,created,updated) VALUES (1,'Personal source',1,1)",[]).unwrap();
        db.execute("INSERT INTO work_items(id,project_id,platform,chat_id,kind,title,status,created,updated) VALUES (1,1,'wechat-bot','g','need','Item','raised',1,1)",[]).unwrap();
        db.execute("INSERT INTO work_events(item_id,to_status,by,quote,msg_ts,created) VALUES (1,'raised','human','explicitly approved quote',1,1)",[]).unwrap();
        let payload=json!({"namespace":target.id(),"team":"t","obj":"o","item":1,"asker":2});
        db.execute("INSERT INTO approvals(action,payload,created) VALUES ('team_reveal',?1,1)",[payload.to_string()]).unwrap();db.last_insert_rowid()
    });drop(lease);
    let(a,b)=tokio::join!(crate::platforms::decide(&app,id,true,""),crate::platforms::decide(&app,id,true,""));assert_ne!(a.is_ok(),b.is_ok());
    tokio::task::block_in_place(||{assert_eq!(titem(&app.db(),"o",1)["reveals"].as_array().unwrap().len(),1);assert_eq!(crate::platforms::approval(&app.db(),id).unwrap()["state"],"approved");drop((app,clean));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn hand_back_with_an_existing_lease_does_not_deadlock_behind_a_waiting_writer(){
    let(app,clean)=tokio::task::block_in_place(fixture);let lease=namespace::read_lease().await;let(started,receive)=tokio::sync::oneshot::channel();
    let mut writer=tokio::spawn(async move{started.send(()).unwrap();namespace::write_lease().await});receive.await.unwrap();
    assert!(tokio::time::timeout(std::time::Duration::from_millis(20),&mut writer).await.is_err());
    let result=tokio::time::timeout(std::time::Duration::from_secs(2),hand_back_under_lease(&app,&json!({}),&lease)).await;
    assert!(result.is_ok(),"existing scope must not recursively acquire a read lock");assert!(result.unwrap().is_err(),"fixture has no login; it must fail rather than send");
    drop(lease);drop(writer.await.unwrap());tokio::task::block_in_place(||drop((app,clean)));
}

