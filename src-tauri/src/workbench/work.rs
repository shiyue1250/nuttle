//! 在做：会话开「AI 跟进」→ 用户自己配的模型把新消息整理成事项
//! （需求 / 待办 / 卡点 / 决定，每次变化带原话）→ 事项归到一件「在做」→ 按一件在做出项目周报、客户交付报告。
//! 交付物的清单由程序从事项表出，模型只写一两句总结（清单不经模型，就不会被编）。只整理逐个会话开了 AI 跟进的会话。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::insights::{cut, parse_json, quote_found};
use crate::store::{self, now, Shared};

/// 第一期只接微信本机会话
pub const PLATFORM: &str = "wechat-local";
const TRACK: [&str; 2] = [include_str!("../../insights/work_track.md"), include_str!("../../insights/work_track.en.md")];
const BATCH_CHARS: usize = 10_000;
/// 每批带上一批最后几条作上文
const CONTEXT: usize = 20;
/// 打开会话时自动整理的最短间隔
const AUTO_GAP: i64 = 600;
const FIRST_DAYS: i64 = 30;
const KINDS: &[&str] = &["need", "todo", "block", "decision"];
/// 算「完成」的状态：周报「本周完成」、面板不再列
const FINISHED: &[&str] = &["accepted", "done", "resolved", "dropped", "noted"];

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 需求的类别（做完的按发版说明的写法分）
const CATS: &[&str] = &["新增", "修复", "优化", "调整"];

/// AI 说的这一步要人核对：需求的上线、验收
fn checked(kind: &str, to: &str) -> bool {
    kind == "need" && matches!(to, "delivered" | "accepted")
}

fn statuses(kind: &str) -> &'static [&'static str] {
    match kind {
        "need" => &["raised", "doing", "delivered", "accepted", "dropped"],
        "todo" => &["open", "done", "dropped"],
        "block" => &["open", "resolved"],
        _ => &["noted"],
    }
}

/// 状态的叫法：和界面的 WK_ST 一致
pub(crate) fn status_label(s: &str, en: bool) -> &'static str {
    match (s, en) {
        ("raised", false) => "要做",
        ("doing", false) => "在做",
        ("delivered" | "done", false) => "已完成",
        ("accepted", false) => "已验收",
        ("dropped", false) => "已取消",
        ("open", false) => "待做",
        ("resolved", false) => "已解决",
        ("raised", true) => "to do",
        ("doing", true) => "in progress",
        ("delivered" | "done", true) => "done",
        ("accepted", true) => "accepted",
        ("dropped", true) => "dropped",
        ("open", true) => "open",
        ("resolved", true) => "resolved",
        _ => "",
    }
}

fn norm(t: &str) -> String {
    t.split_whitespace().collect::<String>().to_lowercase()
}

fn is_me(owner: &str) -> bool {
    owner == "我" || owner.eq_ignore_ascii_case("me")
}

/// 做完了、还要等提的那个人点头：只有别人提的需求才有这一步；自己记的、AI 登记的做完就是完成
fn waits(asker: &Value) -> bool {
    asker.as_str().is_some_and(|a| !a.is_empty() && !is_me(a))
}
/// 还没完的需求与卡点，口径同 waits
pub(crate) const UNFINISHED: &str = "(kind='need' AND (status IN ('raised','doing') OR status='delivered' AND asker NOT IN ('','我','me')) OR kind='block' AND status='open')";
/// 读经过时跳过：旧版在事项做完以后，会话每聊一轮还往卡上记一笔「AI 交回」，与这件事无关，还会把真正完成的那条挤出最近几条（现在不再记，见 agent::item_note）
pub(crate) const OWN_EVENTS: &str = "NOT (COALESCE(kind,'')='ai_done' AND from_status=to_status AND to_status NOT IN ('raised','doing','open'))";

fn day(ts: i64) -> String {
    Local.timestamp_opt(ts, 0).single().map(|d| d.format("%m-%d").to_string()).unwrap_or_default()
}
fn days(a: i64, b: i64, en: bool) -> String {
    format!("{}{}{}", day(a), if en { " – " } else { " 至 " }, day(b))
}

/// 给人看的截止日：只写月日，离今天超过 300 天才带年份（同界面 core.js 的 fmtYmd）
fn due_day(d: &str) -> String {
    match chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") {
        Ok(x) if (Local::now().date_naive() - x).num_days().abs() <= 300 => x.format("%m-%d").to_string(),
        _ => d.to_string(),
    }
}

// ── 会话：AI 跟进开关、成员角色 ──

pub fn convo(db: &Connection, p: &str, c: &str) -> rusqlite::Result<Option<Value>> {
    Ok(store::rows(db, "SELECT * FROM work_convos WHERE platform=?1 AND chat_id=?2", params![p, c])?.into_iter().next().map(|mut r| {
        for k in ["roles", "last_stats"] {
            let v = r.get(k).and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
            r.insert(k.into(), v);
        }
        r.insert("enabled".into(), json!(r.get("enabled") == Some(&json!(1))));
        Value::Object(r)
    }))
}

/// 开了 AI 跟进的微信会话（关注的后台读取名单要带上它们）
pub fn tracked(db: &Connection) -> Vec<String> {
    store::rows(db, "SELECT chat_id FROM work_convos WHERE platform=?1 AND enabled=1", [PLATFORM])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| r.get("chat_id").and_then(Value::as_str).map(String::from))
        .collect()
}

/// 会话三选一：参与 = 开着整理（enabled=1）；否则在关注名单里是关注；否则不处理。状态不另存
pub fn relation(db: &Connection, p: &str, c: &str) -> &'static str {
    if store::count(db, "SELECT COUNT(*) FROM work_convos WHERE platform=?1 AND chat_id=?2 AND enabled=1", params![p, c]).unwrap_or(0) > 0 {
        "participate"
    } else if p == PLATFORM && crate::follows::list(db).iter().any(|u| u == c) {
        "watch"
    } else {
        "ignore"
    }
}

/// 只算参与的会话里的事项：「还没归到哪件事」、首页、我的周报；人从简报交来的待办没有会话，也算。用在别名 i 的 work_items 上
pub(crate) const ACTIVE: &str = "(i.chat_id = '' OR EXISTS (SELECT 1 FROM work_convos w WHERE w.platform=i.platform AND w.chat_id=i.chat_id AND w.enabled=1))";

/// 简报「交给在做」：在这件在做里建一条人建的待办（没有会话），第一条事件带那句原话。返回在做的名字
pub fn add_todo(db: &Connection, project: i64, title: &str, ev: &Value) -> Result<String, String> {
    let name: String = db.query_row("SELECT name FROM work_projects WHERE id=?1", [project], |r| r.get(0)).map_err(|_| "没有该项目".to_string())?;
    let title = title.trim();
    if title.is_empty() {
        return Err("标题不能为空".into());
    }
    let (s, t) = (|k: &str| ev[k].as_str().unwrap_or("").to_string(), now());
    let tx = db.unchecked_transaction().map_err(ie)?;
    tx.execute(
        "INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, status, by, created, updated) VALUES (?1,?2,'','todo',?3,'我','open','human',?4,?4)",
        params![project, s("platform"), cut(title, 200), t],
    )
    .map_err(ie)?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, applied, created) VALUES (?1,NULL,'open','human',?2,?3,?4,?5,?6,1,?6)",
        params![id, s("platform"), s("kind"), s("id"), cut(&s("quote"), 500), t],
    )
    .map_err(ie)?;
    tx.commit().map_err(ie)?;
    Ok(name)
}

/// 首页 / 侧栏：参与的会话数、还在做的件数、等我做的条数；「要你处理」里的逾期事项与这一周的周报草稿
pub fn home(db: &Connection) -> Value {
    let mine = store::count(
        db,
        &format!("SELECT COUNT(*) FROM work_items i WHERE dismissed=0 AND owner IN ('我','me') AND kind NOT IN ('decision','block') AND status NOT IN ('accepted','done','resolved','dropped','noted','delivered') AND {ACTIVE}"),
        [],
    )
    .unwrap_or(0);
    let today = Local::now().format("%Y-%m-%d").to_string();
    let overdue = store::rows(
        db,
        &format!(
            "SELECT i.id, i.title, i.due, i.chat_id, i.project_id, COALESCE(p.name,'') AS project FROM work_items i LEFT JOIN work_projects p ON p.id = i.project_id
         WHERE i.dismissed=0 AND i.due IS NOT NULL AND i.due < ?1 AND i.kind IN ('need','todo') AND i.status NOT IN ('accepted','done','dropped','delivered') AND {ACTIVE}
         ORDER BY i.due LIMIT 5"
        ),
        [&today],
    )
    .unwrap_or_default();
    let drafts = store::rows(
        db,
        "SELECT MAX(o.id) AS id, o.project_id, p.name FROM work_outputs o JOIN work_projects p ON p.id = o.project_id
         WHERE o.kind='weekly' AND o.status='draft' AND o.since=?1 AND p.status='active' GROUP BY o.project_id",
        [last_week(now()).0],
    )
    .unwrap_or_default();
    let projects = store::count(db, "SELECT COUNT(*) FROM work_projects WHERE status='active'", []).unwrap_or(0);
    // 要你拍板：人改过的事项，AI 从新消息里看出状态变了——比人最后一次改动晚、和现在的状态不同，人再改一次就不列
    let suggest = store::rows(
        db,
        &format!(
            "SELECT i.id, i.title, e.to_status, i.chat_id, e.msg_ts FROM work_items i JOIN work_events e ON e.item_id = i.id
         WHERE e.id = (SELECT MAX(id) FROM work_events WHERE item_id = i.id AND by='ai' AND applied=0)
           AND e.to_status <> i.status AND i.dismissed=0 AND {ACTIVE}
         ORDER BY e.created DESC LIMIT 5"
        ),
        [],
    )
    .unwrap_or_default();
    json!({ "tracked": tracked(db).len(), "projects": projects, "mine": mine, "overdue": overdue, "drafts": drafts, "suggest": suggest })
}

/// 三选一（relation）或开关、读多少历史、成员角色。参与要先配好模型；改走事项保留
pub fn set_convo(db: &Connection, b: &Value, model_ready: bool) -> Result<(), String> {
    let (p, c) = (b["platform"].as_str().unwrap_or(""), b["chat_id"].as_str().unwrap_or(""));
    if p != PLATFORM || c.is_empty() {
        return Err("该会话暂不能设为「参与」".into());
    }
    let t = now();
    let old = convo(db, p, c).map_err(ie)?;
    // 参与 = 开整理；关注 = 关整理 + 进关注名单；不处理 = 关整理 + 出关注名单
    let mut b = b.clone();
    if let Some(r) = b.get("relation").and_then(Value::as_str).map(String::from) {
        let follow = match r.as_str() {
            "participate" => None,
            "watch" => Some(true),
            "ignore" => Some(false),
            _ => return Err("relation 只能是 participate / watch / ignore".into()),
        };
        b["enabled"] = json!(follow.is_none());
        if let Some(on) = follow {
            let mut list = crate::follows::list(db);
            list.retain(|u| u != c);
            if on {
                list.push(c.to_string());
            }
            crate::follows::set(db, &json!({ "wechat": list }))?;
            if old.is_none() {
                return Ok(());
            }
        }
    }
    if let Some(on) = b["enabled"].as_bool() {
        if on && !model_ready {
            return Err("尚未配置模型。在「设置 → AI → 配置模型」中填写地址、Key 与主模型".into());
        }
        let since = match b["days"].as_i64() {
            None | Some(30) => t - FIRST_DAYS * 86400,
            Some(0) => 0,
            Some(_) => return Err("days 只能是 30 或 0".into()),
        };
        if old.is_none() {
            db.execute(
                "INSERT INTO work_convos (platform, chat_id, name, enabled, since, cursor, created, updated) VALUES (?1,?2,?3,?4,?5,?5,?6,?6)",
                params![p, c, b["name"].as_str().unwrap_or(""), on as i64, since, t],
            )
            .map_err(ie)?;
        } else {
            db.execute("UPDATE work_convos SET enabled=?1, updated=?2 WHERE platform=?3 AND chat_id=?4", params![on as i64, t, p, c]).map_err(ie)?;
            if !on {
                revoke_tracking(db, Some(c));
            }
        }
    } else if old.is_none() {
        return Err("该会话尚未设为「参与」".into());
    }
    if let Some(n) = b["name"].as_str().filter(|n| !n.is_empty()) {
        db.execute("UPDATE work_convos SET name=?1 WHERE platform=?2 AND chat_id=?3", params![n, p, c]).map_err(ie)?;
    }
    if let Some(set) = b["roles"].as_object() {
        let mut roles = convo(db, p, c).map_err(ie)?.map(|v| v["roles"].clone()).unwrap_or_else(|| json!({}));
        for (name, role) in set {
            match role.as_str() {
                Some(r @ ("client" | "colleague")) => roles[name] = json!({ "role": r, "by": "human" }),
                None if role.is_null() => {
                    roles.as_object_mut().map(|o| o.remove(name));
                }
                _ => return Err("角色只能是 client / colleague".into()),
            }
        }
        db.execute("UPDATE work_convos SET roles=?1, updated=?2 WHERE platform=?3 AND chat_id=?4", params![roles.to_string(), t, p, c]).map_err(ie)?;
    }
    Ok(())
}

/// 一条会话消息
struct Msg {
    id: String,
    name: String,
    text: String,
    ts: i64,
    me: bool,
    data: String,
}

fn messages(db: &Connection, p: &str, c: &str, after: i64) -> rusqlite::Result<Vec<Msg>> {
    let mut st = db.prepare(
        "SELECT id, data, COALESCE(json_extract(data,'$.nickname'),''), COALESCE(json_extract(data,'$.content'),''), COALESCE(json_extract(data,'$.create_time'),0), COALESCE(json_extract(data,'$.self'),0)
         FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2 AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?3
         ORDER BY CAST(json_extract(data,'$.create_time') AS INTEGER), rowid",
    )?;
    let out = st
        .query_map(params![p, c, after], |r| {
            Ok(Msg { id: r.get(0)?, data: r.get(1)?, name: r.get(2)?, text: r.get(3)?, ts: r.get(4)?, me: r.get::<_, i64>(5).unwrap_or(0) == 1 })
        })?
        .collect();
    out
}

/// 只去掉 `[图片]` 这类占位与空消息；「好的」「可以」留着——可能就是验收
fn placeholder(t: &str) -> bool {
    let t = t.trim();
    t.is_empty() || (t.starts_with('[') && t.ends_with(']') && t.chars().count() <= 8) || t.contains("不支持展示该内容")
}

pub fn pending(db: &Connection, p: &str, c: &str) -> i64 {
    let cursor = convo(db, p, c).ok().flatten().and_then(|v| v["cursor"].as_i64()).unwrap_or(0);
    store::count(db, "SELECT COUNT(*) FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2 AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?3", params![p, c, cursor])
        .unwrap_or(0)
}

/// 会话里说过话的人 + 角色。「我」由消息的 self 标出
pub fn members(db: &Connection, p: &str, c: &str) -> Vec<Value> {
    let roles = convo(db, p, c).ok().flatten().map(|v| v["roles"].clone()).unwrap_or_default();
    store::rows(
        db,
        "SELECT COALESCE(json_extract(data,'$.nickname'),'') AS name, MAX(COALESCE(json_extract(data,'$.self'),0)) AS me, COUNT(*) AS n
         FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2 GROUP BY 1 ORDER BY n DESC LIMIT 500",
        params![p, c],
    )
    .unwrap_or_default()
    .into_iter()
    .filter(|r| r.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty() && n != "null"))
    .map(|r| {
        let name = r.get("name").and_then(Value::as_str).unwrap_or("");
        json!({ "name": name, "self": r.get("me") == Some(&json!(1)), "count": r.get("n"), "role": roles[name]["role"], "by": roles[name]["by"] })
    })
    .collect()
}

// ── 在做 ──

/// 整理事项时「已有事项」的范围：这个会话自己的，加上它挂着的在做里别的会话整理出的。
/// 一个项目绑了两个群、同一条通知两边都发时，只按会话看会把同一件事记两遍（真实库：项目 7 的 15 条里有 4 对）
fn item_scope(db: &Connection, p: &str, c: &str) -> rusqlite::Result<String> {
    let ids: Vec<String> = attached(db, p, c)?.iter().filter_map(|x| x["id"].as_i64()).map(|i| i.to_string()).collect();
    Ok(if ids.is_empty() { "(platform=?1 AND chat_id=?2)".into() } else { format!("((platform=?1 AND chat_id=?2) OR project_id IN ({}))", ids.join(",")) })
}

fn attached(db: &Connection, p: &str, c: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(projects(db)?.into_iter().filter(|x| x["status"] == "active" && x["convos"].as_array().into_iter().flatten().any(|v| v["platform"] == p && v["chat_id"] == c)).collect())
}

pub fn projects(db: &Connection) -> rusqlite::Result<Vec<Value>> {
    let list = store::rows(db, "SELECT * FROM work_projects ORDER BY status, updated DESC", [])?;
    Ok(list
        .into_iter()
        .map(|mut r| {
            for k in ["convos", "topics", "lives"] {
                let v = r.get(k).and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!([]));
                r.insert(k.into(), v);
            }
            let id = r.get("id").and_then(Value::as_i64).unwrap_or(0);
            r.insert("progress".into(), progress(db, id));
            Value::Object(r)
        })
        .collect())
}

/// 进度口径：need 中已完成 + 已验收 / need 总数（不含不做了）；卡点、等我做的单列
pub fn progress(db: &Connection, project: i64) -> Value {
    let rows = store::rows(db, "SELECT kind, status, owner FROM work_items WHERE project_id=?1 AND dismissed=0", [project]).unwrap_or_default();
    let (mut need, mut accepted, mut delivered, mut doing, mut raised, mut blocked, mut mine) = (0, 0, 0, 0, 0, 0, 0);
    for r in rows {
        let (k, s, o) = (r["kind"].as_str().unwrap_or(""), r["status"].as_str().unwrap_or(""), r["owner"].as_str().unwrap_or(""));
        if k == "need" && s != "dropped" {
            need += 1;
            match s {
                "accepted" => accepted += 1,
                "delivered" => delivered += 1,
                "doing" => doing += 1,
                _ => raised += 1,
            }
        }
        if k == "block" && s == "open" {
            blocked += 1;
        }
        // 等我做的：做完的不算，卡点在等别人也不算
        if is_me(o) && !FINISHED.contains(&s) && s != "delivered" && k != "decision" && k != "block" {
            mine += 1;
        }
    }
    json!({ "need": need, "accepted": accepted, "delivered": delivered, "doing": doing, "raised": raised, "blocked": blocked, "mine": mine })
}

/// 新建或改一件在做；挂 / 摘会话；做完 / 重新打开。会话挂上时，本会话还没归的事项归过去
pub fn save_project(db: &Connection, b: &Value) -> Result<i64, String> {
    let t = now();
    let id = match b["id"].as_i64() {
        Some(id) => {
            if store::count(db, "SELECT COUNT(*) FROM work_projects WHERE id=?1", [id]).map_err(ie)? == 0 {
                return Err("没有该项目".into());
            }
            // 删除：交付物一起删，事项留下、变成「还没归到哪件事」
            if b["delete"] == true {
                let tx = db.unchecked_transaction().map_err(ie)?;
                tx.execute("DELETE FROM work_outputs WHERE project_id=?1", [id]).map_err(ie)?;
                tx.execute("DELETE FROM project_notes WHERE project_id=?1", [id]).map_err(ie)?;   // 个人笔记跟项目走
                tx.execute("UPDATE work_items SET project_id=NULL WHERE project_id=?1", [id]).map_err(ie)?;
                tx.execute("DELETE FROM work_projects WHERE id=?1", [id]).map_err(ie)?;
                tx.commit().map_err(ie)?;
                return Ok(id);
            }
            id
        }
        None => {
            let name = b["name"].as_str().unwrap_or("").trim();
            if name.is_empty() || name.chars().count() > 40 {
                return Err("名字要 1~40 字".into());
            }
            db.execute("INSERT INTO work_projects (name, created, updated) VALUES (?1,?2,?2)", params![name, t]).map_err(ie)?;
            let id = db.last_insert_rowid();
            crate::bot_memory::seed_project(db, id);
            id
        }
    };
    if let Some(n) = b["name"].as_str().map(str::trim) {
        if n.is_empty() || n.chars().count() > 40 {
            return Err("名字要 1~40 字".into());
        }
        db.execute("UPDATE work_projects SET name=?1, updated=?2 WHERE id=?3", params![n, t, id]).map_err(ie)?;
    }
    if let Some(g) = b["goal"].as_str() {
        if g.chars().count() > 200 {
            return Err("目标不超过 200 字".into());
        }
        db.execute("UPDATE work_projects SET goal=?1, updated=?2 WHERE id=?3", params![g.trim(), t, id]).map_err(ie)?;
    }
    match b["status"].as_str() {
        Some("done") => db.execute("UPDATE work_projects SET status='done', done_at=?1, updated=?1 WHERE id=?2", params![t, id]).map_err(ie)?,
        Some("active") => db.execute("UPDATE work_projects SET status='active', done_at=NULL, updated=?1 WHERE id=?2", params![t, id]).map_err(ie)?,
        Some(_) => return Err("状态只能是 active / done".into()),
        None => 0,
    };
    let mut convos: Vec<Value> = serde_json::from_str(&db.query_row("SELECT convos FROM work_projects WHERE id=?1", [id], |r| r.get::<_, String>(0)).map_err(ie)?).unwrap_or_default();
    let key = |v: &Value| (v["platform"].as_str().unwrap_or("").to_string(), v["chat_id"].as_str().unwrap_or("").to_string());
    if let Some(a) = b.get("add_convo").filter(|v| v.is_object()) {
        let (p, c) = key(a);
        if convo(db, &p, &c).map_err(ie)?.is_none() {
            return Err("请先将该会话设为「参与」".into());
        }
        if !convos.iter().any(|v| key(v) == (p.clone(), c.clone())) {
            convos.push(json!({ "platform": p, "chat_id": c }));
        }
        db.execute("UPDATE work_items SET project_id=?1, updated=?2 WHERE platform=?3 AND chat_id=?4 AND project_id IS NULL", params![id, t, p, c]).map_err(ie)?;
    }
    if let Some(r) = b.get("remove_convo").filter(|v| v.is_object()) {
        let k = key(r);
        convos.retain(|v| key(v) != k);
    }
    db.execute("UPDATE work_projects SET convos=?1 WHERE id=?2", params![json!(convos).to_string(), id]).map_err(ie)?;
    // 挂 / 摘知识分类
    let mut topics: Vec<i64> = serde_json::from_str(&db.query_row("SELECT topics FROM work_projects WHERE id=?1", [id], |r| r.get::<_, String>(0)).map_err(ie)?).unwrap_or_default();
    if let Some(t) = b["add_topic"].as_i64() {
        if store::count(db, "SELECT COUNT(*) FROM kb_topics WHERE id=?1", [t]).map_err(ie)? == 0 {
            return Err("没有该知识分类".into());
        }
        if !topics.contains(&t) {
            topics.push(t);
        }
    }
    if let Some(t) = b["remove_topic"].as_i64() {
        topics.retain(|x| *x != t);
    }
    db.execute("UPDATE work_projects SET topics=?1, updated=?2 WHERE id=?3", params![json!(topics).to_string(), t, id]).map_err(ie)?;
    // 挂 / 摘直播间：按平台 + 主播，这个主播录过的、以后录的直播都归到项目下
    let mut lives: Vec<Value> = serde_json::from_str(&db.query_row("SELECT lives FROM work_projects WHERE id=?1", [id], |r| r.get::<_, String>(0)).map_err(ie)?).unwrap_or_default();
    let lk = |v: &Value| (v["platform"].as_str().unwrap_or("").to_string(), v["author"].as_str().unwrap_or("").to_string());
    if let Some(a) = b.get("add_live").filter(|v| v.is_object()) {
        let k = lk(a);
        if k.0.is_empty() || k.1.is_empty() || !LIVE_PLATFORMS.contains(&k.0.as_str()) {
            return Err("缺平台或主播".into());
        }
        if !lives.iter().any(|v| lk(v) == k) {
            lives.push(json!({ "platform": k.0, "author": k.1 }));
        }
    }
    if let Some(r) = b.get("remove_live").filter(|v| v.is_object()) {
        let k = lk(r);
        lives.retain(|v| lk(v) != k);
    }
    db.execute("UPDATE work_projects SET lives=?1 WHERE id=?2", params![json!(lives).to_string(), id]).map_err(ie)?;
    Ok(id)
}

// ── 事项 ──

fn items_where(db: &Connection, w: &str, p: impl rusqlite::Params, events: usize) -> rusqlite::Result<Vec<Value>> {
    let list = store::rows(db, &format!("SELECT * FROM work_items i WHERE {w} ORDER BY updated DESC"), p)?;
    // 哪些事项交给过 AI：一次取全，没交过的（绝大多数）不用每条再翻一遍会话表
    let given: HashSet<i64> = db.prepare_cached("SELECT DISTINCT item_id FROM agent_sessions WHERE item_id IS NOT NULL")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    list.into_iter()
        .map(|mut r| {
            let id = r.get("id").and_then(Value::as_i64).unwrap_or(0);
            let ev = store::rows(db, &format!("SELECT * FROM work_events WHERE item_id=?1 AND {OWN_EVENTS} ORDER BY msg_ts DESC, id DESC LIMIT {events}"), [id])?;
            r.insert("events".into(), Value::Array(ev.into_iter().map(Value::Object).collect()));
            // 交给 AI 的会话：卡片上一行灰字「AI 在做 · 等你批准」「AI 做完了 · 2 个会话」
            let (n, live, wait): (i64, i64, i64) = if !given.contains(&id) { (0, 0, 0) } else { db.query_row(
                "SELECT COUNT(*), COALESCE(SUM(st IN ('running','waiting')),0), COALESCE(SUM((SELECT COUNT(*) FROM agent_asks a WHERE a.session=s.id AND a.result IS NULL)>0),0) FROM agent_sessions s WHERE item_id=?1",
                [id],
                |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)),
            )? };
            // 还在等的上游：卡片上一行「等 #12」
            if r.get("deps").and_then(Value::as_str).is_some_and(|d| !d.is_empty()) {
                let w = waiting_on(db, id);
                if !w.is_empty() { r.insert("waits".into(), json!(w)); }
            }
            if n > 0 {
                // 悬停看是哪个会话认领了它（同一项目多个会话时不撞车）
                let who: Option<String> = db.query_row("SELECT agent || ' · ' || title FROM agent_sessions WHERE item_id=?1 AND st != 'stopped' ORDER BY updated DESC LIMIT 1", [id], |x| x.get(0)).optional()?;
                r.insert("ai".into(), json!({ "n": n, "live": live, "wait": wait, "who": who }));
            }
            Ok(Value::Object(r))
        })
        .collect()
}

