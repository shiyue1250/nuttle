//! 拆镜头队列。
//! 只做视频底稿（切镜头、关键帧、转写、定类型）；翻拍表仍由用户在详情里点。不自动全拆：单条点、数据页多选、
//! 或开了「自动拆」（默认关）新下载好的视频才进来。切镜头要在界面里的浏览器解码，所以执行者在界面里，按 take 领活；
//! 同时在拆几个由这里卡住（take 看 shotq_par），重启后在拆的回到排队

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

type Ref<'a> = (&'a str, &'a str, &'a str);

pub fn par(db: &Connection) -> i64 {
    store::setting(db, "shotq_par", "1").parse::<i64>().unwrap_or(1).clamp(1, 3)
}

pub fn auto(db: &Connection) -> bool {
    store::setting(db, "shotq_auto", "0") == "1"
}

/// 加入队列；已在拆的不动，已在排队的不挪（front 时挪到最前），拆完或失败的重新排。front：详情里点的，用户在等，排最前。
/// 返回是否新排进来
pub fn add(db: &Connection, (p, k, id): Ref, rid: i64, title: &str, front: bool) -> rusqlite::Result<bool> {
    let cur: Option<String> = db.query_row("SELECT state FROM shot_queue WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, id], |r| r.get(0)).optional()?;
    if cur.as_deref() == Some("run") || (cur.as_deref() == Some("wait") && !front) {
        return Ok(false);
    }
    let t = now();
    let added: i64 = if front { db.query_row("SELECT coalesce(min(added), ?1) - 1 FROM shot_queue", [t], |r| r.get(0))? } else { t };
    db.execute(
        "INSERT INTO shot_queue (platform, kind, id, rid, title, state, err, added, updated) VALUES (?1,?2,?3,?4,?5,'wait','',?6,?7) \
         ON CONFLICT(platform, kind, id) DO UPDATE SET rid=excluded.rid, title=excluded.title, state='wait', err='', added=excluded.added, updated=excluded.updated",
        params![p, k, id, rid, title, added, t],
    )?;
    Ok(cur.as_deref() != Some("wait"))
}

/// 领下一条：在拆的已到上限、或没有下载好的排队项就是 None。视频还没下载完的留在队里，下完了再领
pub fn take(db: &Connection) -> rusqlite::Result<Option<Value>> {
    let running: i64 = db.query_row("SELECT count(*) FROM shot_queue WHERE state='run'", [], |r| r.get(0))?;
    if running >= par(db) {
        return Ok(None);
    }
    let next = db
        .query_row(
            "SELECT q.platform, q.kind, q.id, q.rid FROM shot_queue q JOIN downloads d ON d.resource_id = q.rid AND d.state = 'done' \
             WHERE q.state='wait' ORDER BY q.added LIMIT 1",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)),
        )
        .optional()?;
    let Some((p, k, id, rid)) = next else { return Ok(None) };
    db.execute("UPDATE shot_queue SET state='run', updated=?4 WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, id, now()])?;
    // 拆排进来的那个视频文件：一篇里有几段视频（小红书实况图）时，详情默认的那段不一定是它
    let url = crate::downloads::file_of(db, rid).map(|(did, _)| format!("/api/downloads/file?id={did}"));
    Ok(Some(json!({ "platform": p, "kind": k, "id": id, "file_url": url })))
}

/// 执行者交回结果：err 为空 = 拆好了。中途被取消（行已删）的不再补回
pub fn finish(db: &Connection, (p, k, id): Ref, err: &str) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE shot_queue SET state=?4, err=?5, updated=?6 WHERE platform=?1 AND kind=?2 AND id=?3 AND state='run'",
        params![p, k, id, if err.is_empty() { "done" } else { "fail" }, err, now()],
    )
}

pub fn cancel(db: &Connection, (p, k, id): Ref) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM shot_queue WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, id])
}

/// 清掉拆完的和失败的
pub fn clear(db: &Connection) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM shot_queue WHERE state IN ('done','fail')", [])
}

/// 页面刷新 / 关掉时，它手上在拆的回到排队（否则一直占着「在拆」，同时只拆 1 个时整个队列停到重启）
pub fn release(db: &Connection, (p, k, id): Ref) -> rusqlite::Result<usize> {
    db.execute("UPDATE shot_queue SET state='wait' WHERE platform=?1 AND kind=?2 AND id=?3 AND state='run'", params![p, k, id])
}

/// 启动时：上次退出时在拆的回到排队，接着拆（拆一半的镜头会整条重切）
pub fn reset(db: &Connection) -> rusqlite::Result<usize> {
    db.execute("UPDATE shot_queue SET state='wait' WHERE state='run'", [])
}

