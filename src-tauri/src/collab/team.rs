//! 团队（第一期、第二期）。
//! 每个人本机的数据仍归自己：分享人把一件在做 / 一个知识主题 / 自己的收藏 / 关注清单的投影加密后放官网，
//! 参与人的电脑取回解开、存进 team_cache。不整库共享，不带原话（有争议时按条申请、提出人那台同意才出示）。
//! 第二期协作：每样共享只有主人那台写版本；别人改状态、派单、交回、验收、知悉、申请看原话都写成改动（密文）追加到官网，
//! 主人那台按条核权限、应用到自己本机的在做，再放一个并进了这些改动的新版本。主人不在线时，别人那边先按改动显示、标「等确认」。
//! 成员可以把自己的在做并进别人的团队项目：成为这个项目的一部分，主人是自己，参与人跟着团队项目。
//! 钥匙：团队钥匙加密名字与团队资料，按每个成员每台电脑的公钥包；项目钥匙每放一个版本换一把，只包给当时参与人的电脑，
//! 没并进的改动也用当前版本的钥匙（官网保证：放新版本前必须并完）。
//! 电脑的密钥对复用多端同步那对（carry:<安装编号>:device），不往钥匙串加新条目。
//! 各台电脑的公钥以官网登记的为准，不做两边核对数字（同意）：防得住官网数据被偷看，防不住官网自己在登记时换公钥

use std::collections::{HashMap, HashSet};

use base64::Engine;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use x25519_dalek::StaticSecret;

use crate::carry;
use crate::insights::cut;
use crate::store::{self, now, Shared};

#[path="team_access.rs"]
mod access_requests;
#[path="team_documents.rs"]
mod documents;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// 当前团队服务尚未部署匹配的接口。
const OLD: &str = "团队服务尚未升级，请稍后重试";
/// 做完了的状态：派给我的、等验收的都不再算
const FINISHED: [&str; 6] = ["delivered", "accepted", "done", "dropped", "resolved", "noted"];
/// 共享的种类：src 的前缀 → 官网的 kind
const KINDS: [&str; 4] = ["project", "topic", "favs", "follows"];

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// 后台一轮与界面上的操作可能同时来：一次只跑一轮
static ROUND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 官网推来「团队有变化」（carry.rs 的推送通道）、或者界面要立刻刷新
pub fn wake() {
    WAKE.notify_one();
    crate::team_sources::wake();
}

// ── 本机存的：设置 teams = 官网名单 {me, teams, invites} + {at, err, keyed: {团队: 有没有团队钥匙}}；
//    设置 team_shares = 我共享出去的 {"project:<在做编号>" | "topic:<主题编号>" | "favs:0" | "follows:0": {team, obj, members, parent, h, ver, seq}}
//    （seq = 别人的改动应用到第几条） ──

fn saved(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "teams", "{}")).unwrap_or_else(|_| json!({}))
}

fn save(db: &Connection, v: &Value) {
    let _ = store::set_setting(db, "teams", &v.to_string());
}

fn shares(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, "team_shares", "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// 事项派给 AI（任务 133 第 4 步）。本机自己的事项：看本机最近一个为它开的会话；
/// 别人的团队事项：会话开在本机，`team_ai_runs` 记 会话 → 哪条事项，每轮状态变了发一条 ai 改动，负责人那台记进 team_items、随版本给所有人
fn ai_runs(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, "team_ai_runs", "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

pub fn ai_link(db: &Connection, session: &str, t: &Value, agent: &str) -> Result<(), String> {
    let (Some(team), Some(obj), Some(item)) = (t["team"].as_str(), t["obj"].as_str(), t["item"].as_i64()) else { return Err("团队事项参数不正确".into()) };
    let mut all = ai_runs(db);
    all.insert(session.into(), json!({ "sid": session, "team": team, "obj": obj, "item": item, "agent": cut(agent, 30), "sent": "" }));
    store::set_setting(db, "team_ai_runs", &Value::Object(all).to_string()).map_err(|e| e.to_string())
}

/// 会话现在是 live（在跑）/ wait（等人批准）/ done，和最后动的时间；会话没了 None
fn ai_state(db: &Connection, session: &str) -> Option<(&'static str, i64)> {
    db.query_row(
        "SELECT st, updated, (SELECT COUNT(*) FROM agent_asks a WHERE a.session=s.id AND a.result IS NULL) FROM agent_sessions s WHERE id=?1",
        [session],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
    )
    .ok()
    .map(|(st, at, asks)| (if asks > 0 { "wait" } else if matches!(st.as_str(), "running" | "waiting") { "live" } else { "done" }, at))
}

/// 本机事项最近一个会话：(哪个 AI, 状态, 时间)
fn local_ai(db: &Connection, item: i64) -> Option<(String, &'static str, i64)> {
    let (sid, agent): (String, String) = db.query_row("SELECT id, agent FROM agent_sessions WHERE item_id=?1 ORDER BY updated DESC LIMIT 1", [item], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
    ai_state(db, &sid).map(|(st, at)| (agent, st, at))
}

async fn ai_sync(app: &Shared, base: &str, tok: &str) {
    let runs = ai_runs(&app.db());
    for (sid, r) in runs {
        let (team, obj) = (r["team"].as_str().unwrap_or(""), r["obj"].as_str().unwrap_or(""));
        for x in r["runs"].as_array().into_iter().flatten() {
            let op = json!({ "k": "ai_run", "item": r["item"], "agent": r["agent"], "ok": x["ok"], "note": x["note"], "tokens": x["tokens"], "at": x["at"] });
            if send_op(app, base, tok, team, obj, op).await.is_err() {
                break;
            }
            let db = app.db();
            let mut all = ai_runs(&db);
            if let Some(a) = all.get_mut(&sid).and_then(|a| a["runs"].as_array_mut()) {
                a.retain(|y| y["at"] != x["at"]);
            }
            let _ = store::set_setting(&db, "team_ai_runs", &Value::Object(all).to_string());
        }
        let st = ai_state(&app.db(), &sid).map_or("done", |x| x.0);
        if r["sent"] == st {
            continue;
        }
        let op = json!({ "k": "ai", "item": r["item"], "agent": r["agent"], "to": st, "at": now() });
        if send_op(app, base, tok, r["team"].as_str().unwrap_or(""), r["obj"].as_str().unwrap_or(""), op).await.is_ok() {
            let db = app.db();
            let mut all = ai_runs(&db);
            if ai_state(&db, &sid).is_none() {
                all.remove(&sid);
            } else if let Some(x) = all.get_mut(&sid) {
                x["sent"] = json!(st);
            }
            let _ = store::set_setting(&db, "team_ai_runs", &Value::Object(all).to_string());
        }
    }
}

/// 交回的成品正文上限（字）：一条改动的密文上限 16 KB，中文一字 3 字节
pub const DOC_MAX: usize = 3000;

/// 一条 AI 运行记录（进 team_items 的改动记录）：谁的哪个 AI、用量、失败原因
fn run_rec(by: Value, at: i64, x: &Value) -> Value {
    let note = cut(x["note"].as_str().unwrap_or(""), 200);
    json!({ "k": "ai_run", "by": by, "at": at, "ok": note.is_empty(), "note": note, "agent": cut(x["agent"].as_str().unwrap_or(""), 30), "tokens": x["tokens"].as_u64() })
}

/// 本机这件事项所在的在做共享着：那样共享的 obj
fn shared_obj(db: &Connection, item: i64) -> Option<String> {
    let pid: i64 = db.query_row("SELECT project_id FROM work_items WHERE id=?1", [item], |r| r.get(0)).ok()?;
    shares(db).get(&format!("project:{pid}"))?["obj"].as_str().map(String::from)
}

/// 每轮 AI 跑完（agent.rs 的 done / error，另起线程调）：本机事项、项目共享着 → 记进 team_items 的改动记录，随版本给团队；
/// 别人的团队事项（team_ai_runs 里有）→ 攒着，下一轮 ai_sync 发给负责人。跟团队无关的会话直接返回，不读用量
pub fn run_note(app: &Shared, session: &str, err: &str) {
    let (agent, native, item) = {
        let db = app.db();
        let Ok(r) = db.query_row("SELECT agent, COALESCE(native,''), item_id FROM agent_sessions WHERE id=?1", [session], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?))) else { return };
        let local = r.2.and_then(|i| shared_obj(&db, i));
        if local.is_none() && !ai_runs(&db).contains_key(session) {
            return;
        }
        r
    };
    let x = json!({ "agent": agent, "note": err, "tokens": crate::projects::session_tokens(&agent, &native), "at": now() });
    let db = app.db();
    if let Some((item, obj)) = item.and_then(|i| Some((i, shared_obj(&db, i)?))) {
        let mut t = titem(&db, &obj, item);
        log_push(&mut t, run_rec(saved(&db)["me"].clone(), now(), &x));
        let _ = titem_save(&db, &obj, item, &t);
        return;
    }
    let mut all = ai_runs(&db);
    if let Some(r) = all.get_mut(session) {
        if !r["runs"].is_array() {
            r["runs"] = json!([]);
        }
        r["runs"].as_array_mut().expect("刚设成数组").push(x);
        let _ = store::set_setting(&db, "team_ai_runs", &Value::Object(all).to_string());
    }
}

/// 本机确认了 AI 的交回（platforms 的 hand_back）：这条事项所在的在做共享着，就把总结、链接、成品记进团队事项，别人能直接打开
pub fn local_hand_back(db: &Connection, p: &Value) {
    let Some(item) = p["item"].as_i64() else { return };
    let Some(obj) = shared_obj(db, item) else { return };
    let mut t = titem(db, &obj, item);
    let links: Vec<Value> = p["links"].as_array().into_iter().flatten().filter_map(Value::as_str).take(10).map(|l| json!(l)).collect();
    t["hand_back"] = json!({ "summary": cut(p["summary"].as_str().unwrap_or(""), 2000), "links": links, "doc": cut(p["doc"].as_str().unwrap_or(""), DOC_MAX), "by": saved(db)["me"], "at": now() });
    let _ = titem_save(db, &obj, item, &t);
}

/// 本机这件在做并进了哪个团队项目：它的 team_project 引用。成员在团队项目上开的 AI 会话就开在这份里（任务 133 第 2 步），
/// AI 读这份时顺带拿到整个团队项目的引用
pub fn part_of(db: &Connection, id: i64) -> Option<String> {
    crate::enterprise::session::validate_realm(db).ok()?;
    let sh = shares(db);
    let e = sh.get(&format!("project:{id}"))?;
    let (namespace, _) = crate::enterprise::namespace::active(db).ok()?;
    Some(format!("{namespace}/{}/{}", e["team"].as_str()?, e["parent"].as_str()?))
}

fn save_shares(db: &Connection, m: &Map<String, Value>) {
    let _ = store::set_setting(db, "team_shares", &Value::Object(m.clone()).to_string());
}

pub(crate) fn corporate_projection(db:&Connection,team:&str,obj:&str,project:i64,user:i64)->Result<Value,String> {
    let src=format!("project:{project}");let mapping=shares(db);let sh=mapping.get(&src).ok_or("个人项目尚未共享到该团队")?;
    if sh["team"]!=team||sh["obj"]!=obj||sh["mode"]=="enterprise" {return Err("个人项目共享范围已改变，请重新预览".into())}
    let owner=db.query_row("SELECT owner FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND readable=1",params![team,obj],|r|r.get::<_,i64>(0)).map_err(|_|"没有可转换的共享项目")?;
    if owner!=user{return Err("仅原来源负责人可以转换".into())}
    let state=saved(db);let nick=state["teams"].as_array().into_iter().flatten().find(|t|t["id"]==team).and_then(|t|t["members"].as_array()).and_then(|ms|ms.iter().find(|m|m["user"]==user)).and_then(|m|m["nick"].as_str()).unwrap_or("").to_owned();
    let (_,mut d)=projection(db,&src,&nick,Some(obj)).ok_or("个人项目已不存在")?;
    for item in d["items"].as_array_mut().ok_or("项目事项不正确")? {item.as_object_mut().map(|m|m.remove("reveals"));item["quotes"]=json!(0);}
    let status=if d["status"]=="done" {json!("completed")}else{d["status"].clone()};
    Ok(json!({"name":d["name"],"goal":d["goal"],"status":status,"items":d["items"]}))
}
pub(crate) fn mark_corporate_conversion(db:&Connection,src:&str,team:&str,obj:&str)->Result<(),String> {
    let mut all=shares(db);
    if let Some(sh)=all.get_mut(src).filter(|s|s["team"]==team&&s["obj"]==obj){sh["mode"]=json!("enterprise");store::set_setting(db,"team_shares",&Value::Object(all).to_string()).map_err(|e|e.to_string())?;}
    Ok(())
}
pub(crate) fn mark_cached_corporate_conversions(db:&Connection,team:&str)->Result<(),String> {
    let mut all=shares(db);let mut changed=false;
    for sh in all.values_mut().filter(|s|s["team"]==team){
        let oid=sh["obj"].as_str().unwrap_or("");
        if db.query_row("SELECT EXISTS(SELECT 1 FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND authority='enterprise' AND readable=1)",params![team,oid],|r|r.get::<_,bool>(0)).map_err(|e|e.to_string())? {sh["mode"]=json!("enterprise");changed=true;}
    }
    if changed {store::set_setting(db,"team_shares",&Value::Object(all).to_string()).map_err(|e|e.to_string())?;}Ok(())
}

/// 推送通道要不要为团队连着：加入了团队就连（多端同步关着也连），邀请靠后台每 30 分钟一轮与打开团队页时取
pub(crate) fn live(db: &Connection) -> bool {
    saved(db)["teams"].as_array().is_some_and(|t| !t.is_empty())
}

fn hash(v: &Value) -> String {
    hex::encode(&Sha256::digest(v.to_string().as_bytes())[..8])
}

fn pub32(v: &Value) -> Option<[u8; 32]> {
    B64.decode(v.as_str()?).ok()?.try_into().ok()
}

fn open_json(key: &[u8; 32], ct: &Value) -> Option<Value> {
    serde_json::from_slice(&carry::unpack(key, ct.as_str()?).ok()?).ok()
}

fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

async fn call(base: &str, tok: &str, op: &str, mut body: Value) -> Result<Value, String> {
    body["token"] = json!(tok);
    let (s, v) = crate::enterprise::transport::post(base, &format!("/api/v1/team/{op}"), body).await.map_err(|e|if e.status==503{OLD.to_string()}else{e.message})?;
    match s {
        200 => Ok(v),
        // 旧官网没有这些路径：回的是网页不是 JSON（account::call 换成了「登录服务返回 HTTP 404」）
        404 if v["error"].as_str().is_none_or(|e| e.starts_with("登录服务返回 HTTP")) => Err(OLD.into()),
        _ => Err(crate::account::fail(&v, &format!("团队服务返回 HTTP {s}"))),
    }
}

// ── 共享出去的投影：不带原话 ──

/// 不是公开网页的来源（微信、邮件、飞书、企业微信、钉钉、本机文件）：出处只留编号与时间，去掉原话。
/// 方案写的是去掉微信原话（同多端同步）；团队是给别人看，其余私人来源一并去掉
fn private_source(p: &str) -> bool {
    p.starts_with("wechat") || p.contains("local") || matches!(p, "mail" | "mailbot" | "feishu" | "wecom" | "dingtalk" | "folder" | "folders" | "file" | "files")
}

fn titem_empty() -> Value {
    json!({ "assignee": null, "acks": [], "hand_back": null, "reveals": [], "log": [] })
}

/// 主人这台记的团队状态（team_items）：派给谁、谁知悉了、交回的结果、出示过的原话、团队里的改动记录
fn titem(db: &Connection, obj: &str, item: i64) -> Value {
    db.query_row("SELECT assignee, acks, hand_back, reveals, log, ai FROM team_items WHERE obj_id=?1 AND item_id=?2", params![obj, item], |r| {
        Ok(json!({ "assignee": r.get::<_, Option<i64>>(0)?, "acks": parse(&r.get::<_, String>(1)?), "hand_back": r.get::<_, Option<String>>(2)?.map(|s| parse(&s)).unwrap_or(Value::Null),
                   "reveals": parse(&r.get::<_, String>(3)?), "log": parse(&r.get::<_, String>(4)?), "ai": r.get::<_, Option<String>>(5)?.map(|s| parse(&s)).unwrap_or(Value::Null) }))
    })
    .unwrap_or_else(|_| titem_empty())
}

fn titem_save(db: &Connection, obj: &str, item: i64, v: &Value) -> Result<(), String> {
    let arr = |k: &str| if v[k].is_array() { v[k].to_string() } else { "[]".into() };
    db.execute(
        "INSERT INTO team_items (obj_id, item_id, assignee, acks, hand_back, reveals, log, ai) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(obj_id, item_id) DO UPDATE SET assignee=excluded.assignee, acks=excluded.acks, hand_back=excluded.hand_back, reveals=excluded.reveals, log=excluded.log, ai=excluded.ai",
        params![obj, item, v["assignee"].as_i64(), arr("acks"), (!v["hand_back"].is_null()).then(|| v["hand_back"].to_string()), arr("reveals"), arr("log"), (!v["ai"].is_null()).then(|| v["ai"].to_string())],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 改动记录只留最近 50 条
fn log_push(t: &mut Value, e: Value) {
    if !t["log"].is_array() {
        t["log"] = json!([]);
    }
    let l = t["log"].as_array_mut().expect("刚设成数组");
    l.push(e);
    if l.len() > 50 {
        l.drain(..l.len() - 50);
    }
}

/// (名字, 内容)。在做：名字、目标、进度、事项与状态变化（「我」换成我在团队里的昵称）+ 团队那边的状态（第二期）；
/// 知识主题：需求、现状、当前方案；收藏：公开网页上的标题、链接、作者、我的备注；关注清单：作者与关键词（不含微信群）
fn material_id(value:&str)->bool {value.len()==24&&value.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
fn source_parts(src:&str)->Option<(&str,i64)> {
    let (kind,rest)=src.split_once(':')?;
    let id=if let Some((id,scope))=rest.split_once('@') {
        let (team,project)=scope.split_once('/')?;
        if !matches!(kind,"topic"|"favs"|"follows")||!material_id(team)||!material_id(project){return None}id
    }else{rest};
    Some((kind,id.parse().ok()?))
}
fn projection(db: &Connection, src: &str, nick: &str, obj: Option<&str>) -> Option<(String, Value)> {
    let (kind,id)=source_parts(src)?;
    match kind {
        "project" => {
            let p = crate::work::project_for_agent(db, id).ok()?;
            let who = |v: &Value| if matches!(v.as_str(), Some("我" | "me" | "human")) { json!(nick) } else { v.clone() };
            // 有几句原话没带出来（别人可以按条申请看）
            let quotes: HashMap<i64, i64> = store::rows(db, "SELECT e.item_id, COUNT(*) AS n FROM work_events e JOIN work_items i ON i.id=e.item_id WHERE i.project_id=?1 AND e.quote<>'' GROUP BY e.item_id", [id])
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| Some((r["item_id"].as_i64()?, r["n"].as_i64()?)))
                .collect();
            let items: Vec<Value> = p["items"]
                .as_array()?
                .iter()
                .map(|it| {
                    let iid = it["id"].as_i64().unwrap_or(0);
                    let history: Vec<Value> = it["history"].as_array().into_iter().flatten().map(|h| json!({ "to": h["to"], "at": h["at"], "by": who(&h["by"]) })).collect();
                    let t = obj.map(|o| titem(db, o, iid)).unwrap_or_else(titem_empty);
                    let ai = local_ai(db, iid).map(|(agent, st, at)| json!({ "by": nick, "agent": agent, "st": st, "at": at })).unwrap_or_else(|| t["ai"].clone());
                    json!({ "id": it["id"], "kind": it["kind"], "title": it["title"], "owner": who(&it["owner"]), "asker": who(&it["asker"]),
                            "due": it["due"], "status": it["status"], "history": history, "quotes": quotes.get(&iid).copied().unwrap_or(0),
                            "assignee": t["assignee"], "acks": t["acks"], "hand_back": t["hand_back"], "reveals": t["reveals"], "log": t["log"], "ai": ai })
                })
                .collect();
            let mut progress = p["progress"].clone();
            // 「等我做的」是分享人自己的口径
            progress.as_object_mut().map(|o| o.remove("mine"));
            Some((p["name"].as_str()?.to_string(), json!({ "name": p["name"], "goal": p["goal"], "status": p["status"], "progress": progress, "items": items })))
        }
        "topic" => {
            let (name, need, summary, at) = db
                .query_row("SELECT name, need, summary, summary_at FROM kb_topics WHERE id=?1", [id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?))
                })
                .ok()?;
            let claims: Vec<Value> = store::rows(
                db,
                "SELECT title, detail, basis, valid_from, evidence, verdict FROM kb_claims WHERE topic_id=?1 AND status='current' AND COALESCE(verdict,'')<>'reject' ORDER BY valid_from DESC",
                [id],
            )
            .ok()?
            .into_iter()
            .map(|r| {
                let ev: Vec<Value> = serde_json::from_str::<Vec<Value>>(r["evidence"].as_str().unwrap_or("[]"))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut e| {
                        if private_source(e["platform"].as_str().unwrap_or("")) {
                            e.as_object_mut().map(|o| o.remove("quote"));
                        }
                        e
                    })
                    .collect();
                json!({ "title": r["title"], "detail": r["detail"], "basis": r["basis"], "valid_from": r["valid_from"], "adopted": r["verdict"] == "adopt", "evidence": ev })
            })
            .collect();
            Some((name.clone(), json!({ "name": name, "need": need, "summary": summary, "summary_at": at, "claims": claims })))
        }
        // 对标与素材（第二期）：我的收藏里公开网页上的，最近 500 条
        "favs" => {
            let rows = store::rows(
                db,
                "SELECT t.platform, t.kind, t.id, COALESCE(t.note,'') AS note, COALESCE(t.ts,0) AS ts, e.data FROM entity_tags t
                 LEFT JOIN entities e ON e.platform=t.platform AND e.kind=t.kind AND e.id=t.id WHERE t.tag='收藏' ORDER BY t.ts DESC LIMIT 500",
                [],
            )
            .ok()?;
            let items: Vec<Value> = rows
                .into_iter()
                .filter(|r| !private_source(r["platform"].as_str().unwrap_or("")))
                .map(|r| {
                    let d = r["data"].as_str().map(parse).unwrap_or(Value::Null);
                    let pick = |ks: &[&str]| ks.iter().find_map(|k| d[*k].as_str().filter(|s| !s.trim().is_empty())).unwrap_or("").to_string();
                    json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"], "title": cut(&pick(&["title", "desc", "text", "content"]), 120),
                            "url": pick(&["url", "link", "share_url"]), "author": pick(&["author", "nickname", "author_name", "user_name"]), "note": r["note"], "ts": r["ts"] })
                })
                .collect();
            Some(("对标与素材".into(), json!({ "items": items })))
        }
        // 关注清单（第二期）：关注的作者（公开平台）与关键词；微信群不放
        "follows" => {
            let authors: Vec<Value> = crate::follows::authors(db).into_iter().filter(|a| !private_source(a["platform"].as_str().unwrap_or(""))).collect();
            Some(("关注清单".into(), json!({ "authors": authors, "keywords": crate::follows::keywords(db) })))
        }
        _ => None,
    }
}

