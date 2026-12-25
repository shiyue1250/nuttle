//! 项目：
//! 跟进项目（work_projects）就是项目本身；「目录 + AI」是挂在项目下的开发连接器（agent_projects.project_id），一个项目可接多个目录。
//! 客户群、目录都可选：不写代码的项目只有看板，没群的项目只有目录。
//! 发现：读各家 AI 留在本机的会话记录，只取目录、会话数、时间，不读对话内容。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default())
}

/// 比较目录用：去掉末尾斜杠；Windows 不分大小写
fn key(d: &str) -> String {
    let d = d.trim().trim_end_matches(['/', '\\']);
    if cfg!(windows) { d.replace('/', "\\").to_lowercase() } else { d.to_string() }
}

fn mtime(p: &Path) -> i64 {
    p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 一行 jsonl 里的 cwd（Claude Code 每条消息都带；Codex 在第一行 session_meta.payload 里）
fn cwd_of(line: &str) -> Option<String> {
    if !line.contains("\"cwd\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    v["cwd"].as_str().or(v["payload"]["cwd"].as_str()).map(str::to_string)
}

fn first_cwd(f: &Path, lines: usize) -> Option<String> {
    use std::io::BufRead;
    let r = std::io::BufReader::new(std::fs::File::open(f).ok()?);
    r.lines().take(lines).map_while(Result::ok).find_map(|l| cwd_of(&l))
}

/// 临时目录、家目录本身、Codex 桌面版按日期建的草稿目录（Documents\Codex\\…）不算项目
fn junk(dir: &str) -> bool {
    let k = key(dir);
    let tmp = key(&std::env::temp_dir().to_string_lossy());
    k == key(&home().to_string_lossy()) || k.starts_with(&tmp) || ["\\temp\\", "/tmp/", "/var/folders/", "\\appdata\\local\\temp", "\\documents\\codex\\", "/documents/codex/"].iter().any(|x| k.contains(x)) || !Path::new(dir).is_dir()
}

/// 你用 AI 干过活、还没加进来的目录：[{dir, agents, sessions, last}]，最近的在前。roots = (Claude 的 projects, Codex 的 sessions)
pub fn discover(known: &[String], roots: (&Path, &Path)) -> Vec<Value> {
    let mut m: HashMap<String, (String, Vec<&str>, i64, i64)> = HashMap::new();
    let mut add = |dir: String, agent: &'static str, n: i64, last: i64| {
        let e = m.entry(key(&dir)).or_insert_with(|| (dir.clone(), vec![], 0, 0));
        if !e.1.contains(&agent) {
            e.1.push(agent);
        }
        e.2 += n;
        e.3 = e.3.max(last);
    };
    // Claude Code：~/.claude/projects/<编码后的目录>/<会话号>.jsonl，一个文件一个会话；目录取最新那个文件里的 cwd
    for d in std::fs::read_dir(roots.0).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let mut files: Vec<(i64, PathBuf)> = std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).map(|p| (mtime(&p), p)).collect();
        files.sort_by_key(|f| -f.0);
        if let Some(cwd) = files.iter().take(3).find_map(|f| first_cwd(&f.1, 60)) {
            add(cwd, "claude", files.len() as i64, files[0].0);
        }
    }
    // Codex：~/.codex/sessions/年/月/日/rollout-*.jsonl 第一行 session_meta 的 cwd（.zst 压缩的先不读）
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl")) {
                out.push(p);
            }
        }
    }
    let mut cx = vec![];
    walk(roots.1, &mut cx);
    for f in cx {
        if let Some(cwd) = first_cwd(&f, 1) {
            add(cwd, "codex", 1, mtime(&f));
        }
    }
    let known: Vec<String> = known.iter().map(|d| key(d)).collect();
    let mut v: Vec<(String, Vec<&str>, i64, i64)> = m.into_iter().filter(|(k, e)| !known.contains(k) && !junk(&e.0)).map(|(_, e)| e).collect();
    v.sort_by_key(|e| -e.3);
    v.into_iter().map(|(dir, agents, n, last)| json!({ "dir": dir, "agents": agents, "sessions": n, "last": last })).collect()
}

pub fn roots() -> (PathBuf, PathBuf) {
    let codex = std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex"));
    (home().join(".claude").join("projects"), codex.join("sessions"))
}

