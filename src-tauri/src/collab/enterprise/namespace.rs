use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use super::identity::{self,VerifiedIdentity};
use std::sync::Arc;

static SCOPE:tokio::sync::RwLock<()>=tokio::sync::RwLock::const_new(());
pub(crate) struct ReadLease { _guard:tokio::sync::RwLockReadGuard<'static,()> }
pub(crate) struct WriteLease { _guard:tokio::sync::RwLockWriteGuard<'static,()> }
pub(crate) async fn read_lease()->ReadLease {ReadLease{_guard:SCOPE.read().await}}
pub(crate) async fn write_lease()->WriteLease {WriteLease{_guard:SCOPE.write().await}}
pub(crate) fn startup_lease()->Result<WriteLease,String> {SCOPE.try_write().map(|guard|WriteLease{_guard:guard}).map_err(|_|"团队身份正在使用，未执行启动迁移".into())}

const LEGACY:&str="legacy-unassigned";
const TABLES:[&str;13]=["team_cache","team_items","team_source_local","team_source_intents","team_source_watch",
    "team_source_received","team_source_message_cache","team_source_outbox","team_source_media_upload","team_source_media_parts","settings","approvals","team_project_sources"];
const SETTINGS_FILTER:&str="k IN ('teams','team_shares','team_devs','team_notes','team_ai_consents')";
const APPROVAL_FILTER:&str="action IN ('team_reveal','team_hand_back')";

#[derive(Clone)]
pub(crate) struct Target {id:String,kind:&'static str,endpoint:String,instance:String,user:i64}
impl Target {
    pub(crate) fn enterprise(verified:&VerifiedIdentity)->Self {
        Self{id:verified.namespace.clone(),kind:"enterprise",endpoint:verified.endpoint.clone(),instance:verified.instance_id.clone(),user:verified.user_id}
    }
    /// Only the account activation path, after verifying its signed official identity,
    /// may construct a public target. This storage primitive is not an HTTP action.
    pub(crate) fn public(address:&str,user:i64)->Result<Self,String> {
        if user<=0{return Err("个人团队身份不正确".into())}
        let endpoint=identity::endpoint(address)?;
        Ok(Self{id:identity::namespace(&endpoint,crate::service::host(),user),kind:"public",endpoint,instance:crate::service::host().into(),user})
    }
    pub(crate) fn id(&self)->&str {&self.id}
    pub(crate) fn signed_out()->Self {Self{id:identity::namespace(crate::service::base(),crate::service::host(),0),kind:"public",endpoint:crate::service::base().into(),instance:crate::service::host().into(),user:0}}
}
pub(crate) fn init_schema(db:&Connection)->rusqlite::Result<()> {
    db.execute_batch(include_str!("namespace.sql"))?;
    let has_version=db.prepare("PRAGMA table_info(enterprise_connections)")?.query_map([],|r|r.get::<_,String>(1))?.collect::<rusqlite::Result<Vec<_>>>()?.iter().any(|name|name=="session_version");
    if !has_version {
        let tx=db.unchecked_transaction()?;
        tx.execute_batch("ALTER TABLE enterprise_connections ADD COLUMN session_version TEXT NOT NULL DEFAULT ''; UPDATE enterprise_connections SET auth_state='invalid' WHERE session_version='';")?;
        tx.commit()?;
    }
    db.execute("INSERT OR IGNORE INTO team_namespaces VALUES (?1,'legacy','','',0,?2,?2)",params![LEGACY,crate::store::now()])?;
    db.execute("INSERT OR IGNORE INTO team_namespace_active VALUES (1,?1,0)",[LEGACY])?;
    db.execute_batch(include_str!("namespace_lifecycle.sql"))?;
    Ok(())
}
// A receipt identifies the sender before the handler awaits. Never reacquire a
// different account or epoch on resume. A task-local guard does not hold the
// team read lease across model calls or impede an independent account switch.
tokio::task_local! { static SENDER: Stamp; }

pub(crate) async fn shared_read_lease() -> Arc<ReadLease> {
    Arc::new(read_lease().await)
}

impl ReadLease {
    /// A blocking write can outlive its HTTP waiter. Keep its original lease until
    /// the work finishes, without taking a second lock behind a pending writer.
    pub(crate) async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        app: &crate::store::Shared,
        work: impl FnOnce(&crate::store::Shared) -> T + Send + 'static,
    ) -> T {
        let hold = self.clone();
        let app = app.clone();
        let sender = SENDER.try_with(Clone::clone).ok();
        crate::store::joined(tokio::task::spawn_blocking(move || {
            let _lease = hold;
            match sender {
                Some(stamp) => SENDER.sync_scope(stamp, || work(&app)),
                None => work(&app),
            }
        }).await)
    }
}

pub(crate) fn active(db:&Connection)->Result<(String,i64),String> {
    let current:(String,i64)=db.query_row("SELECT namespace_id,epoch FROM team_namespace_active WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?;
    if SENDER.try_with(|s| s.namespace!=current.0 || s.epoch!=current.1).unwrap_or(false) {
        return Err("发送身份已改变，请重新核对 / Sender changed. Check the original request.".into());
    }
    Ok(current)
}

/// Check under the database lock before an insert that precedes its scope tag.
pub(crate) fn check_sender(db:&Connection)->Result<(),String> {
    if SENDER.try_with(|_|()).is_ok() { active(db)?; }
    Ok(())
}
#[derive(Clone,Debug)]
pub(crate) struct Stamp {pub namespace:String,pub epoch:i64}
impl Stamp {
    pub(crate) async fn sending<F:std::future::Future>(&self, operation:F)->F::Output {
        SENDER.scope(self.clone(),operation).await
    }
    pub(crate) fn parse(namespace:&str,epoch:&str)->Result<Self,String>{
        if epoch.is_empty()||!epoch.bytes().all(|b|b.is_ascii_digit()){return Err("团队页面版本不正确，请刷新".into())}
        let epoch=epoch.parse::<i64>().ok().filter(|n|*n>=0&&*n<=9_007_199_254_740_991).ok_or("团队页面版本不正确，请刷新")?;
        if namespace!=LEGACY&&(namespace.len()!=64||!namespace.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))){return Err("团队页面身份不正确，请刷新".into())}
        Ok(Self{namespace:namespace.into(),epoch})
    }
    pub(crate) fn check(&self,db:&Connection)->Result<(),String>{
        if active(db)?==(self.namespace.clone(),self.epoch){Ok(())}else{Err("团队身份已改变，请刷新后重试".into())}
    }
}
pub(super) fn advance_epoch(db:&Connection)->Result<i64,String> {
    let epoch=active(db)?.1.checked_add(1).ok_or("工作空间世代超过上限")?;
    db.execute("UPDATE team_namespace_active SET epoch=?1 WHERE id=1",[epoch]).map_err(|e|e.to_string())?;Ok(epoch)
}
pub(crate) fn parse_reference<'a>(db:&Connection,value:&'a str)->Result<(&'a str,&'a str),String> {
    let (current,_)=active(db)?;let parts=value.split('/').collect::<Vec<_>>();
    let pair=match parts.as_slice(){
        [scope,team,object] if *scope==current=>(*team,*object),
        [team,object] if current==LEGACY=>(*team,*object),
        _=>return Err("团队项目引用已失效，请重新调用 list_work_projects 获取当前身份的 team_project".into()),
    };
    if [pair.0,pair.1].iter().any(|s|s.is_empty()||s.len()>128||s.chars().any(char::is_whitespace)){return Err("团队项目引用不正确".into())}
    Ok(pair)
}
pub(crate) fn approval_scope(db:&Connection,payload:&Value)->Result<(),String> {
    let (current,_)=active(db)?;
    if payload["namespace"]==current||(current==LEGACY&&payload.get("namespace").is_none()){Ok(())}
    else {Err("团队身份已改变，请返回对应身份后处理这条申请".into())}
}

