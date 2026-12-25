//! 首页「你」：画像 + 时间两屏。
//! - 时间屏只放事实：AI 会话时长（Claude Code / Codex 每条回复的时间，相邻两条隔不到 5 分钟算连着干）、几个时刻、提交数、身份、在跟的主题。
//! - 画像：本人发出的微信消息 + 时间统计 + 项目与提交标题，每周调一次用户配置的模型（同 Bot 的模型）。
//!   程序把关：每句的出处必须在原话或统计里找到原文，找不到整句不出；正文不出现别人的名字。
//! ponytail: 时长只读这台电脑上的会话记录，多设备合并等同步带上会话时间后再做

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use chrono::{Datelike, Local, TimeZone, Timelike};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, now};

/// 隔不到这么久算连着干
const GAP: i64 = 300;
/// 画像要的最少本人发言条数
const MIN_MSGS: i64 = 20;

/// 本周一 0 点（本地时间）
pub fn week_start(t: i64) -> i64 {
    let d = crate::quota::day_start(t);
    let wd = Local.timestamp_opt(d, 0).single().map(|x| x.weekday().num_days_from_monday() as i64).unwrap_or(0);
    let mut a = d;
    for _ in 0..wd {
        a = crate::quota::day_start(a - 3600);
    }
    a
}

fn hm(t: i64) -> String {
    Local.timestamp_opt(t, 0).single().map(|x| x.format("%H:%M").to_string()).unwrap_or_default()
}

const WD: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

fn wd(t: i64) -> &'static str {
    WD[Local.timestamp_opt(t, 0).single().map(|x| x.weekday().num_days_from_monday() as usize).unwrap_or(0)]
}

/// 时长写法：14 小时 07 分 / 42 分
pub fn dur(s: i64) -> String {
    let (h, m) = (s / 3600, s % 3600 / 60);
    if h > 0 { format!("{h} 小时 {m:02} 分") } else { format!("{m} 分") }
}

/// 时间段统计：连续段、每个钟点、每天、总时长。stamps 升序
pub fn spans(stamps: &[i64], a: i64) -> Value {
    let mut segs: Vec<(i64, i64)> = vec![];
    let (mut hours, mut days, mut total) = ([0i64; 24], [0i64; 7], 0i64);
    let a_day = Local.timestamp_opt(a, 0).single().map(|x| x.date_naive());
    for w in stamps.windows(2) {
        let g = w[1] - w[0];
        if g < GAP {
            total += g;
            if let Some(x) = Local.timestamp_opt(w[0], 0).single() {
                hours[x.hour() as usize] += g;
                let di = a_day.map(|d| (x.date_naive() - d).num_days()).unwrap_or(0);
                if (0..7).contains(&di) {
                    days[di as usize] += g;
                }
            }
        }
    }
    for &s in stamps {
        match segs.last_mut() {
            Some(l) if s - l.1 < GAP => l.1 = s,
            _ => segs.push((s, s)),
        }
    }
    segs.retain(|s| s.1 > s.0);
    let night: i64 = [22, 23, 0, 1].iter().map(|&h| hours[h]).sum();
    // 一天从早上 5 点算起：凌晨 1 点收工比晚上 11 点更晚
    let tod = |t: i64| Local.timestamp_opt(t - 5 * 3600, 0).single().map(|x| x.num_seconds_from_midnight() as i64).unwrap_or(0);
    let longest = segs.iter().max_by_key(|s| s.1 - s.0).copied();
    let earliest = segs.iter().min_by_key(|s| tod(s.0)).copied();
    let latest = segs.iter().max_by_key(|s| tod(s.1)).copied();
    json!({ "total": total, "hours": hours, "days": days, "night": night, "segs": segs.len(),
            "longest": longest.map(|s| json!([s.0, s.1])), "earliest": earliest.map(|s| json!([s.0, s.1])), "latest": latest.map(|s| json!([s.0, s.1])) })
}

