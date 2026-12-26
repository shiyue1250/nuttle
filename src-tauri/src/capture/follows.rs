//! 关注：首页「关注的群 / 人有没有新动静」。方案 v4 第八节第 2 步；用户 10-19「首页呈现的是用户关心的，比如微信群聊
//! （用户可以重点关注某些群聊、对话私聊）有没有新的消息进来」。
//! 微信：用会话表自带的未读数与最后一条摘要（读本机微信库的会话表，开着「本机数据」才读）；飞书：设置里选的群就是关注的群。
//! 其他平台按作者关注：内容卡统一有 author / author_id，「新」= 上次在囤囤鼠里看过之后新采到的内容（评论、聊天消息不算）。
//! 读微信会话表要解密两个小库（约十几秒），所以只在有关注时按用户选的间隔（5 / 10 / 30 / 60 分钟，默认 10）在后台刷新，另有手动刷新——不做更高频的轮询。
//! 关注的会话读到新消息就存进囤囤鼠（搜索、洞察都能用），关注的关键词在会话里的命中挂在该会话上。

use std::collections::HashMap;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

/// 关注的会话在哪台电脑：名字表 {会话 id: {n: 名字, d: 设备编号}}，随同步；每台只写自己会话缓存里有的
pub fn names(db: &Connection) -> serde_json::Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, "follows_names", "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn chat_cache(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "wechat_chats_cache", "{}")).unwrap_or(Value::Null)
}

/// 会话表里这个会话最后一条消息的时间；没有这个会话是 0。微信一有变化，看门狗 1.5 秒内就重读会话表
pub fn last_time(db: &Connection, id: &str) -> i64 {
    // 整份几百 KB，首页一次要问九个会话：没换就用上次拆好的
    static LAST: std::sync::LazyLock<std::sync::Mutex<(String, HashMap<String, i64>)>> = std::sync::LazyLock::new(Default::default);
    let raw = store::setting(db, "wechat_chats_cache", "{}");
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if last.0 != raw {
        let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
        last.1 = v["chats"].as_array().into_iter().flatten().filter_map(|c| Some((c["username"].as_str()?.to_string(), c["last_time"].as_i64()?))).collect();
        last.0 = raw;
    }
    last.1.get(id).copied().unwrap_or(0)
}

/// 本机会话缓存里有的、关注着的会话：{id: {n, d: 本机}}
fn own_names(db: &Connection, me: &str) -> serde_json::Map<String, Value> {
    let want: std::collections::HashSet<String> = list(db).into_iter().collect();
    chat_cache(db)["chats"].as_array().into_iter().flatten()
        .filter_map(|c| Some((c["username"].as_str()?, c)))
        .filter(|(u, _)| want.contains(*u))
        .map(|(u, c)| (u.to_string(), json!({ "n": c["name"].as_str().unwrap_or(u), "d": me })))
        .collect()
}

/// 合并名字表：本机自己有的以本机为准，别台的照收；只留还在关注的
pub fn merge_names(base: &serde_json::Map<String, Value>, add: &serde_json::Map<String, Value>, own: &serde_json::Map<String, Value>, want: &[String]) -> serde_json::Map<String, Value> {
    let mut m = base.clone();
    for (k, v) in add {
        if v["n"].is_string() && v["d"].is_string() {
            m.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in own {
        m.insert(k.clone(), v.clone());
    }
    m.retain(|k, _| want.iter().any(|w| w == k));
    m
}

/// 同步前后刷一遍名字表（carry 用）：add 是另一台送来的
pub fn sync_names(db: &Connection, add: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    let me = crate::feedback::install_id(db);
    let m = merge_names(&names(db), add, &own_names(db, &me), &list(db));
    if m != names(db) {   // 每分钟比一次，没变不写
        let _ = store::set_setting(db, "follows_names", &Value::Object(m.clone()).to_string());
    }
    m
}

/// 关注着、本机会话缓存里没有的微信会话（去问别的电脑）
pub fn missing(db: &Connection) -> Vec<String> {
    let cache = chat_cache(db);
    let have: std::collections::HashSet<&str> = cache["chats"].as_array().into_iter().flatten().filter_map(|c| c["username"].as_str()).collect();
    list(db).into_iter().filter(|u| !have.contains(u.as_str())).collect()
}

/// 关注的微信会话（username）
pub fn list(db: &Connection) -> Vec<String> {
    serde_json::from_str(&store::setting(db, "follows_wechat", "[]")).unwrap_or_default()
}

pub fn set(db: &Connection, b: &Value) -> Result<Vec<String>, String> {
    if !b["interval"].is_null() {
        let m = b["interval"].as_i64().filter(|m| INTERVALS.contains(m)).ok_or("检查间隔只能是 1 / 3 / 5 / 10 / 30 / 60 分钟")?;
        store::set_setting(db, "follows_interval", &m.to_string()).map_err(|e| e.to_string())?;
        if b["keywords"].is_null() && b["wechat"].is_null() {
            return Ok(list(db));
        }
    }
    if !b["keywords"].is_null() {
        set_keywords(db, &b["keywords"])?;
        if b["wechat"].is_null() {
            return Ok(list(db));
        }
    }
    let Some(a) = b["wechat"].as_array() else { return Err("wechat 只能是会话 id 的数组".into()) };
    let mut v: Vec<String> = a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    v.dedup();
    if v.len() > 50 {
        return Err("最多关注 50 个会话".into());
    }
    store::set_setting(db, "follows_wechat", &json!(v).to_string()).map_err(|e| e.to_string())?;
    // 预热要等关注满 30 秒（给人反悔的时间），从这一刻算
    store::set_setting(db, "follows_changed_at", &now().to_string()).map_err(|e| e.to_string())?;
    Ok(v)
}

/// 关注的微信会话多久读一次会话表看有没有新消息（分钟，用户可选；每次要解密约十几秒，不给更密的档）
// 加 1、3 分钟（用户要更勤地看群）
const INTERVALS: [i64; 6] = [1, 3, 5, 10, 30, 60];

pub fn interval(db: &Connection) -> i64 {
    store::setting(db, "follows_interval", "10").parse().ok().filter(|m| INTERVALS.contains(m)).unwrap_or(10)
}

/// 关注的关键词（方案第一节「某个关键词」）：任一平台新采到的内容，标题 / 正文里出现就算
pub fn keywords(db: &Connection) -> Vec<String> {
    serde_json::from_str(&store::setting(db, "follows_keywords", "[]")).unwrap_or_default()
}

fn set_keywords(db: &Connection, a: &Value) -> Result<(), String> {
    let Some(a) = a.as_array() else { return Err("keywords 只能是关键词数组".into()) };
    let mut v: Vec<String> = vec![];
    for k in a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if k.chars().count() > 20 {
            return Err("关键词最长 20 个字".into());
        }
        if !v.iter().any(|x| x == k) {
            v.push(k.to_string());
        }
    }
    if v.len() > 20 {
        return Err("最多关注 20 个关键词".into());
    }
    // 新加的词从现在算起：之前采到的不算新
    let old = keywords(db);
    for k in v.iter().filter(|k| !old.contains(k)) {
        store::set_setting(db, &format!("follow_seen_kw_{k}"), &now().to_string()).map_err(|e| e.to_string())?;
    }
    store::set_setting(db, "follows_keywords", &json!(v).to_string()).map_err(|e| e.to_string())
}

/// 关注的作者：[{platform, author_id, author}]
pub fn authors(db: &Connection) -> Vec<Value> {
    serde_json::from_str(&store::setting(db, "follows_authors", "[]")).unwrap_or_default()
}

/// 后台要读的微信会话：关注的 + 开了 AI 跟进的（在做）。后者不算「关注」，首页不列
pub fn read_list(db: &Connection) -> Vec<String> {
    let mut v = list(db);
    for u in crate::work::tracked(db) {
        if !v.contains(&u) {
            v.push(u);
        }
    }
    v
}

fn author_key(a: &Value) -> String {
    let id = a["author_id"].as_str().unwrap_or("");
    format!("{}/{}", a["platform"].as_str().unwrap_or(""), if id.is_empty() { a["author"].as_str().unwrap_or("") } else { id })
}

/// 关注的会话：(平台, 会话 id)。微信是关注的会话，飞书是设置里选的群（推送按会话合并新消息用）
pub fn chats(db: &Connection) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = list(db).into_iter().map(|u| ("wechat-local".to_string(), u)).collect();
    v.extend(crate::feishu::config(db)["chats"].as_array().into_iter().flatten().filter_map(|c| c["chat_id"].as_str().map(|id| ("feishu".to_string(), id.to_string()))));
    v
}

