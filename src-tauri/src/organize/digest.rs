//! 简报（前身是定期整理）：每天 / 每周 / 每月到点，先让知识更新——原文只在那时读一遍——
//! 再由程序把这一期各主题新的方案、各件事的状态变化、其他值得看的（每月再加反复出现的）拼成一份；模型只写开头一句。
//! 一份简报存成一个洞察任务（scenario = brief），首页卡、推送、MCP 读结果都沿用。设置键仍叫 digest。

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveTime, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::insights::cut;
use crate::store::{self, now, Shared};

/// 每天的简报：上次之后最多回看几天，关了一段时间再打开，不把几周的变化一次塞进来
const MAX_BACK: i64 = 7 * 86400;
/// 每组最多几条
const GROUP_MAX: usize = 15;
/// 一个主题在简报里最多列几条新方案（印证多的在前），其余去主题页看：简报是摘要，不是第二个知识页
const TOPIC_MAX: usize = 5;

/// 频率与它的「上次出简报」存在哪个键。每周固定周一、每月固定 1 号
// ponytail: 周几 / 几号不让选，有人要再加
const FREQS: [(&str, &str); 3] = [("day", "last_run"), ("week", "last_week"), ("month", "last_month")];

pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "digest", "{}")).unwrap_or_else(|_| json!({}));
    // 之前只有每天：没存过频率的当作只开了每天
    let freqs: Vec<&str> = v["freqs"]
        .as_array()
        .map(|a| FREQS.iter().map(|f| f.0).filter(|f| a.iter().any(|x| x == f)).collect::<Vec<_>>())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| vec!["day"]);
    json!({
        "enabled": v["enabled"].as_bool().unwrap_or(false),
        "time": v["time"].as_str().filter(|t| NaiveTime::parse_from_str(t, "%H:%M").is_ok()).unwrap_or("08:00"),
        "freqs": freqs,
        "last_run": v["last_run"].as_i64().unwrap_or(0),
        "last_week": v["last_week"].as_i64().unwrap_or(0),
        "last_month": v["last_month"].as_i64().unwrap_or(0),
        // 「现在出一份」排的待办：{频率: 请求时刻}，等知识更新完接着出
        "pending": v["pending"].as_object().cloned().unwrap_or_default(),
        "reports": v["reports"].as_object().cloned().unwrap_or_default(),
        "revision": v["revision"].as_i64().unwrap_or(0),
    })
}

/// 改开关、时间与频率（上次出简报的时间不由外部改）。没有平台、关键词范围，收到了忽略
pub fn save(db: &Connection, b: &Value) -> Result<Value, String> {
    let mut c = config(db);
    if !b["revision"].is_null() && b["revision"] != c["revision"] {
        return Err("简报设置已变化，请刷新 / Brief settings changed. Refresh.".into());
    }
    if let Some(e) = b["enabled"].as_bool() {
        c["enabled"] = json!(e);
    }
    if let Some(t) = b["time"].as_str() {
        NaiveTime::parse_from_str(t, "%H:%M").map_err(|_| "时间格式是 HH:MM，如 08:00")?;
        c["time"] = json!(t);
    }
    if let Some(f) = b["freqs"].as_array() {
        if let Some(bad) = f.iter().find(|x| !FREQS.iter().any(|(k, _)| *x == k)) {
            return Err(format!("频率只能是 day / week / month：{bad}"));
        }
        if f.is_empty() {
            return Err("至少选一种：每天、每周或每月".into());
        }
        c["freqs"] = json!(f);
    }
    // Pausing cancels queued editions, including ones still waiting for knowledge.
    if b["enabled"] == false {
        c["pending"] = json!({});
    } else if let Some(selected) = b["freqs"].as_array() {
        if let Some(pending) = c["pending"].as_object_mut() {
            pending.retain(|freq, _| selected.iter().any(|s| s == freq.as_str()));
        }
    }
    c["revision"] = json!(c["revision"].as_i64().unwrap_or(0).saturating_add(1));
    store::set_setting(db, "digest", &c.to_string()).map_err(|e| e.to_string())?;
    Ok(c)
}

/// 知识的「每周一自动更新」并进简报的时间表——以前开着的，改成每周简报开着；kb 设置里的 auto 去掉（只做一次）
pub fn adopt_kb_auto(db: &Connection) {
    let v: Value = serde_json::from_str(&store::setting(db, "kb", "{}")).unwrap_or_default();
    if v.get("auto").is_none() {
        return;
    }
    if v["auto"] == true {
        let mut c = config(db);
        let mut f: Vec<Value> = if c["enabled"] == true { c["freqs"].as_array().cloned().unwrap_or_default() } else { vec![] };
        if !f.contains(&json!("week")) {
            f.push(json!("week"));
        }
        (c["enabled"], c["freqs"]) = (json!(true), json!(f));
        store::set_setting(db, "digest", &c.to_string()).ok();
    }
    store::set_setting(db, "kb", &crate::kb::config(db).to_string()).ok();
}

fn last_key(freq: &str) -> &'static str {
    FREQS.iter().find(|f| f.0 == freq).map_or("last_run", |f| f.1)
}

pub(crate) fn time_of(c: &Value) -> NaiveTime {
    NaiveTime::parse_from_str(c["time"].as_str().unwrap_or("08:00"), "%H:%M").unwrap_or_default()
}

fn at(d: chrono::NaiveDate, t: NaiveTime, fallback: DateTime<Local>) -> DateTime<Local> {
    Local.from_local_datetime(&d.and_time(t)).earliest().unwrap_or(fallback)
}

/// 这一期从哪一刻开始（本地时间）：今天到点 / 本周一到点 / 本月 1 号到点
pub(crate) fn period_start(freq: &str, t: NaiveTime, now: DateTime<Local>) -> DateTime<Local> {
    let d = now.date_naive();
    let d = match freq {
        "week" => d - Days::new(d.weekday().num_days_from_monday() as u64),
        "month" => d.with_day(1).unwrap_or(d),
        _ => d,
    };
    at(d, t, now)
}

/// 上一期从哪一刻开始
fn prev_start(freq: &str, start: DateTime<Local>) -> DateTime<Local> {
    let d = start.date_naive();
    let d = match freq {
        "week" => d - Days::new(7),
        "month" => d.checked_sub_months(Months::new(1)).unwrap_or(d),
        _ => d - Days::new(1),
    };
    at(d, start.time(), start)
}

/// 到点了没有：开着、选了这种频率、这一期已经开始、这一期还没出过（关机错过了，开机后补上）
fn due(c: &Value, freq: &str, now: DateTime<Local>) -> bool {
    let start = period_start(freq, time_of(c), now);
    c["enabled"] == true
        && c["freqs"].as_array().is_some_and(|a| a.iter().any(|x| x == freq))
        && now >= start
        && c[last_key(freq)].as_i64().unwrap_or(0) < start.timestamp()
}

