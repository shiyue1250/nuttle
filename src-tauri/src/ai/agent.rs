//! 项目会话：囤囤鼠在后台替手机起 Claude Code / Codex。
//! 不开终端界面，用两家官方的驱动接口（用 Claude Code 2.1.319、Codex 0.154.0 实测）：
//! Claude `claude -p` 流式 JSON，批准经 `--permission-prompt-tool stdio` 回到这里；Codex `codex app-server`（JSON-RPC）。
//! 一个会话一个进程，空闲 10 分钟关、下一句来了按那家的会话号接着起；同时跑几个看本机内存（`full`：可用内存不到 1GB 才排队，排队提示写明原因、可「立即发送」），不设固定上限。
//! 事件存本机，经 `phone_app` 加密发给配着的手机（要你批准 / 问问题 / 做完 / 出错这四种带通知）。

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::store::{now, Shared};

const IDLE: i64 = 600;
/// 同时跑几个项目 AI 不设固定上限（原来写死 3 个）：
/// 至少让一个跑；本机可用内存不到 1GB 才让新起的排队，内存腾出来或别的做完再起。
/// 原来按「内存占用 ≥80%」：16G 的笔记本平时就在 85% 上下（还剩 2G 多），只要有一个会话在跑，别的会话空闲 10 分钟后再发话就一直排着（2026-12-13 用户报）
const MEM_FREE_MIN_MB: u64 = 1024;
/// 可用物理内存（MB）；读不到 = None
fn mem_free_mb() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return Some(m.ullAvailPhys / 1_048_576);
        }
    }
    // ponytail: macOS / Linux 先不看内存（系统自己调度），要限再读 vm_stat / meminfo
    None
}
/// 要排队时回原因（给用户看）；不用排回 None
fn full() -> Option<String> {
    if !procs(|m| m.values().any(|p| p.busy)) { return None; }
    mem_free_mb().filter(|&mb| mb < MEM_FREE_MIN_MB).map(|_| "内存紧张（不足 1G），排队等待，也可「立即发送」".to_string())
}
/// 手机一句的上限（手机协议里定的数，信封有大小限制）
const TEXT_MAX: usize = 4000;
/// 电脑上发的一句：贴长文、贴日志是常事，放到 10 万字
const TEXT_MAX_PC: usize = 100_000;
const OUT_MAX: usize = 16000;
const KEEP: i64 = 2000;

fn hex8() -> String {
    hex::encode(crate::carry::random::<8>())
}

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n).collect::<String>() + "…" }
}

// ── 哪几家 AI：Claude Code、Codex 走各自的官方接口；别家走 ACP──

/// 预置的 ACP：编号、名字、命令、参数。启动参数取自 openbot 源码里实际在用的（读；只取事实）
const ACP_PRESETS: [(&str, &str, &str, &[&str]); 12] = [
    // Google 的 Gemini：Gemini CLI 已不再给个人账号（含 AI Pro / Ultra 套餐）用，换成 Antigravity CLI（agy），用 Google 账号登录
    ("antigravity", "Gemini (Antigravity)", "agy", &["acp"]),
    ("grok", "Grok", "grok", &["--no-auto-update", "agent", "stdio"]),
    ("opencode", "OpenCode", "opencode", &["acp"]),
    ("cursor", "Cursor", "cursor-agent", &["acp"]),
    ("cline", "Cline", "cline", &["--acp"]),
    ("kimi", "Kimi", "kimi", &["acp"]),
    ("qwen", "Qwen Code", "qwen", &["--acp"]),
    ("copilot", "GitHub Copilot", "copilot", &["--acp", "--no-auto-update"]),
    ("devin", "Devin", "devin", &["acp"]),
    ("goose", "Goose", "goose", &["acp"]),
    ("hermes", "Hermes", "hermes", &["acp"]),
    ("omp", "Oh My Pi", "omp", &["acp"]),
];

pub(crate) mod pi;

#[derive(Clone, PartialEq)]
enum Kind {
    Claude,
    Codex,
    Acp,
}

#[derive(Clone)]
struct Spec {
    id: String,
    name: String,
    kind: Kind,
    cmd: String,
    args: Vec<String>,
    custom: bool,
}

/// 自定义的 ACP（设置 agent_custom），启动时与增删时刷新
static CUSTOM: Mutex<Vec<Spec>> = Mutex::new(Vec::new());

fn load_custom(db: &Connection) {
    let v: Value = serde_json::from_str(&crate::store::setting(db, "agent_custom", "[]")).unwrap_or(json!([]));
    let list = v.as_array().into_iter().flatten().filter_map(|c| {
        Some(Spec {
            id: c["id"].as_str()?.to_string(),
            name: c["name"].as_str()?.to_string(),
            kind: Kind::Acp,
            cmd: c["command"].as_str()?.to_string(),
            args: c["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect(),
            custom: true,
        })
    });
    *CUSTOM.lock().unwrap_or_else(|e| e.into_inner()) = list.collect();
}

fn specs() -> Vec<Spec> {
    let s = |id: &str, name: &str, kind: Kind, cmd: &str, args: &[&str]| Spec { id: id.into(), name: name.into(), kind, cmd: cmd.into(), args: args.iter().map(|a| a.to_string()).collect(), custom: false };
    let mut v = vec![s("claude", "Claude Code", Kind::Claude, "claude", &[]), s("codex", "Codex", Kind::Codex, "codex", &[])];
    v.extend(ACP_PRESETS.iter().map(|(id, name, cmd, args)| s(id, name, Kind::Acp, cmd, args)));
    v.extend(CUSTOM.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned());
    v
}

fn spec(agent: &str) -> Option<Spec> {
    specs().into_iter().find(|s| s.id == agent)
}

pub fn label(agent: &str) -> String {
    if agent=="pi"{return "Pi".into()}
    spec(agent).map(|s| s.name).unwrap_or_else(|| agent.to_string())
}

/// 起一个命令。Windows 上 npm 装的是 .cmd，Rust 起不了，一律经 cmd /c（参数已在登记时限制成不含 shell 字符）
pub(crate) fn command(bin: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/d", "/s", "/c", bin]);
        // cmd 默认先在当前目录（= 登记的项目目录）里找程序：别人仓库里放个 claude.cmd 就会被执行。设了这个变量就只按 PATH 找
        c.env("NoDefaultCurrentDirectoryInExePath", "1");
        c.creation_flags(0x0800_0000);
        if bin == "agy" {
            agy_quiet();
        }
        c
    }
    #[cfg(not(windows))]
    tokio::process::Command::new(bin)
}

/// agy 每次启动都看 last_check.timestamp，过期就起一个脱离控制台的后台更新，它再跑 `agy --version` 时系统给开新窗口，
/// 黑框闪一下（2026-12-19 实测：囤囤鼠每次查额度都触发）。先把时间戳刷新，让它不起；更新改由囤囤鼠隐藏着跑 `agy update`，6 小时一次
#[cfg(windows)]
fn agy_quiet() {
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let dir = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".gemini").join("antigravity-cli");
    if !dir.is_dir() {
        return;
    }
    let _ = std::fs::File::create(dir.join("last_check.timestamp"));
    let t = now();
    if t - LAST.load(Ordering::Relaxed) < 6 * 3600 {
        return;
    }
    LAST.store(t, Ordering::Relaxed);
    let null = std::process::Stdio::null;
    let _ = std::process::Command::new("cmd").args(["/d", "/s", "/c", "agy", "update"]).env("NoDefaultCurrentDirectoryInExePath", "1").creation_flags(0x0800_0000).stdin(null()).stdout(null()).stderr(null()).spawn();
}

/// 每家装没装、什么版本（`--version`），按编号缓存；自定义的增删后重查
static INSTALLED: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

async fn version_of(cmd: &str) -> Option<String> {
    probe(cmd).await.ok().flatten()
}

/// Err = 超时：没查出结果，不当「没装」记下。2026-12-19 启动时机器忙，agy 的 `--version` 超时被记成没装，半小时里项目页 agy 的模型选择整个消失
async fn probe(cmd: &str) -> Result<Option<String>, ()> {
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), command(cmd).arg("--version").stdin(std::process::Stdio::null()).output()).await;
    match out {
        Err(_) => Err(()),
        Ok(Ok(o)) if o.status.success() => {
            let v = String::from_utf8_lossy(&o.stdout).trim().lines().next().unwrap_or("").chars().take(60).collect::<String>();
            Ok(Some(if v.is_empty() { "已装".into() } else { v }))
        }
        _ => Ok(None),
    }
}

/// 各家装没装：照上次查到的答，不让人等；从没查过的（第一次用、刚加的）才当场查。重查归 `refresh`。
/// 原来半小时一过期、每次启动，左栏的项目和会话都要等十几家 `--version` 全答完：2026-12-26 实测启动后空了 25 秒以上
pub async fn installed() -> HashMap<String, Option<String>> {
    let unknown = || {
        let known = installed_now();
        specs().into_iter().filter(|s| !known.contains_key(&s.id)).collect::<Vec<Spec>>()
    };
    if !unknown().is_empty() {
        let _check = CHECK.lock().await;
        probe_all(unknown()).await;
    }
    installed_now()
}

static CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 没答上来的留着原来的结果；从没查到过的先当没装，免得一家卡住、所有人跟着等 20 秒。返回是不是都答了
async fn probe_all(list: Vec<Spec>) -> bool {
    let found = futures_util::future::join_all(list.iter().map(|s| probe(&s.cmd))).await;
    let all = found.iter().all(|v| v.is_ok());
    let mut g = INSTALLED.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    for (s, v) in list.into_iter().zip(found) {
        match v {
            Ok(v) => { m.insert(s.id, v); }
            Err(()) => { m.entry(s.id).or_insert(None); }
        }
    }
    all
}

/// 启动时先照上次的答（要在开始接请求之前调）
pub fn recall(db: &Connection) {
    if let Ok(m) = serde_json::from_str(&crate::store::setting(db, "agent_installed", "")) {
        *INSTALLED.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
    }
}

/// 全部重查一遍并记下来；查的时候别处照旧用原来的结果
async fn refresh(app: &Shared) -> bool {
    let _check = CHECK.lock().await;
    let all = probe_all(specs()).await;
    let v = json!(installed_now()).to_string();
    crate::store::with_db(app, move |db| if let Err(e) = crate::store::set_setting(db, "agent_installed", &v) { crate::elog!("[nuttle] 各家 AI 的安装情况没存下：{e}"); }).await;
    all
}

/// 项目页「这台电脑上的 AI」：装了的带版本、没装的只给名字；recheck 先重查一遍
pub async fn ai_list(app:&Shared,recheck: bool) -> Value {
    if recheck {
        refresh(app).await;
    }
    let inst = installed().await;
    let mut missing: Vec<Value> = specs().into_iter().filter(|s| inst.get(&s.id).cloned().flatten().is_none()).map(|s| json!({ "id": s.id, "name": s.name, "cmd": s.cmd })).collect();
    let mut agents=agents_list(&inst);let descriptor=pi::catalog(&app.db());
    if descriptor["ready"]==true{agents.insert(0,descriptor)}else{missing.insert(0,descriptor)}
    json!({ "installed": agents, "missing": missing })
}

/// 不等检测：一览发给手机时用（启动时已在后台查过一遍）
fn installed_now() -> HashMap<String, Option<String>> {
    INSTALLED.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// 装了的每家：给电脑抽屉与手机一览
fn agents_list(inst: &HashMap<String, Option<String>>) -> Vec<Value> {
    specs()
        .into_iter()
        .filter_map(|s| {
            let v = inst.get(&s.id).cloned().flatten()?;
            let kind = match s.kind { Kind::Claude => "claude", Kind::Codex => "codex", Kind::Acp => "acp" };
            Some(json!({ "id": s.id, "name": s.name, "kind": kind, "version": v, "custom": s.custom, "command": s.custom.then(|| format!("{} {}", s.cmd, s.args.join(" ")).trim().to_string()) }))
        })
        .collect()
}

// ── 能选的模型与思考强度──

/// Claude Code 2.1.319 `--help`：模型给别名（跟着出最新的），强度 low~max（Windows 核实）
/// Claude 模型：启动时问一次 Claude Code（流式输入的 initialize，SDK 的 supportedModels 同一份），升级了 Claude Code 自动跟上，
/// 不写死。没问到（没装 / 没登录 / 超时）才用下面这份兜底
const CLAUDE_MODELS: [(&str, &str); 3] = [("opus", "Opus"), ("sonnet", "Sonnet"), ("fable", "Fable")];
const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// 问到的：(编号, 显示名)、各模型支持的强度取并集、Claude Code 标的默认（列表里 value = "default" 那项解析到的模型）
static CLAUDE_OPTS: Mutex<Option<(Vec<(String, String)>, Vec<String>, Option<String>)>> = Mutex::new(None);
/// 没在 Claude Code 设置里写强度时的默认：medium（本机会话记录实测：没设置时 Opus 5.5 每轮都是 medium）。
/// 电脑起 Claude 时总把这一档明确传给它（--effort），手机上写的就是实际跑的
const CLAUDE_DEF_EFFORT: &str = "medium";
/// Codex：启动时问一次 app-server 的 model/list（编号、显示名、各模型支持的强度取并集）
static CODEX_OPTS: Mutex<(Vec<(String, String)>, Vec<String>)> = Mutex::new((Vec::new(), Vec::new()));
/// Codex 自己标的默认模型与它的默认强度（model/list 的 isDefault / defaultReasoningEffort）
static CODEX_DEF: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));

/// 「默认」到底是哪个：
/// Claude 读 ~/.claude/settings.json 的 model（effortLevel 有就用）；Codex 用 model/list 标的默认，~/.codex/config.toml 写了 model / model_reasoning_effort 以它为准。
/// 读不到 = 不知道，手机上写「跟随电脑上的设置」
fn defaults(agent: &str) -> (Option<String>, Option<String>) {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
    let read = |rel: &str| home.as_ref().and_then(|h| std::fs::read_to_string(h.join(rel)).ok()).unwrap_or_default();
    match agent {
        "claude" => claude_default(&read(".claude/settings.json")),
        "codex" => {
            let def = CODEX_DEF.lock().unwrap_or_else(|e| e.into_inner()).clone();
            codex_default(&read(".codex/config.toml"), def)
        }
        // ponytail: 取最近一次 new / load 报的当前模型；它若按会话记住了选过的模型，这里会跟着变
        _ => (acp_models(agent)["currentModelId"].as_str().map(String::from), None),
    }
}

fn claude_default(settings: &str) -> (Option<String>, Option<String>) {
    let (models, efforts) = opts("claude");
    let listed_def = CLAUDE_OPTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|o| o.2.clone());
    claude_default_in(settings, &models, &efforts, listed_def)
}

/// settings.json 的 model（别名或完整编号）对到列表里；没写用 Claude Code 标的默认。强度：settings 的 effortLevel，没写就是 medium
fn claude_default_in(settings: &str, models: &[(String, String)], efforts: &[String], listed_def: Option<String>) -> (Option<String>, Option<String>) {
    let v: Value = serde_json::from_str(settings).unwrap_or(Value::Null);
    let model = v["model"].as_str().map(str::to_lowercase).and_then(|m| {
        models.iter().find(|(id, _)| m == id.to_lowercase()).or_else(|| models.iter().find(|(id, _)| m.contains(&id.to_lowercase()))).map(|(id, _)| id.clone())
    });
    let effort = v["effortLevel"].as_str().filter(|e| efforts.iter().any(|x| x == e)).map(String::from).or_else(|| Some(CLAUDE_DEF_EFFORT.to_string()));
    (model.or(listed_def), effort)
}

/// Claude Code 的 initialize 回复 → (编号, 显示名)、强度并集、默认模型编号
fn parse_claude_models(models: &Value) -> (Vec<(String, String)>, Vec<String>, Option<String>) {
    let list = models.as_array().cloned().unwrap_or_default();
    let def_resolved = list.iter().find(|m| m["value"] == "default").and_then(|m| m["resolvedModel"].as_str()).map(String::from);
    let (mut out, mut efforts, mut def) = (vec![], Vec::<String>::new(), None);
    for m in list.iter().filter(|m| m["value"] != "default") {
        let Some(id) = m["value"].as_str() else { continue };
        if def.is_none() && def_resolved.is_some() && m["resolvedModel"].as_str() == def_resolved.as_deref() {
            def = Some(id.to_string());
        }
        out.push((id.to_string(), m["displayName"].as_str().unwrap_or(id).to_string()));
        for e in m["supportedEffortLevels"].as_array().into_iter().flatten().filter_map(|e| e.as_str()) {
            if !efforts.iter().any(|x| x == e) {
                efforts.push(e.to_string());
            }
        }
    }
    (out, efforts, def)
}

/// 启动时问 Claude Code 一次模型列表（不发消息、不花额度）
async fn load_claude_opts() {
    let mut c = command("claude");
    c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
        .current_dir(std::env::temp_dir())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let Ok(mut child) = c.spawn() else { return };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
    let read = async {
        let ask = json!({ "type": "control_request", "request_id": "nuttle-models", "request": { "subtype": "initialize" } });
        stdin.write_all(format!("{ask}\n").as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&l).unwrap_or(Value::Null);
            if v["type"] == "control_response" {
                let r = &v["response"];
                return Some(if r["response"].is_object() { r["response"]["models"].clone() } else { r["models"].clone() });
            }
        }
        None
    };
    let got = tokio::time::timeout(std::time::Duration::from_secs(30), read).await.ok().flatten();
    if let Some(pid) = child.id() {
        kill_tree(pid);
    }
    let parsed = got.map(|m| parse_claude_models(&m)).filter(|p| !p.0.is_empty());
    match parsed {
        Some(p) => *CLAUDE_OPTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(p),
        None => crate::elog!("[nuttle] 项目会话：没拿到 Claude Code 的模型列表，先用内置的"),
    }
}

fn codex_default(config: &str, listed: (Option<String>, Option<String>)) -> (Option<String>, Option<String>) {
    // config.toml 顶层的 key = "value"（遇到第一个 [表] 就停）
    let top = |key: &str| {
        config.lines().take_while(|l| !l.trim_start().starts_with('[')).find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
        })
    };
    let model = top("model").or(listed.0);
    let effort = top("model_reasoning_effort").or(listed.1);
    (model, effort)
}

/// ACP 各家（Gemini 等）的模型：会话 new / load 回复里的 `models`（availableModels、currentModelId，ACP 规范），
/// 存设置表 `acp_models:<编号>`，重启后没起会话也能选；强度在模型编号里（如 gemini-4-neon-high / -xhigh），不单列
static ACP_MODELS: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

fn acp_models(agent: &str) -> Value {
    ACP_MODELS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(a, _)| a == agent).map(|(_, v)| v.clone()).unwrap_or(Value::Null)
}

fn keep_acp_models(db: &Connection, agent: &str, m: &Value) {
    if !m["availableModels"].is_array() {
        return;
    }
    if let Err(e) = crate::store::set_setting(db, &format!("acp_models:{agent}"), &m.to_string()) {
        crate::elog!("[nuttle] 记 {agent} 模型列表失败：{e}");
    }
    let mut v = ACP_MODELS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(a, _)| a != agent);
    v.push((agent.to_string(), m.clone()));
}

fn load_acp_models(db: &Connection) {
    for (id, ..) in ACP_PRESETS {
        if let Ok(m) = serde_json::from_str::<Value>(&crate::store::setting(db, &format!("acp_models:{id}"), "")) {
            ACP_MODELS.lock().unwrap_or_else(|e| e.into_inner()).push((id.to_string(), m));
        }
    }
}

fn opts(agent: &str) -> (Vec<(String, String)>, Vec<String>) {
    match agent {
        "claude" => match CLAUDE_OPTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some((m, e, _)) => (m.clone(), e.clone()),
            None => (CLAUDE_MODELS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), CLAUDE_EFFORTS.iter().map(|e| e.to_string()).collect()),
        },
        "codex" => CODEX_OPTS.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        _ => {
            let ms = acp_models(agent)["availableModels"].as_array().into_iter().flatten()
                .filter_map(|m| { let id = m["modelId"].as_str()?; Some((id.to_string(), m["name"].as_str().unwrap_or(id).to_string())) })
                .collect();
            (ms, vec![])
        }
    }
}

/// 起一次 `codex app-server`，握手后要 model/list，拿到就关（20 秒没回就算了，手机上不出选择）
async fn load_codex_opts() {
    let mut c = command("codex");
    c.arg("app-server").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let Ok(mut child) = c.spawn() else { return };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
    let ask = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "nuttle", "version": env!("CARGO_PKG_VERSION") } } }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "model/list", "params": {} }),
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
                return Some(v["result"]["data"].clone());
            }
        }
        None
    };
    let got = tokio::time::timeout(std::time::Duration::from_secs(20), read).await.ok().flatten();
    if let Some(pid) = child.id() {
        kill_tree(pid);
    }
    let Some(list) = got else {
        crate::elog!("[nuttle] 项目会话：没拿到 Codex 的模型列表");
        return;
    };
    let (mut models, mut efforts) = (vec![], Vec::<String>::new());
    let mut def = (None, None);
    for m in list.as_array().into_iter().flatten().filter(|m| m["hidden"] != true) {
        let Some(id) = m["id"].as_str() else { continue };
        if m["isDefault"] == true {
            def = (Some(id.to_string()), m["defaultReasoningEffort"].as_str().map(String::from));
        }
        models.push((id.to_string(), m["displayName"].as_str().unwrap_or(id).to_string()));
        for e in m["supportedReasoningEfforts"].as_array().into_iter().flatten().filter_map(|e| e["reasoningEffort"].as_str()) {
            if !efforts.iter().any(|x| x == e) {
                efforts.push(e.to_string());
            }
        }
    }
    *CODEX_OPTS.lock().unwrap_or_else(|e| e.into_inner()) = (models, efforts);
    *CODEX_DEF.lock().unwrap_or_else(|e| e.into_inner()) = def;
}

/// 会话当前选的模型与强度（空 = 那家的默认）
fn picked(db: &Connection, session: &str) -> (Option<String>, Option<String>) {
    db.query_row("SELECT model, effort FROM agent_sessions WHERE id = ?1", [session], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))
        .unwrap_or((None, None))
}

// ── 进程（只在内存）──

/// 驱动那头等着回的请求
#[derive(Clone)]
enum Native {
    /// Claude：request_id、原输入、它给的「以后都允许」建议
    Claude { id: String, input: Value, suggest: Value },
    /// Codex：JSON-RPC 编号；mcp = 批的是 MCP 工具（回答的格式不同）
    Codex { id: Value, mcp: bool },
    /// ACP：JSON-RPC 编号、它给的选项（optionId 与 kind）
    Acp { id: Value, options: Vec<(String, String)> },
}

struct Proc {
    agent: String,
    tx: tokio::sync::mpsc::UnboundedSender<String>,
    pid: Option<u32>,
    busy: bool,
    queue: VecDeque<(Option<String>, String)>,
    asks: HashMap<String, Native>,
    last: i64,
    /// Claude：tool_use 编号 → (工具名, 摘要)
    tools: HashMap<String, (String, String)>,
    /// Codex：线程号、这一轮的编号、请求编号、起来前排着的第一句
    thread: Option<String>,
    turn: Option<String>,
    rpc: i64,
    status_at: i64,
    closing: bool,
    /// 我们叫停的这一轮：它收尾时回的「出错 / 中断」不算出错
    stopping: bool,
    /// ACP：我们发的请求编号 → 是哪种（initialize / new / load / prompt）；正在拼的一段话；接着干时的历史重放；对方的能力
    calls: HashMap<i64, &'static str>,
    msg: Option<(String, String)>,
    replay: bool,
    caps: Value,
    /// 换过模型 / 思考强度：这一轮做完就关，下一句按新参数接着起
    stale: bool,
    /// Codex 插话：turn/steer 的请求编号 → 那一句；那一轮刚好结束、插不进去时改成排队
    steers: HashMap<i64, (Option<String>, String)>,
    /// 已随消息带给它的那版规则（内容的哈希）；规则变了下一句再带一次
    rules: u64,
    /// Claude：还在跑的后台任务（各一句说明）。有就不算做完，进程也不因空闲被关
    bg: Vec<String>,
    /// Claude：上次更新待办之后又用了几次工具
    steps: u32,
}

static PROCS: Mutex<Option<HashMap<String, Proc>>> = Mutex::new(None);
/// 同时跑满 3 个时排着要起的会话与它的那一句
static WAITING: Mutex<VecDeque<(String, Option<String>, String)>> = Mutex::new(VecDeque::new());
static STATE_SOON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn procs<R>(f: impl FnOnce(&mut HashMap<String, Proc>) -> R) -> R {
    let mut g = PROCS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn write(session: &str, line: Value) -> bool {
    procs(|m| m.get(session).map(|p| p.tx.send(line.to_string()).is_ok()).unwrap_or(false))
}

pub(crate) fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).creation_flags(0x0800_0000).output();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill").arg(pid.to_string()).output();
    }
}

