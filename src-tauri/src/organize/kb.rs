//! 知识成长：分类 = 一个不变的需求；方案随时间演进（取代 / 提升 / 补充 / 矛盾），每条挂原文。
//! 借 LLM Wiki 的「编译」、PageIndex 的「按目录推理」、
//! Graphiti 的生效 / 失效时间；不用向量。用用户自己配的模型（同意发往该地址后才跑），
//! 或者交给接入了囤囤鼠的 AI 经 MCP 领取、交回（同洞察）。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::insights::{cut, line, parse_json, quote_found};
use crate::store::{self, now, Shared};

const TOPICS_MAX: i64 = 50;
/// 第一次编译回看多久
const FIRST_BACK: i64 = 14 * 86400;
/// 每批交给模型的字数上限（同洞察）
const BATCH_CHARS: usize = 12_000;
/// 群聊按这么多字切成一段来归类
const WINDOW_CHARS: usize = 1_500;
/// 一条内容带进编译的评论上限：评论跟着帖子走，不单独归类
const KIDS_MAX: usize = 15;
const STOPPED: &str = "已停止";
const CLASSIFY: [&str; 2] = [include_str!("../../insights/kb_classify.md"), include_str!("../../insights/kb_classify.en.md")];
const COMPILE: [&str; 2] = [include_str!("../../insights/kb_compile.md"), include_str!("../../insights/kb_compile.en.md")];
const SUGGEST: [&str; 2] = [include_str!("../../insights/kb_suggest.md"), include_str!("../../insights/kb_suggest.en.md")];
const AGENT: [&str; 2] = [include_str!("../../insights/kb_agent.md"), include_str!("../../insights/kb_agent.en.md")];

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn parsed(mut r: store::Obj, keys: &[&str]) -> Value {
    for k in keys {
        if let Some(s) = r.get(*k).and_then(Value::as_str) {
            let v = serde_json::from_str(s).unwrap_or(Value::Null);
            r.insert(k.to_string(), v);
        }
    }
    Value::Object(r)
}

// ── 分类 ──

/// 全部分类：当前方案数、归进来的内容数、上次编译新增的方案数（合并出来的不算新，只合并一个主题的那次也不算「上次编译」）
pub fn topics(db: &Connection) -> rusqlite::Result<Vec<Value>> {
    Ok(store::rows(
        db,
        "SELECT t.id, t.name, t.need, t.keywords, t.summary, t.summary_at, t.updated,
           (SELECT COUNT(*) FROM kb_claims c WHERE c.topic_id = t.id AND c.status = 'current') AS current,
           (SELECT COUNT(*) FROM kb_links l WHERE l.topic_id = t.id AND l.removed = 0) AS items,
           (SELECT COUNT(*) FROM kb_claims c WHERE c.topic_id = t.id AND c.relation <> 'merge'
              AND c.run_id = (SELECT MAX(id) FROM kb_runs WHERE status IN ('done','stopped') AND stage <> 'merge')) AS fresh
         FROM kb_topics t ORDER BY t.id",
        [],
    )?
    .into_iter()
    .map(|r| parsed(r, &["keywords"]))
    .collect())
}

/// 新建或改一个分类（带 id 即改）。返回 id
pub fn save_topic(db: &Connection, b: &Value) -> Result<i64, String> {
    let name = b["name"].as_str().unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > 20 {
        return Err("主题名要 1~20 个字".into());
    }
    let need = b["need"].as_str().unwrap_or("").trim();
    if need.chars().count() > 200 {
        return Err("需求最长 200 字".into());
    }
    let summary = b.get("summary").map(|v| v.as_str().ok_or("资料正文必须是文本")).transpose()?;
    if summary.is_some_and(|s| s.chars().count() > 2000) {
        return Err("资料正文最长 2000 字".into());
    }
    let mut kws: Vec<String> = vec![];
    for k in strs(&b["keywords"]).into_iter().map(|k| cut(&k, 20)) {
        if !kws.contains(&k) && kws.len() < 10 {
            kws.push(k);
        }
    }
    let dup = |e: rusqlite::Error| if e.to_string().contains("UNIQUE") { "已有同名主题".to_string() } else { e.to_string() };
    let t = now();
    match b["id"].as_i64() {
        Some(id) => {
            let n = db
                .execute("UPDATE kb_topics SET name=?1, need=?2, keywords=?3, updated=?4, summary=COALESCE(?6,summary),summary_at=CASE WHEN ?6 IS NULL THEN summary_at ELSE ?4 END WHERE id=?5", params![name, need, json!(kws).to_string(), t, id, summary])
                .map_err(dup)?;
            if n == 0 {
                return Err("没有该主题".into());
            }
            Ok(id)
        }
        None => {
            if store::count(db, "SELECT COUNT(*) FROM kb_topics", []).map_err(ie)? >= TOPICS_MAX {
                return Err(format!("最多 {TOPICS_MAX} 个主题"));
            }
            db.execute("INSERT INTO kb_topics (name, need, keywords, created, updated,summary,summary_at) VALUES (?1,?2,?3,?4,?4,COALESCE(?5,''),CASE WHEN ?5 IS NULL THEN NULL ELSE ?4 END)", params![name, need, json!(kws).to_string(), t, summary])
                .map_err(dup)?;
            Ok(db.last_insert_rowid())
        }
    }
}

/// 删分类：连同它的方案与归类
pub fn delete_topic(db: &Connection, id: i64) -> Result<(), String> {
    let tx = db.unchecked_transaction().map_err(ie)?;
    for t in ["kb_claims", "kb_links"] {
        tx.execute(&format!("DELETE FROM {t} WHERE topic_id=?1"), [id]).map_err(ie)?;
    }
    if tx.execute("DELETE FROM kb_topics WHERE id=?1", [id]).map_err(ie)? == 0 {
        return Err("没有该主题".into());
    }
    tx.commit().map_err(ie)
}

/// 人手动归类 / 摘掉。摘掉的留一行 removed=1，之后 AI 不会再挂回来
pub fn link(db: &Connection, topic: i64, p: &str, k: &str, i: &str, on: bool) -> Result<(), String> {
    if store::count(db, "SELECT COUNT(*) FROM kb_topics WHERE id=?1", [topic]).map_err(ie)? == 0 {
        return Err("没有该主题".into());
    }
    if store::count(db, "SELECT COUNT(*) FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, i]).map_err(ie)? == 0 {
        return Err(format!("没有实体 {p}/{k}/{i}"));
    }
    db.execute(
        "INSERT INTO kb_links (topic_id, platform, kind, id, by, removed, ts) VALUES (?1,?2,?3,?4,'human',?5,?6)
         ON CONFLICT(topic_id, platform, kind, id) DO UPDATE SET by='human', removed=excluded.removed, ts=excluded.ts",
        params![topic, p, k, i, (!on) as i64, now()],
    )
    .map_err(ie)?;
    Ok(())
}

/// AI 归类：已有的行（人加的、人摘掉的）不动
fn ai_link(db: &Connection, topic: i64, r: &Value) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT OR IGNORE INTO kb_links (topic_id, platform, kind, id, by, removed, ts) VALUES (?1,?2,?3,?4,'ai',0,?5)",
        params![topic, r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""), now()],
    )
}

/// 一条内容归在哪些分类（详情页显示）
pub fn links_of(db: &Connection, p: &str, k: &str, i: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(store::rows(
        db,
        "SELECT t.id, t.name, l.by FROM kb_links l JOIN kb_topics t ON t.id = l.topic_id WHERE l.platform=?1 AND l.kind=?2 AND l.id=?3 AND l.removed=0 ORDER BY t.id",
        params![p, k, i],
    )?
    .into_iter()
    .map(Value::Object)
    .collect())
}

fn claims_of(db: &Connection, topic: i64) -> rusqlite::Result<Vec<Value>> {
    Ok(store::rows(db, "SELECT * FROM kb_claims WHERE topic_id=?1 ORDER BY status='superseded', valid_from DESC, id DESC", [topic])?
        .into_iter()
        .map(|r| parsed(r, &["evidence"]))
        .collect())
}

/// 按编号取方案（稿件「引用依据」直达方案用）：带所属主题名；不存在的编号不返回
pub fn claims_by_ids(db: &Connection, ids: &[i64]) -> rusqlite::Result<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids {
        for r in store::rows(db, "SELECT k.*, t.name AS topic_name FROM kb_claims k JOIN kb_topics t ON t.id = k.topic_id WHERE k.id=?1", [id])? {
            out.push(parsed(r, &["evidence"]));
        }
    }
    Ok(out)
}

/// 分类页：现状、方案（当前在前）、归进来的内容（最近 100 条）
pub fn topic_page(db: &Connection, id: i64) -> Result<Value, String> {
    let t = store::rows(db, "SELECT id, name, need, keywords, summary, summary_at, updated FROM kb_topics WHERE id=?1", [id]).map_err(ie)?;
    let Some(t) = t.into_iter().next() else { return Err("没有该主题".into()) };
    let items: Vec<Value> = store::rows(
        db,
        "SELECT l.platform, l.kind, l.id, l.by, l.ts, e.data, e.last_seen FROM kb_links l
         LEFT JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
         WHERE l.topic_id=?1 AND l.removed=0 ORDER BY e.last_seen DESC, l.ts DESC LIMIT 100",
        [id],
    )
    .map_err(ie)?
    .into_iter()
    .map(|r| {
        // 商品表、资源归进来的不在实体表里，按引用取
        let data = r.get("data").and_then(Value::as_str).map(String::from).or_else(|| {
            crate::insights::ref_data(db, r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""))
        });
        let d: Value = data.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        let title = crate::insights::s(&d, &["title", "content", "desc", "account"]);
        json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"], "by": r["by"], "title": cut(&title, 120),
                "author": crate::insights::s(&d, &["author", "nickname", "account"]), "time": d["create_time"].as_i64().or(r["last_seen"].as_i64()) })
    })
    // 原文已经不在了（如关掉微信聊天时删了读进来的会话）：不列
    .filter(|v| v["title"] != "")
    .collect();
    let total = store::count(db, "SELECT COUNT(*) FROM kb_links WHERE topic_id=?1 AND removed=0", [id]).map_err(ie)?;
    Ok(json!({ "topic": parsed(t, &["keywords"]), "claims": claims_of(db, id).map_err(ie)?, "items": items, "items_total": total }))
}

/// 知识页导出成 Markdown：每个分类的需求、现状、当前方案（含原话与出处）、历史方案、归进来的内容
pub fn to_markdown(db: &Connection) -> Result<String, String> {
    let day = |t: &Value| t.as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default();
    let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let en = store::setting(db, "ui_lang", "zh") == "en";
    let at = chrono::Local::now().format("%Y-%m-%d %H:%M");
    let mut md = if en {
        format!("# Knowledge\n\nExported from Nuttle on {at}. Every quote was checked word for word against its source. Give `nuttle:platform/kind/ID` to an AI connected to Nuttle and it reads the original with get_thread.\n")
    } else {
        format!("# 知识\n\n囤囤鼠导出于 {at}。每条方案下的原话都逐字核对过出处；`nuttle:平台/类型/ID` 可交给接入囤囤鼠的 AI 用 get_thread 读原文。\n")
    };
    for t in topics(db).map_err(ie)? {
        let page = topic_page(db, t["id"].as_i64().unwrap_or(0))?;
        md += &format!("\n## {}\n\n", t["name"].as_str().unwrap_or(""));
        if let Some(n) = t["need"].as_str().filter(|n| !n.is_empty()) {
            md += &format!("> {}{n}\n\n", if en { "To solve: " } else { "要解决：" });
        }
        if let Some(s) = t["summary"].as_str().filter(|s| !s.is_empty()) {
            let d = day(&t["summary_at"]);
            md += &if en { format!("**Summary** (updated {d}): {s}\n\n") } else { format!("**现状**（{d} 更新）：{s}\n\n") };
        }
        let claims = page["claims"].as_array().cloned().unwrap_or_default();
        let (cur, old): (Vec<&Value>, Vec<&Value>) = claims.iter().partition(|c| c["status"] == "current");
        if !cur.is_empty() {
            md += if en { "### Current\n\n" } else { "### 当前方案\n\n" };
        }
        for c in &cur {
            let rel = match c["relation"].as_str() {
                Some(r) if en && !crate::digest::rel_label(r, true).is_empty() => format!("{} #{}", crate::digest::rel_label(r, true), c["prev_id"]),
                _ if en => "New".into(),
                Some("improve") => format!("提升 #{}", c["prev_id"]),
                Some("supersede") => format!("取代 #{}", c["prev_id"]),
                Some("complement") => format!("补充 #{}", c["prev_id"]),
                Some("contradict") => format!("与 #{} 矛盾", c["prev_id"]),
                _ => "新方案".into(),
            };
            let (from, n) = (day(&c["valid_from"]), &c["support"]);
            let mut tags = vec![format!("#{}", c["id"]), rel, if en { format!("since {from}") } else { format!("自 {from} 起") }, if en { format!("backed by {n}") } else { format!("印证 {n}") }];
            if c["basis"] == "inferred" {
                tags.push(if en { "Inferred" } else { "AI 推断" }.into());
            }
            match c["verdict"].as_str() {
                Some("adopt") => tags.push(if en { "Adopted" } else { "你已采纳" }.into()),
                Some("reject") => tags.push(if en { "Marked wrong" } else { "你已驳回" }.into()),
                _ => {}
            }
            let (title, tags) = (one(c["title"].as_str().unwrap_or("")), tags.join(" · "));
            md += &if en { format!("- **{title}** ({tags})\n") } else { format!("- **{title}**（{tags}）\n") };
            if let Some(d) = c["detail"].as_str().filter(|d| !d.is_empty()) {
                md += &format!("  {}\n", one(d));
            }
            for e in c["evidence"].as_array().into_iter().flatten() {
                let q = one(e["quote"].as_str().unwrap_or(""));
                md += &format!("  - {} {} `nuttle:{}/{}/{}`\n", if en { format!("“{q}” —") } else { format!("「{q}」——") }, day(&e["time"]),
                    e["platform"].as_str().unwrap_or(""), e["kind"].as_str().unwrap_or(""), e["id"].as_str().unwrap_or(""));
            }
        }
        if !old.is_empty() {
            md += if en { "\n### Superseded\n\n" } else { "\n### 历史方案\n\n" };
            for c in &old {
                let (title, id, from, to, by) = (one(c["title"].as_str().unwrap_or("")), &c["id"], day(&c["valid_from"]), day(&c["invalid_at"]), &c["superseded_by"]);
                md += &if en { format!("- ~~{title}~~ (#{id}, since {from}, replaced by #{by} on {to})\n") } else { format!("- ~~{title}~~（#{id}，{from} 起，{to} 被 #{by} 取代）\n") };
            }
        }
        let items = page["items"].as_array().cloned().unwrap_or_default();
        if !items.is_empty() {
            let (n, all) = (items.len(), &page["items_total"]);
            md += &if en { format!("\n### Filed here (latest {n} of {all})\n\n") } else { format!("\n### 归在这里的内容（最近 {n} 条，共 {all} 条）\n\n") };
            for i in &items {
                md += &format!("- {} `nuttle:{}/{}/{}`\n", one(i["title"].as_str().unwrap_or("")), i["platform"].as_str().unwrap_or(""), i["kind"].as_str().unwrap_or(""), i["id"].as_str().unwrap_or(""));
            }
        }
    }
    Ok(md)
}

