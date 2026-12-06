//! 手机第一步的网页版（官网分享页做的手机对话 + channel 脚本）已撤掉（手机 App 已上 TestFlight，接手全部功能）。
//! 只留一件事：以前配过网页版的电脑，启动后把官网上那条分享链接作废、清掉本机的记录（设置 `phone`、表 `phone_msgs`）。
//! 作废要登录：没登录或官网不通就隔一阵再试，不丢下一条还能打开的链接。清完这个模块可以整个删掉。

use std::time::Duration;

use serde_json::{json, Value};

use crate::store::{self, Shared};

const KEY: &str = "phone";

/// 本机记着的网页版分享编号（没配过就没有）
fn share_id(db: &rusqlite::Connection) -> Option<String> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "{}")).ok().and_then(|v| v["id"].as_str().map(String::from))
}

fn forget(db: &rusqlite::Connection) {
    if let Err(e) = store::set_setting(db, KEY, "{}").and_then(|_| db.execute_batch("DROP TABLE IF EXISTS phone_msgs")) {
        crate::elog!("[nuttle] 网页版手机的本机记录没清掉：{e}");
    }
}

pub async fn cleanup(app: Shared) {
    if crate::demo::on() {
        return;
    }
    loop {
        let (base, id) = {
            let db = app.db();
            (crate::account::base(&db), share_id(&db))
        };
        let Some(id) = id else {
            forget(&app.db());
            return;
        };
        let done = match crate::account::token() {
            None => false,
            Some(tok) => match crate::account::call(&base, "/api/v1/share/stop", json!({ "token": tok, "id": id })).await {
                // 官网上已经没有这条（早被收回过）也算作废了
                Ok((s, _)) => s == 200 || s == 404,
                Err(_) => false,
            },
        };
        if done {
            forget(&app.db());
            crate::slog!("[nuttle] 网页版手机已撤掉：官网分享链接已作废，本机记录已清");
            return;
        }
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}
