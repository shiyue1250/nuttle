//! 群里的问答：关注的会话里有人提问、有人回答的，配成一组进知识页。
//! 微信「引用」在本机库里不带被引用的那条，只能让用户的模型按上下文配对：每个会话记一个游标，每次把游标之后（往前带 CONTEXT 条做上下文）
//! 最多 WINDOW 条交给模型，只收编号在游标之后的提问；最近 SETTLE 秒的消息先不看，给回答留时间。
//! 状态只认提问人自己的表态：solved（说解决了）/ unsolved（说试过还不行）/ answered（没表态）。归入主题走 kb_links（挂在提问那条消息上）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::insights::{cut, parse_json};
use crate::store::{self, now};

/// 第一次整理往回看几天
const FIRST_DAYS: i64 = 7;
/// 一次送多少条新消息
const WINDOW: usize = 250;
/// 往前带几条上下文（只作参考，不在里面找提问）
const CONTEXT: usize = 30;
/// 最近多久的消息先不整理（秒）
const SETTLE: i64 = 1800;
const STATUS: [&str; 3] = ["solved", "answered", "unsolved"];

/// 第一次整理要回看 7 天、可能十几段（十几分钟）：放后台跑，界面每几秒取一次列表，整理到的先显示
static BUSY: AtomicBool = AtomicBool::new(false);
/// 上一次后台整理的错误（成功一次就清掉）
static LAST_ERR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Relaxed);
    }
}

const SYS: [&str; 2] = [
    "你在替用户整理微信群里的问答。输入是群聊消息（编号 时间 发送人：正文）和主题列表。找出编号 ≥ K 的消息里有人提出的实际问题（求助、请教、问方案、问经验），并且后面有别人给了实质回答的。只收对别人以后也有参考价值的——换一个人、过几周也可能这么问；不要：寒暄、反问、玩笑、自问自答、活动通知、没人回答的、只针对某张截图 / 某条消息 / 某个人的追问（「这是哪个工具」「你这是什么时候的数据」）、只管今天的时效问题（「今天几点重置」）。\
每组：q——提问的消息编号（连着问的几条都列上）；question——改写成一句完整、离开上下文也看得懂的问题（不超过 40 字）；answer——一句话答案（不超过 60 字）；\
points——答案要点 1~4 条，每条 {\"text\":…,\"who\":[回答人]}，只写群里真说过的；a——回答的消息编号；status——solved（提问人后来明确说解决了、可以了）、unsolved（提问人说试过还是不行）、answered（其他情况）；\
after——提问人表态的那条消息编号，没有就 null；topic——最贴近的主题编号，没有就 null。只回 JSON：{\"qas\":[{\"q\":[0],\"question\":\"\",\"answer\":\"\",\"points\":[{\"text\":\"\",\"who\":[\"\"]}],\"a\":[1],\"status\":\"answered\",\"after\":null,\"topic\":null}]}",
    "You are collecting Q&A from a WeChat group for the user. The input is group messages (number time sender: text) and a topic list. Find real questions (asking for help, advice, solutions, experience) in messages numbered ≥ K that someone else answered with substance. Keep only ones useful to others later — someone else might ask the same weeks from now. Skip: greetings, rhetorical questions, jokes, self-answered ones, announcements, unanswered ones, follow-ups about one screenshot / message / person ('what tool is this', 'when is your data from'), and questions only about today ('when does it reset today'). \
Each: q — numbers of the question messages; question — rewritten as one complete question understandable without context (max 20 words); answer — one-sentence answer (max 30 words); \
points — 1–4 key points, each {\"text\":…,\"who\":[answerers]}, only what was actually said; a — answer message numbers; status — solved (the asker later clearly said it worked), unsolved (the asker said it still doesn't work), answered (otherwise); \
after — the asker's follow-up message number, or null; topic — the closest topic number, or null. Reply with JSON only: {\"qas\":[{\"q\":[0],\"question\":\"\",\"answer\":\"\",\"points\":[{\"text\":\"\",\"who\":[\"\"]}],\"a\":[1],\"status\":\"answered\",\"after\":null,\"topic\":null}]}",
];

fn cursor(db: &Connection, chat: &str) -> i64 {
    store::setting(db, &format!("qa_cursor_{chat}"), "0").parse().unwrap_or(0).max(now() - FIRST_DAYS * 86400)
}

/// 会话里 since 之后、已经放了 SETTLE 秒的消息（只要有字的）
fn msgs(db: &Connection, chat: &str, since: i64) -> rusqlite::Result<Vec<Value>> {
    Ok(store::rows(
        db,
        "SELECT id, data FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.chat_id')=?1
           AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?2 AND CAST(json_extract(data,'$.create_time') AS INTEGER) <= ?3
           AND json_extract(data,'$.type') IN ('文本','引用','链接') ORDER BY CAST(json_extract(data,'$.create_time') AS INTEGER)",
        params![chat, since, now() - SETTLE],
    )?
    .into_iter()
    .filter_map(|r| {
        let d: Value = serde_json::from_str(r.get("data")?.as_str()?).ok()?;
        Some(json!({ "id": r.get("id")?, "from": d["nickname"], "ts": d["create_time"], "text": d["content"], "self": d["self"] }))
    })
    .collect())
}