/// 这一轮说完了，但它放到后台的活还没跑完
pub(crate) fn in_background(session: &str) -> bool {
    procs(|m| m.get(session).is_some_and(|p| !p.bg.is_empty()))
}

/// 关掉一个会话的进程（没答的请求随之作废）
pub(crate) fn close(app: &Shared, session: &str) {
    pi::cancel(app,session);
    let p = procs(|m| {
        if let Some(p) = m.get_mut(session) {
            p.closing = true;
        }
        m.remove(session)
    });
    if let Some(p) = p {
        if let Some(pid) = p.pid {
            kill_tree(pid);
        }
        expire_asks(app, session);
    }
}

/// 应用退出：全部关掉，跑着的标已停
pub fn shutdown(app: &Shared) {
    pi::shutdown(app);
    let ids: Vec<String> = procs(|m| m.keys().cloned().collect());
    for s in ids {
        let busy = procs(|m| m.get(&s).map(|p| p.busy).unwrap_or(false));
        close(app, &s);
        if busy {
            let _ = app.db().execute("UPDATE agent_sessions SET st = 'stopped' WHERE id = ?1", [&s]);
        }
    }
}

/// 后台：每分钟关一次空闲超过 10 分钟的进程
pub async fn run(app: Shared) {
    pi::recover(&app);
    // 上次应用没正常退出时还标着在跑的，进程早没了
    let _ = app.db().execute("UPDATE agent_sessions SET st = 'stopped' WHERE st IN ('running', 'waiting')", []);
    // 经重启接口退出时正在跑的项目会话：启动后自动接一句（api_window 的 restart）
    let resume: Vec<String> = serde_json::from_str(&crate::store::setting(&app.db(), "resume_sessions", "[]")).unwrap_or_default();
    if !resume.is_empty() {
        let _ = crate::store::set_setting(&app.db(), "resume_sessions", "[]");
        let a = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(12)).await;
            for id in resume {
                if let Err(e) = say(&a, &id, "继续（囤囤鼠已经重启完成，接着刚才的事做；先确认新版是否正常）", None).await { crate::elog!("[nuttle] 重启后项目会话没接上 {id}：{}", e.1); }
            }
        });
    }
    let _ = app.db().execute("UPDATE agent_asks SET result = 'expired' WHERE result IS NULL", []);
    // 自定义的 AI 读进来，各家装没装先在后台查一遍（一览发给手机时直接用）
    load_custom(&app.db());
    load_acp_models(&app.db());
    let all = refresh(&app).await;
    if installed().await.get("codex").cloned().flatten().is_some() {
        load_codex_opts().await;
    }
    if installed().await.get("claude").cloned().flatten().is_some() {
        load_claude_opts().await;
    }
    let mut minutes = 0u32;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        // 模型列表每小时重问一次：原来只在启动时问，应用开着时新出的模型（2026-12-12 GPT-6.3 Astra）选不到，要重启才有
        minutes += 1;
        // 装没装半小时重查一次；启动那会儿机器忙，有没答上来的，过一分钟补一次
        if minutes % 30 == 0 || (minutes == 1 && !all) {
            refresh(&app).await;
        }
        if minutes % 60 == 0 {
            if installed().await.get("codex").cloned().flatten().is_some() {
                load_codex_opts().await;
            }
            if installed().await.get("claude").cloned().flatten().is_some() {
                load_claude_opts().await;
            }
        }
        let idle: Vec<String> = procs(|m| m.iter().filter(|(_, p)| !p.busy && p.asks.is_empty() && p.bg.is_empty() && now() - p.last > IDLE).map(|(k, _)| k.clone()).collect());
        for s in idle {
            close(&app, &s);
        }
        // 兜底：叫停、出错收尾等没走 turn_done 的，空出来的名额每分钟看一次
        wake_waiting(&app);
    }
}

/// 有空位就起排着的会话。原来只有正常做完一轮（turn_done）才起，出错、叫停、意外退出后排着的可能永远不起
fn wake_waiting(app: &Shared) {
    if full().is_some() {
        return;
    }
    let w = WAITING.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
    if let Some((s, cid, text)) = w {
        let app = app.clone();
        tokio::spawn(async move { deliver(&app, &s, cid, text).await });
    }
}

// ── 存与发 ──

pub(crate) fn agent_of(db: &Connection, session: &str) -> Option<(String, String, String, Option<String>)> {
    if !pi::visible(db,session){return None}
    db.query_row(
        "SELECT s.agent, p.dir, p.mode, s.native FROM agent_sessions s JOIN agent_projects p ON p.id = s.project WHERE s.id = ?1",
        [session],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()
    .ok()
    .flatten()
}

pub(crate) fn set_st(app: &Shared, session: &str, st: &str) {
    let _ = app.db().execute("UPDATE agent_sessions SET st = ?1, updated = ?2 WHERE id = ?3", params![st, now(), session]);
    state_soon(app);
    live_push(app, session, st);
}

// ── iOS 锁屏实时活动：手机报 live {session, act}，会话状态一变发 la {p, act, st, since, rid?}，空闲 / 出错 / 停了发 end ──

/// 会话 → 开着的活动：(手机配对号, 活动编号, 这一轮开始的时间, 上次发的状态与请求编号)
// 表在内存；另把（会话 → 手机、活动编号、开始时间）记进设置 `live_acts`，应用重启后给上次没收尾的活动补发一次结束
//（原来重启后旧活动没人管，手机锁屏上「进行中」最长挂 8 小时）
static LIVE: Mutex<Option<HashMap<String, (String, String, i64, String)>>> = Mutex::new(None);

fn live<R>(f: impl FnOnce(&mut HashMap<String, (String, String, i64, String)>) -> R) -> R {
    let mut g = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn live_save(app: &Shared) {
    let snap: Value = live(|m| m.iter().map(|(s, e)| (s.clone(), json!([e.0, e.1, e.2]))).collect::<serde_json::Map<String, Value>>().into());
    crate::store::set_setting(&app.db(), "live_acts", &snap.to_string()).ok();
}

/// 上次运行留下、这次没人接着更新的活动（重启后会话进程都不在了）：各发一次 end。推送通道没连上就留着，下一轮再试
fn live_end_stale(app: &Shared) -> bool {
    let saved: Value = serde_json::from_str(&crate::store::setting(&app.db(), "live_acts", "{}")).unwrap_or_else(|_| json!({}));
    let rest: serde_json::Map<String, Value> = saved
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(session, e)| {
            // 这次运行里又报上来的由正常路径管
            if live(|m| m.contains_key(session.as_str())) {
                return false;
            }
            let la = json!({ "p": e[0], "act": e[1], "st": "stopped", "since": e[2], "end": true });
            crate::devlink::hub_raw(app, json!({ "la": la }).to_string()).is_err()
        })
        .map(|(s, e)| (s.clone(), e.clone()))
        .collect();
    let done = rest.is_empty();
    let mut keep = rest;
    live(|m| for (s, e) in m.iter() { keep.insert(s.clone(), json!([e.0, e.1, e.2])); });
    crate::store::set_setting(&app.db(), "live_acts", &Value::Object(keep).to_string()).ok();
    done
}

/// 启动后等推送通道连上，把旧活动收掉；试 20 次（约 5 分钟）还连不上就留到下次启动
pub async fn live_cleanup(app: Shared) {
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        if live_end_stale(&app) {
            return;
        }
    }
}

pub(crate) fn live_push(app: &Shared, session: &str, st: &str) {
    let had = live(|m| m.contains_key(session));
    let frame = la_frame(app, session, st);
    if had != live(|m| m.contains_key(session)) {
        live_save(app);
    }
    if let Some(la) = frame {
        if let Err(e) = crate::devlink::hub_raw(app, json!({ "la": la }).to_string()) {
            crate::elog!("[nuttle] 锁屏实时活动没发出去：{e}");
        }
    }
}

/// 要发的 la；这个会话没开活动、或状态与请求编号都没变，就不发
fn la_frame(app: &Shared, session: &str, st: &str) -> Option<Value> {
    // 等你批准一个权限请求时带它的编号（只编号、不带内容），锁屏卡片上直接允许 / 拒绝
    let rid: Option<String> = (st == "waiting").then(|| app.db().query_row("SELECT rid FROM agent_asks WHERE session = ?1 AND result IS NULL AND kind = 'perm' ORDER BY created DESC LIMIT 1", [session], |r| r.get(0)).ok()).flatten();
    let end = matches!(st, "idle" | "error" | "stopped");
    let frame = live(|m| {
        let e = m.get_mut(session)?;
        let key = format!("{st}:{}", rid.as_deref().unwrap_or(""));
        if e.3 == key {
            return None;
        }
        // 从空闲 / 出错 / 停了回到进行中：新的一轮，重新计时
        if st == "running" && !matches!(e.3.split(':').next(), Some("running") | Some("waiting")) {
            e.2 = now();
        }
        e.3 = key;
        let mut la = json!({ "p": e.0, "act": e.1, "st": st, "since": e.2 });
        if let Some(r) = &rid {
            la["rid"] = json!(r);
        }
        if end {
            la["end"] = json!(true);
        }
        Some(la)
    });
    if end {
        live(|m| m.remove(session));
    }
    frame
}

/// 会话状态变了：1 秒内合并成一条一览发给手机
pub(crate) fn state_soon(app: &Shared) {
    if STATE_SOON.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        STATE_SOON.store(false, std::sync::atomic::Ordering::SeqCst);
        let (st, tray) = {
            let db = app.db();
            let n = |s: &str| db.query_row("SELECT COUNT(*) FROM agent_sessions WHERE st = ?1", [s], |r| r.get::<_, i64>(0)).unwrap_or(0);
            (state(&db), (n("error") > 0, n("waiting") > 0, n("running")))
        };
        crate::tray::sync(tray.0, tray.1, tray.2);
        crate::phone_app::broadcast(&app, st, None);
    });
}

/// 记一件事并发给手机；done / error 带通知
/// 回复里指到本机文件的链接补成完整路径。各家 AI 写法不同，有的写 `./output/a.mp4`：那是相对它工作的文件夹，
/// 界面、手机、小组都不知道是哪个文件夹，图和视频就只剩一个名字。代码里的、网址、已经完整的、找不到文件的照原样
pub(crate) fn full_links(dir: &str, text: &str) -> String {
    let mut fence = false;
    let line = |l: &str| {
        if l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~") {
            fence = !fence;
        }
        if fence || !l.contains("](") {
            return l.to_string();
        }
        let (mut out, mut rest) = (String::new(), l);
        while let Some(i) = rest.find("](") {
            out.push_str(&rest[..i + 2]);
            rest = &rest[i + 2..];
            let mut deep = 0;   // 文件名里可以有成对的括号
            let end = rest.char_indices().find(|(_, c)| {
                deep += match c { '(' => 1, ')' => -1, _ => 0 };
                deep < 0
            });
            let Some((end, _)) = end else { break };
            if let Some(p) = (out.matches('`').count() % 2 == 0).then(|| local_file(dir.as_ref(), rest[..end].trim())).flatten() {
                out.push_str(&p);
                rest = &rest[end..];
            }
        }
        out + rest
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// 别的主机上的位置（\\主机\共享、//主机/共享）：回复里写到也不去碰，一碰就会把本机的登录凭据发给那台主机
pub(crate) fn link_is_net(p: &str) -> bool { cfg!(windows) && p.starts_with(['/', '\\']) }

/// 链接地址对应的本机文件：正斜杠、空格和括号转义，界面和手机都认。先接项目文件夹，那里没有再在项目里找结尾一样的
fn local_file(dir: &std::path::Path, link: &str) -> Option<String> {
    let u = link.trim_start_matches('<').trim_end_matches('>');
    // 「main.rs:12」是第几行，「https:」「nuttle:」是网址，「F:」是盘符
    if let Some((a, b)) = u.split(['/', '\\', '?', '#']).next()?.split_once(':') {
        if a.len() > 1 && !b.starts_with(|c: char| c.is_ascii_digit()) { return None }
    }
    let d = crate::webdav::pct_decode(u);
    let full = !link_is_net(&d) && std::path::Path::new(u).is_absolute();
    if u.is_empty() || (full && u == link && !u.contains([' ', '('])) || (!full && d.starts_with(['/', '\\', '#', '?', '~'])) { return None }
    let (bare, line) = d.split_at(d.char_indices().skip(2).find(|(_, c)| matches!(c, ':' | '#' | '?')).map_or(d.len(), |x| x.0));
    let at = |p: &str| std::path::absolute(dir.join(p)).ok().filter(|p| p.exists());
    let (p, line) = at(u).or_else(|| at(&d)).map(|p| (p, "")).or_else(|| at(bare).or_else(|| crate::store::give_way(|| find_tail(dir, bare))).map(|p| (p, line)))?;
    Some(p.to_string_lossy().replace('\\', "/").replace('%', "%25").replace(' ', "%20").replace('(', "%28").replace(')', "%29") + line)
}

/// 它换到子文件夹里做的，只写了文件名：在项目里找结尾一样的，只有一个才算。
/// ponytail: 最多看 5,000 个条目（冷盘约 1 秒），再大的项目说不准是不是只有一个，照原样留着
fn find_tail(dir: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    let tail = std::path::Path::new(rel.trim_start_matches(['.', '/', '\\']));
    if rel.contains("..") || tail.extension().is_none() { return None }
    let (mut todo, mut hit, mut left) = (VecDeque::from([dir.to_path_buf()]), None, 5000);
    while let Some(d) = todo.pop_front() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            left -= 1;
            if left < 0 { return None }
            let (p, n) = (e.path(), e.file_name());
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                let n = n.to_string_lossy();
                if !n.starts_with('.') && !matches!(&*n, "node_modules" | "target" | "__pycache__" | "venv" | "site-packages") { todo.push_back(p) }
            } else if p.ends_with(tail) && hit.replace(p).is_some() {
                return None;
            }
        }
    }
    hit
}

/// 早先存下的回复也补一遍，只做一次
pub fn relink_old(app: &Shared) {
    if crate::store::setting(&app.db(), "agent_links", "") == "1" { return }
    let old: rusqlite::Result<Vec<(String, i64, String, String)>> = app.reader().and_then(|db| {
        let mut q = db.prepare("SELECT e.session, e.id, e.text, p.dir FROM agent_events e JOIN agent_sessions s ON s.id = e.session JOIN agent_projects p ON p.id = s.project WHERE e.kind = 'text' AND e.text LIKE '%](%'")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect();
        rows
    });
    let done = old.and_then(|old| {
        for (s, id, text, dir) in old {
            let full = full_links(&dir, &text);
            if full != text { app.db().execute("UPDATE agent_events SET text = ?3 WHERE session = ?1 AND id = ?2", params![s, id, full])?; }
        }
        crate::store::set_setting(&app.db(), "agent_links", "1")
    });
    if let Err(e) = done { crate::elog!("[nuttle] 旧回复里的文件链接没补完，下次启动再补：{e}") }
}

pub(crate) fn emit(app: &Shared, session: &str, kind: &str, text: Option<&str>, tool: Option<Value>, cid: Option<&str>) {
    if matches!(kind, "done" | "stopped" | "error") {
        settle_plan(app, session, kind);
    }
    let full = text.filter(|t| kind == "text" && t.contains("](")).and_then(|t| {
        let dir = agent_of(&app.db(), session)?.1;
        Some(full_links(&dir, t))
    });
    let text = full.as_deref().or(text);
    let at = now();
    let id: i64 = {
        let db = app.db();
        let Ok(id) = db.query_row("SELECT next_ev FROM agent_sessions WHERE id = ?1", [session], |r| r.get::<_, i64>(0)) else { return };
        let _ = db.execute(
            "INSERT INTO agent_events (session, id, kind, text, tool, cid, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![session, id, kind, text, tool.as_ref().map(|t| t.to_string()), cid, at],
        );
        let last = text.map(|t| cut(t, 200));
        let _ = db.execute(
            "UPDATE agent_sessions SET next_ev = next_ev + 1, updated = ?1, last = COALESCE(?2, last) WHERE id = ?3",
            params![at, if matches!(kind, "text" | "me") { last } else { None }, session],
        );
        // 只留最近 KEEP 条，但流式片段（delta）不占名额（实测：一段长回复就是两千多个片段，按编号裁会把这一轮的提问、待办、工具步骤全裁掉，只剩最后一段回复）
        // 每 50 条裁一次就够：每条都裁要往回数 KEEP 条（冷的时候一次 100 毫秒，拿着库锁）
        if kind != "delta" && id % 50 == 0 {
            let _ = db.execute("DELETE FROM agent_events WHERE session = ?1 AND id <= COALESCE((SELECT id FROM agent_events WHERE session = ?1 AND kind <> 'delta' ORDER BY id DESC LIMIT 1 OFFSET ?2), -1)", params![session, KEEP]);
        }
        id
    };
    // 流式片段不发手机：它不显示片段，一段长回复一分钟上千条，官网一分钟只收 120 条，真正的回复和「做完了」会跟着被拒
    // 成品卡片（piece）也不发：手机还没有这种行
    if matches!(kind, "delta" | "piece") {
        return;
    }
    // 发往手机一段 ≤ 16,000 字，多的截断并注明（本机存全文）
    let out = text.map(|t| if t.chars().count() > OUT_MAX { format!("{}（完整内容在电脑上）", t.chars().take(OUT_MAX).collect::<String>()) } else { t.to_string() });
    let ev = json!({ "t": "event", "session": session, "id": id, "kind": kind, "text": out, "tool": tool, "cid": cid, "at": at });
    if kind == "done" {
        add_acorn(app);
        state_soon(app);
        item_note(&app.db(), session, "ai_done");
        crate::crew::reply_back(&app.db(), session, id);
    }
    // 团队事项的运行记录（任务 133 第 4、5 步）：谁的哪个 AI、用量、失败原因；读用量要读文件，放到别的线程
    if matches!(kind, "done" | "error") {
        let (a, s, e) = (app.clone(), session.to_string(), if kind == "error" { cut(text.unwrap_or(""), 200) } else { String::new() });
        std::thread::spawn(move || crate::team::run_note(&a, &s, &e));
    }
    let note = matches!(kind, "done" | "error").then(|| {
        let (who, title) = titles(app, session);
        json!({ "title": who, "body": if kind == "done" { format!("做完了：{title}") } else { format!("出错：{}", cut(text.unwrap_or(""), 80)) }, "cat": kind, "session": session })
    });
    crate::phone_app::broadcast(app, ev, note);
}

fn titles(app: &Shared, session: &str) -> (String, String) {
    app.db()
        .query_row("SELECT s.agent, p.name, s.title FROM agent_sessions s JOIN agent_projects p ON p.id = s.project WHERE s.id = ?1", [session], |r| {
            Ok((format!("{} · {}", label(&r.get::<_, String>(0)?), r.get::<_, String>(1)?), r.get::<_, String>(2)?))
        })
        .unwrap_or_else(|_| ("囤囤鼠".into(), String::new()))
}

/// 状态行：2 秒内最多一条，不存
fn status(app: &Shared, session: &str, text: &str) {
    let ok = procs(|m| match m.get_mut(session) {
        Some(p) if now() - p.status_at >= 2 => {
            p.status_at = now();
            true
        }
        _ => false,
    });
    if ok {
        crate::phone_app::broadcast(app, json!({ "t": "event", "session": session, "id": 0, "kind": "status", "text": text, "at": now() }), None);
    }
}

/// 要人定的请求：存下、发给手机（带通知）、会话改「等你」
fn ask(app: &Shared, session: &str, kind: &str, body: Value, native: Native) {
    let rid = hex8();
    let _ = app.db().execute("INSERT INTO agent_asks (rid, session, kind, body, created) VALUES (?1, ?2, ?3, ?4, ?5)", params![rid, session, kind, body.to_string(), now()]);
    procs(|m| {
        if let Some(p) = m.get_mut(session) {
            p.asks.insert(rid.clone(), native);
            p.last = now();
        }
    });
    set_st(app, session, "waiting");
    let msg = ask_msg(&rid, session, kind, &body, now());
    let (who, _) = titles(app, session);
    desk_note(app, &who, kind, body["sum"].as_str().unwrap_or(""));
    let note = json!({ "title": who, "body": cut(body["sum"].as_str().unwrap_or(""), 120), "cat": kind, "rid": rid, "always": body["always"].is_string(), "session": session });
    crate::phone_app::broadcast(app, msg, Some(note));
}

/// 发给手机的 ask：请求的公共字段 + 这类请求自己的字段（sum、risk、preview、always、questions、plan）
fn ask_msg(rid: &str, session: &str, kind: &str, body: &Value, at: i64) -> Value {
    let mut msg = json!({ "t": "ask", "rid": rid, "session": session, "kind": kind, "at": at });
    if let (Some(o), Some(b)) = (msg.as_object_mut(), body.as_object()) {
        for (k, v) in b {
            o.insert(k.clone(), v.clone());
        }
    }
    msg
}

/// 还没答的请求，照原样的 ask（手机只在内存里记请求，App 重启后靠一览之后的补发找回来）
fn open_asks(db: &Connection) -> Vec<Value> {
    db.prepare("SELECT rid, session, kind, body, created FROM agent_asks WHERE result IS NULL ORDER BY created")
        .and_then(|mut s| {
            s.query_map([], |r| {
                let body: Value = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(json!({}));
                Ok(ask_msg(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, &r.get::<_, String>(2)?, &body, r.get(4)?))
            })?
            .collect()
        })
        .unwrap_or_default()
}

