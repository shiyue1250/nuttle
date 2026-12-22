//! Stand-ins compiled when the `team` feature is off: the same entry points as `team` and
//! `team_sources`, answering "nothing here", so callers need no `cfg`.
#![allow(dead_code)]

const OFF: &str = "this build does not include the team feature";

pub(crate) mod team {
    use super::OFF;
    use crate::enterprise::namespace::{ReadLease, Stamp};
    use crate::enterprise::transport;
    use crate::store::Shared;
    use rusqlite::Connection;
    use serde_json::{json, Value};

    pub const DOC_MAX: usize = 3000;
    pub fn ai_link(_db: &Connection, _session: &str, _item: &Value, _agent: &str) -> Result<(), String> { Err(OFF.into()) }
    pub fn run_note(_app: &Shared, _session: &str, _err: &str) {}
    pub fn local_hand_back(_db: &Connection, _item: &Value) {}
    pub fn wake() {}
    pub(crate) fn live(_db: &Connection) -> bool { false }
    pub async fn run(_app: Shared) {}
    pub fn view(_db: &Connection) -> Value { json!({ "teams": [], "invites": [], "shares": {} }) }
    pub fn invites(_db: &Connection) -> Value { json!([]) }
    pub fn todo(_db: &Connection) -> Value { json!([]) }
    pub fn object(_db: &Connection, _team: &str, _obj: &str) -> Option<Value> { None }
    pub fn projects_for_agent(_db: &Connection) -> Vec<Value> { Vec::new() }
    pub fn project_for_agent(_db: &Connection, _team_project: &str) -> Result<Value, String> { Err(OFF.into()) }
    pub fn part_of(_db: &Connection, _id: i64) -> Option<String> { None }
    pub fn reveal_decided(_app: &Shared, _p: &Value, _ok: bool) -> Result<(), String> { Err(OFF.into()) }
    pub async fn act(_app: &Shared, _b: &Value) -> Result<Value, String> { Err(OFF.into()) }
    pub(crate) async fn act_scoped(_app: &Shared, _b: &Value, _stamp: Option<&Stamp>) -> transport::Result<Value> { Err(transport::Failure::at(404, OFF)) }
    pub(crate) async fn hand_back_under_lease(_app: &Shared, _p: &Value, _scope: &ReadLease) -> Result<(), String> { Err(OFF.into()) }
    pub fn hand_back_request(_db: &Connection, _team_project: &str, _item: i64, _summary: &str, _links: &[String], _doc: &str, _who: &str, _tag: &str) -> Result<(i64, String), String> { Err(OFF.into()) }
    pub(crate) fn corporate_projection(_db: &Connection, _team: &str, _obj: &str, _project: i64, _user: i64) -> Result<Value, String> { Err(OFF.into()) }
    pub(crate) fn mark_cached_corporate_conversions(_db: &Connection, _team: &str) -> Result<(), String> { Ok(()) }
    pub(crate) fn mark_corporate_conversion(_db: &Connection, _src: &str, _team: &str, _obj: &str) -> Result<(), String> { Ok(()) }
}

pub(crate) mod team_sources {
    use super::OFF;
    use crate::enterprise::namespace::Stamp;
    use crate::store::Shared;
    use serde_json::Value;
    use std::collections::HashMap;

    pub(crate) use crate::team_sources_schema::init_schema;

    #[derive(Debug)]
    pub(crate) struct Failure { pub status: u16, pub message: String }
    pub(crate) enum MediaReply { List(Value), File { bytes: Vec<u8>, name: String, mime: String, inline: bool } }
    type Result<T> = std::result::Result<T, Failure>;
    fn off<T>() -> Result<T> { Err(Failure { status: 404, message: OFF.into() }) }

    pub(crate) fn wake() {}
    pub(crate) async fn run(_app: Shared) {}
    pub(crate) async fn act_scoped(_app: &Shared, _body: &Value, _stamp: Option<&Stamp>) -> Result<Value> { off() }
    pub(crate) async fn refresh_scoped(_app: &Shared, _body: &Value, _stamp: Option<&Stamp>) -> Result<Value> { off() }
    pub(crate) async fn directory_scoped(_app: &Shared, _q: &HashMap<String, String>, _stamp: Option<&Stamp>) -> Result<Value> { off() }
    pub(crate) async fn messages_scoped(_app: &Shared, _q: &HashMap<String, String>, _stamp: Option<&Stamp>) -> Result<Value> { off() }
    pub(crate) async fn media_get_scoped(_app: &Shared, _q: &HashMap<String, String>, _stamp: Option<&Stamp>) -> Result<MediaReply> { off() }
}