/// `target` comes from the account's verified public license, or the explicit anonymous
/// target. Never called to select an enterprise identity. The caller owns the transaction.
pub(crate) fn reconcile_public_in(tx:&rusqlite::Transaction<'_>,target:&Target,lease:&WriteLease)->Result<i64,String> {
    if target.kind!="public"{return Err("个人身份恢复目标不正确".into())}
    let (current,epoch)=active(tx)?;
    let kind:String=tx.query_row("SELECT kind FROM team_namespaces WHERE id=?1",[&current],|r|r.get(0)).map_err(|e|e.to_string())?;
    if kind=="enterprise"{return Ok(epoch)}
    select_public_in(tx,target,lease)
}
/// Explicit user selection differs from personal-account lifecycle reconciliation:
/// it may leave an enterprise bank, while retaining the exact same legacy adoption rules.
pub(crate) fn select_public_in(tx:&rusqlite::Transaction<'_>,target:&Target,lease:&WriteLease)->Result<i64,String> {
    if target.kind!="public"{return Err("个人身份选择目标不正确".into())}
    let (current,epoch)=active(tx)?;
    let claimed:i64=tx.query_row("SELECT user_id FROM team_namespaces WHERE id=?1",[LEGACY],|r|r.get(0)).map_err(|e|e.to_string())?;
    let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM team_namespaces WHERE id=?1)",[&target.id],|r|r.get(0)).map_err(|e|e.to_string())?;
    let old_me=if current==LEGACY {
        let raw=crate::store::setting(tx,"teams","{}");serde_json::from_str::<Value>(&raw).ok().and_then(|v|v["me"].as_i64())
    }else{
        let raw:Option<String>=tx.query_row("SELECT json_extract(row_json,'$.v') FROM team_namespace_rows WHERE namespace_id=?1 AND table_name='settings' AND json_extract(row_json,'$.k')='teams'",[LEGACY],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        raw.and_then(|raw|serde_json::from_str::<Value>(&raw).ok()).and_then(|v|v["me"].as_i64())
    };
    let adopt=target.user>0&&target.endpoint==crate::service::base()&&claimed==0&&!exists&&old_me==Some(target.user);
    if adopt {
        if current==LEGACY {
            let copies:i64=tx.query_row("SELECT (SELECT COUNT(*) FROM team_namespace_rows WHERE namespace_id=?1)+(SELECT COUNT(*) FROM team_namespace_tables WHERE namespace_id=?1)",[LEGACY],|r|r.get(0)).map_err(|e|e.to_string())?;
            if copies!=0{return Err("历史身份存在重复缓存，未执行认领".into())}
            let now=crate::store::now();
            tx.execute("INSERT INTO team_namespaces VALUES (?1,'public',?2,?3,?4,?5,?5)",params![target.id,target.endpoint,target.instance,target.user,now]).map_err(|e|e.to_string())?;
            tx.execute("UPDATE team_namespace_active SET namespace_id=?1,epoch=?2 WHERE id=1",params![target.id,epoch.checked_add(1).ok_or("工作空间世代超过上限")?]).map_err(|e|e.to_string())?;
        }else{
            for table in ["team_namespace_rows","team_namespace_tables"] {tx.execute(&format!("UPDATE {table} SET namespace_id=?1 WHERE namespace_id=?2"),params![target.id,LEGACY]).map_err(|e|e.to_string())?;}
            switch_in(tx,target,lease)?;
        }
        tx.execute("UPDATE team_namespaces SET user_id=?1,endpoint=?2,instance_id=?3,updated=?4 WHERE id=?5",params![target.user,target.endpoint,target.instance,crate::store::now(),LEGACY]).map_err(|e|e.to_string())?;
        tx.execute("UPDATE approvals SET payload=json_set(payload,'$.namespace',?1) WHERE action IN ('team_reveal','team_hand_back') AND (json_type(payload,'$.namespace') IS NULL OR json_extract(payload,'$.namespace')=?2)",params![target.id,LEGACY]).map_err(|e|e.to_string())?;
        return Ok(active(tx)?.1)
    }
    switch_in(tx,target,lease)
}
fn ident(value:&str)->Result<String,String> {
    if value.is_empty()||!value.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_')||value.as_bytes()[0].is_ascii_digit(){return Err("缓存字段名称不正确".into())}
    Ok(format!("\"{value}\""))
}
fn columns(db:&Connection,table:&str)->Result<Vec<String>,String> {
    let mut statement=db.prepare(&format!("PRAGMA table_info({})",ident(table)?)).map_err(|e|e.to_string())?;
    let rows=statement.query_map([],|r|r.get::<_,String>(1)).map_err(|e|e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e|e.to_string())
}
fn filter(table:&str)->&str {match table {"settings"=>SETTINGS_FILTER,"approvals"=>APPROVAL_FILTER,_=>"1"}}
fn snapshot(db:&Connection,namespace:&str,table:&str)->Result<(),String> {
    let fields=columns(db,table)?;if fields.is_empty(){return Err(format!("缺少团队缓存表：{table}"))}
    let pairs=fields.iter().map(|name|ident(name).map(|quoted|format!("'{name}',{quoted}"))).collect::<Result<Vec<_>,_>>()?.join(",");
    db.execute("INSERT INTO team_namespace_tables(namespace_id,table_name,columns_json) VALUES (?1,?2,?3)",params![namespace,table,json!(fields).to_string()]).map_err(|e|e.to_string())?;
    db.execute(&format!("INSERT INTO team_namespace_rows(namespace_id,table_name,row_key,row_json)
        SELECT ?1,?2,CAST(rowid AS TEXT),json_object({pairs}) FROM {} WHERE {}",ident(table)?,filter(table)),params![namespace,table]).map_err(|e|e.to_string())?;
    Ok(())
}
fn restore(db:&Connection,namespace:&str,table:&str)->Result<(),String> {
    let raw:Option<String>=db.query_row("SELECT columns_json FROM team_namespace_tables WHERE namespace_id=?1 AND table_name=?2",params![namespace,table],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let Some(raw)=raw else{return Ok(())};
    let previous:Vec<String>=serde_json::from_str(&raw).map_err(|_|"缓存字段清单损坏")?;
    let current=columns(db,table)?;
    let previous=previous.into_iter().filter(|f|current.contains(f)).collect::<Vec<_>>();
    if previous.is_empty(){return Err("缓存结构已改变，不能恢复旧记录".into())}
    let names=previous.iter().map(|f|ident(f)).collect::<Result<Vec<_>,_>>()?.join(",");
    let values=previous.iter().map(|f|ident(f).map(|_|format!("json_extract(row_json,'$.{f}')"))).collect::<Result<Vec<_>,_>>()?.join(",");
    db.execute(&format!("INSERT INTO {}({names}) SELECT {values} FROM team_namespace_rows WHERE namespace_id=?1 AND table_name=?2 ORDER BY CAST(row_key AS INTEGER)",ident(table)?),params![namespace,table]).map_err(|e|e.to_string())?;
    Ok(())
}


/// Connection metadata and cache activation must commit or roll back together.
pub(super) fn switch_in(tx:&rusqlite::Transaction<'_>,target:&Target,_lease:&WriteLease)->Result<i64,String> {
    let (old,epoch)=active(&tx)?;if old==target.id{return Ok(epoch)}
    let existing:i64=tx.query_row("SELECT (SELECT COUNT(*) FROM team_namespace_tables WHERE namespace_id=?1)+(SELECT COUNT(*) FROM team_namespace_rows WHERE namespace_id=?1)",[&old],|r|r.get(0)).map_err(|e|e.to_string())?;
    if existing!=0{return Err("当前身份存在不一致的缓存副本，未执行切换".into())}
    // A newer or damaged archive must never be partially restored then discarded.
    let mut statement=tx.prepare("SELECT table_name FROM team_namespace_tables WHERE namespace_id=?1 UNION SELECT table_name FROM team_namespace_rows WHERE namespace_id=?1").map_err(|e|e.to_string())?;
    let archived=statement.query_map([&target.id],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;
    drop(statement);
    for table in archived {
        if !TABLES.contains(&table.as_str()){return Err("目标缓存含未知结构，未执行切换".into())}
        let listed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM team_namespace_tables WHERE namespace_id=?1 AND table_name=?2)",params![target.id,table],|r|r.get(0)).map_err(|e|e.to_string())?;
        if !listed{return Err("目标缓存缺少字段清单，未执行切换".into())}
    }
    let now=crate::store::now();
    tx.execute("INSERT INTO team_namespaces VALUES (?1,?2,?3,?4,?5,?6,?6) ON CONFLICT(id) DO UPDATE SET updated=excluded.updated",
        params![target.id,target.kind,target.endpoint,target.instance,target.user,now]).map_err(|e|e.to_string())?;
    for table in TABLES {snapshot(&tx,&old,table)?;}
    for table in TABLES {tx.execute(&format!("DELETE FROM {} WHERE {}",ident(table)?,filter(table)),[]).map_err(|e|e.to_string())?;}
    // Restore settings first so their invalidation trigger never sees another identity's
    // source rows. Source grants and immutable encrypted parts follow without UPDATEs.
    restore(&tx,&target.id,"settings")?;
    for table in TABLES {if table!="settings"{restore(&tx,&target.id,table)?;}}
    tx.execute("DELETE FROM team_namespace_rows WHERE namespace_id=?1",[&target.id]).map_err(|e|e.to_string())?;
    tx.execute("DELETE FROM team_namespace_tables WHERE namespace_id=?1",[&target.id]).map_err(|e|e.to_string())?;
    let epoch=epoch.checked_add(1).ok_or("工作空间世代超过上限")?;
    tx.execute("UPDATE team_namespace_active SET namespace_id=?1,epoch=?2 WHERE id=1",params![target.id,epoch]).map_err(|e|e.to_string())?;
    Ok(epoch)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{reference, switch};
