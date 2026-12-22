//! Explicit model checks, task diagnostics and a single retry for a rejected brief.
use super::*;

fn probe_error(reason: &str) -> Failure {
    let reason = reason.to_lowercase();
    let code = if ["401", "403", "api key", "unauthorized", "credential"]
        .iter()
        .any(|s| reason.contains(s))
    {
        "请核对模型凭据 / Check model credentials"
    } else if ["429", "quota", "rate limit", "额度", "余额"]
        .iter()
        .any(|s| reason.contains(s))
    {
        "请核对模型额度 / Check model quota"
    } else {
        "连接未确认 / Connection unconfirmed"
    };
    Failure(StatusCode::BAD_GATEWAY, code.into())
}

pub(super) async fn probe(app: &Shared, sender: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let cfg = {
        let scope = sender.clone();
        let request = b.clone();
        store::with_db(app, move |db| {
            scope.check(db).map_err(|_| denied())?;
            local_room(db, &scope.namespace, &request)?;
            Ok::<_, Failure>(crate::llm::config(db).ok())
        })
        .await?
    };
    if action == "task.test" && b["approved"] != true {
        return Err(denied());
    }
    let Some(cfg) = cfg else {
        return if action == "task.model" {
            Ok(json!({"model":null}))
        } else {
            Err(conflict("模型已改变 / Model changed"))
        };
    };
    let (target, providers) = crate::llm::pi_target(&cfg, "auto");
    let provider = string(&target, "provider");
    let model = format!("{provider}/{}", cfg.model);
    if action == "task.model" {
        return Ok(json!({"model":model}));
    }
    if b["model"] != model {
        return Err(conflict("模型已改变 / Model changed"));
    }
    // Only the fixed probe can leave the device, even if a caller passes a task or text.
    let args = json!({"provider":provider,"id":cfg.model,
        "system":"You are a connectivity check.","user":"Reply with exactly: ok"});
    let call = crate::bot_chat::pi::model::complete_for(app, sender, args, providers);
    let reply = tokio::time::timeout(std::time::Duration::from_secs(60), call)
        .await
        .map_err(|_| {
            Failure(
                StatusCode::GATEWAY_TIMEOUT,
                "连接超时 / Connection timeout".into(),
            )
        })?
        .map_err(|e| probe_error(&e))?;
    crate::llm::record_native_usage(provider, &cfg.model, &reply["usage"], "测试连接");
    let current = sender.clone();
    store::with_db(app, move |db| current.check(db))
        .await
        .map_err(|_| denied())?;
    if string(&reply, "text").trim().is_empty() {
        return Err(probe_error(""));
    }
    Ok(json!({"model":model,"ok":true}))
}