// ── 第二期：别人对我共享的东西的改动 ──

fn statuses(kind: &str) -> &'static [&'static str] {
    match kind {
        "need" => &["raised", "doing", "delivered", "accepted", "dropped"],
        "todo" => &["open", "done", "dropped"],
        "block" => &["open", "resolved"],
        "decision" => &["noted"],
        _ => &[],
    }
}

/// 交回 = 做完（需求已交付、待办做完、卡点解决）；验收 = 需求已验收（待办、卡点交回就算完）
fn done_of(kind: &str) -> Option<&'static str> {
    match kind {
        "need" => Some("delivered"),
        "todo" => Some("done"),
        "block" => Some("resolved"),
        _ => None,
    }
}

fn accepted_of(kind: &str) -> Option<&'static str> {
    match kind {
        "need" => Some("accepted"),
        "todo" => Some("done"),
        "block" => Some("resolved"),
        _ => None,
    }
}

/// 谁能做哪种改动（第二期，讨论定：交付 = 做的人，验收 = 提出人或负责人，知悉只是公告、不挡流程）。
/// owner = 这样共享的主人（事项从他那里来），lead = 团队项目的负责人，assignee = 派给了谁
fn may(k: &str, to: &str, author: i64, owner: i64, lead: i64, assignee: Option<i64>) -> Result<(), &'static str> {
    let boss = author == owner || author == lead;
    let doer = boss || assignee.is_none_or(|a| a == author);
    let ok = match k {
        "status" => match to {
            "accepted" | "dropped" => boss,
            "delivered" | "done" | "resolved" => doer,
            _ => true,
        },
        "hand_back" => doer,
        "accept" => boss,
        "assign" => boss || assignee == Some(author),
        "ack" | "reveal_ask" | "ai" | "ai_run" => true,
        _ => false,
    };
    if ok {
        return Ok(());
    }
    Err(match k {
        "accept" => "只有提出人或负责人能验收",
        "assign" => "只有提出人、负责人或正在做的人能派单",
        "status" if matches!(to, "accepted" | "dropped") => "只有提出人或负责人能验收或取消",
        "status" | "hand_back" => "已派给他人，由负责人交回",
        _ => "不认识的改动",
    })
}

/// 主人这台应用改动时的上下文
struct Ctx<'a> {
    team: &'a str,
    team_name: &'a str,
    obj: &'a str,
    project: i64,
    owner: i64,
    lead: i64,
    members: HashSet<i64>,
    nicks: HashMap<i64, String>,
}

