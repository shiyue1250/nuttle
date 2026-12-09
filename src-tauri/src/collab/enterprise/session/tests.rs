use super::*;
// 测试用的读取与连接入口（从 session.rs 挪进来）
impl Auth {
    fn with_secrets(app:&Shared,secrets:&dyn Secrets)->Result<Self> {
        Self::read_auth(app,secrets,None)
    }
}
async fn connect_with(app:&Shared,address:&str,instance:&str,pin:&str,email:&str,password:&str,secrets:&dyn Secrets)->Result<Value> {
    connect_checked(app,address,instance,pin,email,password,secrets,None).await
}
use std::{collections::HashMap,io::{BufRead,BufReader},path::PathBuf,process::{Child,Command,Stdio},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}}};
const PASSWORD:&str="Native-fixture-password-123";

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn corporate_write_requires_factory_entitlement_and_revocation_clears_only_its_command_partition(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());
    fixture.connect(&app,secrets.as_ref()).await.unwrap();let auth=owned_auth(&app,&secrets).await;
    {let lease=namespace::read_lease().await;
        let result=super::super::project_commands::act(&app,&auth,&json!({"action":"create","team":"a".repeat(24),"name":"No entitlement","confirm":true,"request_id":"b".repeat(64)})).await;
        assert_eq!(result.unwrap_err().status,403);assert_eq!(number(&app,"SELECT count(*) FROM enterprise_project_pending"),0);drop(lease);
    }
    let key="b".repeat(64);tokio::task::block_in_place(||{let db=app.db();for ns in [&auth.namespace,&"f".repeat(64)]{db.execute("INSERT INTO enterprise_project_pending(namespace_id,request_id,team_id,action,intent,payload,payload_hash,state,created,updated) VALUES (?1,?2,'team','create','hash','{\"name\":\"own intent\"}','hash','pending',1,1)",params![ns,key]).unwrap();}});
    tokio::task::block_in_place(||app.db().execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (1,?1,?2,'wechat-local','owned-source','Owned fixture',?3,1,1)",params!["a".repeat(24),"b".repeat(24),"c".repeat(64)]).unwrap());
    tokio::task::block_in_place(||drop(fixture));
    {let lease=namespace::read_lease().await;let outcome=super::super::project_commands::act(&app,&auth,&json!({"action":"inspect","request_id":key})).await.unwrap();assert_eq!(outcome["corporate_inspection"]["state"],"pending");assert!(!outcome.to_string().contains("own intent"));drop(lease);}
    assert!(super::super::lifecycle::invalidate(auth.scope.as_ref().unwrap()).await.unwrap());
    assert_eq!(number(&app,"SELECT count(*) FROM team_project_sources"),0);
    tokio::task::block_in_place(||{assert_eq!(app.db().query_row("SELECT count(*) FROM enterprise_project_pending WHERE namespace_id=?1",[&auth.namespace],|r|r.get::<_,i64>(0)).unwrap(),0);assert_eq!(number(&app,"SELECT count(*) FROM enterprise_project_pending"),1);drop((app,cleanup));});
}
// All tests that use the process-wide native SSO registry share this guard.
// Production SERIAL remains free for each finite operation and the real sweeper.
static SSO_TESTS:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
#[derive(Default)]
struct Memory {values:Mutex<HashMap<String,String>>,fail:AtomicBool}
impl Secrets for Memory {
    fn read(&self,name:&str)->std::result::Result<Option<String>,String>{Ok(self.values.lock().unwrap().get(name).cloned())}
    fn write(&self,name:&str,value:Option<&str>)->std::result::Result<(),String>{
        if self.fail.load(Ordering::Relaxed){return Err("fixture credential write refused".into())}
        let mut values=self.values.lock().unwrap();match value{Some(value)=>{values.insert(name.into(),value.into());},None=>{values.remove(name);}}Ok(())
    }
}
struct Fixture {child:Child,url:String,instance:String,pin:String,data:PathBuf}
impl Fixture {
    fn start()->Self {
        Self::script("native-session.mjs")
    }
    fn script(name:&str)->Self {
        let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support").join(name);
        let mut command=Command::new("node");command.arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(windows)]{use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
        let mut child=command.spawn().unwrap();let mut line=String::new();BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ready:Value=serde_json::from_str(&line).unwrap();eprintln!("ED2B1 isolated fixture: {line}");
        Self{child,url:ready["url"].as_str().unwrap().into(),instance:ready["instance_id"].as_str().unwrap().into(),pin:ready["server_pub"].as_str().unwrap().into(),data:ready["data"].as_str().unwrap().into()}
    }
    async fn stats(&self)->Value {let(s,v)=transport::request(&self.url,reqwest::Method::GET,"/fixture/stats",None,None,65536).await.unwrap();assert_eq!(s,200);v}
    async fn connect(&self,app:&Shared,secrets:&dyn Secrets)->Result<Value>{connect_with(app,&self.url,&self.instance,&self.pin,"admin@example.test",PASSWORD,secrets).await}
}
impl Drop for Fixture {fn drop(&mut self){
    self.child.stdin.take();
    for _ in 0..100 {if self.child.try_wait().unwrap().is_some(){assert!(!self.data.exists());eprintln!("ED2B1 fixture PID {} exited",self.child.id());return}std::thread::sleep(std::time::Duration::from_millis(10));}
    panic!("owned enterprise fixture did not exit after stdin EOF: {}",self.child.id());
}}
fn app()->(Shared,store::TempDir) {
    let dir=std::env::temp_dir().join(format!("nuttle-enterprise-client-{}",hex::encode(carry::random::<12>())));
    eprintln!("ED2B1 isolated app: {}",dir.display());
    (Arc::new(store::open(dir.clone()).unwrap()),store::TempDir(dir))
}
fn number(app:&Shared,sql:&str)->i64 {app.db().query_row(sql,[],|r|r.get(0)).unwrap()}

async fn sso_action(app:&Shared,fixture:&Fixture,secrets:&Arc<Memory>,action:&str,handle:Option<&str>)->Result<Value>{
    let stamp=tokio::task::block_in_place(||page_stamp(app));
    super::super::connections::act_with(app,&json!({"action":action,"handle":handle,"address":fixture.url,"instance":fixture.instance,"pin":fixture.pin}),Some(&stamp),secrets.clone()).await
}
async fn browser_authorize(fixture:&Fixture){let(s,v)=transport::request(&fixture.url,reqwest::Method::POST,"/fixture/authorize",None,Some(json!({})),65536).await.unwrap();assert_eq!(s,200);assert_eq!(v["status"],200);}