/// 关注的东西在实体表里的筛选条件（定期整理用）：关注的微信会话、飞书群、作者、关键词，与上面「现状」同一套认法。
/// 返回 (带括号的 SQL 条件, 参数)；什么都没关注时 None
pub fn match_sql(db: &Connection) -> Option<(String, Vec<rusqlite::types::Value>)> {
    use rusqlite::types::Value as Sql;
    let qs = |n: usize| vec!["?"; n].join(",");
    let (mut w, mut a): (Vec<String>, Vec<Sql>) = (vec![], vec![]);
    let chats = list(db);
    if !chats.is_empty() {
        w.push(format!("(platform='wechat-local' AND kind='chat' AND id IN ({}))", qs(chats.len())));
        a.extend(chats.into_iter().map(Sql::Text));
    }
    let fs: Vec<String> = crate::feishu::config(db)["chats"].as_array().into_iter().flatten().filter_map(|c| c["chat_id"].as_str().map(String::from)).collect();
    if !fs.is_empty() {
        w.push(format!("(platform='feishu' AND kind='chat' AND id IN ({}))", qs(fs.len())));
        a.extend(fs.into_iter().map(Sql::Text));
    }
    for au in authors(db) {
        let (id, name) = (au["author_id"].as_str().unwrap_or(""), au["author"].as_str().unwrap_or(""));
        let (col, val) = if id.is_empty() { ("author", name) } else { ("author_id", id) };
        w.push(format!("(platform=? AND CAST(json_extract(data,'$.{col}') AS TEXT)=?)"));
        a.extend([Sql::Text(au["platform"].as_str().unwrap_or("").into()), Sql::Text(val.into())]);
    }
    for k in keywords(db) {
        w.push("instr(COALESCE(json_extract(data,'$.title'),'') || ' ' || COALESCE(json_extract(data,'$.content'),''), ?) > 0".into());
        a.push(Sql::Text(k));
    }
    (!w.is_empty()).then(|| (format!("({})", w.join(" OR ")), a))
}

/// 关注 / 取消关注一个作者。有 author_id 用 id 认人（改名也认得），没有（公众号文章）用名字
pub fn set_author(db: &Connection, b: &Value) -> Result<Vec<Value>, String> {
    let platform = b["platform"].as_str().unwrap_or("").trim();
    let a = json!({ "platform": platform, "author_id": b["author_id"].as_str().unwrap_or("").trim(), "author": b["author"].as_str().unwrap_or("").trim() });
    if platform.is_empty() || (a["author_id"] == "" && a["author"] == "") {
        return Err("缺少平台或作者".into());
    }
    let key = author_key(&a);
    // 带微信号重新关注 / 取消时，把同平台同名、只存了名字的旧关注一起换掉
    let legacy = |x: &Value| a["author_id"] != "" && x["platform"] == a["platform"] && x["author_id"].as_str().unwrap_or("").is_empty() && x["author"] == a["author"];
    let mut v: Vec<Value> = authors(db).into_iter().filter(|x| author_key(x) != key && !legacy(x)).collect();
    if b["on"].as_bool().unwrap_or(true) {
        if v.len() >= 50 {
            return Err("最多关注 50 个作者".into());
        }
        v.push(a);
        // 从现在算起：关注前已经采到的不算新
        store::set_setting(db, &format!("follow_seen_author_{key}"), &now().to_string()).map_err(|e| e.to_string())?;
    }
    store::set_setting(db, "follows_authors", &json!(v).to_string()).map_err(|e| e.to_string())?;
    Ok(v)
}