/// 主人这台按条应用别人的改动（seq 从小到大）：核权限、本机之后又改过的以本机为准，生效的写进本机在做（人改过的 AI 不再改），
/// 每条都记进 team_items 的改动记录（没生效的写原因）。申请看原话 → 本机「待处理」。返回应用到第几条
fn apply_ops(db: &Connection, c: &Ctx, ops: &[(i64, i64, i64, Value)]) -> Result<i64, String> {
    let mut last = 0;
    for (seq, author, created, op) in ops {
        last = *seq;
        // 成员新建事项（任务 133 第 3 步）：参与人提的落进本机在做「要做」，提出人写他；不是参与人的不收
        if op["k"] == "add" {
            if c.members.contains(author) {
                let nick = c.nicks.get(author).cloned().unwrap_or_else(|| format!("#{author}"));
                let kind = if op["kind"] == "todo" { "todo" } else { "need" };
                if let Ok(id) = crate::work::register(db, &json!({ "project_id": c.project, "title": op["title"], "via": "其他", "kind": kind, "asker": nick, "due": op["due"], "quote": format!("{nick} 在团队项目里新建") })) {
                    let mut t = titem(db, c.obj, id);
                    log_push(&mut t, json!({ "k": "add", "by": author, "at": created, "ok": true }));
                    titem_save(db, c.obj, id, &t)?;
                }
            }
            continue;
        }
        let item = op["item"].as_i64().unwrap_or(0);
        let row: Option<(String, String, String)> = db
            .query_row("SELECT kind, status, title FROM work_items WHERE id=?1 AND project_id=?2 AND dismissed=0", params![item, c.project], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .ok();
        let Some((kind, status, title)) = row else { continue };
        let k = op["k"].as_str().unwrap_or("");
        let nick = c.nicks.get(author).cloned().unwrap_or_else(|| format!("#{author}"));
        let mut t = titem(db, c.obj, item);
        let assignee = t["assignee"].as_i64();
        let to = match k {
            "status" => op["to"].as_str().unwrap_or(""),
            "hand_back" => done_of(&kind).unwrap_or(""),
            "accept" => accepted_of(&kind).unwrap_or(""),
            _ => "",
        };
        let mut res = if c.members.contains(author) { may(k, to, *author, c.owner, c.lead, assignee) } else { Err("不是该项目的参与人") };
        if res.is_ok() && matches!(k, "status" | "hand_back" | "accept") {
            // 本机最近一次真改状态的时间：AI 只留痕（applied=0）的不算；合并进来的（platform='team'）按对方改的时间（msg_ts），
            // 不按本机写入时间——不然离线期间对同一条连发两次，第二次被第一次刚写的事件挡掉（自检 High）
            let last_local: i64 = db
                .query_row(
                    "SELECT COALESCE(MAX(CASE WHEN platform='team' THEN msg_ts ELSE created END),0) FROM work_events WHERE item_id=?1 AND applied=1 AND (from_status IS NULL OR from_status<>to_status)",
                    [item],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if to.is_empty() || !statuses(&kind).contains(&to) {
                res = Err("此类事项没有该状态");
            } else if last_local > *created {
                res = Err("提出人那边之后改过状态，以那边为准");
            } else if status != to {
                db.execute("UPDATE work_items SET status=?1, by='human', updated=?2 WHERE id=?3", params![to, now(), item]).map_err(|e| e.to_string())?;
                db.execute(
                    "INSERT INTO work_events (item_id, from_status, to_status, by, platform, quote, msg_ts, created) VALUES (?1,?2,?3,?4,'team','',?5,?6)",
                    params![item, status, to, nick, created, now()],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if res.is_ok() {
            match k {
                "assign" => {
                    let u = op["user"].as_i64().filter(|u| c.members.contains(u));
                    t["assignee"] = json!(u);
                    // 本机在做里的负责人跟着改：派给自己写「我」
                    let name = match u {
                        Some(u) if u == c.owner => "我".to_string(),
                        Some(u) => c.nicks.get(&u).cloned().unwrap_or_default(),
                        None => String::new(),
                    };
                    db.execute("UPDATE work_items SET owner=?1, by='human', updated=?2 WHERE id=?3", params![name, now(), item]).map_err(|e| e.to_string())?;
                }
                "hand_back" => {
                    let links: Vec<Value> = op["links"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| l.starts_with("http") && l.len() <= 500).take(10).map(|l| json!(l)).collect();
                    t["hand_back"] = json!({ "summary": cut(op["summary"].as_str().unwrap_or(""), 2000), "links": links, "doc": cut(op["doc"].as_str().unwrap_or(""), DOC_MAX), "by": author, "at": created });
                }
                "ai" => {
                    if let Some(st) = op["to"].as_str().filter(|s| matches!(*s, "live" | "wait" | "done")) {
                        t["ai"] = json!({ "by": nick, "agent": cut(op["agent"].as_str().unwrap_or(""), 30), "st": st, "at": created });
                    }
                }
                "ack" => {
                    let mut a: Vec<i64> = t["acks"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
                    if !a.contains(author) {
                        a.push(*author);
                    }
                    t["acks"] = json!(a);
                }
                "reveal_ask" if *author != c.owner => {
                    // 同一个人对同一条在等的申请不重复进待处理
                    let dup: bool = db
                        .query_row(
                            "SELECT COUNT(*) FROM approvals WHERE action='team_reveal' AND state='pending' AND json_extract(payload,'$.obj')=?1 AND json_extract(payload,'$.item')=?2 AND json_extract(payload,'$.asker')=?3",
                            params![c.obj, item, author],
                            |r| r.get::<_, i64>(0),
                        )
                        .unwrap_or(0)
                        > 0;
                    if !dup {
                        let payload = json!({ "namespace":crate::enterprise::namespace::active(db)?.0, "team": c.team, "team_name": c.team_name, "obj": c.obj, "item": item, "title": title, "asker": author, "asker_nick": nick });
                        db.execute("INSERT INTO approvals (action, payload, reason, created) VALUES ('team_reveal', ?1, ?2, ?3)", params![payload.to_string(), format!("{nick} 想看「{title}」的原话"), now()])
                            .map_err(|e| e.to_string())?;
                    }
                }
                _ => {}
            }
        }
        if k == "ai_run" {
            log_push(&mut t, run_rec(json!(author), *created, op));
        } else if k != "ai" {
            log_push(&mut t, json!({ "k": k, "by": author, "at": created, "ok": res.is_ok(), "note": res.err().unwrap_or(""), "to": op["to"], "user": op["user"] }));
        }
        titem_save(db, c.obj, item, &t)?;
    }
    Ok(last)
}

/// 「待处理」里出示 / 不出示原话（platforms::decide 的 team_reveal）：出示 = 这条事项的原话一句句放进团队那边，记进改动记录
pub fn reveal_decided(app: &Shared, p: &Value, ok: bool) -> Result<(), String> {
    let (obj, item, asker) = (p["obj"].as_str().unwrap_or(""), p["item"].as_i64().unwrap_or(0), p["asker"].as_i64().unwrap_or(0));
    let db = app.db();
    crate::enterprise::namespace::approval_scope(&db,p)?;
    let pid = shares(&db).iter().find(|(_, s)| s["obj"] == obj).and_then(|(k, _)| k.strip_prefix("project:")?.parse::<i64>().ok()).ok_or("该项目已不再共享")?;
    let n: i64 = db.query_row("SELECT COUNT(*) FROM work_items WHERE id=?1 AND project_id=?2", params![item, pid], |r| r.get(0)).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("该事项已不存在".into());
    }
    let me = saved(&db)["me"].as_i64().unwrap_or(0);
    let mut t = titem(&db, obj, item);
    if ok {
        let quotes: Vec<Value> = store::rows(&db, "SELECT quote, msg_ts FROM work_events WHERE item_id=?1 AND quote<>'' ORDER BY msg_ts, id LIMIT 20", [item])
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| json!({ "text": cut(r["quote"].as_str().unwrap_or(""), 500), "at": r["msg_ts"] }))
            .collect();
        if !t["reveals"].is_array() {
            t["reveals"] = json!([]);
        }
        t["reveals"].as_array_mut().expect("刚设成数组").push(json!({ "asked_by": asker, "by": me, "at": now(), "quotes": quotes }));
    }
    log_push(&mut t, json!({ "k": "reveal", "by": me, "at": now(), "ok": ok, "user": asker, "note": if ok { "" } else { "提出人没有出示" } }));
    titem_save(&db, obj, item, &t)?;
    drop(db);
    wake();
    Ok(())
}

// ── 一轮 ──

/// 跑一轮：取名单 → 每个团队登记这台、拿 / 递钥匙、取回能看的共享 → 应用别人对我共享的东西的改动、内容变了就放回。没登录不跑
pub async fn round(app: &Shared) -> Result<Value, String> {
    let _scope=crate::enterprise::namespace::read_lease().await;
    let auth=match crate::enterprise::session::Auth::load(app){
        Ok(auth)=>auth,
        Err(error) if error.status==401=>return Ok(tokio::task::block_in_place(||view(&app.db()))),
        Err(error)=>return Err(error.message),
    };
    round_with(app, &auth.base, &auth.token).await
}

async fn check_private_endpoint(app:&Shared,base:&str)->Result<(),String> {
    let identity=crate::enterprise::session::private_identity(&app.db()).map_err(|e|e.message)?;
    let Some(identity)=identity else{return Ok(())};
    if identity.endpoint!=base{return Err("企业服务地址已改变，未发送团队凭据，请重新连接".into())}
    let deployment=crate::enterprise::session::probe(base).await.map_err(|e|e.message)?;
    if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err("企业服务实例或公钥已改变，未发送团队凭据，请重新连接".into())}
    Ok(())
}

pub(crate) async fn round_with(app: &Shared, base: &str, tok: &str) -> Result<Value, String> {
    let _one = ROUND.lock().await;
    check_private_endpoint(app,base).await?;
    ai_sync(app, base, tok).await;
    let r = sync(app, base, tok).await;
    let db = app.db();
    let mut st = saved(&db);
    st["err"] = json!(r.as_ref().err().cloned().unwrap_or_default());
    save(&db, &st);
    r.map(|_| view(&db))
}

async fn sync(app: &Shared, base: &str, tok: &str) -> Result<(), String> {
    let list = call(base, tok, "list", json!({})).await?;
    let ids: Vec<String> = list["teams"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_str().map(String::from)).collect();
    let was = {
        let db = app.db();
        let was = live(&db);
        let mut st = saved(&db);
        for k in ["me", "teams", "invites"] {
            st[k] = list[k].clone();
        }
        st["at"] = json!(now());
        if let Some(k) = st["keyed"].as_object_mut() {
            k.retain(|t, _| ids.contains(t));
        }
        save(&db, &st);
        // 不在了的团队（离开、被移除、团队删了）：清掉本机缓存与共享记录
        let mut held: Vec<String> = db.prepare("SELECT DISTINCT team_id FROM team_cache").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).unwrap_or_default();
        held.retain(|t| !ids.contains(t));
        for t in held {
            let _ = db.execute("DELETE FROM team_cache WHERE team_id=?1", [&t]);
        }
        let mut sh = shares(&db);
        sh.retain(|_, s| s["team"].as_str().is_some_and(|t| ids.contains(&t.to_string())));
        save_shares(&db, &sh);
        db.execute("DELETE FROM team_project_sources WHERE team_id NOT IN (SELECT value FROM json_each(?1))",[json!(ids).to_string()]).map_err(|e|e.to_string())?;
        if let Ok((namespace,_))=crate::enterprise::namespace::active(&db){crate::enterprise::project_commands::retain_teams(&db,&namespace,&ids).map_err(|e|e.to_string())?;}
        was
    };
    if was != live(&app.db()) {
        carry::live_kick();
    }
    if ids.is_empty() {
        return Ok(());
    }
    // Corporate authority remains readable without source-device keys, including expiry.
    let readonly=tokio::time::timeout(std::time::Duration::from_secs(45),async {
        let supported=crate::enterprise::projects::supported(app,base).await.map_err(|e|e.message)?;
        let identity=crate::enterprise::session::private_identity(&app.db()).map_err(|e|e.message)?;
        let Some(identity)=identity else{return Ok::<bool,String>(false)};
        let deployment=crate::enterprise::session::probe(base).await.map_err(|e|e.message)?;
        if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub {return Err("企业服务实例或公钥已改变，未继续同步".into())}
        let readonly=deployment["licensed"]!=true||identity.license_status!="valid"||identity.role=="guest";
        if !supported {return Ok(readonly)}
        let auth=crate::enterprise::session::Auth::load(app).map_err(|e|e.message)?;
        for team in &ids {
            crate::enterprise::projects::refresh(app,base,tok,team).await.map_err(|e|e.message)?;
            crate::enterprise::project_transfers::refresh_pending(app,&auth,team).await.map_err(|e|e.message)?;
        }
        crate::enterprise::management::refresh_recoveries(app,&auth).await.map_err(|e|e.message)?;
        crate::enterprise::management::refresh_task_results(app,&auth).await.map_err(|e|e.message)?;
        Ok(readonly)
    }).await.map_err(|_|"企业项目读取超时，已保留本机缓存，请重试".to_owned())??;
    // 在团队里才碰这台的密钥对：没用团队、没开同步的人不在钥匙串里多出一条（Mac 测试包每次更新都要为每条点一次允许）。
    // 在库锁外读：安装编号单独一句取，临时的库锁到语句结束才放；启动时预读过，正常是内存读
    let me = &crate::enterprise::session::device(app)?;
    let pub_ = B64.encode(x25519_dalek::PublicKey::from(me).as_bytes());
    let my_user = list["me"].as_i64().unwrap_or(0);
    let mut errs = vec![];
    for t in list["teams"].as_array().into_iter().flatten() {
        let team = t["id"].as_str().unwrap_or("");
        if let Err(e) = team_round(app, base, tok, me, &pub_, t, my_user, readonly).await {
            errs.push(format!("{}：{e}", t["name"].as_str().unwrap_or(team)));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs.join("；")) }
}

async fn team_round(app: &Shared, base: &str, tok: &str, me: &StaticSecret, pub_: &str, t: &Value, my_user: i64, readonly: bool) -> Result<(), String> {
    let team = t["id"].as_str().unwrap_or("");
    let nicks: HashMap<i64, String> = t["members"].as_array().into_iter().flatten().filter_map(|m| Some((m["user"].as_i64()?, m["nick"].as_str()?.to_string()))).collect();
    let (mut rekeyed, mut again) = (false, false);
    loop {
        let st = call(base, tok, "state", json!({ "team": team, "pub": pub_ })).await?;
        prune_revoked_cache(&app.db(), team, &st)?;
        let kv = st["kv"].as_i64().unwrap_or(1);
        let devices: Vec<Value> = st["devices"].as_array().cloned().unwrap_or_default();
        note_devices(app, team, &devices);
        // 不核对包钥匙的是哪台：那台离开或换了电脑后，官网仍记着这台「有钥匙」、没人会再递，一核对就永远卡住；
        // 能写这份的只有官网和有钥匙的成员，核对也防不了官网（见文件开头）
        let key = Some(&st["key"]).filter(|w| w.is_object()).and_then(|w| carry::unwrap(me, w).ok());
        {
            let db = app.db();
            let mut s = saved(&db);
            s["keyed"][team] = json!(key.is_some());
            save(&db, &s);
        }
        let Some(key) = key else {
            // 还没收到团队钥匙：等其他成员的电脑递过来（他们开着时自动递），名字也解不开
            return Ok(());
        };
        let wraps: Map<String, Value> = devices
            .iter()
            .filter(|d| d["keyed"] != true)
            .filter_map(|d| Some((d["install_id"].as_str()?.to_string(), carry::wrap(me, &pub32(&d["pub"])?, &key))))
            .collect();
        if !readonly && !wraps.is_empty() {
            call(base, tok, "wrap", json!({ "team": team, "kv": kv, "wraps": wraps })).await?;
        }
        // 有人离开过：所有者这台换团队钥匙，重读一遍再接着走
        if !readonly && st["rekey"] == true && st["me"]["role"] == "owner" && !rekeyed {
            rekey(base, tok, me, team, &st, &key).await?;
            rekeyed = true;
            continue;
        }
        objects(app, base, tok, me, team, &st, &key, readonly).await?;
        if readonly { return Ok(()); }
        let nick = nicks.get(&my_user).cloned().unwrap_or_default();
        let changed = mine(app, base, tok, me, t, &st, &key, my_user, &nick, &nicks).await?;
        // 放回了新版本：再取一次，团队页立刻是并进改动之后的样子
        if changed && !again {
            again = true;
            continue;
        }
        return Ok(());
    }
}

/// 成员登记了新电脑（换了密钥对，或已有电脑的人多了一台）：成员页那人那行写一句，7 天内显示。
/// 方案第三节：设备公钥以官网登记的为准、不核对数字，变了要让人看得见。第一次看到这个团队只记下、不提示
fn note_devices(app: &Shared, team: &str, devices: &[Value]) {
    let db = app.db();
    let mut all = serde_json::from_str::<Value>(&store::setting(&db, "team_devs", "{}")).unwrap_or_else(|_| json!({}));
    let old = all[team].as_object().cloned();
    let cur: Map<String, Value> = devices.iter().filter_map(|d| Some((d["install_id"].as_str()?.to_string(), json!({ "pub": d["pub"], "user": d["user"] })))).collect();
    if let Some(old) = old {
        let had: HashSet<i64> = old.values().filter_map(|d| d["user"].as_i64()).collect();
        let mut notes = serde_json::from_str::<Value>(&store::setting(&db, "team_notes", "{}")).unwrap_or_else(|_| json!({}));
        for (id, d) in &cur {
            let user = d["user"].as_i64().unwrap_or(0);
            let changed = old.get(id).map_or(had.contains(&user), |o| o["pub"] != d["pub"]);
            if changed {
                notes[team][user.to_string()] = json!(now());
            }
        }
        if let Some(m) = notes[team].as_object_mut() {
            m.retain(|_, at| now() - at.as_i64().unwrap_or(0) < 7 * 86400);
        }
        let _ = store::set_setting(&db, "team_notes", &notes.to_string());
    }
    all[team] = Value::Object(cur);
    let _ = store::set_setting(&db, "team_devs", &all.to_string());
}

/// 换团队钥匙：新钥匙包给所有在团队的电脑，所有名字与团队资料一次重新加密（官网漏一个就不收）
async fn rekey(base: &str, tok: &str, me: &StaticSecret, team: &str, st: &Value, old: &[u8; 32]) -> Result<(), String> {
    let new = carry::random::<32>();
    let (mut titles, mut datas) = (Map::new(), Map::new());
    for o in st["objects"].as_array().into_iter().flatten() {
        if o["authority"]=="enterprise" {continue;}
        let id = o["id"].as_str().unwrap_or("").to_string();
        let t = open_json(old, &o["title_ct"]).ok_or("有一个名称无法解密，暂不更换密钥")?;
        titles.insert(id.clone(), json!(carry::pack(&new, &t)?));
        if o["visibility"] == "team" {
            let g = call(base, tok, "get", json!({ "team": team, "id": id })).await?;
            let d = open_json(old, &g["data_ct"]).ok_or("有一份团队资料无法解密，暂不更换密钥")?;
            datas.insert(id, json!(carry::pack(&new, &d)?));
        }
    }
    let wraps: Map<String, Value> = st["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| Some((d["install_id"].as_str()?.to_string(), carry::wrap(me, &pub32(&d["pub"])?, &new))))
        .collect();
    let kv = st["kv"].as_i64().unwrap_or(1) + 1;
    call(base, tok, "rekey", json!({ "team": team, "kv": kv, "wraps": wraps, "titles": titles, "datas": datas })).await?;
    crate::slog!("[nuttle] 团队：有人离开后换了团队钥匙（第 {kv} 版）");
    Ok(())
}

/// 解开别人的改动（都用当前版本的项目钥匙）：[(seq, author, created, op)]
async fn fetch_ops(base: &str, tok: &str, team: &str, obj: &str, after: i64, pk: &[u8; 32]) -> Result<Vec<(i64, i64, i64, Value)>, String> {
    let r = call(base, tok, "ops", json!({ "team": team, "obj": obj, "after": after })).await?;
    Ok(r["ops"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((o["seq"].as_i64()?, o["author"].as_i64()?, o["created"].as_i64()?, open_json(pk, &o["ct"])?)))
        .collect())
}

/// 取回能看的共享进 team_cache；有这一版项目钥匙的，替还没有的参与人电脑递；没并进的改动解开存着（界面先按它显示）
fn prune_revoked_cache(db: &rusqlite::Connection, team: &str, st: &Value) -> Result<(), String> {
    let objects=st["objects"].as_array().ok_or("团队对象清单格式不正确，未清理缓存")?;
    let mut keep=Vec::new();let mut denied=Vec::new();let mut seen=HashSet::new();
    for o in objects {
        let id=o["id"].as_str().filter(|id|!id.is_empty()&&id.len()<=128).ok_or("团队对象编号格式不正确，未清理缓存")?;
        if !seen.insert(id){return Err("团队对象编号重复，未清理缓存".into())}
        keep.push(id);
        if o["authority"]!="enterprise" {
            match o["readable"].as_bool(){Some(false)=>denied.push(id),Some(true)=>{},None=>return Err("团队对象权限格式不正确，未清理缓存".into())}
        }
    }
    db.execute("DELETE FROM team_cache WHERE team_id=?1 AND authority!='enterprise' AND obj_id NOT IN (SELECT value FROM json_each(?2))",params![team,json!(keep).to_string()]).map_err(|e|e.to_string())?;
    db.execute("UPDATE team_cache SET readable=0,data=NULL,ops='[]' WHERE team_id=?1 AND authority!='enterprise' AND obj_id IN (SELECT value FROM json_each(?2))",params![team,json!(denied).to_string()]).map_err(|e|e.to_string())?;
    Ok(())
}

async fn objects(app: &Shared, base: &str, tok: &str, me: &StaticSecret, team: &str, st: &Value, key: &[u8; 32], readonly: bool) -> Result<(), String> {
    let kv = st["kv"].as_i64().unwrap_or(1);
    let devices: Vec<Value> = st["devices"].as_array().cloned().unwrap_or_default();
    let cached: HashMap<String, (i64, i64)> = {
        let db = app.db();
        store::rows(&db, "SELECT obj_id, ver, seq FROM team_cache WHERE team_id=?1 AND data IS NOT NULL", [team])
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| Some((r["obj_id"].as_str()?.to_string(), (r["ver"].as_i64()?, r["seq"].as_i64().unwrap_or(0)))))
            .collect()
    };
    // (编号, 官网那条, 名字, 新取回的内容：None = 本轮没取、沿用缓存；Some(None) = 取了但还没有钥匙, 没并进的改动：None = 不用动)
    let mut rows: Vec<(String, &Value, String, Option<Option<Value>>, Option<Value>)> = vec![];
    for o in st["objects"].as_array().into_iter().flatten() {
        if o["authority"]=="enterprise" {continue;}
        let id = o["id"].as_str().unwrap_or("").to_string();
        let ver = o["ver"].as_i64().unwrap_or(0);
        let title = Some(&o["title_ct"]).filter(|_| o["kv"].as_i64() == Some(kv)).and_then(|t| open_json(key, t)).and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
        let (mut data, mut ops) = (None, None);
        if o["readable"] == true {
            let project = o["visibility"] == "participants";
            let pk = Some(&o["wrap"]).filter(|w| project && w.is_object()).and_then(|w| carry::unwrap(me, w).ok());
            let (cver, cseq) = cached.get(&id).copied().unwrap_or((-1, -1));
            if cver != ver {
                let g = call(base, tok, "get", json!({ "team": team, "id": id })).await?;
                let k = if project { pk } else { Some(*key).filter(|_| g["kv"].as_i64() == Some(kv)) };
                data = Some(k.and_then(|k| open_json(&k, &g["data_ct"])));
            }
            let (seq, base_seq) = (o["seq"].as_i64().unwrap_or(0), o["base_seq"].as_i64().unwrap_or(0));
            if project && o["kind"]=="project" && (cver != ver || cseq != seq) {
                if seq <= base_seq {
                    ops = Some(json!([]));
                } else if let Some(pk) = pk {
                    ops = Some(json!(fetch_ops(base, tok, team, &id, base_seq, &pk).await?.into_iter().map(|(s, a, c, op)| json!({ "seq": s, "author": a, "created": c, "op": op })).collect::<Vec<_>>()));
                }
                // 还没有这一版的钥匙：不记取到第几条，拿到钥匙后再取
            }
            if let Some(pk) = pk.filter(|_| !readonly) {
                let parts: HashSet<i64> = o["members"].as_array().into_iter().flatten().filter_map(|m| m["user"].as_i64()).collect();
                let has: HashSet<&str> = o["wrapped"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let w: Map<String, Value> = devices
                    .iter()
                    .filter(|d| d["user"].as_i64().is_some_and(|u| parts.contains(&u)) && d["install_id"].as_str().is_some_and(|i| !has.contains(i)))
                    .filter_map(|d| Some((d["install_id"].as_str()?.to_string(), carry::wrap(me, &pub32(&d["pub"])?, &pk))))
                    .collect();
                if !w.is_empty() {
                    // 项目刚更新过（409）：下一轮按新版本再递
                    let _ = call(base, tok, "wrap", json!({ "team": team, "obj": id, "ver": ver, "wraps": w })).await;
                }
            }
        }
        rows.push((id, o, title, data, ops));
    }
    let db = app.db();
    for (id, o, title, data, ops) in &rows {
        let members = o["members"].as_array().cloned().unwrap_or_default();
        let count = o["count"].as_i64().unwrap_or(members.len() as i64);
        db.execute(
            "INSERT INTO team_cache (team_id, obj_id, kind, title, data, owner, sharer, visibility, readable, members, count, ver, updated, parent, base_seq, seq, scope_project, material_refs)
             VALUES (?1,?2,?3,?4,NULL,?5,?12,?6,?7,?8,?9,?10,?11,?13,?14,?15,?16,?17)
             ON CONFLICT(team_id, obj_id) DO UPDATE SET kind=excluded.kind, title=excluded.title, owner=excluded.owner, sharer=excluded.sharer, visibility=excluded.visibility,
               readable=excluded.readable, members=excluded.members, count=excluded.count, updated=excluded.updated, parent=excluded.parent, base_seq=excluded.base_seq, scope_project=excluded.scope_project, material_refs=excluded.material_refs",
            params![team, id, o["kind"].as_str().unwrap_or(""), title, o["owner"].as_i64().unwrap_or(0), o["visibility"].as_str().unwrap_or(""),
                    o["readable"] == true, json!(members).to_string(), count, o["ver"].as_i64().unwrap_or(0), o["updated"].as_i64().unwrap_or(0), o["sharer"].as_i64().unwrap_or(0),
                    o["parent"].as_str(), o["base_seq"].as_i64().unwrap_or(0), 0, o["scope_project"].as_str(), json!(o["material_refs"].as_array().cloned().unwrap_or_default()).to_string()],
        )
        .map_err(|e| e.to_string())?;
        // 被移出参与人（不再能看）：本机缓存的内容和改动一并清掉。原来 upsert 不动 data，旧内容一直留在库里
        if o["readable"] != true {
            db.execute("UPDATE team_cache SET data=NULL, ops='[]' WHERE team_id=?1 AND obj_id=?2", params![team, id]).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(d) = data {
            db.execute("UPDATE team_cache SET data=?1, ver=?2 WHERE team_id=?3 AND obj_id=?4", params![d.as_ref().map(|d| d.to_string()), o["ver"].as_i64().unwrap_or(0), team, id])
                .map_err(|e| e.to_string())?;
        }
        if let Some(ops) = ops {
            db.execute("UPDATE team_cache SET ops=?1, seq=?2 WHERE team_id=?3 AND obj_id=?4", params![ops.to_string(), o["seq"].as_i64().unwrap_or(0), team, id]).map_err(|e| e.to_string())?;
        }
    }
    let keep: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let held: Vec<String> = store::rows(&db, "SELECT obj_id FROM team_cache WHERE team_id=?1 AND authority!='enterprise'", [team]).unwrap_or_default().into_iter().filter_map(|r| r["obj_id"].as_str().map(String::from)).collect();
    for h in held.iter().filter(|h| !keep.contains(&h.as_str())) {
        let _ = db.execute("DELETE FROM team_cache WHERE team_id=?1 AND obj_id=?2", params![team, h]);
    }
    Ok(())
}

/// 我共享出去的：先应用别人的改动，本机内容变了（或并进了改动）就放回新版本；本机删了的取消共享；官网上已经不归我的不再放。
/// 返回这一轮有没有放回过
#[allow(clippy::too_many_arguments)]
async fn mine(app: &Shared, base: &str, tok: &str, me: &StaticSecret, t: &Value, st: &Value, key: &[u8; 32], my_user: i64, nick: &str, nicks: &HashMap<i64, String>) -> Result<bool, String> {
    let team = t["id"].as_str().unwrap_or("");
    let list: Vec<(String, Value)> = shares(&app.db()).into_iter().filter(|(_, s)| s["team"] == team).collect();
    let objs: Vec<Value> = st["objects"].as_array().cloned().unwrap_or_default();
    let find = |id: &str| objs.iter().find(|o| o["id"] == id).cloned();
    let (mut first_err, mut changed) = (None, false);
    for (src, sh) in list {
        let obj = sh["obj"].as_str().map(String::from);
        let remote = obj.as_deref().and_then(find);
        if sh["mode"]=="enterprise"||remote.as_ref().is_some_and(|o|o["authority"]=="enterprise") {
            let db=app.db();let mut all=shares(&db);
            if let Some(share)=all.get_mut(&src){share["mode"]=json!("enterprise");}
            save_shares(&db,&all);
            continue;
        }
        if obj.is_some() && remote.as_ref().is_none_or(|o| o["owner"].as_i64() != Some(my_user)) {
            forget_share(app, &src);
            continue;
        }
        // 并进别人团队项目的一部分：参与人跟着那个项目；项目没了（取消了共享）就不再放
        let parent = sh["parent"].as_str().map(String::from);
        let scope_project=sh["scope_project"].as_str().map(String::from);
        let target=scope_project.as_deref().or(parent.as_deref());
        let pobj = target.and_then(find);
        if target.is_some() && (pobj.is_none()||scope_project.is_some()&&pobj.as_ref().is_none_or(|p|p["readable"]!=true)) {
            forget_share(app, &src);
            continue;
        }
        let members: Vec<i64> = match &pobj {
            Some(p) => p["members"].as_array().into_iter().flatten().filter_map(|m| m["user"].as_i64()).collect(),
            None => sh["members"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect(),
        };
        // 别人的改动：按条应用到本机（应用到第几条先记下，放回失败下一轮也不重复应用）
        let mut seq = sh["seq"].as_i64().unwrap_or(0);
        if let (Some(o), Some(pid)) = (&remote, src.strip_prefix("project:").and_then(|s| s.parse::<i64>().ok())) {
            seq = seq.max(o["base_seq"].as_i64().unwrap_or(0));
            let pk = Some(&o["wrap"]).filter(|w| w.is_object()).and_then(|w| carry::unwrap(me, w).ok());
            if let Some(pk) = pk.filter(|_| o["seq"].as_i64().unwrap_or(0) > seq) {
                let ops = fetch_ops(base, tok, team, obj.as_deref().unwrap_or(""), seq, &pk).await?;
                if !ops.is_empty() {
                    let lead = pobj.as_ref().and_then(|p| p["owner"].as_i64()).unwrap_or(my_user);
                    let ctx = Ctx {
                        team,
                        team_name: t["name"].as_str().unwrap_or(""),
                        obj: obj.as_deref().unwrap_or(""),
                        project: pid,
                        owner: my_user,
                        lead,
                        members: o["members"].as_array().into_iter().flatten().filter_map(|m| m["user"].as_i64()).collect(),
                        nicks: nicks.clone(),
                    };
                    let db = app.db();
                    seq = apply_ops(&db, &ctx, &ops)?.max(seq);
                    let mut all = shares(&db);
                    if let Some(s) = all.get_mut(&src) {
                        s["seq"] = json!(seq);
                    }
                    save_shares(&db, &all);
                }
            }
        }
        let Some((title, body)) = app.read(|db| projection(db, &src, nick, obj.as_deref())) else {
            if let Some(id) = &obj {
                let _ = call(base, tok, "unshare", json!({ "team": team, "id": id })).await;
            }
            forget_share(app, &src);
            continue;
        };
        let h = hash(&json!([title, body, members, seq]));
        if obj.is_some() && sh["h"] == h.as_str() {
            continue;
        }
        let base_ver = remote.as_ref().and_then(|o| o["ver"].as_i64()).unwrap_or(0);
        let kind = src.split(':').next().unwrap_or("");
        match put(base, tok, me, team, st, key, kind, obj.as_deref(), parent.as_deref(), scope_project.as_deref(), sh["client_ref"].as_str(), base_ver, seq, &title, &body, my_user, &members, sh.get("access_request_guard").filter(|g|g.is_object())).await {
            Ok((id, ver, recovered)) => {
                changed = true;
                let db = app.db();
                let mut all = shares(&db);
                if let Some(s) = all.get_mut(&src) {
                    s["obj"] = json!(id);
                    s["ver"] = json!(ver);
                    s["h"] = json!(if recovered {String::new()} else {h});
                    if let Some(s)=s.as_object_mut(){s.remove("access_request_guard");}
                }
                save_shares(&db, &all);
            }
            // 期间又来了新的改动（推送会叫醒下一轮）：不算出错
            Err(e) if e.contains("有新的改动") => {}
            Err(e) => first_err = first_err.or(Some(e)),
        }
    }
    first_err.map_or(Ok(changed), Err)
}

fn forget_share(app: &Shared, src: &str) {
    let db = app.db();
    let mut all = shares(&db);
    all.remove(src);
    save_shares(&db, &all);
}

#[allow(clippy::too_many_arguments)]
async fn put(base: &str, tok: &str, me: &StaticSecret, team: &str, st: &Value, key: &[u8; 32], kind: &str, obj: Option<&str>, parent: Option<&str>, scope_project:Option<&str>, client_ref:Option<&str>, base_ver: i64, seq: i64, title: &str, body: &Value,
             my_user: i64, members: &[i64], access_guard:Option<&Value>)
    -> Result<(String, i64, bool), String> {
    if scope_project.is_some()&&st["project_materials_version"]!=1{return Err("团队服务尚不支持项目资料范围，请升级服务后重试；资料未改为全队可见".into())}
    if access_guard.is_some()&&st["access_requests_version"]!=1{return Err("请升级团队服务以安全批准访问申请".into())}
    let project = kind == "project"||scope_project.is_some();
    let mut o = json!({ "kind": kind, "title_ct": carry::pack(key, &json!(title))?, "kv": st["kv"], "members": members });
    if let Some(guard)=access_guard{o["access_request_guard"]=guard.clone();}
    if let Some(scope)=scope_project {o["scope_project"]=json!(scope);o["client_ref"]=json!(client_ref);}
    if project {
        // 每个版本一把新的项目钥匙，只包给当时参与人的电脑：后来移出的人拿不到之后的内容
        let pk = carry::random::<32>();
        let parts: HashSet<i64> = members.iter().copied().chain([my_user]).collect();
        let wraps: Map<String, Value> = st["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["user"].as_i64().is_some_and(|u| parts.contains(&u)))
            .filter_map(|d| Some((d["install_id"].as_str()?.to_string(), carry::wrap(me, &pub32(&d["pub"])?, &pk))))
            .collect();
        o["data_ct"] = json!(carry::pack(&pk, body)?);
        o["wraps"] = Value::Object(wraps);
    } else {
        o["data_ct"] = json!(carry::pack(key, body)?);
    }
    match obj {
        Some(id) => {
            o["id"] = json!(id);
            o["base"] = json!(base_ver);
            o["seq"] = json!(seq);
        }
        None => {
            if let Some(p) = parent {
                o["parent"] = json!(p);
            }
        }
    }
    let r = call(base, tok, "put", json!({ "team": team, "obj": o })).await?;
    Ok((r["id"].as_str().unwrap_or("").to_string(), r["ver"].as_i64().unwrap_or(0),r["already_applied"]==true))
}

/// 后台：登录着才跑。在团队里每 10 分钟一轮（另有推送叫醒），不在团队里每 30 分钟看一次有没有邀请
pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    loop {
        {
            // 官网还没部署团队这一版：不每 30 分钟记一行
            if let Err(e) = round(&app).await {
                if e != OLD {
                    crate::elog!("[nuttle] 团队：{e}");
                }
            }
        }
        let secs = tokio::task::block_in_place(||if live(&app.db()) { 600 } else { 1800 });
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => {}
            _ = WAKE.notified() => {}
        }
    }
}

// ── 给界面与 MCP ──

/// 首页「待处理」：邀请我加入的团队（上次从官网取到的）
pub fn invites(db: &Connection) -> Value {
    if crate::enterprise::session::validate_realm(db).is_err(){return json!([])}
    json!(saved(db)["invites"].as_array().cloned().unwrap_or_default())
}

/// GET /api/teams：名单（官网上次取到的）+ 本机缓存的共享 + 我共享出去的对应。项目只列团队项目，并进来的部分挂在 parts 下
pub fn view(db: &Connection) -> Value {
    let st = saved(db);
    let enterprise=crate::enterprise::session::private_identity(db).ok().flatten();
    let signed_in = crate::enterprise::session::signed_in(db);
    let me = st["me"].as_i64().unwrap_or(0);
    let cache = store::rows(
        db,
        "SELECT team_id, obj_id, kind, title, data IS NOT NULL AS has, owner, sharer, visibility, readable, members, count, ver, updated, parent, authority, enterprise_meta, scope_project, material_refs, json_array_length(ops) AS pending
         FROM team_cache ORDER BY updated DESC",
        [],
    )
    .unwrap_or_default();
    let notes = serde_json::from_str::<Value>(&store::setting(db, "team_notes", "{}")).unwrap_or_else(|_| json!({}));
    let teams: Vec<Value> = st["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let id = t["id"].as_str().unwrap_or("");
            let nick: HashMap<i64, (String, bool)> = t["members"].as_array().into_iter().flatten().filter_map(|m| Some((m["user"].as_i64()?, (m["nick"].as_str()?.to_string(), !m["left"].is_null())))).collect();
            let readable_projects:HashSet<&str>=cache.iter().filter(|p|p["team_id"]==id&&p["kind"]=="project"&&p["readable"]==1).filter_map(|p|p["obj_id"].as_str()).collect();
            let row = |r: &store::Obj| {
                let (owner, sharer) = (r["owner"].as_i64().unwrap_or(0), r["sharer"].as_i64().unwrap_or(0));
                let (n, left) = nick.get(&owner).cloned().unwrap_or_default();
                let (sn, sleft) = nick.get(&sharer).cloned().unwrap_or_default();
                let scope_access=r["scope_project"].as_str().is_none_or(|scope|readable_projects.contains(scope));
                // owner = 负责人（分享人离开后是所有者）；sharer = 最初分享的人，署名跟着人走
                json!({ "obj": r["obj_id"], "kind": r["kind"], "title": r["title"], "owner": owner, "owner_nick": n, "owner_left": left, "sharer": sharer, "sharer_nick": sn, "sharer_left": sleft,
                        "mine": owner == me, "ver":r["ver"], "authority":r["authority"], "enterprise":parse(r["enterprise_meta"].as_str().unwrap_or("{}")), "readable": r["readable"] == 1&&scope_access, "has": r["has"] == 1&&scope_access, "count": r["count"], "parent": r["parent"], "pending": r["pending"],
                        "scope_project":r["scope_project"], "visibility":r["visibility"], "members": serde_json::from_str::<Value>(r["members"].as_str().unwrap_or("[]")).unwrap_or(json!([])), "updated": r["updated"] })
            };
            let mine_rows: Vec<&store::Obj> = cache.iter().filter(|r| r["team_id"] == id).collect();
            let projects: Vec<Value> = mine_rows
                .iter()
                .filter(|r| r["kind"] == "project" && r["parent"].is_null())
                .map(|r| {
                    let mut p = row(r);
                    p["parts"] = json!(mine_rows.iter().filter(|c| c["parent"] == r["obj_id"]).map(|c| row(c)).collect::<Vec<_>>());
                    p["materials"] = json!(mine_rows.iter().filter(|c|r["readable"]==1&&c["scope_project"]==r["obj_id"]&&c["readable"]==1).map(|c|row(c)).collect::<Vec<_>>());
                    let refs=if r["readable"]==1 {parse(r["material_refs"].as_str().unwrap_or("[]")).as_array().cloned().unwrap_or_default()}else{vec![]};
                    for reference in refs.iter().filter(|v|v["active"]==true){
                        if let Some(material)=mine_rows.iter().find(|c|c["obj_id"]==reference["id"]&&c["visibility"]=="team"&&c["readable"]==1&&c["kind"]!="project"){
                            let mut value=row(material);value["reference"]=json!(true);value["ref_revision"]=reference["revision"].clone();value["ref_actor"]=reference["actor"].clone();p["materials"].as_array_mut().unwrap().push(value);
                        }
                    }
                    p["material_refs"]=json!(refs);
                    p
                })
                .collect();
            let library: Vec<Value> = mine_rows.iter().filter(|r| r["kind"] != "project").map(|r| row(r)).collect();
            let mut t = t.clone();
            // 7 天内登记了新电脑的成员（note_devices）
            if let Some(ms) = t["members"].as_array_mut() {
                for m in ms {
                    let at = notes[id][m["user"].as_i64().unwrap_or(0).to_string()].clone();
                    if at.is_i64() {
                        m["new_device"] = at;
                    }
                }
            }
            t["projects"] = json!(projects);
            t["library"] = json!(library);
            t["keyed"] = st["keyed"][id].clone();
            t
        })
        .collect();
    json!({ "signed_in": signed_in, "namespace":crate::enterprise::namespace::active(db).ok().map(|n|n.0), "epoch":crate::enterprise::namespace::active(db).ok().map(|n|n.1), "realm":if crate::enterprise::session::is_private(db){"enterprise"}else{"public"}, "enterprise_role":enterprise.as_ref().map(|i|i.role.clone()), "enterprise_request_writable":enterprise.as_ref().is_some_and(|i|i.license_status=="valid"&&i.entitled_until>now()), "enterprise_writable":enterprise.as_ref().is_some_and(|i|i.role!="guest"&&i.license_status=="valid"&&i.entitled_until>now()), "corporate_writable":enterprise.as_ref().is_some_and(crate::enterprise::project_commands::writable), "corporate_operations":crate::enterprise::project_commands::operations(db,&crate::enterprise::namespace::active(db).map(|n|n.0).unwrap_or_default()), "corporate_pending":crate::enterprise::project_commands::pending(db,&crate::enterprise::namespace::active(db).map(|n|n.0).unwrap_or_default()), "me": me, "teams": teams, "invites": st["invites"].as_array().cloned().unwrap_or_default(),
            "shares": Value::Object(shares(db)), "at": st["at"], "err": st["err"].as_str().unwrap_or("") })
}

/// 一样共享解开后的内容与没并进的改动
fn cached(db: &Connection, team: &str, obj: &str) -> (Option<Value>, Vec<Value>) {
    db.query_row("SELECT data, ops FROM team_cache WHERE team_id=?1 AND obj_id=?2", params![team, obj], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)))
        .map(|(d, o)| (d.map(|d| parse(&d)).filter(|d| !d.is_null()), parse(&o).as_array().cloned().unwrap_or_default()))
        .unwrap_or((None, vec![]))
}

/// GET /api/teams/object：解开后的一样共享，没有或没权限 None。团队项目把并进来的部分的事项合在一起，
/// 每条事项带 obj（在哪一样共享里，改动发给它）、origin（从谁那里来）、pending（还没并进的改动，界面先按它显示「等确认」）
pub fn object(db: &Connection, team: &str, obj: &str) -> Option<Value> {
    object_in(db, &view(db), team, obj)
}
/// 一次读好几样的，把算好的 `view(db)` 传进来：每样各算一遍，项目一多就是平方级
fn object_in(db: &Connection, v: &Value, team: &str, obj: &str) -> Option<Value> {
    let namespace=crate::enterprise::namespace::active(db).ok()?.0;
    let t = v["teams"].as_array()?.iter().find(|t| t["id"] == team)?;
    let projects = t["projects"].as_array().cloned().unwrap_or_default();
    let all_rows: Vec<Value> = projects.iter().flat_map(|p| std::iter::once(p.clone()).chain(p["parts"].as_array().cloned().unwrap_or_default())).chain(t["library"].as_array().cloned().unwrap_or_default()).collect();
    let mut row = all_rows.iter().find(|r| r["obj"] == obj)?.clone();
    if let Some(scope)=row["scope_project"].as_str(){projects.iter().find(|p|p["obj"]==scope&&p["readable"]==true)?;}
    if row["authority"]=="enterprise" {
        let root=projects.iter().find(|r|r["obj"]==row["parent"]).unwrap_or(&row);
        let (root_obj,root_owner)=(root["obj"].clone(),root["owner"].clone());
        row["root_obj"]=root_obj;row["root_owner"]=root_owner;
    }
    let (mut data, ops) = cached(db, team, obj);
    let runs = ai_runs(db);
    let me_nick = t["members"].as_array().into_iter().flatten().find(|m| m["user"] == v["me"]).and_then(|m| m["nick"].as_str()).unwrap_or("").to_string();
    let tag = |items: &mut Vec<Value>, o: &str, origin: i64, ops: &[Value]| {
        for it in items.iter_mut() {
            let id = it["id"].clone();
            let kind = it["kind"].as_str().unwrap_or("").to_string();
            // 状态改动只收这类事项认识的状态：别人本机能发任意 to，原来原样进 pending、界面拼进 HTML（自检 High）
            let ok = |x: &Value| x["op"]["k"] != "status" || statuses(&kind).contains(&x["op"]["to"].as_str().unwrap_or(""));
            it["obj"] = json!(o);
            it["origin"] = json!(if row["authority"]=="enterprise" {it["proposer_user"].as_i64().unwrap_or(origin)}else{origin});
            if row["authority"]=="enterprise" {it["part_owner"]=json!(origin);}
            it["team_project"] = json!(format!("{namespace}/{team}/{o}"));
            if let Some(r) = runs.values().find(|r| r["obj"] == o && r["item"] == id) {
                if let Some((st, at)) = r["sid"].as_str().and_then(|sid| ai_state(db, sid)) {
                    it["ai"] = json!({ "by": me_nick, "agent": r["agent"], "st": st, "at": at });
                }
            }
            it["pending"] = json!(ops.iter().filter(|x| x["op"]["item"] == id && ok(x)).map(|x| json!({ "seq": x["seq"], "by": x["author"], "at": x["created"], "k": x["op"]["k"], "to": x["op"]["to"], "user": x["op"]["user"], "summary": x["op"]["summary"] })).collect::<Vec<_>>());
        }
    };
    if row["kind"] == "project" {
        if let Some(d) = data.as_mut() {
            let mut items = d["items"].as_array_mut().map(std::mem::take).unwrap_or_default();
            tag(&mut items, obj, row["owner"].as_i64().unwrap_or(0), &ops);
            items.extend(adding(t, obj, &ops));
            // 并进来的部分（只有团队项目有）
            let mut parts = vec![];
            for p in row["parts"].as_array().into_iter().flatten() {
                let po = p["obj"].as_str().unwrap_or("");
                let (pd, pops) = cached(db, team, po);
                let mut pi = pd.as_ref().and_then(|d| d["items"].as_array().cloned()).unwrap_or_default();
                tag(&mut pi, po, p["owner"].as_i64().unwrap_or(0), &pops);
                parts.push(json!({ "obj": po, "owner": p["owner"], "owner_nick": p["owner_nick"], "title": p["title"], "has": pd.is_some(), "items": pi.len() }));
                items.extend(pi);
            }
            d["items"] = Value::Array(items);
            d["parts"] = json!(parts);
            if row["authority"]=="enterprise" {
                let items=d["items"].as_array().unwrap();let needs=items.iter().filter(|i|i["kind"]=="need"&&i["status"]!="dropped").collect::<Vec<_>>();
                d["progress"]=json!({"need":needs.len(),"accepted":needs.iter().filter(|i|i["status"]=="accepted").count(),"delivered":needs.iter().filter(|i|i["status"]=="delivered").count(),"doing":needs.iter().filter(|i|i["status"]=="doing").count(),"raised":needs.iter().filter(|i|i["status"]=="raised").count(),"blocked":items.iter().filter(|i|i["kind"]=="block"&&i["status"]=="open").count()});
            }
        }
    }
    let mut out = json!({ "team": team, "team_name": t["name"], "me": v["me"], "members": t["members"], "meta": row });
    out["data"] = data.unwrap_or(Value::Null);
    Some(out)
}

/// 成员新建、主人那台还没并进的事项（任务 133 第 3 步）：先按一条挂「等确认」的事项显示，id 是负的 seq，adding=true（不能再改）
fn adding(t: &Value, obj: &str, ops: &[Value]) -> Vec<Value> {
    ops.iter()
        .filter(|x| x["op"]["k"] == "add")
        .map(|x| {
            let by = x["author"].as_i64().unwrap_or(0);
            let nick = t["members"].as_array().into_iter().flatten().find(|m| m["user"].as_i64() == Some(by)).and_then(|m| m["nick"].as_str()).unwrap_or("").to_string();
            let kind = if x["op"]["kind"] == "todo" { "todo" } else { "need" };
            json!({ "id": -x["seq"].as_i64().unwrap_or(0), "kind": kind, "title": x["op"]["title"], "owner": "", "asker": nick, "due": x["op"]["due"], "status": statuses(kind)[0],
                    "history": [{ "to": statuses(kind)[0], "at": x["created"], "by": nick }], "obj": obj, "origin": Value::Null, "adding": true,
                    "pending": [{ "seq": x["seq"], "by": by, "at": x["created"], "k": "add" }] })
        })
        .collect()
}

/// 一条事项算上没并进的改动之后：(状态, 派给谁, 知悉的人)
fn effective(it: &Value) -> (String, Option<i64>, Vec<i64>) {
    let (mut status, mut assignee) = (it["status"].as_str().unwrap_or("").to_string(), it["assignee"].as_i64());
    let mut acks: Vec<i64> = it["acks"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    let kind = it["kind"].as_str().unwrap_or("");
    for p in it["pending"].as_array().into_iter().flatten() {
        match p["k"].as_str().unwrap_or("") {
            "status" => status = p["to"].as_str().unwrap_or(&status).to_string(),
            "hand_back" => status = done_of(kind).unwrap_or(&status).to_string(),
            "accept" => status = accepted_of(kind).unwrap_or(&status).to_string(),
            "assign" => assignee = p["user"].as_i64(),
            "ack" => {
                if let Some(u) = p["by"].as_i64().filter(|u| !acks.contains(u)) {
                    acks.push(u);
                }
            }
            _ => {}
        }
    }
    (status, assignee, acks)
}

/// 谁做完的：还没并进的改动、交回、改动记录里最后一次；都没有就是事项所在那台自己做完的
fn finished_by(it: &Value) -> Option<i64> {
    let done = |x: &&Value| x["ok"] != false && (x["k"] == "hand_back" || x["k"] == "status" && x["to"] == "delivered");
    let last = |k: &str| it[k].as_array().and_then(|l| l.iter().rev().find(done)).and_then(|x| x["by"].as_i64());
    last("pending").or_else(|| it["hand_back"]["by"].as_i64()).or_else(|| last("log")).or_else(|| it["origin"].as_i64())
}

/// 首页「待处理」里团队的事（按团队分）：派给我的、别人交回来等我验收的、要我知悉的决定（7 天内）
pub fn todo(db: &Connection) -> Value {
    if crate::enterprise::session::validate_realm(db).is_err(){return json!([])}
    todo_unchecked(db)
}
fn todo_unchecked(db:&Connection)->Value {
    let v = view(db);
    let me = v["me"].as_i64().unwrap_or(0);
    let week = now() - 7 * 86400;
    let mut out = vec![];
    for t in v["teams"].as_array().into_iter().flatten() {
        let tid = t["id"].as_str().unwrap_or("");
        let mut rows = vec![];
        for r in t["recoveries"].as_array().into_iter().flatten().filter(|r|r["state"]=="pending"&&r["nominee"]==me&&r["expires"].as_i64().is_some_and(|n|n>now())){
            rows.push(json!({"k":"recovery","team":tid,"project":r["root"],"recovery":r["id"],"title":"企业资产接管确认","project_title":r["name"]}));
        }
        for r in t["task_results"].as_array().into_iter().flatten().filter(|r|r["state"]=="ready"){
            rows.push(json!({"k":"ai_result","team":tid,"project":r["project"],"result":r["id"],"title":"AI交回结果待确认","project_title":t["projects"].as_array().into_iter().flatten().find(|p|p["obj"]==r["project"]).map(|p|p["title"].clone())}));
        }
        for r in t["transfers"].as_array().into_iter().flatten().filter(|r|r["expires"].as_i64().is_some_and(|n|n>now())){
            let mine_pending=r["state"]=="collecting"&&r["parts"].as_array().into_iter().flatten().any(|p|p["owner"]==me&&p["decision"]=="pending");
            if mine_pending||r["state"]=="ready"&&r["initiator"]==me {
                rows.push(json!({"k":"transfer","team":tid,"project":r["root"],"transfer":r["id"],"title":"项目归属确认","project_title":t["projects"].as_array().into_iter().flatten().find(|p|p["obj"]==r["root"]).map(|p|p["title"].clone()),"state":r["state"]}));
            }
        }
        for p in t["projects"].as_array().into_iter().flatten().filter(|p| p["readable"] == true) {
            let Some(o) = object_in(db, &v, tid, p["obj"].as_str().unwrap_or("")) else { continue };
            let lead = p["owner"].as_i64().unwrap_or(0);
            for it in o["data"]["items"].as_array().into_iter().flatten() {
                let (status, assignee, acks) = effective(it);
                let origin = it["origin"].as_i64().unwrap_or(0);
                let base = json!({ "team": tid, "project": p["obj"], "project_title": p["title"], "obj": it["obj"], "item": it["id"], "title": it["title"], "kind": it["kind"], "origin": origin });
                let mut r = base.clone();
                if assignee == Some(me) && !FINISHED.contains(&status.as_str()) {
                    r["k"] = json!("assigned");
                } else if status == "delivered" && it["kind"] == "need" && (me == origin || me == lead) && finished_by(it) != Some(me) {
                    r["k"] = json!("accept");
                    r["hand_back"] = it["hand_back"].clone();
                } else if it["kind"] == "decision" && me != origin && !acks.contains(&me) && it["history"].as_array().into_iter().flatten().any(|h| h["at"].as_i64().unwrap_or(0) > week) {
                    r["k"] = json!("ack");
                } else {
                    continue;
                }
                rows.push(r);
            }
        }
        if !rows.is_empty() {
            out.push(json!({ "team": tid, "team_name": t["name"], "rows": rows }));
        }
    }
    json!(out)
}

/// MCP list_work_projects 的团队项目：我参与的（只读），waiting_on_me = 派给我的、还没做完的
pub fn projects_for_agent(db: &Connection) -> Vec<Value> {
    if crate::enterprise::session::validate_realm(db).is_err(){return vec![]}
    projects_for_agent_unchecked(db)
}
fn projects_for_agent_unchecked(db:&Connection)->Vec<Value>{
    let Ok((namespace,_))=crate::enterprise::namespace::active(db) else{return vec![]};let namespace=&namespace;
    let v = &view(db);
    let me = v["me"].as_i64().unwrap_or(0);
    v["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| {
            t["projects"].as_array().into_iter().flatten().filter(|p| p["readable"] == true && p["has"] == true).map(move |p| {
                let o = object_in(db, v, t["id"].as_str().unwrap_or(""), p["obj"].as_str().unwrap_or(""));
                let data = o.as_ref().map(|o| o["data"].clone()).unwrap_or(Value::Null);
                let mine: Vec<Value> = data["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|it| {
                        let (s, a, _) = effective(it);
                        a == Some(me) && !FINISHED.contains(&s.as_str())
                    })
                    .map(|it| json!({ "item": it["id"], "team_project": it["team_project"], "kind": it["kind"], "title": it["title"], "due": it["due"], "status": it["status"] }))
                    .collect();
                json!({ "team": t["id"], "team_name": t["name"], "team_project": format!("{}/{}/{}", namespace,t["id"].as_str().unwrap_or(""), p["obj"].as_str().unwrap_or("")),
                        "name": p["title"], "lead": p["owner_nick"], "shared_by": p["sharer_nick"], "goal": data["goal"], "status": data["status"], "progress": data["progress"],
                        "waiting_on_me": mine, "read_only": true })
            }).collect::<Vec<_>>()
        })
        .collect()
}

