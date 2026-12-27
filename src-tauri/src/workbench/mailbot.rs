//! 邮箱 Bot（的平台 Bot）：「等你回」常驻 + 每天到点出一份邮件简报。
//! 全部按规则从已同步的邮件算（M039 的会话 / 标记字段、M040 的分类），不改邮箱；配了模型且同意过，每个会话多一句话。
//! 简报存 `mail_briefs`；设置 `mailbot` = {time, push: [推送地址 id], last_run}；「不用回」记在 `mailbot_dismissed`。

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Local, NaiveTime, TimeZone};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::insights::cut;
use crate::store::{self, now, Shared};

/// 「等你回」只看最近几天的会话：再早的多半已在别处处理过
const AWAIT_DAYS: i64 = 14;
/// 第一份简报 / 关了很久之后，最多回看多久
const MAX_BACK: i64 = 7 * 86400;
/// 简报每组最多几条
const GROUP_MAX: usize = 20;

pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "mailbot", "{}")).unwrap_or_else(|_| json!({}));
    json!({
        "time": v["time"].as_str().filter(|t| NaiveTime::parse_from_str(t, "%H:%M").is_ok()).unwrap_or("08:00"),
        "push": v["push"].as_array().cloned().unwrap_or_default(),
        "last_run": v["last_run"].as_i64().unwrap_or(0),
    })
}

/// 改时间与推送到哪些地址（默认不推）
pub fn save(db: &Connection, b: &Value) -> Result<Value, String> {
    let mut c = config(db);
    if let Some(t) = b["time"].as_str() {
        NaiveTime::parse_from_str(t, "%H:%M").map_err(|_| "时间格式是 HH:MM，如 08:00")?;
        c["time"] = json!(t);
    }
    if let Some(p) = b["push"].as_array() {
        if p.iter().any(|x| x.as_i64().is_none()) {
            return Err("push 是推送地址 id 的数组".into());
        }
        c["push"] = json!(p);
    }
    store::set_setting(db, "mailbot", &c.to_string()).map_err(|e| e.to_string())?;
    Ok(c)
}

fn dismissed(db: &Connection) -> Map<String, Value> {
    serde_json::from_str(&store::setting(db, "mailbot_dismissed", "{}")).unwrap_or_default()
}

/// 「不用回」：只记在囤囤鼠里（邮箱是只读的）；超过等待期的记录顺手清掉
pub fn dismiss(db: &Connection, id: &str) -> Result<(), String> {
    let mut d = dismissed(db);
    let old = now() - AWAIT_DAYS * 86400;
    d.retain(|_, t| t.as_i64().unwrap_or(0) >= old);
    d.insert(id.to_string(), json!(now()));
    store::set_setting(db, "mailbot_dismissed", &Value::Object(d).to_string()).map_err(|e| e.to_string())
}

