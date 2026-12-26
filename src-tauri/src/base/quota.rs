//! 用量与订阅额度（确认）：
//! 手机会话页右上角的用量卡片要的三块——订阅额度、今天 / 近 7 天 token、约合费用。
//! - Claude 额度：Claude Code 流式输出的 `rate_limit_event`（本机实测带 5 小时 / 7 天用到几成与重置时间）。
//!   囤囤鼠开的会话每轮都带，记下最新一条（存设置，重启不丢）；手机点「现在读一次」才单独起一次最小的调用（Haiku，会用掉一点额度）。不在后台轮询。
//! - Claude token：本机 `~/.claude/projects/**/*.jsonl` 每条回复的 usage，按消息编号去重；按文件记读到哪，只读新增的部分（重启也接着读，见 scan）。
//! - 约合费用：Anthropic 官方价目（platform.claude.com 价目页，读），美元；订阅不按这个扣费。
//! - Codex 额度：app-server `account/rateLimits/read`（Windows 实测 Pro：只有周窗口 primary，`rateLimits` 与 `rateLimitsByLimitId.codex` 是同一份，按窗口去重）。
//! - Codex token：`~/.codex/sessions/**/*.jsonl` 的 `token_count`（每轮 `last_token_usage`；input 含缓存读，要减掉；同一轮会重发，按累计总数去重）。
//! - Gemini（Antigravity，命令 agy）额度：`agy usage --json`（1.5.27 实测：Gemini 一组、Claude / GPT 一组，各有周与 5 小时两个窗口，给的是剩余比例）。
//! - Gemini（Antigravity）token：`~/.gemini/antigravity-cli/conversations/*.db`，每个会话一个 SQLite，见 agy_step。

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Seek};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{Local, TimeZone};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::store::{self, now, Shared};

/// 每百万 token 美元：输入、写缓存 5 分钟、写缓存 1 小时、缓存读、输出。Haiku 5.5 按 10 万以内的价
const PRICES: &[(&str, [f64; 5])] = &[
    ("claude-fable-5-1", [10.0, 12.5, 20.0, 0.25, 50.0]),
    ("claude-mythos-5-1", [10.0, 12.5, 20.0, 0.25, 50.0]),
    ("claude-fable-5", [10.0, 12.5, 20.0, 1.0, 50.0]),
    ("claude-opus-5-5", [4.0, 5.0, 8.0, 0.20, 20.0]),
    ("claude-opus-5", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-8", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-7", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-6", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-sonnet-5-5", [2.0, 2.5, 4.0, 0.10, 10.0]),
    ("claude-sonnet-5", [2.0, 2.5, 4.0, 0.20, 10.0]),
    ("claude-sonnet-4-6", [3.0, 3.75, 6.0, 0.30, 15.0]),
    ("claude-haiku-5-5", [0.10, 0.125, 0.20, 0.01, 0.50]),
    // Codex（OpenAI 美元价，查）：gpt-6-astra 输入 $10、写缓存 $12.5、缓存读 $1、输出 $50（发布页与多个价目站一致）；
    // gpt-5.6-luna 7-30 降价后 $0.20 / $0.02 / $1.20（第三方来源），写缓存价没查到，按输入价算。
    // ponytail: 不算 272K 以上长上下文的加价，单轮输入超 27 万 token 时偏低
    ("gpt-6-astra", [10.0, 12.5, 12.5, 1.0, 50.0]),
    ("gpt-5.6-luna", [0.20, 0.20, 0.20, 0.02, 1.20]),
];

fn price(model: &str) -> Option<[f64; 5]> {
    PRICES.iter().find(|(m, _)| *m == model).map(|(_, p)| *p)
}

/// 一条回复的用量：时间、模型、[输入, 写缓存 5 分钟, 写缓存 1 小时, 缓存读, 输出]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Rec {
    at: i64,
    model: String,
    n: [u64; 5],
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct FileScan {
    offset: u64,
    /// Codex：这个文件最近一次 turn_context 的模型（增量读时接着用）
    model: String,
    seen: HashSet<String>,
    recs: Vec<Rec>,
}

type Files = HashMap<PathBuf, FileScan>;
/// 第一项：上次存盘时一共读到了多少字节
type Scans = Mutex<Option<(u64, Files)>>;
static SCANS: Scans = Mutex::new(None);
static CODEX_SCANS: Scans = Mutex::new(None);

/// 一行 jsonl → 一条用量（没有 usage 的、合成的都跳过）；返回去重用的键
fn parse_line(l: &str) -> Option<(String, Rec)> {
    if !l.contains("\"usage\"") {
        return None;
    }
    let v: Value = serde_json::from_str(l).ok()?;
    let m = &v["message"];
    let u = &m["usage"];
    let model = m["model"].as_str()?;
    if !u.is_object() || model.starts_with('<') {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?).ok()?.timestamp();
    let key = format!("{}|{}", m["id"].as_str().unwrap_or(""), v["requestId"].as_str().unwrap_or(""));
    let g = |x: &Value| x.as_u64().unwrap_or(0);
    let cc = &u["cache_creation"];
    let (w5, w1) = if cc.is_object() { (g(&cc["ephemeral_5m_input_tokens"]), g(&cc["ephemeral_1h_input_tokens"])) } else { (g(&u["cache_creation_input_tokens"]), 0) };
    Some((key, Rec { at, model: model.to_string(), n: [g(&u["input_tokens"]), w5, w1, g(&u["cache_read_input_tokens"]), g(&u["output_tokens"])] }))
}

/// Codex 一行：turn_context 记下模型；token_count 的 last_token_usage 是这一轮的用量。
/// input_tokens 含缓存读（和 Claude 相反），减掉才是没走缓存的；同一轮会重发（实测 425 条里 4 条），按累计总数去重
fn parse_codex(l: &str, model: &mut String) -> Option<(String, Rec)> {
    if !l.contains("\"turn_context\"") && !l.contains("\"token_count\"") {
        return None;
    }
    let v: Value = serde_json::from_str(l).ok()?;
    let p = &v["payload"];
    if v["type"] == "turn_context" {
        if let Some(m) = p["model"].as_str() {
            *model = m.to_string();
        }
        return None;
    }
    let info = &p["info"];
    let u = &info["last_token_usage"];
    if p["type"] != "token_count" || !u.is_object() {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?).ok()?.timestamp();
    let g = |x: &Value| x.as_u64().unwrap_or(0);
    let cached = g(&u["cached_input_tokens"]);
    let n = [g(&u["input_tokens"]).saturating_sub(cached), g(&u["cache_write_input_tokens"]), 0, cached, g(&u["output_tokens"])];
    Some((info["total_token_usage"]["total_tokens"].to_string(), Rec { at, model: model.clone(), n }))
}

