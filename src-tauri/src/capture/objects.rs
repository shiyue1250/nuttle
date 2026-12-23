//! 统一对象层。第一步：
//! 主题（kb_topics）、项目（work_projects）、事物（things）各自的表不动，只加三样共用的：
//! ① 身份：`topic:<id>` / `project:<id>` / `thing:<id>`；② 关联表 obj_links：对象 ↔ 它关联的原文（实体），
//! 主题来自归类（kb_links）、项目来自事项依据的原话（work_events）、事物来自确认过的别名被提到的内容；
//! ③ 时间线：主题的方案、项目的事项变化、事物新被提到，按时间合在一起。
//! 两个对象关联到同一条原文就算相关（如一个主题和一个事物都引用了同一篇文章）。以后多端同步二期、一起用都按对象来。
//! 第二步：会话 `chat:<平台>/<会话>`——在做里的会话、关注的群和人、群的今天都是它。会话的消息不抄进关联表，
//! 按「关联的消息属于哪个会话」现算相关；时间线是这个会话的事项变化和群的今天的话题

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::store::{self, Shared};

pub const TYPES: [&str; 4] = ["topic", "project", "thing", "chat"];
/// 文字补写、不动「最近看到」的，在这么久以内仍会重看。ponytail: 更晚补写的，等这个事物的写法变了、整库重扫时才算上
const LATE: i64 = 3600;

/// `类型:编号` → (类型, 编号)。主题 / 项目 / 事物的编号是数字，会话是「平台/会话 id」
pub fn parse(r: &str) -> Option<(&str, &str)> {
    let (t, id) = r.split_once(':')?;
    TYPES.contains(&t).then_some(())?;
    let ok = if t == "chat" { id.split_once('/').is_some_and(|(p, c)| !p.is_empty() && !c.is_empty()) } else { id.parse::<i64>().is_ok() };
    ok.then_some((t, id))
}

fn chat_parts(id: &str) -> (&str, &str) {
    id.split_once('/').unwrap_or(("", id))
}

/// 微信会话缓存（整份 JSON）
fn chat_cache(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "wechat_chats_cache", "{}")).unwrap_or(Value::Null)
}

/// 会话的名字：在做里记的名字，没有就取微信会话缓存里的，再没有用会话 id。一次取很多个时先读好缓存传进来
fn chat_name(db: &Connection, id: &str, cache: Option<&Value>) -> String {
    let (p, c) = chat_parts(id);
    if let Ok(n) = db.query_row("SELECT name FROM work_convos WHERE platform=?1 AND chat_id=?2 AND name <> ''", params![p, c], |r| r.get::<_, String>(0)) {
        return n;
    }
    let own = cache.is_none().then(|| chat_cache(db));
    cache.or(own.as_ref()).unwrap_or(&Value::Null)["chats"].as_array().into_iter().flatten().find(|x| x["username"] == c).and_then(|x| x["name"].as_str()).filter(|n| !n.is_empty()).unwrap_or(c).to_string()
}

fn name(db: &Connection, t: &str, id: &str) -> Option<String> {
    if t == "chat" {
        return Some(chat_name(db, id, None));
    }
    let sql = match t {
        "topic" => "SELECT name FROM kb_topics WHERE id=?1",
        "project" => "SELECT name FROM work_projects WHERE id=?1",
        _ => "SELECT name FROM things WHERE id=?1 AND state='confirmed'",
    };
    db.query_row(sql, [id.parse::<i64>().ok()?], |r| r.get(0)).ok()
}

/// 对象自己的表变了没有（不含采集，采集一直在变）
fn signature(db: &Connection) -> String {
    db.query_row(
        "SELECT (SELECT count(*) || '.' || coalesce(max(ts), 0) || '.' || coalesce(sum(removed), 0) FROM kb_links) || '/' || (SELECT coalesce(max(id), 0) FROM work_events) || '/' ||
                (SELECT coalesce(max(updated), 0) FROM work_items) || '/' ||
                (SELECT count(*) || '.' || coalesce(max(updated), 0) FROM things) || '/' ||
                (SELECT count(*) || '.' || coalesce(sum(thing_id),0) FROM thing_sources) || '/' || (SELECT count(*) || '.' || coalesce(max(created), 0) FROM thing_aliases WHERE confirmed=1) || '/' ||
                (SELECT count(*) || '.' || coalesce(max(updated), 0) FROM work_projects)",
        [],
        |r| r.get(0),
    )
    .unwrap_or_default()
}

