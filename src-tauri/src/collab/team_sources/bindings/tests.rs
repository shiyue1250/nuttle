use super::*;
fn db()->Connection{let db=Connection::open_in_memory().unwrap();store::init_schema(&db).unwrap();seed(&db);db}
fn seed(db:&Connection){
 let team="a".repeat(24);let obj="b".repeat(24);
 store::set_setting(db,"teams",&json!({"me":1,"teams":[{"id":team,"name":"Corporate","members":[{"user":1,"nick":"A"},{"user":2,"nick":"B"}]}]}).to_string()).unwrap();
 db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,authority,enterprise_meta) VALUES (?1,?2,'project','Corporate',?3,1,1,'participants',1,?4,1,1,'enterprise','{\"state\":\"active\"}')",params![team,obj,json!({"authority":"enterprise","name":"Corporate","items":[]}).to_string(),json!([{"user":1,"role":"lead"},{"user":2,"role":"member"}]).to_string()]).unwrap();
}
fn request(chat:&str)->Value{json!({"team":"a".repeat(24),"obj":"b".repeat(24),"chat_id":chat,"name":"Owned group","confirm":true})}
fn cfg(anchor:i64)->Value{json!({"id":"c".repeat(24),"team_id":"a".repeat(24),"object_id":"b".repeat(24),"owner":1,"project_id":anchor,"platform":"wechat-local","chat_id":"group-a","provider_id":"d".repeat(64),"version":1,"since":0,"state":"active","own_pub":"public","key_wrap":{"from":"fixture","box":"opaque"}})}
#[test] fn explicit_binding_reuses_its_anchor_without_creating_personal_projects_or_grants(){
 let db=db();let b=request("group-a");let first=bind(&db,1,&b,&"d".repeat(64)).unwrap();let anchor=first["anchor"].as_i64().unwrap();assert!(anchor<0);
 assert_eq!(bind(&db,1,&b,&"d".repeat(64)).unwrap()["anchor"],anchor);assert_eq!(store::count(&db,"SELECT count(*) FROM work_projects",[]).unwrap(),0);assert_eq!(store::count(&db,"SELECT count(*) FROM team_source_local",[]).unwrap(),0);
 assert!(scope(&db,anchor,2).is_err());assert!(scope(&db,i64::MIN,1).is_err());assert!(!valid_anchor(0));assert!(!valid_anchor(MAX_ID+1));assert!(!valid_anchor(-MAX_ID-1));assert!(bind(&db,2,&b,&"d".repeat(64)).is_err());
 assert_eq!(entries(&db,1,&"a".repeat(24),&"b".repeat(24)).unwrap().len(),1);
}
#[test] fn unbinding_stops_envelopes_and_rebinding_requires_a_new_grant_version(){
 let db=db();let anchor=bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();let c=cfg(anchor);crate::team_sources::install_local(&db,&c).unwrap();
 db.execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES (?1,1,'batch','opaque',0,1)",["c".repeat(24)]).unwrap();
 db.execute("INSERT INTO team_source_media_parts VALUES (?1,1,'object',0,'digest',1,'opaque')",["c".repeat(24)]).unwrap();
 assert!(unbind(&db,2,anchor).is_err());unbind(&db,1,anchor).unwrap();assert!(bound(&db,anchor,"wechat-local","group-a").is_err());
 assert_eq!(store::count(&db,"SELECT count(*) FROM team_source_outbox",[]).unwrap(),0);assert_eq!(store::count(&db,"SELECT count(*) FROM team_source_media_parts",[]).unwrap(),0);
 assert_eq!(bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"],anchor);assert!(crate::team_sources::install_local(&db,&c).is_err());
 let mut next=c.clone();next["version"]=json!(2);crate::team_sources::install_local(&db,&next).unwrap();
 let mut wrong=next.clone();wrong["object_id"]=json!("e".repeat(24));assert!(crate::team_sources::install_local(&db,&wrong).is_err());wrong=next.clone();wrong["provider_id"]=json!("e".repeat(64));assert!(crate::team_sources::install_local(&db,&wrong).is_err());
 db.execute("DELETE FROM team_project_sources",[]).unwrap();assert_eq!(bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"],anchor);
}
#[test] fn personal_share_setting_and_personal_project_deletion_do_not_invalidate_corporate_sources(){
 let db=db();let anchor=bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();crate::team_sources::install_local(&db,&cfg(anchor)).unwrap();
 store::set_setting(&db,"team_shares","{}").unwrap();store::set_setting(&db,"team_shares","{}").unwrap();db.execute("DELETE FROM settings WHERE k='team_shares'",[]).unwrap();
 db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (?1,'Personal','[]',1,1)",[-anchor]).unwrap();db.execute("DELETE FROM work_projects",[]).unwrap();
 assert_eq!(db.query_row("SELECT state,binding_lost FROM team_source_local",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).unwrap(),("active".into(),0));
 bind(&db,1,&request("group-a"),&"e".repeat(64)).unwrap();assert_eq!(db.query_row("SELECT binding_lost FROM team_source_local",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}
#[test] fn existing_personal_binding_is_reused_and_another_members_private_binding_is_not_listed(){
 let db=db();let chat=request("group-a");
 db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (7,'Original',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"group-a"}]).to_string()]).unwrap();store::set_setting(&db,"team_shares",&json!({"project:7":{"team":"a".repeat(24),"obj":"b".repeat(24),"mode":"enterprise"}}).to_string()).unwrap();
 assert_eq!(bind(&db,1,&chat,&"d".repeat(64)).unwrap()["anchor"],7);assert_eq!(store::count(&db,"SELECT count(*) FROM team_project_sources",[]).unwrap(),0);
 db.execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (2,?1,?2,'wechat-local','private-b','Private group name',?3,1,1)",params!["a".repeat(24),"b".repeat(24),"d".repeat(64)]).unwrap();
 assert!(!serde_json::to_string(&entries(&db,1,&"a".repeat(24),&"b".repeat(24)).unwrap()).unwrap().contains("Private group name"));
}
#[test] fn binding_capacity_is_bounded_and_existing_rows_remain_reusable(){
 let db=db();let provider="d".repeat(64);bind(&db,1,&request("group-a"),&provider).unwrap();
 for n in 1..500{db.execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (1,?1,?2,'wechat-local',?3,'Capacity fixture',?4,1,1)",params!["a".repeat(24),"b".repeat(24),format!("group-{n}"),provider]).unwrap();}
 assert!(bind(&db,1,&request("extra"),&provider).unwrap_err().contains("数量"));assert!(bind(&db,1,&request("group-a"),&provider).unwrap()["reused"].as_bool().unwrap());
 assert_eq!(store::count(&db,"SELECT count(*) FROM team_project_sources",[]).unwrap(),500);
}
#[test] fn an_existing_negative_grant_is_not_shadowed_by_a_later_personal_binding(){
 let db=db();let anchor=bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();crate::team_sources::install_local(&db,&cfg(anchor)).unwrap();
 db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (7,'Original',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"group-a"}]).to_string()]).unwrap();store::set_setting(&db,"team_shares",&json!({"project:7":{"team":"a".repeat(24),"obj":"b".repeat(24),"mode":"enterprise"}}).to_string()).unwrap();
 let entries=entries(&db,1,&"a".repeat(24),&"b".repeat(24)).unwrap();assert_eq!(entries.len(),1);assert_eq!(entries[0]["anchor"],anchor);assert_eq!(bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"],anchor);
}
#[test] fn a_cleared_negative_binding_is_restored_before_a_later_positive_alias(){
 let db=db();let anchor=bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();crate::team_sources::install_local(&db,&cfg(anchor)).unwrap();db.execute("DELETE FROM team_project_sources",[]).unwrap();
 db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (7,'Later personal alias',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"group-a"}]).to_string()]).unwrap();store::set_setting(&db,"team_shares",&json!({"project:7":{"team":"a".repeat(24),"obj":"b".repeat(24),"mode":"enterprise"}}).to_string()).unwrap();
 let stopped=entries(&db,1,&"a".repeat(24),&"b".repeat(24)).unwrap();assert_eq!(stopped.len(),1);assert_eq!(stopped[0]["anchor"],anchor);assert_eq!(stopped[0]["bound"],0);
 assert_eq!(bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"],anchor);assert!(crate::team_sources::install_local(&db,&cfg(anchor)).is_err());let mut next=cfg(anchor);next["version"]=json!(2);crate::team_sources::install_local(&db,&next).unwrap();
}
#[test] fn archived_projects_cannot_gain_a_new_source_binding(){
 let db=db();db.execute("UPDATE team_cache SET enterprise_meta='{\"state\":\"archived\"}'",[]).unwrap();assert!(bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap_err().contains("归档"));assert_eq!(store::count(&db,"SELECT count(*) FROM team_project_sources",[]).unwrap(),0);
}
#[test] fn deleted_personal_binding_can_only_move_to_a_confirmed_negative_anchor_with_a_new_version(){
 let db=db();db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (7,'Original',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"group-a"}]).to_string()]).unwrap();
 let old=cfg(7);crate::team_sources::install_local(&db,&old).unwrap();db.execute("DELETE FROM work_projects WHERE id=7",[]).unwrap();
 let anchor=bind(&db,1,&request("group-a"),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();assert!(anchor<0);assert!(crate::team_sources::install_local(&db,&cfg(anchor)).is_err());
 let mut next=cfg(anchor);next["version"]=json!(2);crate::team_sources::install_local(&db,&next).unwrap();assert!(crate::team_sources::install_local(&db,&old).is_err());assert!(crate::team_sources::install_local(&db,&cfg(anchor)).is_err());
 assert_eq!(db.query_row("SELECT project_id FROM team_source_local",[],|r|r.get::<_,i64>(0)).unwrap(),anchor);assert_eq!(store::count(&db,"SELECT count(*) FROM work_projects",[]).unwrap(),0);
}