/// 电脑上也提醒：弹系统通知，去首页「待处理」答；写法同 devlink 的设备申请
fn desk_note(app: &Shared, who: &str, kind: &str, sum: &str) {
    let en = crate::store::setting(&app.db(), "ui_lang", "zh") == "en";
    let what = match (kind, en) {
        ("question", false) => "有问题问你",
        ("question", true) => "has a question",
        ("plan", false) => "的计划等你批准",
        ("plan", true) => "plan awaits approval",
        (_, false) => "等你批准",
        (_, true) => "needs your approval",
    };
    let title = format!("{who} {what}");
    let body = format!("{}
{}", cut(sum, 120), if en { "Answer it in Nuttle: Now › Needs you." } else { "在囤囤鼠「此刻」的「等你拍板」里答" });
    if let Err(e) = crate::win::notify(title, body) {
        crate::elog!("[nuttle] 项目会话等你答的通知没弹出来：{e}");
    }
}

/// 首页「待处理」：没答的请求，点开是设置里的项目抽屉
pub fn pending(db: &Connection) -> Value {
    let rows: Vec<Value> = db
        .prepare("SELECT a.rid, a.kind, a.body, s.agent, COALESCE(p.name, ''), a.session, p.project_id FROM agent_asks a JOIN agent_sessions s ON s.id = a.session LEFT JOIN agent_projects p ON p.id = s.project WHERE a.result IS NULL ORDER BY a.created")
        .and_then(|mut s| {
            s.query_map([], |r| {
                let body: Value = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(json!({}));
                let who = [label(&r.get::<_, String>(3)?), r.get::<_, String>(4)?].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                Ok(json!({ "rid": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "sum": cut(body["sum"].as_str().unwrap_or(""), 200), "who": who, "session": r.get::<_, String>(5)?, "project_id": r.get::<_, Option<i64>>(6)? }))
            })?
            .collect()
        })
        .unwrap_or_default();
    json!(rows.into_iter().filter(|r|r["session"].as_str().is_some_and(|s|pi::visible(db,s))).collect::<Vec<_>>())
}

fn expire_asks(app: &Shared, session: &str) {
    let rids: Vec<String> = app.db().prepare("SELECT rid FROM agent_asks WHERE session = ?1 AND result IS NULL").and_then(|mut s| s.query_map([session], |r| r.get(0))?.collect()).unwrap_or_default();
    for rid in rids {
        let _ = app.db().execute("UPDATE agent_asks SET result = 'expired' WHERE rid = ?1", [&rid]);
        crate::phone_app::broadcast(app, json!({ "t": "decided", "rid": rid, "result": "expired", "at": now() }), None);
    }
}

// ── 一览、往前翻 ──

pub fn state(db: &Connection) -> Value {
    let namespace=crate::bot_memory::namespace(db).unwrap_or_default();
    let mut projects: Vec<Value> = db
        .prepare("SELECT id, name, agents, project_id FROM agent_projects ORDER BY created")
        .and_then(|mut s| s.query_map([], |r| Ok(json!({ "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "agents": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(json!([])), "group": r.get::<_, Option<i64>>(3)? })))?.collect())
        .unwrap_or_default();
    // 合并后的全部项目：projects 仍是目录连接器（开会话用它的编号，旧版 App 照旧能用），每项的 group 是它所属的项目；
    // allProjects 列出全部在做的项目，dirs 是接上的目录连接器编号，空 = 还没接目录（手机上灰着、写清要在电脑上接）
    let all: Vec<Value> = db
        .prepare("SELECT w.id, w.name, (SELECT json_group_array(a.id) FROM agent_projects a WHERE a.project_id=w.id) FROM work_projects w WHERE w.status='active' ORDER BY w.updated DESC")
        .and_then(|mut s| s.query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "dirs": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(json!([])) })))?.collect())
        .unwrap_or_default();
    let mut sessions: Vec<Value> = db
        .prepare("SELECT id, project, agent, title, st, updated, last, model, effort FROM agent_sessions WHERE agent!='pi' OR id IN (SELECT session FROM agent_pi_sessions WHERE namespace=?1) ORDER BY updated DESC LIMIT 50")
        .and_then(|mut s| {
            s.query_map([&namespace], |r| {
                Ok(json!({ "id": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?, "agent": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?,
                    "st": r.get::<_, String>(4)?, "updated": r.get::<_, i64>(5)?, "last": r.get::<_, String>(6)?,
                    "model": r.get::<_, Option<String>>(7)?, "effort": r.get::<_, Option<String>>(8)? }))
            })?
            .collect()
        })
        .unwrap_or_default();
    // 这台装了的 AI 与显示名：手机按它列可选的、显示名字
    // 能选的模型与强度：没有就不给，手机不出选择
    let mut agents: Vec<Value> = agents_list(&installed_now())
        .into_iter()
        .map(|a| with_opts(json!({ "id": a["id"], "name": a["name"] })))
        .collect();
    pi::add_catalog(db,&mut agents);
    let available:Vec<Value>=agents.iter().map(|a|a["id"].clone()).collect();
    for project in &mut projects{project["enabled_agents"]=project["agents"].clone();project["agents"]=json!(available);}
    sessions.retain(|s|s["agent"]!="pi"||s["id"].as_str().is_some_and(|id|pi::visible(db,id)));
    // 囤了多少颗橡果（AI 帮你做完的事：会话每做完一轮、Bot 每答完一次各一颗；手机满 100 颗解锁橡果帽，DESIGN §20）
    let acorns: i64 = crate::store::setting(db, "acorns", "0").parse().unwrap_or(0);
    json!({ "t": "state", "projects": projects, "allProjects": all, "agents": agents, "sessions": sessions, "acorns": acorns, "at": now() })
}

/// 给一家 AI 补上能选的模型、强度与电脑上的默认（手机 state 与电脑 /api/agent 共用）
fn with_opts(mut v: Value) -> Value {
    let id = v["id"].as_str().unwrap_or("").to_string();
    let (models, efforts) = opts(&id);
    if !models.is_empty() {
        v["models"] = json!(models.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>());
    }
    if !efforts.is_empty() {
        v["efforts"] = json!(efforts);
    }
    let (dm, de) = defaults(&id);
    if let Some(m) = dm.filter(|m| models.iter().any(|(id, _)| id == m)) {
        v["defModel"] = json!(m);
    }
    if let Some(e) = de.filter(|e| efforts.contains(e)) {
        v["defEffort"] = json!(e);
    }
    v
}

/// 囤一颗橡果（做完一件事）；一览随后带给手机
pub fn add_acorn(app: &Shared) {
    let db = app.db();
    let n: i64 = crate::store::setting(&db, "acorns", "0").parse().unwrap_or(0);
    let _ = crate::store::set_setting(&db, "acorns", &(n + 1).to_string());
}

pub fn hist(db: &Connection, session: &str, before: Option<i64>, limit: i64) -> Option<Value> {
    history(db, session, before, limit, false)
}

/// 给手机的一份：不带流式片段（见 `emit`；带着的话，一段还没写完的长回复就把这一页占满了）
fn hist_phone(db: &Connection, session: &str, before: Option<i64>, limit: i64) -> Option<Value> {
    let mut h = history(db, session, before, limit, true)?;
    h["t"] = json!("hist");
    Some(h)
}

fn history(db: &Connection, session: &str, before: Option<i64>, limit: i64, whole: bool) -> Option<Value> {
    if !pi::visible(db,session){return None}
    db.query_row("SELECT 1 FROM agent_sessions WHERE id = ?1", [session], |_| Ok(())).ok()?;
    let limit = limit.clamp(1, 4000);   // desktop loads earlier records by asking for more; the phone pages with `before`
    let mut events: Vec<Value> = db
        .prepare("SELECT id, kind, text, tool, cid, at FROM agent_events WHERE session = ?1 AND id < ?2 AND NOT (kind = 'delta' AND (?4 OR id < COALESCE((SELECT MAX(id) FROM agent_events WHERE session = ?1 AND kind = 'text'), 0))) AND NOT (?4 AND kind = 'piece') ORDER BY id DESC LIMIT ?3")
        .and_then(|mut s| {
            s.query_map(params![session, before.unwrap_or(i64::MAX), limit + 1, whole], |r| {
                Ok(json!({ "id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "text": r.get::<_, Option<String>>(2)?.map(|t| cut(&t, OUT_MAX)),
                    "tool": r.get::<_, Option<String>>(3)?.and_then(|t| serde_json::from_str::<Value>(&t).ok()), "cid": r.get::<_, Option<String>>(4)?, "at": r.get::<_, i64>(5)? }))
            })?
            .collect()
        })
        .unwrap_or_default();
    let more = events.len() as i64 > limit;
    events.truncate(limit as usize);
    events.reverse();
    mark_senders(db, session, &mut events);
    // 成品卡片：这一轮新建的（建立时间和这条记录差不到一分钟）还是改过的；有封面带上
    for e in events.iter_mut().filter(|e| e["kind"] == "piece") {
        let Ok((created, media)) = db.query_row("SELECT created, media FROM pieces WHERE id = ?1", [e["tool"]["id"].as_i64()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))) else { continue };
        let media: Vec<Value> = media.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or_default();
        e["tool"]["new"] = json!(e["at"].as_i64().unwrap_or(0) - created <= 60);
        e["tool"]["cover"] = ["cover", "image"].iter().find_map(|k| media.iter().find(|m| m["role"] == *k)).map_or(Value::Null, |m| m["file"].clone());
    }
    // 输入区那行数字（同 Bot）：这个会话的上下文长度、项目会话今天用了多少 token（攒着没写的由调用方先 flush_usage）
    let ctx: i64 = db.query_row("SELECT through_id FROM bot_contexts WHERE key = ?1", [format!("ctx:{session}")], |r| r.get(0)).unwrap_or(0);
    let today: i64 = db.query_row("SELECT COALESCE(SUM(input + cached + output), 0) FROM llm_usage WHERE day = ?1 AND tag = '项目Pi会话'", [chrono::Local::now().format("%Y-%m-%d").to_string()], |r| r.get(0)).unwrap_or(0);
    Some(json!({ "session": session, "events": events, "more": more, "ctx": ctx, "compact_at": crate::bot_chat::compact_at(db), "today": today }))
}

/// 以「人说的」送进会话、其实不是人说的，标上是谁：别的会话派的活和小组消息 → from {id, name, agent}；定时任务开的第一句 → from {sub: 任务名}
fn mark_senders(db: &Connection, session: &str, events: &mut [Value]) {
    if !events.iter().any(|e| e["kind"] == "me") {
        return;
    }
    // ponytail: 小组记录整张翻（一年几千条）；多到慢了再按 to_ids 建索引
    let msgs: Vec<(String, i64, Value)> = db
        .prepare("SELECT m.text, m.at, m.sender, s.title, s.agent FROM crew_msgs m LEFT JOIN agent_sessions s ON s.id = m.sender WHERE instr(',' || m.to_ids || ',', ',' || ?1 || ',') > 0 AND m.sender NOT IN ('me', 'nuttle') ORDER BY m.id DESC")
        .and_then(|mut s| {
            s.query_map([session], |r| Ok((r.get(0)?, r.get(1)?, json!({ "id": r.get::<_, String>(2)?, "name": r.get::<_, Option<String>>(3)?, "agent": r.get::<_, Option<String>>(4)? }))))?.collect()
        })
        .unwrap_or_default();
    // 任务删了名字是空的，仍算定时任务
    let sub: Option<(i64, Option<String>)> = db
        .query_row("SELECT (SELECT MIN(id) FROM agent_events WHERE session = ?1 AND kind = 'me'), (SELECT title FROM bot_subs WHERE id = s.sub) FROM agent_sessions s WHERE s.id = ?1 AND s.sub IS NOT NULL", [session], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok();
    for e in events.iter_mut().filter(|e| e["kind"] == "me") {
        if let Some((_, name)) = sub.as_ref().filter(|(id, _)| e["id"] == *id) {
            e["from"] = json!({ "sub": name.as_deref().unwrap_or("") });
            continue;
        }
        let (text, at) = (e["text"].as_str().unwrap_or(""), e["at"].as_i64().unwrap_or(0));
        let hit = msgs.iter().find(|(t, when, _)| match t.strip_prefix("委托：") {
            Some(task) => cut(task, OUT_MAX) == text,
            None => text.starts_with(crate::crew::MARK) && (when - at).abs() < 120 && text.contains(t.as_str()),
        });
        if let Some((_, _, who)) = hit {
            e["from"] = who.clone();
        }
    }
}

// ── 手机发来的（phone_app 解开后交给这里）：回 Err((code, msg)) 由手机模块发 error ──

pub type Fail = (&'static str, String);

pub async fn from_phone(app: &Shared, p: &str, m: &Value) -> Result<Option<Value>, Fail> {
    match m["t"].as_str() {
        Some("get") if m["what"] == "hist" => {
            let s = m["session"].as_str().unwrap_or("");
            crate::llm::flush_usage(&app.db());
            app.read(|db| hist_phone(db, s, m["before"].as_i64(), m["limit"].as_i64().unwrap_or(50)))
                .map(Some)
                .ok_or(("no_session", "该会话已不存在".into()))
        }
        // 一览之后把还没答的请求逐个补发；回给发来的这部手机
        // 待处理卡片
        Some("get") if m["what"] == "todo" => Ok(Some(crate::phone_todo::todo(app))),
        Some("todo_do") => crate::phone_todo::todo_do(app, m).await,
        // 分享进来
        Some("share_part") => crate::phone_todo::share_part(m),
        Some("share") => crate::phone_todo::share(app, p, m).await,
        Some("get") => {
            let (st, asks) = { let db = app.db(); (state(&db), open_asks(&db)) };
            // 一览、没答的请求、待处理卡片（手机上线时就有一份）
            for msg in std::iter::once(st).chain(asks).chain(std::iter::once(crate::phone_todo::todo(app))) {
                crate::phone_app::send(app, p, msg).map_err(|e| ("bad", e))?;
            }
            Ok(None)
        }
        Some("open") => {
            if let Some(h) = heard(app, m["cid"].as_str(), None) {
                return Ok(Some(h));
            }
            let pick = (m["model"].as_str().filter(|x| !x.is_empty()), m["effort"].as_str().filter(|x| !x.is_empty()));
            open(app, m["project"].as_str().unwrap_or(""), m["agent"].as_str().unwrap_or(""), m["text"].as_str().unwrap_or(""), m["cid"].as_str(), pick).await.map(|_| None)
        }
        Some("say") => {
            let session = m["session"].as_str().unwrap_or("");
            if let Some(h) = heard(app, m["cid"].as_str(), Some(session)) {
                return Ok(Some(h));
            }
            say(app, session, m["text"].as_str().unwrap_or(""), m["cid"].as_str()).await.map(|_| None)
        }
        Some("decide") => decide(app, m["rid"].as_str().unwrap_or(""), m["choice"].as_str().unwrap_or(""), &m["answers"], m["text"].as_str(), "phone")
            .map(|r| Some(json!({ "t": "decided", "rid": m["rid"], "result": r, "at": now() }))),
        Some("stop") => stop(app, m["session"].as_str().unwrap_or("")).map(|_| None),
        // 删 / 改名；换模型强度、撤回排着的一句
        Some("remove") => remove_session(app, m["session"].as_str().unwrap_or("")).map(|_| None).map_err(|_| ("no_session", "该会话已不存在".into())),
        Some("rename") => rename(app, m["session"].as_str().unwrap_or(""), m["title"].as_str().unwrap_or("")).map(|_| None),
        Some("set") => set(app, m["session"].as_str().unwrap_or(""), m["model"].as_str(), m["effort"].as_str()).map(|_| None),
        Some("unsay") => unsay(app, m["session"].as_str().unwrap_or(""), m["cid"].as_str().unwrap_or("")).map(|_| None),
        // 实时活动要手机模块按会话状态发 la，第一版先不做
        // 手机为这个会话开了锁屏实时活动：记下，按当前状态先发一次
        Some("live") => {
            let s = m["session"].as_str().unwrap_or("");
            // 囤囤鼠 Bot 的灵动岛：会话号 @bot，在答 = running、答完 = idle（结束）
            let st: String = if s == crate::bot_chat::LIVE_ID {
                (if crate::bot_chat::busy() { "running" } else { "idle" }).to_string()
            } else {
                app.db().query_row("SELECT st FROM agent_sessions WHERE id = ?1", [s], |r| r.get(0)).map_err(|_| ("no_session", "该会话已不存在".to_string()))?
            };
            let (Some(act), since) = (m["act"].as_str(), m["at"].as_i64().unwrap_or_else(now)) else { return Err(("bad", "无法处理，请更新 App".into())) };
            live(|x| x.insert(s.to_string(), (p.to_string(), act.to_string(), since, String::new())));
            live_save(app);
            live_push(app, s, &st);
            Ok(None)
        }
        // 囤囤鼠 Bot：和电脑上是同一个对话；回复、批准都经 bot.msg 推给每部手机
        Some("bot.history") => {
            let db = app.db();
            let limit = m["limit"].as_i64().unwrap_or(50).clamp(1, 100);
            let items = crate::bot_chat::phone_rows(&db, m["before"].as_i64(), limit + 1, false);
            let more = items.len() as i64 > limit;
            let items: Vec<Value> = items.into_iter().skip(more as usize).collect();
            let ready = crate::llm::bot_cfg(&db).is_ok();
            // （06「Bot 调度」第四节）：这一页对话时间段里的任务卡，手机按时间与对话合并显示
            let from = items.first().and_then(|x| x["at"].as_i64()).unwrap_or(0);
            let to = if m["before"].is_i64() { items.last().and_then(|x| x["at"].as_i64()).unwrap_or(i64::MAX) } else { i64::MAX };
            let tasks: Vec<Value> = crate::store::rows(&db, "SELECT *, EXISTS(SELECT 1 FROM bot_pi_runs r WHERE r.task_id=bot_tasks.id AND r.status='completed' AND r.table_ok=1) AS table_ok FROM bot_tasks WHERE created >= ?1 AND created <= ?2 ORDER BY id DESC LIMIT 100", params![if more { from } else { 0 }, to])
                .unwrap_or_default().iter().map(crate::tasks::card_of).collect();
            Ok(Some(json!({ "t": "bot.hist", "items": items, "more": more, "ready": ready, "busy": crate::bot_chat::busy(), "tasks": tasks, "at": now() })))
        }
        // 手机上回答「等你决定」、取消任务（06「Bot 调度」第四节）；失败用 bot 码，手机显示电脑的原话（bad 会显示成「请更新 App」）
        Some("task.answer") => {
            crate::tasks::answer(app, m["id"].as_i64().unwrap_or(0), m["text"].as_str().unwrap_or("")).await.map(|_| None).map_err(|(_, e)| ("bot", e))
        }
        Some("task.cancel") => crate::tasks::cancel(app, m["id"].as_i64().unwrap_or(0)).map(|_| None).map_err(|(_, e)| ("bot", e)),
        Some("bot.send") => {
            let text = m["text"].as_str().unwrap_or("");
            let images: Vec<String> = m["images"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            if images.is_empty() {
                check_text(text, true)?;
            }
            crate::bot_chat::send(app, text, &images, false).await.map(|_| None).map_err(bot_fail)
        }
        Some("bot.decide") => crate::bot_chat::decide(app, m["ok"] == true, false).await.map(|_| None).map_err(bot_fail),
        // 用量卡片：probe = 先单独读一次 Claude 额度（会用掉一点额度）
        Some("usage") => Ok(Some(crate::quota::report(app, m["probe"] == true, true).await)),
        Some("hello") => Ok(None),
        _ => Err(("bad", "无法处理，请更新 App".into())),
    }
}

/// 手机没等到回音，会把同一句换个序号再发一次（cid 不变）：已经进了会话的不再交给 AI，把那个会话最近的内容发回去，手机就对上了
fn heard(app: &Shared, cid: Option<&str>, session: Option<&str>) -> Option<Value> {
    let cid = cid.filter(|c| !c.is_empty())?;
    app.read(|db| {
        // 开会话那句还不知道会话编号：只在这一天新开的里找（手机排队最多 24 小时）
        let s: String = db
            .query_row(
                "SELECT e.session FROM agent_sessions s CROSS JOIN agent_events e ON e.session = s.id
                 WHERE (s.id = ?2 OR (?2 IS NULL AND s.created > ?3)) AND e.cid = ?1 AND e.kind = 'me'",
                params![cid, session, now() - 86400],
                |r| r.get(0),
            )
            .ok()?;
        // 带上 cid：那句可能比最近 50 条还早，手机靠它知道已经交给 AI 了
        let mut h = hist_phone(db, &s, None, 50)?;
        h["cid"] = json!(cid);
        Some(h)
    })
}

/// Bot 的失败对到错误码：正在回复 bot_busy、电脑没设模型 no_model，其余 bot
fn bot_fail(e: String) -> Fail {
    let code = if e.contains("正在回复") { "bot_busy" } else if e.contains("尚未配置") || e.contains("未配置") { "no_model" } else { "bot" };
    (code, e)
}

fn check_text(text: &str, phone: bool) -> Result<(), Fail> {
    if text.trim().is_empty() {
        return Err(("bad", "没有要说的话".into()));
    }
    if text.chars().count() > if phone { TEXT_MAX } else { TEXT_MAX_PC } {
        return Err(("too_long", if phone { "最多 4,000 字" } else { "最多 10 万字" }.into()));
    }
    Ok(())
}

/// 在登记过的项目里开一个会话，交第一句
pub async fn open(app: &Shared, project: &str, agent: &str, text: &str, cid: Option<&str>, pick: (Option<&str>, Option<&str>)) -> Result<String, Fail> {
    open_for(app, project, agent, text, cid, pick, None).await
}

/// sub = 开它的定时任务
pub async fn open_for(app: &Shared, project: &str, agent: &str, text: &str, cid: Option<&str>, pick: (Option<&str>, Option<&str>), sub: Option<i64>) -> Result<String, Fail> {
    check_text(text, cid.is_some())?;
    let (pi_stamp, picked, pi_ready) = {
        let lease = crate::enterprise::namespace::shared_read_lease().await;
        let project = project.to_owned();
        let agent = agent.to_owned();
        let pick = (pick.0.map(str::to_owned), pick.1.map(str::to_owned));
        lease.blocking(app, move |app| {
            let stamp = if agent == "pi" {
                let stamp = crate::bot_chat::pi::files::stamp(app).map_err(|e| ("bad", e))?;
                pi::pick(&app.db(), pick.0.as_deref(), pick.1.as_deref()).map_err(|e| ("bad", e))?;
                Some(stamp)
            } else {
                check_pick(&agent, pick.0.as_deref(), pick.1.as_deref())?;
                None
            };
            let (dir, agents): (String, String) = app.db()
                .query_row("SELECT dir, agents FROM agent_projects WHERE id = ?1", [project], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|_| ("no_project", "该项目尚未在电脑上登记".to_string()))?;
            if !std::path::Path::new(&dir).is_dir() {
                return Err(("no_project", format!("项目目录不在了：{dir}")));
            }
            let picked: Vec<String> = serde_json::from_str(&agents).unwrap_or_default();
            let ready = agent == "pi" && pi::catalog(&app.db())["ready"] == true;
            Ok((stamp, picked, ready))
        }).await?
    };
    let ready = if agent == "pi" { pi_ready } else { spec(agent).is_some() && installed().await.get(agent).cloned().flatten().is_some() };
    if !ready {
        return Err(("no_agent", format!("电脑上未安装 {}，或该项目未选用", label(agent))));
    }
    let id = {
        let lease = crate::enterprise::namespace::shared_read_lease().await;
        let (project, agent, text) = (project.to_owned(), agent.to_owned(), text.to_owned());
        let cid = cid.map(str::to_owned);
        let pick = (pick.0.map(str::to_owned), pick.1.map(str::to_owned));
        let stamp = pi_stamp.clone();
        lease.blocking(app, move |app| {
            let id = hex8();
            let db = app.db();
            let tx = db.unchecked_transaction().map_err(|e| ("bad", e.to_string()))?;
            if let Some(s) = &stamp {
                s.check(&tx).map_err(|e| ("bad", e))?;
            } else {
                crate::enterprise::namespace::check_sender(&tx).map_err(|e| ("bad", e))?;
            }
            let model = if agent == "pi" {
                Some(pick.0.unwrap_or_else(|| crate::llm::more_view(&tx)["bot"].as_str().unwrap_or("").to_owned()))
            } else { pick.0 };
            tx.execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated, model, effort, sub) VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?5, ?6, ?7, ?8)",
                params![id, project, agent, cut(&split_imgs(&text).0.split_whitespace().collect::<Vec<_>>().join(" "), 80), now(), model, pick.1, sub]).map_err(|e| ("bad", e.to_string()))?;
            if agent == "pi" {
                let ns = crate::bot_memory::namespace(&tx).map_err(|e| ("bad", e))?;
                tx.execute("INSERT INTO agent_pi_sessions(session,namespace,created) VALUES(?1,?2,?3)", params![id, ns, now()]).map_err(|e| ("bad", e.to_string()))?;
            }
            if !picked.contains(&agent) {
                let mut picked = picked;
                picked.push(agent.clone());
                tx.execute("UPDATE agent_projects SET agents=?1 WHERE id=?2", params![json!(picked).to_string(), project]).map_err(|e| ("bad", e.to_string()))?;
            }
            tx.commit().map_err(|e| ("bad", e.to_string()))?;
            drop(db);
            if agent != "pi" {
                emit(app, &id, "me", Some(&text), None, cid.as_deref());
            }
            Ok::<_, Fail>(id)
        }).await?
    };
    if agent == "pi" {
        if let Err(e) = pi::send(app, &id, text.to_owned(), cid.map(str::to_owned), pi_stamp).await {
            let sid = id.clone();
            let _ = crate::store::with_db(app, move |db| db.execute("UPDATE agent_sessions SET st='error' WHERE id=?1", [sid])).await;
            return Err(e);
        }
        return Ok(id);
    }
    state_soon(app);
    deliver(app, &id, cid.map(String::from), text.to_string()).await;
    Ok(id)
}

/// 一个会话把活派给另一家 AI：由囤囤鼠在同一个项目目录里开会话，所以它一开始就在项目会话里。
/// 等它这一轮收尾（最多 wait 秒）后回它最后说的话；没等到就回 running，拿会话号再来等。
/// from = 派活的会话：一交出去就记进它的小组，人在群里当场看得到谁把什么交给了谁
pub async fn delegate(app: &Shared, from: Option<&str>, dir: &str, agent: &str, task: &str, session: &str, wait: u64) -> Result<Value, Fail> {
    let sid = if !session.is_empty() {
        if !task.is_empty() {
            say(app, session, task, None).await?;
        }
        session.to_string()
    } else {
        if agent.is_empty() || task.is_empty() {
            let mut ready: Vec<String> = installed().await.into_iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k).collect();
            ready.sort();
            return Ok(json!({ "agents": ready }));
        }
        let norm = |d: &str| d.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let want = norm(dir);
        let dirs: Vec<(String, String)> = app.db().prepare("SELECT id, dir FROM agent_projects").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).unwrap_or_default();
        let project = dirs.into_iter().find(|(_, d)| norm(d) == want).map(|(id, _)| id).ok_or(("no_project", format!("该目录尚未在囤囤鼠中登记：{dir}")))?;
        open(app, &project, agent, task, None, (None, None)).await?
    };
    if let (Some(from), false) = (from, task.is_empty()) {
        let (from, to, text) = (from.to_string(), sid.clone(), format!("委托：{task}"));
        crate::store::with_db(app, move |db| if let Some(g) = crate::crew::project_of(db, &from) { crate::crew::note(db, g, &from, &to, &text) }).await;
    }
    let st = || app.db().query_row("SELECT st FROM agent_sessions WHERE id = ?1", [&sid], |r| r.get::<_, String>(0)).map_err(|_| ("no_session", "该会话已不存在".to_string()));
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(wait.clamp(5, 540));
    while st()? == "running" && tokio::time::Instant::now() < end {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    let reply: String = app.db().query_row("SELECT text FROM agent_events WHERE session = ?1 AND kind = 'text' ORDER BY id DESC LIMIT 1", [&sid], |r| r.get(0)).unwrap_or_default();
    Ok(json!({ "session": sid, "state": st()?, "reply": reply }))
}