/// 人对方案的判断：adopt（确认这条）/ reject（这条不对）/ 撤销。判断要有后果：
/// 桌面核验页的版本前置条件。调用方在同一写连接锁下接着提交判断。
pub fn matches_review(db: &Connection, claim: i64, expected: &Value) -> rusqlite::Result<bool> {
    let Some(rows) = expected.as_array().filter(|v| (1..=2).contains(&v.len())) else { return Ok(false) };
    let mut current = claims_by_ids(db, &[claim])?;
    if current.is_empty() { return Ok(false); }
    if let Some(id) = current[0]["prev_id"].as_i64() {
        let topic = current[0]["topic_id"].clone();
        current.extend(claims_by_ids(db, &[id])?.into_iter().filter(|v| v["topic_id"] == topic));
    }
    for row in &mut current {
        if let Some(obj) = row.as_object_mut() { obj.remove("topic_name"); }
    }
    Ok(&current == rows)
}

/// 确认一条提升 / 取代 / 矛盾的方案，被它针对、还是当前的旧方案变历史；不再确认时，被它这样变成历史的恢复为当前
pub fn set_verdict(db: &Connection, claim: i64, v: Option<&str>) -> Result<(), String> {
    if v.is_some_and(|v| v != "adopt" && v != "reject") {
        return Err("verdict 只能是 adopt / reject".into());
    }
    let row: Option<(Option<String>, Option<String>, Option<i64>)> =
        db.query_row("SELECT verdict, relation, prev_id FROM kb_claims WHERE id=?1", [claim], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(ie)?;
    let Some((was, relation, prev)) = row else {
        return Err("没有该方案".into());
    };
    let t = now();
    let tx = db.unchecked_transaction().map_err(ie)?;
    tx.execute("UPDATE kb_claims SET verdict=?1, verdict_at=?2, updated=?2 WHERE id=?3", params![v, t, claim]).map_err(ie)?;
    if let (Some("improve" | "supersede" | "contradict"), Some(old)) = (relation.as_deref(), prev) {
        if v == Some("adopt") {
            tx.execute("UPDATE kb_claims SET status='superseded', superseded_by=?1, invalid_at=?2, updated=?2 WHERE id=?3 AND status='current'", params![claim, t, old]).map_err(ie)?;
        } else if was.as_deref() == Some("adopt") {
            tx.execute(
                "UPDATE kb_claims SET status='current', superseded_by=NULL, invalid_at=NULL, updated=?2 WHERE id=?3 AND status='superseded' AND superseded_by=?1",
                params![claim, t, old],
            )
            .map_err(ie)?;
        }
    }
    tx.commit().map_err(ie)
}

/// 要你拍板的方案：矛盾、且针对的旧方案还是当前、没被你判不对；或提升 / 取代你确认过、还是当前的方案。新方案你判过就不再列
pub fn conflicts(db: &Connection) -> Value {
    json!(store::rows(
        db,
        "SELECT c.id, c.topic_id, tp.name AS topic, c.title, c.relation, o.id AS target_id, o.title AS target_title
         FROM kb_claims c JOIN kb_claims o ON o.id = c.prev_id JOIN kb_topics tp ON tp.id = c.topic_id
         WHERE c.status='current' AND c.verdict IS NULL AND o.status='current' AND COALESCE(o.verdict,'') <> 'reject'
           AND (c.relation='contradict' OR (c.relation IN ('improve','supersede') AND o.verdict='adopt'))
         ORDER BY c.created DESC LIMIT 10",
        [],
    )
    .unwrap_or_default())
}

// ── 编译 ──

/// 设置键 kb：{last_until 上次编译到哪一刻}。自动更新由简报的时间表驱动，旧的 auto 由 digest::adopt_kb_auto 接过去
pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "kb", "{}")).unwrap_or_else(|_| json!({}));
    json!({ "last_until": v["last_until"].as_i64().unwrap_or(0) })
}

fn set_config(db: &Connection, k: &str, v: Value) -> rusqlite::Result<()> {
    let mut c = config(db);
    c[k] = v;
    store::set_setting(db, "kb", &c.to_string())
}

/// 最近一次编译（正在跑的也在内）；merged = 这次合并出几条
pub fn last_run(db: &Connection) -> rusqlite::Result<Option<Value>> {
    Ok(store::rows(db, "SELECT r.*, (SELECT COUNT(*) FROM kb_claims c WHERE c.run_id = r.id AND c.relation = 'merge') AS merged FROM kb_runs r ORDER BY r.id DESC LIMIT 1", [])?
        .into_iter()
        .next()
        .map(Value::Object))
}

/// 归类时的一份：一条内容（连同它的评论），或群聊里的一段
struct Doc {
    units: Vec<usize>,
    head: String,
    /// 归到分类上的那条：帖子类是内容本身，群聊段是它所在的会话（以前群聊段没有，群聊挂不到分类上）
    content: Option<usize>,
}

/// 没内容的消息：「收到」「哈哈」「👍」「[图片]」这类，和微信给看不了的消息填的占位话，不交给模型
fn noise(t: &str) -> bool {
    let t = t.trim();
    t.chars().filter(|c| c.is_alphanumeric()).count() < 4 || (t.starts_with('[') && t.ends_with(']') && t.chars().count() <= 8) || t.contains("不支持展示该内容")
}

fn text_of(u: &Value) -> &str {
    u["text"].as_str().unwrap_or("")
}

/// 把洞察的范围解析结果切成归类用的份：帖子 = 内容 + 前 15 条评论；群聊按约 1500 字切段、去掉没内容的消息
fn docs(units: &[Value]) -> Vec<Doc> {
    let mut out = vec![];
    let mut i = 0;
    while i < units.len() {
        if units[i]["type"] != "content" {
            i += 1;
            continue;
        }
        let j = (i + 1..units.len()).find(|&j| units[j]["type"] == "content").unwrap_or(units.len());
        let kids: Vec<usize> = (i + 1..j).collect();
        if kids.first().is_some_and(|&k| units[k]["ref"]["kind"] == "message") {
            let title = units[i]["title"].as_str().unwrap_or("");
            let mut window = |idx: Vec<usize>| {
                let body = idx.iter().map(|&k| format!("{}：{}", units[k]["author"].as_str().unwrap_or(""), text_of(&units[k]))).collect::<Vec<_>>().join(" / ");
                out.push(Doc { head: format!("群聊《{title}》 {}", cut(&body.replace(['\n', '\r'], " "), 400)), units: idx, content: Some(i) });
            };
            let (mut cur, mut len) = (vec![], 0usize);
            for k in kids.into_iter().filter(|&k| !noise(text_of(&units[k]))) {
                let n = text_of(&units[k]).chars().count() + 8;
                if len > 0 && len + n > WINDOW_CHARS {
                    window(std::mem::take(&mut cur));
                    len = 0;
                }
                cur.push(k);
                len += n;
            }
            if !cur.is_empty() {
                window(cur);
            }
        } else {
            let head = format!("{} · {}", units[i]["ref"]["platform"].as_str().unwrap_or(""), cut(&text_of(&units[i]).replace(['\n', '\r'], " "), 300));
            out.push(Doc { units: std::iter::once(i).chain(kids.into_iter().take(KIDS_MAX)).collect(), head, content: Some(i) });
        }
        i = j;
    }
    out
}

/// 分类目录：模型先读目录再推理着归（PageIndex 的思路）
fn directory(topics: &[Value]) -> String {
    topics
        .iter()
        .enumerate()
        .map(|(n, t)| {
            let kws = strs(&t["keywords"]);
            format!("{}. {}：{}{}", n + 1, t["name"].as_str().unwrap_or(""), t["need"].as_str().unwrap_or(""), if kws.is_empty() { String::new() } else { format!("（线索：{}）", kws.join("、")) })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 按字数切批，一行不跨批
fn chunk(lines: impl Iterator<Item = String>, budget: usize) -> Vec<String> {
    let (mut out, mut cur, mut len) = (vec![], String::new(), 0usize);
    for l in lines {
        let n = l.chars().count() + 1;
        if len > 0 && len + n > budget {
            out.push(std::mem::take(&mut cur));
            len = 0;
        }
        cur.push_str(&l);
        cur.push('\n');
        len += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn num(x: &Value) -> Option<usize> {
    x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok())).map(|n| n as usize)
}

/// 归类结果：{"links":[{"n":份编号,"t":[分类编号]}]} → (份下标, 分类下标)
fn parse_links(v: &Value, docs: usize, topics: usize) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for l in v["links"].as_array().into_iter().flatten() {
        let Some(d) = num(&l["n"]).filter(|n| (1..=docs).contains(n)) else { continue };
        for t in l["t"].as_array().into_iter().flatten().filter_map(num).filter(|n| (1..=topics).contains(n)) {
            out.push((d - 1, t - 1));
        }
    }
    out
}

/// 其他值得看的：{"other":[{"n":编号,"why":"一句话"}]} → (下标, 那句话)，每批最多 5 条
fn parse_other(v: &Value, total: usize) -> Vec<(usize, String)> {
    v["other"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((num(&o["n"]).filter(|n| (1..=total).contains(n))? - 1, cut(o["why"].as_str().unwrap_or("").trim(), 60))))
        .take(5)
        .collect()
}

/// 记一条「其他值得看的」：topic_id = 0，人摘掉过的不再记
fn other_link(db: &Connection, r: &Value, why: &str) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT OR IGNORE INTO kb_links (topic_id, platform, kind, id, by, removed, ts, note) VALUES (0,?1,?2,?3,'ai',0,?4,?5)",
        params![r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""), now(), why],
    )
}