/// 仓库最近一次引用变动：引用日志里最新的修改时间（提交、合并、拉取、别的工作区里提交都会写）；
/// 没有引用日志（子模块的 .git 是个文件）就是 None
fn touched(logs: &Path) -> Option<SystemTime> {
    std::fs::read_dir(logs).ok()?.flatten().filter_map(|e| e.metadata().ok().and_then(|m| if m.is_dir() { touched(&e.path()) } else { m.modified().ok() })).max()
}

/// 这段时间各项目目录的 git 提交：[(时间, 标题)] 与新加的设计稿（docs/html 下的 .html）数
fn commits(dirs: &[String], a: i64) -> (Vec<(i64, String)>, usize) {
    // (项目, 从哪一刻起) → (那时最近一次引用变动, git 的回答)
    static SEEN: Mutex<BTreeMap<(String, i64), (SystemTime, Vec<u8>)>> = Mutex::new(BTreeMap::new());
    let (mut out, mut designs) = (vec![], HashSet::new());
    // 几个项目同时问：一个 git 进程 40~120 ms，挨个等要半秒。仓库没有新提交就用上次的回答，不再起进程
    let logs: Vec<(&String, Vec<u8>)> = std::thread::scope(|s| {
        let runs: Vec<_> = dirs
            .iter()
            .filter(|d| Path::new(d).join(".git").exists())
            .map(|d| {
                s.spawn(move || {
                    let (key, at) = ((d.clone(), a), touched(&Path::new(d).join(".git/logs")));
                    if let Some((t, o)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
                        if at == Some(*t) {
                            return Some((d, o.clone()));
                        }
                    }
                    let mut c = std::process::Command::new("git");
                    c.args(["-C", d, "log", "--all", &format!("--since=@{a}"), "--format=\u{1}%ct\t%s", "--name-status"]);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                    }
                    let o = c.output().ok()?;
                    if let Some(t) = at.filter(|_| o.status.success()) {
                        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                        seen.retain(|k, _| k.1 > a - 8 * 86400);
                        seen.insert(key, (t, o.stdout.clone()));
                    }
                    Some((d, o.stdout))
                })
            })
            .collect();
        runs.into_iter().filter_map(|r| r.join().ok().flatten()).collect()
    });
    for (d, o) in logs {
        for l in String::from_utf8_lossy(&o).lines() {
            if let Some(x) = l.strip_prefix('\u{1}') {
                let (t, s) = x.split_once('\t').unwrap_or((x, ""));
                out.push((t.parse().unwrap_or(0), s.to_string()));
            } else if let Some(f) = l.strip_prefix("A\t").filter(|f| f.starts_with("docs/html/") && f.ends_with(".html")) {
                designs.insert(format!("{d}/{f}"));
            }
        }
    }
    out.sort_by_key(|c| c.0);
    out.dedup();
    (out, designs.len())
}

fn n(db: &Connection, sql: &str, p: impl rusqlite::Params) -> i64 {
    db.query_row(sql, p, |r| r.get::<_, i64>(0)).unwrap_or(0)
}

/// 本人发出的消息（最近的在后）：[(时间, 正文)]
fn self_msgs(db: &Connection, since: i64, limit: i64) -> Vec<(i64, String)> {
    let mut v: Vec<(i64, String)> = db
        .prepare(
            "SELECT CAST(json_extract(data,'$.create_time') AS INTEGER) t, json_extract(data,'$.content') FROM entities \
             WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.self')=1 AND COALESCE(json_extract(data,'$.type'),'文本')='文本' \
             AND CAST(json_extract(data,'$.create_time') AS INTEGER) >= ?1 AND length(json_extract(data,'$.content')) >= 4 ORDER BY t DESC LIMIT ?2",
        )
        .and_then(|mut st| st.query_map(rusqlite::params![since, limit], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect())
        .unwrap_or_default();
    v.reverse();
    v
}

/// 慢的那部分（读会话记录、跑 git），在库锁外收集
pub struct Raw {
    a: i64,
    stamps: Vec<i64>,
    cs: Vec<(i64, String)>,
    designs: usize,
}

fn dirs(db: &Connection) -> Vec<String> {
    db.prepare("SELECT dir FROM agent_projects").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).unwrap_or_default()
}