/// 设置抽屉里的队列：在拆 → 排队（按顺序）→ 失败 → 拆完（新的在前），最多 200 条；排队的带上视频下没下好
pub fn list(db: &Connection) -> rusqlite::Result<Value> {
    let items = store::rows(
        db,
        "SELECT q.platform, q.kind, q.id, q.rid, q.title, q.state, q.err, q.updated, coalesce(d.state, '') AS dl FROM shot_queue q LEFT JOIN downloads d ON d.resource_id = q.rid \
         ORDER BY CASE q.state WHEN 'run' THEN 0 WHEN 'wait' THEN 1 WHEN 'fail' THEN 2 ELSE 3 END, CASE WHEN q.state='wait' THEN q.added ELSE -q.updated END LIMIT 200",
        [],
    )?;
    Ok(json!({ "par": par(db), "auto": auto(db), "items": items }))
}

/// 排队里视频已下好、可以领的条数（/api/state 带上，界面有活才去领）
pub fn ready(db: &Connection) -> i64 {
    db.query_row("SELECT count(*) FROM shot_queue q JOIN downloads d ON d.resource_id = q.rid AND d.state='done' WHERE q.state='wait'", [], |r| r.get(0)).unwrap_or(0)
}

/// 资源 → 这条视频和标题；不是视频、是实况图、或认不出是哪条内容就是 None
pub fn video_of(app: &Shared, rid: i64) -> Option<((String, String, String), String)> {
    let (kind, title, data): (String, String, String) =
        app.reader().ok()?.query_row("SELECT coalesce(kind,''), coalesce(title,''), data FROM resources WHERE id=?1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
    // 实况图当图片看，不拆
    if !kind.contains("video") || crate::threads::is_live(&data) {
        return None;
    }
    Some((crate::threads::entity_for_resource(app, rid)?, title))
}

/// 下载完成时：开了「自动拆」就把这条视频排进来（只管新下好的，历史的用户在数据页挑）
pub fn on_downloaded(app: &Shared, rid: i64) {
    if !auto(&app.db()) {
        return;
    }
    if let Some(((p, k, id), title)) = video_of(app, rid) {
        if let Err(e) = add(&app.db(), (&p, &k, &id), rid, &title, false) {
            crate::elog!("[nuttle] 自动拆镜头没排进队列：{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        for rid in [1, 2, 3] {
            db.execute("INSERT INTO downloads (resource_id, state, created, updated) VALUES (?1, ?2, 0, 0)", params![rid, if rid == 3 { "queued" } else { "done" }]).unwrap();
        }
        db
    }

    #[test]
    fn takes_in_order_up_to_par() {
        let db = db();
        assert!(add(&db, ("x", "video", "a"), 1, "A", false).unwrap());
        assert!(add(&db, ("x", "video", "c"), 3, "C", false).unwrap());   // 还没下载完
        assert!(add(&db, ("x", "video", "b"), 2, "B", true).unwrap());    // 排最前
        assert!(!add(&db, ("x", "video", "a"), 1, "A", false).unwrap()); // 已在排队
        assert_eq!(ready(&db), 2);
        assert_eq!(take(&db).unwrap().unwrap()["id"], "b");
        assert!(take(&db).unwrap().is_none(), "默认同时只拆 1 个");
        store::set_setting(&db, "shotq_par", "2").unwrap();
        assert_eq!(take(&db).unwrap().unwrap()["id"], "a");
        assert!(take(&db).unwrap().is_none(), "c 的视频还没下载完");
        finish(&db, ("x", "video", "b"), "").unwrap();
        finish(&db, ("x", "video", "a"), "解不出画面").unwrap();
        let l = list(&db).unwrap();
        let st: Vec<_> = l["items"].as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap().to_string(), x["state"].as_str().unwrap().to_string())).collect();
        assert_eq!(st, [("c".into(), "wait".into()), ("a".into(), "fail".into()), ("b".into(), "done".into())]);
        assert_eq!(l["par"], 2);
        // 失败的重新排；在拆的重启后回到排队
        assert!(add(&db, ("x", "video", "a"), 1, "A", false).unwrap());
        take(&db).unwrap();
        assert_eq!(release(&db, ("x", "video", "a")).unwrap(), 1, "页面刷新时交回排队");
        assert_eq!(take(&db).unwrap().unwrap()["id"], "a");
        assert_eq!(reset(&db).unwrap(), 1);
        assert_eq!(clear(&db).unwrap(), 1);
        store::set_setting(&db, "shotq_par", "9").unwrap();
        assert_eq!(par(&db), 3);
    }

    #[test]
    fn live_photo_is_not_a_video() {
        assert!(crate::threads::is_live(r#"{"metadata":{"xiaohongshu.livePhoto":true,"xiaohongshu.imageIndex":2}}"#));
        assert!(!crate::threads::is_live(r#"{"metadata":{"xiaohongshu.noteId":"x"}}"#));
        assert!(!crate::threads::is_live("not json"));
    }
}