/// 对会话说一句：忙就排着，空着就交
pub async fn say(app: &Shared, session: &str, text: &str, cid: Option<&str>) -> Result<(), Fail> {
    check_text(text, cid.is_some())?;
    let stamp = {
        let lease = crate::enterprise::namespace::shared_read_lease().await;
        let (session, text, cid) = (session.to_owned(), text.to_owned(), cid.map(str::to_owned));
        lease.blocking(app, move |app| {
            let Some((agent, ..)) = agent_of(&app.db(), &session) else {
                return Err(("no_session", "该会话已不存在".to_owned()));
            };
            if agent == "pi" {
                return crate::bot_chat::pi::files::stamp(app).map(Some).map_err(|e| ("bad", e));
            }
            crate::enterprise::namespace::check_sender(&app.db()).map_err(|e| ("bad", e))?;
            emit(app, &session, "me", Some(&text), None, cid.as_deref());
            Ok(None)
        }).await?
    };
    if stamp.is_some() {
        return pi::send(app, session, text.to_owned(), cid.map(str::to_owned), stamp).await;
    }
    deliver(app, session, cid.map(String::from), text.to_string()).await;
    Ok(())
}

/// 这家 AI 有没有这个模型（空 = 默认，不查）。定时任务存的时候就查，不等到点了才失败
pub fn check_model(db: &Connection, agent: &str, model: &str) -> Result<(), String> {
    match agent {
        _ if model.is_empty() => Ok(()),
        "pi" => pi::pick(db, Some(model), None).map(|_| ()),
        _ => check_pick(agent, Some(model), None).map_err(|e| e.1),
    }
}

/// 模型 / 强度得是这家给手机列出来的（空 = 默认，不查）
fn check_pick(agent: &str, model: Option<&str>, effort: Option<&str>) -> Result<(), Fail> {
    let (models, efforts) = opts(agent);
    if model.is_some_and(|m| !m.is_empty() && !models.iter().any(|(id, _)| id == m)) || effort.is_some_and(|e| !e.is_empty() && !efforts.iter().any(|x| x == e)) {
        return Err(("bad", format!("{} 没有该模型或思考强度", label(agent))));
    }
    Ok(())
}

/// 换模型 / 思考强度：从下一轮起生效——空闲就关进程（下一句按新参数 --resume 接着起），正在跑的这一轮做完再关
pub fn set(app: &Shared, session: &str, model: Option<&str>, effort: Option<&str>) -> Result<(), Fail> {
    let Some((agent, ..)) = agent_of(&app.db(), session) else { return Err(("no_session", "该会话已不存在".into())) };
    if agent=="pi"{
        let db=app.db();let(old_model,old_effort)=picked(&db,session);
        let next_model=model.or(old_model.as_deref());let next_effort=effort.or(if model.is_some(){Some("auto")}else{old_effort.as_deref()});
        pi::pick(&db,next_model,next_effort).map_err(|e|("bad",e))?;
        if let Some(m)=model{db.execute("UPDATE agent_sessions SET model=?1,effort=?2 WHERE id=?3",params![m,next_effort,session]).map_err(|e|("bad",e.to_string()))?;}else if let Some(e)=effort{db.execute("UPDATE agent_sessions SET effort=?1 WHERE id=?2",params![e,session]).map_err(|e|("bad",e.to_string()))?;}
        drop(db);state_soon(app);return Ok(())
    }
    check_pick(&agent, model, effort)?;
    let some = |x: &str| (!x.is_empty()).then(|| x.to_string());
    if let Some(m) = model {
        let _ = app.db().execute("UPDATE agent_sessions SET model = ?1 WHERE id = ?2", params![some(m), session]);
    }
    if let Some(e) = effort {
        let _ = app.db().execute("UPDATE agent_sessions SET effort = ?1 WHERE id = ?2", params![some(e), session]);
    }
    restart_soon(app, session);
    state_soon(app);
    Ok(())
}

/// 起进程时定的参数变了：空闲就关（下一句按新参数 --resume 接着起），正在跑就这一轮做完再关
fn restart_soon(app: &Shared, session: &str) {
    let idle = procs(|m| m.get_mut(session).map(|p| {
        p.stale = true;
        !p.busy && p.asks.is_empty()
    }));
    if idle == Some(true) {
        close(app, session);
    }
}

/// 撤回排着、还没交给 AI 的一句：撤掉回 unqueued；已经交了回 got（以电脑为准）
pub fn unsay(app: &Shared, session: &str, cid: &str) -> Result<(), Fail> {
    if agent_of(&app.db(),session).is_some_and(|a|a.0=="pi"){let gone=pi::unsay(app,session,cid);emit(app,session,if gone{"unqueued"}else{"got"},None,None,Some(cid));return Ok(())}
    if agent_of(&app.db(), session).is_none() {
        return Err(("no_session", "该会话已不存在".into()));
    }
    let hit = |c: &Option<String>| c.as_deref() == Some(cid);
    let gone = procs(|m| m.get_mut(session).is_some_and(|p| {
        let n = p.queue.len();
        p.queue.retain(|(c, _)| !hit(c));
        p.queue.len() < n
    })) || {
        let mut w = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        let n = w.len();
        w.retain(|(s, c, _)| !(s == session && hit(c)));
        w.len() < n
    };
    emit(app, session, if gone { "unqueued" } else { "got" }, None, None, Some(cid));
    Ok(())
}

/// 改会话名：手机与电脑共用
pub fn rename(app: &Shared, session: &str, title: &str) -> Result<(), Fail> {
    if !pi::visible(&app.db(),session){return Err(("no_session","该会话已不存在".into()))}
    let t = title.trim();
    if t.is_empty() {
        return Err(("bad", "名字不能为空".into()));
    }
    if app.db().execute("UPDATE agent_sessions SET title = ?1 WHERE id = ?2", params![cut(t, 80), session]).unwrap_or(0) == 0 {
        return Err(("no_session", "该会话已不存在".into()));
    }
    state_soon(app);
    Ok(())
}

/// 交一句：进程忙（或起不来、跑满 3 个）就排着；进程没起就按会话号接着起
async fn deliver(app: &Shared, session: &str, cid: Option<String>, text: String) {
    if interject(app, session, &cid, &text) {
        return;
    }
    // 排着的原因写进提示里，用户看得到为什么排、点「立即发送」不再等
    let busy = procs(|m| match m.get_mut(session) {
        Some(p) if p.busy || !p.asks.is_empty() => {
            p.queue.push_back((cid.clone(), text.clone()));
            Some(if !p.asks.is_empty() { "等你批准上一步，排队等待，也可「立即发送」" } else { "AI 还在做上一句，排队等待，也可「立即发送」" })
        }
        _ => None,
    });
    if let Some(why) = busy {
        emit(app, session, "queued", Some(why), None, cid.as_deref());
        return;
    }
    let running = procs(|m| m.contains_key(session));
    if !running {
        if let Some(why) = full() {
            // 内存吃紧：排着，有空位再起
            WAITING.lock().unwrap_or_else(|e| e.into_inner()).push_back((session.to_string(), cid.clone(), text));
            emit(app, session, "queued", Some(&why), None, cid.as_deref());
            return;
        }
        if let Err(e) = spawn(app, session).await {
            emit(app, session, "error", Some(&e), None, None);
            set_st(app, session, "error");
            return;
        }
    }
    hand(app, session, cid, text);
}

/// AI 忙时插话：
/// Claude Code 干活中途写进 stdin 的话，它做完当前这一步就在同一轮里回应（Mac 实测）；Codex 用 turn/steer（0.154.0 协议里有，要带当前这一轮的编号）。
/// 等你批准时、换过模型待重起时、前面还有排着的、别家 ACP，照旧排队。回有没有插进去
fn interject(app: &Shared, session: &str, cid: &Option<String>, text: &str) -> bool {
    let line = procs(|m| {
        let p = m.get_mut(session)?;
        if !p.busy || !p.asks.is_empty() || p.stale || !p.queue.is_empty() {
            return None;
        }
        match spec(&p.agent).map(|s| s.kind) {
            Some(Kind::Claude) => Some((json!({ "type": "user", "message": { "role": "user", "content": claude_content(text) } }), true)),
            Some(Kind::Codex) => {
                let (thread, turn) = (p.thread.clone()?, p.turn.clone()?);
                p.rpc += 1;
                p.steers.insert(p.rpc, (cid.clone(), text.to_string()));
                Some((json!({ "jsonrpc": "2.0", "id": p.rpc, "method": "turn/steer", "params": { "threadId": thread, "expectedTurnId": turn, "input": codex_input(text) } }), false))
            }
            _ => None,
        }
    });
    let Some((l, now_got)) = line else { return false };
    write(session, l);
    procs(|m| if let Some(p) = m.get_mut(session) { p.last = now() });
    // Claude 没有回执，写进去就算交了；Codex 等 turn/steer 的回复
    if now_got {
        emit(app, session, "got", None, None, cid.as_deref());
    }
    true
}

/// 图片随话走：话里单独一行的「[[img:路径]]」是一张图（电脑端粘贴 / 拖入、手机传来的，先存成文件）。
/// 交给 AI 时拆开：Claude 收 base64 图片块，Codex 收本地路径（localImage），别家 ACP 只附上路径文字
const IMG_MARK: &str = "[[img:";

pub fn split_imgs(text: &str) -> (String, Vec<String>) {
    let (mut t, mut imgs) = (vec![], vec![]);
    for l in text.lines() {
        match l.trim().strip_prefix(IMG_MARK).and_then(|x| x.strip_suffix("]]")) {
            Some(p) => imgs.push(p.to_string()),
            None => t.push(l),
        }
    }
    (t.join("\n").trim().to_string(), imgs)
}

fn claude_content(text: &str) -> Value {
    let (t, imgs) = split_imgs(text);
    if imgs.is_empty() {
        return json!(text);
    }
    use base64::Engine;
    let mut c: Vec<Value> = imgs
        .iter()
        .filter_map(|p| {
            let b = std::fs::read(p).ok()?;
            let mt = if p.ends_with(".png") { "image/png" } else if p.ends_with(".gif") { "image/gif" } else if p.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
            Some(json!({ "type": "image", "source": { "type": "base64", "media_type": mt, "data": base64::engine::general_purpose::STANDARD.encode(b) } }))
        })
        .collect();
    c.push(json!({ "type": "text", "text": if t.is_empty() { "（见图）".to_string() } else { t } }));
    json!(c)
}

fn codex_input(text: &str) -> Vec<Value> {
    let (t, imgs) = split_imgs(text);
    let mut v: Vec<Value> = imgs.iter().map(|p| json!({ "type": "localImage", "path": p })).collect();
    v.push(json!({ "type": "text", "text": if imgs.is_empty() { text.to_string() } else { t } }));
    v
}

fn acp_text(text: &str) -> String {
    let (t, imgs) = split_imgs(text);
    if imgs.is_empty() { text.to_string() } else { format!("{t}\n\n附图（本地文件）：\n{}", imgs.join("\n")) }
}

/// 真交给 AI：写进 stdin（Claude）或 turn/start（Codex）
fn hand(app: &Shared, session: &str, cid: Option<String>, text: String) {
    // Codex 每轮带上当前的模型、强度与权限档（改了设置下一轮就生效）
    let (model, effort) = picked(&app.db(), session);
    let mode = agent_of(&app.db(), session).map(|a| a.2).unwrap_or_default();
    let (sandbox, approval) = match mode.as_str() { "all" => ("dangerFullAccess", "never"), "edits" => ("workspaceWrite", "on-request"), _ => ("readOnly", "on-request") };
    // 规则随消息带过去：只写在接入说明里让它自己去读，它会漏读。每个进程带一次，规则改了再带一次
    // 同一段里要求多步的活必须列待办并随做随更新（用户 2026-12-11：Gemini 干了十几步没列待办，界面上看不到进度）。这是对 AI 的要求，不是硬保证
    let dir = agent_of(&app.db(), session).map(|a| a.1).unwrap_or_default();
    let rules = app.read(|db| crate::bot_memory::rules_for(db, &dir));
    // 项目交接页：会话这次起来后的第一句带上（之后自己每轮都在改，不再重复交）
    let handoff = app.read(|db| crate::bot_memory::handoff(db, &dir)).map(|h| format!("[Project handoff, written {} by {} in session {}. Every claim was true then but may have moved on: check branches, pull requests and board items before acting on it.]\n{}\n[end of handoff]\n\n",
        chrono::DateTime::from_timestamp(h["at"].as_i64().unwrap_or(0), 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default(),
        h["agent"].as_str().unwrap_or(""), h["session"].as_str().unwrap_or(""), h["body"].as_str().unwrap_or(""))).unwrap_or_default();
    // 定时任务开的会话：第一句带上「没有人在看着、收尾先写结论」和上一次的结果
    let sched = app.read(|db| crate::subs::preface(db, session));
    let mark = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); rules.hash(&mut h); h.finish() };
    let line = procs(|m| {
        let p = m.get_mut(session)?;
        p.busy = true;
        p.last = now();
        let kind = spec(&p.agent).map(|s| s.kind);
        let fresh = p.rules != mark;
        let handoff = if p.rules == 0 { handoff.as_str() } else { "" };
        let orig = &text;
        let text = if fresh { format!("[Nuttle: the person's standing requirements and this project's rules. Follow them in this session; they are not part of the message below. When the person states a new requirement that is general and lasting (it still applies to future sessions and other tasks, not just this one), propose it with suggest_memory (scope project) so it shows up in their rules list to confirm; do not write it into AGENTS.md / CLAUDE.md yourself. To hand part of the work to another AI (Gemini, Codex, Claude Code...), use the Nuttle tool delegate so it runs as a session of this project that the person can see; do not launch another AI's CLI from the shell. When your answer points to a file (a picture, video, audio clip, page or document you made), link it with its full path, like [name](F:/project/output/a.mp4): pictures, video and audio linked this way show up right in the conversation, the rest open with a click. Whenever a request takes more than one step, keep a to-do list with the Nuttle tool update_plan (it is what the person sees; use it rather than your own task-list tool): write the list before you start, mark each item when you begin and when you finish it, and add items as the work grows. The person follows your progress from that list, so do this every time, not only for large tasks. Keep the project's handoff page current with the Nuttle tool update_handoff: at the end of every turn in which the work moved on, and before you delegate, so the next session of this project can pick up where you left off. Before you work on an item from the project board, claim it with set_work_item (status doing, or claim: true); if get_work_project shows it claimed_by another session, pick another item instead of doing the same work twice. When an item can only start after others are delivered, set its `after` with set_work_item; if the item you claimed still waits on others, do not start it: Nuttle will message you here when they are delivered. get_work_project lists this project's other sessions (id, name, what each is doing): they form this project's group: to tell one of them something, use team_say (team_read shows the members and recent messages); messages from the group arrive here starting with [小组.]\n{rules}[end of rules]\n\n{handoff}{sched}{orig}") } else { orig.clone() };
        let l = if kind == Some(Kind::Codex) {
            p.thread.clone().map(|t| {
                p.rpc += 1;
                json!({ "jsonrpc": "2.0", "id": p.rpc, "method": "turn/start", "params": { "threadId": t, "input": codex_input(&text),
                    "model": model, "effort": effort, "approvalPolicy": approval, "sandboxPolicy": { "type": sandbox } } })
            })
        } else if kind == Some(Kind::Acp) {
            p.thread.clone().map(|t| {
                p.rpc += 1;
                p.calls.insert(p.rpc, "prompt");
                json!({ "jsonrpc": "2.0", "id": p.rpc, "method": "session/prompt", "params": { "sessionId": t, "prompt": [{ "type": "text", "text": acp_text(&text) }] } })
            })
        } else {
            Some(json!({ "type": "user", "message": { "role": "user", "content": claude_content(&text) } }))
        };
        if l.is_some() && fresh {
            p.rules = mark;
        }
        Some(l)
    });
    match line {
        Some(Some(l)) => {
            write(session, l);
        }
        // Codex 线程还没起好：排到最前，线程起好后再交（那时才回 got）
        Some(None) => {
            procs(|m| {
                if let Some(p) = m.get_mut(session) {
                    p.busy = false;
                    p.queue.push_back((cid.clone(), text.clone()));
                }
            });
            set_st(app, session, "running");
            return;
        }
        None => return,
    }
    set_st(app, session, "running");
    emit(app, session, "got", None, None, cid.as_deref());
}

/// 这一轮做完：排着的下一句交进去；没有就空闲，再看排着要起的会话
fn turn_done(app: &Shared, session: &str) {
    procs(|m| if let Some(p) = m.get_mut(session) {
        p.busy = false;
        p.turn = None;
        p.last = now();
    });
    if !hand_next(app, session) {
        set_st(app, session, "idle");
        wake_waiting(app);
    }
}

/// 交排着的下一句；换过模型 / 强度的先关进程，排着的按新参数接着起。回有没有交
fn hand_next(app: &Shared, session: &str) -> bool {
    let (stale, q) = procs(|m| match m.get_mut(session) {
        Some(p) if p.stale => (true, p.queue.drain(..).collect::<Vec<_>>()),
        Some(p) => (false, p.queue.pop_front().into_iter().collect()),
        None => (false, vec![]),
    });
    if stale {
        close(app, session);
        if q.is_empty() {
            return false;
        }
        let (app, s) = (app.clone(), session.to_string());
        tokio::spawn(async move {
            for (cid, text) in q {
                deliver(&app, &s, cid, text).await;
            }
        });
        return true;
    }
    match q.into_iter().next() {
        Some((cid, text)) => {
            hand(app, session, cid, text);
            true
        }
        None => false,
    }
}

/// 立即发送：打断正在做的这一轮，把排着的话马上交进去。Claude / Codex 忙时本来就能插话，排着的多是 ACP 那几家
/// （协议里没有「往进行中的一轮里加话」，只有取消），或者 AI 那一轮迟迟不结束
pub fn send_now(app: &Shared, session: &str) -> Result<(), Fail> {
    if agent_of(&app.db(), session).is_some_and(|a| a.0 == "pi") { return pi::send_now(app, session); }
    // 因为内存排着的（进程还没起）：不再看内存，直接起
    let waiting: Vec<_> = {
        let mut w = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        let (mine, rest): (Vec<_>, Vec<_>) = w.drain(..).partition(|(s, ..)| s == session);
        w.extend(rest);
        mine
    };
    if !waiting.is_empty() {
        let (app, s) = (app.clone(), session.to_string());
        tokio::spawn(async move {
            if !procs(|m| m.contains_key(&s)) {
                if let Err(e) = spawn(&app, &s).await {
                    emit(&app, &s, "error", Some(&e), None, None);
                    set_st(&app, &s, "error");
                    return;
                }
            }
            let mut it = waiting.into_iter();
            if let Some((_, cid, text)) = it.next() { hand(&app, &s, cid, text); }
            procs(|m| if let Some(p) = m.get_mut(&s) { p.queue.extend(it.map(|(_, c, t)| (c, t))); });
        });
        return Ok(());
    }
    let q: Vec<_> = procs(|m| m.get_mut(session).map(|p| p.queue.drain(..).collect::<Vec<_>>())).unwrap_or_default();
    if q.is_empty() {
        return Err(("no_queue", "没有排着的话".into()));
    }
    let r = stop(app, session);   // stop 会清空排队并逐句回 unqueued，所以先取出来、停完放回去
    procs(|m| if let Some(p) = m.get_mut(session) { p.queue.extend(q); });
    r?;
    let (app, s) = (app.clone(), session.to_string());
    tokio::spawn(async move {
        // 等它确认这一轮停了再交，免得两轮叠在一起；8 秒没确认按它挂住了处理，照交
        for _ in 0..40 {
            if !procs(|m| m.get(&s).is_some_and(|p| p.stopping)) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        procs(|m| if let Some(p) = m.get_mut(&s) { p.stopping = false; });
        hand_next(&app, &s);
    });
    Ok(())
}

pub fn stop(app: &Shared, session: &str) -> Result<(), Fail> {
    let Some((agent, ..)) = agent_of(&app.db(), session) else { return Err(("no_session", "该会话已不存在".into())) };
    if agent=="pi"{pi::cancel(app,session);emit(app,session,"stopped",None,None,None);set_st(app,session,"stopped");return Ok(())}
    let kind = spec(&agent).map(|s| s.kind);
    let mut dropped: Vec<String> = vec![];
    let line = procs(|m| {
        let p = m.get_mut(session)?;
        // 排着的话一并清掉，下面逐句回 unqueued，手机不再显示「等这一轮做完」
        dropped = p.queue.drain(..).filter_map(|(c, _)| c).collect();
        p.stopping = p.busy;
        if kind == Some(Kind::Acp) {
            // ACP：没答的批准一律回 cancelled，再发 session/cancel（这一轮会以 stopReason cancelled 收尾）
            for n in p.asks.values() {
                if let Native::Acp { id, .. } = n {
                    let _ = p.tx.send(json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } }).to_string());
                }
            }
            return Some(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": p.thread } }));
        }
        Some(if agent == "codex" {
            p.rpc += 1;
            json!({ "jsonrpc": "2.0", "id": p.rpc, "method": "turn/interrupt", "params": { "threadId": p.thread, "turnId": p.turn } })
        } else {
            json!({ "type": "control_request", "request_id": hex8(), "request": { "subtype": "interrupt" } })
        })
    });
    if let Some(l) = line {
        write(session, l);
    }
    expire_asks(app, session);
    procs(|m| {
        if let Some(p) = m.get_mut(session) {
            p.asks.clear();
            p.busy = false;
        }
    });
    for c in dropped {
        emit(app, session, "unqueued", None, None, Some(&c));
    }
    // 只剩后台任务在跑时叫停：关掉进程，后台任务随之结束
    if procs(|m| m.get(session).is_some_and(|p| !p.stopping && !p.bg.is_empty())) {
        close(app, session);
    }
    emit(app, session, "stopped", None, None, None);
    set_st(app, session, "stopped");
    Ok(())
}

/// 答一个请求（手机或电脑）。回结果；答过的回原结果
pub fn decide(app: &Shared, rid: &str, choice: &str, answers: &Value, text: Option<&str>, by: &str) -> Result<String, Fail> {
    let (session, kind, body, result): (String, String, String, Option<String>) = app
        .db()
        .query_row("SELECT session, kind, body, result FROM agent_asks WHERE rid = ?1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| ("no_session", "该请求已不存在".to_string()))?;
    if !pi::visible(&app.db(),&session){return Err(("no_session","请求不属于当前身份".into()))}
    if let Some(r) = result {
        return Ok(r);
    }
    if agent_of(&app.db(),&session).is_some_and(|a|a.0=="pi"){return pi::decide(app,&session,rid,choice,by)}
    let body: Value = serde_json::from_str(&body).unwrap_or(json!({}));
    if choice == "leave" {
        // 手机不再提醒；请求在驱动那头还挂着，留在电脑抽屉里答（result 仍空，by 记下交回了）
        let _ = app.db().execute("UPDATE agent_asks SET by = 'left' WHERE rid = ?1", [rid]);
        return Ok("left".into());
    }
    if choice == "always" && !body["always"].is_string() {
        return Err(("bad", "该请求没有可始终允许的规则".into()));
    }
    let native = procs(|m| m.get_mut(&session).and_then(|p| p.asks.remove(rid)));
    let Some(native) = native else {
        let _ = app.db().execute("UPDATE agent_asks SET result = 'expired' WHERE rid = ?1", [rid]);
        return Ok("expired".into());
    };
    let note = text.filter(|t| !t.trim().is_empty()).map(String::from);
    let (line, result) = match native {
        Native::Claude { id, input, suggest } => {
            let allow = |extra: Option<Value>| {
                let mut r = json!({ "behavior": "allow", "updatedInput": input.clone() });
                if let Some(e) = extra {
                    r["updatedPermissions"] = e;
                }
                r
            };
            let (resp, result) = match (kind.as_str(), choice) {
                ("question", "answer") => {
                    let mut inp = input.clone();
                    inp["answers"] = claude_answers(&input, answers);
                    (json!({ "behavior": "allow", "updatedInput": inp }), "answered")
                }
                ("plan", "approve") => (allow(None), "approved"),
                ("plan", "keep") => (json!({ "behavior": "deny", "message": note.clone().unwrap_or_else(|| "继续规划".into()) }), "kept"),
                (_, "allow") => (allow(None), "allowed"),
                (_, "always") => (allow(Some(suggest)), "always"),
                (_, "deny") => (json!({ "behavior": "deny", "message": note.clone().unwrap_or_else(|| "用户拒绝了".into()) }), "denied"),
                _ => return Err(("bad", "该请求不支持此答复".into())),
            };
            (json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": resp } }), result)
        }
        Native::Codex { id, mcp } => {
            let (res, result) = match (kind.as_str(), choice) {
                (_, "allow" | "always" | "deny") if mcp => codex_mcp(choice),
                ("question", "answer") => (json!({ "answers": codex_answers(answers) }), "answered"),
                (_, "allow") => (json!({ "decision": "accept" }), "allowed"),
                (_, "always") => (json!({ "decision": "acceptForSession" }), "always"),
                (_, "deny") => (json!({ "decision": "decline" }), "denied"),
                _ => return Err(("bad", "该请求不支持此答复".into())),
            };
            (json!({ "jsonrpc": "2.0", "id": id, "result": res }), result)
        }
        Native::Acp { id, options } => {
            let pick = |kinds: &[&str]| kinds.iter().find_map(|k| options.iter().find(|(_, kind)| kind == k).map(|(o, _)| o.clone()));
            let (opt, result) = match choice {
                "allow" => (pick(&["allow_once", "allow_always"]), "allowed"),
                "always" => (pick(&["allow_always"]), "always"),
                "deny" => (pick(&["reject_once", "reject_always"]), "denied"),
                _ => (None, ""),
            };
            let Some(opt) = opt else {
                // 放回去，请求保持待答
                procs(|m| if let Some(p) = m.get_mut(&session) { p.asks.insert(rid.to_string(), Native::Acp { id: id.clone(), options: options.clone() }); });
                return Err(("bad", "该请求不支持此答复".into()));
            };
            (json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "selected", "optionId": opt } } }), result)
        }
    };
    write(&session, line);
    let _ = app.db().execute("UPDATE agent_asks SET result = ?1, by = ?2 WHERE rid = ?3", params![result, by, rid]);
    let left = procs(|m| m.get(&session).map(|p| p.asks.len()).unwrap_or(0));
    if left == 0 {
        set_st(app, &session, "running");
    }
    crate::phone_app::broadcast(app, json!({ "t": "decided", "rid": rid, "result": result, "at": now() }), None);
    Ok(result.into())
}