/// 「其他」记进主题：群消息记它所在的会话（同 AI 归类）；从「其他」去掉。返回主题名
pub fn file_other(db: &Connection, topic: i64, p: &str, k: &str, i: &str) -> Result<String, String> {
    let name: String = db.query_row("SELECT name FROM kb_topics WHERE id=?1", [topic], |r| r.get(0)).map_err(|_| "没有该主题".to_string())?;
    let chat = (k == "message")
        .then(|| db.query_row("SELECT json_extract(data,'$.chat_id') FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, i], |r| r.get::<_, Option<String>>(0)).ok().flatten())
        .flatten();
    match &chat {
        Some(c) => link(db, topic, p, "chat", c, true)?,
        None => link(db, topic, p, k, i, true)?,
    }
    db.execute("DELETE FROM kb_links WHERE topic_id=0 AND platform=?1 AND kind=?2 AND id=?3", params![p, k, i]).map_err(ie)?;
    Ok(name)
}

/// 「其他」这条不对 / 撤销
pub fn other_removed(db: &Connection, p: &str, k: &str, i: &str, removed: bool) -> Result<(), String> {
    db.execute("UPDATE kb_links SET removed=?4 WHERE topic_id=0 AND platform=?1 AND kind=?2 AND id=?3", params![p, k, i, removed as i64]).map_err(ie)?;
    Ok(())
}

/// 从主题发起分析：范围 = 归进这个主题的内容，最近 500 条（洞察一次最多这么多）。返回 (主题名, 范围)
pub fn analyze_scope(db: &Connection, topic: i64) -> Result<(String, Value), String> {
    let name: String = db.query_row("SELECT name FROM kb_topics WHERE id=?1", [topic], |r| r.get(0)).map_err(|_| "没有该主题".to_string())?;
    let items: Vec<Value> = store::rows(
        db,
        "SELECT l.platform, l.kind, l.id FROM kb_links l LEFT JOIN entities e ON e.platform = l.platform AND e.kind = l.kind AND e.id = l.id
         WHERE l.topic_id=?1 AND l.removed=0 ORDER BY e.last_seen DESC, l.ts DESC LIMIT 500",
        [topic],
    )
    .map_err(ie)?
    .into_iter()
    .map(Value::Object)
    .collect();
    if items.is_empty() {
        return Err("该主题尚无归入的内容".into());
    }
    Ok((name, json!({ "items": items })))
}

/// 给模型看的现有方案：当前的全部（最多 40）、最近 20 条历史、驳回过的（最多 20）
fn claims_context(db: &Connection, topic: i64, en: bool) -> rusqlite::Result<String> {
    let q = |w: &str, lim: i64| store::rows(db, &format!("SELECT id, title, detail, status, verdict, valid_from, support FROM kb_claims WHERE topic_id=?1 AND {w} ORDER BY valid_from DESC LIMIT {lim}"), [topic]);
    let mut rows = q("status='current' AND COALESCE(verdict,'')<>'reject'", 40)?;
    rows.extend(q("status='superseded' AND COALESCE(verdict,'')<>'reject'", 20)?);
    rows.extend(q("verdict='reject'", 20)?);
    if rows.is_empty() {
        return Ok(if en { "(none yet)".into() } else { "（还没有）".into() });
    }
    Ok(rows
        .iter()
        .map(|r| {
            let mark = match (r["verdict"].as_str(), r["status"].as_str()) {
                (Some("reject"), _) => if en { "rejected" } else { "已驳回" },
                (_, Some("superseded")) => if en { "history" } else { "历史" },
                (Some("adopt"), _) => if en { "current · adopted" } else { "当前 · 已采纳" },
                _ => if en { "current" } else { "当前" },
            };
            let from = chrono::DateTime::from_timestamp(r["valid_from"].as_i64().unwrap_or(0), 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default();
            format!("#{} [{mark}] {} — {}（{from}，{}）", r["id"], r["title"].as_str().unwrap_or(""), cut(r["detail"].as_str().unwrap_or(""), 300),
                if en { format!("{} sources", r["support"]) } else { format!("印证 {}", r["support"]) })
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// 一批编译结果落库：编号换回原文、原话逐条核对；没有有效原话的丢弃。返回 (新方案, 改动的旧方案, 丢弃)
fn apply(db: &Connection, topic: i64, run: i64, out: &Value, units: &[&Value]) -> rusqlite::Result<(usize, usize, usize)> {
    let (mut fresh, mut changed, mut dropped) = (0, 0, 0);
    let num = |x: &Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()));
    let data_of = |r: &Value| crate::insights::ref_data(db, r["platform"].as_str()?, r["kind"].as_str()?, r["id"].as_str()?);
    let tx = db.unchecked_transaction()?;
    for c in out["changes"].as_array().into_iter().flatten().take(100) {
        let op = c["op"].as_str().unwrap_or("new");
        let op = if ["new", "improve", "supersede", "complement", "contradict", "support", "merge"].contains(&op) { op } else { "new" };
        let mut ev: Vec<Value> = vec![];
        for q in c["quotes"].as_array().into_iter().flatten().take(20) {
            let Some(u) = num(&q["n"]).and_then(|n| units.get((n as usize).wrapping_sub(1))) else { continue };
            let quote = q["quote"].as_str().unwrap_or("").trim();
            if quote.is_empty() || !data_of(&u["ref"]).is_some_and(|d| quote_found(&d, quote)) {
                continue;
            }
            ev.push(json!({ "platform": u["ref"]["platform"], "kind": u["ref"]["kind"], "id": u["ref"]["id"], "quote": cut(quote, 500), "time": u["time"] }));
        }
        if op == "merge" {
            match merge(&tx, topic, run, c, ev)? {
                0 => dropped += 1,
                n => changed += n,
            }
            continue;
        }
        if ev.is_empty() {
            dropped += 1;
            continue;
        }
        // (id, 状态, 人采纳过没有)
        let target: Option<(i64, String, bool)> = num(&c["target"]).and_then(|t| {
            tx.query_row("SELECT id, status, verdict FROM kb_claims WHERE id=?1 AND topic_id=?2", params![t as i64, topic], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.as_deref() == Some("adopt")))
            })
            .ok()
        });
        let t = now();
        if op == "support" {
            let Some((tid, ..)) = target else {
                dropped += 1;
                continue;
            };
            let old: Vec<Value> = serde_json::from_str(&tx.query_row("SELECT evidence FROM kb_claims WHERE id=?1", [tid], |r| r.get::<_, String>(0))?).unwrap_or_default();
            let seen: HashSet<String> = old.iter().map(|e| format!("{}/{}/{}", e["platform"], e["kind"], e["id"])).collect();
            let add: Vec<Value> = ev.into_iter().filter(|e| !seen.contains(&format!("{}/{}/{}", e["platform"], e["kind"], e["id"]))).collect();
            if add.is_empty() {
                continue;
            }
            let all: Vec<Value> = old.into_iter().chain(add.iter().cloned()).take(20).collect();
            tx.execute(
                "UPDATE kb_claims SET evidence=?1, support=support+?2, last_support_at=?3, updated=?3 WHERE id=?4",
                params![json!(all).to_string(), add.len() as i64, t, tid],
            )?;
            changed += 1;
            continue;
        }
        let title = c["title"].as_str().unwrap_or("").trim();
        if title.is_empty() {
            dropped += 1;
            continue;
        }
        // 没有对得上的旧方案：当作新方案
        let (relation, prev) = match (&target, op) {
            (Some((tid, ..)), "improve" | "supersede" | "complement" | "contradict") => (op, Some(*tid)),
            _ => ("new", None),
        };
        let valid_from = ev.iter().filter_map(|e| e["time"].as_i64()).filter(|x| *x > 0).min().unwrap_or(t);
        let basis = if c["basis"] == "inferred" { "inferred" } else { "extracted" };
        tx.execute(
            "INSERT INTO kb_claims (topic_id, title, detail, basis, relation, prev_id, valid_from, evidence, support, last_support_at, run_id, created, updated)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?10,?10)",
            params![topic, cut(title, 300), short(c["detail"].as_str().unwrap_or("")), basis, relation, prev, valid_from, json!(ev).to_string(), ev.len() as i64, t, run],
        )?;
        let new_id = tx.last_insert_rowid();
        fresh += 1;
        // 取代、提升：旧的变成历史，记下被谁取代、哪次编译取代的。
        // 人采纳过的不自动变历史：新旧两条都留着，新的标着「提升 / 取代 #旧」，由人决定
        if let (Some((tid, status, adopted)), "improve" | "supersede") = (&target, relation) {
            if status == "current" && !adopted {
                tx.execute(
                    "UPDATE kb_claims SET status='superseded', superseded_by=?1, invalid_at=?2, ended_run=?3, updated=?2 WHERE id=?4",
                    params![new_id, t, run, tid],
                )?;
                changed += 1;
            }
        }
    }
    if let Some(s) = out["summary"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        tx.execute("UPDATE kb_topics SET summary=?1, summary_at=?2 WHERE id=?3", params![cut(s, 2000), now(), topic])?;
    }
    tx.commit()?;
    Ok((fresh, changed, dropped))
}

/// 方案说明不超过 60 字；没有汉字的按 240 个字符算。超过的截断、加「…」
fn short(d: &str) -> String {
    let d = d.trim();
    let max = if d.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) { 60 } else { 240 };
    if d.chars().count() <= max { d.to_string() } else { format!("{}…", cut(d, max - 1)) }
}

/// 合并：页上说同一件事的几条当前方案并成一条，被并的变成历史；原话从被并的几条带过来，加上这次核对过的，去重后最多 20 条。
/// 人确认过的、判过不对的、等人拍板的（矛盾的两条、想取代你确认过的那条，同 conflicts）不并（从 targets 里去掉）；剩不到两条、或没写标题就不并。
/// 返回并进去几条（0 = 没并）
fn merge(tx: &Connection, topic: i64, run: i64, c: &Value, fresh: Vec<Value>) -> rusqlite::Result<usize> {
    let title = c["title"].as_str().unwrap_or("").trim();
    let (mut ids, mut ev, mut support, mut from, mut inferred) = (vec![], fresh, 0i64, i64::MAX, c["basis"] == "inferred");
    for id in c["targets"].as_array().into_iter().flatten().filter_map(num).map(|n| n as i64) {
        let row: Option<(String, i64, i64, String)> = tx
            .query_row(
                "SELECT evidence, support, valid_from, basis FROM kb_claims k WHERE id=?1 AND topic_id=?2 AND status='current' AND verdict IS NULL
                   AND NOT EXISTS (SELECT 1 FROM kb_claims o WHERE o.id = k.prev_id AND o.status='current' AND COALESCE(o.verdict,'') <> 'reject'
                                   AND (k.relation='contradict' OR (k.relation IN ('improve','supersede') AND o.verdict='adopt')))
                   AND NOT EXISTS (SELECT 1 FROM kb_claims x WHERE x.prev_id = k.id AND x.relation='contradict' AND x.status='current' AND x.verdict IS NULL)",
                params![id, topic],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((e, s, f, b)) = row.filter(|_| !ids.contains(&id)) else { continue };
        ids.push(id);
        ev.extend(serde_json::from_str::<Vec<Value>>(&e).unwrap_or_default());
        (support, from, inferred) = (support + s, from.min(f), inferred || b == "inferred");
    }
    if ids.len() < 2 || title.is_empty() {
        return Ok(0);
    }
    let mut seen = HashSet::new();
    ev.retain(|e| seen.insert(format!("{}/{}/{}/{}", e["platform"], e["kind"], e["id"], e["quote"])));
    ev.truncate(20);
    let t = now();
    tx.execute(
        "INSERT INTO kb_claims (topic_id, title, detail, basis, relation, prev_id, valid_from, evidence, support, last_support_at, run_id, created, updated)
         VALUES (?1,?2,?3,?4,'merge',?5,?6,?7,?8,?9,?10,?9,?9)",
        params![topic, cut(title, 300), short(c["detail"].as_str().unwrap_or("")), if inferred { "inferred" } else { "extracted" }, ids[0], from, json!(ev).to_string(), support, t, run],
    )?;
    let new_id = tx.last_insert_rowid();
    for id in &ids {
        tx.execute("UPDATE kb_claims SET status='superseded', superseded_by=?1, invalid_at=?2, ended_run=?3, updated=?2 WHERE id=?4", params![new_id, t, run, id])?;
    }
    Ok(ids.len())
}

/// 同一时间只跑一次编译：(编译 id, 停止标记)
static ACTIVE: Mutex<Option<(i64, Arc<AtomicBool>)>> = Mutex::new(None);

/// 开一次编译：范围 = 上次编译到的那一刻（第一次回看 14 天）到现在
/// 只编最近 7 天（攒多了的一种跑法）：起点挪到 t，更早的跳过不再编
pub fn skip_before(db: &Connection, t: i64) -> rusqlite::Result<()> {
    if config(db)["last_until"].as_i64().unwrap_or(0) < t {
        set_config(db, "last_until", json!(t))?;
    }
    Ok(())
}

/// 下一次编译只编到这一刻（攒多了分几天跑）；begin 用掉就清空
pub static UPTO: Mutex<Option<i64>> = Mutex::new(None);

/// 攒了多少没编：条数、总字数、从哪一刻起。只用来选怎么跑、估 token，直接在库里数这段时间新进来的；
/// 不像真编译那样把每条连评论拼成树（攒了 50 天、12 万条时要 8 秒，点「更新」干等）。
/// 口径同 fresh_units：有字的才算、单条最多算 2000 字、微信只数关注 / 参与的会话、邮件只数往来信、聊天和直播里更早发的不算；
/// 没有对应内容的资源不数、同一条存过几处不去重（真实库 118,098 对 118,117）。
/// 新进来超过 2 万条时只抽约 1 万条数、再乘回去，攒得再多也不会更慢。连着的 16 行一起抽（同一处存着，读盘的地方少到十六分之一）：
/// 14.8 万条全数要 1.8 秒，这样抽 0.08 秒，条数差 0.5% 以内、字数差 4% 以内，拿来估天数和 token 够了
pub fn backlog(db: &Connection) -> Result<(usize, usize, i64), String> {
    let t = now();
    let since = config(db)["last_until"].as_i64().filter(|x| *x > 0).unwrap_or(t - FIRST_BACK);
    let new = store::count(db, "SELECT COUNT(*) FROM entities WHERE first_seen >= ?1", [since]).map_err(ie)?;
    let every: i64 = if new > 20_000 { new / 10_000 } else { 1 };
    let (n, chars): (i64, i64) = db
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(MIN(n, 2000)), 0) FROM (
               SELECT LENGTH(COALESCE(data ->> '$.title', '')) + LENGTH(COALESCE(data ->> '$.content', data ->> '$.desc', '')) AS n
               FROM entities WHERE first_seen >= ?1 AND first_seen < ?2 AND (rowid / 16) % ?4 = 0
                 AND NOT (platform = 'wechat-local' AND kind IN ('chat', 'message') AND COALESCE(data ->> '$.chat_id', id) NOT IN (SELECT value FROM json_each(?3)))
                 AND NOT (platform = 'mail' AND COALESCE(data ->> '$.category', 'personal') <> 'personal')
                 AND NOT (kind IN ('message', 'live_comment', 'live_speech', 'live_member') AND COALESCE(CAST(data ->> '$.create_time' AS INTEGER), ?1) < ?1)
               UNION ALL SELECT LENGTH(title) FROM products WHERE first_seen >= ?1 AND first_seen < ?2 AND (rowid / 16) % ?4 = 0
             ) WHERE n > 0",
            params![since, t, json!(crate::follows::read_list(db)).to_string(), every],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(ie)?;
    Ok(((n * every) as usize, (chars * every) as usize, since))
}

pub fn begin(db: &Connection, model: &str) -> Result<(i64, Arc<AtomicBool>), String> {
    let mut a = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if a.is_some() {
        return Err("知识正在更新，请等待完成或先停止".into());
    }
    // 没有主题也能更新：这时只挑「其他值得看的」
    let t = now();
    let since = config(db)["last_until"].as_i64().filter(|x| *x > 0).unwrap_or(t - FIRST_BACK);
    // 攒多了分几天跑：这一次只编到 UPTO（下一次从这里接着）
    let until = UPTO.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|u| *u > since && *u < t).unwrap_or(t);
    db.execute("INSERT INTO kb_runs (since, until, model, created) VALUES (?1,?2,?3,?4)", params![since, until, model, t]).map_err(ie)?;
    let id = db.last_insert_rowid();
    let stop = Arc::new(AtomicBool::new(false));
    *a = Some((id, stop.clone()));
    Ok((id, stop))
}