/// 只短暂取一次库锁读项目目录；在阻塞线程里调
pub fn raw(app: &crate::store::Shared, range: &str) -> Raw {
    let t = now();
    let a = if range == "today" { crate::quota::day_start(t) } else { week_start(t) };
    let dirs = dirs(&app.db());
    let stamps = crate::quota::activity(&app.data, t).into_iter().filter(|&s| s >= a).collect();
    let (cs, designs) = commits(&dirs, a);
    Raw { a, stamps, cs, designs }
}

/// 在阻塞线程里跑（不占异步工作线程）
async fn off<T: Send + 'static>(app: &crate::store::Shared, f: impl FnOnce(&crate::store::Shared) -> T + Send + 'static) -> T {
    let a = app.clone();
    match tokio::task::spawn_blocking(move || f(&a)).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// 时间屏（range = today / week）
pub fn time(db: &Connection, range: &str, r: &Raw) -> Value {
    let t = now();
    let (a, cs, designs) = (r.a, &r.cs, r.designs);
    let sp = spans(&r.stamps, a);
    let total = sp["total"].as_i64().unwrap_or(0);
    // 这周的几个时刻：最长一口气、最早开工、最晚收工、最后一次提交
    let seg = |k: &str| sp[k].as_array().map(|x| (x[0].as_i64().unwrap_or(0), x[1].as_i64().unwrap_or(0)));
    let mut moments = vec![];
    if let Some((s, e)) = seg("longest") {
        moments.push(json!({ "k": "long", "at": format!("{} {}", wd(s), hm(s)), "t": format!("开始一口气干到 {}，{}", hm(e), dur(e - s)) }));
    }
    if let Some((s, _)) = seg("earliest") {
        moments.push(json!({ "k": "early", "at": format!("{} {}", wd(s), hm(s)), "t": "最早开工" }));
    }
    if let Some((_, e)) = seg("latest") {
        let h = Local.timestamp_opt(e, 0).single().map(|x| x.hour()).unwrap_or(12);
        moments.push(json!({ "k": "late", "at": format!("{} {}", wd(e), hm(e)), "t": "最晚收工", "hot": !(5..22).contains(&h) }));
    }
    if let Some((ct, s)) = cs.last() {
        moments.push(json!({ "k": "commit", "at": format!("{} {}", wd(*ct), hm(*ct)), "t": format!("最后一次提交：{s}") }));
    }
    // 你是：每个身份一个实数做依据，没有不出
    let mut who = vec![];
    if total > 0 || !cs.is_empty() {
        let b = [(total > 0).then(|| format!("AI 会话 {}", dur(total))), (!cs.is_empty()).then(|| format!("{} 次提交", cs.len()))];
        who.push(json!({ "k": "dev", "name": "开发者", "why": b.into_iter().flatten().collect::<Vec<_>>().join("，") }));
    }
    let pj = n(db, "SELECT COUNT(*) FROM work_projects WHERE status='active'", []);
    let needs = n(db, "SELECT COUNT(*) FROM work_items WHERE kind='need' AND created >= ?1", [a]);
    if pj > 0 {
        who.push(json!({ "k": "pm", "name": "接活的人", "why": format!("跟进 {pj} 个项目{}", if needs > 0 { format!("，记下 {needs} 条需求") } else { String::new() }) }));
    }
    let said = n(db, "SELECT COUNT(*) FROM entities WHERE platform='wechat-local' AND kind='message' AND first_seen >= ?1 - 86400 AND json_extract(data,'$.self')=1 AND CAST(json_extract(data,'$.create_time') AS INTEGER) >= ?1", [a]);
    if said > 0 {
        who.push(json!({ "k": "talk", "name": "群里回话的人", "why": format!("在微信里发了 {said} 条") }));
    }
    let (plat, seen): (String, i64) = db
        .query_row("SELECT platform, COUNT(*) FROM entities WHERE first_seen >= ?1 AND platform <> 'wechat-local' GROUP BY platform ORDER BY 2 DESC LIMIT 1", [a], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap_or_default();
    if seen > 0 {
        let all = n(db, "SELECT COUNT(*) FROM entities WHERE first_seen >= ?1 AND platform <> 'wechat-local'", [a]);
        who.push(json!({ "k": "read", "name": "内容研究者", "why": format!("看过的内容收进 {all} 条，最多来自{}", crate::quota::plat_name(&plat)) }));
    }
    let topics: Vec<Value> = db
        .prepare("SELECT t.name, COUNT(l.topic_id) c FROM kb_topics t JOIN kb_links l ON l.topic_id=t.id AND l.removed=0 GROUP BY t.id ORDER BY c DESC LIMIT 5")
        .and_then(|mut st| st.query_map([], |r| Ok(json!({ "name": r.get::<_, String>(0)?, "n": r.get::<_, i64>(1)? })))?.collect())
        .unwrap_or_default();
    if !topics.is_empty() {
        let tn = n(db, "SELECT COUNT(*) FROM kb_topics", []);
        who.push(json!({ "k": "kb", "name": "知识整理者", "why": format!("在跟 {tn} 个主题") }));
    }
    // 每天一行：本周从周一到今天
    let days_n = if range == "today" { 1 } else { (Local.timestamp_opt(t, 0).single().map(|x| x.weekday().num_days_from_monday()).unwrap_or(0) + 1) as usize };
    json!({ "range": range, "from": a, "total": total, "hours": sp["hours"], "days": sp["days"].as_array().map(|d| d[..days_n].to_vec()).unwrap_or_default(),
            "night": sp["night"], "moments": moments, "commits": cs.len(), "designs": designs,
            "longest": seg("longest").map(|(s, e)| json!({ "s": e - s, "at": format!("{}{}", wd(s), if Local.timestamp_opt(s, 0).single().map(|x| x.hour() >= 18).unwrap_or(false) { "晚" } else { "" }) })),
            "who": who.into_iter().take(5).collect::<Vec<_>>(), "topics": topics })
}

// ---------------- 画像 ----------------

const KEY: &str = "me_portrait";
const AVOID: &str = "me_avoid";

pub fn stored(db: &Connection) -> Option<Value> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "")).ok().filter(|p| p["week"].as_i64() == Some(week_start(now())))
}