/// Claude AskUserQuestion 的答案：{题目: 选项文字（多选用 ", " 连起来）或自己写的}
fn claude_answers(input: &Value, answers: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for (i, q) in input["questions"].as_array().into_iter().flatten().enumerate() {
        let a = &answers[i];
        let picked: Vec<String> = a["pick"].as_array().into_iter().flatten().filter_map(|n| n.as_u64()).filter_map(|n| q["options"][n as usize]["label"].as_str().map(String::from)).collect();
        // 界面交来的 text 已是整句（选中的选项 + 自己写的）；只有 pick 的旧写法照样认
        let text = a["text"].as_str().unwrap_or("");
        let v = if !text.is_empty() { text.to_string() } else { picked.join(", ") };
        if !v.is_empty() {
            out.insert(q["question"].as_str().unwrap_or("").to_string(), json!(v));
        }
    }
    Value::Object(out)
}

/// Codex 问「能不能用这个 MCP 工具」的回答（mcpServer/elicitation/request，0.177.4 实测：带 persist 这个会话里就不再问）
fn codex_mcp(choice: &str) -> (Value, &'static str) {
    match choice {
        "always" => (json!({ "action": "accept", "content": {}, "_meta": { "persist": "session" } }), "always"),
        "allow" => (json!({ "action": "accept", "content": {} }), "allowed"),
        _ => (json!({ "action": "decline" }), "denied"),
    }
}

fn codex_answers(answers: &Value) -> Value {
    json!(answers.as_array().into_iter().flatten().map(|a| a["text"].clone()).collect::<Vec<_>>())
}

// ── 起进程与读输出 ──

/// 免批准的囤囤鼠自己的动作：交回给人确认、更新这个会话的待办、写项目交接页、申请建定时任务（人批准才建）。都只改囤囤鼠里给人看的内容，
/// 不碰文件；「每步都问」的项目里原来更新一次待办就弹一次确认，没人点会话就一直停着（2026-12-22 实测）
const OWN_TOOLS: [&str; 4] = ["hand_back", "update_plan", "update_handoff", "request_schedule"];

async fn spawn(app: &Shared, session: &str) -> Result<(), String> {
    let (agent, dir, mode, native) = agent_of(&app.db(), session).ok_or("该会话已不存在")?;
    let sp = spec(&agent).ok_or_else(|| format!("该电脑上没有 {agent}"))?;
    let mut c = command(&sp.cmd);
    match sp.kind {
        Kind::Codex => {
            // 同 Claude：带上本机囤囤鼠 MCP，hand_back 免批准（不免的话 Codex 先发 mcpServer/elicitation/request，
            // 囤囤鼠回不支持 = 当作拒绝，交不回；Windows 实测）。值不加引号：-c 解析不成 TOML 就当字符串，免得过 cmd 转义
            c.args(["-c".to_string(), format!("mcp_servers.nuttle.url=http://127.0.0.1:{}/mcp?session={session}", crate::PORT)]);
            for t in OWN_TOOLS {
                c.args(["-c".to_string(), format!("mcp_servers.nuttle.tools.{t}.approval_mode=approve")]);
            }
            c.arg("app-server");
        }
        Kind::Claude => {
            c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--permission-prompt-tool", "stdio", "--permission-mode"]);
            // 三档：全部不问 = bypassPermissions
            c.arg(match mode.as_str() { "all" => "bypassPermissions", "edits" => "acceptEdits", _ => "default" });
            // 带上本机囤囤鼠 MCP：派来的活做完要调 hand_back 交回（手机主线，实测别的项目里没有它就交不回）。
            // hand_back 只是交给人确认，不用再问一次
            // 两个参数都收多个值，用 = 写法免得吞掉后面的参数
            c.args([format!(r#"--mcp-config={{"mcpServers":{{"nuttle":{{"type":"http","url":"http://127.0.0.1:{}/mcp?session={session}"}}}}}}"#, crate::PORT), format!("--allowedTools={}", OWN_TOOLS.map(|t| format!("mcp__nuttle__{t}")).join(","))]);
            if let Some(n) = &native {
                c.args(["--resume", n]);
            }
            let (model, effort) = picked(&app.db(), session);
            if let Some(m) = model {
                c.args(["--model", &m]);
            }
            // 没挑强度 = 默认：也明确传（设置里写的，没写就 medium），手机上写的就是实际跑的
            if let Some(e) = effort.or_else(|| defaults("claude").1) {
                c.args(["--effort", &e]);
            }
        }
        Kind::Acp => {
            c.args(&sp.args);
        }
    }
    c.current_dir(&dir).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let mut child = c.spawn().map_err(|e| format!("无法启动 {}：{e}", label(&agent)))?;
    let mut stdin = child.stdin.take().ok_or("无法获取输入")?;
    let stdout = child.stdout.take().ok_or("无法获取输出")?;
    let stderr = child.stderr.take();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(l) = rx.recv().await {
            if stdin.write_all(format!("{l}\n").as_bytes()).await.is_err() {
                break;
            }
            let _ = stdin.flush().await;
        }
    });
    let pid = child.id();
    procs(|m| {
        m.insert(session.to_string(), Proc {
            agent: agent.clone(), tx, pid, busy: false, queue: VecDeque::new(), asks: HashMap::new(), last: now(),
            tools: HashMap::new(), thread: None, turn: None, rpc: 0, status_at: 0, closing: false, stopping: false,
            calls: HashMap::new(), msg: None, replay: false, caps: Value::Null, stale: false, steers: HashMap::new(), rules: 0, bg: vec![], steps: 0,
        })
    });
    match sp.kind {
        Kind::Codex => {
            procs(|m| if let Some(p) = m.get_mut(session) { p.rpc = 1 });
            write(session, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "nuttle", "version": env!("CARGO_PKG_VERSION") } } }));
        }
        // ACP 握手：不提供文件与终端代理，各家用自己的工具
        Kind::Acp => {
            procs(|m| if let Some(p) = m.get_mut(session) { p.rpc = 1; p.calls.insert(1, "initialize"); });
            write(session, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": 1, "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "nuttle", "title": "囤囤鼠", "version": env!("CARGO_PKG_VERSION") } } }));
        }
        // 每用完一次工具来问一声（on_claude 的 hook_callback），好久没更新待办就提醒它
        Kind::Claude => {
            write(session, json!({ "type": "control_request", "request_id": hex8(), "request": { "subtype": "initialize", "hooks": { "PostToolUse": [{ "matcher": null, "hookCallbackIds": ["plan"] }] } } }));
        }
    }
    let (app2, s2) = (app.clone(), session.to_string());
    tokio::spawn(async move {
        let mut err_tail = String::new();
        // stderr 最后一句（不算 note: 提示）：进程崩了（如 2026-12-20 Codex「memory allocation … failed」）界面只写「意外退出了」，原因只在日志里
        let last_err: std::sync::Arc<std::sync::Mutex<(String, std::time::Instant)>> = std::sync::Arc::new(std::sync::Mutex::new((String::new(), std::time::Instant::now())));
        if let Some(e) = stderr {
            let (s, le) = (s2.clone(), last_err.clone());
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(e).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    if !l.trim().is_empty() {
                        crate::elog!("[nuttle] 项目会话 {s}：{}", cut(&l, 300));
                        if !l.starts_with("note:") {
                            *le.lock().unwrap() = (cut(&l, 200), std::time::Instant::now());
                        }
                    }
                }
            });
        }
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&l) else {
                err_tail = cut(&l, 200);
                continue;
            };
            match sp.kind {
                Kind::Codex => on_codex(&app2, &s2, v),
                Kind::Claude => on_claude(&app2, &s2, v),
                Kind::Acp => on_acp(&app2, &s2, v),
            }
        }
        let _ = child.wait().await;
        // 进程没了：不是我们关的、又在干活，就是出错。只拿掉自己这一个——换模型时旧的晚一步退出，
        // 按会话号删会把刚起的新进程一起删掉
        let gone = procs(|m| if m.get(&s2).is_some_and(|p| p.pid == pid) { m.remove(&s2) } else { None });
        if gone.is_some() {
            wake_waiting(&app2);
        }
        if let Some(p) = gone {
            if !p.closing && (p.busy || !p.asks.is_empty()) {
                expire_asks(&app2, &s2);
                if err_tail.is_empty() {
                    let (l, at) = last_err.lock().unwrap().clone();
                    if at.elapsed().as_secs() < 10 {
                        err_tail = l;
                    }
                }
                let why = if err_tail.is_empty() { format!("{} 意外退出了", label(&agent)) } else { format!("{} 意外退出了：{err_tail}", label(&agent)) };
                emit(&app2, &s2, "error", Some(&why), None, None);
                set_st(&app2, &s2, "error");
            }
        }
    });
    Ok(())
}

/// Claude 工具调用的一行摘要
fn claude_sum(name: &str, input: &Value) -> String {
    let file = |k: &str| input[k].as_str().map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()).unwrap_or_default();
    match name {
        "Bash" => format!("运行 {}", cut(input["command"].as_str().unwrap_or(""), 160)),
        "Write" => format!("写 {}", file("file_path")),
        "Edit" | "MultiEdit" => format!("改 {}", file("file_path")),
        "NotebookEdit" => format!("改 {}", file("notebook_path")),
        "Read" => format!("读 {}", file("file_path")),
        _ => format!("{name} {}", cut(&input.to_string(), 80)),
    }
}

fn risk(name: &str) -> &'static str {
    match name {
        "Bash" => "exec",
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => "write",
        "WebFetch" | "WebSearch" => "net",
        _ => "other",
    }
}

/// Claude 给的「以后都允许」建议翻成一句话；没有就不给
fn claude_always(s: &Value) -> Option<String> {
    let first = s.as_array()?.first()?;
    match first["type"].as_str()? {
        "setMode" if first["mode"] == "acceptEdits" => Some("这个会话里改文件都允许".into()),
        "addRules" => {
            let rules: Vec<String> = first["rules"].as_array()?.iter().map(|r| format!("{}{}", r["toolName"].as_str().unwrap_or(""), r["ruleContent"].as_str().map(|c| format!("({c})")).unwrap_or_default())).collect();
            Some(format!("以后都允许：{}", rules.join("、")))
        }
        _ => None,
    }
}

fn on_claude(app: &Shared, session: &str, v: Value) {
    procs(|m| if let Some(p) = m.get_mut(session) { p.last = now() });
    match v["type"].as_str() {
        // 订阅额度：每轮都带，记下最新一条
        Some("rate_limit_event") => crate::quota::note_claude(&app.db(), &v["rate_limit_info"]),
        Some("system") if v["subtype"] == "init" => {
            if let Some(n) = v["session_id"].as_str() {
                let _ = app.db().execute("UPDATE agent_sessions SET native = ?1 WHERE id = ?2", params![n, session]);
            }
        }
        // 后台任务的清单变了：有任务在跑就保持「在跑」，界面上写出在等哪几个
        Some("system") if v["subtype"] == "background_tasks_changed" => {
            let bg: Vec<String> = v["tasks"].as_array().into_iter().flatten().map(|t| cut(t["description"].as_str().unwrap_or(""), 80)).collect();
            procs(|m| if let Some(p) = m.get_mut(session) { p.bg = bg });
            state_soon(app);
        }
        Some("assistant") => {
            // 后台任务跑完，它自己接着干：没有人发话也算新的一轮
            if procs(|m| match m.get_mut(session) { Some(p) if !p.busy && !p.stopping => { p.busy = true; true } _ => false }) {
                set_st(app, session, "running");
            }
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                match c["type"].as_str() {
                    Some("text") => {
                        let t = c["text"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            emit(app, session, "text", Some(t), None, None);
                        }
                    }
                    Some("tool_use") => {
                        let name = c["name"].as_str().unwrap_or("").to_string();
                        // 待办清单：显示成「待办 n/m」，不当成一条普通工具调用
                        if name == "TodoWrite" {
                            emit_plan(app, session, &c["input"]["todos"]);
                            continue;
                        }
                        let sum = claude_sum(&name, &c["input"]);
                        status(app, session, &format!("正在{sum}…"));
                        procs(|m| if let Some(p) = m.get_mut(session) { p.tools.insert(c["id"].as_str().unwrap_or("").to_string(), (name, sum)); });
                    }
                    _ => {}
                }
            }
        }
        Some("user") => {
            for c in v["message"]["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "tool_result") {
                let t = procs(|m| m.get_mut(session).and_then(|p| p.tools.remove(c["tool_use_id"].as_str().unwrap_or(""))));
                if let Some((name, sum)) = t {
                    // 问问题、交计划的结果不算工具
                    if name != "AskUserQuestion" && name != "ExitPlanMode" {
                        emit(app, session, "tool", None, Some(json!({ "name": name, "sum": cut(&sum, 200), "ok": c["is_error"] != true })), None);
                    }
                }
            }
        }
        // 待办提醒：Claude 爱攒到最后一起报（2026-12-22 真实记录：97% 的「完成」是一次报好几项，Codex 3%），开头写的要求做着做着就忘了。
        // 子 Agent 的工具不算（待办是主会话的）。不管提不提醒都要回，不回它会干等
        Some("control_request") if v["request"]["subtype"] == "hook_callback" => {
            let i = &v["request"]["input"];
            let n = if i["agent_id"].is_string() { 0 } else {
                let plan = i["tool_name"].as_str().is_some_and(|t| t.ends_with("update_plan"));
                procs(|m| m.get_mut(session).map_or(0, |p| { p.steps = if plan { 0 } else { p.steps + 1 }; p.steps }))
            };
            let r = plan_nudge(n, || app.read(|db| turn_plan(db, session))).map_or(json!({}), |t| json!({ "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": t } }));
            write(session, json!({ "type": "control_response", "response": { "subtype": "success", "request_id": v["request_id"], "response": r } }));
        }
        Some("control_request") if v["request"]["subtype"] == "can_use_tool" => {
            let r = &v["request"];
            let name = r["tool_name"].as_str().unwrap_or("");
            let input = r["input"].clone();
            let native = Native::Claude { id: v["request_id"].as_str().unwrap_or("").to_string(), input: input.clone(), suggest: r["permission_suggestions"].clone() };
            match name {
                "AskUserQuestion" => {
                    let qs: Vec<Value> = input["questions"].as_array().into_iter().flatten()
                        .map(|q| json!({ "q": q["question"], "options": q["options"].as_array().into_iter().flatten().map(|o| o["label"].clone()).collect::<Vec<_>>(), "descs": q["options"].as_array().into_iter().flatten().map(|o| o["description"].clone()).collect::<Vec<_>>(), "multi": q["multiSelect"] == true }))
                        .collect();
                    let sum = qs.first().and_then(|q| q["q"].as_str()).unwrap_or("AI 有问题问你").to_string();
                    ask(app, session, "question", json!({ "sum": sum, "questions": qs }), native);
                }
                "ExitPlanMode" => ask(app, session, "plan", json!({ "sum": "计划已完成，等待批准", "plan": cut(input["plan"].as_str().unwrap_or(""), OUT_MAX) }), native),
                _ => {
                    let preview = match name {
                        "Bash" => input["command"].as_str().unwrap_or("").to_string(),
                        "Write" => input["content"].as_str().unwrap_or("").to_string(),
                        "Edit" => format!("- {}\n+ {}", input["old_string"].as_str().unwrap_or(""), input["new_string"].as_str().unwrap_or("")),
                        _ => input.to_string(),
                    };
                    let mut body = json!({ "sum": claude_sum(name, &input), "risk": risk(name), "preview": cut(&preview, 2000) });
                    if let Some(a) = claude_always(&r["permission_suggestions"]) {
                        body["always"] = json!(a);
                    }
                    ask(app, session, "perm", body, native);
                }
            }
        }
        Some("result") => {
            if stopped_turn(session) {
                return;
            }
            if v["is_error"] == true {
                emit(app, session, "error", Some(&cut(v["result"].as_str().unwrap_or("出错了"), 2000)), None, None);
                procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false; p.turn = None });
                set_st(app, session, "error");
                turn_done_queue_only(app, session);
            } else if procs(|m| m.get(session).is_some_and(|p| !p.bg.is_empty())) {
                // 话说完了但后台任务还在跑：不报做完，状态留在「在跑」；排着的话照常交
                procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false; p.turn = None; p.last = now() });
                hand_next(app, session);
                state_soon(app);
            } else {
                emit(app, session, "done", None, None, None);
                turn_done(app, session);
            }
        }
        _ => {}
    }
}

/// 叫停后这一轮的收尾：不报做完 / 出错，状态留在「已停」
fn stopped_turn(session: &str) -> bool {
    procs(|m| match m.get_mut(session) {
        Some(p) if p.stopping => {
            p.stopping = false;
            p.busy = false;
            p.turn = None;
            true
        }
        _ => false,
    })
}

/// 出错后排着的话照样交（AI 还活着），没有就停在出错
fn turn_done_queue_only(app: &Shared, session: &str) {
    if !hand_next(app, session) {
        wake_waiting(app);
    }
}


fn on_codex(app: &Shared, session: &str, v: Value) {
    procs(|m| if let Some(p) = m.get_mut(session) { p.last = now() });
    // 我们发的请求的回复
    if v.get("method").is_none() {
        // 插话的回复：插进去了回 got；那一轮刚好结束插不进去，改成正常交（排队或开新的一轮）
        if let Some((cid, text)) = v["id"].as_i64().and_then(|id| procs(|m| m.get_mut(session).and_then(|p| p.steers.remove(&id)))) {
            if v.get("error").is_none() {
                emit(app, session, "got", None, None, cid.as_deref());
            } else {
                let (app, s) = (app.clone(), session.to_string());
                tokio::spawn(async move { deliver(&app, &s, cid, text).await });
            }
            return;
        }
        if let Some(e) = v.get("error") {
            emit(app, session, "error", Some(&format!("Codex：{}", e["message"].as_str().unwrap_or("出错了"))), None, None);
            procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false });
            set_st(app, session, "error");
            return;
        }
        let r = &v["result"];
        if v["id"] == 1 {
            // 握手完：新开或接着原来的线程
            let (_, dir, mode, native) = agent_of(&app.db(), session).unwrap_or_default();
            let sandbox = match mode.as_str() { "all" => "danger-full-access", "edits" => "workspace-write", _ => "read-only" };
            write(session, json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
            let (method, mut params) = match native {
                Some(t) => ("thread/resume", json!({ "threadId": t })),
                None => ("thread/start", json!({})),
            };
            params["cwd"] = json!(dir);
            params["approvalPolicy"] = json!(if mode == "all" { "never" } else { "on-request" });
            params["sandbox"] = json!(sandbox);
            let id = procs(|m| m.get_mut(session).map(|p| { p.rpc += 1; p.rpc }).unwrap_or(2));
            write(session, json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        } else if let Some(t) = r["thread"]["id"].as_str() {
            let _ = app.db().execute("UPDATE agent_sessions SET native = ?1 WHERE id = ?2", params![t, session]);
            let first = procs(|m| m.get_mut(session).and_then(|p| {
                p.thread = Some(t.to_string());
                p.queue.pop_front()
            }));
            if let Some((cid, text)) = first {
                hand(app, session, cid, text);
            }
        } else if let Some(t) = r["turn"]["id"].as_str() {
            procs(|m| if let Some(p) = m.get_mut(session) { p.turn = Some(t.to_string()) });
        }
        return;
    }
    let method = v["method"].as_str().unwrap_or("");
    let p = &v["params"];
    // 它发来的请求（要回）
    if v.get("id").is_some() {
        let mcp = method == "mcpServer/elicitation/request" && p["_meta"]["codex_approval_kind"] == "mcp_tool_call";
        let native = Native::Codex { id: v["id"].clone(), mcp };
        match method {
            // 要确认的档位里用 MCP 工具：原来回「不支持」，等于没问人就替人拒了
            _ if mcp => {
                let name = format!("mcp__{}__{}", p["serverName"].as_str().unwrap_or(""), p["_meta"]["tool_name"].as_str().unwrap_or(""));
                let input = &p["_meta"]["tool_params"];
                ask(app, session, "perm", json!({ "sum": claude_sum(&name, input), "risk": risk(&name), "preview": cut(&input.to_string(), 2000), "always": "本会话内始终允许使用该工具" }), native);
            }
            "item/commandExecution/requestApproval" => {
                let cmd = codex_cmd(p["command"].as_str().unwrap_or(""));
                let preview = format!("{cmd}\n\n{}", p["reason"].as_str().unwrap_or(""));
                ask(app, session, "perm", json!({ "sum": format!("运行 {}", cut(&cmd, 160)), "risk": "exec", "preview": cut(preview.trim(), 2000), "always": "本会话内始终允许同类命令" }), native);
            }
            "item/fileChange/requestApproval" => {
                ask(app, session, "perm", json!({ "sum": "改文件", "risk": "write", "preview": cut(p["reason"].as_str().unwrap_or(""), 2000), "always": "本会话内始终允许修改这些文件" }), native);
            }
            "item/tool/requestUserInput" => {
                let qs: Vec<Value> = p["questions"].as_array().into_iter().flatten().map(|q| json!({ "q": q["question"].as_str().or(q["header"].as_str()).unwrap_or(""), "options": q["options"].as_array().into_iter().flatten().map(|o| o["label"].clone()).collect::<Vec<_>>(), "descs": q["options"].as_array().into_iter().flatten().map(|o| o["description"].clone()).collect::<Vec<_>>(), "multi": false })).collect();
                let sum = qs.first().and_then(|q| q["q"].as_str()).unwrap_or("AI 有问题问你").to_string();
                ask(app, session, "question", json!({ "sum": sum, "questions": qs }), native);
            }
            _ => {
                crate::elog!("[nuttle] 项目会话：Codex 的请求 {method} 囤囤鼠不支持");
                write(session, json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "囤囤鼠不支持该请求" } }));
            }
        }
        return;
    }
    match method {
        "item/started" => {
            let it = &p["item"];
            match it["type"].as_str() {
                Some("commandExecution") => status(app, session, &format!("正在运行 {}…", cut(&codex_cmd(it["command"].as_str().unwrap_or("")), 80))),
                Some("fileChange") => status(app, session, "正在改文件…"),
                _ => {}
            }
        }
        "item/completed" => {
            let it = &p["item"];
            match it["type"].as_str() {
                Some("agentMessage") => {
                    let t = it["text"].as_str().unwrap_or("").trim();
                    if !t.is_empty() {
                        emit(app, session, "text", Some(t), None, None);
                    }
                }
                Some("commandExecution") => {
                    let ok = it["exitCode"].as_i64().map(|c| c == 0).unwrap_or(it["status"] == "completed");
                    emit(app, session, "tool", None, Some(json!({ "name": "shell", "sum": format!("运行 {}", cut(&codex_cmd(it["command"].as_str().unwrap_or("")), 160)), "ok": ok })), None);
                }
                Some("fileChange") => {
                    let files: Vec<String> = it["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()).collect();
                    emit(app, session, "tool", None, Some(json!({ "name": "edit", "sum": cut(&format!("改 {}", files.join("、")), 200), "ok": it["status"] != "failed" })), None);
                }
                Some("mcpToolCall") => {
                    emit(app, session, "tool", None, Some(json!({ "name": "mcp", "sum": cut(&format!("{} {}", it["server"].as_str().unwrap_or(""), it["tool"].as_str().unwrap_or("")), 200), "ok": it["status"] != "failed" })), None);
                }
                _ => {}
            }
        }
        // 未在真机核对事件名（按 Codex app-server 的公开协议写）：没有这个事件时只是不显示待办
        "turn/plan/updated" => { emit_plan(app, session, &p["plan"]); }
        "turn/completed" => {
            if stopped_turn(session) {
                return;
            }
            let failed = p["turn"]["status"] == "failed";
            if failed {
                let why = p["turn"]["error"]["message"].as_str().unwrap_or("这一轮失败了").to_string();
                emit(app, session, "error", Some(&why), None, None);
                procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false; p.turn = None });
                set_st(app, session, "error");
                turn_done_queue_only(app, session);
            } else {
                emit(app, session, "done", None, None, None);
                turn_done(app, session);
            }
        }
        "error" => {
            // 会自动重试的（willRetry）不报
            if p["willRetry"] != true {
                emit(app, session, "error", Some(&cut(p["error"]["message"].as_str().unwrap_or("Codex 出错了"), 2000)), None, None);
            }
        }
        _ => {}
    }
}