/// 人改事项：状态（只能是该类型的）、负责人、截止、标题、归属、划掉。改过的标 by=human，AI 不再改
/// 把 other 并进 keep：同一个项目里同一件事记了两条时由人点。other 的经过搬到 keep、keep 没有截止日期就用 other 的，
/// other 标成已划掉。返回撤销要用的东西（搬了哪些经过、有没有带过来截止日期）；不自动合并，也不跨项目
pub fn merge_item(db: &Connection, keep: i64, other: i64) -> Result<Value, String> {
    if keep == other {
        return Err("不能与自身合并".into());
    }
    let get = |id: i64| -> Result<(Option<i64>, Option<String>, i64), String> {
        db.query_row("SELECT project_id, due, dismissed FROM work_items WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(ie)?.ok_or_else(|| "没有该事项".to_string())
    };
    let ((pa, due_a, _), (pb, due_b, gone)) = (get(keep)?, get(other)?);
    if pa.is_none() || pa != pb {
        return Err("只能合并同一个项目里的两条".into());
    }
    if gone != 0 {
        return Err("该条已划掉".into());
    }
    let events: Vec<i64> = store::rows(db, "SELECT id FROM work_events WHERE item_id=?1", [other]).map_err(ie)?.iter().filter_map(|r| r["id"].as_i64()).collect();
    let took_due = due_a.is_none() && due_b.is_some();
    let tx = db.unchecked_transaction().map_err(ie)?;
    tx.execute("UPDATE work_events SET item_id=?1 WHERE item_id=?2", [keep, other]).map_err(ie)?;
    if took_due {
        tx.execute("UPDATE work_items SET due=?1 WHERE id=?2", params![due_b, keep]).map_err(ie)?;
    }
    tx.execute("UPDATE work_items SET dismissed=1, updated=?1 WHERE id=?2", params![now(), other]).map_err(ie)?;
    tx.execute("UPDATE work_items SET updated=?1, by='human' WHERE id=?2", params![now(), keep]).map_err(ie)?;
    tx.commit().map_err(ie)?;
    Ok(json!({ "keep": keep, "other": other, "events": events, "took_due": took_due }))
}

/// 撤销合并：经过搬回去、截止日期还回去、other 重新出现
pub fn unmerge_item(db: &Connection, u: &Value) -> Result<(), String> {
    let (keep, other) = (u["keep"].as_i64().ok_or("缺少 keep")?, u["other"].as_i64().ok_or("缺少 other")?);
    let tx = db.unchecked_transaction().map_err(ie)?;
    for e in u["events"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
        tx.execute("UPDATE work_events SET item_id=?1 WHERE id=?2 AND item_id=?3", [other, e, keep]).map_err(ie)?;
    }
    if u["took_due"] == true {
        tx.execute("UPDATE work_items SET due=NULL WHERE id=?1", [keep]).map_err(ie)?;
    }
    tx.execute("UPDATE work_items SET dismissed=0, updated=?1 WHERE id=?2", params![now(), other]).map_err(ie)?;
    tx.commit().map_err(ie)
}

fn acceptance_criteria(b: &Value, kind: &str) -> Result<String, String> {
    let criteria = b["criteria"].as_str().unwrap_or("").trim();
    if criteria.chars().count()>2000 || (!criteria.is_empty() && kind!="need") {
        return Err("验收条件仅用于需求，最多 2000 字 / Requirements only, up to 2000 characters".into());
    }
    Ok(criteria.to_string())
}

fn requirement(db: &Connection, item: i64) -> rusqlite::Result<Value> {
    let mut result = db.query_row("SELECT title,owner,due,criteria FROM work_items WHERE id=?1", [item], |r| {
        Ok(json!({"title":r.get::<_,String>(0)?,"owner":r.get::<_,Option<String>>(1)?,
            "due":r.get::<_,Option<String>>(2)?,"criteria":r.get::<_,String>(3)?}))
    })?;
    let refs = store::rows(db, "SELECT id,platform,ref_id,msg_ts FROM work_events WHERE item_id=?1 AND COALESCE(ref_id,'')<>'' AND applied=1 ORDER BY id", [item])?;
    result["sources"] = json!(refs);
    Ok(result)
}

/// 验收条件拆成逐项检查：一行一项，去掉列表符号
fn check_names(criteria: &str) -> Vec<String> {
    criteria.lines().map(|l| l.trim().trim_start_matches(['-', '*', '•', '·']).trim()).filter(|l| !l.is_empty()).take(20).map(|l| l.chars().take(200).collect()).collect()
}
/// 一项检查的结论：最近一条回执不通过 = fail；最近的独立回执通过 = pass；只有执行方自检或没有回执 = unknown（未核实）
fn check_state(c: &Value) -> &'static str {
    let r: Vec<&Value> = c["receipts"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    match r.last() {
        Some(x) if x["result"] == "fail" => "fail",
        _ if r.iter().rev().find(|x| x["by"] == "independent").is_some_and(|x| x["result"] == "pass") => "pass",
        _ => "unknown",
    }
}
/// 新版本的检查：上一版退回时只退了部分项，没退的那几项沿用上一版的回执（标 carried），其余重新核对
fn new_checks(criteria: &str, prev: Option<&Value>) -> Value {
    let prev = prev.and_then(Value::as_array);
    json!(check_names(criteria).into_iter().map(|name| {
        let old = prev.and_then(|p| p.iter().find(|c| c["name"] == name.as_str() && c["returned"] != true && c["state"] == "pass"));
        match old {
            Some(o) => json!({ "name": name, "state": "pass", "first": "pass", "carried": true, "receipts": o["receipts"] }),
            None => json!({ "name": name, "state": "unknown", "first": Value::Null, "receipts": [] }),
        }
    }).collect::<Vec<_>>())
}

/// A decision belongs to the submitted snapshot, even when the item moves again.
pub fn delivery(db: &Connection, b: &Value) -> Result<Value, String> {
    delivery_with(db, b, |_,_| Ok(()))
}

pub(crate) fn delivery_with(
    db: &Connection,
    b: &Value,
    bind: impl FnOnce(&Connection, i64) -> Result<(), String>,
) -> Result<Value, String> {
    let item = b["id"].as_i64().ok_or("缺少事项")?;
    let pid = b["project_id"].as_i64().ok_or("缺少项目")?;
    let action = b["delivery"].as_str().ok_or("缺少操作")?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    let status: String = tx.query_row(
        "SELECT i.status FROM work_items i JOIN work_projects p ON i.project_id=p.id
         WHERE i.id=?1 AND i.project_id=?2 AND i.kind='need' AND i.dismissed=0",
        params![item,pid], |r| r.get(0)).optional().map_err(ie)?.ok_or("事项已不可用")?;
    let snapshot = requirement(&tx, item).map_err(ie)?;
    if action != "list" {
        let version = b["version"].as_i64().ok_or("缺少版本")?;
        let (last, state) = tx.query_row(
            "SELECT version,decision FROM work_deliveries WHERE item_id=?1 ORDER BY version DESC LIMIT 1",
            [item], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?)))
            .optional().map_err(ie)?.unwrap_or_default();
        if version != last || status == "dropped" { return Err("事项已更改，请重新核对版本".into()); }
        let at = now();
        let to = match action {
            "submit" if state != "review" => {
                let body = b["body"].as_str().unwrap_or("").trim();
                if body.is_empty() || body.len()>200_000 { return Err("请填写交付内容，最多 200 KB".into()); }
                if b.get("expected_requirement").is_some_and(|v| *v != snapshot) {
                    return Err("需求已变化，请重新核对 / Requirement changed. Review it again.".into());
                }
                let prev: Option<String> = tx.query_row("SELECT checks FROM work_deliveries WHERE item_id=?1 AND version=?2 AND decision='returned'", params![item, last], |r| r.get(0)).optional().map_err(ie)?;
                let checks = new_checks(snapshot["criteria"].as_str().unwrap_or(""), prev.and_then(|p| serde_json::from_str::<Value>(&p).ok()).as_ref());
                // 交付版本关联成品版本（NDS 25）：记下提交时成品的最新版本号，成品之后再改也能查到验收的是哪一版
                let piece = match b["piece_id"].as_i64() {
                    Some(id) => Some(tx.query_row("SELECT title,(SELECT MAX(version) FROM piece_versions WHERE piece_id=pieces.id) FROM pieces WHERE id=?1 AND project_id=?2",
                        params![id, pid], |r| Ok(json!({ "id": id, "title": r.get::<_,String>(0)?, "version": r.get::<_,Option<i64>>(1)? }).to_string()))
                        .optional().map_err(ie)?.ok_or("成品不在该项目中")?),
                    None => None,
                };
                tx.execute("INSERT INTO work_deliveries(item_id,version,body,submitted_at,requirement,checks,piece) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![item,last+1,body,at,snapshot.to_string(),checks.to_string(),piece]).map_err(ie)?;
                bind(&tx,last+1)?;
                "delivered"
            }
            // 补一条检查回执：不升版本，首检状态保留；独立检查才能让这一项通过
            "check" if state == "review" => {
                let i = b["check"].as_u64().ok_or("缺少检查项")? as usize;
                let result = b["result"].as_str().filter(|r| matches!(*r, "pass" | "fail")).ok_or("检查结果只能是通过或不通过")?;
                let by = b["by"].as_str().filter(|r| matches!(*r, "self" | "independent")).ok_or("请说明是执行方自检还是独立检查")?;
                let checker = b["checker"].as_str().unwrap_or("").trim();
                let evidence = b["evidence"].as_str().unwrap_or("").trim();
                if checker.is_empty() || checker.chars().count() > 80 || evidence.chars().count() > 2000 { return Err("请填写检查方，依据最多 2000 字".into()); }
                let raw: String = tx.query_row("SELECT checks FROM work_deliveries WHERE item_id=?1 AND version=?2", params![item, last], |r| r.get(0)).map_err(ie)?;
                let mut checks: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
                let c = checks.get_mut(i).ok_or("没有该项检查")?;
                if c["receipts"].as_array().is_none() { c["receipts"] = json!([]); }
                c["receipts"].as_array_mut().ok_or("检查数据损坏")?.push(json!({ "result": result, "by": by, "checker": checker, "evidence": evidence, "at": at }));
                if c["first"].is_null() { c["first"] = json!(if by == "independent" { result } else { "unknown" }); }
                c["carried"] = json!(false);
                c["state"] = json!(check_state(c));
                tx.execute("UPDATE work_deliveries SET checks=?1 WHERE item_id=?2 AND version=?3", params![checks.to_string(), item, last]).map_err(ie)?;
                let mut versions = store::rows(&tx,"SELECT * FROM work_deliveries WHERE item_id=?1 ORDER BY version DESC",[item]).map_err(ie)?;
                for row in &mut versions {
                    row["requirement"] = serde_json::from_str(row["requirement"].as_str().unwrap_or("")).unwrap_or_else(|_|json!({}));
                    row["checks"] = serde_json::from_str(row["checks"].as_str().unwrap_or("")).unwrap_or_else(|_|json!([]));
                    if let Some(p) = row["piece"].as_str() { row["piece"] = serde_json::from_str(p).unwrap_or(Value::Null); }
                }
                tx.commit().map_err(ie)?;
                return Ok(json!({"project_id":pid,"versions":versions,"requirement":snapshot}));
            }
            "return" | "accept" if state == "review" && status == "delivered" => {
                let reviewer = b["reviewer"].as_str().unwrap_or("").trim();
                let reason = b["comment"].as_str().unwrap_or("").trim();
                if reviewer.is_empty() || reviewer.chars().count()>80 || reviewer.chars().any(char::is_control) {
                    return Err("请填写有效的验收人".into());
                }
                if (action=="return" && reason.is_empty()) || reason.chars().count()>2000 {
                    return Err("请核对意见，退回时须填写原因".into());
                }
                let verdict = if action=="accept" { "accepted" } else { "returned" };
                // 版本是否通过由逐项检查决定：有任一项没拿到独立通过回执，就不能整体验收
                if action == "accept" {
                    let raw: String = tx.query_row("SELECT checks FROM work_deliveries WHERE item_id=?1 AND version=?2", params![item, last], |r| r.get(0)).map_err(ie)?;
                    let checks: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
                    let open = checks.as_array().into_iter().flatten().filter(|c| check_state(c) != "pass").count();
                    if open > 0 { return Err(format!("还有 {open} 项检查未通过独立核对，请先记录检查或退回")); }
                }
                // 只退回失败项：标出退回的几项，下一版只重核它们，其余沿用
                if action == "return" {
                    let failed: Vec<u64> = b["failed"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                    let raw: String = tx.query_row("SELECT checks FROM work_deliveries WHERE item_id=?1 AND version=?2", params![item, last], |r| r.get(0)).map_err(ie)?;
                    let mut checks: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
                    if let Some(a) = checks.as_array_mut() {
                        // 没点名哪几项：退回没通过的（不通过 / 未核实），已通过的保留
                        for (i, c) in a.iter_mut().enumerate() { c["returned"] = json!(if failed.is_empty() { check_state(c) != "pass" } else { failed.contains(&(i as u64)) }); }
                    }
                    tx.execute("UPDATE work_deliveries SET checks=?1 WHERE item_id=?2 AND version=?3", params![checks.to_string(), item, last]).map_err(ie)?;
                }
                tx.execute("UPDATE work_deliveries SET decision=?1,reviewer=?2,comment=?3,reviewed_at=?4
                    WHERE item_id=?5 AND version=?6 AND decision='review'",
                    params![verdict,reviewer,reason,at,item,last]).map_err(ie)?;
                if action=="accept" { "accepted" } else { "doing" }
            }
            _ => return Err("请核对当前待审版本，不能重复提交或验收".into()),
        };
        tx.execute("UPDATE work_items SET status=?1,updated=?2,by='human' WHERE id=?3",params![to,at,item]).map_err(ie)?;
        tx.execute("INSERT INTO work_events(item_id,from_status,to_status,by,msg_ts,created) VALUES(?1,?2,?3,'human',?4,?4)",
            params![item,status,to,at]).map_err(ie)?;
    }
    let mut versions = store::rows(&tx,"SELECT * FROM work_deliveries WHERE item_id=?1 ORDER BY version DESC",[item]).map_err(ie)?;
    for row in &mut versions {
        row["requirement"] = serde_json::from_str(row["requirement"].as_str().unwrap_or("")).unwrap_or_else(|_|json!({}));
        row["checks"] = serde_json::from_str(row["checks"].as_str().unwrap_or("")).unwrap_or_else(|_|json!([]));
        if let Some(p) = row["piece"].as_str() { row["piece"] = serde_json::from_str(p).unwrap_or(Value::Null); }
    }
    tx.commit().map_err(ie)?;
    Ok(json!({"project_id":pid,"versions":versions,"requirement":snapshot}))
}

pub fn edit_item(db: &Connection, b: &Value) -> Result<(), String> {
    let id = b["id"].as_i64().ok_or("缺少 id")?;
    // 看板列内拖出来的顺序：只是排位置，不算人改了内容——不改 updated、不标 by=human、不记经过；null 回到自动排序
    if b.as_object().is_some_and(|o| o.contains_key("rank") && o.len() == 2) {
        return db.execute("UPDATE work_items SET rank=?1 WHERE id=?2", params![b["rank"].as_f64(), id]).map(|_| ()).map_err(ie);
    }
    let (kind, status): (String, String) = db
        .query_row("SELECT kind, status FROM work_items WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(ie)?
        .ok_or("没有该事项")?;
    let t = now();
    let tx = db.unchecked_transaction().map_err(ie)?;
    if b.get("criteria").is_some() {
        let criteria = acceptance_criteria(b, &kind)?;
        tx.execute("UPDATE work_items SET criteria=?1 WHERE id=?2",params![criteria,id]).map_err(ie)?;
    }
    if b.get("confirm").is_some() || b["status"].as_str().is_some_and(|s| s != status) {
        let pending: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM work_deliveries WHERE item_id=?1 AND decision='review')",[id],|r|r.get(0)).map_err(ie)?;
        if pending { return Err("请先核对交付版本，再验收或退回".into()); }
    }
    // 核对时点「确实」：AI 那条经过生效，状态跟它走；日子沿用原话那天（看板「你告诉客户的日子」、汇报都按它算）
    let mut status = status;
    if let Some(eid) = b["confirm"].as_i64() {
        let to: String = tx
            .query_row("SELECT to_status FROM work_events WHERE id=?1 AND item_id=?2 AND by='ai' AND applied=0", params![eid, id], |r| r.get(0))
            .optional()
            .map_err(ie)?
            .ok_or("该判断已处理过")?;
        tx.execute("UPDATE work_events SET applied=1 WHERE id=?1", [eid]).map_err(ie)?;
        tx.execute("UPDATE work_items SET status=?1 WHERE id=?2", params![to, id]).map_err(ie)?;
        status = to;
    }
    // 人动过这条：AI 还没处理的判断都算看过（applied=2），不再进核对 / 要你拍板（「人再改一次就不列」）
    tx.execute("UPDATE work_events SET applied=2 WHERE item_id=?1 AND by='ai' AND applied=0", [id]).map_err(ie)?;
    if let Some(s) = b["status"].as_str() {
        if !statuses(&kind).contains(&s) {
            return Err(format!("这类事项的状态只能是 {}", statuses(&kind).join(" / ")));
        }
        if s != status {
            tx.execute("UPDATE work_items SET status=?1 WHERE id=?2", params![s, id]).map_err(ie)?;
            tx.execute("INSERT INTO work_events (item_id, from_status, to_status, by, msg_ts, created) VALUES (?1,?2,?3,'human',?4,?4)", params![id, status, s, t]).map_err(ie)?;
        }
    }
    // 标完成后顺手记的花了多久：人天，0 = 不记
    if let Some(d) = b["spent"].as_f64() {
        if !(0.0..=365.0).contains(&d) {
            return Err("花了多久要是 0～365 人天".into());
        }
        tx.execute("UPDATE work_items SET spent=?1 WHERE id=?2", params![d, id]).map_err(ie)?;
    }
    for k in ["owner", "title"] {
        if let Some(v) = b[k].as_str() {
            if k == "title" && v.trim().is_empty() {
                return Err("标题不能为空".into());
            }
            tx.execute(&format!("UPDATE work_items SET {k}=?1 WHERE id=?2"), params![cut(v.trim(), 200), id]).map_err(ie)?;
        }
    }
    if b.get("due").is_some() {
        let due = b["due"].as_str().filter(|d| !d.is_empty());
        if due.is_some_and(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err()) {
            return Err("截止日期格式是 YYYY-MM-DD".into());
        }
        tx.execute("UPDATE work_items SET due=?1 WHERE id=?2", params![due, id]).map_err(ie)?;
    }
    if b.get("project_id").is_some() {
        let pid = b["project_id"].as_i64();
        if pid.is_some_and(|p| store::count(&tx, "SELECT COUNT(*) FROM work_projects WHERE id=?1", [p]).unwrap_or(0) == 0) {
            return Err("没有该项目".into());
        }
        tx.execute("UPDATE work_items SET project_id=?1 WHERE id=?2", params![pid, id]).map_err(ie)?;
    }
    if let Some(d) = b["dismissed"].as_bool() {
        tx.execute("UPDATE work_items SET dismissed=?1 WHERE id=?2", params![d as i64, id]).map_err(ie)?;
    }
    if let Some(c) = b["cat"].as_str() {
        if !c.is_empty() && !CATS.contains(&c) {
            return Err(format!("类别只能是 {}", CATS.join(" / ")));
        }
        tx.execute("UPDATE work_items SET cat=?1 WHERE id=?2", params![(!c.is_empty()).then_some(c), id]).map_err(ie)?;
    }
    // 附上原话：聊天里的一条消息记进这条的经过；同一条消息已在经过里就报错，不重复
    if let Some(q) = b["quote"].as_str().map(str::trim).filter(|q| !q.is_empty()) {
        let rf = b["ref_id"].as_str().filter(|r| !r.is_empty());
        if rf.is_some() && b["platform"].as_str().unwrap_or(PLATFORM) == PLATFORM {
            crate::wechat_local::check_chat_reference(&tx, b)?;
        }
        if rf.is_some_and(|r| store::count(&tx, "SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND ref_id=?2", params![id, r]).unwrap_or(0) > 0) {
            return Err("该原话已在此事项中".into());
        }
        let s: String = tx.query_row("SELECT status FROM work_items WHERE id=?1", [id], |r| r.get(0)).map_err(ie)?;
        tx.execute(
            "INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, created) VALUES (?1,?2,?2,'human',?3,'note',?4,?5,?6,?7)",
            params![id, s, b["platform"].as_str().unwrap_or(PLATFORM), rf, cut(q, 500), b["msg_ts"].as_i64().unwrap_or(t), t],
        )
        .map_err(ie)?;
    }
    // 补一句（卡片详情）：群里没说过的变化记进这条的经过
    if let Some(n) = b["note"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
        let s: String = tx.query_row("SELECT status FROM work_items WHERE id=?1", [id], |r| r.get(0)).map_err(ie)?;
        tx.execute("INSERT INTO work_events (item_id, from_status, to_status, by, kind, quote, msg_ts, created) VALUES (?1,?2,?2,'human','note',?3,?4,?4)", params![id, s, cut(n, 500), t])
            .map_err(ie)?;
    }
    tx.execute("UPDATE work_items SET by='human', updated=?1 WHERE id=?2", params![t, id]).map_err(ie)?;
    tx.commit().map_err(ie)
}

/// 登记一条（「＋ 登记」）：电话、会议里定的，人记成这件在做的需求；挂着的第一个会话当它的会话，好在今天和群右栏里出现
pub fn register(db: &Connection, b: &Value) -> Result<i64, String> {
    let project = b["project_id"].as_i64().ok_or("缺少 project_id")?;
    let convos: String = db.query_row("SELECT convos FROM work_projects WHERE id=?1", [project], |r| r.get(0)).map_err(|_| "没有该项目".to_string())?;
    let title = b["title"].as_str().unwrap_or("").trim();
    if title.is_empty() {
        return Err("写一句要做什么".into());
    }
    let via = b["via"].as_str().unwrap_or("电话");
    if !["电话", "会议", "群聊", "其他"].contains(&via) {
        return Err("来源只能是 电话 / 会议 / 群聊 / 其他".into());
    }
    let due = b["due"].as_str().filter(|d| !d.is_empty());
    if due.is_some_and(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err()) {
        return Err("日期格式是 YYYY-MM-DD".into());
    }
    let cv: Value = serde_json::from_str::<Vec<Value>>(&convos).unwrap_or_default().into_iter().next().unwrap_or_else(|| json!({}));
    // 从原话登记：带了会话与消息就记那条消息，经过第一条是原话；不带照旧
    let quote = b["quote"].as_str().map(str::trim).filter(|q| !q.is_empty());
    let (p, c) = match b["chat_id"].as_str().filter(|c| !c.is_empty()) {
        Some(c) => (b["platform"].as_str().unwrap_or(PLATFORM), c),
        None => (cv["platform"].as_str().unwrap_or(PLATFORM), cv["chat_id"].as_str().unwrap_or("")),
    };
    if p == PLATFORM && quote.is_some() && b["ref_id"].as_str().is_some_and(|r| !r.is_empty()) {
        crate::wechat_local::check_chat_reference(db, b)?;
    }
    let kind = b["kind"].as_str().unwrap_or("need");
    if !["need", "todo", "block"].contains(&kind) {
        return Err("类型只能是 need / todo / block".into());
    }
    let owner = b["owner"].as_str().map(str::trim).filter(|o| !o.is_empty()).unwrap_or("我");
    let status = if kind == "need" { "raised" } else { "open" };
    let t = now();
    let at = b["msg_ts"].as_i64().filter(|_| quote.is_some()).unwrap_or(t);
    let criteria = acceptance_criteria(b, kind)?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    if let Some(rf) = b["ref_id"].as_str().filter(|r| quote.is_some() && !r.is_empty() && !c.is_empty()) {
        if let Some(existing) = tx.query_row(
            "SELECT i.id FROM work_items i JOIN work_events e ON e.item_id=i.id
             WHERE i.project_id=?1 AND i.platform=?2 AND i.chat_id=?3 AND i.dismissed=0
             AND e.platform=?2 AND e.ref_id=?4 ORDER BY e.id LIMIT 1",
            params![project,p,c,rf], |r| r.get::<_,i64>(0)
        ).optional().map_err(ie)? {
            return Ok(existing);
        }
    }
    // 同一件事连着登记两次（AI 重复调用）：十分钟内同名、还没动过的就是那一条
    if let Some(same) = tx.query_row(
        "SELECT id FROM work_items WHERE project_id=?1 AND kind=?2 AND title=?3 AND status=?4 AND dismissed=0 AND updated>?5 ORDER BY id LIMIT 1",
        params![project, kind, cut(title, 200), status, t - 600], |r| r.get::<_, i64>(0)
    ).optional().map_err(ie)? {
        return Ok(same);
    }
    tx.execute(
        "INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, due, status, by, via, created, updated, criteria) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'human',?10,?11,?12,?13)",
        params![project, p, c, kind, cut(title, 200), owner, b["asker"].as_str().unwrap_or("").trim(), due, status, via, at, t, criteria],
    )
    .map_err(ie)?;
    let id = tx.last_insert_rowid();
    let first = quote.map(|q| cut(q, 500)).unwrap_or_else(|| format!("{via}里定的"));
    tx.execute(
        "INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, created) VALUES (?1,NULL,?2,'human',?3,'note',?4,?5,?6,?7)",
        params![id, status, p, b["ref_id"].as_str().filter(|_| quote.is_some()), first, at, t],
    )
        .map_err(ie)?;
    tx.commit().map_err(ie)?;
    Ok(id)
}

pub(crate) fn record_key(platform: &str, kind: &str, id: &str) -> (String, String) {
    if kind == "message" {
        (platform.into(),id.into())
    } else {
        ("nuttle-record".into(),format!("nuttle:{platform}/{kind}/{id}"))
    }
}

/// Only exact, applied references count. A conversation link by itself is not an assignment.
pub(crate) fn record_matches(db: &Connection, platform: &str, kind: &str, id: &str, item: &Value) -> rusqlite::Result<Value> {
    let (p,rf) = record_key(platform,kind,id);
    let tasks = store::rows(db,
        "SELECT DISTINCT i.id,i.project_id,i.title,i.owner,i.due,i.status,pr.name AS project,
          (SELECT s.id FROM agent_sessions s JOIN agent_projects a ON a.id=s.project
           WHERE s.item_id=i.id AND a.project_id=i.project_id ORDER BY s.updated DESC,s.id LIMIT 1) AS sid,
          (SELECT s.title FROM agent_sessions s JOIN agent_projects a ON a.id=s.project
           WHERE s.item_id=i.id AND a.project_id=i.project_id ORDER BY s.updated DESC,s.id LIMIT 1) AS session_title
         FROM work_events e JOIN work_items i ON i.id=e.item_id
         JOIN work_projects pr ON pr.id=i.project_id
         WHERE e.platform=?1 AND e.ref_id=?2 AND e.applied=1 AND e.quote<>'' AND i.dismissed=0
         ORDER BY i.updated DESC LIMIT 30",params![p,rf])?;
    let projects = store::rows(db,"SELECT p.id,p.name FROM work_projects p JOIN project_record_refs r ON r.project_id=p.id
        WHERE r.platform=?1 AND r.kind=?2 AND r.entity_id=?3 ORDER BY p.name,p.id",[platform,kind,id])?;
    let pieces = store::rows(db,"SELECT b.id,b.title,b.project_id,b.kind,p.name AS project,
          (SELECT MAX(version) FROM piece_versions WHERE piece_id=b.id) AS version
        FROM pieces b LEFT JOIN work_projects p ON p.id=b.project_id
        WHERE EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(b.refs) THEN b.refs ELSE '[]' END) r
          WHERE r.type='object' AND (json_extract(r.value,'$.ref')=?1 OR json_extract(r.value,'$.ref')=?2))
        ORDER BY b.updated DESC,b.id DESC LIMIT 30",
        params![format!("nuttle:{platform}/{kind}/{id}"),item["url"].as_str().filter(|s|s.starts_with("https://")||s.starts_with("http://"))])?;
    let rooms = if let Some(chat) = item["chat_id"].as_str().filter(|v|!v.is_empty() && kind=="message") {
        store::rows(db,"SELECT p.id,p.name FROM work_projects p WHERE EXISTS (
            SELECT 1 FROM json_each(p.convos) c WHERE c.type='object' AND json_extract(c.value,'$.platform')=?1
             AND json_extract(c.value,'$.chat_id')=?2) ORDER BY p.id",[platform,chat])?
    } else { vec![] };
    Ok(json!({"tasks":tasks,"personal":projects,"pieces":pieces,"rooms":rooms}))
}

pub(crate) enum RecordIssue {
    Invalid, Missing, Conflict(&'static str), Storage(rusqlite::Error),
}
impl From<rusqlite::Error> for RecordIssue {
    fn from(err:rusqlite::Error)->Self { Self::Storage(err) }
}

// The proof is valid only in this process. It covers the actual mutation and the post-write state.
// This also catches changes within the same timestamp, e.g. a board move, a new event or acceptance.
fn record_proof(db:&Connection, receipt:&Value) -> rusqlite::Result<String> {
    use hmac::{Hmac,Mac};
    static KEY: std::sync::OnceLock<[u8;32]> = std::sync::OnceLock::new();
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(KEY.get_or_init(crate::carry::random::<32>)).expect("32-byte key");
    mac.update(receipt.to_string().as_bytes());
    let id = receipt["id"].as_i64().unwrap_or_default();
    for sql in [
        "SELECT * FROM work_items WHERE id=?1",
        "SELECT * FROM work_events WHERE item_id=?1 ORDER BY id",
        "SELECT * FROM work_deliveries WHERE item_id=?1 ORDER BY version",
        "SELECT id,project,updated FROM agent_sessions WHERE item_id=?1 ORDER BY id",
    ] {
        mac.update(json!(store::rows(db,sql,[id])?).to_string().as_bytes());
    }
    Ok(hex::encode(mac.finalize().into_bytes()))
}

pub(crate) fn follow_record(db:&Connection, body:&Value) -> Result<Value,RecordIssue> {
    use RecordIssue::{Conflict,Invalid,Missing};
    let conflict = || Conflict("记录或事项已变化，请刷新后核对");
    let input = |k:&str| body[k].as_str().filter(|s|!s.trim().is_empty()).ok_or(Invalid);
    let (action,p,k,id) = (input("action")?,input("platform")?,input("kind")?,input("id")?);
    if !matches!(action,"register"|"append"|"undo") {return Err(Invalid);}
    let tx = db.unchecked_transaction()?;
    let record = crate::threads::reader_record(&tx,p,k,id)?.ok_or(Missing)?;
    if input("revision")? != record.revision || record.text.is_empty() { return Err(conflict()); }
    let t = now();
    if action=="undo" {
        let receipt = &body["receipt"];
        let (item,event) = (receipt["id"].as_i64().ok_or(Invalid)?,receipt["event"].as_i64().ok_or(Invalid)?);
        if receipt["revision"]!=record.revision || receipt["until"].as_i64().ok_or(Invalid)?<t
            || input("proof")?!=record_proof(&tx,receipt)? {return Err(conflict());}
        if tx.execute("DELETE FROM work_events WHERE id=?1 AND item_id=?2",params![event,item])? != 1 { return Err(conflict()); }
        if receipt["created"]==true {
            // Retain the item id as a tombstone. Do not remove any dependent work.
            tx.execute("UPDATE work_items SET dismissed=1,updated=?1 WHERE id=?2",params![t,item])?;
        } else {
            tx.execute("UPDATE work_items SET by=?1,updated=?2 WHERE id=?3",params![
                receipt["by"].as_str().ok_or(Invalid)?,receipt["updated"].as_i64().ok_or(Invalid)?,item])?;
        }
        tx.commit()?;
        return Ok(json!({"ok":true,"id":item}));
    }
    let pid = body["project_id"].as_i64().filter(|v|*v>0).ok_or(Invalid)?;
    let (source,reference) = record_key(p,k,id);
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM work_projects WHERE id=?1 AND status='active')",[pid],|r|r.get::<_,bool>(0))? {
        return Err(Conflict("项目已不可用"));
    }
    let linked:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM work_events e JOIN work_items i ON i.id=e.item_id
        WHERE e.platform=?1 AND e.ref_id=?2 AND e.applied=1 AND e.quote<>'' AND i.dismissed=0)",
        params![source,reference],|r|r.get(0))?;
    if linked {return Err(Conflict("这条原文已登记，请先核对已有事项"));}
    let created = action=="register";
    let (item,status,previous,updated) = if created {
        let title=input("title")?.trim();
        let owner=input("owner")?.trim();
        let due = body["due"].as_str().filter(|s|!s.is_empty());
        if title.chars().count()>90 || owner.chars().count()>80 ||
            due.is_some_and(|v|NaiveDate::parse_from_str(v,"%Y-%m-%d").is_err()) ||
            !matches!(&body["due"],Value::Null|Value::String(_)) {return Err(Invalid);}
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM work_items WHERE project_id=?1 AND dismissed=0 AND trim(title)=?2)",
            params![pid,title],|r|r.get::<_,bool>(0))? {return Err(Conflict("已有同名事项，可改名或补充到已有事项"));}
        let chat = if k=="message" {record.item["chat_id"].as_str().unwrap_or("")} else {""};
        tx.execute("INSERT INTO work_items(project_id,platform,chat_id,kind,title,owner,due,status,by,via,created,updated)
            VALUES(?1,?2,?3,'todo',?4,?5,?6,'open','human',?7,?8,?8)",
            params![pid,p,chat,title,owner,due,if k=="message" {"群聊"}else{"其他"},t])?;
        (tx.last_insert_rowid(),"open".to_string(),String::new(),0)
    } else {
        let item = body["item_id"].as_i64().filter(|v|*v>0).ok_or(Invalid)?;
        let (status,by,updated):(String,String,i64) = tx.query_row(
            "SELECT status,by,updated FROM work_items WHERE id=?1 AND project_id=?2 AND dismissed=0
             AND status NOT IN ('accepted','done','resolved','dropped','delivered')
             AND NOT EXISTS(SELECT 1 FROM work_deliveries WHERE item_id=?1 AND decision='review')",
            params![item,pid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or_else(conflict)?;
        if body["updated"].as_i64()!=Some(updated) {return Err(conflict());}
        tx.execute("UPDATE work_items SET by='human',updated=?1 WHERE id=?2",params![t,item])?;
        (item,status,by,updated)
    };
    let ts = record.item["create_time"].as_i64().unwrap_or(t);
    tx.execute("INSERT INTO work_events(item_id,from_status,to_status,by,platform,kind,ref_id,quote,msg_ts,created)
        VALUES(?1,?2,?3,'human',?4,'note',?5,?6,?7,?8)",
        params![item,(!created).then_some(&status),status,source,reference,cut(&record.text,500),ts,t])?;
    let receipt=json!({"revision":record.revision,"id":item,"event":tx.last_insert_rowid(),"created":created,
        "by":previous,"updated":updated,"until":t+120});
    let proof=record_proof(&tx,&receipt)?;
    tx.commit()?;
    Ok(json!({"ok":true,"id":item,"receipt":receipt,"proof":proof}))
}

#[test]
fn recent_sources_scope_context_and_followups() {
    use crate::threads::{reader_record,reader_context};
    // Session and project links are added by open() after the base schema is created.
    let dir = store::TempDir(std::env::temp_dir().join(format!(
        "nuttle-reader-{}", hex::encode(crate::carry::random::<12>())
    )));
    let app = store::open(dir.0.clone()).unwrap();
    let db = app.db();
    db.execute_batch("INSERT INTO work_projects(id,name,created,updated) VALUES(1,'A',1,1),(2,'B',2,2);
        INSERT INTO work_items(id,project_id,platform,chat_id,kind,title,status,created,updated)
        VALUES(10,1,'p','g','todo','first','doing',1,1);
        INSERT INTO pieces(id,kind,title,refs,project_id,created,updated) VALUES(1,'article','piece','[{\"ref\":\"nuttle:p/message/2\"}]',1,1,1);
        INSERT INTO project_record_refs VALUES(2,'p','message','2',3);
        INSERT INTO agent_projects(id,name,dir,agents,created,project_id)
        VALUES('a','A','dir-a','[]',1,1),('b','B','dir-b','[]',1,2);
        INSERT INTO agent_sessions(id,project,agent,title,st,created,updated,item_id)
        VALUES('own','a','pi','Same project','idle',1,1,10),
              ('other','b','pi','Another project','idle',2,2,10);").unwrap();
    for (p,id,user,room) in [("p","1","a","g"),("p","2","a","g"),("p","3","a","g"),
        ("p","4","b","g"),("p","5","a","else"),("other","6","a","g")] {
        db.execute("INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen) VALUES(?1,'message',?2,'s',?3,1,1)",
            params![p,id,json!({"account":user,"chat_id":room,"create_time":6,"content":format!("body{id}")}).to_string()]).unwrap();
    }
    let record=reader_record(&db,"p","message","2").unwrap().unwrap();
    let context=reader_context(&db,"p","2",&record).unwrap();
    assert_eq!(context.as_array().unwrap().iter().map(|v|v["id"].as_str().unwrap()).collect::<Vec<_>>(),["1","2","3"]);
    let links=||record_matches(&db,"p","message","2",&record.item).unwrap();
    assert_eq!(links()["pieces"][0]["id"],1);
    assert_eq!(links()["personal"][0]["id"],2);
    assert_eq!(links()["tasks"],json!([]));
    let mut b=json!({"action":"append","platform":"p","kind":"message","id":"2","revision":record.revision,
        "project_id":2,"item_id":10,"updated":1,"owner":"me","title":"second"});
    assert!(follow_record(&db,&b).is_err());
    b["project_id"]=json!(1);
    let undo=|result:&Value|json!({"action":"undo","platform":"p","kind":"message","id":"2","revision":record.revision,
        "receipt":result["receipt"],"proof":result["proof"]});
    let r=follow_record(&db,&b).ok().unwrap();
    assert_eq!(links()["tasks"][0]["id"],10);
    assert_eq!(links()["tasks"][0]["sid"], "own");
    assert_eq!(links()["tasks"][0]["session_title"], "Same project");
    assert!(follow_record(&db,&b).is_err());
    let mut tampered=undo(&r);
    tampered["receipt"]["created"]=json!(true);
    assert!(follow_record(&db,&tampered).is_err());
    assert!(follow_record(&db,&undo(&r)).is_ok());
    assert!(follow_record(&db,&undo(&r)).is_err());
    assert_eq!(db.query_row("SELECT updated FROM work_items WHERE id=10 AND status='doing' AND dismissed=0",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    b["action"]=json!("register");
    let r=follow_record(&db,&b).ok().unwrap();
    assert!(follow_record(&db,&undo(&r)).is_ok());
    assert_eq!(links()["tasks"],json!([]));
    let r=follow_record(&db,&b).ok().unwrap();
    db.execute("UPDATE work_items SET title='moved' WHERE id=?1",[r["id"].as_i64().unwrap()]).unwrap();
    assert!(follow_record(&db,&undo(&r)).is_err());
    db.execute("INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen) VALUES('wechat-local','message','m','s','{}',1,1)",[]).unwrap();
    assert!(reader_record(&db,"wechat-local","message","m").unwrap().is_some());
    db.execute("INSERT OR REPLACE INTO settings(k,v) VALUES('wechat_local_enabled','0')",[]).unwrap();
    assert!(reader_record(&db,"wechat-local","message","m").unwrap().is_none());
    db.execute("UPDATE entities SET data='{}' WHERE id='2'",[]).unwrap();
    assert!(matches!(follow_record(&db,&b),Err(RecordIssue::Conflict(_))));
}

/// agent 在会话里自己登记、推进事项：不带 id = 新登记一条需求（落在「要做」，可直接「在做」）；带 id = 把需求往前挪到 在做 / 完成。
/// 验收、放弃、往回挪归人。经过里记是谁动的（by=agent；状态真的改了，applied=1）
pub fn agent_item(db: &Connection, b: &Value, who: &str) -> Result<Value, String> {
    let to = b["status"].as_str().filter(|s| !s.is_empty());
    if to.is_some_and(|s| !["raised", "doing", "delivered"].contains(&s)) {
        return Err("status 只能是 raised / doing / delivered；验收与放弃由用户在囤囤鼠里做".into());
    }
    let id = match b["id"].as_i64() {
        Some(id) => id,
        None => {
            let id = register(db, &json!({ "project_id": b["project_id"], "title": b["title"], "via": "其他", "due": b["due"], "kind": if b["blocker"] == true { "block" } else { "need" }, "quote": format!("{who} 在 AI 会话里登记") }))?;
            db.execute("UPDATE work_events SET by='agent' WHERE item_id=?1", [id]).map_err(ie)?;   // 登记这一笔是 AI 记的，不是人
            id
        }
    };
    let (kind, from, title): (String, String, String) = db
        .query_row("SELECT kind, status, title FROM work_items WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(ie)?
        .ok_or("没有该事项：用 get_work_project 里的事项 id")?;
    if let Some(after) = b["after"].as_array() {
        let ids: Vec<i64> = after.iter().filter_map(Value::as_i64).filter(|u| *u != id).collect();
        for u in &ids {
            if db.query_row("SELECT 1 FROM work_items WHERE id=?1", [u], |_| Ok(())).optional().map_err(ie)?.is_none() { return Err(format!("after 里的 #{u} 不存在")); }
        }
        db.execute("UPDATE work_items SET deps=?1 WHERE id=?2", params![ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","), id]).map_err(ie)?;
    }
    let mut status = from.clone();
    if let Some(to) = to.filter(|t| *t != from) {
        if kind != "need" {
            return Err("只有需求类事项能挪栏；待办、卡点做完用 hand_back 交回".into());
        }
        let rank = |s: &str| ["raised", "doing", "delivered"].iter().position(|x| *x == s);
        match (rank(&from), rank(to)) {
            (Some(a), Some(b)) if b > a => {}
            _ => return Err(format!("这条现在是 {from}，只能往前挪（raised → doing → delivered）；往回挪、验收由用户做")),
        }
        let t = now();
        let note = b["note"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(|n| format!("{who}：{n}")).unwrap_or_else(|| who.to_string());
        let tx = db.unchecked_transaction().map_err(ie)?;
        tx.execute("UPDATE work_items SET status=?1, updated=?2 WHERE id=?3", params![to, t, id]).map_err(ie)?;
        tx.execute(
            "INSERT INTO work_events (item_id, from_status, to_status, by, kind, quote, msg_ts, applied, created) VALUES (?1,?2,?3,'agent',?4,?5,?6,1,?6)",
            params![id, from, to, if to == "delivered" { "ai_done" } else { "ai_start" }, cut(&note, 1000), t],
        )
        .map_err(ie)?;
        tx.commit().map_err(ie)?;
        status = to.to_string();
    }
    Ok(json!({ "id": id, "title": title, "status": status }))
}

/// 上游算交付了：状态已到交付 / 完成，或交回结果正等人确认（人慢慢核，下游先接着做）
pub const DEP_DONE: &str = "(u.status IN ('delivered','accepted','done','resolved') OR EXISTS(SELECT 1 FROM approvals a WHERE a.action='hand_back' AND a.state='pending' AND json_extract(a.payload,'$.item')=u.id))";

/// 下游还在等哪些上游（没交付的上游 id）
pub fn waiting_on(db: &Connection, id: i64) -> Vec<i64> {
    let deps: String = db.query_row("SELECT deps FROM work_items WHERE id=?1", [id], |r| r.get(0)).unwrap_or_default();
    deps.split(',').filter_map(|s| s.trim().parse::<i64>().ok())
        .filter(|u| !db.query_row(&format!("SELECT {DEP_DONE} FROM work_items u WHERE u.id=?1"), [u], |r| r.get::<_, bool>(0)).unwrap_or(true))
        .collect()
}

/// 首页「今天」：参与的会话里还没完的事项（带经过），程序按 到日子 / 对不上 / 你答应给的 分组；人建的待办也算
pub fn today(db: &Connection) -> Result<Value, String> {
    // 这里多读一张表、多用一列，today_ver 也要跟着加
    let recent = now() - 7 * 86400;
    let items = items_where(db, &format!("dismissed=0 AND (status NOT IN ('accepted','done','resolved','dropped','noted') OR updated >= ?1) AND {ACTIVE}"), [recent], 20).map_err(ie)?;
    let projects: Vec<Value> = projects(db).map_err(ie)?.into_iter().filter(|p| p["status"] == "active").map(|p| json!({ "id": p["id"], "name": p["name"], "convos": p["convos"], "progress": p["progress"] })).collect();
    // 挪进去，不放进 json!（会把几百条事项连经过再复制一遍）
    Ok(Value::Object([("items".to_string(), Value::Array(items)), ("projects".to_string(), Value::Array(projects))].into_iter().collect()))
}

/// 「今天」那份的版本号：首页开着时隔十来秒问一次，没变就不重做（几百条事项带经过，近 1 MB）。
/// 排位置（rank）、先后（deps）、原话收回（quote 清空）都不动 updated，单列进来；近 7 天的窗口按天挪，所以带上日期
pub fn today_ver(db: &Connection) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let s: String = db
        .query_row(
            "SELECT date('now','localtime')
              ||'/'||(SELECT COALESCE(group_concat(id||','||updated||','||COALESCE(rank,'')||','||COALESCE(deps,'')),'') FROM work_items)
              ||'/'||(SELECT COUNT(*)||','||COALESCE(MAX(id),0)||','||COALESCE(SUM(applied),0)||','||COALESCE(SUM(LENGTH(quote)),0) FROM work_events)
              ||'/'||(SELECT COALESCE(group_concat(id||','||updated),'') FROM work_projects)
              ||'/'||(SELECT COALESCE(group_concat(chat_id),'') FROM work_convos WHERE enabled=1)
              ||'/'||(SELECT COALESCE(group_concat(id||st||COALESCE(title,'')),'') FROM agent_sessions WHERE item_id IS NOT NULL)
              ||'/'||(SELECT COALESCE(group_concat(rid),'') FROM agent_asks WHERE result IS NULL)",
            [],
            |r| r.get(0),
        )
        .map_err(ie)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    Ok(format!("{:x}", h.finish()))
}

/// 交回结果：人在这台点了确认——事项改成交付了的状态（需求 已交付、待办 已完成、卡点 已解决），
/// 做了什么与链接记进这条事项的历史（写明是谁交回的）。事项已删掉回错；已经是那个状态只补历史
pub fn hand_back(db: &Connection, p: &Value) -> Result<(), String> {
    let id = p["item"].as_i64().ok_or("缺少事项编号")?;
    let (kind, status): (String, String) = db
        .query_row("SELECT kind, status FROM work_items WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(ie)?
        .ok_or("该事项已删除")?;
    let to = match kind.as_str() {
        "need" => "delivered",
        "todo" => "done",
        "block" => "resolved",
        _ => return Err("这类事项不能交回结果".into()),
    };
    let links: Vec<&str> = p["links"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut note = format!("{} 交回：{}", p["by"].as_str().unwrap_or("AI"), p["summary"].as_str().unwrap_or(""));
    if !links.is_empty() {
        note.push_str(&format!("\n{}", links.join("\n")));
    }
    // 成品正文（文档 / 报告类，任务 133 第 5 步）
    if let Some(d) = p["doc"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
        note.push_str(&format!("\n\n成品：\n{d}"));
    }
    let t = now();
    let tx = db.unchecked_transaction().map_err(ie)?;
    tx.execute("UPDATE work_items SET status=?1, by='human', updated=?2 WHERE id=?3", params![to, t, id]).map_err(ie)?;
    tx.execute("INSERT INTO work_events (item_id, from_status, to_status, by, quote, msg_ts, created) VALUES (?1,?2,?3,'human',?4,?5,?5)", params![id, status, to, cut(&note, 8000), t])
        .map_err(ie)?;
    tx.commit().map_err(ie)
}

/// 会话右侧面板
pub fn panel(db: &Connection, p: &str, c: &str, model_ready: bool) -> Result<Value, String> {
    let cv = convo(db, p, c).map_err(ie)?;
    let items = items_where(db, "platform=?1 AND chat_id=?2 AND dismissed=0", params![p, c], 5).map_err(ie)?;
    let pend = if cv.is_some() { pending(db, p, c) } else { 0 };
    let last = cv.as_ref().and_then(|v| v["last_run_at"].as_i64()).unwrap_or(0);
    let on = cv.as_ref().is_some_and(|v| v["enabled"] == true);
    Ok(json!({
        "convo": cv, "relation": relation(db, p, c), "members": members(db, p, c), "items": items, "projects": attached(db, p, c).map_err(ie)?,
        "pending": pend, "running": running(p, c), "due": on && pend > 0 && now() - last >= AUTO_GAP && !running(p, c), "model_ready": model_ready,
    }))
}

pub fn project_page(db: &Connection, id: i64) -> Result<Value, String> {
    let p = projects(db).map_err(ie)?.into_iter().find(|x| x["id"] == id).ok_or("没有该项目")?;
    let items = items_where(db, "project_id=?1 AND dismissed=0", [id], 1000).map_err(ie)?;
    let outputs = store::rows(db, "SELECT id, kind, since, until, summary, status, delivered_at, delivered_via, created,
         trim(substr(ltrim(body, char(10,13,32)), 1, instr(ltrim(body, char(10,13,32)) || char(10), char(10)) - 1)) AS title
         FROM work_outputs WHERE project_id=?1 ORDER BY created DESC", [id]).map_err(ie)?;
    // 名字 + 标成客户的人（汇报里只有他们写「客户」）
    let names: HashMap<(String, String), (String, Vec<String>)> = store::rows(db, "SELECT platform, chat_id, name, roles FROM work_convos", [])
        .map_err(ie)?
        .into_iter()
        .map(|r| {
            let roles: Value = serde_json::from_str(r["roles"].as_str().unwrap_or("{}")).unwrap_or_default();
            let clients = roles.as_object().into_iter().flatten().filter(|(_, x)| x["role"] == "client").map(|(n, _)| n.clone()).collect();
            ((r["platform"].as_str().unwrap_or("").into(), r["chat_id"].as_str().unwrap_or("").into()), (r["name"].as_str().unwrap_or("").into(), clients))
        })
        .collect();
    let convos: Vec<Value> = p["convos"].as_array().into_iter().flatten().map(|v| {
        let k = (v["platform"].as_str().unwrap_or("").to_string(), v["chat_id"].as_str().unwrap_or("").to_string());
        let (name, clients) = names.get(&k).cloned().unwrap_or_default();
        json!({ "platform": k.0, "chat_id": k.1, "name": name, "clients": clients })
    }).collect();
    let topics: Vec<Value> = p["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .filter_map(|t| {
            db.query_row(
                "SELECT name, (SELECT COUNT(*) FROM kb_claims WHERE topic_id=?1 AND status='current' AND COALESCE(verdict,'')<>'reject') FROM kb_topics WHERE id=?1",
                [t],
                |r| Ok(json!({ "id": t, "name": r.get::<_, String>(0)?, "current": r.get::<_, i64>(1)? })),
            )
            .ok()
        })
        .collect();
    // 关联到这个项目的成品：和周报一起算交付物
    let pieces = store::rows(db, "SELECT id, kind, title, status, updated FROM pieces WHERE project_id=?1 ORDER BY updated DESC LIMIT 200", [id]).map_err(ie)?;
    Ok(json!({ "project": p, "convos": convos, "topics": topics, "items": items, "outputs": outputs, "pieces": pieces, "lives": project_lives(db, &p["lives"]), "live_anchors": live_anchors(db) }))
}

/// 录直播的平台（视频号、企业微信、抖音）
const LIVE_PLATFORMS: [&str; 3] = ["weixin", "wechat-miniapp", "douyin"];

/// 录过的直播：(平台, 编号, 标题, 主播, 开始时间, 录了多少秒)，新的在前
fn lives_all(db: &Connection) -> Vec<(String, String, String, String, i64, i64)> {
    db.prepare("SELECT platform, id, COALESCE(json_extract(data,'$.title'),''), COALESCE(json_extract(data,'$.author'),''), COALESCE(json_extract(data,'$.start'), first_seen), CAST(COALESCE(NULLIF(json_extract(data,'$.audio_secs'),0),json_extract(data,'$.replay.duration'),0) AS INTEGER) FROM entities WHERE platform IN ('weixin','wechat-miniapp','douyin') AND kind='live' ORDER BY 5 DESC")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect())
        .unwrap_or_default()
}

/// 项目关联的直播间：每个主播一组，带这个主播录过的直播（最近 20 场）
fn project_lives(db: &Connection, bound: &Value) -> Vec<Value> {
    let all = lives_all(db);
    bound.as_array().into_iter().flatten().map(|b| {
        let (p, a) = (b["platform"].as_str().unwrap_or(""), b["author"].as_str().unwrap_or(""));
        let l: Vec<Value> = all.iter().filter(|x| x.0 == p && x.3 == a).take(20).map(|x| json!({ "platform": x.0, "id": x.1, "title": x.2, "start": x.4, "secs": x.5 })).collect();
        json!({ "platform": p, "author": a, "lives": l })
    }).collect()
}

/// 可以关联的主播（录过直播的）：平台、主播、场数、最近一场开始时间
fn live_anchors(db: &Connection) -> Vec<Value> {
    let mut m: Vec<(String, String, i64, i64)> = vec![];
    for x in lives_all(db).into_iter().filter(|x| !x.3.is_empty()) {
        match m.iter_mut().find(|y| y.0 == x.0 && y.1 == x.3) {
            Some(y) => y.2 += 1,
            None => m.push((x.0, x.3, 1, x.4)),
        }
    }
    m.into_iter().map(|(p, a, n, t)| json!({ "platform": p, "author": a, "n": n, "last": t })).collect()
}

/// 你的 AI 读在做（MCP，只读）：在做与进度、会话名、等我做的
pub fn list_for_agent(db: &Connection) -> Result<Value, String> {
    let names: HashMap<String, String> = store::rows(db, "SELECT chat_id, name FROM work_convos", []).map_err(ie)?.into_iter().map(|r| (r["chat_id"].as_str().unwrap_or("").into(), r["name"].as_str().unwrap_or("").into())).collect();
    let out: Vec<Value> = projects(db)
        .map_err(ie)?
        .into_iter()
        .map(|p| {
            let id = p["id"].as_i64().unwrap_or(0);
            let mine = store::rows(
                db,
                "SELECT id, kind, title, due, status FROM work_items WHERE project_id=?1 AND dismissed=0 AND owner IN ('我','me') AND kind IN ('need','todo')
                 AND status NOT IN ('accepted','done','dropped','delivered') ORDER BY COALESCE(due,'9999'), id",
                [id],
            )
            .unwrap_or_default();
            let chats: Vec<String> = p["convos"].as_array().into_iter().flatten().filter_map(|c| c["chat_id"].as_str()).map(|c| names.get(c).cloned().unwrap_or_else(|| c.to_string())).collect();
            json!({ "id": id, "name": p["name"], "goal": p["goal"], "status": p["status"], "progress": p["progress"], "chats": chats, "waiting_on_me": mine })
        })
        .collect();
    Ok(json!(out))
}

/// 一件在做的事项与状态变化，原话带 nuttle: 出处
pub fn project_for_agent(db: &Connection, id: i64) -> Result<Value, String> {
    let page = project_page(db, id)?;
    let items: Vec<Value> = page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|it| {
            let history: Vec<Value> = it["events"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["applied"] == 1)
                .map(|e| {
                    let r = e["ref_id"].as_str().map(|r| format!("nuttle:{}/{}/{r}", e["platform"].as_str().unwrap_or(""), e["kind"].as_str().unwrap_or("")));
                    json!({ "to": e["to_status"], "at": e["msg_ts"], "by": e["by"], "quote": e["quote"], "ref": r })
                })
                .collect();
            json!({ "id": it["id"], "kind": it["kind"], "title": it["title"], "owner": it["owner"], "asker": it["asker"], "due": it["due"], "status": it["status"], "after": it["deps"], "history": history })
        })
        .collect();
    let p = &page["project"];
    let chats: Vec<Value> = page["convos"].as_array().into_iter().flatten().map(|c| json!({ "name": c["name"], "platform": c["platform"], "chat_id": c["chat_id"], "ref": format!("nuttle:{}/chat/{}", c["platform"].as_str().unwrap_or(""), c["chat_id"].as_str().unwrap_or("")) })).collect();
    Ok(json!({ "name": p["name"], "goal": p["goal"], "status": p["status"], "progress": p["progress"], "chats": chats, "items": items }))
}

/// 还没归到哪件在做的事项（在做页左列「还没归到哪件事」）；只算参与的会话
pub fn loose(db: &Connection) -> Result<Vec<Value>, String> {
    items_where(db, &format!("project_id IS NULL AND dismissed=0 AND {ACTIVE}"), [], 1).map_err(ie)
}

// ── 整理 ──

// 调用模型时不持有库锁。撤权在同一把库锁内标记旧批次，即使立刻再开也不会恢复。
// 仅弱引用进行中的任务，消息和结果留在各自的任务里。
struct TrackAccess {
    database: String,
    p: String,
    c: String,
    revoked: std::sync::atomic::AtomicBool,
}

static TRACKING: Mutex<Vec<std::sync::Weak<TrackAccess>>> = Mutex::new(Vec::new());

impl TrackAccess {
    fn start(db: &Connection, p: &str, c: &str) -> Result<std::sync::Arc<Self>, String> {
        if p == PLATFORM && crate::wechat_local::chats_revoked(db) {
            return Err(crate::wechat_local::CHAT_CHANGED.into());
        }
        let access = std::sync::Arc::new(Self {
            database: db.path().unwrap_or_default().to_owned(),
            p: p.into(),
            c: c.into(),
            revoked: false.into(),
        });
        let mut active = TRACKING.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|r| r.strong_count() > 0);
        active.push(std::sync::Arc::downgrade(&access));
        Ok(access)
    }

    fn valid(&self, db: &Connection) -> bool {
        !self.revoked.load(std::sync::atomic::Ordering::Acquire) && self.database == db.path().unwrap_or_default()
    }

    fn check(&self, db: &Connection) -> Result<(), String> {
        if self.valid(db) {
            Ok(())
        } else {
            Err("聊天来源或参与设置已变化，请重新整理".into())
        }
    }
}

/// 在关闭来源的事务提交后，或单个会话不再参与时调用。不等待网络请求。
pub(crate) fn revoke_tracking(db: &Connection, chat: Option<&str>) {
    {
        let mut active = TRACKING.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|entry| {
            let Some(r) = entry.upgrade() else { return false };
            if r.p == PLATFORM && r.valid(db) && chat.is_none_or(|c| r.c == c) {
                r.revoked.store(true, std::sync::atomic::Ordering::Release);
                return false;
            }
            true
        });
    }
    if let Some(map) = agent_runs().as_mut() {
        map.retain(|_, run| !run.access.revoked.load(std::sync::atomic::Ordering::Acquire));
    }
}

static RUNNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn key(p: &str, c: &str) -> String {
    format!("{p}\u{1}{c}")
}

/// 占住一个会话的整理（手机主线「现在整理」用）；已在整理返回 false
pub fn hold(p: &str, c: &str) -> bool {
    if agent_busy(p, c) {
        return false;
    }
    // 查和占在同一把锁里：原来分两次拿锁，Bot 与 MCP 几乎同时「整理」会都通过、同一批发给模型两次
    let mut g = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if g.contains(&key(p, c)) {
        return false;
    }
    g.push(key(p, c));
    true
}

pub fn release(p: &str, c: &str) {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| *k != key(p, c));
}

/// 正在整理：用模型的后台任务，或你的 AI 开着、还没交回的那次
pub fn running(p: &str, c: &str) -> bool {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).contains(&key(p, c)) || agent_busy(p, c)
}

