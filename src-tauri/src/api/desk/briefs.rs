//! Personal group briefs. The only persisted content is the plan and references.
//! There is no model call, publishing hook or write to the older digest settings.
use super::*;
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveTime, TimeZone};

const KIND: &str = "personal_brief";
const ID: &str = "daily-personal-brief";
const KEEP_RUNS: usize = 30;
const MAX_ITEMS: usize = 200;
const MAX_CHATS: usize = 24;

pub(super) fn personal(db: &Connection, ns: &str) -> ResultOf<()> {
    let allowed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM team_namespace_active a JOIN team_namespaces n
         ON n.id=a.namespace_id WHERE a.id=1 AND n.id=? AND n.kind<>'enterprise')",
        [ns],
        |r| r.get(0),
    )?;
    if !allowed {
        return Err(denied());
    }
    Ok(())
}

pub(super) fn load(db: &Connection, ns: &str) -> ResultOf<Value> {
    personal(db, ns)?;
    Ok(read(db, ns, KIND, ID)?.unwrap_or_else(|| {
        json!({
            "id":ID, "rev":0, "runs":[], "plan":"", "next":0,
            "spec":{"period":"recent", "time":"08:30", "zone":"local", "sources":[]}
        })
    }))
}

fn catalog(db: &Connection, at: i64) -> ResultOf<Vec<Value>> {
    // Prefer the chat title. Some imported histories have only message rows.
    let mut query = db.prepare(
        "WITH candidates AS (
           SELECT platform, id, coalesce(json_extract(data,'$.title'),id) AS title, last_seen AS ts, 1 AS named
           FROM entities WHERE kind='chat' AND platform IN ('wechat-local','wechat-chat','feishu')
           UNION ALL
           SELECT platform, json_extract(data,'$.chat_id'), json_extract(data,'$.chat_name'), first_seen, 0
           FROM entities WHERE first_seen>=?1 AND kind='message' AND platform IN ('wechat-local','wechat-chat','feishu')
         )
         SELECT platform,id,coalesce(max(CASE WHEN named THEN title END),max(title),id)
         FROM candidates WHERE typeof(id)='text' AND length(id) BETWEEN 1 AND 256
         GROUP BY platform,id ORDER BY max(ts) DESC,platform,id LIMIT 1000"
    )?;
    let rows = query.query_map([at - 3 * 86400], |r| {
        Ok(json!({
            "key":[r.get::<_,String>(0)?,r.get::<_,String>(1)?], "name":r.get::<_,String>(2)?
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn time(spec: &Value) -> ResultOf<NaiveTime> {
    let raw = string(spec, "time");
    let parsed = NaiveTime::parse_from_str(raw, "%H:%M")
        .map_err(|_| bad("请输入有效的时间 / Invalid time"))?;
    if raw != parsed.format("%H:%M").to_string() {
        return Err(bad("时间格式应为 HH:MM / Use HH:MM"));
    }
    Ok(parsed)
}

// Both the preview and the scheduler use this civil-day calculation. A repeated
// hour occurs once. A missing hour advances to the first valid local minute.
fn bounds<T: TimeZone>(tz: T, at: i64, clock: NaiveTime, recent: bool) -> ResultOf<(i64, i64)> {
    let now = tz
        .timestamp_opt(at, 0)
        .single()
        .ok_or_else(|| bad("时间无效 / Invalid time"))?;
    let today = now.date_naive();
    let resolve = |start: chrono::NaiveDateTime| -> ResultOf<i64> {
        (0..=180)
            .find_map(|n| {
                tz.from_local_datetime(&(start + Duration::minutes(n)))
                    .earliest()
            })
            .map(|v: DateTime<T>| v.timestamp())
            .ok_or_else(|| bad("执行时间无效 / Invalid local time"))
    };
    let midnight = (today - Duration::days(i64::from(recent))).and_time(NaiveTime::MIN);
    let next = resolve(today.and_time(clock))?;
    Ok((
        resolve(midnight)?,
        if next > at {
            next
        } else {
            resolve((today + Duration::days(1)).and_time(clock))?
        },
    ))
}

fn range(spec: &Value, at: i64) -> ResultOf<(i64, i64)> {
    let clock = time(spec)?;
    let recent = match string(spec, "period") {
        "today" => false,
        "recent" => true,
        _ => return Err(bad("请选择日期范围 / Choose a date range")),
    };
    let east = match string(spec, "zone") {
        "local" => return bounds(Local, at, clock, recent),
        "cn" => 8,
        "jp" => 9,
        "utc-5" => -5,
        _ => return Err(bad("请选择时区 / Choose a time zone")),
    };
    let zone =
        FixedOffset::east_opt(east * 3600).ok_or_else(|| bad("时区无效 / Invalid time zone"))?;
    bounds(zone, at, clock, recent)
}

fn checked(value: &Value) -> ResultOf<Value> {
    let sources = value["sources"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= MAX_CHATS)
        .ok_or_else(|| bad("请选择 1 至 24 个群聊 / Select 1 to 24 chats"))?;
    let mut keys = HashSet::new();
    for k in sources {
        let plat = k[0].as_str().unwrap_or_default();
        let id = k[1].as_str().unwrap_or_default();
        if k.as_array().map(Vec::len) != Some(2)
            || !matches!(plat, "wechat-local" | "wechat-chat" | "feishu")
            || id.trim().is_empty()
            || id.chars().count() > 256
            || !keys.insert((plat, id))
        {
            return Err(bad("群聊无效或重复 / Invalid or duplicate chat"));
        }
    }
    Ok(
        json!({"sources":sources, "period":string(value,"period"),"time":string(value,"time"),"zone":string(value,"zone")}),
    )
}

fn item(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"group":row.get::<_,i64>(0)?, "id":row.get::<_,String>(1)?,
        "author":row.get::<_,String>(2)?, "text":row.get::<_,String>(3)?, "time":row.get::<_,i64>(4)?}),
    )
}
fn scan(db: &Connection, spec: &Value, at: i64, seen: &HashSet<String>) -> ResultOf<Value> {
    let (since, next) = range(spec, at)?;
    let sources = spec["sources"].as_array().ok_or_else(missing)?;
    let mut titles = Vec::new();
    let mut rows = Vec::new();
    let mut title=db.prepare(
        "SELECT coalesce(json_extract(data,'$.title'),id) FROM entities WHERE platform=?1 AND kind='chat' AND id=?2
         UNION ALL SELECT coalesce(json_extract(data,'$.chat_name'),?2) FROM entities WHERE platform=?1 AND kind='message'
         AND json_extract(data,'$.chat_id')=?2 AND json_extract(data,'$.chat_id') IS NOT NULL LIMIT 1")?;
    let mut q=db.prepare(
        "SELECT ?3, id, CAST(coalesce(json_extract(data,'$.nickname'),json_extract(data,'$.author'),'') AS TEXT),
            substr(CAST(coalesce(json_extract(data,'$.content'),json_extract(data,'$.text'),'') AS TEXT),1,600),
            coalesce(CAST(json_extract(data,'$.create_time') AS INTEGER),first_seen) AS stamp
         FROM entities WHERE platform=?1 AND kind='message' AND json_extract(data,'$.chat_id')=?2
         AND json_extract(data,'$.chat_id') IS NOT NULL AND stamp>=?4 AND stamp<=?5
         ORDER BY stamp DESC,id DESC LIMIT ?6")?;
    for (i, key) in sources.iter().enumerate() {
        let (platform, id) = (
            key[0].as_str().unwrap_or_default(),
            key[1].as_str().unwrap_or_default(),
        );
        let name: Option<String> = title
            .query_row(params![platform, id], |r| r.get(0))
            .optional()?;
        titles.push(
            name.ok_or_else(|| bad("群聊已不可用，请核对来源 / Chat unavailable. Check sources."))?,
        );
        let iter = q.query_map(params![platform, id, i as i64, since, at, (MAX_ITEMS + 1) as i64], item)?;
        for result in iter {
            let row = result?;
            if !seen.contains(&json!([key, row["id"]]).to_string()) {
                rows.push(row);
            }
        }
    }
    rows.sort_by_key(|v| std::cmp::Reverse(v["time"].as_i64().unwrap_or(0)));
    let limited = rows.len() > MAX_ITEMS;
    rows.truncate(MAX_ITEMS);
    Ok(json!({"titles":titles,"items":rows,"since":since,"next":next,"limited":limited}))
}

fn seen(d: &Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    for run in d["runs"].as_array().into_iter().flatten() {
        for r in run["refs"].as_array().into_iter().flatten() {
            if let Some(index) = r[0].as_u64() {
                ids.insert(json!([run["spec"]["sources"][index as usize], r[1]]).to_string());
            }
        }
    }
    ids
}

fn summary(d: &Value) -> Value {
    let mut out = d.clone();
    if let Some(runs) = out["runs"].as_array_mut() {
        for r in runs {
            r["count"] = json!(r["refs"].as_array().map_or(0, Vec::len));
            if let Some(m) = r.as_object_mut() {
                m.remove("refs");
            }
        }
    }
    out
}

pub(super) fn recall(db: &Connection, d: &Value, run: i64) -> ResultOf<Value> {
    let r = d["runs"]
        .as_array()
        .and_then(|rows| rows.iter().find(|v| v["id"] == run))
        .ok_or_else(missing)?;
    let mut q=db.prepare(
        "SELECT ?3,id,CAST(coalesce(json_extract(data,'$.nickname'),json_extract(data,'$.author'),'') AS TEXT),
            substr(CAST(coalesce(json_extract(data,'$.content'),json_extract(data,'$.text'),'') AS TEXT),1,600),
            coalesce(CAST(json_extract(data,'$.create_time') AS INTEGER),first_seen,0)
         FROM entities WHERE platform=?1 AND kind='message' AND id=?2 AND json_extract(data,'$.chat_id')=?4")?;
    let mut rows = Vec::new();
    let mut missing = 0;
    for pair in r["refs"].as_array().into_iter().flatten() {
        let group = pair[0].as_u64().unwrap_or(u64::MAX) as usize;
        let key = &r["spec"]["sources"][group];
        let row = q
            .query_row(
                params![key[0].as_str(), pair[1].as_str(), group as i64, key[1].as_str()],
                item,
            )
            .optional()?;
        if let Some(row) = row {
            rows.push(row);
        } else {
            missing += 1;
        }
    }
    Ok(json!({"items":rows,"missing":missing,"spec":r["spec"],"limited":r["limited"]}))
}

fn record(d: &mut Value, spec: Value, result: &Value, at: i64, automatic: bool) -> ResultOf<()> {
    let refs: Vec<Value> = result["items"]
        .as_array()
        .ok_or_else(missing)?
        .iter()
        .map(|m| json!([m["group"], m["id"]]))
        .collect();
    let id = d["rev"].as_i64().unwrap_or(0) + 1;
    let runs = d["runs"].as_array_mut().ok_or_else(missing)?;
    runs.insert(0,json!({"id":id,"spec":spec,"at":at,"automatic":automatic,"refs":refs,"limited":result["limited"]}));
    runs.truncate(KEEP_RUNS);
    d["spec"] = spec;
    d["next"] = if automatic {
        result["next"].clone()
    } else {
        json!(0)
    };
    d["error"] = Value::Null;
    Ok(())
}

fn plan(db: &Connection, d: &mut Value, b: &Value, at: i64) -> ResultOf<()> {
    if b["approved"] != true {
        return Err(denied());
    }
    let action = string(b, "change");
    let state = string(d, "plan");
    let next = match (action, state) {
        ("start", "") => {
            if d["runs"][0]["spec"] != d["spec"] || checked(&b["spec"])? != d["spec"] {
                return Err(conflict(
                    "请先按当前设置运行一次 / Run once with these settings first",
                ));
            }
            "on"
        }
        ("pause", "on") => "paused",
        ("resume", "paused") => "on",
        ("cancel", "on" | "paused") => "",
        _ => return Err(conflict("定时状态已变化 / Schedule changed")),
    };
    if next == "on" && crate::tasks::mode(db, "digest") != "auto" {
        return Err(denied());
    }
    d["plan"] = json!(next);
    d["next"] = if next == "on" {
        json!(range(&d["spec"], at)?.1)
    } else {
        json!(0)
    };
    d["error"] = Value::Null;
    Ok(())
}

// Expensive lookups use a reader. save() checks the version under the writer
// lock so an in-flight scan cannot overwrite a pause or a newer manual run.
fn commit(app: &Shared, ns: &str, d: Value) -> ResultOf<Value> {
    let db = app.db();
    personal(&db, ns)?;
    let saved = save(&db, ns, KIND, d)?;
    Ok(summary(&saved))
}

pub(super) fn dispatch(app: &Shared, ns: &str, action: &str, b: &Value) -> ResultOf<Value> {
    let db = app.reader().map_err(store_error)?;
    let mut d = load(&db, ns)?;
    let at = now();
    match action {
        "brief.open" => {
            let mut response = summary(&d);
            response["chats"] = json!(catalog(&db, at)?);
            response["auto"] = json!(crate::tasks::mode(&db, "digest") == "auto");
            Ok(response)
        }
        "brief.read" => recall(&db, &d, number(b, "run", 1, i64::MAX)?),
        "brief.preview" => scan(&db, &checked(&b["spec"])?, at, &HashSet::new()),
        "brief.run" | "brief.plan" => {
            if d["rev"] != b["revision"] {
                return Err(conflict("简报已变化，请刷新 / Brief changed. Refresh."));
            }
            if action == "brief.run" {
                if d["plan"] != "" {
                    return Err(conflict("请先取消定时 / Cancel the schedule first"));
                }
                let spec = checked(&b["spec"])?;
                let result = scan(&db, &spec, at, &HashSet::new())?;
                record(&mut d, spec, &result, at, false)?;
            } else {
                plan(&db, &mut d, b, at)?;
            }
            commit(app, ns, d)
        }
        _ => Err(missing()),
    }
}

fn tick(app: &Shared, at: i64) -> ResultOf<()> {
    let db = app.reader().map_err(store_error)?;
    let (ns, _) = namespace::active(&db).map_err(store_error)?;
    let Some(mut d) = read(&db, &ns, KIND, ID)? else {
        return Ok(());
    };
    if d["plan"] != "on"
        || d["next"].as_i64().is_none_or(|time| time > at)
        || crate::tasks::mode(&db, "digest") != "auto"
    {
        return Ok(());
    }
    personal(&db, &ns)?;
    let spec = checked(&d["spec"])?;
    match scan(&db, &spec, at, &seen(&d)) {
        Ok(result) => record(&mut d, spec, &result, at, true)?,
        Err(Failure(code, reason)) if code == StatusCode::BAD_REQUEST => {
            d["plan"] = json!("paused");
            d["next"] = json!(0);
            d["error"] = json!(reason);
        }
        Err(e) => return Err(e),
    }
    commit(app, &ns, d)?;
    Ok(())
}

pub(crate) async fn run_due(app: &Shared) {
    let lease = namespace::shared_read_lease().await;
    lease
        .blocking(app, |a| {
            if let Err(Failure(code, _)) = tick(a, now()) {
                crate::elog!("[nuttle] personal brief skipped ({code})");
            }
        })
        .await;
    drop(lease);
    super::outbox::run_due(app).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_use_the_configured_civil_day() {
        let spec = json!({"zone":"cn","time":"08:30","period":"recent"});
        // 00:30 UTC is 08:30 in Shanghai, so the next scheduled minute is tomorrow.
        assert_eq!(range(&spec, 1800).unwrap(), (-115200, 88200));
        assert_eq!(range(&spec, 1799).unwrap().1, 1800);
        assert!(range(&json!({"zone":"cn","time":"25:00","period":"today"}), 123).is_err());
        assert!(
            checked(&json!({"sources":[["wechat-local","one"],["wechat-local","one"]]})).is_err()
        );
    }

    #[test]
    fn scoped_trial_schedule_and_history_do_not_publish() {
        let path = std::env::temp_dir().join(format!("nuttle-brief-{}", std::process::id()));
        let _cleanup = store::TempDir(path.clone());
        let app = std::sync::Arc::new(store::open(path).unwrap());
        let (ns, _) = namespace::active(&app.db()).unwrap();
        let prior = crate::digest::config(&app.db());
        let spec =
            json!({"sources":[["wechat-local","a"]],"period":"recent","time":"08:30","zone":"cn"});
        let now = now();
        let add = |chat: &str, id: &str| {
            let data = json!({"content":"text-never-copied","chat_id":chat,"chat_name":chat,"create_time":now,"nickname":"author"});
            app.db()
                .execute(
                    "INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen)
                VALUES('wechat-local','message',?1,'test',?2,?3,?3)",
                    params![id, data.to_string(), now],
                )
                .unwrap();
        };
        add("a", "ref1");
        add("b", "ref2");
        let action = |key: &str, body: Value| dispatch(&app, &ns, key, &body);
        assert!(dispatch(&app, "wrong", "brief.open", &Value::Null).is_err());
        assert_eq!(
            action("brief.open", json!({})).unwrap()["chats"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(action(
            "brief.plan",
            json!({"spec":spec,"revision":0,"approved":true,"change":"start"})
        )
        .is_err());
        let preview = action("brief.preview", json!({"spec":spec})).unwrap();
        assert_eq!(preview["items"].as_array().unwrap().len(), 1);
        assert_eq!(preview["items"][0]["id"], "ref1");
        assert!(read(&app.db(), &ns, KIND, ID).unwrap().is_none());
        let result = action("brief.run", json!({"spec":spec,"revision":0})).unwrap();
        assert_eq!(result["plan"], "");
        assert_eq!(result["runs"][0]["count"], 1);
        assert!(!load(&app.db(), &ns)
            .unwrap()
            .to_string()
            .contains("text-never-copied"));
        assert!(action(
            "brief.plan",
            json!({"spec":spec,"revision":0,"approved":true,"change":"start"})
        )
        .is_err());
        let mut changed = spec.clone();
        changed["zone"] = json!("jp");
        assert!(action(
            "brief.plan",
            json!({"spec":changed,"revision":1,"approved":true,"change":"start"})
        )
        .is_err());
        let active = action(
            "brief.plan",
            json!({"spec":spec,"revision":1,"approved":true,"change":"start"}),
        )
        .unwrap();
        assert_eq!(active["plan"], "on");
        let due = active["next"].as_i64().unwrap();
        tick(&app, due - 1).unwrap();
        assert_eq!(load(&app.db(), &ns).unwrap()["rev"], 2);
        add("a", "ref3");
        tick(&app, due).unwrap();
        let schedule = load(&app.db(), &ns).unwrap();
        assert_eq!(schedule["runs"][0]["refs"], json!([[0, "ref3"]]));
        action(
            "brief.plan",
            json!({"revision":3,"approved":true,"change":"pause"}),
        )
        .unwrap();
        tick(&app, due + 86400).unwrap();
        assert_eq!(load(&app.db(), &ns).unwrap()["rev"], 4);
        action(
            "brief.plan",
            json!({"revision":4,"approved":true,"change":"resume"}),
        )
        .unwrap();
        let stop = action(
            "brief.plan",
            json!({"revision":5,"approved":true,"change":"cancel"}),
        )
        .unwrap();
        assert_eq!(stop["plan"], "");
        assert_eq!(
            action("brief.read", json!({"run":1})).unwrap()["items"][0]["text"],
            "text-never-copied"
        );
        app.db()
            .execute("DELETE FROM entities WHERE id='ref1'", [])
            .unwrap();
        assert_eq!(
            action("brief.read", json!({"run":1})).unwrap()["missing"],
            1
        );
        assert_eq!(crate::digest::config(&app.db()), prior);
    }
}
