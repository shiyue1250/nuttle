//! 分享沉淀：关注的群里别人发的链接、文件、带链接的文字与合并转发，
//! 同一链接（`links::url_key`）在几个群里出现算一条；用户的模型给每条一个类别、一句标题、一句说明、建议归入的主题。
//! 推广邀请（注册码、返利、直播间引流）标成 promo 不列；微信占位链接（看不了的视频号）`url_key` 本来就不认。
//! 归入主题走知识页原来的 `kb_links`（挂在第一条消息上），不另存一份。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::insights::{cut, parse_json};
use crate::store::{self, now};

/// 每次扫多少天内的消息（更早的已经在表里了）
const SCAN_DAYS: i64 = 30;
/// 一次模型调用送多少条
const BATCH: usize = 40;
/// 同时只整理一份（两次打开分享页不重复花额度）；放后台跑（同群问答），一批一批存，界面每几秒取一次列表
static BUSY: AtomicBool = AtomicBool::new(false);
/// 上一次后台整理的错误（成功一次就清掉）
static LAST_ERR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Relaxed);
    }
}
pub const CATS: [&str; 6] = ["doc", "tool", "article", "event", "news", "promo"];

const SYS: [&str; 2] = [
    "你在替用户整理微信群里别人分享的东西。每条给：category——doc（文档、教程、整理笔记、逐字稿）、tool（工具、开源项目、Skill、插件、可用的服务）、article（观点文章）、event（活动、报名、课程）、news（新闻、通知、提醒）、promo（邀请码、注册返利、领取要邀请、直播间引流）；\
title——一句话标题（不超过 30 字）：有卡片标题且通顺就用它，文件用文件名，否则按原话写它是什么；原话和链接都看不出是什么才留空；\
note——一句话说它是什么、对谁有用（不超过 50 字），只依据给出的文字，看不出来就留空，不要编；\
topic——最贴近的主题编号，没有贴近的给 null。只回 JSON：{\"items\":[{\"k\":0,\"category\":\"doc\",\"title\":\"\",\"note\":\"\",\"topic\":null}]}",
    "You are sorting things other people shared in WeChat groups for the user. For each give: category — doc (documents, tutorials, notes, transcripts), tool (tools, open-source projects, skills, plugins, usable services), article (opinion pieces), event (events, sign-ups, courses), news (news, notices, reminders), promo (invite codes, referral sign-ups, livestream promotion); \
title — one-line title (max 15 words): use the card title if it reads well, the file name for files, otherwise say what it is from the message; leave empty only if neither the message nor the link tells you; \
note — one sentence on what it is and who it helps (max 25 words), based only on the given text; leave empty if unclear, never invent; \
topic — the closest topic number, or null. Reply with JSON only: {\"items\":[{\"k\":0,\"category\":\"doc\",\"title\":\"\",\"note\":\"\",\"topic\":null}]}",
];

/// 正文里第一个 http(s) 链接：到空白、中文或引号为止
fn first_url(s: &str) -> Option<String> {
    let i = s.find("https://").or_else(|| s.find("http://"))?;
    let u: String = s[i..].chars().take_while(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '<' | '>')).collect();
    Some(u)
}

fn host(url: &str) -> String {
    url.split('/').nth(2).unwrap_or("").trim_start_matches("www.").to_string()
}

/// 一条消息算不算分享：(规整键, 链接, 卡片标题, 来源)
fn candidate(d: &Value) -> Option<(String, String, String, String)> {
    let text = d["content"].as_str().unwrap_or("");
    match d["type"].as_str().unwrap_or("") {
        "链接" | "小程序" => {
            let url = d["url"].as_str().unwrap_or("").to_string();
            let key = crate::links::url_key(&url)?;
            Some((key, url, text.to_string(), d["link_source"].as_str().unwrap_or("").to_string()))
        }
        "文件" if !text.is_empty() => Some((format!("file:{text}"), String::new(), text.to_string(), String::new())),
        "文本" | "引用" | "合并转发" | "群公告" | "笔记" => {
            let url = first_url(text)?;
            Some((crate::links::url_key(&url)?, url, String::new(), String::new()))
        }
        _ => None,
    }
}

