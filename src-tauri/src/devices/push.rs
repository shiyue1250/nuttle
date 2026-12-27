//! 出口：Webhook 推送。把用户选定范围内新进来的数据推到用户自己填的地址。
//! MCP（拉）不变；没有推送地址就什么都不发。后台每 15 秒一轮：扫描入队 → 发到期的 → 清旧记录，全在应用进程内。

use std::collections::HashSet;
use std::time::Duration;

use axum::http::StatusCode;
use hmac::{Hmac, Mac};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::api::Fail;
use crate::store::{self, now, Shared};

// feishu_bitable：地址是多维表格链接，用「来源 → 飞书」里的自建应用写入
// feishu：飞书群自定义机器人（在做的周报推送）
// bark / ntfy：手机通知
const FORMATS: &[&str] = &["json", "wecom", "dingtalk", "feishu_bitable", "feishu", "bark", "ntfy"];
/// 子条目（评论、聊天里的单条消息）：默认不推，免得一次浏览推几百条
const CHILD_KINDS: &[&str] = &["comment", "message"];
/// 退避：第 1~4 次失败后分别等这么久；第 5 次仍失败记 failed
const BACKOFF: &[i64] = &[60, 300, 1800, 7200];
const PER_TARGET: i64 = 200;
const PER_ROUND: i64 = 20;
const KEY_SERVICE: &str = "dev.nuttle.desktop";

fn fail(code: StatusCode, msg: impl Into<String>) -> Fail {
    (code, msg.into())
}

fn fi(e: impl std::fmt::Display) -> Fail {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

// ---------------------------------------------------------------------------
// 推送地址
// ---------------------------------------------------------------------------

fn secret_entry(id: i64) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEY_SERVICE, &format!("push_secret_{id}")).map_err(|e| e.to_string())
}

fn secret(id: i64) -> Option<String> {
    if cfg!(test) {
        return TEST_SECRET.with(|s| s.borrow().clone());
    }
    secret_entry(id).ok()?.get_password().ok().filter(|k| !k.is_empty())
}

fn set_secret(id: i64, k: &str) -> Result<(), String> {
    if cfg!(test) {
        TEST_SECRET.with(|s| *s.borrow_mut() = (!k.is_empty()).then(|| k.to_string()));
        return Ok(());
    }
    let e = secret_entry(id)?;
    if k.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(k).map_err(|x| x.to_string())
}

thread_local! {
    // 单测不碰系统凭据管理器
    static TEST_SECRET: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// 添加或修改。secret：None = 不改，Some("") = 删除
pub fn save(db: &Connection, b: &Value) -> Result<i64, Fail> {
    let name = b["name"].as_str().unwrap_or("").trim();
    let url = b["url"].as_str().unwrap_or("").trim();
    let format = b["format"].as_str().unwrap_or("json");
    let platforms = strs(&b["platforms"]);
    if name.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "需填写地址名称"));
    }
    if !crate::api::safe_url(url) {
        return Err(fail(StatusCode::BAD_REQUEST, "地址只能是 http(s) 链接"));
    }
    if !FORMATS.contains(&format) {
        return Err(fail(StatusCode::BAD_REQUEST, "格式只能是 json / wecom / dingtalk / feishu_bitable / feishu / bark / ntfy"));
    }
    if (format == "bark" || format == "ntfy") && url.trim_end_matches('/').splitn(4, '/').nth(3).is_none_or(str::is_empty) {
        let eg = if format == "bark" { "key（形如 https://api.day.app/你的key）" } else { "主题（形如 https://ntfy.sh/你的主题）" };
        return Err(fail(StatusCode::BAD_REQUEST, format!("地址要带上{eg}")));
    }
    if format == "feishu_bitable" && crate::feishu::bitable_ref(url).is_none() {
        return Err(fail(StatusCode::BAD_REQUEST, "多维表格要填表格链接（形如 https://xxx.feishu.cn/base/…?table=…）"));
    }
    let known: HashSet<String> = crate::platforms::catalog(db).iter().filter_map(|p| p["id"].as_str().map(String::from)).collect();
    if let Some(bad) = platforms.iter().find(|p| !known.contains(*p)) {
        return Err(fail(StatusCode::BAD_REQUEST, format!("平台不存在：{bad}")));
    }
    let flag = |k: &str, d: bool| b[k].as_bool().unwrap_or(d) as i64;
    let plats = json!(platforms).to_string();
    let id = match b["id"].as_i64() {
        Some(id) => {
            let n = db
                .execute(
                    "UPDATE push_targets SET name=?1, url=?2, format=?3, platforms=?4, comments=?5, insights=?6, enabled=?7, follows=?8, contents=?10 WHERE id=?9",
                    params![name, url, format, plats, flag("comments", false), flag("insights", true), flag("enabled", true), flag("follows", false), id, flag("contents", true)],
                )
                .map_err(fi)?;
            if n == 0 {
                return Err(fail(StatusCode::NOT_FOUND, "该推送地址不存在"));
            }
            id
        }
        None => {
            db.execute(
                "INSERT INTO push_targets (name, url, format, platforms, comments, insights, enabled, follows, since, created, contents) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?10)",
                params![name, url, format, plats, flag("comments", false), flag("insights", true), flag("enabled", true), flag("follows", false), now(), flag("contents", true)],
            )
            .map_err(fi)?;
            let id = db.last_insert_rowid();
            // 只推之后的：游标直接放到现在最后一行，不必一轮 200 条地把旧数据扫一遍（几千条要扫十几分钟）
            let max: i64 = db.query_row("SELECT COALESCE(MAX(rowid), 0) FROM entities", [], |r| r.get(0)).map_err(fi)?;
            store::set_setting(db, &format!("push_cursor_{id}"), &max.to_string()).map_err(fi)?;
            id
        }
    };
    if let Some(k) = b["secret"].as_str() {
        set_secret(id, k.trim()).map_err(fi)?;
    }
    Ok(id)
}

pub fn delete(db: &Connection, id: i64) -> Result<(), Fail> {
    if db.execute("DELETE FROM push_targets WHERE id=?1", [id]).map_err(fi)? == 0 {
        return Err(fail(StatusCode::NOT_FOUND, "该推送地址不存在"));
    }
    db.execute("DELETE FROM push_queue WHERE target_id=?1", [id]).map_err(fi)?;
    for k in ["push_cursor_", "push_icursor_", "push_kcursor_"] {
        db.execute("DELETE FROM settings WHERE k=?1", [format!("{k}{id}")]).map_err(fi)?;
    }
    set_secret(id, "").map_err(fi)?;
    Ok(())
}

pub(crate) fn targets(db: &Connection, only_enabled: bool) -> Vec<Value> {
    let sql = format!(
        "SELECT t.id, t.name, t.url, t.format, t.platforms, t.comments, t.insights, t.enabled, t.since, t.follows,
                (SELECT COUNT(*) FROM push_queue q WHERE q.target_id=t.id AND q.state='pending'),
                (SELECT COUNT(*) FROM push_queue q WHERE q.target_id=t.id AND q.state='sent'),
                (SELECT COUNT(*) FROM push_queue q WHERE q.target_id=t.id AND q.state='failed'), t.contents
         FROM push_targets t {} ORDER BY t.id",
        if only_enabled { "WHERE t.enabled=1" } else { "" }
    );
    let Ok(mut st) = db.prepare(&sql) else { return vec![] };
    st.query_map([], |r| {
        Ok(json!({
            "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "url": r.get::<_, String>(2)?, "format": r.get::<_, String>(3)?,
            "platforms": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or_else(|_| json!([])),
            "comments": r.get::<_, i64>(5)? == 1, "insights": r.get::<_, i64>(6)? == 1, "enabled": r.get::<_, i64>(7)? == 1, "since": r.get::<_, i64>(8)?,
            "follows": r.get::<_, i64>(9)? == 1, "pending": r.get::<_, i64>(10)?, "sent": r.get::<_, i64>(11)?, "failed": r.get::<_, i64>(12)?, "contents": r.get::<_, i64>(13)? == 1,
        }))
    })
    .map(|r| r.flatten().collect())
    .unwrap_or_default()
}