/// 项目列表（一张表）：项目 · 客户群 · 目录与 AI · 现在 · 状态；最近的 AI 会话；没加进来的目录
pub fn list(db: &Connection) -> Result<Value, String> {
    let ie = |e: rusqlite::Error| e.to_string();
    let names: HashMap<String, String> = store::rows(db, "SELECT chat_id, name FROM work_convos", []).map_err(ie)?.into_iter().map(|r| (r["chat_id"].as_str().unwrap_or("").to_string(), r["name"].as_str().unwrap_or("").to_string())).collect();
    let conns = store::rows(db, "SELECT id, name, dir, agents, mode, project_id FROM agent_projects ORDER BY created", []).map_err(ie)?;
    let sess = store::rows(
        db,
        "SELECT s.id, s.project, s.agent, s.title, s.st, s.updated, s.item_id, p.project_id, (SELECT COUNT(*) FROM agent_asks a WHERE a.session=s.id AND a.result IS NULL) asks \
         FROM agent_sessions s LEFT JOIN agent_projects p ON p.id=s.project ORDER BY s.updated DESC LIMIT 200",
        [],
    )
    .map_err(ie)?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let projects: Vec<Value> = crate::work::projects(db)
        .map_err(ie)?
        .into_iter()
        .map(|mut p| {
            let id = p["id"].as_i64().unwrap_or(0);
            let groups: Vec<String> = p["convos"].as_array().into_iter().flatten().filter_map(|c| c["chat_id"].as_str()).map(|c| names.get(c).cloned().unwrap_or_else(|| c.to_string())).collect();
            let dirs: Vec<Value> = conns
                .iter()
                .filter(|c| c["project_id"].as_i64() == Some(id))
                .map(|c| {
                    let agents: Vec<String> = serde_json::from_str::<Vec<String>>(c["agents"].as_str().unwrap_or("[]")).unwrap_or_default().iter().map(|a| crate::agent::label(a)).collect();
                    json!({ "id": c["id"], "dir": c["dir"], "agents": agents, "mode": c["mode"] })
                })
                .collect();
            let mine: Vec<&store::Obj> = sess.iter().filter(|s| s["project_id"].as_i64() == Some(id)).collect();
            let live: Vec<&&store::Obj> = mine.iter().filter(|s| matches!(s["st"].as_str(), Some("running" | "waiting"))).collect();
            let wait = mine.iter().filter(|s| s["asks"].as_i64().unwrap_or(0) > 0).count();
            let (due, overdue) = db.query_row(
                "SELECT COUNT(CASE WHEN due=?2 THEN 1 END), COUNT(CASE WHEN due<?2 THEN 1 END)
                 FROM work_items WHERE project_id=?1 AND dismissed=0 AND due<>'' AND due<=?2 AND status IN ('raised','doing','open')",
                rusqlite::params![id, today], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            ).map_err(ie)?;
            p["groups"] = json!(groups);
            p["dirs"] = json!(dirs);
            p["sessions"] = json!({ "n": mine.len(), "live": live.len(), "wait": wait, "last": live.first().or(mine.first().map(|s| s).as_ref()).map(|s| s["title"].clone()) });
            p["due_today"] = json!(due);
            p["overdue"] = json!(overdue);
            // 项目页的卡片写出受阻、在做的是哪条
            let titles = |w: &str| store::rows(db, &format!("SELECT title FROM work_items WHERE project_id=?1 AND dismissed=0 AND {w} ORDER BY updated DESC LIMIT 2"), [id]).unwrap_or_default().iter().map(|r| r["title"].clone()).collect::<Vec<_>>();
            p["blocks"] = json!(titles("kind='block' AND status='open'"));
            p["now"] = json!(titles("kind='need' AND status='doing'"));
            let ks = crate::work::CONTENT.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(",");
            p["pieces"] = json!(db.query_row(&format!("SELECT COUNT(*) FROM work_outputs WHERE project_id=?1 AND kind IN ({ks})"), [id], |r| r.get::<_, i64>(0)).unwrap_or(0));
            p["recent"] = json!(mine.iter().take(8).map(|s| { let mut v = Value::Object((*s).clone()); v["agent_name"] = json!(crate::agent::label(s["agent"].as_str().unwrap_or(""))); v }).collect::<Vec<_>>());
            Ok(p)
        })
        .collect::<Result<_, String>>()?;
    let pname: HashMap<i64, String> = projects.iter().map(|p| (p["id"].as_i64().unwrap_or(0), p["name"].as_str().unwrap_or("").to_string())).collect();
    let recent: Vec<Value> = sess
        .iter()
        .take(8)
        .map(|s| {
            let mut v = Value::Object(s.clone());
            v["agent_name"] = json!(crate::agent::label(s["agent"].as_str().unwrap_or("")));
            v["project_name"] = json!(s["project_id"].as_i64().and_then(|p| pname.get(&p).cloned()).unwrap_or_default());
            v
        })
        .collect();
    Ok(json!({ "projects": projects, "sessions": recent }))
}