/// MCP get_work_project(team_project=带身份范围的不透明引用)：事项带派给谁、知悉了几人、交回的结果、出示过的原话、还没并进的改动
pub fn project_for_agent(db: &Connection, team_project: &str) -> Result<Value, String> {
    crate::enterprise::session::validate_realm(db).map_err(|e|e.message)?;
    project_for_agent_unchecked(db,team_project)
}
fn project_for_agent_unchecked(db:&Connection,team_project:&str)->Result<Value,String>{
    let (team,obj)=crate::enterprise::namespace::parse_reference(db,team_project)?;
    let o = object(db, team, obj).filter(|o| o["meta"]["readable"] == true).ok_or("没有该团队项目，或你不是参与人")?;
    if o["data"].is_null() {
        return Err("该团队项目尚未收到密钥，正在等待其他参与人的电脑发送".into());
    }
    let nick: HashMap<i64, String> = o["members"].as_array().into_iter().flatten().filter_map(|m| Some((m["user"].as_i64()?, m["nick"].as_str()?.to_string()))).collect();
    let name = |u: &Value| u.as_i64().and_then(|u| nick.get(&u).cloned()).map_or(Value::Null, Value::from);
    let mut d = o["data"].clone();
    if let Some(items) = d["items"].as_array_mut() {
        for it in items.iter_mut() {
            let (s, a, acks) = effective(it);
            it["status"] = json!(s);
            it["assignee"] = name(&json!(a));
            it["acks"] = json!(acks.len());
            it["from"] = name(&it["origin"]);
            for k in ["log", "origin", "obj"] {
                it.as_object_mut().map(|m| m.remove(k));
            }
        }
    }
    d["team"] = o["team_name"].clone();
    d["lead"] = o["meta"]["owner_nick"].clone();
    d["shared_by"] = o["meta"]["sharer_nick"].clone();
    d["read_only"] = json!(true);
    Ok(d)
}