/// 停下来的推送地址：近 7 天有没送达的，之后一条也没成功过，满 6 小时才算（已发的记录只留 7 天，再往前分不清）
pub fn down(db: &Connection) -> Vec<Value> {
    store::rows(
        db,
        "SELECT 'push' AS k, t.name, MIN(q.created) AS since, q.last_error AS err FROM push_targets t JOIN push_queue q ON q.target_id=t.id
         WHERE t.enabled=1 AND q.state='failed' AND q.created>?1
           AND NOT EXISTS (SELECT 1 FROM push_queue s WHERE s.target_id=t.id AND s.state='sent' AND s.id>q.id)
         GROUP BY t.id HAVING MIN(q.created)<?2",
        [now() - 7 * 86400, now() - 6 * 3600],
    )
    .unwrap_or_default()
    .into_iter()
    .map(Value::Object)
    .collect()
}

/// 控制台：地址带是否存了密钥（不回密钥本身）+ 最近 30 条发送记录
pub fn state(db: &Connection) -> Value {
    let list: Vec<Value> = targets(db, false)
        .into_iter()
        .map(|mut t| {
            t["has_secret"] = json!(secret(t["id"].as_i64().unwrap_or(0)).is_some());
            t
        })
        .collect();
    let log = store::rows(db, "SELECT id, target_id, event, ref, state, attempts, last_error, created, sent_at FROM push_queue ORDER BY id DESC LIMIT 30", []).unwrap_or_default();
    json!({ "targets": list, "log": log })
}

/// MCP：只给域名，不给完整地址和密钥（群机器人地址里就带着 key）
pub fn for_agent(db: &Connection) -> Value {
    let list: Vec<Value> = targets(db, false)
        .into_iter()
        .map(|t| {
            let host = t["url"].as_str().unwrap_or("").split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("").to_string();
            json!({ "id": t["id"], "name": t["name"], "host": host, "format": t["format"], "platforms": t["platforms"], "comments": t["comments"],
                    "insights": t["insights"], "follows": t["follows"], "enabled": t["enabled"], "pending": t["pending"], "sent": t["sent"], "failed": t["failed"] })
        })
        .collect();
    json!({ "targets": list })
}

// ---------------------------------------------------------------------------
// 正文
// ---------------------------------------------------------------------------

fn pick(d: &Value, keys: &[&str]) -> String {
    keys.iter().find_map(|k| d[*k].as_str().filter(|s| !s.trim().is_empty())).unwrap_or("").to_string()
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n).collect::<String>() + "…" }
}

/// 一条内容的通用正文（format = json）
fn content_body(platform: &str, pack: &str, kind: &str, id: &str, data: &Value, captured: i64) -> Value {
    json!({
        "event": "content", "ref": format!("nuttle:{pack}/{kind}/{id}"), "platform": platform, "pack": pack, "kind": kind, "id": id,
        "title": pick(data, &["title", "name", "desc"]), "text": pick(data, &["content", "text", "desc", "body", "summary"]),
        "url": pick(data, &["url", "share_url", "link", "href"]), "author": pick(data, &["author", "nickname", "account", "user", "owner"]),
        "captured_at": captured, "data": data,
    })
}

/// 推出去的字跟界面语言走
fn english(db: &Connection) -> bool {
    store::setting(db, "ui_lang", "zh") == "en"
}

/// 平台包 → (平台清单 id, 名字)；商品表单列
fn pack_plat(cat: &[Value], pack: &str, en: bool) -> (String, String) {
    if pack == crate::insights::PRODUCTS {
        return (pack.to_string(), if en { "Products" } else { "商品表" }.to_string());
    }
    cat.iter()
        .find(|p| p["parts"].as_array().into_iter().flatten().any(|m| strs(&m["packs"]).iter().any(|x| x == pack)))
        .map(|p| (p["id"].as_str().unwrap_or(pack).to_string(), p["name"][if en { "en" } else { "zh" }].as_str().unwrap_or(pack).to_string()))
        .unwrap_or_else(|| (pack.to_string(), pack.to_string()))
}

/// 结论的原话带上平台名（群机器人里显示）
fn named(cat: &[Value], mut findings: Value, en: bool) -> Value {
    for f in findings.as_array_mut().into_iter().flatten() {
        for e in f["evidence"].as_array_mut().into_iter().flatten() {
            e["platform_name"] = json!(pack_plat(cat, e["platform"].as_str().unwrap_or(""), en).1);
        }
    }
    findings
}

/// 结论清单的 markdown：前 5 条，每条带强弱、你的判断和第一句原话（以前群里只收到一句话和条数）
fn findings_md(fs: &Value, en: bool) -> String {
    let all = fs.as_array().cloned().unwrap_or_default();
    let mut out: Vec<String> = all
        .iter()
        .take(5)
        .enumerate()
        .map(|(i, f)| {
            let lv = match (f["level"].as_str(), en) { (Some("high"), false) => "【强】", (Some("mid"), false) => "【中】", (Some("high"), true) => "[Strong] ", (Some("mid"), true) => "[Watch] ", _ => "" };
            let vd = match (f["verdict"]["verdict"].as_str(), en) { (Some("adopt"), false) => " ✅已采纳", (Some("reject"), false) => " ❌已驳回", (Some("adopt"), true) => " ✅ Adopted", (Some("reject"), true) => " ❌ Marked wrong", _ => "" };
            let mut s = format!("{}. {lv}{}{vd}", i + 1, cut(f["title"].as_str().unwrap_or(""), 80));
            if let Some(e) = f["evidence"].as_array().and_then(|a| a.first()) {
                let (q, who) = (cut(e["quote"].as_str().unwrap_or(""), 80), e["platform_name"].as_str().or(e["platform"].as_str()).unwrap_or(""));
                s += &if en { format!("\n> “{q}” — {who}") } else { format!("\n> 「{q}」—— {who}") };
            }
            s
        })
        .collect();
    if all.len() > 5 {
        out.push(if en { format!("… {} in total", all.len()) } else { format!("……共 {} 条", all.len()) });
    }
    out.join("\n\n")
}

