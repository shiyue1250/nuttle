//! Source synchronization and local HTTP facade. All identities come from the signed account,
//! not the request. The transport can also be exercised against an isolated test server.
use base64::Engine;
use rusqlite::params;
use serde_json::{json, Value};
use x25519_dalek::StaticSecret;

use crate::{carry, store::{self, Shared}};
use super::{acknowledge, bound, hash, install_local, parse, prepare_batch};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static READ_CACHE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static PREVIEWS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
static FORCE_WATCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn wake() {
    FORCE_WATCH.store(true,std::sync::atomic::Ordering::Relaxed);
    WAKE.notify_one();
}
fn consume_notification(app:&Shared,user:i64)->Result<()> {
    tokio::task::block_in_place(|| {
        if FORCE_WATCH.swap(false,std::sync::atomic::Ordering::Relaxed) {
            app.db().execute("UPDATE team_source_watch SET checked=0 WHERE user_id=?1 AND enabled=1",[user])?;
        }
        Ok(())
    })
}
pub(super) type Result<T> = std::result::Result<T, Failure>;
fn check_stamp(app:&Shared,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<()> {
    if let Some(stamp)=stamp{tokio::task::block_in_place(|| -> Result<()> {let db=app.reader()?;stamp.check(&db).map_err(|e|Failure::at(409,e))})?;}Ok(())
}

#[derive(Debug)]
pub(crate) struct Failure { pub status: u16, pub message: String }
impl Failure {
    pub(super) fn bad(message: impl Into<String>) -> Self { Self { status: 400, message: message.into() } }
    pub(super) fn at(status: u16, message: impl Into<String>) -> Self { Self { status, message: message.into() } }
}
impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self { Self::at(500, e.to_string()) }
}
impl From<String> for Failure { fn from(e: String) -> Self { Self::bad(e) } }

pub(crate) struct Context { pub base: String, pub token: String, pub user: i64, pub secret: StaticSecret }
impl Context {
    fn load(app: &Shared) -> Result<Self> {
        let auth=crate::enterprise::session::Auth::load(app).map_err(|e|Failure::at(e.status,e.message))?;
        tokio::task::block_in_place(||{
            if crate::team::view(&*app.reader()?)["me"].as_i64()!=Some(auth.user) {return Err(Failure::at(409,"团队身份正在更新，请刷新团队"))}
            Ok(())
        })?;
        let secret=crate::enterprise::session::device(app).map_err(Failure::bad)?;
        Ok(Self{base:auth.base,token:auth.token,user:auth.user,secret})
    }
    fn public(&self)->String { B64.encode(x25519_dalek::PublicKey::from(&self.secret).as_bytes()) }
    pub(super) async fn call(&self, operation:&str, mut body:Value)->Result<Value> {
        body["token"]=json!(self.token);
        let (status,value)=crate::enterprise::transport::post(&self.base,&format!("/api/v1/team/{operation}"),body).await.map_err(|e|Failure::at(e.status,e.message))?;
        crate::enterprise::transport::success(status,value).map_err(|e|Failure::at(e.status,e.message))
    }
}

