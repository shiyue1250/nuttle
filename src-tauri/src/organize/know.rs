//! 知识页重做：一页、没有页签。
//! 左「我会的」= 做项目长出来的能力（things 里成熟度 > 0 的）+ 实际情况；右「我在跟的」= 主题。
//! 顶上一个输入框：贴问题出做法（同一次模型调用里先判断是问题还是需求），贴需求交给 Bot 走评估。
//! ponytail: 能力 ↔ 看板条目的对应先按标题的二字组重合现算（不落表）；方案说「写案例时由模型标出」，做了再换

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::{self, now};

fn ie(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// 能力名的核心：去掉括号里的说明（「抖音图片采集（关键词搜索下图片）」→「抖音图片采集」）
pub fn core(name: &str) -> String {
    name.split(['（', '(']).next().unwrap_or(name).trim().to_string()
}

fn grams(s: &str) -> HashSet<String> {
    let cs: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    cs.windows(2).map(|w| w.iter().collect()).collect()
}

/// 条目标题和能力对得上：能力核心名的二字组至少有两个出现在标题里
fn hit(core: &HashSet<String>, title: &HashSet<String>) -> bool {
    core.intersection(title).count() >= 2.min(core.len())
}

const MATURITY: [&str; 5] = ["", "产品化，可直接给", "有可复用代码", "做过一次", "只调研过"];

struct Item {
    id: i64,
    project: Option<i64>,
    pname: String,
    title: String,
    status: String,
    due: Option<String>,
    off: Option<String>,
}

/// 需求条目（不含不做了、标为无关的）：对不上 = 你说上线了、AI 之后从群里看出还有问题（同看板）
fn items(db: &Connection) -> Vec<Item> {
    db.prepare(
        "SELECT i.id, i.project_id, COALESCE(p.name,''), i.title, i.status, i.due,
           (SELECT e.quote FROM work_events e WHERE e.item_id=i.id AND e.by='ai' AND e.applied=0 AND e.to_status IN ('raised','doing') ORDER BY e.id DESC LIMIT 1)
         FROM work_items i LEFT JOIN work_projects p ON p.id=i.project_id WHERE i.kind='need' AND i.dismissed=0 AND i.status<>'dropped' ORDER BY i.updated DESC",
    )
    .and_then(|mut s| {
        s.query_map([], |r| {
            let status: String = r.get(4)?;
            let q: Option<String> = r.get(6)?;
            Ok(Item { id: r.get(0)?, project: r.get(1)?, pname: r.get(2)?, title: r.get(3)?, off: q.filter(|_| ["delivered", "accepted"].contains(&status.as_str())), status, due: r.get(5)? })
        })?
        .collect()
    })
    .unwrap_or_default()
}

/// 「实际情况」怎么写（第五稿自审 9 → 写成验证状态）：有说法不一致的先写它；全部验收「已验证」；
/// 一条也没验收「待验证」；其余「部分验证」，都带验收数（关联条目数不等于验证范围）；没有条目写成熟度
fn situation(its: &[&Item], maturity: i64) -> (String, &'static str) {
    if let Some(o) = its.iter().find_map(|i| i.off.as_deref()) {
        return (format!("客户说：{}", crate::insights::cut(o, 24)), "warn");
    }
    if its.is_empty() {
        return (MATURITY.get(maturity as usize).copied().unwrap_or("").to_string(), "");
    }
    let (acc, n) = (its.iter().filter(|i| i.status == "accepted").count(), its.len());
    if acc == n {
        return ("已验证 · 客户已确认".into(), "ok");
    }
    if acc == 0 {
        return (format!("待验证 · 验收 0/{n}"), "");
    }
    (format!("部分验证 · 验收 {acc}/{n}"), "warn")
}

fn abilities(db: &Connection) -> Vec<(i64, String, i64)> {
    db.prepare("SELECT id, name, maturity FROM things WHERE state='confirmed' AND maturity>0 ORDER BY updated DESC")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default()
}

/// 说过「不是同一个，分开留」的两项（编号小的在前）
fn splits(db: &Connection) -> HashSet<(i64, i64)> {
    serde_json::from_str::<Vec<(i64, i64)>>(&store::setting(db, "ability_splits", "[]")).unwrap_or_default().into_iter().collect()
}

pub fn keep_apart(db: &Connection, a: i64, b: i64) -> rusqlite::Result<()> {
    let mut s: Vec<(i64, i64)> = splits(db).into_iter().collect();
    s.push((a.min(b), a.max(b)));
    store::set_setting(db, "ability_splits", &json!(s).to_string())
}

/// 知识首页
pub fn home(db: &Connection) -> Value {
    let its = items(db);
    let titles: Vec<HashSet<String>> = its.iter().map(|i| grams(&i.title)).collect();   // 每条标题只拆一遍，别放进下面按能力走的循环里
    let abs = abilities(db);
    let list: Vec<Value> = abs
        .iter()
        .map(|(id, name, m)| {
            let c = grams(&core(name));
            let mine: Vec<&Item> = its.iter().zip(&titles).filter(|(_, t)| hit(&c, t)).map(|(i, _)| i).collect();
            let (st, tone) = situation(&mine, *m);
            json!({ "id": id, "name": name, "maturity": m, "situation": st, "tone": tone, "items": mine.len() })
        })
        .collect();
    // 重复的能力：核心名一样（两次整理案例各起了一遍名字）
    let sp = splits(db);
    let mut dups = vec![];
    for (i, a) in abs.iter().enumerate() {
        for b in &abs[i + 1..] {
            if core(&a.1) == core(&b.1) && !sp.contains(&(a.0.min(b.0), a.0.max(b.0))) {
                dups.push(json!([{ "id": a.0, "name": a.1 }, { "id": b.0, "name": b.1 }]));
            }
        }
    }
    let topics: Vec<Value> = store::rows(
        db,
        "SELECT t.id, t.name, (SELECT COUNT(*) FROM kb_claims c WHERE c.topic_id=t.id AND c.status='current' AND COALESCE(c.verdict,'')<>'reject') n,
           (SELECT MAX(COALESCE(c.last_support_at, c.valid_from)) FROM kb_claims c WHERE c.topic_id=t.id AND c.status='current') last
         FROM kb_topics t ORDER BY n DESC",
        [],
    )
    .unwrap_or_default()
    .into_iter()
    .map(Value::Object)
    .collect();
    let n = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    // 更新：连续 3 天没跑成，输入框下那行变黄写原因
    let last_ok = n("SELECT COALESCE(MAX(finished),0) FROM kb_runs WHERE status='done'");
    let last: Option<(String, Option<String>, i64)> = db.query_row("SELECT status, error, COALESCE(finished, created) FROM kb_runs ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().ok().flatten();
    let stale = last.as_ref().is_some_and(|l| l.0 == "failed") && now() - last_ok > 3 * 86400;
    json!({
        "abilities": list, "dups": dups, "topics": topics,
        "assess_open": n("SELECT COUNT(*) FROM pieces WHERE kind='assess' AND project_id IS NULL"), "cases": n("SELECT COUNT(*) FROM pieces WHERE kind='case'"),
        "update": { "running": crate::kb::running().is_some(), "last_ok": last_ok, "since": crate::kb::config(db)["last_until"], "stale": stale, "error": last.and_then(|l| l.1).filter(|_| stale) },
        "assessing": ASSESSING.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    })
}

/// 一项能力：现在项目里用到它的条目、哪来的（案例）、拿它评估过的、外面的相关做法
pub fn ability(db: &Connection, id: i64) -> Result<Value, String> {
    let (name, m): (String, i64) = db.query_row("SELECT name, maturity FROM things WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| "这项能力不在了".to_string())?;
    let c = core(&name);
    let g = grams(&c);
    let its = items(db);
    let mine: Vec<&Item> = its.iter().filter(|i| hit(&g, &grams(&i.title))).collect();
    let (st, tone) = situation(&mine, m);
    let rows: Vec<Value> = mine.iter().map(|i| json!({ "id": i.id, "project_id": i.project, "project": i.pname, "title": i.title, "status": i.status, "due": i.due, "off": i.off })).collect();
    let cases: Vec<Value> = store::rows(db, "SELECT id, title, created, project_id FROM pieces WHERE kind='case' AND (title LIKE ?1 OR body LIKE ?1)", [format!("%{c}%")]).unwrap_or_default().into_iter().map(Value::Object).collect();
    let assess: Vec<Value> = store::rows(db, "SELECT id, title, created, project_id FROM pieces WHERE kind='assess' AND body LIKE ?1", [format!("%{c}%")]).unwrap_or_default().into_iter().map(Value::Object).collect();
    let outside: Vec<Value> = store::rows(db, "SELECT c.id, c.title, t.name topic FROM kb_claims c JOIN kb_topics t ON t.id=c.topic_id WHERE c.status='current'", [])
        .unwrap_or_default()
        .into_iter()
        .filter(|r| hit(&g, &grams(r["title"].as_str().unwrap_or(""))))
        .take(5)
        .map(Value::Object)
        .collect();
    Ok(json!({ "id": id, "name": name, "maturity": m, "maturity_text": MATURITY.get(m as usize), "situation": st, "tone": tone, "items": rows, "cases": cases, "assess": assess, "outside": outside }))
}

/// 评估正文（assess::render_assessment 写的固定格式）读回结构：结论、合计、功能点、要问客户的、风险
pub fn parse_assess(body: &str) -> Value {
    let body = crate::pieces::public_part(body);
    let mut lines = body.lines().map(str::trim);
    let conclusion = lines.next().unwrap_or("").to_string();
    let total = body.lines().map(str::trim).find(|l| l.starts_with("合计约")).unwrap_or("").to_string();
    // 人天区间：文字里前两个数（「3～6 人天」「13.5～28」「2 人天」）
    let range = |s: &str| -> (Option<f64>, Option<f64>) {
        let v: Vec<f64> = s.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter(|x| !x.is_empty() && x != &".").filter_map(|x| x.parse().ok()).collect();
        (v.first().copied(), v.get(1).copied().or(v.first().copied()))
    };
    let (lo, hi) = range(total.split('（').next().unwrap_or(""));
    let mut points = vec![];
    let mut sec = "";
    let (mut qs, mut rs) = (vec![], vec![]);
    for l in body.lines().map(str::trim) {
        if let Some(h) = l.strip_prefix("## ") {
            sec = if h.contains("功能点") { "p" } else if h.contains("问") { "q" } else if h.contains("风险") { "r" } else { "" };
            continue;
        }
        match sec {
            "p" if l.starts_with('|') && !l.contains("---") && !l.contains("| 功能点 |") => {
                let c: Vec<&str> = l.trim_matches('|').split('|').map(str::trim).collect();
                if c.len() >= 4 {
                    let v = crate::assess::VERDICTS.iter().find(|(_, lb)| *lb == c[1]).map(|(k, _)| *k).unwrap_or("new");
                    let (a, b) = range(c[3]);
                    points.push(json!({ "point": c[0], "verdict": v, "basis": c[2], "effort": c[3], "lo": a, "hi": b }));
                }
            }
            "q" => {
                if let Some(x) = l.strip_prefix("- ") {
                    qs.push(x.to_string())
                }
            }
            "r" => {
                if let Some(x) = l.strip_prefix("- ") {
                    rs.push(x.to_string())
                }
            }
            _ => {}
        }
    }
    json!({ "conclusion": conclusion, "total": total, "lo": lo, "hi": hi, "points": points, "questions": qs, "risks": rs })
}

/// 评估页：正文结构 + 接单时参考（你收的经验里讲报价、接单、收款的那几条；没有不出）
fn assess_revision(p:&Value) -> String {
    use sha2::{Digest,Sha256};
    let inputs = json!([p["id"],p["title"],p["body"],p["refs"],p["project_id"],p["version"]]);
    hex::encode(Sha256::digest(inputs.to_string().as_bytes()))
}

pub fn assess_page(db: &Connection, id: i64) -> Result<Value, String> {
    let p = crate::pieces::get(db, id)?;
    if p["kind"] != "assess" {
        return Err("该成品不是评估".into());
    }
    const KW: [&str; 10] = ["报价", "接单", "首单", "尾款", "预算", "签约", "收款", "定价", "合同", "交付"];
    let tips: Vec<Value> = store::rows(
        db,
        "SELECT c.id, c.title, t.name topic, c.support FROM kb_claims c JOIN kb_topics t ON t.id=c.topic_id WHERE c.status='current' AND COALESCE(c.verdict,'')<>'reject' ORDER BY c.support DESC",
        [],
    )
    .unwrap_or_default()
    .into_iter()
    .filter(|r| KW.iter().any(|k| r["title"].as_str().unwrap_or("").contains(k)))
    .take(3)
    .map(Value::Object)
    .collect();
    Ok(json!({ "piece": { "id": p["id"], "title": p["title"], "created": p["created"], "project_id": p["project_id"], "refs":p["refs"], "revision":assess_revision(&p) }, "a": parse_assess(p["body"].as_str().unwrap_or("")), "tips": tips }))
}

/// 评估转成项目：勾上的功能点进「要做」；要问客户的问题合成一条你的待办「向客户确认评估中的 N 个问题」（没问过不能记成客户欠你）；
/// 案例同时建好（空的，跟着项目长，界面按验收进展显示为项目记录 / 阶段案例 / 已验证案例）
pub fn convert(db: &Connection, b: &Value) -> Result<Value, String> {
    let id = b["id"].as_i64().ok_or("缺少评估编号")?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    let p = crate::pieces::get(&tx, id)?;
    if let Some(rev)=b.get("revision") {
        if rev.as_str()!=Some(assess_revision(&p).as_str()) {
            return Err("评估内容已变化，请重新核对 / Assessment changed. Review again".into());
        }
    }
    if p["kind"] != "assess" {
        return Err("该成品不是评估".into());
    }
    if p["project_id"].as_i64().is_some() {
        return Err("该评估已转为项目".into());
    }
    let name = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or("写个项目名")?;
    let a = parse_assess(p["body"].as_str().unwrap_or(""));
    let pts = a["points"].as_array().cloned().unwrap_or_default();
    let pick: Vec<usize> = b["points"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).map(|x| x as usize).filter(|i| *i < pts.len()).collect();
    let t = now();
    tx.execute("INSERT INTO work_projects (name, goal, created, updated) VALUES (?1, ?2, ?3, ?3)", params![crate::insights::cut(name, 40), a["conclusion"].as_str().unwrap_or(""), t]).map_err(ie)?;
    let pid = tx.last_insert_rowid();
    let en = crate::store::setting(&tx, "ui_lang", "zh") == "en";   // 这里写下的标题和说明跟着界面语言
    let add = |kind: &str, title: &str, owner: &str, quote: &str| -> Result<(), String> {
        tx.execute(
            "INSERT INTO work_items (project_id, platform, chat_id, kind, title, owner, asker, status, by, via, created, updated) VALUES (?1, ?2, '', ?3, ?4, ?5, '', ?6, 'human', '其他', ?7, ?7)",
            params![pid, crate::work::PLATFORM, kind, crate::insights::cut(title, 200), owner, if kind == "need" { "raised" } else { "open" }, t],
        )
        .map_err(ie)?;
        let item = tx.last_insert_rowid();
        tx.execute("INSERT INTO work_events (item_id, from_status, to_status, by, kind, quote, msg_ts, created) VALUES (?1, NULL, ?2, 'human', 'note', ?3, ?4, ?4)", params![item, if kind == "need" { "raised" } else { "open" }, quote, t]).map_err(ie)?;
        Ok(())
    };
    for i in &pick {
        let pt = &pts[*i];
        let effort = pt["effort"].as_str().unwrap_or("");
        add("need", pt["point"].as_str().unwrap_or(""), "我", &if en { format!("Estimate in the assessment: {effort}") } else { format!("评估里估 {effort}") })?;
    }
    let qs: Vec<&str> = if let Some(edited)=b.get("questions") {
        let invalid="请核对问题和长度 / Check questions and length";
        let questions=edited.as_array().filter(|x|x.len()<=60).ok_or(invalid)?;
        questions.iter().map(|x| x.as_str().map(str::trim).filter(|s|
            !s.is_empty() && s.len()<=2000 && !s.chars().any(char::is_control)
        ).ok_or(invalid)).collect::<Result<_,_>>()?
    } else {
        a["questions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
    };
    if !qs.is_empty() {
        let list = qs.iter().enumerate().map(|(i, q)| format!("{}. {q}", i + 1)).collect::<Vec<_>>().join("\n");
        let title = if en { format!("Confirm {} open questions with the client", qs.len()) } else { format!("向客户确认评估中的 {} 个问题", qs.len()) };
        add("todo", &title, "我", &format!("{}\n{list}", if en { "From the assessment" } else { "从评估转来" }))?;
    }
    tx.execute("UPDATE pieces SET project_id=?1, updated=?2 WHERE id=?3", params![pid, t, id]).map_err(ie)?;
    tx.execute("INSERT INTO pieces (kind, title, body, project_id, assess_id, created, updated) VALUES ('case', ?1, '', ?2, ?3, ?4, ?4)", params![if en { format!("Case: {name}") } else { format!("案例：{name}") }, pid, id, t]).map_err(ie)?;
    let case = tx.last_insert_rowid();
    tx.commit().map_err(ie)?;
    crate::bot_memory::seed_project(db, pid);
    Ok(json!({ "project_id": pid, "case_id": case }))
}

/// 案例和项目一对一：以前写的案例没关联项目的，关联上之后进展跟着看板走
pub fn link_case(db: &Connection, id: i64, project: i64) -> Result<(), String> {
    if db.query_row("SELECT 1 FROM work_projects WHERE id=?1", [project], |_| Ok(())).is_err() {
        return Err("没有该项目".into());
    }
    let n = db.execute("UPDATE pieces SET project_id=?1, updated=?2 WHERE id=?3 AND kind='case'", params![project, now(), id]).map_err(ie)?;
    if n == 0 {
        return Err("该成品不是案例".into());
    }
    Ok(())
}

/// 评估和案例一张表：转成项目后评估和它的案例合成一行（估 / 实际并排）
pub fn records(db: &Connection) -> Value {
    let ps = store::rows(db, "SELECT id, kind, title, body, project_id, assess_id, created FROM pieces WHERE kind IN ('assess','case') ORDER BY created DESC", []).unwrap_or_default();
    let spent = |pid: i64| db.query_row("SELECT COALESCE(SUM(spent),0), COUNT(spent) FROM work_items WHERE project_id=?1 AND spent>0", [pid], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, i64>(1)?))).unwrap_or((0.0, 0));
    let prog = |pid: i64| crate::work::progress(db, pid);
    let mut out = vec![];
    for p in &ps {
        let pid = p["project_id"].as_i64();
        if p["kind"] == "assess" && pid.is_some_and(|x| ps.iter().any(|c| c["kind"] == "case" && c["project_id"].as_i64() == Some(x))) {
            continue; // 并进它的案例那一行
        }
        let mut r = json!({ "id": p["id"], "kind": p["kind"], "title": p["title"], "created": p["created"], "project_id": pid });
        let est = if p["kind"] == "assess" { Some(p.clone()) } else { ps.iter().find(|a| a["kind"] == "assess" && a["project_id"].as_i64().is_some() && a["project_id"].as_i64() == pid).cloned() };
        if let Some(e) = est {
            let a = parse_assess(e["body"].as_str().unwrap_or(""));
            r["est"] = json!([a["lo"], a["hi"]]);
            r["assess_id"] = e["id"].clone();
        }
        if let Some(x) = pid {
            let (d, n) = spent(x);
            r["spent"] = json!({ "days": d, "n": n });
            r["progress"] = prog(x);
        }
        out.push(r);
    }
    json!(out)
}

/// 这次更新变了什么：新加的写标题；换掉的写旧说法、并成 / 被哪条取代
pub fn changes(db: &Connection, run: i64, topic: Option<i64>) -> Value {
    let tf = topic.map(|t| format!(" AND c.topic_id={t}")).unwrap_or_default();
    let added: Vec<Value> = store::rows(db, &format!("SELECT c.id, c.title, t.name topic FROM kb_claims c JOIN kb_topics t ON t.id=c.topic_id WHERE c.run_id=?1 AND c.relation='new'{tf} ORDER BY c.id"), [run]).unwrap_or_default().into_iter().map(Value::Object).collect();
    let gone: Vec<Value> = store::rows(
        db,
        &format!("SELECT c.id, c.title, c.superseded_by by_id, n.title by_title, n.relation by_rel, t.name topic FROM kb_claims c JOIN kb_topics t ON t.id=c.topic_id LEFT JOIN kb_claims n ON n.id=c.superseded_by WHERE c.ended_run=?1{tf} ORDER BY c.superseded_by, c.id"),
        [run],
    )
    .unwrap_or_default()
    .into_iter()
    .map(Value::Object)
    .collect();
    let at: Option<i64> = db.query_row("SELECT COALESCE(finished, created) FROM kb_runs WHERE id=?1", [run], |r| r.get(0)).ok();
    json!({ "run": run, "at": at, "added": added, "gone": gone })
}

/// 最近一次改过方案的更新（每个主题各自的）
pub fn last_change_run(db: &Connection, topic: Option<i64>) -> Option<i64> {
    let tf = topic.map(|t| format!(" AND topic_id={t}")).unwrap_or_default();
    db.query_row(&format!("SELECT MAX(r) FROM (SELECT ended_run r FROM kb_claims WHERE ended_run IS NOT NULL{tf} UNION ALL SELECT run_id FROM kb_claims WHERE relation='new' AND run_id IS NOT NULL{tf})"), [], |r| r.get(0)).ok().flatten()
}

/// 攒多了怎么跑（第 16 张）：条数、估的 token（中文约 1.6 字一个 token，按「读 + 写」翻一倍）；单价读不到不编
pub fn plan(db: &Connection) -> Result<Value, String> {
    let (n, chars, since) = crate::kb::backlog(db)?;
    let days = ((now() - since) as f64 / 86400.0).max(1.0);
    let tok = |c: f64| (c / 1.6 * 2.0).round() as i64;
    let model = crate::llm::config(db).map(|c| c.model).unwrap_or_default();
    Ok(json!({ "n": n, "since": since, "days": days.ceil(), "model": model, "big": n >= 3000,
        "options": [
            { "id": "cap", "per_day": 3000, "days": (n as f64 / 3000.0).ceil(), "tokens_per_day": tok(chars as f64 * 3000.0 / n.max(1) as f64) },
            { "id": "week", "n": (n as f64 * (7.0 / days).min(1.0)).round(), "tokens": tok(chars as f64 * (7.0 / days).min(1.0)), "skip_days": (days - 7.0).max(0.0).round() },
            { "id": "all", "n": n, "tokens": tok(chars as f64) },
        ] }))
}

/// 按选的方式起更新：week 先把起点挪到 7 天前（更早的跳过）；cap 这一次只编到大约 3000 条处（按时间均摊）
pub fn prepare_run(db: &Connection, mode: &str) -> Result<(), String> {
    match mode {
        "week" => crate::kb::skip_before(db, now() - 7 * 86400).map_err(ie),
        "cap" => {
            let (n, _, since) = crate::kb::backlog(db)?;
            if n > 3000 {
                *crate::kb::UPTO.lock().unwrap_or_else(|e| e.into_inner()) = Some(since + ((now() - since) as f64 * 3000.0 / n as f64) as i64);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// 贴进来的需求在评估：{at, text, error?}；Bot 那边跑完（或出错）就清掉
pub static ASSESSING: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

const ASK_SYS: &str = "你是囤囤鼠，帮这个人用他收集的经验解决问题。先判断他贴进来的是「客户的需求」（要做一件事、要评估能不能做、多久）还是「一个问题」（遇到事了想知道怎么办）。\n\
是需求：只输出 {\"type\":\"need\"}。\n\
是问题：从下面的主题里挑最相关的一个，只用那个主题里「在用」的方案（按编号引用），按他该做的顺序排 3～6 步，每步一句话（不超过 40 字）。\
有说法互相矛盾的，写进 disagree（一句话，带两边编号）。他自己的能力里有真的相关的（同一类技术、平台或对接），写进 abilities（能力编号）；不相关就给空数组，宁缺勿凑。\
输出 JSON：{\"type\":\"question\",\"topic\":主题编号,\"steps\":[{\"text\":\"\",\"claims\":[方案编号]}],\"disagree\":[{\"text\":\"\",\"claims\":[编号]}],\"abilities\":[编号]}。\
没有相关主题就 {\"type\":\"question\",\"topic\":null,\"steps\":[],\"note\":\"一句话说明收来的经验里没讲这个\"}。只输出 JSON。";

/// 贴进来一句：同一次调用里判断是需求还是问题；问题就出做法，需求交给 Bot 的评估流程（离开这页也在跑）
pub async fn ask(app: &crate::store::Shared, text: &str, topic: Option<i64>, force: Option<&str>) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("请粘贴需求内容".into());
    }
    if force != Some("need") {
        let (cfg, ctx) = {
            let db = app.db();
            let cfg = crate::llm::bot_cfg(&db)?;
            let ts = store::rows(&db, "SELECT id, name, need FROM kb_topics", []).map_err(ie)?;
            let mut ctx = String::from("【主题与在用的方案】\n");
            for t in ts.iter().filter(|t| topic.is_none() || t["id"].as_i64() == topic) {
                let tid = t["id"].as_i64().unwrap_or(0);
                ctx.push_str(&format!("\n## 主题 {tid}：{}（{}）\n", t["name"].as_str().unwrap_or(""), t["need"].as_str().unwrap_or("")));
                for c in store::rows(&db, "SELECT id, title, verdict FROM kb_claims WHERE topic_id=?1 AND status='current' AND COALESCE(verdict,'')<>'reject' ORDER BY support DESC LIMIT 80", [tid]).map_err(ie)? {
                    ctx.push_str(&format!("#{} {}{}\n", c["id"], c["title"].as_str().unwrap_or(""), if c["verdict"] == "adopt" { "（他确认过）" } else { "" }));
                }
            }
            ctx.push_str("\n【他自己的能力】\n");
            for (id, name, _) in abilities(&db) {
                ctx.push_str(&format!("{id}. {name}\n"));
            }
            if force == Some("question") {
                ctx.push_str("\n（他说了这是个问题，直接按问题回答）\n");
            }
            (cfg, ctx)
        };
        let out = crate::llm::chat(&cfg, &cfg.model, ASK_SYS, &format!("{ctx}\n【他贴进来的】\n{text}")).await?;
        let v = crate::insights::parse_json(&out)?;
        if v["type"] == "question" || force == Some("question") {
            return answer(&app.db(), &v);
        }
    }
    // 需求：交给 Bot 走评估（配方 + 能力与案例；交回结构化结果存成评估）
    {
        let mut g = ASSESSING.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref().is_some_and(|a| a["error"].is_null() && now() - a["at"].as_i64().unwrap_or(0) < 600) {
            return Err("上一条需求仍在评估，请等待完成".into());
        }
        *g = Some(json!({ "at": now(), "text": crate::insights::cut(text, 200) }));
    }
    let (a, t) = (app.clone(), text.to_string());
    tokio::spawn(async move {
        // 评估作为一个任务进 Bot 任务表（离开这页也在跑，做好了通知）
        let title = format!("评估：{}", crate::insights::cut(&t, 30));
        let r = crate::tasks::track(&a, "assess", "ui", "know", &title, crate::bot_chat::send(&a, &format!("/评估 {t}"), &[], false), |_| "评估已完成".to_string()).await;
        let mut g = ASSESSING.lock().unwrap_or_else(|e| e.into_inner());
        *g = match r {
            Err(e) => Some(json!({ "at": now(), "text": t, "error": e })),
            Ok(_) => None,
        };
    });
    let model = crate::llm::bot_cfg(&app.db()).map(|c| c.model).unwrap_or_default();
    Ok(json!({ "type": "need", "model": model }))
}

/// 做法：只认在用的方案编号，按模型排的顺序；带出处与原话条数
fn answer(db: &Connection, v: &Value) -> Result<Value, String> {
    let claim = |id: i64| -> Option<Value> {
        db.query_row("SELECT c.id, c.title, c.evidence, c.verdict, t.name FROM kb_claims c JOIN kb_topics t ON t.id=c.topic_id WHERE c.id=?1 AND c.status='current'", [id], |r| {
            let ev: Vec<Value> = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
            Ok(json!({ "id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "quotes": ev.len(), "adopt": r.get::<_, Option<String>>(3)?.as_deref() == Some("adopt"), "topic": r.get::<_, String>(4)? }))
        })
        .ok()
    };
    let refs = |x: &Value| -> Vec<Value> { x["claims"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter_map(claim).collect() };
    let steps: Vec<Value> = v["steps"].as_array().into_iter().flatten().filter(|s| s["text"].is_string()).map(|s| json!({ "text": s["text"], "claims": refs(s) })).filter(|s| !s["claims"].as_array().is_some_and(Vec::is_empty)).take(6).collect();
    let disagree: Vec<Value> = v["disagree"].as_array().into_iter().flatten().filter(|s| s["text"].is_string()).map(|s| json!({ "text": s["text"], "claims": refs(s) })).collect();
    let topic: Option<Value> = v["topic"].as_i64().and_then(|t| db.query_row("SELECT id, name FROM kb_topics WHERE id=?1", [t], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)? }))).ok());
    let names: HashMap<i64, String> = abilities(db).into_iter().map(|a| (a.0, a.1)).collect();
    let abs: Vec<Value> = v["abilities"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter_map(|i| names.get(&i).map(|n| json!({ "id": i, "name": n }))).collect();
    Ok(json!({ "type": "question", "topic": topic, "steps": steps, "disagree": disagree, "abilities": abs, "note": v["note"] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 能力和条目按标题对上；评估正文读回结构（TC-KN-01）
    #[test]
    fn match_and_parse() {
        assert_eq!(core("抖音图片采集（关键词搜索下图片）"), "抖音图片采集");
        let matches = |a: &str, b: &str| hit(&grams(a), &grams(b));
        assert!(matches("AI 图片分类打标", "眼袋分类采集与打标"));
        assert!(matches("iPhone 实况图保存", "iPhone 保存实况图（App + 快捷指令）"));
        assert!(!matches("小红书图片采集", "新增「双眼皮」「疤痕」两个采集类目"));
        let a = json!({ "requirement": "减肥营采图", "conclusion": "大部分能做。", "points": [
            { "point": "小红书采集", "verdict": "adapt", "basis": "已有", "refs": ["nuttle:xiaohongshu/note/1"], "effort_min": 3, "effort_max": 6 },
            { "point": "接 ERP", "verdict": "blocked", "basis": "没做过", "blocker": "要接口" }],
            "questions": ["ERP 是哪套"], "risks": ["账号风险"], "internal": [] });
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let (_, body, _) = crate::assess::render_assessment(&db, &a).unwrap();
        let p = parse_assess(&body);
        assert_eq!(p["conclusion"], "大部分能做");
        assert_eq!((p["lo"].as_f64(), p["hi"].as_f64()), (Some(3.0), Some(6.0)));
        assert_eq!(p["points"].as_array().unwrap().len(), 2);
        assert_eq!(p["points"][0]["verdict"], "adapt");
        assert_eq!(p["points"][1]["verdict"], "blocked");
        assert_eq!(p["points"][1]["lo"], Value::Null);
        assert_eq!(p["questions"], json!(["ERP 是哪套"]));
        assert_eq!(p["risks"], json!(["账号风险"]));
    }

    #[test]
    fn conversion_keeps_edited_questions_and_rejects_stale_previews() {
        let dir=std::env::temp_dir().join(format!("nuttle-know-review-{}-{}",std::process::id(),now()));
        let (_rm,app)=(store::TempDir(dir.clone()),store::open(dir).unwrap());
        let db=app.db();
        let piece=crate::pieces::save(&db,&json!({"kind":"assess","title":"范围","body":"第 1 稿"}),"human").unwrap();
        let id=piece["id"].as_i64().unwrap();
        let mut request=json!({"id":id,"name":"可交付范围","points":[],"questions":["确认日期"],
            "revision":assess_page(&db,id).unwrap()["piece"]["revision"]});
        crate::pieces::save(&db,&json!({"id":id,"body":"第 2 稿"}),"human").unwrap();
        assert!(convert(&db,&request).is_err());
        request["revision"]=assess_page(&db,id).unwrap()["piece"]["revision"].clone();
        let result=convert(&db,&request).unwrap();
        let pid=result["project_id"].as_i64().unwrap();
        let quote=db.query_row("SELECT e.quote FROM work_events e JOIN work_items w ON w.id=e.item_id WHERE w.project_id=?1",[pid],|r|r.get::<_,String>(0)).unwrap();
        assert!(quote.contains("确认日期"));
        assert!(convert(&db,&request).is_err());
    }

    /// 转成项目：要问客户的问题合成一条「我」的待办，不记成客户欠你的
    #[test]
    fn convert_questions_are_mine() {
        let dir = std::env::temp_dir().join(format!("nuttle-know-cv-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let (_rm, app) = (store::TempDir(dir.clone()), store::open(dir).unwrap());
        let db = app.db();
        let a = json!({ "requirement": "采图", "conclusion": "能做。", "points": [{ "point": "小红书采集", "verdict": "adapt", "basis": "已有", "refs": ["nuttle:xiaohongshu/note/1"], "effort_min": 3, "effort_max": 6 }],
            "questions": ["ERP 是哪套", "要多少张"], "risks": [], "internal": [] });
        let (_, body, _) = crate::assess::render_assessment(&db, &a).unwrap();
        let p = crate::pieces::save(&db, &json!({ "kind": "assess", "title": "需求评估：采图", "body": body }), "human").unwrap();
        let r = convert(&db, &json!({ "id": p["id"], "name": "采图", "points": [0] })).unwrap();
        let rows = store::rows(&db, "SELECT kind, owner, title FROM work_items WHERE project_id=?1 ORDER BY id", [r["project_id"].as_i64().unwrap()]).unwrap();
        let v: Vec<(String, String, String)> = rows.iter().map(|x| (x["kind"].as_str().unwrap().into(), x["owner"].as_str().unwrap().into(), x["title"].as_str().unwrap().into())).collect();
        assert_eq!(v, vec![("need".into(), "我".into(), "小红书采集".into()), ("todo".into(), "我".into(), "向客户确认评估中的 2 个问题".into())]);
    }

    /// 实际情况的写法：说法不一致先写；全验收已验证；没验收待验证；其余部分验证（TC-KN-02）
    #[test]
    fn situation_rules() {
        let it = |s: &str, off: Option<&str>| Item { id: 0, project: None, pname: String::new(), title: String::new(), status: s.into(), due: None, off: off.map(String::from) };
        let (a, b, c) = (it("accepted", None), it("delivered", Some("没看到图")), it("doing", None));
        assert_eq!(situation(&[&a, &b], 2).0, "客户说：没看到图");
        assert_eq!(situation(&[&a], 2).0, "已验证 · 客户已确认");
        assert_eq!(situation(&[&a, &c], 2).0, "部分验证 · 验收 1/2");
        assert_eq!(situation(&[&c, &c, &c], 2).0, "待验证 · 验收 0/3");
        assert_eq!(situation(&[], 2).0, "有可复用代码");
    }
}