/// 一个项目的会话（项目看板的会话列）：会话清单只给最近 50 个、项目列表每个只给 8 个，忙的项目会漏。once：人只说过一句
pub fn sessions_of(db: &Connection, project: i64) -> rusqlite::Result<Value> {
    let ns = crate::bot_memory::namespace(db).unwrap_or_default();
    Ok(json!(store::rows(
        db,
        "SELECT s.id, s.project, s.agent, s.title, s.st, s.updated, (SELECT COUNT(*) FROM agent_asks a WHERE a.session=s.id AND a.result IS NULL) asks, \
         (SELECT COUNT(*) FROM (SELECT 1 FROM agent_events e WHERE e.session=s.id AND e.kind='me' LIMIT 2))=1 once \
         FROM agent_sessions s JOIN agent_projects p ON p.id=s.project WHERE p.project_id=?1 \
         AND (s.agent!='pi' OR EXISTS(SELECT 1 FROM agent_pi_sessions o WHERE o.session=s.id AND o.namespace=?2)) ORDER BY s.updated DESC LIMIT 60",
        rusqlite::params![project, ns],
    )?))
}

/// 一个会话的用量：Claude 读本机会话记录的 usage（输入 + 写缓存 + 输出，不含缓存读）；别家暂时算不出，0。读文件，别在库锁里调
pub fn session_tokens(agent: &str, native: &str) -> u64 {
    if native.is_empty() || agent != "claude" {
        return 0;
    }
    let dir = home().join(".claude").join("projects");
    let Some(f) = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path().join(format!("{native}.jsonl"))).find(|p| p.exists()) else { return 0 };
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("\"usage\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| ["input_tokens", "cache_creation_input_tokens", "output_tokens"].iter().map(|k| v["message"]["usage"][*k].as_u64().unwrap_or(0)).sum::<u64>())
        .sum()
}

/// 一张卡片交给 AI 的情况：先在库锁里取会话，用时、用量、提交在锁外算
pub struct ItemAi {
    sessions: Vec<store::Obj>,
    stamps: HashMap<String, Vec<i64>>,
    deploy: Option<i64>,
}

pub fn item_ai_rows(db: &Connection, item: i64) -> ItemAi {
    let sessions = store::rows(
        db,
        "SELECT s.id, s.title, s.agent, s.st, s.native, s.created, s.updated, p.dir, (SELECT COUNT(*) FROM agent_asks a WHERE a.session=s.id AND a.result IS NULL) asks \
         FROM agent_sessions s LEFT JOIN agent_projects p ON p.id=s.project WHERE s.item_id=?1 ORDER BY s.created",
        [item],
    )
    .unwrap_or_default();
    let stamps = sessions
        .iter()
        .filter_map(|s| s["id"].as_str())
        .map(|id| (id.to_string(), db.prepare("SELECT at FROM agent_events WHERE session=?1 ORDER BY id").and_then(|mut st| st.query_map([id], |r| r.get(0))?.collect()).unwrap_or_default()))
        .collect();
    let deploy = db.query_row("SELECT MAX(msg_ts) FROM work_events WHERE item_id=?1 AND by='human' AND to_status='delivered'", [item], |r| r.get(0)).ok().flatten();
    ItemAi { sessions, stamps, deploy }
}