fn jsonl_files(dir: &Path, since: i64, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            jsonl_files(&p, since, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            let mt = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            if mt >= since {
                out.push(p);
            }
        }
    }
}

/// 读新增的部分；文件变短了（被改写）从头读
fn scan_file(p: &Path, s: &mut FileScan, codex: bool) {
    let Ok(mut f) = std::fs::File::open(p) else { return };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < s.offset {
        *s = FileScan::default();
    }
    if len == s.offset || f.seek(std::io::SeekFrom::Start(s.offset)).is_err() {
        return;
    }
    let mut r = std::io::BufReader::new(f);
    let mut line = String::new();
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                // 写到一半的最后一行先不算，下次从它开头读
                if !line.ends_with('\n') {
                    break;
                }
                s.offset += n as u64;
                let got = if codex { parse_codex(&line, &mut s.model) } else { parse_line(&line) };
                if let Some((k, rec)) = got {
                    if s.seen.insert(k) {
                        s.recs.push(rec);
                    }
                }
            }
        }
    }
}

pub(crate) fn day_start(t: i64) -> i64 {
    let d = Local.timestamp_opt(t, 0).single().map(|x| x.date_naive()).unwrap_or_default();
    Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default()).single().map(|x| x.timestamp()).unwrap_or(t - 86400)
}

/// 汇总：输入（含写缓存）、缓存读、输出、约合美元；有不在价目表里的模型时 cost 只算认得的
fn sum<'a>(recs: impl Iterator<Item = &'a Rec>) -> Value {
    let (mut inp, mut read, mut out, mut cost, mut unpriced) = (0u64, 0u64, 0u64, 0f64, false);
    for r in recs {
        inp += r.n[0] + r.n[1] + r.n[2];
        read += r.n[3];
        out += r.n[4];
        match price(&r.model) {
            Some(p) => cost += r.n.iter().zip(p).map(|(n, p)| *n as f64 * p).sum::<f64>() / 1e6,
            None => unpriced = true,
        }
    }
    json!({ "in": inp, "read": read, "out": out, "cost": (cost * 100.0).round() / 100.0, "unpriced": unpriced })
}

/// 今天、近 7 天的 token（读本机记录）；近 7 天 = 今天和前 6 个整天，和按天的柱子（daily：{d: "11-03", cost}，旧的在前）对得上
/// 近 7 天（今天和前 6 个整天）的记录文件读到最新；返回锁住的扫描表。
/// 读过的部分在 data 里存一份（每家一个文件，只有编号和数字），重启接着读：
/// 本机一周的记录 5.5 GB，每次启动后从头读要 42 秒，这段时间用量圆环是空的（2026-12-26 实测）
fn scan<'a>(scans: &'a Scans, root: &Path, week: i64, codex: bool, data: &Path) -> std::sync::MutexGuard<'a, Option<(u64, Files)>> {
    // 新读了这么多才存一次；没赶上存的，下次启动多读这一点
    const EVERY: u64 = if cfg!(test) { 1 } else { 16 << 20 };
    let read_to = |m: &Files| m.values().map(|s| s.offset).sum::<u64>();
    let kept = data.join(if codex { "usage-codex.json" } else { "usage-claude.json" });
    let mut files = vec![];
    jsonl_files(root, week, &mut files);
    let mut g = scans.lock().unwrap_or_else(|e| e.into_inner());
    let (saved, m) = g.get_or_insert_with(|| {
        // 没有、写了一半、格式变了：都当没存过，从头读
        let m: Files = std::fs::read(&kept).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        (read_to(&m), m)
    });
    m.retain(|p, _| files.contains(p));
    for p in &files {
        scan_file(p, m.entry(p.clone()).or_default(), codex);
    }
    let at = read_to(m);
    if at.abs_diff(*saved) >= EVERY {
        for s in m.values_mut() {
            s.recs.retain(|r| r.at >= week);
        }
        match serde_json::to_vec(m).map_err(std::io::Error::from).and_then(|b| std::fs::write(&kept, b)) {
            Ok(()) => *saved = at,
            Err(e) => crate::elog!("[nuttle] 用量读到哪没存上，下次启动要从头读：{e}"),
        }
    }
    g
}

fn tokens(scans: &Scans, root: &Path, t: i64, codex: bool, data: &Path) -> Value {
    let today = day_start(t);
    let week = day_start(today - 6 * 86400 + 3600);
    let g = scan(scans, root, week, codex, data);
    roll(g.iter().flat_map(|k| k.1.values()).flat_map(|s| s.recs.iter()).filter(|r| r.at >= week).collect(), today, week)
}

fn roll(all: Vec<&Rec>, today: i64, week: i64) -> Value {
    // 每天的起点按本地日历一天天往后找（跨夏令时也不错位）
    let mut starts = vec![week];
    while starts.len() < 7 {
        starts.push(day_start(starts[starts.len() - 1] + 86400 + 3600));
    }
    let daily: Vec<Value> = starts
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            let b = starts.get(i + 1).copied().unwrap_or(i64::MAX);
            let d = Local.timestamp_opt(a, 0).single().map(|x| x.format("%m-%d").to_string()).unwrap_or_default();
            let x = sum(all.iter().copied().filter(|r| r.at >= a && r.at < b));
            let tok = x["in"].as_u64().unwrap_or(0) + x["read"].as_u64().unwrap_or(0) + x["out"].as_u64().unwrap_or(0);
            json!({ "d": d, "cost": x["cost"], "tok": tok })
        })
        .collect();
    json!({ "today": sum(all.iter().copied().filter(|r| r.at >= today)), "week": sum(all.iter().copied()), "daily": daily })
}