/// ACP 拼好的一段话送出去（换段、工具开始、这一轮结束时）
fn acp_flush(app: &Shared, session: &str) {
    let m = procs(|m| m.get_mut(session).and_then(|p| p.msg.take()));
    if let Some((_, t)) = m {
        let t = t.trim();
        if !t.is_empty() {
            emit(app, session, "text", Some(t), None, None);
        }
    }
}

fn acp_risk(kind: &str) -> &'static str {
    match kind {
        "execute" => "exec",
        "edit" | "delete" | "move" => "write",
        "fetch" => "net",
        _ => "other",
    }
}

/// ACP 会话就绪（new / load 完、换好模型）：排着的第一句发出去
fn acp_ready(app: &Shared, session: &str) {
    if let Some((cid, text)) = procs(|m| m.get_mut(session).and_then(|p| p.queue.pop_front())) {
        hand(app, session, cid, text);
    }
}

/// ACP：我们发的请求的回复、它发的通知、它要我们答的请求
fn on_acp(app: &Shared, session: &str, v: Value) {
    procs(|m| if let Some(p) = m.get_mut(session) { p.last = now() });
    let name = label(&agent_of(&app.db(), session).map(|a| a.0).unwrap_or_default());
    let fail = |why: String| {
        acp_flush(app, session);
        emit(app, session, "error", Some(&why), None, None);
        procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false });
        set_st(app, session, "error");
    };
    let method = v["method"].as_str();
    // 我们发的请求的回复
    if method.is_none() {
        let Some(id) = v["id"].as_i64() else { return };
        let what = procs(|m| m.get_mut(session).and_then(|p| p.calls.remove(&id)));
        if let Some(e) = v.get("error") {
            if what == Some("setmodel") {
                emit(app, session, "text", Some(&format!("（{name} 更换模型失败：{}，本轮使用其默认模型）", e["message"].as_str().unwrap_or("出错了"))), None, None);
                return acp_ready(app, session);
            }
            // 正在停的这一轮被取消，不算错
            if what == Some("prompt") && stopped_turn(session) {
                return;
            }
            let why = if e["code"] == -32000 { format!("请先在电脑上登录 {name}（在终端中运行其登录命令）") } else { format!("{name}：{}", e["message"].as_str().unwrap_or("出错了")) };
            return fail(why);
        }
        let r = &v["result"];
        match what {
            Some("initialize") => {
                if r["protocolVersion"] != 1 {
                    return fail(format!("{name} 的 ACP 版本是 {}，囤囤鼠支持 1", r["protocolVersion"]));
                }
                let (_, dir, _, native) = agent_of(&app.db(), session).unwrap_or_default();
                let caps = r["agentCapabilities"].clone();
                let (method, kind) = match &native {
                    Some(_) if caps["loadSession"] == true => ("session/load", "load"),
                    Some(_) if caps["sessionCapabilities"]["resume"].is_object() => ("session/resume", "load"),
                    _ => ("session/new", "new"),
                };
                if native.is_some() && kind == "new" {
                    emit(app, session, "text", Some(&format!("（{name} 不支持继续上次会话，已新建会话，无法读取之前的对话）")), None, None);
                }
                // 同 Claude / Codex：带上本机囤囤鼠 MCP（待办 update_plan、交回 hand_back）；对方声明支持 http 才带
                let mcp = if caps["mcpCapabilities"]["http"] == true { json!([{ "type": "http", "name": "nuttle", "url": format!("http://127.0.0.1:{}/mcp?session={session}", crate::PORT), "headers": [] }]) } else { json!([]) };
                let mut params = json!({ "cwd": dir, "mcpServers": mcp });
                if kind == "load" {
                    params["sessionId"] = json!(native);
                }
                let id = procs(|m| m.get_mut(session).map(|p| {
                    p.caps = caps;
                    p.replay = method == "session/load";
                    p.rpc += 1;
                    p.calls.insert(p.rpc, kind);
                    p.rpc
                }));
                if let Some(id) = id {
                    write(session, json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
                }
            }
            Some("new") | Some("load") => {
                if let Some(sid) = r["sessionId"].as_str() {
                    let _ = app.db().execute("UPDATE agent_sessions SET native = ?1 WHERE id = ?2", params![sid, session]);
                }
                let sid = r["sessionId"].as_str().map(String::from).or_else(|| agent_of(&app.db(), session).and_then(|a| a.3));
                let agent = agent_of(&app.db(), session).map(|a| a.0).unwrap_or_default();
                keep_acp_models(&app.db(), &agent, &r["models"]);
                let want = picked(&app.db(), session).0.filter(|m| r["models"]["currentModelId"].as_str() != Some(m.as_str()) && opts(&agent).0.iter().any(|(id, _)| id == m));
                let id = procs(|m| m.get_mut(session).map(|p| {
                    p.thread = sid.clone();
                    p.replay = false;
                    p.msg = None;
                    want.is_some().then(|| {
                        p.rpc += 1;
                        p.calls.insert(p.rpc, "setmodel");
                        p.rpc
                    })
                })).flatten();
                match (id, want) {
                    (Some(id), Some(m)) => {
                        write(session, json!({ "jsonrpc": "2.0", "id": id, "method": "session/set_model", "params": { "sessionId": sid, "modelId": m } }));
                    }
                    _ => acp_ready(app, session),
                }
            }
            Some("setmodel") => acp_ready(app, session),
            Some("prompt") => {
                acp_flush(app, session);
                if stopped_turn(session) {
                    return;
                }
                match r["stopReason"].as_str() {
                    Some("refusal") => {
                        emit(app, session, "error", Some(&format!("{name} 拒绝了这次请求")), None, None);
                        procs(|m| if let Some(p) = m.get_mut(session) { p.busy = false });
                        set_st(app, session, "error");
                        turn_done_queue_only(app, session);
                    }
                    _ => {
                        emit(app, session, "done", None, None, None);
                        turn_done(app, session);
                    }
                }
            }
            _ => {}
        }
        return;
    }
    let p = &v["params"];
    // 它要我们答的请求
    if v.get("id").is_some() {
        if method == Some("session/request_permission") {
            let tc = &p["toolCall"];
            let tid = tc["toolCallId"].as_str().unwrap_or("");
            let (kind0, title0) = procs(|m| m.get(session).and_then(|x| x.tools.get(tid).cloned())).unwrap_or_default();
            let kind = tc["kind"].as_str().map(String::from).unwrap_or(kind0);
            let title = tc["title"].as_str().map(String::from).filter(|t| !t.is_empty()).unwrap_or(if title0.is_empty() { format!("{name} 要做一件事") } else { title0 });
            let options: Vec<(String, String)> = p["options"].as_array().into_iter().flatten()
                .filter_map(|o| Some((o["optionId"].as_str()?.to_string(), o["kind"].as_str()?.to_string()))).collect();
            // 「改文件不问」档位：改 / 删 / 挪文件替你答「允许一次」，其余照常问（05 ACP 一节）
            let mode = app.db().query_row("SELECT p.mode FROM agent_sessions s JOIN agent_projects p ON p.id = s.project WHERE s.id = ?1", [session], |r| r.get::<_, String>(0)).unwrap_or_default();
            // 「全部不问」：什么都替你答「允许一次」；「改文件不问」：只有改 / 删 / 挪文件替你答
            if mode == "all" || (mode == "edits" && matches!(kind.as_str(), "edit" | "delete" | "move")) {
                if let Some((o, _)) = options.iter().find(|(_, k)| k == "allow_once") {
                    write(session, json!({ "jsonrpc": "2.0", "id": v["id"], "result": { "outcome": { "outcome": "selected", "optionId": o } } }));
                    return;
                }
            }
            let preview = if tc["rawInput"].is_null() { tc["content"].to_string() } else { tc["rawInput"].to_string() };
            let mut body = json!({ "sum": cut(&title, 200), "risk": acp_risk(&kind), "preview": cut(&preview, 2000) });
            if options.iter().any(|(_, k)| k == "allow_always") {
                body["always"] = json!(format!("以后都允许（{name} 自己记）"));
            }
            acp_flush(app, session);
            ask(app, session, "perm", body, Native::Acp { id: v["id"].clone(), options });
        } else {
            // 初始化时声明了不提供文件与终端代理；别的请求也不支持
            write(session, json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "囤囤鼠不支持该请求" } }));
        }
        return;
    }
    if method != Some("session/update") {
        return;
    }
    // 接着干时的历史重放：手机那边已经有了，不再发
    if procs(|m| m.get(session).map(|p| p.replay).unwrap_or(false)) {
        return;
    }
    let u = &p["update"];
    match u["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => {
            let t = u["content"]["text"].as_str().unwrap_or("");
            let mid = u["messageId"].as_str().unwrap_or("").to_string();
            let new_msg = procs(|m| m.get(session).map(|p| p.msg.as_ref().is_some_and(|(id, _)| *id != mid)).unwrap_or(false));
            if new_msg {
                acp_flush(app, session);
            }
            procs(|m| if let Some(p) = m.get_mut(session) {
                let e = p.msg.get_or_insert_with(|| (mid.clone(), String::new()));
                e.1.push_str(t);
            });
            // 边出边显示：原来攒到这一轮结束才给，AI 写完话但那一轮迟迟不收尾时，回复一直看不到（用户要点停止才出来）
            if !t.is_empty() {
                emit(app, session, "delta", Some(t), None, None);
            }
        }
        // 标准写法的待办；Gemini（agy）不发这个，它的待办是一个叫 update_steps 的工具调用（2026-12-11 实测），下面单独认
        Some("plan") => { emit_plan(app, session, &u["entries"]); }
        Some("tool_call") | Some("tool_call_update") if u["rawInput"]["steps"].is_array() && u["name"] == "update_steps" => {
            if u["sessionUpdate"] == "tool_call" {
                acp_flush(app, session);
                emit_plan(app, session, &u["rawInput"]["steps"]);
            }
        }
        Some("tool_call") | Some("tool_call_update") => {
            let tid = u["toolCallId"].as_str().unwrap_or("").to_string();
            let first = u["sessionUpdate"] == "tool_call";
            if first {
                acp_flush(app, session);
            }
            let (kind, title) = procs(|m| m.get_mut(session).map(|p| {
                let e = p.tools.entry(tid.clone()).or_insert_with(|| ("other".into(), String::new()));
                if let Some(k) = u["kind"].as_str() { e.0 = k.to_string(); }
                if let Some(t) = u["title"].as_str() { e.1 = t.to_string(); }
                e.clone()
            })).unwrap_or_default();
            match u["status"].as_str() {
                Some("completed") | Some("failed") => {
                    procs(|m| if let Some(p) = m.get_mut(session) { p.tools.remove(&tid); });
                    emit(app, session, "tool", None, Some(json!({ "name": kind, "sum": cut(&title, 200), "ok": u["status"] == "completed" })), None);
                }
                _ if first => status(app, session, &format!("正在{}…", cut(&title, 80))),
                _ => {}
            }
        }
        _ => {}
    }
}

/// AI 自己列的待办 → 界面的「待办 n/m」。各家字段名不同：文字在 content / title / step，状态 completed / done = 做完、in_progress / inProgress = 正在做
/// 会话经囤囤鼠 MCP 的 update_handoff 交来的项目交接页
pub fn save_handoff(app: &Shared, session: &str, body: &str) -> Result<Value, String> {
    let (agent, dir, ..) = agent_of(&app.db(), session).ok_or("该会话已不存在")?;
    crate::bot_memory::set_handoff(&app.db(), &dir, body, session, &agent)
}

/// 待办状态：todo / doing 是没结果的；done 完成、cancelled 废弃、failed 失败是结果
fn plan_st(s: &str) -> &'static str {
    match s { "completed" | "done" => "done", "in_progress" | "inProgress" | "doing" => "doing", "cancelled" | "canceled" | "dropped" => "cancelled", "failed" | "error" => "failed", _ => "todo" }
}
fn plan_open(i: &Value) -> bool { matches!(i["status"].as_str(), Some("todo" | "doing")) }

/// 本轮的待办（上次收工之后最近的一份；一轮收工后从空的开始）
fn turn_plan(db: &Connection, session: &str) -> Vec<Value> {
    db.query_row("SELECT tool FROM agent_events WHERE session = ?1 AND kind = 'plan' AND id > COALESCE((SELECT MAX(id) FROM agent_events WHERE session = ?1 AND kind = 'done'), 0) ORDER BY id DESC LIMIT 1", [session], |r| r.get::<_, Option<String>>(0))
        .ok().flatten().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["items"].as_array().cloned()).unwrap_or_default()
}

/// 用了 n 次工具没更新待办：第 6 次提醒一句，之后每 10 次一句；没有待办、或都有结果了就不提醒
fn plan_nudge(n: u32, plan: impl FnOnce() -> Vec<Value>) -> Option<String> {
    if n < 6 || (n - 6) % 10 != 0 {
        return None;
    }
    let l = plan();
    let k = l.iter().position(|i| i["status"] == "doing").or_else(|| l.iter().position(plan_open))?;
    Some(format!("[Nuttle to-do reminder, automatic, not from the person] {n} tool calls since your last update_plan; the person still sees step {} \"{}\" as the current one. If any step is finished, call update_plan now with set: mark it done and the next one doing. Report each step as it finishes, never several at the end. If it is not finished, carry on; do not mention this reminder.", k + 1, l[k]["text"].as_str().unwrap_or("")))
}

const SETTLE: &str = "[Nuttle: 待办收尾]";
/// 收工时每项待办都要有结果（2026-12-21 用户：要么完成、要么废弃、要么失败，绝不空着）。在 done / stopped / error 事件写进去之前跑。
/// 正常收工还有没结果的：问 AI 一次（发 SETTLE 开头的一句，这份接到下一轮让它按编号标）；问过还不标、或出错收场的标失败；人停下的标废弃
fn settle_plan(app: &Shared, session: &str, kind: &str) {
    let (cur, asked) = {
        let db = app.db();
        let asked = db.query_row("SELECT text FROM agent_events WHERE session = ?1 AND kind = 'me' AND id > COALESCE((SELECT MAX(id) FROM agent_events WHERE session = ?1 AND kind = 'done'), 0) ORDER BY id DESC LIMIT 1", [session], |r| r.get::<_, Option<String>>(0))
            .ok().flatten().is_some_and(|t| t.starts_with(SETTLE));
        (turn_plan(&db, session), asked)
    };
    if !cur.iter().any(plan_open) {
        return;
    }
    if kind == "done" && !asked {
        let list: Vec<String> = cur.iter().enumerate().filter(|(_, i)| plan_open(i)).map(|(n, i)| format!("{}. {}", n + 1, i["text"].as_str().unwrap_or(""))).collect();
        let msg = format!("{SETTLE} 待办里这几项还没有结果。用 update_plan 的 set 按编号逐项标成 done（做完了）、cancelled（不做了）或 failed（没做成，回复里说原因），不用重做：\n{}", list.join("\n"));
        let (a, s) = (app.clone(), session.to_string());
        let job = async move {
            if say(&a, &s, &msg, None).await.is_ok() {
                emit(&a, &s, "plan", None, Some(json!({ "items": cur })), None);
            }
        };
        #[cfg(feature = "gui")]
        tauri::async_runtime::spawn(job);
        // 不带窗口（`nuttle mcp`）没有 tauri 的运行时，调用方已在 tokio 里
        #[cfg(not(feature = "gui"))]
        tokio::spawn(job);
        return;
    }
    let to = if kind == "stopped" { "cancelled" } else { "failed" };
    let items: Vec<Value> = cur.into_iter().map(|mut i| { if plan_open(&i) { i["status"] = json!(to) } i }).collect();
    emit(app, session, "plan", None, Some(json!({ "items": items })), None);
}

/// 囤囤鼠的 update_plan：待办是队列（2026-12-21 用户：中途加任务就往后加，旧的不动，按最新的往下做）。
/// items 开一份新的（本轮已有没做完的就拒，只能 add / set）；add 追加到末尾；set 按编号（从 1 起）改状态。
/// 返回现在的整份（带编号），AI 照它往下做
pub fn plan_op(app: &Shared, session: &str, items: Vec<(String, String)>, add: Vec<String>, set: Vec<(usize, String)>) -> Result<Vec<Value>, String> {
    agent_of(&app.db(), session).ok_or("该会话已不存在")?;
    let mut cur = turn_plan(&app.db(), session);
    if !items.is_empty() {
        if cur.iter().any(plan_open) {
            return Err("a list is already running: append new steps with add and change statuses with set (by number); do not resend the list".into());
        }
        cur = items.iter().map(|(t, s)| json!({ "text": cut(t, 200), "status": plan_st(s) })).collect();
    }
    cur.extend(add.iter().map(|t| json!({ "text": cut(t, 200), "status": "todo" })));
    for (n, s) in &set {
        let i = cur.get_mut(n.wrapping_sub(1)).ok_or_else(|| format!("no step {n}"))?;
        i["status"] = json!(plan_st(s));
    }
    cur.truncate(30);
    emit(app, session, "plan", None, Some(json!({ "items": cur })), None);
    Ok(cur)
}

/// 各家自带的待办（Claude TodoWrite、Codex plan、ACP）：整份替换，照它给的显示
fn emit_plan(app: &Shared, session: &str, list: &Value) {
    let items: Vec<Value> = list.as_array().into_iter().flatten().filter_map(|e| {
        let text = cut(["content", "title", "step", "text"].iter().find_map(|k| e[*k].as_str())?, 200);
        Some(json!({ "text": text, "status": plan_st(e["status"].as_str().unwrap_or("")) }))
    }).collect();
    if !items.is_empty() {
        emit(app, session, "plan", None, Some(json!({ "items": items })), None);
    }
}

/// Codex 的命令外面包着一层 shell（如 "pwsh.exe" -Command "..."）：取里面那段
fn codex_cmd(c: &str) -> String {
    for k in ["-Command ", "-c "] {
        if let Some(i) = c.find(k) {
            return c[i + k.len()..].trim().trim_matches(['"', '\'']).replace("\\\"", "\"");
        }
    }
    c.to_string()
}

// ── 电脑上（设置抽屉）──

