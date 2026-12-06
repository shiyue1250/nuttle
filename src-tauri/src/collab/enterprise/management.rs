//! Fixed private-service management calls. This is not a browser-controlled proxy.
use serde_json::{json,Value};
use crate::store::Shared;
use super::{session::Auth,transport::{self,Failure,Result}};

/// Cache only the recipient's pending metadata in the existing namespace bank.
pub(crate) async fn refresh_recoveries(app:&Shared,auth:&Auth)->Result<()> {
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.ok_or_else(||Failure::at(403,"企业身份不存在"))?;
    let deployment=super::session::probe(&auth.base).await?;
    if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业实例已改变"))}
    let rows=if deployment["project_governance_version"]==1 {
        let value=act(app,auth,&json!({"action":"recovery_inbox","page":1,"size":200})).await?;
        let list=value["list"].as_array().filter(|r|r.len()<=200).ok_or_else(||Failure::at(502,"接管待办响应不正确"))?;
        let mut clean=Vec::new();
        for row in list {
            let valid_id=|v:&Value|v.as_str().is_some_and(|s|s.len()==24&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)));
            if !valid_id(&row["id"])||!valid_id(&row["root"])||!valid_id(&row["team"])||row["nominee"].as_i64()!=Some(auth.user)||row["state"]!="pending"||row["expires"].as_i64().is_none(){return Err(Failure::at(502,"接管待办摘要不正确"))}
            clean.push(json!({"id":row["id"],"root":row["root"],"team":row["team"],"nominee":row["nominee"],"state":row["state"],"expires":row["expires"],"name":row["name"]}));
        }clean
    }else{Vec::new()};
    tokio::task::block_in_place(||{
        let db=app.db();let mut state:Value=serde_json::from_str(&crate::store::setting(&db,"teams","{}")).map_err(|_|Failure::at(500,"团队缓存不正确"))?;
        if let Some(teams)=state["teams"].as_array_mut(){for team in teams{team["recoveries"]=json!(rows.iter().filter(|r|r["team"]==team["id"]).cloned().collect::<Vec<_>>());}}
        crate::store::set_setting(&db,"teams",&state.to_string()).map_err(|e|Failure::at(500,e.to_string()))?;Ok(())
    })
}

pub(crate) async fn refresh_task_results(app:&Shared,auth:&Auth)->Result<()> {
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.ok_or_else(||Failure::at(403,"企业身份不存在"))?;
    let deployment=super::session::probe(&auth.base).await?;
    if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业实例已改变"))}
    let value=if deployment["task_service_version"]==1{act(app,auth,&json!({"action":"task_results","state":"ready","page":1,"size":200})).await?}else{json!({"list":[]})};
    let list=value["list"].as_array().filter(|r|r.len()<=200).ok_or_else(||Failure::at(502,"任务待办响应不正确"))?;let mut rows=Vec::new();
    for row in list {
        let valid=|v:&Value|v.as_str().is_some_and(|s|s.len()==24&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)));
        if !valid(&row["id"])||!valid(&row["project"])||!valid(&row["team"])||row["state"]!="ready"{return Err(Failure::at(502,"任务待办摘要不正确"))}
        rows.push(json!({"id":row["id"],"project":row["project"],"team":row["team"],"state":"ready","created":row["created"]}));
    }
    tokio::task::block_in_place(||{
        let db=app.db();let mut state:Value=serde_json::from_str(&crate::store::setting(&db,"teams","{}")).map_err(|_|Failure::at(500,"团队缓存不正确"))?;
        if let Some(teams)=state["teams"].as_array_mut(){for team in teams{team["task_results"]=json!(rows.iter().filter(|r|r["team"]==team["id"]).cloned().collect::<Vec<_>>());}}
        crate::store::set_setting(&db,"teams",&state.to_string()).map_err(|e|Failure::at(500,e.to_string()))?;Ok(())
    })
}