/// 关注对象的现状：微信取会话缓存里的未读、摘要、时间；飞书取已同步的群。新的在前
pub fn status(db: &Connection) -> Value {
    let wanted = list(db);
    let cache: Value = serde_json::from_str(&store::setting(db, "wechat_chats_cache", "{}")).unwrap_or(Value::Null);
    let by: HashMap<&str, &Value> = cache["chats"].as_array().into_iter().flatten().filter_map(|c| c["username"].as_str().map(|u| (u, c))).collect();
    let kws = keywords(db);
    let (nm, me) = (names(db), crate::feedback::install_id(db));
    let mut items: Vec<Value> = wanted
        .iter()
        .map(|u| match by.get(u.as_str()) {
            Some(c) => json!({ "source": "wechat", "id": u, "name": c["name"], "unread": wx_unread(db, u, c), "summary": c["summary"], "last_time": c["last_time"], "is_group": c["is_group"], "hits": wx_hits(db, u, &kws) }),
            // 本机没有：名字表里别台记着的给名字和所在电脑，界面据此归组；动静另由 /api/follows/remote 去问那台
            None => match nm.get(u.as_str()).filter(|v| v["d"].as_str() != Some(me.as_str())) {
                Some(v) => json!({ "source": "wechat", "id": u, "name": v["n"], "unread": 0, "summary": "", "last_time": 0, "missing": true, "at": v["d"] }),
                None => json!({ "source": "wechat", "id": u, "name": u, "unread": 0, "summary": "", "last_time": 0, "missing": true }),
            },
        })
        .collect();
    // 飞书：设置里选的群；「新」= 上次在囤囤鼠里看过之后进来的消息数
    let fs = crate::feishu::config(db);
    for c in fs["chats"].as_array().into_iter().flatten() {
        let id = c["chat_id"].as_str().unwrap_or("");
        let seen: i64 = store::setting(db, &format!("follow_seen_feishu_{id}"), "0").parse().unwrap_or(0);
        let newer = store::count(db, "SELECT COUNT(*) FROM entities WHERE platform='feishu' AND kind='message' AND json_extract(data,'$.chat_id')=?1 AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?2", rusqlite::params![id, seen]).unwrap_or(0);
        let last = db
            .query_row("SELECT json_extract(data,'$.content'), CAST(json_extract(data,'$.create_time') AS INTEGER) FROM entities WHERE platform='feishu' AND kind='message' AND json_extract(data,'$.chat_id')=?1 ORDER BY CAST(json_extract(data,'$.create_time') AS INTEGER) DESC LIMIT 1", [id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?)))
            .unwrap_or((None, None));
        items.push(json!({ "source": "feishu", "id": id, "name": c["name"], "unread": newer, "summary": last.0.unwrap_or_default().chars().take(40).collect::<String>(), "last_time": last.1.unwrap_or(0), "is_group": true }));
    }
    // 作者：看过之后新采到的内容数 + 最新一条
    // ponytail: json_extract 全表扫 entities，几万条内毫秒级；量大再给 author_id 建表达式索引
    // 微信群里关注的人不在这里列：聊天消息不算「新内容」，他们在群的「今天」里看
    for a in authors(db).into_iter().filter(|a| a["platform"] != "wechat-local") {
        let key = author_key(&a);
        let (platform, id, name) = (a["platform"].as_str().unwrap_or(""), a["author_id"].as_str().unwrap_or(""), a["author"].as_str().unwrap_or(""));
        let (col, val) = if id.is_empty() { ("author", name) } else { ("author_id", id) };
        let seen: i64 = store::setting(db, &format!("follow_seen_author_{key}"), "0").parse().unwrap_or(0);
        let w = format!("platform=?1 AND kind NOT IN ('comment','message') AND CAST(json_extract(data,'$.{col}') AS TEXT)=?2");
        let newer = store::count(db, &format!("SELECT COUNT(*) FROM entities WHERE {w} AND first_seen > ?3"), rusqlite::params![platform, val, seen]).unwrap_or(0);
        let last = db
            .query_row(&format!("SELECT kind, id, COALESCE(json_extract(data,'$.title'), json_extract(data,'$.content'), ''), first_seen FROM entities WHERE {w} ORDER BY first_seen DESC LIMIT 1"),
                rusqlite::params![platform, val], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))
            .ok();
        items.push(json!({ "source": "author", "id": key, "platform": platform, "name": if name.is_empty() { id } else { name }, "unread": newer,
            "summary": last.as_ref().map(|l| l.2.chars().take(40).collect::<String>()).unwrap_or_default(), "last_time": last.as_ref().map(|l| l.3).unwrap_or(0),
            "ref": last.as_ref().map(|l| json!({ "platform": platform, "kind": l.0, "id": l.1 })) }));
    }
    // 关键词：看过之后新采到、标题或正文含这个词的内容（任一平台）
    for k in keywords(db) {
        let seen: i64 = store::setting(db, &format!("follow_seen_kw_{k}"), "0").parse().unwrap_or(0);
        let (newer, last) = keyword_news(db, &k, seen).unwrap_or_else(|e| {
            crate::elog!("[nuttle] 关注：找关键词没成：{e}");
            (0, None)
        });
        items.push(json!({ "source": "keyword", "id": k, "name": k, "unread": newer,
            "summary": last.as_ref().map(|l| l.3.chars().take(40).collect::<String>()).unwrap_or_default(), "last_time": last.as_ref().map(|l| l.4).unwrap_or(0),
            "ref": last.as_ref().map(|l| json!({ "platform": l.0, "kind": l.1, "id": l.2 })) }));
    }
    items.sort_by_key(|i| std::cmp::Reverse(i["last_time"].as_i64().unwrap_or(0)));
    // 候选只在关注少于 3 个时给（界面也只在那时显示），省得每次轮询都扫一遍
    let sug = if items.len() < 3 { suggest(db, &wanted, &cache) } else { json!({}) };
    json!({
        "items": items,
        "keywords": keywords(db),
        "suggest": sug,
        "wechat_enabled": crate::wechat_local::chats_on(db),
        "refreshed_at": cache["refreshed_at"].as_i64().unwrap_or(0),
        "interval": interval(db),
    })
}

/// 候选：近 30 天采到内容最多的作者 + 微信最近有消息的会话（都排除已关注的）。只是候选，人点了才关注
fn suggest(db: &Connection, wanted: &[String], cache: &Value) -> Value {
    let followed: Vec<String> = authors(db).iter().map(author_key).collect();
    let authors: Vec<Value> = store::rows(
        db,
        "SELECT platform, COALESCE(CAST(json_extract(data,'$.author_id') AS TEXT),'') AS author_id, json_extract(data,'$.author') AS author, COUNT(*) AS n
         FROM entities WHERE kind NOT IN ('comment','message') AND first_seen > ?1 AND COALESCE(json_extract(data,'$.author'),'') != ''
         GROUP BY platform, author_id, author ORDER BY n DESC LIMIT 20",
        [now() - 30 * 86400],
    )
    .unwrap_or_default()
    .into_iter()
    .map(Value::Object)
    .filter(|a| !followed.contains(&author_key(a)))
    .take(6)
    .collect();
    let mut chats: Vec<&Value> = cache["chats"].as_array().into_iter().flatten().filter(|c| !wanted.iter().any(|w| c["username"] == w.as_str())).collect();
    chats.sort_by_key(|c| std::cmp::Reverse(c["last_time"].as_i64().unwrap_or(0)));
    let chats: Vec<Value> = chats.into_iter().take(6).map(|c| json!({ "id": c["username"], "name": c["name"], "is_group": c["is_group"], "summary": c["summary"] })).collect();
    json!({ "authors": authors, "chats": chats })
}

