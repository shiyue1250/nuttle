//! Local workgroup transcripts share the existing conversation boundary. Nothing
//! from this ledger is passed to the model or to another device implicitly.
use super::*;

const KIND: &str = "room_entry";
const PAGE: usize = 36;

pub(super) fn current(group: &Value, revision: &Value) -> ResultOf<()> {
    if revision.as_i64().is_some_and(|n| n > 0) && revision == &group["rev"] {
        Ok(())
    } else {
        Err(conflict(
            "成员或回复方式已变化，请刷新 / Group changed. Refresh and review.",
        ))
    }
}

fn lead(db: &Connection, ns: &str, g: &Value) -> ResultOf<Value> {
    let member = get(db, ns, "member", &id_of(g, "lead")?)?;
    if member["enabled"] != true
        || !g["members"]
            .as_array()
            .is_some_and(|v| v.contains(&member["id"]))
    {
        return Err(conflict("组长不可用，请核对成员 / Check the group's lead"));
    }
    Ok(member)
}

fn history(db: &Connection, ns: &str, room: &str, crew: &str, b: &Value) -> ResultOf<Value> {
    // Rows in the transcript are the original jobs. Do not copy the prompts,
    // branch materials, approvals or device context into handoffs.
    let before = if b["before"].is_null() {
        i64::MAX
    } else {
        number(b, "before", 1, i64::MAX)?
    };
    let mut stmt = db.prepare(
        "SELECT rowid, CASE kind WHEN 'job' THEN json_object('job',id,
            'text',json_extract(body,'$.goal'),'created',json_extract(body,'$.created'))
            ELSE body END FROM bot_desk
        WHERE namespace=?1 AND rowid<?2 AND kind IN ('job','room_entry')
          AND json_extract(body,'$.room')=?3
          AND (kind='room_entry' AND (json_extract(body,'$.crew')=?4 OR json_extract(body,'$.to')=?4)
           OR kind='job' AND json_extract(body,'$.crew')=?4 AND json_extract(body,'$.probe')=0)
        ORDER BY rowid DESC LIMIT ?5",
    )?;
    let rows = stmt.query_map(params![ns, before, room, crew, (PAGE + 1) as i64], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut entries = Vec::new();
    let mut cursor = None;
    let mut more = false;
    for row in rows {
        let (id, raw) = row?;
        if entries.len() == PAGE {
            more = true;
            break;
        }
        cursor = Some(id);
        entries.push(serde_json::from_str::<Value>(&raw).map_err(store_error)?);
    }
    entries.reverse();
    Ok(json!({"entries":entries,"before":if more { cursor } else { None }}))
}

fn record(
    db: &Connection,
    ns: &str,
    room: &str,
    g: &Value,
    handoff: bool,
    b: &Value,
) -> ResultOf<Value> {
    let id = id_of(b, "id")?;
    let message = text(b, "text", 6000)?;
    let summary = if handoff {
        optional(b, "summary", 2400)?
    } else {
        String::new()
    };
    clear_text(&format!("{message}\n{summary}"))?;
    let target = if handoff {
        id_of(b, "to")?
    } else {
        String::new()
    };
    let key = fingerprint(&json!([room, g["id"], target, message, summary]));
    if let Some(existing) = read(db, ns, KIND, &id)? {
        if existing["request"] == key && existing["room"] == room && existing["crew"] == g["id"] {
            return Ok(existing);
        }
        return Err(conflict("记录编号已使用 / Entry ID already in use"));
    }
    current(g, &b["crewRev"])?;
    let mut entry = json!({"id":id,"request":key,"created":now(),"room":room,
        "crew":g["id"],"fromName":g["name"],"text":message,"state":"note"});
    if handoff {
        if g["id"] == target {
            return Err(bad("请选择其他组 / Select a different group"));
        }
        let dest = get(db, ns, "crew", &target)?;
        current(&dest, &b["toRev"])?;
        let recipient = lead(db, ns, &dest)?;
        entry["to"] = dest["id"].clone();
        entry["toName"] = dest["name"].clone();
        entry["lead"] = recipient["id"].clone();
        entry["leadName"] = recipient["name"].clone();
        entry["state"] = json!("offered");
        entry["summary"] = json!(summary);
    }
    save(db, ns, KIND, entry)
}