/// 关联表跟上。主题、项目、指定的出处每次整份重写（一千来条）；事物被谁提到只看上次以后新进来的，
/// 写法变了、新确认的那几个才翻整库——原来每次全部重扫，17 万条要 12 秒，打开「事物」就等这么久。
/// 在只读连接上算，写的时候才拿库锁；同时来几个只算一次
pub fn ensure(app: &Shared) -> Result<(), String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = plan(&*app.reader().map_err(|e| e.to_string())?)? else { return Ok(()) };
    apply(&app.db(), p).map_err(|e| e.to_string())
}

/// 这次要写的
struct Plan {
    /// 新的状态（设置 obj_links）：对象的表的指纹、每个事物的写法、看到哪一条、删过几条
    state: Value,
    /// 写法没变的事物：被谁提到接着用，只补重看过的
    keep: Value,
    /// 从哪里起重看过：rowid 在它之后，或最近看到不早于它
    from: (i64, i64),
    /// 上次以后删过实体
    gone: bool,
    rows: Vec<Row>,
}

/// 跟上要写什么；什么都没变就是 None
fn plan(db: &Connection) -> Result<Option<Plan>, String> {
    let old: Value = serde_json::from_str(&store::setting(db, "obj_links", "")).unwrap_or(Value::Null);
    let forms = crate::things::forms(db)?;
    let (max, last): (i64, i64) = db
        .query_row("SELECT (SELECT COALESCE(MAX(rowid), 0) FROM entities), (SELECT COALESCE(MAX(last_seen), 0) FROM entities)", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?;
    let state = json!({ "sig": signature(db), "forms": forms, "max": max, "last": last, "gone": store::setting(db, "entities_gone", "0") });
    if state == old {
        return Ok(None);
    }
    let (same, fresh): (BTreeMap<_, _>, BTreeMap<_, _>) = forms.into_iter().partition(|(id, f)| old["forms"][id.to_string()] == json!(f));
    let from = (old["max"].as_i64().unwrap_or(0), old["last"].as_i64().unwrap_or(0) - LATE);
    let mut rows = collect(db)?;
    for (forms, after) in [(&same, Some(from)), (&fresh, None)] {
        let found = crate::things::mentions(db, forms, after)?;
        rows.extend(found.into_iter().map(|(id, p, k, i, ts)| (format!("thing:{id}"), p, k, i, "ai".to_string(), ts)));
    }
    Ok(Some(Plan { gone: state["gone"] != old["gone"], keep: json!(same.keys().collect::<Vec<_>>()), state, from, rows }))
}

fn apply(db: &Connection, p: Plan) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM obj_links WHERE by <> 'ai' OR obj NOT LIKE 'thing:%' OR CAST(substr(obj, 7) AS INTEGER) NOT IN (SELECT value FROM json_each(?1))
            OR (platform, kind, id) IN (SELECT platform, kind, id FROM entities WHERE rowid > ?2 OR last_seen >= ?3)",
        params![p.keep.to_string(), p.from.0, p.from.1],
    )?;
    if p.gone {
        tx.execute("DELETE FROM obj_links WHERE NOT EXISTS (SELECT 1 FROM entities e WHERE e.platform = obj_links.platform AND e.kind = obj_links.kind AND e.id = obj_links.id)", [])?;
    }
    {
        // 指定的出处盖过自动认出来的
        let mut ins = tx.prepare("INSERT INTO obj_links (obj, platform, kind, id, by, ts) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT DO UPDATE SET by = 'human' WHERE excluded.by = 'human'")?;
        for (o, p, k, i, by, ts) in &p.rows {
            ins.execute(params![o, p, k, i, by, ts])?;
        }
    }
    store::set_setting(&tx, "obj_links", &p.state.to_string())?;
    tx.commit()
}