/// 画像屏出不出现：配了模型、登录了、本人发言够数
pub fn can(db: &Connection) -> bool {
    crate::llm::bot_cfg(db).is_ok() && n(db, "SELECT COUNT(*) FROM (SELECT 1 FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.self')=1 LIMIT ?1)", [MIN_MSGS]) >= MIN_MSGS
}

/// 去掉空白与标点后比较（原话里常有换行、表情码）
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// 喂给模型和核对用的材料
pub struct Ctx {
    msgs: Vec<String>,
    /// 统计：编号 → 原文
    stats: Vec<(String, String)>,
    /// 别人的名字（正文里出现就整句不出）
    names: Vec<String>,
    projects: Vec<String>,
    commits: Vec<String>,
    avoid: Vec<String>,
}

pub fn ctx(db: &Connection, r: &Raw) -> Ctx {
    let t = now();
    let msgs: Vec<String> = self_msgs(db, t - 60 * 86400, 200).into_iter().map(|m| m.1).collect();
    let tm = time(db, "week", r);
    let mut stats = vec![];
    let total = tm["total"].as_i64().unwrap_or(0);
    if total > 0 {
        stats.push(format!("这周在 AI 会话里干了 {}", dur(total)));
        let night = tm["night"].as_i64().unwrap_or(0);
        if night > 0 {
            stats.push(format!("这周 {}% 的活在晚上 10 点以后", night * 100 / total));
        }
    }
    if let Some(l) = tm["longest"].as_object() {
        stats.push(format!("最长一口气 {}（{}）", dur(l["s"].as_i64().unwrap_or(0)), l["at"].as_str().unwrap_or("")));
    }
    for m in tm["moments"].as_array().into_iter().flatten().filter(|m| m["k"] == "late") {
        stats.push(format!("这周最晚 {} 收工", m["at"].as_str().unwrap_or("")));
    }
    if tm["commits"].as_i64().unwrap_or(0) > 0 {
        stats.push(format!("这周 {} 次提交", tm["commits"]));
    }
    let stats = stats.into_iter().enumerate().map(|(i, s)| (format!("S{}", i + 1), s)).collect();
    let col = |sql: &str| -> Vec<String> { db.prepare(sql).and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect()).unwrap_or_default() };
    let mut names = col(
        "SELECT DISTINCT json_extract(data,'$.nickname') FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.self') IS NOT 1 \
         AND CAST(json_extract(data,'$.create_time') AS INTEGER) >= strftime('%s','now','-90 days') AND json_extract(data,'$.nickname') IS NOT NULL",
    );
    names.extend(col("SELECT asker FROM work_items UNION SELECT owner FROM work_items UNION SELECT name FROM work_convos UNION SELECT name FROM work_projects"));
    names.extend(col("SELECT json_extract(data,'$.title') FROM entities WHERE platform='wechat-local' AND kind='chat' AND json_extract(data,'$.title') IS NOT NULL"));
    names.retain(|x| x.chars().count() >= 2 && x != "我");
    names.sort();
    names.dedup();
    let projects = col("SELECT name FROM work_projects WHERE status='active' UNION SELECT name FROM agent_projects");
    let commits = r.cs.iter().rev().take(40).map(|c| c.1.clone()).collect();
    let avoid = serde_json::from_str(&store::setting(db, AVOID, "[]")).unwrap_or_default();
    Ctx { msgs, stats, names, projects, commits, avoid }
}

