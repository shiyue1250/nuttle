//! 等你拍板的「决定」（NDS 28 · 一次决定协调多个任务）：AI 遇到要人取舍的事，提一条决定，挂上被它挡住的事项；
//! 同一项目同一个问题只问一次——还没答的合并进去，已经答过的直接把上次的答案还给 AI，不再打扰。
//! 答完写进每个事项的历史；「记为项目原则」另走长期记忆的候选确认，只决定一次也能完成工作。
//! 暂缓 = 到点前不出现在「等你拍板」，到点自动回来。

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::now;

pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS decisions(
  id INTEGER PRIMARY KEY AUTOINCREMENT, namespace TEXT NOT NULL DEFAULT '', project_id INTEGER, merge_key TEXT NOT NULL,
  question TEXT NOT NULL, premise TEXT NOT NULL DEFAULT '', options TEXT NOT NULL DEFAULT '[]', suggestion TEXT NOT NULL DEFAULT '',
  refs TEXT NOT NULL DEFAULT '[]', items TEXT NOT NULL DEFAULT '[]', asker TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'open', answer TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', remind_at INTEGER,
  rev INTEGER NOT NULL DEFAULT 1, created INTEGER NOT NULL, updated INTEGER NOT NULL, answered_at INTEGER);
CREATE INDEX IF NOT EXISTS decisions_open ON decisions(namespace, status, merge_key);";

/// 答过的同一问题在这么久内直接复用答案（前提变了另问）
const REUSE_SECS: i64 = 30 * 86400;

fn ie(e: impl ToString) -> String {
    e.to_string()
}
fn ns(db: &Connection) -> Result<String, String> {
    crate::bot_memory::namespace(db)
}
fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}
fn key(project: Option<i64>, question: &str) -> String {
    format!("{}|{}", project.unwrap_or(0), norm(question))
}
fn arr(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| json!([]))
}
fn text(b: &Value, k: &str, max: usize) -> Result<String, String> {
    let s = b[k].as_str().unwrap_or("").trim().to_string();
    if s.chars().count() > max {
        return Err(format!("{k} 最多 {max} 字"));
    }
    Ok(s)
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let g = |i: usize| r.get::<_, String>(i);
    Ok(json!({ "id": r.get::<_, i64>(0)?, "project_id": r.get::<_, Option<i64>>(1)?, "question": g(2)?, "premise": g(3)?,
        "options": arr(&g(4)?), "suggestion": g(5)?, "refs": arr(&g(6)?), "items": arr(&g(7)?), "asker": g(8)?, "status": g(9)?,
        "answer": g(10)?, "note": g(11)?, "remind_at": r.get::<_, Option<i64>>(12)?, "rev": r.get::<_, i64>(13)?,
        "created": r.get::<_, i64>(14)?, "updated": r.get::<_, i64>(15)?, "answered_at": r.get::<_, Option<i64>>(16)? }))
}
const COLS: &str = "id,project_id,question,premise,options,suggestion,refs,items,asker,status,answer,note,remind_at,rev,created,updated,answered_at";

fn one(db: &Connection, ns: &str, id: i64) -> Result<Value, String> {
    db.query_row(&format!("SELECT {COLS} FROM decisions WHERE id=?1 AND namespace=?2"), params![id, ns], row)
        .optional()
        .map_err(ie)?
        .ok_or_else(|| "没有该决定".into())
}