/// 把关注的群最近 SCAN_DAYS 天的分享并进表：新的插一行（类别空着等模型），已有的补上新出现的消息。类别、标题、说明不动。
/// 扫消息、比对都用只读连接 `read`；有新的才调 `write` 拿全局库锁：扫 30 天的消息不挡采集写入。
/// 启动后第一次、关注的群变了才全扫，之后只看上次以后新进库的（原来每次打开群分享都重扫 30 天）
pub fn sync<W: std::ops::Deref<Target = Connection>>(read: &Connection, write: impl FnOnce() -> W) -> rusqlite::Result<()> {
    let chats = crate::follows::list(read);
    if chats.is_empty() {
        return Ok(());
    }
    // 哪个库、关注哪些群 → 看到哪一条（rowid）
    static SEEN: std::sync::Mutex<(String, i64)> = std::sync::Mutex::new((String::new(), 0));
    let sig = format!("{}\n{}", read.path().unwrap_or(""), chats.join("\n"));
    let top: i64 = read.query_row("SELECT COALESCE(MAX(rowid), 0) FROM entities", [], |r| r.get(0))?;
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // 最大的一条比上次还小：清空过，编号会重用，重新全扫
    let after = if seen.0 == sig && seen.1 <= top { seen.1 } else { 0 };
    let done = || *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = (sig, top);
    let qs = vec!["?"; chats.len()].join(",");
    let mut args: Vec<rusqlite::types::Value> = vec![(now() - SCAN_DAYS * 86400).into(), after.into()];
    args.extend(chats.iter().cloned().map(rusqlite::types::Value::Text));
    let rows = store::rows(
        read,
        &format!(
            "SELECT id, data FROM entities WHERE platform='wechat-local' AND kind='message' AND rowid > ?2 AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?1
             AND json_extract(data,'$.chat_id') IN ({qs}) AND COALESCE(json_extract(data,'$.self'),0) = 0
             AND (json_extract(data,'$.type') IN ('链接','小程序','文件') OR json_extract(data,'$.content') LIKE '%http%')"
        ),
        rusqlite::params_from_iter(args),
    )?;
    // 键 → (链接, 卡片标题, 来源, 消息, 有没有新的)
    let mut todo: HashMap<String, (String, String, String, Vec<Value>, bool)> = HashMap::new();
    for r in rows {
        let d: Value = r.get("data").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        let Some((key, url, card, source)) = candidate(&d) else { continue };
        let id = r.get("id").and_then(Value::as_str).unwrap_or("");
        let e = todo.entry(key).or_insert_with_key(|key| {
            let old: Option<String> = read.query_row("SELECT msgs FROM shares WHERE key=?1", [key], |r| r.get(0)).ok();
            (url, card, source, old.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(), false)
        });
        if e.3.iter().any(|x| x["id"] == id) {
            continue;
        }
        e.3.push(json!({ "id": id, "chat_id": d["chat_id"], "from": d["nickname"], "ts": d["create_time"].as_i64().unwrap_or(0), "text": cut(d["content"].as_str().unwrap_or(""), 300) }));
        e.4 = true;
    }
    todo.retain(|_, e| e.4);
    if todo.is_empty() {
        done();
        return Ok(());
    }
    let ts = |m: Option<&Value>| m.and_then(|m| m["ts"].as_i64()).unwrap_or(0);
    let db = write();
    let tx = db.unchecked_transaction()?;
    for (key, (url, card, source, mut ms, _)) in todo {
        ms.sort_by_key(|m| ts(Some(m)));
        tx.execute(
            "INSERT INTO shares (key, url, host, card, source, msgs, first_ts, last_ts, updated) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(key) DO UPDATE SET msgs=excluded.msgs, first_ts=MIN(first_ts,excluded.first_ts), last_ts=MAX(last_ts,excluded.last_ts), updated=excluded.updated",
            params![key, url, if url.is_empty() { String::new() } else { host(&url) }, card, source, json!(ms).to_string(), ts(ms.first()), ts(ms.last()), now()],
        )?;
    }
    tx.commit()?;
    done();
    Ok(())
}