// 关于我：人物称号 = 个人内核 + 时代表达 + 风格。
// 先从多条真实行为找内核，再配用户看得懂的时代说法；不按花费 / 熬夜 / 工具价格定高低，有使用依据才用某个工具名。
const SYS: &str = "你是囤囤鼠，这个人电脑里的小伙伴。根据他最近自己发出去的消息和使用统计，给他写一张「人物侧写」，让他觉得「它懂我，还把我说得挺好」。\n\
写法：先从多条真实行为和原话里找出人物内核，再给它配上 AI 时代工作现场的说法（工具、模型、Token、额度、上下文、Agent 等，他看得懂的才用），最后选一种风格来写：温暖 / 嘴替吐槽 / 时代自嘲。可以友善美化、反差、自嘲，不写成行为审计表，也不只端着夸。\n\
要求（全文用「你」称呼他）：\n\
1. kernel：人物内核，4～6 个字，如「较真推进型」。\n\
2. title：人物称号，4～10 个字，有时代感。只有消息或统计里真有对应工具的使用依据时才用 Claude、Codex 这类工具名；不按 Token 花费、熬夜时长、工具价格定高低，称号不是等级。\n\
3. style：这次用的风格，温暖 / 吐槽 / 自嘲 三选一。\n\
4. story：2～3 段，每段 1～3 句、每句不超过 30 字；写具体细节，说到心里，不说教，禁止「加班到几点」「辛苦了」「注意休息」这类谁都能说的话。\n\
5. gold：一句值得分享的金句，不超过 36 字。\n\
6. src：story 的出处，1～2 条，元素是 {\"q\":\"原话里一字不差的一段\"} 或 {\"s\":\"统计编号如 S2\"}；原话必须从下面的消息里原样摘，不能改字。\n\
7. traits：最多 3 个原话撑得住的小特点，每个 {name: 2～5 个字, quote: 一字不差的原话}；没把握就少写，不凑数。\n\
8. share：分享图上的第一人称一句（「我……」）。\n\
9. 全文不出现任何别人的名字、群名、客户名、项目名；不编造经历、数字、Token 用量、订阅等级或交付成果。\n\
只输出 JSON：{\"kernel\":\"\",\"title\":\"\",\"style\":\"\",\"story\":[],\"gold\":\"\",\"src\":[],\"traits\":[],\"share\":\"\"}";

