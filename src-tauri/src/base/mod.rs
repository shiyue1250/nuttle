//! 底座：本地库、文件、日志、事件、更新、托盘等各处都用的基础件。

pub(crate) mod store;
pub(crate) mod files;
pub(crate) mod logfile;
pub(crate) mod events;
pub(crate) mod service;
pub(crate) mod keyscope;
#[cfg(all(not(debug_assertions), target_os = "macos"))]
pub(crate) mod keycache;
#[cfg(target_os = "macos")]
pub(crate) mod dev_secrets;
pub(crate) mod updater;
pub(crate) mod tray;
pub(crate) mod win;
pub(crate) mod signal;
pub(crate) mod feedback;
pub(crate) mod usage;
pub(crate) mod quota;
pub(crate) mod imgcache;
pub(crate) mod export;