/// 只看关注的群：私聊里的问答是用户自己的对话，不收
fn groups(db: &Connection) -> Vec<String> {
    crate::follows::list(db).into_iter().filter(|c| c.ends_with("@chatroom")).collect()
}

/// 还没整理的新消息条数（所有关注的群加起来）。只数不取：整理时界面每 4 秒问一次。
/// 一次扫最近进库的再对上各群（消息不会在发出之前进库，留一天给两边时钟的差）：
/// 原来一个群一个群地数，要把关注的群的全部消息（5.6 万条）都解析一遍，0.2~0.35 秒；现在 6 毫秒
pub fn pending(db: &Connection) -> i64 {
    let since: Vec<(String, i64)> = groups(db).into_iter().map(|c| { let t = cursor(db, &c); (c, t) }).collect();
    let Some(from) = since.iter().map(|x| x.1).min() else { return 0 };
    store::count(
        db,
        "WITH g(id, since) AS MATERIALIZED (SELECT json_extract(value,'$[0]'), json_extract(value,'$[1]') FROM json_each(?1))
         SELECT COUNT(*) FROM entities e JOIN g ON g.id = json_extract(e.data,'$.chat_id')
         WHERE e.platform='wechat-local' AND e.kind='message' AND e.first_seen > ?2
           AND CAST(json_extract(e.data,'$.create_time') AS INTEGER) > g.since AND CAST(json_extract(e.data,'$.create_time') AS INTEGER) <= ?3
           AND json_extract(e.data,'$.type') IN ('文本','引用','链接')",
        params![json!(since).to_string(), from - 86400, now() - SETTLE],
    )
    .unwrap_or(0)
}

/// 模型回的一组 → 存的一行；编号越界、提问不在新消息里、没有回答的丢掉
fn row(ms: &[Value], k: usize, x: &Value, topics: &[i64]) -> Option<Value> {
    let ids = |f: &str| -> Vec<usize> { x[f].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|i| i as usize).filter(|&i| i < ms.len()).collect() };
    let (q, a) = (ids("q"), ids("a"));
    if q.is_empty() || a.is_empty() || q[0] < k || x["question"].as_str().unwrap_or("").is_empty() {
        return None;
    }
    let after = x["after"].as_u64().map(|i| i as usize).filter(|&i| i < ms.len());
    let status = x["status"].as_str().filter(|s| STATUS.contains(s)).unwrap_or("answered");
    // 没有提问人表态就不能算解决 / 没解决
    let status = if after.is_none() { "answered" } else { status };
    let pick = |i: usize, role: &str| json!({ "id": ms[i]["id"], "from": ms[i]["from"], "ts": ms[i]["ts"], "text": cut(ms[i]["text"].as_str().unwrap_or(""), 400), "role": role });
    let mut all: Vec<Value> = q.iter().map(|&i| pick(i, "q")).chain(a.iter().map(|&i| pick(i, "a"))).chain(after.map(|i| pick(i, "after"))).collect();
    all.sort_by_key(|m| m["ts"].as_i64().unwrap_or(0));
    all.dedup_by(|x, y| x["id"] == y["id"]);
    let mut answerers: Vec<String> = a.iter().filter_map(|&i| ms[i]["from"].as_str().map(String::from)).filter(|n| Some(n.as_str()) != ms[q[0]]["from"].as_str()).collect();
    answerers.dedup();
    let mut seen = std::collections::HashSet::new();
    answerers.retain(|n| seen.insert(n.clone()));
    if answerers.is_empty() {
        return None;
    }
    Some(json!({
        "q_id": ms[q[0]]["id"], "q_ts": ms[q[0]]["ts"], "asker": ms[q[0]]["from"], "answerers": answerers,
        "question": x["question"], "answer": x["answer"], "points": x["points"].as_array().cloned().unwrap_or_default(),
        "status": status, "topic_id": x["topic"].as_i64().filter(|t| topics.contains(t)), "msgs": all,
    }))
}

/// 后台整理；已经在跑就不再起。返回这次有没有起
pub fn spawn(app: &store::Shared, cfg: crate::llm::Cfg, en: bool, origin: &'static str) -> bool {
    if BUSY.swap(true, Ordering::Relaxed) {
        return false;
    }
    let a = app.clone();
    tokio::spawn(async move {
        let _busy = Busy;
        let r = crate::tasks::track(&a, "qa", origin, "", "整理群里的问答", run(&a, &cfg, en), |n| format!("整理了 {n} 段讨论")).await;
        *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = r.err().unwrap_or_default();
    });
    true
}