pub(crate) async fn act(app:&Shared,auth:&Auth,b:&Value)->Result<Value> {
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.ok_or_else(||Failure::at(403,"请先连接企业服务"))?;
    if identity.namespace!=auth.namespace||identity.endpoint!=auth.base{return Err(Failure::at(409,"企业身份已改变，请重新打开管理界面"))}
    let action=b["action"].as_str().ok_or_else(||Failure::at(400,"缺少企业管理动作"))?;
    let nominee=matches!(action,"recovery_inbox"|"recovery_get"|"recovery_accept"|"recovery_reject"|"tasks"|"task_save"|"task_state"|"task_run"|"task_results"|"task_get"|"task_ask"|"task_confirm"|"task_reject"|"task_published"|"hosted_list"|"hosted_set"|"speech_status");
    if identity.role!="admin"&&!nominee{return Err(Failure::at(403,"仅企业管理员可以操作"))}
    if action=="backup_reveal"{return super::backup_files::reveal(app,auth,b)}
    let deployment=super::session::probe(&auth.base).await?;
    if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业实例或公钥已改变，管理请求未发送"))}
    if (action.starts_with("maintenance_")||matches!(action,"audit_export"|"backup_auto_now"))&&deployment["maintenance_version"]!=1{return Err(Failure::at(503,"请升级企业服务以使用维护策略与范围导出"))}
    let readonly=matches!(action,"deployment_preflight"|"status"|"maintenance_info"|"audit_export"|"identity_controls"|"users"|"audit"|"policy"|"recovery_list"|"recovery_inbox"|"recovery_get"|"models"|"usage"|"tasks"|"task_results"|"task_get"|"task_published"|"hosted_list"|"speech_status"|"storage"|"backup_check");
    let safe=matches!(action,"license_install"|"backup_auto_now"|"backup_create"|"backup_download"|"recovery_reject"|"recovery_cancel"|"model_delete"|"task_reject")||action=="task_state"&&b["state"]=="paused"||action=="hosted_set"&&b["enabled"]==false||action=="maintenance_save"&&b["policy"]["backup_enabled"]==false&&b["policy"]["audit_cleanup_enabled"]==false||action=="identity_controls_save"&&b["config"]["enabled"]==false&&b["config"]["lifecycle_enabled"]==false&&b["smtp_password"].as_str().is_none_or(str::is_empty)&&b["webhook_secret"].as_str().is_none_or(str::is_empty)
        ||action=="model_save"&&b["enabled"]==false&&b["api_key"].as_str().is_none_or(str::is_empty)
        ||action=="model_policy_save"&&b["policy"]["allow_external"]==false&&b["policy"]["allow_members"]==false;
    if !readonly&&!safe&&!super::project_commands::writable(&identity){return Err(Failure::at(403,"企业许可或当前身份只允许阅读"))}
    if !readonly&&b["confirm"]!=true{return Err(Failure::at(400,"请确认此次企业管理操作"))}
    let allowed=["action","page","size","filter_action","user","email","password","role","state","confirm","license","id","base","revision","version","request_id","team","project","name","kind","endpoint","model","api_key","clear_key","enabled","reset","external","prices","limits","policy","models","target","prompt","interval","schedule","max_tokens","result","reason","backup","instance_id","passphrase","check_id","floor_hash","config","smtp_password","clear_smtp_password","webhook_secret","clear_webhook_secret","filter","category","from","to","high_water_seq","before_seq"];
    if b.as_object().is_none_or(|o|o.keys().any(|k|!allowed.contains(&k.as_str()))){return Err(Failure::at(400,"企业管理请求含有不适用字段"))}
    if b.to_string().len()>16*1024*1024{return Err(Failure::at(413,"企业管理请求超过上限"))}
    if action=="hosted_set"&&b["enabled"]==false{super::hosted_ai::remember(app,auth,&json!({"kind":b["kind"],"id":b["id"],"version":b["version"],"revision":b["base"]}),false)?;}
    let (method,path,remote)=match action {
        "status"|"speech_status"=>(reqwest::Method::GET,"/enterprise/v1/deployment",None),
        "deployment_preflight"=>(reqwest::Method::GET,"/enterprise/v1/deployment/preflight",None),
        "users"=>(reqwest::Method::GET,"/enterprise/v1/users",None),
        "user_save"=>(reqwest::Method::POST,"/enterprise/v1/users",None),
        "audit"=>(reqwest::Method::GET,"/enterprise/v1/audit",None),
        "license_install"=>(reqwest::Method::POST,"/enterprise/v1/license",None),
        "policy"=>(reqwest::Method::POST,"/enterprise/v1/governance",Some("policy")),
        "policy_save"=>(reqwest::Method::POST,"/enterprise/v1/governance",Some("policy_save")),
        "recovery_list"|"recovery_inbox"|"recovery_get"|"recovery_nominate"|"recovery_accept"|"recovery_reject"|"recovery_cancel"=>(reqwest::Method::POST,"/enterprise/v1/governance",Some(action)),
        "identity_controls"=>(reqwest::Method::POST,"/enterprise/v1/identity/controls",Some("info")),
        "identity_controls_save"=>(reqwest::Method::POST,"/enterprise/v1/identity/controls",Some("save")),
        "maintenance_info"=>(reqwest::Method::POST,"/enterprise/v1/maintenance",Some("info")),
        "maintenance_save"=>(reqwest::Method::POST,"/enterprise/v1/maintenance",Some("save")),
        "backup_auto_now"=>(reqwest::Method::POST,"/enterprise/v1/maintenance",Some("backup_now")),
        "audit_export"=>(reqwest::Method::POST,"/enterprise/v1/maintenance",Some("export")),
        "models"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("list")),
        "model_save"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("save")),
        "model_test"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("test")),
        "model_delete"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("delete")),
        "model_policy_save"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("policy")),
        "usage"=>(reqwest::Method::POST,"/enterprise/v1/models",Some("usage")),
        "tasks"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("list")),
        "task_save"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("save")),
        "task_state"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("state")),
        "task_run"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("run")),
        "task_results"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("results")),
        "task_get"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("get")),
        "task_ask"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("ask")),
        "task_confirm"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("confirm")),
        "task_reject"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("reject")),
        "task_published"=>(reqwest::Method::POST,"/enterprise/v1/tasks",Some("published")),
        "hosted_list"=>(reqwest::Method::POST,"/enterprise/v1/hosted-ai",Some("list")),
        "hosted_set"=>(reqwest::Method::POST,"/enterprise/v1/hosted-ai",Some("set")),
        "storage"=>(reqwest::Method::POST,"/enterprise/v1/backups",Some("list")),
        "backup_create"=>(reqwest::Method::POST,"/enterprise/v1/backups",Some("create")),
        "backup_check"=>(reqwest::Method::POST,"/enterprise/v1/backups",Some("check")),
        "backup_restore"=>(reqwest::Method::POST,"/enterprise/v1/backups",Some("restore")),
        "backup_download"=>(reqwest::Method::POST,"/enterprise/v1/backups",Some("descriptor")),
        _=>return Err(Failure::at(400,"不认识的企业管理动作")),
    };
    let mut query=Vec::new();
    if method==reqwest::Method::GET&&action!="status" {
        for k in ["page","size"] {
            if let Some(value)=b.get(k){let n=value.as_u64().filter(|n|*n>0&&*n<=if k=="size"{200}else{1_000_000}).ok_or_else(||Failure::at(400,"分页参数不正确"))?;query.push((k.to_owned(),n.to_string()));}
        }
        if action=="users" {if let Some(value)=b.get("user"){let user=value.as_u64().filter(|n|*n>0&&*n<=9_007_199_254_740_991).ok_or_else(||Failure::at(400,"账号筛选编号不正确"))?;query.push(("user".into(),user.to_string()));}}
        if action=="audit"{
            for k in ["from","to","high_water_seq","before_seq"]{if let Some(value)=b.get(k){let n=value.as_u64().filter(|n|*n<=if matches!(k,"from"|"to"){253402300799}else{9007199254740991}).ok_or_else(||Failure::at(400,"审计时间或高水位不正确"))?;query.push((k.into(),n.to_string()));}}
            if let Some(v)=b.get("category"){let v=v.as_str().filter(|s|matches!(*s,"all"|"sharing"|"members"|"ai")).ok_or_else(||Failure::at(400,"审计分类不正确"))?;query.push(("category".into(),v.into()));}
        }
        if action=="audit"{if let Some(value)=b.get("filter_action"){let value=value.as_str().filter(|s|s.len()<=64).ok_or_else(||Failure::at(400,"审计筛选不正确"))?;if !value.is_empty(){query.push(("action".into(),value.into()));}}}
    }
    let body=if method==reqwest::Method::GET{None}else{
        let mut value=b.clone();value.as_object_mut().unwrap().remove("action");value.as_object_mut().unwrap().remove("filter_action");
        if let Some(action)=remote{value["action"]=json!(action);}Some(value)
    };
    let (status,value)=transport::request_query(&auth.base,method,path,Some(&auth.token),body,32*1024*1024,&query).await?;
    let mut value=transport::success(status,value)?;
    if action=="hosted_set"{
        if value["id"]!=b["id"]||value["kind"]!=b["kind"]||value["owner"]!=auth.user||value["version"]!=b["version"]||value["enabled"]!=b["enabled"]{return Err(Failure::at(502,"AI同意回执与本机确认范围不一致"))}
        super::hosted_ai::remember(app,auth,&value,b["enabled"]==true)?;
    }
    if action=="identity_controls"{value["webhook_url"]=json!(format!("{}/enterprise/v1/identity/lifecycle",auth.base));}
    if action=="status"{value["endpoint"]=json!(auth.base);value["namespace"]=json!(auth.namespace);}
    if action=="license_install"{super::lifecycle::wake();crate::team::wake();value["identity_refresh_pending"]=json!(true);}
    if action=="hosted_list"{tokio::task::block_in_place(||{
        let db=app.db();if let Some(rows)=value["list"].as_array_mut(){for row in rows {
            let name=if row["kind"]=="group"{db.query_row("SELECT meta_json FROM team_source_received WHERE user_id=?1 AND id=?2 AND version=?3",rusqlite::params![auth.user,row["id"].as_str(),row["version"].as_i64()],|r|r.get::<_,Option<String>>(0)).ok().flatten().and_then(|raw|serde_json::from_str::<Value>(&raw).ok()).and_then(|v|v["name"].as_str().map(str::to_owned))}
                else{db.query_row("SELECT title FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND ver=?3 AND readable=1",rusqlite::params![row["team"].as_str(),row["id"].as_str(),row["version"].as_i64()],|r|r.get::<_,String>(0)).ok()};
            if let Some(name)=name{row["name"]=json!(name);}
        }}
    });if let Some(rows)=value["list"].as_array_mut(){for row in rows{if row["owner"]==auth.user{let consent=super::hosted_ai::consented(app,auth,row);let error=super::hosted_ai::sync_error(app,auth,row);row["local_consent"]=json!(consent);row["local_sync_error"]=json!(error);}}}}
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{session::{self,Secrets},namespace};
    use std::{collections::HashMap,io::{BufRead,BufReader},process::{Child,Command,Stdio},sync::{Arc,Mutex}};
    #[derive(Default)]struct Memory(Mutex<HashMap<String,String>>);
    impl Secrets for Memory {
        fn read(&self,name:&str)->std::result::Result<Option<String>,String>{Ok(self.0.lock().unwrap().get(name).cloned())}
        fn write(&self,name:&str,value:Option<&str>)->std::result::Result<(),String>{let mut m=self.0.lock().unwrap();if let Some(value)=value{m.insert(name.into(),value.into());}else{m.remove(name);}Ok(())}
    }
    struct Service{child:Child,ready:Value}
    impl Service{fn start()->Self{let mut command=Command::new("node");command.arg(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support/native-member-management.mjs")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(windows)]{use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
        let mut child=command.spawn().unwrap();let mut text=String::new();BufReader::new(child.stdout.take().unwrap()).read_line(&mut text).unwrap();Self{child,ready:serde_json::from_str(&text).unwrap()}
    }}
    impl Drop for Service{fn drop(&mut self){drop(self.child.stdin.take());assert!(self.child.wait().unwrap().success());}}
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn real_readonly_bridge_filters_the_target_without_vendor_license_or_os_credentials(){
        let f=Service::start();let path=std::env::temp_dir().join(format!("nuttle-member-bridge-{}",hex::encode(crate::carry::random::<12>())));let app=Arc::new(crate::store::open(path.clone()).unwrap());let cleanup=crate::store::TempDir(path);let secrets=Memory::default();
        let v=&f.ready;let connected=session::connect_checked(&app,v["url"].as_str().unwrap(),v["instance"].as_str().unwrap(),v["pin"].as_str().unwrap(),"admin@example.test","Native-member-fixture-password-123",&secrets,None).await.unwrap();assert_eq!(connected["license_status"],"missing");
        let lease=namespace::read_lease().await;
        let identity=tokio::task::block_in_place(||session::private_identity(&app.db())).unwrap().unwrap();let key=session::key(&identity.install,&identity.namespace,"token").unwrap();let auth=Auth{base:identity.endpoint,token:secrets.read(&key).unwrap().unwrap(),user:identity.user_id,namespace:identity.namespace,scope:None};
        let value=act(&app,&auth,&json!({"action":"users","user":2,"page":1,"size":20})).await.unwrap();assert_eq!(value["total"],1);assert_eq!(value["list"][0]["user"],2);assert_eq!(value["list"][0]["role"],"guest");assert_eq!(value["list"][0]["state"],"disabled");assert!(value["list"][0].get("password").is_none());
        assert_eq!(act(&app,&auth,&json!({"action":"users","user":0})).await.unwrap_err().status,400);
        drop(lease);tokio::task::block_in_place(||drop((app,cleanup,f)));
    }
}
