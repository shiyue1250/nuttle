//! 微信看门狗：盯本机微信库文件变化，一有写入就主动读、推 SSE 给前端，免得只能靠前端轮询去 pull。
//!
//! 触发用「每秒 stat 一次 db_storage/message + session 下 .db / .db-wal 的 mtime」：
//! 微信把新消息先攒进 `-wal`（约 10 秒后才 checkpoint 到主库），而 fsevents 抓不到微信对 -wal 的 mmap 写，
//! 所以用轻量 mtime 轮询盯 -wal，一变就把新增的几页跟进明文库（follow_logs），消息进 WAL 就能看到，
//! 不必等 checkpoint（实测：消息在 WAL 里躺 ~10 秒）。这点 stat 开销极小，不起进程、不连网。
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::store::{self, Shared};

/// 准备好了吗：聊天开关开 + 取过钥 + 能定位 db_storage。返回要盯的 db_storage 目录。
fn ready_dir(app: &Shared) -> Option<PathBuf> {
    let db = app.db();
    if !crate::wechat_local::chats_on(&db) || store::setting(&db, "wechat_local_key_saved", "").is_empty() {
        return None;
    }
    let ov = store::setting(&db, "wechat_local_dir", "");
    crate::wechat_local::db_dir((!ov.is_empty()).then_some(ov.as_str()))
}

/// db_storage/message + session 下所有 .db / .db-wal 的「名字:mtime」指纹；任一变化即视为有新动态。
fn wal_sig(dir: &Path) -> String {
    let mut items: Vec<String> = vec![];
    for sub in ["message", "session"] {
        let Ok(rd) = std::fs::read_dir(dir.join(sub)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Some(n) = p.file_name().map(|s| s.to_string_lossy().into_owned()) else { continue };
            if !(n.ends_with(".db") || n.ends_with(".db-wal")) {
                continue;
            }
            let m = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
            items.push(format!("{n}:{m}"));
        }
    }
    items.sort();
    items.join(",")
}

/// 有新动态：跟进新增的几页，bump + 推 SSE，前端立刻重读当前会话。
/// 关注缓存刷新（读 session+contact+全列表）占全局 wx_lock，会堵住会话读——延后 1.5 秒、独立线程跑，刷完再推。
fn on_change(app: &Shared, dir: &Path) {
    match crate::wechat_local::follow_logs(&app.data, dir) {
        Ok(false) => return, // 微信只是把日志存回主库，没有新内容
        Ok(true) => {}
        // 照样往下通知：读的人会整份核对，读不了时界面上有原因。同一个原因只记一次，免得每秒一行
        Err(e) => {
            static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
            if *last != e {
                crate::elog!("[wx-watch] 跟进新消息没成：{e}");
                *last = e;
            }
        }
    }
    store::set_setting(&app.db(), "wechat_local_last_change", &store::now().to_string()).ok();
    crate::events::emit("wx");
    // 已经排着一次就不再排：群里连着来消息时每秒一次变化，原来每次都各起一个线程把会话表整份重读一遍
    static SOON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SOON.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        SOON.store(false, std::sync::atomic::Ordering::SeqCst);
        if crate::follows::refresh(&app2).is_ok() {
            crate::events::emit("wx");
        }
    });
}

/// 后台常驻（lib.rs background 里 spawn）：每秒 stat 一次微信库文件，mtime 变了就 on_change。
/// 没开微信本机数据 / 微信关着 / 换账号时 ready_dir 返回 None，自动重置基线、不误触发。
pub async fn run(app: Shared) {
    let mut last: Option<String> = None;
    let mut announced = false;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let app2 = app.clone();
        let prev = last.clone();
        let next = tokio::task::spawn_blocking(move || {
            let Some(dir) = ready_dir(&app2) else { return None };
            let cur = wal_sig(&dir);
            match prev {
                None => crate::wechat_local::drop_live_copies(&app2.data),
                Some(p) if p != cur => on_change(&app2, &dir),
                _ => {}
            }
            Some(cur)
        })
        .await
        .unwrap_or(None);
        if next.is_some() && !announced {
            crate::elog!("[wx-watch] 开始盯微信库（每秒 stat -wal/-db）");
            announced = true;
        }
        if next.is_none() {
            announced = false;
        }
        last = next;
    }
}
