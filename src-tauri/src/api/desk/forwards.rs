//! Read-only traversal of recorded chats and labels limited to future group messages.
use super::*;

const LOCAL: &str = "wechat-local";
const IMPORT: &str = "wechat-chat";
const WATCH: &str = "local-forward-watch";
const PAGE: usize = 60;

fn page(b: &Value) -> ResultOf<i64> {
    if b["offset"].is_null() {
        Ok(0)
    } else {
        number(b, "offset", 0, 1_000_000)
    }
}
fn list(db: &Connection, b: &Value) -> ResultOf<Value> {
    let q = string(b, "q").trim();
    if q.len() > 512 {
        return Err(bad("搜索词过长 / Query too long"));
    }
    let offset = page(b)?;
    let allow = crate::wechat_local::chats_on(db);
    // Imported archives are separate from local WeChat access. Never use this
    // entry as a list of private conversations.
    let mut stmt=db.prepare(
        "SELECT platform,id,coalesce(json_extract(data,'$.title'),id),
            coalesce(json_extract(data,'$.message_count'),0),
            coalesce(json_extract(data,'$.last_time'),json_extract(data,'$.end_time'),last_seen,0) AS t,
            EXISTS(SELECT 1 FROM wechat_forward_records f WHERE f.chat_id=e.id AND e.platform='wechat-local') AS expanded
          FROM entities e WHERE e.kind='chat' AND
          ((e.platform='wechat-local' AND ?1 AND substr(e.id,-9)='@chatroom')
           OR (e.platform='wechat-chat' AND (json_array_length(e.data,'$.participants')>=3 OR json_extract(e.data,'$.is_group')=1)))
           AND (?2='' OR instr(lower(coalesce(json_extract(e.data,'$.title'),'')),lower(?2))>0)
          ORDER BY expanded DESC,t DESC,platform,id LIMIT ?3 OFFSET ?4")?;
    let groups=stmt.query_map(params![allow,q,(PAGE+1)as i64,offset],|r|Ok(json!({
        "platform":r.get::<_,String>(0)?,"chat":r.get::<_,String>(1)?,"title":r.get::<_,String>(2)?,
        "count":r.get::<_,i64>(3)?,"time":r.get::<_,i64>(4)?,"expanded":r.get::<_,bool>(5)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"more":groups.len()>PAGE,"items":groups.into_iter().take(PAGE).collect::<Vec<_>>(),"local":allow}),
    )
}
struct Room {
    platform: String,
    chat: String,
    title: String,
    key: String,
    generation: Option<i64>,
}
fn room(db: &Connection, b: &Value) -> ResultOf<Room> {
    let platform = text(b, "platform", 64)?;
    let chat = text(b, "chat", 512)?;
    let generation = match platform.as_str() {
        LOCAL if chat.ends_with("@chatroom") => {
            Some(crate::wechat_local::chat_access(db).map_err(|_| denied())?)
        }
        IMPORT => None,
        _ => return Err(denied()),
    };
    let title=db.query_row(
     "SELECT coalesce(json_extract(data,'$.title'),id) FROM entities WHERE platform=? AND id=? AND kind='chat'
      AND (platform='wechat-local' OR json_array_length(data,'$.participants')>=3 OR json_extract(data,'$.is_group')=1)",
      params![platform,chat],|r|r.get(0)).optional()?.ok_or_else(missing)?;
    Ok(Room {
        platform: platform.to_string(),
        chat: chat.to_string(),
        title,
        key: fingerprint(&json!([platform, chat, generation])),
        generation,
    })
}
fn labels(db: &Connection, ns: &str, r: &Room) -> ResultOf<Value> {
    Ok(read(db, ns, WATCH, &r.key)?.unwrap_or_else(|| {
        json!({
            "id":r.key,"platform":r.platform,"rev":0,"terms":[]
        })
    }))
}
fn update(db: &Connection, ns: &str, r: &Room, b: &Value, at: i64) -> ResultOf<Value> {
    if b["approved"] != true || !b["on"].is_boolean() {
        return Err(denied());
    }
    let mut d = labels(db, ns, r)?;
    if b["revision"] != d["rev"] || b["room"] != r.key {
        return Err(conflict("群聊或关注已变化 / Group or labels changed"));
    }
    let name = text(b, "name", 256)?;
    let kind = string(b, "type");
    if name.chars().any(char::is_control) || !matches!(kind, "topic" | "author") {
        return Err(bad("请核对成员或话题 / Check the member or topic"));
    }
    let terms = d["terms"].as_array_mut().ok_or_else(missing)?;
    let pos = terms
        .iter()
        .position(|x| x["type"] == kind && x["name"] == name);
    if b["on"] == true {
        if pos.is_some() {
            return Ok(d);
        }
        if terms.len() >= 60 {
            return Err(bad("每群最多关注 60 项 / Up to 60 labels per group"));
        }
        let mark: i64 = db.query_row("SELECT coalesce(max(rowid),0) FROM entities", [], |r| {
            r.get(0)
        })?;
        terms.push(json!({"name":name,"type":kind,"after":at,"mark":mark}));
    } else if let Some(i) = pos {
        terms.remove(i);
    }
    save(db, ns, WATCH, d)
}
fn label_hits(terms: &Value, m: &Value, first: i64, seq: i64) -> Vec<Value> {
    terms["terms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|term| {
            let after = term["after"].as_i64().unwrap_or(i64::MAX);
            // A reimport can create a new row for old text. Require both the
            // incoming message's own date and the local arrival to be new.
            if m["time"].as_i64().is_none_or(|t| t < after)
                || first < after
                || (first == after && seq <= term["mark"].as_i64().unwrap_or(i64::MAX))
            {
                return false;
            }
            let name = string(term, "name");
            if term["type"] == "author" {
                string(m, "from").trim() == name
            } else {
                string(m, "text")
                    .to_lowercase()
                    .contains(&name.to_lowercase())
            }
        })
        .map(|v| v["name"].clone())
        .collect()
}
fn cached(data: &std::path::Path, r: &Room, rows: &mut [Value]) {
    let Some(generation) = r.generation else {
        return;
    };
    if !rows
        .iter()
        .any(|m| m["record"].is_null() && string(m, "text").starts_with("[聊天记录]"))
    {
        return;
    }
    for limit in [500, 2000, 1_000_000] {
        let path = crate::wechat_local::chat_cache_path(data, &r.chat, limit);
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(ch) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if ch["v"] != crate::wechat_local::CHAT_CACHE_V
            || ch["username"] != r.chat
            || crate::wechat_local::cached_generation(&ch) != generation
        {
            continue;
        }
        for item in ch["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["record"].is_array())
        {
            let id = item["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| crate::wechat_local::default_message_id(&r.chat, item));
            if let Some(row) = rows.iter_mut().find(|m| {
                m["id"] == id
                    && m["record"].is_null()
                    && m["time"] == item["ts"]
                    && m["from"] == item["from"]
            }) {
                row["record"] = item["record"].clone();
                row["text"] = item["text"].clone();
            }
        }
    }
}
fn stream(
    db: &Connection,
    data: &std::path::Path,
    ns: &str,
    r: &Room,
    b: &Value,
) -> ResultOf<Value> {
    let terms = labels(db, ns, r)?;
    let offset = page(b)?;
    let mut stmt=db.prepare(
        "SELECT e.id, e.rowid, coalesce(e.first_seen,0),
        coalesce(json_extract(e.data,'$.nickname'),json_extract(e.data,'$.author'),''),
        coalesce(json_extract(e.data,'$.content'),json_extract(e.data,'$.text'),''),
        coalesce(cast(json_extract(e.data,'$.create_time') AS INTEGER),e.first_seen,0) AS stamp,
        f.title,f.items
        FROM entities e LEFT JOIN wechat_forward_records f ON e.platform='wechat-local' AND f.chat_id=?2 AND f.entity_id=e.id
        WHERE e.platform=?1 AND e.kind='message' AND json_extract(e.data,'$.chat_id')=?2
        ORDER BY stamp DESC,e.id DESC LIMIT ?3 OFFSET ?4")?;
    let mut rows = Vec::new();
    let mut iter = stmt.query(params![r.platform, r.chat, (PAGE + 1) as i64, offset])?;
    while let Some(row) = iter.next()? {
        let nested = row
            .get::<_, Option<String>>(7)?
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .filter(|v| v.is_array());
        let body = if nested.is_some() {
            row.get::<_, String>(6)?
        } else {
            row.get::<_, String>(4)?
        };
        let mut message = json!({"id":row.get::<_,String>(0)?,"from":row.get::<_,String>(3)?,
            "time":row.get::<_,i64>(5)?,"text":body,"record":nested});
        message["labels"] = json!(label_hits(&terms, &message, row.get(2)?, row.get(1)?));
        rows.push(message);
    }
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    rows.reverse();
    cached(data, r, &mut rows);
    Ok(
        json!({"title":r.title,"platform":r.platform,"chat":r.chat,"room":r.key,"items":rows,
        "more":more,"revision":terms["rev"],"terms":terms["terms"]}),
    )
}
pub(super) fn dispatch(app: &Shared, ns: &str, action: &str, b: &Value) -> ResultOf<Value> {
    if action == "forward.watch" {
        let db = app.db();
        briefs::personal(&db, ns)?;
        return update(&db, ns, &room(&db, b)?, b, now());
    }
    let db = app.reader().map_err(store_error)?;
    briefs::personal(&db, ns)?;
    let generation = crate::wechat_local::chat_access(&db).ok();
    let result = match action {
        "forward.list" => list(&db, b),
        "forward.read" => stream(&db, &app.data, ns, &room(&db, b)?, b),
        _ => Err(missing()),
    }?;
    if generation != crate::wechat_local::chat_access(&db).ok() {
        return Err(denied());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (store::TempDir, Shared, String) {
        let path = std::env::temp_dir().join(format!(
            "nuttle-forward-{}",
            hex::encode(crate::carry::random::<8>())
        ));
        let g = store::TempDir(path.clone());
        let app = std::sync::Arc::new(store::open(path).unwrap());
        let (ns, _) = namespace::active(&app.db()).unwrap();
        store::set_setting(&app.db(), "wechat_local_enabled", "1").unwrap();
        (g, app, ns)
    }
    fn item(t: i64) -> Value {
        json!({"ts":t,"from":"author","text":"[聊天记录] Original","type":"文本","self":false,
            "record":[{"from":"Source A","time":t-2,"text":"[聊天记录] Nested","record":[{"from":"Source B","time":t-4,"text":"Details"},null]}]})
    }
    #[test]
    fn forward_levels_are_linked_to_groups_and_purged_when_revoked() {
        let (_g, app, ns) = fixture();
        let db = app.db();
        let b = json!({"platform":LOCAL,"chat":"group@chatroom"});
        let msg = item(100);
        crate::wechat_local::ingest_msgs(
            &db,
            "group@chatroom",
            "Group",
            std::slice::from_ref(&msg),
        )
        .unwrap();
        crate::wechat_local::ingest_msgs(&db, "private", "Private", std::slice::from_ref(&msg))
            .unwrap();
        let l = list(&db, &b).unwrap();
        assert_eq!(l["items"].as_array().unwrap().len(), 1);
        assert_eq!(l["items"][0]["expanded"], true);
        assert!(room(&db, &json!({"platform":LOCAL,"chat":"private"})).is_err());
        let r = room(&db, &b).unwrap();
        let response = stream(&db, &app.data, &ns, &r, &b).unwrap();
        let data = &response["items"][0]["record"][0]["record"];
        assert_eq!(data[0]["from"], "Source B");
        assert_eq!(data[0]["text"], "Details");
        assert!(data[1].is_null());
        // Older libraries may still have the nested payload in a valid chat cache.
        db.execute("DELETE FROM wechat_forward_records", [])
            .unwrap();
        let cache = crate::wechat_local::chat_cache_path(&app.data, &r.chat, 500);
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        let mut m = msg;
        m["id"] = response["items"][0]["id"].clone();
        let write = |g| {
            std::fs::write(
                &cache,
                json!({"v":crate::wechat_local::CHAT_CACHE_V,"username":r.chat,"chat_generation":g,"messages":[m]}).to_string(),
            )
            .unwrap()
        };
        write(1);
        assert!(stream(&db, &app.data, &ns, &r, &b).unwrap()["items"][0]["record"].is_null());
        write(0);
        assert_eq!(
            stream(&db, &app.data, &ns, &r, &b).unwrap()["items"][0]["record"][0]["record"][0]
                ["text"],
            "Details"
        );
        crate::wechat_local::ingest_msgs(&db, "group@chatroom", "Group", &[item(200)]).unwrap();
        let v = json!({"type":"author","name":"author","revision":0,"room":r.key,"approved":true,"on":true});
        update(&db, &ns, &r, &v, now()).unwrap();
        crate::wechat_local::purge_chats(&db).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM wechat_forward_records", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(labels(&db, &ns, &r).unwrap()["rev"], 0);
        assert!(room(&db, &b).is_err());
    }
    #[test]
    fn labels_are_group_specific_and_start_with_new_messages() {
        let (_g, app, ns) = fixture();
        let db = app.db();
        let at = now();
        for g in ["a@chatroom", "b@chatroom"] {
            crate::wechat_local::ingest_msgs(&db, g, "Group", &[item(at - 1)]).unwrap();
        }
        let a = room(&db, &json!({"platform":LOCAL,"chat":"a@chatroom"})).unwrap();
        let b = room(&db, &json!({"platform":LOCAL,"chat":"b@chatroom"})).unwrap();
        let mut v = json!({"type":"author","name":"author","revision":0,"room":a.key,"approved":false,"on":true});
        assert!(update(&db, &ns, &a, &v, at).is_err());
        v["approved"] = json!(true);
        update(&db, &ns, &a, &v, at).unwrap();
        assert!(update(&db, &ns, &a, &v, at).is_err());
        assert!(update(&db, &ns, &b, &v, at).is_err());
        update(&db,&ns,&a,&json!({"type":"topic","name":"Original","revision":1,"room":a.key,"approved":true,"on":true}),at).unwrap();
        for g in [&a, &b] {
            crate::wechat_local::ingest_msgs(&db, &g.chat, "Group", &[item(at + 1), item(at - 2)])
                .unwrap();
            let page = stream(&db, &app.data, &ns, g, &Value::Null).unwrap();
            assert_eq!(page["items"][0]["labels"], json!([]));
            assert_eq!(page["items"][1]["labels"], json!([]));
            assert_eq!(
                page["items"][2]["labels"].as_array().unwrap().len(),
                if g.chat == a.chat { 2 } else { 0 }
            );
        }
        v["revision"] = json!(2);
        v["on"] = json!(false);
        update(&db, &ns, &a, &v, at).unwrap();
        assert_eq!(
            labels(&db, &ns, &a).unwrap()["terms"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        db.execute(
            "DELETE FROM entities WHERE kind='message' AND platform='wechat-local'",
            [],
        )
        .unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM wechat_forward_records", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