/// 还没让模型看过的
pub fn pending(db: &Connection) -> i64 {
    store::count(db, "SELECT COUNT(*) FROM shares WHERE category=''", []).unwrap_or(0)
}

/// 后台整理；已经在跑就不再起。返回这次有没有起
pub fn spawn(app: &store::Shared, cfg: crate::llm::Cfg, en: bool, origin: &'static str) -> bool {
    if BUSY.swap(true, Ordering::Relaxed) {
        return false;
    }
    let a = app.clone();
    tokio::spawn(async move {
        let _busy = Busy;
        let r = crate::tasks::track(&a, "shares", origin, "", "整理群里的分享", annotate(&a, &cfg, en), |n| format!("整理了 {n} 条分享")).await;
        *LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()) = r.err().unwrap_or_default();
    });
    true
}

/// 用户的模型给还没看过的分类、写标题与说明、建议主题；分批，一批失败就停、已做的留着
async fn annotate(app: &store::Shared, cfg: &crate::llm::Cfg, en: bool) -> Result<usize, String> {
    let (todo, topics) = {
        let db = app.db();
        let todo = store::rows(&db, "SELECT key, url, card, source, msgs FROM shares WHERE category='' ORDER BY last_ts DESC", []).map_err(|e| e.to_string())?;
        let topics: Vec<(i64, String)> = store::rows(&db, "SELECT id, name FROM kb_topics ORDER BY id", [])
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|t| (t.get("id").and_then(Value::as_i64).unwrap_or(0), t.get("name").and_then(Value::as_str).unwrap_or("").to_string()))
            .collect();
        (todo, topics)
    };
    let tlist = topics.iter().map(|(i, n)| format!("{i} {n}")).collect::<Vec<_>>().join("\n");
    let mut done = 0;
    for part in todo.chunks(BATCH) {
        let lines: Vec<String> = part
            .iter()
            .enumerate()
            .map(|(k, r)| {
                let s = |f: &str| r.get(f).and_then(Value::as_str).unwrap_or("").to_string();
                let ms: Vec<Value> = serde_json::from_str(&s("msgs")).unwrap_or_default();
                let m = ms.first().cloned().unwrap_or(Value::Null);
                let url = s("url");
                format!(
                    "K{k} 发送人：{} | 卡片标题：{} | 来源：{} | 链接：{} | 原话：{}",
                    m["from"].as_str().unwrap_or(""),
                    s("card"),
                    s("source"),
                    cut(&url, 80),
                    cut(m["text"].as_str().unwrap_or(""), 200).replace('\n', " ")
                )
            })
            .collect();
        let input = format!("主题：\n{}\n\n分享：\n{}", if tlist.is_empty() { "（无）".to_string() } else { tlist.clone() }, lines.join("\n"));
        let out = parse_json(&crate::llm::chat(cfg, &cfg.model_fast, SYS[en as usize], &input).await?)?;
        let db = app.db();
        for (k, r) in part.iter().enumerate() {
            let key = r.get("key").and_then(Value::as_str).unwrap_or("");
            let a = out["items"].as_array().and_then(|a| a.iter().find(|x| x["k"].as_u64() == Some(k as u64)));
            // 模型漏了的当文章，免得一直停在「待整理」
            let cat = a.and_then(|a| a["category"].as_str()).filter(|c| CATS.contains(c)).unwrap_or("article");
            let topic = a.and_then(|a| a["topic"].as_i64()).filter(|t| topics.iter().any(|(i, _)| i == t));
            let s = |f: &str| a.and_then(|a| a[f].as_str()).unwrap_or("").to_string();
            db.execute("UPDATE shares SET category=?2, title=?3, note=?4, topic_id=?5, updated=?6 WHERE key=?1", params![key, cat, s("title"), s("note"), topic, now()])
                .map_err(|e| e.to_string())?;
            done += 1;
        }
    }
    Ok(done)
}

