//! 项目小组（2026-12-21 用户定）：一个在做项目一个群，项目里的会话各干各的，相互看得见、能 @ 对方。
//! 和 Orca（stablyai/orca）的收件箱不同：所有跨会话的话都记在群里，人随时看得到。
//! - 成员默认 = 项目里一天内动过、没停的会话；人可以手动拉进（可跨项目）或移出，记在 crew_members
//! - @ 了才送（人发、AI 发都一样），没 @ 只记录；送达走 agent::say（在跑就当插话，空着就开一轮）
//! - AI 发的每个群每小时最多送 AI_PER_HOUR 条，超了只记录（防两个 AI 来回刷）

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::{now, Shared};

const AUTO_SECS: i64 = 86400;
const AI_PER_HOUR: i64 = 20;
/// 送进会话的小组消息以它开头，界面据此画成「小组」气泡（不当成人说的）
pub const MARK: &str = "[小组";

/// 会话在哪些群：自己的项目（没被移出）+ 被手动拉进的
pub fn groups_of(db: &Connection, session: &str) -> Vec<i64> {
    let own: Option<i64> = db.query_row("SELECT a.project_id FROM agent_sessions s JOIN agent_projects a ON a.id = s.project WHERE s.id = ?1", [session], |r| r.get(0)).optional().ok().flatten().flatten();
    let mut out: Vec<i64> = own.filter(|p| db.query_row("SELECT on_ FROM crew_members WHERE project = ?1 AND session = ?2", params![p, session], |r| r.get::<_, i64>(0)).optional().ok().flatten() != Some(0)).into_iter().collect();
    let more: Vec<i64> = db.prepare("SELECT project FROM crew_members WHERE session = ?1 AND on_ = 1").and_then(|mut q| q.query_map([session], |r| r.get(0))?.collect()).unwrap_or_default();
    for p in more { if !out.contains(&p) { out.push(p) } }
    out
}

pub fn members(db: &Connection, project: i64) -> Vec<Value> {
    db.prepare(
        "SELECT s.id, s.agent, s.title, s.st, s.item_id, a.project_id, COALESCE(w.name, a.name), m.on_ FROM agent_sessions s
         JOIN agent_projects a ON a.id = s.project LEFT JOIN work_projects w ON w.id = a.project_id
         LEFT JOIN crew_members m ON m.project = ?1 AND m.session = s.id
         WHERE s.st != 'stopped' AND s.agent != 'pi' AND (m.on_ = 1 OR (a.project_id = ?1 AND s.updated > ?2 AND m.on_ IS NULL))
         ORDER BY s.updated DESC LIMIT 30")
        .and_then(|mut q| q.query_map(params![project, now() - AUTO_SECS], |r| {
            let here = r.get::<_, Option<i64>>(5)? == Some(project);
            Ok(json!({ "id": r.get::<_, String>(0)?, "agent": r.get::<_, String>(1)?, "title": r.get::<_, String>(2)?, "st": r.get::<_, String>(3)?,
                "item": r.get::<_, Option<i64>>(4)?, "project": if here { Value::Null } else { json!(r.get::<_, String>(6)?) }, "manual": r.get::<_, Option<i64>>(7)? == Some(1) }))
        })?.collect())
        .unwrap_or_default()
}

fn name(db: &Connection, project: i64) -> String {
    db.query_row("SELECT name FROM work_projects WHERE id = ?1", [project], |r| r.get(0)).unwrap_or_default()
}

fn title(db: &Connection, session: &str) -> String {
    match session {
        "me" => "人".into(),
        "nuttle" => "囤囤鼠".into(),
        s => db.query_row("SELECT title FROM agent_sessions WHERE id = ?1", [s], |r| r.get(0)).unwrap_or_else(|_| "已删除的会话".into()),
    }
}

/// 群的样子：名字、成员、最近的消息（before = 往前翻）
pub fn read(db: &Connection, project: i64, before: Option<i64>, limit: i64) -> Value {
    let split = |s: String| s.split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    let mut msgs: Vec<Value> = db.prepare("SELECT id, sender, to_ids, text, missed, at FROM crew_msgs WHERE project = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3")
        .and_then(|mut q| q.query_map(params![project, before.unwrap_or(i64::MAX), limit.clamp(1, 200)], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?)))?.collect::<Result<Vec<_>, _>>())
        .unwrap_or_default().into_iter()
        .map(|(id, sender, to, text, missed, at)| json!({ "id": id, "from": sender, "from_name": title(db, &sender), "to": split(to).iter().map(|t| json!({ "id": t, "name": title(db, t) })).collect::<Vec<_>>(), "text": text, "missed": split(missed), "at": at }))
        .collect();
    msgs.reverse();
    json!({ "project": project, "name": name(db, project), "members": members(db, project), "msgs": msgs })
}

