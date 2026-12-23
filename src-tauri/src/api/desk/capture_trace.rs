//! The inspector never returns a request body, user-controlled URL, or credentials.
//! A trace is one stored response. Other requests on the same path are untouched.
use super::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Record {
    id: i64,
    ts: i64,
    source: String,
    host: String,
    path: String,
    url: String,
    body: String,
    size: Option<i64>,
}
impl Record {
    fn key(&self, s: &Stamp) -> String {
        fingerprint(&json!([
            s.namespace,
            s.epoch,
            self.id,
            self.ts,
            self.source,
            self.host,
            self.path,
            digest(&self.url),
            digest(&self.body)
        ]))
    }
    fn parse(&self, db: &Connection) -> Option<store::Hit> {
        let data = serde_json::from_str::<Value>(&self.body).ok()?;
        Some(store::extract_q(
            db,
            &self.host,
            &self.path,
            self.url.split_once('?').map_or("", |(_, q)| q),
            &data,
        ))
    }
}
// Retain only the most recently cleared record, in process memory, for one minute.
struct Undo {
    key: String,
    scope: String,
    record: Record,
    until: Instant,
}
static UNDO: Mutex<Option<Undo>> = Mutex::new(None);
fn stale() -> Failure {
    conflict("这条请求已变化或已过期 / Request changed or expired")
}
fn load(db: &Connection, id: i64) -> ResultOf<Record> {
    db.query_row(
        "SELECT ts,source,host,path,url,body,bytes FROM raw WHERE id=?1",
        [id],
        |r| {
            Ok(Record {
                id,
                ts: r.get(0)?,
                source: r.get(1)?,
                host: r.get(2)?,
                path: r.get(3)?,
                url: r.get(4)?,
                body: r.get(5)?,
                size: r.get(6)?,
            })
        },
    )
    .optional()?
    .ok_or_else(missing)
}

