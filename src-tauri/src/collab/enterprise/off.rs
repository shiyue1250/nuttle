//! Stand-ins compiled when the `enterprise` feature is off. The identity core (identity, namespace,
//! session, transport, lifecycle) is always built; these replace the optional services on top of it
//! with the same entry points, so callers need no `cfg`.
#![allow(dead_code)]

use super::identity::VerifiedIdentity;
use super::namespace::Stamp;
use super::session::Auth;
use super::transport::{Failure, Result};
use crate::store::Shared;
use rusqlite::Connection;
use serde_json::{json, Value};

fn off<T>() -> Result<T> { Err(Failure::at(404, "this build does not include the enterprise feature")) }

pub(crate) mod connections {
    use super::*;
    pub(crate) fn view(_db: &Connection) -> Result<Value> { off() }
    pub(crate) async fn act(_app: &Shared, _body: &Value, _stamp: Option<&Stamp>) -> Result<Value> { off() }
}

pub(crate) mod sso {
    pub(crate) async fn run(_app: crate::store::Shared) {}
}

pub(crate) mod hosted_ai {
    pub(crate) async fn run(_app: crate::store::Shared) {}
}

pub(crate) mod projects {
    use super::*;
    pub(crate) async fn supported(_app: &Shared, _base: &str) -> Result<bool> { Ok(false) }
    pub(crate) async fn refresh(_app: &Shared, _base: &str, _token: &str, _team: &str) -> Result<()> { Ok(()) }
}

pub(crate) mod project_commands {
    use super::*;
    // The table is created in every build: namespace switching reads it.
    pub(crate) fn init_schema(db: &Connection) -> rusqlite::Result<()> { db.execute_batch(include_str!("project_commands.sql")) }
    pub(crate) fn writable(_identity: &VerifiedIdentity) -> bool { false }
    pub(crate) fn pending(_db: &Connection, _namespace: &str) -> Value { json!([]) }
    pub(crate) fn operations(_db: &Connection, _namespace: &str) -> Value { json!([]) }
    pub(crate) fn known(_db: &Connection, _namespace: &str, _key: &str) -> Result<bool> { Ok(false) }
    pub(crate) fn retain_teams(_db: &Connection, _namespace: &str, _teams: &[String]) -> rusqlite::Result<usize> { Ok(0) }
    pub(crate) async fn act(_app: &Shared, _auth: &Auth, _b: &Value) -> Result<Value> { off() }
}

pub(crate) mod project_transfers {
    use super::*;
    pub(crate) async fn refresh_pending(_app: &Shared, _auth: &Auth, _team: &str) -> Result<()> { Ok(()) }
}

pub(crate) mod management {
    use super::*;
    pub(crate) async fn act(_app: &Shared, _auth: &Auth, _b: &Value) -> Result<Value> { off() }
    pub(crate) async fn refresh_recoveries(_app: &Shared, _auth: &Auth) -> Result<()> { Ok(()) }
    pub(crate) async fn refresh_task_results(_app: &Shared, _auth: &Auth) -> Result<()> { Ok(()) }
}

pub(crate) mod backup_files {
    use super::*;
    pub(crate) async fn download(_app: &Shared, _auth: &Auth, _meta: &Value) -> Result<Value> { off() }
}

pub(crate) mod speech {
    use super::*;
    pub(crate) async fn prepare(_app: &Shared, _auth: &Auth, _b: &Value) -> Result<Value> { off() }
    pub(crate) async fn transcribe(_app: &Shared, _auth: &Auth, _body: Value) -> Result<Value> { off() }
}
