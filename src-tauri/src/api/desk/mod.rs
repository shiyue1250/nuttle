//! Personal, text-only collaboration. Receiving a prompt never grants access to tools.
use super::*;
use crate::enterprise::namespace::{self, Stamp};
use rusqlite::{Connection, OptionalExtension};
use std::collections::{BTreeSet, HashSet};

pub(crate) mod briefs;
mod deliveries;
mod diagnostics;
mod control;
mod capture_trace;
mod forwards;
mod inference;
mod jobs;
mod outbox;
mod peers;
mod rooms;
pub(super) mod sends;
pub(crate) use peers::receive;
#[cfg(test)]
mod tests;

#[derive(Debug)]
struct Failure(StatusCode, String);
type ResultOf<T> = Result<T, Failure>;
fn bad(reason: &str) -> Failure {
    Failure(StatusCode::BAD_REQUEST, reason.into())
}
fn conflict(reason: &str) -> Failure {
    Failure(StatusCode::CONFLICT, reason.into())
}
fn denied() -> Failure {
    Failure(
        StatusCode::FORBIDDEN,
        "当前范围不允许此操作 / Outside allowed scope".into(),
    )
}
fn missing() -> Failure {
    Failure(
        StatusCode::NOT_FOUND,
        "记录不存在 / Record unavailable".into(),
    )
}
fn store_error(_: impl std::fmt::Display) -> Failure {
    Failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        "无法保存或读取本机记录 / Local storage unavailable".into(),
    )
}
impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        store_error(e)
    }
}
fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn text(v: &Value, key: &str, max: usize) -> ResultOf<String> {
    let s = string(v, key).trim();
    if s.is_empty() || s.len() > max || s.contains('\0') {
        return Err(bad("请核对内容和长度 / Check required fields and length"));
    }
    Ok(s.into())
}
fn optional(v: &Value, key: &str, max: usize) -> ResultOf<String> {
    if v[key].is_null() || v[key] == "" {
        return Ok(String::new());
    }
    text(v, key, max)
}
fn number(v: &Value, key: &str, lo: i64, hi: i64) -> ResultOf<i64> {
    v[key]
        .as_i64()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| bad("数值超出范围 / Value outside range"))
}
fn id_of(v: &Value, key: &str) -> ResultOf<String> {
    let id = text(v, key, 96)?;
    if id.len() < 12
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(bad("无效编号 / Invalid identifier"));
    }
    Ok(id)
}
fn digest(s: &str) -> String {
    crate::bot_chat::pi::files::digest(s.as_bytes())
}
fn fingerprint(v: &Value) -> String {
    digest(&v.to_string())
}
fn clear_text(s: &str) -> ResultOf<()> {
    let lower = s.to_ascii_lowercase();
    let folded: String = lower
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '_' | '-'))
        .collect();
    if lower.contains("private key-----")
        || lower.contains("bearer ")
        || [
            "apikey",
            "password",
            "accesstoken",
            "authorization",
            "clientsecret",
            "refreshtoken",
            "密码",
            "密钥",
        ]
        .iter()
        .any(|key| folded.contains(&format!("{key}=")) || folded.contains(&format!("{key}:")))
        || lower.match_indices("sk-").any(|(i, _)| {
            lower[i + 3..]
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == b'-')
                .count()
                >= 12
        })
    {
        return Err(bad("请先移除凭据 / Remove credentials first"));
    }
    Ok(())
}
fn ensure_version(b: &Value, d: &Value) -> ResultOf<()> {
    if b["rev"].as_i64().is_none() || b["rev"] != d["rev"] {
        return Err(conflict(
            "记录已更新，请刷新后核对 / Record changed. Refresh and review.",
        ));
    }
    Ok(())
}
fn room(b: &Value) -> ResultOf<String> {
    let r = text(b, "room", 350)?;
    if r == "personal"
        || r.strip_prefix("project:")
            .is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
    {
        Ok(r)
    } else {
        Err(bad("请先选择会话 / Select a conversation"))
    }
}
/// A stale project tab must not restore a conversation after access changes.
fn room_allowed(db: &Connection, ns: &str, key: &str) -> ResultOf<bool> {
    if key == "personal" {
        return Ok(true);
    }
    let Some((pid, raw)) = key.strip_prefix("project:").and_then(|s| s.split_once(':')) else {
        return Ok(false);
    };
    let Ok(pid) = pid.parse::<i64>() else {
        return Ok(false);
    };
    let mut bytes = raw.as_bytes().iter().copied();
    let mut decoded = Vec::new();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            decoded.push(b);
            continue;
        }
        let Some(a) = bytes.next().and_then(|c| (c as char).to_digit(16)) else {
            return Ok(false);
        };
        let Some(b) = bytes.next().and_then(|c| (c as char).to_digit(16)) else {
            return Ok(false);
        };
        decoded.push((16 * a + b) as u8);
    }
    let Ok(sid) = String::from_utf8(decoded) else {
        return Ok(false);
    };
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM agent_sessions s JOIN agent_projects a ON s.project=a.id
        JOIN work_projects p ON a.project_id=p.id WHERE p.id=?1 AND s.id=?2 AND (s.agent<>'pi' OR EXISTS
        (SELECT 1 FROM agent_pi_sessions x WHERE x.session=s.id AND x.namespace=?3)))",
        params![pid,sid,ns],|r|r.get(0))?)
}
fn local_room(db: &Connection, ns: &str, b: &Value) -> ResultOf<String> {
    let key = room(b)?;
    if !room_allowed(db, ns, &key)? {
        return Err(denied());
    }
    Ok(key)
}
fn read(db: &Connection, ns: &str, kind: &str, id: &str) -> ResultOf<Option<Value>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT body FROM bot_desk WHERE namespace=? AND kind=? AND id=?",
            params![ns, kind, id],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|x| serde_json::from_str(&x).map_err(store_error))
        .transpose()
}
fn get(db: &Connection, ns: &str, kind: &str, id: &str) -> ResultOf<Value> {
    read(db, ns, kind, id)?.ok_or_else(missing)
}
fn all(db: &Connection, ns: &str, kind: &str) -> ResultOf<Vec<Value>> {
    let mut stmt = db.prepare(
        "SELECT body FROM bot_desk WHERE namespace=? AND kind=? ORDER BY updated DESC,rowid DESC",
    )?;
    let rows = stmt.query_map(params![ns, kind], |r| r.get::<_, String>(0))?;
    rows.map(|r| serde_json::from_str(&r?).map_err(store_error))
        .collect()
}
fn save(db: &Connection, ns: &str, kind: &str, mut d: Value) -> ResultOf<Value> {
    let rev = d["rev"].as_i64().unwrap_or(0);
    let at = now();
    d["updated"] = json!(at);
    d["rev"] = json!(rev + 1);
    let id = id_of(&d, "id")?;
    let body = d.to_string();
    if body.len() > 12 * 1024 * 1024 {
        return Err(bad(
            "记录过大，请另开话题 / Record too large. Start another thread.",
        ));
    }
    let n = if rev == 0 {
        db.execute("INSERT INTO bot_desk(namespace,kind,id,rev,updated,body) VALUES (?,?,?,1,?,?) ON CONFLICT DO NOTHING",params![ns,kind,id,at,body])?
    } else {
        db.execute("UPDATE bot_desk SET body=?, rev=rev+1,updated=? WHERE namespace=? AND kind=? AND id=? AND rev=?",params![body,at,ns,kind,id,rev])?
    };
    if n != 1 {
        return Err(conflict(
            "记录已变化，请重新核对 / Record changed. Review again.",
        ));
    }
    Ok(d)
}
/// Resolve each member inside the caller's personal space. No tool grants are inherited.
pub(super) fn workflow_member(
    app: &Shared,
    ns: &str,
    b: &Value,
) -> Result<(Value, crate::llm::Cfg), Response> {
    let resolve = || -> ResultOf<(Value, crate::llm::Cfg)> {
        let selected = &b["member"];
        let (room, m, cfg) = {
            let db = app.db();
            let room = local_room(&db, ns, b)?;
            let m = get(&db, ns, "member", &id_of(selected, "id")?)?;
            if m["enabled"] != true || m["rev"] != selected["rev"] {
                return Err(bad("成员已变化或停用，请重新建立试跑 / Member changed or disabled. Create a new run."));
            }
            let cfg = inference::config(&db, string(&m, "model"))?;
            (room, m, cfg)
        };
        let instructions = inference::role(app, &m)?;
        clear_text(&instructions)?;
        let mut data = json!({"id":m["id"],"name":m["name"],"rev":m["rev"],"model":m["model"],"room":room,"instructions":instructions});
        let approval = fingerprint(&json!([ns, data]));
        data["approval"] = json!(approval);
        if b["action"] == "start" {
            let text = text(b, "text", 65536)?;
            clear_text(&text)?;
            if selected["approval"] != data["approval"]
                || !text.starts_with(&format!("{instructions}\n\n"))
            {
                return Err(bad(
                    "成员或指令已改变，请重新核对 / Member or instructions changed. Check again.",
                ));
            }
        }
        Ok((data, cfg))
    };
    resolve().map_err(|Failure(code, msg)| err(code, msg))
}
fn stamp(app: &Shared, b: &Value) -> ResultOf<Stamp> {
    let s = crate::bot_chat::pi::files::stamp(app).map_err(|_| denied())?;
    if b["namespace"] != s.namespace || b["epoch"] != s.epoch {
        return Err(conflict("身份已变化 / Identity changed"));
    }
    Ok(s)
}
pub(super) async fn handle(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if string(&b, "action").starts_with("outbox.") {
        return outbox::handle(app, b).await;
    }
    let lease = namespace::shared_read_lease().await;
    let action = string(&b, "action");
    let result = if action.starts_with("peer.") || matches!(action, "task.model" | "task.test") {
        let (scope, b) = lease.blocking(&app, move |a| (stamp(a, &b), b)).await;
        let action = string(&b, "action");
        drop(lease);
        match scope {
            Err(e) => Err(e),
            Ok(s) if action.starts_with("peer.") => peers::dispatch(&app, &s, action, &b).await,
            Ok(s) => diagnostics::probe(&app, &s, action, &b).await,
        }
    } else {
        lease
            .blocking(&app, move |a| {
                let s = stamp(a, &b)?;
                dispatch(a, &s, string(&b, "action"), &b)
            })
            .await
    };
    result.map(j).map_err(|Failure(code, msg)| err(code, msg))
}
fn dispatch(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let ns = &s.namespace;
    match action {
        "skill.create" => {
            if b["approved"] != true {
                return Err(denied());
            }
            let name = text(b, "name", 120)?;
            let desc = text(b, "description", 500)?;
            let body = text(b, "text", 60_000)?;
            clear_text(&format!("{name}\n{desc}\n{body}"))?;
            crate::bot_skills::create_text(app, &name, &desc, &body, &id_of(b, "op")?)
                .map_err(|e| bad(&e))
        }
        "control.folders" | "control.check" | "control.scan" | "control.remove" | "control.detach" => {
            control::dispatch(app, s, action, b)
        }
        "capture.list" | "capture.inspect" | "capture.retry" | "capture.clear" | "capture.undo" => {
            capture_trace::dispatch(app, s, action, b)
        }
        "forward.list" | "forward.read" | "forward.watch" => {
            forwards::dispatch(app, ns, action, b)
        }
        "room.timeline" | "room.note" | "room.handoff" | "room.answer" | "room.resend" => {
            rooms::dispatch(&app.db(), ns, action, b)
        }
        "load" => {
            let me = crate::feedback::install_id(&app.db());   // 没有编号时要写一个，之后全是读
            let db = app.reader().map_err(store_error)?;
            let scope = local_room(&db, ns, b)?;
            let members = all(&db, ns, "member")?;
            let crews = all(&db, ns, "crew")?;
            let jobs = jobs::summaries(&db, ns, Some(&scope))?;
            let (rules, inbox) = peers::summary(&db, ns)?;
            let models = inference::models(&db);
            let templates = all(&db, ns, "template")?;
            let mut skills = crate::bot_skills::list(&db, false);
            let skills: Vec<_> = skills["items"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter(|v| v["on"] == true && v["id"] != "builtin:profile")
                .map(|x| json!({"id":x["id"],"name":x["name"]}))
                .collect();
            Ok(
                json!({"me":me,"members":members,"crews":crews,"jobs":jobs,"templates":templates,
                "devices":peers::devices(&db),"policies":rules,"inbox":inbox,"skills":skills,"models":models}),
            )
        }
        "recent" => {
            let db = app.db();
            let pending:i64=db.query_row("SELECT COUNT(*) FROM bot_desk WHERE namespace=?1 AND ((kind='policy' AND json_extract(body,'$.pending')=1) OR (kind='inbox' AND json_extract(body,'$.state') IN ('waiting','review','unknown')))",[ns],|r|r.get(0))?;
            Ok(json!({"jobs":jobs::summaries(&db,ns,None)?,"pending":pending}))
        }
        "chat.check" => sends::check(&app.db(), ns, b),
        "brief.open" | "brief.preview" | "brief.read" | "brief.run" | "brief.plan" => {
            briefs::dispatch(app, ns, action, b)
        }
        "task.inspect" | "digest.preview" | "digest.configure" | "digest.retry" => {
            diagnostics::dispatch(&app.db(), ns, action, b)
        }
        "delivery.submit" | "delivery.sources" => deliveries::dispatch(&app.db(), ns, action, b),
        "member.save" => {
            let skill = optional(b, "skill", 180)?;
            let (key, skill_name) = if skill.is_empty() {
                (String::new(), String::new())
            } else {
                let (name, source) = inference::skill(app, &skill)?;
                (digest(&source), name)
            };
            let db = app.db();
            let id = id_of(b, "id")?;
            let name = text(b, "name", 96)?;
            let role = text(b, "role", 2000)?;
            let model = text(b, "model", 240)?;
            clear_text(&format!("{name}\n{role}"))?;
            if name.chars().any(|c| c.is_control() || c == '@') {
                return Err(bad("请核对成员名称 / Invalid member name"));
            }
            inference::config(&db, &model)?;
            let rev = number(b, "rev", 0, i32::MAX as i64)?;
            let doc = json!({"id":id,"name":name,"role":role,"model":model,"skill":skill,"skillName":skill_name,"digest":key,"enabled":false,"rev":rev});
            if all(&db, ns, "member")?
                .iter()
                .any(|m| m["id"] != id && string(m, "name").to_lowercase() == name.to_lowercase())
            {
                return Err(conflict("成员重名 / Member name already used"));
            }
            save(&db, ns, "member", doc)
        }
        "member.enable" => {
            let db = app.db();
            let mut m = get(&db, ns, "member", &id_of(b, "id")?)?;
            ensure_version(b, &m)?;
            if b["enabled"] == true {
                let probe = get(&db, ns, "job", &id_of(b, "probe")?)?;
                if probe["probe"] != true
                    || probe["branches"][0]["member"] != m["id"]
                    || probe["branches"][0]["profileRev"] != m["rev"]
                    || probe["branches"][0]["state"] != "accepted"
                {
                    return Err(denied());
                }
                m["tested"] = probe["id"].clone();
            }
            m["enabled"] = json!(b["enabled"] == true);
            save(&db, ns, "member", m)
        }
        "crew.save" => {
            let db = app.db();
            let members = b["members"]
                .as_array()
                .filter(|m| !m.is_empty() && m.len() <= 12)
                .ok_or_else(|| bad("请选择 1–12 位成员 / Select 1–12 members"))?;
            let mut unique = HashSet::new();
            for key in members {
                let id = key.as_str().ok_or_else(denied)?;
                if !unique.insert(id) || get(&db, ns, "member", id)?["enabled"] != true {
                    return Err(denied());
                }
            }
            if !members.contains(&b["lead"]) {
                return Err(bad("请选择组内负责人 / Select a lead from the group"));
            }
            let name = text(b, "name", 120)?;
            let id = id_of(b, "id")?;
            if all(&db, ns, "crew")?
                .iter()
                .any(|x| x["name"] == name && x["id"] != id)
            {
                return Err(conflict("工作组重名 / Group name already used"));
            }
            save(
                &db,
                ns,
                "crew",
                json!({"id":id,"name":name,"members":members,"lead":b["lead"],"all":b["all"]==true,"rev":number(b,"rev",0,i32::MAX as i64)?}),
            )
        }
        "template.save" => {
            if b["approved"] != true {
                return Err(denied());
            }
            let name = text(b, "name", 150)?;
            let body = text(b, "text", 60000)?;
            clear_text(&format!("{name}\n{body}"))?;
            save(
                &app.db(),
                ns,
                "template",
                json!({"id":id_of(b,"id")?,"name":name,"text":body,"flow":b["flow"]==true,"rev":number(b,"rev",0,i32::MAX as i64)?}),
            )
        }
        // 工作流程本（流程、版本、试跑、组内固定版本）：原来只在浏览器 localStorage，换会话 / 换机器就没了。
        // 按会话键存一份，rev 防并发覆盖；界面仍先写本机，再推到这里
        "flowbook.get" | "flowbook.put" => {
            let key = text(b, "key", 400)?;
            let id = format!("fb-{}", &hex::encode(<sha2::Sha256 as sha2::Digest>::digest(key.as_bytes()))[..32]);
            if action == "flowbook.get" {
                return Ok(match read(&app.db(), ns, "flowbook", &id)? {
                    Some(v) => json!({"book":v["book"],"rev":v["rev"]}),
                    None => json!({"book":null,"rev":0}),
                });
            }
            if !b["book"].is_object() {
                return Err(bad("流程记录格式错误 / Invalid workflow record"));
            }
            let d = save(&app.db(), ns, "flowbook", json!({"id":id,"key":key,"book":b["book"],"rev":number(b,"rev",0,i32::MAX as i64)?}))?;
            Ok(json!({"rev":d["rev"]}))
        }
        "template.delete" | "crew.delete" => {
            let kind = action.split('.').next().unwrap_or("");
            if app.db().execute(
                "DELETE FROM bot_desk WHERE namespace=? AND kind=? AND id=? AND rev=?",
                params![
                    ns,
                    kind,
                    id_of(b, "id")?,
                    number(b, "rev", 1, i32::MAX as i64)?
                ],
            )? != 1
            {
                return Err(missing());
            }
            Ok(json!({"ok":true}))
        }
        _ => jobs::dispatch(app, s, action, b),
    }
}