/// 微信会话的「新」：微信自己的未读要在微信里点开才清零，在囤囤鼠里看过就以那一刻为界——
/// 记下当时最后一条的时间和微信未读数，之后只算比它新的、未读数多出来的部分
fn wx_unread(db: &Connection, id: &str, c: &Value) -> i64 {
    let cur = c["unread"].as_i64().unwrap_or(0);
    let seen = store::setting(db, &format!("follow_seen_wechat_{id}"), "");
    let Some((t, base)) = seen.split_once(':').and_then(|(t, b)| Some((t.parse::<i64>().ok()?, b.parse::<i64>().ok()?))) else { return cur };
    if c["last_time"].as_i64().unwrap_or(0) <= t || cur == 0 {
        0
    } else if cur >= base {
        (cur - base).max(1)
    } else {
        cur // 在微信里读过又来了新的：微信的数就是对的
    }
}

/// 在囤囤鼠里看过了：之后进来的才算新
pub fn mark_seen(db: &Connection, source: &str, id: &str) -> Result<(), String> {
    if source == "wechat" {
        let cache: Value = serde_json::from_str(&store::setting(db, "wechat_chats_cache", "{}")).unwrap_or(Value::Null);
        let c = cache["chats"].as_array().into_iter().flatten().find(|c| c["username"] == id).cloned().unwrap_or(Value::Null);
        let v = format!("{}:{}", c["last_time"].as_i64().unwrap_or(0), c["unread"].as_i64().unwrap_or(0));
        return store::set_setting(db, &format!("follow_seen_wechat_{id}"), &v).map_err(|e| e.to_string());
    }
    let k = match source {
        "feishu" => format!("follow_seen_feishu_{id}"),
        "author" => format!("follow_seen_author_{id}"),
        "keyword" => format!("follow_seen_kw_{id}"),
        _ => return Ok(()),
    };
    store::set_setting(db, &k, &now().to_string()).map_err(|e| e.to_string())
}

/// 重新读微信会话表（未读、摘要），更新缓存。开着「本机数据」且有关注时才读
pub fn refresh(app: &Shared) -> Result<(), String> {
    let (generation, dir) = {
        let db = app.db();
        let generation = crate::wechat_local::chat_access(&db).map_err(|err| {
            if crate::wechat_local::chats_on(&db) {
                err
            } else {
                "请先在「来源 → 微信」开启「聊天与群聊」".to_owned()
            }
        })?;
        (generation, store::setting(&db, "wechat_local_dir", ""))
    };
    let mut r = crate::wechat_local::chats((!dir.is_empty()).then_some(dir.as_str()), &app.data.join("wechat-tmp"))?;
    r["refreshed_at"] = json!(now());
    let body = r.to_string();   // 几百 KB，先拼好再拿库锁
    {
        let db = app.db();
        crate::wechat_local::check_chat_access(&db, generation)?;
        store::set_setting(&db, "wechat_chats_cache", &body).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 后台：有关注、开着本机数据时，每 30 分钟刷新一次
pub async fn run(app: Shared) {
    // 每 15 秒看一眼：到了间隔就读一次会话表（重启后不用再等满一个周期；失败的那次也算一次，免得反复去解密重试），
    // 再给关注的会话预热消息缓存。两步都只在有关注、开着本机数据时做
    let mut last_try = 0;
    let mut failed: HashMap<String, i64> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        // 实时由微信看门狗（wx_watch）推 SSE 负责；这里只做固定 5 分钟的静默兜底：
        // 看门狗漏事件 / 微信关着没文件事件 / 换账号时，也保证库里数据最终同步过来（不再让用户选间隔）。
        const FALLBACK_MIN: i64 = 5;
        let read = store::with_reader(&app, |db| {
            let refreshed: i64 = serde_json::from_str::<Value>(&store::setting(db, "wechat_chats_cache", "{}")).ok().and_then(|c| c["refreshed_at"].as_i64()).unwrap_or(0);
            (!read_list(db).is_empty() && crate::wechat_local::chats_on(db), refreshed, FALLBACK_MIN)
        })
        .await;
        let (active, refreshed, minutes) = match read {
            Ok(v) => v,
            Err(e) => {
                crate::elog!("[nuttle] 关注：读设置没成：{e}");
                continue;
            }
        };
        if !active {
            continue;
        }
        if due(true, refreshed.max(last_try), minutes, now()) {
            last_try = now();
            let a = app.clone();
            match tokio::task::spawn_blocking(move || refresh(&a)).await {
                Ok(Err(e)) => crate::elog!("[nuttle] 关注刷新失败：{e}"),
                Err(e) => crate::elog!("[nuttle] 关注刷新失败：{e}"),
                _ => crate::events::emit("wx"), // 兜底刷到了也推一下前端
            }
        }
        let a = app.clone();
        let f = std::mem::take(&mut failed);
        if let Ok(f) = tokio::task::spawn_blocking(move || warm(&a, f, minutes)).await {
            failed = f;
        }
    }
}

/// 预热：关注的会话不用等人点开才去解析——关注满 30 秒后先把最近 500 条读进缓存
/// （首次要解密消息库，约 1 分钟），之后会话表显示有比缓存新的消息就重读。点开对话框直接用缓存。
/// failed：读失败的会话与时间，一个检查间隔内不重试
fn warm(app: &Shared, mut failed: HashMap<String, i64>, minutes: i64) -> HashMap<String, i64> {
    // 锁里只取字符串；几百 KB 的会话缓存放锁外解析（慢库锁日志里这一处每分钟一次、最长 0.6 秒）
    let (wanted, changed, dir, raw) = {
        let db = app.db();
        (read_list(&db), store::setting(&db, "follows_changed_at", "0").parse::<i64>().unwrap_or(0), store::setting(&db, "wechat_local_dir", ""), store::setting(&db, "wechat_chats_cache", "{}"))
    };
    let cache: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let last: HashMap<String, i64> = cache["chats"].as_array().into_iter().flatten().filter_map(|c| Some((c["username"].as_str()?.to_string(), c["last_time"].as_i64().unwrap_or(0)))).collect();
    if now() - changed < 30 {
        return failed;
    }
    failed.retain(|u, t| wanted.contains(u) && now() - *t < minutes * 60);
    let todo: Vec<&String> = wanted.iter().filter(|u| !failed.contains_key(*u)).collect();
    for u in todo {
        let path = crate::wechat_local::chat_cache_path(&app.data, u, WARM_LIMIT);
        let cached = mtime(&path);
        let lm = last.get(u).copied().unwrap_or(0);
        let seen = WARMED.lock().unwrap_or_else(|e| e.into_inner()).get(u).copied();
        if stale(cached, lm, seen) {
            if let Err(e) = crate::wechat_local::chat_cached(&app.data, (!dir.is_empty()).then_some(dir.as_str()), u, WARM_LIMIT, false) {
                crate::elog!("[nuttle] 预热关注的会话 {u} 失败：{e}");
                failed.insert(u.clone(), now());
                continue;
            }
        }
        WARMED.lock().unwrap_or_else(|e| e.into_inner()).insert(u.clone(), lm);
        if let Err(e) = ingest_cache(app, u, &path) {
            crate::elog!("[nuttle] 关注的会话 {u} 存入失败：{e}");
        }
    }
    failed
}

fn mtime(p: &std::path::Path) -> Option<i64> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64)
}