async fn wait_for_flows(fixture:&Fixture,count:i64){
    tokio::time::timeout(std::time::Duration::from_secs(12),async{
        loop{if fixture.stats().await["flows"]==count{return}tokio::time::sleep(std::time::Duration::from_millis(50)).await;}
    }).await.expect("native sweeper did not cancel the expected server flows");
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_real_background_timer_cancels_expired_stale_and_orphan_flows_but_keeps_other_apps(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup),(other,other_cleanup),(orphan,orphan_cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app(),app(),app()));let secrets=Arc::new(Memory::default());
    fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;let epoch=tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":"short-flow"})),65536).await.unwrap();
    let expiring=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();assert_eq!(fixture.stats().await["flows"],1);
    let worker=tokio::spawn(super::super::sso::run(app.clone()));
    wait_for_flows(&fixture,0).await;
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",expiring["handle"].as_str()).await.unwrap_err().status,404);
    assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1),epoch);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":null})),65536).await.unwrap();
    let stale=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();
    let preserved=sso_action(&other,&fixture,&secrets,"sso_start",None).await.unwrap();
    sso_action(&orphan,&fixture,&secrets,"sso_start",None).await.unwrap();
    tokio::task::block_in_place(||drop((orphan,orphan_cleanup)));
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||namespace::advance_epoch(&app.db()).unwrap());drop(lease);
    wait_for_flows(&fixture,1).await;
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",stale["handle"].as_str()).await.unwrap_err().status,404);
    assert_eq!(sso_action(&other,&fixture,&secrets,"sso_poll",preserved["handle"].as_str()).await.unwrap()["status"],"pending");
    sso_action(&other,&fixture,&secrets,"sso_cancel",preserved["handle"].as_str()).await.unwrap();assert_eq!(fixture.stats().await["flows"],0);assert_eq!(fixture.stats().await["claims"],0);
    assert_eq!(owned_auth(&app,&secrets).await.token,old.token);let(s,_)=transport::request(&fixture.url,reqwest::Method::GET,"/enterprise/v1/me",Some(&old.token),None,65536).await.unwrap();assert_eq!(s,200);
    worker.abort();assert!(worker.await.unwrap_err().is_cancelled());
    tokio::task::block_in_place(||drop((app,cleanup,other,other_cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_sixteen_app_capacity_rejects_before_begin_and_same_app_can_replace_at_capacity(){
    let _test=SSO_TESTS.lock().await;
    let fixture=tokio::task::block_in_place(||Fixture::script("native-sso.mjs"));let secrets=Arc::new(Memory::default());
    let mut apps=Vec::new();let mut handles=Vec::new();
    for _ in 0..17{apps.push(tokio::task::block_in_place(app));}
    for(app,_)in apps.iter().take(16){let reply=sso_action(app,&fixture,&secrets,"sso_start",None).await.unwrap();handles.push(reply["handle"].as_str().unwrap().to_string());}
    assert_eq!(fixture.stats().await["flows"],16);assert_eq!(fixture.stats().await["begins"],16);
    assert_eq!(sso_action(&apps[16].0,&fixture,&secrets,"sso_start",None).await.unwrap_err().status,429);assert_eq!(fixture.stats().await["begins"],16);
    let replacement=sso_action(&apps[0].0,&fixture,&secrets,"sso_start",None).await.unwrap();
    assert_eq!(sso_action(&apps[0].0,&fixture,&secrets,"sso_poll",Some(&handles[0])).await.unwrap_err().status,404);handles[0]=replacement["handle"].as_str().unwrap().to_string();
    assert_eq!(fixture.stats().await["flows"],16);assert_eq!(fixture.stats().await["begins"],17);
    for((app,_),handle)in apps.iter().zip(handles.iter()){
        sso_action(app,&fixture,&secrets,"sso_cancel",Some(handle)).await.unwrap();
        assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1),0);assert_eq!(tokio::task::block_in_place(||number(app,"SELECT COUNT(*) FROM enterprise_connections")),0);
    }
    assert_eq!(fixture.stats().await["flows"],0);assert_eq!(fixture.stats().await["claims"],0);assert!(secrets.values.lock().unwrap().is_empty());
    tokio::task::block_in_place(||{for(app,cleanup)in apps{drop(app);drop(cleanup);}drop(fixture);});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn identity_admin_proxy_paginates_and_rechecks_server_roles_without_license_bypass(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();
    let stamp=tokio::task::block_in_place(||page_stamp(&app));
    let info=super::super::connections::act_with(&app,&json!({"action":"identity_info","page":1,"size":1}),Some(&stamp),secrets.clone()).await.unwrap();
    assert_eq!(info["users"]["list"][0]["sso_subject"],"native-admin");assert_eq!(info["users"]["size"],1);assert!(info["config"].get("secret_ct").is_none());
    let second=super::super::connections::act_with(&app,&json!({"action":"identity_info","page":2,"size":1}),Some(&stamp),secrets.clone()).await.unwrap();assert_eq!(second["users"]["list"].as_array().unwrap().len(),0);assert_eq!(second["users"]["total"],1);
    assert_eq!(super::super::connections::act_with(&app,&json!({"action":"identity_save","enabled":true,"confirm":true,"revision":1}),Some(&stamp),secrets.clone()).await.unwrap_err().status,403);
    let reads=fixture.stats().await["identityReads"].as_i64().unwrap();let mut stale=stamp.clone();stale.epoch+=1;
    assert_eq!(super::super::connections::act_with(&app,&json!({"action":"identity_info"}),Some(&stale),secrets.clone()).await.unwrap_err().status,409);assert_eq!(fixture.stats().await["identityReads"],reads);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/role",None,Some(json!({"role":"member"})),65536).await.unwrap();
    assert_eq!(super::super::connections::act_with(&app,&json!({"action":"identity_info"}),Some(&stamp),secrets.clone()).await.unwrap_err().status,403);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn saved_connection_actions_check_instance_before_sending_existing_credentials(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();
    let auth=owned_auth(&app,&secrets).await;let stamp=page_stamp(&app);let before=fixture.stats().await["authenticatedRequests"].as_i64().unwrap();
    let flow=super::super::connections::act_with(&app,&json!({"action":"email_start","address":fixture.url,"instance":fixture.instance,"pin":fixture.pin,"email":"admin@example.test"}),Some(&stamp),secrets.clone()).await.unwrap();let handle=flow["handle"].as_str().unwrap();let secret_before=fixture.stats().await["secretRequests"].as_i64().unwrap();
    for mode in ["changed-pin","changed-instance"]{
        transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":mode})),65536).await.unwrap();
        for body in [json!({"action":"identity_info"}),json!({"action":"identity_save","confirm":true,"client_secret":"must-stay-local"}),json!({"action":"identity_link","confirm":true,"subject":"must-stay-local"}),json!({"action":"select","namespace":auth.namespace})]{
            assert_eq!(super::super::connections::act_with(&app,&body,Some(&stamp),secrets.clone()).await.unwrap_err().status,409);
        }
        assert_eq!(super::super::lifecycle::refresh_with(&app,secrets.clone()).await.unwrap_err().status,409);
        assert_eq!(super::super::lifecycle::events(&app,&auth,std::time::Duration::from_secs(1)).await.unwrap_err().status,409);
        assert!(crate::team::round_with(&app,&fixture.url,&auth.token).await.is_err());
        assert!(crate::team::act_with(&app,&fixture.url,&auth.token,&json!({"nick":{"team":"a".repeat(24),"nick":"must-stay-local"}})).await.is_err());
        assert!(crate::team::send_op(&app,&fixture.url,&auth.token,&"a".repeat(24),&"b".repeat(24),json!({"k":"ack","item":1})).await.is_err());
        assert_eq!(sso_action(&app,&fixture,&secrets,"email_poll",Some(handle)).await.unwrap_err().status,409);
        assert_eq!(super::super::connections::act_with(&app,&json!({"action":"email_verify","handle":handle,"code":"00000000"}),Some(&stamp),secrets.clone()).await.unwrap_err().status,409);
        assert_eq!(fixture.stats().await["authenticatedRequests"].as_i64().unwrap(),before);
        assert_eq!(fixture.stats().await["secretRequests"].as_i64().unwrap(),secret_before);
        assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap()),(stamp.namespace.clone(),stamp.epoch));
        assert!(tokio::task::block_in_place(||auth.scope.as_ref().unwrap().current(&app.db())));
    }
    sso_action(&app,&fixture,&secrets,"email_cancel",Some(handle)).await.unwrap();assert_eq!(fixture.stats().await["secretRequests"].as_i64().unwrap(),secret_before);
    let result=super::super::connections::act_with(&app,&json!({"action":"disconnect","namespace":auth.namespace}),Some(&stamp),secrets.clone()).await.unwrap();
    assert_eq!(result["remote_logout"],false);assert_eq!(fixture.stats().await["authenticatedRequests"].as_i64().unwrap(),before);assert!(secrets.values.lock().unwrap().is_empty());
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn email_smtp_preview_and_explicit_confirmation_preserve_old_session_until_commit(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;let stamp=page_stamp(&app);
    let flow=super::super::connections::act_with(&app,&json!({"action":"email_start","address":fixture.url,"instance":fixture.instance,"pin":fixture.pin,"email":"admin@example.test"}),Some(&stamp),secrets.clone()).await.unwrap();let handle=flow["handle"].as_str().unwrap();assert!(flow.get("token").is_none());
    let mut code=None;for _ in 0..100{let(_,v)=transport::request(&fixture.url,reqwest::Method::GET,"/fixture/email-code",None,None,65536).await.unwrap();code=v["code"].as_str().map(str::to_owned);if code.is_some(){break;}tokio::time::sleep(std::time::Duration::from_millis(20)).await;}
    let code=code.expect("owned loopback SMTP must receive a code");let wrong=if code=="00000000"{"11111111"}else{"00000000"};
    assert_eq!(super::super::connections::act_with(&app,&json!({"action":"email_verify","handle":handle,"code":wrong}),Some(&stamp),secrets.clone()).await.unwrap_err().status,401);
    let preview=super::super::connections::act_with(&app,&json!({"action":"email_verify","handle":handle,"code":code}),Some(&stamp),secrets.clone()).await.unwrap();assert_eq!(preview["status"],"ready");assert_eq!(preview["identity"]["role"],"admin");assert_eq!(preview["identity"]["license_status"],"missing");assert!(preview.get("token").is_none());
    assert!(owned_auth(&app,&secrets).await.token==old.token);assert_eq!(fixture.stats().await["sessions"],1);assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap()),(stamp.namespace.clone(),stamp.epoch));
    let connected=sso_action(&app,&fixture,&secrets,"email_confirm",Some(handle)).await.unwrap();assert_eq!(connected["status"],"connected");assert_eq!(connected["namespace"],old.namespace);assert!(owned_auth(&app,&secrets).await.token!=old.token);
    let identity=tokio::task::block_in_place(||private_identity(&app.db()).unwrap().unwrap());assert_eq!(identity.entitled_until,0);assert_eq!(identity.license_status,"missing");assert_eq!(sso_action(&app,&fixture,&secrets,"email_poll",Some(handle)).await.unwrap_err().status,404);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_bad_preview_and_database_failure_never_activate_or_keep_a_new_token(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":"bad-preview"})),65536).await.unwrap();
    let flow=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=flow["handle"].as_str().unwrap();browser_authorize(&fixture).await;
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap_err().status,401);assert_eq!(fixture.stats().await["flows"],0);assert_eq!(owned_auth(&app,&secrets).await.token,old.token);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":null})),65536).await.unwrap();
    let flow=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=flow["handle"].as_str().unwrap();browser_authorize(&fixture).await;sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap();
    let epoch=tokio::task::block_in_place(||{let db=app.db();db.execute_batch("CREATE TRIGGER refuse_sso_update BEFORE UPDATE ON enterprise_connections BEGIN SELECT RAISE(ABORT,'fixture SSO persistence failure'); END;").unwrap();namespace::active(&db).unwrap().1});
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap_err().status,500);assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1),epoch);assert_eq!(owned_auth(&app,&secrets).await.token,old.token);assert_eq!(fixture.stats().await["sessions"],0);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_wrong_pin_legacy_service_and_expired_server_flow_do_not_claim_a_session(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    let stamp=tokio::task::block_in_place(||page_stamp(&app));
    assert_eq!(super::super::connections::act_with(&app,&json!({"action":"sso_start","address":fixture.url,"instance":fixture.instance,"pin":"0".repeat(64)}),Some(&stamp),secrets.clone()).await.unwrap_err().status,409);assert_eq!(fixture.stats().await["begins"],0);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":"old-capability"})),65536).await.unwrap();
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap_err().status,503);assert_eq!(fixture.stats().await["begins"],0);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/mode",None,Some(json!({"mode":null})),65536).await.unwrap();
    let flow=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=flow["handle"].as_str().unwrap();
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/expire",None,Some(json!({})),65536).await.unwrap();
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap_err().status,401);assert_eq!(fixture.stats().await["claims"],0);assert_eq!(owned_auth(&app,&secrets).await.token,old.token);sso_action(&app,&fixture,&secrets,"sso_cancel",Some(handle)).await.unwrap();
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_preview_keeps_old_session_and_waiting_holds_no_namespace_lease(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());
    fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    let epoch=tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1);
    let flow=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=flow["handle"].as_str().unwrap();
    assert!(!flow.to_string().contains("poll_secret"));assert!(!flow.to_string().contains("authorization_url"));
    let lease=tokio::time::timeout(std::time::Duration::from_millis(500),namespace::write_lease()).await.unwrap();drop(lease);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap()["status"],"pending");
    browser_authorize(&fixture).await;
    let preview=sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap();assert_eq!(preview["status"],"ready");assert_eq!(preview["identity"]["email"],"admin@example.test");assert!(preview.get("token").is_none());
    assert_eq!(fixture.stats().await["sessions"],1);assert_eq!(fixture.stats().await["claims"],0);
    let(status,_)=transport::request(&fixture.url,reqwest::Method::GET,"/enterprise/v1/me",Some(&old.token),None,65536).await.unwrap();assert_eq!(status,200);
    assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1),epoch);
    let result=sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap();assert_eq!(result["status"],"connected");assert!(result["epoch"].as_i64().unwrap()>epoch);
    let new=owned_auth(&app,&secrets).await;assert_ne!(new.token,old.token);assert!(!result.to_string().contains(&new.token));
    assert_eq!(tokio::task::block_in_place(||private_identity(&app.db()).unwrap().unwrap().entitled_until),0);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap_err().status,404);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_cancel_wrong_owner_and_stale_scope_do_not_replace_current_session(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup),(other,other_cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app(),app()));let secrets=Arc::new(Memory::default());
    fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    let start=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=start["handle"].as_str().unwrap();
    assert_eq!(sso_action(&other,&fixture,&secrets,"sso_cancel",Some(handle)).await.unwrap_err().status,404);
    browser_authorize(&fixture).await;sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap();
    sso_action(&app,&fixture,&secrets,"sso_cancel",Some(handle)).await.unwrap();assert_eq!(fixture.stats().await["flows"],0);assert_eq!(owned_auth(&app,&secrets).await.token,old.token);
    let start=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=start["handle"].as_str().unwrap();
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||namespace::advance_epoch(&app.db()).unwrap());drop(lease);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap_err().status,409);assert_eq!(fixture.stats().await["flows"],0);assert_eq!(fixture.stats().await["claims"],0);
    tokio::task::block_in_place(||drop((app,cleanup,other,other_cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn sso_role_change_requires_new_preview_and_keyring_failure_keeps_local_identity(){
    let _test=SSO_TESTS.lock().await;
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::script("native-sso.mjs"),app()));let secrets=Arc::new(Memory::default());
    fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    let start=sso_action(&app,&fixture,&secrets,"sso_start",None).await.unwrap();let handle=start["handle"].as_str().unwrap();browser_authorize(&fixture).await;sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap();
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/role",None,Some(json!({"role":"member"})),65536).await.unwrap();
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap_err().status,409);
    let(s,_)=transport::request(&fixture.url,reqwest::Method::GET,"/enterprise/v1/me",Some(&old.token),None,65536).await.unwrap();assert_eq!(s,200);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap_err().status,409);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_poll",Some(handle)).await.unwrap()["identity"]["role"],"member");
    let epoch=tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1);secrets.fail.store(true,Ordering::Relaxed);
    assert_eq!(sso_action(&app,&fixture,&secrets,"sso_confirm",Some(handle)).await.unwrap_err().status,500);secrets.fail.store(false,Ordering::Relaxed);
    assert_eq!(tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1),epoch);assert_eq!(owned_auth(&app,&secrets).await.token,old.token);
    assert_eq!(fixture.stats().await["sessions"],0); // Remote claim replaces old token; compensation logs out the new token.
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