/// 首页「你」的时间屏：近 7 天 Claude Code 与 Codex 每条回复的时间（秒，升序去重），和用量同一份扫描
pub fn activity(data: &Path, t: i64) -> Vec<i64> {
    let week = day_start(day_start(t) - 6 * 86400 + 3600);
    let mut v: Vec<i64> = [(&SCANS, claude_root(), false), (&CODEX_SCANS, codex_root(), true)]
        .into_iter()
        .flat_map(|(s, root, codex)| scan(s, &root, week, codex, data).iter().flat_map(|k| k.1.values()).flat_map(|f| f.recs.iter().map(|r| r.at)).filter(|&a| a >= week).collect::<Vec<_>>())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn claude_tokens(root: &Path, t: i64, data: &Path) -> Value {
    tokens(&SCANS, root, t, false, data)
}

pub fn codex_tokens(root: &Path, t: i64, data: &Path) -> Value {
    tokens(&CODEX_SCANS, root, t, true, data)
}

/// 最小的 protobuf 读法：一层的 (字段号, 整数值, 字节段)；定长的跳过，读不动就停
fn pb(mut b: &[u8]) -> Vec<(u64, u64, &[u8])> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let c = *b.get(i)?;
            v |= ((c & 127) as u64) << (7 * i);
            if c & 128 == 0 {
                *b = &b[i + 1..];
                return Some(v);
            }
        }
        None
    }
    let mut out = vec![];
    while !b.is_empty() {
        let Some(k) = varint(&mut b) else { break };
        match k & 7 {
            0 => match varint(&mut b) {
                Some(v) => out.push((k >> 3, v, &b[..0])),
                None => break,
            },
            2 => match varint(&mut b).map(|n| n as usize) {
                Some(n) if n <= b.len() => {
                    out.push((k >> 3, 0, &b[..n]));
                    b = &b[n..];
                }
                _ => break,
            },
            1 if b.len() >= 8 => b = &b[8..],
            5 if b.len() >= 4 => b = &b[4..],
            _ => break,
        }
    }
    out
}

/// agy 会话库 steps.metadata 一条 → 一次模型调用的用量（agy 1.5.27 本机实测，和 gen_metadata 里逐条对得上）：
/// 字段 1.1 = 这一步的时间（秒）；字段 9 = 用量：1 模型编号、2 没走缓存的输入、3 输出（含思考）、5 缓存读。没有字段 9 的是工具步，跳过。
/// 库里只有模型编号，对不上价目，不算钱（unpriced）
fn agy_step(md: &[u8]) -> Option<Rec> {
    let top = pb(md);
    let sub = |f: u64| top.iter().find(|x| x.0 == f && !x.2.is_empty()).map(|x| pb(x.2));
    let (head, u) = (sub(1)?, sub(9)?);
    let g = |v: &[(u64, u64, &[u8])], f: u64| v.iter().find(|x| x.0 == f).map(|x| x.1).unwrap_or(0);
    let n = [g(&u, 2), 0, 0, g(&u, 5), g(&u, 3)];
    let at = g(&head, 1) as i64;
    (at > 0 && n.iter().sum::<u64>() > 0).then(|| Rec { at, model: format!("agy-{}", g(&u, 1)), n })
}

/// 近 7 天动过的会话库；按「库和它的 -wal 的改动时间 + 大小」记住上次读的，没变就不重读。读不开（正被写）用上次的
fn agy_recs(root: &Path, week: i64) -> Vec<Rec> {
    type Kept = HashMap<PathBuf, ((i64, u64, i64, u64), Vec<Rec>)>;
    static AGY: Mutex<Option<Kept>> = Mutex::new(None);
    let stat = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0), m.len())).unwrap_or((0, 0));
    let mut g = AGY.lock().unwrap_or_else(|e| e.into_inner());
    let kept = g.get_or_insert_with(HashMap::new);
    let mut live = HashSet::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "db") {
            continue;
        }
        let ((mt, len), (wmt, wlen)) = (stat(&p), stat(&p.with_extension("db-wal")));
        if mt.max(wmt) < week {
            continue;
        }
        live.insert(p.clone());
        let key = (mt, len, wmt, wlen);
        if kept.get(&p).is_some_and(|x| x.0 == key) {
            continue;
        }
        let read = || -> rusqlite::Result<Vec<Rec>> {
            let db = rusqlite::Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut st = db.prepare("SELECT metadata FROM steps WHERE metadata IS NOT NULL")?;
            let rows = st.query_map([], |r| r.get::<_, Vec<u8>>(0))?.flatten().filter_map(|b| agy_step(&b)).collect();
            Ok(rows)
        };
        if let Ok(recs) = read() {
            kept.insert(p, (key, recs));
        }
    }
    kept.retain(|p, _| live.contains(p));
    kept.values().flat_map(|x| x.1.iter().filter(|r| r.at >= week).cloned()).collect()
}

pub fn agy_tokens(root: &Path, t: i64) -> Value {
    let today = day_start(t);
    let week = day_start(today - 6 * 86400 + 3600);
    let recs = agy_recs(root, week);
    roll(recs.iter().collect(), today, week)
}

fn agy_root() -> PathBuf {
    home().join(".gemini").join("antigravity-cli").join("conversations")
}

/// Gemini（Antigravity）额度：`agy usage --json`。给的是剩余比例，换成用到几成；Gemini 一组的窗口直接叫「7 天 / 5 小时」，另一组前面带「Claude / GPT」
async fn agy_quota() -> Value {
    let mut c = crate::agent::command("agy");
    c.args(["usage", "--json"]).current_dir(std::env::temp_dir()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let out = match tokio::time::timeout(std::time::Duration::from_secs(20), c.output()).await {
        Ok(Ok(o)) => o,
        _ => return json!({ "error": "Antigravity 未返回额度" }),
    };
    let w = agy_windows(&serde_json::from_slice(&out.stdout).unwrap_or(Value::Null));
    if w.is_empty() { json!({ "error": "Antigravity 未提供额度（未安装或未登录）" }) } else { json!({ "windows": w, "at": now() }) }
}

fn agy_windows(v: &Value) -> Vec<Value> {
    let mut out = vec![];
    for g in v["command"]["data"]["groups"].as_array().into_iter().flatten() {
        let own = g["name"].as_str().is_some_and(|n| n.contains("Gemini"));
        for b in g["buckets"].as_array().into_iter().flatten() {
            let Some(left) = b["remaining_fraction"].as_f64() else { continue };
            let win = match b["window"].as_str().unwrap_or("") { "weekly" => "7 天", "5h" => "5 小时", x => x };
            let resets = b["reset_time"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| json!(d.timestamp())).unwrap_or(Value::Null);
            out.push(json!({ "label": if own { win.to_string() } else { format!("Claude / GPT {win}") }, "pct": ((1.0 - left) * 100.0).round(), "resets": resets }));
        }
    }
    out
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default())
}