/// 你的 AI 开着、还没交回的那次。超过 AGENT_TTL 没交回的当放弃了：原来没有过期，AI 会话断了就一直「正在整理」，后台整理永远跳过这个会话
fn agent_busy(p: &str, c: &str) -> bool {
    agent_runs().as_ref().is_some_and(|m| m.iter().any(|(id, r)| r.access.p == p && r.access.c == c && now() - id / 1000 < AGENT_TTL))
}

/// run_id = 开始时间 × 1000 + 序号
const AGENT_TTL: i64 = 2 * 3600;

/// 落库一批模型结果：返回 (新事项, 改动, 丢弃)
fn apply(db: &Connection, p: &str, c: &str, out: &Value, msgs: &[&Msg]) -> rusqlite::Result<(usize, usize, usize)> {
    // 整理途中可能已关闭来源，旧结果不能把已清除的聊天又抄回经过。
    if p == PLATFORM && crate::wechat_local::chats_revoked(db) {
        return Ok((0, 0, msgs.len()));
    }
    let (mut fresh, mut changed, mut dropped) = (0, 0, 0);
    let num = |x: &Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()));
    let proj: Vec<i64> = attached(db, p, c)?.iter().filter_map(|x| x["id"].as_i64()).collect();
    let t = now();
    let scope = item_scope(db, p, c)?;
    let tx = db.unchecked_transaction()?;
    let mut titles: HashSet<String> = store::rows(&tx, &format!("SELECT title FROM work_items WHERE {scope}"), params![p, c])?
        .iter()
        .filter_map(|r| r.get("title").and_then(Value::as_str).map(norm))
        .collect();
    // 同一件事在两个群里都说了：这个群所在的项目里没完成的，也算已经有了
    for id in &proj {
        titles.extend(store::rows(&tx, "SELECT title FROM work_items WHERE project_id=?1 AND dismissed=0 AND status IN ('raised','doing','open')", [id])?.iter().filter_map(|r| r.get("title").and_then(Value::as_str).map(norm)));
    }
    // 事项只收和你有关的：已标的同事 / 客户，加上这一批 AI 标的
    let raw: String = tx.query_row("SELECT roles FROM work_convos WHERE platform=?1 AND chat_id=?2", params![p, c], |r| r.get(0)).optional()?.unwrap_or_else(|| "{}".into());
    let known: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let related = |name: &str| {
        is_me(name) || matches!(known[name]["role"].as_str(), Some("client" | "colleague")) || matches!(out["roles"][name].as_str(), Some("client" | "colleague"))
    };
    for o in out["ops"].as_array().into_iter().flatten().take(100) {
        // 原话：逐条核对，对不上的不要
        let ev: Vec<(&Msg, String)> = o["quotes"]
            .as_array()
            .into_iter()
            .flatten()
            .take(5)
            .filter_map(|q| {
                let m = num(&q["n"]).and_then(|n| msgs.get((n as usize).wrapping_sub(1)))?;
                let quote = q["quote"].as_str().unwrap_or("").trim();
                (!quote.is_empty() && quote_found(&m.data, quote)).then(|| (*m, cut(quote, 500)))
            })
            .collect();
        let Some((m, quote)) = ev.first() else {
            dropped += 1;
            continue;
        };
        let event = |tx: &Connection, item: i64, from: Option<&str>, to: &str, applied: bool| {
            tx.execute(
                "INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, applied, created) VALUES (?1,?2,?3,'ai',?4,'message',?5,?6,?7,?8,?9)",
                params![item, from, to, p, m.id, quote, m.ts, applied as i64, t],
            )
        };
        let due = o["due"].as_str().filter(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok());
        let owner = o["owner"].as_str().map(|s| if is_me(s) { "我" } else { s.trim() });
        match o["op"].as_str() {
            Some("new") => {
                let kind = o["kind"].as_str().unwrap_or("");
                let title = o["title"].as_str().unwrap_or("").trim();
                if !KINDS.contains(&kind) || title.is_empty() || titles.contains(&norm(title)) {
                    dropped += 1;
                    continue;
                }
                // 负责人、提出人里写了的，没有一个是「我」、同事或客户：群友之间的事，不收
                let who: Vec<&str> = [owner.unwrap_or(""), o["asker"].as_str().unwrap_or("").trim()].into_iter().filter(|s| !s.is_empty()).collect();
                if !who.is_empty() && !who.iter().any(|w| related(w)) {
                    dropped += 1;
                    continue;
                }
                let said = o["status"].as_str().filter(|s| statuses(kind).contains(s)).unwrap_or(statuses(kind)[0]);
                // AI 判的上线 / 验收先进核对（真实数据 4 条 AI「已交付」错了 3 条）：事项记成在做，那一步只留痕
                let status = if checked(kind, said) { "doing" } else { said };
                let project = num(&o["project"]).map(|x| x as i64).filter(|x| proj.contains(x)).or((proj.len() == 1).then(|| proj[0]));
                let cat = o["cat"].as_str().filter(|x| kind == "need" && CATS.contains(x));
                tx.execute(
                    "INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, due, status, by, cat, created, updated) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'ai',?10,?11,?11)",
                    params![project, p, c, kind, cut(title, 200), owner.unwrap_or(""), o["asker"].as_str().unwrap_or("").trim(), due, status, cat, t],
                )?;
                let id = tx.last_insert_rowid();
                event(&tx, id, None, status, true)?;
                if status != said {
                    event(&tx, id, Some(status), said, false)?;
                }
                titles.insert(norm(title));
                fresh += 1;
            }
            Some("update") => {
                let Some(target) = num(&o["target"]) else {
                    dropped += 1;
                    continue;
                };
                let row: Option<(String, String, String)> = tx
                    .query_row(&format!("SELECT kind, status, by FROM work_items WHERE id=?3 AND {scope} AND dismissed=0"), params![p, c, target as i64], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })
                    .optional()?;
                let Some((kind, status, by)) = row else {
                    dropped += 1;
                    continue;
                };
                let human = by == "human";
                let mut moved = false;
                // 依据就是提出这条时的那句原话（典型：拿提需求的话判「已上线」）＝没有新依据，状态不动也不留痕
                let seen = store::count(&tx, "SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND ref_id=?2 AND from_status IS NULL", params![target as i64, m.id]).unwrap_or(0) > 0;
                if let Some(s) = o["status"].as_str().filter(|s| !seen && statuses(&kind).contains(s) && *s != status) {
                    // 人改过的、AI 判的上线 / 验收：只留痕，进核对，由人决定
                    let apply = !human && !checked(&kind, s);
                    event(&tx, target as i64, Some(&status), s, apply)?;
                    if apply {
                        tx.execute("UPDATE work_items SET status=?1, updated=?2 WHERE id=?3", params![s, t, target as i64])?;
                    }
                    moved = true;
                }
                if !human {
                    if let Some(ow) = owner.filter(|x| !x.is_empty()) {
                        moved |= tx.execute("UPDATE work_items SET owner=?1, updated=?2 WHERE id=?3 AND owner<>?1", params![ow, t, target as i64])? > 0;
                    }
                    if let Some(d) = due {
                        moved |= tx.execute("UPDATE work_items SET due=?1, updated=?2 WHERE id=?3 AND COALESCE(due,'')<>?1", params![d, t, target as i64])? > 0;
                    }
                }
                if moved {
                    changed += 1;
                }
            }
            _ => dropped += 1,
        }
    }
    // 角色：只补人还没标的
    if let Some(set) = out["roles"].as_object().filter(|o| !o.is_empty()) {
        let raw: String = tx.query_row("SELECT roles FROM work_convos WHERE platform=?1 AND chat_id=?2", params![p, c], |r| r.get(0)).optional()?.unwrap_or_else(|| "{}".into());
        let mut roles: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
        for (name, r) in set {
            if matches!(r.as_str(), Some("client" | "colleague")) && roles[name]["by"] != "human" {
                roles[name] = json!({ "role": r, "by": "ai" });
            }
        }
        tx.execute("UPDATE work_convos SET roles=?1 WHERE platform=?2 AND chat_id=?3", params![roles.to_string(), p, c])?;
    }
    tx.commit()?;
    Ok((fresh, changed, dropped))
}