/// 停止编译。你的 AI 在编的没有后台任务去看停止标记，直接收尾
pub fn stop(db: &Connection) {
    let Some(id) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(id, f)| {
        f.store(true, Ordering::Relaxed);
        *id
    }) else {
        return;
    };
    if agent_run(db, id).is_ok() {
        let _ = close(db, id, "stopped", None);
    }
}

/// 收尾一次编译并放开「同一时间只跑一次」
fn close(db: &Connection, run: i64, status: &str, error: Option<&str>) -> Result<(), String> {
    db.execute("UPDATE kb_runs SET status=?1, error=?2, finished=?3 WHERE id=?4", params![status, error, now(), run]).map_err(ie)?;
    let mut a = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if a.as_ref().is_some_and(|x| x.0 == run) {
        *a = None;
    }
    Ok(())
}

pub fn running() -> Option<i64> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.0)
}

/// 应用关掉时还在跑的编译：标成失败，不然永远显示「编译中」
pub fn recover(db: &Connection) -> rusqlite::Result<usize> {
    db.execute("UPDATE kb_runs SET status='failed', error='应用已关闭', finished=?1 WHERE status='running'", [now()])
}

fn progress(db: &Connection, run: i64, stage: &str, done: usize, total: usize) {
    let _ = db.execute("UPDATE kb_runs SET stage=?1, done=?2, total=?3 WHERE id=?4", params![stage, done as i64, total as i64, run]);
}

/// 归一批：停止了就不发；成功一批进度 +1
async fn classify_one(db: &Mutex<Connection>, cfg: &crate::llm::Cfg, sys: &str, part: &str, (run, total): (i64, usize), done: &AtomicUsize, stop: &AtomicBool) -> Result<Value, String> {
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.to_string());
    }
    let v = parse_json(&crate::llm::chat(cfg, &cfg.model_fast, sys, part).await?)?;
    tokio::task::block_in_place(|| progress(&db.lock().unwrap_or_else(|e| e.into_inner()), run, "classify", done.fetch_add(1, Ordering::Relaxed) + 1, total));
    Ok(v)
}

/// 编译一次：① 归类（快速模型，最多 3 批并发）② 按分类逐个编译（主模型，顺序跑，后一批看得到前一批的结果）③ 每批一个事务落库。
/// 停止或某个分类失败时，已完成的分类保留；全部顺利才把「编译到哪一刻」往前推
pub async fn compile(db: &Mutex<Connection>, run: i64, cfg: &crate::llm::Cfg, en: bool, stop: &AtomicBool) -> Result<Value, String> {
    use futures_util::StreamExt;
    // 拿全局库锁的几步都在 block_in_place 里：这个任务跑在异步线程上，等锁、查库不能占着它
    let lang = en as usize;
    let (since, until, topics) = tokio::task::block_in_place(|| -> Result<_, String> {
        let c = db.lock().unwrap_or_else(|e| e.into_inner());
        let (since, until): (i64, i64) = c.query_row("SELECT since, until FROM kb_runs WHERE id=?1", [run], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ie)?;
        Ok((since, until, topics(&c).map_err(ie)?))
    })?;
    // 只编这一期新进来的：老帖子重看一次不再编一遍。在只读连接上算
    let units = tokio::task::block_in_place(|| crate::store::read_outside(db, |c| fresh_units(c, since, until)))?;
    let docs = docs(&units);
    let parts = chunk(docs.iter().enumerate().map(|(n, d)| format!("[{}] {}", n + 1, d.head)), BATCH_CHARS);
    tokio::task::block_in_place(|| progress(&db.lock().unwrap_or_else(|e| e.into_inner()), run, "classify", 0, parts.len()));
    let sys = format!("{}\n\n## {}\n{}", CLASSIFY[lang].trim(), if en { "Categories" } else { "分类" }, directory(&topics));
    let done = AtomicUsize::new(0);
    // 先建好全部 future 再交给 buffered（同洞察：闭包里的 async 块在 tokio::spawn 下会撞上 Send 推断）
    let futs: Vec<_> = parts.iter().map(|p| classify_one(db, cfg, &sys, p, (run, parts.len()), &done, stop)).collect();
    let results: Vec<Result<Value, String>> = futures_util::stream::iter(futs).buffered(3).collect().await;
    // 归类：份编号是全局的（每批只是切开），按份汇总到分类
    let mut by_topic: Vec<Vec<usize>> = vec![vec![]; topics.len()];
    let mut other: Vec<(usize, String)> = vec![];
    // 归类那一步顺带列出的事物（不另开模型调用），编完进待你拍板
    let mut things: Vec<Value> = vec![];
    for r in results {
        let r = r?;
        things.extend(r["things"].as_array().into_iter().flatten().take(10).cloned());
        for (d, t) in parse_links(&r, docs.len(), topics.len()) {
            if !by_topic[t].contains(&d) {
                by_topic[t].push(d);
            }
        }
        other.extend(parse_other(&r, docs.len()));
    }
    // 归进了主题的不算「其他」
    other.retain(|(d, _)| !by_topic.iter().any(|ds| ds.contains(d)));
    let tid = |t: usize| topics[t]["id"].as_i64().unwrap_or(0);
    let mut linked = 0;
    tokio::task::block_in_place(|| -> Result<(), String> {
        let c = db.lock().unwrap_or_else(|e| e.into_inner());
        for (t, ds) in by_topic.iter_mut().enumerate() {
            // 人摘掉的不编进这个分类；人手动归进来、这期又出现的补进来
            let removed: HashSet<String> = store::rows(&c, "SELECT platform||'/'||kind||'/'||id AS k FROM kb_links WHERE topic_id=?1 AND removed=1", [tid(t)]).map_err(ie)?
                .into_iter().filter_map(|r| r.get("k").and_then(Value::as_str).map(String::from)).collect();
            let human: HashSet<String> = store::rows(&c, "SELECT platform||'/'||kind||'/'||id AS k FROM kb_links WHERE topic_id=?1 AND removed=0 AND by='human'", [tid(t)]).map_err(ie)?
                .into_iter().filter_map(|r| r.get("k").and_then(Value::as_str).map(String::from)).collect();
            let key = |d: &Doc| d.content.map(|i| { let r = &units[i]["ref"]; format!("{}/{}/{}", r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or("")) });
            ds.retain(|&d| key(&docs[d]).is_none_or(|k| !removed.contains(&k)));
            for (d, doc) in docs.iter().enumerate() {
                if key(doc).is_some_and(|k| human.contains(&k)) && !ds.contains(&d) {
                    ds.push(d);
                }
            }
            for &d in ds.iter() {
                if let Some(i) = docs[d].content {
                    linked += ai_link(&c, tid(t), &units[i]["ref"]).map_err(ie)?;
                }
            }
        }
        // 「其他」记这一份的第一条：帖子是它本身，群聊段是段里第一条消息（回原文能落到那一句）
        for (d, why) in &other {
            if let Some(&u) = docs[*d].units.first() {
                other_link(&c, &units[u]["ref"], why).map_err(ie)?;
            }
        }
        c.execute("UPDATE kb_runs SET docs=?1, linked=?2 WHERE id=?3", params![docs.len() as i64, linked as i64, run]).map_err(ie)?;
        if !things.is_empty() {
            if let Err(e) = crate::things::suggest(&c, &things, "ai") {
                crate::elog!("[nuttle] 事物建议没存下：{e}");
            }
        }
        Ok(())
    })?;
    // 编译：按分类顺序跑
    let todo: Vec<usize> = (0..topics.len()).filter(|&t| !by_topic[t].is_empty()).collect();
    let (mut fresh, mut changed, mut dropped, mut errors, mut stopped) = (0, 0, 0, vec![], false);
    for (k, &t) in todo.iter().enumerate() {
        tokio::task::block_in_place(|| progress(&db.lock().unwrap_or_else(|e| e.into_inner()), run, "compile", k, todo.len()));
        let us: Vec<&Value> = by_topic[t].iter().flat_map(|&d| docs[d].units.iter().map(|&i| &units[i])).collect();
        let head = format!("## {}\n{}：{}", if en { "Category" } else { "分类" }, topics[t]["name"].as_str().unwrap_or(""), topics[t]["need"].as_str().unwrap_or(""));
        let src = if en { "## Source text this period" } else { "## 这一期的原文" };
        for part in chunk(us.iter().enumerate().map(|(n, u)| line(n + 1, u, en)), BATCH_CHARS) {
            if stop.load(Ordering::Relaxed) {
                stopped = true;
                break;
            }
            let ctx = tokio::task::block_in_place(|| claims_context(&db.lock().unwrap_or_else(|e| e.into_inner()), tid(t), en)).map_err(ie)?;
            let sys = format!("{}\n\n{head}\n\n## {}\n{ctx}", COMPILE[lang].trim(), if en { "Solutions on the page" } else { "页上已有的方案" });
            let out = match crate::llm::chat(cfg, &cfg.model, &sys, &format!("{src}\n{part}")).await.and_then(|r| parse_json(&r)) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(format!("{}：{e}", topics[t]["name"].as_str().unwrap_or("")));
                    break;
                }
            };
            let (a, b, c) = tokio::task::block_in_place(|| apply(&db.lock().unwrap_or_else(|e| e.into_inner()), tid(t), run, &out, &us)).map_err(ie)?;
            (fresh, changed, dropped) = (fresh + a, changed + b, dropped + c);
        }
        if stopped {
            break;
        }
    }
    let status = if stopped { "stopped" } else if !errors.is_empty() && errors.len() == todo.len() { "failed" } else { "done" };
    tokio::task::block_in_place(|| -> Result<(), String> {
    let c = db.lock().unwrap_or_else(|e| e.into_inner());
    c.execute(
        "UPDATE kb_runs SET status=?1, stage='compile', done=?2, total=?3, claims_new=?4, claims_changed=?5, dropped=?6, error=?7, finished=?8 WHERE id=?9",
        params![status, todo.len() as i64, todo.len() as i64, fresh as i64, changed as i64, dropped as i64, (!errors.is_empty()).then(|| cut(&errors.join("；"), 1000)), now(), run],
    )
    .map_err(ie)?;
    // 部分主题失败也推进：原来只要有一个失败就不推进，下一期整窗重编所有主题——成功过的再收一遍同样的原文（可能重复方案），
    // 窗口越拖越大、花费逐期上涨。代价：失败的那个主题这一期缺更新，原因记在这次的 error 里、界面看得到
    if status == "done" {
        set_config(&c, "last_until", json!(until)).map_err(ie)?;
    }
    Ok(())
    })?;
    Ok(json!({ "status": status, "docs": docs.len(), "linked": linked, "other": other.len(), "claims_new": fresh, "claims_changed": changed, "dropped": dropped, "errors": errors }))
}

/// 后台跑一次编译（洞察的 spawn_builtin 同款）
pub fn spawn(app: &Shared, cfg: crate::llm::Cfg, en: bool, origin: &'static str) -> Result<i64, String> {
    let (run, stop) = begin(&app.db(), &cfg.model)?;
    let a = app.clone();
    tokio::spawn(async move {
        let sum = |v: &Value| format!("读了 {} 篇，新增 {} 条、改了 {} 条方案", v["docs"], v["claims_new"], v["claims_changed"]);
        let r = crate::tasks::track(&a, "kb", origin, "compile", "更新知识", compile(&a.db, run, &cfg, en, &stop), sum).await;
        if let Err(e) = &r {
            crate::elog!("[nuttle] 知识编译 {run} 没完成：{e}");
            let db = a.db();
            let _ = db.execute("UPDATE kb_runs SET status=?1, error=?2, finished=?3 WHERE id=?4 AND status='running'",
                params![if e == STOPPED { "stopped" } else { "failed" }, cut(e, 1000), now(), run]);
        }
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    });
    Ok(run)
}