/// 这一期覆盖的时间与标题：每天 = 上次之后到现在；每周 / 每月 = 上一期整段（[上一期开始, 这一期开始)）。
/// 变化（方案、事项、其他）从上一份同频简报算起；时间段只用在标题与每月的「反复出现的」
fn window(c: &Value, freq: &str, nowl: DateTime<Local>, en: bool) -> (i64, i64, String) {
    if freq == "day" {
        let since = c["last_run"].as_i64().filter(|t| *t > 0).unwrap_or(now() - 86400).max(now() - MAX_BACK);
        let title = if en { format!("Daily brief {}", nowl.format("%b %-d")) } else { format!("每日简报 {}", nowl.format("%-m月%-d日")) };
        return (since, 0, title);
    }
    let s = period_start(freq, time_of(c), nowl);
    let p = prev_start(freq, s);
    let title = match (freq, en) {
        ("week", false) => format!("每周简报 {}–{}", p.format("%-m月%-d日"), (s - Days::new(1)).format("%-m月%-d日")),
        ("week", true) => format!("Weekly brief {} – {}", p.format("%b %-d"), (s - Days::new(1)).format("%b %-d")),
        (_, false) => format!("每月简报 {}", p.format("%Y年%-m月")),
        (_, true) => format!("Monthly brief {}", p.format("%b %Y")),
    };
    (p.timestamp(), s.timestamp(), title)
}

/// 手动出的每周 / 每月简报：标题写实际覆盖的日子（从上一份同频简报到今天），不写上一期——上一期的标题配上这一期的变化会对不上
fn span_title(freq: &str, since: i64, en: bool) -> String {
    let (a, b) = (Local.timestamp_opt(since, 0).single().unwrap_or_else(Local::now), Local::now());
    let (fa, fb) = if en { (a.format("%b %-d"), b.format("%b %-d")) } else { (a.format("%-m月%-d日"), b.format("%-m月%-d日")) };
    match (freq, en) {
        ("week", false) => format!("每周简报 {fa}–{fb}"),
        ("week", true) => format!("Weekly brief {fa} – {fb}"),
        (_, false) => format!("每月简报 {fa}–{fb}"),
        (_, true) => format!("Monthly brief {fa} – {fb}"),
    }
}

/// 知识这一期更新到了没有（「简报排在知识更新之后」）：true = 可以拼；false = 等知识更新。
/// 正在更新 → 等；已经更新到 start 之后，或 start 之后试过一次（失败、停了也算）→ 拼；模型已同意 → 先更新、等它；没配模型 → 拼（你的 AI 经 MCP 更新的照用）
fn ready(app: &Shared, start: i64) -> bool {
    if crate::kb::running().is_some() || watches_pending(&app.db()) {
        return false;
    }
    let (cfg, en) = {
        let db = app.db();
        if crate::kb::config(&db)["last_until"].as_i64().unwrap_or(0) >= start
            || store::count(&db, "SELECT COUNT(*) FROM kb_runs WHERE created >= ?1", [start]).unwrap_or(0) > 0
        {
            return true;
        }
        (crate::llm::config(&db).ok().filter(|c| crate::llm::consented(&db, c)), store::setting(&db, "ui_lang", "zh") == "en")
    };
    // 测试里没有运行时：不开更新。「自动任务」里「知识更新」没开自动：不更新，简报照拼
    match (cfg, tokio::runtime::Handle::try_current()) {
        (Some(cfg), Ok(_)) if crate::tasks::gate(app, "kb", "出简报前更新知识") => match crate::kb::spawn(app, cfg, en, "auto") {
            Ok(_) => false,
            Err(e) => {
                crate::elog!("[nuttle] 简报前的知识更新没开始：{e}");
                true
            }
        },
        _ => true,
    }
}

pub(crate) fn rel_label(r: &str, en: bool) -> &'static str {
    match (r, en) {
        ("improve", false) => "提升",
        ("supersede", false) => "取代",
        ("complement", false) => "补充",
        ("contradict", false) => "和它矛盾",
        ("improve", true) => "Improves",
        ("supersede", true) => "Replaces",
        ("complement", true) => "Adds to",
        ("contradict", true) => "Contradicts",
        _ => "",
    }
}

fn kind_label(k: &str, en: bool) -> &'static str {
    match (k, en) {
        ("need", false) => "需求",
        ("todo", false) => "待办",
        ("block", false) => "卡点",
        ("decision", false) => "决定",
        ("need", true) => "Request",
        ("todo", true) => "To-do",
        ("block", true) => "Blocker",
        _ => "Decision",
    }
}