fn claude_root() -> PathBuf {
    home().join(".claude").join("projects")
}

fn codex_root() -> PathBuf {
    std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex")).join("sessions")
}

/// Claude Code 流式输出里的额度事件：记下最新一条（agent.rs 每收到一条就调）
pub fn note_claude(db: &rusqlite::Connection, info: &Value) {
    let w = &info["unifiedWindows"];
    let pick = |k: &str| w[k].is_object().then(|| json!({ "pct": (w[k]["utilization"].as_f64().unwrap_or(0.0) * 100.0).round(), "resets": w[k]["resetsAt"], "status": w[k]["status"] }));
    let (five, seven) = (pick("five_hour"), pick("seven_day"));
    if five.is_none() && seven.is_none() {
        return;
    }
    let v = json!({ "five_hour": five, "seven_day": seven, "at": now() });
    let _ = store::set_setting(db, "claude_quota", &v.to_string());
}

fn claude_quota(db: &rusqlite::Connection) -> Value {
    serde_json::from_str(&store::setting(db, "claude_quota", "null")).unwrap_or(Value::Null)
}

/// 现在读一次 Claude 额度：起一次最小的调用（Haiku 说一个字），只取额度事件。会用掉很少一点额度
async fn probe_claude(app: &Shared) -> Result<(), String> {
    let dir = std::env::temp_dir();
    let mut c = crate::agent::command("claude");
    c.args(["-p", "--model", "haiku", "--output-format", "stream-json", "--verbose", "ok"])
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = c.spawn().map_err(|_| "本机未安装 Claude Code".to_string())?;
    let stdout = child.stdout.take().ok_or("未读取到 Claude Code 的输出")?;
    let read = async {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&l).unwrap_or(Value::Null);
            if v["type"] == "rate_limit_event" {
                return Some(v["rate_limit_info"].clone());
            }
        }
        None
    };
    let got = tokio::time::timeout(std::time::Duration::from_secs(60), read).await.ok().flatten();
    if let Some(pid) = child.id() {
        crate::agent::kill_tree(pid);
    }
    let info = got.ok_or("Claude Code 未返回额度（可能未登录）")?;
    note_claude(&app.db(), &info);
    Ok(())
}

/// Codex 额度：app-server account/rateLimits/read。登录后返回的形状未在本机核实——用到几成（usedPercent）的窗口都列出来
async fn codex_quota() -> Value {
    let mut c = crate::agent::command("codex");
    c.arg("app-server").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let Ok(mut child) = c.spawn() else { return json!({ "error": "本机未安装 Codex" }) };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return json!({ "error": "无法连接 Codex" }) };
    let ask = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "nuttle", "version": env!("CARGO_PKG_VERSION") } } }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "account/rateLimits/read", "params": {} }),
    ];
    let read = async {
        for l in ask {
            stdin.write_all(format!("{l}\n").as_bytes()).await.ok()?;
        }
        stdin.flush().await.ok()?;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&l).unwrap_or(Value::Null);
            if v["id"] == 2 {
                return Some(v);
            }
        }
        None
    };
    let got = tokio::time::timeout(std::time::Duration::from_secs(20), read).await.ok().flatten();
    if let Some(pid) = child.id() {
        crate::agent::kill_tree(pid);
    }
    match got {
        None => json!({ "error": "Codex 未返回额度" }),
        Some(v) if v["error"].is_object() => {
            let m = v["error"]["message"].as_str().unwrap_or("");
            json!({ "error": if m.contains("authentication") || m.contains("login") { "本机的 Codex 未登录，无法读取额度".to_string() } else { format!("Codex 未提供额度：{}", m.chars().take(80).collect::<String>()) } })
        }
        Some(v) => json!({ "windows": codex_windows(&v["result"]) }),
    }
}