// 时代表达词库：原创候选（不是网上现成热梗），按人物内核挑或仿写。改词时写上核实日期与来源，过时的删掉（定，来源：本方案称号表；
// 词汇语境参考 NVIDIA「AI factories」的 Token 生产隐喻、人民日报海外版 词元 / 个人助手报道——只证明说法有语境，不证明是热词）
const ERA: &[(&str, &str)] = &[
    ("反复检查真实体验", "赛博验收官"),
    ("把多个 AI 组织起来推进", "Token 包工头"),
    ("使用 Codex 并持续复核返工", "Codex 的返工甲方"),
    ("自动化仍需人工救场", "全自动流程的人工兜底"),
    ("维护 Claude 会话 / 上下文", "Claude 续命师、上下文接生员"),
    ("核算模型成本与效果", "额度精算师"),
    ("经常在不同模型间分工", "多模型项目经理"),
    ("关注 AI 变化也坚持落地", "AI 浪潮里的本地维修工"),
];

fn input(c: &Ctx, extra: &str) -> String {
    let mut s = String::from("【他自己发出去的消息（最近的在后）】\n");
    for m in &c.msgs {
        s.push_str(&format!("- {}\n", crate::insights::cut(&m.replace('\n', " "), 200)));
    }
    s.push_str("\n【统计】\n");
    for (k, v) in &c.stats {
        s.push_str(&format!("{k}：{v}\n"));
    }
    if !c.projects.is_empty() {
        s.push_str(&format!("\n【在做的项目（只作背景，不要写进画像）】{}\n", c.projects.join("、")));
    }
    if !c.commits.is_empty() {
        s.push_str(&format!("\n【这周的提交标题（背景）】\n{}\n", c.commits.join("\n")));
    }
    if !c.avoid.is_empty() {
        s.push_str(&format!("\n【他说过「不像我」的说法和理由，避开同类，理由要照着改】\n{}\n", c.avoid.join("\n")));
    }
    s.push_str("\n【可参考的时代称号（内核 → 称号）】\n");
    for (k, t) in ERA {
        s.push_str(&format!("{k} → {t}\n"));
    }
    s.push_str(extra);
    s
}

/// 出处核对：原话必须原样在本人消息里、统计编号必须存在、原话里不带别人名字；返回换成原文的出处，有一条不对就 None
fn check_src(c: &Ctx, src: &Value) -> Option<Vec<Value>> {
    let all: Vec<String> = c.msgs.iter().map(|m| norm(m)).collect();
    let v: Vec<Value> = src.as_array()?.iter().map(|x| {
        if let Some(q) = x["q"].as_str() {
            let k = norm(q);
            (k.chars().count() >= 4 && all.iter().any(|m| m.contains(&k)) && !named(c, q)).then(|| json!({ "q": q }))
        } else {
            let id = x["s"].as_str()?;
            c.stats.iter().find(|(k, _)| k == id).map(|(_, s)| json!({ "s": s }))
        }
    }).collect::<Option<Vec<_>>>()?;
    // 预览里一句话后面最多跟两条出处
    (!v.is_empty()).then(|| v.into_iter().take(2).collect())
}

fn named(c: &Ctx, s: &str) -> bool {
    c.names.iter().any(|x| s.contains(x.as_str()))
}

const CLICHE: &[&str] = &["加班到", "辛苦了", "注意休息", "早点休息", "别太累"];

fn ok_text(c: &Ctx, s: &str) -> bool {
    !s.trim().is_empty() && !named(c, s) && !CLICHE.iter().any(|x| s.contains(x))
}