/// 拼一份简报的条目：since..until 之间 ① 新出的方案（判不对的不列；合并出来的不是新知识，也不列）② 事项的状态变化（参与的会话与人建的待办）③ 其他值得看的；
/// month = Some((开始, 结束)) 时再加这一个月里反复出现的。每组最多 15 条，标题重复的只留一条（人的判断按标题记）
pub(crate) fn assemble(db: &Connection, since: i64, until: i64, month: Option<(i64, i64)>, en: bool) -> rusqlite::Result<Vec<Value>> {
    let mut out: Vec<Value> = vec![];
    // ① 各主题：新方案多的主题在前
    let claims = store::rows(
        db,
        "SELECT c.id, c.topic_id, c.title, c.detail, c.relation, c.prev_id, c.evidence, t.name AS topic, o.title AS prev_title
         FROM kb_claims c JOIN kb_topics t ON t.id = c.topic_id LEFT JOIN kb_claims o ON o.id = c.prev_id
         WHERE c.created >= ?1 AND c.created < ?2 AND COALESCE(c.verdict,'') <> 'reject' AND c.relation <> 'merge' ORDER BY c.support DESC, c.id",
        params![since, until],
    )?;
    let mut topics: Vec<(String, Vec<Value>)> = vec![];
    for c in claims {
        let topic = c["topic"].as_str().unwrap_or("").to_string();
        let rel = rel_label(c["relation"].as_str().unwrap_or(""), en);
        let detail = c["detail"].as_str().unwrap_or("");
        let detail = if rel.is_empty() { cut(detail, 300) } else { format!("{rel} #{}「{}」。{}", c["prev_id"], cut(c["prev_title"].as_str().unwrap_or(""), 40), cut(detail, 240)) };
        let ev: Vec<Value> = serde_json::from_str::<Vec<Value>>(c["evidence"].as_str().unwrap_or("[]")).unwrap_or_default().into_iter().take(3).collect();
        let item = json!({ "title": c["title"], "detail": detail, "tag": topic, "evidence": ev, "src": { "type": "claim", "id": c["id"], "topic": c["topic_id"] } });
        match topics.iter_mut().find(|t| t.0 == topic) {
            Some(t) => t.1.push(item),
            None => topics.push((topic, vec![item])),
        }
    }
    topics.sort_by_key(|t| std::cmp::Reverse(t.1.len()));
    // 每个主题只列前几条，记下这一期一共几条（界面写「5 / 15 · 去主题看全部」）
    for (_, list) in topics {
        let of = list.len();
        out.extend(list.into_iter().take(TOPIC_MAX).map(|mut e| {
            e["src"]["of"] = json!(of);
            e
        }));
    }
    // ② 各件事：一件事这一期从哪个状态到了哪个状态，带最后那句原话
    let evs = store::rows(
        db,
        &format!(
            "SELECT i.id, i.title, i.kind, i.project_id, COALESCE(p.name,'') AS project, e.from_status, e.to_status, e.quote, e.platform, e.kind AS ek, e.ref_id
             FROM work_events e JOIN work_items i ON i.id = e.item_id LEFT JOIN work_projects p ON p.id = i.project_id
             WHERE e.created >= ?1 AND e.created < ?2 AND e.applied = 1 AND i.dismissed = 0 AND {} ORDER BY e.id",
            crate::work::ACTIVE
        ),
        params![since, until],
    )?;
    let mut items: Vec<(i64, Value, Option<String>, String)> = vec![];
    for e in &evs {
        let id = e["id"].as_i64().unwrap_or(0);
        let to = e["to_status"].as_str().unwrap_or("").to_string();
        match items.iter_mut().find(|x| x.0 == id) {
            Some(x) => (x.1, x.3) = (Value::Object(e.clone()), to),
            None => items.push((id, Value::Object(e.clone()), e["from_status"].as_str().map(String::from), to)),
        }
    }
    let mut by_project: Vec<(String, Vec<Value>)> = vec![];
    for (id, e, from, to) in items {
        let st = |s: &str| crate::work::status_label(s, en);
        let k = kind_label(e["kind"].as_str().unwrap_or(""), en);
        let detail = match (from.as_deref(), en) {
            (None, false) => format!("新{k}{}", if st(&to).is_empty() { String::new() } else { format!("：{}", st(&to)) }),
            (None, true) => format!("New {}", k.to_lowercase()),
            (Some(f), _) => format!("{k}：{} → {}", st(f), st(&to)),
        };
        let tag = match (e["project"].as_str().filter(|n| !n.is_empty()), en) {
            (Some(n), true) => format!("Project · {n}"),
            (Some(n), false) => format!("项目 · {n}"),
            (None, true) => "Not in a project".into(),
            (None, false) => "未归属".to_string(),
        };
        let quote = e["quote"].as_str().unwrap_or("");
        // 有出处的原话才算依据；人和 AI 随手记的一句没有来源可点
        let ev = if quote.is_empty() || e["ref_id"].is_null() { json!([]) } else { json!([{ "platform": e["platform"], "kind": e["ek"], "id": e["ref_id"], "quote": quote }]) };
        let item = json!({ "title": e["title"], "detail": detail, "tag": tag, "evidence": ev, "src": { "type": "work", "id": id, "project": e["project_id"] } });
        match by_project.iter_mut().find(|t| t.0 == tag) {
            Some(t) => t.1.push(item),
            None => by_project.push((tag, vec![item])),
        }
    }
    out.extend(by_project.into_iter().flat_map(|t| t.1.into_iter().take(GROUP_MAX)));
    // ③ 其他值得看的：知识更新时挑出、没归进任何主题的
    let tag = if en { "Also worth a look" } else { "其他值得看的" };
    for o in store::rows(
        db,
        "SELECT l.platform, l.kind, l.id, l.note, e.data FROM kb_links l JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
         WHERE l.topic_id = 0 AND l.removed = 0 AND l.ts >= ?1 AND l.ts < ?2 ORDER BY l.ts LIMIT ?3",
        params![since, until, GROUP_MAX as i64],
    )? {
        let d: Value = serde_json::from_str(o["data"].as_str().unwrap_or("{}")).unwrap_or_default();
        let text = crate::insights::s(&d, &["title", "content", "desc"]).replace(['\n', '\r'], " ");
        let note = o["note"].as_str().unwrap_or("").trim();
        let r = json!({ "platform": o["platform"], "kind": o["kind"], "id": o["id"] });
        let mut q = r.clone();
        q["quote"] = json!(cut(&text, 120));
        out.push(json!({ "title": if note.is_empty() { cut(&text, 60) } else { note.to_string() }, "detail": "", "tag": tag, "evidence": [q], "src": { "type": "other", "ref": r } }));
    }
    // ④ 每月：反复出现的（原月度回顾那一块，不用 AI）
    if let Some((a, b)) = month {
        let tag = if en { "Kept coming up" } else { "反复出现的" };
        for x in crate::kb::repeated(db, a, b)?.into_iter().take(10) {
            let mut q = x["ref"].clone();
            q["quote"] = json!(cut(x["title"].as_str().unwrap_or(""), 120));
            let detail = if en { format!("{}× in {} places", x["n"], x["sources"]) } else { format!("{} 次 · {} 个出处", x["n"], x["sources"]) };
            out.push(json!({ "title": x["title"], "detail": detail, "tag": tag, "evidence": [q], "src": { "type": "repeat" } }));
        }
    }
    // ⑤ 定时分析：这一期按期自动跑完的需求 / 痛点 / 评论总结，每次最多列前几条（标记有误的不列），点了去那次分析
    for j in store::rows(
        db,
        "SELECT id, title FROM insight_jobs WHERE json_extract(scope,'$.watch') IS NOT NULL AND status = 'done' AND updated >= ?1 AND updated < ?2 ORDER BY id",
        params![since, until],
    )? {
        let jid = j["id"].as_i64().unwrap_or(0);
        let tag = if en { format!("Scheduled analysis · {}", j["title"].as_str().unwrap_or("")) } else { format!("定时分析 · {}", j["title"].as_str().unwrap_or("")) };
        let list = store::rows(
            db,
            "SELECT i.title, i.detail, i.evidence FROM insight_items i WHERE i.job_id = ?1
             AND NOT EXISTS (SELECT 1 FROM insight_verdicts v WHERE v.job_id = i.job_id AND v.title = i.title AND v.verdict = 'reject') ORDER BY i.rank",
            [jid],
        )?;
        let of = list.len();
        for it in list.into_iter().take(TOPIC_MAX) {
            let ev: Vec<Value> = serde_json::from_str::<Vec<Value>>(it["evidence"].as_str().unwrap_or("[]")).unwrap_or_default().into_iter().take(3).collect();
            out.push(json!({ "title": it["title"], "detail": cut(it["detail"].as_str().unwrap_or(""), 300), "tag": tag, "evidence": ev, "src": { "type": "insight", "job": jid, "of": of } }));
        }
    }
    // ⑥ 升温的东西（跨平台三期）：确认过的事物这一期被提到的条数，比上一期同样长的一段多出一倍以上、至少 3 条；
    //    读对象层的关联表（调用方先 objects::ensure），最多 5 个，每个带最近 3 条出处
    out.extend(rising(db, since, until, en)?);
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert(e["title"].as_str().unwrap_or("").to_string()));
    Ok(out)
}

/// 内容自己的时间：有发布时间（秒或毫秒）用它，没有用第一次采到的时间。不用「最后看到」——重看一遍、批量读入都会把它刷成现在
const AT: &str = "(CASE WHEN CAST(json_extract(e.data,'$.create_time') AS INTEGER) BETWEEN 1000000000 AND 4000000000 THEN CAST(json_extract(e.data,'$.create_time') AS INTEGER)
                   WHEN CAST(json_extract(e.data,'$.create_time') AS INTEGER) > 1000000000000 THEN CAST(json_extract(e.data,'$.create_time') AS INTEGER) / 1000 ELSE e.first_seen END)";