/// 群聊进库：缓存比上次存入时新，就把其中比上次最新一条还新的消息存进囤囤鼠（同一秒的再交一遍，按 id 去重）。
/// 进度记在 wx_ingested_<会话> = 「缓存时间:最新消息时间」
fn ingest_cache(app: &Shared, u: &str, path: &std::path::Path) -> Result<(), String> {
    let Some(m) = mtime(path) else { return Ok(()) };
    let key = format!("wx_ingested_{u}");
    let mark = store::setting(&app.db(), &key, "");
    let (done_m, done_ts) = mark.split_once(':').and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?))).unwrap_or((0, 0));
    if m <= done_m {
        return Ok(());
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let generation = crate::wechat_local::cached_generation(&v);
    crate::wechat_local::check_chat_access(&app.db(), generation)?;
    if v["v"] != crate::wechat_local::CHAT_CACHE_V {
        let _ = std::fs::remove_file(path);   // 旧版本留下的，下一轮重读
        return Ok(());
    }
    if v["username"] != u {
        return Err(crate::wechat_local::CHAT_CHANGED.into());
    }
    let all = v["messages"].as_array().cloned().unwrap_or_default();
    // 缓存只有最近 500 条：上次进度比缓存里最早的一条还早、缓存又是满的，中间就有一段没进库（合盖一晚、一小时刷屏超过 500 条）。
    // 补读这个会话更多的消息（按 id 与「时间 + 正文」去重），不让那一段永久漏掉（自检 High）
    let oldest = all.iter().filter_map(|x| x["ts"].as_i64()).min().unwrap_or(0);
    if done_ts > 0 && all.len() >= WARM_LIMIT && oldest > done_ts {
        let dir = store::setting(&app.db(), "wechat_local_dir", "");
        match crate::wechat_local::import_chats(app, (!dir.is_empty()).then_some(dir.as_str()), &app.data.join("wechat-tmp"), &[u.to_string()], GAP_FILL) {
            Ok(r) => crate::elog!("[nuttle] 关注的会话 {u} 两次检查之间超过 {WARM_LIMIT} 条，已补读 {} 条", r["messages"]),
            Err(e) => crate::elog!("[nuttle] 关注的会话 {u} 补读中间漏掉的消息失败：{e}"),
        }
    }
    let msgs: Vec<Value> = all.into_iter().filter(|x| x["ts"].as_i64().unwrap_or(0) >= done_ts).collect();
    let top = msgs.iter().filter_map(|x| x["ts"].as_i64()).max().unwrap_or(done_ts);
    let db = app.db();
    crate::wechat_local::check_chat_access(&db, generation)?;
    crate::wechat_local::ingest_msgs(&db, u, v["name"].as_str().unwrap_or(u), &msgs).map_err(|e| e.to_string())?;
    store::set_setting(&db, &key, &format!("{m}:{top}")).map_err(|e| e.to_string())
}

/// 隔这么久（秒）不管变没变都重数一遍：邮件正文、语音转写这类后补的文字不动条数和 last_seen
const RECOUNT: i64 = 600;
/// 每个关注会话上次数出的关键词命中：(算的时间, 条数|看过的时间|关键词, 结果)
static HITS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, (i64, String, Value)>>> = std::sync::LazyLock::new(Default::default);

