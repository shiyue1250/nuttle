//! A row is the coordinator's unit of consistency. Every dispatch reserves exactly one
//! operation while holding the database guard; completions merge by operation, not by view.
use super::*;
pub(super) fn branches(d: &Value) -> &[Value] {
    d["branches"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn attempts(x: &Value) -> &[Value] {
    x["attempts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn deps(x: &Value) -> impl Iterator<Item = usize> + '_ {
    x["needs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_u64().map(|n| n as usize))
}
fn last(x: &Value) -> Option<&Value> {
    attempts(x).last()
}
fn active(x: &Value) -> bool {
    matches!(
        string(x, "state"),
        "running"
            | "stopping"
            | "sending"
            | "sent"
            | "unconfirmed"
            | "remote_running"
            | "remote_review"
            | "stop_pending"
    )
}
fn member(db: &Connection, ns: &str, x: &Value, probe: bool) -> ResultOf<Value> {
    let m = get(db, ns, "member", string(x, "member"))?;
    if m["rev"] != x["profileRev"] || (!probe && m["enabled"] != true) {
        return Err(conflict(
            "成员状态已变化，请重新分配 / Member changed. Reassign this branch.",
        ));
    }
    Ok(m)
}
fn assign(db: &Connection, ns: &str, v: &Value, probe: bool, i: usize) -> ResultOf<Value> {
    let id = id_of(v, "member")?;
    let m = get(db, ns, "member", &id)?;
    if m["enabled"] != true && !probe {
        return Err(denied());
    }
    let peer = optional(v, "peer", 160)?;
    if !peer.is_empty() {
        if probe || !peers::paired(db, &peer) {
            return Err(denied());
        }
    }
    let mut needs = BTreeSet::new();
    if let Some(list) = v["needs"].as_array() {
        for n in list {
            let index = n
                .as_u64()
                .filter(|n| *n < i as u64)
                .ok_or_else(|| bad("无效的前置步骤 / Invalid dependency"))?;
            needs.insert(index);
        }
    }
    let work = text(v, "work", 4000)?;
    let output = text(v, "output", 2000)?;
    let material = optional(v, "material", 24000)?;
    clear_text(&format!("{work}\n{output}\n{material}"))?;
    let share = v["shareMaterial"] == true;
    local_only(&peer, &material, !needs.is_empty(), share)?;
    Ok(
        json!({"member":id,"name":m["name"],"role":m["role"],"model":m["model"],
        "skill":m["skillName"],"profileRev":m["rev"],"work":work,"output":output,
        "material":material,"needs":needs,"peer":peer,"shareMaterial":share,"state":"queued","attempts":[],"history":[]}),
    )
}
/// 本步资料默认仅限本机（NDS 29 dispatch）：带了材料或上游交付的分工，要人明确允许才能派到配对设备
fn local_only(peer: &str, material: &str, upstream: bool, share: bool) -> ResultOf<()> {
    if !peer.is_empty() && (!material.trim().is_empty() || upstream) && !share {
        return Err(conflict("本步资料仅限本机，允许交给该设备后再派 / This step's material stays on this device unless you allow sharing it"));
    }
    Ok(())
}
fn event(d: &mut Value, index: usize, kind: &str, note: &str) {
    let branch = &d["branches"][index];
    let rec = json!({"at":now(),"index":index,"type":kind,"note":note,"name":branch["name"],"peer":branch["peer"],"op":last(branch).map(|a|&a["op"]),"to":branch["offer"]["name"]});
    if let Some(events) = d["events"].as_array_mut() {
        events.push(rec)
    }
}
fn refreshed(mut d: Value) -> Value {
    let rows = branches(&d);
    let ended = rows
        .iter()
        .all(|x| matches!(string(x, "state"), "accepted" | "stopped" | "declined"));
    let state = if rows.iter().all(|x| x["state"] == "accepted") {
        "accepted"
    } else if ended {
        "ended"
    } else if d["paused"] == true {
        "paused"
    } else if rows.iter().any(|x| {
        matches!(
            string(x, "state"),
            "unknown" | "unconfirmed" | "decision" | "offered"
        )
    }) {
        "attention"
    } else if rows.iter().any(|x| x["state"] == "review") {
        "review"
    } else if rows.iter().any(active) {
        "running"
    } else if now() >= d["deadline"].as_i64().unwrap_or(0) {
        "expired"
    } else {
        "queued"
    };
    d["state"] = json!(state);
    if ended && d["ended"].is_null() {
        d["ended"] = json!(now())
    }
    if !ended {
        d["ended"] = Value::Null
    }
    d
}
pub(super) fn write(db: &Connection, ns: &str, d: Value) -> ResultOf<Value> {
    save(db, ns, "job", refreshed(d))
}
fn create(db: &Connection, ns: &str, b: &Value) -> ResultOf<Value> {
    let room = local_room(db, ns, b)?;
    let id = id_of(b, "id")?;
    let probe = b["probe"] == true;
    let key = fingerprint(b);
    if let Some(existing) = read(db, ns, "job", &id)? {
        if existing["request"] == key {
            return Ok(existing);
        }
        return Err(conflict("同一编号的任务已存在 / Job already exists"));
    }
    let title = text(b, "title", 400)?;
    let goal = text(b, "goal", 6000)?;
    let criteria = text(b, "criteria", 2000)?;
    clear_text(&format!("{title}\n{goal}\n{criteria}"))?;
    let tasks = b["branches"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 12)
        .ok_or_else(|| bad("请选择 1–12 个分支 / Select 1–12 branches"))?;
    let rows = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| assign(db, ns, t, probe, i))
        .collect::<ResultOf<Vec<_>>>()?;
    let independent = b["independent"] == true;
    if independent {
        let ids: HashSet<_> = rows
            .iter()
            .filter(|x| deps(x).next().is_none())
            .map(|x| string(x, "member"))
            .collect();
        if ids.len() < 2 || ids.len() != rows.iter().filter(|x| deps(x).next().is_none()).count() {
            return Err(bad(
                "独立初判需至少两位不同成员 / Initial opinions need distinct members",
            ));
        }
    }
    if probe && (rows.len() != 1 || !string(&rows[0], "material").is_empty()) {
        return Err(denied());
    }
    let limit = number(b, "limit", 1, 100)?;
    let parallel = number(b, "parallel", 1, 6)?;
    let minutes = number(b, "minutes", 1, 10080)?;
    let cap = number(b, "tokens", 0, 100_000_000)?;
    let team = optional(b, "crew", 96)?;
    if !team.is_empty() {
        let crew = get(db, ns, "crew", &team)?;
        if let Some(rev) = b.get("crewRev") {
            rooms::current(&crew, rev)?;
        }
        if rows.iter().any(|x| {
            !crew["members"]
                .as_array()
                .is_some_and(|m| m.contains(&x["member"]))
        }) {
            return Err(denied());
        }
    }
    let at = now();
    // 短编号 C-n（NDS 30 transfer）：同一会话同一组里递增；两个组各数各的，同号靠组名区分
    let short: i64 = db.query_row(
        "SELECT COALESCE(MAX(json_extract(body,'$.short')),0)+1 FROM bot_desk WHERE namespace=?1 AND kind='job' AND json_extract(body,'$.room')=?2 AND COALESCE(json_extract(body,'$.crew'),'')=?3",
        params![ns, room, team], |r| r.get(0))?;
    let d = json!({"id":id,"request":key,"title":title,"room":room,"goal":goal,"criteria":criteria,"short":short,
        "crew":team,"branches":rows,"probe":probe,"independent":independent,"created":at,"deadline":at+minutes*60,
        "limit":limit,"parallel":parallel,"tokens":cap,"events":[]});
    write(db, ns, d)
}
pub(super) fn load(db: &Connection, ns: &str, b: &Value) -> ResultOf<Value> {
    let mut d = get(db, ns, "job", &id_of(b, "id")?)?;
    if d["room"] != local_room(db, ns, b)? {
        return Err(denied());
    }
    let mut changed = false;
    for x in d["branches"].as_array_mut().ok_or_else(missing)? {
        let state = string(x, "state");
        if matches!(state, "running" | "stopping" | "sending")
            && x["boot"] != inference::process_id()
        {
            let next = if state == "sending" {
                "unconfirmed"
            } else {
                "unknown"
            };
            x["state"] = json!(next);
            if let Some(a) = x["attempts"].as_array_mut().and_then(|v| v.last_mut()) {
                a["state"] = json!(next)
            }
            changed = true;
        }
    }
    if changed {
        write(db, ns, d)
    } else {
        Ok(refreshed(d))
    }
}
pub(super) fn summaries(db: &Connection, ns: &str, scope: Option<&str>) -> ResultOf<Vec<Value>> {
    // Return just the cards. Keeping full prompts out of history avoids re-exposing
    // project materials in the personal view.
    let mut sql="SELECT id,rev,updated,json_extract(body,'$.room'),json_extract(body,'$.title'),json_extract(body,'$.state'),json_extract(body,'$.probe'),json_extract(body,'$.deadline'),json_array_length(body,'$.branches'),(SELECT count(*) FROM json_each(bot_desk.body,'$.branches') WHERE json_extract(value,'$.state')='accepted'),
        json_extract(body,'$.crew'),(SELECT json_group_array(json_object('name',json_extract(value,'$.name'),
        'member',json_extract(value,'$.member'),'profileRev',json_extract(value,'$.profileRev'),'peer',json_extract(value,'$.peer'),
        'state',json_extract(value,'$.state'),
        'summary', CASE WHEN ?2 IS NOT NULL AND json_extract(value,'$.state') IN ('review','accepted')
            THEN substr(json_extract(value,'$.answers[#-1].text'),1,135) END,
        'toCrew',COALESCE(json_extract(value,'$.offer.toCrew'),json_extract(value,'$.toCrew'))))
        FROM json_each(bot_desk.body,'$.branches')),json_extract(body,'$.short') FROM bot_desk WHERE namespace=?1 AND kind='job' AND (?2 IS NULL OR json_extract(body,'$.room')=?2)".to_owned();
    if scope.is_none() {
        sql.push_str(" AND json_extract(body,'$.state') NOT IN ('accepted','ended')")
    }
    sql.push_str(" ORDER BY updated DESC,rowid DESC");
    let mut stmt = db.prepare(&sql)?;
    let rows=stmt.query_map(params![ns,scope],|r|{
        let state:String=r.get(5)?;
        let until:i64=r.get(7)?;
        let people:Vec<Value>=serde_json::from_str(&r.get::<_,String>(11)?).unwrap_or_default();
        let groups:Vec<_>=people.iter().filter_map(|p|p["toCrew"].as_str()).collect();
        Ok(json!({"id":r.get::<_,String>(0)?,"rev":r.get::<_,i64>(1)?,"updated":r.get::<_,i64>(2)?,
            "room":r.get::<_,String>(3)?,"title":r.get::<_,String>(4)?,"state":if state=="queued"&&now()>=until{"expired"}else{state.as_str()},
            "crew":r.get::<_,Option<String>>(10)?,"groups":groups,"participants":people,
            "probe":r.get::<_,bool>(6)?,"deadline":until,"total":r.get::<_,i64>(8)?,"accepted":r.get::<_,i64>(9)?,"short":r.get::<_,Option<i64>>(12)?}))
    })?;
    let mut visible = vec![];
    for row in rows {
        let card = row?;
        if scope.is_some() || room_allowed(db, ns, string(&card, "room"))? {
            visible.push(card)
        }
    }
    Ok(visible)
}
pub(super) fn index(d: &Value, b: &Value) -> ResultOf<usize> {
    b["index"]
        .as_u64()
        .filter(|i| *i < branches(d).len() as u64)
        .map(|n| n as usize)
        .ok_or_else(missing)
}
fn budget(d: &Value) -> ResultOf<()> {
    if d["paused"] == true {
        return Err(conflict("后续执行已暂停 / Future runs paused"));
    }
    let rows = branches(d);
    let calls = rows.iter().flat_map(attempts).count();
    if now() >= d["deadline"].as_i64().unwrap_or(0)
        || calls as i64 >= d["limit"].as_i64().unwrap_or(0)
    {
        return Err(conflict(
            "已达时限或次数上限 / Time or approval limit reached",
        ));
    }
    if rows.iter().filter(|x| active(x)).count() as i64 >= d["parallel"].as_i64().unwrap_or(1) {
        return Err(conflict("请等待其他分支交回 / Parallel limit reached"));
    }
    let cap = d["tokens"].as_u64().unwrap_or(0);
    if cap > 0 {
        let mut used = 0_u64;
        let mut incomplete = false;
        for a in rows.iter().flat_map(attempts) {
            for key in ["input", "output", "cacheRead", "cacheWrite"] {
                match a["usage"][key].as_u64() {
                    Some(value) => used = used.saturating_add(value),
                    None => incomplete = true,
                }
            }
        }
        if used >= cap {
            return Err(conflict("已达用量阈值 / Recorded token threshold reached"));
        }
        if incomplete {
            return Err(conflict("用量未核对，暂停新增调用 / Waiting for usage"));
        }
    }
    Ok(())
}
#[cfg(test)]
mod usage_tests {
    use super::*;

    fn job(cap: u64, attempts: Value) -> Value {
        json!({"tokens":cap,"limit":10,"parallel":2,"deadline":now()+3600,
               "branches":[{"attempts":attempts}]})
    }

    #[test]
    fn counts_cache_and_retries_before_approval() {
        let first = json!({"usage":{"input":35,"output":17,"cacheRead":111,"cacheWrite":0}});
        let retry = json!({"usage":{"input":2,"output":3,"cacheRead":0,"cacheWrite":12}});
        assert!(budget(&job(1, json!([]))).is_ok());
        assert!(budget(&job(164, json!([first]))).is_ok());
        for cap in [100, 163] {
            let error = budget(&job(cap, json!([first]))).unwrap_err();
            assert_eq!(error.0, StatusCode::CONFLICT);
            assert!(error.1.contains("threshold reached"));
        }
        assert!(budget(&job(180, json!([first, retry]))).is_err());
        assert!(budget(&job(181, json!([first, retry]))).is_ok());
    }

    #[test]
    fn limited_jobs_wait_for_complete_usage() {
        for usage in [
            Value::Null,
            json!({"input":1,"output":1}),
            json!({"input":0,"output":1,"cacheRead":null,"cacheWrite":0}),
            json!({"input":1,"output":1,"cacheRead":0,"cacheWrite":-1}),
        ] {
            let attempts = json!([{"usage":usage}]);
            let error = budget(&job(20, attempts.clone())).unwrap_err();
            assert_eq!(error.0, StatusCode::CONFLICT);
            assert!(error.1.contains("Waiting for usage"));
            assert!(budget(&job(0, attempts)).is_ok());
        }
        let zero = json!({"usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0}});
        assert!(budget(&job(1, json!([zero]))).is_ok());
    }
}

fn answer(x: &Value) -> ResultOf<&str> {
    x["answers"]
        .as_array()
        .and_then(|v| v.last())
        .and_then(|a| a["text"].as_str())
        .ok_or_else(|| bad("缺少交付 / Missing answer"))
}
fn initial_complete(d: &Value) -> bool {
    branches(d)
        .iter()
        .filter(|x| deps(x).next().is_none())
        .all(|x| x["answers"].as_array().is_some_and(|a| !a.is_empty()) || x["state"] == "stopped")
}
pub(super) fn prepare(app: &Shared, ns: &str, d: &Value, i: usize, b: &Value) -> ResultOf<Value> {
    let rows = branches(d);
    let x = &rows[i];
    budget(d)?;
    let verb = string(b, "verb");
    let clarification = matches!(verb, "follow" | "consult" | "review");
    if !(if clarification {
        x["state"] == "review"
    } else {
        verb == "submit" && matches!(string(x, "state"), "queued" | "returned" | "stale")
    }) {
        return Err(conflict("当前步骤不可执行 / Branch is not ready"));
    }
    if d["probe"] == true && clarification {
        return Err(denied());
    }
    if d["independent"] == true && clarification && !initial_complete(d) {
        return Err(conflict("请等独立初判全部交回 / Wait for initial opinions"));
    }
    let member = member(&app.db(), ns, x, d["probe"] == true)?;
    let remote = !string(x, "peer").is_empty();
    let mut parts = vec![
        if remote {
            string(x, "name").to_owned()
        } else {
            inference::role(app, &member)?
        },
        format!(
            "Goal / 目标\n{}\n\nAcceptance / 验收\n{}",
            string(d, "goal"),
            string(d, "criteria")
        ),
        format!(
            "Assignment / 分工\n{}\n\nDeliver / 交付\n{}",
            string(x, "work"),
            string(x, "output")
        ),
    ];
    if !string(x, "material").is_empty() {
        parts.push(format!("Material / 材料\n{}", string(x, "material")))
    }
    let mut inputs = vec![];
    for n in deps(x) {
        if rows[n]["state"] != "accepted" {
            return Err(conflict("前置交付未验收 / Waiting for upstream approval"));
        }
        parts.push(format!(
            "Approved input / 已验收资料 · {}\n{}",
            string(&rows[n], "name"),
            answer(&rows[n])?
        ));
        inputs.push(rows[n]["acceptedOp"].clone());
    }
    if let Ok(prev) = answer(x) {
        parts.push(format!("Previous answer / 上次答复\n{prev}"));
    }
    if !string(x, "note").is_empty() {
        parts.push(format!("Decision / 决定\n{}", string(x, "note")))
    }
    let mut reference = Value::Null;
    if matches!(verb, "consult" | "review") {
        let n = number(b, "source", 0, (rows.len() - 1) as i64)? as usize;
        let other = &rows[n];
        if i == n
            || other["member"] == x["member"]
            || !matches!(string(other, "state"), "review" | "accepted")
        {
            return Err(denied());
        }
        let opinion = answer(other)?;
        parts.push(format!(
            "{} · {}\n{opinion}",
            if verb == "consult" {
                "Question from / 咨询方"
            } else {
                "For review / 待复核"
            },
            string(other, "name")
        ));
        reference = json!({"index":n,"op":other["answers"].as_array().and_then(|v|v.last()).map(|a|a["op"].clone())});
    }
    let query = if clarification {
        text(b, "question", 3000)?
    } else {
        String::new()
    };
    if clarification {
        parts.push(query.clone())
    }
    let prompt = parts.join("\n\n");
    if remote && prompt.len() > 40000 {
        return Err(bad("跨设备文本超过限制 / Remote text too long"));
    }
    if !remote {
        inference::config(&app.db(), string(x, "model"))?;
    }
    inference::preview(
        json!({"job":d["id"],"room":d["room"],"rev":d["rev"],"index":i,"deadline":d["deadline"],
        "member":x["member"],"name":x["name"],"profileRev":x["profileRev"],"peer":x["peer"],"model":if remote{Value::Null}else{x["model"].clone()},
        "route":if remote{b["route"].clone()}else{Value::Null},"channel":if remote{b["channel"].clone()}else{Value::Null},"text":prompt,"verb":verb,"inputs":inputs,"source":reference,"question":query}),
    )
}
fn approval_scope(b: &Value) -> String {
    fingerprint(&json!([
        b["id"],
        b["room"],
        b["index"],
        b["verb"],
        b["op"],
        b["rev"],
        b["approval"],
        b["source"],
        b["question"],
        b["route"],
        b["channel"]
    ]))
}
pub(super) fn reserve(
    app: &Shared,
    ns: &str,
    mut d: Value,
    i: usize,
    b: &Value,
    preview: &Value,
    remote: bool,
) -> ResultOf<Value> {
    inference::approve(b, preview)?;
    let op = id_of(b, "op")?;
    let db = app.db();
    let stored = load(&db, ns, b)?;
    ensure_version(&d, &stored)?;
    member(&db, ns, &branches(&d)[i], d["probe"] == true)?;
    let state = if remote { "sending" } else { "running" };
    let branch = &mut d["branches"][i];
    let attempt = json!({"op":op,"at":now(),"state":state,"prompt":preview["text"],"approval":preview["approval"],"request":approval_scope(b),
        "member":branch["member"],"name":branch["name"],"target":branch["peer"],"channel":preview["channel"],"route":preview["route"],"model":preview["model"],
        "source":preview["source"],"question":preview["question"],"verb":preview["verb"],"inputs":preview["inputs"]});
    branch["attempts"]
        .as_array_mut()
        .ok_or_else(missing)?
        .push(attempt);
    branch["boot"] = json!(inference::process_id());
    branch["state"] = json!(state);
    branch["note"] = Value::Null;
    branch["waiting"] = Value::Null;
    event(&mut d, i, state, "");
    write(&db, ns, d)
}
pub(super) fn replay(d: &Value, b: &Value) -> ResultOf<bool> {
    let op = id_of(b, "op")?;
    if let Some(a) = branches(d)
        .iter()
        .flat_map(attempts)
        .find(|a| a["op"] == op)
    {
        if b["approved"] != true
            || a["approval"] != b["approval"]
            || a["request"] != approval_scope(b)
        {
            return Err(conflict("编号已用于另一项批准 / Operation conflict"));
        }
        return Ok(true);
    }
    Ok(false)
}
pub(super) fn running(db: &Connection, ns: &str, d: &Value, op: &str) -> bool {
    d["deadline"].as_i64().unwrap_or_default() > now()
        && branches(d).iter().any(|x| {
            x["state"] == "running"
                && last(x).is_some_and(|a| a["op"] == op)
                && member(db, ns, x, d["probe"] == true).is_ok()
        })
}
pub(super) fn settle(d: &mut Value, i: usize, result: Value) -> ResultOf<()> {
    let x = &mut d["branches"][i];
    let was_stopping = x["state"] == "stopping";
    let state = if was_stopping {
        "stopped"
    } else {
        string(&result, "state")
    };
    let a = x["attempts"]
        .as_array_mut()
        .and_then(|a| a.last_mut())
        .ok_or_else(missing)?;
    for k in [
        "usage", "text", "evidence", "missing", "question", "reason", "provider", "raw", "worker",
        "model", "returned",
    ] {
        if !result[k].is_null() {
            a[if k == "question" { "decision" } else { k }] = result[k].clone()
        }
    }
    a["ended"] = json!(now());
    a["state"] = json!(state);
    let a = a.clone();
    if state == "review" {
        if !x["answers"].is_array() {
            x["answers"] = json!([])
        }
        let answer = json!({"op":a["op"],"name":a["name"],"text":a["text"],"at":a["ended"]});
        x["answers"]
            .as_array_mut()
            .ok_or_else(missing)?
            .push(answer);
        x["latest"] = a["op"].clone();
    }
    x["state"] = json!(state);
    event(d, i, state, "");
    Ok(())
}
pub(super) fn finish(db: &Connection, ns: &str, id: &str, op: &str, result: Value) -> ResultOf<()> {
    let mut d = get(db, ns, "job", id)?;
    let i = branches(&d)
        .iter()
        .position(|x| {
            matches!(string(x, "state"), "running" | "stopping")
                && last(x).is_some_and(|a| a["op"] == op)
        })
        .ok_or_else(missing)?;
    if !running(db, ns, &d, op) {
        d["branches"][i]["state"] = json!("stopping")
    }
    settle(&mut d, i, result)?;
    write(db, ns, d)?;
    Ok(())
}
fn descendants(d: &Value, i: usize) -> Vec<usize> {
    let mut dirty = vec![i];
    for (n, x) in branches(d).iter().enumerate().skip(i + 1) {
        if deps(x).any(|dep| dirty.contains(&dep)) {
            dirty.push(n)
        }
    }
    dirty
}
fn invalidate(d: &mut Value, i: usize) -> ResultOf<()> {
    for n in descendants(d, i).into_iter().skip(1) {
        let x = &mut d["branches"][n];
        if active(x) || x["state"] == "unknown" {
            return Err(conflict(
                "请先暂停或核对下游步骤 / Resolve downstream requests first",
            ));
        }
        if !matches!(string(x, "state"), "queued" | "stopped" | "declined") {
            x["state"] = json!("stale");
            x["acceptedOp"] = Value::Null;
            event(d, n, "stale", "")
        }
    }
    Ok(())
}
fn draft_preview(db: &Connection, source: &str, piece: i64) -> ResultOf<Value> {
    let mut draft = db.query_row(
        "SELECT title,body,refs,status,kind,project_id,updated,
             (SELECT MAX(version) FROM piece_versions WHERE piece_id=pieces.id)
         FROM pieces WHERE id=?1 AND source=?2",params![piece,source],|r|{
            Ok(json!({"id":piece,"title":r.get::<_,String>(0)?,"body":r.get::<_,String>(1)?,
                "refs":r.get::<_,String>(2)?,"status":r.get::<_,String>(3)?,"kind":r.get::<_,String>(4)?,
                "project":r.get::<_,Option<i64>>(5)?,"updated":r.get::<_,i64>(6)?,
                "version":r.get::<_,Option<i64>>(7)?}))
        }).optional()?.ok_or_else(missing)?;
    clear_text(string(&draft, "title"))?;
    clear_text(string(&draft, "body"))?;
    let approval = fingerprint(&json!([source, draft]));
    let refs: Value = serde_json::from_str(string(&draft, "refs")).map_err(store_error)?;
    draft["refs"] = json!(refs.as_array().map_or(0, Vec::len));
    draft["approval"] = json!(approval);
    Ok(draft)
}

fn output(db: &Connection, ns: &str, mut d: Value, i: usize, b: &Value) -> ResultOf<Value> {
    let cmd = string(b, "action");
    let op = id_of(b, "op")?;
    let (attempt, receipt) = attempts(&branches(&d)[i])
        .iter()
        .enumerate()
        .find(|(_, a)| a["op"] == op && a["state"] == "review")
        .ok_or_else(missing)?;
    let source = format!("desk:{}", fingerprint(&json!([ns, d["id"], i, op])));
    let tx = db.unchecked_transaction()?;
    let found = tx
        .query_row("SELECT id FROM pieces WHERE source=?1", [&source], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?;
    let draft = if cmd == "output.save" {
        None
    } else {
        let id = found.ok_or_else(missing)?;
        if receipt["piece"] != id || b["piece"] != id {
            return Err(denied());
        }
        let preview = draft_preview(&tx, &source, id)?;
        if cmd == "output.preview" {
            return Ok(preview);
        }
        inference::approve(b, &preview)?;
        Some(preview)
    };
    if b["approved"] != true {
        return Err(denied());
    }
    let body = text(receipt, "text", 200_000)?;
    if b["text"] != body {
        return Err(conflict("交付版本不一致 / Delivery changed"));
    }
    let input = if let Some(cp) = draft {
        let project = number(b, "project", 1, i64::MAX)?;
        if cp["project"]
            .as_i64()
            .is_some_and(|id| id > 0 && id != project)
        {
            return Err(conflict(
                "已关联到其他项目，请在成品中调整 / Already linked to another project",
            ));
        }
        let name = tx
            .query_row(
                "SELECT name FROM work_projects WHERE id=?1",
                [project],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if name.is_none() || b["projectName"].as_str() != name.as_deref() {
            return Err(conflict(
                "项目已变化，请重新核对 / Project changed. Review again.",
            ));
        }
        Some(json!({"id":cp["id"],"project_id":project}))
    } else if found.is_none() {
        let title = text(b, "title", 300)?;
        clear_text(&title)?;
        Some(json!({"title":title,"body":body,"source":source,"kind":"article"}))
    } else {
        None
    };
    let piece = if let Some(update) = input {
        crate::pieces::save_in(&tx, &update, "human").map_err(|err| bad(&err))?
    } else {
        found.ok_or_else(missing)?
    };
    let a = &mut d["branches"][i]["attempts"][attempt];
    a["piece"] = json!(piece);
    if cmd == "output.link" {
        a["project"] = b["project"].clone();
    }
    event(&mut d, i, cmd, "");
    let doc = write(&tx, ns, d)?;
    tx.commit()?;
    Ok(doc)
}

fn update(db: &Connection, ns: &str, mut d: Value, i: usize, b: &Value) -> ResultOf<Value> {
    let cmd = string(b, "action");
    let branch = d["branches"][i].clone();
    let state = string(&branch, "state");
    let value = optional(b, "note", 3000)?;
    let note = value.as_str();
    clear_text(note)?;
    if matches!(
        cmd,
        "return" | "decision" | "resolve" | "decline" | "offer" | "closeUnknown" | "append"
    ) && note.is_empty()
    {
        return Err(bad("请填写原因或要求 / Enter the reason or requirement"));
    }
    if d["probe"] == true && !matches!(cmd, "accept" | "return" | "stop" | "closeUnknown") {
        return Err(denied());
    }
    match cmd {
        "pause" if d["paused"] != true && d["ended"].is_null() => {
            d["paused"] = json!(true);
        }
        "resume" if d["paused"] == true => {
            d["paused"] = json!(false);
        }
        "limits" if b["confirmed"] == true && d["ended"].is_null() => {
            let limit = number(b, "limit", 1, 100)?;
            if limit < branches(&d).iter().flat_map(attempts).count() as i64 {
                return Err(bad("次数小于已批准数量 / Below approvals already used"));
            }
            d["limit"] = json!(limit);
            d["tokens"] = json!(number(b, "tokens", 0, 100_000_000)?);
            d["parallel"] = json!(number(b, "parallel", 1, 6)?);
            d["deadline"] = json!(now() + number(b, "minutes", 1, 10080)? * 60);
        }
        "reassign"
            if matches!(state, "queued" | "returned" | "stale") && b["confirmed"] == true =>
        {
            let updated = get(db, ns, "member", string(&branch, "member"))?;
            if updated["enabled"] != true || b["profileRev"] != updated["rev"] {
                return Err(denied());
            }
            let x = &mut d["branches"][i];
            for k in ["name", "role", "model"] {
                x[k] = updated[k].clone()
            }
            x["skill"] = updated["skillName"].clone();
            x["profileRev"] = updated["rev"].clone();
        }
        // 繁忙 / 额度不足（NDS 29 busy / budget）：请求留在队里、记下在等什么；恢复后由人重新核对批准，不自动开跑
        "wait" if matches!(state, "queued" | "returned" | "stale") => {
            d["branches"][i]["waiting"] = json!({"reason":note,"at":now()});
        }
        "retarget" if matches!(state, "queued" | "stale" | "returned") => {
            let peer = optional(b, "peer", 160)?;
            if !peer.is_empty() && !peers::paired(db, &peer) {
                return Err(denied());
            }
            let share = b["shareMaterial"] == true;
            local_only(&peer, string(&branch, "material"), deps(&branch).next().is_some(), share)?;
            d["branches"][i]["peer"] = json!(peer);
            d["branches"][i]["shareMaterial"] = json!(share);
        }
        "output.preview" | "output.save" | "output.link" => return output(db, ns, d, i, b),
        "accept" if state == "review" => {
            let a = last(&branch).ok_or_else(missing)?;
            if a["op"] != b["op"]
                || a["state"] != "review"
                || a["text"].as_str().is_none_or(|t| t.is_empty())
            {
                return Err(conflict("请先核对交付版本 / Check the delivered version"));
            }
            let x = &mut d["branches"][i];
            x["state"] = json!("accepted");
            x["acceptedOp"] = a["op"].clone();
            x["history"].as_array_mut().ok_or_else(missing)?.push(
                json!({"op":a["op"],"verdict":"accept","at":now(),"reviewer":ns,"note":note}),
            );
        }
        "return" | "append" if matches!(state, "review" | "accepted") => {
            if branch["latest"] != b["op"] {
                return Err(conflict("交付版本已改变 / Delivery has changed"));
            }
            invalidate(&mut d, i)?;
            let x = &mut d["branches"][i];
            x["state"] = json!("returned");
            x["note"] = json!(note);
            x["acceptedOp"] = Value::Null;
            x["history"].as_array_mut().ok_or_else(missing)?.push(
                json!({"op":branch["latest"],"verdict":cmd,"at":now(),"reviewer":ns,"note":note}),
            );
        }
        "decision" if matches!(state, "queued" | "review" | "returned") => {
            d["branches"][i]["state"] = json!("decision");
            d["branches"][i]["decision"] = json!(note);
        }
        "resolve" if state == "decision" => {
            d["branches"][i]["state"] = json!("returned");
            d["branches"][i]["note"] = json!(note);
        }
        // 门槛未达（NDS 28 limited）：这一步作为研究结果验收，依赖它的后续步骤全部停下、不再开跑
        "research" if state == "review" => {
            let a = last(&branch).ok_or_else(missing)?;
            if a["op"] != b["op"] || a["text"].as_str().is_none_or(|t| t.is_empty()) {
                return Err(conflict("请先核对交付版本 / Check the delivered version"));
            }
            let below = descendants(&d, i).into_iter().skip(1).collect::<Vec<_>>();
            if below.iter().any(|n| {
                let x = &branches(&d)[*n];
                active(x) || x["state"] == "unknown" || x["state"] == "accepted"
            }) {
                return Err(conflict("请先核对下游、远端与未确认的操作 / Check downstream and remote operations first"));
            }
            let x = &mut d["branches"][i];
            x["state"] = json!("accepted");
            x["acceptedOp"] = a["op"].clone();
            x["limited"] = json!(true);
            x["history"].as_array_mut().ok_or_else(missing)?.push(
                json!({"op":a["op"],"verdict":"research","at":now(),"reviewer":ns,"note":note}),
            );
            for n in below {
                d["branches"][n]["state"] = json!("stopped");
                d["branches"][n]["note"] = json!("前置未达门槛，已停止 / Stopped: upstream threshold not met");
                event(&mut d, n, "stopped", "");
            }
        }
        "stop" if !matches!(state, "accepted" | "stopped" | "unknown" | "declined") => {
            let list = descendants(&d, i);
            if list.iter().any(|n| {
                let x = &branches(&d)[*n];
                (!string(x, "peer").is_empty() && active(x))
                    || x["state"] == "unknown"
                    || x["state"] == "accepted"
            }) {
                return Err(conflict("请先核对下游、远端与未确认的操作 / Check downstream and remote operations first"));
            }
            for n in list {
                let x = &mut d["branches"][n];
                if x["state"] == "stopped" {
                    continue;
                }
                x["state"] = if active(x) {
                    json!("stopping")
                } else {
                    json!("stopped")
                };
                event(&mut d, n, "stop", note);
            }
            return write(db, ns, d);
        }
        "closeUnknown" if state == "unknown" && b["confirmed"] == true => {
            d["branches"][i]["state"] = json!("stopped");
        }
        "offer" if matches!(state, "queued" | "returned" | "stale" | "review") => {
            let mut candidate = assign(db, ns, b, false, i)?;
            let group = optional(b, "toCrew", 96)?;
            if !group.is_empty() {
                let crew = get(db, ns, "crew", &group)?;
                if !crew["members"]
                    .as_array()
                    .is_some_and(|list| list.contains(&candidate["member"]))
                {
                    return Err(denied());
                }
                candidate["toCrew"] = json!(group);
                candidate["crewName"] = crew["name"].clone();
            }
            let recipient = &candidate["member"];
            if branch["member"] == *recipient
                || branch["transfers"]
                    .as_array()
                    .is_some_and(|v| v.contains(recipient))
            {
                return Err(conflict("请勿循环转派 / Circular transfer"));
            }
            if d["independent"] == true && !initial_complete(&d) {
                return Err(conflict("请先收齐初判 / Collect initial opinions first"));
            }
            let x = &mut d["branches"][i];
            x["offer"] = candidate;
            x["beforeOffer"] = json!(state);
            x["state"] = json!("offered");
            x["reason"] = json!(note);
        }
        "decline" if state == "offered" => {
            let x = &mut d["branches"][i];
            x["offer"] = Value::Null;
            x["state"] = branch["beforeOffer"].clone();
        }
        "take" if state == "offered" => {
            let mut next = branch["offer"].clone();
            member(db, ns, &next, false)?;
            if let Some(group) = next["toCrew"].as_str() {
                let crew = get(db, ns, "crew", group)?;
                if !crew["members"]
                    .as_array()
                    .is_some_and(|list| list.contains(&next["member"]))
                {
                    return Err(denied());
                }
            }
            let mut past = branch["transfers"].as_array().cloned().unwrap_or_default();
            past.push(branch["member"].clone());
            next["transfers"] = json!(past);
            // Keep the ledger at the coordinator. No previous answer or unselected
            // material is injected into the receiving member's prompt.
            for k in ["history", "attempts"] {
                next[k] = branch[k].clone()
            }
            d["branches"][i] = next;
        }
        _ => {
            return Err(conflict(
                "当前状态不允许此操作 / Action unavailable in this state",
            ))
        }
    }
    event(&mut d, i, cmd, note);
    write(db, ns, d)
}
pub(super) fn dispatch(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let ns = &s.namespace;
    if action == "job.create" {
        return create(&app.db(), ns, b);
    }
    // 成品反查原委托：成品来源只存了指纹，按交回记录里的成品编号在本身份的委托里找；会话已不可见时只回编号不回内容
    if action == "job.by_piece" {
        let piece = b["piece"].as_i64().filter(|n| *n > 0).ok_or_else(|| bad("缺少成品编号 / Missing piece"))?;
        for d in all(&app.db(), ns, "job")? {
            for (i, x) in branches(&d).iter().enumerate() {
                if attempts(x).iter().any(|a| a["piece"] == piece) {
                    return Ok(json!({"id":d["id"],"room":d["room"],"index":i,"title":d["title"]}));
                }
            }
        }
        return Err(missing());
    }
    if !matches!(action, "job" | "run" | "preview") {
        let db = app.db();
        let d = load(&db, ns, b)?;
        ensure_version(b, &d)?;
        let i = index(&d, b)?;
        return update(&db, ns, d, i, b);
    }
    let d = load(&app.db(), ns, b)?;
    if action == "job" {
        return Ok(d);
    }
    if action == "run" && replay(&d, b)? {
        return Ok(d);
    }
    ensure_version(b, &d)?;
    let i = index(&d, b)?;
    let preview = prepare(app, ns, &d, i, b)?;
    if action == "preview" {
        return Ok(preview);
    }
    if !string(&preview, "peer").is_empty() {
        return Err(denied());
    }
    let cfg = inference::config(&app.db(), string(&preview, "model"))?;
    let doc = reserve(app, ns, d, i, b, &preview, false)?;
    inference::launch(
        app,
        s,
        "job",
        string(&doc, "id").into(),
        string(b, "op").into(),
        cfg,
        string(&preview, "text").to_owned(),
        doc["deadline"].as_i64().unwrap_or(0),
    );
    Ok(doc)
}