/// 给模型的上下文：成员、挂着的在做、已有事项、划掉的标题
fn context(db: &Connection, p: &str, c: &str, en: bool) -> rusqlite::Result<String> {
    let roles = convo(db, p, c)?.map(|v| v["roles"].clone()).unwrap_or_default();
    let role_of = |m: &Value| -> String {
        if m["self"] == true {
            return if en { "me".into() } else { "我".into() };
        }
        match roles[m["name"].as_str().unwrap_or("")]["role"].as_str() {
            Some("client") => (if en { "client" } else { "客户" }).into(),
            Some("colleague") => (if en { "colleague" } else { "同事" }).into(),
            _ => (if en { "unknown" } else { "未标" }).into(),
        }
    };
    let ms: Vec<String> = members(db, p, c).iter().map(|m| format!("- {}（{}）", m["name"].as_str().unwrap_or(""), role_of(m))).collect();
    let ps: Vec<String> = attached(db, p, c)?.iter().map(|x| format!("- #{} {}：{}", x["id"], x["name"].as_str().unwrap_or(""), x["goal"].as_str().unwrap_or(""))).collect();
    let recent = now() - 14 * 86400;
    let scope = item_scope(db, p, c)?;
    let items = store::rows(
        db,
        &format!(
            "SELECT id, kind, status, title, owner, due, by FROM work_items WHERE {scope} AND dismissed=0
         AND (status NOT IN ('accepted','done','resolved','dropped','noted') OR updated >= ?3) ORDER BY id DESC LIMIT 80"
        ),
        params![p, c, recent],
    )?;
    let is: Vec<String> = items
        .iter()
        .map(|r| {
            format!(
                "- #{} [{}/{}] {} · {} {}{}",
                r["id"],
                r["kind"].as_str().unwrap_or(""),
                r["status"].as_str().unwrap_or(""),
                r["title"].as_str().unwrap_or(""),
                r["owner"].as_str().unwrap_or(""),
                r["due"].as_str().map(|d| format!("· {d}")).unwrap_or_default(),
                if r["by"] == "human" { if en { " (you edited)" } else { "（你改过）" } } else { "" }
            )
        })
        .collect();
    let gone: Vec<String> = store::rows(db, &format!("SELECT title FROM work_items WHERE {scope} AND dismissed=1 ORDER BY updated DESC LIMIT 50"), params![p, c])?
        .iter()
        .map(|r| format!("- {}", r["title"].as_str().unwrap_or("")))
        .collect();
    let none = if en { "(none)" } else { "（无）" };
    let block = |v: Vec<String>| if v.is_empty() { none.to_string() } else { v.join("\n") };
    Ok(if en {
        format!("## Members\n{}\n\n## Projects\n{}\n\n## Existing items\n{}\n\n## Dismissed titles\n{}", block(ms), block(ps), block(is), block(gone))
    } else {
        format!("## 成员\n{}\n\n## 挂着的在做\n{}\n\n## 已有事项\n{}\n\n## 划掉的标题\n{}", block(ms), block(ps), block(is), block(gone))
    })
}

fn msg_line(n: usize, m: &Msg, role: &str) -> String {
    // 带年份：模型按消息时间换算「明天」「下周三」，没有年份会猜错年（试点 实测截止日期写成了 2025 年）
    let t = Local.timestamp_opt(m.ts, 0).single().map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    let who = if role.is_empty() { m.name.clone() } else { format!("{}（{role}）", m.name) };
    format!("{n} | {t} | {who} | {}", m.text.replace(['\n', '\r'], " "))
}

/// 把还没存进实体表的新消息先存进来（关注的会话后台会存；只开了 AI 跟进、刚打开的会话在这里补）
pub fn ingest_latest(app: &Shared, p: &str, c: &str, cursor: i64, since: i64) {
    if p != PLATFORM || !crate::wechat_local::chats_on(&app.db()) {
        return;
    }
    let dir = store::setting(&app.db(), "wechat_local_dir", "");
    let read = |limit| crate::wechat_local::chat_cached(&app.data, (!dir.is_empty()).then_some(dir.as_str()), c, limit, false);
    // 从头整理的读全部；整理过的只差上次之后那一段，2000 条不够才读全部
    let from = cursor.max(since);
    let gap = |v: &Value| v["messages"].as_array().is_some_and(|m| m.len() >= 2000 && m[0]["ts"].as_i64().unwrap_or(0) > from);
    let r = if from == 0 { read(1_000_000) } else { read(2000).and_then(|v| if gap(&v) { read(1_000_000) } else { Ok(v) }) };
    let Ok(v) = r else { return };
    let fresh: Vec<Value> = v["messages"].as_array().into_iter().flatten().filter(|m| m["ts"].as_i64().unwrap_or(0) > cursor).cloned().collect();
    if !fresh.is_empty() {
        let name = v["name"].as_str().unwrap_or(c).to_string();
        let db = app.db();
        if crate::wechat_local::check_chat_access(&db, crate::wechat_local::cached_generation(&v)).is_err() {
            return;
        }
        if let Err(e) = crate::wechat_local::ingest_msgs(&db, c, &name, &fresh) {
            crate::elog!("[nuttle] 在做：会话 {c} 新消息存入失败：{e}");
        }
    }
}

/// 拿全局库锁；只在 block_in_place 里调（规范 R1）
fn locked(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

/// 整理一次：cursor 之后的消息按批交给模型，每批落库后推进 cursor。失败记 last_error，已整理的保留
pub async fn update(db: &Mutex<Connection>, p: &str, c: &str, cfg: &crate::llm::Cfg, en: bool) -> Result<Value, String> {
    let (cursor, top, ctx_before, msgs, access) = tokio::task::block_in_place(|| -> Result<_, String> {
        let d = locked(db);
        let cv = convo(&d, p, c).map_err(ie)?.ok_or("请先将该会话设为「参与」")?;
        if cv["enabled"] != true {
            return Err("请先将该会话设为「参与」".into());
        }
        let cursor = cv["cursor"].as_i64().unwrap_or(0);
        let all = messages(&d, p, c, 0).map_err(ie)?;
        // 占位消息不交出去，但整理完 cursor 要越过它们，不然一直显示「有新消息」
        let top = all.last().map(|m| m.ts).unwrap_or(0).max(cursor);
        let (before, after): (Vec<Msg>, Vec<Msg>) = all.into_iter().filter(|m| !placeholder(&m.text)).partition(|m| m.ts <= cursor);
        let skip = before.len().saturating_sub(CONTEXT);
        Ok((cursor, top, before.into_iter().skip(skip).collect::<Vec<_>>(), after, TrackAccess::start(&d, p, c)?))
    })?;
    let finish_current = |cursor, err: Option<&str>, stats| {
        tokio::task::block_in_place(|| -> Result<(), String> {
            let d = locked(db);
            access.check(&d)?;
            finish(&d, p, c, cursor, err, stats);
            Ok(())
        })
    };
    let lang = en as usize;
    let (mut fresh, mut changed, mut dropped) = (0, 0, 0);
    let mut done_to = cursor;
    let mut prev: Vec<&Msg> = ctx_before.iter().collect();
    let mut start = 0;
    while start < msgs.len() {
        // 切一批：约 1 万字
        let (mut end, mut len) = (start, 0usize);
        while end < msgs.len() && (end == start || len + msgs[end].text.chars().count() + 30 <= BATCH_CHARS) {
            len += msgs[end].text.chars().count() + 30;
            end += 1;
        }
        // 同一秒的消息不拆在两批（cursor 按秒推进）
        while end < msgs.len() && msgs[end].ts == msgs[end - 1].ts {
            end += 1;
        }
        let batch: Vec<&Msg> = prev.iter().copied().chain(msgs[start..end].iter()).collect();
        let (sys, user) = tokio::task::block_in_place(|| -> Result<_, String> {
            let d = locked(db);
            access.check(&d)?;
            let roles = convo(&d, p, c).map_err(ie)?.map(|v| v["roles"].clone()).unwrap_or_default();
            let role = |m: &Msg| -> String {
                if m.me {
                    return (if en { "me" } else { "我" }).into();
                }
                match roles[&m.name]["role"].as_str() {
                    Some("client") => (if en { "client" } else { "客户" }).into(),
                    Some("colleague") => (if en { "colleague" } else { "同事" }).into(),
                    _ => String::new(),
                }
            };
            let lines: Vec<String> = batch.iter().enumerate().map(|(i, m)| msg_line(i + 1, m, &role(m))).collect();
            let (head, body) = lines.split_at(prev.len());
            let user = if en {
                format!("## Earlier (context only)\n{}\n\n## New messages\n{}", if head.is_empty() { "(none)".into() } else { head.join("\n") }, body.join("\n"))
            } else {
                format!("## 上文（只用来理解）\n{}\n\n## 新消息\n{}", if head.is_empty() { "（无）".into() } else { head.join("\n") }, body.join("\n"))
            };
            Ok((format!("{}\n\n{}", TRACK[lang].trim(), context(&d, p, c, en).map_err(ie)?), user))
        })?;
        let out = crate::llm::chat(cfg, &cfg.model, &sys, &user).await.and_then(|r| parse_json(&r));
        let out = match out {
            Ok(v) => v,
            Err(e) => {
                finish_current(done_to, Some(e.as_str()), (msgs.len(), fresh, changed, dropped))?;
                return Err(e);
            }
        };
        // 落库出错也要收尾：原来直接 ? 返回不走 finish，last_run_at 不更新，schedule 每分钟重开、同一批反复发给模型
        let applied = tokio::task::block_in_place(|| -> Result<_, String> {
            let d = locked(db);
            access.check(&d)?;
            let r = apply(&d, p, c, &out, &batch).map_err(ie)?;
            d.execute("UPDATE work_convos SET cursor=?1 WHERE platform=?2 AND chat_id=?3", params![msgs[end - 1].ts, p, c]).map_err(ie)?;
            Ok(r)
        });
        let (a, b, x) = match applied {
            Ok(r) => r,
            Err(e) => {
                finish_current(done_to, Some(e.as_str()), (msgs.len(), fresh, changed, dropped))?;
                return Err(e);
            }
        };
        (fresh, changed, dropped) = (fresh + a, changed + b, dropped + x);
        done_to = msgs[end - 1].ts;
        let keep = end.saturating_sub(CONTEXT).max(start);
        prev = msgs[keep..end].iter().collect();
        start = end;
    }
    finish_current(top, None, (msgs.len(), fresh, changed, dropped))?;
    Ok(json!({ "msgs": msgs.len(), "new": fresh, "changed": changed, "dropped": dropped }))
}

fn finish(db: &Connection, p: &str, c: &str, cursor: i64, err: Option<&str>, (n, a, b, x): (usize, usize, usize, usize)) {
    let stats = json!({ "msgs": n, "new": a, "changed": b, "dropped": x });
    let _ = db.execute(
        "UPDATE work_convos SET cursor=?1, last_run_at=?2, last_error=?3, last_stats=?4, updated=?2 WHERE platform=?5 AND chat_id=?6",
        params![cursor, now(), err.map(|e| cut(e, 500)), stats.to_string(), p, c],
    );
}

/// 后台整理一次。auto：不是人点的（打开会话时界面触发、后台每小时），距上次不到 10 分钟、没有新消息或这类任务没开「自动」就跳过
pub fn spawn(app: &Shared, p: &str, c: &str, auto: bool) -> Result<bool, String> {
    let (cfg, en, since, cursor) = {
        let db = app.db();
        let cv = convo(&db, p, c).map_err(ie)?.ok_or("请先将该会话设为「参与」")?;
        if cv["enabled"] != true {
            return Err("请先将该会话设为「参与」".into());
        }
        if auto && (now() - cv["last_run_at"].as_i64().unwrap_or(0) < AUTO_GAP) {
            return Ok(false);
        }
        let cfg = crate::llm::config(&db)?;
        (cfg, store::setting(&db, "ui_lang", "zh") == "en", cv["since"].as_i64().unwrap_or(0), cv["cursor"].as_i64().unwrap_or(0))
    };
    // 自己跑的（后台每小时、打开会话时）听「自动任务」里「项目跟进」那一档；人点的照跑
    if auto && !crate::tasks::gate(app, "work", "跟进群里的新消息") {
        return Ok(false);
    }
    // 你的 AI 开着、还没交回时也不并行整理
    if running(p, c) {
        return Err("正在整理，等它结束".into());
    }
    {
        let mut r = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if r.contains(&key(p, c)) {
            return Err("正在整理，等它结束".into());
        }
        r.push(key(p, c));
    }
    let (a, p, c) = (app.clone(), p.to_string(), c.to_string());
    tokio::spawn(async move {
        let (a2, p2, c2) = (a.clone(), p.clone(), c.clone());
        let _ = tokio::task::spawn_blocking(move || ingest_latest(&a2, &p2, &c2, cursor, since)).await;
        if auto && tokio::task::block_in_place(|| pending(&a.db(), &p, &c)) == 0 {
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| *k != key(&p, &c));
            return;
        }
        let name: String = a.db().query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2", [&p, &c], |r| r.get(0)).unwrap_or_else(|_| c.clone());
        let r = crate::tasks::track(&a, "work", if auto { "auto" } else { "ui" }, &format!("{p}:{c}"), &format!("跟进「{name}」"), update(&a.db, &p, &c, &cfg, en), |_| "事项已更新".to_string()).await;
        if let Err(e) = r {
            crate::elog!("[nuttle] 在做：会话 {c} 整理没完成：{e}");
        }
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| *k != key(&p, &c));
    });
    Ok(true)
}

// ── 交付物 ──

/// 上周一 00:00 到本周一 00:00（本地时间）
pub fn last_week(t: i64) -> (i64, i64) {
    let d = Local.timestamp_opt(t, 0).single().map(|x| x.date_naive()).unwrap_or_default();
    let monday = d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64);
    let at = |x: NaiveDate| x.and_hms_opt(0, 0, 0).and_then(|n| Local.from_local_datetime(&n).single()).map(|x| x.timestamp()).unwrap_or(0);
    (at(monday - chrono::Duration::days(7)), at(monday))
}

/// 真正改了状态的经过。补充说明前后状态一样，不算：否则上周做完、这周补一句，会又列进这周的「本周完成」
fn applied_events(db: &Connection, item: i64) -> Vec<Value> {
    store::rows(db, "SELECT * FROM work_events WHERE item_id=?1 AND applied=1 AND from_status IS NOT to_status ORDER BY msg_ts, id", [item]).unwrap_or_default().into_iter().map(Value::Object).collect()
}

fn require_week(since: i64, until: i64) -> Result<(), String> {
    if since <= 0 || until <= since || until > 253402300799 || last_week(until) != (since, until) {
        return Err("请选择完整的一周".into());
    }
    Ok(())
}

/// 这条事项在这一周做完了没有：(版本, 哪天, 周报里的那一行)。
/// 正式验收过的认这周最后验收的那一版，没验收的更新不替代它；其余看这周最后一次做完、现在还是那个状态的，版本记 0
fn week_done(db: &Connection, it: &Value, since: i64, until: i64, en: bool) -> Result<Option<(i64, i64, String)>, String> {
    let (id, title) = (it["id"].as_i64().unwrap_or(0), it["title"].as_str().unwrap_or(""));
    let signed = db.query_row("SELECT version,reviewer,reviewed_at FROM work_deliveries
        WHERE item_id=?1 AND decision='accepted' AND reviewed_at>=?2 AND reviewed_at<?3 ORDER BY version DESC LIMIT 1",
        params![id,since,until], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?)))
        .optional().map_err(ie)?;
    if let Some((version, reviewer, at)) = signed {
        let verb = if en { "Accepted by" } else { "验收人" };
        return Ok(Some((version, at, format!("· {title} · {verb} {reviewer} · {} [#{id} V{version}]", day(at)))));
    }
    let evs = applied_events(db, id);
    let end = evs.iter().rev().find(|e| {
        e["msg_ts"].as_i64().is_some_and(|x| x >= since && x < until) && matches!(e["to_status"].as_str(), Some("delivered" | "accepted" | "done" | "resolved"))
    });
    Ok(end.filter(|e| e["to_status"] == it["status"]).map(|e| {
        let (to, at) = (e["to_status"].as_str().unwrap_or(""), e["msg_ts"].as_i64().unwrap_or(0));
        // 这一组就叫「本周完成」，只有另有说法的（已验收、已解决）才再写一遍
        let tag = if matches!(to, "delivered" | "done") { String::new() } else if en { format!(": {}", status_label(to, en)) } else { format!("：{}", status_label(to, en)) };
        (0, at, format!("· {title}{tag} {}", day(at)))
    }))
}

/// 生成周报前让人挑的那一列：和正文「本周完成」是同一份
pub fn weekly_choices(db: &Connection, project: i64, since: i64, until: i64) -> Result<Value, String> {
    require_week(since, until)?;
    let items = store::rows(db, "SELECT id, title, status FROM work_items WHERE project_id=?1 AND dismissed=0 ORDER BY id", [project]).map_err(ie)?;
    let mut out = vec![];
    for it in items {
        let it = Value::Object(it);
        if let Some((version, at, _)) = week_done(db, &it, since, until, false)? {
            out.push(json!({ "item_id": it["id"], "version": version, "at": at }));
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["at"].as_i64().unwrap_or(0)));
    Ok(json!(out))
}

/// 项目周报（纯文本，**不带任何原话**）。清单全部由程序从事项表出
pub fn weekly_text(db: &Connection, project: i64, since: i64, until: i64, summary: &str, en: bool) -> Result<String, String> {
    weekly_scoped(db, project, since, until, summary, en, None)
}

