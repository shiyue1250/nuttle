//! 「视频 + 评论树」：按映射卡的 `relations` 把子实体（评论）挂到父实体（视频）下，
//! 内嵌回复按 `reply_fields` 读出来，展开回复时单独进来的回复按 `reply_to` 挂到对应评论下；
//! 再按卡的 `resource` 找到对应的可下载资源和本机已下载的文件。全靠卡里的声明，不写死某个平台。

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, dig, Shared};

fn top(v: &Value) -> bool {
    matches!(v, Value::Null) || v.as_str().is_some_and(|s| s.is_empty() || s == "0") || v.as_i64() == Some(0)
}

fn sid(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

fn num(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0)
}

/// 组装评论树：一级评论（reply_to 为空或 "0"）在外层，内嵌回复按 reply_fields 读出；单独进来的回复挂到
/// 它回复的那条一级评论下（或它回复的回复所在的一级评论下），按 id 去重；找不到上级的放进 orphans。
/// 一级按赞数从高到低，回复按时间从早到晚
pub fn build_tree(items: Vec<Value>, rel: &Value) -> (Vec<Value>, Vec<Value>) {
    let reply_to = rel["reply_to"].as_str().unwrap_or("reply_to");
    let replies_field = rel["replies"].as_str().unwrap_or("replies");
    let rf = rel["reply_fields"].as_object().cloned().unwrap_or_default();
    let read_reply = |r: &Value| -> Value {
        if rf.is_empty() {
            return r.clone();
        }
        Value::Object(rf.iter().map(|(k, src)| (k.clone(), dig(r, src.as_str().unwrap_or("")))).collect())
    };
    let (tops, rest): (Vec<Value>, Vec<Value>) = items.into_iter().partition(|c| top(&c[reply_to]));
    let mut tops: Vec<Value> = tops
        .into_iter()
        .map(|mut c| {
            let replies: Vec<Value> = c[replies_field].as_array().into_iter().flatten().map(read_reply).collect();
            if let Some(o) = c.as_object_mut() {
                o.insert("replies".into(), Value::Array(replies));
            }
            c
        })
        .collect();
    let mut orphans = vec![];
    let mut rest = rest;
    rest.sort_by(|a, b| num(&a["create_time"]).total_cmp(&num(&b["create_time"])));
    for r in rest {
        let target = sid(&r[reply_to]);
        let pos = tops.iter().position(|t| sid(&t["id"]) == target || t["replies"].as_array().is_some_and(|a| a.iter().any(|x| sid(&x["id"]) == target)));
        match pos {
            Some(i) => {
                let list = tops[i]["replies"].as_array_mut().expect("上面已放入数组");
                // 同一条回复既嵌在上级里、又单独采到：用单独采到的那份（它是实体，带类型与标签，能收藏）
                match list.iter().position(|x| sid(&x["id"]) == sid(&r["id"])) {
                    Some(j) => list[j] = r,
                    None => list.push(r),
                }
            }
            None => orphans.push(r),
        }
    }
    for t in tops.iter_mut() {
        if let Some(list) = t["replies"].as_array_mut() {
            list.sort_by(|a, b| num(&a["create_time"]).total_cmp(&num(&b["create_time"])));
        }
    }
    // 聊天消息这类有先后的子实体（卡里 relations.order 指定序号字段）：按序号从前到后，不按赞数
    match rel["order"].as_str() {
        Some(f) => tops.sort_by(|a, b| num(&a[f]).total_cmp(&num(&b[f]))),
        None => tops.sort_by(|a, b| num(&b["like_count"]).total_cmp(&num(&a["like_count"]))),
    }
    (tops, orphans)
}

fn entity(db: &Connection, platform: &str, kind: &str, id: &str) -> Option<(Value, String)> {
    // 商品表、没有对应内容的资源：AI 结论的引用会指过来，详情只显示这一条本身
    if kind == "product" || kind == "resource" {
        return crate::insights::ref_data(db, platform, kind, id).map(|d| (serde_json::from_str(&d).unwrap_or(Value::Null), String::new()));
    }
    db.query_row("SELECT data, COALESCE(card,'') FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", [platform, kind, id], |r| {
        Ok((serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or(Value::Null), r.get::<_, String>(1)?))
    })
    .ok()
}

/// 作者编号 nuttle:<平台>/author/<id> 认的字段：公众号认号（biz），其余平台认作者 id
pub fn author_field(platform: &str) -> &'static str {
    if platform == "weixin-mp" { "biz" } else { "author_id" }
}