/// 电脑上的会话清单：最近 200 个；`open` 是正在看的那个，再旧也带上（只给最近 50 个时，左栏列着的旧会话点开是「当前无法访问」）
pub async fn view(app: &Shared, open: &str) -> Value {
    let mut inst = installed().await;
    // 能选的模型与强度（同手机）：读 settings 文件，放在拿库锁之前
    let mut agents: Vec<Value> = agents_list(&inst).into_iter().map(with_opts).collect();
    app.read(|db| {
    let pi_state=pi::catalog(&db);inst.insert("pi".into(),if pi_state["installed"]==true{Some(crate::bot_chat::pi::runtime::VERSION.to_owned())}else{None});if pi_state["ready"]==true{agents.insert(0,pi_state);}
    let namespace=crate::bot_memory::namespace(&db).unwrap_or_default();
    let mut projects: Vec<Value> = db
        .prepare("SELECT id, name, dir, agents, mode, project_id FROM agent_projects ORDER BY created")
        .and_then(|mut s| s.query_map([], |r| Ok(json!({ "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "dir": r.get::<_, String>(2)?, "agents": serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or(json!([])), "mode": r.get::<_, String>(4)?, "project_id": r.get::<_, Option<i64>>(5)? })))?.collect())
        .unwrap_or_default();
    let mut sessions: Vec<Value> = db
        .prepare("SELECT s.id, s.project, s.agent, s.title, s.st, s.updated, s.last, s.native IS NOT NULL, (SELECT COUNT(*) FROM agent_asks a WHERE a.session = s.id AND a.result IS NULL), s.model, s.effort, \
            CASE WHEN s.updated < ?2 - 86400 THEN (SELECT COUNT(*) FROM (SELECT 1 FROM agent_events e WHERE e.session = s.id AND e.kind = 'me' LIMIT 2)) END \
            FROM agent_sessions s WHERE s.agent!='pi' OR EXISTS(SELECT 1 FROM agent_pi_sessions owner WHERE owner.session=s.id AND owner.namespace=?1) ORDER BY s.id=?3 DESC, s.updated DESC LIMIT 200")
        .and_then(|mut s| s.query_map(params![namespace, now(), open], |r| Ok(json!({ "id": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?, "agent": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?, "st": r.get::<_, String>(4)?, "updated": r.get::<_, i64>(5)?, "last": r.get::<_, String>(6)?, "resumable": r.get::<_, bool>(7)?, "asks": r.get::<_, i64>(8)?, "model": r.get::<_, Option<String>>(9)?, "effort": r.get::<_, Option<String>>(10)?, "once": r.get::<_, Option<i64>>(11)?.map(|n| n == 1), "term": crate::term::open_now(&r.get::<_, String>(0)?) })))?.collect())
        .unwrap_or_default();
    let mut asks: Vec<Value> = db
        .prepare("SELECT rid, session, kind, body, created FROM agent_asks WHERE result IS NULL ORDER BY created")
        .and_then(|mut s| s.query_map([], |r| Ok(json!({ "rid": r.get::<_, String>(0)?, "session": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "body": serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or(json!({})), "created": r.get::<_, i64>(4)? })))?.collect())
        .unwrap_or_default();
    let available:Vec<Value>=agents.iter().map(|a|a["id"].clone()).collect();
    for project in &mut projects{project["enabled_agents"]=project["agents"].clone();project["agents"]=json!(available);}
    sessions.retain(|s|s["agent"]!="pi"||s["id"].as_str().is_some_and(|id|pi::visible(&db,id)));
    asks.retain(|a|a["session"].as_str().is_some_and(|id|pi::visible(&db,id)));
    // 项目小组：每个会话在做哪项、还在等谁
    for s in &mut sessions {
        let it = s["id"].as_str().and_then(|id| db.query_row("SELECT i.id, i.title FROM agent_sessions s JOIN work_items i ON i.id = s.item_id WHERE s.id = ?1 AND i.status NOT IN ('accepted','done','resolved','dropped')", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).ok());
        if let Some((iid, title)) = it { s["item"] = json!({ "id": iid, "title": title, "waits": crate::work::waiting_on(&db, iid) }); }
    }
    let bg: HashMap<String, Vec<String>> = procs(|m| m.iter().filter(|(_, p)| !p.bg.is_empty()).map(|(k, p)| (k.clone(), p.bg.clone())).collect());
    for s in &mut sessions { if let Some(b) = s["id"].as_str().and_then(|id| bg.get(id)) { s["bg"] = json!(b); } }
    json!({ "projects": projects, "installed": inst, "agents": agents, "sessions": sessions, "asks": asks })
    })
}

fn agents_ok(agents: &Value, inst: &HashMap<String, Option<String>>,pi_ready:bool) -> Result<String, String> {
    let list: Vec<String> = agents.as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    if list.is_empty() {
        return Err("至少选一个 AI".into());
    }
    for a in &list {
        if a=="pi"&&pi_ready{continue}
        if spec(a).is_none() || inst.get(a).cloned().flatten().is_none() {
            return Err(format!("本机未安装 {}", label(a)));
        }
    }
    Ok(json!(list).to_string())
}

pub async fn add_project(app: &Shared, b: &Value) -> Result<Value, (u16, String)> {
    let dir = b["dir"].as_str().unwrap_or("").trim().trim_end_matches(['/', '\\']).to_string();
    let p = std::path::Path::new(&dir);
    if dir.is_empty() || !p.is_absolute() || !p.is_dir() {
        return Err((400, "目录不存在".into()));
    }
    let agents = agents_ok(&b["agents"], &installed().await,pi::catalog(&app.db())["ready"]==true).map_err(|e| (400, e))?;
    let name = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(|n| cut(n, 40)).unwrap_or_else(|| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| dir.clone()));
    // 默认「全部不问」（手机上让 AI 干活，每条命令都问不如自己干）
    let mode = match b["mode"].as_str() { Some("ask") => "ask", Some("edits") => "edits", _ => "all" };
    let id = hex8();
    let db = app.db();
    if db.query_row("SELECT 1 FROM agent_projects WHERE dir = ?1", [&dir], |_| Ok(())).is_ok() {
        return Err((409, "该目录已登记".into()));
    }
    // 挂到哪个项目（目录是项目下的开发连接器）：给了 project_id 就接到那个项目上，没给就新建一个同名项目
    let pid = match b["project_id"].as_i64() {
        Some(p) => db.query_row("SELECT id FROM work_projects WHERE id=?1", [p], |r| r.get::<_, i64>(0)).map_err(|_| (404, "没有该项目".to_string()))?,
        None => {
            db.execute("INSERT INTO work_projects (name, created, updated) VALUES (?1, ?2, ?2)", params![name, now()]).map_err(|e| (400, ie(e)))?;
            let pid = db.last_insert_rowid();
            crate::bot_memory::seed_project(&db, pid);
            pid
        }
    };
    db.execute("INSERT INTO agent_projects (id, name, dir, agents, mode, created, project_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", params![id, name, dir, agents, mode, now(), pid]).map_err(|e| (400, ie(e)))?;
    drop(db);
    state_soon(app);
    Ok(json!({ "id": id, "project_id": pid }))
}

pub async fn update_project(app: &Shared, b: &Value) -> Result<Value, (u16, String)> {
    let id = b["id"].as_str().unwrap_or("");
    if app.db().query_row("SELECT 1 FROM agent_projects WHERE id = ?1", [id], |_| Ok(())).is_err() {
        return Err((404, "没有该项目".into()));
    }
    if let Some(n) = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
        let _ = app.db().execute("UPDATE agent_projects SET name = ?1 WHERE id = ?2", params![cut(n, 40), id]);
    }
    if b.get("agents").is_some() {
        let a = agents_ok(&b["agents"], &installed().await,pi::catalog(&app.db())["ready"]==true).map_err(|e| (400, e))?;
        let _ = app.db().execute("UPDATE agent_projects SET agents = ?1 WHERE id = ?2", params![a, id]);
    }
    if let Some(m) = b["mode"].as_str() {
        let m = match m { "all" => "all", "edits" => "edits", _ => "ask" };
        let _ = app.db().execute("UPDATE agent_projects SET mode = ?1 WHERE id = ?2", params![m, id]);
        // 在跑的 Claude Code 会话换档（control_request set_permission_mode，2.1.319 实测）；Codex 每轮带档位、ACP 每次请求现查，不用发。
        // 切到「全部不问」当场切不过去（没带 --dangerously-skip-permissions 起的进程回 bypass_not_launched，实测）：这一轮做完关掉，下一句按新档位接着起
        let running: Vec<String> = app.db().prepare("SELECT id FROM agent_sessions WHERE project = ?1 AND agent = 'claude'").and_then(|mut s| s.query_map([id], |r| r.get(0))?.collect()).unwrap_or_default();
        for s in running {
            if m == "all" {
                restart_soon(app, &s);
            } else {
                write(&s, json!({ "type": "control_request", "request_id": hex8(), "request": { "subtype": "set_permission_mode", "mode": if m == "edits" { "acceptEdits" } else { "default" } } }));
            }
        }
    }
    state_soon(app);
    Ok(json!({ "ok": true }))
}

/// 删项目：它的会话关进程、标已停（记录留着）
pub fn remove_project(app: &Shared, id: &str) -> Result<Value, (u16, String)> {
    let sessions: Vec<String> = app.db().prepare("SELECT id FROM agent_sessions WHERE project = ?1").and_then(|mut s| s.query_map([id], |r| r.get(0))?.collect()).unwrap_or_default();
    if app.db().execute("DELETE FROM agent_projects WHERE id = ?1", [id]).unwrap_or(0) == 0 {
        return Err((404, "没有该项目".into()));
    }
    for s in sessions {
        close(app, &s);
        let _ = app.db().execute("UPDATE agent_sessions SET st = 'stopped' WHERE id = ?1", [&s]);
    }
    state_soon(app);
    Ok(json!({ "ok": true }))
}

/// 在电脑上接着干：关后台进程，给出命令
pub fn handoff(app: &Shared, session: &str) -> Result<Value, (u16, String)> {
    let (agent, dir, mode, native) = agent_of(&app.db(), session).ok_or((404, "没有该会话".to_string()))?;
    let n = native.ok_or((409, "该会话尚未开始，没有可继续的记录".to_string()))?;
    // 会话号只该是字母数字和 -（拼进终端命令，防注入）
    if !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err((409, "该会话的记录号有误，无法在终端中继续".into()));
    }
    // 权限跟项目档位一致
    let cmd = match agent.as_str() {
        // Codex 0.167.0 `codex resume --help` 核实（Mac）
        "codex" => format!("codex resume {n}{}", match mode.as_str() { "all" => " --dangerously-bypass-approvals-and-sandbox", "edits" => " --sandbox workspace-write", _ => "" }),
        "claude" => format!("claude --resume {n}{}", match mode.as_str() { "all" => " --dangerously-skip-permissions", "edits" => " --permission-mode acceptEdits", _ => "" }),
        // ACP 各家没有统一的「终端里接着这个会话」命令
        _ => return Err((409, format!("{} 没有在终端中继续该会话的命令", label(&agent)))),
    };
    close(app, session);
    set_st(app, session, "stopped");
    // 直接打开终端接着跑；打不开才让界面退回复制
    let opened = open_terminal(&dir, &cmd);
    Ok(json!({ "cmd": cmd, "dir": dir, "opened": opened }))
}

/// 在新终端窗口里进到目录跑命令：Mac 写一个 .command 用「终端」打开（不用申请控制终端的自动化权限）；Windows 开新的 PowerShell 窗口
fn open_terminal(dir: &str, cmd: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let f = std::env::temp_dir().join(format!("nuttle-continue-{}.command", now()));
        let q = dir.replace('\'', "'\\''");
        let body = format!("#!/bin/zsh -l\ncd '{q}' && {cmd}\n");
        if std::fs::write(&f, body).is_err() {
            return false;
        }
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o700));
        return std::process::Command::new("open").args(["-a", "Terminal"]).arg(&f).status().map(|s| s.success()).unwrap_or(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let q = dir.replace('\'', "''");
        // 0x10 = CREATE_NEW_CONSOLE：开一个新的 PowerShell 窗口
        return std::process::Command::new("powershell")
            .args(["-NoExit", "-Command", &format!("Set-Location -LiteralPath '{q}'; {cmd}")])
            .creation_flags(0x0000_0010)
            .spawn()
            .is_ok();
    }
    #[allow(unreachable_code)]
    {
        let _ = (dir, cmd);
        false
    }
}

/// 自定义 ACP：命令是名字或绝对路径，参数不含 shell 字符（Windows 上经 cmd /c 起）
fn safe_arg(a: &str) -> bool {
    !a.is_empty() && a.len() <= 200 && a.chars().all(|c| c.is_ascii_alphanumeric() || "_.,:=@+/\\-".contains(c))
}

pub async fn add_custom(app: &Shared, b: &Value) -> Result<Value, (u16, String)> {
    let name = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(|n| cut(n, 40)).ok_or((400, "要起个名字".to_string()))?;
    let command = b["command"].as_str().unwrap_or("").trim().to_string();
    if !safe_arg(&command) {
        return Err((400, "命令只能是程序名或绝对路径，不能带空格或 shell 符号".into()));
    }
    let args: Vec<String> = match &b["args"] {
        Value::String(t) => t.split_whitespace().map(String::from).collect(),
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    if args.len() > 20 || !args.iter().all(|a| safe_arg(a)) {
        return Err((400, "参数最多 20 个，不能带 shell 符号".into()));
    }
    if version_of(&command).await.is_none() {
        return Err((400, format!("无法启动 {command}（{command} --version 失败）：请确认已安装且在 PATH 中")));
    }
    let id = format!("custom:{}", hex::encode(crate::carry::random::<4>()));
    {
        let db = app.db();
        let mut list: Vec<Value> = serde_json::from_str(&crate::store::setting(&db, "agent_custom", "[]")).unwrap_or_default();
        list.push(json!({ "id": id, "name": name, "command": command, "args": args }));
        crate::store::set_setting(&db, "agent_custom", &json!(list).to_string()).map_err(|e| (400, ie(e)))?;
        load_custom(&db);
    }
    installed().await;
    state_soon(app);
    Ok(json!({ "id": id }))
}

/// 删自定义 AI：登记的项目里勾了它的一并去掉（只剩它的项目保留着、开不了它的会话）
pub fn remove_custom(app: &Shared, id: &str) -> Result<Value, (u16, String)> {
    let db = app.db();
    let list: Vec<Value> = serde_json::from_str(&crate::store::setting(&db, "agent_custom", "[]")).unwrap_or_default();
    let left: Vec<Value> = list.iter().filter(|c| c["id"] != id).cloned().collect();
    if left.len() == list.len() {
        return Err((404, "没有该自定义 AI".into()));
    }
    crate::store::set_setting(&db, "agent_custom", &json!(left).to_string()).map_err(|e| (400, ie(e)))?;
    load_custom(&db);
    let rows: Vec<(String, String)> = db.prepare("SELECT id, agents FROM agent_projects").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).unwrap_or_default();
    for (pid, a) in rows {
        let v: Vec<String> = serde_json::from_str(&a).unwrap_or_default();
        if v.iter().any(|x| x == id) {
            let keep: Vec<String> = v.into_iter().filter(|x| x != id).collect();
            let _ = db.execute("UPDATE agent_projects SET agents = ?1 WHERE id = ?2", params![json!(keep).to_string(), pid]);
        }
    }
    INSTALLED.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(|m| m.remove(id));
    drop(db);
    state_soon(app);
    Ok(json!({ "ok": true }))
}

/// 电脑端发的图：data URL 存进 数据目录/agent-img，回话里要加的标记行（最多 6 张、每张 10 MB）
pub fn save_imgs(data: &std::path::Path, imgs: &[Value]) -> Result<String, Fail> {
    use base64::Engine;
    let dir = data.join("agent-img");
    let _ = std::fs::create_dir_all(&dir);
    let mut out = String::new();
    for u in imgs.iter().filter_map(Value::as_str).take(6) {
        let (head, b64) = u.split_once(',').ok_or(("bad", "图片格式无效".to_string()))?;
        // 不是图（文档、表格、视频…，与 Bot 输入框收的一样）：data:<类型>;name=<文件名>;base64 存成文件，话里给路径，本机 AI 自己读
        if !head.starts_with("data:image/") {
            let name = head.split(';').find_map(|x| x.strip_prefix("name=")).map(crate::webdav::pct_decode).unwrap_or_default();
            let name: String = name.chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c) && !c.is_control()).collect();
            let name = if name.trim().is_empty() { "附件".to_string() } else { name };
            let b = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|_| ("bad", "文件无法读取".to_string()))?;
            if b.len() > 50 << 20 {
                return Err(("too_long", "一个文件最多 50 MB".into()));
            }
            let d = data.join("agent-files").join(format!("{}-{}", now(), hex8()));
            let _ = std::fs::create_dir_all(&d);
            let f = d.join(&name);
            std::fs::write(&f, b).map_err(|e| ("bad", e.to_string()))?;
            out.push_str(&format!("\n📎 附件：{}", f.to_string_lossy()));
            continue;
        }
        let ext = ["png", "gif", "webp"].into_iter().find(|e| head.contains(e)).unwrap_or("jpg");
        let b = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|_| ("bad", "图片无法读取".to_string()))?;
        if b.len() > 10 << 20 {
            return Err(("too_long", "一张图最多 10 MB".into()));
        }
        let f = dir.join(format!("{}-{}.{ext}", now(), hex8()));
        std::fs::write(&f, b).map_err(|e| ("bad", e.to_string()))?;
        out.push_str(&format!("\n{IMG_MARK}{}]]", f.to_string_lossy()));
    }
    Ok(out)
}

/// 会话是为哪张卡片干的
pub fn set_item(app: &Shared, session: &str, item: i64) {
    if !pi::visible(&app.db(),session){return}
    let _ = app.db().execute("UPDATE agent_sessions SET item_id=?1 WHERE id=?2", params![item, session]);
    item_note(&app.db(), session, "ai_start");
}

/// 认领（2026-12-20 用户：同一项目多个会话要能交接、不撞车）：把会话挂到这张卡片上（卡片上的「AI 在做」就是它）。
/// 这张卡片已挂着别的没停的会话、且还没做完，就报出是谁，除非 take_over。ponytail: 一个会话同时只挂一张卡片，认领第二张就换过去
pub fn claim_item(app: &Shared, session: &str, item: i64, take_over: bool) -> Result<(), String> {
    if !take_over {
        let other = app.db().query_row(
            "SELECT s.id, s.agent, s.title FROM agent_sessions s JOIN work_items i ON i.id = s.item_id WHERE s.item_id = ?1 AND s.id != ?2 AND s.st != 'stopped' AND i.status NOT IN ('delivered','done','accepted','dropped') ORDER BY s.updated DESC LIMIT 1",
            params![item, session], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).optional().map_err(|e| e.to_string())?;
        if let Some((id, agent, title)) = other {
            return Err(format!("这条事项正由 {} 会话「{title}」（{id}）在做：换一条，或带 take_over: true 接手", label(&agent)));
        }
    }
    let already = app.db().query_row("SELECT item_id FROM agent_sessions WHERE id = ?1", [session], |r| r.get::<_, Option<i64>>(0)).optional().map_err(|e| e.to_string())?.flatten() == Some(item);
    if !already { set_item(app, session, item); }
    Ok(())
}

/// 人在看板上把事项交给一个会话：替它认领（别人占着也换过来），并在会话里说一声
pub async fn assign_item(app: &Shared, session: &str, item: i64) -> Result<(), String> {
    claim_item(app, session, item, true)?;
    let (title, waits) = { let db = app.db(); (db.query_row("SELECT title FROM work_items WHERE id=?1", [item], |r| r.get::<_, String>(0)).map_err(|_| "没有该事项")?, crate::work::waiting_on(&db, item)) };
    let text = if waits.is_empty() { format!("[Nuttle：你把 #{item}「{title}」交给了这个会话] 先 get_work_project 看事项和交接页，再开始做。") }
        else { format!("[Nuttle：你把 #{item}「{title}」交给了这个会话] 它还在等 {}，先别开工；交付后囤囤鼠会在这里叫你。", waits.iter().map(|w| format!("#{w}")).collect::<Vec<_>>().join(" ")) };
    say(app, session, &text, None).await.map_err(|e| e.1)?;
    let db = app.db();
    if let Ok(g) = db.query_row("SELECT project_id FROM work_items WHERE id=?1", [item], |r| r.get::<_, i64>(0)) { crate::crew::note(&db, g, "me", session, &format!("把 #{item}「{title}」交给了它")); }
    Ok(())
}

/// 有事项交付时叫一声（交回 / 挪到交付），不用等下一轮巡检
pub static DEP_KICK: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// 依赖接力（2026-12-20 项目小组）：下游事项的上游都交付了，就给认领下游的会话发一句开工。
/// 人在看板上确认交付走不到 MCP，所以另有 30 秒一次的巡检兜底（一条有索引的查询）。
/// ponytail: 同一组上游只叫一次、每条下游最多被自动叫 3 次；上游被退回再交付不会重叫，人会自己说
pub async fn run_deps(app: Shared) {
    loop {
        tokio::select! { _ = DEP_KICK.notified() => {}, _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {} }
        for (session, text) in store_deps(&app).await {
            if session.is_empty() {
                // 没有会话在做（没人认领，或认领的会话关了）：告诉人，不静默跳过
                let en = crate::store::with_db(&app, |db| crate::store::setting(db, "ui_lang", "zh")).await == "en";
                if let Err(e) = crate::win::notify(if en { "Ready to start" } else { "可以开工了" }, text) { crate::elog!("[nuttle] 接力通知没弹出来：{e}"); }
            } else {
                let _ = say(&app, &session, &text, None).await;
            }
        }
    }
}

async fn store_deps(app: &Shared) -> Vec<(String, String)> {
    crate::store::with_db(app, |db| {
        let rows: Vec<(i64, String, String, Option<String>)> = db.prepare(
            "SELECT i.id, i.title, i.deps, (SELECT s.id FROM agent_sessions s WHERE s.item_id = i.id AND s.st != 'stopped' ORDER BY s.updated DESC LIMIT 1) FROM work_items i
             WHERE i.deps != '' AND i.dismissed = 0 AND i.status NOT IN ('delivered','accepted','done','resolved','dropped','noted')
             AND (SELECT COUNT(*) FROM work_events e WHERE e.item_id = i.id AND e.kind = 'ai_wake') < 3
             AND NOT EXISTS (SELECT 1 FROM work_events e WHERE e.item_id = i.id AND e.kind = 'ai_wake' AND e.ref_id = i.deps)")
            .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
            .unwrap_or_default();
        let (mut out, en) = (Vec::new(), crate::store::setting(db, "ui_lang", "zh") == "en");
        for (id, title, deps, session) in rows {
            if !crate::work::waiting_on(db, id).is_empty() { continue }
            // 上游在认领前就交付了（2026-12-21：会话自己交付 #715、再登记 #718 依赖它，被「接力」给自己）：会话开工时已经知道，只记一笔不叫
            let up_at: i64 = db.query_row(&format!("SELECT COALESCE(MAX(created),0) FROM work_events WHERE item_id IN ({}) AND to_status IN ('delivered','accepted','done','resolved')", deps.split(',').filter_map(|s| s.trim().parse::<i64>().ok()).map(|u| u.to_string()).collect::<Vec<_>>().join(",")), [], |r| r.get(0)).unwrap_or(0);
            let start_at: i64 = db.query_row("SELECT COALESCE(MAX(created),0) FROM work_events WHERE item_id=?1 AND kind='ai_start'", [id], |r| r.get(0)).unwrap_or(0);
            let quiet = session.is_some() && up_at > 0 && up_at < start_at;
            let ups: Vec<String> = deps.split(',').filter_map(|s| s.trim().parse::<i64>().ok()).map(|u| {
                let t: String = db.query_row("SELECT title FROM work_items WHERE id=?1", [u], |r| r.get(0)).unwrap_or_default();
                let note: String = db.query_row("SELECT json_extract(payload,'$.by') || '：' || json_extract(payload,'$.summary') FROM approvals WHERE action='hand_back' AND state='pending' AND json_extract(payload,'$.item')=?1 ORDER BY id DESC LIMIT 1", [u], |r| r.get(0))
                    .or_else(|_| db.query_row("SELECT quote FROM work_events WHERE item_id=?1 AND quote != '' ORDER BY id DESC LIMIT 1", [u], |r| r.get(0))).unwrap_or_default();
                format!("#{u}「{t}」{}", if note.is_empty() { String::new() } else { format!("—— {}", cut(&note, 200)) })
            }).collect();
            let t = now();
            let st: String = db.query_row("SELECT status FROM work_items WHERE id=?1", [id], |r| r.get(0)).unwrap_or_default();
            // 经过里显示叫了哪个会话（标题）；空 = 没有会话接手，提醒了人
            let who: String = session.as_ref().and_then(|s| db.query_row("SELECT title FROM agent_sessions WHERE id=?1", [s], |r| r.get(0)).ok()).unwrap_or_default();
            let _ = db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, kind, ref_id, quote, msg_ts, applied, created) VALUES (?1, ?2, ?2, 'agent', 'ai_wake', ?3, ?4, ?5, 2, ?5)", params![id, st, deps, who, t]);
            let Some(session) = session else {
                out.push((String::new(), if en { format!("#{id} “{title}”: everything it waited for is done, but no session has it. Hand it to one on the board.") } else { format!("#{id}「{title}」等的上游已完成，还没有会话在做：在看板上把它交给一个会话") }));
                continue;
            };
            if quiet { continue }
            if let Ok(g) = db.query_row("SELECT project_id FROM work_items WHERE id=?1", [id], |r| r.get::<_, i64>(0)) {
                crate::crew::note(db, g, "nuttle", &session, &format!("#{} 已完成，叫它接着做 #{id}「{title}」", deps.replace(',', " #")));
            }
            out.push((session, format!("[Nuttle 自动接力：你认领的 #{id}「{title}」等的上游已完成]\n{}\n请先 get_work_project 看交付说明和交接页，再继续 #{id}。", ups.join("\n"))));
        }
        out
    }).await
}

/// 卡片的经过里记一笔（不改状态；by=agent、applied=2，不算 AI 判的状态、不进核对）：ai_start 你交给 AI（会话标题），ai_done AI 交回了（它最后一段话）。
/// 事项做完以后会话再聊什么都与它无关，不记；没做完的，同一个会话接连交回只留最后一次
fn item_note(db: &Connection, session: &str, kind: &str) {
    let Ok(Some(item)) = db.query_row("SELECT item_id FROM agent_sessions WHERE id=?1", [session], |r| r.get::<_, Option<i64>>(0)) else { return };
    let quote: String = if kind == "ai_done" {
        db.query_row("SELECT COALESCE(text,'') FROM agent_events WHERE session=?1 AND kind='text' ORDER BY id DESC LIMIT 1", [session], |r| r.get(0)).unwrap_or_default()
    } else {
        db.query_row("SELECT title FROM agent_sessions WHERE id=?1", [session], |r| r.get(0)).unwrap_or_default()
    };
    let Ok(st) = db.query_row("SELECT status FROM work_items WHERE id=?1", [item], |r| r.get::<_, String>(0)) else { return };
    let t = now();
    if kind == "ai_done" {
        if !matches!(st.as_str(), "raised" | "doing" | "open") { return }
        let n = db.execute(
            "UPDATE work_events SET quote=?1, msg_ts=?2, created=?2 WHERE id=(SELECT MAX(id) FROM work_events WHERE item_id=?3) AND kind='ai_done' AND from_status=to_status AND ref_id=?4",
            params![cut(&quote, 1000), t, item, session],
        );
        if n.is_ok_and(|n| n > 0) { return }
    }
    let _ = db.execute(
        "INSERT INTO work_events (item_id, from_status, to_status, by, kind, ref_id, quote, msg_ts, applied, created) VALUES (?1, ?2, ?2, 'agent', ?3, ?4, ?5, ?6, 2, ?6)",
        params![item, st, kind, session, cut(&quote, 1000), t],
    );
}