fn weekly_scoped(db: &Connection, project: i64, since: i64, until: i64, summary: &str, en: bool, selected: Option<&[(i64, i64)]>) -> Result<String, String> {
    let mut remaining = HashSet::new();
    if let Some(picks) = selected {
        require_week(since, until)?;
        if !picks.iter().all(|&(id, version)| id > 0 && version >= 0 && remaining.insert((id, version))) {
            return Err("周报交付选择无效，请重新选择".into());
        }
    }
    let page = project_page(db, project)?;
    let name = page["project"]["name"].as_str().unwrap_or("");
    let items: Vec<&Value> = page["items"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let (mut done, mut going, mut fresh, mut blocks, mut plan) = (vec![], vec![], vec![], vec![], vec![]);
    let today = Local::now().format("%Y-%m-%d").to_string();
    // 进行中按 在做 → 等验收 → 要做 排
    let mut items = items;
    items.sort_by_key(|it| match it["status"].as_str() { Some("doing") => 0, Some("delivered") => 1, _ => 2 });
    for it in &items {
        let id = it["id"].as_i64().unwrap_or(0);
        let (kind, status, title) = (it["kind"].as_str().unwrap_or(""), it["status"].as_str().unwrap_or(""), it["title"].as_str().unwrap_or(""));
        if let Some((version, _, line)) = week_done(db, it, since, until, en)? {
            if selected.is_some() && !remaining.remove(&(id, version)) {
                continue;
            }
            done.push(line);
            // 本周完成的不再列进「进行中」；正式验收以后又重新打开的照旧往下列
            if version == 0 || matches!(status, "delivered" | "accepted") {
                continue;
            }
        }
        if kind == "need" && applied_events(db, id).first().and_then(|e| e["msg_ts"].as_i64()).is_some_and(|x| x >= since && x < until) {
            fresh.push(format!("· {title}"));
        }
        let due = it["due"].as_str().map(|d| match (d < today.as_str(), en) {
            (true, false) => format!("（已逾期，原定 {}）", due_day(d)),
            (true, true) => format!(" (overdue, was due {})", due_day(d)),
            (false, false) => format!("（{} 前）", due_day(d)),
            (false, true) => format!(" (due {})", due_day(d)),
        }).unwrap_or_default();
        match (kind, status) {
            ("need", "raised" | "doing") => going.push(format!("· {title}：{}{due}", status_label(status, en))),
            ("need", "delivered") if waits(&it["asker"]) => {
                let who = it["asker"].as_str().unwrap_or("");
                going.push(if en { format!("· {title}: done, awaiting sign-off from {who}") } else { format!("· {title}：已完成，等{who}验收") });
            }
            ("block", "open") => blocks.push(format!("· {title}{}", it["owner"].as_str().filter(|o| !o.is_empty()).map(|o| if en { format!(" (waiting on {o})") } else { format!("，等{o}") }).unwrap_or_default())),
            ("todo", "open") => plan.push(format!("· {title}{}{due}", it["owner"].as_str().filter(|o| !o.is_empty() && !is_me(o)).map(|o| format!(" · {o}")).unwrap_or_default())),
            _ => {}
        }
    }
    if !remaining.is_empty() {
        return Err("交付版本或周报范围已变化，请刷新后重新选择".into());
    }
    let span = days(since, until - 1, en);
    let mut out = vec![if en { format!("[{name}] Weekly report {span}") } else { format!("【{name}】周报 {span}") }];
    if !summary.trim().is_empty() {
        out.push(if en { format!("In short: {}", summary.trim()) } else { format!("一句话：{}", summary.trim()) });
    }
    for (zh, enl, list) in [("本周完成", "Done this week", done), ("进行中", "In progress", going), ("新增需求", "New requests", fresh), ("卡点", "Blocked", blocks), ("下周计划", "Next", plan)] {
        if !list.is_empty() {
            out.push(format!("\n{}（{}）\n{}", if en { enl } else { zh }, list.len(), list.join("\n")));
        }
    }
    if out.len() == 1 || (out.len() == 2 && !summary.trim().is_empty()) {
        out.push(if en { "\nNothing tracked this week.".into() } else { "\n这一周没有记下的进展。".into() });
    }
    Ok(out.join("\n"))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 客户交付报告（单文件 HTML）：只用对外会话（成员里标了客户的）的事项；验收依据只引客户自己在这些会话里说的话
pub fn client_report(db: &Connection, project: i64, since: i64, until: i64, summary: &str) -> Result<String, String> {
    let page = project_page(db, project)?;
    let p = &page["project"];
    // 对外会话 → 客户名单
    let mut clients: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for v in p["convos"].as_array().into_iter().flatten() {
        let (pl, ch) = (v["platform"].as_str().unwrap_or(""), v["chat_id"].as_str().unwrap_or(""));
        let roles = convo(db, pl, ch).map_err(ie)?.map(|x| x["roles"].clone()).unwrap_or_default();
        let names: HashSet<String> = roles.as_object().into_iter().flatten().filter(|(_, r)| r["role"] == "client").map(|(n, _)| n.clone()).collect();
        if !names.is_empty() {
            clients.insert((pl.into(), ch.into()), names);
        }
    }
    let sender = |e: &Value| -> Option<String> {
        let data = crate::insights::ref_data(db, e["platform"].as_str()?, e["kind"].as_str()?, e["ref_id"].as_str()?)?;
        serde_json::from_str::<Value>(&data).ok()?["nickname"].as_str().map(String::from)
    };
    let label = |s: &str| if s == "delivered" { "已交付" } else { status_label(s, false) };
    let (mut rows, mut open, mut ask) = (vec![], vec![], vec![]);
    // 给客户看：已验收 → 已交付 → 在做 → 提出
    let mut list: Vec<&Value> = page["items"].as_array().into_iter().flatten().collect();
    list.sort_by_key(|it| ["accepted", "delivered", "doing", "raised"].iter().position(|s| it["status"] == *s).unwrap_or(4));
    for it in list {
        let k = (it["platform"].as_str().unwrap_or("").to_string(), it["chat_id"].as_str().unwrap_or("").to_string());
        let Some(names) = clients.get(&k) else { continue };
        let (kind, status, title) = (it["kind"].as_str().unwrap_or(""), it["status"].as_str().unwrap_or(""), it["title"].as_str().unwrap_or(""));
        let evs = applied_events(db, it["id"].as_i64().unwrap_or(0));
        let first = evs.first().and_then(|e| e["msg_ts"].as_i64()).unwrap_or(0);
        if first >= until || (since > 0 && evs.last().and_then(|e| e["msg_ts"].as_i64()).unwrap_or(0) < since) {
            continue;
        }
        let at = |s: &str| evs.iter().rev().find(|e| e["to_status"] == s).and_then(|e| e["msg_ts"].as_i64()).map(day).unwrap_or_default();
        match kind {
            "need" if status != "dropped" => {
                // 验收依据：最后一次变成验收的那条原话，且是客户本人说的
                let basis = evs
                    .iter()
                    .rev()
                    .find(|e| e["to_status"] == "accepted" && e["by"] == "ai")
                    .and_then(|e| sender(e).filter(|n| names.contains(n)).map(|n| format!("{} {}：「{}」", esc(&n), day(e["msg_ts"].as_i64().unwrap_or(0)), esc(e["quote"].as_str().unwrap_or("")))))
                    .unwrap_or_default();
                rows.push(format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    esc(title),
                    day(first),
                    at("delivered"),
                    if status == "accepted" { at("accepted") } else { String::new() },
                    label(status),
                    basis
                ));
                if status != "accepted" {
                    open.push(format!("<li>{}：{}</li>", esc(title), label(status)));
                }
            }
            "block" if status == "open" => ask.push(format!("<li>{}</li>", esc(title))),
            "todo" if status == "open" && names.contains(it["owner"].as_str().unwrap_or("")) => ask.push(format!("<li>{}</li>", esc(title))),
            _ => {}
        }
    }
    let list = |v: &[String], empty: &str| if v.is_empty() { format!("<p class=\"mute\">{empty}</p>") } else { format!("<ul>{}</ul>", v.join("")) };
    let range = if since > 0 { days(since, until - 1, false) } else { format!("截至 {}", day(until - 1)) };
    Ok(format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{name} · 交付报告</title>
<style>
:root{{--bg:#fff;--fg:#161a18;--dim:#474d49;--mute:#626864;--line:#e4e7e1}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:var(--fg);font:15px/1.7 "PingFang SC","Microsoft YaHei","Noto Sans CJK SC",system-ui,sans-serif}}
main{{max-width:880px;margin:0 auto;padding:48px 24px}}h1{{font-size:26px;margin:0 0 8px}}h2{{font-size:18px;margin:32px 0 8px}}
p,li{{color:var(--dim)}}.mute{{color:var(--mute);font-size:13px}}
table{{width:100%;border-collapse:collapse;font-size:14px}}th,td{{text-align:left;padding:9px 16px 9px 0;border-top:1px solid var(--line);vertical-align:top}}th{{border-top:0;color:var(--mute);font-size:13px;font-weight:500}}
@media print{{main{{padding:0}}}}
</style></head><body><main>
<h1>{name}</h1><p class="mute">交付报告 · {range}</p>
{goal}{summary}
<h2>交付清单</h2>
<table><tr><th>需求</th><th>提出</th><th>交付</th><th>验收</th><th>状态</th><th>验收依据</th></tr>{rows}</table>
<h2>未完成与后续</h2>{open}
<h2>需要贵方配合的</h2>{ask}
</main></body></html>"#,
        name = esc(p["name"].as_str().unwrap_or("")),
        goal = p["goal"].as_str().filter(|g| !g.is_empty()).map(|g| format!("<p>项目目标：{}</p>", esc(g))).unwrap_or_default(),
        summary = if summary.trim().is_empty() { String::new() } else { format!("<p>{}</p>", esc(summary.trim())) },
        rows = if rows.is_empty() { "<tr><td colspan=\"6\" class=\"mute\">还没有记下的需求</td></tr>".into() } else { rows.join("") },
        open = list(&open, "无"),
        ask = list(&ask, "无"),
    ))
}

const SUMMARY: [&str; 2] = [
    "下面是程序从事项表生成的这一周的清单。写一两句话（不超过 100 字）的总结放在周报最前面：这一周最重要的进展和卡点。只用清单里的事实，不加清单里没有的事；不要列表、不要标题，只回总结正文。",
    "Below is this week's list generated from the tracked items. Write a one- or two-sentence summary (under 60 words) for the top of the weekly report: the most important progress and blockers this week. Use only facts in the list, add nothing; no lists or headings, reply with the summary text only.",
];
/// 我的周报的开头（N03 真实生成：用周报那句提示，模型把 11/03～11/15 交付、还在等验收的 7 项写成「本周有7项进入客户验收」）。
/// 受阻 / 等验收 / 在做 / 要做 / 待办是截至生成时还没完的，可能早就开始了；只有「本周完成」才是这一周发生的
const MINE_SUMMARY: [&str; 2] = [
    "下面是程序从事项表生成的我的周报清单。「受阻」「等客户验收」「在做」「要做」「我的待办」是截至生成时还没完的事，大多是之前就有的，不能说成本周发生或本周进入；只有「本周完成」是这一周发生的。写一两句话（不超过 100 字）放在周报最前面：先说本周实际完成了什么（一条都没有就直说本周还没有完成的事项），再说现在最要紧的卡点。只用清单里的事实，不加清单里没有的事；不要列表、不要标题，只回总结正文。",
    "Below is my weekly report list generated from the tracked items. Blocked, Awaiting sign-off, Doing, To do and My to-dos are what is still open at generation time — mostly carried over, never describe them as happening or entering this week; only Done this week happened this week. Write one or two sentences (under 60 words) for the top: first what was actually finished this week (if nothing, say plainly nothing was finished yet), then the most pressing blocker. Use only facts in the list; no lists or headings, reply with the summary text only.",
];
/// 客户交付报告的开头：写给客户看，范围是项目从开始到现在（试点实测：用周报那句提示，模型写成了「本周」）
/// 阶段总结：内部用，回顾整件事
const RECAP_SUMMARY: &str = "下面是程序从事项表生成的一件事从开始到现在的清单。写一两句话（不超过 120 字）放在阶段总结最前面：这件事做成了什么、关键的转折或卡点、还剩什么。写给自己和团队看，语气平实；只用清单里的事实，不加清单里没有的事；不要列表、不要标题，只回正文。";

/// 按 kind 出正文
fn render(db: &Connection, kind: &str, project: i64, since: i64, until: i64, summary: &str, en: bool) -> Result<String, String> {
    match kind {
        "weekly" => weekly_text(db, project, since, until, summary, en),
        "client_report" => client_report(db, project, since, until, summary),
        "mine" => mine_text(db, since, until, summary, en),
        "recap" => recap_text(db, project, summary, en),
        "backlog" => backlog_text(db, project, en),
        _ => Err("这种交付物不能这样出".into()),
    }
}

/// 需求池（反馈群 → 需求池）：一件在做的全部需求按状态分组，带提出人、提出日期、被几处原话提到。纯文本，不带原话
pub fn backlog_text(db: &Connection, project: i64, en: bool) -> Result<String, String> {
    let page = project_page(db, project)?;
    let mut groups: Vec<(&str, Vec<String>)> = ["raised", "doing", "delivered", "accepted"].iter().map(|s| (*s, vec![])).collect();
    for it in page["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "need") {
        let Some(g) = groups.iter_mut().find(|g| it["status"] == g.0) else { continue };
        let evs = it["events"].as_array().cloned().unwrap_or_default();
        let first = evs.iter().filter_map(|e| e["msg_ts"].as_i64()).min().map(day).unwrap_or_default();
        let n = evs.iter().filter(|e| e["by"] == "ai").count();
        let asker = it["asker"].as_str().filter(|a| !a.is_empty()).map(|a| format!(" · {a}")).unwrap_or_default();
        g.1.push(if en { format!("· {}{asker} · raised {first} · mentioned {n}×", it["title"].as_str().unwrap_or("")) } else { format!("· {}{asker} · {first} 提出 · 提到 {n} 次", it["title"].as_str().unwrap_or("")) });
    }
    let name = page["project"]["name"].as_str().unwrap_or("");
    let mut out = vec![if en { format!("[{name}] Backlog") } else { format!("【{name}】需求池") }];
    for (s, list) in groups.into_iter().filter(|g| !g.1.is_empty()) {
        out.push(format!("\n{}（{}）\n{}", status_label(s, en), list.len(), list.join("\n")));
    }
    if out.len() == 1 {
        out.push(if en { "\nNo requests yet.".into() } else { "\n还没有记下的需求。".into() });
    }
    Ok(out.join("\n"))
}

// ── 你的 AI 经 MCP 整理事项：开一次 → 一页页读编号消息 → 交回，落库与用模型整理同一个 apply ──

struct AgentRun {
    access: std::sync::Arc<TrackAccess>,
    msgs: Vec<Msg>,
    top: i64,
}
static AGENT: Mutex<Option<HashMap<i64, AgentRun>>> = Mutex::new(None);
const AGENT_PAGE: usize = 200;

fn agent_runs() -> std::sync::MutexGuard<'static, Option<HashMap<i64, AgentRun>>> {
    AGENT.lock().unwrap_or_else(|e| e.into_inner())
}

fn role_of(roles: &Value, m: &Msg, en: bool) -> String {
    if m.me {
        return (if en { "me" } else { "我" }).into();
    }
    match roles[&m.name]["role"].as_str() {
        Some("client") => (if en { "client" } else { "客户" }).into(),
        Some("colleague") => (if en { "colleague" } else { "同事" }).into(),
        _ => String::new(),
    }
}

pub fn agent_start(db: &Connection, p: &str, c: &str, en: bool) -> Result<Value, String> {
    let cv = convo(db, p, c).map_err(ie)?.ok_or("这个会话没设成「参与」——请用户在会话右侧设成「参与」")?;
    if cv["enabled"] != true {
        return Err("这个会话没设成「参与」——请用户在会话右侧设成「参与」".into());
    }
    // 只看用模型的后台任务；你的 AI 自己上次没交回的那次下面直接作废
    if RUNNING.lock().unwrap_or_else(|e| e.into_inner()).contains(&key(p, c)) {
        return Err("正在整理，等它结束".into());
    }
    let cursor = cv["cursor"].as_i64().unwrap_or(0);
    let all = messages(db, p, c, 0).map_err(ie)?;
    let top = all.last().map(|m| m.ts).unwrap_or(0).max(cursor);
    let (before, msgs): (Vec<Msg>, Vec<Msg>) = all.into_iter().filter(|m| !placeholder(&m.text)).partition(|m| m.ts <= cursor);
    // 同一会话再开一次：作废你上次没交回的那次
    let access = TrackAccess::start(db, p, c)?;
    let mut runs = agent_runs();
    let map = runs.get_or_insert_with(HashMap::new);
    map.retain(|_, r| !(r.access.database == access.database && r.access.p == p && r.access.c == c));
    if msgs.is_empty() {
        finish(db, p, c, top, None, (0, 0, 0, 0));
        return Ok(json!({ "run_id": null, "message": if en { "No new messages since the last tracking." } else { "上次整理之后没有新消息。" } }));
    }
    let roles = cv["roles"].clone();
    let earlier: Vec<String> = before.iter().skip(before.len().saturating_sub(CONTEXT)).map(|m| msg_line(0, m, &role_of(&roles, m, en)).replacen("0 | ", "", 1)).collect();
    let ctx = format!(
        "{}\n\n{}\n{}",
        context(db, p, c, en).map_err(ie)?,
        if en { "## Earlier (context only)" } else { "## 上文（只用来理解）" },
        if earlier.is_empty() { (if en { "(none)" } else { "（无）" }).to_string() } else { earlier.join("\n") }
    );
    // 持有运行表锁时分配编号。取消后在同一毫秒重开，也不能复用旧编号。
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_RUN: AtomicI64 = AtomicI64::new(0);
    let id = chrono::Utc::now().timestamp_millis().max(LAST_RUN.load(Ordering::Relaxed) + 1);
    LAST_RUN.store(id, Ordering::Relaxed);
    let total = msgs.len();
    map.insert(id, AgentRun { access, msgs, top });
    Ok(json!({ "run_id": id, "total": total, "size": AGENT_PAGE, "instructions": TRACK[en as usize].trim(), "context": ctx }))
}

pub fn agent_data(db: &Connection, run: i64, page: usize, en: bool) -> Result<Value, String> {
    let runs = agent_runs();
    let r = runs.as_ref().and_then(|m| m.get(&run)).ok_or("没有该次整理（已交回、已被新的整理取代，或应用重启过），请重新 start_work_track")?;
    r.access.check(db)?;
    let roles = convo(db, &r.access.p, &r.access.c).map_err(ie)?.map(|v| v["roles"].clone()).unwrap_or_default();
    let page = page.max(1);
    let lines: Vec<String> = r.msgs.iter().enumerate().skip((page - 1) * AGENT_PAGE).take(AGENT_PAGE).map(|(i, m)| msg_line(i + 1, m, &role_of(&roles, m, en))).collect();
    Ok(json!({ "page": page, "size": AGENT_PAGE, "total": r.msgs.len(), "lines": lines }))
}

pub fn agent_submit(db: &Connection, run: i64, out: &Value) -> Result<Value, String> {
    let r = agent_runs().as_mut().and_then(|m| {
        m.get(&run).filter(|r| r.access.valid(db))?;
        m.remove(&run)
    }).ok_or("没有该次整理（已交回、已被新的整理取代，或应用重启过），请重新 start_work_track")?;
    let refs: Vec<&Msg> = r.msgs.iter().collect();
    let (a, b, x) = apply(db, &r.access.p, &r.access.c, out, &refs).map_err(ie)?;
    finish(db, &r.access.p, &r.access.c, r.top, None, (refs.len(), a, b, x));
    Ok(json!({ "new": a, "changed": b, "dropped": x }))
}

/// 我的周报的结构（第二步）。
/// 范围：我负责的，加上没写负责人的需求 / 卡点；别人负责的卡点单列 others，不进「我负责」。
/// 「变化」= 周期内的状态事件：同一事项只算一次，看它在周期内最后一个事件（退回后又验收的算一次验收）；
/// 「现在」= 截至 at（生成时刻）的状态。生成时整份存进 meta.mine 当快照，复制 / 推送 / 改开头语都从它出，不拿以后的状态改写
pub fn mine_data(db: &Connection, since: i64, until: i64) -> Result<Value, String> {
    let items = store::rows(
        db,
        &format!(
            "SELECT i.id, i.kind, i.title, i.owner, i.asker, i.status, i.due, i.created, COALESCE(i.project_id,0) AS pid, COALESCE(p.name,'') AS project FROM work_items i LEFT JOIN work_projects p ON p.id = i.project_id
         WHERE i.dismissed=0 AND i.kind IN ('need','todo','block') AND {ACTIVE} ORDER BY i.id"
        ),
        [],
    )
    .map_err(ie)?;
    let today = Local::now().format("%Y-%m-%d").to_string();
    let (mut blocked, mut waiting, mut doing, mut raised, mut todo, mut accepted, mut delivered, mut done, mut others) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let mut new_in = 0;
    let mut pj: Vec<(String, i64, i64)> = vec![];
    for it in &items {
        let (id, kind, status, owner) = (it["id"].as_i64().unwrap_or(0), it["kind"].as_str().unwrap_or(""), it["status"].as_str().unwrap_or(""), it["owner"].as_str().unwrap_or(""));
        let row = |t: i64| json!({ "id": id, "pid": it["pid"], "title": it["title"], "project": it["project"], "due": it["due"], "owner": owner, "t": t });
        if !(is_me(owner) || (owner.is_empty() && kind != "todo")) {
            if kind == "block" && status == "open" {
                others.push(row(it["created"].as_i64().unwrap_or(0)));
            }
            continue;
        }
        let evs = applied_events(db, id);
        let at = |e: &Value| e["msg_ts"].as_i64().unwrap_or(0);
        if (since..until).contains(&it["created"].as_i64().unwrap_or(0)) {
            new_in += 1;
        }
        let (mut ch, mut op) = (0, 0);
        if let Some(e) = evs.iter().filter(|e| (since..until).contains(&at(e))).last() {
            let list = match (kind, e["to_status"].as_str()) {
                ("need", Some("accepted")) => Some(&mut accepted),
                ("need", Some("delivered")) => Some(&mut delivered),
                ("todo", Some("done")) => Some(&mut done),
                _ => None,
            };
            if let Some(l) = list {
                l.push(row(at(e)));
                ch = 1;
            }
        }
        let list = match (kind, status) {
            ("block", "open") => Some((&mut blocked, it["created"].as_i64().unwrap_or(0))),
            ("need", "delivered") if waits(&it["asker"]) => Some((&mut waiting, evs.iter().rev().find(|e| e["to_status"] == "delivered").map(at).unwrap_or(0))),
            ("need", "doing") => Some((&mut doing, 0)),
            ("need", "raised") => Some((&mut raised, 0)),
            ("todo", "open" | "raised" | "doing") => Some((&mut todo, 0)),
            _ => None,
        };
        if let Some((l, t)) = list {
            let mut r = row(t);
            if kind == "todo" {
                r["late"] = json!(it["due"].as_str().is_some_and(|d| d < today.as_str()));
            }
            l.push(r);
            op = 1;
        }
        if ch + op > 0 {
            let name = it["project"].as_str().unwrap_or("").to_string();
            match pj.iter_mut().find(|x| x.0 == name) {
                Some(x) => (x.1, x.2) = (x.1 + ch, x.2 + op),
                None => pj.push((name, ch, op)),
            }
        }
    }
    let t = |v: &Value| v["t"].as_i64().unwrap_or(0);
    for l in [&mut waiting, &mut accepted, &mut delivered, &mut done] {
        l.sort_by_key(|v| -t(v));
    }
    // 待办：逾期的在前，再按截止日；没截止日的最后
    todo.sort_by_key(|v| (!v["late"].as_bool().unwrap_or(false), v["due"].as_str().unwrap_or("9999").to_string()));
    doing.sort_by_key(|v| v["due"].as_str().unwrap_or("9999").to_string());
    Ok(json!({
        "since": since, "until": until, "at": now(), "new_in": new_in,
        "blocked": blocked, "waiting": waiting, "doing": doing, "raised": raised, "todo": todo,
        "accepted": accepted, "delivered": delivered, "done": done, "others": others,
        "projects": pj.into_iter().map(|(name, changed, open)| json!({ "name": name, "changed": changed, "open": open })).collect::<Vec<_>>(),
    }))
}

/// 我的周报正文（纯文本，**不带任何原话**）：从 mine_data 的结构出，复制 / 推送都是这份，含全部条目
pub fn mine_text_from(d: &Value, summary: &str, en: bool) -> String {
    let (since, until, at) = (d["since"].as_i64().unwrap_or(0), d["until"].as_i64().unwrap_or(0), d["at"].as_i64().unwrap_or(0));
    let other = if en { "Not in a project" } else { "未归属" };
    let span = days(since, until - 1, en);
    let cut_at = Local.timestamp_opt(at, 0).single().map(|x| x.format("%m-%d %H:%M").to_string()).unwrap_or_default();
    // 截止时间一律照实写：补生成以前的周时，受阻 / 等验收 / 在做 / 待办是生成那一刻的状态，不说成周末
    let mut out = vec![if en { format!("[My weekly report] {span} (open items as of {cut_at})") } else { format!("【我的周报】{span}（未完事项截至 {cut_at}）") }];
    if !summary.trim().is_empty() {
        out.push(if en { format!("In short: {}", summary.trim()) } else { format!("一句话：{}", summary.trim()) });
    }
    let pj = |v: &Value| v["project"].as_str().filter(|s| !s.is_empty()).unwrap_or(other).to_string();
    let due = |v: &Value| v["due"].as_str().map(|x| if en { format!(" (due {})", due_day(x)) } else { format!("（{} 前）", due_day(x)) }).unwrap_or_default();
    let groups: [(&[&str], &str, &str); 6] = [
        (&["blocked"], "受阻", "Blocked"),
        (&["waiting"], "等客户验收", "Awaiting sign-off"),
        (&["doing"], "在做", "Doing"),
        (&["raised"], "要做", "To do"),
        (&["todo"], "我的待办", "My to-dos"),
        (&["accepted", "delivered", "done"], "本周完成", "Done this week"),
    ];
    let mut any = false;
    for (keys, zh, enl) in groups {
        let l: Vec<(&str, &Value)> = keys.iter().flat_map(|k| d[k].as_array().into_iter().flatten().map(move |v| (*k, v))).collect();
        if l.is_empty() {
            continue;
        }
        any = true;
        let lines: Vec<String> = l
            .iter()
            .map(|&(k, v)| {
                let title = v["title"].as_str().unwrap_or("");
                let extra = match k {
                    "waiting" => if en { format!(": done {}", day(v["t"].as_i64().unwrap_or(0))) } else { format!("：{} 完成", day(v["t"].as_i64().unwrap_or(0))) },
                    "accepted" => format!("{}{} {}", if en { ": " } else { "：" }, status_label("accepted", en), day(v["t"].as_i64().unwrap_or(0))),
                    "delivered" | "done" => format!(" {}", day(v["t"].as_i64().unwrap_or(0))),
                    "doing" => if v["due"].is_string() { due(v) } else if en { " (no date)".into() } else { "（未排期）".into() },
                    _ => due(v),
                };
                let late = if v["late"] == true { if en { "Overdue · " } else { "逾期 " } } else { "" };
                format!("· {late}{title}{extra} · {}", pj(v))
            })
            .collect();
        out.push(if en { format!("\n{enl} ({})\n{}", l.len(), lines.join("\n")) } else { format!("\n{zh}（{}）\n{}", l.len(), lines.join("\n")) });
    }
    if !any {
        out.push(if en { "\nNothing recorded this week".into() } else { "\n这一周没有记录".into() });
    }
    out.join("\n")
}

/// 我的周报（实时）：给模型的清单、旧调用都走这里
pub fn mine_text(db: &Connection, since: i64, until: i64, summary: &str, en: bool) -> Result<String, String> {
    Ok(mine_text_from(&mine_data(db, since, until)?, summary, en))
}

/// 旧格式我的周报（没有快照）的现状提示：原文「接下来」那几条，截至今天各是什么状态。只读，不改原文
pub fn mine_followup(db: &Connection, id: i64) -> Result<Value, String> {
    let body: String = db.query_row("SELECT body FROM work_outputs WHERE id=?1 AND kind='mine'", [id], |r| r.get(0)).optional().map_err(ie)?.ok_or("没有该周报")?;
    let mut on = false;
    let (mut total, mut fin, mut left) = (0, 0, vec![]);
    for line in body.lines() {
        if line.starts_with("接下来（") || line.starts_with("Next (") {
            on = true;
            continue;
        }
        if !on {
            continue;
        }
        if line.trim().is_empty() && total > 0 {
            break;
        }
        let Some(t) = line.strip_prefix("· ") else { continue };
        let t = t.split("（20").next().unwrap_or(t).split(" (due ").next().unwrap_or(t).trim();
        total += 1;
        let st: Option<String> = db.query_row("SELECT status FROM work_items WHERE title=?1 AND dismissed=0 ORDER BY id DESC LIMIT 1", [t], |r| r.get(0)).optional().map_err(ie)?;
        match st.as_deref() {
            Some("accepted" | "delivered" | "done") => fin += 1,
            s => left.push(json!({ "title": t, "status": s })),
        }
    }
    Ok(json!({ "total": total, "finished": fin, "left": left }))
}

/// 阶段总结：一件在做从第一条事项到现在。内部用，不过滤内部会话，不带原话
pub fn recap_text(db: &Connection, project: i64, summary: &str, en: bool) -> Result<String, String> {
    let page = project_page(db, project)?;
    let p = &page["project"];
    let (mut delivered, mut solved, mut decided, mut left) = (vec![], vec![], vec![], vec![]);
    let (mut first, mut last) = (i64::MAX, 0);
    for it in page["items"].as_array().into_iter().flatten() {
        let (kind, status, title) = (it["kind"].as_str().unwrap_or(""), it["status"].as_str().unwrap_or(""), it["title"].as_str().unwrap_or(""));
        let evs = applied_events(db, it["id"].as_i64().unwrap_or(0));
        for e in &evs {
            let t = e["msg_ts"].as_i64().unwrap_or(0);
            (first, last) = (first.min(t), last.max(t));
        }
        let at = |s: &str| evs.iter().rev().find(|e| e["to_status"] == s).and_then(|e| e["msg_ts"].as_i64()).map(day).unwrap_or_default();
        match (kind, status) {
            ("need", "accepted") => delivered.push(format!("· {title}：{} {}", status_label("accepted", en), at("accepted"))),
            ("need", "delivered") => delivered.push(format!("· {title} {}", at("delivered"))),
            ("block", "resolved") => solved.push(format!("· {title}")),
            ("decision", _) => decided.push(format!("· {title}")),
            (_, s) if !FINISHED.contains(&s) && s != "delivered" => left.push(format!("· {title}：{}", status_label(s, en))),
            _ => {}
        }
    }
    let span = if last > 0 { days(first, last, en) } else { String::new() };
    let name = p["name"].as_str().unwrap_or("");
    let mut out = vec![if en { format!("[{name}] Recap {span}") } else { format!("【{name}】阶段总结 {span}") }];
    if let Some(g) = p["goal"].as_str().filter(|g| !g.is_empty()) {
        out.push(if en { format!("Goal: {g}") } else { format!("目标：{g}") });
    }
    if !summary.trim().is_empty() {
        out.push(if en { format!("In short: {}", summary.trim()) } else { format!("一句话：{}", summary.trim()) });
    }
    for (zh, enl, list) in [("完成", "Done", delivered), ("解决的卡点", "Blockers solved", solved), ("定下的事", "Decisions", decided), ("还剩", "Still open", left)] {
        if !list.is_empty() {
            out.push(format!("\n{}（{}）\n{}", if en { enl } else { zh }, list.len(), list.join("\n")));
        }
    }
    Ok(out.join("\n"))
}

/// 我的周报列表（不含正文）
pub fn mine_outputs(db: &Connection) -> Vec<Value> {
    store::rows(db, "SELECT id, kind, since, until, status, delivered_at, created FROM work_outputs WHERE project_id=0 ORDER BY created DESC LIMIT 30", [])
        .unwrap_or_default()
        .into_iter()
        .map(Value::Object)
        .collect()
}

/// 后台：开了 AI 跟进、有新消息、距上次 ≥ 60 分钟的会话整理一次；每周一到点给挂了会话的在做出上周的周报草稿
pub async fn schedule(app: Shared) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let a = app.clone();
        // 数每个会话的新消息要逐条解析正文（真实库一轮近一秒）：走只读连接；只有「上次出到哪周」要写
        let read = store::with_reader(&app, |db| {
            let todo: Vec<(String, String)> = store::rows(db, "SELECT platform, chat_id FROM work_convos WHERE enabled=1 AND ?1 - COALESCE(last_run_at, 0) >= 3600", [now()])
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r["platform"].as_str().unwrap_or("").to_string(), r["chat_id"].as_str().unwrap_or("").to_string()))
                .filter(|(p, c)| !running(p, c) && pending(db, p, c) > 0)
                .collect();
            let start = crate::digest::period_start("week", crate::digest::time_of(&crate::digest::config(db)), Local::now()).timestamp();
            let due = now() >= start && store::setting(db, "work_weekly_last", "0").parse::<i64>().unwrap_or(0) < start;
            let weekly: Vec<i64> = if due {
                projects(db).unwrap_or_default().iter().filter(|p| p["status"] == "active" && p["convos"].as_array().is_some_and(|c| !c.is_empty())).filter_map(|p| p["id"].as_i64()).collect()
            } else {
                vec![]
            };
            (todo, weekly, due.then_some(start))
        })
        .await;
        let (todo, weekly, due) = match read {
            Ok(v) => v,
            Err(e) => {
                crate::elog!("[nuttle] 在做：读新消息没成：{e}");
                continue;
            }
        };
        if let Some(start) = due {
            if let Err(e) = store::with_db(&app, move |db| store::set_setting(db, "work_weekly_last", &start.to_string())).await {
                crate::elog!("[nuttle] 在做：周报进度没存成，这轮不出：{e}");
                continue;
            }
        }
        for (p, c) in todo {
            let a = a.clone();
            // 后台跑的记成「自动」（原来传 false，任务列表里全标成「你点的」）；上面已筛过满一小时、有新消息
            if let Ok(Err(e)) = tokio::task::spawn_blocking(move || spawn(&a, &p, &c, true)).await {
                crate::elog!("[nuttle] 在做：后台整理没开始：{e}");
            }
        }
        if !weekly.is_empty() && !crate::tasks::gate(&app, "work", "出上周的周报草稿") {
            continue;
        }
        for id in weekly {
            let out = make_output(&app, id, "weekly", None, None, "");
            if let Err(e) = crate::tasks::track(&app, "work", "auto", &format!("{id}:weekly"), "出周报", out, |_| "周报已生成".to_string()).await {
                crate::elog!("[nuttle] 在做：自动出周报 {id} 没成：{e}");
            }
        }
    }
}