/// 会话列表里的小组：两个成员以上的项目各一行，带最后一条消息（2026-12-22 用户：小组也是一个对话框）
pub fn list(db: &Connection) -> Vec<Value> {
    let ids: Vec<i64> = db.prepare("SELECT DISTINCT project_id FROM agent_projects WHERE project_id IS NOT NULL").and_then(|mut q| q.query_map([], |r| r.get(0))?.collect()).unwrap_or_default();
    let mut out: Vec<Value> = ids.into_iter().filter_map(|p| {
        let mem = members(db, p);
        if mem.len() < 2 { return None }
        let last = db.query_row("SELECT id, sender, text, at FROM crew_msgs WHERE project = ?1 ORDER BY id DESC LIMIT 1", [p], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))).optional().ok().flatten()
            .map(|(id, from, text, at)| json!({ "id": id, "from_name": title(db, &from), "from": from, "text": text.chars().take(120).collect::<String>(), "at": at }));
        let n = |st: &str| mem.iter().filter(|m| m["st"] == st).count();
        Some(json!({ "project": p, "name": name(db, p), "n": mem.len(), "running": n("running"), "waiting": n("waiting"), "last": last }))
    }).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g["last"]["at"].as_i64().unwrap_or(0)));
    out
}

/// 人手动拉进 / 移出
pub fn set_member(db: &Connection, project: i64, session: &str, on: bool) -> Result<(), String> {
    db.query_row("SELECT 1 FROM agent_sessions WHERE id = ?1", [session], |_| Ok(())).map_err(|_| "没有这个会话".to_string())?;
    db.execute("INSERT INTO crew_members (project, session, on_) VALUES (?1, ?2, ?3) ON CONFLICT(project, session) DO UPDATE SET on_ = ?3", params![project, session, on as i64]).map_err(|e| e.to_string())?;
    crate::events::emit("crew");
    Ok(())
}

/// 囤囤鼠的通知（接力、派活、委托）记进群；不送达——那句话各处已经自己发了
pub fn note(db: &Connection, project: i64, sender: &str, to: &str, text: &str) {
    let _ = db.execute("INSERT INTO crew_msgs (project, sender, to_ids, text, at) VALUES (?1, ?2, ?3, ?4, ?5)", params![project, sender, to, text, now()]);
    crate::events::emit("crew");
}

/// 一轮做完：这轮是被群消息叫起来的、而它没自己 team_say，就把这轮最后的回答记回群里（只记录不送达——送达会让两个 AI 来回叫醒）
/// 人 @ 了一个会话，回答在群里看得到，不用切过去找（2026-12-21 用户：「操作没有逻辑断档」）
pub fn reply_back(db: &Connection, session: &str, done_id: i64) {
    let q = || -> rusqlite::Result<Option<(i64, String, String)>> {
        let start: i64 = db.query_row("SELECT COALESCE(MAX(id), -1) FROM agent_events WHERE session = ?1 AND kind = 'done' AND id < ?2", params![session, done_id], |r| r.get(0))?;
        let first: Option<(String, i64)> = db.query_row("SELECT text, at FROM agent_events WHERE session = ?1 AND id > ?2 AND kind = 'me' ORDER BY id LIMIT 1", params![session, start], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get(1)?))).optional()?;
        let Some((_, at)) = first.filter(|(t, _)| t.starts_with(MARK)) else { return Ok(None) };
        let ask: Option<(i64, String)> = db.query_row("SELECT project, sender FROM crew_msgs WHERE (',' || to_ids || ',') LIKE ?1 AND sender != ?2 AND at >= ?3 - 5 ORDER BY id DESC LIMIT 1", params![format!("%,{session},%"), session, at], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((project, sender)) = ask else { return Ok(None) };
        let said = db.query_row("SELECT 1 FROM crew_msgs WHERE project = ?1 AND sender = ?2 AND at >= ?3", params![project, session, at], |_| Ok(())).optional()?.is_some();
        if said || sender == "nuttle" { return Ok(None) }
        let ans: Option<String> = db.query_row("SELECT text FROM agent_events WHERE session = ?1 AND id > ?2 AND id < ?3 AND kind = 'text' ORDER BY id DESC LIMIT 1", params![session, start, done_id], |r| r.get(0)).optional()?;
        Ok(ans.filter(|t| !t.trim().is_empty()).map(|t| (project, sender, t)))
    };
    if let Ok(Some((project, sender, text))) = q() {
        let text = if text.chars().count() > 2000 { format!("{}…", text.chars().take(2000).collect::<String>()) } else { text };
        note(db, project, session, &sender, text.trim());
    }
}

/// 会话所在的在做项目（记通知用）
pub fn project_of(db: &Connection, session: &str) -> Option<i64> {
    db.query_row("SELECT a.project_id FROM agent_sessions s JOIN agent_projects a ON a.id = s.project WHERE s.id = ?1", [session], |r| r.get(0)).optional().ok().flatten().flatten()
}