pub(crate) fn rising(db: &Connection, since: i64, until: i64, en: bool) -> rusqlite::Result<Vec<Value>> {
    let prev = since - (until - since);
    let rows = store::rows(
        db,
        &format!(
            "SELECT t.id, t.name, sum(m.at >= ?1 AND m.at < ?2) AS now_n, sum(m.at >= ?3 AND m.at < ?1) AS prev_n,
                    count(DISTINCT CASE WHEN m.at >= ?1 AND m.at < ?2 THEN m.platform END) AS plats
             FROM (SELECT l.obj, l.platform, {AT} AS at FROM obj_links l JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id WHERE l.obj LIKE 'thing:%') m
             JOIN things t ON m.obj = 'thing:' || t.id AND t.state = 'confirmed'
             GROUP BY t.id HAVING now_n >= 3 AND now_n >= 2 * prev_n ORDER BY now_n - prev_n DESC LIMIT 5"
        ),
        params![since, until, prev],
    )?;
    let tag = if en { "Heating up" } else { "升温的东西" };
    let mut out = vec![];
    for r in rows {
        let id = r["id"].as_i64().unwrap_or(0);
        let (n, p, k) = (r["now_n"].as_i64().unwrap_or(0), r["prev_n"].as_i64().unwrap_or(0), r["plats"].as_i64().unwrap_or(0));
        let ev: Vec<Value> = store::rows(
            db,
            &format!(
                "SELECT l.platform, l.kind, l.id, coalesce(json_extract(e.data,'$.title'), substr(coalesce(json_extract(e.data,'$.content'), json_extract(e.data,'$.text'), ''), 1, 120)) AS quote
                 FROM obj_links l JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
                 WHERE l.obj = ?1 AND {AT} >= ?2 AND {AT} < ?3 ORDER BY {AT} DESC LIMIT 3"
            ),
            params![format!("thing:{id}"), since, until],
        )?
        .into_iter()
        .map(Value::Object)
        .collect();
        let detail = if en { format!("Mentioned {n} times this period (previous: {p}), on {k} platforms") } else { format!("这一期被提到 {n} 次（上一期 {p} 次），{k} 个平台") };
        out.push(json!({ "title": r["name"], "detail": detail, "tag": tag, "evidence": ev, "src": { "type": "rising", "thing": id } }));
    }
    Ok(out)
}

/// 程序写的开头一句：几个主题有新方案、几件事有变化、几条其他值得看的
fn count_line(items: &[Value], en: bool) -> String {
    let of = |t: &'static str| items.iter().filter(move |e| e["src"]["type"] == t);
    let topics = of("claim").filter_map(|e| e["tag"].as_str()).collect::<HashSet<_>>().len();
    let (work, other, scheduled, rising) = (of("work").count(), of("other").count(), of("insight").count(), of("rising").count());
    let parts: Vec<String> = [
        (topics, if en { format!("{topics} topics have new solutions") } else { format!("{topics} 个主题有新方案") }),
        (work, if en { format!("{work} work items changed") } else { format!("{work} 件事有变化") }),
        (scheduled, if en { format!("{scheduled} findings from scheduled analyses") } else { format!("{scheduled} 条定时分析的结论") }),
        (rising, if en { format!("{rising} things heating up") } else { format!("{rising} 个东西在升温") }),
        (other, if en { format!("{other} more worth a look") } else { format!("{other} 条其他值得看的") }),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(_, s)| s)
    .collect();
    if parts.is_empty() {
        return if en { "Things that kept coming up this month".into() } else { "这个月反复出现的".into() };
    }
    parts.join(if en { "; " } else { "，" })
}

const LEAD: [&str; 2] = [
    "下面是用户这一期简报的条目，每行「分组 · 标题」。写一句话（不超过 60 字）告诉他这一期最值得注意的变化。只用条目里的事实，不加条目里没有的事；不要列表、不要引号、不要开场白，只回这一句。",
    "Below are the items of the user's brief for this period, one per line as \"group · title\". Write one sentence (under 35 words) telling them the most notable change this period. Use only facts from the items, add nothing else; no list, no quotes, no preamble — reply with that sentence only.",
];