/// 自检用：在同一个连接上跟上一次
#[cfg(test)]
pub fn sync(db: &Connection) {
    if let Some(p) = plan(db).unwrap() {
        apply(db, p).unwrap();
    }
}

type Row = (String, String, String, String, String, i64);

/// 主题、项目、事物里指定的出处（事物被提到的另算，见 plan）
fn collect(db: &Connection) -> Result<Vec<Row>, String> {
    let q = |sql: &str| -> Result<Vec<Row>, String> {
        db.prepare(sql)
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect())
            .map_err(|e| e.to_string())
    };
    let mut out = q("SELECT 'topic:' || topic_id, platform, kind, id, by, ts FROM kb_links WHERE removed=0 AND topic_id > 0")?;
    out.extend(q(
        "SELECT 'project:' || i.project_id, e.platform, e.kind, e.ref_id, e.by, e.msg_ts FROM work_events e JOIN work_items i ON i.id = e.item_id
         WHERE i.project_id IS NOT NULL AND e.platform IS NOT NULL AND e.kind IS NOT NULL AND e.ref_id IS NOT NULL",
    )?);
    let mut links = db.prepare("SELECT s.thing_id,s.platform,s.kind,s.id,COALESCE(e.last_seen,s.created)
        FROM thing_sources s JOIN things t ON s.thing_id=t.id
        JOIN entities e ON e.platform=s.platform AND e.kind=s.kind AND e.id=s.id
        WHERE t.state='confirmed'").map_err(|e|e.to_string())?;
    let sources = links.query_map([], |r| Ok((format!("thing:{}",r.get::<_,i64>(0)?),
        r.get(1)?,r.get(2)?,r.get(3)?,"human".into(),r.get(4)?))).map_err(|e|e.to_string())?;
    for row in sources {
        out.push(row.map_err(|e|e.to_string())?);
    }
    Ok(out)
}

fn add(m: &mut BTreeMap<String, i64>, k: String, n: i64) {
    *m.entry(k).or_insert(0) += n;
}