/// 列表：不含推广；chat + since 给群的「今天」用（这个群这一刻之后有消息的）。带上已归入的主题、常分享的人、常被转的来源
pub fn list(db: &Connection, chat: Option<&str>, since: i64) -> rusqlite::Result<Value> {
    let all = store::rows(db, "SELECT key, category, title, note, topic_id, url, host, card, source, msgs, first_ts, last_ts FROM shares WHERE category <> 'promo' ORDER BY last_ts DESC", [])?;
    let promo = store::count(db, "SELECT COUNT(*) FROM shares WHERE category='promo'", [])?;
    // 已归入的主题：kb_links 挂在这条分享的某条消息上
    let linked: HashMap<String, (i64, String)> = store::rows(
        db,
        "SELECT l.id, l.topic_id, t.name FROM kb_links l JOIN kb_topics t ON t.id = l.topic_id WHERE l.platform='wechat-local' AND l.kind='message' AND l.removed=0",
        [],
    )?
    .into_iter()
    .filter_map(|r| Some((r.get("id")?.as_str()?.to_string(), (r.get("topic_id")?.as_i64()?, r.get("name")?.as_str()?.to_string()))))
    .collect();
    let topic_name = |id: i64| db.query_row("SELECT name FROM kb_topics WHERE id=?1", [id], |r| r.get::<_, String>(0)).ok();
    let (mut people, mut sources): (HashMap<String, i64>, HashMap<String, i64>) = (HashMap::new(), HashMap::new());
    let mut items = vec![];
    for r in all {
        let mut v = Value::Object(r);
        let ms: Vec<Value> = serde_json::from_str(v["msgs"].as_str().unwrap_or("[]")).unwrap_or_default();
        if chat.is_some_and(|c| !ms.iter().any(|m| m["chat_id"] == c && m["ts"].as_i64().unwrap_or(0) >= since)) {
            continue;
        }
        for m in ms.iter().filter(|m| m["from"] != "null") {
            *people.entry(m["from"].as_str().unwrap_or("").to_string()).or_default() += 1;
        }
        if let Some(s) = v["source"].as_str().filter(|s| !s.is_empty()) {
            *sources.entry(s.to_string()).or_default() += 1;
        }
        let chats: std::collections::BTreeSet<&str> = ms.iter().filter_map(|m| m["chat_id"].as_str()).collect();
        v["chats"] = json!(chats.len());
        if let Some((id, name)) = ms.iter().find_map(|m| linked.get(m["id"].as_str().unwrap_or(""))) {
            v["linked"] = json!({ "id": id, "name": name });
        }
        if let Some(t) = v["topic_id"].as_i64() {
            v["suggest"] = json!({ "id": t, "name": topic_name(t) });
        }
        v["msgs"] = json!(ms);
        items.push(v);
    }
    let top = |m: HashMap<String, i64>| {
        let mut v: Vec<(String, i64)> = m.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter().take(5).map(|(name, n)| json!({ "name": name, "count": n })).collect::<Vec<_>>()
    };
    let msgs: usize = items.iter().map(|i| i["msgs"].as_array().map_or(0, Vec::len)).sum();
    let error = LAST_ERR.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(json!({ "items": items, "msgs": msgs, "promo": promo, "pending": pending(db), "running": BUSY.load(Ordering::Relaxed), "error": error, "people": top(people), "sources": top(sources) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_shares_and_merges_same_link() {
        assert_eq!(first_url("教程：https://my.feishu.cn/docx/AbC?from=x 看这个").as_deref(), Some("https://my.feishu.cn/docx/AbC?from=x"));
        assert_eq!(first_url("《文档》https://a.cn/x》后面"), Some("https://a.cn/x".into()), "中文标点处截断");
        assert!(candidate(&json!({ "type": "视频号", "content": "x", "url": "https://support.weixin.qq.com/update/" })).is_none());
        assert!(candidate(&json!({ "type": "链接", "content": "看不了", "url": "https://support.weixin.qq.com/update/" })).is_none(), "占位链接不算");
        assert!(candidate(&json!({ "type": "分享", "content": "\"a\" 拍了拍 \"b\"" })).is_none(), "拍一拍不算");
        assert_eq!(candidate(&json!({ "type": "文件", "content": "a.zip" })).unwrap().0, "file:a.zip");

        let dir = std::env::temp_dir().join(format!("nuttle-shares-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir).unwrap();
        let db = app.db();
        store::set_setting(&db, "follows_wechat", r#"["g1@chatroom","g2@chatroom"]"#).unwrap();
        let t = now() - 100;
        let ins = |id: &str, d: Value| db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','message',?1,'t',?2,1,1)", params![id, d.to_string()]).unwrap();
        let star = "https://t.zsxq.com/Example1";
        ins("g1:1", json!({ "chat_id": "g1@chatroom", "type": "链接", "content": "重置提醒", "url": star, "link_source": "知识星球", "nickname": "示例群主", "create_time": t }));
        ins("g2:1", json!({ "chat_id": "g2@chatroom", "type": "链接", "content": "重置提醒", "url": format!("{star}?utm_source=x"), "nickname": "示例群主", "create_time": t + 5 }));
        ins("g1:2", json!({ "chat_id": "g1@chatroom", "type": "文本", "content": "教程：https://my.feishu.cn/docx/A", "nickname": "阿杰", "create_time": t }));
        ins("g1:3", json!({ "chat_id": "g1@chatroom", "type": "文本", "content": "我的 https://nuttle.dev/", "nickname": "我", "self": true, "create_time": t }));
        ins("x:1", json!({ "chat_id": "other@chatroom", "type": "文本", "content": "https://a.cn", "nickname": "外人", "create_time": t }));
        ins("g1:4", json!({ "chat_id": "g1@chatroom", "type": "文本", "content": "注册 https://x.cn/?code=1", "nickname": "推", "create_time": t }));
        sync(&db, || &*db).unwrap();
        sync(&db, || -> &Connection { panic!("没有新的就不该拿库锁") }).unwrap();
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM shares", []).unwrap(), 3, "同一链接两个群并一条；自己发的、没关注的群不收；重复同步不重复");
        assert_eq!(pending(&db), 3);
        db.execute("UPDATE shares SET category='promo' WHERE url LIKE '%code=1%'", []).unwrap();
        db.execute("UPDATE shares SET category='news' WHERE category=''", []).unwrap();
        let v = list(&db, None, 0).unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 2, "推广不列");
        assert_eq!(v["promo"], 1);
        let star_item = v["items"].as_array().unwrap().iter().find(|i| i["source"] == "知识星球").unwrap();
        assert_eq!(star_item["chats"], 2);
        assert_eq!(v["people"][0], json!({ "name": "示例群主", "count": 2 }));
        assert_eq!(list(&db, Some("g2@chatroom"), 0).unwrap()["items"].as_array().unwrap().len(), 1, "按群筛");
        ins("g2:2", json!({ "chat_id": "g2@chatroom", "type": "文本", "content": "https://b.cn/new", "nickname": "阿杰", "create_time": t }));
        sync(&db, || &*db).unwrap();
        assert_eq!(pending(&db), 1, "只看上次以后进库的，也不漏新来的");
    }
}
