//! Separate app directories and loopback fixtures only. Never contact a configured service.
use super::*;
use std::{path::PathBuf, sync::Arc, time::Duration};

const ALPHA: &str = "member-alpha";
const BETA: &str = "member-beta-";
const THIRD: &str = "member-third";
const OP: &str = "request-alpha";
fn setup(app: &Shared) -> Stamp {
    let s = crate::bot_chat::pi::files::stamp(app).unwrap();
    let db = app.db();
    crate::llm::set_pi_models(
        &db,
        &json!([{"provider":"fixture","id":"local","name":"local"}]),
    );
    for (id, name) in [(ALPHA, "Alpha"), (BETA, "Beta"), (THIRD, "Gamma")] {
        save(&db,&s.namespace,"member",json!({"name":name,"id":id,"enabled":true,"role":format!("{name}-job"),"model":"fixture/local"})).unwrap();
    }
    s
}
fn local() -> (store::TempDir, Shared, Stamp) {
    let path = std::env::temp_dir().join(format!(
        "desk-{}",
        hex::encode(crate::carry::random::<12>())
    ));
    let app = Arc::new(store::open(path.clone()).unwrap());
    let s = setup(&app);
    (store::TempDir(path), app, s)
}
fn create() -> Value {
    json!({"action":"job.create","id":"desk-job-site","room":"personal","title":"Design","goal":"Own goal","criteria":"Explicit check",
        "independent":true,"limit":9,"minutes":10,"tokens":0,"parallel":2,"branches":[
          {"member":ALPHA,"work":"A1","output":"A report","material":"Alpha private note"},
          {"member":BETA,"work":"B1","output":"B report","material":"Beta private note"},
          {"member":THIRD,"work":"C1","output":"C report","needs":[0]}]})
}
fn req(d: &Value, index: usize, op: &str) -> Value {
    json!({"id":d["id"],"room":d["room"],"rev":d["rev"],"index":index,"op":op,"verb":"submit","approved":true})
}
fn start(app: &Shared, s: &Stamp, d: &Value, i: usize, op: &str) -> Value {
    let mut b = req(d, i, op);
    let p = jobs::prepare(app, &s.namespace, d, i, &b).unwrap();
    b["approval"] = p["approval"].clone();
    jobs::reserve(app, &s.namespace, d.clone(), i, &b, &p, false).unwrap()
}
fn finish(app: &Shared, s: &Stamp, op: &str) -> Value {
    let db = app.db();
    jobs::finish(
        &db,
        &s.namespace,
        "desk-job-site",
        op,
        json!({"state":"review","text":format!("result-{op}"),"usage":{"input":14,"output":3}}),
    )
    .unwrap();
    get(&db, &s.namespace, "job", "desk-job-site").unwrap()
}
#[test]
fn isolated_opinions_versioned_approval_and_return() {
    let (_dir, a, s) = local();
    let draft = create();
    let d = dispatch(&a, &s, "job.create", &draft).unwrap();
    assert_eq!(dispatch(&a, &s, "job.create", &draft).unwrap(), d);
    let mut b = req(&d, 0, OP);
    assert!(dispatch(&a, &s, "run", &b).is_err());
    b["approval"] = dispatch(&a, &s, "preview", &b).unwrap()["approval"].clone();
    let reserved = start(&a, &s, &d, 0, OP);
    assert!(dispatch(&a, &s, "preview", &b).is_err());
    assert_eq!(dispatch(&a, &s, "run", &b).unwrap(), reserved);
    for (key, other) in [
        ("index", json!(1)),
        ("verb", json!("consult")),
        ("question", json!("Another question")),
        ("approved", json!(false)),
    ] {
        let mut forged = b.clone();
        forged[key] = other;
        assert!(dispatch(&a, &s, "run", &forged).is_err());
    }
    let d = finish(&a, &s, OP);
    let mut b = req(&d, 0, "request-follow");
    b["verb"] = json!("follow");
    b["question"] = json!("Reason?");
    assert!(dispatch(&a, &s, "preview", &b).is_err());
    assert!(dispatch(&a, &s, "preview", &req(&d, 2, "request-third")).is_err());
    let p = dispatch(&a, &s, "preview", &req(&d, 1, "request-beta")).unwrap();
    assert!(!string(&p, "text").contains("Alpha"));
    assert!(!string(&p, "text").contains(OP));
    start(&a, &s, &d, 1, "request-beta");
    let d = finish(&a, &s, "request-beta");
    b["rev"] = d["rev"].clone();
    b["verb"] = json!("consult");
    b["source"] = json!(1);
    let p = dispatch(&a, &s, "preview", &b).unwrap();
    assert!(string(&p, "text").contains("result-request-beta"));
    assert!(!string(&p, "text").contains("Beta private note"));
    b = req(&d, 0, OP);
    b["action"] = json!("accept");
    let d = dispatch(&a, &s, "accept", &b).unwrap();
    let p = dispatch(&a, &s, "preview", &req(&d, 2, "request-third")).unwrap();
    assert_eq!(p["inputs"][0], OP);
    start(&a, &s, &d, 2, "request-third");
    let d = finish(&a, &s, "request-third");
    b = req(&d, 0, OP);
    b["action"] = json!("return");
    b["note"] = json!("Check source");
    let d = dispatch(&a, &s, "return", &b).unwrap();
    assert_eq!(d["branches"][2]["state"], "stale");
    assert_eq!(d["branches"][1]["state"], "review");
    assert_eq!(d["branches"][0]["history"][0]["op"], OP);
    b["rev"] = d["rev"].clone();
    b["room"] = json!("project:other");
    assert!(dispatch(&a, &s, "job", &b).is_err());
    assert!(read(&a.db(), "wrong", "job", "desk-job-site")
        .unwrap()
        .is_none());
}
#[test]
fn limits_stops_crash_and_partial_status() {
    let (_dir, a, s) = local();
    let mut draft = create();
    draft["parallel"] = json!(1);
    let d = dispatch(&a, &s, "job.create", &draft).unwrap();
    let d = start(&a, &s, &d, 0, OP);
    assert!(dispatch(&a, &s, "preview", &req(&d, 1, "request-beta")).is_err());
    let mut b = req(&d, 0, OP);
    b["action"] = json!("stop");
    let d = dispatch(&a, &s, "stop", &b).unwrap();
    assert_eq!(d["branches"][0]["state"], "stopping");
    let d = finish(&a, &s, OP);
    assert_eq!(d["branches"][0]["state"], "stopped");
    assert_eq!(d["branches"][2]["state"], "stopped");
    assert_eq!(d["branches"][1]["state"], "queued");
    let mut d = start(&a, &s, &d, 1, "request-beta");
    d["branches"][1]["boot"] = json!("previous-process");
    let d = jobs::write(&a.db(), &s.namespace, d).unwrap();
    let d = dispatch(&a, &s, "job", &req(&d, 1, "request-beta")).unwrap();
    assert_eq!(d["branches"][1]["state"], "unknown");
    assert!(dispatch(&a, &s, "preview", &req(&d, 1, "request-fresh")).is_err());
}
#[test]
fn skills_and_cases_have_no_implicit_execution_authority() {
    let (_dir, a, s) = local();
    let mut b = json!({"name":"Check list","description":"Recheck","text":"List only verified items.","op":"extract-skill-1","approved":true});
    let item = dispatch(&a, &s, "skill.create", &b).unwrap();
    assert_eq!(item["on"], false);
    assert_eq!(
        dispatch(&a, &s, "skill.create", &b).unwrap()["id"],
        item["id"]
    );
    b["op"] = json!("extract-skill-2");
    assert!(dispatch(&a, &s, "skill.create", &b).is_err());
    b["id"] = json!("desk-template");
    b["rev"] = json!(0);
    b["members"] = json!([BETA]);
    b["material"] = json!("never-save-this");
    let t = dispatch(&a, &s, "template.save", &b).unwrap();
    assert!(t["members"].is_null() && t["material"].is_null());
    b["text"] = json!("password=wrong");
    b["rev"] = json!(1);
    assert!(dispatch(&a, &s, "template.save", &b).is_err());
    assert!(stamp(&a, &json!({"namespace":s.namespace,"epoch":s.epoch+1})).is_err());
}
async fn raw_packet(a: &Shared, worker: &str, key: &str, msg: Value) -> Result<Value, String> {
    crate::devlink::job_call(a, worker, key, msg, namespace::shared_read_lease().await).await
}