const REPORT_SUMMARY: &str ="下面是程序从事项表生成的项目进展清单，范围是项目从开始到现在。写一两句话（不超过 120 字）放在给客户的交付报告最前面：已经交付和验收了什么、接下来做什么。语气客观，不写「本周」，不提内部的人和事；只用清单里的事实，不加清单里没有的事；不要列表、不要标题，只回正文。";

/// 生成一份交付物草稿：清单程序出；配了模型就让模型写开头总结（失败就不写，不挡交付）
pub async fn make_output(app: &Shared, project: i64, kind: &str, since: Option<i64>, until: Option<i64>, brief: &str) -> Result<Value, String> {
    make_scoped_output(app, project, kind, since, until, brief, None).await
}

pub async fn make_scoped_output(app: &Shared, project: i64, kind: &str, since: Option<i64>, until: Option<i64>, brief: &str, selection: Option<Vec<(i64, i64)>>) -> Result<Value, String> {
    if selection.is_some() && (kind != "weekly" || since.is_none() || until.is_none()) {
        return Err("交付范围仅适用于指定周次的项目周报".into());
    }
    if CONTENT.contains(&kind) {
        return make_content(app, project, kind, brief).await;
    }
    if !matches!(kind, "weekly" | "client_report" | "mine" | "recap" | "backlog") {
        return Err("kind 只能是 weekly / client_report / mine / recap / backlog / post / script / storyboard / selection".into());
    }
    // 我的周报不属于哪件在做
    let project = if kind == "mine" { 0 } else { project };
    let (ls, lu) = last_week(now());
    let (since, until) = match kind {
        "weekly" | "mine" => (since.unwrap_or(ls), until.unwrap_or(lu)),
        _ => (since.unwrap_or(0), until.unwrap_or(now() + 1)),
    };
    if until <= since {
        return Err("结束要晚于开始".into());
    }
    let kind = kind.to_string();
    let k = kind.clone();
    let (draft, cfg, en, data, selection) = store::with_db(app, move |db| -> Result<_, String> {
        if k != "mine" {
            project_page(db, project)?;
        }
        let en = store::setting(db, "ui_lang", "zh") == "en" && k != "client_report";
        // 我的周报：先算一份结构（快照），模型清单与正文都从它出，以后改开头语也不重算
        let data = if k == "mine" { Some(mine_data(db, since, until)?) } else { None };
        // 给模型写总结用的清单：客户交付报告也用周报那份清单（报告本身是 HTML）
        let draft = match &data {
            Some(d) => mine_text_from(d, "", en),
            None if selection.is_some() => weekly_scoped(db, project, since, until, "", en, selection.as_deref())?,
            None if k == "client_report" => weekly_text(db, project, since, until, "", false)?,
            None => render(db, &k, project, since, until, "", en)?,
        };
        Ok((draft, crate::llm::config(db).ok(), en, data, selection))
    })
    .await?;
    // 不在模型返回之后重新取数，以免新的验收记录混进已选定的周报。
    let scoped = selection.map(|picks| (picks, draft.clone()));
    // 去掉第一行标题（「周报 …」）再交给模型
    let draft = draft.split_once('\n').map(|x| x.1.trim().to_string()).unwrap_or(draft);
    let sys = match kind.as_str() {
        "client_report" => REPORT_SUMMARY,
        "recap" => RECAP_SUMMARY,
        "mine" => MINE_SUMMARY[en as usize],
        _ => SUMMARY[en as usize],
    };
    // 需求池只是清单，不写总结
    let summary = match cfg.filter(|_| kind != "backlog") {
        Some(cfg) => crate::llm::chat(&cfg, &cfg.model_fast, sys, &draft).await.map(|s| cut(s.trim(), 300)).unwrap_or_default(),
        None => String::new(),
    };
    store::with_db(app, move |db| {
        // 重新生成也是新的一份，不覆盖旧的
        let (body, meta) = match (&data, &scoped) {
            (Some(d), _) => (mine_text_from(d, &summary, en), json!({ "mine": d })),
            (_, Some((picks, text))) => {
                // 不给已删除项目写入草稿。
                if !db.query_row("SELECT EXISTS(SELECT 1 FROM work_projects WHERE id=?1)", [project], |r| r.get::<_, bool>(0)).map_err(ie)? {
                    return Err("没有该项目".into());
                }
                (replace_summary(text, &summary, en), json!({ "weekly_selection": picks }))
            }
            _ => (render(db, &kind, project, since, until, &summary, en)?, json!({})),
        };
        db.execute(
            "INSERT INTO work_outputs (project_id, kind, since, until, summary, body, meta, created) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![project, kind, since, until, summary, body, meta.to_string(), now()],
        )
        .map_err(ie)?;
        Ok(json!({ "id": db.last_insert_rowid(), "kind": kind, "since": since, "until": until, "summary": summary, "body": body, "meta": meta, "status": "draft" }))
    })
    .await
}

// ── 学习型：在做挂知识分类，从知识页出图文稿 / 口播稿 / 分镜。素材只用知识页，不从单篇帖子出稿 ──

const CREATE: [&str; 2] = [include_str!("../../insights/work_create.md"), include_str!("../../insights/work_create.en.md")];
pub const CONTENT: &[&str] = &["post", "script", "storyboard", "selection"];
/// 和原话连续相同到这么多字就标出来（方案第二阶段的验收口径）
const COPY_RUN: usize = 20;

fn kind_spec(kind: &str, en: bool) -> &'static str {
    match (kind, en) {
        // 不用 Markdown：图文平台不渲染，** 和 # 会原样露出来（试点 实测）
        ("post", false) => "图文稿（小红书这类图文平台）：第一行是标题，不超过 20 字；正文 300~800 字，短段落，分段靠空行；不用 Markdown 符号（不写 **、#），小标题可以用一个 emoji 开头；最后单列「配图建议」3~6 张，每张一句画面说明。",
        ("script", false) => "口播稿（约 60 秒、250 字左右）：第一句就抓住人；按段写，每段前用【】标语气或动作，如【放慢】【看镜头】；最后一句给一个能马上做的建议。",
        ("storyboard", false) => "分镜脚本（短视频，总时长不超过 60 秒）：6~12 个镜头，每个镜头一行，格式「镜头N | 画面 | 台词或字幕 | 秒数」。",
        // 选品报告：知识页里的候选逐个比，不补知识页以外的价格、型号
        ("selection", false) => "选品报告：第一行是标题；逐个写知识页里的候选产品或方案——适合谁、好在哪、代价或风险、被几处原文印证；最后给推荐顺序和一句理由。不用 Markdown 符号，不写知识页以外的价格、型号、链接；这份报告不需要「你的经历」占位。",
        ("selection", true) => "A selection report: title on the first line; go through each candidate product or approach on the knowledge page — who it suits, what is good, cost or risk, how many sources back it; end with a recommended order and one line of reasoning. No Markdown symbols, no prices, models or links beyond the page; this report needs no 'your experience' placeholder.",
        ("post", true) => "A photo post (image-and-text platforms): title up to 12 words; body 150-400 words in short paragraphs separated by blank lines; no Markdown symbols (no ** or #), sub-headings may start with one emoji; end with a separate 'Image ideas' list of 3-6 images, one line each.",
        ("script", true) => "A talking-head script (about 60 seconds, ~150 words): hook in the first line; written in short sections, each starting with a [tone or action] cue such as [slow down] [look at camera]; end with one thing the viewer can do right away.",
        _ => "A storyboard for a short video (60 seconds max): 6-12 shots, one line each, formatted 'Shot N | Visual | Line or caption | Seconds'.",
    }
}

/// 出稿素材：挂着的分类的需求、现状与方案（当前且没驳回的，采纳的、印证多的在前；每条最多 3 句原话）。
/// 返回 (给模型的文本, 方案编号 → (标题, 分类名), 全部原话)
#[allow(clippy::type_complexity)]
/// 这条原话是不是客户说的：微信会话消息，说话人在那个会话的成员角色里是客户
fn client_said(db: &Connection, e: &Value) -> bool {
    if e["platform"] != PLATFORM || e["kind"] != "message" {
        return false;
    }
    let row: Option<(String, String)> = db
        .query_row(
            "SELECT COALESCE(json_extract(data,'$.chat_id'),''), COALESCE(json_extract(data,'$.nickname'),'') FROM entities WHERE platform=?1 AND kind='message' AND id=?2",
            params![PLATFORM, e["id"].as_str().unwrap_or("")],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((chat, name)) = row else { return false };
    convo(db, PLATFORM, &chat).ok().flatten().is_some_and(|v| v["roles"][name.as_str()]["role"] == "client")
}

fn material(db: &Connection, topics: &[i64], en: bool) -> Result<(String, HashMap<i64, (String, String)>, Vec<String>), String> {
    let (mut out, mut idx, mut quotes) = (vec![], HashMap::new(), vec![]);
    for t in topics {
        let Some(tp) = store::rows(db, "SELECT name, need, summary FROM kb_topics WHERE id=?1", [t]).map_err(ie)?.into_iter().next() else { continue };
        let name = tp["name"].as_str().unwrap_or("").to_string();
        out.push(format!("## {name}：{}\n{}", tp["need"].as_str().unwrap_or(""), tp["summary"].as_str().unwrap_or("")));
        let claims = store::rows(
            db,
            "SELECT id, title, detail, basis, support, verdict, evidence FROM kb_claims WHERE topic_id=?1 AND status='current' AND COALESCE(verdict,'')<>'reject'
             ORDER BY COALESCE(verdict,'')='adopt' DESC, support DESC, valid_from DESC LIMIT 40",
            [t],
        )
        .map_err(ie)?;
        for c in claims {
            let id = c["id"].as_i64().unwrap_or(0);
            let title = c["title"].as_str().unwrap_or("").to_string();
            let ev: Vec<Value> = serde_json::from_str(c["evidence"].as_str().unwrap_or("[]")).unwrap_or_default();
            // 客户说的话不进出稿素材；原话全是客户说的，这条方案不用
            let kept: Vec<&Value> = ev.iter().filter(|e| !client_said(db, e)).collect();
            if !ev.is_empty() && kept.is_empty() {
                continue;
            }
            let qs: Vec<String> = kept.iter().filter_map(|e| e["quote"].as_str()).take(3).map(String::from).collect();
            let basis = match (c["basis"].as_str(), en) {
                (Some("inferred"), false) => "推断",
                (Some("inferred"), true) => "inferred",
                (_, false) => "原文直接说的",
                (_, true) => "stated in source",
            };
            let adopted = if c["verdict"] == "adopt" { if en { " · adopted by the user" } else { " · 用户已采纳" } } else { "" };
            let support = if en { format!("{} sources", c["support"]) } else { format!("印证 {}", c["support"]) };
            out.push(format!(
                "- #{id} {title}（{basis} · {support}{adopted}）\n  {}{}",
                c["detail"].as_str().unwrap_or("").replace('\n', " "),
                qs.iter().map(|q| format!("\n  > {}", q.replace('\n', " "))).collect::<String>()
            ));
            quotes.extend(qs);
            idx.insert(id, (title, name.clone()));
        }
    }
    if idx.is_empty() {
        return Err("关联的主题暂无方案，需先更新知识".into());
    }
    Ok((out.join("\n\n"), idx, quotes))
}

/// 稿子里和原话连续相同 ≥ 20 字的片段（不计空白）。抄原话的会被平台判搬运，也不是用户自己的话
pub fn copied(body: &str, quotes: &[String]) -> Vec<String> {
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<Vec<char>>();
    let b: String = squash(body).into_iter().collect();
    let mut out: Vec<String> = vec![];
    for q in quotes {
        let q = squash(q);
        let mut i = 0;
        while i + COPY_RUN <= q.len() {
            if !b.contains(&q[i..i + COPY_RUN].iter().collect::<String>()) {
                i += 1;
                continue;
            }
            let mut j = i + COPY_RUN;
            while j < q.len() && b.contains(&q[i..=j].iter().collect::<String>()) {
                j += 1;
            }
            let seg: String = q[i..j].iter().collect();
            if !out.iter().any(|o| o.contains(&seg)) {
                out.push(seg);
            }
            i = j;
        }
    }
    out
}

async fn make_content(app: &Shared, project: i64, kind: &str, brief: &str) -> Result<Value, String> {
    if brief.chars().count() > 200 {
        return Err("要求不超过 200 字".into());
    }
    let (k, b) = (kind.to_string(), brief.trim().to_string());
    let (sys, user, idx, quotes, cfg) = store::with_db(app, move |db| -> Result<_, String> {
        let page = project_page(db, project)?;
        let topics: Vec<i64> = page["project"]["topics"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        if topics.is_empty() {
            return Err("请先为这件在做关联一个知识分类".into());
        }
        let cfg = crate::llm::config(db)?;
        let en = store::setting(db, "ui_lang", "zh") == "en";
        let (text, idx, quotes) = material(db, &topics, en)?;
        let none = if en { "(none)" } else { "（无）" };
        let sys = CREATE[en as usize].replace("{kind}", kind_spec(&k, en)).replace("{brief}", if b.is_empty() { none } else { &b });
        Ok((sys, format!("{}\n\n{text}", if en { "## Knowledge page" } else { "## 知识页" }), idx, quotes, cfg))
    })
    .await?;
    let out = crate::llm::chat(&cfg, &cfg.model, &sys, &user).await.and_then(|r| parse_json(&r))?;
    let (title, text) = (out["title"].as_str().unwrap_or("").trim().to_string(), out["body"].as_str().unwrap_or("").trim().to_string());
    if text.is_empty() {
        return Err("模型未写出正文，请重试".into());
    }
    let mut seen = HashSet::new();
    let used: Vec<Value> = out["used"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim_start_matches('#').parse().ok())))
        .filter(|id| idx.contains_key(id) && seen.insert(*id))
        .map(|id| json!({ "id": id, "title": idx[&id].0, "topic": idx[&id].1 }))
        .collect();
    let body = if title.is_empty() { text } else { format!("{title}\n\n{text}") };
    let meta = json!({ "brief": brief.trim(), "used": used, "copied": copied(&body, &quotes) });
    let kind = kind.to_string();
    store::with_db(app, move |db| {
        let t = now();
        db.execute(
            "INSERT INTO work_outputs (project_id, kind, since, until, body, meta, created) VALUES (?1,?2,0,?3,?4,?5,?3)",
            params![project, kind, t, body, meta.to_string()],
        )
        .map_err(ie)?;
        Ok(json!({ "id": db.last_insert_rowid(), "kind": kind, "since": 0, "until": t, "summary": "", "body": body, "meta": meta, "status": "draft" }))
    })
    .await
}

/// 直接换掉正文（手机上让模型照意见改写周报草稿，phone_todo）
pub fn set_body(db: &Connection, id: i64, body: &str) -> Result<(), String> {
    let n = db.execute("UPDATE work_outputs SET body=?1 WHERE id=?2", params![body, id]).map_err(ie)?;
    if n == 0 {
        return Err("没有该交付物".into());
    }
    Ok(())
}

fn replace_summary(body: &str, summary: &str, en: bool) -> String {
    let (title, rest) = body.split_once('\n').unwrap_or((body, ""));
    let rest = if rest.starts_with("一句话：") || rest.starts_with("In short: ") {
        rest.split_once('\n').map(|x| x.1).unwrap_or_default()
    } else { rest };
    let mut text = title.to_string();
    if !summary.trim().is_empty() {
        let line = summary.split_whitespace().collect::<Vec<_>>().join(" ");
        text.push_str(if en { "\nIn short: " } else { "\n一句话：" });
        text.push_str(&line);
    }
    if !rest.is_empty() { text.push('\n'); text.push_str(rest); }
    text
}