/// AI 提一条决定。返回 { id, merged } 或 { id, answered, answer }（已经答过，不再问）
pub fn raise(db: &Connection, b: &Value, who: &str) -> Result<Value, String> {
    let ns = ns(db)?;
    let question = text(b, "question", 300)?;
    if question.is_empty() {
        return Err("question 要写要人取舍的那件事".into());
    }
    let premise = text(b, "premise", 1000)?;
    let suggestion = text(b, "suggestion", 300)?;
    let options: Vec<String> = b["options"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().chars().take(80).collect::<String>()).filter(|s| !s.is_empty()).collect();
    if !(2..=5).contains(&options.len()) {
        return Err("options 要 2～5 个可选的做法".into());
    }
    let project = b["project_id"].as_i64().filter(|n| *n > 0);
    if let Some(p) = project {
        let ok: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM work_projects WHERE id=?1)", [p], |r| r.get(0)).map_err(ie)?;
        if !ok {
            return Err("没有该项目".into());
        }
    }
    // 被这个决定挡住的事项：只认同一项目里的
    let items: Vec<i64> = b["items"].as_array().into_iter().flatten().filter_map(Value::as_i64).take(20).collect();
    for i in &items {
        let p: Option<Option<i64>> = db.query_row("SELECT project_id FROM work_items WHERE id=?1", [i], |r| r.get(0)).optional().map_err(ie)?;
        match p {
            None => return Err(format!("没有事项 {i}")),
            Some(p) if project.is_some() && p != project => return Err(format!("事项 {i} 不在该项目中")),
            _ => {}
        }
    }
    let refs: Vec<Value> = b["refs"].as_array().into_iter().flatten().take(10).map(|r| json!({ "text": r["text"].as_str().unwrap_or("").chars().take(300).collect::<String>(), "ref": r["ref"].as_str().unwrap_or("").chars().take(200).collect::<String>() })).collect();
    let k = key(project, &question);
    let t = now();
    // 答过、前提没变：把上次的答案还给 AI
    let prev: Option<(i64, String, String)> = db
        .query_row("SELECT id,answer,premise FROM decisions WHERE namespace=?1 AND merge_key=?2 AND status='answered' AND answered_at>?3 ORDER BY answered_at DESC LIMIT 1", params![ns, k, t - REUSE_SECS], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(ie)?;
    if let Some((id, answer, p)) = prev.filter(|(_, _, p)| norm(p) == norm(&premise)) {
        let _ = p;
        return Ok(json!({ "id": id, "answered": true, "answer": answer, "note": "这个问题已经答过，前提没变，按上次的决定做" }));
    }
    let tx = db.unchecked_transaction().map_err(ie)?;
    let open: Option<(i64, String, String)> = tx
        .query_row("SELECT id,items,refs FROM decisions WHERE namespace=?1 AND merge_key=?2 AND status IN ('open','deferred') ORDER BY id DESC LIMIT 1", params![ns, k], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(ie)?;
    let out = if let Some((id, old_items, old_refs)) = open {
        let mut all: Vec<i64> = serde_json::from_str(&old_items).unwrap_or_default();
        for i in items {
            if !all.contains(&i) {
                all.push(i);
            }
        }
        let mut r: Vec<Value> = serde_json::from_str(&old_refs).unwrap_or_default();
        r.extend(refs.into_iter().filter(|x| !r.contains(x)).collect::<Vec<_>>());
        r.truncate(20);
        tx.execute("UPDATE decisions SET items=?1,refs=?2,rev=rev+1,updated=?3 WHERE id=?4", params![json!(all).to_string(), json!(r).to_string(), t, id]).map_err(ie)?;
        json!({ "id": id, "merged": true })
    } else {
        tx.execute(
            "INSERT INTO decisions(namespace,project_id,merge_key,question,premise,options,suggestion,refs,items,asker,created,updated) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)",
            params![ns, project, k, question, premise, json!(options).to_string(), suggestion, json!(refs).to_string(), json!(items).to_string(), who, t],
        )
        .map_err(ie)?;
        json!({ "id": tx.last_insert_rowid(), "merged": false })
    };
    tx.commit().map_err(ie)?;
    Ok(out)
}

/// 等你拍板里要出现的：未答的，加上暂缓到点了的
pub fn pending(db: &Connection) -> Vec<Value> {
    list(db, "open")
}

/// 决定页（NDS 28 today）的三栏：open = 待处理（含暂缓到点的）/ deferred = 暂缓中（还没到点）/ done = 已处理（答了或不用决定，近 30 天）
pub fn list(db: &Connection, status: &str) -> Vec<Value> {
    let Ok(ns) = ns(db) else { return vec![] };
    let t = now();
    let cond = match status {
        "deferred" => "status='deferred' AND COALESCE(remind_at,0)>?2",
        "done" => "status IN ('answered','cancelled') AND updated>?2-30*86400",
        _ => "(status='open' OR (status='deferred' AND COALESCE(remind_at,0)<=?2))",
    };
    let order = if status == "done" { "updated DESC LIMIT 100" } else { "id" };
    let Ok(mut st) = db.prepare(&format!("SELECT {COLS} FROM decisions WHERE namespace=?1 AND {cond} ORDER BY {order}")) else { return vec![] };
    let mut v: Vec<Value> = st.query_map(params![ns, t], row).map(|r| r.flatten().collect()).unwrap_or_default();
    for d in &mut v {
        let ids: Vec<i64> = d["items"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        d["blocked"] = json!(ids.iter().filter_map(|i| db.query_row("SELECT id,title,status,owner FROM work_items WHERE id=?1 AND dismissed=0", [i], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "owner": r.get::<_, Option<String>>(3)?.unwrap_or_default() }))).ok()).collect::<Vec<_>>());
        d["project"] = d["project_id"].as_i64().and_then(|p| db.query_row("SELECT name FROM work_projects WHERE id=?1", [p], |r| r.get::<_, String>(0)).ok()).map_or(Value::Null, Value::from);
    }
    v
}