/// 群机器人只收 markdown：内容「平台 · 标题 + 前 200 字 + 原文」；洞察「标题 + 一句话 + 前 5 条结论」；
/// 知识「各分类的新方案」；关注「会话名 + 最近几条消息」
fn robot(format: &str, body: &Value, plat_name: &str, en: bool) -> Value {
    let (title, text) = summary(body, plat_name, en);
    let md = format!("**{title}**\n\n{text}");
    if format == "bark" || format == "ntfy" {
        // 内容：第一行作者，下面正文（信息流里的笔记常没有正文）；链接只走点击跳转
        let url = body["url"].as_str().unwrap_or("");
        let text = text.trim_end_matches(&format!("[{}]({url})", ORIGINAL[en as usize])).trim();
        let author = body["author"].as_str().unwrap_or("");
        phone(format, &title, &[author, text].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n"), url, en)
    } else if format == "feishu" {
        feishu_card(&title, &text)
    } else if format == "dingtalk" {
        json!({ "msgtype": "markdown", "markdown": { "title": title, "text": md } })
    } else {
        json!({ "msgtype": "markdown", "markdown": { "content": md } })
    }
}

const ORIGINAL: [&str; 2] = ["原文", "Original"];

/// (标题, 正文 markdown)：群机器人与飞书多维表格的一行共用
pub(crate) fn summary(body: &Value, plat_name: &str, en: bool) -> (String, String) {
    let head = |rest: String| body["headline"].as_str().filter(|h| !h.is_empty()).map(|h| format!("{h}\n\n")).unwrap_or_default() + &rest;
    let (title, text) = if body["event"] == "insight" {
        let changed = match (body["verdicts_changed"] == true, en) { (true, false) => "（你的判断有更新）", (true, true) => " (your verdicts changed)", _ => "" };
        (format!("{} #{} {}{changed}", if en { "Analysis" } else { "分析" }, body["job_id"], body["title"].as_str().unwrap_or("")), head(findings_md(&body["findings"], en)))
    } else if body["event"] == "knowledge" {
        let mut parts = vec![];
        for t in body["topics"].as_array().into_iter().flatten() {
            let mut lines = vec![format!("**{}**", t["name"].as_str().unwrap_or(""))];
            for c in t["new"].as_array().into_iter().flatten() {
                let r = c["relation"].as_str().unwrap_or("");
                let rel = if en { Some(crate::digest::rel_label(r, true)).filter(|x| !x.is_empty()).unwrap_or("New") } else { match r { "improve" => "提升", "supersede" => "取代", "complement" => "补充", "contradict" => "矛盾", _ => "新" } };
                lines.push(format!("- {rel}{}{}", if en { ": " } else { "：" }, cut(c["title"].as_str().unwrap_or(""), 80)));
            }
            for c in t["ended"].as_array().into_iter().flatten() {
                lines.push(format!("- {}~~{}~~", if en { "Superseded: " } else { "退为历史：" }, cut(c["title"].as_str().unwrap_or(""), 60)));
            }
            parts.push(lines.join("\n"));
        }
        (if en { format!("Knowledge update · topics: {}", parts.len()) } else { format!("知识更新 · {} 个分类", parts.len()) }, parts.join("\n\n"))
    } else if body["event"] == "follow" {
        let lines = body["lines"].as_array().cloned().unwrap_or_default();
        let shown: Vec<String> = lines.iter().rev().take(8).rev().map(|l| format!("{}{}{}", l["who"].as_str().unwrap_or(""), if en { ": " } else { "：" }, cut(l["text"].as_str().unwrap_or(""), 60))).collect();
        let (name, n) = (body["title"].as_str().unwrap_or(""), lines.len());
        (if en { format!("Following · {name} · {n} new") } else { format!("关注 · {name} · {n} 条新消息") }, shown.join("\n"))
    } else {
        let t = body["title"].as_str().filter(|s| !s.is_empty()).or(body["text"].as_str()).unwrap_or("");
        let url = body["url"].as_str().unwrap_or("");
        (format!("{plat_name} · {}", cut(t, 60)), format!("{}{}", cut(body["text"].as_str().unwrap_or(""), 200), if url.is_empty() { String::new() } else { format!("\n\n[{}]({url})", ORIGINAL[en as usize]) }))
    };
    (title, text)
}

// ---------------------------------------------------------------------------
// 入队
// ---------------------------------------------------------------------------

fn cursor(db: &Connection, k: &str, id: i64) -> i64 {
    store::setting(db, &format!("{k}{id}"), "0").parse().unwrap_or(0)
}

/// 改判断后等这么久没再改才重推（连着采纳几条只推一次）
const VERDICT_SETTLE: i64 = 60;

/// 入队一条：群机器人格式转成 markdown，通用 JSON 与多维表格原样
fn put(db: &Connection, tid: i64, format: &str, event: &str, body: &Value, plat_name: &str, en: bool) -> rusqlite::Result<usize> {
    let send = if format == "json" || format == "feishu_bitable" { body.clone() } else { robot(format, body, plat_name, en) };
    db.execute(
        "INSERT OR IGNORE INTO push_queue (target_id, ref, event, body, next_at, created) VALUES (?1,?2,?3,?4,?5,?5)",
        params![tid, body["ref"].as_str().unwrap_or(""), event, send.to_string(), now()],
    )
}

/// 这一段 rowid 里命中关注的：关注的作者、关键词、会话本身（match_sql），加关注的会话里的新消息
fn followed(db: &Connection, from: i64, to: i64, follow: &Option<(String, Vec<rusqlite::types::Value>)>, chats: &[(String, String)]) -> rusqlite::Result<HashSet<i64>> {
    use rusqlite::types::Value as Sql;
    let (mut w, mut a): (Vec<String>, Vec<Sql>) = (vec![], vec![Sql::Integer(from), Sql::Integer(to)]);
    if let Some((c, args)) = follow {
        w.push(c.clone());
        a.extend(args.iter().cloned());
    }
    for (p, id) in chats {
        w.push("(platform=? AND kind='message' AND json_extract(data,'$.chat_id')=?)".into());
        a.extend([Sql::Text(p.clone()), Sql::Text(id.clone())]);
    }
    if w.is_empty() {
        return Ok(HashSet::new());
    }
    let sql = format!("SELECT rowid FROM entities WHERE rowid > ? AND rowid <= ? AND ({})", w.join(" OR "));
    let mut st = db.prepare(&sql)?;
    let v = st.query_map(rusqlite::params_from_iter(a), |r| r.get(0))?.collect();
    v
}

/// 扫描新进来的内容、完成或改了判断的洞察、编出新方案的知识，按每个地址的范围入队。返回入队条数
pub fn enqueue(db: &Connection) -> rusqlite::Result<usize> {
    let cat = crate::platforms::catalog(db);
    let (follow, chats, en) = (crate::follows::match_sql(db), crate::follows::chats(db), english(db));
    let mut n = 0;
    for t in targets(db, true) {
        let tid = t["id"].as_i64().unwrap_or(0);
        let format = t["format"].as_str().unwrap_or("json").to_string();
        let robot_fmt = format != "json" && format != "feishu_bitable";
        let want: HashSet<String> = strs(&t["platforms"]).into_iter().collect();
        let since = t["since"].as_i64().unwrap_or(0);
        // 新内容：按 rowid 递增扫（upsert 走 ON CONFLICT DO UPDATE，rowid 不变）；只要建地址之后才第一次进来的
        let from = cursor(db, "push_cursor_", tid);
        let mut st = db.prepare("SELECT rowid, platform, kind, id, data, first_seen FROM entities WHERE rowid > ?1 ORDER BY rowid LIMIT ?2")?;
        let rows: Vec<(i64, String, String, String, String, i64)> =
            st.query_map(params![from, PER_TARGET], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get::<_, Option<i64>>(5)?.unwrap_or(0))))?.flatten().collect();
        let last = rows.last().map_or(from, |r| r.0);
        // 导入的聊天记录重算（wechat_chat 先删后插）会把旧内容换成新 rowid、沿用原首次入库时间：原来按 rowid 当新内容再推一遍。
        // 记下扫过的最晚首次入库时间，比它早 1 分钟以上的只算重算、不推
        let floor = cursor(db, "push_first_", tid) - 60;
        let seen = rows.iter().map(|r| r.5).max().unwrap_or(0).max(floor + 60);
        // 关注的：不受平台与评论开关限制；群机器人收到的会话新消息按会话合并成一条
        let hit = if t["follows"].as_bool().unwrap_or(false) && last > from { followed(db, from, last, &follow, &chats)? } else { HashSet::new() };
        let mut grouped: std::collections::BTreeMap<(String, String), Vec<Value>> = Default::default();
        // 多设备同步进来的不再推送：别的电脑上已经推过
        let synced = crate::sync::synced_rows(db);
        for (rowid, pack, kind, id, data, first) in rows {
            if synced.iter().any(|(lo, hi)| rowid > *lo && rowid <= *hi) {
                continue;
            }
            let is_followed = hit.contains(&rowid);
            let (plat, name) = pack_plat(&cat, &pack, en);
            if first < since || first < floor || (!is_followed && (!t["contents"].as_bool().unwrap_or(true) || (!want.is_empty() && !want.contains(&plat)) || (!t["comments"].as_bool().unwrap_or(false) && CHILD_KINDS.contains(&kind.as_str())))) {
                continue;
            }
            let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            if is_followed && robot_fmt && kind == "message" {
                let chat = data["chat_id"].as_str().unwrap_or("").to_string();
                grouped.entry((pack, chat)).or_default().push(json!({ "who": pick(&data, &["nickname", "author"]), "text": pick(&data, &["content", "text"]), "time": data["create_time"] }));
                continue;
            }
            let mut body = content_body(&plat, &pack, &kind, &id, &data, first);
            if is_followed {
                body["followed"] = json!(true);
            }
            n += put(db, tid, &format, "content", &body, &name, en)?;
        }
        for ((pack, chat), lines) in grouped {
            let title: String = db
                .query_row("SELECT json_extract(data,'$.title') FROM entities WHERE platform=?1 AND kind='chat' AND id=?2", params![pack, chat], |r| r.get::<_, Option<String>>(0))
                .ok()
                .flatten()
                .unwrap_or_else(|| chat.clone());
            let body = json!({ "event": "follow", "ref": format!("nuttle:{pack}/chat/{chat}#{last}"), "platform": pack_plat(&cat, &pack, en).0, "chat_id": chat, "title": title, "lines": lines });
            n += put(db, tid, &format, "follow", &body, "", en)?;
        }
        store::set_setting(db, &format!("push_cursor_{tid}"), &last.to_string())?;
        store::set_setting(db, &format!("push_first_{tid}"), &seen.to_string())?;
        if !t["insights"].as_bool().unwrap_or(false) {
            continue;
        }
        // 洞察：完成时间或最后一次改判断晚于游标的；改了判断等 1 分钟没再改才推，没到时间的停在这里，下一轮接着
        let ifrom = cursor(db, "push_icursor_", tid).max(since);
        let jobs: Vec<(i64, i64, i64)> = db
            .prepare(
                "SELECT id, updated, va FROM (SELECT id, status, updated, COALESCE((SELECT MAX(at) FROM insight_verdicts v WHERE v.job_id = j.id), 0) AS va FROM insight_jobs j)
                 WHERE status='done' AND MAX(updated, va) > ?1 ORDER BY MAX(updated, va) LIMIT 50",
            )?
            .query_map([ifrom], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .flatten()
            .collect();
        for (jid, upd, va) in jobs {
            if va > now() - VERDICT_SETTLE {
                break;
            }
            let at = upd.max(va);
            if let Ok(r) = crate::insights::result_for_agent(db, jid) {
                let body = json!({ "event": "insight", "ref": format!("nuttle:insight/{jid}/{at}"), "job_id": jid, "title": r["title"], "verdicts_changed": va > upd && va > ifrom,
                                   "headline": r["headline"], "report": r["report"], "findings": named(&cat, r["findings"].clone(), en) });
                n += put(db, tid, &format, "insight", &body, "", en)?;
            }
            store::set_setting(db, &format!("push_icursor_{tid}"), &at.to_string())?;
        }
        // 知识更新不再单独推：同一批变化进了简报，简报照洞察结果推；以前排进队列的 knowledge 照发（summary 仍认得它）
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// 发送
// ---------------------------------------------------------------------------

fn sign(secret: &str, body: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC 接受任意长度的密钥");
    m.update(body.as_bytes());
    m.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// 飞书群机器人的消息卡片：标题 + markdown 正文
fn feishu_card(title: &str, text: &str) -> Value {
    json!({ "msg_type": "interactive", "card": { "header": { "title": { "tag": "plain_text", "content": title } }, "elements": [{ "tag": "markdown", "content": text }] } })
}

/// 手机通知（Bark / ntfy）不渲染 markdown：去掉粗体、删除线和引用符；原文链接放点击跳转
fn phone(format: &str, title: &str, md: &str, click: &str, en: bool) -> Value {
    let text = md.replace("**", "").replace("~~", "").lines().map(|l| l.strip_prefix("> ").unwrap_or(l)).collect::<Vec<_>>().join("\n");
    let mut v = if format == "bark" { json!({ "title": title, "body": text.trim(), "group": if en { "Nuttle" } else { "囤囤鼠" } }) } else { json!({ "title": title, "message": text.trim() }) };
    if !click.is_empty() {
        v[if format == "bark" { "url" } else { "click" }] = json!(click);
    }
    v
}

/// ntfy 的 JSON 发布要发到服务根地址、主题放进正文；用户填的是 https://ntfy.sh/<主题>
fn wire(format: &str, url: &str, body: &str) -> (String, String) {
    let Some((base, topic)) = url.trim_end_matches('/').rsplit_once('/').filter(|_| format == "ntfy") else { return (url.to_string(), body.to_string()) };
    let mut v: Value = serde_json::from_str(body).unwrap_or(json!({}));
    v["topic"] = json!(topic);
    (base.to_string(), v.to_string())
}

/// 飞书群机器人开了签名校验时：body 里带 timestamp 与 sign = base64(HMAC-SHA256(key = timestamp + 换行 + 密钥, 空消息))
fn feishu_signed(body: &str, secret: Option<&str>, ts: i64) -> String {
    use base64::Engine;
    let (Some(k), Ok(mut v)) = (secret, serde_json::from_str::<Value>(body)) else { return body.to_string() };
    let m = Hmac::<Sha256>::new_from_slice(format!("{ts}\n{k}").as_bytes()).expect("HMAC 接受任意长度的密钥");
    v["timestamp"] = json!(ts.to_string());
    v["sign"] = json!(base64::engine::general_purpose::STANDARD.encode(m.finalize().into_bytes()));
    v.to_string()
}

/// 发一次：Ok(状态码) 或 Err(原因)。2xx 才算成功
async fn post(client: &reqwest::Client, url: &str, event: &str, delivery: i64, body: &str, secret: Option<&str>) -> Result<u16, (Option<u16>, String)> {
    let mut req = client.post(url).header("content-type", "application/json").header("x-nuttle-event", event).header("x-nuttle-delivery", delivery.to_string()).body(body.to_string());
    if let Some(k) = secret {
        req = req.header("x-nuttle-signature", format!("sha256={}", sign(k, body)));
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => Ok(r.status().as_u16()),
        Ok(r) => Err((Some(r.status().as_u16()), format!("对方返回 {}", r.status()))),
        Err(e) => Err((None, e.to_string())),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(15)).build().unwrap_or_default()
}

/// 发到期的待发记录。返回 (成功, 失败或重试)
pub(crate) fn receipt_scope(namespace: &str, target: i64, url: &str, format: &str, body: &str) -> String {
    let data = json!([namespace, target, url, format, body]).to_string();
    crate::bot_chat::pi::files::digest(data.as_bytes())
}

/// A transport error has no proof of refusal. Only explicit client rejections
/// can be retried manually, with a fresh check of the exact message and target.
fn record_refusal(db: &Connection, id: i64, code: u16, attempts: i64, scope: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO push_failure_receipts(queue_id,scope,code,attempts,requested)
         SELECT id,?2,?3,?4,0 FROM push_queue WHERE id=?1 AND state='failed' AND attempts=?4",
        params![id,scope,code,attempts],
    )?;
    Ok(())
}

pub async fn deliver(app: &Shared) -> (usize, usize) {
    let due = store::with_db(app, |db| {
        store::rows(
            db,
            "SELECT q.id, q.target_id, q.event, q.body, q.attempts, t.url, t.format FROM push_queue q JOIN push_targets t ON t.id = q.target_id
             WHERE q.state='pending' AND q.next_at <= ?1 AND t.enabled=1 ORDER BY q.id LIMIT ?2",
            params![now(), PER_ROUND],
        )
        .unwrap_or_default()
    })
    .await;
    let c = client();
    let (mut ok, mut bad) = (0, 0);
    for q in due {
        let (id, tid, attempts) = (q["id"].as_i64().unwrap_or(0), q["target_id"].as_i64().unwrap_or(0), q["attempts"].as_i64().unwrap_or(0));
        let receipt = if q["event"] == "insight" {
            match store::with_db(app, move |db| db.query_row(
                "SELECT scope,requested FROM push_failure_receipts WHERE queue_id=?1 AND attempts=?2 AND requested<>0",
                params![id,attempts], |r| Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)),
            ).optional()).await {
                Ok(r) => r,
                Err(_) => continue,
            }
        } else { None };
        // A queued confirmation is scoped to the same identity, content and enabled destination.
        let lease = if receipt.is_some() { Some(crate::enterprise::namespace::shared_read_lease().await) } else { None };
        let manual = receipt.is_some();
        let proof = if q["event"] == "insight" {
            let row = q.clone();
            let scope = move |db: &Connection| crate::enterprise::namespace::active(db).ok().map(|(ns, _)| receipt_scope(
                &ns, tid, row["url"].as_str().unwrap_or(""), row["format"].as_str().unwrap_or(""), row["body"].as_str().unwrap_or(""),
            ));
            if let (Some(lease), Some((expected, requested))) = (&lease, receipt) {
                let row = q.clone();
                let claimed = lease.blocking(app, move |a| {
                    let db = a.db();
                    let proof = scope(&db);
                    let claim = requested>0 && proof.as_ref()==Some(&expected) && matches!(db.execute(
                        "UPDATE push_failure_receipts SET requested=-requested WHERE queue_id=?1 AND requested=?2 AND attempts=?3
                         AND EXISTS(SELECT 1 FROM push_queue q JOIN push_targets t ON q.target_id=t.id
                         WHERE q.id=?1 AND q.state='pending' AND q.attempts=?3 AND q.event='insight'
                         AND t.id=?4 AND t.url=?5 AND t.format=?6 AND q.body=?7 AND t.enabled=1 AND t.insights=1)",
                        params![id,requested,attempts,tid,row["url"].as_str(),row["format"].as_str(),row["body"].as_str()]),Ok(1));
                    if !claim {
                        let _ = db.execute("UPDATE push_queue SET state='failed',last_error='请核对投递回执与目标' WHERE id=?1 AND state='pending' AND attempts=?2", params![id,attempts]);
                        return None;
                    }
                    proof
                }).await;
                if claimed.is_none() { continue; }
                claimed
            } else {
                store::with_db(app, scope).await
            }
        } else { None };
        let r = if q["format"] == "feishu_bitable" {
            let body: Value = serde_json::from_str(q["body"].as_str().unwrap_or("")).unwrap_or(Value::Null);
            crate::feishu::bitable_add(app, q["url"].as_str().unwrap_or(""), &body).await.map(|_| 200).map_err(|e| (None, e))
        } else if q["format"] == "feishu" {
            let body = feishu_signed(q["body"].as_str().unwrap_or(""), secret(tid).as_deref(), now());
            post(&c, q["url"].as_str().unwrap_or(""), q["event"].as_str().unwrap_or(""), id, &body, None).await
        } else {
            let (url, body) = wire(q["format"].as_str().unwrap_or(""), q["url"].as_str().unwrap_or(""), q["body"].as_str().unwrap_or(""));
            post(&c, &url, q["event"].as_str().unwrap_or(""), id, &body, secret(tid).as_deref()).await
        };
        if r.is_ok() {
            ok += 1;
        } else {
            bad += 1;
        }
        store::with_db(app, move |db| match r {
            Ok(_) => db.execute("UPDATE push_queue SET state='sent', attempts=attempts+1, sent_at=?1, last_error=NULL WHERE id=?2", params![now(), id]).ok(),
            Err((code, e)) => {
                // 4xx（408 超时、429 太频繁除外）重试也不会过：直接 failed，不堵后面的
                let hopeless = code.is_some_and(|c| (400..500).contains(&c) && c != 408 && c != 429);
                let n = attempts + 1;
                if manual || hopeless || n as usize > BACKOFF.len() {
                    let changed = db.execute("UPDATE push_queue SET state='failed', attempts=?1, last_error=?2 WHERE id=?3", params![n, e, id]).ok();
                    if let (Some(1), Some(scope), Some(status)) = (changed, proof, code.filter(|_| hopeless)) {
                        if record_refusal(db, id, status, n, &scope).is_err() {
                            crate::elog!("[nuttle] 推送失败确认未保存，暂不可手动重发");
                        }
                    }
                    changed
                } else {
                    db.execute("UPDATE push_queue SET attempts=?1, last_error=?2, next_at=?3 WHERE id=?4", params![n, e, now() + BACKOFF[n as usize - 1], id]).ok()
                }
            }
        })
        .await;
    }
    (ok, bad)
}