fn source_label(source: &str, host: &str) -> String {
    for (suffix, label) in [
        ("feishu.cn", "feishu"),
        ("larksuite.com", "feishu"),
        ("telegram.org", "telegram"),
        ("xiaohongshu.com", "xiaohongshu"),
        ("douyin.com", "douyin"),
        ("bilibili.com", "bilibili"),
        ("youtube.com", "youtube"),
        ("weixin.qq.com", "weixin"),
        ("taobao.com", "taobao"),
    ] {
        if host == suffix || host.ends_with(&format!(".{suffix}")) {
            return label.into();
        }
    }
    match source {
        "dom" | "proxy" | "extension" | "wechat-local" | "wechat-chat" | "sync" | "telegram"
        | "feishu" | "mail" | "files" => source.into(),
        _ => "other".into(),
    }
}
fn endpoint(path: &str) -> String {
    let parts = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .split('/')
        .filter(|s| !s.is_empty())
        .take(6)
        .map(|p| match p {
            "api" | "v1" | "v2" | "v3" | "v4" | "v5" | "v6" | "v7" | "open-apis" | "im"
            | "chat" | "list" | "search" | "get" | "feed" | "post" | "merchant" | "records"
            | "note" | "notes" | "message" | "messages" | "history" | "group" | "files"
            | "nuttle" | "chats" | "mail" | "doc" | "comments" | "comment" | "items" | "item"
            | "users" | "live" | "products" | "index" | "content" | "info" | "detail" | "posts"
            | "media" | "web" | "sns" | "sync" => p,
            _ => "…",
        })
        .collect::<Vec<_>>();
    format!("/{}", parts.join("/"))
}
fn list(db: &Connection, b: &Value) -> ResultOf<Value> {
    let t = now();
    let start = number(b, "start", 0, t + 86400)?;
    let end = number(b, "end", start + 1, start + 26 * 3600)?;
    let offset = if b["offset"].is_null() {
        0
    } else {
        number(b, "offset", 0, 1_000_000)?
    };
    let mut q=db.prepare("SELECT max(id),max(ts),source,host,path,count(*) FROM raw
        WHERE ts>=?1 AND ts<?2 GROUP BY source,host,path,(ts-?1)/3600 ORDER BY max(ts) DESC,max(id) DESC LIMIT 501 OFFSET ?3")?;
    let mut rows=q.query_map(params![start,end,offset],|row|{
        let id:i64=row.get(0)?;
        let ts:i64=row.get(1)?;
        let (source,host,path):(String,String,String)=(row.get(2)?,row.get(3)?,row.get(4)?);
        let count:i64=row.get(5)?;
        let key=fingerprint(&json!([host,path,source]));
        Ok(json!({"id":id,"hour":start+((ts-start)/3600)*3600,"source":source_label(&source,&host),
            "api":endpoint(&path),"tag":&key[..8],"requests":count}))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    let more = rows.len() > 500;
    rows.truncate(500);
    Ok(json!({"items":rows,"more":more}))
}
fn stored(db: &Connection, h: &store::Hit) -> ResultOf<(usize, usize)> {
    let mut ids = BTreeSet::new();
    for k in &h.items {
        if let Some(id) = k.get("id").filter(|v| !v.is_null() && **v != "") {
            ids.insert(
                id.as_str()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| id.to_string()),
            );
        }
    }
    let records = h.kind == "record";
    let kind = if h.entity.is_empty() {
        &h.source
    } else {
        &h.entity
    };
    let mut q = db.prepare(if records {
        "SELECT EXISTS(SELECT 1 FROM entities WHERE platform=?1 AND kind=?2 AND id=?3)"
    } else {
        "SELECT EXISTS(SELECT 1 FROM products WHERE id=?1)"
    })?;
    let mut matched = 0;
    for id in &ids {
        let exists: bool = if records {
            q.query_row(params![h.platform, kind, id], |row| row.get(0))?
        } else {
            q.query_row([id], |row| row.get(0))?
        };
        matched += usize::from(exists);
    }
    Ok((ids.len(), matched))
}
fn inspect(db: &Connection, s: &Stamp, r: &Record, write: bool) -> ResultOf<Value> {
    let hit = r.parse(db);
    let (state, total, found) = if let Some(h) = hit {
        let state = if h.source.is_empty() {
            "unmapped"
        } else if h.items.is_empty() {
            "empty"
        } else {
            "parsed"
        };
        if write {
            if state != "parsed" {
                return Err(bad(
                    "当前映射还无法解析此条请求 / No matching items to retry",
                ));
            }
            // Apply the current rules using the original capture time, as in
            // reparse_batches. A previous response cannot replace a newer edit.
            store::store_at(db, &h, Some(r.ts))?;
        }
        let (n, m) = stored(db, &h)?;
        (state, n, m)
    } else {
        if write {
            return Err(bad("不是可解析的 JSON / Cannot parse this response"));
        }
        ("unreadable", 0, 0)
    };
    Ok(
        json!({"id":r.id,"ts":r.ts,"key":r.key(s),"source":source_label(&r.source,&r.host),
        "api":endpoint(&r.path),"state":state,"items":total,"found":found}),
    )
}

fn accessible(db: &Connection, r: &Record) -> ResultOf<()> {
    if r.source == "wechat-local" && !crate::wechat_local::chats_on(db) {
        return Err(denied());
    }
    if r.source == "files" {
        let cfg = crate::files::config(db);
        let data: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
        if data["files"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| cfg["roots"][string(v, "folder")]["paused"] == true)
        {
            return Err(stale());
        }
    }
    Ok(())
}
fn restore(db: &Connection, s: &Stamp, b: &Value) -> ResultOf<Value> {
    let mut last = UNDO.lock().unwrap_or_else(|p| p.into_inner());
    let entry = last.as_ref().ok_or_else(stale)?;
    if entry.until <= Instant::now()
        || entry.scope != fingerprint(&json!([s.namespace, s.epoch]))
        || b["undo"] != entry.key
    {
        return Err(stale());
    }
    let r = &entry.record;
    accessible(db, r)?;
    let added=db.execute("INSERT OR IGNORE INTO raw (id,ts,source,host,path,url,body,bytes) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![r.id,r.ts,r.source,r.host,r.path,r.url,r.body,r.size])?;
    if added != 1 {
        return Err(stale());
    }
    // 按原来的编号放回去：接口统计只数编号更大的，这里让它整表重数一次
    db.execute("UPDATE settings SET v = CAST(v AS INTEGER) + 1 WHERE k = 'raw_gone'", [])?;
    let id = r.id;
    *last = None;
    Ok(json!({"restored":id}))
}
pub(super) fn dispatch(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    if action == "capture.list" || action == "capture.inspect" {
        let db = app.reader().map_err(store_error)?;
        briefs::personal(&db, &s.namespace)?;
        if action == "capture.list" {
            return list(&db, b);
        }
        let r = load(&db, number(b, "id", 1, i64::MAX)?)?;
        accessible(&db, &r)?;
        return inspect(&db, s, &r, false);
    }
    if b["confirmed"] != true {
        return Err(denied());
    }
    let db = app.db();
    briefs::personal(&db, &s.namespace)?;
    if action == "capture.undo" {
        return restore(&db, s, b);
    }
    let tx = db.unchecked_transaction()?;
    let r = load(&tx, number(b, "id", 1, i64::MAX)?)?;
    accessible(&tx, &r)?;
    if b["key"] != r.key(s) {
        return Err(stale());
    }
    if action == "capture.retry" {
        let result = inspect(&tx, s, &r, true)?;
        tx.commit()?;
        return Ok(result);
    }
    if action != "capture.clear" {
        return Err(denied());
    }
    let key = hex::encode(crate::carry::random::<16>());
    let until = Instant::now() + Duration::from_secs(60);
    let mut undo = UNDO.lock().unwrap_or_else(|p| p.into_inner());
    if tx.execute("DELETE FROM raw WHERE id=?1", [r.id])? != 1 {
        return Err(stale());
    }
    tx.commit()?;
    *undo = Some(Undo {
        key: key.clone(),
        scope: fingerprint(&json!([s.namespace, s.epoch])),
        record: r,
        until,
    });
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let mut active = UNDO.lock().unwrap_or_else(|p| p.into_inner());
            if active.as_ref().is_some_and(|o| o.until == until) {
                *active = None;
            }
        });
    }
    Ok(json!({"deleted":1,"undo":key,"seconds":60}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_is_redacted_replays_current_mapping_and_undo_is_exact() {
        let dir = std::env::temp_dir().join(format!(
            "nuttle-trace-{}",
            hex::encode(crate::carry::random::<8>())
        ));
        let _guard = store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir).unwrap());
        let s = crate::bot_chat::pi::files::stamp(&app).unwrap();
        let call = |a: &str, b: &Value| dispatch(&app, &s, a, b);
        let at = now();
        let data = json!({"files":[{"id":"x","folder":"fixture","text":"PRIVATE TEXT","name":"abc","text_state":"ok"}]});
        let id = {
            let db = app.db();
            db.execute("INSERT INTO raw(ts,source,host,path,url,body) VALUES
                (?1,'files','files.local','/nuttle/files/files','https://files.local/nuttle/files/files?key=SECRET',?2),
                (?1,'SECRET','SECRET.local','/v1/SECRET','https://SECRET.local/v1/SECRET','{}')",params![at,data.to_string()]).unwrap();
            db.last_insert_rowid() - 1
        };
        let catalog = call("capture.list", &json!({"start":at-3600,"end":at+3600})).unwrap();
        assert!(!catalog.to_string().contains("SECRET"));
        let mut b = json!({"id":id,"confirmed":true});
        let check = call("capture.inspect", &b).unwrap();
        assert!(!check.to_string().contains("SECRET") && !check.to_string().contains("PRIVATE"));
        assert_eq!(check["items"], 1);
        assert_eq!(check["found"], 0);
        assert!(call("capture.clear", &b).is_err());
        b["key"] = check["key"].clone();
        assert_eq!(call("capture.retry", &b).unwrap()["found"], 1);
        let cleared = call("capture.clear", &b).unwrap();
        assert!(call("capture.inspect", &b).is_err());
        assert_eq!(
            store::count(
                &app.db(),
                "SELECT count(*) FROM entities WHERE platform='files'",
                []
            )
            .unwrap(),
            1
        );
        assert_eq!(
            store::count(&app.db(), "SELECT count(*) FROM raw WHERE id=?", [id + 1]).unwrap(),
            1
        );
        assert!(call("capture.undo", &b).is_err());
        b["undo"] = cleared["undo"].clone();
        assert_eq!(call("capture.undo", &b).unwrap()["restored"], id);
        assert!(call("capture.undo", &b).is_err());
        assert_eq!(call("capture.inspect", &b).unwrap()["found"], 1);
    }
}
