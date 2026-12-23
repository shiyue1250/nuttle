//! Stand-ins compiled when the `phone` feature is off: the same entry points as
//! `phone`, `phone_app` and `phone_todo`, doing nothing, so callers need no `cfg`.

const OFF: &str = "this build does not include the phone feature";

pub(crate) mod phone {
    pub async fn cleanup(_app: crate::store::Shared) {}
}

pub(crate) mod phone_app {
    use super::OFF;
    use crate::store::Shared;
    use rusqlite::Connection;
    use serde_json::{json, Value};

    pub fn on(_db: &Connection) -> bool { false }
    pub fn view(_db: &Connection) -> Value { json!({ "phones": [], "pairing": null, "pair_err": null }) }
    pub async fn pair(_app: &Shared) -> Result<Value, String> { Err(OFF.into()) }
    pub async fn cancel(_app: &Shared) -> Result<Value, String> { Err(OFF.into()) }
    pub async fn revoke(_app: &Shared, _p: &str) -> Result<Value, String> { Err(OFF.into()) }
    pub async fn retry_revokes(_app: &Shared) {}
    pub(crate) fn send(_app: &Shared, _p: &str, _msg: Value) -> Result<(), String> { Err(OFF.into()) }
    pub fn broadcast(_app: &Shared, _msg: Value, _note: Option<Value>) {}
    pub(crate) fn unsent(_app: &Shared) -> Vec<String> { vec![] }
    pub fn is_frame(_v: &Value) -> bool { false }
    pub fn incoming(_app: &Shared, _v: Value) {}
}

pub(crate) mod phone_todo {
    use crate::agent::Fail;
    use crate::store::Shared;
    use serde_json::Value;

    pub fn todo(_app: &Shared) -> Value { Value::Null }
    pub async fn todo_do(_app: &Shared, _m: &Value) -> Result<Option<Value>, Fail> { Ok(None) }
    pub fn share_part(_m: &Value) -> Result<Option<Value>, Fail> { Ok(None) }
    pub async fn share(_app: &Shared, _p: &str, _m: &Value) -> Result<Option<Value>, Fail> { Ok(None) }
    pub async fn run(_app: Shared) {}
}