/// 平台、种类、编号、标题、采到的时间
type KwHit = (String, String, String, String, i64);
/// 标题或正文含这个词的内容：看过（`seen`）之后新采到几条、最新的是哪条。
/// 只有第一次扫全部，之后只看上次以后进来的和又被看到的：真实库 2.7 万条、70 MB 正文，原来一个词每次从头读一秒多，
/// 微信一来消息就重算，常年占掉四分之一的 CPU。删过内容（条数对不上）或到了 RECOUNT 就重新全扫；全扫先从搜索索引里挑出可能有的，
/// 再逐条核对（两个关注的词 373 → 17、371 → 64 毫秒，命中一条不差）
fn keyword_news(db: &Connection, k: &str, seen: i64) -> rusqlite::Result<(usize, Option<KwHit>)> {
    #[derive(Default)]
    struct Scan {
        at: i64,
        rows: i64,
        max: i64,
        last: i64,
        hits: HashMap<i64, KwHit>,
    }
    static SCANS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Scan>>> = std::sync::LazyLock::new(Default::default);
    let mut scans = SCANS.lock().unwrap_or_else(|p| p.into_inner());
    let s = scans.entry(format!("{}\n{k}", db.path().unwrap_or(""))).or_default();
    // 一句话取齐，几个数才是同一时刻的；取完又进来的，下次从这里接着看
    let (rows, max, last, added): (i64, i64, i64, i64) = db.query_row(
        "SELECT (SELECT COUNT(*) FROM entities), (SELECT COALESCE(MAX(rowid),0) FROM entities), (SELECT COALESCE(MAX(last_seen),0) FROM entities), (SELECT COUNT(*) FROM entities WHERE rowid > ?1)",
        [if s.at == 0 { i64::MAX } else { s.max }],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let full = now() - s.at >= RECOUNT || rows != s.rows + added;
    // 评论、聊天、直播弹幕与进场不算；词太短用不上搜索索引时，走 (platform, kind, first_seen) 索引先按种类筛掉，那十几万条不用读出正文
    let kinds = "kind NOT IN ('comment','message','live_comment','live_member')";
    let hit = "instr(COALESCE(json_extract(data,'$.title'),'') || ' ' || COALESCE(json_extract(data,'$.content'),''), ?1) > 0";
    let (from, may) = ((s.max, s.last), crate::find::maybe(k, 2).filter(|_| full));
    let (w, args): (String, Vec<&dyn rusqlite::ToSql>) = match &may {
        Some((rows, q)) => (format!("WHERE {rows} AND {kinds} AND {hit}"), vec![&k, q]),
        None if full => (format!("INDEXED BY idx_ent_time WHERE {kinds} AND {hit}"), vec![&k]),
        None => (format!("WHERE (rowid > ?2 OR last_seen >= ?3) AND {kinds}"), vec![&k, &from.0, &from.1]),
    };
    let mut st = db.prepare(&format!("SELECT rowid, {hit}, platform, kind, id, substr(COALESCE(json_extract(data,'$.title'), json_extract(data,'$.content'), ''), 1, 40), COALESCE(first_seen, 0) FROM entities {w}"))?;
    let mut found = st.query(args.as_slice())?;
    if full {
        s.hits.clear();
    }
    while let Some(r) = found.next()? {
        let id: i64 = r.get(0)?;
        if r.get(1)? {
            s.hits.insert(id, (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?));
        } else {
            s.hits.remove(&id);
        }
    }
    (s.rows, s.max, s.last) = (rows, max, last);
    if full {
        s.at = now();
    }
    Ok((s.hits.values().filter(|h| h.4 > seen).count(), s.hits.values().max_by_key(|h| h.4).cloned()))
}

/// 关注的关键词在这个会话里的命中：上次在囤囤鼠里看过这个会话之后存进来的消息，按词计数，不分大小写。
/// 返回 [{k, n}]，只列命中的词
fn wx_hits(db: &Connection, id: &str, kws: &[String]) -> Value {
    if kws.is_empty() {
        return json!([]);
    }
    let seen = store::setting(db, &format!("follow_seen_wechat_{id}"), "");
    let since = seen.split_once(':').and_then(|(t, _)| t.parse::<i64>().ok()).unwrap_or(0);
    // 没进新消息就用上次数的：原来每次把 33 个关注会话的 2.3 万条消息重读一遍。10 分钟重数一次，兜住后补的文字（语音转写）
    let n = store::count(db, "SELECT COUNT(*) FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.chat_id')=?1", [id]).unwrap_or(-1);
    let (key, sig) = (format!("{}\n{id}", db.path().unwrap_or("")), format!("{n}|{since}|{}", kws.join("\n")));
    if let Some((_, _, v)) = HITS.lock().unwrap_or_else(|p| p.into_inner()).get(&key).filter(|(at, s, _)| *s == sig && now() - at < RECOUNT) {
        return v.clone();
    }
    let texts: Vec<String> = db
        .prepare("SELECT LOWER(COALESCE(json_extract(data,'$.content'),'')) FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.chat_id')=?1 AND CAST(json_extract(data,'$.create_time') AS INTEGER) > ?2")
        .and_then(|mut s| s.query_map(rusqlite::params![id, since], |r| r.get(0)).map(|rs| rs.filter_map(Result::ok).collect()))
        .unwrap_or_default();
    let v = json!(kws
        .iter()
        .filter_map(|k| {
            let lk = k.to_lowercase();
            let n = texts.iter().filter(|t| t.contains(&lk)).count();
            (n > 0).then(|| json!({ "k": k, "n": n }))
        })
        .collect::<Vec<_>>());
    HITS.lock().unwrap_or_else(|p| p.into_inner()).insert(key, (now(), sig, v.clone()));
    v
}

/// 打开对话框默认看最近 500 条，预热同一个缓存
const WARM_LIMIT: usize = 500;
/// 两次检查之间超过 500 条时补读的上限。ponytail: 超过 1 万条的那一段仍会漏，日志里能看到补读了多少
const GAP_FILL: usize = 10_000;

/// 每个会话上次按会话表哪个「最后消息时间」读过缓存（本次运行内）
static WARMED: std::sync::LazyLock<std::sync::Mutex<HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);

/// 没有缓存；或会话表的最后消息时间变了（本次运行读过时）；没读过时比缓存写入时间新。
/// 原来只比缓存写入时间：晚到的消息（手机后同步到电脑、发送时间早于缓存写入）永远不重读
fn stale(cached_at: Option<i64>, last_msg: i64, seen: Option<i64>) -> bool {
    cached_at.is_none_or(|t| match seen {
        Some(s) => last_msg != s,
        None => last_msg > t,
    })
}