/// 一封信里简报用得到的部分
fn slim(id: String, d: &Value) -> Value {
    json!({
        "id": id, "account": d["account"], "thread": d["thread"],
        "from_name": d["author"].as_str().filter(|s| !s.is_empty()).or(d["from"].as_str()).unwrap_or(""),
        "from": d["from"], "subject": d["title"], "at": d["create_time"],
        "text": cut(d["content"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").as_str(), 80),
        "attachments": d["attachments"].as_array().map_or(0, Vec::len),
    })
}

/// 读 since 之后（按发信时间）的邮件：(id, data)
fn mails(db: &Connection, since: i64) -> Vec<(String, Value)> {
    mails_where(db, "json_extract(data, '$.create_time') >= ?1", since)
}

/// 简报用：发信时间在 since 之后的，加上 since 之后才收进来、发信时间不早于 7 天前的（晚到的信：邮箱同步晚了、
/// 断网补收，原来按发信时间切窗口，上一份出的时候还没收到、这一份又嫌它早，两份都没有；自检）
fn mails_brief(db: &Connection, since: i64) -> Vec<(String, Value)> {
    mails_where(db, &format!("(json_extract(data, '$.create_time') >= ?1 OR (first_seen >= ?1 AND json_extract(data, '$.create_time') >= ?1 - {MAX_BACK}))"), since)
}

fn mails_where(db: &Connection, cond: &str, since: i64) -> Vec<(String, Value)> {
    let Ok(mut st) = db.prepare(&format!("SELECT id, data FROM entities WHERE platform = 'mail' AND kind = 'mail' AND {cond} ORDER BY json_extract(data, '$.create_time')")) else {
        return vec![];
    };
    st.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| rows.flatten().map(|(id, d)| (id, serde_json::from_str(&d).unwrap_or(Value::Null))).collect())
        .unwrap_or_default()
}

fn low(d: &Value, k: &str) -> String {
    d[k].as_str().unwrap_or("").to_lowercase()
}

/// 等你回：每个会话（按账户分）的最后一封是对方发的往来信、收件人里有你、没回过、没点「不用回」。最久没回的在前
pub fn awaiting(db: &Connection) -> Vec<Value> {
    let gone = dismissed(db);
    let mut last: BTreeMap<(String, String), (String, Value)> = BTreeMap::new();
    for (id, d) in mails(db, now() - AWAIT_DAYS * 86400) {
        // 按发信时间升序读，后来的覆盖前面的 = 会话最后一封
        last.insert((low(&d, "account"), d["thread"].as_str().unwrap_or(&id).to_string()), (id, d));
    }
    let mut v: Vec<Value> = last
        .into_values()
        .filter(|(id, d)| {
            let (me, from) = (low(d, "account"), low(d, "from"));
            // 收件人按地址逐个比（子串比会让 a@x.com 命中 aa@x.com）
            let to_me = low(d, "to").split(',').any(|x| x.trim() == me);
            d["category"].as_str().unwrap_or("personal") == "personal" && from != me && d["answered"] != true && to_me && !gone.contains_key(id)
        })
        .map(|(id, d)| slim(id, &d))
        .collect();
    v.sort_by_key(|x| x["at"].as_i64().unwrap_or(0));
    v
}

/// 简报覆盖到哪一刻：下一份从这里接着
fn mark_run(db: &Connection, until: i64) -> Result<(), String> {
    let mut c = config(db);
    c["last_run"] = json!(until);
    store::set_setting(db, "mailbot", &c.to_string()).map_err(|e| e.to_string())
}

/// 拼一份简报（不存）：since 之后的信按类型数数；等你回；往来动态（这段时间有新信、又不在等你回里的往来会话）；新附件
fn build(db: &Connection, since: i64) -> Value {
    let all = mails_brief(db, since);
    let mut counts: Map<String, Value> = Map::new();
    let mut accounts = HashSet::new();
    for (_, d) in &all {
        let c = d["category"].as_str().unwrap_or("personal").to_string();
        counts.insert(c.clone(), json!(counts.get(&c).and_then(Value::as_i64).unwrap_or(0) + 1));
        accounts.insert(low(d, "account"));
    }
    let wait = awaiting(db);
    let waiting: HashSet<(String, String)> = wait.iter().map(|w| (low(w, "account"), w["thread"].as_str().unwrap_or("").to_string())).collect();
    // 往来动态：同一会话合成一条，记封数与最后一封
    let mut threads: BTreeMap<(String, String), (usize, Value)> = BTreeMap::new();
    let mut atts = vec![];
    for (id, d) in &all {
        let cat = d["category"].as_str().unwrap_or("personal");
        if cat == "personal" {
            let k = (low(d, "account"), d["thread"].as_str().unwrap_or(id).to_string());
            if !waiting.contains(&k) {
                let e = threads.entry(k).or_insert((0, Value::Null));
                e.0 += 1;
                // 显示对方：最后一封是自己发的就留着前面对方那封的名字
                let who = if low(d, "from") == low(d, "account") { e.1["from_name"].clone() } else { Value::Null };
                e.1 = slim(id.clone(), d);
                if !who.is_null() {
                    e.1["from_name"] = who;
                }
            }
        }
        if cat != "ad" {
            for a in d["attachments"].as_array().into_iter().flatten() {
                atts.push(json!({ "mail": id, "name": a["name"], "size": a["size"], "file": a["file"], "from_name": slim(id.clone(), d)["from_name"] }));
            }
        }
    }
    let mut active: Vec<Value> = threads.into_values().map(|(n, mut m)| { m["count"] = json!(n); m }).collect();
    active.sort_by_key(|m| -m["at"].as_i64().unwrap_or(0));
    atts.reverse();
    json!({
        "since": since, "until": now(), "accounts": accounts.len(), "total": all.len(), "counts": counts,
        "awaiting": wait.into_iter().take(GROUP_MAX).collect::<Vec<_>>(),
        "active": active.into_iter().take(GROUP_MAX).collect::<Vec<_>>(),
        "attachments": atts.into_iter().take(GROUP_MAX).collect::<Vec<_>>(),
    })
}

const ONE_LINE: &str = "下面是几封邮件（编号、发件人、主题、正文开头）。给每封写一句中文概括，说清对方要什么、等谁做什么，不超过 30 字。每行一封，格式「编号: 概括」，不要别的。";

/// 配了模型且同意过（cfg）：等你回、往来动态每条一句话；没配或失败就不加（简报照出）。调用时不拿着库
fn add_ai_lines(cfg: Option<crate::llm::Cfg>, b: &mut Value) {
    let Some(cfg) = cfg else { return };
    let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
    let mut list = String::new();
    let mut n = 0;
    for g in ["awaiting", "active"] {
        for m in b[g].as_array().into_iter().flatten() {
            n += 1;
            list += &format!("{n}. {} · {} · {}\n", m["from_name"].as_str().unwrap_or(""), m["subject"].as_str().unwrap_or(""), m["text"].as_str().unwrap_or(""));
        }
    }
    if n == 0 {
        return;
    }
    let out = match rt.block_on(crate::llm::chat(&cfg, &cfg.model_fast, ONE_LINE, &cut(&list, 8000))) {
        Ok(s) => s,
        Err(e) => {
            crate::elog!("[nuttle] 邮件简报的一句话概括没写成：{e}");
            return;
        }
    };
    let lines: BTreeMap<usize, String> = out
        .lines()
        .filter_map(|l| l.split_once([':', '：']).and_then(|(k, v)| Some((k.trim().trim_end_matches('.').parse().ok()?, cut(v.trim(), 60)))))
        .collect();
    let mut i = 0;
    for g in ["awaiting", "active"] {
        for m in b[g].as_array_mut().into_iter().flatten() {
            i += 1;
            if let Some(l) = lines.get(&i).filter(|l| !l.is_empty()) {
                m["ai"] = json!(l);
            }
        }
    }
    b["model"] = json!(cfg.model_fast);
}

/// 推送用的一段文字：只有发件人与主题，不带正文
pub(crate) fn push_text(b: &Value, en: bool) -> String {
    let c = |k: &str| b["counts"][k].as_i64().unwrap_or(0);
    let (p, n, s, a) = (c("personal"), c("notification"), c("subscription"), c("ad"));
    let mut t = if en { format!("Personal {p} · Notifications {n} · Subscriptions {s} · Ads {a}") } else { format!("往来 {p} 封 · 通知 {n} · 订阅 {s} · 广告 {a}") };
    let wait = b["awaiting"].as_array().cloned().unwrap_or_default();
    if !wait.is_empty() {
        t += &if en { format!("\n\nAwaiting your reply: {}", wait.len()) } else { format!("\n\n等你回 {}：", wait.len()) };
        for w in &wait {
            t += &format!("\n- {}{}{}", w["from_name"].as_str().unwrap_or(""), if en { ": " } else { "：" }, w["subject"].as_str().unwrap_or(""));
        }
    }
    let n = b["attachments"].as_array().map_or(0, Vec::len);
    if n > 0 {
        t += &if en { format!("\n\nNew attachments: {n}") } else { format!("\n\n新附件 {n} 个") };
    }
    t
}

/// 出一份并存下；这段时间没有新信也没有等你回的就不出。返回 {created, id?, message}
pub fn run_once(app: &Shared, origin: &str) -> Result<Value, String> {
    let (mut b, push, cfg, en) = {
        let db = app.db();
        if !crate::mail::enabled(&db) {
            return Err("请先在「来源」中开启邮箱并添加账户".into());
        }
        let c = config(&db);
        let since = c["last_run"].as_i64().filter(|t| *t > 0).unwrap_or(now() - 86400).max(now() - MAX_BACK);
        let b = build(&db, since);
        if b["total"] == 0 && b["awaiting"].as_array().is_none_or(Vec::is_empty) {
            mark_run(&db, b["until"].as_i64().unwrap_or_else(now))?;
            return Ok(json!({ "created": false, "message": "这段时间没有新邮件" }));
        }
        (b, c["push"].as_array().cloned().unwrap_or_default(), crate::llm::config(&db).ok().filter(|x| crate::llm::consented(&db, x)), store::setting(&db, "ui_lang", "zh") == "en")
    };
    // 一句话概括要调模型，登记成「邮件简报」任务
    let n = b["total"].as_i64().unwrap_or(0);
    crate::tasks::track_sync(app, "mail", origin, "邮件简报", || { add_ai_lines(cfg, &mut b); Ok::<_, String>(()) }, |_| format!("整理了 {n} 封邮件"))?;
    let id = {
        let db = app.db();
        db.execute("INSERT INTO mail_briefs (created, since, until, body) VALUES (?1, ?2, ?3, ?4)", params![now(), b["since"].as_i64().unwrap_or(0), b["until"].as_i64().unwrap_or(0), b.to_string()]).map_err(|e| e.to_string())?;
        let id = db.last_insert_rowid();
        // 简报存下了才推进 last_run（原来先推进再存，存失败那段时间的信就进不了下一份）
        mark_run(&db, b["until"].as_i64().unwrap_or_else(now))?;
        id
    };
    if !push.is_empty() {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let title = if en { format!("Mail brief {}", Local::now().format("%b %-d")) } else { format!("邮件简报 {}", Local::now().format("%-m月%-d日")) };
            let text = push_text(&b, en);
            for p in push.iter().filter_map(Value::as_i64) {
                if let Err((_, e)) = rt.block_on(crate::push::send_text(app, p, &title, &text)) {
                    crate::elog!("[nuttle] 邮件简报没推出去（地址 {p}）：{e}");
                }
            }
        }
    }
    Ok(json!({ "created": true, "id": id, "message": format!("等你回 {} 封", b["awaiting"].as_array().map_or(0, Vec::len)) }))
}