/// 模型给的画像过一遍：称号、金句、正文出处不过整张作废（返回错因）；正文里单段不过就去掉那段，小特点不过就去掉那条
pub fn vet(c: &Ctx, p: &Value) -> Result<Value, String> {
    let title = p["title"].as_str().unwrap_or("");
    let gold = p["gold"].as_str().unwrap_or("");
    if !ok_text(c, title) {
        return Err(format!("称号不合格：{title}"));
    }
    if !ok_text(c, gold) {
        return Err("金句带了别人的名字或套话".into());
    }
    let story: Vec<&str> = p["story"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).filter(|x| ok_text(c, x)).take(3).collect();
    if story.is_empty() {
        return Err("正文是空的，或每段都带了别人的名字 / 套话".into());
    }
    let src = check_src(c, &p["src"]).ok_or("正文的出处在原话或统计中未找到")?;
    let kernel = p["kernel"].as_str().filter(|x| ok_text(c, x)).unwrap_or("");
    let style = p["style"].as_str().filter(|x| ["温暖", "吐槽", "自嘲"].contains(x)).unwrap_or("温暖");
    let mut out = json!({ "kernel": kernel, "title": title, "style": style, "story": story, "gold": gold, "src": src });
    let traits: Vec<Value> = p["traits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t["name"].as_str().filter(|x| ok_text(c, x) && x.chars().count() <= 6)?;
            let q = t["quote"].as_str()?;
            check_src(c, &json!([{ "q": q }]))?;
            Some(json!({ "name": name, "quote": q }))
        })
        .take(3)
        .collect();
    out["traits"] = json!(traits);
    let share = p["share"].as_str().filter(|s| ok_text(c, s)).unwrap_or(gold);
    out["share"] = json!(share);
    Ok(out)
}

/// 生成（act = new）或只换主句（act = line）；模型的话过不了核对就带着错因再要一次
pub async fn generate(app: &crate::store::Shared, act: &str) -> Result<Value, String> {
    let (cfg, c, old) = off(app, |a| {
        let r = raw(a, "week");
        let db = a.db();
        (crate::llm::bot_cfg(&db), ctx(&db, &r), stored(&db))
    })
    .await;
    let cfg = cfg?;
    if (c.msgs.len() as i64) < MIN_MSGS {
        return Err("已发送的微信消息过少，读入聊天后重试".into());
    }
    let extra = match (&old, act) {
        // 换一种表达：人物内核不变，称号、正文、金句整套换风格
        (Some(p), "line") => format!("\n【换一种表达】人物内核「{}」不变；现在是「{}」（{}风格），称号、正文、金句整套换成另一种风格重写。\n", p["kernel"].as_str().unwrap_or(""), p["title"].as_str().unwrap_or(""), p["style"].as_str().unwrap_or("")),
        _ => String::new(),
    };
    let mut why = String::new();
    for _ in 0..2 {
        let more = if why.is_empty() { String::new() } else { format!("\n【上一次没通过核对：{why}。原话必须一字不差地摘，别带别人的名字】\n") };
        let txt = crate::llm::chat(&cfg, &cfg.model, SYS, &input(&c, &(extra.clone() + &more))).await?;
        let p = match crate::insights::parse_json(&txt) {
            Ok(p) => p,
            Err(e) => {
                why = e;
                continue;
            }
        };
        match vet(&c, &p) {
            Ok(mut v) => {
                v["week"] = json!(week_start(now()));
                v["at"] = json!(now());
                v["seed"] = json!(week_start(now()) / 86400 % 997);
                let s = v.to_string();
                store::with_db(app, move |db| store::set_setting(db, KEY, &s)).await.map_err(|e| e.to_string())?;
                return Ok(v);
            }
            Err(e) => why = e,
        }
    }
    Err(format!("画像生成失败：{why}"))
}