/// 只合并一个主题（「同一主题重跑一次」）：不读新原文，把这一页的方案交给模型，按同一份任务书只做合并；
/// 记一次更新（stage = merge，since = until），不推进「更新到哪一刻」
pub async fn consolidate(db: &Mutex<Connection>, run: i64, topic: i64, cfg: &crate::llm::Cfg, en: bool) -> Result<Value, String> {
    let sys = tokio::task::block_in_place(|| -> Result<String, String> {
        let c = db.lock().unwrap_or_else(|e| e.into_inner());
        let (name, need): (String, String) = c.query_row("SELECT name, need FROM kb_topics WHERE id=?1", [topic], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ie)?;
        let ctx = claims_context(&c, topic, en).map_err(ie)?;
        Ok(format!("{}\n\n## {}\n{name}：{need}\n\n## {}\n{ctx}", COMPILE[en as usize].trim(), if en { "Category" } else { "分类" }, if en { "Solutions on the page" } else { "页上已有的方案" }))
    })?;
    let user = if en {
        "## Source text this period\n(None this time: only merge the current solutions on the page that say the same thing (merge); write no other op; rewrite summary for the merged page.)"
    } else {
        "## 这一期的原文\n（这一次没有新原文：只把页上说同一件事的当前方案并成一条（merge），不要写别的 op；summary 按合并后的整页重写。）"
    };
    let out = crate::llm::chat(cfg, &cfg.model, &sys, user).await.and_then(|r| parse_json(&r));
    tokio::task::block_in_place(|| {
        let c = db.lock().unwrap_or_else(|e| e.into_inner());
        let out = match out {
            Ok(v) => v,
            Err(e) => {
                close(&c, run, "failed", Some(&cut(&e, 1000)))?;
                return Err(e);
            }
        };
        let (a, b, d) = apply(&c, topic, run, &out, &[]).map_err(ie)?;
        c.execute("UPDATE kb_runs SET done=1, total=1, claims_new=?1, claims_changed=?2, dropped=?3 WHERE id=?4", params![a as i64, b as i64, d as i64, run]).map_err(ie)?;
        close(&c, run, "done", None)?;
        Ok(json!({ "folded": b, "dropped": d }))
    })
}

/// 后台合并一个主题（同 spawn）：和知识更新同一时间只跑一个；不到两条当前方案就不用并
pub fn spawn_consolidate(app: &Shared, topic: i64, cfg: crate::llm::Cfg, en: bool) -> Result<i64, String> {
    let n = store::count(&app.db(), "SELECT COUNT(*) FROM kb_claims WHERE topic_id=?1 AND status='current'", [topic]).map_err(ie)?;
    if n < 2 {
        return Err("该主题不足两条方案，无需合并".into());
    }
    let (run, _) = begin(&app.db(), &cfg.model)?;
    app.db().execute("UPDATE kb_runs SET since=until, stage='merge', total=1 WHERE id=?1", [run]).map_err(ie)?;
    let a = app.clone();
    tokio::spawn(async move {
        let r = crate::tasks::track(&a, "kb", "ui", &format!("merge:{topic}"), "合并一个主题的方案", consolidate(&a.db, run, topic, &cfg, en), |v| format!("合并了 {} 条", v["folded"])).await;
        if let Err(e) = r {
            crate::elog!("[nuttle] 合并主题 {topic} 没完成：{e}");
        }
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    });
    Ok(run)
}

// ── 你的 AI 经 MCP 编译：没配模型也能用知识页。开一次编译 → 一页页读 → 按分类交回，落库规则与用模型编译同一套 ──

/// 你的 AI 在编、还没交回的那次编译：返回 (since, until)
fn agent_run(db: &Connection, run: i64) -> Result<(i64, i64), String> {
    let (since, until, status, model): (i64, i64, String, String) = db
        .query_row("SELECT since, until, status, model FROM kb_runs WHERE id=?1", [run], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| format!("没有编译 {run}"))?;
    if !model.starts_with("agent") {
        return Err(format!("编译 {run} 是用户的模型在跑，不归你"));
    }
    if status != "running" {
        return Err(format!("编译 {run} 已经结束（{status}），重新调 start_knowledge_compile"));
    }
    Ok((since, until))
}

/// 你的 AI 分页读同一期时各页共用一份条目（原来每读一页都把这一期现算一遍）；库变了就重算，编号照旧一一对应
fn units_cached(db: &Connection, since: i64, until: i64) -> Result<std::sync::Arc<Vec<Value>>, String> {
    static C: Mutex<Option<((i64, i64), String, std::sync::Arc<Vec<Value>>)>> = Mutex::new(None);
    let ver = store::data_cursor(db);
    if let Some((k, v, u)) = C.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        if *k == (since, until) && *v == ver {
            return Ok(u.clone());
        }
    }
    let u = std::sync::Arc::new(units_of(db, since, until)?);
    *C.lock().unwrap_or_else(|p| p.into_inner()) = Some(((since, until), ver, u.clone()));
    Ok(u)
}

/// 这一期的条目：只算新进来的，去掉没内容的群消息；编号（下标 + 1）在读和交之间一一对应
fn units_of(db: &Connection, since: i64, until: i64) -> Result<Vec<Value>, String> {
    Ok(fresh_units(db, since, until)?.into_iter().filter(|u| !(u["ref"]["kind"] == "message" && noise(text_of(u)))).collect())
}

/// 这一期（since..until）新进来的条目。同一秒里接连编两次时 until 不晚于 since：是没有新内容，不是参数错
/// （接口变快后单测常在同一秒里跑完，原来报「since / until 是秒级时间戳，结束要晚于开始」）
fn fresh_units(db: &Connection, since: i64, until: i64) -> Result<Vec<Value>, String> {
    if until <= since {
        return Ok(vec![]);
    }
    let scope = crate::insights::parse_scope(&json!({ "since": since, "until": until, "fresh": true }))?;
    let units = crate::insights::resolve(db, &scope).map_err(ie)?;
    Ok(skip_ignored(units, &crate::follows::read_list(db)))
}

/// 微信会话只编参与 / 关注的（`keep` = 关注名单 ∪ 参与）；不处理的会话连同它的消息整段去掉
fn skip_ignored(units: Vec<Value>, keep: &[String]) -> Vec<Value> {
    let mut skip = false;
    units
        .into_iter()
        .filter(|u| {
            if u["type"] == "content" {
                skip = u["ref"]["platform"] == crate::work::PLATFORM && u["ref"]["kind"] == "chat" && !keep.iter().any(|k| u["ref"]["id"] == k.as_str());
            }
            !skip
        })
        .collect()
}

/// 开一次由你的 AI 来做的编译：分类、页上已有的方案、做法说明、条数。上一次没交回的你的 AI 的编译先作废
/// 条目在只读连接上算，写库时才拿全局库锁（一期的内容要全解析一遍，原来拿着锁）
pub fn agent_start(db: &Mutex<Connection>, who: &str, en: bool) -> Result<Value, String> {
    let lock = || db.lock().unwrap_or_else(|e| e.into_inner());
    let (run, since, until) = {
        let c = lock();
        if let Some(id) = running().filter(|id| agent_run(&c, *id).is_ok()) {
            close(&c, id, "stopped", Some("重新开始了一次"))?;
        }
        let (run, _) = begin(&c, who)?;
        let (since, until): (i64, i64) = c.query_row("SELECT since, until FROM kb_runs WHERE id=?1", [run], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ie)?;
        (run, since, until)
    };
    let units = store::read_outside(db, |c| units_cached(c, since, until));
    let c = lock();
    let db = &*c;
    let units = match units {
        Ok(u) => u,
        Err(e) => {
            close(db, run, "failed", Some(&e))?;
            return Err(e);
        }
    };
    if units.is_empty() {
        close(db, run, "done", None)?;
        set_config(db, "last_until", json!(until)).map_err(ie)?;
        return Ok(json!({ "run_id": Value::Null, "message": if en { "Nothing new since the last update" } else { "上次更新之后没有新内容" } }));
    }
    progress(db, run, "agent", 0, units.len());
    let mut cats = vec![];
    for t in topics(db).map_err(ie)? {
        let id = t["id"].as_i64().unwrap_or(0);
        cats.push(json!({ "id": id, "name": t["name"], "need": t["need"], "keywords": t["keywords"], "solutions": claims_context(db, id, en).map_err(ie)? }));
    }
    Ok(json!({ "run_id": run, "since": since, "until": until, "total": units.len(), "size": crate::insights::PAGE_MAX, "categories": cats,
               "instructions": format!("{}\n\n{}", AGENT[en as usize].trim(), COMPILE[en as usize].trim()) }))
}

/// 读一页：每行开头是编号 [n]
pub fn agent_data(db: &Mutex<Connection>, run: i64, page: usize, en: bool) -> Result<Value, String> {
    let lock = || db.lock().unwrap_or_else(|e| e.into_inner());
    let (since, until) = agent_run(&lock(), run)?;
    let units = store::read_outside(db, |c| units_cached(c, since, until))?;
    let (page, size) = (page.max(1), crate::insights::PAGE_MAX);
    let lines: Vec<String> = units.iter().enumerate().skip((page - 1) * size).take(size).map(|(i, u)| line(i + 1, u, en)).collect();
    progress(&lock(), run, "agent", (page * size).min(units.len()), units.len());
    Ok(json!({ "page": page, "size": size, "total": units.len(), "lines": lines }))
}

/// 交回：每个分类 {id, items: [归进来的内容编号], changes, summary}。原话逐条核对、取代 / 提升照常改旧方案，与用模型编译同一个落库函数。
/// other：不属于任何分类、但值得看的 [{n, why}]
pub fn agent_submit(db: &Mutex<Connection>, run: i64, cats: &[Value], other: &Value) -> Result<Value, String> {
    let lock = || db.lock().unwrap_or_else(|e| e.into_inner());
    let (since, until) = agent_run(&lock(), run)?;
    let units = store::read_outside(db, |c| units_cached(c, since, until))?;
    let c = lock();
    let db = &*c;
    let refs: Vec<&Value> = units.iter().collect();
    let known: HashSet<i64> = topics(db).map_err(ie)?.iter().filter_map(|t| t["id"].as_i64()).collect();
    let num = |x: &Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok())).map(|n| n as usize);
    let (mut linked, mut fresh, mut changed, mut dropped, mut unknown) = (0, 0, 0, 0, vec![]);
    for c in cats {
        let Some(tid) = c["id"].as_i64().filter(|t| known.contains(t)) else {
            unknown.push(c["id"].clone());
            continue;
        };
        // 内容（帖子、文章、视频）挂到分类上，群消息挂它所在的会话（同用模型编译）；评论只作方案的原话
        for n in c["items"].as_array().into_iter().flatten().filter_map(num) {
            let Some(k) = n.checked_sub(1).filter(|&k| k < units.len()) else { continue };
            let own = if units[k]["ref"]["kind"] == "message" { (0..k).rev().find(|&j| units[j]["type"] == "content") } else { Some(k).filter(|&k| units[k]["type"] == "content") };
            if let Some(j) = own {
                linked += ai_link(db, tid, &units[j]["ref"]).map_err(ie)?;
            }
        }
        let (a, b, d) = apply(db, tid, run, &json!({ "changes": c["changes"], "summary": c["summary"] }), &refs).map_err(ie)?;
        (fresh, changed, dropped) = (fresh + a, changed + b, dropped + d);
    }
    // 你的 AI 一次交全部，不按批：「其他」最多 20 条
    let mut others = 0;
    for o in other.as_array().into_iter().flatten().take(20) {
        let Some(k) = num(&o["n"]).and_then(|n| n.checked_sub(1)).filter(|&k| k < units.len()) else { continue };
        others += other_link(db, &units[k]["ref"], &cut(o["why"].as_str().unwrap_or("").trim(), 60)).map_err(ie)?;
    }
    db.execute(
        "UPDATE kb_runs SET stage='compile', done=total, docs=?1, linked=?2, claims_new=?3, claims_changed=?4, dropped=?5 WHERE id=?6",
        params![units.len() as i64, linked as i64, fresh as i64, changed as i64, dropped as i64, run],
    )
    .map_err(ie)?;
    close(db, run, "done", None)?;
    set_config(db, "last_until", json!(until)).map_err(ie)?;
    Ok(json!({ "linked": linked, "other": others, "claims_new": fresh, "claims_changed": changed, "dropped": dropped, "unknown_categories": unknown }))
}