fn dispatches(db: &Connection, ns: &str) -> ResultOf<Vec<Value>> {
    let mut sql=db.prepare(
        "SELECT q.id,q.target_id,q.state,q.attempts,t.name,t.url,t.format,t.enabled,t.insights,q.body,j.id,j.title,
                r.scope,r.code,r.attempts,r.requested,q.created,q.sent_at
         FROM push_queue q JOIN push_targets t ON q.target_id=t.id
         JOIN insight_jobs j ON j.id=CAST(substr(q.ref,16,instr(substr(q.ref,16),'/')-1) AS INTEGER)
         LEFT JOIN push_failure_receipts r ON r.queue_id=q.id
         WHERE j.scenario='brief' AND q.event='insight' AND q.ref LIKE 'nuttle:insight/%/%'
         ORDER BY q.id DESC LIMIT 80")?;
    let rows=sql.query_map([],|r|{
        let target:i64=r.get(1)?;
        let state:String=r.get(2)?;
        let n:i64=r.get(3)?;
        let tag=crate::push::receipt_scope(ns,target,&r.get::<_,String>(5)?,&r.get::<_,String>(6)?,&r.get::<_,String>(9)?);
        let code=r.get::<_,Option<i64>>(13)?;
        let retry=state=="failed"&&r.get::<_,bool>(7)?&&r.get::<_,bool>(8)?
          &&r.get::<_,Option<String>>(12)?.as_deref()==Some(&tag)
          &&code.is_some_and(|c|(400..500).contains(&c)&&c!=408&&c!=429)
          &&r.get::<_,Option<i64>>(14)?==Some(n)&&r.get::<_,Option<i64>>(15)?==Some(0);
        let id:i64=r.get(0)?;
        let label:String=r.get(4)?;
        let key=retry.then(||fingerprint(&json!([id,target,label,n,tag])));
        Ok(json!({"id":id,"target":target,"state":state,"attempts":n,"name":label,"job":r.get::<_,i64>(10)?,
            "title":r.get::<_,String>(11)?,"approval":key,"code":if retry{code}else{None},"created":r.get::<_,i64>(16)?,"sent":r.get::<_,Option<i64>>(17)?}))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn review(db: &Connection, ns: &str, b: &Value) -> ResultOf<(Vec<Value>, String)> {
    let mut targets = crate::store::rows(
        db,
        "SELECT id,name,format,url FROM push_targets WHERE enabled=1 AND insights=1 ORDER BY id",
        [],
    )?;
    let approval = fingerprint(&json!([
        ns,
        b["time"],
        b["freqs"],
        b["revision"],
        crate::tasks::mode(db, "digest"),
        targets
    ]));
    for target in &mut targets {
        target.remove("url");
    }
    Ok((targets.into_iter().map(Value::Object).collect(), approval))
}

/// Only a dispatch in this namespace identifies the original prompt.
/// A file dispatch records the original length in UTF-16 units for the WebView.
fn question(db: &Connection, ns: &str, id: i64) -> ResultOf<Option<String>> {
    let rows=crate::store::rows(db,
        "SELECT u.body AS message, json_extract(a.body,'$.dispatch.length') AS size
           FROM bot_chat a JOIN bot_chat_scope sa ON sa.chat_id=a.id AND sa.namespace=?1
           JOIN bot_chat u ON u.id=json_extract(CASE WHEN json_valid(a.body) THEN a.body ELSE '{}' END,'$.dispatch.source')
           JOIN bot_chat_scope su ON su.chat_id=u.id AND su.namespace=?1
          WHERE a.role='assistant' AND u.role='user' AND u.id<a.id
            AND EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(a.body) THEN a.body ELSE '{}' END,'$.dispatch.tasks') WHERE value=?2)
            AND NOT EXISTS(SELECT 1 FROM bot_chat c JOIN bot_chat_scope sc ON c.id=sc.chat_id
                            WHERE sc.namespace=?1 AND c.role='user' AND c.id>u.id AND c.id<a.id)
          ORDER BY a.id LIMIT 2",params![ns,id])?;
    if rows.len() != 1 {
        return Ok(None);
    }
    let raw = rows[0].get("message").and_then(Value::as_str).unwrap_or("");
    let msg: Value = serde_json::from_str(raw).unwrap_or_default();
    let Some(text) = msg["content"].as_str() else {
        return Ok(None);
    };
    let mut prompt = text;
    if let Some(size) = rows[0].get("size").filter(|v| !v.is_null()) {
        let Some(n) = size.as_u64().filter(|n| *n > 0) else {
            return Ok(None);
        };
        let mut length = 0;
        let Some((end, _)) = text.char_indices().find(|(_, ch)| {
            let at = length == n;
            length += ch.len_utf16() as u64;
            at
        }) else {
            return Ok(None);
        };
        if !text[end..].starts_with("\n📎 ") {
            return Ok(None);
        }
        prompt = &text[..end];
    }
    let t = prompt.trim();
    Ok((!t.is_empty() && !t.starts_with('/') && clear_text(t).is_ok()).then(|| t.to_owned()))
}

fn omit_secrets(v: &mut Value) {
    match v {
        Value::String(text) if clear_text(text).is_err() => *v = Value::Null,
        Value::Array(items) => items.iter_mut().for_each(omit_secrets),
        Value::Object(obj) => obj.values_mut().for_each(omit_secrets),
        _ => (),
    }
}

pub(super) fn dispatch(db: &Connection, ns: &str, action: &str, b: &Value) -> ResultOf<Value> {
    match action {
        "task.inspect" => {
            let id = number(b, "id", 1, i64::MAX)?;
            let cards = crate::store::rows(
                db,
                &format!(
                    "SELECT *, EXISTS(SELECT 1 FROM bot_pi_runs r WHERE r.task_id=bot_tasks.id AND r.status='completed' AND r.table_ok=1) AS table_ok FROM bot_tasks WHERE id=?1 AND {}",
                    crate::tasks::MINE
                ),
                [id],
            )?;
            let row = cards.first().ok_or_else(missing)?;
            let mut card = crate::tasks::card_of(row);
            if card["origin"] == "chat"
                && card["kind"] == "custom"
                && !string(&card, "target").starts_with("sub:")
            {
                card["original"] = json!(question(db, ns, id)?);
            }
            omit_secrets(&mut card);
            Ok(card)
        }
        "digest.preview" => {
            let mut data = crate::digest::preview(db, b).map_err(|s| bad(&s))?;
            let (targets, approval) = review(
                db,
                ns,
                &json!({"time":b["time"],"freqs":b["freqs"],"revision":data["revision"]}),
            )?;
            data["targets"] = json!(targets);
            data["approval"] = json!(approval);
            data["deliveries"] = json!(dispatches(db, ns)?);
            omit_secrets(&mut data);
            Ok(data)
        }
        "digest.configure" => {
            if b["approved"] != true || !b["enabled"].is_boolean() || !b["revision"].is_i64() {
                return Err(denied());
            }
            let tx = db.unchecked_transaction()?;
            let (_, approval) = review(&tx, ns, b)?;
            if b["approval"] != approval || b["revision"] != crate::digest::config(&tx)["revision"]
            {
                return Err(conflict("简报计划或目标已更改，请重新预览 / Schedule or targets changed. Preview again."));
            }
            let next = if b["enabled"] == false {
                json!({"enabled":false,"revision":b["revision"]})
            } else {
                b.clone()
            };
            let result = crate::digest::save(&tx, &next).map_err(|s| bad(&s))?;
            tx.commit()?;
            Ok(result)
        }
        "digest.retry" => {
            if b["approved"] != true || !b["approval"].is_string() {
                return Err(denied());
            }
            let id = number(b, "id", 1, i64::MAX)?;
            let tx = db.unchecked_transaction()?;
            let row = dispatches(&tx, ns)?
                .into_iter()
                .find(|r| {
                    r["id"] == id && r["approval"] == b["approval"] && r["target"] == b["target"]
                })
                .ok_or_else(|| conflict("请先查明失败目标和回执 / Verify the rejection first"))?;
            let n = row["attempts"].as_i64().ok_or_else(missing)?;
            if tx.execute("UPDATE push_failure_receipts SET requested=?1 WHERE queue_id=?2 AND attempts=?3 AND requested=0",params![now(),id,n])?!=1||
                tx.execute("UPDATE push_queue SET state='pending',next_at=?1,last_error=NULL WHERE id=?2 AND state='failed' AND attempts=?3",params![now(),id,n])?!=1{
                return Err(conflict("回执已变化 / Receipt changed"))
            }
            tx.commit()?;
            Ok(json!({"id":id,"target":row["target"],"state":"pending"}))
        }
        _ => Err(denied()),
    }
}

#[cfg(test)]
#[test]
fn probe_error_is_redacted() {
    for (message, hint) in [
        ("401 private", "credentials"),
        ("quota private", "quota"),
        ("private", "unconfirmed"),
    ] {
        let error = probe_error(message);
        assert_eq!(error.0, StatusCode::BAD_GATEWAY);
        assert!(error.1.contains(hint));
        assert!(!error.1.contains("private"));
    }
}