/// 整理所有关注的群里游标之后的消息；一段一段存、一段一推游标，失败就停，已存的留着
async fn run(app: &store::Shared, cfg: &crate::llm::Cfg, en: bool) -> Result<usize, String> {
    let (chats, topics) = {
        let db = app.db();
        let topics: Vec<(i64, String)> = store::rows(&db, "SELECT id, name FROM kb_topics ORDER BY id", [])
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|t| (t.get("id").and_then(Value::as_i64).unwrap_or(0), t.get("name").and_then(Value::as_str).unwrap_or("").to_string()))
            .collect();
        (groups(&db), topics)
    };
    let tids: Vec<i64> = topics.iter().map(|t| t.0).collect();
    let tlist = if topics.is_empty() { "（无）".to_string() } else { topics.iter().map(|(i, n)| format!("{i} {n}")).collect::<Vec<_>>().join("\n") };
    let mut saved = 0;
    for chat in chats {
        loop {
            let (ctx, new) = {
                let db = app.db();
                let cur = cursor(&db, &chat);
                let new = msgs(&db, &chat, cur).map_err(|e| e.to_string())?;
                if new.is_empty() {
                    break;
                }
                // 上下文：游标之前的最后 CONTEXT 条
                let before = msgs(&db, &chat, cur - 3 * 3600).map_err(|e| e.to_string())?;
                let ctx: Vec<Value> = before.into_iter().filter(|m| m["ts"].as_i64().unwrap_or(0) <= cur).collect();
                // 同一秒的不拆在两批：游标按秒、下一批取「大于」，拆开的话同一秒剩下的永远跳过（同 work.rs）
                let ts = |m: &Value| m["ts"].as_i64().unwrap_or(0);
                let mut end = WINDOW.min(new.len());
                while end < new.len() && ts(&new[end]) == ts(&new[end - 1]) {
                    end += 1;
                }
                (ctx[ctx.len().saturating_sub(CONTEXT)..].to_vec(), new.into_iter().take(end).collect::<Vec<_>>())
            };
            let k = ctx.len();
            let ms: Vec<Value> = ctx.into_iter().chain(new).collect();
            let lines = ms
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let t = chrono::TimeZone::timestamp_opt(&chrono::Local, m["ts"].as_i64().unwrap_or(0), 0).single().map(|t| t.format("%m-%d %H:%M").to_string()).unwrap_or_default();
                    format!("{i} {t} {}：{}", m["from"].as_str().unwrap_or(""), cut(m["text"].as_str().unwrap_or(""), 200).replace('\n', " "))
                })
                .collect::<Vec<_>>()
                .join("\n");
            let out = parse_json(&crate::llm::chat(cfg, &cfg.model_fast, SYS[en as usize], &format!("K = {k}\n\n主题：\n{tlist}\n\n消息：\n{lines}")).await?)?;
            let db = app.db();
            for x in out["qas"].as_array().into_iter().flatten() {
                let Some(r) = row(&ms, k, x, &tids) else { continue };
                db.execute(
                    "INSERT OR IGNORE INTO qas (q_id, chat_id, q_ts, asker, answerers, question, answer, points, status, topic_id, msgs, created)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![r["q_id"].as_str(), chat, r["q_ts"].as_i64(), r["asker"].as_str(), r["answerers"].to_string(), r["question"].as_str(), r["answer"].as_str(),
                        r["points"].to_string(), r["status"].as_str(), r["topic_id"].as_i64(), r["msgs"].to_string(), now()],
                )
                .map_err(|e| e.to_string())?;
                saved += 1;
            }
            let last = ms.last().and_then(|m| m["ts"].as_i64()).unwrap_or(0);
            store::set_setting(&db, &format!("qa_cursor_{chat}"), &last.to_string()).map_err(|e| e.to_string())?;
        }
    }
    Ok(saved)
}