/// 在返回里找带 usedPercent 的窗口：{label, pct, resets}
fn codex_windows(v: &Value) -> Vec<Value> {
    let mut out = vec![];
    fn walk(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(o) => {
                if let Some(p) = o.get("usedPercent").and_then(Value::as_f64) {
                    let mins = o.get("windowDurationMins").and_then(Value::as_i64).unwrap_or(0);
                    let label = match mins {
                        0 => "额度".to_string(),
                        m if m % 1440 == 0 => format!("{} 天", m / 1440),
                        m if m % 60 == 0 => format!("{} 小时", m / 60),
                        m => format!("{m} 分钟"),
                    };
                    out.push(json!({ "label": label, "pct": p.round(), "resets": o.get("resetsAt").cloned().unwrap_or(Value::Null) }));
                } else {
                    o.values().for_each(|x| walk(x, out));
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(v, &mut out);
    // 实测 rateLimits 与 rateLimitsByLimitId.codex 是同一份，同一个窗口只留一条
    let mut seen = HashSet::new();
    out.retain(|w| seen.insert(w.to_string()));
    out
}

/// 额度多久算旧（秒）
const QUOTA_TTL: i64 = 300;

/// Codex 与 Antigravity 的额度，各要起一次进程（实测 3~5 秒）。5 分钟内用上次的；过期了：
/// wait = 等读完再回；否则先回上次的、后台重读（第三项 true），界面不为它空等
async fn quotas(wait: bool) -> (Value, Value, bool) {
    static KEPT: Mutex<Option<(Value, Value, i64)>> = Mutex::new(None);
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    fn kept() -> Option<(Value, Value, i64)> {
        KEPT.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    let fresh = || kept().is_some_and(|k| now() - k.2 < QUOTA_TTL);
    async fn read() {
        let _one = ONE.lock().await; // 几处同时来要，只起一遍进程
        if kept().is_some_and(|k| now() - k.2 < QUOTA_TTL) {
            return;
        }
        let (codex, agy) = tokio::join!(codex_quota(), agy_quota());
        *KEPT.lock().unwrap_or_else(|p| p.into_inner()) = Some((codex, agy, now()));
    }
    let mut pending = !fresh();
    if pending && wait {
        read().await;
        pending = false;
    }
    if pending {
        tokio::spawn(read());
    }
    let (codex, agy, _) = kept().unwrap_or_default();
    (codex, agy, pending)
}

/// 手机要的一份；probe = 额度过期的先读一次（Claude 要单独起一次最小的调用）。
/// wait = 等各家额度读完（手机只问一次）；电脑上先回记录里的用量，`pending` 表示额度随后就有
pub async fn report(app: &Shared, probe: bool, wait: bool) -> Value {
    let noted = store::with_db(app, |db| claude_quota(db)["at"].as_i64().unwrap_or(0)).await;
    let data = app.data.clone();
    let (probe_err, toks, (codex, agy, pending)) = tokio::join!(
        async { if probe && now() - noted >= QUOTA_TTL { probe_claude(app).await.err() } else { None } },
        tokio::task::spawn_blocking(move || (claude_tokens(&claude_root(), now(), &data), codex_tokens(&codex_root(), now(), &data), agy_tokens(&agy_root(), now()))),
        quotas(probe || wait),
    );
    let (tokens, codex_tok, agy_tok) = toks.unwrap_or((Value::Null, Value::Null, Value::Null));
    // 囤囤鼠自己调模型（Bot、数据处理都算「囤囤鼠」一项）与业务统计
    let (cq, own, biz) = store::with_db(app, |db| {
        crate::llm::flush_usage(db);
        (claude_quota(db), own_llm(db, now()), biz(db, now()))
    })
    .await;
    let mut agents = agent_list(&cq, &tokens, probe_err.as_deref(), &codex, &codex_tok, &agy, &agy_tok);
    agents.extend(own);
    // claude / codex 两段留给构建 11、12 的 App；新 App 读 agents（——加一家只往列表里加一项）
    json!({ "t": "usage", "claude": { "quota": cq, "tokens": tokens, "error": probe_err }, "codex": { "quota": codex, "tokens": codex_tok }, "agents": agents, "biz": biz, "pending": pending, "at": now() })
}

/// 近 7 天每天的起点（本地日历，旧的在前）
fn week_starts(t: i64) -> Vec<i64> {
    let mut v = vec![day_start(day_start(t) - 6 * 86400 + 3600)];
    while v.len() < 7 {
        v.push(day_start(v[v.len() - 1] + 86400 + 3600));
    }
    v
}

/// 囤囤鼠自己调模型的用量：Bot、数据处理、各服务商各模型都算「囤囤鼠」一项；
/// 形状同外部 AI（没有额度；不认价，cost 0、unpriced）；没调过就不列
/// 只要囤囤鼠自己那一项（设置行的摘要用，不起 Claude / Codex 的进程）
pub fn own_usage(db: &rusqlite::Connection) -> Value {
    crate::llm::flush_usage(db);
    json!({ "agents": own_llm(db, now()) })
}

fn own_llm(db: &rusqlite::Connection, t: i64) -> Vec<Value> {
    let days: Vec<String> = week_starts(t).iter().map(|&a| Local.timestamp_opt(a, 0).single().map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default()).collect();
    let per: Vec<(i64, i64, i64, f64, bool)> = days
        .iter()
        .map(|d| db.query_row("SELECT COALESCE(SUM(input), 0), COALESCE(SUM(cached), 0), COALESCE(SUM(output), 0), COALESCE(SUM(cost), 0), COUNT(CASE WHEN cost = 0 AND input + cached + output > 0 THEN 1 END) FROM llm_usage WHERE day = ?1", [d], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? > 0))).unwrap_or((0, 0, 0, 0.0, false)))
        .collect();
    let week = per.iter().fold((0, 0, 0, 0.0, false), |a, x| (a.0 + x.0, a.1 + x.1, a.2 + x.2, a.3 + x.3, a.4 || x.4));
    if week.0 + week.1 + week.2 == 0 {
        return vec![];
    }
    // 费用：DeepSeek 官方价按每次调用的高峰 / 非高峰算好存进 cost；别家、旧记录算不出价的标 unpriced
    let tot = |(i, c, o, cost, un): (i64, i64, i64, f64, bool)| json!({ "in": i, "read": c, "out": o, "cost": (cost * 100.0).round() / 100.0, "unpriced": un });
    let daily: Vec<Value> = days.iter().zip(&per).map(|(d, x)| json!({ "d": &d[5..], "cost": (x.3 * 100.0).round() / 100.0, "tok": x.0 + x.1 + x.2 })).collect();
    // 电脑端用量：按任务类型（llm_usage.tag，tasks.rs 写的类型名）与按模型拆，今天 / 近 7 天；手机只用合计，多的字段不认就忽略
    let (first, today) = (days.first().cloned().unwrap_or_default(), days.last().cloned().unwrap_or_default());
    let split = |col: &str| -> Vec<Value> {
        let sql = format!("SELECT {col}, COALESCE(SUM(CASE WHEN day = ?2 THEN input + cached + output END), 0), SUM(input + cached + output) FROM llm_usage WHERE day >= ?1 GROUP BY {col} ORDER BY 3 DESC");
        db.prepare(&sql).and_then(|mut s| s.query_map([&first, &today], |r| Ok(json!({ "name": r.get::<_, String>(0)?, "today": r.get::<_, i64>(1)?, "week": r.get::<_, i64>(2)? })))?.collect())
            .unwrap_or_default()
    };
    // 旧数据的用途只有 Bot / 数据处理：按现在的说法显示
    let kinds: Vec<Value> = split("tag").into_iter().map(|mut k| {
        let n = match k["name"].as_str().unwrap_or("") { "Bot" => "Bot 对话", "数据处理" => "其他处理", x => x }.to_string();
        k["name"] = json!(n);
        k
    }).collect();
    vec![json!({ "id": "nuttle", "name": "囤囤鼠", "own": true, "quota": Value::Null,
                 "tokens": { "today": tot(*per.last().unwrap_or(&(0, 0, 0, 0.0, false))), "week": tot(week), "daily": daily }, "kinds": kinds, "models": split("model") })]
}

/// 平台名（内容表里的 platform 字段 → 中文）
pub(crate) fn plat_name(p: &str) -> String {
    match p {
        "xiaohongshu" => "小红书", "douyin" => "抖音", "weixin" => "视频号", "wechat-local" => "微信", "weixin-mp" => "公众号",
        "bilibili" => "哔哩哔哩", "kuaishou" => "快手", "x" => "X", "tiktok" => "TikTok", "youtube" => "YouTube", "zhihu" => "知乎", "weibo" => "微博",
        _ => p,
    }.to_string()
}

/// 囤囤鼠业务（手机小组件「囤囤鼠」一屏）：近 7 天每天收进来多少条内容（按平台）、AI 经 MCP 读了几次、下载完几个
fn biz(db: &rusqlite::Connection, t: i64) -> Value {
    let starts = week_starts(t);
    let count = |sql: &str, a: i64, b: i64| db.query_row(sql, [a, b], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let per_day = |sql: &str| -> Vec<i64> { starts.iter().enumerate().map(|(i, &a)| count(sql, a, starts.get(i + 1).copied().unwrap_or(i64::MAX))).collect() };
    let caps = per_day("SELECT COUNT(*) FROM entities WHERE first_seen >= ?1 AND first_seen < ?2");
    let reads = per_day("SELECT COUNT(*) FROM mcp_calls WHERE ts >= ?1 AND ts < ?2");
    let dls = count("SELECT COUNT(*) FROM downloads WHERE state = 'done' AND updated >= ?1 AND updated < ?2", starts[0], i64::MAX);
    let plats: Vec<Value> = db
        .prepare("SELECT platform, COUNT(*) FROM entities WHERE first_seen >= ?1 GROUP BY platform ORDER BY 2 DESC LIMIT 5")
        .and_then(|mut st| st.query_map([starts[0]], |r| Ok(json!({ "name": plat_name(&r.get::<_, String>(0)?), "n": r.get::<_, i64>(1)? })))?.collect())
        .unwrap_or_default();
    json!({ "caps": caps, "reads": reads, "plats": plats, "downloads": dls,
            "acorns": crate::store::setting(db, "acorns", "0").parse::<i64>().unwrap_or(0) })
}

/// 各家 AI 一项：{id, name, quota: {windows, at?} | {error} | null, tokens, error?}；这台电脑上没有记录也没额度的不列
fn agent_list(cq: &Value, ctok: &Value, probe_err: Option<&str>, xq: &Value, xtok: &Value, aq: &Value, atok: &Value) -> Vec<Value> {
    let used = |t: &Value| t["week"]["in"].as_u64().unwrap_or(0) + t["week"]["out"].as_u64().unwrap_or(0) + t["week"]["read"].as_u64().unwrap_or(0) > 0;
    let mut v = vec![];
    let cwin: Vec<Value> = [("five_hour", "5 小时"), ("seven_day", "7 天")]
        .iter()
        .filter(|(k, _)| cq[*k].is_object())
        .map(|(k, l)| json!({ "label": l, "pct": cq[*k]["pct"], "resets": cq[*k]["resets"] }))
        .collect();
    if used(ctok) || !cwin.is_empty() {
        let quota = if cwin.is_empty() { Value::Null } else { json!({ "windows": cwin, "at": cq["at"] }) };
        v.push(json!({ "id": "claude", "name": "Claude Code", "quota": quota, "tokens": ctok, "error": probe_err, "probe": true }));
    }
    // 额度还没读回来（Null）时只看有没有用过：没装的电脑上不先冒出一项再撤掉
    let absent = xq.is_null() || xq["error"].as_str().is_some_and(|e| e.contains("未安装"));
    if used(xtok) || !absent {
        v.push(json!({ "id": "codex", "name": "Codex", "quota": xq, "tokens": xtok }));
    }
    // 有记录或读得到额度才列（没装的电脑上两样都没有）
    if used(atok) || aq["windows"].is_array() {
        v.push(json!({ "id": "antigravity", "name": "Gemini (Antigravity)", "quota": if aq["windows"].is_array() { aq.clone() } else { Value::Null }, "tokens": atok }));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 囤囤鼠自己调模型：合成「囤囤鼠」一项，今天 / 近 7 天 / 每天 tok；业务：每天收进来几条、按平台、MCP 读几次
    #[test]
    fn own_llm_and_biz() {
        let d = std::env::temp_dir().join(format!("nuttle-own-{}", std::process::id()));
        let _rm = store::TempDir(d.clone());
        let app = store::open(d.clone()).unwrap();
        let db = app.db();
        let t = now();
        let today = Local.timestamp_opt(t, 0).single().unwrap().format("%Y-%m-%d").to_string();
        db.execute("INSERT INTO llm_usage (day, provider, model, tag, input, output, cached, calls) VALUES (?1, 'DeepSeek', 'deepseek-chat', 'Bot', 100, 20, 30, 2)", [&today]).unwrap();
        db.execute("INSERT INTO llm_usage (day, provider, model, tag, input, output, cached, calls) VALUES (?1, 'DeepSeek', 'deepseek-chat', '数据处理', 1000, 50, 0, 5)", [&today]).unwrap();
        let v = own_llm(&db, t);
        assert_eq!(v.len(), 1, "Bot 与数据处理合成「囤囤鼠」一项");
        assert_eq!(v[0]["name"], "囤囤鼠");
        assert_eq!(v[0]["tokens"]["today"]["in"], 1100);
        assert_eq!(v[0]["tokens"]["today"]["read"], 30);
        assert_eq!(v[0]["tokens"]["daily"].as_array().unwrap().len(), 7);
        assert_eq!(v[0]["tokens"]["daily"][6]["tok"], 1200);
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen) VALUES ('xiaohongshu', 'note', 'n1', 's', '{}', ?1)", [t]).unwrap();
        db.execute("INSERT INTO mcp_calls (ts, tool, ok) VALUES (?1, 'search', 1)", [t]).unwrap();
        let b = biz(&db, t);
        assert_eq!(b["caps"][6], 1);
        assert_eq!(b["reads"][6], 1);
        assert_eq!(b["plats"][0]["name"], "小红书");
        assert_eq!(crate::llm::provider_name("https://api.deepseek.com/v1"), "DeepSeek");
        assert_eq!(crate::llm::provider_name("https://foo.example.com:8443/v1"), "foo.example.com");
    }

    fn line(id: &str, ts: &str, model: &str, inp: u64, w1: u64, read: u64, out: u64) -> String {
        json!({ "timestamp": ts, "requestId": "r", "message": { "id": id, "model": model, "usage": {
            "input_tokens": inp, "cache_creation_input_tokens": w1, "cache_read_input_tokens": read, "output_tokens": out,
            "cache_creation": { "ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": w1 } } } })
        .to_string()
    }

    /// 同一条回复写了几行只算一次；增量读不重复算；价目按官方表
    #[test]
    fn tokens_dedupe_increment_and_cost() {
        let d = std::env::temp_dir().join(format!("nuttle-usage-{}", std::process::id()));
        let _rm = store::TempDir(d.clone());
        std::fs::create_dir_all(d.join("p/sub")).unwrap();
        let t = now();
        let ts = chrono::DateTime::from_timestamp(day_start(t).max(t - 60), 0).unwrap().to_rfc3339();
        let a = line("m1", &ts, "claude-opus-5-5", 1_000, 1_000_000, 10_000_000, 100_000);
        std::fs::write(d.join("p/x.jsonl"), format!("{a}\n{a}\n{{\"type\":\"user\"}}\n")).unwrap();
        std::fs::write(d.join("p/sub/y.jsonl"), format!("{}\n", line("m2", &ts, "some-new-model", 5, 0, 0, 7))).unwrap();
        let v = claude_tokens(&d, t, &d);
        assert_eq!(v["today"]["out"], 100_007);
        assert_eq!(v["today"]["in"], 1_001_005);
        assert_eq!(v["today"]["read"], 10_000_000);
        // 1000×4 + 1,000,000×8 + 10,000,000×0.2 + 100,000×20，每百万 → 0.004 + 8 + 2 + 2 = 12.00
        assert_eq!(v["today"]["cost"], 12.0);
        assert_eq!(v["today"]["unpriced"], true, "不认得的模型不算钱，但标出来");
        // 追加一条：只读新增部分
        let b = line("m3", &ts, "claude-opus-5-5", 0, 0, 0, 1);
        let mut f = std::fs::OpenOptions::new().append(true).open(d.join("p/x.jsonl")).unwrap();
        std::io::Write::write_all(&mut f, format!("{b}\n").as_bytes()).unwrap();
        assert_eq!(claude_tokens(&d, t, &d)["today"]["out"], 100_008);
        // 重启（新的扫描表）：读过的不再读一遍——把已读的那条换成等长的空白，数还在；新写的照样读到
        let (p, old) = (d.join("p/x.jsonl"), std::fs::read(d.join("p/x.jsonl")).unwrap());
        let blank = old.iter().map(|&c| if c == b'\n' { c } else { b' ' }).collect::<Vec<_>>();
        std::fs::write(&p, [blank, format!("{}\n", line("m4", &ts, "claude-opus-5-5", 0, 0, 0, 1)).into_bytes()].concat()).unwrap();
        let again: Scans = Mutex::new(None);
        assert_eq!(tokens(&again, &d, t, false, &d)["today"]["out"], 100_009);
        // 存的那份坏了：从头读，不崩
        std::fs::write(d.join("usage-claude.json"), "{").unwrap();
        let broken: Scans = Mutex::new(None);
        assert_eq!(tokens(&broken, &d, t, false, &d)["today"]["out"], 8, "空白的那几条读不出来，剩 m2 的 7 和 m4 的 1");
    }

    /// 近 7 天 = 今天和前 6 天，按天的柱子 7 根、加起来等于近 7 天；agents 列表只列这台有的
    #[test]
    fn daily_matches_week_and_agent_list() {
        let d = std::env::temp_dir().join(format!("nuttle-usage-daily-{}", std::process::id()));
        let _rm = store::TempDir(d.clone());
        std::fs::create_dir_all(d.join("p")).unwrap();
        let t = now();
        let at = |s: i64| chrono::DateTime::from_timestamp(s, 0).unwrap().to_rfc3339();
        let rows = [line("a", &at(t - 60), "claude-opus-5-5", 0, 0, 0, 1_000_000), line("b", &at(day_start(t) - 3 * 86400 + 7200), "claude-opus-5-5", 0, 0, 0, 500_000), line("c", &at(t - 30 * 86400), "claude-opus-5-5", 0, 0, 0, 9)];
        std::fs::write(d.join("p/x.jsonl"), rows.join("\n") + "\n").unwrap();
        let fresh: Scans = Mutex::new(None);
        let v = tokens(&fresh, &d, t, false, &d);
        let daily = v["daily"].as_array().unwrap();
        assert_eq!(daily.len(), 7);
        assert_eq!(daily[6]["cost"], 20.0, "今天：100 万输出 × $20");
        assert_eq!(daily[3]["cost"], 10.0, "三天前");
        let total: f64 = daily.iter().map(|x| x["cost"].as_f64().unwrap()).sum();
        assert_eq!(total, v["week"]["cost"].as_f64().unwrap(), "柱子加起来 = 近 7 天");
        assert_eq!(v["week"]["out"], 1_500_000, "30 天前的不算");
        let none = json!({ "week": { "in": 0, "out": 0, "read": 0 } });
        let list = agent_list(&json!({ "five_hour": { "pct": 18.0, "resets": 1 }, "at": 5 }), &v, None, &json!({ "error": "本机未安装 Codex" }), &none, &Value::Null, &none);
        assert_eq!(list.len(), 1, "没装 Codex、也没记录：不列");
        assert!(agent_list(&Value::Null, &none, None, &Value::Null, &none, &Value::Null, &none).is_empty(), "额度还没读回来、也没用过：先不列");
        assert_eq!(list[0]["quota"]["windows"][0]["label"], "5 小时");
        let list = agent_list(&Value::Null, &none, None, &json!({ "windows": [{ "label": "7 天", "pct": 57.0 }] }), &none, &json!({ "windows": [{ "label": "5 小时", "pct": 10.0 }] }), &none);
        assert_eq!(list.iter().map(|a| a["id"].as_str().unwrap()).collect::<Vec<_>>(), ["codex", "antigravity"], "Claude 没记录也没额度：不列");
    }

    #[test]
    fn claude_event_and_codex_windows() {
        let d = std::env::temp_dir().join(format!("nuttle-usage-db-{}", std::process::id()));
        let app = store::open(d.clone()).unwrap();
        let _rm = store::TempDir(d);
        note_claude(&app.db(), &json!({ "unifiedWindows": { "five_hour": { "utilization": 0.15, "resetsAt": 1794149400, "status": "allowed" }, "seven_day": { "utilization": 0.04, "resetsAt": 1794729600 } } }));
        let q = claude_quota(&app.db());
        assert_eq!(q["five_hour"]["pct"], 15.0);
        assert_eq!(q["seven_day"]["resets"], 1794729600);
        let w = codex_windows(&json!({ "rateLimits": { "primary": { "usedPercent": 42.4, "windowDurationMins": 300, "resetsAt": 1 }, "secondary": { "usedPercent": 7, "windowDurationMins": 10080 } } }));
        assert_eq!(w.len(), 2);
        assert_eq!(w[0]["label"], "5 小时");
        assert_eq!(w[1]["label"], "7 天");
        assert_eq!(w[0]["pct"], 42.0);
        // Windows 实测的形状：同一份额度出现两次，只留一条
        let p = json!({ "usedPercent": 55, "windowDurationMins": 10080, "resetsAt": 1794379033 });
        let w = codex_windows(&json!({ "rateLimits": { "primary": p, "secondary": null }, "rateLimitsByLimitId": { "codex": { "primary": p } }, "rateLimitResetCredits": { "availableCount": 2 } }));
        assert_eq!(w, vec![json!({ "label": "7 天", "pct": 55.0, "resets": 1794379033 })]);
    }

    /// Antigravity：steps.metadata 里的时间与用量；额度从剩余比例换成用到几成
    #[test]
    fn agy_step_and_windows() {
        // 字段 1 { 1: 1796824795 }，字段 9 { 1: 1532, 2: 3483, 3: 11836, 5: 167288 }（本机实测的一步）
        let var = |mut v: u64| { let mut o = vec![]; loop { let c = (v & 127) as u8; v >>= 7; if v == 0 { o.push(c); break } o.push(c | 128) } o };
        let msg = |fs: &[(u64, u64)]| fs.iter().flat_map(|(f, v)| [var(f << 3), var(*v)].concat()).collect::<Vec<u8>>();
        let wrap = |f: u64, b: Vec<u8>| [var(f << 3 | 2), var(b.len() as u64), b].concat();
        let md = [wrap(1, msg(&[(1, 1796824795)])), wrap(3, b"x".to_vec()), wrap(9, msg(&[(1, 1532), (2, 3483), (3, 11836), (5, 167288)]))].concat();
        let r = agy_step(&md).unwrap();
        assert_eq!((r.at, r.n, r.model.as_str()), (1796824795, [3483, 0, 0, 167288, 11836], "agy-1532"));
        assert!(agy_step(&wrap(1, msg(&[(1, 1796824795)]))).is_none(), "工具步没有用量");
        assert!(agy_step(&[0xff, 0xff]).is_none(), "读不动不崩");
        let w = agy_windows(&json!({ "command": { "data": { "groups": [
            { "name": "Gemini Models", "buckets": [{ "window": "weekly", "remaining_fraction": 0.638, "reset_time": "2026-12-13T04:23:26Z" }, { "window": "5h", "remaining_fraction": 0.9048 }] },
            { "name": "Claude and GPT models", "buckets": [{ "window": "weekly", "remaining_fraction": 1 }] } ] } } }));
        assert_eq!(w[0], json!({ "label": "7 天", "pct": 36.0, "resets": 1797135806 }));
        assert_eq!(w[1]["pct"], 10.0);
        assert_eq!(w[2]["label"], "Claude / GPT 7 天");
    }

    /// Codex：输入减掉缓存读；重发的同一轮只算一次；模型取前面的 turn_context
    #[test]
    fn codex_tokens_dedupe_and_cost() {
        let d = std::env::temp_dir().join(format!("nuttle-usage-codex-{}", std::process::id()));
        let _rm = store::TempDir(d.clone());
        std::fs::create_dir_all(d.join("2026/11/08")).unwrap();
        let t = now();
        let ts = chrono::DateTime::from_timestamp(day_start(t).max(t - 60), 0).unwrap().to_rfc3339();
        let ctx = json!({ "timestamp": ts, "type": "turn_context", "payload": { "model": "gpt-6-astra" } });
        let tc = |total: u64| json!({ "timestamp": ts, "type": "event_msg", "payload": { "type": "token_count", "info": {
            "total_token_usage": { "total_tokens": total },
            "last_token_usage": { "input_tokens": 1_100_000, "cached_input_tokens": 1_000_000, "output_tokens": 10_000 } } } });
        std::fs::write(d.join("2026/11/08/rollout-x.jsonl"), format!("{ctx}\n{}\n{}\n{}\n", tc(5), tc(5), tc(9))).unwrap();
        let v = codex_tokens(&d, t, &d);
        assert_eq!(v["today"]["in"], 200_000);
        assert_eq!(v["today"]["read"], 2_000_000);
        assert_eq!(v["today"]["out"], 20_000);
        // 200,000×10 + 2,000,000×1 + 20,000×50，每百万 → 2 + 2 + 1 = 5.00
        assert_eq!(v["today"]["cost"], 5.0);
        assert_eq!(v["today"]["unpriced"], false);
    }
}