/// 和这个对象相关的：关联到同一批原文的其他对象（共同几条）、项目挂着的主题与会话；
/// 会话按「关联的消息属于哪个会话」、会话本身被归进的主题来算
fn related(db: &Connection, r: &str) -> Vec<Value> {
    let (t, id) = parse(r).unwrap_or(("", ""));
    let pairs = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> Vec<(String, i64)> {
        db.prepare(sql).and_then(|mut s| s.query_map(p, |x| Ok((x.get(0)?, x.get(1)?)))?.collect()).unwrap_or_default()
    };
    let mut m: BTreeMap<String, i64> = BTreeMap::new();
    if t == "chat" {
        let (p, c) = chat_parts(id);
        // 这个会话里的消息被哪些对象关联（事物提到、主题归进）
        for (o, n) in pairs(
            "SELECT l.obj, count(*) FROM entities e JOIN obj_links l ON l.platform = e.platform AND l.kind = e.kind AND l.id = e.id
             WHERE e.platform = ?1 AND e.kind = 'message' AND json_extract(e.data, '$.chat_id') = ?2 GROUP BY l.obj",
            &[&p, &c],
        ) {
            add(&mut m, o, n);
        }
        // 会话本身被归进的主题
        for (o, n) in pairs("SELECT obj, count(*) FROM obj_links WHERE platform = ?1 AND kind = 'chat' AND id = ?2 GROUP BY obj", &[&p, &c]) {
            add(&mut m, o, n);
        }
        // 挂着这个会话的项目、事项出自这个会话的项目
        for (pid, n) in pairs(
            "SELECT 'project:' || id, 0 FROM work_projects WHERE EXISTS (SELECT 1 FROM json_each(convos) j WHERE json_extract(j.value, '$.platform') = ?1 AND json_extract(j.value, '$.chat_id') = ?2)
             UNION ALL SELECT 'project:' || project_id, count(*) FROM work_items WHERE platform = ?1 AND chat_id = ?2 AND project_id IS NOT NULL GROUP BY project_id",
            &[&p, &c],
        ) {
            add(&mut m, pid, n);
        }
    } else {
        for (o, n) in pairs(
            "SELECT b.obj, count(*) FROM obj_links a JOIN obj_links b ON b.platform = a.platform AND b.kind = a.kind AND b.id = a.id
             WHERE a.obj = ?1 AND b.obj <> ?1 GROUP BY b.obj",
            &[&r],
        ) {
            add(&mut m, o, n);
        }
        // 关联的消息出自哪些会话；归进的会话
        for (o, n) in pairs(
            "SELECT 'chat:' || e.platform || '/' || json_extract(e.data, '$.chat_id'), count(*) FROM obj_links l JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
             WHERE l.obj = ?1 AND l.kind = 'message' AND json_extract(e.data, '$.chat_id') IS NOT NULL GROUP BY 1
             UNION ALL SELECT 'chat:' || platform || '/' || id, 1 FROM obj_links WHERE obj = ?1 AND kind = 'chat'",
            &[&r],
        ) {
            add(&mut m, o, n);
        }
        if t == "project" {
            for (o, n) in pairs(
                "SELECT 'chat:' || json_extract(j.value, '$.platform') || '/' || json_extract(j.value, '$.chat_id'), 0 FROM work_projects p, json_each(p.convos) j WHERE p.id = ?1
                 UNION ALL SELECT 'chat:' || platform || '/' || chat_id, count(*) FROM work_items WHERE project_id = ?1 GROUP BY platform, chat_id",
                &[&id],
            ) {
                add(&mut m, o, n);
            }
        }
    }
    // 项目挂着的主题：没有共同原文也算相关
    // topics 不是合法 JSON 的在做跳过，不连累别的
    for (pid, tid) in pairs("SELECT 'project:' || p.id, CAST(j.value AS INTEGER) FROM work_projects p, json_each(p.topics) j WHERE json_valid(p.topics)", &[]) {
        let tr = format!("topic:{tid}");
        if pid == r {
            add(&mut m, tr, 0);
        } else if tr == r {
            add(&mut m, pid, 0);
        }
    }
    m.remove(r);
    let mut out: Vec<Value> = m
        .into_iter()
        .filter_map(|(o, n)| {
            let (t, id) = parse(&o)?;
            Some(json!({ "ref": o, "type": t, "id": id, "name": name(db, t, id)?, "shared": n }))
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x["shared"].as_i64().unwrap_or(0)));
    out
}

