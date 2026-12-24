//! 底座：本地库、文件、日志、事件、更新、托盘等各处都用的基础件。

pub(crate) mod store;
pub(crate) mod backup;
pub(crate) mod files;
pub(crate) mod find;
pub(crate) mod logfile;
pub(crate) mod events;
pub(crate) mod service;
pub(crate) mod keyscope;
#[cfg(all(not(debug_assertions), target_os = "macos"))]
pub(crate) mod keycache;
#[cfg(target_os = "macos")]
pub(crate) mod dev_secrets;
#[cfg(feature = "gui")]
pub(crate) mod updater;
/// 不带窗口的编译（`nuttle mcp`）没有应用内更新；接口签名照旧，回桌面应用里没起来时的同一句话
#[cfg(not(feature = "gui"))]
pub(crate) mod updater {
    use serde_json::{json, Value};
    const NO: &str = "更新只在桌面应用里可用";
    pub async fn check() -> Result<Value, String> { Err(NO.into()) }
    pub async fn prepare_download(_: &str, _: bool) -> Result<Value, (bool, String)> { Err((true, NO.into())) }
    pub async fn install() -> Result<(), String> { Err(NO.into()) }
    pub fn set_auto(_on: bool) -> Result<(), String> { Err(NO.into()) }
    pub fn progress() -> Value { json!({ "downloaded": 0, "total": 0, "downloading": false }) }
    pub fn changelog() -> Value { json!({ "current": env!("CARGO_PKG_VERSION"), "versions": [] }) }
}
pub(crate) mod tray;
pub(crate) mod win;
pub(crate) mod signal;
pub(crate) mod feedback;
pub(crate) mod usage;
pub(crate) mod quota;
pub(crate) mod imgcache;
pub(crate) mod export;