/// 改了总结就按新总结重出正文
pub fn resummarize(db: &Connection, id: i64, summary: &str) -> Result<(), String> {
    let (project, kind, since, until): (i64, String, i64, i64) = db
        .query_row("SELECT project_id, kind, since, until FROM work_outputs WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()
        .map_err(ie)?
        .ok_or("没有该交付物")?;
    if CONTENT.contains(&kind.as_str()) {
        return Err("出稿没有总结可改，直接重新出一份".into());
    }
    let en = store::setting(db, "ui_lang", "zh") == "en";
    let body = if matches!(kind.as_str(), "mine" | "weekly") {
        let (meta, old): (Option<String>, String) = db.query_row("SELECT meta, COALESCE(body,'') FROM work_outputs WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ie)?;
        match meta.and_then(|m| serde_json::from_str::<Value>(&m).ok()) {
            Some(m) if kind == "mine" && m["mine"].is_object() => mine_text_from(&m["mine"], summary, en),
            Some(m) if kind == "weekly" && m["weekly_selection"].is_array() => replace_summary(&old, summary, en),
            _ if kind == "mine" => replace_summary(&old, summary, en),
            _ => render(db, &kind, project, since, until, summary, en)?,
        }
    } else {
        render(db, &kind, project, since, until, summary, en && kind != "client_report")?
    };
    db.execute("UPDATE work_outputs SET summary=?1, body=?2 WHERE id=?3", params![cut(summary.trim(), 300), body, id]).map_err(ie)?;
    Ok(())
}

pub fn output(db: &Connection, id: i64) -> Result<Value, String> {
    let mut r = store::rows(db, "SELECT * FROM work_outputs WHERE id=?1", [id]).map_err(ie)?.into_iter().next().ok_or("没有该交付物")?;
    let meta = r.get("meta").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
    r.insert("meta".into(), meta);
    Ok(Value::Object(r))
}

pub fn mark_delivered(db: &Connection, id: i64, via: &str) -> Result<(), String> {
    let n = db.execute("UPDATE work_outputs SET status='delivered', delivered_at=?1, delivered_via=?2 WHERE id=?3", params![now(), via, id]).map_err(ie)?;
    if n == 0 {
        return Err("没有该交付物".into());
    }
    Ok(())
}

// ---------------- 项目个人笔记（CLARITY-R2，接口） ----------------

pub const NOTE_STALE: &str = "该笔记已在别处修改";

/// 规则文件拆成段：顶格的列表项（`1.` / `-` 开头，连同它缩进的续行）各是一段，其余文字连成段；各段原样拼回去就是原文件。
/// ponytail: 不认代码块，代码块里顶格的 `- ` 也会被当成一项；规则文件里出现这种写法再处理
pub fn rule_parts(text: &str) -> Vec<(bool, String)> {
    let starts = |l: &str| {
        let d = l.trim_start_matches(|c: char| c.is_ascii_digit());
        (d.len() < l.len() && [". ", "、", ") ", "）"].iter().any(|m| d.starts_with(m))) || ["- ", "* ", "+ "].iter().any(|m| l.starts_with(m))
    };
    let (mut out, mut cur, mut item, mut pend) = (Vec::<(bool, String)>::new(), String::new(), false, String::new());
    let mut flush = |out: &mut Vec<(bool, String)>, item: bool, cur: &mut String| if !cur.is_empty() { out.push((item, std::mem::take(cur))) };
    for l in text.split_inclusive('\n') {
        let blank = l.trim().is_empty();
        if starts(l) {
            flush(&mut out, item, &mut cur);
            flush(&mut out, false, &mut pend);
            item = true;
            cur.push_str(l);
        } else if item && blank {
            pend.push_str(l);
        } else if item && l.starts_with([' ', '\t']) {
            cur.push_str(&std::mem::take(&mut pend));
            cur.push_str(l);
        } else {
            if item {
                flush(&mut out, true, &mut cur);
                item = false;
                cur = std::mem::take(&mut pend);
            }
            cur.push_str(l);
        }
    }
    flush(&mut out, item, &mut cur);
    flush(&mut out, false, &mut pend);
    out
}

/// 一项列表文字 → 一条规则的内容：去掉序号与加粗记号，续行用分号接上
fn rule_text(part: &str) -> String {
    part.lines().map(str::trim).filter(|l| !l.is_empty())
        .map(|l| {
            let d = l.trim_start_matches(|c: char| c.is_ascii_digit());
            let numbered = if d.len() < l.len() { [". ", "、", ") ", "）"].iter().find_map(|m| d.strip_prefix(m)) } else { None };
            numbered.or_else(|| ["- ", "* ", "+ "].iter().find_map(|m| l.strip_prefix(m))).unwrap_or(l).trim().replace("**", "")
        })
        .collect::<Vec<_>>().join("；")
}

/// 把规则文件里的一项收进项目规则，并从文件里删掉（只留一份）。expect 是界面上看到的那段原文，文件变过就不动
pub fn take_rule(db: &Connection, project: i64, path: &str, index: usize, expect: &str) -> Result<Value, String> {
    let p = std::path::Path::new(path);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let mine: bool = db.query_row("SELECT 1 FROM agent_projects WHERE project_id=?1 AND dir=?2", params![project, dir], |_| Ok(true)).optional().map_err(ie)?.unwrap_or(false);
    if !mine || !["CLAUDE.md", "AGENTS.md"].contains(&name) {
        return Err("这不是本项目的规则文件".into());
    }
    let text = std::fs::read_to_string(p).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut parts = rule_parts(&text);
    if !parts.get(index).is_some_and(|x| x.0 && x.1 == expect) {
        return Err("文件已变化，请刷新后重试".into());
    }
    // 先存规则，存成了才删文件里那段
    let saved = crate::bot_memory::save(db, &json!({ "content": rule_text(expect), "scope": "project", "project_id": format!("work:{project}"), "source": format!("rule_file:{name}"), "priority": 50 }), true)?;
    parts.remove(index);
    std::fs::write(p, parts.into_iter().map(|x| x.1).collect::<String>()).map_err(|e| format!("规则已收录，但文件修改失败：{e}"))?;
    Ok(saved)
}

#[test]
fn rule_parts_round_trip() {
    let t = "# 标题\n\n说明\n\n1. **甲。** 一\n2. 乙：\n   - 子一\n   - 子二\n\n   续\n3. 丙\n\n## 下一节\n- 丁\n尾\n";
    let p = rule_parts(t);
    assert_eq!(p.iter().map(|x| x.1.as_str()).collect::<String>(), t);
    assert_eq!(p.iter().filter(|x| x.0).count(), 4);
    assert_eq!(rule_text(&p.iter().find(|x| x.0).unwrap().1), "甲。 一");
    assert_eq!(rule_text("2. 乙：\n   - 子一\n   - 子二\n"), "乙：；子一；子二");
}

pub fn notes(db: &Connection, project: i64) -> Result<Value, String> {
    if store::count(db, "SELECT COUNT(*) FROM work_projects WHERE id=?1", [project]).map_err(ie)? == 0 {
        return Err("没有该项目".into());
    }
    let rows = store::rows(db, "SELECT id, body, created, updated FROM project_notes WHERE project_id=?1 AND deleted IS NULL ORDER BY updated DESC, id DESC", [project]).map_err(ie)?;
    Ok(json!({ "notes": rows }))
}

/// 新增 {project, body}；改 {id, body, at}；删 {id, delete, at}；撤销删除 {id, restore}。at = 读到时的 updated，对不上就 409，不覆盖别处的改动
pub fn save_note(db: &Connection, b: &Value) -> Result<Value, String> {
    let t = now();
    let body = b["body"].as_str().map(str::trim).unwrap_or("");
    let ok_body = || if body.is_empty() || body.chars().count() > 5000 { Err::<(), String>("笔记要 1~5000 字".into()) } else { Ok(()) };
    let Some(id) = b["id"].as_i64() else {
        let p = b["project"].as_i64().ok_or("缺少 project")?;
        if store::count(db, "SELECT COUNT(*) FROM work_projects WHERE id=?1", [p]).map_err(ie)? == 0 {
            return Err("没有该项目".into());
        }
        ok_body()?;
        db.execute("INSERT INTO project_notes(project_id, body, created, updated) VALUES (?1, ?2, ?3, ?3)", params![p, body, t]).map_err(ie)?;
        return Ok(json!({ "ok": true, "id": db.last_insert_rowid(), "updated": t }));
    };
    let cur: Option<(i64, Option<i64>)> = db.query_row("SELECT updated, deleted FROM project_notes WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(ie)?;
    let Some((updated, deleted)) = cur else { return Err("没有该笔记".into()) };
    if b["restore"] == true {
        db.execute("UPDATE project_notes SET deleted=NULL WHERE id=?1", [id]).map_err(ie)?;
        return Ok(json!({ "ok": true, "id": id, "updated": updated }));
    }
    if deleted.is_some() {
        return Err("没有该笔记".into());
    }
    if b["at"].as_i64() != Some(updated) {
        return Err(NOTE_STALE.into());
    }
    if b["delete"] == true {
        db.execute("UPDATE project_notes SET deleted=?2 WHERE id=?1", params![id, t]).map_err(ie)?;
        return Ok(json!({ "ok": true, "id": id, "updated": updated }));
    }
    ok_body()?;
    // 同一秒里连改两次：updated 至少往前走 1，别处拿着旧值的才能被识别出来
    let t = t.max(updated + 1);
    db.execute("UPDATE project_notes SET body=?2, updated=?3 WHERE id=?1", params![id, body, t]).map_err(ie)?;
    Ok(json!({ "ok": true, "id": id, "updated": t }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn item_checks_need_independent_receipts_and_carry_over() {
        use serde_json::json;
        use super::{check_state, new_checks};
        let mut c = json!({ "name": "德语校对", "receipts": [{ "result": "pass", "by": "self" }] });
        assert_eq!(check_state(&c), "unknown", "只有自检 = 未核实");
        c["receipts"].as_array_mut().unwrap().push(json!({ "result": "pass", "by": "independent" }));
        assert_eq!(check_state(&c), "pass");
        c["receipts"].as_array_mut().unwrap().push(json!({ "result": "fail", "by": "self" }));
        assert_eq!(check_state(&c), "fail", "最近一条不通过就是不通过");
        let prev = json!([{ "name": "需求验证", "state": "pass", "returned": false, "receipts": [1] }, { "name": "德语校对", "state": "fail", "returned": true, "receipts": [2] }]);
        let next = new_checks("- 需求验证\n- 德语校对\n\n试用路径", Some(&prev));
        assert_eq!(next.as_array().unwrap().len(), 3);
        assert_eq!(next[0]["carried"], true, "没退回的沿用");
        assert_eq!(next[1]["state"], "unknown", "退回的重核");
        assert_eq!(next[2]["name"], "试用路径");
    }
    #[test]
    fn agent_registers_and_moves_items_forward_only() {
        let (_d, app) = super::tests::app("agent-item");
        let db = app.db();
        let p5 = super::save_project(&db, &serde_json::json!({ "name": "项目" })).unwrap();
        let v = super::agent_item(&db, &serde_json::json!({ "project_id": p5, "title": "找词" }), "Claude Code").unwrap();
        assert_eq!(v["status"], "raised");
        let id = v["id"].as_i64().unwrap();
        assert_eq!(super::agent_item(&db, &serde_json::json!({ "id": id, "status": "doing", "note": "开始找词" }), "Claude Code").unwrap()["status"], "doing");
        assert!(super::agent_item(&db, &serde_json::json!({ "id": id, "status": "raised" }), "Claude Code").is_err());
        assert!(super::agent_item(&db, &serde_json::json!({ "id": id, "status": "accepted" }), "Claude Code").is_err());
        // AI 做完的进「本周完成」，不算在等谁验收；挑哪些列入和正文是同一份
        super::agent_item(&db, &serde_json::json!({ "id": id, "status": "delivered", "note": "找到 20 个词" }), "Claude Code").unwrap();
        let (t, week) = (super::now(), 7 * 86400);
        let d = super::mine_data(&db, t - week, t + 10).unwrap();
        assert_eq!((d["delivered"].as_array().unwrap().len(), d["waiting"].as_array().unwrap().len(), d["projects"][0]["open"].as_i64()), (1, 0, Some(0)), "{d}");
        let w = super::weekly_text(&db, p5, t - week, t + 10, "", false).unwrap();
        assert!(w.contains("本周完成（1）\n· 找词 ") && !w.contains("进行中"), "{w}");
        db.execute("UPDATE work_items SET asker='王总' WHERE id=?1", [id]).unwrap();
        assert_eq!(super::mine_data(&db, t - week, t + 10).unwrap()["waiting"].as_array().unwrap().len(), 1, "客户提的，做完还要等他点头");
        assert!(super::weekly_text(&db, p5, t + 20, t + 30, "", false).unwrap().contains("· 找词：已完成，等王总验收"));
        assert_eq!(db.query_row("SELECT quote FROM work_events WHERE item_id=?1 AND kind='ai_start'", [id], |r| r.get::<_, String>(0)).unwrap(), "Claude Code：开始找词");
        assert_eq!(db.query_row("SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND by='human'", [id], |r| r.get::<_, i64>(0)).unwrap(), 0, "登记、开始、做完都是 AI 记的");
    }
    use super::*;
    use std::sync::Arc;

    /// 笔记：新增 / 改 / 过期的改被拒 / 删除可撤销 / 空的不存 / 删项目一起删（TC-WK-NOTE）
    #[test]
    fn project_notes_flow() {
        let (_d, app) = app("notes");
        let db = app.db();
        let p = save_project(&db, &json!({ "name": "笔记项目" })).unwrap();
        assert!(save_note(&db, &json!({ "project": p, "body": "  " })).is_err(), "空的不存");
        assert!(save_note(&db, &json!({ "project": 999, "body": "x" })).unwrap_err().starts_with("没有该"));
        let n = save_note(&db, &json!({ "project": p, "body": "  跟客户说好周五前给样片  " })).unwrap();
        let (id, at) = (n["id"].as_i64().unwrap(), n["updated"].as_i64().unwrap());
        assert_eq!(notes(&db, p).unwrap()["notes"][0]["body"], "跟客户说好周五前给样片");
        let e = save_note(&db, &json!({ "id": id, "body": "改了", "at": at })).unwrap();
        assert_eq!(save_note(&db, &json!({ "id": id, "body": "另一处", "at": at })).unwrap_err(), NOTE_STALE, "拿旧版本改的不覆盖");
        let at2 = e["updated"].as_i64().unwrap();
        save_note(&db, &json!({ "id": id, "delete": true, "at": at2 })).unwrap();
        assert_eq!(notes(&db, p).unwrap()["notes"].as_array().unwrap().len(), 0);
        save_note(&db, &json!({ "id": id, "restore": true })).unwrap();
        assert_eq!(notes(&db, p).unwrap()["notes"][0]["body"], "改了");
        save_project(&db, &json!({ "id": p, "delete": true })).unwrap();
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM project_notes", []).unwrap(), 0, "删项目一起删");
    }

    fn app(tag: &str) -> (store::TempDir, Shared) {
        let dir = std::env::temp_dir().join(format!("nuttle-work-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (store::TempDir(dir.clone()), Arc::new(store::open(dir).unwrap()))
    }

    fn msg(db: &Connection, chat: &str, from: &str, me: bool, text: &str, ts: i64) {
        crate::wechat_local::ingest_msgs(db, chat, "群", &[json!({ "ts": ts, "from": from, "text": text, "type": "文本", "self": me })]).unwrap();
    }

    fn on(db: &Connection, chat: &str) {
        set_convo(db, &json!({ "platform": PLATFORM, "chat_id": chat, "enabled": true, "days": 0, "name": "群" }), true).unwrap();
    }

    /// 核对里逐条点「确实」（AI 判的上线 / 验收先进核对）
    fn confirm_all(db: &Connection) {
        for r in store::rows(db, "SELECT id, item_id FROM work_events WHERE by='ai' AND applied=0", []).unwrap() {
            edit_item(db, &json!({ "id": r["item_id"], "confirm": r["id"] })).unwrap();
        }
    }

    /// 看板列内拖动只改 rank：不改 updated、不标 by=human、AI 的判断照旧待核对
    #[test]
    fn rank_only_moves_position() {
        let (_rm, a) = app("rk");
        let db = a.db();
        db.execute("INSERT INTO work_items (platform, chat_id, kind, title, status, by, created, updated) VALUES ('p','c','need','x','raised','ai',1,1)", []).unwrap();
        let id = db.last_insert_rowid();
        edit_item(&db, &json!({ "id": id, "rank": 2.5 })).unwrap();
        let r: (Option<f64>, String, i64) = db.query_row("SELECT rank, by, updated FROM work_items WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(r, (Some(2.5), "ai".into(), 1));
        edit_item(&db, &json!({ "id": id, "rank": null })).unwrap();
        assert_eq!(db.query_row("SELECT rank FROM work_items WHERE id=?1", [id], |r| r.get::<_, Option<f64>>(0)).unwrap(), None);
    }

    /// TC-WK-59a：AI 判的上线不改状态、进核对；确认后生效且日子是原话那天；人动过就不再列；登记带来源、挂项目的会话
    #[test]
    fn ai_shipped_goes_to_check() {
        let (_rm, a) = app("ck");
        let db = a.db();
        on(&db, "g");
        msg(&db, "g", "王某", false, "能不能加个导出 Excel", 100);
        msg(&db, "g", "王某", false, "我刷新了 还是这样", 200);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let r: Vec<&Msg> = ms.iter().collect();
        apply(&db, PLATFORM, "g", &json!({ "ops": [{ "op": "new", "kind": "need", "title": "导出 Excel", "asker": "王某", "cat": "新增", "quotes": [{ "n": 1, "quote": "加个导出 Excel" }] }], "roles": { "王某": "client" } }), &r).unwrap();
        let id = items_where(&db, "1=1", [], 0).unwrap()[0]["id"].as_i64().unwrap();
        let up = |s: &str| json!({ "ops": [{ "op": "update", "target": id, "status": s, "quotes": [{ "n": 2, "quote": "还是这样" }] }] });
        // 依据就是提需求那句 → 不记、不进核对
        apply(&db, PLATFORM, "g", &json!({ "ops": [{ "op": "update", "target": id, "status": "delivered", "quotes": [{ "n": 1, "quote": "加个导出 Excel" }] }] }), &r).unwrap();
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND by='ai' AND applied=0", [id]).unwrap(), 0, "没有新依据不记");
        apply(&db, PLATFORM, "g", &up("delivered"), &r).unwrap();
        let it = &items_where(&db, "id=?1", [id], 10).unwrap()[0];
        assert_eq!((it["status"].as_str(), it["cat"].as_str()), (Some("raised"), Some("新增")), "AI 判的上线不改状态：{it}");
        assert_eq!(home(&db)["suggest"][0]["to_status"], "delivered", "进核对");
        let eid = store::count(&db, "SELECT id FROM work_events WHERE by='ai' AND applied=0", []).unwrap();
        edit_item(&db, &json!({ "id": id, "confirm": eid })).unwrap();
        let ts: i64 = db.query_row("SELECT msg_ts FROM work_events WHERE id=?1 AND applied=1", [eid], |r| r.get(0)).unwrap();
        assert_eq!((items_where(&db, "id=?1", [id], 0).unwrap()[0]["status"].as_str(), ts), (Some("delivered"), 200), "确认后生效，日子是原话那天");
        assert!(edit_item(&db, &json!({ "id": id, "confirm": eid })).is_err(), "处理过的不能再确认");
        apply(&db, PLATFORM, "g", &up("accepted"), &r).unwrap();
        assert_eq!(home(&db)["suggest"].as_array().unwrap().len(), 1);
        edit_item(&db, &json!({ "id": id })).unwrap();
        assert!(home(&db)["suggest"].as_array().unwrap().is_empty(), "点「还没好」= 人动过，判断记成看过");
        let pid = save_project(&db, &json!({ "name": "P" })).unwrap();
        save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        assert!(register(&db, &json!({ "project_id": pid, "title": " " })).is_err() && register(&db, &json!({ "project_id": pid, "title": "x", "via": "微信" })).is_err());
        let nid = register(&db, &json!({ "project_id": pid, "title": "按标注调整分类", "via": "电话", "due": "2026-11-20" })).unwrap();
        assert_eq!(register(&db, &json!({ "project_id": pid, "title": "按标注调整分类" })).unwrap(), nid, "连着登记两次还是那一条");
        let it = &items_where(&db, "id=?1", [nid], 5).unwrap()[0];
        assert_eq!((it["via"].as_str(), it["chat_id"].as_str(), it["status"].as_str(), it["by"].as_str(), it["project_id"].as_i64()), (Some("电话"), Some("g"), Some("raised"), Some("human"), Some(pid)), "{it}");
        assert!(edit_item(&db, &json!({ "id": nid, "cat": "改名" })).is_err());
        edit_item(&db, &json!({ "id": nid, "cat": "调整", "note": "电话里又加了一条" })).unwrap();
        let it = &items_where(&db, "id=?1", [nid], 5).unwrap()[0];
        assert!(it["cat"] == "调整" && it["events"][0]["kind"] == "note" && it["events"][0]["quote"] == "电话里又加了一条", "{it}");
    }

    /// TC-WK-01
    #[test]
    fn convo_switch_and_guards() {
        let (_rm, a) = app("sw");
        let db = a.db();
        assert!(set_convo(&db, &json!({ "platform": "feishu", "chat_id": "x", "enabled": true }), true).is_err(), "第一期只接微信本机");
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "enabled": true }), false).unwrap_err().contains("模型"), "没配模型不能开");
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "enabled": true, "days": 7 }), true).is_err(), "days 只能 30 / 0");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "enabled": true }), true).unwrap();
        let cv = convo(&db, PLATFORM, "g").unwrap().unwrap();
        assert!(cv["enabled"] == true && cv["cursor"].as_i64().unwrap() > now() - 31 * 86400, "默认读最近 30 天：{cv}");
        assert_eq!(tracked(&db), vec!["g".to_string()]);
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "roles": { "王某": "boss" } }), true).is_err());
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "roles": { "王某": "client" } }), true).unwrap();
        assert_eq!(convo(&db, PLATFORM, "g").unwrap().unwrap()["roles"]["王某"]["by"], "human");
        db.execute("INSERT INTO work_items (platform, chat_id, kind, title, status, created, updated) VALUES (?1,'g','todo','发方案','open',1,1)", [PLATFORM]).unwrap();
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "enabled": false }), true).unwrap();
        assert!(tracked(&db).is_empty() && store::count(&db, "SELECT COUNT(*) FROM work_items", []).unwrap() == 1, "关掉保留事项");
        drop(db);
        assert!(spawn(&a, PLATFORM, "g", false).unwrap_err().contains("参与"), "没设参与的会话不整理、不发请求");
    }

    /// TC-WK-03
    /// 一个在做绑两个群：另一个群已记下的同名事项不再新建；另一个群里的进展能更新到那一条
    #[test]
    fn project_scope_dedups_across_chats() {
        let (_rm, a) = app("xs");
        let db = a.db();
        on(&db, "g1");
        on(&db, "g2");
        msg(&db, "g1", "王某", false, "大家自习航海手册第一课", 100);
        msg(&db, "g2", "王某", false, "大家自习航海手册第一课", 110);
        msg(&db, "g2", "我", true, "第一课看完了", 200);
        let pid = save_project(&db, &json!({ "name": "航海" })).unwrap();
        for g in ["g1", "g2"] {
            save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": g } })).unwrap();
        }
        let new = json!({ "ops": [{ "op": "new", "kind": "todo", "title": "自习航海手册第一课", "owner": "我", "quotes": [{ "n": 1, "quote": "自习航海手册第一课" }] }], "roles": { "王某": "colleague" } });
        let m1 = messages(&db, PLATFORM, "g1", 0).unwrap();
        assert_eq!(apply(&db, PLATFORM, "g1", &new, &m1.iter().collect::<Vec<_>>()).unwrap().0, 1);
        let m2 = messages(&db, PLATFORM, "g2", 0).unwrap();
        let r2: Vec<&Msg> = m2.iter().collect();
        assert_eq!(apply(&db, PLATFORM, "g2", &new, &r2).unwrap(), (0, 0, 1), "同一个在做里另一个群记过的不再新建");
        let id = items_where(&db, "1=1", [], 0).unwrap()[0]["id"].as_i64().unwrap();
        assert!(context(&db, PLATFORM, "g2", false).unwrap().contains(&format!("#{id} ")), "另一个群的事项也给模型看");
        let up = json!({ "ops": [{ "op": "update", "target": id, "status": "done", "quotes": [{ "n": 2, "quote": "第一课看完了" }] }] });
        assert_eq!(apply(&db, PLATFORM, "g2", &up, &r2).unwrap().1, 1, "另一个群里的进展更新到同一条");
    }

    #[test]
    fn apply_ops() {
        let (_rm, a) = app("ap");
        let db = a.db();
        on(&db, "g");
        msg(&db, "g", "王某", false, "能不能加个导出 Excel？", 100);
        msg(&db, "g", "我", true, "可以，下周三前给你", 110);
        msg(&db, "g", "王某", false, "收到，导出能用了，可以", 200);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let r: Vec<&Msg> = ms.iter().collect();
        let pid = save_project(&db, &json!({ "name": "某客户 FDE" })).unwrap();
        save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        let out = json!({ "ops": [
            { "op": "new", "kind": "need", "title": "导出 Excel", "asker": "王某", "owner": "我", "quotes": [{ "n": 1, "quote": "加个导出 Excel" }] },
            { "op": "new", "kind": "todo", "title": "编的", "quotes": [{ "n": 1, "quote": "原文没有这句" }] },
            { "op": "new", "kind": "meeting", "title": "类型不对", "quotes": [{ "n": 1, "quote": "导出" }] },
            { "op": "new", "kind": "need", "title": "导出  excel", "quotes": [{ "n": 1, "quote": "导出" }] },
        ], "roles": { "王某": "client" } });
        assert_eq!(apply(&db, PLATFORM, "g", &out, &r).unwrap(), (1, 0, 3));
        let it = items_where(&db, "1=1", [], 5).unwrap();
        assert_eq!((it[0]["status"].as_str(), it[0]["owner"].as_str(), it[0]["project_id"].as_i64()), (Some("raised"), Some("我"), Some(pid)), "只挂了一件在做就归它");
        let id = it[0]["id"].as_i64().unwrap();
        assert_eq!(convo(&db, PLATFORM, "g").unwrap().unwrap()["roles"]["王某"]["role"], "client");
        // AI 推进状态；状态不属于该类型的不改
        let up = |s: &str, n: u64, q: &str| json!({ "ops": [{ "op": "update", "target": id, "status": s, "quotes": [{ "n": n, "quote": q }] }] });
        assert_eq!(apply(&db, PLATFORM, "g", &up("done", 3, "导出能用了"), &r).unwrap(), (0, 0, 0), "need 没有 done");
        assert_eq!(apply(&db, PLATFORM, "g", &up("accepted", 3, "导出能用了"), &r).unwrap(), (0, 1, 0));
        // 人改过的：AI 只留痕
        edit_item(&db, &json!({ "id": id, "status": "delivered" })).unwrap();
        assert_eq!(apply(&db, PLATFORM, "g", &up("accepted", 3, "可以"), &r).unwrap(), (0, 1, 0));
        let it = &items_where(&db, "id=?1", [id], 10).unwrap()[0];
        assert_eq!((it["status"].as_str(), it["by"].as_str()), (Some("delivered"), Some("human")));
        assert!(it["events"].as_array().unwrap().iter().any(|e| e["by"] == "ai" && e["applied"] == 0 && e["to_status"] == "accepted"), "AI 想改但人改过，只留痕：{it}");
        assert!(edit_item(&db, &json!({ "id": id, "status": "open" })).is_err());
        // 划掉的不再提
        edit_item(&db, &json!({ "id": id, "dismissed": true })).unwrap();
        let again = json!({ "ops": [{ "op": "new", "kind": "need", "title": "导出 Excel", "quotes": [{ "n": 1, "quote": "导出 Excel" }] }] });
        assert_eq!(apply(&db, PLATFORM, "g", &again, &r).unwrap(), (0, 0, 1));
    }

    /// TC-WK-05
    #[test]
    fn projects_and_progress() {
        let (_rm, a) = app("pj");
        let db = a.db();
        assert!(save_project(&db, &json!({ "name": "" })).is_err());
        let pid = save_project(&db, &json!({ "name": "项目", "goal": "上线" })).unwrap();
        assert!(save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap_err().contains("参与"));
        on(&db, "g");
        for (k, s, o) in [("need", "accepted", ""), ("need", "delivered", ""), ("need", "doing", "我"), ("need", "dropped", ""), ("block", "open", "对方 IT"), ("todo", "open", "我")] {
            db.execute("INSERT INTO work_items (platform, chat_id, kind, title, status, owner, created, updated) VALUES (?1,'g',?2,?3,?4,?5,1,1)", params![PLATFORM, k, format!("{k}{s}"), s, o]).unwrap();
        }
        save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        let p = &projects(&db).unwrap()[0];
        assert_eq!(p["progress"], json!({ "need": 3, "accepted": 1, "delivered": 1, "doing": 1, "raised": 0, "blocked": 1, "mine": 2 }), "挂上后未归的事项归过去；不做了不进分母");
        save_project(&db, &json!({ "id": pid, "status": "done" })).unwrap();
        assert!(attached(&db, PLATFORM, "g").unwrap().is_empty(), "做完的不再挂");
        save_project(&db, &json!({ "id": pid, "status": "active", "remove_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        assert!(projects(&db).unwrap()[0]["convos"].as_array().unwrap().is_empty());
    }

    /// TC-WK-06 / TC-WK-07
    #[test]
    fn delivery_report_keeps_reviewed_snapshot() {
        let (_rm, a) = app("delivery");
        let db = a.db();
        let pid = save_project(&db,&json!({"name":"project"})).unwrap();
        let item = register(&db,&json!({"project_id":pid,"kind":"need","title":"release"})).unwrap();
        let act = |op:&str,v:i64,c:&str| delivery(&db,&json!({"id":item,"project_id":pid,"version":v,"delivery":op,
            "body":format!("snapshot {}",v+1),"reviewer":"Lin","comment":c}));
        act("submit",0,"").unwrap();
        assert!(act("return",1,"").is_err());
        assert!(edit_item(&db,&json!({"id":item,"status":"accepted"})).is_err());
        act("return",1,"fix").unwrap();
        act("submit",1,"").unwrap();
        assert!(act("accept",1,"").is_err());
        act("accept",2,"ok").unwrap();
        assert!(act("accept",2,"").is_err());
        let rows = act("submit",2,"").unwrap();
        assert_eq!(rows["versions"][1]["body"],"snapshot 2");
        assert_eq!(rows["versions"][2]["comment"],"fix");
        let text = weekly_text(&db,pid,0,now()+10,"",false).unwrap();
        assert!(text.contains("V2") && text.contains("Lin") && !text.contains("V3"),"{text}");
        // 有验收条件：逐项未核实时不能整体验收；不点名退回 = 只退没通过的
        let it2 = register(&db,&json!({"project_id":pid,"kind":"need","title":"page","criteria":"- 中文校对\n- 德语校对"})).unwrap();
        let act2 = |op:&str,v:i64,c:&str| delivery(&db,&json!({"id":it2,"project_id":pid,"version":v,"delivery":op,"body":"b","reviewer":"Lin","comment":c}));
        act2("submit",0,"").unwrap();
        assert!(act2("accept",1,"ok").unwrap_err().contains("2 项"));
        let r = act2("return",1,"fix").unwrap();
        assert_eq!(r["versions"][0]["checks"][0]["returned"], true, "未核实的也退回");
    }

    #[test]
    fn weekly_selection_is_versioned_and_bound_to_project_and_dates() {
        let (_rm, app) = app("weekly_selection");
        let db = app.db();
        let project = save_project(&db,&json!({"name":"test"})).unwrap();
        let other = save_project(&db,&json!({"name":"elsewhere"})).unwrap();
        let (since, until) = last_week(now());
        let deliver = |title: &str, pid: i64, at: i64| {
            let id = register(&db,&json!({"project_id":pid,"kind":"need","title":title})).unwrap();
            db.execute("INSERT INTO work_deliveries(item_id,version,body,submitted_at,requirement,decision,reviewer,reviewed_at)
                VALUES (?1,1,'private',?2,'','accepted','test',?2)",params![id,at]).unwrap();
            id
        };
        let keep = deliver("included", project, since);
        let omit = deliver("excluded", project, until-1);
        let foreign = deliver("elsewhere", other, since);
        let future = deliver("following", project, until);
        let plain = register(&db,&json!({"project_id":project,"kind":"need","title":"finished"})).unwrap();
        db.execute("UPDATE work_items SET status='delivered' WHERE id=?1",[plain]).unwrap();
        db.execute("INSERT INTO work_events(item_id,from_status,to_status,by,msg_ts,created) VALUES (?1,'doing','delivered','agent',?2,?2)",params![plain,since+60]).unwrap();
        let choices = weekly_choices(&db, project, since, until).unwrap();
        assert_eq!(choices.as_array().unwrap().len(), 3);
        assert!(choices.as_array().unwrap().iter().any(|c| c["item_id"]==plain && c["version"]==0));
        assert_eq!(choices[0]["item_id"], omit);
        assert!(!choices.to_string().contains("private"));
        assert!(weekly_choices(&db, project, since+1, until).is_err());
        let render = |picks: &[(i64,i64)]| weekly_scoped(&db, project, since, until, "", false, Some(picks));
        for invalid in [vec![(foreign,1)],vec![(future,1)],vec![(keep,2)],vec![(keep,1),(keep,1)]] {
            assert!(render(&invalid).is_err());
        }
        let report = render(&[(keep,1)]).unwrap();
        assert!(report.contains("included") && !report.contains("excluded") && !report.contains("finished") && !report.contains("private"));
        assert!(render(&[(plain,0)]).unwrap().contains("本周完成（1）\n· finished "));
        assert!(!render(&[]).unwrap().contains("included"));
        db.execute("INSERT INTO work_outputs(project_id,kind,since,until,body,meta,created) VALUES (?1,'weekly',?2,?3,?4,?5,?2)",
            params![project,since,until,report,json!({"weekly_selection":[[keep,1]]}).to_string()]).unwrap();
        let id = db.last_insert_rowid();
        db.execute("UPDATE work_items SET title='changed', dismissed=1 WHERE id=?1",[keep]).unwrap();
        assert!(render(&[(keep,1)]).is_err());
        resummarize(&db,id,"new summary").unwrap();
        resummarize(&db,id,"updated").unwrap();
        let text = output(&db,id).unwrap()["body"].as_str().unwrap().to_string();
        assert!(text.contains("included") && text.contains("updated") && !text.contains("changed") && !text.contains("new summary"));
    }

    #[test]
    fn weekly_and_client_report() {
        let (_rm, a) = app("rp");
        let db = a.db();
        let (since, until) = last_week(now());
        on(&db, "g");
        on(&db, "inner");
        msg(&db, "g", "王某", false, "导出能用了，可以", since + 3600);
        msg(&db, "inner", "李某", false, "内部消息：报价压一压", since + 3600);
        let pid = save_project(&db, &json!({ "name": "某客户 FDE" })).unwrap();
        for c in ["g", "inner"] {
            save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": c } })).unwrap();
        }
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "roles": { "王某": "client" } }), true).unwrap();
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let mi = messages(&db, PLATFORM, "inner", 0).unwrap();
        apply(&db, PLATFORM, "g", &json!({ "ops": [{ "op": "new", "kind": "need", "title": "导出 Excel", "status": "accepted", "quotes": [{ "n": 1, "quote": "导出能用了" }] }] }), &ms.iter().collect::<Vec<_>>()).unwrap();
        apply(&db, PLATFORM, "inner", &json!({ "ops": [{ "op": "new", "kind": "need", "title": "内部压价", "quotes": [{ "n": 1, "quote": "报价压一压" }] }] }), &mi.iter().collect::<Vec<_>>()).unwrap();
        // 本周交付的不再重复列进「进行中」；过了截止日期的待办标逾期
        msg(&db, "g", "我", true, "导出 PDF 已经交付了，明天发你文档", since + 7200);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        apply(&db, PLATFORM, "g", &json!({ "ops": [
            { "op": "new", "kind": "need", "title": "导出 PDF", "status": "delivered", "quotes": [{ "n": 2, "quote": "导出 PDF 已经交付了" }] },
            { "op": "new", "kind": "todo", "title": "发文档", "owner": "我", "due": "2020-01-01", "quotes": [{ "n": 2, "quote": "明天发你文档" }] }] }), &ms.iter().collect::<Vec<_>>()).unwrap();
        confirm_all(&db);
        let w = weekly_text(&db, pid, since, until, "导出已验收", false).unwrap();
        assert!(w.starts_with("【某客户 FDE】周报") && w.contains("本周完成（2）") && w.contains("· 导出 Excel：已验收") && w.contains("一句话：导出已验收"), "{w}");
        assert!(w.contains("· 导出 PDF ") && !w.contains("导出 PDF：已完成，等") && w.contains("发文档（已逾期，原定 2020-01-01）"), "{w}");
        assert!(!w.contains("导出能用了") && !w.contains("报价压一压"), "周报不带原话：{w}");
        // 做完以后再补一句说明：不算又完成一次，不进下一周的「本周完成」
        db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, kind, quote, msg_ts, created) SELECT id,status,status,'human','note','补一句',?1,?1 FROM work_items WHERE title='导出 PDF'", [until + 60]).unwrap();
        let next = week_done(&db, &json!({ "id": db.query_row("SELECT id FROM work_items WHERE title='导出 PDF'", [], |r| r.get::<_, i64>(0)).unwrap(), "title": "导出 PDF", "status": "delivered" }), until, until + 7 * 86400, false).unwrap();
        assert!(next.is_none(), "{next:?}");
        let h = client_report(&db, pid, 0, now() + 1, "").unwrap();
        assert!(h.contains("导出 Excel") && h.contains("王某") && h.contains("「导出能用了」"), "客户自己的确认原话作验收依据");
        assert!(!h.contains("内部压价") && !h.contains("报价压一压"), "内部会话的事项与原话不出现");
        let page = project_page(&db, pid).unwrap();
        assert_eq!((&page["convos"][0]["clients"], &page["convos"][1]["clients"]), (&json!(["王某"]), &json!([])), "标成客户的才算客户");
    }

    /// TC-WK-04：对着假的 OpenAI 兼容服务整理一次；第二次只看新进来的；失败不推进
    #[tokio::test(flavor = "multi_thread")]
    async fn update_against_stub_model() {
        use axum::{routing::post as route_post, Json, Router};
        let (_rm, a) = app("up");
        {
            let db = a.db();
            on(&db, "g");
            msg(&db, "g", "王某", false, "能不能加个导出 Excel？", 100);
            msg(&db, "g", "王某", false, "[图片]", 101);
        }
        let srv = Router::new().route("/v1/chat/completions", route_post(|Json(b): Json<Value>| async move {
            let user = b["messages"][1]["content"].as_str().unwrap_or("").to_string();
            assert!(!user.contains("[图片]"), "占位消息不交出去");
            let content = if user.contains("坏掉") {
                "不是 JSON".to_string()
            } else if user.contains("导出能用了") {
                assert!(user.contains("## 上文") && user.contains("能不能加个导出"), "带上文：{user}");
                json!({ "ops": [{ "op": "update", "target": 1, "status": "accepted", "quotes": [{ "n": 2, "quote": "导出能用了" }] }] }).to_string()
            } else {
                json!({ "ops": [{ "op": "new", "kind": "need", "title": "导出 Excel", "quotes": [{ "n": 1, "quote": "导出 Excel" }] }] }).to_string()
            };
            Json(json!({ "choices": [{ "message": { "content": content } }] }))
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let cfg = crate::llm::Cfg { base_url: format!("http://localhost:{port}/v1"), model: "main".into(), model_fast: "fast".into(), key: String::new() };
        let r = update(&a.db, PLATFORM, "g", &cfg, false).await.unwrap();
        assert_eq!((r["msgs"].as_u64(), r["new"].as_u64()), (Some(1), Some(1)), "{r}");
        assert_eq!(pending(&a.db(), PLATFORM, "g"), 0, "占位那条不交出去，cursor 也越过它");
        msg(&a.db(), "g", "王某", false, "收到，导出能用了，可以", 300);
        let r = update(&a.db, PLATFORM, "g", &cfg, false).await.unwrap();
        assert_eq!((r["msgs"].as_u64(), r["changed"].as_u64()), (Some(1), Some(1)), "只看新进来的：{r}");
        // AI 判的验收先进核对：状态不动，留一条待核对的经过
        let it = &items_where(&a.db(), "id=1", [], 1).unwrap()[0];
        assert!(it["status"] == "raised" && it["events"][0]["to_status"] == "accepted" && it["events"][0]["applied"] == 0, "{it}");
        msg(&a.db(), "g", "王某", false, "坏掉的一批", 400);
        assert!(update(&a.db, PLATFORM, "g", &cfg, false).await.is_err());
        let cv = convo(&a.db(), PLATFORM, "g").unwrap().unwrap();
        assert!(cv["cursor"] == 300 && cv["last_error"].as_str().is_some_and(|e| e.contains("JSON")), "失败不推进、记原因：{cv}");
    }

    /// TC-WK-11：挂知识分类、从知识页出稿（素材只含当前且没驳回的方案、used 只认给过的编号、抄原话片段查得出）、删除在做
    #[tokio::test(flavor = "multi_thread")]
    async fn create_from_knowledge() {
        use axum::{routing::post as route_post, Json, Router};
        let (_rm, a) = app("cr");
        let quote = "每公斤体重每天吃 1.6 克蛋白质就够了，再多身体也用不上";
        let (pid, keep) = {
            let db = a.db();
            assert!(save_project(&db, &json!({ "name": "增肌内容" })).is_ok());
            let pid = projects(&db).unwrap()[0]["id"].as_i64().unwrap();
            assert!(save_project(&db, &json!({ "id": pid, "add_topic": 999 })).unwrap_err().starts_with("没有该"), "分类不存在 404");
            let tid = crate::kb::save_topic(&db, &json!({ "name": "增肌", "need": "普通人练出肌肉" })).unwrap();
            let claim = |title: &str, verdict: Option<&str>| {
                db.execute(
                    "INSERT INTO kb_claims (topic_id, title, valid_from, evidence, verdict, created, updated) VALUES (?1,?2,1,?3,?4,1,1)",
                    params![tid, title, json!([{ "quote": quote }]).to_string(), verdict],
                )
                .unwrap();
                db.last_insert_rowid()
            };
            let keep = claim("蛋白质每公斤 1.6 克", Some("adopt"));
            claim("被驳回的说法", Some("reject"));
            save_project(&db, &json!({ "id": pid, "add_topic": tid })).unwrap();
            assert_eq!(project_page(&db, pid).unwrap()["topics"][0]["current"], 1, "驳回的不算");
            store::set_setting(&db, "llm_model", "main").unwrap();
            (pid, keep)
        };
        let srv = Router::new().route("/v1/chat/completions", route_post(move |Json(b): Json<Value>| async move {
            let (sys, user) = (b["messages"][0]["content"].as_str().unwrap_or("").to_string(), b["messages"][1]["content"].as_str().unwrap_or("").to_string());
            assert!(sys.contains("口播稿") && sys.contains("面向新手"), "格式与要求进了任务书");
            assert!(user.contains("蛋白质每公斤 1.6 克") && user.contains("用户已采纳") && !user.contains("被驳回"), "{user}");
            let body = "【看镜头】很多人以为蛋白质越多越好。每公斤体重每天吃 1.6 克蛋白质就够了，再多身体也用不上。【你的经历：……】";
            Json(json!({ "choices": [{ "message": { "content": json!({ "title": "蛋白质别吃过头", "body": body, "used": [keep, 12345] }).to_string() } }] }))
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        store::set_setting(&a.db(), "llm_base_url", &format!("http://localhost:{port}/v1")).unwrap();
        assert!(make_output(&a, pid, "script", None, None, &"长".repeat(201)).await.is_err(), "要求不超过 200 字");
        let o = make_output(&a, pid, "script", None, None, "面向新手").await.unwrap();
        assert!(o["body"].as_str().unwrap().starts_with("蛋白质别吃过头\n\n"), "{o}");
        assert_eq!(o["meta"]["used"], json!([{ "id": keep, "title": "蛋白质每公斤 1.6 克", "topic": "增肌" }]), "只认给过的编号");
        assert_eq!(o["meta"]["copied"].as_array().unwrap().len(), 1, "照抄原话被查出：{o}");
        let id = o["id"].as_i64().unwrap();
        assert!(resummarize(&a.db(), id, "x").is_err(), "出稿没有总结可改");
        assert_eq!(output(&a.db(), id).unwrap()["meta"]["brief"], "面向新手");
        assert_eq!(project_page(&a.db(), pid).unwrap()["outputs"][0]["title"], "蛋白质别吃过头", "以往交付物用正文第一行作标题");
        // 删除：交付物删掉，事项留下
        let db = a.db();
        on(&db, "g");
        db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, status, created, updated) VALUES (?1,'wechat-local','g','todo','留下','open',1,1)", [pid]).unwrap();
        save_project(&db, &json!({ "id": pid, "remove_topic": 1, "delete": true })).unwrap();
        assert!(projects(&db).unwrap().is_empty() && output(&db, id).is_err());
        assert_eq!(loose(&db).unwrap().len(), 1, "事项变成还没归的");
        assert!(copied("完全不一样的一句话", &[quote.to_string()]).is_empty());
    }

    /// TC-WK-13 / TC-WK-14：首页逾期与草稿、我的周报只含我的并按在做分组、阶段总结不带原话、给你的 AI 的只读视图
    #[test]
    fn summaries_and_home() {
        let (_rm, a) = app("sm");
        let db = a.db();
        let (since, until) = last_week(now());
        on(&db, "g");
        msg(&db, "g", "王某", false, "导出能用了，可以", since + 3600);
        msg(&db, "g", "我", true, "我明天发你部署文档", since + 7200);
        let pid = save_project(&db, &json!({ "name": "某客户 FDE", "goal": "上线" })).unwrap();
        save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        apply(&db, PLATFORM, "g", &json!({ "ops": [
            { "op": "new", "kind": "need", "title": "导出 Excel", "owner": "我", "status": "accepted", "quotes": [{ "n": 1, "quote": "导出能用了" }] },
            { "op": "new", "kind": "todo", "title": "发部署文档", "owner": "我", "due": "2020-01-01", "quotes": [{ "n": 2, "quote": "发你部署文档" }] },
            { "op": "new", "kind": "todo", "title": "王某的事", "owner": "王某", "quotes": [{ "n": 1, "quote": "可以" }] },
            { "op": "new", "kind": "decision", "title": "就用方案 B", "quotes": [{ "n": 1, "quote": "可以" }] }], "roles": { "王某": "client" } }), &ms.iter().collect::<Vec<_>>()).unwrap();
        confirm_all(&db);
        db.execute("INSERT INTO work_outputs (project_id, kind, since, until, created) VALUES (?1,'weekly',?2,?3,1)", params![pid, since, until]).unwrap();
        let h = home(&db);
        assert_eq!((h["overdue"][0]["title"].as_str(), h["overdue"][0]["project"].as_str(), h["drafts"][0]["name"].as_str()), (Some("发部署文档"), Some("某客户 FDE"), Some("某客户 FDE")), "{h}");
        let d = mine_data(&db, since, until).unwrap();
        assert_eq!((d["accepted"].as_array().unwrap().len(), d["todo"][0]["late"].as_bool()), (1, Some(true)), "{d}");
        let m = mine_text_from(&d, "", false);
        assert!(m.starts_with("【我的周报】") && m.lines().next().unwrap().contains("（未完事项截至 ") && m.contains("本周完成（1）\n· 导出 Excel：已验收 ") && m.contains("我的待办（1）\n· 逾期 发部署文档（2020-01-01 前） · 某客户 FDE"), "{m}");
        assert!(!m.contains("王某的事") && !m.contains("导出能用了"), "只含我的、不带原话：{m}");
        // 快照：存下后事项再变，改开头语也只从快照出，不拿今天的状态改写那一周
        db.execute("INSERT INTO work_outputs (project_id, kind, since, until, body, meta, created) VALUES (0,'mine',?1,?2,'',?3,1)", params![since, until, json!({ "mine": d }).to_string()]).unwrap();
        let oid = db.last_insert_rowid();
        db.execute("UPDATE work_items SET status='doing' WHERE title='导出 Excel'", []).unwrap();
        resummarize(&db, oid, "改过").unwrap();
        let b = output(&db, oid).unwrap()["body"].as_str().unwrap().to_string();
        assert!(b.contains("一句话：改过") && b.contains("本周完成（1）") && !b.contains("在做（"), "{b}");
        db.execute("UPDATE work_items SET status='accepted' WHERE title='导出 Excel'", []).unwrap();
        let r = recap_text(&db, pid, "", false).unwrap();
        assert!(r.contains("目标：上线") && r.contains("完成（1）") && r.contains("定下的事（1）\n· 就用方案 B") && r.contains("还剩（2）") && !r.contains("导出能用了"), "{r}");
        let l = list_for_agent(&db).unwrap();
        assert_eq!((l[0]["chats"][0].as_str(), l[0]["waiting_on_me"][0]["title"].as_str()), (Some("群"), Some("发部署文档")), "{l}");
        let g = project_for_agent(&db, pid).unwrap();
        let hist = &g["items"].as_array().unwrap().iter().find(|i| i["title"] == "导出 Excel").unwrap()["history"][0];
        assert!(hist["ref"].as_str().unwrap().starts_with("nuttle:wechat-local/message/g:") && hist["quote"] == "导出能用了", "{g}");
        assert!(project_for_agent(&db, 999).is_err());
    }

    /// 合并只在同一个项目里；经过搬过来、缺的截止日期带过来、另一条划掉；撤销后原样回去
    #[test]
    fn merge_and_unmerge_duplicate_items() {
        let (_rm, a) = app("merge");
        let db = a.db();
        db.execute("INSERT INTO work_items (id, project_id, platform, chat_id, kind, title, due, status, created, updated) VALUES (1, 7, ?1, 'g1', 'todo', '看日历', NULL, 'open', 1, 1), (2, 7, ?1, 'g2', 'todo', '查看本期日历', '2026-11-18', 'open', 1, 1), (3, 8, ?1, 'g3', 'todo', '别的项目', NULL, 'open', 1, 1)", [PLATFORM]).unwrap();
        db.execute("INSERT INTO work_events (item_id, to_status, by, msg_ts, created) VALUES (2, 'open', 'ai', 5, 5)", []).unwrap();
        assert!(merge_item(&db, 1, 3).is_err() && merge_item(&db, 1, 1).is_err(), "不跨项目、不和自己合");
        let u = merge_item(&db, 1, 2).unwrap();
        let q = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((q("SELECT COUNT(*) FROM work_events WHERE item_id=1"), q("SELECT dismissed FROM work_items WHERE id=2"), q("SELECT COUNT(*) FROM work_items WHERE id=1 AND due='2026-11-18'")), (1, 1, 1));
        unmerge_item(&db, &u).unwrap();
        assert_eq!((q("SELECT COUNT(*) FROM work_events WHERE item_id=2"), q("SELECT dismissed FROM work_items WHERE id=2"), q("SELECT COUNT(*) FROM work_items WHERE id=1 AND due IS NULL")), (1, 0, 1));
    }

    /// 版本号：什么都没动就不变；改状态、只拖顺序、只改先后、收回原话都要变，漏一样界面就一直显示旧的
    #[test]
    fn today_ver_moves_with_every_change() {
        let (_rm, a) = app("todayver");
        let db = a.db();
        db.execute("INSERT INTO work_items (id, platform, chat_id, kind, title, status, created, updated) VALUES (1, 'x', '', 'todo', '甲', 'open', 1, 1), (2, 'x', '', 'todo', '乙', 'open', 1, 1)", []).unwrap();
        db.execute("INSERT INTO work_events (item_id, to_status, by, quote, msg_ts, created) VALUES (1, 'open', 'ai', '原话', 5, 5)", []).unwrap();
        let mut v = today_ver(&db).unwrap();
        assert_eq!(v, today_ver(&db).unwrap());
        for sql in [
            "UPDATE work_items SET status='done', updated=9 WHERE id=1",
            "UPDATE work_items SET rank=id",
            "UPDATE work_items SET rank=3-id",
            "UPDATE work_items SET deps='1' WHERE id=2",
            "UPDATE work_events SET quote=''",
            "DELETE FROM work_events",
        ] {
            db.execute(sql, []).unwrap();
            let now = today_ver(&db).unwrap();
            assert_ne!(v, now, "{sql}");
            v = now;
        }
    }

    /// 「任务怎么跑」里「项目跟进」关掉：自己跑的不跑、不登记任务（人点的不看这一档）
    #[test]
    fn auto_track_obeys_task_mode() {
        let (_rm, a) = app("gate");
        on(&a.db(), "g");
        store::set_setting(&a.db(), "llm_base_url", "http://localhost:9/v1").unwrap();
        store::set_setting(&a.db(), "llm_model", "main").unwrap();
        crate::tasks::set_mode(&a.db(), &json!({ "kind": "work", "mode": "off" })).unwrap();
        assert_eq!(spawn(&a, PLATFORM, "g", true), Ok(false));
        assert_eq!(store::count(&a.db(), "SELECT COUNT(*) FROM bot_tasks", []).unwrap(), 0);
    }

    #[test]
    fn chat_revocation_drops_pending_work_runs() {
        let (_rm, a) = app("withdraw");
        let db = a.db();
        let chat = "tracking-source";
        crate::wechat_local::set_enabled(&db, &a.data, "chats", true).unwrap();
        on(&db, chat);
        msg(&db, chat, "测试", false, "保留编号", 100);
        let run = agent_start(&db, PLATFORM, chat, false).unwrap()["run_id"].as_i64().unwrap();
        assert!(agent_data(&db, run, 1, false).is_ok());
        crate::wechat_local::set_enabled(&db, &a.data, "chats", false).unwrap();
        let visible = agent_data(&db, run, 1, false).is_ok();
        let busy = running(PLATFORM, chat);
        crate::wechat_local::set_enabled(&db, &a.data, "chats", true).unwrap();
        let late = agent_submit(&db, run, &json!({"ops":[{"op":"new","kind":"need","title":"失效任务",
            "quotes":[{"n":1,"quote":"保留编号"}]}]}));
        let n = store::count(&db, "SELECT COUNT(*) FROM work_items", []).unwrap();
        assert_eq!((visible, busy, late.is_ok(), n), (false, false, false, 0));
        assert_eq!(convo(&db, PLATFORM, chat).unwrap().unwrap()["cursor"], 0);
        msg(&db, chat, "测试", false, "新一轮消息", 210);
        let fresh = agent_start(&db, PLATFORM, chat, false).unwrap()["run_id"].as_i64().unwrap();
        assert_ne!(fresh, run);
        assert!(agent_data(&db, run, 1, false).is_err());
        assert!(agent_data(&db, fresh, 1, false).unwrap()["lines"].to_string().contains("新一轮消息"));
        assert!(agent_submit(&db, fresh, &json!({"ops":[]})).is_ok());
    }

    #[test]
    fn chat_revocation_respects_individual_participation_and_fresh_ids() {
        let (_rm, a) = app("participate");
        let db = a.db();
        let start = |c: &str| agent_start(&db, PLATFORM, c, false).unwrap()["run_id"].as_i64().unwrap();
        let (first, second) = ("tracking-one", "tracking-two");
        for chat in [first, second] {
            on(&db, chat);
            msg(&db, chat, "测试", false, "待整理", 100);
        }
        let old = start(first);
        let other = start(second);
        set_convo(&db, &json!({"platform":PLATFORM,"chat_id":first,"enabled":false}), false).unwrap();
        let readable = agent_data(&db, old, 1, false).is_ok();
        on(&db, first);
        let stale = agent_submit(&db, old, &json!({"ops":[]}));
        assert_eq!((readable,stale.is_ok()), (false,false));
        assert!(agent_data(&db, other, 1, false).is_ok());
        let newer = start(first);
        let latest = start(first);
        assert_ne!(newer, latest);
        assert!(agent_data(&db, newer, 1, false).is_err());
        for run in [latest, other] {
            assert!(agent_submit(&db, run, &json!({"ops":[]})).is_ok());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn chat_revocation_during_model_request_prevents_writes_and_next_batch() {
        use axum::{routing::post as route_post, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (_rm, a) = app("late-model");
        let chat = "tracking-late";
        {
            let db = a.db();
            crate::wechat_local::set_enabled(&db, &a.data, "chats", true).unwrap();
            on(&db, chat);
            msg(&db, chat, "测试", false, &format!("第一批{}", "甲".repeat(BATCH_CHARS)), 110);
            msg(&db, chat, "测试", false, "第二批", 112);
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let shared = a.clone();
        let srv = Router::new().route("/v1/chat/completions", route_post(move || {
            let (app, count) = (shared.clone(), count.clone());
            async move {
                if count.fetch_add(1, Ordering::SeqCst) == 0 {
                    let db = app.db();
                    crate::wechat_local::set_enabled(&db, &app.data, "chats", false).unwrap();
                    crate::wechat_local::set_enabled(&db, &app.data, "chats", true).unwrap();
                }
                let content = json!({"ops":[{"op":"new","kind":"need","title":"晚到的回答",
                    "quotes":[{"n":1,"quote":"第一批"}]}]}).to_string();
                Json(json!({"choices":[{"message":{"content":content}}]}))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, srv).await.unwrap() });
        let cfg = crate::llm::Cfg { base_url, model: "main".into(), model_fast: "fast".into(), key: String::new() };
        let result = update(&a.db, PLATFORM, chat, &cfg, false).await;
        server.abort();
        let _ = server.await;
        let db = a.db();
        let n = store::count(&db, "SELECT COUNT(*) FROM work_items", []).unwrap();
        let info = convo(&db, PLATFORM, chat).unwrap().unwrap();
        assert_eq!((result.is_err(),calls.load(Ordering::SeqCst),n,info["cursor"].as_i64()), (true,1,0,Some(0)));
    }

    /// TC-WK-15：你的 AI 经 MCP 整理（没开拒绝、一页页读、交回走同一个落库并推进游标、交回后不能再读）；需求池分组
    #[test]
    fn agent_track_and_backlog() {
        let (_rm, a) = app("ag");
        let db = a.db();
        assert!(agent_start(&db, PLATFORM, "g", false).unwrap_err().contains("参与"));
        on(&db, "g");
        msg(&db, "g", "王某", false, "能不能加个导出 Excel？", 100);
        msg(&db, "g", "王某", false, "还有按部门筛选", 110);
        let s = agent_start(&db, PLATFORM, "g", false).unwrap();
        let run = s["run_id"].as_i64().unwrap();
        assert!(s["total"] == 2 && s["instructions"].as_str().unwrap().contains("事项四种") && running(PLATFORM, "g"), "{s}");
        // spawn 自己拿库锁：先放开再调
        drop(db);
        store::set_setting(&a.db(), "llm_base_url", "http://localhost:9/v1").unwrap();
        store::set_setting(&a.db(), "llm_model", "main").unwrap();
        assert!(spawn(&a, PLATFORM, "g", false).unwrap_err().contains("正在整理"), "你的 AI 开着时模型不再并行整理");
        let db = a.db();
        let d = agent_data(&db, run, 1, false).unwrap();
        assert!(d["lines"][0].as_str().unwrap().starts_with("1 | ") && d["lines"][1].as_str().unwrap().contains("按部门筛选"), "{d}");
        let r = agent_submit(&db, run, &json!({ "ops": [
            { "op": "new", "kind": "need", "title": "导出 Excel", "asker": "王某", "quotes": [{ "n": 1, "quote": "导出 Excel" }] },
            { "op": "new", "kind": "need", "title": "按部门筛选", "asker": "王某", "status": "doing", "quotes": [{ "n": 2, "quote": "按部门筛选" }] },
            { "op": "new", "kind": "need", "title": "编的", "quotes": [{ "n": 2, "quote": "没有这句" }] }], "roles": { "王某": "client" } })).unwrap();
        assert_eq!((r["new"].as_u64(), r["dropped"].as_u64()), (Some(2), Some(1)));
        assert!(!running(PLATFORM, "g") && agent_data(&db, run, 1, false).is_err() && pending(&db, PLATFORM, "g") == 0, "交回后放开、游标推进");
        assert!(agent_start(&db, PLATFORM, "g", false).unwrap()["run_id"].is_null(), "没有新消息不开");
        let pid = save_project(&db, &json!({ "name": "某客户" })).unwrap();
        save_project(&db, &json!({ "id": pid, "add_convo": { "platform": PLATFORM, "chat_id": "g" } })).unwrap();
        let b = backlog_text(&db, pid, false).unwrap();
        assert!(b.starts_with("【某客户】需求池") && b.contains("要做（1）\n· 导出 Excel · 王某") && b.contains("在做（1）\n· 按部门筛选") && b.contains("提到 1 次"), "{b}");
    }

    #[test]
    fn last_week_is_monday_to_monday() {
        let (s, u) = last_week(now());
        assert_eq!(u - s, 7 * 86400);
        assert_eq!(Local.timestamp_opt(s, 0).unwrap().weekday(), chrono::Weekday::Mon);
    }

    /// TC-WK-17：会话三选一
    #[test]
    fn relation_three_states() {
        let (_rm, a) = app("rel");
        let db = a.db();
        assert_eq!(relation(&db, PLATFORM, "g"), "ignore", "什么都没设是不处理");
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "boss" }), true).is_err());
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "participate" }), false).unwrap_err().contains("模型"), "参与要先配模型");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "watch" }), true).unwrap();
        assert_eq!((relation(&db, PLATFORM, "g"), crate::follows::list(&db)), ("watch", vec!["g".to_string()]), "关注进关注名单");
        assert!(convo(&db, PLATFORM, "g").unwrap().is_none(), "没参与过的会话不建整理行");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "participate", "days": 0 }), true).unwrap();
        assert_eq!(relation(&db, PLATFORM, "g"), "participate");
        db.execute("INSERT INTO work_items (platform, chat_id, kind, title, owner, status, created, updated) VALUES (?1,'g','todo','发方案','我','open',1,1)", [PLATFORM]).unwrap();
        assert_eq!((loose(&db).unwrap().len(), home(&db)["mine"].as_i64()), (1, Some(1)));
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "watch" }), true).unwrap();
        assert_eq!(relation(&db, PLATFORM, "g"), "watch");
        assert_eq!(
            (loose(&db).unwrap().len(), home(&db)["mine"].as_i64(), store::count(&db, "SELECT COUNT(*) FROM work_items", []).unwrap()),
            (0, Some(0), 1),
            "改成关注：事项保留，但不进还没归的与首页"
        );
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "ignore" }), true).unwrap();
        assert_eq!((relation(&db, PLATFORM, "g"), crate::follows::list(&db).len()), ("ignore", 0), "不处理移出关注名单");
        crate::follows::set(&db, &json!({ "wechat": (0..50).map(|i| format!("u{i}")).collect::<Vec<_>>() })).unwrap();
        assert!(set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "x", "relation": "watch" }), true).unwrap_err().contains("50"), "关注满 50 个");
        assert_eq!(home(&db)["projects"], 0);
    }

    /// TC-WK-18：事项只收和你有关的
    #[test]
    fn apply_keeps_only_related() {
        let (_rm, a) = app("rl");
        let db = a.db();
        on(&db, "g");
        msg(&db, "g", "张三", false, "谁能帮我开一张美国卡", 100);
        msg(&db, "g", "李四", false, "我来帮你开", 110);
        msg(&db, "g", "王某", false, "能不能加个导出 Excel", 120);
        msg(&db, "g", "赵六", false, "接口权限还没开", 130);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let r: Vec<&Msg> = ms.iter().collect();
        let out = json!({ "ops": [
            { "op": "new", "kind": "todo", "title": "给张三开美国卡", "owner": "李四", "asker": "张三", "quotes": [{ "n": 2, "quote": "我来帮你开" }] },
            { "op": "new", "kind": "todo", "title": "开美国卡", "owner": "李四", "quotes": [{ "n": 2, "quote": "我来帮你开" }] },
            { "op": "new", "kind": "need", "title": "导出 Excel", "owner": "我", "asker": "王某", "quotes": [{ "n": 3, "quote": "加个导出 Excel" }] },
            { "op": "new", "kind": "block", "title": "接口权限", "owner": "赵六", "quotes": [{ "n": 4, "quote": "接口权限还没开" }] },
            { "op": "new", "kind": "decision", "title": "先做导出", "quotes": [{ "n": 3, "quote": "导出 Excel" }] },
        ], "roles": { "赵六": "colleague" } });
        assert_eq!(apply(&db, PLATFORM, "g", &out, &r).unwrap(), (3, 0, 2), "群友之间的两条丢弃；我的、这一批刚标的同事的、没写人的收");
        let titles: Vec<String> = items_where(&db, "1=1", [], 0).unwrap().iter().map(|i| i["title"].as_str().unwrap_or("").to_string()).collect();
        assert!(!titles.iter().any(|t| t.contains("美国卡")), "{titles:?}");
    }

    /// TC-WK-21：AI 认为人改过的事项状态变了 → 首页要你拍板；不参与的会话不列；人再改就不列
    #[test]
    fn suggest_for_human_items() {
        let (_rm, a) = app("sg");
        let db = a.db();
        on(&db, "g");
        msg(&db, "g", "王某", false, "能不能加个导出 Excel", 100);
        msg(&db, "g", "王某", false, "导出能用了，可以", 200);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let r: Vec<&Msg> = ms.iter().collect();
        let first = json!({ "ops": [{ "op": "new", "kind": "need", "title": "导出 Excel", "owner": "我", "asker": "王某", "quotes": [{ "n": 1, "quote": "加个导出 Excel" }] }], "roles": { "王某": "client" } });
        apply(&db, PLATFORM, "g", &first, &r).unwrap();
        let id = items_where(&db, "1=1", [], 0).unwrap()[0]["id"].as_i64().unwrap();
        edit_item(&db, &json!({ "id": id, "status": "delivered" })).unwrap();
        db.execute("UPDATE work_items SET updated = ?1 WHERE id=?2", params![now() - 50, id]).unwrap();
        assert!(home(&db)["suggest"].as_array().unwrap().is_empty());
        let up = json!({ "ops": [{ "op": "update", "target": id, "status": "accepted", "quotes": [{ "n": 2, "quote": "导出能用了" }] }] });
        apply(&db, PLATFORM, "g", &up, &r).unwrap();
        let s = home(&db)["suggest"].clone();
        assert_eq!((s[0]["id"].as_i64(), s[0]["to_status"].as_str()), (Some(id), Some("accepted")), "{s}");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "watch" }), true).unwrap();
        assert!(home(&db)["suggest"].as_array().unwrap().is_empty(), "不参与的会话不列");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "relation": "participate" }), true).unwrap();
        edit_item(&db, &json!({ "id": id, "owner": "我" })).unwrap();
        assert!(home(&db)["suggest"].as_array().unwrap().is_empty(), "人再改过就不列");
    }

    /// TC-WK-22：简报「交给在做」建出人建的待办（没有会话），首页等我做的算它，在做页列得出、带原话
    #[test]
    fn manual_todo_counts() {
        let (_rm, a) = app("mt");
        let db = a.db();
        let pid = save_project(&db, &json!({ "name": "官网改版项目" })).unwrap();
        let ev = json!({ "platform": "reddit", "kind": "post", "id": "p1", "quote": "Qwen 3.8 快了三成" });
        assert!(add_todo(&db, 999, "试一下", &ev).is_err() && add_todo(&db, pid, " ", &ev).is_err());
        assert_eq!(add_todo(&db, pid, "试一下 Qwen 3.8", &ev).unwrap(), "官网改版项目");
        assert_eq!(home(&db)["mine"], 1, "没有会话的待办也算等我做的");
        let page = project_page(&db, pid).unwrap();
        let it = page["items"].as_array().unwrap().iter().find(|i| i["title"] == "试一下 Qwen 3.8").cloned().unwrap_or_default();
        assert_eq!((it["chat_id"].as_str(), it["by"].as_str(), it["events"][0]["quote"].as_str()), (Some(""), Some("human"), Some("Qwen 3.8 快了三成")), "{page}");
    }

    /// TC-WK-19：客户说的话不进出稿素材
    #[test]
    fn material_drops_client_quotes() {
        let (_rm, a) = app("cq");
        let db = a.db();
        on(&db, "g");
        set_convo(&db, &json!({ "platform": PLATFORM, "chat_id": "g", "roles": { "王某": "client", "李四": "colleague" } }), true).unwrap();
        msg(&db, "g", "王某", false, "我们内部的报价是每单 3 块，别外传", 100);
        msg(&db, "g", "李四", false, "行业里一般用分层定价，按量阶梯", 110);
        let ms = messages(&db, PLATFORM, "g", 0).unwrap();
        let ev = |m: &Msg| json!({ "platform": PLATFORM, "kind": "message", "id": m.id, "quote": m.text });
        let tid = crate::kb::save_topic(&db, &json!({ "name": "定价", "need": "怎么给服务定价" })).unwrap();
        for (title, e) in [("只有客户说的", json!([ev(&ms[0])])), ("两边都说了", json!([ev(&ms[0]), ev(&ms[1])])), ("浏览来的", json!([{ "quote": "公开文章里的一句" }]))] {
            db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, created, updated) VALUES (?1,?2,1,?3,1,1)", params![tid, title, e.to_string()]).unwrap();
        }
        let (text, idx, quotes) = material(&db, &[tid], false).unwrap();
        let titles: Vec<&str> = idx.values().map(|(t, _)| t.as_str()).collect();
        assert!(!titles.contains(&"只有客户说的") && titles.contains(&"两边都说了") && titles.contains(&"浏览来的"), "{titles:?}");
        assert!(!text.contains("每单 3 块") && !quotes.iter().any(|q| q.contains("每单 3 块")), "客户原话不进素材：{text}");
        assert!(text.contains("分层定价"));
    }
}