/// 时间线：主题的方案（出现 / 被取代）、项目事项的变化（带原话）、事物新被提到的内容、会话的事项变化与群的今天的话题；新的在前
fn timeline(db: &Connection, data: &Path, t: &str, id: &str, limit: usize) -> Vec<Value> {
    let rows = |sql: &str, p: &[&dyn rusqlite::ToSql]| store::rows(db, sql, p).unwrap_or_default().into_iter().map(Value::Object).collect::<Vec<_>>();
    let n = limit as i64;
    match t {
        "topic" => rows("SELECT created AS ts, 'claim' AS what, title AS text, status, '' AS quote FROM kb_claims WHERE topic_id=?1 ORDER BY created DESC LIMIT ?2", &[&id, &n]),
        "project" => rows(
            "SELECT e.msg_ts AS ts, 'item' AS what, i.title AS text, e.to_status AS status, e.quote AS quote, e.platform, e.kind, e.ref_id AS id
             FROM work_events e JOIN work_items i ON i.id = e.item_id WHERE i.project_id=?1 AND e.applied=1 ORDER BY e.msg_ts DESC LIMIT ?2",
            &[&id, &n],
        ),
        "chat" => {
            let (p, c) = chat_parts(id);
            let mut v = rows(
                "SELECT e.msg_ts AS ts, 'item' AS what, i.title AS text, e.to_status AS status, e.quote AS quote, e.platform, e.kind, e.ref_id AS id
                 FROM work_events e JOIN work_items i ON i.id = e.item_id WHERE i.platform=?1 AND i.chat_id=?2 AND e.applied=1 ORDER BY e.msg_ts DESC LIMIT ?3",
                &[&p, &c, &n],
            );
            // 群的今天（每个群一份当天的话题）：日期 + 话题名 + 几条 + 要点 + 最多两句原话（谁 · 时间）——Bot「整理群」先读这份，不重读原始消息
            // 会话 id 来自请求（界面、MCP）：带路径分隔或 .. 的不读，免得读到 group_today 外面的文件
            let safe = !c.is_empty() && !c.contains(['/', '\\']) && !c.contains("..");
            if let Some(g) = safe.then(|| std::fs::read_to_string(data.join("group_today").join(format!("{c}.json"))).ok()).flatten().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                let ts = g["topics"].as_array().into_iter().flatten().flat_map(|t| t["msgs"].as_array().into_iter().flatten()).filter_map(|m| m["ts"].as_i64()).max().unwrap_or(0);
                for tp in g["topics"].as_array().into_iter().flatten() {
                    let quotes: Vec<Value> = tp["msgs"].as_array().into_iter().flatten().take(2).map(|m| json!({ "who": m["from"], "ts": m["ts"], "text": m["text"] })).collect();
                    v.push(json!({ "ts": ts, "what": "today", "text": tp["title"], "status": format!("{} 条", tp["count"]), "date": g["date"], "gist": tp["summary"], "quotes": quotes }));
                }
            }
            v.sort_by_key(|x| std::cmp::Reverse(x["ts"].as_i64().unwrap_or(0)));
            v.truncate(limit);
            v
        }
        _ => {
            let r = format!("thing:{id}");
            rows(
                "SELECT l.ts AS ts, 'mention' AS what, coalesce(json_extract(e.data,'$.title'), substr(coalesce(json_extract(e.data,'$.content'), json_extract(e.data,'$.text'), ''), 1, 80)) AS text,
                        l.platform, l.kind, l.id FROM obj_links l JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
                 WHERE l.obj=?1 ORDER BY l.ts DESC LIMIT ?2",
                &[&r, &n],
            )
        }
    }
}

/// 列出的会话：在做里的会话、关注的微信会话
fn chats(db: &Connection) -> Vec<String> {
    let mut v: Vec<String> = db
        .prepare("SELECT platform || '/' || chat_id FROM work_convos ORDER BY updated DESC")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    let follows: Vec<String> = serde_json::from_str(&store::setting(db, "follows_wechat", "[]")).unwrap_or_default();
    for u in follows {
        let k = format!("wechat-local/{u}");
        if !v.contains(&k) {
            v.push(k);
        }
    }
    v
}

/// 全部对象：身份、名字、关联几条原文（会话是它的消息条数）
pub fn list(db: &Connection) -> Value {
    let n: BTreeMap<String, i64> = db
        .prepare("SELECT obj, count(*) FROM obj_links GROUP BY obj")
        .and_then(|mut s| s.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())
        .unwrap_or_default();
    let mut out = vec![];
    for (t, sql) in [("topic", "SELECT id, name FROM kb_topics ORDER BY id"), ("project", "SELECT id, name FROM work_projects ORDER BY id"), ("thing", "SELECT id, name FROM things WHERE state='confirmed' ORDER BY id")] {
        let rows: Vec<(i64, String)> = db.prepare(sql).and_then(|mut s| s.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect()).unwrap_or_default();
        for (id, name) in rows {
            let r = format!("{t}:{id}");
            out.push(json!({ "ref": r, "type": t, "id": id.to_string(), "name": name, "links": n.get(&r).copied().unwrap_or(0) }));
        }
    }
    let cache = chat_cache(db);
    for id in chats(db) {
        out.push(json!({ "ref": format!("chat:{id}"), "type": "chat", "id": id, "name": chat_name(db, &id, Some(&cache)), "links": chat_msgs(db, &id) }));
    }
    json!(out)
}

fn chat_msgs(db: &Connection, id: &str) -> i64 {
    let (p, c) = chat_parts(id);
    db.query_row("SELECT count(*) FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2", params![p, c], |r| r.get(0)).unwrap_or(0)
}