pub(super) fn rows(app:&Shared,sql:&str,args:impl rusqlite::Params)->Result<Vec<Value>> {
    tokio::task::block_in_place(|| {
        Ok(store::rows(&*app.reader()?,sql,args)?.into_iter().map(Value::Object).collect())
    })
}
pub(super) fn string<'a>(v:&'a Value,key:&str)->Result<&'a str> { v[key].as_str().filter(|s|!s.is_empty()).ok_or_else(||Failure::bad(format!("缺少{key}"))) }
fn own_key(ctx:&Context,row:&Value)->Result<[u8;32]> {
    if row["own_pub"]!=ctx.public() { return Err(Failure::at(409,"本机设备钥匙已改变，请重新确认来源共享")) }
    carry::unwrap(&ctx.secret,&parse(row["key_wrap"].as_str().unwrap_or("{}"))?).map_err(Failure::bad)
}
fn unpack(key:&[u8;32],ct:&str)->Result<Value> {
    serde_json::from_slice(&carry::unpack_bounded(key,ct,128*1024).map_err(Failure::bad)?).map_err(|_|Failure::bad("共享内容格式不正确"))
}
fn watch(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<()> {
    tokio::task::block_in_place(|| {
        let db=app.reader()?;
        let project=crate::team::object(&db,team,obj).ok_or_else(||Failure::at(403,"你不是该项目的参与人"))?;
        if project["meta"]["readable"]!=true { return Err(Failure::at(403,"你不是该项目的参与人")) }
        if db.query_row("SELECT enabled FROM team_source_watch WHERE user_id=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj],|r|r.get::<_,bool>(0)).optional()?.unwrap_or(false){return Ok(())}
        drop(db);
        app.db().execute("INSERT INTO team_source_watch(user_id,team_id,object_id) VALUES (?1,?2,?3) ON CONFLICT(user_id,team_id,object_id) DO UPDATE SET enabled=1",params![ctx.user,team,obj])?;
        Ok(())
    })
}
fn project_scope(app:&Shared,project:i64)->Result<Value> {
    tokio::task::block_in_place(|| {
        let db=app.reader()?;
        if !super::bindings::valid_anchor(project){return Err(Failure::bad("来源编号不正确"))}
        if project<0{return super::bindings::scope(&db,project,crate::team::view(&db)["me"].as_i64().unwrap_or(0)).map_err(binding_failure)}
        let shares=parse(&store::setting(&db,"team_shares","{}"))?;
        let share=&shares[format!("project:{project}")];
        if !share["team"].is_string() || !share["obj"].is_string() { return Err(Failure::bad("先将这个项目共享到团队")) }
        let obj=share["parent"].as_str().unwrap_or(share["obj"].as_str().unwrap_or(""));
        Ok(json!({"team":share["team"],"obj":obj,"project":project}))
    })
}
fn forget_project(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<()> {
    tokio::task::block_in_place(|| {
        let db=app.db();let tx=db.unchecked_transaction()?;
        tx.execute("DELETE FROM team_source_message_cache WHERE user_id=?1 AND grant_id IN (SELECT id FROM team_source_received WHERE user_id=?1 AND team_id=?2 AND object_id=?3)",params![ctx.user,team,obj])?;
        tx.execute("DELETE FROM team_source_received WHERE user_id=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj])?;
        tx.execute("DELETE FROM team_project_sources WHERE owner=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj])?;
        tx.commit()?;Ok(())
    })
}

fn actual_provider(app:&Shared,platform:&str)->Result<Option<String>> {
    if platform!="wechat-local"{return Ok(None)}
    tokio::task::block_in_place(||{
        let dir=store::setting(&*app.reader()?,"wechat_local_dir","");
        crate::wechat_local::provider_identity((!dir.is_empty()).then_some(dir.as_str())).map(Some).map_err(|e|Failure::at(409,e))
    })
}
pub(super) fn guard_provider(app:&Shared,ctx:&Context,row:&Value,require_active:bool)->Result<()> {
    let current=actual_provider(app,string(row,"platform")?).ok().flatten();
    tokio::task::block_in_place(||super::check_provider(&app.db(),string(row,"id")?,ctx.user,current.as_deref(),require_active).map_err(|e|Failure::at(409,e)))
}

pub(crate) async fn directory_scoped(app:&Shared,q:&std::collections::HashMap<String,String>,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<Value> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    check_stamp(app,stamp)?;
    let ctx=Context::load(app)?;
    let project=q.get("project").and_then(|s|s.parse::<i64>().ok());
    let scope=if let Some(project)=project {project_scope(app,project)?}else{json!({"team":q.get("team"),"obj":q.get("obj")})};
    let (team,obj)=(string(&scope,"team")?,string(&scope,"obj")?);
    let own=owned_local_grants(app,&ctx,team,obj)?;
    if own.is_empty(){watch(app,&ctx,team,obj)?;}
    let (grants,error)=if q.get("refresh").is_some_and(|s|s=="1") {readable_grants(app,&ctx,team,obj).await?}else{(received(app,&ctx,team,obj)?,None)};
    let authoritative=q.get("refresh").is_some_and(|s|s=="1")&&error.is_none();
    let grants=merge_local_grants(grants,own,authoritative);
    let corporate=tokio::task::block_in_place(||app.reader().ok().and_then(|db|crate::team::object(&db,team,obj))).is_some_and(|o|o["meta"]["authority"]=="enterprise");
    let bound=if corporate {corporate_bound_view(app,ctx.user,team,obj)?}else if let Some(project)=project.filter(|n|*n>0){bound_view(app,ctx.user,project,team,obj)?}else{vec![]};
    WAKE.notify_one();
    Ok(json!({"team":team,"obj":obj,"project":project,"bound":bound,"grants":grants,"offline":error.is_some(),"error":error}))
}

fn bound_view(app:&Shared,user:i64,project:i64,team:&str,obj:&str)->Result<Vec<Value>> {
    tokio::task::block_in_place(|| {
        let db=app.reader()?;
        let raw:String=db.query_row("SELECT convos FROM work_projects WHERE id=?1",[project],|r|r.get(0))?;
        let mut bindings=parse(&raw)?.as_array().cloned().unwrap_or_default();
        for binding in &mut bindings {
            binding["anchor"]=json!(project);
            let name:Option<String>=db.query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2",params![binding["platform"].as_str(),binding["chat_id"].as_str()],|r|r.get(0)).optional()?;
            binding["name"]=json!(name.unwrap_or_else(||binding["chat_id"].as_str().unwrap_or("群聊").into()));
        let local=store::rows(&db,"SELECT id,version,since,state,binding_lost,pending_state,last_error,scan_cursor,acked_cursor,capture_ready FROM team_source_local WHERE project_id=?1 AND owner=?2 AND platform=?3 AND chat_id=?4 AND team_id=?5 AND object_id=?6",params![project,user,binding["platform"].as_str(),binding["chat_id"].as_str(),team,obj])?;
            binding["local"]=local.into_iter().next().map(Value::Object).unwrap_or(Value::Null);
        }
        Ok(bindings)
    })
}

fn binding_failure(message:String)->Failure {
    let status=if message.contains("存储失败"){500}else if message.contains("数量"){429}else if message.contains("没有属于"){404}else if message.contains("参与人"){403}else{409};Failure::at(status,message)
}
fn corporate_bound_view(app:&Shared,user:i64,team:&str,obj:&str)->Result<Vec<Value>> {
    tokio::task::block_in_place(||{
        let db=app.reader()?;let mut bindings=super::bindings::entries(&db,user,team,obj).map_err(binding_failure)?;
        for b in &mut bindings{
            b["local"]=store::rows(&db,"SELECT id,version,since,state,binding_lost,pending_state,last_error,scan_cursor,acked_cursor,capture_ready FROM team_source_local WHERE project_id=?1 AND owner=?2 AND platform=?3 AND chat_id=?4 AND team_id=?5 AND object_id=?6",params![b["anchor"].as_i64(),user,b["platform"].as_str(),b["chat_id"].as_str(),team,obj])?.into_iter().next().map(Value::Object).unwrap_or(Value::Null);
        }Ok(bindings)
    })
}

use rusqlite::OptionalExtension;
fn received(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<Vec<Value>> {
    tokio::task::block_in_place(|| {
        let mut out=vec![];
        for row in rows(app,"SELECT r.*,(SELECT COUNT(*) FROM team_source_message_cache m WHERE m.user_id=r.user_id AND m.grant_id=r.id AND m.version=r.version) AS cached_count,
            EXISTS(SELECT 1 FROM team_source_local l WHERE l.id=r.id AND l.owner=r.user_id AND l.team_id=r.team_id AND l.object_id=r.object_id) AS manageable
            FROM team_source_received r WHERE user_id=?1 AND team_id=?2 AND object_id=?3 ORDER BY checked,id",params![ctx.user,team,obj])? {
            let mut grant=parse(row["grant_json"].as_str().unwrap_or("{}"))?;
            grant.as_object_mut().map(|g|g.remove("wrapped"));
            grant["meta"]=row["meta_json"].as_str().map(parse).transpose()?.unwrap_or(Value::Null);
            grant["waiting_key"]=json!(row["meta_json"].is_null());grant["checked"]=row["checked"].clone();
            grant["cached_count"]=row["cached_count"].clone();
            grant["can_manage"]=json!(row["manageable"]==1 && grant["owner"]==ctx.user);
            out.push(grant);
        }
        Ok(out)
    })
}

fn owned_local_source(app:&Shared,ctx:&Context,team:&str,obj:&str,id:&str)->Result<Option<Value>> {
    let local=rows(app,"SELECT * FROM team_source_local WHERE id=?1 AND owner=?2 AND team_id=?3 AND object_id=?4 AND binding_lost=0 AND state IN ('active','paused')",params![id,ctx.user,team,obj])?.into_iter().next();
    let Some(local)=local else{return Ok(None)};
    if local["own_pub"]!=ctx.public(){return Ok(None)}
    let anchor=local["project_id"].as_i64().ok_or_else(||Failure::at(409,"来源锚点不正确"))?;
    let mapped=project_scope(app,anchor)?;
    if mapped["team"]!=team||mapped["obj"]!=obj{return Ok(None)}
    tokio::task::block_in_place(|| -> Result<()> {
        let db=app.reader()?;
        let project=crate::team::object(&db,team,obj).ok_or_else(||Failure::at(403,"此项目已不可读取"))?;
        if project["meta"]["readable"]!=true{return Err(Failure::at(403,"你不是此项目的参与人"))}
        bound(&db,anchor,string(&local,"platform")?,string(&local,"chat_id")?).map_err(Failure::bad)?;
        Ok(())
    })?;
    if local["platform"]=="wechat-local" {
        let current=actual_provider(app,"wechat-local").ok().flatten();
        if current.as_deref()!=local["provider_id"].as_str()||current.is_none(){guard_provider(app,ctx,&local,false)?;}
    }
    Ok(Some(local))
}

fn local_grant(app:&Shared,local:&Value,known:Option<&Value>)->Result<Value> {
    let mut grant=known.cloned().unwrap_or_else(||json!({"audience_unknown":true,"media":{}}));
    for key in ["id","owner","version","since","state","heartbeat","last_error"]{grant[key]=local[key].clone();}
    let name=tokio::task::block_in_place(||app.reader()?.query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2",params![local["platform"].as_str(),local["chat_id"].as_str()],|r|r.get::<_,String>(0)).optional())?;
    grant["meta"]=json!({"name":name.unwrap_or_else(||local["chat_id"].as_str().unwrap_or("群聊").to_string())});
    grant["read_source"]=json!("local");grant["waiting_key"]=json!(false);grant["can_manage"]=json!(true);
    grant.as_object_mut().map(|g|g.remove("wrapped"));
    Ok(grant)
}

fn owned_local_grants(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<Vec<Value>> {
    let locals=rows(app,"SELECT id FROM team_source_local WHERE owner=?1 AND team_id=?2 AND object_id=?3 AND binding_lost=0 AND state IN ('active','paused')",params![ctx.user,team,obj])?;
    let cached=received(app,ctx,team,obj)?;let mut out=vec![];
    for row in locals {
        let Some(local)=owned_local_source(app,ctx,team,obj,string(&row,"id")?)? else{continue};
        let known=cached.iter().find(|g|g["id"]==local["id"]&&g["version"]==local["version"]);
        out.push(local_grant(app,&local,known)?);
    }
    Ok(out)
}

fn merge_local_grants(mut grants:Vec<Value>,local:Vec<Value>,authoritative:bool)->Vec<Value> {
    for own in local {
        if let Some(index)=grants.iter().position(|g|g["id"]==own["id"]&&g["version"]==own["version"]&&g["state"]!="revoked") {
            let mut merged=grants[index].clone();
            for key in ["read_source","meta","waiting_key","can_manage"]{merged[key]=own[key].clone();}
            grants[index]=merged;
        }else if !authoritative {grants.retain(|g|g["id"]!=own["id"]);grants.push(own);}
    }
    grants
}

// Foreground reads must not wait for native capture, uploads or history downloads.
// Authorize against the service independently, without overwriting the background's
// grant cache with a response that could have arrived out of order.
async fn readable_grants(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<(Vec<Value>,Option<String>)> {
    let _cache=READ_CACHE.lock().await;
    let response=match source_directory(ctx,team,obj).await {
        Ok(value)=>value,
        Err(failure)=>{
            if matches!(failure.status,401|403|404){forget_project(app,ctx,team,obj)?;}
            return if failure.status==502 {Ok((received(app,ctx,team,obj)?,Some(failure.message)))}else{Err(failure)}
        }
    };
    let grants=response["list"].as_array().ok_or_else(||Failure::at(502,"团队来源列表格式不正确"))?;
    prune_received(app,ctx,team,obj,grants)?;
    let cached=received(app,ctx,team,obj)?;
    let owned=rows(app,"SELECT id FROM team_source_local WHERE owner=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj])?;
    let mut out=Vec::with_capacity(grants.len());
    for raw in grants {
        if raw["state"]=="revoked" {continue}
        let id=string(raw,"id")?;
        let version=raw["version"].as_i64().filter(|n|*n>0).ok_or_else(||Failure::at(502,"来源授权缺少版本"))?;
        let previous=cached.iter().find(|g|g["id"]==id);
        if previous.and_then(|g|g["version"].as_i64()).is_some_and(|n|n>version){return Err(Failure::at(409,"来源授权已更新，请重新读取"))}
        let same=previous.filter(|g|g["version"].as_i64()==Some(version));
        let key=if raw["wrapped"].is_object(){carry::unwrap(&ctx.secret,&raw["wrapped"]).ok()}else{None};
        let meta=key.as_ref().map(|key|unpack(key,raw["meta_ct"].as_str().unwrap_or(""))).transpose()?;
        let mut grant=raw.clone();grant.as_object_mut().map(|g|g.remove("wrapped"));
        grant["waiting_key"]=json!(key.is_none());grant["meta"]=meta.unwrap_or(Value::Null);
        grant["checked"]=json!(store::now());
        grant["cached_count"]=same.map(|g|g["cached_count"].clone()).unwrap_or(json!(0));
        grant["downloading"]=same.map(|g|g["downloading"].clone()).unwrap_or(json!(key.is_some()));
        grant["can_manage"]=json!(raw["owner"]==ctx.user&&owned.iter().any(|g|g["id"]==id));
        out.push(grant);
    }
    Ok((out,None))
}

async fn source_directory(ctx:&Context,team:&str,obj:&str)->Result<Value> {
    tokio::time::timeout(std::time::Duration::from_secs(5),ctx.call("source/list",json!({"team":team,"obj":obj}))).await
        .map_err(|_|Failure::at(502,"来源目录连接超时，暂时显示已同步历史"))?
}

fn prune_received(app:&Shared,ctx:&Context,team:&str,obj:&str,grants:&[Value])->Result<()> {
    for grant in grants {
        string(grant,"id")?;
        if grant["version"].as_i64().is_none_or(|n|n<=0)||!matches!(grant["state"].as_str(),Some("active"|"paused"|"revoked")) {
            return Err(Failure::at(502,"来源授权列表格式不正确"))
        }
    }
    tokio::task::block_in_place(||{
        let db=app.db();let tx=db.unchecked_transaction()?;
        let old=store::rows(&tx,"SELECT id,version FROM team_source_received WHERE user_id=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj])?;
        for row in old {
            if !grants.iter().any(|g|g["id"]==row["id"]&&g["version"]==row["version"]&&g["state"]!="revoked") {
                tx.execute("DELETE FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2",params![ctx.user,row["id"].as_str()])?;
                tx.execute("DELETE FROM team_source_received WHERE user_id=?1 AND id=?2",params![ctx.user,row["id"].as_str()])?;
            }
        }
        tx.commit()?;Ok(())
    })
}

pub(crate) async fn act_scoped(app:&Shared,body:&Value,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<Value> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    check_stamp(app,stamp)?;
    if body.get("preview").is_some(){return preview(app,body).await;}
    let ctx=Context::load(app)?;
    act_with_context(app,&ctx,body).await
}
async fn preview(app:&Shared,body:&Value)->Result<Value>{
    let _slot=PREVIEWS.try_acquire().map_err(|_|Failure::at(429,"消息预估正在处理中，请稍后重试"))?;
    let auth=crate::enterprise::session::Auth::load(app).map_err(|e|Failure::at(e.status,e.message))?;
    if let Some(cfg)=body.get("preview") {
        if body.as_object().is_none_or(|m|m.len()!=1)||cfg.as_object().is_none_or(|m|m.keys().any(|k|!["project","platform","chat_id","base","since","audience","media","confirm"].contains(&k.as_str()))){return Err(Failure::bad("共享预估范围字段不正确"))}
        validate_config(cfg)?;let project=cfg["project"].as_i64().unwrap_or(0);let(platform,chat)=(string(cfg,"platform")?,string(cfg,"chat_id")?);let provider=actual_provider(app,platform)?;
        tokio::task::block_in_place(||bound(&app.db(),project,platform,chat))?;let scope=project_scope(app,project)?;let(team,obj)=(string(&scope,"team")?,string(&scope,"obj")?);
        let(status,value)=crate::enterprise::transport::request(&auth.base,reqwest::Method::POST,"/api/v1/team/source/list",Some(&auth.token),Some(json!({"team":team,"obj":obj})),262144).await.map_err(|e|Failure::at(e.status,e.message))?;crate::enterprise::transport::success(status,value).map_err(|e|Failure::at(e.status,e.message))?;
        let estimate=tokio::task::block_in_place(||->Result<Value>{let db=app.reader()?;bound(&db,project,platform,chat)?;if project<0{super::bindings::check_install(&db,&json!({"project_id":project,"owner":auth.user,"team_id":team,"object_id":obj,"provider_id":provider})).map_err(binding_failure)?;}super::preview_estimate(&db,platform,chat,cfg["since"].as_i64().unwrap_or(0),provider.as_deref(),&cfg["media"]).map_err(Failure::bad)})?;
        if actual_provider(app,platform)?!=provider{return Err(Failure::at(409,"预估期间来源账号已改变，请重新读取"))}return Ok(estimate)
    }
    Err(Failure::bad("缺少共享预估范围"))
}
// The HTTP facade verifies the context and retains its namespace lease. In particular,
// stopping local capture must not wait behind the round's network serialization lock.
async fn act_with_context(app:&Shared,ctx:&Context,body:&Value)->Result<Value> {
    if let Some(binding)=body.get("binding") {
        if body.as_object().is_none_or(|m|m.len()!=1)||binding.as_object().is_none_or(|m|m.keys().any(|k|!["team","obj","chat_id","name","confirm"].contains(&k.as_str())))||binding["confirm"]!=true{return Err(Failure::bad("请确认本机来源绑定"))}
        let (team,obj)=(string(binding,"team")?,string(binding,"obj")?);
        if ["chat_id","name"].iter().any(|k|binding[*k].as_str().is_none_or(|s|s.trim().is_empty()||s.chars().count()>300)){return Err(Failure::bad("群聊编号或名称不正确"))}
        let identity=tokio::task::block_in_place(||crate::enterprise::session::private_identity(&app.db())).map_err(|e|Failure::at(e.status,e.message))?.ok_or_else(||Failure::at(403,"请先连接企业服务"))?;
        if !crate::enterprise::project_commands::writable(&identity){return Err(Failure::at(403,"当前身份或企业许可只允许阅读"))}
        let _lock=SERIAL.lock().await;watch(app,&ctx,team,obj)?;
        ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
        let provider=actual_provider(app,"wechat-local")?.ok_or_else(||Failure::at(409,"微信来源账号不可用"))?;
        return tokio::task::block_in_place(||super::bindings::bind(&app.db(),ctx.user,binding,&provider).map_err(binding_failure))
    }
    if let Some(binding)=body.get("unbind") {
        if body.as_object().is_none_or(|m|m.len()!=1)||binding.as_object().is_none_or(|m|m.keys().any(|k|!["anchor","confirm"].contains(&k.as_str())))||binding["confirm"]!=true{return Err(Failure::bad("请确认停止本机来源绑定"))}
        let anchor=binding["anchor"].as_i64().filter(|n|*n<0&&super::bindings::valid_anchor(*n)).ok_or_else(||Failure::bad("企业来源编号不正确"))?;
        let result=tokio::task::block_in_place(||super::bindings::unbind(&app.db(),ctx.user,anchor).map_err(binding_failure))?;WAKE.notify_one();return Ok(result)
    }
    if let Some(state)=body.get("state") {
        let row=queue_state(app,&ctx,state)?;
        let _lock=SERIAL.lock().await;finish_state(app,&ctx,&row).await?;WAKE.notify_one();return Ok(json!({"ok":true}));
    }
    if let Some(cfg)=body.get("configure") {
        validate_config(cfg)?;
        let project=cfg["project"].as_i64().unwrap_or(0);let(platform,chat)=(string(cfg,"platform")?,string(cfg,"chat_id")?);
        tokio::task::block_in_place(|| bound(&app.db(),project,platform,chat))?;
        tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET state='paused',pending_state='paused' WHERE owner=?1 AND project_id=?2 AND platform=?3 AND chat_id=?4 AND state<>'revoked'",params![ctx.user,project,platform,chat]))?;
        let _lock=SERIAL.lock().await;return configure(app,&ctx,cfg).await;
    }
    Err(Failure::bad("请选择来源范围或同步状态"))
}
pub(crate) async fn refresh_scoped(app:&Shared,body:&Value,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<Value> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    check_stamp(app,stamp)?;
    let _lock=SERIAL.lock().await;let ctx=Context::load(app)?;
    if body["now"]==true { round_with(app,&ctx).await?; }
    else {
        let (team,obj)=(string(body,"team")?,string(body,"obj")?);watch(app,&ctx,team,obj)?;
        round_with(app,&ctx).await?;sync_project(app,&ctx,team,obj).await?;
    }
    Ok(json!({"ok":true}))
}

async fn configure(app:&Shared,ctx:&Context,cfg:&Value)->Result<Value> {
    validate_config(cfg)?;
    let project=cfg["project"].as_i64().filter(|n|super::bindings::valid_anchor(*n)).ok_or_else(||Failure::bad("缺少来源编号"))?;
    let (platform,chat)=(string(cfg,"platform")?,string(cfg,"chat_id")?);
    let provider=actual_provider(app,platform)?;
    tokio::task::block_in_place(|| bound(&app.db(),project,platform,chat))?;
    let scope=project_scope(app,project)?;let (team,obj)=(string(&scope,"team")?,string(&scope,"obj")?);watch(app,ctx,team,obj)?;
    if project<0 {tokio::task::block_in_place(||super::bindings::check_install(&app.db(),&json!({"project_id":project,"owner":ctx.user,"team_id":team,"object_id":obj,"provider_id":provider}))).map_err(binding_failure)?;}
    let source=hash(format!("{platform}:{chat}"));
    let pending=rows(app,"SELECT * FROM team_source_intents WHERE user_id=?1 AND team_id=?2 AND object_id=?3 AND source=?4",params![ctx.user,team,obj,source])?.into_iter().next();
    if pending.is_none() {
        let list=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
        let current=list["list"].as_array().into_iter().flatten().find(|g|g["source"]==source&&g["owner"]==ctx.user);
        if current.map(|g|g["version"].as_i64().unwrap_or(0)).unwrap_or(0)!=cfg["base"].as_i64().unwrap_or(0) {return Err(Failure::at(409,"共享范围已更新，请重新读取"))}
        let since=cfg["since"].as_i64().filter(|n|*n>=0&&*n<=store::now()).ok_or_else(||Failure::bad("历史起点不正确"))?;
        let name=tokio::task::block_in_place(|| if project<0 {app.db().query_row("SELECT name FROM team_project_sources WHERE id=?1",[-project],|r|r.get::<_,String>(0)).optional()}else{app.db().query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2",params![platform,chat],|r|r.get::<_,String>(0)).optional()})?.unwrap_or_else(||chat.into());
        let key=carry::random::<32>();let own_public=x25519_dalek::PublicKey::from(&ctx.secret);
        let wrapped=carry::wrap(&ctx.secret,own_public.as_bytes(),&key);
        let request=json!({"team":team,"obj":obj,"source":source,"base":cfg["base"].as_i64().unwrap_or(0),"since":since,
            "audience":cfg["audience"],"media":cfg["media"].as_object().cloned().unwrap_or_default(),"meta_ct":carry::pack(&key,&json!({"name":name,"platform":platform}))?});
        tokio::task::block_in_place(|| -> Result<()> {
        let db=app.db();let tx=db.unchecked_transaction()?;
        tx.execute("INSERT INTO team_source_intents(user_id,team_id,object_id,source,project_id,platform,chat_id,request,key_wrap,own_pub,created,provider_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",params![ctx.user,team,obj,source,project,platform,chat,request.to_string(),wrapped.to_string(),ctx.public(),store::now(),provider])?;
        tx.execute("UPDATE team_source_local SET state='paused' WHERE owner=?1 AND project_id=?2 AND platform=?3 AND chat_id=?4 AND state<>'revoked'",params![ctx.user,project,platform,chat])?;
        tx.commit()?;
        Ok(())
        })?;
    } else {
        let request=parse(pending.as_ref().unwrap()["request"].as_str().unwrap_or("{}"))?;
        if request["since"]!=cfg["since"] || request["audience"]!=cfg["audience"] || request["media"]!=cfg["media"] {
            return Err(Failure::at(409,"上一次范围更新尚未确认，请先重试原来的范围"));
        }
    }
    let intent=rows(app,"SELECT * FROM team_source_intents WHERE user_id=?1 AND team_id=?2 AND object_id=?3 AND source=?4",params![ctx.user,team,obj,source])?.into_iter().next().ok_or_else(||Failure::at(409,"范围更新已改变"))?;
    let grant=finish_intent(app,ctx,&intent).await?;
    let sync_error=sync_project(app,ctx,team,obj).await.err().map(|e|e.message);
    WAKE.notify_one();Ok(json!({"ok":true,"grant":grant,"sync_pending":sync_error.is_some(),"sync_error":sync_error}))
}

fn validate_config(cfg:&Value)->Result<()> {
    if cfg["confirm"]!=true {return Err(Failure::bad("请先确认共享范围"))}
    if cfg["project"].as_i64().is_none_or(|n|!super::bindings::valid_anchor(n)) || cfg["since"].as_i64().is_none_or(|n|n<0||n>store::now()) {return Err(Failure::bad("项目或历史起点不正确"))}
    let media=cfg["media"].as_object().ok_or_else(||Failure::bad("附件范围不正确"))?;
    if media.iter().any(|(k,v)|!matches!(k.as_str(),"images"|"files"|"audio"|"video")||!v.is_boolean()) {return Err(Failure::bad("附件范围不正确"))}
    if !cfg["audience"].is_null() && cfg["audience"].as_array().is_none_or(|a|a.is_empty()||a.len()>500||a.iter().any(|v|v.as_i64().is_none_or(|n|n<=0))) {return Err(Failure::bad("接收成员不正确"))}
    Ok(())
}

fn drop_intent(app:&Shared,ctx:&Context,intent:&Value)->Result<()> {
    tokio::task::block_in_place(|| {
        app.db().execute("DELETE FROM team_source_intents WHERE user_id=?1 AND team_id=?2 AND object_id=?3 AND source=?4",
            params![ctx.user,intent["team_id"].as_str(),intent["object_id"].as_str(),intent["source"].as_str()])?;Ok(())
    })
}
async fn finish_intent(app:&Shared,ctx:&Context,intent:&Value)->Result<Value> {
    if intent["own_pub"]!=ctx.public() {return Err(Failure::at(409,"设备钥匙已改变，原范围更新无法恢复"))}
    let request=parse(intent["request"].as_str().unwrap_or("{}"))?;
    let (team,obj)=(string(&request,"team")?,string(&request,"obj")?);
    let list=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
    let found=list["list"].as_array().into_iter().flatten().find(|g|g["source"]==request["source"]&&g["owner"]==ctx.user);
    let matches=|g:&Value| ["source","since","audience","media","meta_ct"].iter().all(|k|g[*k]==request[*k]);
    let invalidated=tokio::task::block_in_place(|| store::count(&app.db(),"SELECT COUNT(*) FROM team_source_intents WHERE user_id=?1 AND team_id=?2 AND object_id=?3 AND source=?4 AND binding_lost=1",params![ctx.user,team,obj,request["source"].as_str()]))?>0;
    let provider_matches=||intent["platform"]!="wechat-local" || actual_provider(app,"wechat-local").ok().flatten().is_some_and(|p|intent["provider_id"]==p);
    let lost=invalidated || !provider_matches() || intent["binding_lost"]==1 || tokio::task::block_in_place(|| bound(&app.db(),intent["project_id"].as_i64().unwrap_or(0),intent["platform"].as_str().unwrap_or(""),intent["chat_id"].as_str().unwrap_or(""))).is_err();
    if lost {
        if let Some(g)=found.filter(|g|matches(g)&&g["state"]!="revoked") {
            ctx.call("source/state",json!({"team":team,"obj":obj,"id":g["id"],"version":g["version"],"state":"paused"})).await?;
        }
        drop_intent(app,ctx,intent)?;
        return Err(Failure::at(409,"绑定在范围更新期间改变，来源已停发，请重新确认共享范围"));
    }
    let grant=if let Some(g)=found.filter(|g|matches(g)&&g["state"]!="revoked"&&g["version"].as_i64()==request["base"].as_i64().map(|n|n+1)) {
        g.clone()
    } else {
        match ctx.call("source/grant",request.clone()).await {
            Ok(result)=>result["grant"].clone(),
            Err(failure)=>{
                if matches!(failure.status,400|403|404|409|413) {drop_intent(app,ctx,intent)?;}
                return Err(failure);
            }
        }
    };
    let mut cfg=grant.clone();
    for k in ["project_id","platform","chat_id","key_wrap","own_pub","provider_id"] {cfg[k]=intent[k].clone();}
    cfg["key_wrap"]=parse(intent["key_wrap"].as_str().unwrap_or("{}"))?;
    // A binding can be removed while the remote request is in flight. Re-read the durable
    // marker before installing a grant, including when the same chat has already been rebound.
    let provider_still_matches=provider_matches();
    let installed=tokio::task::block_in_place(|| -> Result<bool> {
        let db=app.db();
        let current=store::rows(&db,"SELECT binding_lost FROM team_source_intents WHERE user_id=?1 AND team_id=?2 AND object_id=?3 AND source=?4",params![ctx.user,team,obj,request["source"].as_str()])?.into_iter().next();
        if !provider_still_matches || current.as_ref().is_none_or(|r|r["binding_lost"]==1) || bound(&db,intent["project_id"].as_i64().unwrap_or(0),intent["platform"].as_str().unwrap_or(""),intent["chat_id"].as_str().unwrap_or("")).is_err() {Ok(false)}
        else {install_local(&db,&cfg)?;Ok(true)}
    })?;
    if !installed {
        ctx.call("source/state",json!({"team":team,"obj":obj,"id":grant["id"],"version":grant["version"],"state":"paused"})).await?;
        drop_intent(app,ctx,intent)?;return Err(Failure::at(409,"绑定已改变，来源已暂停，请重新确认范围"));
    }
    drop_intent(app,ctx,intent)?;
    Ok(grant)
}

#[cfg(test)]
async fn transition(app:&Shared,ctx:&Context,body:&Value)->Result<Value> {
    let row=queue_state(app,ctx,body)?;
    finish_state(app,ctx,&row).await?;WAKE.notify_one();Ok(json!({"ok":true}))
}
fn queue_state(app:&Shared,ctx:&Context,body:&Value)->Result<Value> {
    tokio::task::block_in_place(|| {
        if body["confirm"]!=true {return Err(Failure::bad("请确认来源同步状态"))}
        let id=string(body,"id")?;
        let row=rows(app,"SELECT * FROM team_source_local WHERE id=?1 AND owner=?2",params![id,ctx.user])?.into_iter().next().ok_or_else(||Failure::at(403,"只能管理本人授权的来源"))?;
        if body["version"]!=row["version"] {return Err(Failure::at(409,"授权版本已改变，请重新读取"))}
        let state=string(body,"state")?;
        if !matches!(state,"active"|"paused"|"revoked") {return Err(Failure::bad("同步状态不正确"))}
        if row["state"]=="revoked" {return Err(Failure::at(409,"撤销后须重新确认共享范围"))}
        if state=="active" {
        guard_provider(app,ctx,&row,false)?;
            if row["binding_lost"]==1 {return Err(Failure::at(409,"绑定已改变，请重新确认共享范围"))}
            bound(&app.db(),row["project_id"].as_i64().unwrap_or(0),string(&row,"platform")?,string(&row,"chat_id")?)?;
        }
        {
            let db=app.db();let tx=db.unchecked_transaction()?;
            tx.execute("UPDATE team_source_local SET state=?1,pending_state=?2 WHERE id=?3 AND owner=?4",params![if state=="revoked" {"revoked"}else{"paused"},state,id,ctx.user])?;
            if state=="revoked" {tx.execute("DELETE FROM team_source_outbox WHERE grant_id=?1",[id])?;}
            tx.commit()?;
        }
        Ok(rows(app,"SELECT * FROM team_source_local WHERE id=?1 AND owner=?2",params![id,ctx.user])?.remove(0))
    })
}
async fn finish_state(app:&Shared,ctx:&Context,row:&Value)->Result<()> {
    let (team,obj,id)=(string(row,"team_id")?,string(row,"object_id")?,string(row,"id")?);
    let target=string(row,"pending_state")?;
    let request=json!({"team":team,"obj":obj,"id":id,"version":row["version"],"state":target});
    let response=match ctx.call("source/state",request.clone()).await {
        Ok(result)=>result,
        Err(failure) if failure.status==409=>{
            let listed=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
            let g=listed["list"].as_array().into_iter().flatten().find(|g|g["id"]==id&&g["owner"]==ctx.user).ok_or_else(||Failure::at(403,"来源授权已不可管理"))?;
            if target=="active" && g["version"]!=row["version"] {return Err(Failure::at(409,"授权已在其他设备更新，请重新确认范围"))}
            if g["state"]==target {json!({"version":g["version"],"state":g["state"]})}
            else {ctx.call("source/state",json!({"team":team,"obj":obj,"id":id,"version":g["version"],"state":target})).await?}
        }
        Err(failure)=>return Err(failure),
    };
    let changed=tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET state=?1,version=?2,pending_state=NULL,last_error=CASE WHEN binding_lost=1 OR (?1='paused' AND capture_ready=0 AND platform='wechat-local') THEN last_error ELSE NULL END WHERE id=?3 AND owner=?4 AND pending_state=?1",
        params![target,response["version"].as_i64(),id,ctx.user]))?;
    if changed==0 {return Err(Failure::at(409,"绑定或同步状态在请求期间改变，请重新读取"))}
    if target=="revoked" {tokio::task::block_in_place(|| app.db().execute("DELETE FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2",params![ctx.user,id]))?;}
    Ok(())
}

/// 每个来源上次读到会话表的哪个「最后一条」、什么时候读的（来源编号#版本）
static CAUGHT_UP: std::sync::Mutex<std::collections::BTreeMap<String,(i64,i64)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// 会话里没有新消息。会话表里没有它（0）照旧读；5 分钟还是读一次，兜住同一秒又来的一条、看门狗漏掉的变化
fn unchanged(read:Option<(i64,i64)>,last:i64,now:i64)->bool {last>0&&read.is_some_and(|(seen,at)|seen==last&&now-at<300)}

async fn send_source(app:&Shared,ctx:&Context,local:&Value)->Result<()> {
    let (team,obj,id)=(string(local,"team_id")?,string(local,"object_id")?,string(local,"id")?);
    let key=own_key(ctx,local)?;
    guard_provider(app,ctx,local,true)?;
    let scope=project_scope(app,local["project_id"].as_i64().unwrap_or(0));
    if !scope.as_ref().is_ok_and(|s|s["team"]==team && s["obj"]==obj) {
        tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='项目已停止共享或共享位置已改变' WHERE id=?1",[id]))?;
        return Err(Failure::at(409,"项目已停止共享或共享位置已改变，来源已停发"));
    }
    tokio::task::block_in_place(|| -> Result<()> {
        bound(&app.db(),local["project_id"].as_i64().unwrap_or(0),string(local,"platform")?,string(local,"chat_id")?).map_err(Failure::bad)
    })?;
    if local["platform"]=="wechat-local" && !tokio::task::block_in_place(|| crate::wechat_local::chats_on(&app.db())) {return Ok(())}
    let state=ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;
    let listed=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
    let grant=listed["list"].as_array().into_iter().flatten().find(|g|g["id"]==id).ok_or_else(||Failure::at(403,"来源授权已不再可见"))?;
    if grant["version"]!=local["version"] || grant["state"]!="active" {
        tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET state='paused',last_error='授权已改变，请重新读取共享范围' WHERE id=?1",[id]))?;
        return Err(Failure::at(409,"授权版本或同步状态已改变"));
    }
    let members=tokio::task::block_in_place(|| app.read(|db| crate::team::object(db,team,obj))).map(|p|p["meta"]["members"].clone()).unwrap_or(json!([]));
    let audience=grant["audience"].as_array();
    let mut wraps=vec![];
    for device in state["devices"].as_array().into_iter().flatten() {
        let Some(user)=device["user"].as_i64() else {continue};
        let participating=members.as_array().into_iter().flatten().any(|m|m["user"]==user);
        if !participating || (user!=ctx.user && audience.is_some_and(|a|!a.iter().any(|u|u.as_i64()==Some(user)))) {continue}
        let Some(public)=device["pub"].as_str().and_then(|p|B64.decode(p).ok()).and_then(|v|<[u8;32]>::try_from(v).ok()) else {continue};
        wraps.push(json!({"install_id":device["install_id"],"pub":device["pub"],"wrapped":carry::wrap(&ctx.secret,&public,&key)}));
    }
    if !wraps.is_empty() {ctx.call("source/wrap",json!({"team":team,"obj":obj,"id":id,"version":local["version"],"wraps":wraps})).await?;}
    if local["platform"]=="wechat-local" {
        let app=app.clone();let chat=string(local,"chat_id")?.to_string();let since=local["since"].as_i64().unwrap_or(0);
        let provider=string(local,"provider_id")?.to_string();let ready=local["capture_ready"]==1;
        let grant_id=id.to_string();let version=local["version"].as_i64().unwrap_or(0);let owner=ctx.user;
        tokio::task::spawn_blocking(move||->std::result::Result<(),String>{
            let dir=store::setting(&app.db(),"wechat_local_dir","");
            let (pinned,actual)=crate::wechat_local::provider_directory((!dir.is_empty()).then_some(dir.as_str()))?;
            if actual!=provider {super::check_provider(&app.db(),&grant_id,owner,Some(&actual),true)?;return Err("微信来源账号已变化".into())}
            let directory=pinned.to_str().ok_or("微信目录无法读取")?;
            // 没有新消息就不读微信库：这一轮每 5 秒跑一次，原来每次都把通讯录和最近 2000 条整份读一遍，两个来源就常年占掉三成 CPU
            let last=app.reader().map(|db|crate::follows::last_time(&db,&chat)).map_err(|e|e.to_string())?;let mark=format!("{grant_id}#{version}");
            if ready&&unchanged(CAUGHT_UP.lock().unwrap_or_else(|p|p.into_inner()).get(&mark).copied(),last,store::now()) {return Ok(())}
            let anchor=app.reader().and_then(|db|db.query_row("SELECT COALESCE(MAX(ts),?3) FROM wechat_message_refs WHERE chat_id=?1 AND provider_id=?2",params![chat,provider,since],|r|r.get::<_,i64>(0))).map_err(|e|e.to_string())?.max(since);
            let mut fresh=crate::wechat_local::chat_cached(&app.data,Some(directory),&chat,2000,true)?;
            let recent=fresh["messages"].as_array().cloned().unwrap_or_default();
            if needs_history(&recent,anchor,since,ready) {
                fresh=crate::wechat_local::chat_cached(&app.data,Some(directory),&chat,1_000_000,true)?;
                if fresh["messages"].as_array().is_some_and(|m|m.len()>=1_000_000&&m.first().and_then(|m|m["ts"].as_i64()).is_some_and(|t|t>=since)) {
                    app.db().execute("UPDATE team_source_local SET state='paused',pending_state='paused',last_error='历史范围超过本机单次读取上限，请调整共享起点' WHERE id=?1 AND version=?2",params![grant_id,version]).map_err(|e|e.to_string())?;
                    return Err("历史尚未完整读取，已暂停；请调整共享起点后重试".into())
                }
            }
            // 历史已读完（ready）就只入库锚点（库里最新一条）起的新消息：原来每分钟把最近 2000 条整批重写，拿着库锁 1~8 秒，成品 / 项目页全跟着等（慢库锁日志）
            let floor=if ready{anchor}else{since};
            let messages:Vec<Value>=fresh["messages"].as_array().into_iter().flatten().filter(|m|m["ts"].as_i64().is_some_and(|ts|ts>=floor)).cloned().collect();
            if let Some(changed)=messages.iter().find(|m|m["_provider"]!=provider){
                super::check_provider(&app.db(),&grant_id,owner,changed["_provider"].as_str(),true)?;
                return Err("原生采集期间微信来源账号变化，未混入其他账号消息".into())
            }
            crate::wechat_local::ingest_msgs(&app.db(),&chat,fresh["name"].as_str().unwrap_or(&chat),&messages).map_err(|e|e.to_string())?;
            app.db().execute("UPDATE team_source_local SET capture_ready=1 WHERE id=?1 AND version=?2 AND provider_id=?3 AND state='active'",params![grant_id,version,provider]).map_err(|e|e.to_string())?;
            // 真读到了最后那条才算读完：会话表先更新、消息晚一步落库时，下一轮接着读
            if fresh["messages"].as_array().and_then(|m|m.last()).and_then(|m|m["ts"].as_i64()).is_some_and(|ts|ts>=last) {
                CAUGHT_UP.lock().unwrap_or_else(|p|p.into_inner()).insert(mark,(last,store::now()));
            }
            Ok(())
        }).await.map_err(|_|Failure::at(500,"来源采集任务中断"))?.map_err(|e|Failure::at(409,e))?;
    }
    for _ in 0..10 {
        guard_provider(app,ctx,local,true)?;
        let packet=tokio::task::block_in_place(||prepare_batch(&app.db(),id,ctx.user,&key))?;
        let Some(packet)=packet else {break};
        match ctx.call("source/batch",packet.clone()).await {
            Ok(_)=>tokio::task::block_in_place(|| acknowledge(&app.db(),id,ctx.user,packet["version"].as_i64().unwrap_or(0),packet["batch_id"].as_str().unwrap_or("")))?,
            Err(failure)=>{
                tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_outbox SET attempts=attempts+1,last_error=?1 WHERE grant_id=?2 AND batch_id=?3",params![failure.message,id,packet["batch_id"].as_str()]))?;
                return Err(failure);
            }
        }
    }
    super::media::pump(app,ctx,local,&key,grant).await?;
    ctx.call("source/heartbeat",json!({"team":team,"obj":obj,"id":id,"version":local["version"]})).await?;
    Ok(())
}

fn needs_history(recent:&[Value],anchor:i64,since:i64,ready:bool)->bool {
    recent.len()>=2000&&recent.first().and_then(|m|m["ts"].as_i64()).is_some_and(|oldest|oldest>=if ready{anchor}else{since})
}

async fn sync_project(app:&Shared,ctx:&Context,team:&str,obj:&str)->Result<()> {
    let cache=READ_CACHE.lock().await;
    let list=match source_directory(ctx,team,obj).await {
        Ok(list)=>list,
        Err(failure)=>{if matches!(failure.status,401|403|404){forget_project(app,ctx,team,obj)?;}return Err(failure)}
    };
    let grants=list["list"].as_array().ok_or_else(||Failure::at(502,"团队来源列表格式不正确"))?;
    prune_received(app,ctx,team,obj,grants)?;
    let mut downloads=vec![];
    for grant in grants {
        if grant["state"]=="revoked" {continue}
        let id=string(grant,"id")?;let version=grant["version"].as_i64().ok_or_else(||Failure::at(502,"来源授权缺少版本"))?;
        let key=if grant["wrapped"].is_object() {carry::unwrap(&ctx.secret,&grant["wrapped"]).ok()}else{None};
        let meta=key.as_ref().map(|key|unpack(key,grant["meta_ct"].as_str().unwrap_or(""))).transpose()?;
        tokio::task::block_in_place(|| -> Result<()> {
            let db=app.db();let tx=db.unchecked_transaction()?;
            tx.execute("DELETE FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2 AND (version<>?3 OR ?4=1)",params![ctx.user,id,version,key.is_none() as i64])?;
            let mut pending_grant=grant.clone();pending_grant["downloading"]=json!(key.is_some());
            tx.execute("INSERT INTO team_source_received(user_id,id,team_id,object_id,version,grant_json,key_wrap,meta_json,checked) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
                ON CONFLICT(user_id,id) DO UPDATE SET version=excluded.version,grant_json=excluded.grant_json,key_wrap=excluded.key_wrap,meta_json=excluded.meta_json,checked=excluded.checked",
                params![ctx.user,id,team,obj,version,pending_grant.to_string(),grant["wrapped"].is_object().then(||grant["wrapped"].to_string()),meta.as_ref().map(Value::to_string),store::now()])?;
            tx.commit()?;
            Ok(())
        })?;
        let Some(key)=key else {continue};
        downloads.push((grant.clone(),key));
    }
    drop(cache);
    for (grant,key) in downloads {
        let id=string(&grant,"id")?;let version=grant["version"].as_i64().unwrap();
        let mut downloading=true;
        for _ in 0..10 {
            let after:i64=tokio::task::block_in_place(|| app.db().query_row("SELECT COALESCE(MAX(seq),0) FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2 AND version=?3",params![ctx.user,id,version],|r|r.get(0)))?;
            let page=match ctx.call("source/messages",json!({"team":team,"obj":obj,"id":id,"after_seq":after,"size":200})).await {
                Ok(page)=>page,
                Err(failure)=>{if matches!(failure.status,401|403|404){forget_project(app,ctx,team,obj)?;}return Err(failure)}
            };
            if page["grant"]["version"].as_i64()!=Some(version) {return Err(Failure::at(409,"读取期间授权已更新，请重试"))}
            let messages=page["list"].as_array().ok_or_else(||Failure::at(502,"共享消息格式不正确"))?;
            let mut decoded=vec![];
            for message in messages {
                let data=tokio::task::block_in_place(||unpack(&key,string(message,"ct")?))?;
                if data["message_id"]!=message["message_id"] || data["ts"]!=message["ts"] || data["ts"].as_i64().unwrap_or(-1)<grant["since"].as_i64().unwrap_or(0) {
                    return Err(Failure::at(403,"消息不符合当前授权范围"));
                }
                if message["seq"].as_i64().is_none_or(|n|n<=after) || !data["text"].is_string() {return Err(Failure::at(502,"共享消息字段不正确"))}
                let captured=if data["captured_at"].is_null(){None}else{
                    Some(data["captured_at"].as_i64().filter(|n|*n>=0&&*n<=store::now()+300).ok_or_else(||Failure::at(403,"消息采集时间不正确"))?)
                };
                // A source can be modified by its sender. Encryption alone does not authorize
                // arbitrary attachment fields or local paths; the receiver applies the same scope.
                let clean=json!({"message_id":data["message_id"],"ts":data["ts"],"captured_at":captured,
                    "server_at":message["created"].as_i64().filter(|n|*n>=0),"received_at":store::now(),"text":data["text"],
                    "nickname":data["nickname"].as_str().unwrap_or(""),"self":data["self"]==true,
                    "type":data["type"].as_str().filter(|s|s.chars().count()<=20).unwrap_or("其他"),
                    "url":data["url"].as_str().and_then(crate::wechat_local::safe_message_url),
                    "link_source":data["link_source"].as_str().filter(|s|s.chars().count()<=200)});
                decoded.push((message,clean));
            }
            tokio::task::block_in_place(|| -> Result<()> {
                let db=app.db();let tx=db.unchecked_transaction()?;
                let current=store::count(&tx,"SELECT COUNT(*) FROM team_source_received WHERE user_id=?1 AND id=?2 AND version=?3",params![ctx.user,id,version])?;
                if current==0 {return Err(Failure::at(409,"来源授权已更新，停止写入旧版本历史"))}
                for (message,data) in decoded {
                    tx.execute("INSERT OR IGNORE INTO team_source_message_cache(user_id,grant_id,version,seq,message_id,ts,data) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                        params![ctx.user,id,version,message["seq"].as_i64(),message["message_id"].as_str(),message["ts"].as_i64(),data.to_string()])?;
                }
                tx.commit()?;
                Ok(())
            })?;
            if messages.len()<200 {downloading=false;break}
        }
        tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_received SET grant_json=json_set(grant_json,'$.downloading',json(?1)) WHERE user_id=?2 AND id=?3 AND version=?4",params![downloading.to_string(),ctx.user,id,version]))?;
    }
    tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_watch SET checked=?1,last_error=NULL WHERE user_id=?2 AND team_id=?3 AND object_id=?4",params![store::now(),ctx.user,team,obj]))?;
    Ok(())
}

fn cached_message(row:&Value)->Result<Value> {
    let mut message=parse(row["data"].as_str().unwrap_or("{}")).map_err(|_|Failure::at(500,"共享消息缓存损坏，请重新同步"))?;
    if !message.is_object(){return Err(Failure::at(500,"共享消息缓存格式不正确，请重新同步"))}
    for field in ["captured_at","server_at","received_at"]{if message.get(field).is_none(){message[field]=Value::Null;}}
    message["seq"]=row["seq"].clone();Ok(message)
}

pub(crate) async fn media_get_scoped(app:&Shared,q:&std::collections::HashMap<String,String>,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<super::MediaReply> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    check_stamp(app,stamp)?;
    let _lock=SERIAL.lock().await;let ctx=Context::load(app)?;
    let value=|key:&str|q.get(key).map(String::as_str).filter(|s|!s.is_empty()).ok_or_else(||Failure::bad(format!("缺少{key}")));
    let (team,obj,id,message)=(value("team")?,value("obj")?,value("id")?,value("message_id")?);
    watch(app,&ctx,team,obj)?;
    super::media::receive(&ctx,team,obj,id,message,q.get("object").map(String::as_str)).await
}

pub(crate) async fn messages_scoped(app:&Shared,q:&std::collections::HashMap<String,String>,stamp:Option<&crate::enterprise::namespace::Stamp>)->Result<Value> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    check_stamp(app,stamp)?;
    let ctx=Context::load(app)?;
    let (team,obj,id)=(q.get("team").ok_or_else(||Failure::bad("缺少团队"))?,q.get("obj").ok_or_else(||Failure::bad("缺少项目"))?,q.get("id").ok_or_else(||Failure::bad("缺少来源"))?);
    let expected=q.get("version").map(|v|v.parse::<i64>()).transpose().map_err(|_|Failure::bad("来源版本不正确"))?;
    if expected.is_some_and(|v|v<=0){return Err(Failure::bad("来源版本不正确"))}
    if q.get("latest").is_some_and(|v|!matches!(v.as_str(),"0"|"1")){return Err(Failure::bad("最新页参数不正确"))}
    if let Some(local)=owned_local_source(app,&ctx,team,obj,id)?.filter(|local|expected.is_none_or(|v|local["version"].as_i64()==Some(v))) {
        let page=q.get("page").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("分页不正确"))?.unwrap_or(1);
        let size=q.get("size").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("分页不正确"))?.unwrap_or(20);
        let high=q.get("high_water_seq").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("消息水位不正确"))?;
        if page<1||page>1_000_000{return Err(Failure::bad("分页不正确"))}
        let page=if q.get("latest").is_some_and(|v|v=="1"){0}else{page};
        let mut result=tokio::task::block_in_place(|| -> Result<Value> {super::local_page(&*app.reader()?,&local,page,size,high).map_err(Failure::bad)})?;
        let known=received(app,&ctx,team,obj)?.into_iter().find(|g|g["id"]==*id&&g["version"]==local["version"]);
        result["grant"]=local_grant(app,&local,known.as_ref())?;
        return Ok(result)
    }
    watch(app,&ctx,team,obj)?;
    let (grants,error)=readable_grants(app,&ctx,team,obj).await?;
    let grant=match grants.into_iter().find(|g|g["id"]==*id) {
        Some(grant)=>grant,
        None=>return Err(Failure::at(403,"此群聊未共享给你，或共享已撤销")),
    };
    if expected.is_some_and(|v|grant["version"].as_i64()!=Some(v)){return Err(Failure::at(409,"来源授权已更新，请重新读取"))}
    if grant["waiting_key"]==true {return Err(Failure::at(409,"正在等待来源电脑递交共享钥匙"))}
    let page=q.get("page").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("分页不正确"))?.unwrap_or(1);
    let size=q.get("size").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("分页不正确"))?.unwrap_or(20);
    if page<1||page>1_000_000||!(1..=200).contains(&size) {return Err(Failure::bad("分页不正确"))}
    let version=grant["version"].as_i64().unwrap_or(0);
    let max:i64=tokio::task::block_in_place(|| app.db().query_row("SELECT COALESCE(MAX(seq),0) FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2 AND version=?3",params![ctx.user,id,version],|r|r.get(0)))?;
    let high=q.get("high_water_seq").map(|s|s.parse::<i64>()).transpose().map_err(|_|Failure::bad("消息水位不正确"))?.unwrap_or(max);
    if high<0 {return Err(Failure::bad("消息水位不正确"))}
    let total=tokio::task::block_in_place(|| store::count(&app.db(),"SELECT COUNT(*) FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2 AND version=?3 AND seq<=?4",params![ctx.user,id,version,high]))?;
    let page=if q.get("latest").is_some_and(|v|v=="1"){((total+size-1)/size).max(1)}else{page};
    let items=rows(app,"SELECT seq,data FROM team_source_message_cache WHERE user_id=?1 AND grant_id=?2 AND version=?3 AND seq<=?4 ORDER BY seq LIMIT ?5 OFFSET ?6",params![ctx.user,id,version,high,size,(page-1)*size])?
        .iter().map(cached_message).collect::<Result<Vec<_>>>()?;
    WAKE.notify_one();
    Ok(json!({"list":items,"total":total,"page":page,"size":size,"high_water_seq":high,"grant":grant,"offline":error.is_some(),"error":error,"read_source":"shared"}))
}

async fn round_with(app:&Shared,ctx:&Context)->Result<()> {
    let mut errors=vec![];
    for intent in rows(app,"SELECT * FROM team_source_intents WHERE user_id=?1 ORDER BY created",[ctx.user])? {
        if let Err(failure)=finish_intent(app,ctx,&intent).await {errors.push(failure.message);}
    }
    for local in rows(app,"SELECT * FROM team_source_local WHERE owner=?1",[ctx.user])? {
        let result=if local["pending_state"].is_string() {finish_state(app,ctx,&local).await}
            else if local["state"]=="active" {send_source(app,ctx,&local).await}else{Ok(())};
        if let Err(failure)=result {
            tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET last_error=?1,state=CASE WHEN ?4=403 THEN 'paused' ELSE state END WHERE id=?2 AND owner=?3",params![failure.message,local["id"].as_str(),ctx.user,failure.status]))?;
            errors.push(failure.message);
        } else if local["last_error"].is_string()&&!local["pending_state"].is_string() {
            // 这一轮通了就清掉旧报错：原来只在发出新消息时才清，断一次网又没新消息，提示就一直挂着
            tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_local SET last_error=NULL WHERE id=?1 AND owner=?2 AND state='active' AND binding_lost=0",params![local["id"].as_str(),ctx.user]))?;
        }
    }
    for project in rows(app,"SELECT * FROM team_source_watch WHERE user_id=?1 AND enabled=1",[ctx.user])? {
        let (team,obj)=(string(&project,"team_id")?,string(&project,"object_id")?);
        let has_sources=tokio::task::block_in_place(|| store::count(&app.db(),"SELECT COUNT(*) FROM team_source_received WHERE user_id=?1 AND team_id=?2 AND object_id=?3",params![ctx.user,team,obj]))?>0;
        let interval=if has_sources {5}else{60};
        if project["checked"].as_i64().unwrap_or(0)>store::now()-interval {continue}
        if let Err(failure)=sync_project(app,ctx,team,obj).await {
            tokio::task::block_in_place(|| app.db().execute("UPDATE team_source_watch SET last_error=?1,checked=?2,enabled=CASE WHEN ?6=403 THEN 0 ELSE enabled END WHERE user_id=?3 AND team_id=?4 AND object_id=?5",params![failure.message,store::now(),ctx.user,team,obj,failure.status]))?;
            errors.push(failure.message);
        }
    }
    if errors.is_empty() {Ok(())}else{Err(Failure::at(502,errors.join("；")))}
}
pub(crate) async fn run(app:Shared) {
    if crate::demo::on() {return}
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    loop {
        {
        let _scope=crate::enterprise::namespace::read_lease().await;
        let user=tokio::task::block_in_place(||{
            let db=app.db();match crate::enterprise::session::private_identity(&db) {
                Ok(Some(identity))=>identity.user_id,
                Ok(None)=>crate::account::load(&db).and_then(|v|v["uid"].as_i64()).unwrap_or(0),
                Err(_)=>0,
            }
        });
        let subscribed=user>0&&tokio::task::block_in_place(|| store::count(&app.db(),"SELECT (SELECT COUNT(*) FROM team_source_local WHERE owner=?1 AND (state='active' OR pending_state IS NOT NULL))+(SELECT COUNT(*) FROM team_source_watch WHERE user_id=?1 AND enabled=1)+(SELECT COUNT(*) FROM team_source_intents WHERE user_id=?1)",[user])).unwrap_or(0)>0;
        if subscribed {
            let _lock=SERIAL.lock().await;
            if let Ok(ctx)=Context::load(&app) {let _=consume_notification(&app,ctx.user);let _=round_with(&app,&ctx).await;}
        }
        }
        tokio::select!{_=tokio::time::sleep(std::time::Duration::from_secs(5))=>{},_=WAKE.notified()=>{}}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{BufRead,BufReader},process::{Child,Command,Stdio},sync::Arc,path::PathBuf};

    struct NodeServer { child: Child, base:String }
    impl NodeServer {
        fn start()->Self {
            let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../worker/test-support/source-fixture.mjs");
            assert!(script.is_file()); // Keep a normal drive path; Node's entry loader rejects Windows extended paths.
            let mut command=Command::new("node");command.arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
            #[cfg(windows)] {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
            let mut child=command.spawn().unwrap();
            let mut line=String::new();let stdout=child.stdout.take().unwrap();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            let ready:Value=serde_json::from_str(&line).unwrap();assert_eq!(ready["database"],":memory:");
            eprintln!("TM-SB2 isolated HTTP fixture: {line}");
            Self{child,base:format!("http://127.0.0.1:{}",ready["port"].as_u64().unwrap())}
        }
        async fn control(&self,body:Value){
            let response=reqwest::Client::builder().no_proxy().build().unwrap().post(format!("{}/fixture/control",self.base)).body(body.to_string()).send().await.unwrap();
            assert!(response.status().is_success());
        }
    }
    impl Drop for NodeServer {fn drop(&mut self){
        self.child.stdin.take();
        for _ in 0..100 {if self.child.try_wait().ok().flatten().is_some(){eprintln!("TM-SB2 fixture PID {} exited",self.child.id());return}std::thread::sleep(std::time::Duration::from_millis(10));}
        let _=self.child.kill();let _=self.child.wait();eprintln!("TM-SB2 fixture PID {} stopped by its own guard",self.child.id());
    }}
    struct Data {app:Option<Shared>,path:PathBuf}
    impl Data {
        fn new(user:i64)->Self{
            let path=std::env::temp_dir().join(format!("nuttle-source-client-{}",hex::encode(carry::random::<12>())));
            std::fs::create_dir(&path).unwrap();eprintln!("TM-SB2 isolated app database: {}",path.display());
            let mut data=Self{app:None,path};
            data.app=Some(Arc::new(store::open(data.path.clone()).unwrap()));
            let app=data.app();let team="a".repeat(24);let obj="b".repeat(24);
            {
                let db=app.db();
                store::set_setting(&db,"teams",&json!({"me":user,"teams":[{"id":team,"name":"Fixture team","owner":1,"role":if user==1{"owner"}else{"member"},"members":[{"user":1,"nick":"A","left":null},{"user":2,"nick":"B","left":null},{"user":3,"nick":"C","left":null}]}]}).to_string()).unwrap();
                let members=json!([{"user":1,"role":"lead"},{"user":2,"role":"member"},{"user":3,"role":"member"}]);
                db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,count,ver,updated) VALUES (?1,?2,'project','Fixture project','{}',1,1,'participants',1,?3,3,1,1)",params![team,obj,members.to_string()]).unwrap();
                if user==1 {
                    store::set_setting(&db,"team_shares",&json!({"project:1":{"team":team,"obj":obj,"members":[1,2,3]}}).to_string()).unwrap();
                    db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES (1,'Fixture project',?1,1,1)",[json!([{"platform":"fixture-chat","chat_id":"group-a"},{"platform":"fixture-chat","chat_id":"group-b"}]).to_string()]).unwrap();
                    db.execute("INSERT INTO work_convos(platform,chat_id,name,enabled,since,cursor,created,updated) VALUES ('fixture-chat','group-a','Fixture group A',1,0,0,1,1)",[]).unwrap();
                }
            }
            data
        }
        fn app(&self)->&Shared{self.app.as_ref().unwrap()}
    }
    impl Drop for Data {fn drop(&mut self){self.app.take();let result=std::fs::remove_dir_all(&self.path);eprintln!("TM-SB2 app removed: {} = {}",self.path.display(),!self.path.exists());if !std::thread::panicking(){result.unwrap();}}}
    fn context(server:&NodeServer,user:i64)->Context{
        Context{base:server.base.clone(),token:user.to_string().repeat(64),user,secret:StaticSecret::from([user as u8;32])}
    }
    fn put_message(app:&Shared,id:&str,chat:&str,ts:i64,text:&str){
        app.db().execute("INSERT INTO entities(platform,kind,id,source,data) VALUES ('fixture-chat','message',?1,'fixture',?2)",params![id,json!({"chat_id":chat,"create_time":ts,"content":text,"nickname":"Fixture sender","type":"文本"}).to_string()]).unwrap();
    }
    fn count(app:&Shared,table:&str)->i64{store::count(&app.db(),&format!("SELECT COUNT(*) FROM {table}"),[]).unwrap()}

    #[test]
    fn reads_wechat_only_when_the_chat_moved() {
        assert!(!unchanged(None,100,1000),"没读过要读");
        assert!(unchanged(Some((100,1000)),100,1299),"没有新消息");
        assert!(!unchanged(Some((100,1000)),101,1001),"又来了一条");
        assert!(!unchanged(Some((100,1000)),100,1300),"5 分钟兜底读一次");
        assert!(!unchanged(Some((0,1000)),0,1001),"会话表里没有它，照旧读");
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn local_corporate_unbind_does_not_wait_for_an_inflight_source_round()->Result<()>{
        let _scope=crate::enterprise::namespace::read_lease().await;let data=Data::new(1);let team="a".repeat(24);let obj="b".repeat(24);
        data.app().db().execute("UPDATE team_cache SET authority='enterprise',enterprise_meta='{\"state\":\"active\"}'",[])?;
        let anchor=super::super::bindings::bind(&data.app().db(),1,&json!({"team":team,"obj":obj,"chat_id":"group-a","name":"Stop fixture"}),&"d".repeat(64)).unwrap()["anchor"].as_i64().unwrap();
        let mut cfg=local_config(&"c".repeat(24),&obj);cfg["project_id"]=json!(anchor);cfg["platform"]=json!("wechat-local");cfg["provider_id"]=json!("d".repeat(64));install_local(&data.app().db(),&cfg)?;
        data.app().db().execute("INSERT INTO team_source_outbox(grant_id,version,batch_id,payload,through_cursor,created) VALUES (?1,1,'pending','opaque',0,1)",["c".repeat(24)])?;
        let ctx=Context{base:"http://127.0.0.1:1".into(),token:"unused-fixture".into(),user:1,secret:StaticSecret::from([1;32])};
        let round=SERIAL.lock().await;
        let result=tokio::time::timeout(std::time::Duration::from_secs(1),act_with_context(data.app(),&ctx,&json!({"unbind":{"anchor":anchor,"confirm":true}}))).await.expect("local stop must not wait for the source round")?;
        assert_eq!(result["ok"],true);assert_eq!(count(data.app(),"team_source_outbox"),0);assert!(super::super::bound(&data.app().db(),anchor,"wechat-local","group-a").is_err());drop(round);Ok(())
    }

    // Owned protocol fixture below factory authorization; no real WeChat account/keys.
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn own_source_reads_locally_while_upload_and_writer_are_busy_without_network()->Result<()> {
        let data=Data::new(1);let team="a".repeat(24);let obj="b".repeat(24);let id="c".repeat(24);
        let ctx=Context{base:"http://127.0.0.1:1".into(),token:"unused-offline-fixture".into(),user:1,secret:StaticSecret::from([1;32])};
        install_local(&data.app().db(),&local_config(&id,&obj))?;
        put_message(data.app(),"local","group-a",100,"not yet uploaded");put_message(data.app(),"other","group-b",100,"not in this project source");
        let upload=SERIAL.lock().await;let metadata=READ_CACHE.lock().await;
        let writer=data.app().db();
        let own=owned_local_source(data.app(),&ctx,&team,&obj,&id)?.expect("origin is available without the cloud");
        let page=super::super::local_page(&*data.app().reader()?,&own,1,50,None).map_err(Failure::bad)?;
        assert_eq!(page["total"],1);assert_eq!(page["list"][0]["text"],"not yet uploaded");
        let other=Context{base:ctx.base.clone(),token:ctx.token.clone(),user:2,secret:StaticSecret::from([2;32])};
        assert!(owned_local_source(data.app(),&other,&team,&obj,&id)?.is_none());
        let another_device=Context{base:ctx.base.clone(),token:ctx.token.clone(),user:1,secret:StaticSecret::from([2;32])};
        assert!(owned_local_source(data.app(),&another_device,&team,&obj,&id)?.is_none());
        drop(writer);drop(metadata);drop(upload);assert_eq!(count(data.app(),"team_source_received"),0);Ok(())
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn foreground_grant_reads_do_not_wait_for_history_upload_and_recheck_access()->Result<()> {
        let server=NodeServer::start();let a=Data::new(1);let b=Data::new(2);
        let ca=context(&server,1);let cb=context(&server,2);let team="a".repeat(24);let obj="b".repeat(24);
        for ctx in [&ca,&cb]{ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;}
        let result=configure(a.app(),&ca,&json!({"project":1,"platform":"fixture-chat","chat_id":"group-a","since":100,"audience":null,"media":{},"base":0,"confirm":true})).await?;
        let id=string(&result["grant"],"id")?.to_string();
        put_message(a.app(),"foreground","group-a",100,"already synchronized history");
        let local=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);
        send_source(a.app(),&ca,&local).await?;sync_project(b.app(),&cb,&team,&obj).await?;
        let upload=SERIAL.lock().await;
        let (grants,error)=tokio::time::timeout(std::time::Duration::from_secs(2),readable_grants(b.app(),&cb,&team,&obj)).await.expect("a foreground read must not wait for the upload lock")?;
        assert!(error.is_none());assert_eq!(grants.len(),1);assert_eq!(grants[0]["cached_count"],1);
        assert_eq!(grants[0]["waiting_key"],false);assert!(grants[0].get("wrapped").is_none());
        ca.call("source/state",json!({"team":team,"obj":obj,"id":id,"version":1,"state":"revoked"})).await?;
        let (grants,error)=tokio::time::timeout(std::time::Duration::from_secs(2),readable_grants(b.app(),&cb,&team,&obj)).await.expect("revocation checks must not wait for upload")?;
        assert!(error.is_none());assert!(grants.is_empty(),"a readable old cache cannot bypass a freshly revoked source");
        assert_eq!(count(b.app(),"team_source_message_cache"),0,"confirmed revocation also removes offline history");
        drop(upload);Ok(())
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn corporate_negative_anchor_shares_ciphertext_without_a_personal_project()->Result<()>{
        let server=NodeServer::start();let a=Data::new(1);let b=Data::new(2);let ca=context(&server,1);let cb=context(&server,2);let team="a".repeat(24);let obj="b".repeat(24);
        let native=a.path.join("wxid_corporate_fixture/db_storage");std::fs::create_dir_all(native.join("message")).unwrap();
        let provider=crate::wechat_local::provider_identity(Some(native.to_str().unwrap())).unwrap();
        {let db=a.app().db();store::set_setting(&db,"team_shares","{}").unwrap();db.execute("DELETE FROM work_projects",[])?;db.execute("DELETE FROM work_convos",[])?;store::set_setting(&db,"wechat_local_dir",native.to_str().unwrap()).unwrap();
        db.execute("UPDATE team_cache SET authority='enterprise',enterprise_meta='{\"state\":\"active\"}',data=?1",[json!({"authority":"enterprise","name":"Corporate","items":[]}).to_string()])?;}
        let anchor=super::super::bindings::bind(&a.app().db(),1,&json!({"team":team,"obj":obj,"chat_id":"group-a","name":"Corporate source"}),&provider).unwrap()["anchor"].as_i64().unwrap();
        for ctx in [&ca,&cb]{ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;}
        let configured=configure(a.app(),&ca,&json!({"project":anchor,"platform":"wechat-local","chat_id":"group-a","since":100,"audience":[2],"media":{},"base":0,"confirm":true})).await?;let grant=configured["grant"].clone();let id=string(&grant,"id")?;
        let local=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);let key=own_key(&ca,&local)?;
        let state=ca.call("state",json!({"team":team,"pub":ca.public()})).await?;let mut wraps=vec![];
        for device in state["devices"].as_array().unwrap(){if !matches!(device["user"].as_i64(),Some(1|2)){continue}let public=<[u8;32]>::try_from(B64.decode(device["pub"].as_str().unwrap()).unwrap()).unwrap();wraps.push(json!({"install_id":device["install_id"],"pub":device["pub"],"wrapped":carry::wrap(&ca.secret,&public,&key)}));}
        ca.call("source/wrap",json!({"team":team,"obj":obj,"id":id,"version":1,"wraps":wraps})).await?;
        let message=json!({"chat_id":"group-a","create_time":100,"content":"Authorized corporate group message","nickname":"Owned fixture","type":"文本"});
        a.app().db().execute("INSERT INTO entities(platform,kind,id,source,data) VALUES ('wechat-local','message','corporate-message','fixture',?1)",[message.to_string()])?;
        a.app().db().execute("INSERT INTO wechat_message_refs(chat_id,entity_id,server_id,provider_id,captured_at,ts,locator) VALUES ('group-a','corporate-message','100',?1,100,100,?2)",params![provider,message.to_string()])?;
        let packet=prepare_batch(&a.app().db(),id,1,&key)?.unwrap();assert_eq!(packet["messages"].as_array().unwrap().len(),1);assert!(!packet.to_string().contains("Authorized corporate"));ca.call("source/batch",packet).await?;
        sync_project(b.app(),&cb,&team,&obj).await?;let received=rows(b.app(),"SELECT data FROM team_source_message_cache",[])?;assert_eq!(parse(received[0]["data"].as_str().unwrap())?["text"],"Authorized corporate group message");
        assert_eq!(count(a.app(),"work_projects"),0);assert_eq!(count(a.app(),"work_convos"),0);
        super::super::bindings::unbind(&a.app().db(),1,anchor).unwrap();let stopped=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);finish_state(a.app(),&ca,&stopped).await?;
        sync_project(b.app(),&cb,&team,&obj).await?;assert_eq!(count(b.app(),"team_source_message_cache"),1);
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"revoked","confirm":true})).await?;sync_project(b.app(),&cb,&team,&obj).await?;assert_eq!(count(b.app(),"team_source_message_cache"),0);Ok(())
    }

    #[test]
    fn source_notifications_bypass_idle_delay_for_only_the_current_account(){
        let data=Data::new(1);
        data.app().db().execute("INSERT INTO team_source_watch(user_id,team_id,object_id,checked) VALUES (1,'t','o',100),(2,'t','o',100)",[]).unwrap();
        wake();consume_notification(data.app(),1).unwrap();
        let values=rows(data.app(),"SELECT checked FROM team_source_watch ORDER BY user_id",[]).unwrap();
        assert_eq!(values[0]["checked"],0);assert_eq!(values[1]["checked"],100);
    }

    fn local_config(id:&str,obj:&str)->Value {
        let secret=StaticSecret::from([1;32]);let public=x25519_dalek::PublicKey::from(&secret);
        json!({"id":id,"team_id":"a".repeat(24),"object_id":obj,"project_id":1,"platform":"fixture-chat","chat_id":"group-a",
            "owner":1,"version":1,"since":100,"state":"active","own_pub":B64.encode(public.as_bytes()),"key_wrap":carry::wrap(&secret,public.as_bytes(),&[3;32])})
    }
    #[test]
    fn directory_selects_current_destination_and_only_source_device_can_manage()->Result<()> {
        let data=Data::new(1);let old="c".repeat(24);let current="e".repeat(24);let team="a".repeat(24);let obj="b".repeat(24);
        let mut old_cfg=local_config(&old,&"d".repeat(24));old_cfg["state"]=json!("paused");install_local(&data.app().db(),&old_cfg)?;
        install_local(&data.app().db(),&local_config(&current,&obj))?;
        let bound=bound_view(data.app(),1,1,&team,&obj)?;
        assert_eq!(bound[0]["local"]["id"],current);assert!(bound[1]["local"].is_null());
        for user in [1,2] {
            data.app().db().execute("INSERT INTO team_source_received(user_id,id,team_id,object_id,version,grant_json,meta_json,checked) VALUES (?1,?2,?3,?4,1,?5,'{}',1)",params![user,current,team,obj,json!({"id":current,"owner":1,"version":1}).to_string()])?;
            let ctx=Context{base:"https://fixture.invalid".into(),token:String::new(),user,secret:StaticSecret::from([user as u8;32])};
            assert_eq!(received(data.app(),&ctx,&team,&obj)?[0]["can_manage"],user==1);
        }
        Ok(())
    }
    #[test]
    fn unsharing_or_moving_a_project_stops_its_source_without_rebinding()->Result<()> {
        let data=Data::new(1);let id="c".repeat(24);let obj="b".repeat(24);let team="a".repeat(24);
        let mut cfg=local_config(&id,&obj);install_local(&data.app().db(),&cfg)?;
        put_message(data.app(),"a","group-a",100,"pending text");prepare_batch(&data.app().db(),&id,1,&[3;32])?;
        store::set_setting(&data.app().db(),"team_shares",&json!({"project:1":{"team":team,"obj":"d".repeat(24)}}).to_string())?;
        assert!(prepare_batch(&data.app().db(),&id,1,&[3;32]).is_err());assert_eq!(count(data.app(),"team_source_outbox"),0);
        store::set_setting(&data.app().db(),"team_shares",&json!({"project:1":{"team":team,"obj":obj}}).to_string())?;
        assert!(install_local(&data.app().db(),&cfg).is_err());cfg["version"]=json!(2);install_local(&data.app().db(),&cfg)?;
        data.app().db().execute("DELETE FROM settings WHERE k='team_shares'",[])?;
        assert!(prepare_batch(&data.app().db(),&id,1,&[3;32]).is_err());Ok(())
    }

    #[tokio::test(flavor="multi_thread")]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn two_clients_sync_real_ciphertext_with_lost_responses_and_revocation()->Result<()>{
        let server=NodeServer::start();let a=Data::new(1);let b=Data::new(2);let c=Data::new(3);
        let ca=context(&server,1);let cb=context(&server,2);let cc=context(&server,3);let team="a".repeat(24);let obj="b".repeat(24);
        for ctx in [&ca,&cb,&cc]{ctx.call("state",json!({"team":team,"pub":ctx.public()})).await.unwrap();}
        let cfg=json!({"project":1,"platform":"fixture-chat","chat_id":"group-a","since":100,"audience":null,"media":{},"base":0,"confirm":true});
        server.control(json!({"drop_grant":true})).await;
        let failure=configure(a.app(),&ca,&cfg).await.unwrap_err();assert_eq!(failure.status,502);assert_eq!(count(a.app(),"team_source_intents"),1);
        let configured=configure(a.app(),&ca,&cfg).await.unwrap();assert_eq!(count(a.app(),"team_source_intents"),0);
        let id=configured["grant"]["id"].as_str().unwrap().to_string();
        assert_eq!(ca.call("source/list",json!({"team":team,"obj":obj})).await.unwrap()["list"].as_array().unwrap().len(),1);
        put_message(a.app(),"old","group-a",99,"before authorized history");
        put_message(a.app(),"a","group-a",100,"authorized original A");put_message(a.app(),"b","group-a",100,"authorized original B");
        a.app().db().execute("UPDATE entities SET first_seen=123 WHERE id='a'",[])?;
        a.app().db().execute("UPDATE entities SET data=json_set(data,'$.url','https://example.test/group','$.link_source','群内链接') WHERE id='a'",[])?;
        put_message(a.app(),"other","group-b",100,"other group remains private");put_message(a.app(),"private","private-chat",100,"private chat remains private");
        let local=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);
        server.control(json!({"drop_batch":true})).await;
        assert_eq!(send_source(a.app(),&ca,&local).await.unwrap_err().status,502);
        let persisted=rows(a.app(),"SELECT payload FROM team_source_outbox",[])?.remove(0)["payload"].clone();
        assert!(!persisted.as_str().unwrap().contains("authorized original"));
        send_source(a.app(),&ca,&local).await.unwrap();assert_eq!(count(a.app(),"team_source_outbox"),0);
        sync_project(b.app(),&cb,&team,&obj).await.unwrap();sync_project(c.app(),&cc,&team,&obj).await.unwrap();
        assert_eq!(count(b.app(),"team_source_message_cache"),2);
        let data=rows(b.app(),"SELECT data FROM team_source_message_cache ORDER BY seq",[])?.into_iter().map(|r|parse(r["data"].as_str().unwrap()).unwrap()).collect::<Vec<_>>();
        assert_eq!(data[0]["text"],"authorized original A");assert_eq!(data[1]["text"],"authorized original B");
        assert_eq!(data[0]["captured_at"],123);assert!(data[1]["captured_at"].is_null());
        assert_eq!(data[0]["url"],"https://example.test/group");assert_eq!(data[0]["link_source"],"群内链接");
        assert!(data[0]["server_at"].as_i64().is_some());assert!(data[0]["received_at"].as_i64().is_some());
        // A read retry must not make an old message appear newly received.
        b.app().db().execute("UPDATE team_source_message_cache SET data=json_set(data,'$.received_at',123)",[])?;
        sync_project(b.app(),&cb,&team,&obj).await?;
        let received=rows(b.app(),"SELECT data FROM team_source_message_cache ORDER BY seq",[])?;
        assert_eq!(parse(received[0]["data"].as_str().unwrap())?["received_at"],123);
        server.control(json!({"network_down":true})).await;
        assert_eq!(sync_project(b.app(),&cb,&team,&obj).await.unwrap_err().status,502);assert_eq!(count(b.app(),"team_source_message_cache"),2);
        server.control(json!({"network_down":false})).await;
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"paused","confirm":true})).await.unwrap();
        sync_project(b.app(),&cb,&team,&obj).await.unwrap();assert_eq!(count(b.app(),"team_source_message_cache"),2);
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"active","confirm":true})).await.unwrap();
        server.control(json!({"remove_user":2})).await;
        assert_eq!(sync_project(b.app(),&cb,&team,&obj).await.unwrap_err().status,403);assert_eq!(count(b.app(),"team_source_message_cache"),0);
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"revoked","confirm":true})).await.unwrap();
        sync_project(c.app(),&cc,&team,&obj).await.unwrap();assert_eq!(count(c.app(),"team_source_message_cache"),0);
        assert_eq!(count(c.app(),"team_source_received"),0);
        server.control(json!({"drop_sync_list":true})).await;
        let mut next=cfg.clone();next["base"]=json!(2);
        let saved=configure(a.app(),&ca,&next).await.unwrap();
        assert_eq!(saved["grant"]["version"],3);assert_eq!(saved["sync_pending"],true);
        assert!(saved["sync_error"].is_string());assert_eq!(count(a.app(),"team_source_intents"),0);
        Ok(())
    }

    #[test]
    fn legacy_cached_timeline_is_unknown_without_invented_receive_times(){
        let legacy=cached_message(&json!({"seq":1,"data":json!({"text":"old","ts":100}).to_string()})).unwrap();
        for field in ["captured_at","server_at","received_at"]{assert!(legacy.get(field).unwrap().is_null());}
        let known=cached_message(&json!({"seq":2,"data":json!({"text":"new","ts":100,"received_at":123}).to_string()})).unwrap();
        assert_eq!(known["received_at"],123);assert_eq!(known["seq"],2);
        assert_eq!(cached_message(&json!({"seq":3,"data":"[]"})).unwrap_err().status,500);
    }

    #[test]
    fn first_native_capture_covers_scope_even_when_recent_entities_already_exist(){
        let recent=vec![json!({"ts":150});2000];
        assert!(needs_history(&recent,999,100,false));
        assert!(!needs_history(&recent,999,100,true));
        assert!(needs_history(&recent,140,100,true));
        assert!(!needs_history(&recent,999,200,false));
        assert!(!needs_history(&recent[..1999],100,100,false));
    }

    #[tokio::test(flavor="multi_thread")]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn lost_native_grant_response_cannot_rebind_to_a_switched_provider()->Result<()> {
        let server=NodeServer::start();let data=Data::new(1);let ctx=context(&server,1);let team="a".repeat(24);let obj="b".repeat(24);
        let a=data.path.join("wxid_fixturea_1111").join("db_storage");
        let b=data.path.join("wxid_fixtureb_2222").join("db_storage");
        for dir in [&a,&b]{std::fs::create_dir_all(dir.join("message")).unwrap();}
        {
            let db=data.app().db();
            store::set_setting(&db,"wechat_local_dir",a.to_str().unwrap())?;
            db.execute("UPDATE work_projects SET convos=?1 WHERE id=1",[json!([{"platform":"wechat-local","chat_id":"filehelper"}]).to_string()])?;
        }
        ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;
        let cfg=json!({"project":1,"platform":"wechat-local","chat_id":"filehelper","since":100,"audience":null,"media":{},"base":0,"confirm":true});
        server.control(json!({"drop_grant":true})).await;
        assert_eq!(configure(data.app(),&ctx,&cfg).await.unwrap_err().status,502);
        assert_eq!(count(data.app(),"team_source_intents"),1);
        store::set_setting(&data.app().db(),"wechat_local_dir",b.to_str().unwrap())?;
        assert_eq!(configure(data.app(),&ctx,&cfg).await.unwrap_err().status,409);
        let grants=ctx.call("source/list",json!({"team":team,"obj":obj})).await?;
        assert_eq!(grants["list"][0]["state"],"paused");assert_eq!(count(data.app(),"team_source_local"),0);
        assert_eq!(count(data.app(),"team_source_intents"),0);
        Ok(())
    }

    #[tokio::test(flavor="multi_thread")]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn encrypted_media_four_types_roundtrip_without_native_access_on_members()->Result<()> {
        let server=NodeServer::start();let a=Data::new(1);let _b=Data::new(2);let _c=Data::new(3);
        let ca=context(&server,1);let cb=context(&server,2);let cc=context(&server,3);let team="a".repeat(24);let obj="b".repeat(24);
        for ctx in [&ca,&cb,&cc]{ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;}
        let cfg=json!({"project":1,"platform":"fixture-chat","chat_id":"group-a","since":100,"audience":[2],
            "media":{"images":true,"audio":true,"video":true,"files":true},"base":0,"confirm":true});
        let configured=configure(a.app(),&ca,&cfg).await?;let grant=configured["grant"].clone();let id=string(&grant,"id")?;
        let local=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);let key=own_key(&ca,&local)?;
        let examples=[("images","image/png",b"opaque PNG transport fixture".to_vec()),
            ("audio","audio/wav",crate::silk::wav(&[0,1,-1,400,-400])),
            ("video","video/mp4",b"opaque MP4 transport fixture".to_vec()),
            ("files","application/octet-stream",b"must-never-be-plaintext-private-file\0binary".to_vec())];
        for (kind,_,_) in &examples{put_message(a.app(),kind,"group-a",100,kind);}
        send_source(a.app(),&ca,&local).await?;
        for (kind,mime,bytes) in &examples{
            let message=super::super::wire_id("fixture-chat",None,"group-a",kind,None);
            tokio::task::block_in_place(||super::super::media::enqueue(a.app(),&local,kind,&message,100,kind,&key,bytes,"共享附件.bin",mime))?;
        }
        let stored=rows(a.app(),"SELECT manifest FROM team_source_media_upload",[])?;
        assert!(!serde_json::to_string(&stored).unwrap().contains("共享附件"));
        assert!(!serde_json::to_string(&rows(a.app(),"SELECT ct FROM team_source_media_parts",[])?).unwrap().contains("must-never-be-plaintext"));
        super::super::media::pump(a.app(),&ca,&local,&key,&grant).await?;
        assert_eq!(rows(a.app(),"SELECT COUNT(*) AS n FROM team_source_media_upload WHERE state='ready'",[])?.remove(0)["n"],4);
        assert_eq!(count(a.app(),"team_source_media_parts"),0);
        for (kind,_,bytes) in &examples{
            let message=super::super::wire_id("fixture-chat",None,"group-a",kind,None);
            let listing=super::super::media::receive(&cb,&team,&obj,id,&message,None).await?;
            let object=match listing{super::super::MediaReply::List(v)=>v["list"][0]["object"].as_str().unwrap().to_string(),_=>panic!("directory expected")};
            match super::super::media::receive(&cb,&team,&obj,id,&message,Some(&object)).await?{
                super::super::MediaReply::File{bytes:got,name,inline,..}=>{assert_eq!(&got,bytes);assert_eq!(name,"共享附件.bin");assert_eq!(inline,*kind!="files");},_=>panic!("bytes expected"),
            }
            assert_eq!(super::super::media::receive(&cc,&team,&obj,id,&message,Some(&object)).await.err().unwrap().status,403);
        }
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"paused","confirm":true})).await?;
        let message=super::super::wire_id("fixture-chat",None,"group-a","files",None);
        assert!(super::super::media::receive(&cb,&team,&obj,id,&message,None).await.is_ok());
        transition(a.app(),&ca,&json!({"id":id,"version":1,"state":"revoked","confirm":true})).await?;
        assert_eq!(super::super::media::receive(&cb,&team,&obj,id,&message,None).await.err().unwrap().status,403);
        assert_eq!(count(a.app(),"team_source_media_upload"),0);
        Ok(())
    }

    #[tokio::test(flavor="multi_thread")]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    async fn media_queue_resumes_partial_staging_reopen_and_lost_remote_responses()->Result<()> {
        let server=NodeServer::start();let mut a=Data::new(1);let _b=Data::new(2);let ca=context(&server,1);let cb=context(&server,2);
        let team="a".repeat(24);let obj="b".repeat(24);for ctx in [&ca,&cb]{ctx.call("state",json!({"team":team,"pub":ctx.public()})).await?;}
        let cfg=json!({"project":1,"platform":"fixture-chat","chat_id":"group-a","since":100,"audience":null,"media":{"files":true},"base":0,"confirm":true});
        let configured=configure(a.app(),&ca,&cfg).await?;let grant=configured["grant"].clone();let id=string(&grant,"id")?;
        let local=rows(a.app(),"SELECT * FROM team_source_local",[])?.remove(0);let key=own_key(&ca,&local)?;
        put_message(a.app(),"file","group-a",100,"large file");send_source(a.app(),&ca,&local).await?;
        let message=super::super::wire_id("fixture-chat",None,"group-a","file",None);
        let mut bytes=Vec::with_capacity(3*1024*1024);for i in 0..(3*1024*1024/32){bytes.extend_from_slice(&crate::carry::random::<32>());if i==0{bytes[0]=42;}}
        a.app().db().execute_batch("CREATE TRIGGER test_media_write_failure BEFORE INSERT ON team_source_media_parts WHEN NEW.part=9 BEGIN SELECT RAISE(ABORT,'media staging failed'); END;")?;
        assert!(tokio::task::block_in_place(||super::super::media::enqueue(a.app(),&local,"file",&message,100,"files",&key,&bytes,"private.bin","application/octet-stream")).is_err());
        assert_eq!(count(a.app(),"team_source_media_parts"),8);
        let stable=rows(a.app(),"SELECT part,ct FROM team_source_media_parts ORDER BY part",[])?;
        let manifest=rows(a.app(),"SELECT manifest FROM team_source_media_upload",[])?.remove(0)["manifest"].clone();
        a.app().db().execute_batch("DROP TRIGGER test_media_write_failure")?;
        a.app.take();a.app=Some(store::open(a.path.clone()).unwrap().into());
        tokio::task::block_in_place(||super::super::media::enqueue(a.app(),&local,"file",&message,100,"files",&key,&bytes,"private.bin","application/octet-stream"))?;
        assert_eq!(rows(a.app(),"SELECT manifest FROM team_source_media_upload",[])?.remove(0)["manifest"],manifest);
        assert_eq!(rows(a.app(),"SELECT part,ct FROM team_source_media_parts ORDER BY part LIMIT 8",[])?,stable);
        server.control(json!({"drop_media_chunk":true})).await;
        assert_eq!(super::super::media::pump(a.app(),&ca,&local,&key,&grant).await.unwrap_err().status,502);
        a.app().db().execute("UPDATE team_source_media_upload SET retry_at=0",[])?;
        super::super::media::pump(a.app(),&ca,&local,&key,&grant).await?;
        server.control(json!({"drop_media_commit":true})).await;
        assert_eq!(super::super::media::pump(a.app(),&ca,&local,&key,&grant).await.unwrap_err().status,502);
        a.app().db().execute("UPDATE team_source_media_upload SET retry_at=0",[])?;
        super::super::media::pump(a.app(),&ca,&local,&key,&grant).await?;
        let listing=super::super::media::receive(&cb,&team,&obj,id,&message,None).await?;
        let object=match listing{super::super::MediaReply::List(v)=>v["list"][0]["object"].as_str().unwrap().to_string(),_=>panic!("directory expected")};
        match super::super::media::receive(&cb,&team,&obj,id,&message,Some(&object)).await?{super::super::MediaReply::File{bytes:got,..}=>assert_eq!(got,bytes),_=>panic!("file expected")}
        assert_eq!(count(a.app(),"team_source_media_parts"),0);
        server.control(json!({"replay_media_object":object})).await;
        assert_eq!(super::super::media::receive(&cb,&team,&obj,id,&message,Some(&object)).await.err().unwrap().status,403);
        Ok(())
    }

    #[tokio::test(flavor="multi_thread")]
    async fn unselected_media_never_opens_native_source_or_contacts_service()->Result<()> {
        let data=Data::new(1);let ctx=Context{base:"not-a-service-url".into(),token:"synthetic".into(),user:1,secret:StaticSecret::from([1;32])};
        let local=json!({"platform":"wechat-local","id":"a".repeat(24),"owner":1,"version":1,"provider_id":"b".repeat(64)});
        super::super::media::pump(data.app(),&ctx,&local,&[3;32],&json!({"media":{"images":false,"files":false,"audio":false,"video":false}})).await?;
        assert_eq!(count(data.app(),"team_source_media_upload"),0);assert_eq!(count(data.app(),"team_source_media_parts"),0);Ok(())
    }
}