// Hold the real encrypted probe at the transport boundary. A late "ready"
// from a trusted device must not start work in a different account epoch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn device_probe_does_not_pin_or_reuse_a_stale_account() {
    let pair = crate::devlink::tests::pair().await;
    let (a, w) = (&pair.0, &pair.1);
    let s = setup(a);
    let ws = setup(w);
    let mut draft = create();
    draft["branches"][0]["peer"] = json!(pair.3);
    assert!(dispatch(a, &s, "job.create", &draft).is_err(), "带材料的分工默认不出本机");
    draft["branches"][0]["shareMaterial"] = json!(true);
    let d = dispatch(a, &s, "job.create", &draft).unwrap();
    let mut b = req(&d, 0, OP);
    let first = peers::dispatch(a, &s, "peer.probe", &b).await.unwrap();
    assert_eq!(first["state"], "restricted");
    let policy = all(&w.db(), &ws.namespace, "policy")
        .unwrap()
        .pop()
        .unwrap();
    let consent = json!({"id":policy["id"],"rev":policy["rev"],"approved":true,"workerId":THIRD,"return":true});
    peers::dispatch(w, &ws, "peer.policy", &consent)
        .await
        .unwrap();
    let check = peers::dispatch(a, &s, "peer.probe", &b).await.unwrap();
    assert_eq!(check["state"], "ready");
    b["channel"] = check["channel"].clone();
    b["route"] = check["route"].clone();
    b["approval"] = dispatch(a, &s, "preview", &b).unwrap()["approval"].clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    crate::devlink::hub_up(a, tx);
    let send = peers::dispatch(a, &s, "peer.send", &b);
    tokio::pin!(send);
    let frame = tokio::select! {
        result = &mut send => panic!("unexpected early completion: {result:?}"),
        frame = rx.recv() => frame.unwrap()
    };
    let envelope: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(envelope["to"], pair.3);
    assert_eq!(envelope["d"]["t"], "q");
    let switch = tokio::time::timeout(Duration::from_secs(2), namespace::write_lease())
        .await
        .expect("account switch blocked by the pending device");
    a.db()
        .execute(
            "UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",
            [],
        )
        .unwrap();
    drop(switch);
    crate::devlink::incoming(w, &pair.2, &envelope["d"]);
    assert_eq!(send.await.unwrap_err().0, StatusCode::FORBIDDEN);
    assert!(rx.try_recv().is_err());
    assert_eq!(jobs::load(&a.db(), &s.namespace, &b).unwrap(), d);
    assert!(all(&w.db(), &ws.namespace, "inbox").unwrap().is_empty());
}