async fn owned_auth(app:&Shared,secrets:&Arc<Memory>)->Auth {
    let _scope=namespace::read_lease().await;Auth::with_owned_secrets(app,secrets.clone()).unwrap()
}
fn seed_history(app:&Shared,label:&str){
    let db=app.db();
    let(team,object)=("b".repeat(24),"c".repeat(24));
    db.execute("INSERT OR IGNORE INTO work_projects(id,name,convos,created,updated) VALUES (1,'Personal original','[{\"platform\":\"wechat-bot\",\"chat_id\":\"fixture-chat\"}]',1,1)",[]).unwrap();
    store::set_setting(&db,"asr_local_model","sensevoice").unwrap();store::set_setting(&db,"team_notes",&json!({"private":label}).to_string()).unwrap();
    db.execute("INSERT OR IGNORE INTO entities(platform,kind,id,source,data) VALUES ('fixture','message','personal-original','fixture','{\"text\":\"Keep personal original\"}')",[]).unwrap();
    db.execute("INSERT OR IGNORE INTO approvals(id,action,payload,created) VALUES (9101,'install','{\"personal\":true}',1)",[]).unwrap();
    store::set_setting(&db,"team_shares",&json!({"project:1":{"team":team,"obj":object}}).to_string()).unwrap();
    crate::team_sources::install_local(&db,&json!({"id":"a".repeat(24),"team_id":team,"object_id":object,"project_id":1,"platform":"wechat-bot","chat_id":"fixture-chat","owner":1,"version":1,"since":0,"state":"active","own_pub":"fixture","key_wrap":{"from":"fixture","box":"encrypted"}})).unwrap();
    db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,visibility,readable,ver,updated) VALUES (?1,?2,'project',?3,?4,1,'participants',1,1,1)",params![team,object,label,json!({"private":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_items(obj_id,item_id,hand_back) VALUES (?1,1,?2)",params![object,label]).unwrap();
    db.execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES (?1,1,'batch','encrypted fixture packet',8,1)",["a".repeat(24)]).unwrap();
    db.execute("INSERT INTO team_source_received(user_id,id,team_id,object_id,version,grant_json,meta_json,checked) VALUES (1,?1,?2,?3,1,'{}',?4,1)",params!["a".repeat(24),team,object,json!({"name":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_message_cache VALUES (1,?1,1,1,?2,100,?3)",params!["a".repeat(24),"e".repeat(64),json!({"text":label}).to_string()]).unwrap();
    db.execute("INSERT INTO team_source_watch(user_id,team_id,object_id) VALUES (1,?1,?2)",params![team,object]).unwrap();
    db.execute("INSERT INTO team_source_intents(user_id,team_id,object_id,source,project_id,platform,chat_id,request,key_wrap,own_pub,created) VALUES (1,?1,?2,?3,1,'wechat-bot','fixture-chat','{}','{}','fixture',1)",params![team,object,"f".repeat(64)]).unwrap();
    db.execute("INSERT INTO team_source_media_upload(owner,grant_id,version,entity_id,message_id,kind,object_id,manifest,state,created) VALUES (1,?1,1,'fixture-entity',?2,'files',?3,'{\"meta_ct\":\"fixture ciphertext\"}','queued',1)",params!["a".repeat(24),"e".repeat(64),"d".repeat(64)]).unwrap();
    db.execute("INSERT INTO team_source_media_parts(grant_id,version,object_id,part,digest,bytes,ct) VALUES (?1,1,?2,0,'fixture-digest',18,'fixture ciphertext')",params!["a".repeat(24),"d".repeat(64)]).unwrap();
    let ns=namespace::active(&db).unwrap().0;db.execute("INSERT INTO approvals(action,payload,created) VALUES ('team_hand_back',?1,1)",[json!({"namespace":ns,"summary":label}).to_string()]).unwrap();
}
fn assert_history_cleared(app:&Shared){
    let db=app.db();for table in ["team_cache","team_items","team_source_received","team_source_message_cache","team_source_watch","team_source_outbox","team_source_media_parts","team_source_media_upload"]{
        assert_eq!(db.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),0,"{table}");
    }
    assert_eq!(store::setting(&db,"team_notes","{}"),"{}");assert_eq!(store::setting(&db,"asr_local_model",""),"sensevoice");assert_eq!(db.query_row("SELECT COUNT(*) FROM work_projects",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    assert_eq!(db.query_row("SELECT binding_lost FROM team_source_intents",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM approvals WHERE action IN ('team_reveal','team_hand_back')",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(db.query_row("SELECT payload FROM approvals WHERE id=9101 AND action='install'",[],|r|r.get::<_,String>(0)).unwrap(),"{\"personal\":true}");
    assert_eq!(db.query_row("SELECT data FROM entities WHERE platform='fixture' AND id='personal-original'",[],|r|r.get::<_,String>(0)).unwrap(),"{\"text\":\"Keep personal original\"}");
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn real_private_login_is_signed_bound_and_partitioned_without_a_vendor_override(){
    let (first,second,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),Fixture::start(),app()));let secrets=Memory::default();
    let a=first.connect(&app,&secrets).await.unwrap();assert_eq!(a["license_status"],"missing");
    let original=tokio::task::block_in_place(||{
        let db=app.db();let signed=private_identity(&db).unwrap().unwrap();assert_eq!(signed.entitled_until,0);assert_eq!(signed.user_id,1);
        assert_eq!(signed.role,"admin");store::set_setting(&db,"team_notes","{\"fixture\":\"A\"}").unwrap();
        store::set_setting(&db,"asr_local_model","sensevoice").unwrap();
        let fields=store::rows(&db,"PRAGMA table_info(enterprise_connections)",[]).unwrap();assert!(fields.iter().all(|f|!matches!(f["name"].as_str(),Some("token"|"password"|"secret"))));
        signed
    });
    let auth=Auth::with_secrets(&app,&secrets).unwrap();assert_eq!(auth.base,first.url);assert_eq!(auth.namespace,a["namespace"]);
    let (status,list)=transport::post(&auth.base,"/api/v1/team/list",json!({"token":auth.token})).await.unwrap();assert_eq!(status,200);assert_eq!(list["me"],1);
    let b=second.connect(&app,&secrets).await.unwrap();assert_ne!(a["namespace"],b["namespace"]);
    let auth=Auth::with_secrets(&app,&secrets).unwrap();assert_eq!(auth.base,second.url);assert_eq!(auth.user,1);
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||{
        let db=app.db();assert_eq!(store::setting(&db,"team_notes","{}"),"{}");
        namespace::switch(&db,&namespace::Target::enterprise(&original),&lease).unwrap();
        assert_eq!(store::setting(&db,"team_notes","{}"),"{\"fixture\":\"A\"}");assert_eq!(store::setting(&db,"asr_local_model",""),"sensevoice");
    });drop(lease);
    assert_eq!(Auth::with_secrets(&app,&secrets).unwrap().base,first.url);
    tokio::task::block_in_place(||drop((app,cleanup,first,second)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn two_installations_on_the_same_os_keep_independent_sessions_for_the_same_enterprise_user(){
    let(fixture,(first,clean_first),(second,clean_second))=tokio::task::block_in_place(||(Fixture::start(),app(),app()));let secrets=Memory::default();
    let a=fixture.connect(&first,&secrets).await.unwrap();let b=fixture.connect(&second,&secrets).await.unwrap();assert_eq!(a["namespace"],b["namespace"]);
    let auth_a=Auth::with_secrets(&first,&secrets).unwrap();let auth_b=Auth::with_secrets(&second,&secrets).unwrap();assert_ne!(auth_a.token,auth_b.token);
    let install_a=tokio::task::block_in_place(||crate::feedback::install_id(&first.db()));let install_b=tokio::task::block_in_place(||crate::feedback::install_id(&second.db()));assert_ne!(install_a,install_b);
    for(auth,install) in [(auth_a,install_a),(auth_b,install_b)]{
        let(status,value)=transport::request(&auth.base,reqwest::Method::GET,"/enterprise/v1/me",Some(&auth.token),None,65536).await.unwrap();assert_eq!(status,200);assert_eq!(value["identity"]["install"],install);
    }
    assert_eq!(fixture.stats().await["sessions"],2);
    tokio::task::block_in_place(||drop((first,clean_first,second,clean_second,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn changed_pin_or_instance_never_sends_a_password_request(){
    let (fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Memory::default();
    assert_eq!(connect_with(&app,&fixture.url,&fixture.instance,&"0".repeat(64),"admin@example.test",PASSWORD,&secrets).await.unwrap_err().status,409);
    assert_eq!(connect_with(&app,&fixture.url,"00000000-0000-0000-0000-000000000000",&fixture.pin,"admin@example.test",PASSWORD,&secrets).await.unwrap_err().status,409);
    assert_eq!(fixture.stats().await["logins"],0);assert!(secrets.values.lock().unwrap().is_empty());
    tokio::task::block_in_place(||{assert_eq!(number(&app,"SELECT COUNT(*) FROM enterprise_connections"),0);drop((app,cleanup,fixture));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn credential_or_database_failure_preserves_old_cache_and_revokes_only_the_new_session(){
    let (fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Memory::default();
    tokio::task::block_in_place(||{
        let db=app.db();store::set_setting(&db,"team_notes","{\"old\":true}").unwrap();
        db.execute_batch("CREATE TRIGGER fixture_no_activation BEFORE UPDATE ON team_namespace_active BEGIN SELECT RAISE(ABORT,'fixture activation failure'); END;").unwrap();
    });
    let ns=identity::namespace(&fixture.url,&fixture.instance,1);let install=tokio::task::block_in_place(||crate::feedback::install_id(&app.db()));let name=key(&install,&ns,"token").unwrap();secrets.write(&name,Some(&"a".repeat(64))).unwrap();
    let original=tokio::task::block_in_place(||namespace::active(&app.db()).unwrap());
    assert_eq!(fixture.connect(&app,&secrets).await.unwrap_err().status,500);
    assert_eq!(secrets.read(&name).unwrap().unwrap(),"a".repeat(64));assert_eq!(fixture.stats().await["sessions"],0);
    tokio::task::block_in_place(||{
        let db=app.db();assert_eq!(namespace::active(&db).unwrap(),original);assert_eq!(store::setting(&db,"team_notes",""),"{\"old\":true}");
        assert_eq!(db.query_row("SELECT COUNT(*) FROM enterprise_connections",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    });
    secrets.fail.store(true,Ordering::Relaxed);assert_eq!(fixture.connect(&app,&secrets).await.unwrap_err().status,500);
    assert_eq!(fixture.stats().await["sessions"],0);assert_eq!(secrets.read(&name).unwrap().unwrap(),"a".repeat(64));
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[test]
fn private_device_keys_are_stable_and_distinct_and_corrupt_keys_are_not_replaced(){
    let secrets=Memory::default();let(a,b)=("a".repeat(64),"b".repeat(64));
    let first=private_device(&secrets,"fixture-install",&a).unwrap().to_bytes();assert_eq!(first,private_device(&secrets,"fixture-install",&a).unwrap().to_bytes());assert_ne!(first,private_device(&secrets,"fixture-install",&b).unwrap().to_bytes());
    assert_ne!(first,private_device(&secrets,"another-install",&a).unwrap().to_bytes());
    let name=key("fixture-install",&a,"device").unwrap();secrets.write(&name,Some("corrupt original")).unwrap();assert_eq!(private_device(&secrets,"fixture-install",&a).err().unwrap().status,409);assert_eq!(secrets.read(&name).unwrap().unwrap(),"corrupt original");
}

#[test]
fn concurrent_first_device_reads_return_the_same_persisted_key(){
    let secrets=Arc::new(Memory::default());let barrier=Arc::new(std::sync::Barrier::new(8));
    let handles=(0..8).map(|_|{let secrets=secrets.clone();let barrier=barrier.clone();std::thread::spawn(move||{
        barrier.wait();private_device(secrets.as_ref(),"fixture-install",&"c".repeat(64)).unwrap().to_bytes()
    })}).collect::<Vec<_>>();
    let keys=handles.into_iter().map(|h|h.join().unwrap()).collect::<Vec<_>>();assert!(keys.iter().all(|key|key==&keys[0]));assert_eq!(secrets.values.lock().unwrap().len(),1);
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn invalid_saved_private_identity_never_falls_back_to_another_account(){
    let (fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Memory::default();fixture.connect(&app,&secrets).await.unwrap();
    tokio::task::block_in_place(||{app.db().execute("UPDATE enterprise_connections SET credential='{}'",[]).unwrap();assert!(is_private(&app.db()));assert!(!signed_in(&app.db()));});
    assert_eq!(Auth::with_secrets(&app,&secrets).err().unwrap().status,401);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn redirects_oversized_and_invalid_responses_are_rejected_without_following(){
    let fixture=tokio::task::block_in_place(Fixture::start);
    assert_eq!(transport::request(&fixture.url,reqwest::Method::GET,"/fixture/redirect",None,None,65536).await.unwrap_err().status,502);
    assert_eq!(fixture.stats().await["followed"],0);
    assert_eq!(transport::request(&fixture.url,reqwest::Method::GET,"/fixture/huge",None,None,65536).await.unwrap_err().status,413);
    assert_eq!(transport::request(&fixture.url,reqwest::Method::GET,"/fixture/invalid",None,None,65536).await.unwrap_err().status,502);
    tokio::task::block_in_place(||drop(fixture));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn in_flight_authenticated_http_finishes_its_old_cache_write_before_identity_switch(){
    let (first,second,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),Fixture::start(),app()));let secrets=Arc::new(Memory::default());
    first.connect(&app,secrets.as_ref()).await.unwrap();let old=tokio::task::block_in_place(||private_identity(&app.db()).unwrap().unwrap());
    let (reader_app,reader_secrets)=(app.clone(),secrets.clone());
    let reader=tokio::spawn(async move{
        let _lease=namespace::read_lease().await;let auth=Auth::with_secrets(&reader_app,reader_secrets.as_ref()).unwrap();
        let(status,value)=transport::request(&auth.base,reqwest::Method::GET,"/fixture/gate",Some(&auth.token),None,65536).await.unwrap();assert_eq!(status,200);
        tokio::task::block_in_place(||store::set_setting(&reader_app.db(),"team_notes","{\"old_request_committed\":true}").unwrap());
        (auth.namespace,value["identity"]["realm"].clone())
    });
    for _ in 0..500 {if first.stats().await["waiting"]==true {break}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}
    assert_eq!(first.stats().await["waiting"],true);
    let (writer_app,writer_secrets,address,instance,pin)=(app.clone(),secrets.clone(),second.url.clone(),second.instance.clone(),second.pin.clone());
    let(started,receive)=tokio::sync::oneshot::channel();
    let mut writer=tokio::spawn(async move{started.send(()).unwrap();connect_with(&writer_app,&address,&instance,&pin,"admin@example.test",PASSWORD,writer_secrets.as_ref()).await});
    receive.await.unwrap();
    assert!(tokio::time::timeout(std::time::Duration::from_millis(30),&mut writer).await.is_err());
    transport::request(&first.url,reqwest::Method::POST,"/fixture/release",None,None,65536).await.unwrap();
    let finished=reader.await.unwrap();assert_eq!(finished.0,old.namespace);assert_eq!(finished.1,first.instance);
    writer.await.unwrap().unwrap();assert_eq!(Auth::with_secrets(&app,secrets.as_ref()).unwrap().base,second.url);
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||{
        let db=app.db();assert_eq!(store::setting(&db,"team_notes","{}"),"{}");namespace::switch(&db,&namespace::Target::enterprise(&old),&lease).unwrap();
        assert_eq!(store::setting(&db,"team_notes",""),"{\"old_request_committed\":true}");
    });drop(lease);tokio::task::block_in_place(||drop((app,cleanup,first,second)));
}

#[test]
fn old_connection_schema_is_migrated_once_and_requires_reconnection(){
    let db=Connection::open_in_memory().unwrap();store::init_schema(&db).unwrap();
    db.execute("INSERT INTO enterprise_connections(namespace_id,endpoint,instance_id,user_id,email,role,server_pub,credential,auth_state,updated) VALUES ('old','https://fixture.example','fixture',1,'fixture@example.test','member','pub','{}','active',1)",[]).unwrap();
    db.execute("ALTER TABLE enterprise_connections DROP COLUMN session_version",[]).unwrap();
    store::init_schema(&db).unwrap();store::init_schema(&db).unwrap();
    assert_eq!(db.query_row("SELECT auth_state||':'||session_version FROM enterprise_connections WHERE namespace_id='old'",[],|r|r.get::<_,String>(0)).unwrap(),"invalid:");
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn real_me_renews_an_expired_signed_credential_without_changing_the_session_or_granting_entitlement(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();
    let auth=owned_auth(&app,&secrets).await;let old=auth.scope.as_ref().unwrap().clone();
    let(status,expired)=transport::request(&fixture.url,reqwest::Method::GET,"/fixture/expired",Some(&auth.token),None,65536).await.unwrap();assert_eq!(status,200);
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||{
        let db=app.db();db.execute("UPDATE enterprise_connections SET credential=?1",[expired["credential"].to_string()]).unwrap();
        assert!(private_identity(&db).is_err());let bound=saved_identity(&db,&old.namespace,true).unwrap().0;assert_eq!(bound.entitled_until,0);
    });drop(lease);
    assert_eq!(super::super::lifecycle::refresh_with(&app,secrets.clone()).await.unwrap()["license_status"],"missing");
    let renewed=owned_auth(&app,&secrets).await;assert_eq!(renewed.token,auth.token);assert_eq!(renewed.scope.unwrap().version,old.version);
    tokio::task::block_in_place(||{assert_eq!(private_identity(&app.db()).unwrap().unwrap().entitled_until,0);drop((app,cleanup,fixture));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn real_401_waits_for_late_reader_writes_then_clears_only_controlled_history(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"Original private"));
    let auth=owned_auth(&app,&secrets).await;let scope=auth.scope.clone().unwrap();let install=tokio::task::block_in_place(||crate::feedback::install_id(&app.db()));
    let(a,s)=(app.clone(),secrets.clone());let reader=tokio::spawn(async move{
        let _lease=namespace::read_lease().await;let auth=Auth::with_owned_secrets(&a,s).unwrap();
        let(status,_)=transport::request(&auth.base,reqwest::Method::GET,"/fixture/gate",Some(&auth.token),None,65536).await.unwrap();assert_eq!(status,200);
        tokio::task::block_in_place(||store::set_setting(&a.db(),"team_notes","{\"late_private\":true}").unwrap());
    });
    for _ in 0..500{if fixture.stats().await["waiting"]==true{break}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}assert_eq!(fixture.stats().await["waiting"],true);
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/revoke",Some(&auth.token),None,65536).await.unwrap();
    let(status,_)=transport::request(&fixture.url,reqwest::Method::GET,"/enterprise/v1/me",Some(&auth.token),None,65536).await.unwrap();assert_eq!(status,401);
    tokio::task::block_in_place(||assert_eq!(app.db().query_row("SELECT auth_state FROM enterprise_connections",[],|r|r.get::<_,String>(0)).unwrap(),"active"));
    transport::request(&fixture.url,reqwest::Method::POST,"/fixture/release",None,None,65536).await.unwrap();reader.await.unwrap();
    for _ in 0..500{if tokio::task::block_in_place(||app.db().query_row("SELECT auth_state FROM enterprise_connections",[],|r|r.get::<_,String>(0)).unwrap())=="invalid"&&secrets.read(&key(&install,&scope.namespace,"token").unwrap()).unwrap().is_none(){break}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}
    tokio::task::block_in_place(||{
        assert_history_cleared(&app);let db=app.db();assert_eq!(db.query_row("SELECT state||':'||binding_lost||':'||COALESCE(pending_state,'none') FROM team_source_local",[],|r|r.get::<_,String>(0)).unwrap(),"paused:1:none");
    });assert!(secrets.read(&key(&install,&scope.namespace,"token").unwrap()).unwrap().is_none());assert!(!super::super::lifecycle::invalidate(&scope).await.unwrap());
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn an_old_401_notice_cannot_clear_a_new_login_to_the_same_namespace(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let old=owned_auth(&app,&secrets).await;
    let before=tokio::task::block_in_place(||namespace::active(&app.db()).unwrap().1);fixture.connect(&app,secrets.as_ref()).await.unwrap();let current=owned_auth(&app,&secrets).await;
    assert_ne!(old.scope.as_ref().unwrap().version,current.scope.as_ref().unwrap().version);assert_ne!(old.token,current.token);
    tokio::task::block_in_place(||{assert!(namespace::active(&app.db()).unwrap().1>before);store::set_setting(&app.db(),"team_notes","{\"new_login\":true}").unwrap();});
    assert!(!super::super::lifecycle::invalidate(old.scope.as_ref().unwrap()).await.unwrap());
    assert_eq!(owned_auth(&app,&secrets).await.token,current.token);tokio::task::block_in_place(||{assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"new_login\":true}");drop((app,cleanup,fixture));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn credential_deletion_failure_still_invalidates_the_session_and_clears_history(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"Private"));let auth=owned_auth(&app,&secrets).await;
    secrets.fail.store(true,Ordering::Relaxed);assert!(super::super::lifecycle::invalidate(auth.scope.as_ref().unwrap()).await.unwrap());
    assert_eq!(Auth::with_owned_secrets(&app,secrets.clone()).err().unwrap().status,401);tokio::task::block_in_place(||{assert_history_cleared(&app);drop((app,cleanup,fixture));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn inactive_revocation_clears_its_bank_and_preserves_the_current_bank_and_revoked_terminal_state(){
    let(first,second,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),Fixture::start(),app()));let secrets=Arc::new(Memory::default());
    first.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||{seed_history(&app,"A");app.db().execute("UPDATE team_source_local SET state='revoked',last_error='original revoke'",[]).unwrap();app.db().execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (1,?1,?2,'wechat-local','a','A',?3,1,1)",params!["a".repeat(24),"b".repeat(24),"c".repeat(64)]).unwrap();});
    let a=owned_auth(&app,&secrets).await;let old=tokio::task::block_in_place(||private_identity(&app.db()).unwrap().unwrap());
    second.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||{seed_history(&app,"B");app.db().execute("INSERT INTO team_project_sources(owner,team_id,object_id,platform,chat_id,name,provider_id,created,updated) VALUES (1,?1,?2,'wechat-local','b','B',?3,1,1)",params!["a".repeat(24),"b".repeat(24),"c".repeat(64)]).unwrap();});let b=owned_auth(&app,&secrets).await;
    assert!(super::super::lifecycle::invalidate(a.scope.as_ref().unwrap()).await.unwrap());assert_eq!(owned_auth(&app,&secrets).await.token,b.token);
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||{
        let db=app.db();assert_eq!(store::setting(&db,"team_notes",""),"{\"private\":\"B\"}");
        assert_eq!(db.query_row("SELECT name FROM team_project_sources",[],|r|r.get::<_,String>(0)).unwrap(),"B");
        for table in ["team_cache","team_items","team_source_outbox","team_source_media_parts","team_source_media_upload","team_source_received","team_source_message_cache","team_source_watch"]{
            assert_eq!(db.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),1,"current B: {table}");
        }
        assert_eq!(db.query_row("SELECT binding_lost FROM team_source_intents",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        namespace::switch(&db,&namespace::Target::enterprise(&old),&lease).unwrap();assert!(private_identity(&db).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM team_project_sources",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(db.query_row("SELECT state||':'||binding_lost||':'||last_error FROM team_source_local",[],|r|r.get::<_,String>(0)).unwrap(),"revoked:1:original revoke");
    });drop(lease);tokio::task::block_in_place(||{assert_history_cleared(&app);drop((app,cleanup,first,second));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn failed_or_tampered_renewal_and_non_401_responses_preserve_history(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"Retain"));let auth=owned_auth(&app,&secrets).await;
    for mode in ["signature","identity","pin"]{
        transport::request(&fixture.url,reqwest::Method::POST,"/fixture/me-mode",None,Some(json!({"mode":mode})),65536).await.unwrap();assert_eq!(super::super::lifecycle::refresh_with(&app,secrets.clone()).await.unwrap_err().status,401);
        tokio::task::block_in_place(||assert!(private_identity(&app.db()).is_ok()));
    }
    assert_eq!(transport::request(&fixture.url,reqwest::Method::GET,"/fixture/forbidden",Some(&auth.token),None,65536).await.unwrap().0,403);
    assert_eq!(transport::request(&fixture.url,reqwest::Method::GET,"/fixture/invalid",Some(&auth.token),None,65536).await.unwrap_err().status,502);
    let base=fixture.url.clone();tokio::task::block_in_place(||drop(fixture));
    assert_eq!(transport::request(&base,reqwest::Method::GET,"/enterprise/v1/me",Some(&auth.token),None,65536).await.unwrap_err().status,502);
    tokio::task::block_in_place(||{assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"private\":\"Retain\"}");assert!(private_identity(&app.db()).is_ok());drop((app,cleanup));});
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn real_team_notification_arrives_from_another_install_and_switching_closes_the_old_stream(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let auth=owned_auth(&app,&secrets).await;let scope=auth.scope.clone().unwrap();
    let(a,stream_auth)=(app.clone(),auth.clone());let stream=tokio::spawn(async move{super::super::lifecycle::events(&a,&stream_auth,std::time::Duration::from_secs(60)).await});
    for _ in 0..500{if fixture.stats().await["eventStarts"]==1{break}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}assert_eq!(fixture.stats().await["eventStarts"],1);
    let(_,team)=transport::request(&fixture.url,reqwest::Method::POST,"/fixture/seed-team",None,None,65536).await.unwrap();
    let(_,other)=transport::request(&fixture.url,reqwest::Method::POST,"/enterprise/v1/session",None,Some(json!({"email":"admin@example.test","password":PASSWORD,"install_id":"event-other-install"})),65536).await.unwrap();
    let(status,_)=transport::post(&fixture.url,"/api/v1/team/leave",json!({"token":other["token"],"team":team["team"]})).await.unwrap();assert_eq!(status,200);
    for _ in 0..500{if scope.notifications.load(Ordering::Relaxed)>0{break}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}assert!(scope.notifications.load(Ordering::Relaxed)>0);
    let lease=tokio::time::timeout(std::time::Duration::from_secs(2),namespace::write_lease()).await.expect("SSE must not hold a read lease");tokio::task::block_in_place(||namespace::switch(&app.db(),&namespace::Target::signed_out(),&lease).unwrap());drop(lease);
    assert_eq!(tokio::time::timeout(std::time::Duration::from_secs(3),stream).await.unwrap().unwrap().unwrap(),super::super::lifecycle::StreamEnd::Changed);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn real_twenty_second_sse_heartbeat_is_consumed_without_a_false_team_notification(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();let auth=owned_auth(&app,&secrets).await;let scope=auth.scope.clone().unwrap();
    assert_eq!(tokio::time::timeout(std::time::Duration::from_secs(25),super::super::lifecycle::events(&app,&auth,std::time::Duration::from_secs(21))).await.unwrap().unwrap(),super::super::lifecycle::StreamEnd::Renew);
    assert!(scope.heartbeats.load(Ordering::Relaxed)>0);assert_eq!(scope.notifications.load(Ordering::Relaxed),0);
    tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}

fn page_stamp(app:&Shared)->namespace::Stamp{
    tokio::task::block_in_place(||{let(ns,epoch)=namespace::active(&app.db()).unwrap();namespace::Stamp::parse(&ns,&epoch.to_string()).unwrap()})
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn saved_connection_selection_renews_before_switch_and_inactive_disconnect_preserves_current_data(){
    let(first,second,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),Fixture::start(),app()));let secrets=Arc::new(Memory::default());
    super::super::connections::act_with(&app,&json!({"action":"login","address":first.url,"instance":first.instance,"pin":first.pin,"email":"admin@example.test","password":PASSWORD}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"A"));let a=owned_auth(&app,&secrets).await;let stale=page_stamp(&app);
    second.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"B"));let b=owned_auth(&app,&secrets).await;
    let before=first.stats().await["meRequests"].clone();
    let choose=json!({"action":"select","namespace":a.namespace});
    assert_eq!(super::super::connections::act_with(&app,&choose,Some(&stale),secrets.clone()).await.unwrap_err().status,409);assert_eq!(first.stats().await["meRequests"],before);
    let result=super::super::connections::act_with(&app,&choose,Some(&page_stamp(&app)),secrets.clone()).await.unwrap();assert_eq!(result["namespace"],a.namespace);
    assert_eq!(first.stats().await["meRequests"].as_u64().unwrap(),before.as_u64().unwrap()+1);
    assert!(!result.to_string().contains(&a.token));assert!(!result.to_string().contains("credential"));
    tokio::task::block_in_place(||assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"private\":\"A\"}"));
    super::super::connections::act_with(&app,&json!({"action":"select","namespace":b.namespace}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();
    let result=super::super::connections::act_with(&app,&json!({"action":"disconnect","namespace":a.namespace}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();assert_eq!(result["remote_logout"],true);assert_eq!(result["namespace"],b.namespace);
    assert_eq!(owned_auth(&app,&secrets).await.token,b.token);tokio::task::block_in_place(||assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"private\":\"B\"}"));
    assert_eq!(super::super::connections::act_with(&app,&choose,Some(&page_stamp(&app)),secrets.clone()).await.unwrap_err().status,401);
    tokio::task::block_in_place(||drop((app,cleanup,first,second)));
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn explicit_anonymous_selection_keeps_private_history_and_stale_source_calls_do_not_touch_auth_or_network(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"Private"));let auth=owned_auth(&app,&secrets).await;
    let mut stale=page_stamp(&app);stale.epoch+=1;let q=std::collections::HashMap::new();
    assert_eq!(crate::team::act_scoped(&app,&json!({"refresh":true}),Some(&stale)).await.unwrap_err().status,409);
    assert_eq!(crate::team_sources::directory_scoped(&app,&q,Some(&stale)).await.unwrap_err().status,409);
    assert_eq!(crate::team_sources::messages_scoped(&app,&q,Some(&stale)).await.unwrap_err().status,409);
    assert_eq!(crate::team_sources::act_scoped(&app,&json!({}),Some(&stale)).await.unwrap_err().status,409);
    assert_eq!(crate::team_sources::refresh_scoped(&app,&json!({}),Some(&stale)).await.unwrap_err().status,409);
    assert_eq!(crate::team_sources::media_get_scoped(&app,&q,Some(&stale)).await.err().unwrap().status,409);
    assert_eq!(fixture.stats().await["meRequests"],0);
    let result=super::super::connections::act_with(&app,&json!({"action":"public"}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();assert_ne!(result["namespace"],auth.namespace);
    tokio::task::block_in_place(||{assert!(validate_realm(&app.db()).is_ok());assert_eq!(number(&app,"SELECT COUNT(*) FROM team_cache"),0);});
    super::super::connections::act_with(&app,&json!({"action":"select","namespace":auth.namespace}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();
    tokio::task::block_in_place(||{assert_eq!(store::setting(&app.db(),"team_notes",""),"{\"private\":\"Private\"}");drop((app,cleanup,fixture));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn explicit_disconnect_can_clear_a_corrupt_already_invalid_connection_without_touching_personal_originals(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();tokio::task::block_in_place(||seed_history(&app,"Invalid"));let auth=owned_auth(&app,&secrets).await;
    tokio::task::block_in_place(||{app.db().execute("UPDATE enterprise_connections SET credential='{}',auth_state='invalid',session_version=''",[]).unwrap();assert!(validate_realm(&app.db()).is_err());});
    let result=super::super::connections::act_with(&app,&json!({"action":"disconnect","namespace":auth.namespace}),Some(&page_stamp(&app)),secrets.clone()).await.unwrap();assert_eq!(result["remote_logout"],true);
    tokio::task::block_in_place(||{assert_history_cleared(&app);drop((app,cleanup,fixture));});
}
#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
async fn public_team_readers_and_agent_approval_entrypoints_fail_closed_when_the_saved_identity_is_invalid(){
    let(fixture,(app,cleanup))=tokio::task::block_in_place(||(Fixture::start(),app()));let secrets=Arc::new(Memory::default());fixture.connect(&app,secrets.as_ref()).await.unwrap();
    let lease=namespace::write_lease().await;tokio::task::block_in_place(||{
        seed_history(&app,"Protected");let db=app.db();let team="b".repeat(24);let object="c".repeat(24);
        store::set_setting(&db,"teams",&json!({"me":1,"teams":[{"id":team,"name":"Protected team","members":[{"user":1,"nick":"me","left":null}]}],"invites":[{"name":"Protected invite"}]}).to_string()).unwrap();
        db.execute("UPDATE team_cache SET data=?1",[json!({"name":"Protected","items":[{"id":1,"title":"Protected work","kind":"need","status":"raised","assignee":1,"origin":2}]}).to_string()]).unwrap();
        let reference=namespace::reference(&db,&team,&object).unwrap();
        assert_eq!(crate::team::projects_for_agent(&db).len(),1);assert!(crate::team::project_for_agent(&db,&reference).is_ok());assert_eq!(crate::team::invites(&db).as_array().unwrap().len(),1);
        crate::team::hand_back_request(&db,&reference,1,"Verified identity result",&[],"","fixture","fixture").unwrap();
        let approvals=store::count(&db,"SELECT COUNT(*) FROM approvals",[]).unwrap();
        db.execute("UPDATE enterprise_connections SET auth_state='invalid'",[]).unwrap();
        assert!(crate::team::projects_for_agent(&db).is_empty());assert!(crate::team::project_for_agent(&db,&reference).is_err());assert_eq!(crate::team::todo(&db),json!([]));assert_eq!(crate::team::invites(&db),json!([]));
        assert!(crate::team::hand_back_request(&db,&reference,1,"Must not queue",&[],"","fixture","fixture").is_err());assert_eq!(store::count(&db,"SELECT COUNT(*) FROM approvals",[]).unwrap(),approvals);
        drop(db);
    });drop(lease);tokio::task::block_in_place(||drop((app,cleanup,fixture)));
}