// ── 界面上的操作（POST /api/teams） ──

pub async fn act(app: &Shared, b: &Value) -> Result<Value, String> {
    act_scoped(app,b,None).await.map_err(|e|e.message)
}
pub(crate) async fn act_scoped(app:&Shared,b:&Value,stamp:Option<&crate::enterprise::namespace::Stamp>)->crate::enterprise::transport::Result<Value>{
    let _scope=crate::enterprise::namespace::read_lease().await;
    if let Some(stamp)=stamp{tokio::task::block_in_place(||stamp.check(&app.db())).map_err(|e|crate::enterprise::transport::Failure::at(409,e))?;}
    let auth=crate::enterprise::session::Auth::load(app)?;
    if let Some(request)=b.get("access_request"){return access_requests::act(app,&auth,request).await}
    if let Some(speech)=b.get("enterprise_speech"){let prepared=crate::enterprise::speech::prepare(app,&auth,speech).await?;drop(_scope);return crate::enterprise::speech::transcribe(app,&auth,prepared).await}
    if let Some(management)=b.get("enterprise_admin"){
        let value=crate::enterprise::management::act(app,&auth,management).await?;
        if management["action"]=="backup_download"{drop(_scope);return crate::enterprise::backup_files::download(app,&auth,&value).await}
        return Ok(value)
    }
    if let Some(command)=b.get("corporate"){return crate::enterprise::project_commands::act(app,&auth,command).await}
    act_with(app, &auth.base, &auth.token, b).await.map_err(|e|crate::enterprise::transport::Failure::at(400,e))
}

/// 对一样共享发一条改动（第二期）：用当前版本的项目钥匙加密；刚好换了版本就重读一次再发
pub(crate) async fn send_op(app: &Shared, base: &str, tok: &str, team: &str, obj: &str, op: Value) -> Result<(), String> {
    // ponytail: 官网一条改动的密文上限 16 KB（TEAM_OP_MAX），加密 + base64 后约放大 4/3；更长的成品要走项目资料（另一样共享）再放链接
    if op.to_string().len() > 11_500 {
        return Err("这次改动太长了（交回的总结加成品约 11 KB 以内）：长文放进仓库或文档里，交回里放链接".into());
    }
    check_private_endpoint(app,base).await?;
    let me = crate::enterprise::session::device(app)?;
    let pub_ = B64.encode(x25519_dalek::PublicKey::from(&me).as_bytes());
    for attempt in 0..2 {
        let st = call(base, tok, "state", json!({ "team": team, "pub": pub_ })).await?;
        let o = st["objects"].as_array().into_iter().flatten().find(|o| o["id"] == obj && o["readable"] == true && o["visibility"] == "participants").cloned().ok_or("该项目已不存在，或你不是参与人")?;
        let pk = Some(&o["wrap"]).filter(|w| w.is_object()).and_then(|w| carry::unwrap(&me, w).ok()).ok_or("尚未收到该项目的密钥，正在等待其他参与人的电脑发送")?;
        match call(base, tok, "op", json!({ "team": team, "obj": obj, "ver": o["ver"], "ops": [carry::pack(&pk, &op)?] })).await {
            Err(e) if e.contains("刚更新过") && attempt == 0 => continue,
            r => return r.map(|_| ()),
        }
    }
    Err("项目持续更新中，请稍后重试".into())
}

