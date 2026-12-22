//! Only reached through the authenticated device channel. A device read grant
//! cannot create a work policy. No tool call, file or conversation is forwarded.
use super::*;

fn channel(db: &Connection, peer: &str) -> Option<String> {
    if peer == crate::feedback::install_id(db) {
        return None;
    }
    let (ns, _) = namespace::active(db).ok()?;
    let kind: String = db
        .query_row("SELECT kind FROM team_namespaces WHERE id=?1", [ns], |r| {
            r.get(0)
        })
        .ok()?;
    if !matches!(kind.as_str(), "public" | "legacy") {
        return None;
    }
    let devices = crate::carry::roster(db);
    let key = string(devices.get(peer)?, "chan");
    (!key.is_empty()).then(|| digest(key))
}
pub(super) fn paired(db: &Connection, peer: &str) -> bool {
    channel(db, peer).is_some()
}
pub(super) fn devices(db: &Connection) -> Vec<Value> {
    crate::carry::roster(db)
        .iter()
        .filter(|(id, _)| paired(db, id))
        .map(|(id, r)| json!({"id":id,"name":r["name"]}))
        .collect()
}
fn route_id(from: &str, d: &Value) -> String {
    fingerprint(&json!([from, d["room"], d["member"], d["name"]]))
}
fn policy(db: &Connection, ns: &str, from: &str, d: &Value) -> ResultOf<Value> {
    let p = get(db, ns, "policy", &route_id(from, d))?;
    if p["enabled"] != true || p["channel"] != channel(db, from).ok_or_else(denied)? {
        return Err(denied());
    }
    let m = get(db, ns, "member", string(&p, "workerId"))?;
    if m["enabled"] != true || m["rev"] != p["workerRev"] {
        return Err(denied());
    }
    Ok(
        json!({"grant":fingerprint(&p),"worker":m["name"],"workerId":m["id"],"model":m["model"],"return":p["return"]}),
    )
}
fn current(db: &Connection, ns: &str, d: &Value) -> ResultOf<Value> {
    let r = policy(db, ns, string(d, "from"), d)?;
    if r != d["route"] {
        return Err(denied());
    }
    Ok(r)
}
fn recover(db: &Connection, ns: &str, mut d: Value) -> ResultOf<Value> {
    if matches!(string(&d, "state"), "running" | "stopping") && d["boot"] != inference::process_id()
    {
        d["state"] = json!("unknown");
        return save(db, ns, "inbox", d);
    }
    if d["state"] == "waiting" && d["deadline"].as_i64().unwrap_or(0) <= now() {
        d["state"] = json!("stopped");
        return save(db, ns, "inbox", d);
    }
    Ok(d)
}
pub(super) fn summary(db: &Connection, ns: &str) -> ResultOf<(Vec<Value>, Vec<Value>)> {
    let mut rules = all(db, ns, "policy")?;
    for p in &mut rules {
        p["active"] = json!(policy(db, ns, string(p, "from"), p).is_ok());
        p["used"] = json!(p["once"] == true && read(db, ns, "policy_use", string(p, "id"))?.is_some());
    }
    let inbox=all(db,ns,"inbox")?.into_iter().filter(|d|d["text"].is_string()).map(|d|{
        let d=recover(db,ns,d)?;
        Ok(json!({"id":d["id"],"from":d["from"],"name":d["name"],"room":d["room"],"state":d["state"],
            "worker":d["route"]["worker"],"deadline":d["deadline"],"updated":d["updated"]}))
    }).collect::<ResultOf<Vec<_>>>()?;
    Ok((rules, inbox))
}
fn respond(db: &Connection, ns: &str, d: &Value) -> Value {
    let mut r = json!({"op":d["op"],"state":d["state"]});
    if d["state"] == "released" {
        if current(db, ns, d).is_ok() && d["route"]["return"] == true {
            r["summary"] = d["summary"].clone();
            r["worker"] = d["route"]["worker"].clone();
            r["usage"] = d["result"]["usage"].clone();
            r["model"] = d["route"]["model"].clone();
        } else {
            r["state"] = json!("withheld")
        }
    }
    r
}
fn receive_inner(db: &Connection, from: &str, b: &Value) -> ResultOf<Value> {
    let (ns, _) = namespace::active(db).map_err(|_| denied())?;
    let key = channel(db, from).ok_or_else(denied)?;
    if b["namespace"] != ns || b["v"] != 1 {
        return Err(denied());
    }
    let ns = &ns;
    let kind = string(b, "kind");
    if kind == "probe" {
        let scope = room(b)?;
        let member = id_of(b, "member")?;
        let name = text(b, "name", 96)?;
        clear_text(&name)?;
        let id = route_id(from, b);
        if b["request"] == true && read(db, ns, "policy", &id)?.is_none() {
            let count:i64=db.query_row("SELECT COUNT(*) FROM bot_desk WHERE namespace=?1 AND kind='policy' AND json_extract(body,'$.from')=?2",params![ns,from],|r|r.get(0))?;
            if count >= 128 {
                return Err(denied());
            }
            save(
                db,
                ns,
                "policy",
                json!({"id":id,"from":from,"room":scope,"name":name,"member":member,"channel":key,"enabled":false,"pending":true,"return":false}),
            )?;
        }
        return Ok(match policy(db, ns, from, b) {
            Ok(route) => json!({"state":"ready","route":route}),
            Err(_) => json!({"state":"restricted"}),
        });
    }
    let op = id_of(b, "op")?;
    let id = fingerprint(&json!([from, op]));
    let existing = read(db, ns, "inbox", &id)?;
    if kind == "stop" {
        // A stop can arrive before its offer. Retain an idempotent tombstone.
        let mut d = existing.unwrap_or_else(|| json!({"id":id,"op":op,"from":from,"state":"new"}));
        let next = match string(&d, "state") {
            "new" | "waiting" | "review" | "unknown" => "stopped",
            "running" => "stopping",
            _ => return Ok(respond(db, ns, &d)),
        };
        d["state"] = json!(next);
        return Ok(respond(db, ns, &save(db, ns, "inbox", d)?));
    }
    if kind == "check" {
        return match existing {
            Some(d) => Ok(respond(db, ns, &recover(db, ns, d)?)),
            None => Ok(json!({"op":op,"state":"missing"})),
        };
    }
    if kind != "offer" {
        return Err(denied());
    }
    if let Some(d) = existing {
        if !d["receipt"].is_null() && d["receipt"] != fingerprint(b) {
            return Err(denied());
        }
        return Ok(respond(db, ns, &recover(db, ns, d)?));
    }
    let scope = room(b)?;
    let member = id_of(b, "member")?;
    let name = text(b, "name", 96)?;
    let route = policy(db, ns, from, b)?;
    if route != b["route"] {
        return Err(denied());
    }
    let prompt = text(b, "text", 40000)?;
    clear_text(&prompt)?;
    let deadline = number(b, "deadline", now() + 1, now() + 604800 + 120)?;
    // 「仅本次」授权（NDS 29 dispatch）：只收一单，用掉记在旁边（不改授权本身，免得正在跑的那单被判授权已变）
    let pid = route_id(from, b);
    if get(db, ns, "policy", &pid)?["once"] == true {
        if read(db, ns, "policy_use", &pid)?.is_some() {
            return Err(denied());
        }
        save(db, ns, "policy_use", json!({"id":pid,"op":op}))?;
    }
    let d = save(
        db,
        ns,
        "inbox",
        json!({"id":id,"receipt":fingerprint(b),"op":op,"from":from,"room":scope,
        "member":member,"name":name,"text":prompt,"route":route,"deadline":deadline,"state":"waiting"}),
    )?;
    Ok(respond(db, ns, &d))
}
pub(crate) fn receive(db: &Connection, from: &str, b: &Value) -> Value {
    receive_inner(db, from, b).unwrap_or_else(|_| json!({"state":"refused"}))
}
pub(super) fn running(db: &Connection, ns: &str, d: &Value, op: &str) -> bool {
    d["state"] == "running"
        && d["op"] == op
        && current(db, ns, d).is_ok()
        && d["deadline"].as_i64().unwrap_or(0) > now()
}
pub(super) fn finish(db: &Connection, ns: &str, id: &str, op: &str, result: Value) -> ResultOf<()> {
    let mut d = get(db, ns, "inbox", id)?;
    if d["op"] != op || !matches!(string(&d, "state"), "running" | "stopping") {
        return Err(denied());
    }
    d["state"] = if running(db, ns, &d, op) {
        result["state"].clone()
    } else {
        json!("stopped")
    };
    d["result"] = result;
    save(db, ns, "inbox", d)?;
    Ok(())
}
fn local(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let ns = &s.namespace;
    let id = id_of(b, "id")?;
    if matches!(action, "peer.policy" | "peer.revoke") {
        let db = app.db();
        let mut p = get(&db, ns, "policy", &id)?;
        ensure_version(b, &p)?;
        if action == "peer.policy" {
            if b["approved"] != true {
                return Err(denied());
            }
            let worker = get(&db, ns, "member", &id_of(b, "workerId")?)?;
            if worker["enabled"] != true {
                return Err(denied());
            }
            p["channel"] = json!(channel(&db, string(&p, "from")).ok_or_else(denied)?);
            p["workerId"] = worker["id"].clone();
            p["worker"] = worker["name"].clone();
            p["workerRev"] = worker["rev"].clone();
            p["enabled"] = json!(true);
            p["return"] = json!(b["return"] == true);
            p["once"] = json!(b["once"] == true);
            db.execute("DELETE FROM bot_desk WHERE namespace=?1 AND kind='policy_use' AND id=?2", rusqlite::params![ns, id])?;
        } else {
            p["enabled"] = json!(false);
            p["return"] = json!(false)
        }
        p["pending"] = json!(false);
        return save(&db, ns, "policy", p);
    }
    let mut d = {
        let db = app.db();
        recover(&db, ns, get(&db, ns, "inbox", &id)?)?
    };
    if action == "peer.view" {
        d["authorized"] = json!(current(&app.db(), ns, &d).is_ok());
        return Ok(d);
    }
    if action == "peer.run" && d["approval"].is_string() && d["approval"] == b["approval"] {
        return Ok(d);
    }
    ensure_version(b, &d)?;
    let state = string(&d, "state");
    match action {
        "peer.preview" | "peer.run" if state == "waiting" => {
            let route = current(&app.db(), ns, &d)?;
            let worker = get(&app.db(), ns, "member", string(&route, "workerId"))?;
            let cfg = inference::config(&app.db(), string(&worker, "model"))?;
            let prompt = format!(
                "{}\n\n{}",
                inference::role(app, &worker)?,
                string(&d, "text")
            );
            let preview = inference::preview(
                json!({"from":d["from"],"room":d["room"],"rev":d["rev"],"id":id,
                "op":d["op"],"name":worker["name"],"model":worker["model"],"text":prompt,"route":route,"deadline":d["deadline"]}),
            )?;
            if action == "peer.preview" {
                return Ok(preview);
            }
            inference::approve(b, &preview)?;
            d["approval"] = preview["approval"].clone();
            d["prompt"] = json!(prompt);
            d["state"] = json!("running");
            d["boot"] = json!(inference::process_id());
            let doc = {
                let db = app.db();
                if !running(&db, ns, &d, string(&d, "op")) {
                    return Err(denied());
                }
                save(&db, ns, "inbox", d)?
            };
            inference::launch(
                app,
                s,
                "inbox",
                id,
                string(&doc, "op").into(),
                cfg,
                prompt,
                doc["deadline"].as_i64().unwrap_or_default(),
            );
            return Ok(doc);
        }
        "peer.release" if state == "review" => {
            if b["approved"] != true || d["route"]["return"] != true {
                return Err(denied());
            }
            let summary = text(b, "summary", 16000)?;
            clear_text(&summary)?;
            let db = app.db();
            current(&db, ns, &d)?;
            d["summary"] = json!(summary);
            d["state"] = json!("released");
            return save(&db, ns, "inbox", d);
        }
        "peer.decline" if matches!(state, "waiting" | "review" | "unknown") => {
            d["state"] = json!("declined");
        }
        "peer.stopLocal" if matches!(state, "waiting" | "running" | "review" | "unknown") => {
            d["state"] = json!(if state == "running" {
                "stopping"
            } else {
                "stopped"
            });
        }
        _ => return Err(conflict("请核对收件状态 / Check the incoming request")),
    }
    save(&app.db(), ns, "inbox", d)
}
fn status(d: &mut Value, i: usize, op: &str, r: &Value, stopping: bool) -> ResultOf<()> {
    let x = &mut d["branches"][i];
    let a = x["attempts"]
        .as_array_mut()
        .and_then(|v| v.last_mut())
        .ok_or_else(missing)?;
    if a["op"] != op {
        return Err(denied());
    }
    let state = if r["op"] == op {
        string(r, "state")
    } else {
        ""
    };
    let next = match state {
        "waiting" => "sent",
        "running" => "remote_running",
        "stopping" => "stop_pending",
        "review" => "remote_review",
        "released" => {
            let summary = text(r, "summary", 16000)?;
            clear_text(&summary)?;
            if a["route"]["worker"] != r["worker"] || a["route"]["model"] != r["model"] {
                return Err(denied());
            }
            let usage = &r["usage"];
            let usage = json!({"input":usage["input"].as_u64(),"output":usage["output"].as_u64(),
                "cacheRead":usage["cacheRead"].as_u64(),"cacheWrite":usage["cacheWrite"].as_u64()});
            return jobs::settle(
                d,
                i,
                json!({"state":"review","text":summary,"returned":true,"usage":usage,
                "worker":r["worker"],"model":r["model"]}),
            );
        }
        "stopped" | "declined" | "unknown" => return jobs::settle(d, i, json!({"state":state})),
        "withheld" => {
            return jobs::settle(
                d,
                i,
                json!({"state":"declined","reason":"对方已撤回回传权限 / Return permission revoked"}),
            )
        }
        _ => {
            if stopping {
                "stop_pending"
            } else {
                "unconfirmed"
            }
        }
    };
    a["state"] = json!(next);
    a["checked"] = json!(now());
    x["state"] = json!(next);
    Ok(())
}
async fn outbound(
    app: &Shared,
    mut lease: std::sync::Arc<namespace::ReadLease>,
    s: &Stamp,
    action: &str,
    b: &Value,
) -> ResultOf<Value> {
    let d = {
        let ns = s.namespace.clone();
        let b = b.clone();
        lease
            .blocking(app, move |a| jobs::load(&a.db(), &ns, &b))
            .await?
    };
    let ns = &s.namespace;
    let send = action == "peer.send";
    if send && jobs::replay(&d, b)? {
        return Ok(d);
    }
    ensure_version(b, &d)?;
    let i = jobs::index(&d, b)?;
    let x = &jobs::branches(&d)[i];
    let peer = string(x, "peer").to_owned();
    let dbkey = {
        let peer = peer.clone();
        store::with_db(app, move |db| channel(db, &peer))
            .await
            .ok_or_else(denied)?
    };
    let stop = action == "peer.stop";
    let mut packet = json!({"v":1,"namespace":ns});
    let op;
    if send || action == "peer.probe" {
        if b["approved"] != true {
            return Err(denied());
        }
        let probe = json!({"v":1,"namespace":ns,"kind":"probe","room":d["room"],"name":x["name"],"member":x["member"],"request":!send});
        let reply = crate::devlink::job_call(app, &peer, &dbkey, probe, lease).await;
        lease = checked_lease(app, s).await?;
        let result = reply.map_err(|_| conflict("设备暂时不可达 / Device unreachable"))?;
        if !send {
            return if result["state"] == "ready" && result["route"]["grant"].is_string() {
                let r = &result["route"];
                let route = json!({"grant":id_of(r,"grant")?,"worker":text(r,"worker",96)?,"workerId":id_of(r,"workerId")?,"model":text(r,"model",240)?,"return":r["return"]==true});
                Ok(json!({"state":"ready","route":route,"channel":dbkey}))
            } else {
                Ok(json!({"state":"restricted"}))
            };
        }
        if result["state"] != "ready"
            || result["route"] != b["route"]
            || b["channel"] != dbkey
            || b["route"]["return"] != true
        {
            return Err(conflict(
                "接单或回传范围已变化，请重新核对 / Check device and return policy",
            ));
        }
        op = id_of(b, "op")?;
        let op = op.clone();
        let b = b.clone();
        let ns = ns.clone();
        packet = lease.blocking(app, move |app| {
            let preview = jobs::prepare(app, &ns, &d, i, &b)?;
            let x = &jobs::branches(&d)[i];
            let offer = json!({"v":1,"namespace":ns,"kind":"offer","room":d["room"],"member":x["member"],"name":x["name"],
                "op":op,"deadline":d["deadline"],"text":preview["text"],"route":result["route"]});
            if offer.to_string().len() > 58000 {
                return Err(bad("请缩短发送内容 / Shorten the request"));
            }
            jobs::reserve(app, &ns, d, i, &b, &preview, true)?;
            Ok(offer)
        }).await?;
    } else {
        if !matches!(
            string(x, "state"),
            "sent"
                | "sending"
                | "remote_running"
                | "remote_review"
                | "stop_pending"
                | "unconfirmed"
        ) {
            return Err(denied());
        }
        let a = x["attempts"]
            .as_array()
            .and_then(|v| v.last())
            .ok_or_else(missing)?;
        op = id_of(a, "op")?;
        if a["channel"] != dbkey || op != b["op"] {
            return Err(denied());
        }
        packet["kind"] = json!(if stop { "stop" } else { "check" });
        packet["op"] = json!(op);
    }
    let response = crate::devlink::job_call(app, &peer, &dbkey, packet, lease)
        .await
        .unwrap_or(Value::Null);
    let lease = checked_lease(app, s).await?;
    let ns = ns.clone();
    let b = b.clone();
    lease
        .blocking(app, move |app| {
            let ns = &ns;
            let b = &b;
            let db = app.db();
            let mut fresh = jobs::load(&db, ns, b)?;
            let branch = &jobs::branches(&fresh)[i];
            // A late acknowledgement cannot undo a stop or a terminal receipt.
            if !matches!(
                string(branch, "state"),
                "sent"
                    | "sending"
                    | "remote_running"
                    | "remote_review"
                    | "stop_pending"
                    | "unconfirmed"
            ) {
                return Ok(fresh);
            }
            if branch["state"] == "stop_pending"
                && !matches!(
                    string(&response, "state"),
                    "stopped" | "released" | "declined" | "withheld" | "unknown"
                )
            {
                return Ok(fresh);
            }
            if channel(&db, &peer) == Some(dbkey)
                && status(&mut fresh, i, &op, &response, stop).is_ok()
            {
                jobs::write(&db, ns, fresh)
            } else {
                status(&mut fresh, i, &op, &Value::Null, stop)?;
                jobs::write(&db, ns, fresh)
            }
        })
        .await
}
async fn checked_lease(app: &Shared, s: &Stamp) -> ResultOf<std::sync::Arc<namespace::ReadLease>> {
    let lease = namespace::shared_read_lease().await;
    let stamp = s.clone();
    store::with_db(app, move |db| stamp.check(db))
        .await
        .map_err(|_| denied())?;
    Ok(lease)
}
pub(super) async fn dispatch(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let lease = checked_lease(app, s).await?;
    if matches!(
        action,
        "peer.probe" | "peer.send" | "peer.check" | "peer.stop"
    ) {
        outbound(app, lease, s, action, b).await
    } else {
        let (s, action, b) = (s.clone(), action.to_owned(), b.clone());
        lease
            .blocking(app, move |a| local(a, &s, &action, &b))
            .await
    }
}