/// 「不像我」：记下这张的称号、金句和用户说的理由，以后生成都避开（最多留 30 条）；标记后下次「new」会重写
pub fn not_me(db: &Connection, why: &str) -> rusqlite::Result<()> {
    let Some(p) = stored(db) else { return Ok(()) };
    let mut v: Vec<String> = serde_json::from_str(&store::setting(db, AVOID, "[]")).unwrap_or_default();
    let why = if why.trim().is_empty() { String::new() } else { format!("（他说：{}）", why.trim().chars().take(200).collect::<String>()) };
    v.push(format!("{}：{}{why}", p["title"].as_str().unwrap_or(""), p["gold"].as_str().unwrap_or("")));
    let skip = v.len().saturating_sub(30);
    store::set_setting(db, AVOID, &json!(v[skip..]).to_string())?;
    let mut p = p;
    p["not_me"] = json!(true);
    store::set_setting(db, KEY, &p.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c() -> Ctx {
        Ctx {
            msgs: vec!["你直接问，可以把我截图发过去，说同事问好了".into(), "都是验证阶段，全部都淘宝买的[捂脸]".into(), "张三那边明天再说".into()],
            stats: vec![("S1".into(), "这周 42% 的活在晚上 10 点以后".into())],
            names: vec!["张三".into()],
            projects: vec![],
            commits: vec![],
            avoid: vec![],
        }
    }

    /// 出处必须原样能找到；带别人名字、套话的句子不出；统计编号换成原文（TC-ME-01）
    #[test]
    fn vet_checks_sources_and_names() {
        let ok = json!({ "kernel": "先跑起来型", "title": "赛博验收官", "style": "吐槽", "story": ["你总是先替别人铺路，", "张三说你墨迹", "自己那条半夜修。"], "gold": "模型变强了，最后一道关还是你。",
            "src": [{ "q": "可以把我截图发过去" }, { "s": "S1" }],
            "traits": [{ "name": "先跑起来", "quote": "全部都淘宝买的" }, { "name": "编的", "quote": "我没说过这句话" }, { "name": "点名", "quote": "张三那边明天再说" }],
            "share": "我习惯先把路替别人铺好" });
        let v = vet(&c(), &ok).unwrap();
        assert_eq!(v["src"][1]["s"], "这周 42% 的活在晚上 10 点以后");
        assert_eq!(v["story"].as_array().unwrap().len(), 2, "带别人名字的那段不出");
        assert_eq!(v["traits"].as_array().unwrap().len(), 1, "编的原话和带名字的原话都去掉");
        assert_eq!(v["style"], "吐槽");
        let bad = json!({ "title": "工匠", "story": ["你"], "gold": "我", "src": [{ "q": "淘宝" }] });
        assert!(vet(&c(), &bad).is_err(), "原话太短（不到 4 个字）不算出处");
        let bad2 = json!({ "title": "工匠", "story": ["你"], "gold": "我", "src": [{ "s": "S9" }] });
        assert!(vet(&c(), &bad2).is_err());
        let bad3 = json!({ "title": "工匠", "story": ["辛苦了"], "gold": "我", "src": [{ "s": "S1" }] });
        assert!(vet(&c(), &bad3).is_err(), "正文全是套话整张不出");
    }

    /// 隔不到 5 分钟算连着；一段的时长落在开始那一刻的钟点；最晚收工按「一天从早上 5 点算」（TC-ME-02）
    #[test]
    fn spans_merge_and_bucket() {
        let a = Local.with_ymd_and_hms(2026, 11, 9, 0, 0, 0).unwrap().timestamp();
        let h = |d: i64, hh: i64, mm: i64| a + d * 86400 + hh * 3600 + mm * 60;
        let s = vec![h(0, 9, 0), h(0, 9, 4), h(0, 9, 8), h(0, 10, 0), h(1, 23, 50), h(1, 23, 54), h(2, 0, 58), h(2, 1, 2)];
        let v = spans(&s, a);
        assert_eq!(v["total"], 8 * 60 + 4 * 60 + 4 * 60);
        assert_eq!(v["hours"][9], 480);
        assert_eq!(v["days"][0], 480);
        assert_eq!(v["night"], 480);
        assert_eq!(v["segs"], 3);
        assert_eq!(v["latest"][1], h(2, 1, 2), "凌晨 1 点收工比 23 点晚");
        assert_eq!(v["earliest"][0], h(0, 9, 0));
    }
}