/// MCP hand_back 带 team_project（第二期）：派给我的团队事项，AI 交回结果 → 先进本机「待处理」，人点了「交回」才发出去。
/// 同一调用方对同一条再交一次：替换前一份。返回 (审批编号, 事项标题)
pub fn hand_back_request(db: &Connection, team_project: &str, item: i64, summary: &str, links: &[String], doc: &str, who: &str, tag: &str) -> Result<(i64, String), String> {
    crate::enterprise::session::validate_realm(db).map_err(|e|e.message)?;
    hand_back_request_unchecked(db,team_project,item,summary,links,doc,who,tag)
}
fn hand_back_request_unchecked(db:&Connection,team_project:&str,item:i64,summary:&str,links:&[String],doc:&str,who:&str,tag:&str)->Result<(i64,String),String>{
    let (team,obj)=crate::enterprise::namespace::parse_reference(db,team_project)?;
    let o = object(db, team, obj).filter(|o| o["meta"]["readable"] == true).ok_or("没有该团队项目，或你不是参与人")?;
    let it = o["data"]["items"].as_array().into_iter().flatten().find(|it| it["id"] == item && it["obj"] == obj).cloned().ok_or("这个团队项目里没有这条事项：用 get_work_project 里事项的 id 与它的 team_project")?;
    if it["kind"] == "decision" {
        return Err("决定类事项不用交回结果".into());
    }
    let title = it["title"].as_str().unwrap_or("").to_string();
    let mut payload = json!({ "namespace":crate::enterprise::namespace::active(db)?.0, "team": team, "team_name": o["team_name"], "obj": obj, "item": item, "title": title, "summary": summary, "links": links, "by": who, "by_tag": tag, "command_id":hex::encode(carry::random::<32>()) });
    payload["doc"] = json!(doc);
    let reason = format!("{who} 交回了团队事项「{title}」");
    let old: Option<i64> = db
        .query_row(
            "SELECT id FROM approvals WHERE action='team_hand_back' AND state='pending' AND json_extract(payload,'$.obj')=?1 AND json_extract(payload,'$.item')=?2 AND json_extract(payload,'$.by_tag')=?3",
            params![obj, item, tag],
            |r| r.get(0),
        )
        .ok();
    let id = match old {
        Some(id) => {
            let previous:Value=db.query_row("SELECT payload FROM approvals WHERE id=?1",[id],|r|r.get::<_,String>(0)).ok().and_then(|s|serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
            if ["namespace","team","obj","item","summary","links","doc"].iter().all(|k|previous[*k]==payload[*k]) {payload["command_id"]=json!(corporate_approval_key(&previous));}
            db.execute("UPDATE approvals SET payload=?1, reason=?2, created=?3 WHERE id=?4", params![payload.to_string(), reason, now(), id]).map_err(|e| e.to_string())?;
            id
        }
        None => {
            db.execute("INSERT INTO approvals (action, payload, reason, created) VALUES ('team_hand_back', ?1, ?2, ?3)", params![payload.to_string(), reason, now()]).map_err(|e| e.to_string())?;
            db.last_insert_rowid()
        }
    };
    Ok((id, title))
}

/// 团队交回（MCP hand_back 带 team_project，用户在「待处理」里点了交回）：发一条交回的改动
fn corporate_approval_key(p:&Value)->String {
    p["command_id"].as_str().map(str::to_owned).unwrap_or_else(||hex::encode(Sha256::digest(format!("nuttle-corporate-approval/v1:{p}").as_bytes())))
}
pub(crate) async fn hand_back_under_lease(app:&Shared,p:&Value,_scope:&crate::enterprise::namespace::ReadLease)->Result<(),String> {
    tokio::task::block_in_place(||crate::enterprise::namespace::approval_scope(&app.db(),p))?;
    let auth=crate::enterprise::session::Auth::load(app).map_err(|e|e.message)?;
    let corporate=tokio::task::block_in_place(||object(&app.db(),p["team"].as_str().unwrap_or(""),p["obj"].as_str().unwrap_or("")));
    if let Some(o)=corporate.filter(|o|o["meta"]["authority"]=="enterprise") {
        let key=corporate_approval_key(p);
        let known=tokio::task::block_in_place(||crate::enterprise::project_commands::known(&app.db(),&auth.namespace,&key)).map_err(|e|e.message)?;
        let command=if known {json!({"action":"retry","request_id":key,"confirm":true})}else{json!({"action":"hand_back","team":p["team"],"id":p["obj"],"base":o["meta"]["ver"],"item":p["item"],"summary":p["summary"],"links":p["links"],"request_id":key,"confirm":true})};
        crate::enterprise::project_commands::act(app,&auth,&command).await.map_err(|e|e.message)?;wake();return Ok(())
    }
    hand_back_with(app, &auth.base, &auth.token, p).await
}

async fn hand_back_with(app: &Shared, base: &str, tok: &str, p: &Value) -> Result<(), String> {
    let op = json!({ "k": "hand_back", "item": p["item"], "summary": p["summary"], "links": p["links"], "doc": p["doc"], "at": now() });
    send_op(app, base, tok, p["team"].as_str().unwrap_or(""), p["obj"].as_str().unwrap_or(""), op).await?;
    wake();
    Ok(())
}

pub(crate) async fn act_with(app: &Shared, base: &str, tok: &str, b: &Value) -> Result<Value, String> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    if b["refresh"] == true {
        return round_with(app, base, tok).await;
    }
    check_private_endpoint(app,base).await?;
    if let Some(edit) = b.get("material_document") {
        return documents::save(app, base, tok, edit).await;
    }
    if let Some(c) = b.get("create") {
        let me = crate::enterprise::session::device(app)?;
        let key = carry::random::<32>();
        let w = carry::wrap(&me, x25519_dalek::PublicKey::from(&me).as_bytes(), &key);
        call(base, tok, "create", json!({ "name": s(&c["name"]).trim(), "pub": B64.encode(x25519_dalek::PublicKey::from(&me).as_bytes()), "key": w })).await?;
    } else if let Some(c) = b.get("invite") {
        call(base, tok, "invite", json!({ "team": c["team"], "email": c["email"] })).await?;
    } else if let Some(c) = b.get("respond") {
        call(base, tok, "respond", json!({ "invite": c["invite"], "accept": c["accept"] == true })).await?;
    } else if let Some(c) = b.get("revoke") {
        call(base, tok, "revoke", json!({ "team": c["team"], "invite": c["invite"] })).await?;
    } else if let Some(c) = b.get("leave") {
        call(base, tok, "leave", json!({ "team": c["team"] })).await?;
    } else if let Some(c) = b.get("remove") {
        call(base, tok, "remove", json!({ "team": c["team"], "user": c["user"] })).await?;
    } else if let Some(c) = b.get("transfer") {
        call(base, tok, "transfer", json!({ "team": c["team"], "user": c["user"] })).await?;
    } else if let Some(c) = b.get("nick") {
        call(base, tok, "nick", json!({ "team": c["team"], "nick": s(&c["nick"]).trim() })).await?;
    } else if let Some(c) = b.get("new_project") {
        // 在团队里新建项目（第二期）：本机建一件在做并直接共享进来，之后同一套页面
        let name = s(&c["name"]).trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("项目名 1～60 个字".into());
        }
        let id = crate::work::save_project(&app.db(), &json!({ "name": name }))?;
        return Box::pin(act_with(app, base, tok, &json!({ "share": { "team": c["team"], "kind": "project", "id": id, "members": c["members"] } }))).await;
    } else if let Some(c)=b.get("material_ref") {
        let action=s(&c["action"]);
        if !matches!(action.as_str(),"link"|"unlink")||!["team","project","material"].iter().all(|k|c[*k].as_str().is_some_and(material_id))||c["base"].as_i64().is_none_or(|n|n<0||n>=9_007_199_254_740_991)||c["request_id"].as_str().is_none_or(|id|id.len()!=64||!id.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))){return Err("资料引用参数不正确".into())}
        let me=crate::enterprise::session::device(app)?;let state=call(base,tok,"state",json!({"team":c["team"],"pub":B64.encode(x25519_dalek::PublicKey::from(&me).as_bytes())})).await?;
        if state["material_refs_version"]!=1{return Err("团队服务尚不支持资料引用，请升级服务后重试".into())}
        call(base,tok,&format!("material/{action}"),json!({"team":c["team"],"project":c["project"],"material":c["material"],"base":c["base"],"request_id":c["request_id"]})).await?;
    } else if let Some(c) = b.get("share") {
        // 共享 / 改参与人 / 并进别人的团队项目（parent）：记下来，这一轮就放上去。收藏与关注清单一人一份（id 0）
        let kind = s(&c["kind"]);
        let id = if matches!(kind.as_str(), "favs" | "follows") { 0 } else { c["id"].as_i64().unwrap_or(0) };
        if !KINDS.contains(&kind.as_str()) || (id <= 0 && matches!(kind.as_str(), "project" | "topic")) {
            return Err("只能共享在做、知识主题、收藏或关注清单".into());
        }
        let scope=c["scope_project"].as_str();
        if !c["scope_project"].is_null()&&scope.is_none(){return Err("项目资料范围不正确".into())}
        if let Some(scope)=scope {
            if kind=="project"||!c["parent"].is_null()||!material_id(scope)||!material_id(&s(&c["team"])){return Err("项目资料范围不正确".into())}
            let v=view(&app.db());let valid=v["teams"].as_array().into_iter().flatten().filter(|t|t["id"]==c["team"]).flat_map(|t|t["projects"].as_array().into_iter().flatten()).any(|p|p["obj"]==scope&&p["readable"]==true);
            if !valid{return Err("没有可共享资料的项目，或你不是参与人".into())}
        }
        let src = scope.map_or_else(||format!("{kind}:{id}"),|p|format!("{kind}:{id}@{}/{p}",s(&c["team"])));
        {
            let db = app.db();
            if projection(&db, &src, "", None).is_none() {
                return Err(if kind == "project" { "没有该项目" } else { "没有该知识主题" }.into());
            }
            let mut all = shares(&db);
            if let Some(old) = all.get(&src).filter(|o| o["team"] != c["team"]) {
                return Err(format!("已经共享到另一个团队了（{}）", s(&old["team"])));
            }
            if all.get(&src).is_some_and(|o| o["obj"].is_string() && o["parent"] != c["parent"] && !c["parent"].is_null()) {
                return Err("这件在做已单独共享，请先取消共享再并入其他项目".into());
            }
            let members: Vec<i64> = c["members"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
            let e = all.entry(src).or_insert_with(|| json!({ "team": c["team"] }));
            if let Some(scope)=scope {e["scope_project"]=json!(scope);if e["client_ref"].is_null(){e["client_ref"]=json!(hex::encode(carry::random::<32>()));}}
            e["members"] = json!(members);
            e["access_request_guard"] = c["access_request_guard"].clone();
            if c["parent"].is_string() && e["obj"].is_null() {
                e["parent"] = c["parent"].clone();
            }
            e["h"] = json!("");
            save_shares(&db, &all);
        }
    } else if let Some(c) = b.get("unshare") {
        call(base, tok, "unshare", json!({ "team": c["team"], "id": c["obj"] })).await?;
        let db = app.db();
        let mut all = shares(&db);
        all.retain(|_, v| v["obj"] != c["obj"]);
        save_shares(&db, &all);
    } else if let Some(c) = b.get("op") {
        // 第二期：改状态、派单、交回、验收、知悉、申请看原话
        let k = s(&c["k"]);
        if !matches!(k.as_str(), "status" | "assign" | "hand_back" | "accept" | "ack" | "reveal_ask" | "add" | "ai") {
            return Err("不认识的改动".into());
        }
        let title = s(&c["title"]);
        if k == "add" && (title.trim().is_empty() || title.chars().count() > 200) {
            return Err("写一句要做什么（200 字以内）".into());
        }
        if k == "status" && !["need", "todo", "block", "decision"].iter().any(|kd| statuses(kd).contains(&s(&c["to"]).as_str())) {
            return Err("不认识的状态".into());
        }
        let summary = s(&c["summary"]);
        if k == "hand_back" && (summary.trim().is_empty() || summary.chars().count() > 2000) {
            return Err("交回要写做了什么（2000 字以内）".into());
        }
        let doc = s(&c["doc"]);
        if k == "hand_back" && doc.trim().chars().count() > DOC_MAX {
            return Err("成品正文最多 3000 字：长文放进仓库或文档里，交回里放链接".into());
        }
        let mut op = json!({ "k": k, "item": c["item"], "to": c["to"], "user": c["user"], "summary": summary.trim(), "links": c["links"], "at": now() });
        if k == "add" {
            op["title"] = json!(title.trim());
            op["kind"] = json!(if c["kind"] == "todo" { "todo" } else { "need" });
            op["due"] = c["due"].clone();
        }
        if k == "ai" {
            op["agent"] = json!(cut(&s(&c["agent"]), 30));
        }
        if k == "hand_back" && !doc.trim().is_empty() {
            op["doc"] = json!(doc.trim());
        }
        send_op(app, base, tok, &s(&c["team"]), &s(&c["obj"]), op).await?;
    } else if let Some(c) = b.get("follow") {
        // 团队资料的关注清单里「我也关注」（第二期）：作者或关键词加进本机的关注
        let db = app.db();
        if c["author"].is_object() {
            crate::follows::set_author(&db, &json!({ "platform": c["author"]["platform"], "author_id": c["author"]["author_id"], "author": c["author"]["author"], "on": true }))?;
        } else if let Some(k) = c["keyword"].as_str().map(str::trim).filter(|k| !k.is_empty()) {
            let mut kw = crate::follows::keywords(&db);
            if !kw.iter().any(|x| x == k) {
                kw.push(k.to_string());
            }
            crate::follows::set(&db, &json!({ "keywords": kw }))?;
        } else {
            return Err("要给作者或关键词".into());
        }
        return Ok(view(&db));
    } else {
        return Err("不认识的操作".into());
    }
    round_with(app, base, tok).await
}