async fn remote_job(a: &Shared, w: &Shared, origin: &str, worker: &str, with_sdk: bool) {
    let s = setup(a);
    let ws = setup(w);
    assert_eq!(s.namespace, ws.namespace);
    let mut draft = create();
    draft["branches"][0]["peer"] = json!(worker);
    draft["branches"][0]["shareMaterial"] = json!(true);
    let d = dispatch(a, &s, "job.create", &draft).unwrap();
    let mut b = req(&d, 0, OP);
    assert!(peers::dispatch(a, &s, "peer.send", &b).await.is_err());
    assert!(all(&w.db(), &ws.namespace, "inbox").unwrap().is_empty());
    let first = peers::dispatch(a, &s, "peer.probe", &b).await.unwrap();
    assert_eq!(first["state"], "restricted");
    let p = all(&w.db(), &ws.namespace, "policy")
        .unwrap()
        .pop()
        .unwrap();
    assert!(!p.to_string().contains("private note"));
    let mut accept =
        json!({"id":p["id"],"rev":p["rev"],"approved":true,"workerId":THIRD,"return":true});
    let grant = peers::dispatch(w, &ws, "peer.policy", &accept)
        .await
        .unwrap();
    accept["rev"] = grant["rev"].clone();
    let check = peers::dispatch(a, &s, "peer.probe", &b).await.unwrap();
    assert_eq!(check["state"], "ready");
    b["channel"] = check["channel"].clone();
    b["route"] = check["route"].clone();
    let preview = dispatch(a, &s, "preview", &b).unwrap();
    b["approval"] = preview["approval"].clone();
    let d = peers::dispatch(a, &s, "peer.send", &b).await.unwrap();
    assert_eq!(d["branches"][0]["state"], "sent", "{d}");
    assert_eq!(peers::dispatch(a, &s, "peer.send", &b).await.unwrap(), d);
    let mut list = all(&w.db(), &ws.namespace, "inbox").unwrap();
    assert_eq!(list.len(), 1);
    let mail = list.pop().unwrap();
    assert_eq!(mail["from"], origin);
    assert_eq!(mail["state"], "waiting");
    assert!(!mail.to_string().contains("Beta private note"));
    assert!(!mail.to_string().contains("Alpha-job"));
    let mut msg = json!({"v":1,"namespace":s.namespace,"kind":"offer","room":d["room"],"member":ALPHA,"name":"Alpha",
        "op":OP,"deadline":d["deadline"],"text":preview["text"],"route":check["route"]});
    let key = string(&check, "channel");
    assert!(raw_packet(a, worker, "wrong", msg.clone()).await.is_err());
    assert_eq!(
        raw_packet(a, worker, key, msg.clone()).await.unwrap()["state"],
        "waiting"
    );
    msg["text"] = json!("modified");
    assert_eq!(
        raw_packet(a, worker, key, msg.clone()).await.unwrap()["state"],
        "refused"
    );
    msg["op"] = json!("delayed-packet");
    let mut stop = json!({"v":1,"namespace":s.namespace,"kind":"stop","op":msg["op"]});
    assert_eq!(
        raw_packet(a, worker, key, stop.clone()).await.unwrap()["state"],
        "stopped"
    );
    assert_eq!(
        raw_packet(a, worker, key, msg.clone()).await.unwrap()["state"],
        "stopped"
    );
    msg["op"] = json!("other-project");
    msg["room"] = json!("project:elsewhere");
    assert_eq!(
        raw_packet(a, worker, key, msg.clone()).await.unwrap()["state"],
        "refused"
    );
    let mut m = json!({"id":mail["id"],"rev":mail["rev"]});
    let p = peers::dispatch(w, &ws, "peer.preview", &m).await.unwrap();
    assert!(string(&p, "text").contains("Gamma-job"));
    assert!(peers::dispatch(w, &ws, "peer.run", &m).await.is_err());
    b["rev"] = d["rev"].clone();
    if !with_sdk {
        peers::dispatch(w, &ws, "peer.revoke", &accept)
            .await
            .unwrap();
        assert!(peers::dispatch(w, &ws, "peer.preview", &m).await.is_err());
        let d = peers::dispatch(a, &s, "peer.stop", &b).await.unwrap();
        assert_eq!(d["branches"][0]["state"], "stopped");
        assert!(peers::dispatch(a, &s, "peer.stop", &b).await.is_err());
        assert_eq!(
            peers::dispatch(w, &ws, "peer.view", &m).await.unwrap()["state"],
            "stopped"
        );
        return;
    }
    m["approved"] = json!(true);
    m["approval"] = p["approval"].clone();
    let run = peers::dispatch(w, &ws, "peer.run", &m).await.unwrap();
    assert_eq!(run["state"], "running");
    peers::dispatch(w, &ws, "peer.run", &m).await.unwrap();
    let mut done = run;
    for _ in 0..450 {
        done = peers::dispatch(w, &ws, "peer.view", &m).await.unwrap();
        if done["state"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(done["state"], "review", "{done}");
    assert_eq!(done["result"]["text"], "local opinion");
    let d = peers::dispatch(a, &s, "peer.check", &b).await.unwrap();
    assert_eq!(d["branches"][0]["state"], "remote_review");
    assert!(!d.to_string().contains("local opinion"));
    b["rev"] = d["rev"].clone();
    m["rev"] = done["rev"].clone();
    m["summary"] = json!("approved summary");
    peers::dispatch(w, &ws, "peer.release", &m).await.unwrap();
    let d = peers::dispatch(a, &s, "peer.check", &b).await.unwrap();
    assert_eq!(d["branches"][0]["state"], "review");
    assert_eq!(d["branches"][0]["answers"][0]["text"], "approved summary");
    assert_eq!(d["branches"][0]["attempts"][0]["usage"]["output"], 7);
    assert!(!d.to_string().contains("local opinion"));
    peers::dispatch(w, &ws, "peer.revoke", &accept)
        .await
        .unwrap();
    stop["kind"] = json!("check");
    stop["op"] = json!(OP);
    let status = raw_packet(a, worker, key, stop).await.unwrap();
    assert_eq!(status["state"], "withheld");
    assert!(status["summary"].is_null());
}
#[tokio::test(flavor = "multi_thread")]
async fn paired_devices_require_explicit_work_policy() {
    let pair = crate::devlink::tests::pair().await;
    remote_job(&pair.0, &pair.1, &pair.2, &pair.3, false).await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a local Pi SDK and Node fixture"]
async fn paired_devices_local_pi_receipt() {
    use crate::bot_chat::pi::{files, host, runtime};
    use axum::{routing::post, Router};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let pair = crate::devlink::tests::pair().await;
    let app = &pair.1;
    let sdk = PathBuf::from(std::env::var_os("NUTTLE_PI_TEST_SDK_DIR").unwrap());
    let node = PathBuf::from(std::env::var_os("NUTTLE_PI_TEST_NODE").unwrap());
    runtime::seed_test_runtime(app, &sdk, &node).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let api=Router::new().route("/chat/completions",post(move |Json(b):Json<Value>|{
        let count=count.clone();
        async move{
            let index = count.fetch_add(1, Relaxed);
            // A pending paired response or connection check must not lock the account selector.
            let write = tokio::time::timeout(Duration::from_secs(3), namespace::write_lease())
                .await.expect("model response held the identity lease");
            drop(write);
            let messages = b["messages"].to_string();
            if index == 0 {
                assert!(messages.contains("Alpha private note"));
            } else {
                assert_eq!(index, 1);
                assert!(messages.contains("Reply with exactly: ok"));
                assert!(!messages.contains("Alpha private note"));
            }
            assert!(!messages.contains("Beta private note"));
            assert!(b["tools"].as_array().is_none_or(Vec::is_empty));
            let a=json!({"id":"fixture","object":"chat.completion.chunk","model":"local","choices":[{"index":0,"delta":{"role":"assistant","content":"local opinion"},"finish_reason":null}]});
            let b=json!({"id":"fixture","object":"chat.completion.chunk","model":"local","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":42,"completion_tokens":7,"total_tokens":49}});
            ([("content-type","text/event-stream")],format!("data: {a}\n\ndata: {b}\n\ndata: [DONE]\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let svc = tokio::spawn(async move {
        axum::serve(listener, api).await.unwrap();
    });
    let stamp = files::stamp(app).unwrap();
    std::fs::write(host::profile(app,&stamp).unwrap().join("models.json"),json!({"providers":{"fixture":{"name":"local","baseUrl":format!("http://{addr}"),"api":"openai-completions","apiKey":"fixture","models":[{"id":"local","name":"local","input":["text"]}]}}}).to_string()).unwrap();
    crate::llm::set_pi_models(
        &app.db(),
        &json!([{"provider":"fixture","id":"local","name":"local"}]),
    );
    host::set_native_model(app, "fixture", "local").unwrap();
    remote_job(&pair.0, app, &pair.2, &pair.3, true).await;
    assert_eq!(calls.load(Relaxed), 1);
    let probe = json!({"action":"task.test","room":"personal","namespace":stamp.namespace,"epoch":stamp.epoch,
        "approved":true,"model":"fixture/local","text":"Alpha private note"});
    let reply = handle(State(app.clone()), Json(probe)).await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(calls.load(Relaxed), 2);
    svc.abort()
}
#[test]
fn pause_save_link_and_accept_are_separate() {
    let (_dir, a, s) = local();
    let draft = create();
    let d = dispatch(&a, &s, "job.create", &draft).unwrap();
    let mut b = req(&d, 0, OP);
    b["action"] = json!("pause");
    let d = dispatch(&a, &s, "pause", &b).unwrap();
    assert_eq!(d["state"], "paused");
    assert!(dispatch(&a, &s, "preview", &req(&d, 0, OP)).is_err());
    b = req(&d, 0, OP);
    b["action"] = json!("resume");
    let d = dispatch(&a, &s, "resume", &b).unwrap();
    start(&a, &s, &d, 0, OP);
    let d = finish(&a, &s, OP);
    let mut b = req(&d, 0, OP);
    b["action"] = json!("output.save");
    b["title"] = json!("explicit draft");
    b["text"] = json!("unverified");
    assert!(dispatch(&a, &s, "output.save", &b).is_err());
    b["text"] = json!(format!("result-{OP}"));
    let d = dispatch(&a, &s, "output.save", &b).unwrap();
    let piece = d["branches"][0]["attempts"][0]["piece"].clone();
    assert!(piece.is_i64());
    assert_eq!(d["branches"][0]["state"], "review");
    b["rev"] = d["rev"].clone();
    let d = dispatch(&a, &s, "output.save", &b).unwrap();
    assert_eq!(d["branches"][0]["attempts"][0]["piece"], piece);
    let id = piece.as_i64().unwrap();
    let cp = crate::pieces::get(&a.db(), id).unwrap();
    assert_eq!(cp["body"], b["text"]);
    assert_eq!(cp["status"], "draft");
    let pid = {
        let db = a.db();
        db.execute(
            "INSERT INTO work_projects (name,created,updated) VALUES ('Desk',1,1)",
            [],
        )
        .unwrap();
        db.last_insert_rowid()
    };
    b["rev"] = d["rev"].clone();
    b["action"] = json!("output.link");
    b["project"] = json!(pid);
    b["piece"] = piece;
    b["projectName"] = json!("Desk");
    assert!(dispatch(&a, &s, "output.link", &b).is_err());
    b["action"] = json!("output.preview");
    let before = dispatch(&a, &s, "output.preview", &b).unwrap();
    assert_eq!(before["body"], b["text"]);
    crate::pieces::save(&a.db(), &json!({"id":id,"body":"edited"}), "human").unwrap();
    b["approval"] = before["approval"].clone();
    b["action"] = json!("output.link");
    assert!(dispatch(&a, &s, "output.link", &b).is_err());
    b["action"] = json!("output.preview");
    let current = dispatch(&a, &s, "output.preview", &b).unwrap();
    assert_eq!(current["body"], "edited");
    b["approval"] = current["approval"].clone();
    b["action"] = json!("output.link");
    b["projectName"] = json!("Other");
    assert!(dispatch(&a, &s, "output.link", &b).is_err());
    b["projectName"] = json!("Desk");
    a.db().execute_batch("CREATE TEMP TRIGGER reject_link BEFORE UPDATE ON bot_desk BEGIN SELECT RAISE(ABORT, 'rejected'); END;").unwrap();
    assert!(dispatch(&a, &s, "output.link", &b).is_err());
    assert!(
        crate::pieces::get(&a.db(), id).unwrap()["project_id"]
            .as_i64()
            .unwrap_or(0)
            == 0
    );
    a.db().execute_batch("DROP TRIGGER reject_link").unwrap();
    let d = dispatch(&a, &s, "output.link", &b).unwrap();
    assert_eq!(crate::pieces::get(&a.db(), id).unwrap()["body"], "edited");
    assert_eq!(d["branches"][0]["state"], "review");
    assert_eq!(crate::pieces::get(&a.db(), id).unwrap()["project_id"], pid);
    let summary = dispatch(&a, &s, "load", &b).unwrap();
    assert_eq!(summary["jobs"][0]["participants"][1]["member"], BETA);
    assert!(!summary["jobs"][0].to_string().contains("private note"));
}

#[test]
fn project_rooms_check_current_membership_and_hide_private_answers() {
    let (_dir, a, s) = local();
    let db = a.db();
    db.execute(
        "INSERT INTO work_projects(id,name,created,updated) VALUES(7,'Test',1,1)",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO agent_projects(id,name,dir,agents,project_id,created) VALUES('test','Test','fixture','[]',7,1)",[]).unwrap();
    db.execute("INSERT INTO agent_sessions(id,project,agent,title,st,created,updated) VALUES('sid:test','test','pi','Test','done',1,1)",[]).unwrap();
    let mut b = create();
    b["room"] = json!("project:7:sid%3Atest");
    assert!(local_room(&db, &s.namespace, &b).is_err());
    db.execute(
        "INSERT INTO agent_pi_sessions(session,namespace,created) VALUES('sid:test',?1,1)",
        [&s.namespace],
    )
    .unwrap();
    drop(db);
    let d = dispatch(&a, &s, "job.create", &b).unwrap();
    start(&a, &s, &d, 0, OP);
    finish(&a, &s, OP);
    let in_room = dispatch(&a, &s, "load", &b).unwrap();
    let recent = dispatch(&a, &s, "recent", &json!({})).unwrap();
    assert_eq!(
        in_room["jobs"][0]["participants"][0]["summary"],
        format!("result-{OP}")
    );
    assert!(recent["jobs"][0]["participants"][0]["summary"].is_null());
    a.db()
        .execute("UPDATE agent_pi_sessions SET namespace='other'", [])
        .unwrap();
    assert!(dispatch(&a, &s, "job", &b).is_err());
    assert_eq!(
        dispatch(&a, &s, "recent", &json!({})).unwrap()["jobs"],
        json!([])
    );
}

#[test]
fn manual_schedule_preview_is_read_only_and_pause_cancels_pending() {
    let (_dir, a, s) = local();
    let db = a.db();
    let mut c = crate::digest::config(&db);
    c["enabled"] = json!(true);
    c["pending"] = json!({"day":now(),"week":now()});
    store::set_setting(&db, "digest", &c.to_string()).unwrap();
    db.execute("INSERT INTO work_convos(platform,chat_id,enabled,last_error,created,updated) VALUES('scope','visible',1,'credential hidden',1,1),('scope','disabled',0,'other',1,1)",[]).unwrap();
    db.execute(
        "INSERT INTO kb_runs(since,until,status,created) VALUES (1,2,'failed',2)",
        [],
    )
    .unwrap();
    let f = diagnostics::dispatch(
        &db,
        &s.namespace,
        "digest.preview",
        &json!({"time":"18:42","freqs":["week","month"]}),
    )
    .unwrap();
    assert_eq!(f["sourceErrors"], 1);
    assert_eq!(f["knowledge"], "failed");
    assert!(!f.to_string().contains("credential hidden"));
    assert_eq!(f["ranges"].as_array().unwrap().len(), 2);
    assert!(f["ranges"][0]["next"].as_i64().unwrap() > now());
    assert_eq!(crate::digest::config(&db), c);
    let off = crate::digest::save(&db, &json!({"enabled":false})).unwrap();
    assert_eq!(off["pending"], json!({}));
    let before: i64 = db
        .query_row("SELECT count(*) FROM insight_jobs", [], |r| r.get(0))
        .unwrap();
    let failed =
        crate::insights::insert_brief_with(&db, "rolled back", "test", "program", &[], |_, _| {
            Err(rusqlite::Error::InvalidQuery)
        });
    assert!(failed.is_err());
    assert_eq!(
        before,
        db.query_row("SELECT count(*) FROM insight_jobs", [], |r| r
            .get::<_, i64>(0))
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_brief_retries_only_the_same_target_once() {
    use axum::{routing::post, Router};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let (_dir, a, s) = local();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let api = Router::new().route(
        "/brief",
        post(move || {
            let n = count.fetch_add(1, Relaxed);
            async move {
                if n == 0 {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::OK
                }
            }
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/brief", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, api).await.unwrap() });
    {
        let db = a.db();
        let job = crate::insights::insert_brief(&db, "Brief", "Summary", "program", &[]).unwrap();
        db.execute(
            "INSERT INTO push_targets(id,name,url,since,created) VALUES(20,'Chosen',?1,1,1)",
            [&url],
        )
        .unwrap();
        db.execute("INSERT INTO push_queue(target_id,ref,event,body,next_at,created) VALUES(20,?1,'insight','{}',1,1)",[format!("nuttle:insight/{job}/100")]).unwrap();
    }
    assert_eq!(crate::push::deliver(&a).await, (0, 1));
    let view = dispatch(&a, &s, "digest.preview", &json!({})).unwrap();
    let mut row = view["deliveries"][0].clone();
    assert_eq!(row["code"], 403, "{row}");
    assert!(!view.to_string().contains("127.0.0.1"));
    let schedule = json!({"enabled":true,"approved":true,"revision":view["revision"],"approval":view["approval"]});
    row["approved"] = json!(true);
    a.db()
        .execute("UPDATE push_targets SET url='changed' WHERE id=20", [])
        .unwrap();
    assert!(dispatch(&a, &s, "digest.configure", &schedule).is_err());
    assert!(dispatch(&a, &s, "digest.retry", &row).is_err());
    a.db()
        .execute("UPDATE push_targets SET url=?1 WHERE id=20", [url])
        .unwrap();
    row["target"] = json!(21);
    assert!(dispatch(&a, &s, "digest.retry", &row).is_err());
    row["target"] = json!(20);
    dispatch(&a, &s, "digest.configure", &schedule).unwrap();
    assert!(dispatch(&a, &s, "digest.configure", &schedule).is_err());
    dispatch(&a, &s, "digest.retry", &row).unwrap();
    assert!(dispatch(&a, &s, "digest.retry", &row).is_err());
    assert_eq!(crate::push::deliver(&a).await, (1, 0));
    assert!(dispatch(&a, &s, "digest.retry", &row).is_err());
    assert_eq!(crate::push::deliver(&a).await, (0, 0));
    assert_eq!(calls.load(Relaxed), 2);
    // Changes between confirmation and worker pickup must never trigger a send.
    calls.store(0, Relaxed);
    {
        let db = a.db();
        db.execute(
            "UPDATE push_queue SET state='pending',attempts=0,next_at=1",
            [],
        )
        .unwrap();
    }
    assert_eq!(crate::push::deliver(&a).await, (0, 1));
    let mut retry =
        dispatch(&a, &s, "digest.preview", &json!({})).unwrap()["deliveries"][0].clone();
    retry["approved"] = json!(true);
    dispatch(&a, &s, "digest.retry", &retry).unwrap();
    a.db()
        .execute("UPDATE push_targets SET insights=0 WHERE id=20", [])
        .unwrap();
    assert_eq!(crate::push::deliver(&a).await, (0, 0));
    assert_eq!(calls.load(Relaxed), 1);
    a.db()
        .execute("UPDATE push_targets SET insights=1 WHERE id=20", [])
        .unwrap();
    assert_eq!(crate::push::deliver(&a).await, (0, 0));
    assert_eq!(calls.load(Relaxed), 1);
    server.abort();
}

#[test]
fn quote_to_review_keeps_criteria_and_private_source_in_one_transaction() {
    let (_dir, a, s) = local();
    let d = dispatch(&a, &s, "job.create", &create()).unwrap();
    start(&a, &s, &d, 0, OP);
    let _ = finish(&a, &s, OP);
    let (pid, item, mut snapshot) = {
        let db = a.db();
        db.execute(
            "INSERT INTO work_projects (name,created,updated) VALUES ('Quote',1,1)",
            [],
        )
        .unwrap();
        let pid = db.last_insert_rowid();
        let q = json!({"kind":"need","project_id":pid,"title":"Export","via":"群聊","criteria":"Check BOM","owner":"Alpha","quote":"CSV","platform":"wx","chat_id":"sample","ref_id":"msg-001","due":"2026-12-21"});
        let item = crate::work::register(&db, &q).unwrap();
        assert_eq!(crate::work::register(&db, &q).unwrap(), item);
        let lookup = json!({"id":item,"project_id":pid,"delivery":"list"});
        let snapshot = crate::work::delivery(&db, &lookup).unwrap()["requirement"].clone();
        assert_eq!(snapshot["sources"][0]["ref_id"], "msg-001");
        assert_eq!(snapshot["criteria"], "Check BOM");
        assert!(crate::work::delivery_with(
            &db,
            &json!({"id":item,"project_id":pid,"delivery":"submit","version":0,"body":"failed"}),
            |_, _| Err("abort".into())
        )
        .is_err());
        assert_eq!(
            crate::work::delivery(&db, &lookup).unwrap()["versions"],
            json!([])
        );
        (pid, item, snapshot)
    };
    let mut b = json!({"id":"desk-job-site","room":"personal","project":pid,"item":item,"index":0,"op":OP,"version":0,"body":"revised","expected_requirement":snapshot});
    assert!(dispatch(&a, &s, "delivery.submit", &b).is_err());
    b["approved"] = json!(true);
    store::set_setting(
        &a.db(),
        "team_shares",
        &json!({format!("project:{pid}"):{"obj":"team"}}).to_string(),
    )
    .unwrap();
    assert!(dispatch(&a, &s, "delivery.submit", &b).is_err());
    store::set_setting(&a.db(), "team_shares", "{}").unwrap();
    crate::work::edit_item(&a.db(), &json!({"id":item,"criteria":"New check"})).unwrap();
    assert!(dispatch(&a, &s, "delivery.submit", &b).is_err());
    snapshot["criteria"] = json!("New check");
    b["expected_requirement"] = snapshot;
    let submit = dispatch(&a, &s, "delivery.submit", &b).unwrap();
    assert_eq!(submit["versions"][0]["decision"], "review");
    assert!(dispatch(&a, &s, "delivery.submit", &b).is_err());
    let cite = dispatch(&a, &s, "delivery.sources", &b).unwrap();
    assert_eq!(cite["versions"][0]["op"], OP);
    assert_eq!(cite["versions"][0]["changed"], true);
    crate::work::edit_item(&a.db(), &json!({"id":item,"criteria":"Later"})).unwrap();
    let reviewed=crate::work::delivery(&a.db(),&json!({"id":item,"project_id":pid,"delivery":"return","version":1,"reviewer":"Bob","comment":"Amend"})).unwrap();
    assert_eq!(
        reviewed["versions"][0]["requirement"]["criteria"],
        "New check"
    );
    assert_eq!(reviewed["requirement"]["criteria"], "Later");
    assert_eq!(reviewed["versions"][0]["decision"], "returned");
    assert_eq!(reviewed["versions"][0]["reviewer"], "Bob");
}

#[test]
fn diagnostic_redaction_reaches_embedded_fields() {
    for key in [
        "API_KEY = example",
        "Authorization: Bearer example",
        "password=example",
        "sk-testlongtoken1234",
        "client_secret: example",
    ] {
        assert!(clear_text(key).is_err());
    }
}

#[test]
fn workflow_bindings_recheck_profile_and_scope_and_never_switch_models() {
    let (_dir, a, s) = local();
    let mut b = json!({"action":"member","room":"personal","member":{"id":ALPHA,"rev":1}});
    let (m, cfg) = workflow_member(&a, &s.namespace, &b).unwrap();
    assert_eq!(cfg.model, "local");
    b["member"]["approval"] = m["approval"].clone();
    b["action"] = json!("start");
    b["text"] = json!("Other role");
    assert!(workflow_member(&a, &s.namespace, &b).is_err());
    b["text"] = json!(format!(
        "{}\n\nRequest",
        m["instructions"].as_str().unwrap()
    ));
    assert!(workflow_member(&a, &s.namespace, &b).is_ok());
    b["room"] = json!("project:123:nosession");
    assert!(workflow_member(&a, &s.namespace, &b).is_err());
    b["room"] = json!("personal");
    let mut changed = get(&a.db(), &s.namespace, "member", ALPHA).unwrap();
    changed["enabled"] = json!(false);
    save(&a.db(), &s.namespace, "member", changed).unwrap();
    assert!(workflow_member(&a, &s.namespace, &b).is_err());
}

#[test]
fn task_inspect_requires_matching_quote_even_outside_the_chat_window() {
    let (_dir, a, s) = local();
    let db = a.db();
    db.execute("INSERT INTO bot_tasks(kind,title,origin,status,created,result_ref) VALUES ('custom','Test','chat','failed',1,?1)",[json!({"text":"api_key = secret","other":"kept"}).to_string()]).unwrap();
    let id = db.last_insert_rowid();
    let insert = |role: &str, msg: Value| {
        db.execute(
            "INSERT INTO bot_chat(role,body,created) VALUES (?1,?2,1)",
            params![role, msg.to_string()],
        )
        .unwrap();
        let cid = db.last_insert_rowid();
        db.execute(
            "INSERT OR IGNORE INTO bot_chat_scope(chat_id,namespace) VALUES (?,?)",
            params![cid, s.namespace],
        )
        .unwrap();
        cid
    };
    let prompt = "原始🧪提问";
    let user = insert("user", json!({"content":format!("{prompt}\n📎 file.txt")}));
    let receipt = insert(
        "assistant",
        json!({"dispatch":{"source":user,"tasks":[id],"length":prompt.encode_utf16().count()}}),
    );
    for _ in 0..210 {
        insert("assistant", json!({"content":"Later"}));
    }
    let load =
        || diagnostics::dispatch(&db, &s.namespace, "task.inspect", &json!({"id":id})).unwrap();
    let card = load();
    assert_eq!(card["original"], prompt);
    assert!(card["result_ref"]["text"].is_null());
    assert_eq!(card["result_ref"]["other"], "kept");
    db.execute("DELETE FROM bot_chat_scope WHERE chat_id=?1", [receipt])
        .unwrap();
    assert!(load()["original"].is_null());
}

#[tokio::test]
async fn probe_revalidates_consent_scope_and_selected_model() {
    let (_dir, app, s) = local();
    let mut b = json!({"room":"personal","namespace":s.namespace,"epoch":s.epoch,"action":"task.test","model":"fixture/changed"});
    assert_eq!(
        diagnostics::probe(&app, &s, "task.test", &b)
            .await
            .unwrap_err()
            .0,
        StatusCode::FORBIDDEN
    );
    b["approved"] = json!(true);
    assert_eq!(
        diagnostics::probe(&app, &s, "task.test", &b)
            .await
            .unwrap_err()
            .0,
        StatusCode::CONFLICT
    );
    b["room"] = json!("project:unavailable");
    assert!(diagnostics::probe(&app, &s, "task.model", &b)
        .await
        .is_err());
    b["namespace"] = json!("other");
    assert!(stamp(&app, &b).is_err());
}

#[tokio::test]
async fn send_receipt_does_not_repeat_on_disconnect_or_replay() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let (_dir, a, s) = local();
    let calls = Arc::new(AtomicUsize::new(0));
    let op = json!({"op":"send-request-1","namespace":s.namespace,"epoch":s.epoch});
    let mut b = json!({"text":"private question","client_receipt":op});
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let worker = tokio::spawn(sends::track(a.clone(), b.clone(), "bot", {
        let entered = entered.clone();
        let release = release.clone();
        let calls = calls.clone();
        move |_, request| async move {
            assert!(request.get("client_receipt").is_none());
            calls.fetch_add(1, Relaxed);
            entered.notify_one();
            release.notified().await;
            Ok(json!({"answer":"private answer"}))
        }
    }));
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let check = json!({"kind":"bot","op":op["op"]});
    assert_eq!(
        dispatch(&a, &s, "chat.check", &check).unwrap()["state"],
        "pending"
    );
    let duplicate = |_, _| async { panic!("duplicate delivery") };
    assert_eq!(
        sends::track(a.clone(), b.clone(), "bot", duplicate)
            .await
            .unwrap_err()
            .status(),
        StatusCode::CONFLICT
    );
    worker.abort();
    release.notify_one();
    for _ in 0..120 {
        if dispatch(&a, &s, "chat.check", &check).unwrap()["state"] == "accepted" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let receipt = dispatch(&a, &s, "chat.check", &check).unwrap();
    assert_eq!(receipt["state"], "accepted");
    let stored = get(&a.db(), &s.namespace, "send", "send-request-1").unwrap();
    assert!(!stored.to_string().contains("private"));
    assert!(sends::track(a.clone(), b.clone(), "bot", duplicate)
        .await
        .is_ok());
    assert!(sends::track(a.clone(), b.clone(), "files", duplicate)
        .await
        .is_err());
    assert!(dispatch(&a, &s, "chat.check", &json!({"kind":"files","op":op["op"]})).is_err());
    b["text"] = json!("different");
    assert!(sends::track(a.clone(), b.clone(), "bot", duplicate)
        .await
        .is_err());
    b["client_receipt"]["namespace"] = json!("other");
    assert!(sends::track(a.clone(), b, "bot", duplicate).await.is_err());
    assert_eq!(calls.load(Relaxed), 1);
}

#[tokio::test]
async fn send_receipt_reports_uncertain_and_checks_session() {
    let (_dir, app, s) = local();
    let op = json!({"op":"send-request-2","namespace":s.namespace,"epoch":s.epoch});
    let b = json!({"client_receipt":op,"session":"sid","text":"hello"});
    let failed = |_, _| async { Err(err(StatusCode::BAD_REQUEST, "incomplete")) };
    assert!(sends::track(app.clone(), b.clone(), "say", failed)
        .await
        .is_err());
    let check = json!({"kind":"say","session":"sid","op":op["op"]});
    assert_eq!(
        dispatch(&app, &s, "chat.check", &check).unwrap()["state"],
        "uncertain"
    );
    assert!(dispatch(
        &app,
        &s,
        "chat.check",
        &json!({"kind":"say","op":op["op"],"session":"other"})
    )
    .is_err());
    assert!(sends::track(app.clone(), b, "say", |_, _| async {
        panic!("unsafe repeat")
    })
    .await
    .is_err());
    let legacy = sends::track(app.clone(), json!({}), "say", |_, _| async {
        Ok(json!({"ok":true}))
    })
    .await;
    assert!(legacy.is_ok());
    assert_eq!(all(&app.db(), &s.namespace, "send").unwrap().len(), 1);
    assert_eq!(
        dispatch(
            &app,
            &s,
            "chat.check",
            &json!({"kind":"say","op":"send-request-3"})
        )
        .unwrap()["state"],
        "missing"
    );
}

#[tokio::test]
async fn send_receipt_pins_identity_until_dispatch() {
    for kind in ["bot", "files", "open", "say"] {
        let (_dir, app, s) = local();
        // A disabled skill takes the approval path without contacting a provider.
        crate::bot_memory::bind_history(&app.db()).unwrap();
        let skill = crate::bot_skills::create_text(
            &app,
            "scope-test",
            "test only",
            "return a note",
            "scope-test-op",
        )
        .unwrap();
        let text = format!("/{} private", skill["cmd"].as_str().unwrap());
        assert_eq!(
            crate::bot_skills::slash(&app.db(), &text).unwrap().1["on"],
            false
        );
        let op = "send-identity-test";
        let mut b = json!({"client_receipt":{"op":op,"namespace":s.namespace,"epoch":s.epoch},
                           "text":text,"project":"project-a","session":"session-a"});
        let (tx, rx) = tokio::sync::oneshot::channel();
        let response = sends::track(app.clone(), b.clone(), kind, move |a, request| async move {
            // Switch in an independent task after registration, before the handler obtains its stamp.
            let other = a.clone();
            let next = tokio::spawn(async move {
                let _lease = namespace::write_lease().await;
                let db = other.db();
                db.execute(
                    "UPDATE team_namespace_active SET epoch=epoch+1,
                    namespace_id=CASE WHEN ?1='bot' THEN namespace_id ELSE 'other' END WHERE id=1",
                    [kind],
                )
                .unwrap();
                namespace::active(&db).unwrap()
            })
            .await
            .unwrap();
            let model = crate::bot_chat::pi::files::stamp(&a).is_ok();
            let history = crate::bot_memory::namespace(&a.db()).is_ok();
            if kind == "bot" {
                let _ =
                    crate::bot_chat::send(&a, request["text"].as_str().unwrap(), &[], false).await;
            }
            let rows = a
                .db()
                .query_row("SELECT count(*) FROM bot_chat", [], |r| r.get::<_, i64>(0))
                .unwrap();
            tx.send((next, model, history, rows)).unwrap();
            Ok(json!({"ok":true}))
        })
        .await;
        assert_eq!(response.unwrap_err().status(), StatusCode::CONFLICT);
        let (next, model, history, rows) = rx.await.unwrap();
        assert_eq!(namespace::active(&app.db()).unwrap(), next);
        assert_eq!((model, history, rows), (false, false, 0), "{kind}");
        if kind == "bot" {
            let r = json!({"op":op,"kind":kind});
            assert_eq!(
                sends::check(&app.db(), &s.namespace, &r).unwrap()["state"],
                "uncertain"
            );
            b["client_receipt"]["epoch"] = json!(next.1);
            assert!(
                sends::track(app.clone(), b, kind, |_, _| async { panic!("stale retry") })
                    .await
                    .is_err()
            );
        } else {
            assert!(read(&app.db(), &next.0, "send", op).unwrap().is_none());
        }
    }
}

#[tokio::test]
async fn blocking_writes_keep_the_lease_and_sender_until_return() {
    let (_dir, app, mut stale) = local();
    let lease = namespace::shared_read_lease().await;
    let thread = std::thread::current().id();
    stale.epoch += 1;
    stale
        .sending(lease.blocking(&app, move |a| {
            assert_ne!(std::thread::current().id(), thread);
            assert!(namespace::check_sender(&a.db()).is_err());
        }))
        .await;
    // The sender belongs only to that call, even if the worker gets reused.
    lease
        .blocking(&app, |a| namespace::check_sender(&a.db()))
        .await
        .unwrap();

    let observed = Arc::downgrade(&lease);
    let (started, waiting) = tokio::sync::oneshot::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    let (done, finished) = tokio::sync::oneshot::channel();
    let waiter = tokio::spawn(async move {
        lease
            .blocking(&app, move |_| {
                started.send(()).unwrap();
                paused.recv_timeout(Duration::from_secs(5)).unwrap();
                done.send(()).unwrap();
            })
            .await;
    });
    waiting.await.unwrap();
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    assert!(observed.upgrade().is_some());
    resume.send(()).unwrap();
    finished.await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while observed.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
