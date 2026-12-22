//! A submitted version may cite a local collaboration receipt. The citation is private.
use super::*;

fn check_item(db: &Connection, pid: i64, item: i64) -> ResultOf<()> {
    let shares = serde_json::from_str::<Value>(&store::setting(db, "team_shares", "{}"))
        .map_err(|_| denied())?;
    if !shares.is_object() || shares.get(format!("project:{pid}")).is_some() {
        return Err(denied());
    }
    let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM work_items i JOIN work_projects p ON i.project_id=p.id WHERE i.project_id=?1 AND i.id=?2 AND i.kind='need' AND i.dismissed=0)",params![pid,item], |r| r.get(0))?;
    if !exists {
        return Err(missing());
    }
    Ok(())
}

pub(super) fn dispatch(db: &Connection, ns: &str, action: &str, b: &Value) -> ResultOf<Value> {
    let item = number(b, "item", 1, i64::MAX)?;
    let pid = number(b, "project", 1, i64::MAX)?;
    check_item(db, pid, item)?;
    let room = local_room(db, ns, b)?;
    if action == "delivery.sources" {
        let mut sql=db.prepare("SELECT body FROM bot_desk WHERE namespace=?1 AND kind='delivery' AND json_extract(body,'$.project')=?2 AND json_extract(body,'$.item')=?3 ORDER BY updated DESC")?;
        let rows = sql.query_map(params![ns, pid, item], |r| r.get::<_, String>(0))?;
        let mut versions = Vec::new();
        for value in rows {
            let src: Value = serde_json::from_str(&value?).map_err(store_error)?;
            if !room_allowed(db, ns, string(&src, "room"))? {
                continue;
            }
            let Ok(job) = get(db, ns, "job", string(&src, "job")) else {
                continue;
            };
            if job["room"] != src["room"] {
                continue;
            }
            let Some(branch) = src["index"]
                .as_u64()
                .and_then(|i| jobs::branches(&job).get(i as usize))
            else {
                continue;
            };
            let receipt = &branch["attempts"][src["attempt"].as_u64().unwrap_or(u64::MAX) as usize];
            if receipt["op"] != src["op"] || receipt["state"] != "review" {
                continue;
            }
            versions.push(json!({"version":src["version"],"job":src["job"],"member":receipt["name"],"attempt":src["attempt"],"changed":src["changed"],"index":src["index"],"op":src["op"],"room":src["room"]}));
        }
        return Ok(json!({"versions":versions}));
    }
    if action != "delivery.submit"
        || b["approved"] != true
        || !b["expected_requirement"].is_object()
    {
        return Err(denied());
    }
    if room != "personal" && !room.starts_with(&format!("project:{pid}:")) {
        return Err(denied());
    }
    let d = jobs::load(db, ns, b)?;
    if d["probe"] == true {
        return Err(denied());
    }
    let i = jobs::index(&d, b)?;
    let op = id_of(b, "op")?;
    let branch = &jobs::branches(&d)[i];
    let (n, receipt) = branch["attempts"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .enumerate()
                .find(|(_, a)| a["op"] == op && a["state"] == "review")
        })
        .ok_or_else(missing)?;
    if receipt["project"].as_i64().is_some_and(|p| p != pid) {
        return Err(denied());
    }
    let body = text(b, "body", 200_000)?;
    clear_text(&body)?;
    let version = number(b, "version", 0, i32::MAX as i64)?;
    let submit = json!({"id":item,"project_id":pid,"delivery":"submit","version":version,"body":body,"expected_requirement":b["expected_requirement"],"piece_id":b["piece_id"]});
    crate::work::delivery_with(db,&submit,|tx,v|{
        let id=fingerprint(&json!([pid,item,v]));
        save(tx,ns,"delivery",json!({"id":id,"item":item,"project":pid,"version":v,"job":d["id"],"index":i,"attempt":n,"op":op,"room":room,
            "changed":string(receipt,"text").trim()!=body})).map_err(|e|e.1)?;
        Ok(())
    }).map_err(|s|conflict(&s))
}