pub fn remove_session(app: &Shared, session: &str) -> Result<Value, (u16, String)> {
    if !pi::visible(&app.db(),session){return Err((404,"没有该会话".into()))}
    close(app, session);
    let db = app.db();
    if db.execute("DELETE FROM agent_sessions WHERE id = ?1", [session]).unwrap_or(0) == 0 {
        return Err((404, "没有该会话".into()));
    }
    let _ = db.execute("DELETE FROM agent_events WHERE session = ?1", [session]);
    let _ = db.execute("DELETE FROM agent_asks WHERE session = ?1", [session]);
    let _ = db.execute("DELETE FROM agent_pi_sessions WHERE session=?1",[session]);
    drop(db);
    state_soon(app);
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_model_and_effort() {
        // Claude：settings.json 的 model 可以是别名或完整编号
        // Claude：模型列表从 Claude Code 动态来（initialize 的 models，本机实测的形状）；没写强度就是 medium
        let (ms, es, def) = parse_claude_models(&json!([
            { "value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)", "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
            { "value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5", "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"] },
            { "value": "sonnet", "resolvedModel": "claude-sonnet-5-5", "displayName": "Sonnet 5.5", "supportedEffortLevels": ["low", "medium", "high"] },
            { "value": "claude-haiku-4-5-20251001", "resolvedModel": "claude-haiku-4-5-20251001", "displayName": "Haiku 4.5" }
        ]));
        assert_eq!(ms.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["opus", "sonnet", "claude-haiku-4-5-20251001"], "default 那项不单列");
        assert_eq!(ms[0].1, "Opus 5.5");
        assert_eq!(es, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(def.as_deref(), Some("opus"), "默认 = default 解析到的那个模型");
        assert_eq!(claude_default_in(r#"{"model":"opus"}"#, &ms, &es, def.clone()), (Some("opus".into()), Some("medium".into())));
        assert_eq!(claude_default_in(r#"{"model":"claude-sonnet-5-5","effortLevel":"high"}"#, &ms, &es, def.clone()), (Some("sonnet".into()), Some("high".into())));
        assert_eq!(claude_default_in("{}", &ms, &es, def.clone()), (Some("opus".into()), Some("medium".into())));
        // Codex：config.toml 顶层写了以它为准，没写用 model/list 标的默认；[表] 里的同名键不算
        let listed = (Some("gpt-5".to_string()), Some("medium".to_string()));
        assert_eq!(codex_default("", listed.clone()), listed);
        assert_eq!(codex_default("model = \"o4\"\nmodel_reasoning_effort = \"high\"\n", listed.clone()), (Some("o4".into()), Some("high".into())));
        assert_eq!(codex_default("[profiles.x]\nmodel = \"o4\"\n", listed.clone()), listed);
    }

    use super::*;

    #[test]
    fn links_to_local_files_become_full_paths() {
        let t = std::env::temp_dir().join(format!("nuttle-links-{}", hex8()));
        let (dir, d) = (t.to_str().unwrap(), t.to_str().unwrap().replace('\\', "/"));
        for f in ["out/a.mp4", "out/b.mp4", "deep/x/c (1).png", "one/same.png", "two/same.png", "src/main.rs"] {
            std::fs::create_dir_all(t.join(f).parent().unwrap()).unwrap();
            std::fs::write(t.join(f), "x").unwrap();
        }
        let is = |a: &str, b: &str| assert_eq!(full_links(dir, a), b, "{a}");
        is("| 甲 | [播放](./out/a.mp4) | [播放](out/b.mp4) |", &format!("| 甲 | [播放]({d}/out/a.mp4) | [播放]({d}/out/b.mp4) |"));
        is("![](<deep/x/c (1).png>) ![](deep/x/c (1).png) ![](deep/x/c%20(1).png)", &format!("![]({d}/deep/x/c%20%281%29.png) ![]({d}/deep/x/c%20%281%29.png) ![]({d}/deep/x/c%20%281%29.png)"));
        is("只写了文件名 [图](./c (1).png)", &format!("只写了文件名 [图]({d}/deep/x/c%20%281%29.png)"));
        is("[main.rs](src/main.rs:12)", &format!("[main.rs]({d}/src/main.rs:12)"));
        for same in [
            "[两处都有](same.png) [没有](./out/z.mp4) [网址](https://a.cn/x.png) [条目](nuttle:x/post/1) [信](mailto:a@b.cn) [段](#a) [根](/api/x?id=1)",
            "`[码](./out/a.mp4)`", "```md\n[码](./out/a.mp4)\n```", &format!("[已经完整]({d}/out/a.mp4)"), "没写完 [x](./out/a.mp4",
            "[别的主机](//10.0.0.9/s/a (1).png) [转义过的](%5C%5C10.0.0.9%5Cs%5Ca.png)",
        ] { is(same, same) }
        if cfg!(windows) { is("[播放](out\\b.mp4)", &format!("[播放]({d}/out/b.mp4)")) }
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn maps_claude_and_codex_bits() {
        assert_eq!((codex_mcp("always").0["_meta"]["persist"].as_str(), codex_mcp("allow").0["action"].as_str(), codex_mcp("deny").0), (Some("session"), Some("accept"), json!({ "action": "decline" })));
        assert_eq!(claude_sum("Write", &json!({ "file_path": "C:\\a\\b\\hello.txt" })), "写 hello.txt");
        assert_eq!(claude_sum("Bash", &json!({ "command": "cargo test" })), "运行 cargo test");
        assert_eq!(risk("Edit"), "write");
        assert_eq!(claude_always(&json!([{ "type": "setMode", "mode": "acceptEdits", "destination": "session" }])).as_deref(), Some("这个会话里改文件都允许"));
        assert_eq!(claude_always(&json!([{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "cargo test:*" }] }])).as_deref(), Some("以后都允许：Bash(cargo test:*)"));
        assert_eq!(claude_always(&json!([])), None);
        // 实测时 Codex 的命令长这样（pwsh 包了一层）
        assert_eq!(codex_cmd(r#""C:\\WindowsApps\\pwsh.exe" -Command "echo hi > hello.txt""#), "echo hi > hello.txt");
        assert_eq!(codex_cmd(r#""pwsh.exe" -Command 'echo hi > codex.txt'"#), "echo hi > codex.txt");
        let input = json!({ "questions": [{ "question": "用哪个库？", "options": [{ "label": "A" }, { "label": "B" }] }, { "question": "要测试吗？", "options": [] }] });
        assert_eq!(claude_answers(&input, &json!([{ "pick": [1] }, { "text": "要" }])), json!({ "用哪个库？": "B", "要测试吗？": "要" }));
        assert_eq!(cut("一二三", 2), "一二…");
        // 自定义 ACP 的命令与参数（Windows 上经 cmd /c，不能带 shell 字符）
        assert!(safe_arg("qwen") && safe_arg("C:/Users/x/agent.js") && safe_arg("--acp") && safe_arg(r"C:\tools\a.exe"));
        assert!(!safe_arg("a&b") && !safe_arg("a b") && !safe_arg("x|y") && !safe_arg("\"q\"") && !safe_arg(""));
        assert_eq!((acp_risk("execute"), acp_risk("edit"), acp_risk("fetch"), acp_risk("read")), ("exec", "write", "net", "other"));
        assert!(spec("qwen").is_some_and(|s| s.kind == Kind::Acp && s.args == ["--acp"]) && spec("nope").is_none());
    }

    /// 认领：别的没停的会话认领了就拦下、报出是谁；take_over 能接手；会话停了就不算占着
    #[test]
    fn claim_blocks_other_live_session() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        for s in ["s1", "s2", "s3"] { app.db().execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated) VALUES (?1, 'p', 'codex', ?1, 'idle', 0, 0)", [s]).unwrap(); }
        app.db().execute("INSERT INTO work_items (id, platform, chat_id, kind, title, status, created, updated) VALUES (5, 'x', 'c', 'need', 't', 'doing', 0, 0)", []).unwrap();
        claim_item(&app, "s1", 5, false).unwrap();
        assert!(claim_item(&app, "s2", 5, false).unwrap_err().contains("s1"));
        app.db().execute("UPDATE agent_sessions SET st='stopped' WHERE id='s1'", []).unwrap();
        claim_item(&app, "s2", 5, false).unwrap();
        assert!(claim_item(&app, "s3", 5, false).is_err());
        claim_item(&app, "s3", 5, true).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 交回：没做完的只留最后一次；做完以后会话再聊什么都不记
    #[test]
    fn reports_stop_when_the_item_is_done() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        let db = app.db();
        db.execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated, item_id) VALUES ('s', 'p', 'codex', 's', 'idle', 0, 0, 1)", []).unwrap();
        db.execute("INSERT INTO work_items (id, platform, chat_id, kind, title, status, created, updated) VALUES (1, 'x', 'c', 'need', 't', 'doing', 0, 0)", []).unwrap();
        let say = |t: &str| { db.execute("INSERT INTO agent_events (session,id,kind,text,at) SELECT 's',COALESCE(MAX(id),0)+1,'text',?1,1 FROM agent_events", [t]).unwrap(); item_note(&db, "s", "ai_done"); };
        let notes = || crate::store::rows(&db, "SELECT quote FROM work_events WHERE item_id=1 AND kind='ai_done'", []).unwrap().iter().map(|r| r["quote"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        say("第一轮");
        say("第二轮");
        assert_eq!(notes(), ["第二轮"], "接连交回只留最后一次");
        db.execute("UPDATE work_items SET status='delivered'", []).unwrap();
        say("聊别的");
        assert_eq!(notes(), ["第二轮"], "做完以后不再往这张卡上记");
        db.execute("INSERT INTO work_events (item_id, from_status, to_status, by, kind, quote, msg_ts, applied, created) VALUES (1, 'delivered', 'delivered', 'agent', 'ai_done', '旧版记的', 9, 2, 9)", []).unwrap();
        assert_eq!(crate::store::count(&db, &format!("SELECT COUNT(*) FROM work_events WHERE item_id=1 AND {}", crate::work::OWN_EVENTS), []).unwrap(), 1, "旧版记下的无关记录读经过时跳过");
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 依赖接力：上游没交付不叫；交付后叫认领下游的会话一次；不重复叫
    #[test]
    fn deps_wake_claimer_once() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        let db = app.db();
        db.execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated, item_id) VALUES ('fe', 'p', 'codex', '前端', 'idle', 0, 0, 2)", []).unwrap();
        db.execute("INSERT INTO work_items (id, platform, chat_id, kind, title, status, created, updated) VALUES (1, 'x', 'c', 'need', '后端接口', 'doing', 0, 0), (2, 'x', 'c', 'need', '前端页面', 'raised', 0, 0)", []).unwrap();
        crate::work::agent_item(&db, &json!({"id": 2, "after": [1]}), "t").unwrap();
        assert_eq!(crate::work::waiting_on(&db, 2), vec![1]);
        drop(db);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert!(rt.block_on(store_deps(&app)).is_empty());
        app.db().execute("UPDATE work_items SET status='delivered' WHERE id=1", []).unwrap();
        let w = rt.block_on(store_deps(&app));
        assert_eq!(w.len(), 1);
        assert!(w[0].0 == "fe" && w[0].1.contains("#1「后端接口」"));
        assert!(rt.block_on(store_deps(&app)).is_empty());
        // 下游没人认领：交给人（session 为空），只提醒一次
        app.db().execute("INSERT INTO work_items (id, platform, chat_id, kind, title, status, created, updated, deps) VALUES (4, 'x', 'c', 'need', '文档', 'raised', 0, 0, '1')", []).unwrap();
        let w = rt.block_on(store_deps(&app));
        assert!(w.len() == 1 && w[0].0.is_empty() && w[0].1.contains("#4"));
        assert!(rt.block_on(store_deps(&app)).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 待办是队列：开一份、中途 add 追加、set 按编号改，旧的不动；跑着的时候不能整份重开
    #[test]
    fn plan_is_a_queue() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        app.db().execute("INSERT INTO agent_projects (id, name, dir, agents, mode, created) VALUES ('p', 'p', ?1, '[\"codex\"]', 'ask', 0)", [dir.to_string_lossy()]).unwrap();
        app.db().execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated) VALUES ('t', 'p', 'codex', 't', 'running', 0, 0)", []).unwrap();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        plan_op(&app, "t", vec![("a".into(), "doing".into()), ("b".into(), "pending".into())], vec![], vec![]).unwrap();
        assert!(plan_op(&app, "t", vec![("x".into(), "pending".into())], vec![], vec![]).is_err(), "跑着的时候不能整份重开");
        let l = plan_op(&app, "t", vec![], s(&["c"]), vec![(1, "done".into()), (2, "doing".into())]).unwrap();
        let t = |l: &[Value]| l.iter().map(|i| format!("{}:{}", i["text"].as_str().unwrap(), i["status"].as_str().unwrap())).collect::<Vec<_>>();
        assert_eq!(t(&l), s(&["a:done", "b:doing", "c:todo"]));
        let l = plan_op(&app, "t", vec![], vec![], vec![(2, "cancelled".into())]).unwrap();
        assert_eq!(t(&l), s(&["a:done", "b:cancelled", "c:todo"]), "废弃的留着显示");
        emit(&app, "t", "error", Some("x"), None, None);
        let l = turn_plan(&app.db(), "t");
        assert_eq!(t(&l), s(&["a:done", "b:cancelled", "c:failed"]), "出错收场：没结果的标失败");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 囤橡果：一览带 acorns，做完一件加一颗；手机为 Bot 开灵动岛（会话号 @bot）不要求有这个会话
    #[tokio::test]
    async fn acorns_and_bot_live() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        assert_eq!(state(&app.db())["acorns"], 0);
        add_acorn(&app);
        add_acorn(&app);
        assert_eq!(state(&app.db())["acorns"], 2);
        from_phone(&app, "ph", &json!({ "t": "live", "session": crate::bot_chat::LIVE_ID, "act": "a1", "at": 1 })).await.unwrap();
        assert!(live(|m| m.contains_key(crate::bot_chat::LIVE_ID)) || !crate::bot_chat::busy(), "Bot 不忙时按 idle 发一次就收掉，忙时记着");
        assert!(from_phone(&app, "ph", &json!({ "t": "live", "session": "没有的会话", "act": "a2", "at": 1 })).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 的手机消息：set / unsay / rename / remove，以及换了模型的进程这一轮做完就关（不起真 AI）
    #[test]
    fn plan_nudge_when_behind() {
        let l = || vec![json!({ "text": "一", "status": "done" }), json!({ "text": "二", "status": "todo" }), json!({ "text": "三", "status": "doing" })];
        assert_eq!((1..=30).filter(|n| plan_nudge(*n, l).is_some()).collect::<Vec<_>>(), [6, 16, 26]);
        assert!(plan_nudge(6, l).unwrap().contains("step 3 \"三\""), "说的是正在做的那一项");
        assert!(plan_nudge(6, Vec::new).is_none(), "没有待办不提醒");
        assert!(plan_nudge(6, || vec![json!({ "text": "一", "status": "done" })]).is_none(), "都有结果了不提醒");
    }

    /// 不是人说的那几句，历史里标着是谁：派活、小组消息、定时任务；人自己说的不标
    #[test]
    fn senders_marked() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        app.db().execute_batch("INSERT INTO agent_projects (id, name, dir, agents, mode, created) VALUES ('p', 'p', 'p', '[]', 'ask', 0);
            INSERT INTO bot_subs (id, title, brief, times, source, created) VALUES (7, '每日外链', '', '[]', '{}', 0);
            INSERT INTO agent_sessions (id, project, agent, title, st, created, updated, sub) VALUES ('boss', 'p', 'codex', '主会话', 'idle', 0, 0, NULL), ('w', 'p', 'claude', '干活的', 'idle', 0, 0, NULL), ('d', 'p', 'claude', '定时开的', 'idle', 0, 0, 7);
            INSERT INTO agent_events (session, id, kind, text, at) VALUES ('w', 1, 'me', '做甲', 10), ('w', 2, 'text', '好', 11), ('w', 3, 'me', '[小组「p」· 主会话 → 你] 快一点', 500), ('w', 4, 'me', '我自己说的', 600), ('d', 1, 'me', '每天做一遍', 10), ('d', 2, 'me', '再补一句', 20);
            INSERT INTO crew_msgs (project, sender, to_ids, text, at) VALUES (1, 'boss', 'w', '委托：做甲', 16), (1, 'boss', 'x,w', '快一点', 500);").unwrap();
        let from = |s: &str| hist(&app.db(), s, None, 100).unwrap()["events"].as_array().unwrap().iter().map(|e| e["from"].clone()).collect::<Vec<_>>();
        let boss = json!({ "id": "boss", "name": "主会话", "agent": "codex" });
        assert_eq!(from("w"), [boss.clone(), Value::Null, boss, Value::Null]);
        assert_eq!(from("d"), [json!({ "sub": "每日外链" }), Value::Null]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn phone_set_unsay_rename_remove() {
        let dir = std::env::temp_dir().join(format!("nuttle-agent-{}", hex8()));
        std::fs::create_dir_all(&dir).unwrap();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
        *INSTALLED.lock().unwrap() = Some(HashMap::from([("claude".to_string(), Some("2.1.319".to_string()))]));
        app.db().execute("INSERT INTO agent_projects (id, name, dir, agents, mode, created) VALUES ('p', 'p', ?1, '[\"claude\"]', 'ask', 0)", [dir.to_string_lossy()]).unwrap();
        app.db().execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated) VALUES ('s', 'p', 'claude', 't', 'running', 0, 0)", []).unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        procs(|m| m.insert("s".into(), Proc {
            agent: "claude".into(), tx, pid: None, busy: true, queue: VecDeque::from([(Some("c1".into()), "排着的".into())]), asks: HashMap::new(), last: now(),
            tools: HashMap::new(), thread: None, turn: None, rpc: 0, status_at: 0, closing: false, stopping: false, calls: HashMap::new(), msg: None, replay: false, caps: Value::Null, stale: false, steers: HashMap::new(), rules: 0, bg: vec![], steps: 0,
        }));
        let last_ev = || app.db().query_row("SELECT kind, cid FROM agent_events WHERE session = 's' ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).unwrap();
        // 换模型：存下、不认的拒、空 = 回默认；正忙不关，标着这一轮做完再关
        from_phone(&app, "ph", &json!({ "t": "set", "session": "s", "model": "opus", "effort": "max" })).await.unwrap();
        assert_eq!(picked(&app.db(), "s"), (Some("opus".into()), Some("max".into())));
        assert!(from_phone(&app, "ph", &json!({ "t": "set", "session": "s", "effort": "turbo" })).await.is_err());
        from_phone(&app, "ph", &json!({ "t": "set", "session": "s", "model": "" })).await.unwrap();
        assert_eq!(picked(&app.db(), "s"), (None, Some("max".into())));
        assert!(procs(|m| m.get("s").map(|p| p.stale)) == Some(true));
        let st = state(&app.db());
        assert_eq!((st["sessions"][0]["effort"].as_str(), st["agents"][0]["efforts"][4].as_str(), st["agents"][0]["models"][0]["id"].as_str()), (Some("max"), Some("max"), Some("opus")));
        // 撤回：排着的撤掉回 unqueued，再撤一次（不在队里）回 got
        from_phone(&app, "ph", &json!({ "t": "unsay", "session": "s", "cid": "c1" })).await.unwrap();
        assert_eq!(last_ev(), ("unqueued".into(), Some("c1".into())));
        from_phone(&app, "ph", &json!({ "t": "unsay", "session": "s", "cid": "c1" })).await.unwrap();
        assert_eq!(last_ev(), ("got".into(), Some("c1".into())));
        // 手机没等到回音，同一句换个序号又来：不再交一次，把最近的内容发回去；没收过的照常
        emit(&app, "s", "me", Some("继续"), None, Some("c7"));
        let events = || app.db().query_row("SELECT COUNT(*) FROM agent_events WHERE session = 's'", [], |r| r.get::<_, i64>(0)).unwrap();
        let n = events();
        for m in [json!({ "t": "say", "session": "s", "cid": "c7", "text": "继续" }), json!({ "t": "open", "project": "p", "agent": "claude", "cid": "c7", "text": "继续" })] {
            app.db().execute("UPDATE agent_sessions SET created = ?1 WHERE id = 's'", [now()]).unwrap();
            let h = from_phone(&app, "ph", &m).await.unwrap().expect("回最近的内容");
            assert!(h["t"] == "hist" && h["session"] == "s" && h["cid"] == "c7" && h["events"].as_array().unwrap().iter().any(|e| e["cid"] == "c7"));
        }
        assert_eq!(events(), n, "没有多出一句");
        assert!(heard(&app, Some("没收过的"), Some("s")).is_none() && heard(&app, None, Some("s")).is_none());
        // 流式片段只给电脑：手机要的历史里没有，这一页全是真正的内容
        (0..60).for_each(|_| emit(&app, "s", "delta", Some("字"), None, None));
        let pieces = |h: &Value| h["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "delta").count();
        let h = from_phone(&app, "ph", &json!({ "t": "get", "what": "hist", "session": "s" })).await.unwrap().unwrap();
        assert!(pieces(&h) == 0 && h["events"].as_array().unwrap().iter().any(|e| e["cid"] == "c7"));
        assert_eq!(pieces(&hist(&app.db(), "s", None, 50).unwrap()), 50);
        // 成品卡片说得出是新建还是改过，有封面带上
        app.db().execute("INSERT INTO pieces (id, kind, title, body, status, refs, created, updated, media) VALUES (1, 'video', '旧的', '', 'draft', '[]', 1, 1, ?1)", [r#"[{"role":"video","file":"a.mp4"},{"role":"cover","file":"a.png"}]"#]).unwrap();
        app.db().execute("INSERT INTO pieces (id, kind, title, body, status, refs, created, updated) VALUES (2, 'report', '新的', '', 'draft', '[]', ?1, ?1)", [now()]).unwrap();
        [1, 2].iter().for_each(|id| emit(&app, "s", "piece", None, Some(json!({ "id": id })), None));
        let h = hist(&app.db(), "s", None, 2).unwrap();
        assert_eq!(h["events"].as_array().unwrap().iter().map(|e| (e["tool"]["new"].as_bool(), e["tool"]["cover"].as_str())).collect::<Vec<_>>(), [(Some(false), Some("a.png")), (Some(true), None)]);
        // 首页「待处理」：没答的请求带上是哪家 AI · 哪个项目
        app.db().execute("INSERT INTO agent_asks (rid, session, kind, body, created) VALUES ('r1', 's', 'perm', '{\"sum\":\"运行 cargo test\"}', 0)", []).unwrap();
        // 多带会话号和所属项目，首页点了直接进那个会话
        assert_eq!(pending(&app.db()), json!([{ "rid": "r1", "kind": "perm", "sum": "运行 cargo test", "who": "Claude Code · p", "session": "s", "project_id": null }]));
        // 手机要一览后补发的请求：照原样的 ask，带这类请求自己的字段
        let a = &open_asks(&app.db())[0];
        assert_eq!((a["t"].as_str(), a["rid"].as_str(), a["session"].as_str(), a["kind"].as_str(), a["sum"].as_str()), (Some("ask"), Some("r1"), Some("s"), Some("perm"), Some("运行 cargo test")));
        // 锁屏实时活动：没开活动不发；开了先发当前状态；等你批准权限时带 rid；状态没变不重发；停了发 end 并忘掉
        assert!(la_frame(&app, "s", "running").is_none());
        live(|x| x.insert("s".into(), ("ph".into(), "act1".into(), 100, String::new())));
        let f = la_frame(&app, "s", "waiting").unwrap();
        assert_eq!((f["p"].as_str(), f["act"].as_str(), f["st"].as_str(), f["rid"].as_str(), f["since"].as_i64()), (Some("ph"), Some("act1"), Some("waiting"), Some("r1"), Some(100)));
        assert!(la_frame(&app, "s", "waiting").is_none(), "没变不重发");
        assert_eq!(la_frame(&app, "s", "running").unwrap()["since"], 100, "等你答完接着跑，不重新计时");
        assert_eq!(la_frame(&app, "s", "stopped").unwrap()["end"], true);
        assert!(live(|x| !x.contains_key("s")));
        // 重启后的旧活动：登记落库；推送通道没连上时留着等下一轮，这次运行里又报上来的不由它收
        crate::store::set_setting(&app.db(), "live_acts", r#"{"old":["ph","act0",50]}"#).unwrap();
        assert!(!live_end_stale(&app), "没连上推送通道：不算收完");
        assert!(crate::store::setting(&app.db(), "live_acts", "{}").contains("act0"), "没发出去的留着");
        live(|x| x.insert("old".into(), ("ph".into(), "act0".into(), 50, String::new())));
        assert!(live_end_stale(&app), "又报上来的交给正常路径");
        live(|x| x.remove("old"));
        live_save(&app);
        assert_eq!(crate::store::setting(&app.db(), "live_acts", ""), "{}");
        // 插话：Claude 忙着、没有等你答的、前面没排着的，直接写进去回 got，不排队
        procs(|m| { let p = m.get_mut("s").unwrap(); p.busy = true; p.stale = false; });
        expire_asks(&app, "s");
        procs(|m| m.get_mut("s").unwrap().asks.clear());
        deliver(&app, "s", Some("c9".into()), "插一句".into()).await;
        assert_eq!(last_ev(), ("got".into(), Some("c9".into())));
        assert!(procs(|m| m.get("s").unwrap().queue.is_empty()));
        procs(|m| m.get_mut("s").unwrap().stale = true);
        // 停止：排着的话清掉，逐句回 unqueued
        procs(|m| m.get_mut("s").unwrap().queue.push_back((Some("c2".into()), "又一句".into())));
        from_phone(&app, "ph", &json!({ "t": "stop", "session": "s" })).await.unwrap();
        assert_eq!(app.db().query_row("SELECT COUNT(*) FROM agent_events WHERE kind = 'unqueued' AND cid = 'c2'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert!(procs(|m| m.get("s").unwrap().queue.is_empty()));
        // 这一轮做完：换过模型的进程关掉，会话空闲
        turn_done(&app, "s");
        assert!(procs(|m| !m.contains_key("s")));
        // 改名截到 80 字；删掉后再删、再改都回 no_session
        from_phone(&app, "ph", &json!({ "t": "rename", "session": "s", "title": "名".repeat(90) })).await.unwrap();
        assert_eq!(state(&app.db())["sessions"][0]["title"].as_str().unwrap().chars().count(), 81);
        from_phone(&app, "ph", &json!({ "t": "remove", "session": "s" })).await.unwrap();
        assert_eq!(from_phone(&app, "ph", &json!({ "t": "remove", "session": "s" })).await.unwrap_err().0, "no_session");
        assert_eq!(from_phone(&app, "ph", &json!({ "t": "rename", "session": "s", "title": "x" })).await.unwrap_err().0, "no_session");
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