/// 「发送测试」：同步发一条示例，不进队列
pub async fn test(app: &Shared, id: i64) -> Result<Value, Fail> {
    let (all, en) = store::with_db(app, |db| (targets(db, false), english(db))).await;
    let t = all.into_iter().find(|t| t["id"] == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "该推送地址不存在"))?;
    let format = t["format"].as_str().unwrap_or("json");
    let (title, text) = if en { ("Nuttle push test", "This message means the push works. Real pushes carry what you have browsed.") } else { ("囤囤鼠推送测试", "收到此条即表示推送已连通。正式推送时此处为浏览过的内容。") };
    let sample = content_body("nuttle", "nuttle", "test", "test", &json!({ "title": title, "content": text, "url": "https://nuttle.dev" }), now());
    if format == "feishu_bitable" {
        return crate::feishu::bitable_add(app, t["url"].as_str().unwrap_or(""), &sample).await.map(|_| json!({ "ok": true, "status": 200 })).map_err(|e| fail(StatusCode::BAD_GATEWAY, format!("写入失败：{e}")));
    }
    let body = if format == "json" { sample } else { robot(format, &sample, if en { "Nuttle" } else { "囤囤鼠" }, en) };
    let (body, key) = if format == "feishu" { (feishu_signed(&body.to_string(), secret(id).as_deref(), now()), None) } else { (body.to_string(), secret(id)) };
    let (url, body) = wire(format, t["url"].as_str().unwrap_or(""), &body);
    match post(&client(), &url, "test", 0, &body, key.as_deref()).await {
        Ok(code) => Ok(json!({ "ok": true, "status": code })),
        Err((_, e)) => Err(fail(StatusCode::BAD_GATEWAY, format!("发送失败：{e}"))),
    }
}