/// 列表：新的在前；chat + since 给群的「今天」。带上已归入的主题、建议主题、常回答的人
pub fn list(db: &Connection, chat: Option<&str>, since: i64) -> rusqlite::Result<Value> {
    let rows = store::rows(db, "SELECT id, q_id, chat_id, q_ts, asker, answerers, question, answer, points, status, topic_id, msgs FROM qas ORDER BY q_ts DESC LIMIT 500", [])?;
    let linked: HashMap<String, (i64, String)> = store::rows(
        db,
        "SELECT l.id, l.topic_id, t.name FROM kb_links l JOIN kb_topics t ON t.id = l.topic_id WHERE l.platform='wechat-local' AND l.kind='message' AND l.removed=0",
        [],
    )?
    .into_iter()
    .filter_map(|r| Some((r.get("id")?.as_str()?.to_string(), (r.get("topic_id")?.as_i64()?, r.get("name")?.as_str()?.to_string()))))
    .collect();
    let mut people: HashMap<String, i64> = HashMap::new();
    let mut items = vec![];
    for r in rows {
        if chat.is_some_and(|c| r.get("chat_id").and_then(Value::as_str) != Some(c)) || r.get("q_ts").and_then(Value::as_i64).unwrap_or(0) < since {
            continue;
        }
        let mut v = Value::Object(r);
        for f in ["answerers", "points", "msgs"] {
            v[f] = serde_json::from_str(v[f].as_str().unwrap_or("[]")).unwrap_or(json!([]));
        }
        // 常回答的人：自己（「我」）关注不了，显示名没读出来的（null）不列
        for n in v["answerers"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| !matches!(*n, "我" | "null" | "")) {
            *people.entry(n.to_string()).or_default() += 1;
        }
        if let Some((id, name)) = v["q_id"].as_str().and_then(|q| linked.get(q)) {
            v["linked"] = json!({ "id": id, "name": name });
        }
        if let Some(t) = v["topic_id"].as_i64() {
            v["suggest"] = json!({ "id": t, "name": db.query_row("SELECT name FROM kb_topics WHERE id=?1", [t], |r| r.get::<_, String>(0)).ok() });
        }
        items.push(v);
    }
    let mut ppl: Vec<(String, i64)> = people.into_iter().collect();
    ppl.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let ppl: Vec<Value> = ppl.into_iter().take(5).map(|(name, n)| json!({ "name": name, "count": n })).collect();
    let error = LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(json!({ "items": items, "people": ppl, "pending": pending(db), "running": BUSY.load(Ordering::Relaxed), "error": error }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_counts_followed_groups_after_their_cursor() {
        let dir = std::env::temp_dir().join(format!("nuttle-qa-{}", std::process::id()));
        let _rm = store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let (db, t) = (app.db(), now());
        store::set_setting(&db, "follows_wechat", r#"["a@chatroom","b@chatroom","wxid_c"]"#).unwrap();
        store::set_setting(&db, "qa_cursor_b@chatroom", &(t - 5000).to_string()).unwrap();
        let ins = |id: &str, chat: &str, kind: &str, at: i64| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','message',?1,'t',?2,?3,?3)", params![id, json!({ "chat_id": chat, "type": kind, "content": "x", "create_time": at }).to_string(), t]).unwrap();
        };
        ins("1", "a@chatroom", "文本", t - 9000);
        ins("2", "a@chatroom", "图片", t - 9000);
        ins("3", "b@chatroom", "文本", t - 9000);
        ins("4", "b@chatroom", "引用", t - 4000);
        ins("5", "x@chatroom", "文本", t - 4000);
        ins("6", "wxid_c", "文本", t - 4000);
        ins("7", "a@chatroom", "文本", t);
        assert_eq!(pending(&db), 2, "图片、整理过的、没关注的群、单聊、刚发出来还没放稳的都不算");
    }

    #[test]
    fn row_keeps_only_real_pairs() {
        let m = |i: usize, from: &str| json!({ "id": format!("m{i}"), "from": from, "ts": i as i64 * 60, "text": format!("t{i}") });
        let ms = vec![m(0, "甲"), m(1, "乙"), m(2, "丙"), m(3, "乙"), m(4, "甲")];
        let x = |q: Value, a: Value, st: &str, after: Value| json!({ "q": q, "a": a, "question": "怎么办？", "answer": "这样", "points": [], "status": st, "after": after, "topic": 9 });
        assert!(row(&ms, 2, &x(json!([1]), json!([3]), "answered", Value::Null), &[]).is_none(), "提问在上下文里（编号 < K）不收");
        assert!(row(&ms, 0, &x(json!([1]), json!([]), "answered", Value::Null), &[]).is_none(), "没回答不收");
        assert!(row(&ms, 0, &x(json!([1]), json!([3]), "answered", Value::Null), &[]).is_none(), "只有提问人自己接话不算回答");
        let r = row(&ms, 0, &x(json!([0]), json!([1, 2, 9]), "solved", json!(4)), &[]).unwrap();
        assert_eq!(r["answerers"], json!(["乙", "丙"]));
        assert_eq!(r["status"], "solved");
        assert_eq!(r["topic_id"], Value::Null, "不认识的主题丢掉");
        assert_eq!(r["msgs"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect::<Vec<_>>(), vec!["q", "a", "a", "after"]);
        let r = row(&ms, 0, &x(json!([0]), json!([1]), "solved", Value::Null), &[9]).unwrap();
        assert_eq!(r["status"], "answered", "没有提问人表态不能算解决");
        assert_eq!(r["topic_id"], 9);
    }
}