/// 开头一句：模型已同意时让快速模型写；失败或没配模型用程序那句。返回 (开头一句, 处理方)
fn lead(app: &Shared, items: &[Value], en: bool) -> (String, String, &'static str) {
    let fallback = (count_line(items, en), "program".to_string());
    let cfg = {
        let db = app.db();
        crate::llm::config(&db).ok().filter(|c| crate::llm::consented(&db, c))
    };
    let (Some(cfg), Ok(rt)) = (cfg, tokio::runtime::Handle::try_current()) else { return (fallback.0, fallback.1, "no_model") };
    let list = items.iter().map(|e| format!("{} · {}", e["tag"].as_str().unwrap_or(""), e["title"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n");
    match rt.block_on(crate::llm::chat(&cfg, &cfg.model_fast, LEAD[en as usize], &cut(&list, 8000))) {
        Ok(s) if !s.trim().is_empty() => (cut(s.trim().trim_matches(['「', '」', '"']), 120), format!("builtin:{}", cfg.model_fast), "model"),
        Ok(_) => (fallback.0, fallback.1, "empty_model"),
        Err(_) => {
            crate::elog!("[nuttle] 简报开头一句没写成，用程序那句");
            (fallback.0, fallback.1, "model_failed")
        }
    }
}

/// Read the same range used for a manual edition. This does not trigger the
/// knowledge updater, invoke a model, advance the cursor or enqueue a push.
pub(crate) fn preview(db: &Connection, b: &Value) -> Result<Value, String> {
    let mut c = config(db);
    let t = match b["time"].as_str() {
        Some(raw) => NaiveTime::parse_from_str(raw, "%H:%M").map_err(|_| "时间格式为 HH:MM / Enter HH:MM")?,
        None => time_of(&c),
    };
    c["time"] = json!(t.format("%H:%M").to_string());
    if b["freqs"].is_array() { c["freqs"] = b["freqs"].clone(); }
    let freqs = c["freqs"].as_array().ok_or("请选择频率 / Choose frequency")?;
    if freqs.is_empty() || freqs.len()>3 || freqs.iter().any(|f|!FREQS.iter().any(|(k,_)| f==k)) {
        return Err("请选择有效频率 / Choose valid frequencies".into());
    }
    let nowl = Local::now();
    let until = nowl.timestamp() + 1;
    let en = store::setting(db, "ui_lang", "zh") == "en";
    let mut ranges = Vec::new();
    for (freq, _) in FREQS {
        if !freqs.iter().any(|x| x==freq) {continue}
        let start = period_start(freq, t, nowl);
        let next = if start > nowl { start } else {
            let day = match freq {
                "week"=>start.date_naive()+Days::new(7),
                "month"=>start.date_naive().checked_add_months(Months::new(1)).unwrap_or_else(||start.date_naive()),
                _=>start.date_naive()+Days::new(1)
            };
            at(day,t,nowl)
        };
        let (from,_,_) = window(&c, freq, nowl, en);
        let since = if freq=="day" {from} else {c[last_key(freq)].as_i64().filter(|t|*t>0).unwrap_or(from)};
        let items = assemble(db,since,until,(freq=="month").then_some((since,until)),en).map_err(|_|"资料暂时不可用 / Source unavailable")?;
        let sample: Vec<_> = items.iter().take(5).map(|v|json!({"title":v["title"],"tag":v["tag"]})).collect();
        ranges.push(json!({"freq":freq,"since":since,"until":until,"sample":sample,"count":items.len(),
            "next":next.timestamp(),"due":due(&c,freq,nowl),"waiting":c["pending"][freq].is_i64(),"report":c["reports"][freq]}));
    }
    let source_errors = store::count(db, "SELECT COUNT(*) FROM work_convos WHERE enabled=1 AND trim(COALESCE(last_error,''))<>''", [])
        .map_err(|_|"来源状态不可用 / Source status unavailable")?;
    let latest = db.query_row("SELECT status FROM kb_runs ORDER BY id DESC LIMIT 1", [], |r|r.get::<_,String>(0))
        .optional().map_err(|_|"更新记录不可用 / Knowledge history unavailable")?;
    Ok(json!({"ranges":ranges,"time":c["time"],"enabled":c["enabled"],"mode":crate::tasks::mode(db,"digest"),
        "sourceErrors":source_errors,"knowledge":latest,"through":crate::kb::config(db)["last_until"],
        "offset":nowl.format("%:z").to_string(),"revision":c["revision"]}))
}

/// 出一份简报：知识没更新到就先更新、等它（排一个待办，下一分钟接着）；然后拼条目，没有变化就不出。
/// manual：「现在出一份」，知识要更新到点的这一刻；到点的只要更新到这一期开始。返回 {created, job_id?, waiting?, message}
pub fn run_once(app: &Shared, freq: &str, manual: bool) -> Result<Value, String> {
    issue(app, freq, manual, None)
}

// A queued tick must still be due when it reaches the worker.
fn issue(app: &Shared, freq: &str, manual: bool, scheduled: Option<&Value>) -> Result<Value, String> {
    let (c, en) = {
        let db = app.db();
        (config(&db), store::setting(&db, "ui_lang", "zh") == "en")
    };
    let nowl = Local::now();
    if let Some(plan) = scheduled {
        if plan["revision"] != c["revision"] || (!due(&c, freq, nowl) && c["pending"][freq].is_null()) {
            return Ok(json!({"created":false,"message":"简报计划已更新，跳过本次执行"}));
        }
    }
    let current = |db: &Connection| -> Result<Value, String> {
        let fresh = config(db);
        if fresh["revision"] != c["revision"] || fresh[last_key(freq)] != c[last_key(freq)] ||
            fresh["pending"][freq] != c["pending"][freq] {
            return Err("简报设置或进度已变化，请刷新 / Brief changed. Refresh.".into());
        }
        Ok(fresh)
    };
    // 等知识更新到哪一刻：手动的是点的那一刻，到点的是这一期开始
    let start = c["pending"][freq].as_i64().unwrap_or_else(|| if manual { now() } else { period_start(freq, time_of(&c), nowl).timestamp().min(now()) });
    if !ready(app, start) {
        let db = app.db();
        let mut fresh = current(&db)?;
        fresh["pending"][freq] = json!(start);
        store::set_setting(&db, "digest", &fresh.to_string()).map_err(|e| e.to_string())?;
        return Ok(json!({ "created": false, "waiting": true, "message": "请先更新知识，更新后自动生成本期简报" }));
    }
    let (from, to, title) = window(&c, freq, nowl, en);
    let since = match freq {
        "day" => from,
        _ => c[last_key(freq)].as_i64().filter(|t| *t > 0).unwrap_or(from),
    };
    // 一期接一期不重不漏：这一份截到 until（不含），下一份从 until 起
    let until = now() + 1;
    // 手动出的：标题与「反复出现的」都按实际覆盖的日子；到点出的按上一期整段
    let (title, month) = if manual && freq != "day" { (span_title(freq, since, en), (since, until)) } else { (title, (from, to)) };
    // 「升温的东西」读对象层关联表，先让它跟上
    if let Err(e) = crate::objects::ensure(app) {
        crate::elog!("[nuttle] 简报前更新关联表失败（升温的东西会少）：{e}");
    }
    let items = {
        let db = app.reader().map_err(|e| e.to_string())?;
        assemble(&db, since, until, (freq == "month").then_some(month), en).map_err(|e| e.to_string())?
    };
    let record = |db: &Connection, mut fresh: Value, id: Option<i64>, status: &str| -> rusqlite::Result<()> {
        fresh[last_key(freq)] = json!(until);
        if let Some(p) = fresh["pending"].as_object_mut() { p.remove(freq); }
        fresh["reports"][freq] = json!({"job":id,"from":since,"until":until,"items":items.len(),"manual":manual,"lead":status});
        store::set_setting(db, "digest", &fresh.to_string())
    };
    if items.is_empty() {
        let db = app.db();
        record(&db, current(&db)?, None, "no_content").map_err(|e| e.to_string())?;
        return Ok(json!({ "created": false, "message": if freq == "day" { "上次之后，主题和在做都没有变化" } else { "这一期主题和在做都没有变化" } }));
    }
    let id = crate::tasks::track_sync(app, "digest", if manual { "ui" } else { "auto" }, &title, || {
        current(&app.db())?;
        let (headline, by, status) = lead(app, &items, en);
        let db = app.db();
        let fresh = current(&db)?;
        crate::insights::insert_brief_with(&db, &title, &headline, &by, &items, |db, id| {
            record(db, fresh, Some(id), status)
        }).map_err(|e| e.to_string())
    }, |_| format!("{title} 已生成"))?;
    Ok(json!({ "created": true, "job_id": id, "message": "简报已生成" }))
}

// ---- 定时分析（第一个新增的常驻自动化，归付费）----
// 需求 / 痛点 / 评论总结可以「盯着这个范围、按期自动跑、只看新增」：每期取上次之后新进来的内容建一个洞察任务，用你的模型跑，
// 上一期的结论交给模型（只写新的或有变化的）；跑完的结论进这一期简报的「定时分析」一节。默认每周（周一，简报的时间）。

const WATCHES: &str = "insight_watches";

pub fn watches(db: &Connection) -> Vec<Value> {
    serde_json::from_str(&store::setting(db, WATCHES, "[]")).unwrap_or_default()
}

fn save_watches(db: &Connection, ws: &[Value]) -> rusqlite::Result<()> {
    store::set_setting(db, WATCHES, &json!(ws).to_string())
}

/// 这个分析属于哪条定时：它自己开的，或它就是定时跑出来的那一期
fn watch_index(ws: &[Value], job: i64, scope: &Value) -> Option<usize> {
    ws.iter().position(|w| w["job"] == job || (scope["watch"].is_i64() && w["id"] == scope["watch"]))
}

pub fn watching(db: &Connection, job: i64, scope: &Value) -> bool {
    watch_index(&watches(db), job, scope).is_some()
}

/// 开 / 关定时（每周）。范围沿用这次分析的平台、关键词、关注、收藏，时间换成「上次之后新进来的」；勾选的几条内容不会再变，不能定时
pub fn set_watch(db: &Connection, job: i64, on: bool) -> Result<Value, String> {
    let (scenario, scope, title): (String, String, String) = db
        .query_row("SELECT scenario, scope, title FROM insight_jobs WHERE id=?1", [job], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|_| format!("分析 {job} 不存在"))?;
    let scope: Value = serde_json::from_str(&scope).unwrap_or_else(|_| json!({}));
    let mut ws = watches(db);
    let at = watch_index(&ws, job, &scope);
    if !on {
        if let Some(i) = at {
            ws.remove(i);
            save_watches(db, &ws).map_err(|e| e.to_string())?;
        }
        return Ok(json!({ "watching": false }));
    }
    if at.is_some() {
        return Ok(json!({ "watching": true }));
    }
    if scenario == "brief" {
        return Err("简报本身就按期出".into());
    }
    if scope["items"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err("勾选的几条内容不会再变，无法定时；请改用平台、关键词或关注划定范围".into());
    }
    let mut sc = scope;
    if let Some(o) = sc.as_object_mut() {
        for k in ["days", "since", "until", "items", "fresh", "watch"] {
            o.remove(k);
        }
    }
    let id = ws.iter().filter_map(|w| w["id"].as_i64()).max().unwrap_or(0) + 1;
    ws.push(json!({ "id": id, "job": job, "scenario": scenario, "scope": sc, "title": title, "freq": "week", "last": now(), "created": now() }));
    save_watches(db, &ws).map_err(|e| e.to_string())?;
    Ok(json!({ "watching": true }))
}

/// 到点没有：这一期已经开始（每周 = 本周一简报的时间），上次跑在这一期开始之前
fn watch_due(w: &Value, c: &Value, nowl: DateTime<Local>) -> bool {
    let start = period_start(w["freq"].as_str().unwrap_or("week"), time_of(c), nowl).timestamp();
    nowl.timestamp() >= start && w["last"].as_i64().unwrap_or(0) < start
}

/// 模型可用时才跑得了
fn watch_model(db: &Connection) -> Option<crate::llm::Cfg> {
    crate::llm::config(db).ok().filter(|c| crate::llm::consented(db, c))
}

/// 有到点、跑得了的定时分析还没跑，或模型正在跑分析：简报先等它们，结论进这一期
fn watches_pending(db: &Connection) -> bool {
    if crate::insights::busy() {
        return true;
    }
    let c = config(db);
    // 「洞察」没开自动时定时分析不会跑，简报不等它
    crate::tasks::mode(db, "insight") == "auto" && watch_model(db).is_some() && watches(db).iter().any(|w| watch_due(w, &c, Local::now()))
}

/// 每分钟：取一条到点的，建任务、用你的模型跑（模型一次只跑一个，其余下一分钟接着）。上次之后没有新内容就只记一下、不跑
fn watch_tick(app: &Shared) {
    if crate::insights::busy() {
        return;
    }
    // 有到点的才问「自动任务」里「洞察」那一档（gate 自己拿库锁，先放掉这里的）
    let due = {
        let db = app.db();
        let c = config(&db);
        watch_model(&db).is_some() && watches(&db).iter().any(|w| watch_due(w, &c, Local::now()))
    };
    if !due || !crate::tasks::gate(app, "insight", "跑设了定时的分析") {
        return;
    }
    let db = app.db();
    let Some(cfg) = watch_model(&db) else { return };
    let (c, en) = (config(&db), store::setting(&db, "ui_lang", "zh") == "en");
    let nowl = Local::now();
    let mut ws = watches(&db);
    let Some(i) = ws.iter().position(|w| watch_due(w, &c, nowl)) else { return };
    let mut scope = ws[i]["scope"].clone();
    scope["since"] = json!(ws[i]["last"].as_i64().unwrap_or(0));
    scope["fresh"] = json!(true);
    scope["watch"] = ws[i]["id"].clone();
    let (scenario, title) = (ws[i]["scenario"].as_str().unwrap_or("").to_string(), ws[i]["title"].as_str().unwrap_or("").to_string());
    let t = now();
    let made = crate::insights::count(&db, &scope).and_then(|n| {
        if n.0 + n.1 == 0 {
            return Ok(None);
        }
        crate::insights::create(&db, &scenario, &scope, &format!("{title} · {}", nowl.format("%m-%d")), n).map(Some)
    });
    // 任务建成了（或这一期没新内容）才推进：建不成时原来照样推进，那一期的内容永远不会分析。
    // 建成了没开始的任务留在列表里可以手动开始，不重建
    if made.is_ok() {
        ws[i]["last"] = json!(t);
        if let Err(e) = save_watches(&db, &ws) {
            crate::elog!("[nuttle] 定时分析没记下这一期：{e}");
        }
    }
    drop(db);
    match made {
        Ok(Some(id)) => {
            if let Err(e) = crate::api::spawn_builtin(app, id, cfg, en, "auto") {
                crate::elog!("[nuttle] 定时分析 {id} 没开始：{e}");
            }
        }
        Ok(None) => crate::slog!("[nuttle] 定时分析「{title}」：上次之后没有新内容"),
        Err(e) => crate::elog!("[nuttle] 定时分析「{title}」没建成：{e}"),
    }
}

/// 后台：启动时收尾上次没编完的知识更新、接过旧的自动更新开关；之后每分钟看一次三种频率到点没有、有没有排着的
pub async fn run(app: Shared) {
    let _ = store::with_db(&app, |db| {
        adopt_kb_auto(db);
        crate::kb::recover(db)
    })
    .await;
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        crate::api::desk::briefs::run_due(&app).await;
        // 一轮的检查与拼简报都是阻塞活（查库），放阻塞线程
        let a = app.clone();
        tokio::task::spawn_blocking(move || {
            // 定时分析先跑：简报等它们跑完，结论进同一期
            watch_tick(&a);
            for (f, _) in FREQS {
                let c = config(&a.db());
                if !due(&c, f, Local::now()) && c["pending"][f].is_null() {
                    continue;
                }
                // 「自动任务」里「简报」没开自动：到点也不出（手动出的不受影响）
                if !crate::tasks::gate(&a, "digest", "到点出简报") {
                    continue;
                }
                match issue(&a, f, false, Some(&c)) {
                    Ok(r) => crate::slog!("[nuttle] 简报（{f}）：{}", r["message"].as_str().unwrap_or("")),
                    Err(e) => crate::elog!("[nuttle] 简报（{f}）失败：{e}"),
                }
            }
        })
        .await
        .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_once_a_day_after_time() {
        let at = |h, m| Local.with_ymd_and_hms(2026, 10, 20, h, m, 0).unwrap();
        let mut c = json!({ "enabled": true, "time": "08:00", "freqs": ["day"], "last_run": 0 });
        assert!(!due(&c, "day", at(7, 59)), "没到点");
        assert!(due(&c, "day", at(8, 0)));
        c["last_run"] = json!(at(8, 1).timestamp());
        assert!(!due(&c, "day", at(20, 0)), "今天出过了");
        c["last_run"] = json!(at(8, 1).timestamp() - 86400);
        assert!(due(&c, "day", at(9, 0)), "昨天出过，今天到点了");
        assert!(!due(&c, "week", at(9, 0)), "没选每周");
        c["enabled"] = json!(false);
        assert!(!due(&c, "day", at(9, 0)), "关着");
    }

    /// 定时分析——勾选的不能定时；到点判断；跑完的结论进简报「定时分析」一节，标记有误的不列
    #[test]
    fn scheduled_analysis_watch_and_brief_section() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let job = |scope: Value| {
            db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated) VALUES ('demand','需求发现 · 小红书',?1,'done',1,1)", [scope.to_string()]).unwrap();
            db.last_insert_rowid()
        };
        let picked = job(json!({ "items": [{ "platform": "x", "kind": "post", "id": "1" }] }));
        assert!(set_watch(&db, picked, true).is_err(), "勾选的不能定时");
        let src = job(json!({ "platforms": ["xiaohongshu"], "keywords": ["露营"], "days": 30 }));
        assert_eq!(set_watch(&db, src, true).unwrap()["watching"], true);
        let w = &watches(&db)[0];
        assert_eq!((w["scope"]["days"].is_null(), w["scope"]["keywords"][0].as_str()), (true, Some("露营")), "时间去掉，范围留着");
        // 到点：周一 08:00 起，上次在这之前
        let c = json!({ "time": "08:00" });
        let mon = |h| Local.with_ymd_and_hms(2026, 10, 26, h, 0, 0).unwrap();
        let mut w = w.clone();
        w["last"] = json!(mon(9).timestamp() - 3 * 86400);
        assert!(!watch_due(&w, &c, mon(7)), "周一没到点");
        assert!(watch_due(&w, &c, mon(9)));
        w["last"] = json!(mon(8).timestamp() + 60);
        assert!(!watch_due(&w, &c, mon(10)), "这一期跑过了");
        // 定时跑出来的一期：结论进简报，标记有误的不列；它也算「在定时」
        let run = job(json!({ "platforms": ["xiaohongshu"], "watch": 1, "since": 1, "fresh": true }));
        assert!(watching(&db, run, &json!({ "watch": 1 })));
        for (r, t) in [(1, "想要更轻的帐篷"), (2, "嫌贵")] {
            db.execute("INSERT INTO insight_items (job_id, rank, title, detail, evidence) VALUES (?1,?2,?3,'说明','[]')", params![run, r, t]).unwrap();
        }
        db.execute("INSERT INTO insight_verdicts (job_id, title, verdict, note, at) VALUES (?1,'嫌贵','reject','',1)", [run]).unwrap();
        let items = assemble(&db, 0, 10, None, false).unwrap();
        let mine: Vec<&str> = items.iter().filter(|e| e["src"]["type"] == "insight").map(|e| e["title"].as_str().unwrap()).collect();
        assert_eq!(mine, vec!["想要更轻的帐篷"]);
        assert!(count_line(&items, false).contains("1 条定时分析的结论"));
        assert_eq!(set_watch(&db, run, false).unwrap()["watching"], false, "在跑出来的那一期上也能关");
        assert!(watches(&db).is_empty());
    }

    /// 每周一、每月 1 号到点；关机错过了开机补上；一期只出一次；标题是上一期整段
    #[test]
    fn weekly_and_monthly_periods() {
        // 是周三
        let wed = Local.with_ymd_and_hms(2026, 10, 21, 9, 0, 0).unwrap();
        let t = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let ymd = |d: DateTime<Local>| d.format("%Y-%m-%d %H:%M").to_string();
        assert_eq!(ymd(period_start("week", t, wed)), "2026-10-19 08:00");
        assert_eq!(ymd(prev_start("week", period_start("week", t, wed))), "2026-10-12 08:00");
        assert_eq!(ymd(period_start("month", t, wed)), "2026-10-01 08:00");
        assert_eq!(ymd(prev_start("month", period_start("month", t, Local.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).unwrap()))), "2025-12-01 08:00", "跨年");
        let mut c = json!({ "enabled": true, "time": "08:00", "freqs": ["day", "week", "month"], "last_week": 0, "last_month": 0 });
        assert!(due(&c, "week", wed) && due(&c, "month", wed), "周一、1 号错过了，开机补上");
        c["last_week"] = json!(Local.with_ymd_and_hms(2026, 10, 19, 8, 5, 0).unwrap().timestamp());
        assert!(!due(&c, "week", wed), "这周出过了");
        assert!(!due(&c, "week", Local.with_ymd_and_hms(2026, 10, 26, 7, 59, 0).unwrap()), "下周一没到点");
        assert!(due(&c, "week", Local.with_ymd_and_hms(2026, 10, 26, 8, 0, 0).unwrap()));
        let (since, until, title) = window(&c, "week", wed, false);
        assert_eq!((since, until, title.as_str()), (Local.with_ymd_and_hms(2026, 10, 12, 8, 0, 0).unwrap().timestamp(), Local.with_ymd_and_hms(2026, 10, 19, 8, 0, 0).unwrap().timestamp(), "每周简报 10月12日–10月18日"));
        assert_eq!(window(&c, "month", wed, false).2, "每月简报 2026年9月");
        assert_eq!(window(&c, "month", wed, true).2, "Monthly brief Sep 2026");
    }

    fn app(tag: &str) -> (store::TempDir, Shared) {
        let dir = std::env::temp_dir().join(format!("nuttle-digest-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (store::TempDir(dir.clone()), std::sync::Arc::new(store::open(dir).unwrap()))
    }

    #[test]
    fn paused_schedule_cannot_resume_an_old_tick() {
        let (_dir, a) = app("paused_schedule");
        let queued = save(&a.db(), &json!({"enabled":true,"time":"00:00"})).unwrap();
        let off = save(&a.db(), &json!({"enabled":false,"revision":queued["revision"]})).unwrap();
        assert!(save(&a.db(), &json!({"enabled":true,"revision":queued["revision"]})).is_err());
        let result = issue(&a, "day", false, Some(&queued)).unwrap();
        assert_eq!(result["created"], false);
        assert_eq!(config(&a.db()), off);
    }

    /// TC-IN-45：简报由程序拼——各主题新的方案（判不对的不列、带取代了哪条）、事项的状态变化（只算参与的会话与人建的待办）、
    /// 其他值得看的（判不对的不列）、每月的反复出现；没有变化不出；不读原文，知识没更新、也没配模型时照样出
    #[test]
    fn brief_assembles_groups() {
        let (_rm, a) = app("b");
        let t0 = now() - 100;
        assert_eq!(run_once(&a, "week", true).unwrap()["created"], false, "什么变化都没有：不出");
        {
            let db = a.db();
            db.execute("INSERT INTO kb_topics (id, name, created, updated) VALUES (1,'本地大模型',1,1),(2,'露营',1,1)", []).unwrap();
            let claim = |topic: i64, title: &str, rel: &str, prev: Option<i64>, verdict: Option<&str>, created: i64| {
                db.execute(
                    "INSERT INTO kb_claims (topic_id, title, detail, relation, prev_id, verdict, valid_from, evidence, created, updated) VALUES (?1,?2,'说明',?3,?4,?5,1,?6,?7,?7)",
                    params![topic, title, rel, prev, verdict, json!([{ "platform": "reddit", "kind": "post", "id": "p1", "quote": "35 tok/s" }]).to_string(), created],
                )
                .unwrap();
                db.last_insert_rowid()
            };
            let old = claim(1, "Qwen 3.6 35 tok/s", "new", None, None, 1);
            claim(1, "Qwen 3.8 快三成", "improve", Some(old), None, t0);
            claim(1, "判过不对的", "new", None, Some("reject"), t0);
            claim(2, "天幕选 3x3", "new", None, None, t0);
            claim(2, "上期的", "new", None, None, t0 - 86400 * 9);
            claim(1, "合并出来的", "merge", Some(old), None, t0);
            db.execute("INSERT INTO kb_topics (id, name, created, updated) VALUES (3,'多',1,1)", []).unwrap();
            for i in 0..7 {
                claim(3, &format!("多 {i}"), "new", None, None, t0);
            }
            // 事项：参与的会话里一件从提出到交付；不参与的会话里的不算
            crate::work::set_convo(&db, &json!({ "platform": crate::work::PLATFORM, "chat_id": "g", "enabled": true, "days": 0, "name": "群" }), true).unwrap();
            for (chat, title) in [("g", "导出 Excel"), ("x", "群友的事")] {
                db.execute("INSERT INTO work_items (platform, chat_id, kind, title, status, created, updated) VALUES (?1,?2,'need',?3,'delivered',1,1)", params![crate::work::PLATFORM, chat, title]).unwrap();
                let id = db.last_insert_rowid();
                for (from, to) in [(None, "raised"), (Some("raised"), "delivered")] {
                    db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, created) VALUES (?1,?2,?3,'ai',?4,'message','m1','导出能用了',1,?5)",
                        params![id, from, to, crate::work::PLATFORM, t0]).unwrap();
                }
            }
            // 其他值得看的：一条留着、一条判过不对
            for (id, removed) in [("o1", 0), ("o2", 1)] {
                db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('reddit','post',?1,'t',?2,1,1)", params![id, json!({ "title": format!("帖子 {id}") }).to_string()]).unwrap();
                db.execute("INSERT INTO kb_links (topic_id, platform, kind, id, by, removed, ts, note) VALUES (0,'reddit','post',?1,'ai',?2,?3,'新模型发布')", params![id, removed, t0]).unwrap();
            }
        }
        let r = run_once(&a, "day", false).unwrap();
        assert_eq!(r["created"], true, "{r}");
        let job = crate::insights::get(&a.db(), r["job_id"].as_i64().unwrap()).unwrap().unwrap();
        let es = job["entries"].as_array().unwrap();
        let got: Vec<(String, String)> = es.iter().map(|e| (e["tag"].as_str().unwrap_or("").into(), e["title"].as_str().unwrap_or("").into())).collect();
        assert_eq!(got.iter().filter(|g| g.0 == "多").count(), 5, "一个主题只列前 5 条");
        assert_eq!(es[0]["src"]["of"], 7, "记下这一期一共几条");
        let got: Vec<(String, String)> = got.into_iter().filter(|g| g.0 != "多").collect();
        let es: Vec<&Value> = es.iter().filter(|e| e["tag"] != "多").collect();
        assert_eq!(got, vec![
            ("本地大模型".into(), "Qwen 3.8 快三成".into()),
            ("露营".into(), "天幕选 3x3".into()),
            ("未归属".into(), "导出 Excel".into()),
            ("其他值得看的".into(), "新模型发布".into()),
        ]);
        assert!(es[0]["detail"].as_str().unwrap().starts_with(&format!("提升 #{}「Qwen 3.6 35 tok/s」", 1)), "{}", es[0]["detail"]);
        assert_eq!(es[2]["detail"], "新需求：已完成", "这一期新出来、已经做完");
        assert_eq!((es[0]["src"]["type"].as_str(), es[3]["src"]["ref"]["id"].as_str()), (Some("claim"), Some("o1")));
        assert_eq!((job["scenario"].as_str(), job["status"].as_str(), job["executor"].as_str()), (Some("brief"), Some("done"), Some("program")));
        assert_eq!(job["headline"], "3 个主题有新方案，1 件事有变化，1 条其他值得看的", "没配模型：程序写开头一句");
        assert!(crate::insights::for_agent(&a.db(), job["id"].as_i64().unwrap(), false).is_err(), "简报没有要你的 AI 处理的");
        assert_eq!(run_once(&a, "day", true).unwrap()["created"], false, "从上一份之后算：没有新变化");
    }

    /// 知识「每周一自动更新」开着的，启动时变成每周简报开着，kb 里的 auto 去掉、只做一次
    #[test]
    fn adopts_kb_auto_and_saves() {
        let (_rm, a) = app("k");
        let db = a.db();
        assert_eq!((config(&db)["time"].as_str(), config(&db)["freqs"].clone()), (Some("08:00"), json!(["day"])), "默认早上 8 点、每天、关着");
        assert_eq!(save(&db, &json!({ "time": "25:00" })).unwrap_err(), "时间格式是 HH:MM，如 08:00");
        assert_eq!(save(&db, &json!({ "freqs": [] })).unwrap_err(), "至少选一种：每天、每周或每月");
        assert!(save(&db, &json!({ "freqs": ["year"] })).unwrap_err().starts_with("频率只能是"));
        let c = save(&db, &json!({ "time": "07:30", "platforms": ["weixin"], "keywords": ["露营"] })).unwrap();
        assert!(c["time"] == "07:30" && c.get("platforms").is_none(), "不再有平台、关键词范围：{c}");
        store::set_setting(&db, "kb", r#"{"auto":true,"last_until":5,"last_auto":3}"#).unwrap();
        adopt_kb_auto(&db);
        assert_eq!((config(&db)["enabled"].clone(), config(&db)["freqs"].clone()), (json!(true), json!(["week"])), "关着的每天不带上");
        assert_eq!(store::setting(&db, "kb", ""), r#"{"last_until":5}"#);
        save(&db, &json!({ "enabled": false })).unwrap();
        adopt_kb_auto(&db);
        assert_eq!(config(&db)["enabled"], false, "只接一次，之后你关了就是关了");
    }

    /// 升温的东西：这一期 ≥ 3 条且 ≥ 上一期 2 倍的事物才列，带最近的出处
    #[test]
    fn rising_things() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute("INSERT INTO things (id, name, kind, state, created, updated) VALUES (1,'Codex','tool','confirmed',1,1),(2,'Kimi','model','confirmed',1,1)", []).unwrap();
        // Codex：上一期 1 条、这一期 4 条（两个平台）；Kimi：上一期 3 条、这一期 4 条（没翻倍）
        for (o, id, p, ts) in [("thing:1", "a", "x", 50), ("thing:1", "b", "x", 150), ("thing:1", "c", "x", 160), ("thing:1", "d", "weixin", 170), ("thing:1", "e", "weixin", 180),
                               ("thing:2", "f", "x", 10), ("thing:2", "g", "x", 20), ("thing:2", "h", "x", 30), ("thing:2", "i", "x", 110), ("thing:2", "j", "x", 120), ("thing:2", "k", "x", 130), ("thing:2", "l", "x", 140)] {
            // 发布时间按 create_time（秒）；关联表里的时间故意写成别的，确认不用它
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen) VALUES (?1,'post',?2,'t',?3,1)",
                       params![p, id, json!({ "title": format!("提到 {id}"), "create_time": 1_700_000_000 + ts }).to_string()]).unwrap();
            db.execute("INSERT INTO obj_links (obj, platform, kind, id, by, ts) VALUES (?1,?2,'post',?3,'ai',999999)", params![o, p, id]).unwrap();
        }
        let r = rising(&db, 1_700_000_100, 1_700_000_200, false).unwrap();
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0]["title"], "Codex");
        assert_eq!(r[0]["detail"], "这一期被提到 4 次（上一期 1 次），2 个平台");
        assert_eq!(r[0]["evidence"][0]["quote"], "提到 e");
        assert_eq!(r[0]["src"]["thing"], 1);
    }
}
