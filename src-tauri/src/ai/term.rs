//! 内嵌终端：同一个会话切到「终端」时，在囤囤鼠里起真终端跑那家 AI 自己的界面（portable-pty，Windows 走 ConPTY），
//! 前端 xterm.js 经 WebSocket 收发字节。切换不冲突（照 Orca）：
//! - 聊天 → 终端：先关掉聊天那边的进程，分出新会话——Claude `--resume A --fork-session --session-id B`（预先给好 B），Codex `codex fork A`；
//! - 终端退出 → 聊天：Claude 改用 B 接着；Codex 不能预先指定新号，到 ~/.codex/sessions 找开始之后新出现、目录对得上的那个。
//! 终端那段在对话里收成一条 `term` 事件：几点到几点、多久、改了哪些文件（Claude 读 B 的记录），附终端输出末尾（去掉控制符）。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::store::{now, Shared};

/// 终端输出留多少（重连时补发、结束时取末尾）
const KEEP: usize = 1 << 20;

pub struct Term {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    buf: Vec<u8>,
    tx: broadcast::Sender<Vec<u8>>,
}

static TERMS: Mutex<Option<HashMap<String, Term>>> = Mutex::new(None);

fn terms<R>(f: impl FnOnce(&mut HashMap<String, Term>) -> R) -> R {
    f(TERMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// 这个会话有没有开着的终端（聊天那边据此把输入框停用）
pub fn open_now(session: &str) -> bool {
    terms(|m| m.contains_key(session))
}

fn uuid4() -> String {
    let mut b = crate::carry::random::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// 会话号只能是字母数字和 -（拼进命令行）
fn safe(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 起终端：已经开着就直接接上；返回终端里跑的命令
pub fn open(app: &Shared, session: &str, cols: u16, rows: u16) -> Result<String, String> {
    if open_now(session) {
        return Ok(String::new());
    }
    let (agent, dir, mode, native) = crate::agent::agent_of(&app.db(), session).ok_or("没有该会话")?;
    let a = native.filter(|n| safe(n)).ok_or("该会话尚未开始，请先在聊天中发送一条消息")?;
    let b = uuid4();
    let line = match agent.as_str() {
        "claude" => format!("claude --resume {a} --fork-session --session-id {b}{}", match mode.as_str() { "all" => " --dangerously-skip-permissions", "edits" => " --permission-mode acceptEdits", _ => "" }),
        "codex" => format!("codex fork {a}{}", match mode.as_str() { "all" => " --dangerously-bypass-approvals-and-sandbox", "edits" => " --sandbox workspace-write", _ => "" }),
        _ => return Err(format!("{} 没有终端界面", crate::agent::label(&agent))),
    };
    // 聊天那边的进程先关掉，两边不同时写
    crate::agent::close(app, session);
    let pty = native_pty_system().openpty(PtySize { rows: rows.max(10), cols: cols.max(40), pixel_width: 0, pixel_height: 0 }).map_err(|e| e.to_string())?;
    let mut cmd = if cfg!(windows) {
        let mut c = CommandBuilder::new("cmd");
        c.args(["/d", "/c", &line]);
        c.env("NoDefaultCurrentDirectoryInExePath", "1");
        c
    } else {
        let mut c = CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()));
        c.args(["-lc", &line]);
        c
    };
    cmd.cwd(&dir);
    cmd.env("TERM", "xterm-256color");
    // 不说清就可能被判成不支持颜色，整屏白字（实测）；xterm 支持真彩
    cmd.env("COLORTERM", "truecolor");
    cmd.env("FORCE_COLOR", "3");
    cmd.env_remove("NO_COLOR");
    // 囤囤鼠若是从某个 Claude Code 会话里起的，会继承「子会话」标记，终端里的 Claude 就不落记录、退出后接不上（实测）
    for k in ["CLAUDE_CODE_CHILD_SESSION", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SSE_PORT"] {
        cmd.env_remove(k);
    }
    let mut child = pty.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    let killer = child.clone_killer();
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pty.master.take_writer().map_err(|e| e.to_string())?;
    let (tx, _) = broadcast::channel(256);
    terms(|m| m.insert(session.to_string(), Term { writer, master: pty.master, killer, buf: vec![], tx: tx.clone() }));
    crate::agent::set_st(app, session, "running");
    crate::agent::state_soon(app);
    let (app2, s2, start) = (app.clone(), session.to_string(), now());
    // Windows ConPTY：子进程退出后读端不一定读到结尾——单独等进程退出，收尾时放掉 PTY，读线程随之结束
    std::thread::spawn(move || {
        let _ = child.wait();
        finish(&app2, &s2, &agent, &dir, &b, start);
    });
    let s2 = session.to_string();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            terms(|m| {
                if let Some(t) = m.get_mut(&s2) {
                    t.buf.extend_from_slice(&chunk[..n]);
                    if t.buf.len() > KEEP {
                        let cut = t.buf.len() - KEEP;
                        t.buf.drain(..cut);
                    }
                }
            });
            let _ = tx.send(chunk[..n].to_vec());
        }
    });
    Ok(line)
}

/// 前端连上：先补发已有的输出，再跟着收新的
pub fn attach(session: &str) -> Option<(Vec<u8>, broadcast::Receiver<Vec<u8>>)> {
    terms(|m| m.get(session).map(|t| (t.buf.clone(), t.tx.subscribe())))
}