/// 有关注、开着本机数据，且距上次（成功或失败）已过间隔
fn due(active: bool, last: i64, minutes: i64, now: i64) -> bool {
    active && now - last >= minutes * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TC-WK-02：后台读取名单 = 关注 ∪ 开了 AI 跟进的微信会话；后者不算关注
    #[test]
    fn read_list_includes_tracked() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-rl-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        set(&db, &json!({ "wechat": ["a", "b"] })).unwrap();
        crate::work::set_convo(&db, &json!({ "platform": "wechat-local", "chat_id": "b", "enabled": true }), true).unwrap();
        crate::work::set_convo(&db, &json!({ "platform": "wechat-local", "chat_id": "c", "enabled": true }), true).unwrap();
        crate::work::set_convo(&db, &json!({ "platform": "wechat-local", "chat_id": "d", "enabled": false }), true).unwrap();
        assert_eq!(read_list(&db), vec!["a", "b", "c"]);
        assert_eq!(list(&db), vec!["a", "b"]);
    }

    /// 名字表合并——别台的照收，本机有的以本机为准，取消关注的去掉；本机没有的会话带上别台记着的名字和电脑
    #[test]
    fn names_merge_and_missing_at() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-nm-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        let me = crate::feedback::install_id(&db);
        set(&db, &json!({ "wechat": ["a@chatroom", "b@chatroom", "c@chatroom"] })).unwrap();
        store::set_setting(&db, "wechat_chats_cache", &json!({ "chats": [{ "username": "a@chatroom", "name": "本机群", "last_time": 1 }] }).to_string()).unwrap();
        let add = json!({ "a@chatroom": { "n": "旧名", "d": "win" }, "b@chatroom": { "n": "那台的群", "d": "win" }, "x@chatroom": { "n": "不关注了", "d": "win" }, "bad": { "n": 1 } });
        let m = sync_names(&db, add.as_object().unwrap());
        assert_eq!(m["a@chatroom"], json!({ "n": "本机群", "d": me }), "本机有的以本机为准");
        assert_eq!(m["b@chatroom"]["n"], "那台的群");
        assert!(!m.contains_key("x@chatroom") && !m.contains_key("bad"), "不关注的、缺字段的不留");
        assert_eq!(missing(&db), vec!["b@chatroom", "c@chatroom"]);
        let s = status(&db);
        let it = |id: &str| s["items"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
        assert_eq!((it("b@chatroom")["name"].clone(), it("b@chatroom")["at"].clone(), it("b@chatroom")["missing"].clone()), (json!("那台的群"), json!("win"), json!(true)));
        assert!(it("c@chatroom")["at"].is_null() && it("c@chatroom")["name"] == "c@chatroom", "哪台都没记着的照旧");
        assert!(it("a@chatroom")["missing"].is_null());
    }

    #[test]
    fn status_from_cache_and_feishu() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        assert_eq!(set(&db, &json!({ "wechat": "x" })).unwrap_err(), "wechat 只能是会话 id 的数组");
        set(&db, &json!({ "wechat": ["g1@chatroom", "u2", "gone"] })).unwrap();
        store::set_setting(&db, "wechat_chats_cache", &json!({ "chats": [
            { "username": "g1@chatroom", "name": "产品群", "unread": 12, "summary": "大家在讨论定价", "last_time": 200, "is_group": true },
            { "username": "u2", "name": "张三", "unread": 0, "summary": "好的", "last_time": 100, "is_group": false },
            { "username": "other", "name": "没关注", "unread": 3, "summary": "x", "last_time": 300, "is_group": false } ], "refreshed_at": 5 }).to_string()).unwrap();
        // 飞书：一个关注的群，两条消息，看过之后只剩一条新的
        store::set_setting(&db, "feishu", &json!({ "chats": [{ "chat_id": "oc_1", "name": "飞书群" }] }).to_string()).unwrap();
        for (i, t) in [("m1", 150), ("m2", 250)] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('feishu','message',?1,'t',?2,1,1)",
                rusqlite::params![i, json!({ "chat_id": "oc_1", "content": format!("消息{i}"), "create_time": t }).to_string()]).unwrap();
        }
        let s = status(&db);
        let names: Vec<&str> = s["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["飞书群", "产品群", "张三", "gone"], "按最后消息时间，新的在前；没关注的不出现");
        assert_eq!((s["items"][0]["unread"].as_i64(), s["items"][0]["summary"].as_str()), (Some(2), Some("消息m2")));
        assert_eq!(s["items"][1]["unread"], 12, "微信用会话表自带的未读");
        assert_eq!(s["items"][3]["missing"], true, "缓存里找不到的会话标出来");
        store::set_setting(&db, "follow_seen_feishu_oc_1", "200").unwrap();
        assert_eq!(status(&db)["items"][0]["unread"], 1, "看过之后只算新进来的");
        // 微信：在囤囤鼠里看过就清零（微信自己的未读还是 12）；之后来 2 条新的只算 2
        mark_seen(&db, "wechat", "g1@chatroom").unwrap();
        assert_eq!(status(&db)["items"][1]["unread"], 0, "看过了，微信那边没点开也不再算新");
        store::set_setting(&db, "wechat_chats_cache", &json!({ "chats": [
            { "username": "g1@chatroom", "name": "产品群", "unread": 14, "summary": "新消息", "last_time": 260, "is_group": true } ] }).to_string()).unwrap();
        assert_eq!(status(&db)["items"].as_array().unwrap().iter().find(|i| i["id"] == "g1@chatroom").unwrap()["unread"], 2);
    }

    #[test]
    fn author_follow_counts_new_content() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-a-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        let ins = |id: &str, kind: &str, data: Value, t: i64| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('xiaohongshu',?1,?2,'t',?3,?4,?4)",
                rusqlite::params![kind, id, data.to_string(), t]).unwrap();
        };
        assert_eq!(set_author(&db, &json!({ "platform": "xiaohongshu" })).unwrap_err(), "缺少平台或作者");
        set_author(&db, &json!({ "platform": "xiaohongshu", "author_id": "u1", "author": "露营博主" })).unwrap();
        store::set_setting(&db, "follow_seen_author_xiaohongshu/u1", "100").unwrap();
        ins("n1", "note", json!({ "author_id": "u1", "title": "旧笔记" }), 50);
        ins("n2", "note", json!({ "author_id": "u1", "title": "新笔记" }), 200);
        ins("n3", "note", json!({ "author_id": "u2", "title": "别人的" }), 300);
        ins("c1", "comment", json!({ "author_id": "u1", "content": "评论不算" }), 400);
        let s = status(&db);
        let a = &s["items"][0];
        assert_eq!((a["source"].as_str(), a["name"].as_str(), a["unread"].as_i64(), a["summary"].as_str()), (Some("author"), Some("露营博主"), Some(1), Some("新笔记")));
        assert_eq!(a["ref"]["id"], "n2");
        mark_seen(&db, "author", "xiaohongshu/u1").unwrap();
        assert_eq!(status(&db)["items"][0]["unread"], 0);
        set_author(&db, &json!({ "platform": "xiaohongshu", "author_id": "u1", "on": false })).unwrap();
        assert!(authors(&db).is_empty(), "取消关注");
    }

    #[test]
    fn keyword_follow_and_suggest() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-k-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        let t = now();
        let ins = |id: &str, kind: &str, data: Value, ts: i64| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('reddit',?1,?2,'t',?3,?4,?4)",
                rusqlite::params![kind, id, data.to_string(), ts]).unwrap();
        };
        ins("p1", "post", json!({ "title": "露营帐篷推荐", "author": "a1" }), t - 100);
        assert_eq!(set(&db, &json!({ "keywords": ["x".repeat(21)] })).unwrap_err(), "关键词最长 20 个字");
        set(&db, &json!({ "keywords": ["帐篷", "帐篷", " "] })).unwrap();
        assert_eq!(keywords(&db), vec!["帐篷"], "去重、去空");
        ins("p2", "post", json!({ "title": "新帐篷开箱", "author": "a1" }), t + 10);
        ins("c1", "comment", json!({ "content": "帐篷评论不算" }), t + 20);
        let s = status(&db);
        let k = s["items"].as_array().unwrap().iter().find(|i| i["source"] == "keyword").unwrap().clone();
        assert_eq!((k["unread"].as_i64(), k["summary"].as_str(), k["ref"]["id"].as_str()), (Some(1), Some("新帐篷开箱"), Some("p2")), "关注前采到的不算新，评论不算");
        assert_eq!(s["suggest"]["authors"][0]["author"], "a1", "近期内容多的作者当候选");
        set_author(&db, &json!({ "platform": "reddit", "author": "a1" })).unwrap();
        assert!(status(&db)["suggest"]["authors"].as_array().unwrap().is_empty(), "关注过的不再推荐");
        mark_seen(&db, "keyword", "帐篷").unwrap();
        assert!(store::setting(&db, "follow_seen_kw_帐篷", "0").parse::<i64>().unwrap() >= t);
        store::set_setting(&db, "follow_seen_kw_帐篷", &(t + 100).to_string()).unwrap();
        let unread = |db: &Connection| status(db)["items"].as_array().unwrap().iter().find(|i| i["source"] == "keyword").unwrap()["unread"].clone();
        assert_eq!(unread(&db), 0);
        // 第二次起只看新进来的和又被看到的：新来的算上；改得不含这个词了、被删了都要跟着变
        ins("p3", "post", json!({ "content": "帐篷二手转让" }), t + 200);
        assert_eq!(unread(&db), 1, "新进来的算上");
        db.execute("UPDATE entities SET data = ?1, last_seen = last_seen + 1 WHERE id = 'p3'", [json!({ "content": "睡袋二手转让" }).to_string()]).unwrap();
        assert_eq!(unread(&db), 0, "改得不含这个词了");
        ins("p4", "post", json!({ "title": "帐篷租赁" }), t + 300);
        assert_eq!(unread(&db), 1);
        db.execute("DELETE FROM entities WHERE id = 'p4'", []).unwrap();
        assert_eq!(unread(&db), 0, "删掉的不再算");
    }

    /// 关注的关键词在会话里的命中——看过之后存进来的消息，不分大小写；没命中的词不列
    #[test]
    fn keyword_hits_in_followed_chat() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-h-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        set(&db, &json!({ "wechat": ["g1@chatroom"], "keywords": ["剪映", "Claude", "露营"] })).unwrap();
        store::set_setting(&db, "wechat_chats_cache", &json!({ "chats": [{ "username": "g1@chatroom", "name": "产品群", "unread": 3, "summary": "x", "last_time": 300, "is_group": true }] }).to_string()).unwrap();
        let m = |ts: i64, text: &str| json!({ "ts": ts, "from": "张三", "text": text, "type": "文本", "self": false });
        crate::wechat_local::ingest_msgs(&db, "g1@chatroom", "产品群", &[m(100, "剪映导出"), m(200, "用 claude 写剪映脚本"), m(300, "CLAUDE 真好用")]).unwrap();
        let hits = |db: &Connection| status(db)["items"][0]["hits"].clone();
        assert_eq!(hits(&db), json!([{ "k": "剪映", "n": 2 }, { "k": "Claude", "n": 2 }]), "按词计数、不分大小写，没命中的不列");
        store::set_setting(&db, "follow_seen_wechat_g1@chatroom", "200:3").unwrap();
        assert_eq!(hits(&db), json!([{ "k": "Claude", "n": 1 }]), "看过之后只算新进来的");
        crate::wechat_local::ingest_msgs(&db, "g1@chatroom", "产品群", &[m(400, "周末露营")]).unwrap();
        assert_eq!(hits(&db), json!([{ "k": "Claude", "n": 1 }, { "k": "露营", "n": 1 }]), "进了新消息就重数");
        assert_eq!((last_time(&db, "g1@chatroom"), last_time(&db, "没有该会话")), (300, 0));
    }

    #[test]
    fn interval_and_due() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-i-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        assert_eq!(interval(&db), 10, "默认 10 分钟");
        assert_eq!(set(&db, &json!({ "interval": 2 })).unwrap_err(), "检查间隔只能是 1 / 3 / 5 / 10 / 30 / 60 分钟");
        set(&db, &json!({ "interval": 5 })).unwrap();
        assert_eq!((interval(&db), status(&db)["interval"].as_i64()), (5, Some(5)));
        assert!(due(true, 1000, 5, 1000 + 300), "到点了");
        assert!(!due(true, 1000, 5, 1000 + 299), "差一秒");
        assert!(!due(false, 0, 5, 99999), "没关注或没开本机数据不读");
        assert!(stale(None, 0, None), "没有缓存要读");
        assert!(stale(Some(100), 101, None) && !stale(Some(100), 100, None), "有比缓存新的消息才重读");
        assert!(stale(Some(100), 90, Some(80)) && !stale(Some(100), 90, Some(90)), "晚到的消息：会话表最后时间变了就重读，哪怕早于缓存写入");
        set(&db, &json!({ "wechat": ["g@chatroom"] })).unwrap();
        assert!(store::setting(&db, "follows_changed_at", "0").parse::<i64>().unwrap() > 0, "记下关注时间，预热等满 30 秒");
    }

    /// 刷新开始前指明当前入口。授权校验失败不读本机文件，不更新缓存。
    #[test]
    fn refresh_needs_wechat_local() {
        let dir = std::env::temp_dir().join(format!("nuttle-follows-r-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let a: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        assert_eq!(refresh(&a).unwrap_err(), "请先在「来源 → 微信」开启「聊天与群聊」");
        assert_eq!(store::setting(&a.db(), "wechat_chats_cache", ""), "");
        assert!(!a.data.join("wechat-tmp").exists());

        // 若开关已开但授权代数不可用，不能让用户再开一次，更不能拿旧缓存顶替。
        {
            let db = a.db();
            store::set_setting(&db, "wechat_local_enabled", "1").unwrap();
            store::set_setting(&db, "wechat_chat_generation", "invalid").unwrap();
            store::set_setting(&db, "wechat_chats_cache", "previous").unwrap();
        }
        assert_eq!(refresh(&a).unwrap_err(), crate::wechat_local::CHAT_CHANGED);
        assert_eq!(store::setting(&a.db(), "wechat_chats_cache", ""), "previous");
        assert!(!a.data.join("wechat-tmp").exists());
    }
}