/// Bot 页要的：设置、等你回、最近 30 份简报（只带数数，正文点开再取）
pub fn view(db: &Connection) -> Value {
    let briefs: Vec<Value> = db
        .prepare("SELECT id, created, since, until, body FROM mail_briefs ORDER BY id DESC LIMIT 30")
        .and_then(|mut st| {
            st.query_map([], |r| {
                let b: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or(Value::Null);
                Ok(json!({ "id": r.get::<_, i64>(0)?, "created": r.get::<_, i64>(1)?, "since": r.get::<_, i64>(2)?, "until": r.get::<_, i64>(3)?,
                    "counts": b["counts"], "awaiting": b["awaiting"].as_array().map_or(0, Vec::len),
                    "attachments": b["attachments"].as_array().cloned().unwrap_or_default() }))
            })?
            .collect()
        })
        .unwrap_or_default();
    json!({ "on": crate::mail::enabled(db), "config": config(db), "awaiting": awaiting(db), "briefs": briefs })
}

pub fn brief(db: &Connection, id: i64) -> Option<Value> {
    db.query_row("SELECT created, body FROM mail_briefs WHERE id = ?1", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .ok()
        .map(|(c, b)| {
            let mut v: Value = serde_json::from_str(&b).unwrap_or(json!({}));
            v["id"] = json!(id);
            v["created"] = json!(c);
            v
        })
}

fn due(c: &Value, at: DateTime<Local>) -> bool {
    let t = NaiveTime::parse_from_str(c["time"].as_str().unwrap_or("08:00"), "%H:%M").unwrap_or_default();
    let start = Local.from_local_datetime(&at.date_naive().and_time(t)).earliest().map_or(i64::MAX, |d| d.timestamp());
    at.timestamp() >= start && c["last_run"].as_i64().unwrap_or(0) < start
}

/// 后台：每分钟看一次到点没有（开着邮箱才出）
pub async fn run(app: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let a = app.clone();
        tokio::task::spawn_blocking(move || {
            let go = {
                let db = a.db();
                crate::mail::enabled(&db) && due(&config(&db), Local::now())
            };
            // 「自动任务」里「邮件简报」没开自动：到点也不出（「立即生成」不受影响）
            if go && crate::tasks::gate(&a, "mail", "到点出邮件简报") {
                match run_once(&a, "auto") {
                    Ok(r) => crate::slog!("[nuttle] 邮件简报：{}", r["message"].as_str().unwrap_or("")),
                    Err(e) => crate::elog!("[nuttle] 邮件简报失败：{e}"),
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

    fn mail(db: &Connection, id: &str, d: Value) {
        db.execute("INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES ('mail','mail',?1,'mail/message',?2,'mail/message',1,1)", params![id, d.to_string()]).unwrap();
    }

    #[test]
    fn awaiting_and_brief() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let t = now() - 3600;
        let m = |from: &str, thread: &str, at: i64, extra: Value| {
            let mut d = json!({ "account": "me@example.com", "from": from, "author": "张三", "to": "me@example.com", "title": format!("主题{thread}"), "thread": thread,
                "create_time": at, "content": "麻烦  看下\n第 3 节", "category": "personal", "answered": false, "attachments": [] });
            d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            d
        };
        mail(&db, "a1", m("z@example.com", "A", t, json!({ "attachments": [{ "name": "报价.xlsx", "size": 9, "file": "mail/x/a1/报价.xlsx" }] })));
        // B：对方来信，我已回（最后一封是我发的）
        mail(&db, "b1", m("l@example.com", "B", t - 100, json!({})));
        mail(&db, "b2", m("me@example.com", "B", t, json!({ "to": "l@example.com" })));
        // C：已回复标记；D：只是抄送我；E：通知；F：太早
        mail(&db, "c1", m("w@example.com", "C", t, json!({ "answered": true })));
        mail(&db, "d1", m("w@example.com", "D", t, json!({ "to": "boss@example.com" })));
        mail(&db, "e1", m("no-reply@bank.example.com", "E", t, json!({ "category": "notification" })));
        mail(&db, "f1", m("z@example.com", "F", now() - 20 * 86400, json!({})));
        // G：收件人是 aame@example.com（子串含我的地址，但不是我）；H：多个收件人里有我
        mail(&db, "g1", m("z@example.com", "G", t, json!({ "to": "aame@example.com" })));
        mail(&db, "h1", m("z@example.com", "H", t + 1, json!({ "to": "x@example.com, Me@Example.com" })));
        let w = awaiting(&db);
        assert_eq!(w.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a1", "h1"], "{w:?}");
        assert_eq!((w[0]["text"].as_str(), w[0]["attachments"].as_i64()), (Some("麻烦 看下 第 3 节"), Some(1)));
        let b = build(&db, now() - 86400);
        assert_eq!(b["counts"], json!({ "personal": 7, "notification": 1 }));
        // 晚到的信：发信时间在上一份之前、上一份出完才收进来——算进这一份；太早的（超 7 天）仍不算
        let late = |id: &str, at: i64| db.execute("INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES ('mail','mail',?1,'mail/message',?2,'mail/message',?3,?3)",
            params![id, m("z@example.com", id, at, json!({ "category": "notification" })).to_string(), now()]).unwrap();
        late("late1", now() - 2 * 86400);
        late("late2", now() - 20 * 86400);
        assert_eq!(build(&db, now() - 60)["counts"], json!({ "notification": 1 }), "只算晚到且不太早的那封");
        assert_eq!(b["accounts"], 1);
        // 往来动态不含等你回那条；B 两封合一条
        let act: Vec<_> = b["active"].as_array().unwrap().iter().map(|x| (x["thread"].as_str().unwrap(), x["count"].as_i64().unwrap())).collect();
        assert!(act.contains(&("B", 2)) && !act.iter().any(|x| x.0 == "A"), "{act:?}");
        assert_eq!(b["active"].as_array().unwrap().iter().find(|x| x["thread"] == "B").unwrap()["from_name"], "张三", "最后一封是自己发的，显示对方");
        assert_eq!(b["attachments"][0]["name"], "报价.xlsx");
        assert!(push_text(&b, false).contains("等你回 2：\n- 张三：主题A") && !push_text(&b, false).contains("麻烦"), "推送不带正文");
        dismiss(&db, "a1").unwrap();
        dismiss(&db, "h1").unwrap();
        assert!(awaiting(&db).is_empty(), "不用回之后不再列");
    }

    #[test]
    fn due_once_a_day() {
        let at = |h| Local.with_ymd_and_hms(2026, 10, 30, h, 0, 0).unwrap();
        let mut c = json!({ "time": "08:00", "last_run": 0 });
        assert!(!due(&c, at(7)));
        assert!(due(&c, at(8)));
        c["last_run"] = json!(at(9).timestamp());
        assert!(!due(&c, at(20)), "今天出过了");
    }
}
