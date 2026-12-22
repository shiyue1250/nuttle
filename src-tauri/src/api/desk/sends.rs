//! Send once and reconcile after the HTTP reply is lost. The original endpoints
//! still own authentication, validation, chat history and execution.
use super::*;
use sha2::{Digest, Sha256};
use std::future::Future;

fn target(kind: &str, b: &Value) -> ResultOf<String> {
    let to = match kind {
        "bot" | "files" => "",
        "open" => string(b, "project"),
        "say" => string(b, "session"),
        _ => return Err(denied()),
    };
    Ok(fingerprint(&json!([kind, to])))
}
fn signature(kind: &str, b: &Value) -> ResultOf<String> {
    let mut h = Sha256::new();
    h.update(kind.as_bytes());
    serde_json::to_writer(&mut h, b).map_err(store_error)?;
    Ok(hex::encode(h.finalize()))
}

fn visible(db: &Connection, ns: &str, row: &Value, kind: &str, b: &Value) -> ResultOf<Value> {
    if row["target"] != target(kind, b)? {
        return Err(denied());
    }
    let mut state = string(row, "state");
    if state == "pending"
        && (row["boot"] != inference::process_id()
            || row["epoch"] != namespace::active(db).map_err(|_| denied())?.1)
    {
        state = "uncertain";
    }
    let mut data = json!({"op":row["id"],"kind":kind,"state":state,"at":row["updated"]});
    if state == "accepted" && matches!(kind, "open" | "say") {
        let sid = if kind == "open" {
            string(row, "session")
        } else {
            string(b, "session")
        };
        let project = if kind == "open" {
            Some(string(b, "project"))
        } else {
            None
        };
        let scoped:bool=db.query_row(
          "SELECT EXISTS(SELECT 1 FROM agent_sessions s WHERE s.id=?1 AND (?2 IS NULL OR s.project=?2)
           AND (s.agent<>'pi' OR EXISTS (SELECT 1 FROM agent_pi_sessions x WHERE x.session=s.id AND x.namespace=?3)))",
            params![sid,project,ns],|r|r.get(0))?;
        if !scoped {
            return Err(denied());
        }
        if kind == "open" {
            data["session"] = json!(sid);
        }
    }
    Ok(data)
}

pub(super) fn check(db: &Connection, ns: &str, b: &Value) -> ResultOf<Value> {
    let op = id_of(b, "op")?;
    let kind = string(b, "kind");
    match read(db, ns, "send", &op)? {
        Some(row) => visible(db, ns, &row, kind, b),
        None => Ok(json!({"op":op,"state":"missing"})),
    }
}

enum Registration {
    New(Stamp, Value),
    Replay(Value),
}
fn register(
    app: &Shared,
    b: &Value,
    kind: &str,
    meta: &Value,
    hash: String,
) -> ResultOf<Registration> {
    let s = stamp(app, meta)?;
    let id = id_of(meta, "op")?;
    let db = app.db();
    s.check(&db).map_err(|_| denied())?;
    if let Some(row) = read(&db, &s.namespace, "send", &id)? {
        if row["signature"] != hash {
            return Err(conflict("发送编号已用于其他内容 / Send ID conflict"));
        }
        let result = visible(&db, &s.namespace, &row, kind, b)?;
        if result["state"] != "accepted" {
            return Err(conflict(
                "请先核对原发送记录 / Check the original send first",
            ));
        }
        return Ok(Registration::Replay(result));
    }
    let row = save(
        &db,
        &s.namespace,
        "send",
        json!({"id":id,"state":"pending","signature":hash,
       "target":target(kind,b)?,"epoch":s.epoch,"boot":inference::process_id()}),
    )?;
    Ok(Registration::New(s, row))
}

pub(in crate::api) async fn track<F, T>(app: Shared, mut b: Value, kind: &'static str, run: F) -> R
where
    F: FnOnce(Shared, Value) -> T + Send + 'static,
    T: Future<Output = Result<Value, Response>> + Send + 'static,
{
    let Some(meta) = b.as_object_mut().and_then(|o| o.remove("client_receipt")) else {
        return run(app, b).await.map(j);
    };
    let failed = |Failure(code, message)| err(code, message);
    // Registration and dispatch belong to one task. Disconnecting while the
    // database is busy must not leave a registered request without a handler.
    tokio::spawn(async move {
        let changed = || err(StatusCode::CONFLICT, "身份已变化 / Identity changed");
        let (s, mut row, b) = {
            let lease = namespace::shared_read_lease().await;
            let (registration, b) = lease
                .blocking(&app, move |a| {
                    let hash = signature(kind, &b)?;
                    Ok::<_, Failure>((register(a, &b, kind, &meta, hash)?, b))
                })
                .await
                .map_err(failed)?;
            match registration {
                Registration::Replay(v) => return Ok(j(v)),
                Registration::New(s, row) => (s, row, b),
            }
        };
        let initial = s.clone();
        store::with_db(&app, move |db| initial.check(db))
            .await
            .map_err(|_| changed())?;
        let response = s.sending(async { run(app.clone(), b).await }).await;
        if let Ok(v) = &response {
            row["state"] = json!("accepted");
            if kind == "open" {
                row["session"] = v["session"].clone();
            }
        } else {
            // A failed model call may already have written a question. Never infer non-delivery.
            row["state"] = json!("uncertain");
        }
        let lease = namespace::shared_read_lease().await;
        lease
            .blocking(&app, move |a| {
                let db = a.db();
                s.check(&db).map_err(|_| changed())?;
                save(&db, &s.namespace, "send", row).map_err(failed)?;
                response.map(j)
            })
            .await
    })
    .await
    .map_err(|_| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "请核对原发送记录 / Check delivery",
        )
    })?
}