/// 在做的周报：同步发一条文本到一个推送地址，不进队列。群机器人格式发 markdown，JSON 发 {event, title, text}
pub async fn send_text(app: &Shared, id: i64, title: &str, text: &str) -> Result<(), Fail> {
    let (all, en) = store::with_db(app, |db| (targets(db, false), english(db))).await;
    let t = all.into_iter().find(|t| t["id"] == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "该推送地址不存在"))?;
    send_report(&t, title, text, en).await
}

/// Deliver to the exact destination rechecked for this report, even if preferences change in flight.
pub(crate) async fn send_report(t: &Value, title: &str, text: &str, en: bool) -> Result<(), Fail> {
    let id = t["id"].as_i64().ok_or_else(|| fail(StatusCode::BAD_REQUEST, "请核对推送目标"))?;
    let format = t["format"].as_str().unwrap_or("json");
    let body = match format {
        "feishu_bitable" => return Err(fail(StatusCode::BAD_REQUEST, "多维表格不收周报，选群机器人或 JSON 地址")),
        "feishu" => feishu_signed(&feishu_card(title, text).to_string(), secret(id).as_deref(), now()),
        "json" => json!({ "event": "work_report", "title": title, "text": text }).to_string(),
        "dingtalk" => json!({ "msgtype": "markdown", "markdown": { "title": title, "text": format!("**{title}**\n\n{text}") } }).to_string(),
        "bark" | "ntfy" => phone(format, title, text, "", en).to_string(),
        _ => json!({ "msgtype": "markdown", "markdown": { "content": format!("**{title}**\n\n{text}") } }).to_string(),
    };
    let key = if format == "feishu" { None } else { secret(id) };
    let (url, body) = wire(format, t["url"].as_str().unwrap_or(""), &body);
    post(&client(), &url, "work_report", 0, &body, key.as_deref()).await.map(|_| ()).map_err(|(_, e)| fail(StatusCode::BAD_GATEWAY, format!("发送失败：{e}")))
}