fn answer(db: &Connection, ns: &str, room: &str, crew: &Value, b: &Value) -> ResultOf<Value> {
    let mut entry = get(db, ns, KIND, &id_of(b, "id")?)?;
    if entry["room"] != room || entry["to"] != crew["id"] {
        return Err(denied());
    }
    ensure_version(b, &entry)?;
    let action = string(b, "decision");
    match (string(&entry, "state"), action) {
        ("offered", "decline") => {
            entry["state"] = json!("declined");
        }
        ("offered", "take") | ("taken", "deliver") => {
            if lead(db, ns, crew)?["id"] != entry["lead"] {
                return Err(conflict("接收组负责人已变化 / Receiving lead changed"));
            }
            if action == "take" {
                entry["state"] = json!("taken");
                entry["taken"] = json!(now());
            } else {
                entry["state"] = json!("delivered");
            }
        }
        _ => return Err(conflict("交接状态已变化 / Handoff state changed")),
    }
    if action != "take" {
        let reply = text(b, "text", 6000)?;
        clear_text(&reply)?;
        entry["answer"] = json!(reply);
    }
    save(db, ns, KIND, entry)
}

/// 被拒后补充重发（NDS 30 refused）：原请求不动，补充说明和上次的拒绝理由记进 rounds，次数加一，重新交给对方负责人
fn resend(db: &Connection, ns: &str, room: &str, crew: &Value, b: &Value) -> ResultOf<Value> {
    let mut entry = get(db, ns, KIND, &id_of(b, "id")?)?;
    if entry["room"] != room || entry["crew"] != crew["id"] {
        return Err(denied());
    }
    ensure_version(b, &entry)?;
    if entry["state"] != "declined" {
        return Err(conflict("只有被拒的交接可以补充重发 / Only declined handoffs can be resent"));
    }
    let more = text(b, "text", 6000)?;
    clear_text(&more)?;
    let dest = get(db, ns, "crew", string(&entry, "to"))?;
    let recipient = lead(db, ns, &dest)?;
    let round = json!({"declined":entry["answer"],"supplement":more,"at":now()});
    if !entry["rounds"].is_array() {
        entry["rounds"] = json!([]);
    }
    entry["rounds"].as_array_mut().ok_or_else(missing)?.push(round);
    entry["tries"] = json!(entry["tries"].as_i64().unwrap_or(1) + 1);
    entry["lead"] = recipient["id"].clone();
    entry["leadName"] = recipient["name"].clone();
    entry["answer"] = Value::Null;
    entry["state"] = json!("offered");
    save(db, ns, KIND, entry)
}