/// 一个作者 / 号囤下的全部内容（不含评论），新的在前：资料 + 清单，全文用各条 ref 再读
pub fn author_items(db: &Connection, platform: &str, id: &str, limit: usize) -> Result<Value, String> {
    let col = author_field(platform);
    let mut st = db
        .prepare(&format!("SELECT kind, id, data FROM entities WHERE platform=?1 AND kind NOT LIKE '%comment%' AND CAST(json_extract(data,'$.{col}') AS TEXT)=?2 ORDER BY CAST(COALESCE(json_extract(data,'$.create_time'),0) AS REAL) DESC"))
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, Value)> = st
        .query_map([platform, id], |r| Ok((r.get(0)?, r.get(1)?, serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(Value::Null))))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    let Some(first) = rows.first().map(|r| &r.2) else { return Err(format!("没有作者 {platform}/author/{id} 的内容")) };
    let name = [if platform == "weixin-mp" { "account" } else { "author" }, "author", "nickname"].iter().find_map(|k| first[*k].as_str().filter(|s| !s.is_empty())).unwrap_or(id);
    let keep = ["create_time", "read_num", "like_num", "comment_count", "view_count", "play_count", "like_count", "reply_count"];
    let items: Vec<Value> = rows
        .iter()
        .take(limit)
        .map(|(k, i, d)| {
            let title = ["title", "desc", "content", "text"].iter().find_map(|f| d[*f].as_str().filter(|s| !s.trim().is_empty())).unwrap_or("");
            let mut o = json!({ "ref": format!("nuttle:{platform}/{k}/{i}"), "kind": k, "title": title.chars().take(80).collect::<String>() });
            for f in keep {
                if !d[f].is_null() {
                    o[f] = d[f].clone();
                }
            }
            o
        })
        .collect();
    Ok(json!({ "author": { "platform": platform, "id": id, "name": name, "ref": format!("nuttle:{platform}/author/{id}") }, "total": rows.len(), "items": items,
        "hint": "清单只有标题和数字；读全文用 get_thread(ref=各条 ref)" }))
}

/// 父实体（如一条视频）连同它的子实体树；传的是子实体（如一条评论）时，自动换成它的父实体，并标出这条子实体的 id
/// 只读：用自己的只读连接，不占全局库锁（详情开着时每 3 秒刷一次，子实体按 json_extract 全扫，原来在锁里挡住采集写入与别的按钮）
pub fn thread(app: &Shared, platform: &str, kind: &str, id: &str) -> Result<Value, String> {
    thread_skip(app, platform, kind, id, &[], None)
}

/// An inline reader always identifies the selected child, even with a parent chat.
/// A changing like count does not invalidate a quote. Source identity, text and chat access do.
pub(crate) struct ReaderRecord {
    pub item: Value,
    pub text: String,
    pub revision: String,
    pub source: String,
}