/// 让模型看最近 30 天的内容标题和群聊，建议 5~8 个分类（不落库）
pub async fn suggest(db: &Mutex<Connection>, cfg: &crate::llm::Cfg, en: bool) -> Result<Value, String> {
    // 只读连接上取：要按 json_extract 扫全部消息再随机挑，原来拿着全局库锁
    let (lines, have) = tokio::task::block_in_place(|| store::read_outside(db, |c| -> Result<(Vec<String>, Vec<String>), String> {
        let since = now() - 30 * 86400;
        let mut lines: Vec<String> = store::rows(
            &c,
            "SELECT COALESCE(json_extract(data,'$.title'), json_extract(data,'$.content'), '') AS t FROM entities
             WHERE last_seen >= ?1 AND kind NOT IN ('comment','message','chat') ORDER BY last_seen DESC LIMIT 400",
            [since],
        )
        .map_err(ie)?
        .into_iter()
        .filter_map(|r| r.get("t").and_then(Value::as_str).map(|t| cut(&t.replace(['\n', '\r'], " "), 80)))
        .filter(|t| t.chars().count() >= 6)
        .collect();
        lines.extend(
            store::rows(&c, "SELECT json_extract(data,'$.content') AS t FROM entities WHERE kind='message' AND CAST(json_extract(data,'$.create_time') AS INTEGER) >= ?1 ORDER BY RANDOM() LIMIT 400", [since])
                .map_err(ie)?
                .into_iter()
                .filter_map(|r| r.get("t").and_then(Value::as_str).map(|t| cut(&t.replace(['\n', '\r'], " "), 80)))
                .filter(|t| !noise(t) && t.chars().count() >= 10),
        );
        Ok((lines, topics(c).map_err(ie)?.iter().filter_map(|t| t["name"].as_str().map(String::from)).collect::<Vec<_>>()))
    }))?;
    if lines.len() < 20 {
        return Err("最近 30 天的内容过少，请积累更多内容后重试".into());
    }
    let sys = format!("{}\n\n{}{}", SUGGEST[en as usize].trim(), if en { "Existing categories: " } else { "已有的分类：" }, if have.is_empty() { "—".into() } else { have.join("、") });
    let v = parse_json(&crate::llm::chat(cfg, &cfg.model, &sys, &cut(&lines.join("\n"), 30_000)).await?)?;
    let list: Vec<Value> = v["topics"].as_array().into_iter().flatten().filter_map(|t| {
        let name = cut(t["name"].as_str()?.trim(), 20);
        (!name.is_empty() && !have.contains(&name)).then(|| json!({ "name": name, "need": cut(t["need"].as_str().unwrap_or("").trim(), 200), "keywords": strs(&t["keywords"]).into_iter().take(5).collect::<Vec<_>>() }))
    }).take(8).collect();
    Ok(json!(list))
}

// ── 反复出现的（月度回顾；进每月简报）──

/// 链接去掉追踪参数：utm_*、spm、from、share_*、scene… 和片段
fn norm_title(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 反复出现的：同一个链接或同一个标题，在不同的群 / 平台出现了几次（不用 AI）
pub(crate) fn repeated(db: &Connection, start: i64, end: i64) -> rusqlite::Result<Vec<Value>> {
    // key → (显示的标题, 引用, 出处)
    let mut m: HashMap<String, (String, Vec<Value>, HashSet<String>)> = HashMap::new();
    let mut st = db.prepare("SELECT platform, kind, id, data FROM entities WHERE first_seen >= ?1 AND first_seen < ?2 AND kind <> 'comment'")?;
    let rows = st.query_map([start, end], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
    for (p, k, i, data) in rows.flatten() {
        let Ok(d) = serde_json::from_str::<Value>(&data) else { continue };
        let r = json!({ "platform": p, "kind": k, "id": i });
        let mut keys = vec![];
        let (title, source) = if k == "message" {
            // 本机微信分享的链接、文件、合并转发：正文就是标题。视频号分享的正文是微信的占位话，不算。
            // 导入的聊天记录、飞书消息没有消息类型：正文里的链接按链接算，30 字以上的整段话（转发的通知、文章摘要）按原文算；短的闲聊不算
            let t = d["content"].as_str().unwrap_or("");
            if noise(t) {
                continue;
            }
            let typed = ["链接", "分享", "文件", "合并转发", "群公告", "笔记"].iter().any(|k| d["type"] == *k);
            if !typed && d["type"].is_string() {
                continue;
            }
            for u in t.split(|c: char| c.is_whitespace() || "，。、（）()<>「」\"'".contains(c)).filter(|w| w.starts_with("http://") || w.starts_with("https://")) {
                keys.extend(crate::links::url_key(u).map(|k| format!("u:{k}")));
            }
            if !typed && keys.is_empty() && t.chars().count() < 30 {
                continue;
            }
            (t.to_string(), format!("{p}/{}", d["chat_id"].as_str().unwrap_or("")))
        } else {
            for f in ["url", "link", "share_url", "source_url"] {
                if let Some(u) = d[f].as_str().filter(|u| u.starts_with("http")) {
                    keys.extend(crate::links::url_key(u).map(|k| format!("u:{k}")));
                }
            }
            (crate::insights::s(&d, &["title"]), p.clone())
        };
        if title.chars().count() >= 8 {
            keys.push(format!("t:{}", norm_title(&title)));
        }
        for key in keys {
            let e = m.entry(key).or_insert_with(|| (cut(&title, 120), vec![], HashSet::new()));
            if !e.1.contains(&r) {
                e.1.push(r.clone());
            }
            e.2.insert(source.clone());
        }
    }
    // 同一组内容可能按链接、按标题各成一组（文章有链接和标题，群里转发的只有标题、导入的聊天只贴了链接）：有共同的一条就并成一组
    let mut groups: Vec<(String, Vec<Value>, HashSet<String>)> = m.into_values().filter(|g| g.1.len() >= 2).collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.1.len()));
    let mut merged: Vec<(String, Vec<Value>, HashSet<String>)> = vec![];
    for g in groups {
        match merged.iter_mut().find(|x| g.1.iter().any(|r| x.1.contains(r))) {
            Some(x) => {
                for r in g.1 {
                    if !x.1.contains(&r) {
                        x.1.push(r);
                    }
                }
                x.2.extend(g.2);
            }
            None => merged.push(g),
        }
    }
    let mut out: Vec<Value> = merged
        .into_iter()
        .filter(|(t, _, src)| src.len() >= 2 && !t.is_empty())
        .map(|(t, refs, src)| json!({ "title": t, "n": refs.len(), "sources": src.len(), "ref": refs[0] }))
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse((x["n"].as_i64().unwrap_or(0), x["sources"].as_i64().unwrap_or(0))));
    out.truncate(20);
    Ok(out)
}