/// 一个对象：身份、名字、关联几条原文、相关的对象、时间线。data：数据目录（群的今天在里面）
pub fn one(db: &Connection, data: &Path, r: &str) -> Result<Value, String> {
    let (t, id) = parse(r).ok_or("对象引用要写成 topic:<id>、project:<id>、thing:<id> 或 chat:<平台>/<会话>")?;
    let name = name(db, t, id).ok_or("该对象已不存在")?;
    let links: i64 = if t == "chat" { chat_msgs(db, id) } else { db.query_row("SELECT count(*) FROM obj_links WHERE obj=?1", [r], |x| x.get(0)).unwrap_or(0) };
    Ok(json!({ "ref": r, "type": t, "id": id, "name": name, "links": links, "related": related(db, r), "timeline": timeline(db, data, t, id, 30) }))
}

/// 事物列表要的（原来每次按别名现扫全表）：每个事物在各平台被提到几条
pub fn thing_counts(db: &Connection) -> BTreeMap<i64, BTreeMap<String, usize>> {
    let rows: Vec<(String, String, i64)> = db
        .prepare("SELECT obj, platform, count(*) FROM obj_links WHERE obj LIKE 'thing:%' GROUP BY obj, platform")
        .and_then(|mut s| s.query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?.collect())
        .unwrap_or_default();
    let mut m: BTreeMap<i64, BTreeMap<String, usize>> = BTreeMap::new();
    for (o, p, n) in rows {
        if let Some(id) = o.strip_prefix("thing:").and_then(|x| x.parse().ok()) {
            m.entry(id).or_default().insert(p, n as usize);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_relates_four_kinds() {
        let d = std::env::temp_dir().join(format!("nuttle-objects-{}", std::process::id()));
        let app = std::sync::Arc::new(store::open(d.clone()).unwrap());
        let _rm = store::TempDir(d.clone());
        {
            let db = app.db();
            for (id, title) in [("a1", "Claude Code 上手"), ("a2", "做菜的事"), ("a3", "Claude Code 和 Cursor 对比")] {
                db.execute("INSERT INTO entities (platform, kind, id, source, data, last_seen) VALUES ('weixin-mp','article',?1,'t',?2,?3)", params![id, json!({ "title": title }).to_string(), 100]).unwrap();
            }
            // 群里两条消息提到 Claude Code
            for (id, t) in [("m1", "Claude Code 真好用"), ("m2", "今天吃什么"), ("m3", "Claude Code 又限额了")] {
                db.execute("INSERT INTO entities (platform, kind, id, source, data, last_seen) VALUES ('wechat-local','message',?1,'t',?2,200)", params![id, json!({ "content": t, "chat_id": "g1@chatroom" }).to_string()]).unwrap();
            }
            db.execute("INSERT INTO kb_topics (id, name, created, updated) VALUES (1,'编程工具',1,1)", []).unwrap();
            db.execute("INSERT INTO kb_links (topic_id, platform, kind, id, by, ts) VALUES (1,'weixin-mp','article','a1','ai',5),(1,'weixin-mp','article','a2','ai',6)", []).unwrap();
            db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, created, updated) VALUES (1,'先写 CLAUDE.md',1,7,7)", []).unwrap();
            db.execute("INSERT INTO things (id, name, kind, state, created, updated) VALUES (1,'Claude Code','tool','confirmed',1,1)", []).unwrap();
            db.execute("INSERT INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) VALUES (1,?1,'Claude Code',1,'human',1)", [crate::things::norm("Claude Code")]).unwrap();
            db.execute("INSERT INTO work_projects (id, name, topics, convos, created, updated) VALUES (1,'选题','[1]','[{\"platform\":\"wechat-local\",\"chat_id\":\"g1@chatroom\"}]',1,1),(2,'不相干','[]','[]',1,1)", []).unwrap();
            db.execute("INSERT INTO work_convos (platform, chat_id, name, created, updated) VALUES ('wechat-local','g1@chatroom','开发群',1,1)", []).unwrap();
        }
        std::fs::create_dir_all(d.join("group_today")).unwrap();
        std::fs::write(d.join("group_today").join("g1@chatroom.json"), json!({ "date": "2026-11-02", "topics": [{ "title": "额度不够用", "count": 3, "msgs": [{ "ts": 300 }] }] }).to_string()).unwrap();
        ensure(&app).unwrap();
        let db = app.db();
        let t = one(&db, &d, "topic:1").unwrap();
        assert_eq!(t["links"], 2);
        let rel: Vec<(String, i64)> = t["related"].as_array().unwrap().iter().map(|x| (x["ref"].as_str().unwrap().into(), x["shared"].as_i64().unwrap())).collect();
        assert_eq!(rel, [("thing:1".to_string(), 1), ("project:1".to_string(), 0)], "事物和主题共同引用 a1；项目挂着这个主题");
        assert_eq!(t["timeline"][0]["text"], "先写 CLAUDE.md");
        let th = one(&db, &d, "thing:1").unwrap();
        assert_eq!(th["links"], 4, "a1、a3 两篇文章 + 群里两条消息");
        assert!(th["related"].as_array().unwrap().iter().any(|x| x["ref"] == "chat:wechat-local/g1@chatroom" && x["shared"] == 2), "群里两条消息提到它");
        // 会话：名字取在做里的；相关 = 消息里提到的事物（2 条）+ 挂着它的项目；时间线有群的今天
        let c = one(&db, &d, "chat:wechat-local/g1@chatroom").unwrap();
        assert_eq!(c["name"], "开发群");
        assert_eq!(c["links"], 3);
        let rel: Vec<(String, i64)> = c["related"].as_array().unwrap().iter().map(|x| (x["ref"].as_str().unwrap().into(), x["shared"].as_i64().unwrap())).collect();
        assert_eq!(rel, [("thing:1".to_string(), 2), ("project:1".to_string(), 0)]);
        assert_eq!(c["timeline"][0]["what"], "today");
        assert_eq!(c["timeline"][0]["text"], "额度不够用");
        let bad = one(&db, &d, "chat:wechat-local/../group_today/g1@chatroom").unwrap();
        assert!(bad["timeline"].as_array().unwrap().iter().all(|x| x["what"] != "today"), "会话 id 带路径的不读文件");
        assert!(one(&db, &d, "project:1").unwrap()["related"].as_array().unwrap().iter().any(|x| x["ref"] == "chat:wechat-local/g1@chatroom"));
        assert_eq!(one(&db, &d, "project:2").unwrap()["related"], json!([]));
        assert!(one(&db, &d, "topic:9").is_err());
        assert!(parse("people:1").is_none() && parse("chat:x").is_none() && parse("topic:a").is_none());
        assert_eq!(list(&db).as_array().unwrap().len(), 5);
        assert_eq!(thing_counts(&db)[&1].values().sum::<usize>(), 4);
        // 新进一条、删一条、改得不提了一条、加一个写法、指定一个出处：接着算的（时间隔得远，旧的不会重看）和从头算的一样
        let links = || store::rows(&db, "SELECT * FROM obj_links ORDER BY obj, platform, kind, id", []).unwrap();
        for sql in [
            "INSERT INTO entities (platform, kind, id, source, data, last_seen) VALUES ('x','post','n1','t','{\"content\":\"又用上 Claude Code\"}',100000)",
            "DELETE FROM entities WHERE id='a3'",
            "UPDATE entities SET data='{\"content\":\"不提了\",\"chat_id\":\"g1@chatroom\"}', last_seen=100001 WHERE id='m1'",
            "INSERT INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) VALUES (1,'做菜','做菜',1,'human',2)",
            "INSERT INTO thing_sources (thing_id, platform, kind, id, created) VALUES (1,'wechat-local','message','m2',3)",
        ] {
            db.execute(sql, []).unwrap();
            sync(&db);
            let step = links();
            store::set_setting(&db, "obj_links", "").unwrap();
            sync(&db);
            assert_eq!(step, links(), "{sql}");
        }
        assert_eq!(thing_counts(&db)[&1].values().sum::<usize>(), 5, "a1、a2（新写法）、m2（指定）、m3、n1");
        assert!(plan(&db).unwrap().is_none(), "什么都没变就不算");
    }
}