#[cfg(test)]
#[path="team_scope_tests.rs"]
mod scope_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_revocations_clear_cached_material_without_a_team_decryption_key() {
        let (a,_d)=app();let db=a.db();let team="a".repeat(24);
        for (id,authority) in [("removed","personal"),("denied","personal"),("allowed","personal"),("corporate","enterprise")] {
            db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,ops,owner,sharer,visibility,readable,members,ver,updated,authority) VALUES (?1,?2,'topic','Fixture','{\"summary\":\"old\"}','[{\"old\":true}]',1,1,'team',1,'[]',1,1,?3)",params![team,id,authority]).unwrap();
        }
        assert!(prune_revoked_cache(&db,&team,&json!({})).is_err());
        assert!(prune_revoked_cache(&db,&team,&json!({"objects":[{"id":"allowed","readable":true},{"id":"denied"}]})).is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),4);
        prune_revoked_cache(&db,&team,&json!({"objects":[{"id":"allowed","readable":true},{"id":"denied","readable":false}]})).unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache WHERE obj_id='removed'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        let denied:(bool,Option<String>,String)=db.query_row("SELECT readable,data,ops FROM team_cache WHERE obj_id='denied'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(denied,(false,None,"[]".into()));
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache WHERE obj_id IN ('allowed','corporate') AND data IS NOT NULL AND readable=1",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        prune_revoked_cache(&db,&team,&json!({"objects":[]})).unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM team_cache",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn readonly_team_round_fetches_state_and_never_wraps_rekeys_or_publishes() {
        let (a,d)=app();let team="a".repeat(24);let device=StaticSecret::from([7u8;32]);let key=[9u8;32];
        let public=*x25519_dalek::PublicKey::from(&device).as_bytes();
        let state=json!({"objects":[],"kv":1,"key":carry::wrap(&device,&public,&key),"rekey":true,"me":{"role":"owner"},"devices":[{"install_id":"new-device","user":2,"pub":B64.encode(public),"keyed":false}]});
        let requests=std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));let seen=requests.clone();
        let router=axum::Router::new().fallback(move |uri:axum::http::Uri| {let state=state.clone();let seen=seen.clone();async move {seen.lock().unwrap().push(uri.path().to_owned());axum::Json(state)}});
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let base=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move{axum::serve(listener,router).await.unwrap();});
        let result=team_round(&a,&base,"fixture",&device,&B64.encode(public),&json!({"id":team}),1,true).await;
        server.abort();result.unwrap();assert_eq!(*requests.lock().unwrap(),vec!["/api/v1/team/state".to_owned()]);
        tokio::task::block_in_place(||drop((a,d)));
    }

    #[test]
    fn team_material_references_share_one_original_and_unlink_independently() {
        let (app,_dir)=app();let db=app.db();let team="a".repeat(24);let first="b".repeat(24);let second="c".repeat(24);let material="d".repeat(24);
        save(&db,&json!({"me":1,"teams":[{"id":team,"name":"References","members":[{"user":1,"nick":"Member"},{"user":2,"nick":"Source"}]}]}));
        let refs=json!([{"id":material,"revision":1,"active":true,"actor":1,"updated":1}]);
        for root in [&first,&second] {db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,material_refs) VALUES (?1,?2,'project','Root','{\"items\":[]}',1,1,'participants',1,'[{\"user\":1}]',1,1,?3)",params![team,root,refs.to_string()]).unwrap();}
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated) VALUES (?1,?2,'topic','Global material','{\"summary\":\"Original\"}',2,2,'team',1,'[{\"user\":2}]',1,1)",params![team,material]).unwrap();
        let v=view(&db);for root in v["teams"][0]["projects"].as_array().unwrap(){assert_eq!(root["materials"][0]["reference"],true);assert_eq!(root["materials"][0]["obj"],material);assert_eq!(root["materials"][0]["owner"],2);}
        db.execute("UPDATE team_cache SET material_refs=?1 WHERE obj_id=?2",params![json!([{"id":material,"revision":2,"active":false,"actor":1,"updated":2}]).to_string(),first]).unwrap();
        let v=view(&db);let rows=v["teams"][0]["projects"].as_array().unwrap();assert!(rows.iter().find(|r|r["obj"]==first).unwrap()["materials"].as_array().unwrap().is_empty());assert_eq!(rows.iter().find(|r|r["obj"]==second).unwrap()["materials"].as_array().unwrap().len(),1);
        assert_eq!(object(&db,&team,&material).unwrap()["data"]["summary"],"Original");assert_eq!(v["teams"][0]["library"].as_array().unwrap().len(),1);
    }

    #[tokio::test]
    async fn scoped_material_old_service_rejects_before_any_upload() {
        let team="a".repeat(24);let project="b".repeat(24);let reference="c".repeat(64);
        let error=put("http://127.0.0.1:1","unused",&StaticSecret::from([7u8;32]),&team,&json!({"kv":1}),&[0u8;32],"topic",None,None,Some(&project),Some(&reference),0,0,"Private topic",&json!({"summary":"private material"}),1,&[1],None).await.unwrap_err();
        assert!(error.contains("尚不支持项目资料范围"));assert!(!error.contains("private material"));
    }

    #[test]
    fn scoped_material_sources_and_cache_keep_project_identity_and_current_access() {
        let team="a".repeat(24);let project="b".repeat(24);let material="c".repeat(24);
        assert_eq!(source_parts(&format!("topic:7@{team}/{project}")),Some(("topic",7)));
        assert_eq!(source_parts("topic:7"),Some(("topic",7)));
        assert_eq!(source_parts(&format!("project:7@{team}/{project}")),None);
        assert_eq!(source_parts("topic:7@bad/project"),None);
        let (app,_dir)=app();let db=app.db();
        save(&db,&json!({"me":1,"teams":[{"id":team,"name":"Scope fixture","members":[{"user":1,"nick":"Source"}]}]}));
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated) VALUES (?1,?2,'project','Root','{\"items\":[]}',1,1,'participants',1,'[{\"user\":1}]',1,1)",params![team,project]).unwrap();
        db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,scope_project) VALUES (?1,?2,'topic','Material','{\"summary\":\"Scoped summary\"}',1,1,'participants',1,'[{\"user\":1}]',1,1,?3)",params![team,material,project]).unwrap();
        let v=view(&db);assert_eq!(v["teams"][0]["projects"][0]["parts"].as_array().unwrap().len(),0);assert_eq!(v["teams"][0]["projects"][0]["materials"][0]["obj"],material);
        assert_eq!(object(&db,&team,&material).unwrap()["data"]["summary"],"Scoped summary");
        db.execute("UPDATE team_cache SET readable=0 WHERE obj_id=?1",[&project]).unwrap();
        assert!(object(&db,&team,&material).is_none());assert_eq!(view(&db)["teams"][0]["library"][0]["readable"],false);
        assert_eq!(view(&db)["teams"][0]["projects"][0]["materials"].as_array().unwrap().len(),0);
    }

    /// 主人离线期间对同一条连发两次：都生效；AI 只留痕的不挡；本机真的之后改过的才以本机为准（自检 High）
    #[test]
    fn offline_ops_on_same_item_all_apply() {
        let d = std::env::temp_dir().join(format!("nuttle-team-ops-{}", std::process::id()));
        let app = store::open(d.clone()).unwrap();
        let _rm = store::TempDir(d);
        let db = app.db();
        db.execute("INSERT INTO work_items (id, project_id, platform, chat_id, kind, title, status, created, updated) VALUES (5, 7, 'wechat-local', 'g', 'need', '导出 CSV', 'raised', 1, 1)", []).unwrap();
        // AI 想改但没生效的留痕，时间比两条改动都晚
        db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, quote, msg_ts, applied, created) VALUES (5, 'raised', 'dropped', 'ai', '', 1, 0, 999999)", []).unwrap();
        let c = Ctx { team: "t", team_name: "队", obj: "o", project: 7, owner: 1, lead: 1, members: [1, 2].into_iter().collect(), nicks: HashMap::new() };
        let ops = vec![(1, 2, 100, json!({ "k": "status", "item": 5, "to": "doing" })), (2, 2, 200, json!({ "k": "hand_back", "item": 5, "summary": "做好了" }))];
        apply_ops(&db, &c, &ops).unwrap();
        let st: String = db.query_row("SELECT status FROM work_items WHERE id=5", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "delivered", "第二条交回不该被第一条刚写的事件挡掉");
        // 本机人真的在之后改过：更早的改动以本机为准
        db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, quote, msg_ts, applied, created) VALUES (5, 'delivered', 'raised', 'human', '', 1, 1, 500)", []).unwrap();
        db.execute("UPDATE work_items SET status='raised' WHERE id=5", []).unwrap();
        apply_ops(&db, &c, &[(3, 2, 300, json!({ "k": "status", "item": 5, "to": "doing" }))]).unwrap();
        let st: String = db.query_row("SELECT status FROM work_items WHERE id=5", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "raised");
    }

    /// 成员新建事项（任务 133 第 3 步）：参与人的落进本机在做「要做」、提出人是他、改动记录有一条；不是参与人的不收
    #[test]
    fn member_add_lands_in_owner_project() {
        let (app, _dir) = app();
        let db = app.db();
        db.execute("INSERT INTO work_projects (id, name, goal, created, updated) VALUES (7, '团队项目', '', 1, 1)", []).unwrap();
        let c = Ctx { team: "t", team_name: "队", obj: "o", project: 7, owner: 1, lead: 1, members: [1, 2].into_iter().collect(), nicks: [(2, "阿明".to_string())].into_iter().collect() };
        let add = |t: &str| json!({ "k": "add", "title": t, "kind": "need" });
        apply_ops(&db, &c, &[(1, 2, 100, add("写接口")), (2, 3, 100, add("外人加的"))]).unwrap();
        let rows: Vec<(i64, String, String, String)> = db.prepare("SELECT id, title, asker, status FROM work_items WHERE project_id=7").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows.iter().map(|r| (r.1.as_str(), r.2.as_str(), r.3.as_str())).collect::<Vec<_>>(), [("写接口", "阿明", "raised")]);
        assert_eq!(titem(&db, "o", rows[0].0)["log"][0]["k"], "add");
        // 第 4 步：成员的 AI 在跑 → 记进 team_items（不进改动记录）；不认识的状态不改
        let ai = |to: &str| json!({ "k": "ai", "item": rows[0].0, "agent": "claude", "to": to });
        apply_ops(&db, &c, &[(3, 2, 200, ai("live")), (4, 2, 300, ai("bogus"))]).unwrap();
        let t = titem(&db, "o", rows[0].0);
        assert_eq!((t["ai"]["by"].as_str(), t["ai"]["st"].as_str(), t["log"].as_array().unwrap().len()), (Some("阿明"), Some("live"), 1));
        // 第 5 步：交回带成品正文；AI 运行记一条（谁、哪个 AI、用量、失败原因）
        apply_ops(&db, &c, &[(5, 2, now() + 60, json!({ "k": "hand_back", "item": rows[0].0, "summary": "好了", "doc": "正文\n第二行" })), (6, 2, 500, json!({ "k": "ai_run", "item": rows[0].0, "agent": "claude", "note": "超时", "tokens": 100 }))]).unwrap();
        let t = titem(&db, "o", rows[0].0);
        assert_eq!(t["hand_back"]["doc"], "正文\n第二行");
        // 等我验收只列别人做完的：阿明交回的算他的；没生效的改动不算；都没有 = 事项所在那台（和它的 AI）自己做完的
        assert_eq!(finished_by(&t), Some(2));
        assert_eq!(finished_by(&json!({ "origin": 1, "hand_back": null, "log": [{ "k": "status", "to": "delivered", "by": 2, "ok": false }] })), Some(1));
        assert_eq!(finished_by(&json!({ "origin": 1, "log": [], "pending": [{ "k": "hand_back", "by": 2 }] })), Some(2));
        let run = t["log"].as_array().unwrap().last().unwrap().clone();
        assert_eq!((run["k"].as_str(), run["by"].as_i64(), run["ok"].as_bool(), run["note"].as_str(), run["tokens"].as_u64()), (Some("ai_run"), Some(2), Some(false), Some("超时"), Some(100)));
    }

    fn app() -> (Shared, store::TempDir) {
        let d = std::env::temp_dir().join(format!("nuttle-team-{}-{}", std::process::id(), carry::random::<4>().iter().map(|b| format!("{b:02x}")).collect::<String>()));
        (std::sync::Arc::new(store::open(d.clone()).unwrap()), store::TempDir(d))
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn corporate_handoff_retains_source_mapping_and_legacy_sync_never_overwrites_authority() {
        let (a,_d)=app();let lease=crate::enterprise::namespace::read_lease().await;
        let team="a".repeat(24);let obj="b".repeat(24);
        let pid={let db=a.db();db.execute("INSERT INTO work_projects(name,convos,created,updated) VALUES ('Local source',?1,1,1)",[json!([{"platform":"wechat-local","chat_id":"bound-private"}]).to_string()]).unwrap();let pid=db.last_insert_rowid();
            let mut mapping=Map::new();mapping.insert(format!("project:{pid}"),json!({"team":team,"obj":obj,"members":[1,2]}));save_shares(&db,&mapping);
            save(&db,&json!({"me":1,"teams":[{"id":team,"name":"Team","members":[{"user":1,"nick":"Source"},{"user":2,"nick":"Lead"}]}]}));
            db.execute("INSERT INTO team_cache(team_id,obj_id,kind,title,data,owner,sharer,visibility,readable,members,ver,updated,authority) VALUES (?1,?2,'project','Corporate',?3,2,1,'participants',1,'[{\"user\":1},{\"user\":2}]',3,1,'enterprise')",params![team,obj,json!({"authority":"enterprise","name":"Corporate","items":[{"id":1,"kind":"need","title":"By source","status":"raised","proposer_user":1}]}).to_string()]).unwrap();pid};
        let state=json!({"objects":[{"id":obj,"owner":2,"authority":"enterprise"}],"kv":1});let t=json!({"id":team});
        let device=StaticSecret::from([7u8;32]);
        objects(&a,"http://127.0.0.1:1","unused",&device,&team,&state,&[0u8;32],false).await.unwrap();
        assert!(!mine(&a,"http://127.0.0.1:1","unused",&device,&t,&state,&[0u8;32],1,"Source",&HashMap::new()).await.unwrap());
        {let db=a.db();let mapping=shares(&db);assert_eq!(mapping[&format!("project:{pid}")]["mode"],"enterprise");assert_eq!(mapping[&format!("project:{pid}")]["obj"],obj);
            assert!(crate::team_sources::bound(&db,pid,"wechat-local","bound-private").is_ok());
            let project=object(&db,&team,&obj).unwrap();assert_eq!(project["meta"]["owner"],2);assert_eq!(project["meta"]["sharer"],1);assert_eq!(project["data"]["items"][0]["origin"],1);}
        drop(lease);
        tokio::task::block_in_place(||drop((a,_d)));
    }

    /// 共享出去的投影不带原话：在做的事项历史没有 quote / ref；知识出处里私人来源（微信、邮件）去掉原话，公开网页的留着
    #[test]
    fn projection_has_no_private_quotes() {
        let (a, _d) = app();
        let db = a.db();
        db.execute("INSERT INTO work_projects (name, goal, created, updated) VALUES ('官网改版项目', '月底上线', 1, 1)", []).unwrap();
        let pid = db.last_insert_rowid();
        db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, created, updated) VALUES (?1, 'wechat-local', 'g1', 'need', '加导出按钮', '我', '王总', 'doing', 1, 1)", [pid]).unwrap();
        let iid = db.last_insert_rowid();
        db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, platform, kind, ref_id, quote, msg_ts, created) VALUES (?1, NULL, 'doing', 'ai', 'wechat-local', 'message', 'm1', '王总：这个导出明天一定要有', 5, 5)", [iid]).unwrap();
        let (title, p) = projection(&db, &format!("project:{pid}"), "张三", None).unwrap();
        assert_eq!(title, "官网改版项目");
        let s = p.to_string();
        assert!(!s.contains("明天一定要有") && !s.contains("\"quote\"") && !s.contains("\"ref\""), "带了原话：{s}");
        assert_eq!(p["items"][0]["owner"], "张三", "「我」换成分享人的昵称");
        assert_eq!(p["items"][0]["asker"], "王总");
        assert_eq!(p["items"][0]["history"][0]["to"], "doing");
        assert_eq!(p["items"][0]["quotes"], 1, "有一句原话没带出来（可申请看）");
        assert!(p["progress"].get("mine").is_none());

        db.execute("INSERT INTO kb_topics (name, need, summary, created, updated) VALUES ('打标准则', '统一打标', '现状', 1, 1)", []).unwrap();
        let tid = db.last_insert_rowid();
        let ev = json!([{ "platform": "wechat-local", "kind": "message", "id": "m1", "quote": "群里的原话" }, { "platform": "mail", "kind": "mail", "id": "e1", "quote": "邮件原文" },
                        { "platform": "x", "kind": "post", "id": "p1", "quote": "公开的原话" }]);
        db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, created, updated) VALUES (?1, '先标主体', 1, ?2, 1, 1)", params![tid, ev.to_string()]).unwrap();
        db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, verdict, created, updated) VALUES (?1, '驳回的', 1, '[]', 'reject', 1, 1)", [tid]).unwrap();
        let (title, t) = projection(&db, &format!("topic:{tid}"), "张三", None).unwrap();
        let scoped=projection(&db,&format!("topic:{tid}@{}/{}","a".repeat(24),"b".repeat(24)),"张三",None).unwrap();
        assert_eq!(scoped,(title.clone(),t.clone()),"项目投影仍读同一原件，保原公开/私密来源投影规则");
        assert_eq!(title, "打标准则");
        let s = t.to_string();
        assert!(!s.contains("群里的原话") && !s.contains("邮件原文"), "私人来源的原话带出去了：{s}");
        assert!(s.contains("公开的原话"), "公开网页的原话不用去：{s}");
        assert_eq!(t["claims"].as_array().unwrap().len(), 1, "驳回的方案不共享");
        assert_eq!(t["claims"][0]["evidence"][0]["id"], "m1", "出处编号留着（第二期按条出示用）");

        // 收藏只放公开网页上的；关注清单不放微信群
        db.execute("INSERT INTO entity_tags (platform, kind, id, tag, note, by, ts) VALUES ('x', 'post', 'p9', '收藏', '开头好', 'human', 3), ('wechat-local', 'message', 'm9', '收藏', '', 'human', 4)", []).unwrap();
        db.execute("INSERT INTO entities (platform, kind, id, source, data) VALUES ('x', 'post', 'p9', 't', '{\"title\":\"露营清单\",\"url\":\"https://x.com/p9\",\"author\":\"阿青\"}')", []).unwrap();
        let (_, f) = projection(&db, "favs:0", "张三", None).unwrap();
        assert_eq!(f["items"].as_array().unwrap().len(), 1, "微信里收藏的不进团队：{f}");
        assert_eq!((f["items"][0]["title"].as_str(), f["items"][0]["note"].as_str()), (Some("露营清单"), Some("开头好")));
        store::set_setting(&db, "follows_wechat", r#"["g1"]"#).unwrap();
        store::set_setting(&db, "follows_keywords", r#"["剪辑"]"#).unwrap();
        let (_, w) = projection(&db, "follows:0", "张三", None).unwrap();
        assert_eq!(w["keywords"], json!(["剪辑"]));
        assert!(!w.to_string().contains("g1"), "关注的微信群不进团队：{w}");
    }

    /// 钥匙：团队钥匙按设备公钥包，别的电脑解不开；项目钥匙每个版本换一把，旧钥匙解不开新内容
    #[test]
    fn keys_wrap_and_rotate() {
        let (a, b, c) = (StaticSecret::from(carry::random::<32>()), StaticSecret::from(carry::random::<32>()), StaticSecret::from(carry::random::<32>()));
        let team = carry::random::<32>();
        let w = carry::wrap(&a, x25519_dalek::PublicKey::from(&b).as_bytes(), &team);
        assert_eq!(carry::unwrap(&b, &w).unwrap(), team);
        assert!(carry::unwrap(&c, &w).is_err(), "没包给它的电脑解不开");
        let title = carry::pack(&team, &json!("官网改版项目")).unwrap();
        assert_eq!(open_json(&team, &json!(title)), Some(json!("官网改版项目")));
        let (v1, v2) = (carry::random::<32>(), carry::random::<32>());
        let d2 = carry::pack(&v2, &json!({ "items": [] })).unwrap();
        assert!(open_json(&v1, &json!(d2)).is_none(), "上一版的项目钥匙解不开新版本");
        assert!(private_source("wechat-local") && private_source("wechat.local") && private_source("mail") && !private_source("x") && !private_source("xiaohongshu"));
    }

    /// 谁能做哪种改动：交付 = 做的人，验收 = 提出人或负责人，知悉与申请看原话谁都行
    #[test]
    fn who_may_change_what() {
        let (owner, lead, a, b) = (1, 2, 3, 4);
        assert!(may("status", "doing", a, owner, lead, None).is_ok(), "进行中谁都能改");
        assert!(may("status", "delivered", a, owner, lead, Some(b)).is_err(), "派给别人了，交付是做的人的事");
        assert!(may("hand_back", "delivered", b, owner, lead, Some(b)).is_ok());
        assert!(may("hand_back", "delivered", a, owner, lead, None).is_ok(), "没派给谁时谁做了谁交回");
        assert!(may("accept", "accepted", a, owner, lead, Some(a)).is_err(), "做的人不能自己验收");
        assert!(may("accept", "accepted", lead, owner, lead, Some(a)).is_ok() && may("accept", "accepted", owner, owner, lead, Some(a)).is_ok());
        assert!(may("assign", "", a, owner, lead, Some(a)).is_ok() && may("assign", "", b, owner, lead, Some(a)).is_err());
        assert!(may("ack", "", b, owner, lead, None).is_ok() && may("reveal_ask", "", b, owner, lead, None).is_ok());
        assert!(may("status", "dropped", a, owner, lead, None).is_err());
    }

    /// 对着本地的真官网（wrangler dev --local）两个人走一遍：NUTTLE_TEAM_BASE=http://127.0.0.1:8788（.dev.vars 里 DEV_ECHO_CODE=1）。
    /// 第一期：建团队 → 邀请 → 加入 → 递钥匙 → 共享在做给对方 → 对方读到 → 改了对方看到新版本 → 知识主题进团队资料 → 离开后换钥匙、缓存清掉。
    /// 第二期：B 改状态（A 不在线时 B 先看到「等确认」）→ A 应用、并进新版本；A 派给 B → B 待处理；B 交回 → A 验收；B 越权验收不生效；
    /// B 知悉决定；B 申请看原话 → A 出示 → B 看到；B 把自己的在做并进 A 的项目、A 改它的状态 → B 本机跟着变；B 共享关注清单 → A「我也关注」；A 在团队里新建项目
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn two_people_real_worker() {
        let base = std::env::var("NUTTLE_TEAM_BASE").expect("缺 NUTTLE_TEAM_BASE");
        let tag = hex::encode(carry::random::<3>());
        let login = |n: &str| {
            let (base, email, install) = (base.clone(), format!("{n}-{tag}@test.local"), hex::encode(carry::random::<12>()));
            async move {
                let (_, c) = crate::account::call(&base, "/api/v1/auth/code", json!({ "email": email, "consent": true })).await.unwrap();
                let (_, v) = crate::account::call(&base, "/api/v1/auth/verify", json!({ "email": email, "code": c["code"], "install_id": install })).await.unwrap();
                let (a, d) = app();
                store::set_setting(&a.db(), "install_id", &install).unwrap();
                // Match desktop startup before part_of validates the active account scope.
                crate::account::initialize_team_namespace(&a).unwrap();
                (a, d, v["token"].as_str().unwrap().to_string(), email, install)
            }
        };
        let (a, _da, ta, _, ia) = login("a").await;
        let (b, _db, tb, eb, ib) = login("b").await;
        let go = |x: &Shared, t: &str, body: Value| {
            let (x, t, base) = (x.clone(), t.to_string(), base.clone());
            async move { act_with(&x, &base, &t, &body).await }
        };
        let rd = |x: &Shared, t: &str| {
            let (x, t, base) = (x.clone(), t.to_string(), base.clone());
            async move { round_with(&x, &base, &t).await.unwrap() }
        };
        // A 建团队、邀请 B；B 在待处理里看到、加入
        let v = go(&a, &ta, json!({ "create": { "name": "囤囤鼠工作室" } })).await.unwrap();
        let team = v["teams"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(v["teams"][0]["keyed"], true, "新建者自己有团队钥匙");
        go(&a, &ta, json!({ "invite": { "team": team, "email": eb } })).await.unwrap();
        let v = rd(&b, &tb).await;
        let inv = v["invites"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(v["invites"][0]["team_name"], "囤囤鼠工作室");
        let key_b = || keyring::Entry::new("dev.nuttle.desktop", &format!("carry:{ib}:device")).unwrap().get_password();
        assert!(key_b().is_err(), "还没加入团队：钥匙串里不多出这台的密钥对");
        let v = go(&b, &tb, json!({ "respond": { "invite": inv, "accept": true } })).await.unwrap();
        assert_eq!(v["teams"][0]["keyed"], false, "刚加入：等 A 的电脑递钥匙");
        assert!(live(&b.db()), "加入了团队：推送通道要连着");
        // A 的电脑递钥匙（推送叫醒的那一轮）→ B 拿到
        rd(&a, &ta).await;
        let v = rd(&b, &tb).await;
        assert_eq!(v["teams"][0]["keyed"], true, "B 拿到团队钥匙：{v}");
        let (ua, ub) = (v["teams"][0]["owner"].as_i64().unwrap(), v["me"].as_i64().unwrap());
        // A 把一件在做共享给 B：一条需求（有一句原话）、一条决定
        let (pid, need, dec) = {
            let db = a.db();
            db.execute("INSERT INTO work_projects (name, goal, created, updated) VALUES ('官网改版项目', '月底上线', 1, 1)", []).unwrap();
            let pid = db.last_insert_rowid();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, created, updated) VALUES (?1, 'wechat-local', 'g1', 'need', '加导出按钮', '我', '王总', 'raised', 1, 1)", [pid]).unwrap();
            let need = db.last_insert_rowid();
            db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, quote, msg_ts, created) VALUES (?1, NULL, 'raised', 'ai', '王总：导出要带图片', 1, 1)", [need]).unwrap();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, created, updated) VALUES (?1, 'wechat-local', 'g1', 'decision', '先做 Windows 版', '', '王总', 'noted', ?2, ?2)", params![pid, now()]).unwrap();
            let dec = db.last_insert_rowid();
            db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, quote, msg_ts, created) VALUES (?1, NULL, 'noted', 'ai', '', ?2, ?2)", params![dec, now()]).unwrap();
            (pid, need, dec)
        };
        let v = go(&a, &ta, json!({ "share": { "team": team, "kind": "project", "id": pid, "members": [ub] } })).await.unwrap();
        assert_eq!(v["shares"][format!("project:{pid}")]["ver"], 1, "放上去了：{v}");
        let v = rd(&b, &tb).await;
        let p = &v["teams"][0]["projects"][0];
        assert_eq!(p["title"], "官网改版项目");
        assert_eq!(p["has"], true, "B 解开了内容：{v}");
        let obj = p["obj"].as_str().unwrap().to_string();
        let tp = crate::enterprise::namespace::reference(&b.db(),&team,&obj).unwrap();
        let d = project_for_agent_unchecked(&b.db(), &tp).unwrap();
        assert!(d["items"].as_array().unwrap().iter().any(|it| it["title"] == "加导出按钮" && it["quotes"] == 1));
        assert_eq!(projects_for_agent_unchecked(&b.db())[0]["team_project"], tp);
        let item = |x: &Shared, id: i64| object(&x.db(), &team, &obj).unwrap()["data"]["items"].as_array().unwrap().iter().find(|it| it["id"] == id).cloned().unwrap();
        let op = |k: &str, id: i64, extra: Value| {
            let mut c = json!({ "team": team, "obj": obj, "item": id, "k": k });
            c.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
            json!({ "op": c })
        };

        // 第二期 ① B 改成进行中：A 还没开（不跑一轮），B 先看到「等确认」；A 一轮后应用到本机、并进新版本
        go(&b, &tb, op("status", need, json!({ "to": "doing" }))).await.unwrap();
        let it = item(&b, need);
        assert_eq!((effective(&it).0.as_str(), it["pending"].as_array().unwrap().len()), ("doing", 1), "B 先按改动显示：{it}");
        rd(&a, &ta).await;
        assert_eq!(a.db().query_row("SELECT status FROM work_items WHERE id=?1", [need], |r| r.get::<_, String>(0)).unwrap(), "doing", "A 本机的在做跟着改了");
        rd(&b, &tb).await;
        let it = item(&b, need);
        assert_eq!((it["status"].as_str(), it["pending"].as_array().unwrap().len()), (Some("doing"), 0), "并进了 A 的新版本：{it}");
        // ② A 派给 B → B 的待处理；③ B 交回 → A 待验收；B 自己验收不生效；A 验收
        go(&a, &ta, op("assign", need, json!({ "user": ub }))).await.unwrap();
        rd(&b, &tb).await;
        let td = todo_unchecked(&b.db());
        assert!(td[0]["rows"].as_array().unwrap().iter().any(|r| r["k"] == "assigned" && r["item"] == need), "派给 B 的进了 B 的待处理：{td}");
        assert_eq!(projects_for_agent_unchecked(&b.db())[0]["waiting_on_me"][0]["title"], "加导出按钮", "B 的 AI 也看得到");
        go(&b, &tb, op("hand_back", need, json!({ "summary": "导出做好了，带图片", "links": ["https://example.com/pr/1"] }))).await.unwrap();
        go(&b, &tb, op("accept", need, json!({}))).await.unwrap();
        rd(&a, &ta).await;
        assert_eq!(a.db().query_row("SELECT status FROM work_items WHERE id=?1", [need], |r| r.get::<_, String>(0)).unwrap(), "delivered", "B 交回 → 已交付；B 自己验收不生效");
        let td = todo_unchecked(&a.db());
        assert!(td[0]["rows"].as_array().unwrap().iter().any(|r| r["k"] == "accept" && r["item"] == need && r["hand_back"]["summary"] == "导出做好了，带图片"), "A 待验收：{td}");
        let log = titem(&a.db(), &obj, need)["log"].clone();
        assert!(log.as_array().unwrap().iter().any(|e| e["k"] == "accept" && e["ok"] == false && e["by"].as_i64() == Some(ub)), "越权验收记了一笔、没生效：{log}");
        go(&a, &ta, op("accept", need, json!({}))).await.unwrap();
        assert_eq!(a.db().query_row("SELECT status FROM work_items WHERE id=?1", [need], |r| r.get::<_, String>(0)).unwrap(), "accepted");
        // B 的 AI 交回派给 B 的另一条（MCP hand_back 带 team_project）：先进 B 的待处理，B 点了交回才发出去
        let need2 = {
            let db = a.db();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, created, updated) VALUES (?1, 'wechat-local', 'g1', 'need', '列表加筛选', '我', '王总', 'raised', 1, 1)", [pid]).unwrap();
            db.last_insert_rowid()
        };
        rd(&a, &ta).await;
        go(&a, &ta, op("assign", need2, json!({ "user": ub }))).await.unwrap();
        rd(&b, &tb).await;
        let (apid, _) = hand_back_request_unchecked(&b.db(), &tp, need2, "筛选做好了", &["https://example.com/pr/2".to_string()], "", "Claude Code", "local:test").unwrap();
        let pl: String = b.db().query_row("SELECT payload FROM approvals WHERE id=?1", [apid], |r| r.get(0)).unwrap();
        assert_eq!(a.db().query_row("SELECT status FROM work_items WHERE id=?1", [need2], |r| r.get::<_, String>(0)).unwrap(), "raised", "B 还没点交回：没发出去");
        hand_back_with(&b, &base, &tb, &parse(&pl)).await.unwrap();
        rd(&a, &ta).await;
        assert_eq!(a.db().query_row("SELECT status FROM work_items WHERE id=?1", [need2], |r| r.get::<_, String>(0)).unwrap(), "delivered", "B 点了交回 → A 那边已交付");
        assert_eq!(titem(&a.db(), &obj, need2)["hand_back"]["summary"], "筛选做好了");
        // ④ B 知悉决定（A 的待处理不出现自己的决定）；⑤ B 申请看原话 → A 待处理出示 → B 看到
        rd(&b, &tb).await;
        assert!(todo_unchecked(&b.db())[0]["rows"].as_array().unwrap().iter().any(|r| r["k"] == "ack" && r["item"] == dec), "B 要知悉 A 记的决定");
        go(&b, &tb, op("ack", dec, json!({}))).await.unwrap();
        go(&b, &tb, op("reveal_ask", need, json!({}))).await.unwrap();
        rd(&a, &ta).await;
        let ap: (i64, String) = a.db().query_row("SELECT id, payload FROM approvals WHERE action='team_reveal' AND state='pending'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        reveal_decided(&a, &parse(&ap.1), true).unwrap();
        rd(&a, &ta).await;
        rd(&b, &tb).await;
        let it = item(&b, need);
        assert_eq!(it["reveals"][0]["quotes"][0]["text"], "王总：导出要带图片", "B 看到出示的原话：{it}");
        assert_eq!(item(&b, dec)["acks"], json!([ub]), "知悉记上了");
        assert!(todo_unchecked(&b.db()).as_array().unwrap().iter().all(|g| g["rows"].as_array().unwrap().iter().all(|r| r["k"] != "ack")), "知悉过的不再出现");

        // ⑥ B 把自己的在做并进 A 的项目：A 看到合在一起；A 改它的状态 → B 本机跟着变
        let (qid, qi) = {
            let db = b.db();
            db.execute("INSERT INTO work_projects (name, goal, created, updated) VALUES ('B 的客户群', '', 1, 1)", []).unwrap();
            let q = db.last_insert_rowid();
            db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, created, updated) VALUES (?1, 'wechat-local', 'g2', 'todo', '整理图片样例', '我', '李经理', 'open', 1, 1)", [q]).unwrap();
            (q, db.last_insert_rowid())
        };
        go(&b, &tb, json!({ "share": { "team": team, "kind": "project", "id": qid, "parent": obj } })).await.unwrap();
        assert!(part_of(&b.db(), qid).is_some_and(|r| r.ends_with(&format!("/{team}/{obj}"))), "B 的 AI 读这份时拿到整个团队项目的引用");
        rd(&a, &ta).await;
        let o = object(&a.db(), &team, &obj).unwrap();
        let qit = o["data"]["items"].as_array().unwrap().iter().find(|it| it["title"] == "整理图片样例").cloned().expect("A 看到 B 并进来的事项");
        assert_eq!(qit["origin"].as_i64(), Some(ub));
        assert!(object(&a.db(), &team, &obj).unwrap()["data"]["parts"].as_array().unwrap().len() == 1);
        go(&a, &ta, json!({ "op": { "team": team, "obj": qit["obj"], "item": qi, "k": "status", "to": "done" } })).await.unwrap();
        rd(&b, &tb).await;
        assert_eq!(b.db().query_row("SELECT status FROM work_items WHERE id=?1", [qi], |r| r.get::<_, String>(0)).unwrap(), "done", "A 改了 B 并进来的事项，B 本机跟着变");

        // ⑦ B 共享关注清单 → A 在团队资料里看到、「我也关注」；⑧ A 在团队里新建项目
        store::set_setting(&b.db(), "follows_keywords", r#"["露营"]"#).unwrap();
        go(&b, &tb, json!({ "share": { "team": team, "kind": "follows" } })).await.unwrap();
        let v = rd(&a, &ta).await;
        let lib = v["teams"][0]["library"].as_array().unwrap().iter().find(|r| r["kind"] == "follows").cloned().expect("A 看到 B 的关注清单");
        assert_eq!(object(&a.db(), &team, lib["obj"].as_str().unwrap()).unwrap()["data"]["keywords"], json!(["露营"]));
        go(&a, &ta, json!({ "follow": { "keyword": "露营" } })).await.unwrap();
        assert!(crate::follows::keywords(&a.db()).contains(&"露营".to_string()));
        let v = go(&a, &ta, json!({ "new_project": { "team": team, "name": "官网改版", "members": [ub] } })).await.unwrap();
        assert!(v["teams"][0]["projects"].as_array().unwrap().iter().any(|p| p["title"] == "官网改版"), "在团队里新建的项目：{v}");

        // B 换了密钥对（如被移出多端同步时删掉了）：重新登记 → A 那台按新公钥再递、成员页标「登记了新电脑」→ B 不会卡在等钥匙
        let _ = keyring::Entry::new("dev.nuttle.desktop", &format!("carry:{ib}:device")).unwrap().delete_credential();
        assert_eq!(rd(&b, &tb).await["teams"][0]["keyed"], false);
        let v = rd(&a, &ta).await;
        assert!(v["teams"][0]["members"].as_array().unwrap().iter().any(|m| m["user"].as_i64() == Some(ub) && m["new_device"].is_i64()), "A 看到 B 登记了新电脑：{v}");
        assert_eq!(rd(&b, &tb).await["teams"][0]["keyed"], true, "A 按新公钥递了钥匙");
        rd(&a, &ta).await;
        rd(&b, &tb).await;
        assert_eq!(item(&b, need)["status"], "accepted", "换了钥匙后照样读得到");

        // A 把一件在做共享给 B 后，B 共享一个知识主题进团队资料，A 读到；B 离开：缓存清掉，A 换团队钥匙，团队资料仍读得到、署名标已离开
        let tid = {
            let db = b.db();
            db.execute("INSERT INTO kb_topics (name, need, summary, created, updated) VALUES ('打标准则', '统一打标', '先标主体', 1, 1)", []).unwrap();
            db.last_insert_rowid()
        };
        go(&b, &tb, json!({ "share": { "team": team, "kind": "topic", "id": tid } })).await.unwrap();
        let v = rd(&a, &ta).await;
        let t = v["teams"][0]["library"].as_array().unwrap().iter().find(|r| r["kind"] == "topic").cloned().unwrap();
        assert_eq!(t["title"], "打标准则");
        assert_eq!(object(&a.db(), &team, t["obj"].as_str().unwrap()).unwrap()["data"]["summary"], "先标主体");
        go(&b, &tb, json!({ "leave": { "team": team } })).await.unwrap();
        assert_eq!(b.db().query_row("SELECT count(*) FROM team_cache", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(!live(&b.db()));
        let v = rd(&a, &ta).await;
        assert_eq!(v["err"], "", "换钥匙那轮出错：{v}");
        let lib = v["teams"][0]["library"].as_array().unwrap().iter().find(|r| r["kind"] == "topic").cloned().unwrap();
        assert_eq!(lib["owner"].as_i64(), Some(ua), "主题转给了所有者 A");
        assert!(lib["sharer_nick"].as_str().unwrap().starts_with("b-") && lib["sharer_left"] == true, "署名跟着人走：来自 B（已离开）：{lib}");
        assert_eq!(object(&a.db(), &team, lib["obj"].as_str().unwrap()).unwrap()["data"]["summary"], "先标主体", "换钥匙后 A 仍读得到");
        // 收尾：A 离开（只剩自己 = 删团队），删掉测试用的设备钥匙
        go(&a, &ta, json!({ "leave": { "team": team } })).await.unwrap();
        for i in [ia, ib] {
            if let Ok(e) = keyring::Entry::new("dev.nuttle.desktop", &format!("carry:{i}:device")) {
                let _ = e.delete_credential();
            }
        }
    }
}