pub(super) fn dispatch(db: &Connection, ns: &str, action: &str, b: &Value) -> ResultOf<Value> {
    let room = local_room(db, ns, b)?;
    let id = id_of(b, "crew")?;
    let g = get(db, ns, "crew", &id)?;
    match action {
        "room.timeline" => history(db, ns, &room, &id, b),
        "room.note" | "room.handoff" => record(db, ns, &room, &g, action == "room.handoff", b),
        "room.answer" => answer(db, ns, &room, &g, b),
        "room.resend" => resend(db, ns, &room, &g, b),
        _ => Err(bad("不支持的工作组操作 / Unsupported group action")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "room_alpha_1";
    const B: &str = "room_beta_02";
    const ME: &str = "room_lead_01";
    const NS: &str = "local";

    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE bot_desk(namespace TEXT, kind TEXT, id TEXT, rev INTEGER, updated INTEGER,body TEXT,PRIMARY KEY(namespace,kind,id));
        CREATE TABLE agent_sessions (id TEXT,project INTEGER,agent TEXT);
        CREATE TABLE agent_projects(id INTEGER,project_id INTEGER);
        CREATE TABLE agent_pi_sessions(session TEXT,namespace TEXT);
        CREATE TABLE work_projects(id INTEGER);
        INSERT INTO agent_sessions VALUES('here',1,'pi');
        INSERT INTO agent_projects VALUES(1,2);
        INSERT INTO work_projects VALUES(2);
        INSERT INTO agent_pi_sessions VALUES('here','local');").unwrap();
        save(
            &db,
            NS,
            "member",
            json!({"id":ME,"enabled":true,"name":"member"}),
        )
        .unwrap();
        for g in [A, B] {
            save(
                &db,
                NS,
                "crew",
                json!({"id":g,"lead":ME,"members":[ME],"name":g}),
            )
            .unwrap();
        }
        db
    }
    fn send() -> Value {
        json!({"id":"handoff_demo_id","room":"personal","crew":A,"crewRev":1,"to":B,"toRev":1,
            "text":"write a draft","summary":"a short one","material":"do not copy"})
    }

    #[test]
    fn only_recipient_answers_and_both_see_one_receipt() {
        let db = fixture();
        let req = send();
        let first = dispatch(&db, NS, "room.handoff", &req).unwrap();
        assert_eq!(first, dispatch(&db, NS, "room.handoff", &req).unwrap());
        assert!(first.get("material").is_none());
        let mut change =
            json!({"id":req["id"],"room":"personal","rev":1,"crew":A,"decision":"take"});
        assert!(dispatch(&db, NS, "room.answer", &change).is_err());
        change["crew"] = json!(B);
        let taken = dispatch(&db, NS, "room.answer", &change).unwrap();
        assert_eq!(taken["state"], "taken");
        assert!(dispatch(&db, NS, "room.answer", &change).is_err());
        change["rev"] = json!(2);
        change["decision"] = json!("deliver");
        assert!(dispatch(&db, NS, "room.answer", &change).is_err());
        change["text"] = json!("answer");
        let receipt = dispatch(&db, NS, "room.answer", &change).unwrap();
        assert_eq!(receipt["rev"], 3);
        for crew in [A, B] {
            let view = dispatch(
                &db,
                NS,
                "room.timeline",
                &json!({"room":"personal","crew":crew}),
            )
            .unwrap();
            assert_eq!(view["entries"], json!([receipt]));
        }
    }

    #[test]
    fn history_is_scoped_and_rechecks_project_access() {
        let db = fixture();
        let mut req = send();
        req["room"] = json!("project:2:here");
        let mut note = dispatch(&db, NS, "room.note", &req).unwrap();
        assert_eq!(note["state"], "note");
        assert!(note.get("to").is_none());
        assert!(dispatch(&db, "else", "room.timeline", &req).is_err());
        assert_eq!(
            dispatch(&db, NS, "room.timeline", &send()).unwrap()["entries"],
            json!([])
        );
        note["crew"] = json!(B);
        assert_eq!(
            dispatch(&db, NS, "room.timeline", &note).unwrap()["entries"],
            json!([])
        );
        db.execute("DELETE FROM agent_pi_sessions", []).unwrap();
        assert!(dispatch(&db, NS, "room.timeline", &req).is_err());
        assert!(dispatch(&db, NS, "room.note", &req).is_err());
    }

    #[test]
    fn changes_and_secrets_are_blocked_and_decline_needs_a_reason() {
        let db = fixture();
        for (k, v) in [
            ("toRev", json!(2)),
            ("crewRev", json!(0)),
            ("to", json!(A)),
            ("text", json!("password=hidden")),
        ] {
            let mut r = send();
            r[k] = v;
            assert!(dispatch(&db, NS, "room.handoff", &r).is_err());
        }
        let mut r = dispatch(&db, NS, "room.handoff", &send()).unwrap();
        r["crew"] = json!(B);
        r["decision"] = json!("decline");
        r["text"] = json!("");
        assert!(dispatch(&db, NS, "room.answer", &r).is_err());
        r["text"] = json!("missing source");
        let result = dispatch(&db, NS, "room.answer", &r).unwrap();
        assert_eq!(result["state"], "declined");
        assert_eq!(result["answer"], "missing source");
        // 发起组补充后重发：原请求保留、次数加一、上次拒收原因留在 rounds；接收组不能替发起组重发
        let mut again = json!({"id":result["id"],"room":"personal","crew":B,"rev":result["rev"],"text":"source attached"});
        assert!(dispatch(&db, NS, "room.resend", &again).is_err());
        again["crew"] = json!(A);
        let resent = dispatch(&db, NS, "room.resend", &again).unwrap();
        assert_eq!((resent["state"].as_str(), resent["tries"].as_i64(), resent["text"].as_str()), (Some("offered"), Some(2), Some("write a draft")));
        assert_eq!(resent["rounds"][0]["declined"], "missing source");
    }

    #[test]
    fn page_history_includes_only_direct_jobs_without_private_material() {
        let db = fixture();
        for n in 0..PAGE {
            let mut r = send();
            r["id"] = json!(format!("room_note_{n:05}"));
            dispatch(&db, NS, "room.note", &r).unwrap();
        }
        for crew in [A, B] {
            save(&db,NS,"job",json!({"id":crew,"room":"personal","probe":false,"created":1,"crew":crew,"goal":"ask","material":"excluded"})).unwrap();
        }
        let mut req = send();
        let latest = dispatch(&db, NS, "room.timeline", &req).unwrap();
        let rows = latest["entries"].as_array().unwrap();
        assert_eq!(rows.len(), PAGE);
        assert_eq!(
            rows.last().unwrap(),
            &json!({"job":A,"text":"ask","created":1})
        );
        req["before"] = latest["before"].clone();
        let earlier = dispatch(&db, NS, "room.timeline", &req).unwrap();
        assert_eq!(earlier["entries"][0]["id"], "room_note_00000");
        assert_eq!(earlier["entries"].as_array().unwrap().len(), 1);
        assert!(earlier["before"].is_null());
    }
}