/// MCP：给 Agent 读的知识（分类、现状、当前方案与依据；可只看一个分类）
pub fn for_agent(db: &Connection, topic: Option<&str>) -> Result<Value, String> {
    let mut out = vec![];
    for t in topics(db).map_err(ie)? {
        if topic.is_some_and(|n| t["name"].as_str() != Some(n)) {
            continue;
        }
        let claims: Vec<Value> = claims_of(db, t["id"].as_i64().unwrap_or(0))
            .map_err(ie)?
            .into_iter()
            .filter(|c| c["verdict"] != "reject")
            .map(|c| json!({ "title": c["title"], "detail": c["detail"], "status": c["status"], "relation": c["relation"], "basis": c["basis"],
                             "since": c["valid_from"], "until": c["invalid_at"], "support": c["support"], "adopted": c["verdict"] == "adopt",
                             "evidence": c["evidence"].as_array().map(|e| e.iter().take(3).map(|x| json!({ "ref": format!("nuttle:{}/{}/{}", x["platform"].as_str().unwrap_or(""), x["kind"].as_str().unwrap_or(""), x["id"].as_str().unwrap_or("")), "quote": x["quote"] })).collect::<Vec<_>>()) }))
            .collect();
        out.push(json!({ "name": t["name"], "need": t["need"], "summary": t["summary"], "claims": claims }));
    }
    if topic.is_some() && out.is_empty() {
        return Err("没有该主题".into());
    }
    Ok(json!(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_material_summary_is_atomic_and_legacy_edits_preserve_it() {
        let (_dir, app)=app("manual-material");let db=app.db();
        let id=save_topic(&db,&json!({"name":"项目资料","summary":"正文与引用\n第二行"})).unwrap();
        let summary=||db.query_row("SELECT summary FROM kb_topics WHERE id=?1",[id],|r|r.get::<_,String>(0)).unwrap();
        assert_eq!(summary(),"正文与引用\n第二行");
        save_topic(&db,&json!({"id":id,"name":"更名资料"})).unwrap();assert_eq!(summary(),"正文与引用\n第二行");
        for body in [json!({"bad":true}),json!("字".repeat(2001))] {
            assert!(save_topic(&db,&json!({"id":id,"name":"不得保存","summary":body})).is_err());
            assert_eq!(db.query_row("SELECT name FROM kb_topics WHERE id=?1",[id],|r|r.get::<_,String>(0)).unwrap(),"更名资料");
        }
        save_topic(&db,&json!({"id":id,"name":"更名资料","summary":""})).unwrap();assert_eq!(summary(),"");
    }

    fn app(tag: &str) -> (store::TempDir, Shared) {
        let dir = std::env::temp_dir().join(format!("nuttle-kb-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (store::TempDir(dir.clone()), Arc::new(store::open(dir).unwrap()))
    }

    fn post(db: &Connection, id: &str, title: &str, t: i64) {
        db.execute(
            "INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES ('reddit','post',?1,'t',?2,'reddit/post',?3,?3)",
            params![id, json!({ "id": id, "title": title, "create_time": t }).to_string(), t],
        )
        .unwrap();
    }

    #[test]
    fn topics_links_and_verdicts() {
        let (_rm, a) = app("t");
        let db = a.db();
        assert_eq!(save_topic(&db, &json!({ "name": "" })).unwrap_err(), "主题名要 1~20 个字");
        let id = save_topic(&db, &json!({ "name": "本地大模型部署", "need": "一张 24G 显卡上跑得动", "keywords": ["Qwen", "Qwen", " 4090 "] })).unwrap();
        assert_eq!(save_topic(&db, &json!({ "name": "本地大模型部署" })).unwrap_err(), "已有同名主题");
        assert_eq!(topics(&db).unwrap()[0]["keywords"], json!(["Qwen", "4090"]), "线索词去重、去空白");
        post(&db, "p1", "Qwen 3.6 27B 实测", now());
        let r = json!({ "platform": "reddit", "kind": "post", "id": "p1" });
        assert_eq!(ai_link(&db, id, &r).unwrap(), 1);
        link(&db, id, "reddit", "post", "p1", false).unwrap();
        assert_eq!(ai_link(&db, id, &r).unwrap(), 0, "人摘掉的，AI 不再挂回来");
        assert!(links_of(&db, "reddit", "post", "p1").unwrap().is_empty());
        link(&db, id, "reddit", "post", "p1", true).unwrap();
        assert_eq!(links_of(&db, "reddit", "post", "p1").unwrap()[0]["by"], "human");
        assert!(link(&db, id, "reddit", "post", "nope", true).is_err());
        assert_eq!(topic_page(&db, id).unwrap()["items"][0]["title"], "Qwen 3.6 27B 实测");
        delete_topic(&db, id).unwrap();
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM kb_links", []).unwrap(), 0);
    }

    /// 五种关系的落库规则：取代 / 提升让旧的变历史，补充 / 矛盾并存，印证只加证据；原话对不上的丢弃
    #[test]
    fn apply_relations() {
        let (_rm, a) = app("a");
        let db = a.db();
        let tid = save_topic(&db, &json!({ "name": "本地大模型部署" })).unwrap();
        post(&db, "p1", "Qwen 3.6 27B 在 4090 上 35 tok/s", 100);
        post(&db, "p2", "Qwen 3.8 27B 同卡快了三成", 200);
        post(&db, "p3", "3.8 长文本不如 3.6", 300);
        let u = |id: &str, t: i64| json!({ "ref": { "platform": "reddit", "kind": "post", "id": id }, "time": t, "type": "content" });
        let (u1, u2, u3) = (u("p1", 100), u("p2", 200), u("p3", 300));
        let units = vec![&u1, &u2, &u3];
        let out = json!({ "changes": [
            { "op": "new", "title": "Qwen 3.6 27B，4090 约 35 tok/s", "quotes": [{ "n": 1, "quote": "35 tok/s" }] },
            { "op": "new", "title": "编造的", "quotes": [{ "n": 2, "quote": "原文里没有这句" }] },
        ], "summary": "现在用 3.6" });
        assert_eq!(apply(&db, tid, 1, &out, &units).unwrap(), (1, 0, 1), "原话对不上的整条丢弃");
        let c1: i64 = db.query_row("SELECT id FROM kb_claims", [], |r| r.get(0)).unwrap();
        assert_eq!(db.query_row("SELECT valid_from FROM kb_claims WHERE id=?1", [c1], |r| r.get::<_, i64>(0)).unwrap(), 100, "生效时间取原文时间");
        let out = json!({ "changes": [
            { "op": "improve", "target": c1, "title": "Qwen 3.8 27B，同卡快三成", "basis": "extracted", "quotes": [{ "n": 2, "quote": "同卡快了三成" }] },
            { "op": "support", "target": c1, "quotes": [{ "n": 2, "quote": "Qwen 3.8 27B" }] },
        ] });
        assert_eq!(apply(&db, tid, 2, &out, &units).unwrap(), (1, 2, 0));
        let st = |id: i64| db.query_row("SELECT status, superseded_by, ended_run, support FROM kb_claims WHERE id=?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, i64>(3)?))).unwrap();
        let c2 = c1 + 1;
        assert_eq!(st(c1), ("superseded".into(), Some(c2), Some(2), 2), "被提升的旧方案变历史，印证照样记");
        let out = json!({ "changes": [{ "op": "contradict", "target": "#2", "title": "长文本 3.8 不如 3.6", "basis": "inferred", "quotes": [{ "n": 3, "quote": "长文本不如" }] }] });
        apply(&db, tid, 3, &out, &units).unwrap();
        assert_eq!(st(c2).0, "current", "矛盾的两条并存");
        let claims = claims_of(&db, tid).unwrap();
        assert_eq!((claims[0]["relation"].as_str(), claims[0]["prev_id"].as_i64(), claims[0]["basis"].as_str()), (Some("contradict"), Some(c2), Some("inferred")));
        assert_eq!(claims.last().unwrap()["status"], "superseded", "历史排在后面");
        set_verdict(&db, c2, Some("reject")).unwrap();
        assert!(claims_context(&db, tid, false).unwrap().contains(&format!("#{c2} [已驳回]")), "驳回的告诉模型别再原样提");
        // 人采纳过的方案，模型说「取代」也不自动变成历史
        let c3 = c2 + 1;
        set_verdict(&db, c3, Some("adopt")).unwrap();
        assert!(claims_context(&db, tid, false).unwrap().contains(&format!("#{c3} [当前 · 已采纳]")));
        let out = json!({ "changes": [{ "op": "supersede", "target": c3, "title": "3.6 长文本也够了", "quotes": [{ "n": 1, "quote": "35 tok/s" }] }] });
        assert_eq!(apply(&db, tid, 4, &out, &units).unwrap(), (1, 0, 0), "新方案照记，旧的不算改动");
        assert_eq!(st(c3).0, "current", "采纳过的还是当前，等人决定");
        assert_eq!(topics(&db).unwrap()[0]["summary"], "现在用 3.6");
    }

    #[test]
    fn docs_split_posts_and_chat_windows() {
        let m = |t: &str| json!({ "type": "comment", "ref": { "kind": "message" }, "text": t, "author": "张三", "parent": "群" });
        let mut units = vec![json!({ "type": "content", "ref": { "platform": "reddit", "kind": "post" }, "text": "帖子" }), json!({ "type": "comment", "ref": { "kind": "comment" }, "text": "评论" })];
        units.push(json!({ "type": "content", "ref": { "platform": "wechat-local", "kind": "chat" }, "title": "群", "text": "群" }));
        units.extend([m("收到"), m("[图片]"), m(&"长".repeat(1000)), m(&"段".repeat(1000))]);
        let d = docs(&units);
        assert_eq!(d.len(), 3, "帖子一份；群聊 2000 字切成两段，没内容的消息去掉");
        assert_eq!((d[0].units.clone(), d[0].content), (vec![0, 1], Some(0)));
        assert_eq!((d[1].units.clone(), d[1].content), (vec![5], Some(2)), "群聊段挂它所在的会话");
        assert!(d[1].head.starts_with("群聊《群》"));
        assert_eq!(parse_links(&json!({ "links": [{ "n": 1, "t": [1, 9] }, { "n": "3", "t": ["1"] }, { "n": 99, "t": [1] }] }), 3, 1), vec![(0, 0), (2, 0)], "越界编号丢掉");
    }

    #[test]
    fn repeated_links() {
        assert_eq!(crate::links::canon_url("https://Mp.Weixin.qq.com/s/abc?utm_source=x&id=1&scene=2#frag"), "https://mp.weixin.qq.com/s/abc?id=1");
        let (_rm, a) = app("r");
        let db = a.db();
        let (start, end) = (1_788_000_000, 1_788_000_000 + 30 * 86400);
        let ins = |p: &str, k: &str, id: &str, d: Value| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?5)", params![p, k, id, d.to_string(), start + 3600]).unwrap();
        };
        ins("weixin-mp", "article", "a1", json!({ "title": "Qwen 3.8 发布：本地部署更快了", "url": "https://mp.weixin.qq.com/s/x?utm_source=a" }));
        ins("wechat-local", "message", "g1:1", json!({ "chat_id": "g1", "type": "链接", "content": "Qwen 3.8 发布：本地部署更快了", "create_time": start + 60 }));
        ins("wechat-local", "message", "g2:1", json!({ "chat_id": "g2", "type": "链接", "content": "Qwen 3.8 发布：本地部署更快了", "create_time": start + 60 }));
        ins("wechat-local", "message", "g2:2", json!({ "chat_id": "g2", "type": "文本", "content": "Qwen 3.8 发布：本地部署更快了", "create_time": start + 60 }));
        for (i, g) in [(3, "g1"), (4, "g2")] {
            ins("wechat-local", "message", &format!("{g}:{i}"), json!({ "chat_id": g, "type": "视频号", "content": "当前微信版本不支持展示该内容，请升级至最新版本。", "create_time": start + 60 }));
        }
        // 导入的聊天记录、飞书消息没有消息类型：带链接的、30 字以上的整段话算；短闲聊不算
        let notice = "【通知】周六下午三点在三楼会议室做季度复盘，请各组带上本季度的数据和下季度计划";
        ins("wechat-chat", "message", "c1:1", json!({ "chat_id": "c1", "content": "看这个 https://mp.weixin.qq.com/s/x?scene=1", "create_time": start + 60 }));
        ins("feishu", "message", "f1:1", json!({ "chat_id": "f1", "content": notice, "create_time": start + 60 }));
        ins("wechat-chat", "message", "c1:2", json!({ "chat_id": "c1", "content": notice, "create_time": start + 60 }));
        ins("feishu", "message", "f1:2", json!({ "chat_id": "f1", "content": "Qwen 3.8 发布：本地部署更快了", "create_time": start + 60 }));
        let r = json!(repeated(&db, start, end).unwrap());
        assert_eq!((r[0]["n"].as_i64(), r[0]["sources"].as_i64()), (Some(4), Some(4)), "文章 + 两个群转发 + 导入的聊天里贴的同一链接；纯文字不算：{r}");
        assert_eq!((r[1]["n"].as_i64(), r[1]["sources"].as_i64()), (Some(2), Some(2)), "同一段通知发在导入的群和飞书群");
        assert_eq!(r.as_array().unwrap().len(), 2, "视频号的占位话、短闲聊不算反复出现");
    }

    /// 对着假的 OpenAI 兼容服务走完一次编译：归类 → 编译 → 落库；第二次只看新进来的
    #[tokio::test(flavor = "multi_thread")]
    async fn compile_against_stub_model() {
        use axum::{routing::post as route_post, Json, Router};
        let (_rm, a) = app("c");
        let tid = {
            let db = a.db();
            post(&db, "p1", "Qwen 3.6 27B 在 4090 上 35 tok/s", now() - 600);
            post(&db, "p2", "今天天气不错", now() - 600);
            post(&db, "p4", "OpenAI 发布了新的开源模型", now() - 600);
            save_topic(&db, &json!({ "name": "本地大模型部署", "need": "单卡跑大模型" })).unwrap()
        };
        let srv = Router::new().route("/v1/chat/completions", route_post(|Json(b): Json<Value>| async move {
            let sys = b["messages"][0]["content"].as_str().unwrap_or("").to_string();
            let user = b["messages"][1]["content"].as_str().unwrap_or("").to_string();
            let content = if sys.contains("# 归类") {
                let n = |w: &str| user.lines().find(|l| l.contains(w)).and_then(|l| l[1..].split(']').next()).unwrap_or("0").parse::<u64>().unwrap();
                // 其他值得看的；归进了主题的那条也被挑成「其他」时不算
                assert!(sys.contains("被提到的具体事物"), "归类提示词顺带要事物");
                json!({ "links": [{ "n": n("35 tok/s"), "t": [1] }], "other": [{ "n": n("新的开源模型"), "why": "新模型发布" }, { "n": n("35 tok/s"), "why": "重复" }],
                        "things": [{ "name": "Qwen 3.6", "kind": "model", "aliases": ["Qwen3.6"] }, { "name": "某网友", "kind": "person" }] }).to_string()
            } else {
                assert!(user.contains("35 tok/s") && !user.contains("天气"), "只编归进来的");
                json!({ "changes": [{ "op": "new", "title": "Qwen 3.6 27B 单卡 35 tok/s", "quotes": [{ "n": 1, "quote": "35 tok/s" }] }], "summary": "现在用 Qwen 3.6" }).to_string()
            };
            Json(json!({ "choices": [{ "message": { "content": content } }] }))
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let cfg = crate::llm::Cfg { base_url: format!("http://localhost:{port}/v1"), model: "main".into(), model_fast: "fast".into(), key: String::new() };
        let (run, stop) = begin(&a.db(), "main").unwrap();
        assert!(begin(&a.db(), "main").is_err(), "同一时间只跑一次");
        let r = compile(&a.db, run, &cfg, false, &stop).await.unwrap();
        *ACTIVE.lock().unwrap() = None;
        assert_eq!((r["status"].as_str(), r["linked"].as_u64(), r["claims_new"].as_u64()), (Some("done"), Some(1), Some(1)));
        let page = topic_page(&a.db(), tid).unwrap();
        assert_eq!((page["topic"]["summary"].as_str(), page["claims"][0]["evidence"][0]["quote"].as_str()), (Some("现在用 Qwen 3.6"), Some("35 tok/s")));
        // 按编号取方案：带主题名、evidence 已解析；不存在的编号不返回
        let cid = page["claims"][0]["id"].as_i64().unwrap();
        let got = claims_by_ids(&a.db(), &[cid, 999_999]).unwrap();
        assert_eq!((got.len(), got[0]["topic_name"].is_string(), got[0]["evidence"][0]["quote"].as_str()), (1, true, Some("35 tok/s")));
        assert_eq!(page["items"].as_array().unwrap().len(), 1, "天气那条没归进来");
        // TC-KB-17：其他值得看的存成 topic_id = 0，带那句话；归进了主题的不算
        let other: Vec<(String, String)> = a.db().prepare("SELECT id, note FROM kb_links WHERE topic_id=0").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        assert_eq!((other, r["other"].as_u64()), (vec![("p4".to_string(), "新模型发布".to_string())], Some(1)));
        assert!(config(&a.db())["last_until"].as_i64().unwrap() > 0, "顺利编完，下次从这里接着");
        // 归类那一步顺带的事物进待你拍板（人不收），不另开模型调用
        let p = crate::things::pending(&a.db(), 100);
        assert_eq!((p.as_array().unwrap().len(), p[0]["aliases"].clone()), (1, json!(["Qwen 3.6", "Qwen3.6"])));
        let (run2, stop2) = begin(&a.db(), "main").unwrap();
        let r = compile(&a.db, run2, &cfg, false, &stop2).await.unwrap();
        *ACTIVE.lock().unwrap() = None;
        assert_eq!(r["docs"], 0, "上次之后没有新内容");

        // 你的 AI 经 MCP 编：同一个落库函数；交回后放开，下次从这里接着
        let old = page["claims"][0]["id"].as_i64().unwrap();
        {
            let db = a.db();
            set_config(&db, "last_until", json!(now() - 100)).unwrap();
            post(&db, "p3", "llama.cpp 跑 Qwen 3.6 到 48 tok/s", now() - 50);
        }
        let db = &a.db;
        let s = agent_start(db, "agent:test", false).unwrap();
        let run3 = s["run_id"].as_i64().unwrap();
        assert!(running() == Some(run3) && s["categories"][0]["solutions"].as_str().unwrap().contains("35 tok/s"), "{s}");
        let d = agent_data(db, run3, 1, false).unwrap();
        assert!(d["total"] == 1 && d["lines"][0].as_str().unwrap().starts_with("[1] "), "只有这一期新进来的：{d}");
        let r = agent_submit(db, run3, &[json!({ "id": tid, "items": [1], "summary": "改用 llama.cpp", "changes": [
            { "op": "improve", "target": old, "title": "llama.cpp 48 tok/s", "quotes": [{ "n": 1, "quote": "48 tok/s" }] },
            { "op": "new", "title": "编的", "quotes": [{ "n": 1, "quote": "原文里没有这句" }] }] })], &json!([{ "n": 1, "why": "提速明显" }, { "n": 99, "why": "越界" }])).unwrap();
        assert_eq!((r["linked"].as_u64(), r["claims_new"].as_u64(), r["claims_changed"].as_u64(), r["dropped"].as_u64(), r["other"].as_u64()), (Some(1), Some(1), Some(1), Some(1), Some(1)), "{r}");
        assert!(running().is_none() && agent_data(db, run3, 1, false).is_err(), "交回后放开，不能再读");
        // 导出 Markdown：当前方案带原话与出处，被提升掉的旧方案进历史
        let md = to_markdown(&a.db()).unwrap();
        assert!(md.contains("## 本地大模型部署") && md.contains("「48 tok/s」") && md.contains("`nuttle:reddit/post/p3`") && md.contains("~~Qwen 3.6 27B 单卡 35 tok/s~~"), "{md}");
        // 英文界面导出的标题与标注也是英文（内容照原样）
        store::set_setting(&a.db(), "ui_lang", "en").unwrap();
        let md = to_markdown(&a.db()).unwrap();
        store::set_setting(&a.db(), "ui_lang", "zh").unwrap();
        assert!(md.starts_with("# Knowledge\n") && md.contains("### Current\n") && md.contains("### Superseded\n") && md.contains("“48 tok/s” —") && md.contains("Improves #") && md.contains("### Filed here (latest "), "{md}");
        assert!(!["囤囤鼠", "方案", "印证", "现状", "取代", "归在", "「", "（"].iter().any(|w| md.contains(w)), "{md}");
        assert_eq!(agent_start(db, "agent:test", false).unwrap()["run_id"], Value::Null, "没有新内容就不开");
    }

    /// TC-KB-16：确认提升 / 取代 / 矛盾的方案，旧方案变历史、撤销恢复；矛盾与想取代确认过的方案进要你拍板，判过就不列
    #[test]
    fn verdict_consequences() {
        let (_rm, a) = app("vc");
        let db = a.db();
        db.execute("INSERT INTO kb_topics (name, created, updated) VALUES ('部署', 1, 1)", []).unwrap();
        let claim = |title: &str, relation: &str, prev: Option<i64>, verdict: Option<&str>| {
            db.execute(
                "INSERT INTO kb_claims (topic_id, title, relation, prev_id, verdict, valid_from, created, updated) VALUES (1,?1,?2,?3,?4,1,1,1)",
                params![title, relation, prev, verdict],
            )
            .unwrap();
            db.last_insert_rowid()
        };
        let status = |id: i64| db.query_row("SELECT status FROM kb_claims WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap();
        let old = claim("35 tok/s", "new", None, None);
        let better = claim("48 tok/s", "improve", Some(old), None);
        let version = claims_of(&db, 1).unwrap();
        let reviewed = json!([
            version.iter().find(|v| v["id"] == better).unwrap(),
            version.iter().find(|v| v["id"] == old).unwrap(),
        ]);
        assert!(matches_review(&db, better, &reviewed).unwrap());
        assert!(!matches_review(&db, old, &reviewed).unwrap());
        let kept = claim("单卡跑 27B", "new", None, Some("adopt"));
        let rival = claim("双卡才稳", "supersede", Some(kept), None);
        let base = claim("Q4 够用", "new", None, None);
        let against = claim("Q4 掉点明显", "contradict", Some(base), None);
        let ids = |v: &Value| v.as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect::<Vec<_>>();
        let mut got = ids(&conflicts(&db));
        got.sort();
        assert_eq!(got, vec![rival, against], "矛盾、想取代确认过的进要你拍板；提升没确认过的不进");
        set_verdict(&db, better, Some("adopt")).unwrap();
        assert!(!matches_review(&db, better, &reviewed).unwrap());
        assert_eq!(status(old), "superseded", "确认提升：旧的变历史");
        set_verdict(&db, better, None).unwrap();
        assert_eq!(status(old), "current", "撤销确认：恢复");
        set_verdict(&db, against, Some("reject")).unwrap();
        assert_eq!(status(base), "current", "判不对：旧的不动");
        set_verdict(&db, rival, Some("adopt")).unwrap();
        assert_eq!(status(kept), "superseded");
        assert!(ids(&conflicts(&db)).is_empty(), "判过就不再列");
    }

    /// TC-KB-15：不处理的微信会话连同它的消息整段去掉
    #[test]
    fn fresh_units_skip_ignored_chats() {
        let u = |p: &str, k: &str, id: &str, t: &str| json!({ "ref": { "platform": p, "kind": k, "id": id }, "type": t });
        let units = vec![
            u("wechat-local", "chat", "keep@chatroom", "content"),
            u("wechat-local", "message", "keep@chatroom:1", "comment"),
            u("wechat-local", "chat", "gone@chatroom", "content"),
            u("wechat-local", "message", "gone@chatroom:1", "comment"),
            u("wechat-local", "message", "gone@chatroom:2", "comment"),
            u("reddit", "post", "p1", "content"),
            u("reddit", "comment", "c1", "comment"),
        ];
        let ids: Vec<String> = skip_ignored(units, &["keep@chatroom".to_string()]).iter().map(|v| v["ref"]["id"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(ids, ["keep@chatroom", "keep@chatroom:1", "p1", "c1"]);
    }

    /// 攒了多少（库里直接数）和真正要编的条数一样：旧的、没关注的会话、补读进来的老消息都不算
    #[test]
    fn backlog_counts_what_compile_reads() {
        let (_rm, a) = app("backlog");
        let db = a.db();
        let t = now();
        set_config(&db, "last_until", json!(t - 1000)).unwrap();
        crate::follows::set(&db, &json!({ "wechat": ["keep@chatroom"] })).unwrap();
        let put = |p: &str, k: &str, id: &str, d: Value, at: i64| {
            db.execute("INSERT INTO entities (platform, kind, id, source, card, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?1 || '/' || ?2,?4,?5,?5)", params![p, k, id, d.to_string(), at]).unwrap();
        };
        put("reddit", "post", "p1", json!({ "title": "标题", "content": "正文" }), t - 10);
        put("reddit", "post", "old", json!({ "title": "旧的", "content": "正文" }), t - 5000);
        put("reddit", "comment", "c1", json!({ "id": "c1", "post_id": "p1", "content": "评论" }), t - 10);
        for chat in ["keep@chatroom", "gone@chatroom"] {
            put("wechat-local", "chat", chat, json!({ "title": "群" }), t - 10);
            for (i, sent) in [(1, t - 10), (2, t - 9000)] {
                put("wechat-local", "message", &format!("{chat}:{i}"), json!({ "id": format!("{chat}:{i}"), "chat_id": chat, "content": "一句话", "create_time": sent }), t - 10);
            }
        }
        let units = fresh_units(&db, t - 1000, t + 1).unwrap();
        let (n, chars, since) = backlog(&db).unwrap();
        assert_eq!((n, since), (units.len(), t - 1000), "{units:?}");
        assert!(chars > 0);
    }

    /// TC-KB-18：「其他」记进主题（群消息记它所在的会话）、判不对后不再记；从主题发起分析的范围
    #[test]
    fn other_and_analyze_scope() {
        let (_rm, a) = app("o");
        let db = a.db();
        let tid = save_topic(&db, &json!({ "name": "部署" })).unwrap();
        assert_eq!(analyze_scope(&db, tid).unwrap_err(), "该主题尚无归入的内容");
        post(&db, "p1", "帖子", now());
        for (k, id, d) in [("message", "g@chatroom:1", json!({ "chat_id": "g@chatroom", "content": "一句话" })), ("chat", "g@chatroom", json!({ "title": "群" }))] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local',?1,?2,'t',?3,1,1)", params![k, id, d.to_string()]).unwrap();
        }
        let p1 = json!({ "platform": "reddit", "kind": "post", "id": "p1" });
        other_link(&db, &json!({ "platform": "wechat-local", "kind": "message", "id": "g@chatroom:1" }), "值得看").unwrap();
        other_link(&db, &p1, "也值得看").unwrap();
        assert_eq!(file_other(&db, tid, "wechat-local", "message", "g@chatroom:1").unwrap(), "部署");
        assert_eq!(links_of(&db, "wechat-local", "chat", "g@chatroom").unwrap()[0]["by"], "human", "群消息记它所在的会话");
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM kb_links WHERE topic_id=0", []).unwrap(), 1, "从「其他」去掉");
        other_removed(&db, "reddit", "post", "p1", true).unwrap();
        assert_eq!(other_link(&db, &p1, "又来").unwrap(), 0, "判不对的不再记");
        let (name, scope) = analyze_scope(&db, tid).unwrap();
        assert_eq!((name.as_str(), scope["items"].as_array().unwrap().len(), scope["items"][0]["kind"].as_str()), ("部署", 1, Some("chat")));
    }
    /// TC-KB-19：合并——被并的变历史、原话带过来去重、说明截到 60 字；确认过的、判过不对的不并，剩不到两条整条丢弃
    #[test]
    fn merge_claims() {
        let (_rm, a) = app("m");
        let db = a.db();
        db.execute("INSERT INTO kb_topics (id, name, created, updated) VALUES (1,'Grok Bot',1,1)", []).unwrap();
        let claim = |title: &str, verdict: Option<&str>, quote: &str, from: i64| {
            let ev = json!([{ "platform": "reddit", "kind": "post", "id": "p1", "quote": quote }]).to_string();
            db.execute("INSERT INTO kb_claims (topic_id, title, verdict, valid_from, evidence, support, created, updated) VALUES (1,?1,?2,?3,?4,2,1,1)", params![title, verdict, from, ev]).unwrap();
            db.last_insert_rowid()
        };
        let (buy, price, kept, wrong) = (claim("Grok Bot 走 Cursor 20 刀首订", None, "20 刀", 300), claim("Grok Bot 续费 30 刀", None, "30", 100), claim("Grok Bot 要美国 IP", Some("adopt"), "美国 IP", 50), claim("Grok Bot 免费", Some("reject"), "免费", 10));
        let long = "长".repeat(80);
        let out = json!({ "changes": [
            { "op": "merge", "targets": [buy, price, kept, wrong, buy], "title": "Grok Bot 怎么买：Cursor 20 刀首订、续费 30", "detail": long },
            { "op": "merge", "targets": [kept, 999], "title": "并不成" },
        ] });
        assert_eq!(apply(&db, 1, 7, &out, &[]).unwrap(), (0, 2, 1), "并进去 2 条；第二条只剩一条能并：丢弃");
        let st = |id: i64| db.query_row("SELECT status, superseded_by, ended_run FROM kb_claims WHERE id=?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?))).unwrap();
        let m: (i64, String, Option<i64>, i64, String, i64, String) = db.query_row(
            "SELECT id, relation, prev_id, valid_from, detail, support, evidence FROM kb_claims WHERE relation='merge'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).unwrap();
        assert_eq!((st(buy), st(price)), (("superseded".into(), Some(m.0), Some(7)), ("superseded".into(), Some(m.0), Some(7))), "被并的变历史");
        assert_eq!((st(kept).0.as_str(), st(wrong).0.as_str()), ("current", "current"), "确认过的、判过不对的不并");
        assert_eq!((m.2, m.3, m.5), (Some(buy), 100, 4), "prev_id 是第一条、生效时间取最早、印证相加");
        assert_eq!(serde_json::from_str::<Vec<Value>>(&m.6).unwrap().len(), 2, "原话从被并的两条带过来，重复的那条只算一次");
        assert_eq!((m.4.chars().count(), m.4.ends_with('…')), (60, true), "说明截到 60 字");
        assert_eq!(short("short English detail"), "short English detail");
        // 等人拍板的不并：矛盾的两条（同 conflicts）
        let base = claim("dot 不是免费", None, "按 Astra 计费", 1);
        db.execute("INSERT INTO kb_claims (topic_id, title, relation, prev_id, valid_from, evidence, created, updated) VALUES (1,'dot 本月免费','contradict',?1,1,'[]',1,1)", [base]).unwrap();
        let against = db.last_insert_rowid();
        let other = claim("dot 生图快", None, "生图快", 1);
        let out = json!({ "changes": [{ "op": "merge", "targets": [base, against, other], "title": "dot 免费但能力低" }] });
        assert_eq!(apply(&db, 1, 8, &out, &[]).unwrap(), (0, 0, 1), "矛盾的两条等人拍板，剩一条并不成");
        assert_eq!(conflicts(&db).as_array().unwrap().len(), 1, "还在待你拍板里");
    }

    /// TC-KB-20：只合并一个主题——不读新原文、方案条数不增、合并数 > 0、不推进 last_until
    #[tokio::test(flavor = "multi_thread")]
    async fn consolidate_against_stub_model() {
        use axum::{routing::post as route_post, Json, Router};
        let (_rm, a) = app("cs");
        let ids = {
            let db = a.db();
            db.execute("INSERT INTO kb_topics (id, name, need, created, updated) VALUES (1,'Grok Bot','怎么用得起',1,1)", []).unwrap();
            let ids: Vec<i64> = ["Grok Bot 走 Cursor 20 刀首订", "Grok Bot 续费 30 刀", "Muse token 多"].iter().map(|t| {
                db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, created, updated) VALUES (1,?1,1,'[]',1,1)", [t]).unwrap();
                db.last_insert_rowid()
            }).collect();
            set_config(&db, "last_until", json!(5)).unwrap();
            // 不经 begin：别的单测（编译）同时在用「同一时间只跑一次」的标记
            db.execute("INSERT INTO kb_runs (id, since, until, model, stage, total, created) VALUES (999, 9, 9, 'main', 'merge', 1, 9)", []).unwrap();
            ids
        };
        let (b0, b1) = (ids[0], ids[1]);
        let srv = Router::new().route("/v1/chat/completions", route_post(move |Json(b): Json<Value>| async move {
            let sys = b["messages"][0]["content"].as_str().unwrap_or("").to_string();
            let user = b["messages"][1]["content"].as_str().unwrap_or("").to_string();
            assert!(user.contains("没有新原文") && sys.contains("Grok Bot 续费 30 刀") && sys.contains("merge"), "只给页上的方案");
            let content = json!({ "changes": [{ "op": "merge", "targets": [b0, b1], "title": "Grok Bot：Cursor 20 刀首订、续费 30", "detail": "首订最划算" }], "summary": "买 Grok Bot 走 Cursor" }).to_string();
            Json(json!({ "choices": [{ "message": { "content": content } }] }))
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let cfg = crate::llm::Cfg { base_url: format!("http://localhost:{port}/v1"), model: "main".into(), model_fast: "fast".into(), key: String::new() };
        let r = consolidate(&a.db, 999, 1, &cfg, false).await.unwrap();
        let db = a.db();
        let current = store::count(&db, "SELECT COUNT(*) FROM kb_claims WHERE topic_id=1 AND status='current'", []).unwrap();
        let run = store::rows(&db, "SELECT r.status, (SELECT COUNT(*) FROM kb_claims c WHERE c.run_id = r.id AND c.relation='merge') AS merged FROM kb_runs r WHERE id=999", []).unwrap();
        assert_eq!((current, r["folded"].as_u64(), run[0]["status"].as_str(), run[0]["merged"].as_i64()), (2, Some(2), Some("done"), Some(1)), "三条并成两条：并进 2 条、合并出 1 条");
        assert_eq!(config(&db)["last_until"], 5, "不推进更新到哪一刻");
        assert_eq!(topics(&db).unwrap()[0]["fresh"], 0, "合并出来的不算「N 条新」");
        assert_eq!(topics(&db).unwrap()[0]["summary"], "买 Grok Bot 走 Cursor");
    }
}