pub(crate) fn reader_record(db: &Connection, p: &str, k: &str, id: &str) -> rusqlite::Result<Option<ReaderRecord>> {
    use rusqlite::OptionalExtension;
    use sha2::{Digest, Sha256};
    let row: Option<(String, String)> = db.query_row(
        "SELECT source,data FROM entities WHERE platform=?1 AND kind=?2 AND id=?3",
        [p, k, id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    let Some((source, raw)) = row else { return Ok(None); };
    let Ok(item) = serde_json::from_str::<Value>(&raw) else { return Ok(None); };
    let generation = if p == "wechat-local" && matches!(k, "message"|"chat") {
        if crate::wechat_local::chats_revoked(db) { return Ok(None); }
        if crate::wechat_local::chats_on(db) {
            let Ok(generation) = crate::wechat_local::chat_access(db) else { return Ok(None); };
            generation.to_string()
        } else { String::new() }
    } else { String::new() };
    let text = ["content","text","body","desc","summary","abstract","title","name"]
        .iter().find_map(|key| item[*key].as_str().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("").to_owned();
    let rev = json!([p,k,id,source,generation,item["account"],item["chat_id"],item["author"],
        item["author_id"],item["create_time"],item["title"],text]);
    Ok(Some(ReaderRecord { item, text, source, revision: hex::encode(Sha256::digest(rev.to_string())) }))
}

impl ReaderRecord {
    pub(crate) fn read_position(&self) -> Option<(&str, i64)> {
        let chat = self.item["chat_id"].as_str().filter(|s| !s.trim().is_empty())?;
        let ts = &self.item["create_time"];
        Some((chat, ts.as_i64().or_else(|| ts.as_str()?.parse().ok())?))
    }
}

/// Bound both directions, including chats whose messages share a second. No parent or cache import.
pub(crate) fn reader_context(db: &Connection, p: &str, id: &str, row: &ReaderRecord) -> rusqlite::Result<Value> {
    let Some((chat, time)) = row.read_position() else { return Ok(json!([])); };
    // +source keeps the exact text comparison, but prevents a broad source scan instead
    // of the chat index. Share the narrow row numbers for both directions and read only
    // the selected bodies. No permanent copy of a conversation is made.
    let sql = "WITH nearby AS MATERIALIZED (
            SELECT rowid AS pos,id,CAST(json_extract(data,'$.create_time') AS INTEGER) AS ts
              FROM entities
             WHERE platform=?1 AND kind='message' AND +source=?2
               AND json_extract(data,'$.chat_id')=?3 AND json_extract(data,'$.account') IS json_extract(?4,'$')
               AND json_extract(data,'$.create_time') IS NOT NULL
        ), older AS (
            SELECT * FROM nearby WHERE (ts,id)<(?5,?6) ORDER BY ts DESC,id DESC LIMIT 31
        ), newer AS (
            SELECT * FROM nearby WHERE (ts,id)>=(?5,?6) ORDER BY ts,id LIMIT 31
        )
        SELECT e.id,json_extract(e.data,'$.author') AS author,n.ts,
               COALESCE(NULLIF(json_extract(e.data,'$.content'),''),json_extract(e.data,'$.text')) AS content
          FROM (SELECT * FROM older UNION ALL SELECT * FROM newer) n JOIN entities e ON e.rowid=n.pos
         ORDER BY n.ts,n.id";
    let rows = store::rows(db, sql, rusqlite::params![p, row.source, chat, row.item["account"].to_string(), time, id])?;
    Ok(json!(rows))
}

#[test]
fn reader_bounds_both_sides_of_a_timestamp_tie() {
    let db = Connection::open_in_memory().unwrap();
    store::init_schema(&db).unwrap();
    for i in 0..90 {
        db.execute("INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen)
            VALUES('p','message',?1,'s',?2,1,1)", rusqlite::params![format!("{i:02}"),
            json!({"chat_id":"g","create_time":"1234","text":"text"}).to_string()]).unwrap();
    }
    let mut row = reader_record(&db,"p","message","45").unwrap().unwrap();
    let result = reader_context(&db,"p","45",&row).unwrap();
    let ids: Vec<_> = result.as_array().unwrap().iter().map(|x|x["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(),62);
    assert_eq!((ids[0],ids[31],ids[61]),("14","45","75"));
    assert_eq!(result[31]["content"],"text");
    row.item["chat_id"] = Value::Null;
    assert!(row.read_position().is_none());
    assert_eq!(reader_context(&db,"p","45",&row).unwrap(),json!([]));
}

/// 同上，`skip` 里的子实体类型只给条数（`captured`）、不给内容（`items` 只有定位的那一条，没有就空；`skipped: true`）；
/// `newer`（秒）：其余子实体只给这之后新进来或更新过的（`delta: true`，`captured` 仍是总数），界面按 id 合并——
/// 直播评论 / 进场 3 秒一轮只取新的几条，和视频号一样实时（原来整份重取，只好放慢到 10 秒）。
/// 直播详情开着时每分钟重取，一场抖音直播上万条弹幕与进场只在切到那个页签时才要（每次 4.4 MB、开发版 4 秒）
pub fn thread_skip(app: &Shared, platform: &str, kind: &str, id: &str, skip: &[&str], newer: Option<i64>) -> Result<Value, String> {
    let db = app.reader().map_err(|e| e.to_string())?;
    // 在囤囤鼠里看过、没关注的微信会话：库里还没有，就把看的时候留下的那份存进库，复制的编号 AI 就读得到
    let hit = entity(&db, platform, kind, id).or_else(|| {
        let u = if kind == "message" { id.rsplit_once(':')?.0 } else { id };
        (platform == "wechat-local" && matches!(kind, "chat" | "message") && crate::wechat_local::adopt_cached(app, u)).then(|| entity(&db, platform, kind, id)).flatten()
    });
    let (mut data, mut card) = hit.ok_or(format!("没有实体 {platform}/{kind}/{id}"))?;
    // 也出现在按打开的这一条算：打开群里一条转发时下面会换成它所在的会话，会话本身没有链接
    let also = crate::links::also(&db, platform, kind, id, &data).map_err(|e| e.to_string())?;
    let (mut kind, mut id, mut focus) = (kind.to_string(), id.to_string(), Value::Null);
    // 子实体：跳到父实体
    if let Some(c) = crate::registry::bundled_card(&card).filter(|c| c["relations"]["parent"].is_object()) {
        let parent = &c["relations"]["parent"];
        let pid = sid(&data[parent["field"].as_str().unwrap_or("")]);
        let pcard = crate::registry::bundled_card(parent["card"].as_str().unwrap_or("")).ok_or("父卡不存在")?;
        let pkind = pcard["entity"].as_str().unwrap_or("").to_string();
        if let Some((pd, pc)) = entity(&db, platform, &pkind, &pid) {
            focus = json!(id);
            (data, card, kind, id) = (pd, pc, pkind, pid);
        } else if kind != "message" || !matches!(platform, "wechat-local" | "wechat-chat" | "feishu") {
            return Err("尚未采集到该评论所属的视频（打开视频后才会采集）".into());
        }
        // 历史导入可能只有单条群聊消息。仍然展示这条已存在的消息，不伪造所属会话。
    }
    let parent_card = crate::registry::bundled_card(&card).unwrap_or(Value::Null);
    let mut children = vec![];
    let mut kinds_done = std::collections::HashSet::new();
    for c in crate::registry::child_cards(&card) {
        let rel = &c["relations"];
        let field = rel["parent"]["field"].as_str().unwrap_or("");
        let ckind = c["entity"].as_str().unwrap_or("");
        // 同一类子实体可能来自几张卡（小红书评论 + 展开的回复）：按类型查一次就全有了，树形规则用第一张卡的
        if !kinds_done.insert(ckind.to_string()) {
            continue;
        }
        // 字段名写进 SQL（只收字母数字下划线）才用得上按父字段建的部分表达式索引（store::parent_fields）；
        // 原来用 '$.' || ?3 拼路径，任何索引都用不上，要把这个平台这一类的子实体全扫一遍
        let sql = if !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            format!("SELECT id, data FROM entities WHERE platform=?1 AND kind=?2 AND json_extract(data, '$.{field}') = ?4")
        } else {
            "SELECT id, data FROM entities WHERE platform=?1 AND kind=?2 AND json_extract(data, '$.' || ?3) = ?4".to_string()
        };
        let count = || -> Result<i64, String> {
            db.query_row(&sql.replacen("SELECT id, data", "SELECT COUNT(*)", 1), rusqlite::params![platform, ckind, field, id], |r| r.get(0)).map_err(|e| e.to_string())
        };
        if skip.contains(&ckind) {
            let n = count()?;
            // 定位的那一条照给：打开一条群消息只要这一句，不用把整个群（几千条、8 MB）读出来
            let at = focus.as_str().and_then(|f| entity(&db, platform, ckind, f).map(|(mut v, _)| {
                v["__kind"] = json!(ckind);
                v["id"] = json!(f);
                v["__tags"] = json!(store::entity_tags(&db, platform, ckind, f).unwrap_or_default());
                v
            }));
            children.push(json!({ "card": c["id"], "kind": ckind, "name": c["locales"]["zh"]["name"], "name_en": c["locales"]["en"]["name"],
                "captured": n, "items": at.into_iter().collect::<Vec<_>>(), "orphans": [], "skipped": true }));
            continue;
        }
        let mut stmt = db.prepare(&format!("{sql} AND last_seen >= ?5")).map_err(|e| e.to_string())?;
        let rows: Vec<(String, String)> = stmt
            .query_map(rusqlite::params![platform, ckind, field, id, newer.unwrap_or(0)], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();
        // 每条带上类型与标签，界面据此显示收藏。标签一次查完这一类的（原来每条查一次）
        let mut tags: std::collections::HashMap<String, Vec<store::Obj>> = std::collections::HashMap::new();
        for t in store::rows(&db, "SELECT id, tag, note, by, ts FROM entity_tags WHERE platform=?1 AND kind=?2 ORDER BY ts", rusqlite::params![platform, ckind]).map_err(|e| e.to_string())? {
            let mut t = t;
            if let Some(Value::String(eid)) = t.remove("id") {
                tags.entry(eid).or_default().push(t);
            }
        }
        let items: Vec<Value> = rows
            .into_iter()
            .filter_map(|(eid, d)| {
                let mut v: Value = serde_json::from_str(&d).ok()?;
                v["__kind"] = json!(ckind);
                if ckind == "message" && v["id"].as_str().is_none_or(str::is_empty) {
                    v["id"] = json!(eid);
                }
                v["__tags"] = json!(tags.remove(&eid).unwrap_or_default());
                Some(v)
            })
            .collect();
        let captured = if newer.is_some() { count()? as usize } else { items.len() };
        let (tree, orphans) = build_tree(items, rel);
        let mut child = json!({
            "card": c["id"], "kind": ckind, "name": c["locales"]["zh"]["name"], "name_en": c["locales"]["en"]["name"],
            "captured": captured, "replies_captured": tree.iter().map(|t| t["replies"].as_array().map_or(0, Vec::len)).sum::<usize>(),
            "total": rel["parent"]["count_field"].as_str().map(|f| data[f].clone()).unwrap_or(Value::Null),
            "delta": newer.is_some(),
        });
        // 挪进去，不放进 json!（它会把整份再复制一遍；一场直播上万条评论）
        child["items"] = Value::Array(tree);
        child["orphans"] = Value::Array(orphans);
        children.push(child);
    }
    let mut out = json!({
        "platform": platform, "kind": kind, "id": id, "focus": focus, "card": card,
        "item": data, "display": crate::registry::card_display(&card),
        "tags": store::entity_tags(&db, platform, &kind, &id).map_err(|e| e.to_string())?,
        "attention": store::attention(&db, platform, &kind, &id),
        "resource": if kind == "resource" { id.parse().map_or(Value::Null, |rid| resource_json(&db, rid)) } else { resource_for(&db, &parent_card, &data) },
        "lives": lives_for(&db, &parent_card, &data),
        // 也出现在：同一条在别处也存过——收藏、群里转发、读过的公众号文章
        "also": also,
    });
    out["children"] = Value::Array(children);
    Ok(out)
}

/// 卡的 `resource.match`：{资源侧: 实体字段}。资源侧是 `meta:<键>`（资源 metadata 里的字段，如 X 的 `meta:x.tweetId` 对帖子 id），
/// 或 `title`（同标题）。标题会重名、会空着，所以排在最后，只给没有编号的资源用（视频号早先下的那批）。
/// 每项是 (资源表上的 SQL 表达式, 实体字段)；不合法的键不要（它会拼进 SQL）
pub(crate) fn resource_match(spec: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = spec["match"].as_object().into_iter().flatten().filter_map(|(k, field)| {
        let expr = match k.strip_prefix("meta:") {
            None if k == "title" => "title".to_string(),
            Some(key) if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') => {
                format!("json_extract(data, '$.metadata.\"{key}\"')")
            }
            _ => return None,
        };
        Some((expr, field.as_str()?.to_string()))
    }).collect();
    out.sort_by_key(|(expr, _)| expr == "title");
    out
}

/// 卡的 `resource.kinds`：只认这几类资源（如小红书一篇笔记同时有图集、单图、正文三类资源，只关联视频）
fn kinds_sql(spec: &Value) -> String {
    let kinds: Vec<String> = spec["kinds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| k.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_'))
        .map(|k| format!("'{k}'"))
        .collect();
    if kinds.is_empty() { String::new() } else { format!(" AND kind IN ({})", kinds.join(",")) }
}

/// 实体对应的资源 id（数据表行内下载、详情里播放都用它）
pub fn resource_id(db: &Connection, spec: &Value, data: &Value) -> Option<i64> {
    resource_ids(db, spec, &[data]).pop().flatten()
}

/// 一批实体各自对应的资源 id，整批只查一次资源表（逐条查时数据页一页 25 行要 2 秒多——
/// 按标题对视频号视频没有索引，每行扫一遍）。同一个键有几条资源时取最近看到的
pub fn resource_ids(db: &Connection, spec: &Value, datas: &[&Value]) -> Vec<Option<i64>> {
    let mut out = vec![None; datas.len()];
    let Some(plugin) = spec["plugin"].as_str() else { return out };
    let mut no_id = String::new();   // 前面几项在资源上都空着，才轮到后面的
    for (expr, field) in resource_match(spec) {
        let keys: Vec<Option<String>> = datas.iter().zip(&out).map(|(d, o)| d.get(&field).filter(|v| o.is_none() && !v.is_null()).map(sid).filter(|v| !v.is_empty())).collect();
        let want: Vec<&str> = keys.iter().flatten().map(String::as_str).collect();
        if !want.is_empty() {
            // 按 last_seen 从旧到新读，后读到的覆盖前面的 = 取最近看到的
            let sql = format!("SELECT CAST({expr} AS TEXT), id FROM resources WHERE plugin=? AND {expr} IN ({}){}{no_id} ORDER BY last_seen", vec!["?"; want.len()].join(","), kinds_sql(spec));
            let mut found = std::collections::HashMap::new();
            if let Ok(mut st) = db.prepare(&sql) {
                if let Ok(rows) = st.query_map(rusqlite::params_from_iter(std::iter::once(plugin).chain(want)), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                    found.extend(rows.flatten());
                }
            }
            for (o, k) in out.iter_mut().zip(&keys) {
                *o = o.or_else(|| k.as_ref().and_then(|k| found.get(k).copied()));
            }
        }
        no_id += &format!(" AND {expr} IS NULL");
    }
    out
}

/// 粘贴链接下载的视频本身就是来源。采集的资源仍按卡的 `resource` 声明反查实体。
pub fn entity_for_resource(app: &Shared, rid: i64) -> Option<(String, String, String)> {
    let db = app.reader().ok()?;
    let (plugin, kind): (String, Option<String>) = db
        .query_row("SELECT plugin, kind FROM resources WHERE id=?1", [rid], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()?;
    if plugin == crate::ytdlp::LINK_PLUGIN && kind.as_deref() == Some("media.video") {
        return Some((plugin, "resource".into(), rid.to_string()));
    }
    for card in crate::registry::all_bundled_cards().into_iter().filter(|c| c["resource"]["plugin"] == plugin.as_str()) {
        let (platform, kind) = (card["platform"].as_str().unwrap_or(""), card["entity"].as_str().unwrap_or(""));
        // 反查不看 kinds：kinds 只决定「下载哪个文件」，同一篇内容的任何资源（图集、单图、正文）都该找回这篇
        let Some((key, field)) = resource_match(&card["resource"]).into_iter().find_map(|(expr, field)| {
            let key = db.query_row(&format!("SELECT CAST({expr} AS TEXT) FROM resources WHERE id=?1"), [rid], |r| r.get::<_, Option<String>>(0)).ok().flatten();
            Some((key.filter(|k| !k.is_empty())?, field))
        }) else { continue };
        let id: Option<String> = db
            .query_row(
                "SELECT id FROM entities WHERE platform=?1 AND kind=?2 AND card=?3 AND json_extract(data, '$.' || ?4) = ?5 ORDER BY last_seen DESC LIMIT 1",
                rusqlite::params![platform, kind, card["id"].as_str().unwrap_or(""), field, key],
                |r| r.get(0),
            )
            .ok();
        if let Some(id) = id {
            return Some((platform.to_string(), kind.to_string(), id));
        }
    }
    None
}

/// 卡声明的对应资源（如可下载的视频），以及本机已下载好的文件（给前端播放用，按下载任务 id 取）
fn resource_for(db: &Connection, card: &Value, data: &Value) -> Value {
    resource_id(db, &card["resource"], data).map_or(Value::Null, |rid| resource_json(db, rid))
}

fn resource_json(db: &Connection, rid: i64) -> Value {
    let (kind, res) = db
        .query_row("SELECT kind, data FROM resources WHERE id=?1", [rid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap_or_default();
    json!({
        "id": rid,
        "kind": kind,
        "download": crate::downloads::job(db, rid),
        "file_url": crate::downloads::file_of(db, rid).map(|(did, _)| format!("/api/downloads/file?id={did}")),
        // 插件给的预览轨（如小红书的 720p H.264）：下载的高清文件本机解不了（H.265 缺解码）时，窗口里改播它
        "preview_url": preview_url(&res),
        // 视频宽高：画面加载出来之前就按比例画好播放框（否则浏览器按默认 300×150 显示一个小黑框）
        "size": video_size(&res),
        // 实况图（小红书 Live）：当图片看，不拆镜头
        "live": is_live(&res),
    })
}

/// 实况图的那段动态（插件在 metadata 记 <平台>.livePhoto = true）：一般没有声音，用户当动图看，不当视频拆
pub fn is_live(res: &str) -> bool {
    serde_json::from_str::<Value>(res).ok().and_then(|v| v["metadata"].as_object().map(|m| m.iter().any(|(k, v)| k.ends_with(".livePhoto") && v == true))).unwrap_or(false)
}

/// 多图内容里每张图自己的动态部分（小红书实况图：插件给每张记一条视频资源，metadata 带 <平台>.imageIndex，从 1 起）。
/// resource_for 只取一条，多张实况图时轮播里就对不上；这里按图序全部给出，前端切到哪张就用哪张的
fn lives_for(db: &Connection, card: &Value, data: &Value) -> Value {
    let spec = &card["resource"];
    let (Some(plugin), Some((expr, field))) = (spec["plugin"].as_str(), resource_match(spec).into_iter().next()) else { return json!([]) };
    let Some(v) = data.get(&field).filter(|v| !v.is_null()).map(sid).filter(|v| !v.is_empty()) else { return json!([]) };
    let sql = format!(
        "SELECT r.id, (SELECT value FROM json_each(r.data, '$.metadata') WHERE key LIKE '%.imageIndex') AS idx FROM resources r          WHERE plugin=?1 AND {expr}=?2 AND kind='media.video' AND idx IS NOT NULL ORDER BY idx"
    );
    let rows: Vec<(i64, i64)> = db
        .prepare(&sql)
        .and_then(|mut st| st.query_map([plugin, v.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    json!(rows.into_iter().map(|(rid, idx)| json!({
        "index": idx, "id": rid, "kind": "media.video",
        "download": crate::downloads::job(db, rid),
        "file_url": crate::downloads::file_of(db, rid).map(|(did, _)| format!("/api/downloads/file?id={did}")),
    })).collect::<Vec<_>>())
}

fn video_size(res: &str) -> Option<[u64; 2]> {
    let v: Value = serde_json::from_str(res).ok()?;
    let num = |x: &Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok())).filter(|n| *n > 0);
    v["tracks"].as_array()?.iter().filter(|t| t["role"] == "video" || t["role"] == "preview").find_map(|t| Some([num(&t["width"])?, num(&t["height"])?]))
}

fn preview_url(res: &str) -> Option<String> {
    let v: Value = serde_json::from_str(res).ok()?;
    let id = v["preview"]["trackId"].as_str()?;
    let t = v["tracks"].as_array()?.iter().find(|t| t["id"] == id)?;
    t["url"].as_str().filter(|u| u.starts_with("https://") && t["mime"].as_str().is_some_and(|m| m.starts_with("video/"))).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_evidence_without_a_parent_is_still_readable() {
        let dir = std::env::temp_dir().join(format!("nuttle-message-{}", hex::encode(crate::carry::random::<8>())));
        let _rm = crate::store::TempDir(dir.clone());
        let app = std::sync::Arc::new(crate::store::open(dir).unwrap());
        let add = |kind: &str, id: &str, data: Value| {
            app.db().execute(
                "INSERT INTO entities(platform, kind, id, source, data, card, first_seen, last_seen)
                 VALUES('wechat-local',?1,?2,'source',?3,?4,1,1)",
                rusqlite::params![kind, id, data.to_string(), format!("wechat-local/{kind}")],
            ).unwrap();
        };
        add("message", "m1", json!({"chat_id":"c1","content":"quoted words","create_time":42}));
        let q = thread(&app, "wechat-local", "message", "m1").unwrap();
        assert_eq!(q["kind"], "message");
        assert_eq!(q["item"]["content"], "quoted words");
        assert!(thread(&app, "wechat-local", "message", "unknown").is_err());
        add("chat", "c1", json!({"id":"c1","title":"local chat"}));
        let q = thread(&app, "wechat-local", "message", "m1").unwrap();
        assert_eq!(q["kind"], "chat");
        assert_eq!(q["focus"], "m1");
        assert_eq!(q["children"][0]["items"][0]["id"], "m1");
        // 只要条数时仍给定位的那一条；打开会话本身就一条也不给
        add("message", "m2", json!({"chat_id":"c1","content":"another","create_time":43}));
        let q = thread_skip(&app, "wechat-local", "message", "m1", &["message"], None).unwrap();
        let c = &q["children"][0];
        assert_eq!((c["captured"].as_i64(), c["items"].as_array().unwrap().len(), c["items"][0]["content"].as_str(), c["skipped"].as_bool()), (Some(2), 1, Some("quoted words"), Some(true)));
        let q = thread_skip(&app, "wechat-local", "chat", "c1", &["message"], None).unwrap();
        assert_eq!((q["children"][0]["captured"].as_i64(), q["children"][0]["items"].as_array().unwrap().len()), (Some(2), 0));
    }

    #[test]
    fn pasted_videos_use_their_own_resource_ids() {
        let dir = std::env::temp_dir().join(format!("nuttle-link-video-{}", hex::encode(crate::carry::random::<8>())));
        let _rm = crate::store::TempDir(dir.clone());
        let app = std::sync::Arc::new(crate::store::open(dir).unwrap());
        for (rid, plugin, kind) in [(51, "link", "media.video"), (52, "link", "media.video"), (53, "link", "media.image"), (54, "unmapped", "media.video")] {
            app.db().execute(
                "INSERT INTO resources (id, plugin, gkey, kind, title, data, first_seen, last_seen) VALUES (?1,?2,?3,?4,'同名原片','{}',1,1)",
                rusqlite::params![rid, plugin, format!("clip-{rid}"), kind],
            ).unwrap();
        }
        for rid in [51, 52] {
            let (p, k, id) = entity_for_resource(&app, rid).unwrap();
            assert_eq!((&*p, &*k), ("link", "resource"));
            assert_eq!(id, rid.to_string());
            let data = thread(&app, &p, &k, &id).unwrap();
            assert_eq!(data["resource"]["id"], rid);
            assert_eq!(data["item"]["title"], "同名原片");
            assert!(data["resource"]["file_url"].is_null());
            assert_eq!(crate::shotq::video_of(&app, rid).unwrap().0, (p, k, id));
        }
        for rid in [53, 54, 55] {
            assert!(entity_for_resource(&app, rid).is_none());
            assert!(crate::shotq::video_of(&app, rid).is_none());
        }
    }

    #[test]
    fn picks_preview_track_url() {
        let res = json!({ "preview": { "trackId": "preview" }, "tracks": [
            { "id": "video", "url": "https://a/v.m4s", "mime": "video/mp4" },
            { "id": "preview", "url": "https://a/p.mp4", "mime": "video/mp4" }] }).to_string();
        assert_eq!(preview_url(&res).as_deref(), Some("https://a/p.mp4"));
        let text = json!({ "preview": { "trackId": "text" }, "tracks": [{ "id": "text", "mime": "text/plain" }] }).to_string();
        assert_eq!(preview_url(&text), None, "文字预览不算");
        assert_eq!(preview_url("{}"), None);
    }

    /// 作者编号列出这个号 / 作者的全部内容，不含评论，新的在前；公众号认 biz
    #[test]
    fn author_ref_lists_content_newest_first() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        for (p, k, id, d) in [
            ("weixin-mp", "article", "a1", json!({ "biz": "B1", "account": "刘润", "author": "主笔甲", "title": "旧文", "create_time": 1, "read_num": 5 })),
            ("weixin-mp", "article", "a2", json!({ "biz": "B1", "account": "刘润", "title": "新文", "create_time": 9 })),
            ("weixin-mp", "comment", "c1", json!({ "biz": "B1", "content": "留言" })),
            ("weixin-mp", "article", "a3", json!({ "biz": "B2", "account": "别的号", "title": "x", "create_time": 5 })),
            ("x", "post", "p1", json!({ "author_id": 42, "author": "bob", "text": "hi", "create_time": 3 })),
        ] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data) VALUES (?1,?2,?3,'s',?4)", rusqlite::params![p, k, id, d.to_string()]).unwrap();
        }
        let v = author_items(&db, "weixin-mp", "B1", 50).unwrap();
        assert_eq!(v["author"]["name"], "刘润", "公众号用号名，不用署名");
        assert_eq!(v["total"], 2, "评论和别的号不算");
        assert_eq!(v["items"][0]["ref"], "nuttle:weixin-mp/article/a2");
        assert_eq!(v["items"][1]["read_num"], 5);
        assert_eq!(author_items(&db, "x", "42", 50).unwrap()["items"][0]["title"], "hi", "数字 id 也认");
        assert_eq!(author_items(&db, "weixin-mp", "B1", 1).unwrap()["items"].as_array().unwrap().len(), 1);
        assert!(author_items(&db, "weixin-mp", "none", 50).is_err());
    }

    /// 批量反查与逐条同一规则——按卡的 match 与 kinds，同键取最近看到的，缺键 / 没对上的给 None
    #[test]
    fn batch_resource_lookup_matches_rule() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        for (gkey, kind, title, seen) in [("a", "media.video", "视频一", 1), ("a2", "media.video", "视频一", 5), ("b", "media.image", "视频二", 1), ("c", "media.video", "视频三", 1)] {
            db.execute("INSERT INTO resources (plugin, gkey, kind, title, data, first_seen, last_seen) VALUES ('p',?1,?2,?3,'{}',?4,?4)", rusqlite::params![gkey, kind, title, seen]).unwrap();
        }
        let id = |g: &str| db.query_row("SELECT id FROM resources WHERE gkey=?1", [g], |r| r.get::<_, i64>(0)).unwrap();
        let spec = json!({ "plugin": "p", "match": { "title": "title" }, "kinds": ["media.video"] });
        let (d1, d2, d3, none) = (json!({ "title": "视频一" }), json!({ "title": "视频二" }), json!({ "title": "视频三" }), json!({ "id": 1 }));
        assert_eq!(resource_ids(&db, &spec, &[&d1, &d2, &none, &d3, &d1]), vec![Some(id("a2")), None, None, Some(id("c")), Some(id("a2"))], "同键取最近看到的；kinds 外的不算");
        assert_eq!(resource_id(&db, &spec, &d3), Some(id("c")));
        assert_eq!(resource_ids(&db, &json!({ "plugin": "p" }), &[&d1]), vec![None], "卡没写 match");
        // 视频号：先按编号，标题只给没有编号的老资源；没标题的视频也对得上，同名的别人的视频不算
        for (gkey, kind, title, data) in [("n1", "media.video", "", r#"{"metadata":{"w.id":"11"}}"#), ("n2", "media.video", "同名", r#"{"metadata":{"w.id":"22"}}"#), ("old", "media.video", "老的", r#"{"metadata":{}}"#), ("img", "media.image", "老的", "{}")] {
            db.execute("INSERT INTO resources (plugin, gkey, kind, title, data, first_seen, last_seen) VALUES ('w',?1,?2,?3,?4,1,1)", [gkey, kind, title, data]).unwrap();
        }
        let spec = json!({ "plugin": "w", "match": { "title": "title", "meta:w.id": "id" }, "kinds": ["media.video"] });
        let (untitled, same, old) = (json!({ "id": "11", "title": "" }), json!({ "id": "33", "title": "同名" }), json!({ "id": "44", "title": "老的" }));
        assert_eq!(resource_ids(&db, &spec, &[&untitled, &same, &old]), vec![Some(id("n1")), None, Some(id("old"))]);
    }

    #[test]
    fn reads_video_size_from_tracks() {
        let res = json!({ "tracks": [{ "role": "audio", "width": 0 }, { "role": "video", "width": "1080", "height": 1920 }] }).to_string();
        assert_eq!(video_size(&res), Some([1080, 1920]), "宽高可能是字符串");
        assert_eq!(video_size(&json!({ "tracks": [{ "role": "video" }] }).to_string()), None);
    }

    #[test]
    fn builds_comment_tree_from_relations() {
        let rel = json!({ "reply_to": "reply_to", "replies": "replies",
            "reply_fields": { "id": "commentId", "content": "content", "like_count": "likeCount", "create_time": "createtime" } });
        let items = vec![
            json!({ "id": "a", "reply_to": "0", "like_count": 3, "content": "A", "replies": [{ "commentId": "a1", "content": "A1", "likeCount": 1, "createtime": "20" }] }),
            json!({ "id": "b", "reply_to": "0", "like_count": 9, "content": "B", "replies": [] }),
            // 展开回复时单独进来的：回复一级评论 a、回复回复 a1、和已内嵌的 a1 重复、找不到上级
            json!({ "id": "a2", "reply_to": "a", "content": "A2", "create_time": "10" }),
            json!({ "id": "a3", "reply_to": "a1", "content": "A3", "create_time": "30" }),
            json!({ "id": "a1", "reply_to": "a", "content": "A1 dup", "create_time": "20" }),
            json!({ "id": "x", "reply_to": "zzz", "content": "X" }),
        ];
        let (tree, orphans) = build_tree(items, &rel);
        assert_eq!(tree.iter().map(|t| t["id"].as_str().unwrap()).collect::<Vec<_>>(), ["b", "a"], "一级按赞数");
        let a: Vec<&str> = tree[1]["replies"].as_array().unwrap().iter().map(|r| r["content"].as_str().unwrap()).collect();
        assert_eq!(a, ["A2", "A1 dup", "A3"], "回复按时间、按 id 去重（留单独采到的实体）、回复的回复挂到同一楼");
        assert_eq!(orphans.len(), 1);
    }
}