/// 三栏各有几条（决定页的筛选计数）
pub fn counts(db: &Connection) -> Value {
    json!({ "open": list(db, "open").len(), "deferred": list(db, "deferred").len(), "done": list(db, "done").len() })
}

/// 人对一条决定的处理：answer（选了哪个做法）/ defer（到 remind_at 再提醒）/ cancel（这件事不用决定了）
pub fn act(db: &Connection, b: &Value) -> Result<Value, String> {
    let ns = ns(db)?;
    let id = b["id"].as_i64().ok_or("缺少 id")?;
    let d = one(db, &ns, id)?;
    if b["rev"] != d["rev"] {
        return Err("该决定已变化，请刷新后重新回答".into());
    }
    if d["status"] == "answered" || d["status"] == "cancelled" {
        return Err("该决定已处理过".into());
    }
    let t = now();
    let note = text(b, "note", 1000)?;
    match b["action"].as_str().unwrap_or("") {
        "answer" => {
            let answer = text(b, "answer", 300)?;
            if answer.is_empty() {
                return Err("选一个做法".into());
            }
            let tx = db.unchecked_transaction().map_err(ie)?;
            tx.execute("UPDATE decisions SET status='answered',answer=?1,note=?2,answered_at=?3,updated=?3,rev=rev+1 WHERE id=?4", params![answer, note, t, id]).map_err(ie)?;
            // 每个被挡住的事项历史里留一笔：决定了什么、依据哪条决定
            let quote = format!("决定 #{id}：{} → {answer}{}", d["question"].as_str().unwrap_or(""), if note.is_empty() { String::new() } else { format!("（{note}）") });
            for i in d["items"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
                let st: Option<String> = tx.query_row("SELECT status FROM work_items WHERE id=?1", [i], |r| r.get(0)).optional().map_err(ie)?;
                if let Some(st) = st {
                    tx.execute("INSERT INTO work_events(item_id,from_status,to_status,by,kind,quote,msg_ts,created) VALUES(?1,?2,?2,'human','decision',?3,?4,?4)", params![i, st, quote, t]).map_err(ie)?;
                }
            }
            tx.commit().map_err(ie)?;
        }
        "defer" => {
            let at = b["remind_at"].as_i64().filter(|a| *a > t && *a < t + 90 * 86400).ok_or("提醒时间要在之后 90 天内")?;
            db.execute("UPDATE decisions SET status='deferred',remind_at=?1,note=?2,updated=?3,rev=rev+1 WHERE id=?4", params![at, note, t, id]).map_err(ie)?;
        }
        "cancel" => {
            db.execute("UPDATE decisions SET status='cancelled',note=?1,updated=?2,rev=rev+1 WHERE id=?3", params![note, t, id]).map_err(ie)?;
        }
        _ => return Err("操作无效".into()),
    }
    one(db, &ns, id)
}