/// 在群里说一句：@ 了的送进对方会话。to 填会话 id 或完整会话名
pub async fn say(app: &Shared, project: i64, sender: &str, to: &[String], text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 8000 { return Err("要说点什么（8000 字以内）".into()) }
    let (gname, targets, from_name, over) = {
        let db = app.db();
        if !matches!(sender, "me" | "nuttle") && !groups_of(&db, sender).contains(&project) { return Err("你不在这个小组里".into()) }
        let mem = members(&db, project);
        let mut ids = vec![];
        for t in to {
            let t = t.trim().trim_start_matches('@');
            let hit = mem.iter().find(|m| m["id"] == t || m["title"] == t).ok_or(format!("小组里没有「{t}」：先用 team_read 看成员"))?;
            let id = hit["id"].as_str().unwrap_or_default().to_string();
            if id != sender && !ids.contains(&id) { ids.push(id) }
        }
        let ai = !matches!(sender, "me" | "nuttle");
        let over = ai && !ids.is_empty() && db.query_row("SELECT COUNT(*) FROM crew_msgs WHERE project = ?1 AND sender NOT IN ('me','nuttle') AND to_ids != '' AND at > ?2", params![project, now() - 3600], |r| r.get::<_, i64>(0)).unwrap_or(0) >= AI_PER_HOUR;
        (name(&db, project), ids, title(&db, sender), over)
    };
    let id = { let db = app.db(); db.execute("INSERT INTO crew_msgs (project, sender, to_ids, text, at) VALUES (?1, ?2, ?3, ?4, ?5)", params![project, sender, targets.join(","), text, now()]).map_err(|e| e.to_string())?; db.last_insert_rowid() };
    let mut missed = vec![];
    for t in &targets {
        if over { missed.push(t.clone()); continue }
        let reply = if matches!(sender, "me" | "nuttle") { String::new() } else { format!("\n（要回就用 Nuttle 工具 team_say，to 填 {sender}；不用回就不回）") };
        let msg = format!("{MARK}「{gname}」· {from_name} → 你] {text}{reply}");
        if let Err(e) = crate::agent::say(app, t, &msg, None).await { crate::elog!("[nuttle] 小组消息没送到 {t}：{}", e.1); missed.push(t.clone()); }
    }
    if !missed.is_empty() { let _ = app.db().execute("UPDATE crew_msgs SET missed = ?1 WHERE id = ?2", params![missed.join(","), id]); }
    crate::events::emit("crew");
    Ok(json!({ "ok": true, "id": id, "delivered": targets.len() - missed.len(), "missed": missed, "note": if over { json!(format!("这个小组一小时内 AI 发的消息已到 {AI_PER_HOUR} 条，这条只记录没送达；需要的话请人来转达")) } else { Value::Null } }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn membership() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE agent_projects (id TEXT, name TEXT, project_id INTEGER); CREATE TABLE work_projects (id INTEGER, name TEXT);
            CREATE TABLE agent_sessions (id TEXT, project TEXT, agent TEXT, title TEXT, st TEXT, updated INTEGER, item_id INTEGER);
            CREATE TABLE crew_members (project INTEGER, session TEXT, on_ INTEGER, PRIMARY KEY (project, session));
            INSERT INTO agent_projects VALUES ('a', 'A', 1), ('b', 'B', 2); INSERT INTO work_projects VALUES (1, 'A'), (2, 'B');").unwrap();
        let t = now();
        db.execute("INSERT INTO agent_sessions VALUES ('s1','a','codex','一',  'idle',?1,NULL),('s2','a','codex','二','idle',?2,NULL),('s3','b','claude','三','idle',?1,NULL),('s4','a','codex','四','stopped',?1,NULL)", params![t, t - 2 * AUTO_SECS]).unwrap();
        let ids = |db: &Connection| members(db, 1).iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&db), ["s1"], "一天内动过、没停的才自动在");
        db.execute("INSERT INTO crew_members VALUES (1,'s3',1),(1,'s1',0)", []).unwrap();
        assert_eq!(ids(&db), ["s3"], "手动拉进跨项目的、移出的不再自动回来");
        assert_eq!(groups_of(&db, "s3"), [2, 1]);
        assert!(groups_of(&db, "s1").is_empty());
        db.execute_batch("CREATE TABLE crew_msgs (id INTEGER PRIMARY KEY, project INTEGER, sender TEXT, to_ids TEXT, text TEXT, missed TEXT DEFAULT '', at INTEGER); INSERT INTO crew_msgs VALUES (1,1,'me','','旧','',1),(2,1,'s3','me','新','',2);").unwrap();
        assert!(list(&db).is_empty(), "一个成员不成组");
        db.execute("UPDATE crew_members SET on_ = 1", []).unwrap();
        let l = list(&db);
        assert_eq!((l.len(), l[0]["project"].as_i64(), l[0]["n"].as_u64(), l[0]["last"]["text"].as_str(), l[0]["last"]["from_name"].as_str()), (1, Some(1), Some(2), Some("新"), Some("三")));
    }
}