/// 后台循环：入队 → 发 → 清掉 7 天前已发出的。没有推送地址时每轮只做一次轻查询
pub async fn run(app: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let has = store::with_db(&app, |db| {
            let has = db.query_row("SELECT 1 FROM push_targets WHERE enabled=1 LIMIT 1", [], |_| Ok(())).is_ok();
            if has {
                if let Err(e) = enqueue(db) {
                    crate::elog!("[nuttle] 推送入队失败：{e}");
                }
            }
            has
        })
        .await;
        if !has {
            continue;
        }
        deliver(&app).await;
        store::with_db(&app, |db| db.execute("DELETE FROM push_queue WHERE state='sent' AND sent_at < ?1", [now() - 7 * 86400]).ok()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// TC-WK-08：飞书群机器人——卡片里放 markdown；开了签名时带 timestamp + sign
    #[test]
    fn feishu_robot_body() {
        let b = robot("feishu", &json!({ "event": "content", "title": "标题", "text": "正文" }), "微信", false);
        assert_eq!((b["msg_type"].as_str(), b["card"]["elements"][0]["tag"].as_str()), (Some("interactive"), Some("markdown")), "{b}");
        let raw = feishu_card("周报", "· 导出 Excel").to_string();
        assert_eq!(feishu_signed(&raw, None, 1), raw, "没设密钥原样发");
        let s: Value = serde_json::from_str(&feishu_signed(&raw, Some("demo"), 1599360473)).unwrap();
        assert_eq!((s["timestamp"].as_str(), s["card"]["header"]["title"]["content"].as_str()), (Some("1599360473"), Some("周报")));
        assert_eq!(s["sign"].as_str().map(str::len), Some(44), "base64 的 32 字节 HMAC");
    }

    fn app(tag: &str) -> (store::TempDir, Shared) {
        let dir = std::env::temp_dir().join(format!("nuttle-push-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (store::TempDir(dir.clone()), Arc::new(store::open(dir).unwrap()))
    }

    fn entity(db: &Connection, pack: &str, kind: &str, id: &str, first: i64) {
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?5)",
            params![pack, kind, id, json!({ "title": format!("标题{id}"), "content": "正文", "url": "https://x.com/1" }).to_string(), first]).unwrap();
    }

    #[test]
    fn validates_targets() {
        let (_rm, a) = app("val");
        let db = a.db();
        let ok = json!({ "name": "n8n", "url": "https://n8n.example.com/webhook/1" });
        assert_eq!(save(&db, &json!({ "name": "x", "url": "ftp://a" })).unwrap_err().1, "地址只能是 http(s) 链接");
        assert_eq!(save(&db, &json!({ "name": " ", "url": "https://a.com" })).unwrap_err().1, "需填写地址名称");
        assert_eq!(save(&db, &json!({ "name": "x", "url": "https://a.com", "format": "slack" })).unwrap_err().1, "格式只能是 json / wecom / dingtalk / feishu_bitable / feishu / bark / ntfy");
        assert_eq!(save(&db, &json!({ "name": "x", "url": "https://a.com", "platforms": ["nope"] })).unwrap_err().1, "平台不存在：nope");
        assert_eq!(save(&db, &json!({ "id": 999, "name": "x", "url": "https://a.com" })).unwrap_err().0, StatusCode::NOT_FOUND);
        let id = save(&db, &ok).unwrap();
        let t = &state(&db)["targets"][0];
        assert_eq!((t["format"].as_str(), t["comments"].as_bool(), t["insights"].as_bool()), (Some("json"), Some(false), Some(true)), "默认：通用 JSON、不推评论、推洞察");
        assert_eq!(for_agent(&db)["targets"][0]["host"], "n8n.example.com", "AI 只看得到域名");
        assert!(for_agent(&db)["targets"][0].get("url").is_none());
        delete(&db, id).unwrap();
        assert_eq!(delete(&db, id).unwrap_err().0, StatusCode::NOT_FOUND);
    }

    #[test]
    fn enqueues_new_matching_content_once() {
        let (_rm, a) = app("enq");
        let db = a.db();
        entity(&db, "xiaohongshu", "note", "old", 1);   // 建地址之前的：不推
        let id = save(&db, &json!({ "name": "t", "url": "https://h.example.com", "platforms": ["xiaohongshu"] })).unwrap();
        let t = now() + 1;
        entity(&db, "xiaohongshu", "note", "n1", t);
        entity(&db, "xiaohongshu", "comment", "c1", t);   // 子条目：默认不推
        entity(&db, "weixin-mp", "article", "a1", t);     // 不在选定平台
        assert_eq!(enqueue(&db).unwrap(), 1);
        assert_eq!(enqueue(&db).unwrap(), 0, "游标前进，不重复入队");
        assert_eq!(cursor(&db, "push_cursor_", id), db.query_row("SELECT MAX(rowid) FROM entities", [], |r| r.get::<_, i64>(0)).unwrap(), "建地址时游标就在最后一行，旧数据不用扫");
        let q = store::rows(&db, "SELECT ref, body FROM push_queue", []).unwrap();
        assert_eq!(q[0]["ref"], "nuttle:xiaohongshu/note/n1");
        let body: Value = serde_json::from_str(q[0]["body"].as_str().unwrap()).unwrap();
        assert_eq!((body["platform"].as_str(), body["title"].as_str(), body["url"].as_str()), (Some("xiaohongshu"), Some("标题n1"), Some("https://x.com/1")));
        // 打开评论、全部平台：之后进来的评论与公众号都推；同一条实体再更新不会再推
        save(&db, &json!({ "id": id, "name": "t", "url": "https://h.example.com", "comments": true })).unwrap();
        entity(&db, "xiaohongshu", "comment", "c2", t);
        entity(&db, "weixin-mp", "article", "a2", t);
        assert_eq!(enqueue(&db).unwrap(), 2);
        db.execute("UPDATE entities SET last_seen=last_seen+1 WHERE id='a2'", []).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 0);
        // 关掉「新采集的内容」就一条都不推
        save(&db, &json!({ "id": id, "name": "t", "url": "https://h.example.com", "comments": true, "contents": false })).unwrap();
        entity(&db, "xiaohongshu", "note", "n3", t);
        assert_eq!(enqueue(&db).unwrap(), 0);
        assert_eq!(store::rows(&db, "SELECT body FROM push_queue WHERE ref LIKE '%weixin-mp%'", []).unwrap().len(), 1);
        let b: Value = serde_json::from_str(store::rows(&db, "SELECT body FROM push_queue WHERE ref LIKE '%weixin-mp%'", []).unwrap()[0]["body"].as_str().unwrap()).unwrap();
        assert_eq!(b["platform"], "weixin", "平台包反查成平台清单里的平台");
    }

    #[test]
    fn rebuilt_rows_are_not_pushed_again() {
        // 重算导入的聊天记录：先删后插，换了新 rowid、沿用原首次入库时间——不当新内容再推
        let (_rm, a) = app("rebuild");
        let db = a.db();
        save(&db, &json!({ "name": "t", "url": "https://h.example.com" })).unwrap();
        let t = now() + 600;
        entity(&db, "xiaohongshu", "note", "n1", t);
        assert_eq!(enqueue(&db).unwrap(), 1);
        db.execute("DELETE FROM entities WHERE id='n1'", []).unwrap();
        entity(&db, "xiaohongshu", "note", "n1", t - 300);
        assert_eq!(enqueue(&db).unwrap(), 0, "重算的旧内容不重推");
        entity(&db, "xiaohongshu", "note", "n2", t - 30);
        assert_eq!(enqueue(&db).unwrap(), 1, "1 分钟内的照常推（入库顺序与时间不完全一致）");
    }

    #[test]
    fn enqueues_finished_insight() {
        let (_rm, a) = app("ins");
        let db = a.db();
        let id = save(&db, &json!({ "name": "t", "url": "https://h.example.com" })).unwrap();
        let t = now() + 5;
        db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated, headline) VALUES ('demand','需求','{}','done',?1,?1,'一句话')", [t]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 1);
        assert_eq!(enqueue(&db).unwrap(), 0);
        db.execute("UPDATE insight_jobs SET updated=?1", [t + 10]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 1, "重新处理后再推一次");
        save(&db, &json!({ "id": id, "name": "t", "url": "https://h.example.com", "insights": false })).unwrap();
        db.execute("UPDATE insight_jobs SET updated=?1", [t + 20]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 0, "关掉洞察推送");
    }

    #[test]
    fn formats_robot_markdown() {
        let body = content_body("weixin", "weixin-mp", "article", "1", &json!({ "title": "标题", "content": "正文", "url": "https://mp.weixin.qq.com/s/x" }), 1);
        let w = robot("wecom", &body, "微信", false);
        assert_eq!(w["msgtype"], "markdown");
        assert_eq!(w["markdown"]["content"], "**微信 · 标题**\n\n正文\n\n[原文](https://mp.weixin.qq.com/s/x)");
        let d = robot("dingtalk", &body, "微信", false);
        assert_eq!((d["markdown"]["title"].as_str(), d["markdown"]["text"].as_str()), (Some("微信 · 标题"), w["markdown"]["content"].as_str()));
        // 洞察带前几条结论、强弱、你的判断和第一句原话
        let f = json!([{ "title": "想要折叠款", "level": "high", "verdict": { "verdict": "adopt" }, "evidence": [{ "quote": "有折叠的吗", "platform": "xiaohongshu", "platform_name": "小红书" }] }, { "title": "嫌贵" }]);
        let i = robot("wecom", &json!({ "event": "insight", "job_id": 3, "title": "需求", "headline": "一句话", "findings": f }), "", false);
        assert_eq!(i["markdown"]["content"], "**分析 #3 需求**\n\n一句话\n\n1. 【强】想要折叠款 ✅已采纳\n> 「有折叠的吗」—— 小红书\n\n2. 嫌贵");
        let k = robot("wecom", &json!({ "event": "knowledge", "topics": [{ "name": "部署", "new": [{ "title": "48 tok/s", "relation": "improve" }], "ended": [{ "title": "35 tok/s" }] }] }), "", false);
        assert_eq!(k["markdown"]["content"], "**知识更新 · 1 个分类**\n\n**部署**\n- 提升：48 tok/s\n- 退为历史：~~35 tok/s~~");
        let g = robot("wecom", &json!({ "event": "follow", "title": "露营群", "lines": [{ "who": "张三", "text": "周六去吗" }] }), "", false);
        assert_eq!(g["markdown"]["content"], "**关注 · 露营群 · 1 条新消息**\n\n张三：周六去吗");
    }

    /// Bark / ntfy 收纯文本，原文链接走点击跳转；ntfy 发到服务根地址、主题进正文
    #[test]
    fn phone_bodies() {
        let body = content_body("weixin", "weixin-mp", "article", "1", &json!({ "title": "标题", "content": "正文", "url": "https://mp.weixin.qq.com/s/x" }), 1);
        assert_eq!(robot("bark", &body, "微信", false), json!({ "title": "微信 · 标题", "body": "正文", "group": "囤囤鼠", "url": "https://mp.weixin.qq.com/s/x" }));
        let n = robot("ntfy", &body, "微信", false);
        assert_eq!((n["message"].as_str(), n["click"].as_str()), (Some("正文"), Some("https://mp.weixin.qq.com/s/x")));
        let feed = content_body("xiaohongshu", "xiaohongshu", "note", "2", &json!({ "title": "穿搭", "author": "阿青", "url": "https://x.com/2" }), 1);
        assert_eq!(robot("bark", &feed, "小红书", false)["body"], "阿青", "没有正文时正文写作者，不显示链接");
        let f = json!([{ "title": "想要折叠款", "level": "high", "evidence": [{ "quote": "有折叠的吗", "platform_name": "小红书" }] }]);
        assert_eq!(robot("bark", &json!({ "event": "insight", "job_id": 3, "title": "需求", "findings": f }), "", false)["body"], "1. 【强】想要折叠款\n「有折叠的吗」—— 小红书");
        let (u, b) = wire("ntfy", "https://ntfy.sh/my-topic/", &n.to_string());
        assert_eq!((u.as_str(), serde_json::from_str::<Value>(&b).unwrap()["topic"].as_str()), ("https://ntfy.sh", Some("my-topic")));
        assert_eq!(wire("bark", "https://api.day.app/k", "{}"), ("https://api.day.app/k".to_string(), "{}".to_string()));
        let (_rm, a) = app("phone");
        let db = a.db();
        assert!(save(&db, &json!({ "name": "t", "url": "https://ntfy.sh/", "format": "ntfy" })).is_err());
        assert!(save(&db, &json!({ "name": "t", "url": "https://api.day.app/k", "format": "bark" })).is_ok());
    }

    /// 关注的有新内容就推（不受平台与评论开关限制），群机器人收到的会话消息按会话合并
    #[test]
    fn pushes_followed_updates() {
        let (_rm, a) = app("fol");
        let db = a.db();
        crate::follows::set(&db, &json!({ "wechat": ["g@chatroom"] })).unwrap();
        let id = save(&db, &json!({ "name": "t", "url": "https://qyapi.weixin.qq.com/x", "format": "wecom", "platforms": ["xiaohongshu"], "follows": true })).unwrap();
        let t = now() + 1;
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','chat','g@chatroom','t','{\"title\":\"露营群\"}',?1,?1)", [t]).unwrap();
        for (i, who) in [(1, "张三"), (2, "李四")] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','message',?1,'t',?2,?3,?3)",
                params![format!("g:{i}"), json!({ "chat_id": "g@chatroom", "nickname": who, "content": format!("消息{i}") }).to_string(), t]).unwrap();
        }
        entity(&db, "reddit", "comment", "c1", t);   // 没关注、不在平台里：不推
        assert_eq!(enqueue(&db).unwrap(), 2, "会话本身一条 + 两条消息合并成一条");
        let q = store::rows(&db, "SELECT event, body FROM push_queue WHERE event='follow'", []).unwrap();
        assert!(q[0]["body"].as_str().unwrap().contains("关注 · 露营群 · 2 条新消息"));
        save(&db, &json!({ "id": id, "name": "t", "url": "https://qyapi.weixin.qq.com/x", "format": "wecom", "platforms": ["xiaohongshu"], "follows": false })).unwrap();
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','message','g:3','t','{\"chat_id\":\"g@chatroom\",\"content\":\"消息3\"}',?1,?1)", [t]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 0, "关掉后不推");
    }

    /// 改了判断（停手 1 分钟后）重推一次（删了「推送采纳的结论」）；TC-OUT-20：知识更新不再单独推，简报照洞察结果推
    #[test]
    fn repushes_verdicts_not_knowledge() {
        let (_rm, a) = app("vd");
        let db = a.db();
        save(&db, &json!({ "name": "t", "url": "https://h.example.com" })).unwrap();
        // 洞察十几分钟前完成、已经推过
        let t = now() - 1000;
        db.execute("UPDATE push_targets SET since=0", []).unwrap();
        db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated, headline) VALUES ('demand','需求','{}','done',?1,?1,'一句话')", [t]).unwrap();
        db.execute("INSERT INTO insight_items (job_id, rank, title, evidence) VALUES (1,0,'想要折叠款','[]'), (1,1,'嫌贵','[]')", []).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 1);
        db.execute("INSERT INTO insight_verdicts (job_id, title, verdict, at) VALUES (1,'想要折叠款','adopt',?1)", [now()]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 0, "刚改完判断：等一会儿，免得连着点几条推几次");
        db.execute("UPDATE insight_verdicts SET at=?1", [now() - VERDICT_SETTLE - 1]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 1, "停手之后推一次");
        let b: Value = serde_json::from_str(store::rows(&db, "SELECT body FROM push_queue WHERE event='insight' ORDER BY id DESC LIMIT 1", []).unwrap()[0]["body"].as_str().unwrap()).unwrap();
        assert_eq!((b["verdicts_changed"].as_bool(), b["findings"][0]["verdict"]["verdict"].as_str()), (Some(true), Some("adopt")));
        assert_eq!(enqueue(&db).unwrap(), 0);
        // 知识：一次编译新增一条、取代一条
        db.execute("INSERT INTO kb_topics (name, created, updated) VALUES ('部署', 1, 1)", []).unwrap();
        db.execute("INSERT INTO kb_runs (since, until, status, created, finished) VALUES (0, 1, 'done', 1, ?1)", [t]).unwrap();
        db.execute("INSERT INTO kb_claims (topic_id, title, relation, valid_from, run_id, created, updated) VALUES (1,'48 tok/s','improve',1,1,1,1)", []).unwrap();
        db.execute("INSERT INTO kb_claims (topic_id, title, status, valid_from, ended_run, created, updated) VALUES (1,'35 tok/s','superseded',1,1,1,1)", []).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 0, "知识更新不单独推");
        let brief = crate::insights::insert_brief(&db, "每日简报", "1 个主题有新方案", "program", &[json!({ "title": "48 tok/s", "tag": "部署", "evidence": [], "src": { "type": "claim", "id": 1 } })]).unwrap();
        assert_eq!(enqueue(&db).unwrap(), 1, "简报照洞察结果推");
        let b: Value = serde_json::from_str(store::rows(&db, "SELECT body FROM push_queue ORDER BY id DESC LIMIT 1", []).unwrap()[0]["body"].as_str().unwrap()).unwrap();
        assert_eq!((b["job_id"].as_i64(), b["headline"].as_str()), (Some(brief), Some("1 个主题有新方案")));
    }

    /// 英文界面推出去的字也是英文：每种格式都真的发到一个本机地址，看收到的每一份（用户自己的内容除外，这里用的都是英文）
    #[tokio::test]
    async fn english_goes_out_in_english() {
        use axum::{routing::post, Router};
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let g = got.clone();
        let stub = Router::new().route("/{to}", post(move |body: String| {
            let g = g.clone();
            async move { g.lock().unwrap().push(body) }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let (_rm, a) = app("en");
        let formats = ["json", "wecom", "dingtalk", "feishu", "bark"];
        let ids: Vec<i64> = {
            let db = a.db();
            store::set_setting(&db, "ui_lang", "en").unwrap();
            crate::follows::set(&db, &json!({ "wechat": ["g@chatroom"] })).unwrap();
            let ids = formats.iter().map(|f| save(&db, &json!({ "name": f, "url": format!("http://localhost:{port}/{f}"), "format": f, "follows": true })).unwrap()).collect();
            let t = now() + 1;
            let put = |plat: &str, kind: &str, id: &str, data: Value| db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?5)", params![plat, kind, id, data.to_string(), t]).unwrap();
            put("wechat-local", "chat", "g@chatroom", json!({ "title": "Camping" }));
            put("wechat-local", "message", "g:1", json!({ "chat_id": "g@chatroom", "nickname": "Ann", "content": "Saturday?" }));
            put("xiaohongshu", "note", "n1", json!({ "title": "Tents", "content": "Which one", "url": "https://x.com/1" }));
            let item = |t: &str| json!({ "title": t, "tag": "Deploy", "evidence": [{ "quote": "much faster", "platform": "xiaohongshu" }] });
            crate::insights::insert_brief(&db, "Daily brief Dec 27", "1 topic has new solutions", "program", &["a", "b", "c", "d", "e", "f"].map(item)).unwrap();
            db.execute("UPDATE insight_jobs SET updated=?1", [t]).unwrap();   // 建地址之后出的才推
            assert!(enqueue(&db).unwrap() >= 4 * formats.len());
            db.execute("UPDATE push_queue SET next_at = 0", []).unwrap();
            ids
        };
        while store::count(&a.db(), "SELECT COUNT(*) FROM push_queue WHERE state='pending'", []).unwrap() > 0 {
            assert_eq!(deliver(&a).await.1, 0);
        }
        for id in ids {
            test(&a, id).await.unwrap();
            send_text(&a, id, "Mail brief Dec 27", &crate::mailbot::push_text(&json!({ "counts": { "personal": 2 }, "awaiting": [{ "from_name": "Ann", "subject": "Quote" }], "attachments": [{}] }), true)).await.unwrap();
        }
        assert!(findings_md(&json!([{ "title": "a", "level": "high" }]), true).starts_with("1. [Strong] a"));   // 强弱只有分析结果才有
        let got = got.lock().unwrap();
        for want in ["Following · Camping", "Tents", "Analysis #1 Daily brief", "1. a", "“much faster” — RedNote", "… 6 in total", "Nuttle push test", "Awaiting your reply: 1", "\"group\":\"Nuttle\""] {
            assert!(got.iter().any(|b| b.contains(want)), "没收到 {want}：{got:?}");
        }
        for b in got.iter() {
            assert!(!b.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "英文里混了中文：{b}");
        }
    }

    #[tokio::test]
    async fn delivers_with_retry_and_signature() {
        use axum::{extract::Path, http::HeaderMap, routing::post, Router};
        let got: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
        let g = got.clone();
        let stub = Router::new().route("/{code}", post(move |Path(code): Path<u16>, h: HeaderMap, body: String| {
            let g = g.clone();
            async move {
                let hv = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                g.lock().unwrap().push((hv("x-nuttle-signature"), hv("x-nuttle-event"), body));
                StatusCode::from_u16(code).unwrap()
            }
        }));
        // 用 localhost：客户端会读 Windows 系统代理，「127.*」例外它不认
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let (_rm, a) = app("deliver");
        let mk = |code: u16| {
            let db = a.db();
            let id = save(&db, &json!({ "name": format!("t{code}"), "url": format!("http://localhost:{port}/{code}"), "secret": "s3cret" })).unwrap();
            db.execute("INSERT INTO push_queue (target_id, ref, event, body, next_at, created) VALUES (?1,?2,'content','{\"a\":1}',0,0)", params![id, format!("r{code}")]).unwrap();
        };
        mk(200);
        mk(500);
        mk(404);
        let (ok, bad) = deliver(&a).await;
        assert_eq!((ok, bad), (1, 2));
        let st = |r: &str| store::rows(&a.db(), "SELECT state, attempts, next_at FROM push_queue WHERE ref=?1", [r]).unwrap().remove(0);
        assert_eq!(st("r200")["state"], "sent");
        assert_eq!(st("r404")["state"], "failed", "4xx 重试也不会过");
        let r500 = st("r500");
        assert_eq!((r500["state"].as_str(), r500["attempts"].as_i64()), (Some("pending"), Some(1)), "5xx 退避重试");
        assert!(r500["next_at"].as_i64().unwrap() >= now() + 59);
        // 签名：sha256=HMAC(密钥, 正文)
        let first = got.lock().unwrap()[0].clone();
        assert_eq!(first.0, format!("sha256={}", sign("s3cret", "{\"a\":1}")));
        assert_eq!((first.1.as_str(), first.2.as_str()), ("content", "{\"a\":1}"));
        // 停下来的地址：满 6 小时没送达才报；之后又发成功一条就不报
        {
            let db = a.db();
            let id: i64 = db.query_row("SELECT target_id FROM push_queue WHERE ref='r404'", [], |r| r.get(0)).unwrap();
            let at = |t: i64| {
                db.execute("UPDATE push_queue SET created=?1 WHERE ref='r404'", [t]).unwrap();
                down(&db).len()
            };
            assert_eq!((at(now()), at(now() - 7 * 3600)), (0, 1), "满 6 小时才报");
            db.execute("INSERT INTO push_queue (target_id, ref, event, body, state, next_at, created) VALUES (?1,'later','content','{}','sent',0,?2)", [id, now()]).unwrap();
            assert!(down(&db).is_empty(), "之后发成功了");
        }
        // 第 5 次仍失败 → failed
        a.db().execute("UPDATE push_queue SET attempts=4, next_at=0 WHERE ref='r500'", []).unwrap();
        deliver(&a).await;
        assert_eq!(st("r500")["state"], "failed");
    }
}