/// 用时：会话事件相邻隔不到 5 分钟算 AI 在跑（只算 AI 在跑的时间，开着没人理的不算）；用量：Claude 读本机会话记录的 usage（输入 + 写缓存 + 输出，不含缓存读），Codex 取最后的累计数；
/// 发版：会话期间（开始到最后一次动静后 10 分钟）目录里新出现的提交
pub fn item_ai(r: ItemAi) -> Value {
    let mut secs = 0;
    for v in r.stamps.values() {
        secs += v.windows(2).map(|w| w[1] - w[0]).filter(|g| *g < 300).sum::<i64>();
    }
    let mut tokens = 0u64;
    let mut commits: Vec<Value> = vec![];
    for s in &r.sessions {
        tokens += session_tokens(s["agent"].as_str().unwrap_or(""), s["native"].as_str().unwrap_or(""));
        let Some(dir) = s["dir"].as_str().filter(|d| Path::new(d).join(".git").exists()) else { continue };
        let (a, b) = (s["created"].as_i64().unwrap_or(0), s["updated"].as_i64().unwrap_or(0) + 600);
        let mut c = std::process::Command::new("git");
        c.args(["-C", dir, "log", "--all", &format!("--since=@{a}"), &format!("--until=@{b}"), "--format=%h\t%ct\t%s"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        if let Ok(o) = c.output() {
            for l in String::from_utf8_lossy(&o.stdout).lines() {
                let p: Vec<&str> = l.splitn(3, '\t').collect();
                if p.len() == 3 && !commits.iter().any(|x| x["sha"] == p[0]) {
                    commits.push(json!({ "sha": p[0], "at": p[1].parse::<i64>().unwrap_or(0), "msg": p[2] }));
                }
            }
        }
    }
    commits.sort_by_key(|c| c["at"].as_i64());
    let sessions: Vec<Value> = r.sessions.iter().map(|s| json!({ "id": s["id"], "title": s["title"], "agent": crate::agent::label(s["agent"].as_str().unwrap_or("")), "st": s["st"], "asks": s["asks"], "updated": s["updated"] })).collect();
    json!({ "sessions": sessions, "secs": secs, "tokens": tokens, "commits": commits, "deploy": r.deploy })
}

/// 上线后「发给客户」：按卡片原话和 AI 做了什么起草一句发到群里的话（只复制，不替你发）
pub async fn draft(app: &crate::store::Shared, item: i64) -> Result<String, String> {
    let (cfg, ctx) = {
        let db = app.db();
        let (title, asker): (String, String) = db.query_row("SELECT title, asker FROM work_items WHERE id=?1", [item], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| "该事项已删除".to_string())?;
        let quotes: Vec<String> = db
            .prepare("SELECT quote FROM work_events WHERE item_id=?1 AND quote<>'' AND COALESCE(kind,'') NOT IN ('ai_start') ORDER BY msg_ts")
            .and_then(|mut s| s.query_map([item], |r| r.get(0))?.collect())
            .unwrap_or_default();
        (crate::llm::bot_cfg(&db)?, format!("需求：{title}\n提出人：{asker}\n经过（群里原话、AI 交回的话，按时间）：\n{}", quotes.iter().map(|q| format!("- {}", crate::insights::cut(q, 300))).collect::<Vec<_>>().join("\n")))
    };
    let sys = "你替开发者写一句发到客户群里的话，告诉客户这条需求做好了。口语、像本人说话，不超过 60 字；只说做了的，不承诺没做的；不写「您好」「敬请」这类客套；只输出这句话。";
    let t = crate::llm::chat(&cfg, &cfg.model, sys, &ctx).await?;
    Ok(t.trim().trim_matches(['"', '「', '」']).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 发现：Claude 读最新会话文件里的 cwd，Codex 读第一行；同一目录两家合并；已加进来的、临时目录、不存在的目录不列（TC-PJ-01）
    #[test]
    fn discover_merges_and_skips() {
        let t = std::env::temp_dir().join(format!("nuttle-disc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (cl, cx) = (t.join("claude"), t.join("codex/2026/11/13"));
        let real = home();   // 家目录本身也算「不是项目」，换个真实存在的目录：仓库根
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_string_lossy().to_string();
        let gone = repo.clone() + "-not-here";
        std::fs::create_dir_all(cl.join("a")).unwrap();
        std::fs::create_dir_all(cl.join("b")).unwrap();
        std::fs::create_dir_all(cl.join("c")).unwrap();
        std::fs::create_dir_all(&cx).unwrap();
        let line = |d: &str| format!("{{\"type\":\"user\",\"cwd\":{}}}\n", json!(d));
        std::fs::write(cl.join("a/s1.jsonl"), format!("{{\"type\":\"session-owner\"}}\n{}", line(&repo))).unwrap();
        std::fs::write(cl.join("a/s2.jsonl"), line(&repo)).unwrap();
        std::fs::write(cl.join("b/s.jsonl"), line(&gone)).unwrap();
        std::fs::write(cl.join("c/s.jsonl"), line(&real.to_string_lossy())).unwrap();
        std::fs::write(cx.join("rollout-x.jsonl"), format!("{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":{}}}}}\n", json!(repo))).unwrap();
        let v = discover(&[], (&cl, &t.join("codex")));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0]["sessions"], 3);
        assert_eq!(v[0]["agents"], json!(["claude", "codex"]));
        assert!(discover(&[repo.to_uppercase() + "\\"], (&cl, &t.join("codex"))).is_empty() || !cfg!(windows), "已加进来的不列（Windows 不分大小写）");
        let _ = std::fs::remove_dir_all(&t);
    }
}