pub fn input(session: &str, data: &[u8]) {
    terms(|m| {
        if let Some(t) = m.get_mut(session) {
            let _ = t.writer.write_all(data);
            let _ = t.writer.flush();
        }
    });
}

pub fn resize(session: &str, cols: u16, rows: u16) {
    terms(|m| {
        if let Some(t) = m.get(session) {
            let _ = t.master.resize(PtySize { rows: rows.max(5), cols: cols.max(20), pixel_width: 0, pixel_height: 0 });
        }
    });
}

/// 关掉终端（AI 没退出时用）：结束进程，读线程收尾照常走 finish
pub fn kill(session: &str) {
    terms(|m| {
        if let Some(t) = m.get_mut(session) {
            let _ = t.killer.kill();
        }
    });
}

/// 去掉 ANSI 控制序列，留可读文字
pub fn plain(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let (mut out, mut it) = (String::new(), s.chars().peekable());
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    while let Some(&x) = it.peek() {
                        it.next();
                        if ('@'..='~').contains(&x) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC：到 BEL 或 ESC \ 为止
                    while let Some(x) = it.next() {
                        if x == '\u{7}' || (x == '\u{1b}' && it.peek() == Some(&'\\')) {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {
                    it.next();
                }
            }
        } else if c == '\r' {
            continue;
        } else if !c.is_control() || c == '\n' || c == '\t' {
            out.push(c);
        }
    }
    let lines: Vec<&str> = out.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    lines.join("\n")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default())
}

/// Claude 会话记录里改过的文件（Write / Edit / MultiEdit 的 file_path）
pub fn claude_files(jsonl: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for l in jsonl.lines().filter(|l| l.contains("\"tool_use\"")) {
        let Ok(x) = serde_json::from_str::<Value>(l) else { continue };
        for c in x["message"]["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "tool_use" && matches!(c["name"].as_str(), Some("Write" | "Edit" | "MultiEdit" | "NotebookEdit"))) {
            if let Some(f) = c["input"]["file_path"].as_str().or(c["input"]["notebook_path"].as_str()) {
                if !v.iter().any(|x| x == f) {
                    v.push(f.to_string());
                }
            }
        }
    }
    v
}

/// Codex fork 出来的新会话：开始之后新出现、目录对得上的 rollout 文件里的会话号
fn codex_new(dir: &str, start: i64) -> Option<String> {
    let root = std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex")).join("sessions");
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() { walk(&p, out) } else if p.extension().is_some_and(|x| x == "jsonl") { out.push(p) }
        }
    }
    let mut fs = vec![];
    walk(&root, &mut fs);
    let mt = |p: &Path| p.metadata().and_then(|m| m.created().or(m.modified())).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut fs: Vec<(i64, PathBuf)> = fs.into_iter().map(|p| (mt(&p), p)).filter(|(t, _)| *t >= start - 2).collect();
    fs.sort_by_key(|f| -f.0);
    fs.into_iter().find_map(|(_, p)| {
        let l = std::fs::read_to_string(&p).ok()?.lines().next()?.to_string();
        let v: Value = serde_json::from_str(&l).ok()?;
        let same = v["payload"]["cwd"].as_str().is_some_and(|c| c.trim_end_matches(['/', '\\']).eq_ignore_ascii_case(dir.trim_end_matches(['/', '\\'])));
        same.then(|| v["payload"]["id"].as_str().map(str::to_string)).flatten()
    })
}

/// 终端退出：会话改用分出来的新号接着聊；对话里记一条 term 事件
fn finish(app: &Shared, session: &str, agent: &str, dir: &str, b: &str, start: i64) {
    let out = terms(|m| m.remove(session)).map(|t| t.buf).unwrap_or_default();
    let end = now();
    let (new, files) = if agent == "claude" {
        let f = std::fs::read_dir(home().join(".claude").join("projects")).into_iter().flatten().flatten().map(|e| e.path().join(format!("{b}.jsonl"))).find(|p| p.exists());
        let files = f.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| claude_files(&t)).unwrap_or_default();
        (f.is_some().then(|| b.to_string()), files)
    } else {
        (codex_new(dir, start), vec![])
    };
    if let Some(n) = &new {
        let _ = app.db().execute("UPDATE agent_sessions SET native=?1 WHERE id=?2", rusqlite::params![n, session]);
    }
    let text = plain(&out);
    let tail: String = text.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect();
    crate::agent::emit(app, session, "term", Some(&tail), Some(json!({ "start": start, "end": end, "files": files, "forked": new.is_some() })), None);
    crate::agent::set_st(app, session, "idle");
    crate::agent::state_soon(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 去控制符、取改过的文件（TC-TERM-01）
    #[test]
    fn plain_and_files() {
        assert_eq!(plain(b"\x1b[32m\xe7\xbb\xbf\x1b[0m ok\r\n\x1b]0;title\x07\n\nnext\x1b[2K"), "绿 ok\nnext");
        let l = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Edit", "input": { "file_path": "a.rs" } }, { "type": "tool_use", "name": "Read", "input": { "file_path": "b.rs" } }] } });
        let w = json!({ "message": { "content": [{ "type": "tool_use", "name": "Write", "input": { "file_path": "a.rs" } }, { "type": "tool_use", "name": "Write", "input": { "file_path": "c.md" } }] } });
        assert_eq!(claude_files(&format!("{l}\n{w}\n")), vec!["a.rs", "c.md"]);
        assert!(safe("01a1bb44-19d4") && !safe("a; rm -rf") && uuid4().len() == 36);
    }
}
