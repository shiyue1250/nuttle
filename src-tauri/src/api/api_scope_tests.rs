//! Exercises the actual desktop handlers with isolated databases, no OS credentials.
use super::*;
struct Fixture {app:Option<Shared>,path:PathBuf}
impl Fixture {
    fn new()->Self{
        let path=std::env::temp_dir().join(format!("nuttle-team-http-{}",hex::encode(crate::carry::random::<12>())));
        eprintln!("ED2B2C isolated app: {}",path.display());
        Self{app:Some(Arc::new(store::open(path.clone()).unwrap())),path}
    }
    fn app(&self)->Shared{self.app.as_ref().unwrap().clone()}
}
impl Drop for Fixture {fn drop(&mut self){self.app.take();let result=std::fs::remove_dir_all(&self.path);if !std::thread::panicking(){result.unwrap();}}}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn every_scoped_http_handler_rejects_missing_headers_before_auth_or_mutation(){
    let fixture=tokio::task::block_in_place(Fixture::new);let app=fixture.app();
    let calls=vec![
        api_teams_post(State(app.clone()),HeaderMap::new(),Json(json!({"create":{"name":"Must not create"}}))).await,
        api_team_object(State(app.clone()),HeaderMap::new(),Query(HashMap::new())).await,
        api_team_sources(State(app.clone()),HeaderMap::new(),Query(HashMap::new())).await,
        api_team_sources_post(State(app.clone()),HeaderMap::new(),Json(json!({}))).await,
        api_team_sources_refresh(State(app.clone()),HeaderMap::new(),Json(json!({}))).await,
        api_team_messages(State(app.clone()),HeaderMap::new(),Query(HashMap::new())).await,
        api_enterprise_post(State(app.clone()),HeaderMap::new(),Json(json!({"action":"public"}))).await,
    ];
    for reply in calls{assert_eq!(reply.err().unwrap().status(),StatusCode::CONFLICT);}
    assert_eq!(api_team_media(State(app.clone()),HeaderMap::new(),Query(HashMap::new())).await.status(),StatusCode::CONFLICT);
    tokio::task::block_in_place(||{assert_eq!(count(&app.db(),"SELECT COUNT(*) FROM enterprise_connections",[]).unwrap(),0);drop((app,fixture));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn bootstrap_redacts_invalid_private_content_and_object_reads_require_the_exact_identity(){
    let fixture=tokio::task::block_in_place(Fixture::new);let app=fixture.app();let ns="a".repeat(64);
    tokio::task::block_in_place(||{
        let db=app.db();
        db.execute("INSERT INTO team_namespaces VALUES (?1,'enterprise','https://fixture.example','fixture',1,1,1)",[&ns]).unwrap();db.execute("UPDATE team_namespace_active SET namespace_id=?1,epoch=3",[&ns]).unwrap();
        db.execute("INSERT INTO enterprise_connections(namespace_id,endpoint,instance_id,user_id,email,role,server_pub,credential,auth_state,updated) VALUES (?1,'https://fixture.example','fixture',1,'fixture@example.test','member','pub','{}','invalid',1)",[&ns]).unwrap();
        store::set_setting(&db,"teams","{\"me\":1,\"teams\":[{\"id\":\"t\",\"name\":\"Do not reveal\"}],\"invites\":[{\"name\":\"Do not reveal\"}]}").unwrap();
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,visibility,readable,ver,updated) VALUES ('t','o','project','Do not reveal','{\"secret\":true}',1,'participants',1,1,1)",[]).unwrap();
    });
    let response=api_teams(State(app.clone())).await.unwrap();let body=axum::body::to_bytes(response.into_body(),65536).await.unwrap();let value:Value=serde_json::from_slice(&body).unwrap();
    assert_eq!(value["namespace"],ns);assert_eq!(value["epoch"],3);assert_eq!(value["teams"],json!([]));assert_eq!(value["invites"],json!([]));assert!(!String::from_utf8_lossy(&body).contains("Do not reveal"));
    let mut headers=HeaderMap::new();headers.insert("x-nuttle-team-namespace",ns.parse().unwrap());headers.insert("x-nuttle-team-epoch","3".parse().unwrap());let q=HashMap::from([("team".into(),"t".into()),("obj".into(),"o".into())]);
    assert_eq!(api_team_object(State(app.clone()),headers.clone(),Query(q.clone())).await.err().unwrap().status(),StatusCode::UNAUTHORIZED);
    headers.insert("x-nuttle-team-namespace","b".repeat(64).parse().unwrap());assert_eq!(api_team_object(State(app.clone()),headers,Query(q)).await.err().unwrap().status(),StatusCode::CONFLICT);
    tokio::task::block_in_place(||drop((app,fixture)));
}