/// 开工资料（NDS 28 prep）：派给 AI 前给人核对这次带哪些——事项的原话出处（必需）、答过的相关决定（必需）、
/// 本项目已采用的工作原则（可选，人可以不带）。只列，不复制正文以外的东西
pub fn prep(db: &Connection, item: i64) -> Result<Value, String> {
    let ns = ns(db)?;
    let (pid, title, criteria): (Option<i64>, String, String) = db.query_row("SELECT project_id,title,criteria FROM work_items WHERE id=?1", [item], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(ie)?.ok_or("没有该事项")?;
    let sources = crate::store::rows(db, "SELECT id,platform,ref_id,quote,msg_ts FROM work_events WHERE item_id=?1 AND applied=1 AND by<>'agent' AND (COALESCE(ref_id,'')<>'' OR quote<>'') AND COALESCE(kind,'')<>'decision' ORDER BY id LIMIT 20", [item]).map_err(ie)?;
    let mut st = db.prepare("SELECT id,question,answer,note,answered_at FROM decisions WHERE namespace=?1 AND status='answered' AND EXISTS(SELECT 1 FROM json_each(decisions.items) WHERE value=?2) ORDER BY answered_at DESC LIMIT 10").map_err(ie)?;
    let decisions: Vec<Value> = st.query_map(params![ns, item], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "question": r.get::<_, String>(1)?, "answer": r.get::<_, String>(2)?, "note": r.get::<_, String>(3)?, "at": r.get::<_, Option<i64>>(4)? }))).map_err(ie)?.flatten().collect();
    let rules = match pid {
        Some(p) => crate::store::rows(db, "SELECT id,content,source,revision FROM bot_memories WHERE namespace=?1 AND scope='project' AND project_id=?2 AND state='active' ORDER BY priority DESC,id DESC LIMIT 20", params![ns, format!("work:{p}")]).map_err(ie)?,
        None => vec![],
    };
    Ok(json!({ "item": item, "project_id": pid, "title": title, "criteria": criteria, "sources": sources, "decisions": decisions, "rules": rules }))
}

/// AI 回头查一条决定答了没有（get_decision）
pub fn get(db: &Connection, id: i64) -> Result<Value, String> {
    one(db, &ns(db)?, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    #[test]
    fn one_answer_releases_all_and_is_not_asked_again() {
        let p = std::env::temp_dir().join(format!("nuttle-decisions-{}", hex::encode(crate::carry::random::<8>())));
        let _guard = store::TempDir(p.clone());
        let app = std::sync::Arc::new(store::open(p).unwrap());
        let db = app.db();
        db.execute_batch("INSERT INTO work_projects(id,name,created,updated) VALUES(901,'德国站',1,1);
            INSERT INTO work_items(id,project_id,platform,chat_id,kind,title,status,created,updated) VALUES(9011,901,'x','c','need','核对需求','raised',1,1),(9012,901,'x','c','need','做预览','raised',1,1),(9013,901,'x','c','need','校对','raised',1,1);").unwrap();
        let q = |items: Value| json!({ "project_id": 901, "question": "先验证再开发？", "options": ["同意先验证", "先不做"], "items": items });
        let a = raise(&db, &q(json!([9011, 9012])), "ai").unwrap();
        let b = raise(&db, &q(json!([9013])), "ai").unwrap();
        assert_eq!(a["id"], b["id"], "同一问题合并");
        assert_eq!(b["merged"], true);
        assert_eq!(pending(&db).len(), 1);
        let d = get(&db, a["id"].as_i64().unwrap()).unwrap();
        assert_eq!(d["items"], json!([9011, 9012, 9013]));
        assert!(act(&db, &json!({ "id": d["id"], "rev": 0, "action": "answer", "answer": "同意先验证" })).is_err(), "rev 对不上不收");
        act(&db, &json!({ "id": d["id"], "rev": d["rev"], "action": "answer", "answer": "同意先验证" })).unwrap();
        let n: i64 = db.query_row("SELECT count(*) FROM work_events WHERE kind='decision'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3, "三个事项都记上");
        assert!(pending(&db).is_empty());
        let again = raise(&db, &q(json!([9011])), "ai").unwrap();
        assert_eq!(again["answered"], true, "答过不再问");
        assert!(raise(&db, &json!({ "question": "x", "options": ["a"] }), "ai").is_err(), "至少两个做法");
    }
}
