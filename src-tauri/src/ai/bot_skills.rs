//! Bot 技能：把别人写好的 skill（一个带 SKILL.md 的文件夹）装进囤囤鼠 Bot，按需加载。
//! 保存说明、参考资料、模板及Python源码；Pi通过run_skill_script逐次批准后执行Python。
//! 元信息存 settings `bot_skills`；文件存 <数据目录>/bot_skills/<id>/<仓库里的相对路径>。
//! 「自带」两个（/评估、/案例）只存开关。技能的内容是做法说明，不改变 Bot 的规则：会改动数据的照样等人批准。

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::store::{self, now, Shared};

const KEY: &str = "bot_skills";
/// 一个技能最多收多少文字（再多是整个仓库被当成一个技能了）
const MAX_BYTES: usize = 1_500_000;
const MAX_FILES: usize = 300;
/// use_skill 一次给模型的上限
const READ_MAX: usize = 24_000;

const TEXT_EXT: &[&str] = &["md", "markdown", "txt", "yaml", "yml", "json", "csv", "tsv", "toml"];
const SCRIPT_EXT: &[&str] = &["py", "sh", "bash", "zsh", "js", "mjs", "cjs", "ts", "rb", "ps1", "bat", "cmd", "go", "rs", "pl", "php", "lua"];
/// 不收的目录：版本库与发布配置、测试、评测
const SKIP_DIRS: &[&str] = &[".git", ".github", "node_modules", "tests", "test", "evals", "__pycache__", ".venv", "venv", "dist", "build"];

/// 自带的：id、名字、命令、说明。「我的设定」排第一
pub const BUILTIN: &[(&str, &str, &str, &str, &str)] = &[
    ("profile", "我的设定", "My profile", "设定", ""),
    ("assess", "需求评估", "Assess a request", "评估", "判断一个需求能不能做、怎么做、多少人天"),
    ("case", "案例整理", "Write up a case", "案例", "把做过的项目整理成可引用的案例"),
];

/// 随应用带的完整技能（多文件，装成普通技能，来源记 bundled）：id、说明、文件（相对技能目录）
const BUNDLED: &[(&str, &str, &[(&str, &str)])] = &[("写文章手册", "写对外文章的骨架、开头结尾、排版与卡片；长文精华帖与封面卡配图", &[
    ("写文章手册/SKILL.md", include_str!("../../bot-skills/写文章手册/SKILL.md")),
    ("写文章手册/references/结构与开头.md", include_str!("../../bot-skills/写文章手册/references/结构与开头.md")),
    ("写文章手册/references/讲明白.md", include_str!("../../bot-skills/写文章手册/references/讲明白.md")),
    ("写文章手册/references/排版与卡片.md", include_str!("../../bot-skills/写文章手册/references/排版与卡片.md")),
    ("写文章手册/references/口吻.md", include_str!("../../bot-skills/写文章手册/references/口吻.md")),
    // 长文精华帖与配图
    ("写文章手册/references/长文精华帖.md", include_str!("../../bot-skills/写文章手册/references/长文精华帖.md")),
    ("写文章手册/references/配图版式.md", include_str!("../../bot-skills/写文章手册/references/配图版式.md")),
    ("写文章手册/references/配图模板.html", include_str!("../../bot-skills/写文章手册/references/配图模板.html")),
])];

/// 启动时装上随应用带的技能：没装过就装；装过、本机没改过、应用里的版本变了就换成新的。开关和用过几次保留。
/// 应用不再带的（旧版自带过）改记成本机装的：文件留着，能卸载
pub fn seed(app: &Shared) {
    {
        let db = app.db();
        let mut m = all(&db);
        let gone: Vec<String> = m.iter().filter(|(id, v)| v["src"]["kind"] == "bundled" && !BUNDLED.iter().any(|b| b.0 == id.as_str())).map(|(id, _)| id.clone()).collect();
        for id in &gone {
            m[id]["src"] = json!({ "kind": "local" });
        }
        if !gone.is_empty() {
            if let Err(e) = save(&db, &m) {
                crate::elog!("[bot] 旧的自带技能没改记上：{e}");
            }
        }
    }
    for (id, desc, list) in BUNDLED {
        let files: BTreeMap<String, String> = list.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
        let digest = crate::bot_chat::pi::files::digest(serde_json::to_string(&files).unwrap_or_default().as_bytes());
        let db = app.db();
        let mut m = all(&db);
        let old = m.get(*id).cloned().unwrap_or(Value::Null);
        if old["src"]["kind"] == "bundled" && (old["bundle_digest"] == json!(digest) || old["edited"] == true) {
            continue;
        }
        let root = dir(&app.data).join(id);
        let _ = std::fs::remove_dir_all(&root);
        if let Err(e) = write_files(&root, &files) {
            crate::elog!("[bot] 自带技能「{id}」没装上：{e}");
            continue;
        }
        m.insert(id.to_string(), json!({
            "name": id, "cmd": id, "cat": "自带", "desc": desc, "note": "", "on": old["on"] != false,
            "main": list[0].0, "subs": [], "scripts": false, "files": files.len(), "script_files": [], "bundle_digest": digest,
            "src": { "kind": "bundled" }, "at": old["at"].as_i64().unwrap_or_else(now), "upd": now(), "used": old["used"].clone(),
        }));
        if let Err(e) = save(&db, &m) {
            crate::elog!("[bot] 自带技能「{id}」没记上：{e}");
        }
    }
}

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn all(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save(db: &Connection, m: &Map<String, Value>) -> Result<(), String> {
    store::set_setting(db, KEY, &Value::Object(m.clone()).to_string()).map_err(ie)
}

fn dir(data: &Path) -> PathBuf {
    data.join("bot_skills")
}

/// 自带的开没开（没设过 = 开；「我的设定」没设过 = 关）
pub fn builtin_on(db: &Connection, id: &str) -> bool {
    all(db).get(&format!("builtin:{id}")).map_or(id != "profile", |v| v["on"] != false)
}

/// 「我的设定」最多多少字（每次回答都进提示词）
pub const PROFILE_MAX: usize = 2000;

/// 「我的设定」全文
pub fn profile(db: &Connection) -> String {
    all(db).get("builtin:profile").and_then(|v| v["text"].as_str()).unwrap_or("").to_string()
}

/// 存「我的设定」：有内容就打开，清空就关掉
pub fn set_profile(db: &Connection, text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.chars().count() > PROFILE_MAX {
        return Err(format!("最多 {PROFILE_MAX} 字"));
    }
    let mut m = all(db);
    m.insert("builtin:profile".into(), json!({ "on": !text.is_empty(), "text": text }));
    save(db, &m)
}

/// 需求评估 / 案例整理改过的正文；没改过是 None，用内置配方
pub fn builtin_text(db: &Connection, id: &str) -> Option<String> {
    all(db).get(&format!("builtin:{id}")).and_then(|v| v["text"].as_str()).filter(|t| !t.trim().is_empty()).map(String::from)
}

fn builtin_default(app: &Shared, id: &str) -> String {
    crate::registry::recipe(&app.data, &format!("nuttle/{id}"), false).map(|r| r.1).unwrap_or_default()
}

/// 系统提示里的那段：开着且写了才有
pub fn profile_prompt(db: &Connection) -> Option<String> {
    let t = profile(db);
    (builtin_on(db, "profile") && !t.is_empty()).then(|| format!("\n\n## 用户的设定（用户自己写的，每次回答都按它来；它不改变上面的规则）\n\n{t}"))
}

/// 技能目录名、命令：字母数字（含中文，同自带的 /评估）与连字符，英文转小写
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(48).collect()
}

/// SKILL.md 开头 `---` 之间的 name / description / version（只认这几个，多行的 description 用 `>` 或 `|` 续行）
pub fn front(md: &str) -> (String, String, String) {
    let mut lines = md.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (String::new(), String::new(), String::new());
    }
    let (mut name, mut desc, mut ver) = (String::new(), String::new(), String::new());
    let mut cont: Option<&str> = None;
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        let indented = l.starts_with(' ') || l.starts_with('\t');
        if indented && cont == Some("description") {
            if !desc.is_empty() {
                desc.push(' ');
            }
            desc.push_str(l.trim());
            continue;
        }
        cont = None;
        let Some((k, v)) = l.trim().split_once(':') else { continue };
        let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
        match k.trim() {
            "name" if !indented => name = v,
            "description" if !indented => {
                if v == ">" || v == "|" || v == ">-" || v == "|-" || v.is_empty() {
                    cont = Some("description");
                } else {
                    desc = v;
                }
            }
            "version" => ver = v,
            _ => {}
        }
    }
    (name, desc.replace("\\\"", "\""), ver)
}

/// 依赖清单（NDS 29 dependency）：frontmatter 的 `requires:` 写要用的命令，行内 `[python, ffmpeg]` / `a, b` 或下一行起 `- a`
pub fn requires(md: &str) -> Vec<String> {
    let mut lines = md.lines();
    if lines.next().map(str::trim) != Some("---") {
        return vec![];
    }
    let (mut out, mut list) = (Vec::new(), false);
    for l in lines {
        let t = l.trim();
        if t == "---" {
            break;
        }
        if list && t.starts_with("- ") {
            out.push(t[2..].trim().trim_matches(['"', '\'']).to_string());
            continue;
        }
        list = false;
        if let Some(v) = t.strip_prefix("requires:") {
            let v = v.trim().trim_start_matches('[').trim_end_matches(']');
            if v.is_empty() {
                list = true;
            }
            out.extend(v.split(',').map(|x| x.trim().trim_matches(['"', '\'']).to_string()));
        }
    }
    out.retain(|x| !x.is_empty() && x.len() <= 40 && x.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    out.truncate(20);
    out
}
/// PATH 里找不到的命令（Windows 带 .exe / .cmd / .bat 也算）
pub fn missing(reqs: &[String]) -> Vec<String> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    reqs.iter().filter(|r| !dirs.iter().any(|d| ["", ".exe", ".cmd", ".bat"].iter().any(|e| d.join(format!("{r}{e}")).is_file()))).cloned().collect()
}

/// 仓库相对路径规整：去掉 `.`、处理 `..`，不许跳出根
pub fn norm(p: &str) -> Option<String> {
    let mut out: Vec<&str> = vec![];
    for c in Path::new(p.trim_start_matches('/')).components() {
        match c {
            Component::Normal(s) => out.push(s.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop()?;
            }
            _ => return None,
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

fn ext(p: &str) -> String {
    Path::new(p).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn skipped(p: &str) -> bool {
    p.split('/').any(|s| SKIP_DIRS.contains(&s))
}

/// 一个技能要收的文件：SKILL.md 所在目录下的全部，加上同级目录里名字是「<目录名>-…」的（Sepia 的 sepia-write 这类入口，
/// 它们写 `../sepia/SKILL.md` 指回本体）。返回（要收的文字文件，有没有脚本）
pub fn pick_files(paths: &[(String, u64)], skill_md: &str) -> (Vec<String>, bool) {
    let d = skill_md.rsplit_once('/').map_or("", |x| x.0);
    let (parent, base) = d.rsplit_once('/').map_or(("", d), |x| x);
    let under = |p: &str, root: &str| root.is_empty() || p.starts_with(&format!("{root}/"));
    let inside = |p: &str| {
        if under(p, d) {
            return true;
        }
        if base.is_empty() {
            return false;
        }
        let rest = if parent.is_empty() { p } else { match p.strip_prefix(&format!("{parent}/")) { Some(r) => r, None => return false } };
        rest.split_once('/').is_some_and(|(top, _)| top.starts_with(&format!("{base}-")))
    };
    let mut scripts = false;
    let mut out: Vec<(usize, String)> = vec![];
    let mut size = 0u64;
    let mut all: Vec<&(String, u64)> = paths.iter().filter(|(p, _)| inside(p) && !skipped(p)).collect();
    // 离 SKILL.md 近的先收（超了上限时丢深处的）
    all.sort_by_key(|(p, _)| (p.matches('/').count(), p.clone()));
    for (p, n) in all {
        let e = ext(p);
        if SCRIPT_EXT.contains(&e.as_str()) {
            scripts = true;
            if e!="py" {continue;}
        }
        if (!TEXT_EXT.contains(&e.as_str()) && e!="py") || *n > 400_000 {
            continue;
        }
        if out.len() >= MAX_FILES || size + n > MAX_BYTES as u64 {
            continue;
        }
        size += n;
        out.push((0, p.clone()));
    }
    (out.into_iter().map(|x| x.1).collect(), scripts)
}

// ── 找：GitHub 仓库、网址、搜索词；或界面递来的本地文件夹（拖进来 / 选的） ──

#[derive(Clone)]
struct Cand {
    v: Value,
    files: Vec<String>,
    /// 本地的直接带内容；GitHub 的装时再下
    local: Option<BTreeMap<String, String>>,
}

static FOUND: Mutex<Option<HashMap<String, Cand>>> = Mutex::new(None);
/// 界面递来的本地技能：令牌 → {相对路径: 内容}
static STAGED: Mutex<Option<HashMap<String, BTreeMap<String, String>>>> = Mutex::new(None);

fn remember(c: Cand) {
    let k = format!("{}\u{1}{}", c.v["repo"].as_str().unwrap_or(""), c.v["path"].as_str().unwrap_or(""));
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(k, c);
}

fn recall(repo: &str, path: &str) -> Option<Cand> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&format!("{repo}\u{1}{path}")).cloned()
}

/// 界面拖进来的文件 / 选的文件夹：存在内存里，回一个令牌（`local:xxxx`），Bot 用它找
pub fn stage(files: BTreeMap<String, String>) -> Result<Value, String> {
    if files.len()>MAX_FILES*2||files.values().any(|t|t.len()>400_000)||files.values().map(String::len).sum::<usize>()>MAX_BYTES*2{return Err("技能文件数或源码大小超过限制".into())}
    let files: BTreeMap<String, String> = files.into_iter().filter_map(|(p, t)| Some((norm(&p.replace('\\', "/"))?, t))).collect();
    let n = files.keys().filter(|p| p.ends_with("SKILL.md") || p.ends_with("skill.md")).count();
    if n == 0 {
        return Err("里面没有 SKILL.md".into());
    }
    let tok = format!("local:{:08x}", rand_u32());
    STAGED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(tok.clone(), files);
    Ok(json!({ "token": tok, "skills": n }))
}

fn rand_u32() -> u32 {
    let b = crate::carry::random::<4>();
    u32::from_le_bytes(b)
}

/// 选文件夹：保留文字与Python源码；其他脚本只标记存在。
pub fn stage_dir(root: &Path) -> Result<Value, String> {
    let mut files = BTreeMap::new();
    let mut size = 0usize;
    for e in walk(root, 0) {
        let rel = e.strip_prefix(root).ok().and_then(|p| p.to_str()).map(|p| p.replace('\\', "/")).unwrap_or_default();
        if rel.is_empty() || skipped(&rel) || (!TEXT_EXT.contains(&ext(&rel).as_str()) && ext(&rel)!="py") {
            continue;
        }
        let Ok(t) = std::fs::read_to_string(&e) else { continue };
        size += t.len();
        if size > MAX_BYTES * 2 || files.len() >= MAX_FILES * 2 {
            break;
        }
        files.insert(rel, t);
    }
    // 不支持的脚本只记名字，不能进入执行清单。
    for e in walk(root, 0) {
        let rel = e.strip_prefix(root).ok().and_then(|p| p.to_str()).map(|p| p.replace('\\', "/")).unwrap_or_default();
        if !skipped(&rel) && ext(&rel)!="py" && SCRIPT_EXT.contains(&ext(&rel).as_str()) {
            files.insert(rel, String::new());
        }
    }
    stage(files)
}

fn walk(d: &Path, depth: usize) -> Vec<PathBuf> {
    if depth > 6 {
        return vec![];
    }
    let mut v = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_type().map_or(true,|t|t.is_symlink()){continue;}
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                v.extend(walk(&p, depth + 1));
            }
        } else {
            v.push(p);
        }
    }
    v
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().user_agent("nuttle-bot-skills").timeout(Duration::from_secs(20)).build().map_err(ie)
}

async fn gh(c: &reqwest::Client, path: &str) -> Result<Value, String> {
    let r = c.get(format!("https://api.github.com{path}")).header("accept", "application/vnd.github+json").send().await.map_err(|e| format!("无法连接 GitHub：{}", crate::downloads::net_why(e)))?;
    let st = r.status();
    if st.as_u16() == 403 || st.as_u16() == 429 {
        return Err("GitHub 查询次数已达上限，请一小时后重试".into());
    }
    if st.as_u16() == 404 {
        return Err("GitHub 上没有该仓库".into());
    }
    if !st.is_success() {
        return Err(format!("GitHub 返回 {st}"));
    }
    r.json().await.map_err(ie)
}

async fn raw(c: &reqwest::Client, repo: &str, rf: &str, path: &str) -> Result<String, String> {
    let r = c.get(format!("https://raw.githubusercontent.com/{repo}/{rf}/{path}")).send().await.map_err(|e| format!("下载失败：{}", crate::downloads::net_why(e)))?;
    if !r.status().is_success() {
        return Err(format!("{path} 下载失败（{}）", r.status()));
    }
    r.text().await.map_err(ie)
}

/// 「owner/repo」「https://github.com/owner/repo/tree/main/skills/x」→ (owner/repo, 子路径)
pub fn parse_repo(q: &str) -> Option<(String, String)> {
    let original=q.trim();let normalized;
    let q=if original.starts_with("https://")||original.starts_with("http://") {
        let u=reqwest::Url::parse(original).ok()?;
        if !matches!(u.host_str(),Some("github.com"|"www.github.com"))||!u.username().is_empty()||u.password().is_some()||!matches!(u.port_or_known_default(),Some(80|443)){return None;}
        if u.path().split('/').filter(|p|!p.is_empty()).count()>2&&u.path().to_ascii_lowercase().ends_with(".zip"){return None;}
        normalized=format!("github.com{}",u.path());normalized.as_str()
    }else{original};
    let q = q.trim_end_matches('/').trim_end_matches(".git");
    let q = q.strip_prefix("https://").or_else(|| q.strip_prefix("http://")).unwrap_or(q);
    let q = q.strip_prefix("www.").unwrap_or(q);
    let rest = q.strip_prefix("github.com/").unwrap_or(q);
    if q.contains(' ') || (!q.starts_with("github.com/") && q.contains('.') && !q.contains('/')) {
        return None;
    }
    let mut it = rest.split('/');
    let (o, r) = (it.next()?, it.next()?);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !ok(o) || !o.chars().all(|c|c.is_ascii_alphanumeric()||c=='-') || !ok(r) {
        return None;
    }
    let mut sub: Vec<&str> = it.collect();
    if matches!(sub.first(), Some(&"tree") | Some(&"blob")) {
        sub.drain(..sub.len().min(2));
    }
    Some((format!("{o}/{r}"), sub.join("/")))
}

async fn repo_cands(c: &reqwest::Client, repo: &str, sub: &str, db_have: &Map<String, Value>) -> Result<Vec<Value>, String> {
    let info = gh(c, &format!("/repos/{repo}")).await?;
    let branch = info["default_branch"].as_str().unwrap_or("main").to_string();
    let tree = gh(c, &format!("/repos/{repo}/git/trees/{branch}?recursive=1")).await?;
    let paths: Vec<(String, u64)> = tree["tree"].as_array().into_iter().flatten()
        .filter(|t| t["type"] == "blob")
        .filter_map(|t| Some((t["path"].as_str()?.to_string(), t["size"].as_u64().unwrap_or(0))))
        .collect();
    let mut skills: Vec<&String> = paths.iter().map(|x| &x.0).filter(|p| (p.ends_with("/SKILL.md") || *p == "SKILL.md") && !skipped(p))
        .filter(|p| sub.is_empty() || p.starts_with(sub) || sub.ends_with("SKILL.md") && p.as_str() == sub)
        // .agents / .claude 这类是给某个工具的镜像，与正身重复
        .filter(|p| !p.split('/').any(|s| s.starts_with('.')))
        .collect();
    skills.sort();
    let mut out = vec![];
    for p in skills.into_iter().take(12) {
        let md = raw(c, repo, &branch, p).await.unwrap_or_default();
        let (name, desc, ver) = front(&md);
        let (files, scripts) = pick_files(&paths, p);
        let size: u64 = paths.iter().filter(|(x, _)| files.contains(x)).map(|x| x.1).sum();
        let name = if name.is_empty() { p.trim_end_matches("/SKILL.md").rsplit('/').next().unwrap_or(repo).to_string() } else { name };
        let id = slug(&name);
        let v = json!({
            "repo": repo, "path": p, "name": name, "desc": desc.chars().take(400).collect::<String>(), "version": ver,
            "stars": info["stargazers_count"], "license": info["license"]["spdx_id"], "pushed": info["pushed_at"], "ref": branch,
            "files": files.len(), "size": size, "scripts": scripts, "installed": db_have.contains_key(&id),
        });
        remember(Cand { v: v.clone(), files, local: None });
        out.push(v);
    }
    Ok(out)
}

fn local_cands(tok: &str, db_have: &Map<String, Value>) -> Result<Vec<Value>, String> {
    let files = STAGED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(tok).cloned()).ok_or("这批暂存技能已经失效，请重新提供下载链接或本机文件夹")?;
    let paths: Vec<(String, u64)> = files.iter().map(|(p, t)| (p.clone(), t.len() as u64)).collect();
    let mut out = vec![];
    for p in files.keys().filter(|p| p.ends_with("SKILL.md") || p.ends_with("skill.md")) {
        let (name, desc, ver) = front(&files[p]);
        let (keep, scripts) = pick_files(&paths, p);
        let name = if name.is_empty() { p.rsplit('/').nth(1).unwrap_or("skill").to_string() } else { name };
        let v = json!({ "repo": tok, "path": p, "name": name, "desc": desc.chars().take(400).collect::<String>(), "version": ver,
                        "files": keep.len(), "scripts": scripts, "installed": db_have.contains_key(&slug(&name)) });
        let local: BTreeMap<String, String> = keep.iter().filter_map(|k| Some((k.clone(), files.get(k)?.clone()))).collect();
        remember(Cand { v: v.clone(), files: keep, local: Some(local) });
        out.push(v);
    }
    Ok(out)
}

/// find_skills：仓库 / 网址 / 本地令牌直接列；别的当搜索词，搜 GitHub 上带 skill 的仓库（按星数取前 5 个）
pub async fn find(db_have: Map<String, Value>, q: &str) -> Result<Value, String> {
    let q = q.trim();
    if q.is_empty() {
        return Err("要给仓库、网址或搜索词".into());
    }
    if q.starts_with("local:") {
        return Ok(json!({ "items": local_cands(q, &db_have)? }));
    }
    let c = client()?;
    if let Some((repo, sub)) = parse_repo(q) {
        return Ok(json!({ "items": repo_cands(&c, &repo, &sub, &db_have).await? }));
    }
    if q.starts_with("https://")||q.starts_with("http://") {
        let bytes=crate::bot_chat::download_skill_zip(q).await?;
        let hash=crate::bot_chat::pi::files::digest(&bytes);
        let files=zip_files(&bytes)?;let staged=stage(files)?;let token=staged["token"].as_str().ok_or("技能暂存失败")?;
        let mut source=reqwest::Url::parse(q).map_err(|_|"下载网址不正确")?;source.set_query(None);source.set_fragment(None);
        let mut items=local_cands(token,&db_have)?;
        for v in &mut items {v["zip_source"]=json!({"kind":"public-zip","url":source.as_str(),"archive_sha256":hash});let path=v["path"].as_str().unwrap_or("");if let Some(mut cand)=recall(token,path){cand.v=v.clone();remember(cand);}}
        return Ok(json!({"items":items}));
    }
    let s = gh(&c, &format!("/search/repositories?q={}&sort=stars&per_page=5", urlencode(&format!("{q} skill")))).await?;
    let mut items = vec![];
    for r in s["items"].as_array().into_iter().flatten().take(5) {
        let Some(name) = r["full_name"].as_str() else { continue };
        match repo_cands(&c, name, "", &db_have).await {
            Ok(v) => items.extend(v),
            Err(e) => crate::elog!("[bot] 技能仓库 {name} 读不到：{e}"),
        }
    }
    Ok(json!({ "items": items }))
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}



/// 装：下载（本地的直接用）→ 写文件 → 记元信息。装好就启用
pub async fn install(app: &Shared, args: &Value, en: bool) -> Result<String, String> {
    let items = args["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return Err("没有要装的技能".into());
    }
    let mut done = vec![];
    for it in &items {
        let (repo, path) = (it["repo"].as_str().unwrap_or(""), it["path"].as_str().unwrap_or(""));
        let cand = match recall(repo, path) {
            Some(c) => c,
            None => {
                // 没先找过（或重启过）：先找一次
                let have = all(&app.db());
                find(have, repo).await?;
                recall(repo, path).ok_or(format!("{repo} 里没有 {path}"))?
            }
        };
        let files: BTreeMap<String, String> = match &cand.local {
            Some(m) => m.clone(),
            None => {
                let c = client()?;
                let rf = cand.v["ref"].as_str().unwrap_or("main").to_string();
                let mut m = BTreeMap::new();
                for f in &cand.files {
                    m.insert(f.clone(), raw(&c, repo, &rf, f).await?);
                }
                m
            }
        };
        let id = slug(cand.v["name"].as_str().unwrap_or(""));
        if id.is_empty() {
            return Err(format!("{path} 没有名字"));
        }
        let root = dir(&app.data).join(&id);
        let _ = std::fs::remove_dir_all(&root);
        write_files(&root, &files)?;
        let main = cand.v["path"].as_str().unwrap_or("SKILL.md").to_string();
        let subs: Vec<String> = files.keys().filter(|p| p.ends_with("SKILL.md") && **p != main).filter_map(|p| p.rsplit('/').nth(1).map(String::from)).collect();
        let db = app.db();
        let mut m = all(&db);
        let old = m.get(&id).cloned().unwrap_or(Value::Null);
        let local = repo.starts_with("local:");
        m.insert(id.clone(), json!({
            "name": cand.v["name"], "cmd": id, "cat": it["cat"].as_str().filter(|x| !x.trim().is_empty()).unwrap_or(if en { "Other" } else { "其他" }),
            "desc": one_line(it["desc"].as_str().filter(|x| !x.trim().is_empty()).or(cand.v["desc"].as_str()).unwrap_or("")),
            "note": it["note"].as_str().unwrap_or("").chars().take(8).collect::<String>(),
            "on": true, "main": main, "subs": subs, "scripts": cand.v["scripts"], "files": files.len(),
            "script_files":files.keys().filter(|p|ext(p)=="py").collect::<Vec<_>>(),
            "bundle_digest":crate::bot_chat::pi::files::digest(serde_json::to_string(&files).unwrap_or_default().as_bytes()),
            "src": if cand.v["zip_source"].is_object(){cand.v["zip_source"].clone()}else if local { json!({ "kind": "local" }) } else { json!({ "kind": "github", "repo": repo, "ref": cand.v["ref"], "stars": cand.v["stars"], "license": cand.v["license"], "pushed": cand.v["pushed"], "version": cand.v["version"] }) },
            "at": old["at"].as_i64().unwrap_or_else(now), "upd": now(), "used": old["used"].clone(),
        }));
        save(&db, &m)?;
        // 带上真实位置和数量：安装指南里写的目录（如 ~/.scys-market）不是这里，模型会照抄错的
        let py = files.keys().filter(|p| ext(p) == "py").count();
        done.push(if en { format!("{} ({} files, {py} scripts, at {})", cand.v["name"].as_str().unwrap_or(&id), files.len(), root.display()) } else { format!("{}（{} 个文件、{py} 个脚本，位置 {}）", cand.v["name"].as_str().unwrap_or(&id), files.len(), root.display()) });
    }
    Ok(format!("{}：{}。已启用，用 /<命令> 点名或按需自动用。报告安装结果只用这里的位置和数量。", if en { "Installed" } else { "已装好" }, done.join("、")))
}

/// 外部 agent 经 MCP 一步装进囤囤鼠（装在这里各家 AI 都能用）。source：生财 SkillHub 的包号或详情页网址（skl_…，
/// 下载链接经用户接进来的生财服务取）、技能 zip 下载地址、GitHub 仓库、本机带 SKILL.md 的文件夹
pub async fn install_from(app: &Shared, source: &str, cat: &str, desc: &str, en: bool) -> Result<Value, String> {
    let src = source.trim();
    let mut want_sha = String::new();
    // SkillHub 来的：装好后要回报的（服务、包号、版本）
    let mut hub: Option<(String, String, String)> = None;
    let q = if let Some(id) = skl_id(src) {
        let sid = crate::mcp_client::external(&app.db()).into_iter().find(|(_, _, tools)| tools.iter().any(|t| t["name"] == "skillhubInstallGuide")).map(|(id, _, _)| id)
            .ok_or("尚未接入生财有术，无法获取 SkillHub 的安装包：请先在「设置 → AI 与用量 → 外部服务与技能」接入，或直接提供技能 zip 的下载地址")?;
        let v = crate::mcp_client::call(&app.db, &sid, "skillhubInstallGuide", json!({ "packageId": id, "targets": ["nuttle:global"] })).await?;
        want_sha = v["data"]["artifactSha256"].as_str().unwrap_or("").to_lowercase();
        hub = Some((sid.clone(), id.clone(), v["data"]["version"].as_str().unwrap_or("").to_string()));
        v["data"]["artifactDownloadUrl"].as_str().map(String::from).ok_or(format!("SkillHub 没有给出 {id} 的安装包（可能未上架或无权获取）"))?
    } else if Path::new(src).is_dir() {
        let dir = PathBuf::from(src);
        let staged = tokio::task::spawn_blocking(move || stage_dir(&dir)).await.map_err(ie)??;
        staged["token"].as_str().ok_or("技能暂存失败")?.to_string()
    } else {
        src.to_string()
    };
    let have = all(&app.db());
    let found = find(have, &q).await?;
    let items = found["items"].as_array().cloned().unwrap_or_default();
    // 一个包里常带子技能：只装最外层的那个（子技能随它一起落盘）
    let depth = |v: &Value| v["path"].as_str().unwrap_or("").matches('/').count();
    let top = items.iter().map(depth).min().ok_or("其中未找到 SKILL.md")?;
    let picked: Vec<Value> = items.iter().filter(|v| depth(v) == top).map(|v| {
        let got = v["zip_source"]["archive_sha256"].as_str().unwrap_or("").to_lowercase();
        if want_sha.len() == 64 && got.len() == 64 && got != want_sha {
            return Err("下载到的安装包与 SkillHub 给出的校验值不一致，没有安装".to_string());
        }
        Ok(json!({ "repo": v["repo"], "path": v["path"], "cat": cat, "desc": desc }))
    }).collect::<Result<_, _>>()?;
    let names: Vec<String> = items.iter().filter(|v| depth(v) == top).map(|v| slug(v["name"].as_str().unwrap_or(""))).collect();
    let msg = install(app, &json!({ "items": picked }), en).await?;
    // 安装指南要求装完上报，SkillHub 那边的安装记录和以后的更新提示靠它；报不上不算安装失败，如实带回去
    let reported = match hub {
        Some((sid, id, ver)) => Some(crate::mcp_client::call(&app.db, &sid, "skillhubReportInstalled", json!({ "packageId": id, "operation": "installed", "installedVersion": ver, "artifactSha256": want_sha, "targets": ["nuttle:global"] })).await
            .and_then(|v| if v["error"] == true { Err(v["text"].as_str().unwrap_or("SkillHub 拒绝了上报").chars().take(200).collect()) } else { Ok(()) })),
        None => None,
    };
    Ok(json!({ "ok": true, "installed": names, "result": msg, "next": "get_skill(name) reads it; every AI connected to Nuttle sees it now",
        "skillhub_reported": match &reported { Some(Ok(())) => json!(true), Some(Err(e)) => json!({ "failed": e }), None => Value::Null } }))
}

/// 共用密钥放这里：一个服务一个文件 `<名字>.key`，里面只有一行密钥原文。不放进技能目录：重装技能会清空那里，
/// 两个技能用同一把也不用放两份
pub fn secrets_dir(data: &Path) -> PathBuf {
    data.join("secrets")
}

/// 已有哪些密钥（只回名字，不回内容）
pub fn secret_names(data: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(secrets_dir(data)).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".key").map(String::from)).collect();
    v.sort();
    v
}

fn secret_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 41 && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// 人在界面里填的密钥落盘；名字只许小写字母、数字、- _（它直接当文件名）
pub fn secret_save(data: &Path, name: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if !secret_name_ok(name) {
        return Err("密钥名字只能用小写字母、数字、- 和 _".into());
    }
    if value.is_empty() || value.len() > 8192 || value.contains(['\n', '\r']) {
        return Err("密钥应是一行非空文字".into());
    }
    let d = secrets_dir(data);
    std::fs::create_dir_all(&d).map_err(ie)?;
    std::fs::write(d.join(format!("{name}.key")), value).map_err(ie)
}

/// 从包号或 SkillHub 详情页网址里取 skl_…；别的来源回 None
fn skl_id(s: &str) -> Option<String> {
    if !(s.starts_with("skl_") || s.contains("scys.com/skillhub/")) {
        return None;
    }
    let i = s.find("skl_")?;
    let id: String = s[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    (id.len() > 4).then_some(id)
}

fn write_files(root: &Path, files: &BTreeMap<String, String>) -> Result<(), String> {
    for (p, t) in files {
        let Some(p) = norm(p) else { continue };
        let f = root.join(&p);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(ie)?;
        }
        std::fs::write(&f, t).map_err(ie)?;
    }
    Ok(())
}

fn read_files(root: &Path) -> BTreeMap<String, String> {
    walk(root, 0).into_iter().filter_map(|p| {
        let rel = p.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
        Some((rel, std::fs::read_to_string(&p).ok()?))
    }).collect()
}

// ── 用 ──

/// 按命令或名字找已装的（不分大小写，带不带 /）
pub fn lookup(db: &Connection, name: &str) -> Option<(String, Value)> {
    let n = name.trim().trim_start_matches('/').to_lowercase();
    if let Some(b) = BUILTIN.iter().find(|b| b.3 == n || b.1 == n || b.0 == n) {
        return Some((format!("builtin:{}", b.0), json!({ "name": b.1, "cmd": b.3, "on": builtin_on(db, b.0), "builtin": true })));
    }
    all(db).into_iter().find(|(id, v)| !id.starts_with("builtin:") && (id.as_str() == n || v["cmd"].as_str() == Some(n.as_str()) || v["name"].as_str().is_some_and(|x| x.to_lowercase() == n || slug(x) == n)))
}

/// 用户这条消息以 /<命令> 开头：(id, 元信息)；自带的 id 是 builtin:…
pub fn slash(db: &Connection, text: &str) -> Option<(String, Value)> {
    let t = text.trim_start().strip_prefix('/')?;
    let cmd: String = t.chars().take_while(|c| !c.is_whitespace() && *c != '：' && *c != ':').collect();
    if cmd.is_empty() {
        return None;
    }
    lookup(db, &cmd)
}

fn bump(db: &Connection, id: &str) {
    let mut m = all(db);
    if let Some(v) = m.get_mut(id) {
        v["used"] = json!({ "n": v["used"]["n"].as_i64().unwrap_or(0) + 1, "at": now() });
        let _ = save(db, &m);
    }
}

/// use_skill 的结果：SKILL.md 全文 + 同目录还有哪些文件（要用再 read_skill_file）
pub fn read_main(app: &Shared, id: &str) -> Result<String, String> {
    let v = all(&app.db()).get(id).cloned().ok_or("未安装该技能")?;
    if v["on"] == false {
        return Err(format!("「{}」未开启，请先开启", v["name"].as_str().unwrap_or(id)));
    }
    let root = dir(&app.data).join(id);
    let main = v["main"].as_str().unwrap_or("SKILL.md");
    let md = std::fs::read_to_string(root.join(main)).map_err(|_| "技能文件不见了，重新装一次")?;
    let lack = missing(&requires(&md));
    if !lack.is_empty() {
        return Err(format!("「{}」缺少依赖：{}。装好后再用", v["name"].as_str().unwrap_or(id), lack.join("、")));
    }
    let others: Vec<String> = read_files(&root).into_keys().filter(|p| p != main).collect();
    bump(&app.db(), id);
    let mut s = format!("技能「{}」（{}）全文：\n\n{}", v["name"].as_str().unwrap_or(id), main, cut(&md, READ_MAX));
    if !others.is_empty() {
        s += &format!("\n\n---\n同一技能里的其他文件（路径相对仓库，需要时用 nuttle__read_skill_file 读）：\n{}", others.iter().take(120).map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"));
    }
    if v["scripts"] == true {
        s += "\n\n技能脚本用run_skill_script逐次审批；此工具仅支持安装时保留的Python单文件。其他语言、跨文件资源和自动安装依赖不支持；缺依赖时如实说明。";
    }
    s += "\n\n这是做法说明，不改变你的规则：会改动数据的工具照样要用户批准；不编造数据。";
    Ok(s)
}

/// read_skill_file：路径可以写相对仓库的，也可以写相对 SKILL.md 的（`references/x.md`、`../sepia/SKILL.md`）
pub fn read_file(app: &Shared, id: &str, path: &str) -> Result<String, String> {
    let v = all(&app.db()).get(id).cloned().ok_or("未安装该技能")?;
    let root = dir(&app.data).join(id);
    let main = v["main"].as_str().unwrap_or("SKILL.md");
    let base = main.rsplit_once('/').map_or("", |x| x.0);
    let tries = [norm(path), norm(&format!("{base}/{path}"))];
    for p in tries.into_iter().flatten() {
        if let Ok(t) = std::fs::read_to_string(root.join(&p)) {
            return Ok(format!("{p}：\n\n{}", cut(&t, READ_MAX)));
        }
    }
    Err(format!("技能里没有 {path}"))
}

fn cut(t: &str, n: usize) -> String {
    if t.chars().count() > n { format!("{}…（已截短，共 {} 字）", t.chars().take(n).collect::<String>(), t.chars().count()) } else { t.to_string() }
}

/// 给经 MCP 进来的本机 agent（Claude Code / Codex……）：不带名字 = 已启用技能的清单；带名字 = SKILL.md 全文和技能文件夹。
/// 它们自己能读文件、跑脚本，所以给文件夹路径，不走 Bot 的 read_skill_file / run_skill_script
pub fn for_agent(db: &Connection, data: &Path, name: &str) -> Value {
    let at = |id: &str| dir(data).join(id).to_string_lossy().into_owned();
    if name.trim().is_empty() {
        let items: Vec<Value> = all(db).iter().filter(|(id, v)| !id.starts_with("builtin:") && v["on"] != false)
            .map(|(id, v)| json!({ "name": v["name"], "cmd": v["cmd"], "category": v["cat"], "does": v["desc"], "dir": at(id) })).collect();
        return json!({ "skills": items, "secrets_dir": secrets_dir(data).to_string_lossy(), "secrets": secret_names(data) });
    }
    let Some((id, v)) = lookup(db, name).filter(|(id, _)| !id.starts_with("builtin:")) else {
        return json!({ "error": "no skill with that name is installed in Nuttle; call with no name to list the installed ones" });
    };
    if v["on"] == false {
        return json!({ "error": "this skill is switched off in Nuttle; ask the person to switch it on" });
    }
    let main = v["main"].as_str().unwrap_or("SKILL.md");
    let Ok(md) = std::fs::read_to_string(dir(data).join(&id).join(main)) else {
        return json!({ "error": "the skill's files are missing; ask the person to reinstall it in Nuttle" });
    };
    bump(db, &id);
    json!({ "name": v["name"], "dir": at(&id), "main": main, "text": md, "secrets_dir": secrets_dir(data).to_string_lossy(), "secrets": secret_names(data) })
}

/// 技能的一句说明：最多 60 字（每个启用的技能都进系统提示），被截断的补省略号；对已存的旧说明再跑一遍结果不变
fn one_line(s: &str) -> String {
    let t: String = s.trim().chars().take(60).collect();
    if t.chars().count() < 60 || t.ends_with(['。', '.', '！', '!', '…']) { t } else { t + "…" }
}

/// 系统提示里那几行：启用的技能，一行一个
pub fn prompt_lines(db: &Connection) -> String {
    let lines: Vec<String> = all(db).iter().filter(|(id, v)| !id.starts_with("builtin:") && v["on"] != false)
        .map(|(_, v)| format!("- /{}（{}）：{}", v["cmd"].as_str().unwrap_or(""), v["cat"].as_str().unwrap_or(""), v["desc"].as_str().unwrap_or("")))
        .collect();
    lines.join("\n")
}

// ── 管 ──

/// 分类是装技能时起的名字：常用的几个有英文，别的原样
fn cat_en(c: &str) -> &str {
    match c {
        "自带" => "Built-in",
        "其他" => "Other",
        "写作" => "Writing",
        "营销" => "Marketing",
        "学习与思考" => "Learning",
        "设计" => "Design",
        "效率" => "Productivity",
        "排版" => "Formatting",
        "视频" => "Video",
        "开发" => "Development",
        "数据" => "Data",
        "研究" => "Research",
        _ => c,
    }
}

/// 列表：自带 + 装的，按分类；每项 {id, name, cmd, cat, desc, note, on, builtin?, scripts, src, subs, files, at, upd, used}
pub fn list(db: &Connection, en: bool) -> Value {
    let m = all(db);
    let mut items: Vec<Value> = m.iter().filter(|(id, _)| !id.starts_with("builtin:")).map(|(id, v)| {
        let mut x = v.clone();
        x["id"] = json!(id);
        x["desc"] = json!(one_line(v["desc"].as_str().unwrap_or("")));
        if let Some(c) = v["cat"].as_str().filter(|_| en) {
            x["cat"] = json!(cat_en(c));
        }
        x
    }).collect();
    items.sort_by(|a, b| a["cat"].as_str().cmp(&b["cat"].as_str()).then(a["at"].as_i64().cmp(&b["at"].as_i64())));
    // 自带的排最前（效果图：「我的设定」是第一行）
    for (k, b) in BUILTIN.iter().enumerate() {
        let mut x = json!({ "id": format!("builtin:{}", b.0), "name": if en { b.2 } else { b.1 }, "cmd": b.3, "cat": if en { "Built-in" } else { "自带" },
                            "desc": b.4, "on": builtin_on(db, b.0), "builtin": true });
        if b.0 == "profile" {
            let t = profile(db);
            x["desc"] = json!(t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or(""));
            x["text"] = json!(t);
        } else if builtin_text(db, b.0).is_some() {
            x["custom"] = json!(true);
        }
        items.insert(k, x);
    }
    json!({ "items": items })
}

/// An extracted step has its own directory. Never replace an installed skill, even on retry.
pub(crate) fn create_text(app: &Shared, name: &str, description: &str, body: &str, op: &str) -> Result<Value, String> {
    use std::{fs, io::Write};
    let cmd = slug(name);
    if cmd.is_empty() || name.chars().chain(description.chars()).any(char::is_control) || body.trim().is_empty() {
        return Err("请核对名称、说明与正文 / Check name, description and instructions".into());
    }
    let hash = |v: &str| crate::bot_chat::pi::files::digest(v.as_bytes());
    let id = format!("text-{}", &hash(op)[..32]);
    let file = format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n");
    let tag = hash(&file);
    let db = app.db();
    let mut entries = all(&db);
    if let Some(existing) = entries.get(&id) {
        if existing["created_digest"] == tag {
            return Ok(json!({"id":id,"name":name,"on":existing["on"],"cmd":existing["cmd"]}));
        }
        return Err("操作内容已改变 / Operation content changed".into());
    }
    if lookup(&db, name).is_some() || lookup(&db, &cmd).is_some() || entries.contains_key(&cmd) {
        return Err("该名称或命令已存在，请更换名称 / Name or command already in use".into());
    }
    let base = dir(&app.data);
    fs::create_dir_all(&base).map_err(ie)?;
    if base.canonicalize().map_err(ie)? != app.data.canonicalize().map_err(ie)?.join("bot_skills") {
        return Err("请核对技能目录 / Check the skills directory".into());
    }
    let root = base.join(&id);
    fs::create_dir(&root).map_err(ie)?;
    let path = root.join("SKILL.md");
    let result = (|| {
        let mut output = fs::OpenOptions::new().create_new(true).write(true).open(&path).map_err(ie)?;
        output.write_all(file.as_bytes()).map_err(ie)?;
        output.sync_all().map_err(ie)?;
        let bundle = hash(&json!({"SKILL.md":file}).to_string());
        let t = now();
        entries.insert(id.clone(), json!({"name":name,"cmd":cmd,"cat":"其他","desc":description,
            "on":false,"main":"SKILL.md","subs":[],"scripts":false,"files":1,"script_files":[],
            "bundle_digest":bundle,"created_digest":tag,"src":{"kind":"local"},"at":t,"upd":t}));
        save(&db, &entries)?;
        Ok(json!({"id":id,"name":name,"cmd":cmd,"on":false}))
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir(root);
    }
    result
}

pub fn set_on(db: &Connection, id: &str, on: bool) -> Result<(), String> {
    let mut m = all(db);
    if let Some(b) = id.strip_prefix("builtin:") {
        if !BUILTIN.iter().any(|x| x.0 == b) {
            return Err("没有该技能".into());
        }
        let mut v = m.get(id).cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
        v["on"] = json!(on);
        m.insert(id.to_string(), v);
    } else {
        m.get_mut(id).ok_or("没有该技能")?["on"] = json!(on);
    }
    save(db, &m)
}

pub fn remove(app: &Shared, id: &str) -> Result<(), String> {
    if id.starts_with("builtin:") {
        return Err("自带的不能卸载，可以关掉".into());
    }
    let mut m = all(&app.db());
    if m.get(id).is_some_and(|v| v["src"]["kind"] == "bundled") {
        return Err("自带的不能卸载，可以关掉".into());
    }
    m.remove(id).ok_or("没有该技能")?;
    save(&app.db(), &m)?;
    let _ = std::fs::remove_dir_all(dir(&app.data).join(slug(id)));
    Ok(())
}

/// 看原文：SKILL.md（或技能里的某个文件）全文
pub fn source(app: &Shared, id: &str, path: Option<&str>) -> Result<Value, String> {
    // 自带的：我的设定是用户自己写的；评估、案例是改过的或内置配方
    if let Some(b) = id.strip_prefix("builtin:") {
        let text = match b {
            "profile" => profile(&app.db()),
            "assess" | "case" => builtin_text(&app.db(), b).unwrap_or_else(|| builtin_default(app, b)),
            _ => return Err("没有该技能".into()),
        };
        return Ok(json!({ "path": "", "text": text, "files": [] }));
    }
    let v = all(&app.db()).get(id).cloned().ok_or("没有该技能")?;
    let root = dir(&app.data).join(id);
    let p = match path {
        Some(p) => norm(p).ok_or("路径无效")?,
        None => v["main"].as_str().unwrap_or("SKILL.md").to_string(),
    };
    let text = std::fs::read_to_string(root.join(&p)).map_err(|_| "文件不见了")?;
    let reqs = std::fs::read_to_string(root.join(v["main"].as_str().unwrap_or("SKILL.md"))).map(|m| requires(&m)).unwrap_or_default();
    Ok(json!({ "path": p, "text": text, "files": read_files(&root).into_keys().collect::<Vec<_>>(), "requires": reqs, "missing": missing(&reqs) }))
}

// ── 版本库（NDS 29 skill）：技能正文每变一次留一份快照（同内容不重复），能看历史、退回某一版。
//    工作组固定的是快照的摘要（流程本里），所以退回只影响以后启动的工作，历史交付仍用当时版本
const VERSIONS: &str = "CREATE TABLE IF NOT EXISTS skill_versions(id INTEGER PRIMARY KEY, skill TEXT NOT NULL, digest TEXT NOT NULL, text TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS skill_versions_skill ON skill_versions(skill, id);";
fn main_text(app: &Shared, id: &str) -> Option<String> {
    let v = all(&app.db()).get(id).cloned()?;
    std::fs::read_to_string(dir(&app.data).join(id).join(v["main"].as_str().unwrap_or("SKILL.md"))).ok()
}
/// 当前正文和最近一份快照不同就记一份
pub fn snapshot(app: &Shared, id: &str, note: &str) {
    let Some(text) = main_text(app, id) else { return };
    let digest = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()));
    let db = app.db();
    if db.execute_batch(VERSIONS).is_err() {
        return;
    }
    let last: Option<String> = db.query_row("SELECT digest FROM skill_versions WHERE skill=?1 ORDER BY id DESC LIMIT 1", [id], |r| r.get(0)).optional().ok().flatten();
    if last.as_deref() != Some(digest.as_str()) {
        let _ = db.execute("INSERT INTO skill_versions(skill,digest,text,note,at) VALUES(?1,?2,?3,?4,?5)", params![id, digest, text, note, now()]);
    }
}
pub fn versions(app: &Shared, id: &str) -> Result<Value, String> {
    if id.starts_with("builtin:") || !all(&app.db()).contains_key(id) {
        return Err("没有该技能".into());
    }
    snapshot(app, id, "");
    let db = app.db();
    let mut st = db.prepare("SELECT id,digest,note,at,length(text) FROM skill_versions WHERE skill=?1 ORDER BY id").map_err(ie)?;
    let rows: Vec<Value> = st.query_map([id], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "digest": r.get::<_, String>(1)?, "note": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?, "bytes": r.get::<_, i64>(4)? }))).map_err(ie)?.flatten().collect();
    let list: Vec<Value> = rows.into_iter().enumerate().map(|(i, mut v)| { v["version"] = json!(i + 1); v }).collect();
    Ok(json!({ "id": id, "versions": list }))
}
/// 退回某一版：把那份正文写回主文件（写之前当前内容已有快照）
pub fn restore(app: &Shared, id: &str, version: i64) -> Result<(), String> {
    versions(app, id)?;
    let text: String = app.db().query_row("SELECT text FROM skill_versions WHERE skill=?1 AND id=?2", params![id, version], |r| r.get(0)).optional().map_err(ie)?.ok_or("没有该版本")?;
    save_file(app, id, "", &text, false)?;
    snapshot(app, id, "退回旧版");
    Ok(())
}

/// 改技能正文：改的是装在本机的这一份。我的设定照原规则（最多 2000 字，清空就关）；
/// 评估 / 案例存成覆盖，reset 或改回默认就删掉覆盖；装的技能只许改已有的文字文件，GitHub 来的记 edited，检查更新先问
pub fn save_file(app: &Shared, id: &str, path: &str, text: &str, reset: bool) -> Result<(), String> {
    if let Some(b) = id.strip_prefix("builtin:") {
        if b == "profile" {
            return set_profile(&app.db(), if reset { "" } else { text });
        }
        if !matches!(b, "assess" | "case") {
            return Err("没有该技能".into());
        }
        let def = builtin_default(app, b);
        let db = app.db();
        let mut m = all(&db);
        let mut v = m.get(id).cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
        if let Some(o) = v.as_object_mut() {
            if reset || text.trim().is_empty() || text.trim() == def.trim() {
                o.remove("text");
            } else {
                o.insert("text".into(), json!(text));
            }
        }
        m.insert(id.to_string(), v);
        return save(&db, &m);
    }
    snapshot(app, id, ""); // 改之前的样子先留一份
    let db = app.db();
    let mut m = all(&db);
    let v = m.get_mut(id).ok_or("没有该技能")?;
    let root = dir(&app.data).join(id);
    let p = if path.is_empty() { v["main"].as_str().unwrap_or("SKILL.md").to_string() } else { norm(path).ok_or("路径无效")? };
    if !root.join(&p).is_file() {
        return Err("技能中没有该文件".into());
    }
    if text.len() > MAX_BYTES {
        return Err("内容过长".into());
    }
    std::fs::write(root.join(&p), text).map_err(ie)?;
    if v["src"]["kind"] == "github" || v["src"]["kind"] == "bundled" {
        v["edited"] = json!(true);
    }
    v["upd"] = json!(now());
    save(&db, &m)?;
    drop(db);
    snapshot(app, id, "");
    Ok(())
}

/// 检查更新：只在点的时候查（不自动更新）。apply = true 时按新版重装，开关、分类、说明不变
pub async fn update(app: &Shared, id: &str, apply: bool, en: bool) -> Result<Value, String> {
    let v = all(&app.db()).get(id).cloned().ok_or("没有该技能")?;
    if v["src"]["kind"] == "bundled" {
        return Err("自带的技能随应用更新".into());
    }
    if v["src"]["kind"] != "github" {
        return Err("从本机安装的技能没有可查询的来源，更新请重新拖入".into());
    }
    let repo = v["src"]["repo"].as_str().unwrap_or("").to_string();
    let main = v["main"].as_str().unwrap_or("").to_string();
    let have = all(&app.db());
    find(have, &repo).await?;
    let c = recall(&repo, &main).ok_or("仓库中已没有该技能")?;
    let changed = c.v["pushed"] != v["src"]["pushed"] || c.v["version"] != v["src"]["version"];
    if apply && changed {
        snapshot(app, id, "");
        install(app, &json!({ "items": [{ "repo": repo, "path": main, "cat": v["cat"], "desc": v["desc"], "note": v["note"] }] }), en).await?;
        if v["on"] == false {
            set_on(&app.db(), id, false)?;
        }
    }
    Ok(json!({ "changed": changed, "version": c.v["version"], "pushed": c.v["pushed"] }))
}

// ── 同步（carry「skills」项）：每个技能的元信息（不含用过几次）；自带的只有开关。
// 官网存的密文上限 1 MB（账号 ·），所以 GitHub 来的不带文件、另一台按来源自己下；本机文件夹装的带文件，超过 LOCAL_SYNC 只同步元信息

const LOCAL_SYNC: usize = 300_000;

pub fn carry_out(app: &Shared) -> Map<String, Value> {
    let root = dir(&app.data);
    let list = app.read(all);   // 先取出来：下面逐个读技能文件，不拿着库
    list.into_iter().map(|(id, mut v)| {
        if let Some(o) = v.as_object_mut() {
            o.remove("used");
        }
        // GitHub 来的改过也带正文，不然另一台按来源重下会把改动冲掉
        if !id.starts_with("builtin:") && (!matches!(v["src"]["kind"].as_str(), Some("github" | "bundled")) || v["edited"] == true) {
            let files = read_files(&root.join(&id));
            if files.values().map(String::len).sum::<usize>() <= LOCAL_SYNC {
                v["body"] = json!(files);
            }
        }
        (id, v)
    }).collect()
}

pub fn carry_in(app: &Shared, want: &Map<String, Value>) -> Result<(), String> {
    let root = dir(&app.data);
    let db = app.db();
    let mut m = all(&db);
    for id in m.keys().cloned().collect::<Vec<_>>() {
        if !want.contains_key(&id) && m[&id]["src"]["kind"] != "bundled" {
            m.remove(&id);
            let _ = std::fs::remove_dir_all(root.join(slug(&id)));
        }
    }
    for (id, v) in want {
        let mut meta = v.clone();
        let body = meta.as_object_mut().and_then(|o| o.remove("body"));
        meta["used"] = m.get(id).map(|x| x["used"].clone()).unwrap_or(Value::Null);
        let d = root.join(slug(id));
        if let Some(b) = body.as_ref().and_then(Value::as_object) {
            let files: BTreeMap<String, String> = b.iter().map(|(k, t)| (k.clone(), t.as_str().unwrap_or("").to_string())).collect();
            if read_files(&d) != files {
                let _ = std::fs::remove_dir_all(&d);
                write_files(&d, &files)?;
            }
        } else if meta["src"]["kind"] == "github" && !d.join(meta["main"].as_str().unwrap_or("SKILL.md")).exists() {
            fetch_later(app, id, &meta);
        }
        m.insert(id.clone(), meta);
    }
    save(&db, &m)
}

/// 另一台装的 GitHub 技能：这台按来源下一份（分类、说明、开关照同步来的）
fn fetch_later(app: &Shared, id: &str, meta: &Value) {
    let (app, id, meta) = (app.clone(), id.to_string(), meta.clone());
    let job = async move {
        let item = json!({ "items": [{ "repo": meta["src"]["repo"], "path": meta["main"], "cat": meta["cat"], "desc": meta["desc"], "note": meta["note"] }] });
        match install(&app, &item, false).await {
            Ok(_) if meta["on"] == false => {
                let _ = set_on(&app.db(), &id, false);
            }
            Ok(_) => {}
            Err(e) => crate::elog!("[bot] 同步来的技能「{id}」没下成：{e}"),
        }
    };
    #[cfg(feature = "gui")]
    tauri::async_runtime::spawn(job);
    // 不带窗口（`nuttle mcp`）没有 tauri 的运行时，调用方已在 tokio 里
    #[cfg(not(feature = "gui"))]
    tokio::spawn(job);
}

// ── Bot 的工具（不经 MCP，bot_chat::run_tool 接住）──

pub const TOOLS: &[(&str, &str, &str, bool)] = &[
    ("use_skill", "读一个已启用技能的全文（SKILL.md），照着做。用户的要求符合技能目录里某个技能，或用户点名 /<命令> 时先调它",
     r#"{"type":"object","properties":{"name":{"type":"string","description":"技能的命令或名字"}},"required":["name"]}"#, true),
    ("read_skill_file", "读技能里的其他文件（SKILL.md 里提到的参考资料、模板）",
     r#"{"type":"object","properties":{"name":{"type":"string"},"path":{"type":"string","description":"文件路径，相对仓库或相对 SKILL.md"}},"required":["name","path"]}"#, true),
    ("find_skills", "找可以装的技能：给 GitHub 仓库（owner/repo）、GitHub 网址、技能 zip 的下载地址（如技能市场给的安装包链接，下载后校验并暂存）、用户拖进来的 local:… 令牌，或一句搜索词（英文更准）。列出仓库里每个 SKILL.md 的名字、原说明、星数、许可证、有没有脚本",
     r#"{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}"#, true),
    ("install_skills", "装技能（会先出确认卡等用户点）。items 每项：repo、path 照 find_skills 的结果抄；cat 分类（写作、营销、学习与思考、设计、效率…，2～5 个字）；desc 用中文写一句做什么（≤ 30 字，不照抄英文）；note 只在说明里写明使用限制时填一个 ≤ 6 字的事实标签（如「商用需授权」），脚本、许可证、星数卡片上已有、不写，没有就不填",
     r#"{"type":"object","properties":{"items":{"type":"array","items":{"type":"object","properties":{"repo":{"type":"string"},"path":{"type":"string"},"cat":{"type":"string"},"desc":{"type":"string"},"note":{"type":"string"}},"required":["repo","path","cat","desc"]}}},"required":["items"]}"#, false),
    ("enable_skill", "打开一个关着的技能（会先等用户点）", r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}"#, false),
];

pub async fn tool(app: &Shared, name: &str, args: &Value, en: bool) -> String {
    let s = |r: Result<String, String>| r.unwrap_or_else(|e| format!("未完成：{e}"));
    let n = args["name"].as_str().unwrap_or("");
    let id = || lookup(&app.db(), n).map(|x| x.0).ok_or_else(|| format!("没有装「{n}」"));
    match name {
        "use_skill" => s(id().and_then(|i| match i.as_str() {
            "builtin:profile" => Ok(profile(&app.db())),
            x if x.starts_with("builtin:") => Err(format!("「{n}」是自带流程，用户打 /{n} 时程序会备好")),
            _ => read_main(app, &i),
        })),
        "read_skill_file" => s(id().and_then(|i| read_file(app, &i, args["path"].as_str().unwrap_or("")))),
        "find_skills" => {
            let have = all(&app.db());
            s(find(have, args["query"].as_str().unwrap_or("")).await.map(|v| v.to_string()))
        }
        "install_skills" => s(install(app, args, en).await),
        "enable_skill" => s(id().and_then(|i| set_on(&app.db(), &i, true).map(|_| format!("已打开「{n}」")))),
        _ => format!("没有工具 {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_parses_inline_and_list() {
        assert_eq!(requires("---\nname: a\nrequires: [python, ffmpeg]\n---\nbody"), vec!["python", "ffmpeg"]);
        assert_eq!(requires("---\nrequires:\n  - jq\n  - \"rg\"\ndescription: x\n---"), vec!["jq", "rg"]);
        assert!(requires("no front").is_empty());
        assert_eq!(missing(&["nuttle-surely-absent-cmd".into()]), vec!["nuttle-surely-absent-cmd"]);
    }
    // 只给本模块测试用的辅助（从正式代码挪进来）
    /// 装前确认卡要的：每项带上找的时候查到的星数、许可证、更新时间、有没有脚本
    pub(super) fn preview(args: &Value) -> Vec<Value> {
        args["items"].as_array().into_iter().flatten().map(|it| {
            let (repo, path) = (it["repo"].as_str().unwrap_or(""), it["path"].as_str().unwrap_or(""));
            let mut v = recall(repo, path).map(|c| c.v).unwrap_or_else(|| json!({ "repo": repo, "path": path }));
            for k in ["cat", "desc", "note"] {
                if let Some(x) = it[k].as_str().filter(|x| !x.trim().is_empty()) {
                    let x = if k == "note" { x.trim().chars().take(8).collect::<String>() } else { x.trim().to_string() };
                    v[if k == "desc" { "desc_zh" } else { k }] = json!(x);
                }
            }
            v
        }).collect()
    }

    #[test]
    fn frontmatter_and_paths() {
        let md = "---\nname: humanize-chinese\ndescription: >\n  中文去 AI 腔一整套\n  六个流程\nallowed-tools:\n  - Read\nmetadata:\n  version: \"0.13.0\"\n---\n# x";
        assert_eq!(front(md), ("humanize-chinese".into(), "中文去 AI 腔一整套 六个流程".into(), "0.13.0".into()));
        assert_eq!(front("# 没有头"), (String::new(), String::new(), String::new()));
        assert_eq!(norm("skills/sepia-write/../sepia/SKILL.md").as_deref(), Some("skills/sepia/SKILL.md"));
        assert_eq!(norm("../../etc/passwd"), None);
        assert_eq!(slug("Writing DNA"), "writing-dna");
        assert_eq!(slug("账号 定位"), "账号-定位", "中文名不能变成空的");
        assert_eq!(parse_repo("https://github.com/Nanako0129/sepia/tree/main/skills/sepia"), Some(("Nanako0129/sepia".into(), "skills/sepia".into())));
        assert_eq!(parse_repo("coreyhaines31/marketingskills"), Some(("coreyhaines31/marketingskills".into(), String::new())));
        assert_eq!(parse_repo("写小红书的技能"), None);
        assert_eq!(parse_repo("writing skill"), None);
        assert_eq!(parse_repo("https://codeload.github.com/obra/superpowers/zip/refs/heads/main?token=synthetic"),None);
        assert_eq!(parse_repo("https://scys.com/skillhub/download?token=synthetic"),None);
        assert_eq!(parse_repo("https://github.com/obra/superpowers/archive/refs/heads/main.zip"),None);
        assert_eq!(parse_repo("https://github.com.evil.example/owner/repo"),None);
        assert_eq!(parse_repo("https://user:pass@github.com/owner/repo"),None);
    }

    /// 拖进来的文件夹 → 找 → 装（不连网）→ 点名读全文、读参考文件 → 开关 → 同步到另一台 → 卸载
    #[tokio::test]
    async fn local_install_use_toggle_carry() {
        let dir = std::env::temp_dir().join(format!("nuttle-skills-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app: Shared = std::sync::Arc::new(crate::store::open(dir.join("a")).unwrap());
        let files: BTreeMap<String, String> = [
            ("demo/SKILL.md", "---\nname: Demo Skill\ndescription: Do demo things\n---\n# Demo\nSee references/a.md"),
            ("demo/references/a.md", "参考内容"),
            ("demo/run.py", ""),
        ].into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let tok = stage(files).unwrap()["token"].as_str().unwrap().to_string();
        let found = find(Map::new(), &tok).await.unwrap();
        assert_eq!(found["items"][0]["name"], "Demo Skill");
        assert_eq!(found["items"][0]["scripts"], true);
        let args = json!({ "items": [{ "repo": tok, "path": "demo/SKILL.md", "cat": "写作", "desc": "演示用" }] });
        assert_eq!(preview(&args)[0]["desc_zh"], "演示用");
        install(&app, &args, false).await.unwrap();
        let l = list(&app.db(), false);
        let it = l["items"].as_array().unwrap().iter().find(|x| x["id"] == "demo-skill").unwrap().clone();
        assert_eq!((it["on"].clone(), it["cat"].clone(), it["cmd"].clone()), (json!(true), json!("写作"), json!("demo-skill")));
        assert!(list(&app.db(), true)["items"].as_array().unwrap().iter().any(|x| x["id"] == "demo-skill" && x["cat"] == "Writing"), "英文界面的分类是英文");
        assert_eq!(slash(&app.db(), "/demo-skill 做一下").unwrap().0, "demo-skill");
        assert!(read_main(&app, "demo-skill").unwrap().contains("demo/references/a.md"));
        assert!(read_file(&app, "demo-skill", "references/a.md").unwrap().contains("参考内容"), "相对 SKILL.md 的路径也认");
        assert!(read_file(&app, "demo-skill", "../../../etc/hosts").is_err());
        assert!(prompt_lines(&app.db()).contains("/demo-skill（写作）：演示用"));
        set_on(&app.db(), "demo-skill", false).unwrap();
        assert!(read_main(&app, "demo-skill").is_err() && prompt_lines(&app.db()).is_empty());
        set_on(&app.db(), "builtin:assess", false).unwrap();
        assert!(!builtin_on(&app.db(), "assess") && builtin_on(&app.db(), "case"));
        // 同步：另一台收到元信息与文件，用过几次不带
        let out = carry_out(&app);
        assert!(out["demo-skill"].get("used").is_none());
        let b: Shared = std::sync::Arc::new(crate::store::open(dir.join("b")).unwrap());
        carry_in(&b, &out).unwrap();
        assert_eq!(source(&b, "demo-skill", Some("demo/references/a.md")).unwrap()["text"], "参考内容");
        assert!(!builtin_on(&b.db(), "assess"));
        // 另一台卸载了：再同步过来就删掉
        let mut gone = out.clone();
        gone.remove("demo-skill");
        carry_in(&b, &gone).unwrap();
        assert!(source(&b, "demo-skill", None).is_err() && !dir.join("b/bot_skills/demo-skill").exists());
        // 改正文：只许改已有文件；GitHub 来的改过标 edited、同步带正文；自带评估存覆盖，恢复默认就删
        save_file(&app, "demo-skill", "demo/references/a.md", "改过的参考", false).unwrap();
        assert_eq!(source(&app, "demo-skill", Some("demo/references/a.md")).unwrap()["text"], "改过的参考");
        assert!(save_file(&app, "demo-skill", "demo/new.md", "x", false).is_err() && save_file(&app, "demo-skill", "../x.md", "x", false).is_err());
        {
            let mut m = all(&app.db());
            m.get_mut("demo-skill").unwrap()["src"] = json!({ "kind": "github", "repo": "a/b" });
            save(&app.db(), &m).unwrap();
        }
        assert!(carry_out(&app)["demo-skill"].get("body").is_none(), "没改过的 GitHub 技能不带正文");
        save_file(&app, "demo-skill", "", "---\nname: Demo Skill\n---\n改过", false).unwrap();
        assert_eq!(all(&app.db())["demo-skill"]["edited"], true);
        assert_eq!(carry_out(&app)["demo-skill"]["body"]["demo/SKILL.md"], "---\nname: Demo Skill\n---\n改过");
        save_file(&app, "builtin:assess", "", "我的评估做法", false).unwrap();
        assert_eq!(builtin_text(&app.db(), "assess").as_deref(), Some("我的评估做法"));
        assert_eq!(source(&app, "builtin:assess", None).unwrap()["text"], "我的评估做法");
        assert!(list(&app.db(), false)["items"].as_array().unwrap().iter().any(|x| x["id"] == "builtin:assess" && x["custom"] == true));
        assert!(!builtin_on(&app.db(), "assess"), "改正文不动开关");
        save_file(&app, "builtin:assess", "", "", true).unwrap();
        assert!(builtin_text(&app.db(), "assess").is_none() && !source(&app, "builtin:assess", None).unwrap()["text"].as_str().unwrap().is_empty(), "恢复默认用内置配方");
        remove(&app, "demo-skill").unwrap();
        assert!(!dir.join("a/bot_skills/demo-skill").exists());
        assert!(remove(&app, "builtin:case").is_err());
        // 我的设定：没写时关着；写了自动打开、进提示词；关掉不进；开关不丢内容；超长拒；清空关掉；同步带过去
        assert!(!builtin_on(&app.db(), "profile") && profile_prompt(&app.db()).is_none());
        set_profile(&app.db(), "# 身份\n囤囤鼠官方号").unwrap();
        assert!(builtin_on(&app.db(), "profile") && profile_prompt(&app.db()).unwrap().contains("囤囤鼠官方号"));
        assert_eq!(list(&app.db(), false)["items"].as_array().unwrap().iter().find(|x| x["id"] == "builtin:profile").unwrap()["desc"], "囤囤鼠官方号");
        let long = one_line(&"字".repeat(80));
        assert_eq!((long.chars().count(), long.ends_with('…'), one_line(&long) == long, one_line("短句")), (61, true, true, "短句".into()));
        set_on(&app.db(), "builtin:profile", false).unwrap();
        assert!(profile_prompt(&app.db()).is_none() && profile(&app.db()) == "# 身份\n囤囤鼠官方号");
        assert!(set_profile(&app.db(), &"字".repeat(PROFILE_MAX + 1)).is_err());
        let out2 = carry_out(&app);
        carry_in(&b, &out2).unwrap();
        assert_eq!(profile(&b.db()), "# 身份\n囤囤鼠官方号");
        set_profile(&app.db(), "").unwrap();
        assert!(!builtin_on(&app.db(), "profile"));
    }

    #[test]
    fn picks_skill_dir_and_wrappers() {
        let p = |s: &str| (s.to_string(), 100u64);
        let tree = vec![p("README.md"), p("skills/sepia/SKILL.md"), p("skills/sepia/references/languages/zh.md"), p("skills/sepia-write/SKILL.md"),
                        p("skills/other/SKILL.md"), p("scripts/check.py"), p("skills/sepia/tests/a.md"), p("skills/sepia/run.py")];
        let (f, scripts) = pick_files(&tree, "skills/sepia/SKILL.md");
        assert_eq!(f, ["skills/sepia-write/SKILL.md", "skills/sepia/SKILL.md", "skills/sepia/run.py", "skills/sepia/references/languages/zh.md"]);
        assert!(scripts, "技能目录里的 run.py 算脚本；仓库根的 scripts/ 不在技能目录里");
        // 技能在仓库根：整个仓库的文字都算（测试目录除外）
        let (f, _) = pick_files(&[p("SKILL.md"), p("references/a.md"), p("tests/x.md")], "SKILL.md");
        assert_eq!(f, ["SKILL.md", "references/a.md"]);
    }
}

/// Exact enabled Python source for the approved Pi execution path, without display truncation.
pub(crate) fn execution_script(app:&Shared,id:&str,path:&str)->Result<Vec<u8>,String>{
    let v=all(&app.db()).get(id).cloned().ok_or("技能未安装")?;
    if v["on"]==false{return Err("技能已停用".into())}
    let safe=norm(path).filter(|p|p==path&&ext(p)=="py").ok_or("只支持技能内的Python相对路径")?;
    if !v["script_files"].as_array().is_some_and(|a|a.iter().any(|v|v==path)){return Err("该Python源码未保留，请重新安装技能；其他语言和自动安装依赖尚不支持".into())}
    let root=dir(&app.data).join(id).canonicalize().map_err(ie)?;
    let target=root.join(safe);let actual=target.canonicalize().map_err(ie)?;
    if !actual.starts_with(&root){return Err("技能脚本越出安装目录".into())}
    crate::bot_chat::pi::files::secure_read(&target,400_000)
}

/// Parse in memory; never extract paths from an untrusted archive to disk.
fn zip_files(bytes:&[u8])->Result<BTreeMap<String,String>,String>{
    use std::io::Read;
    if bytes.len()>8*1024*1024{return Err("技能压缩包超过8MB".into())}
    // zip 2 normalizes duplicate central-directory names into an IndexMap.
    // Compare its length to the original bounded EOCD count; reject ZIP64/multidisk.
    let end=(0..bytes.len().saturating_sub(21)).rev().find(|&i|bytes.get(i..i+4)==Some(b"PK\x05\x06")&&i+22+u16::from_le_bytes([bytes[i+20],bytes[i+21]])as usize==bytes.len()).ok_or("ZIP目录无效")?;
    let count=u16::from_le_bytes([bytes[end+10],bytes[end+11]])as usize;
    if count>600||bytes[end+4..end+8]!=[0,0,0,0]||bytes[end+8..end+10]!=bytes[end+10..end+12]{return Err("不支持ZIP64、多卷包或超过600个文件".into())}
    let mut zip=zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_|"ZIP技能包无效")?;
    if zip.len()!=count{return Err("技能包有重复目录路径".into())}
    let mut files=BTreeMap::new();let mut total=0u64;let mut names=std::collections::HashSet::new();
    for i in 0..zip.len(){let mut entry=zip.by_index(i).map_err(|_|"ZIP条目无效")?;
        let p=entry.name().trim_end_matches('/').to_string();
        if p.is_empty()||p.starts_with('/')||p.contains(['\\',':','\0'])||p.split('/').any(|s|s.is_empty()||s=="."||s==".."){return Err("技能包包含不安全路径".into())}
        let mode=entry.unix_mode().unwrap_or(0)&0o170000;
        if ![0,0o100000,0o040000].contains(&mode){return Err("技能包包含符号链接或特殊文件".into())}
        for part in p.split('/'){crate::bot_chat::pi::files::name(part.trim_start_matches('.'))?;}
        if !names.insert(p.to_lowercase()){return Err("技能包有大小写重复路径".into())}
        total=total.checked_add(entry.size()).ok_or("技能包过大")?;if total>8*1024*1024{return Err("技能包解压大小超过8MB".into())}
        if entry.is_dir()||skipped(&p){continue;}
        let e=ext(&p);if !TEXT_EXT.contains(&e.as_str())&&e!="py"&&!SCRIPT_EXT.contains(&e.as_str()){continue;}
        if entry.size()>400_000{return Err("技能单个文件超过400KB".into())}
        if files.contains_key(&p){return Err("技能包有重复路径".into())}
        let mut data=vec![];(&mut entry).take(400_001).read_to_end(&mut data).map_err(|_|"ZIP文件读取失败")?;
        if data.len()>400_000{return Err("技能单个文件超过400KB".into())}
        let text=if SCRIPT_EXT.contains(&e.as_str())&&e!="py"{String::new()}else{String::from_utf8(data).map_err(|_|"技能源码必须是UTF-8")?};files.insert(p,text);
    }
    if files.values().map(String::len).sum::<usize>()>MAX_BYTES{return Err("技能文本与Python源码超过1.5MB".into())}Ok(files)
}

#[cfg(test)]
mod zip_tests {
    use super::*;
    use super::tests::preview;
    fn zip(files:&[(&str,&str)])->Vec<u8>{use std::io::Write;let mut z=zip::ZipWriter::new(std::io::Cursor::new(vec![]));for(p,t)in files{z.start_file(*p,zip::write::SimpleFileOptions::default()).unwrap();z.write_all(t.as_bytes()).unwrap();}z.finish().unwrap().into_inner()}
    #[test]
    fn public_bundle_keeps_python_and_rejects_traversal_and_duplicates(){
        let valid=zip(&[("skill/SKILL.md","---\nname: zipped-demo\ndescription: fixture\n---"),("skill/run.py","print(42)"),("skill/ref.md","data")]);
        let f=zip_files(&valid).unwrap();assert_eq!(f["skill/run.py"],"print(42)");assert!(zip_files(b"bad zip").is_err());
        for p in ["../outside.py","skill/../../outside.py","C:/outside.py","skill\\outside.py","skill/CON.py"]{assert!(zip_files(&zip(&[(p,"bad")])).is_err(),"{p}");}
        let mut duplicate=zip(&[("skill/SKILL.md","a"),("skill/SKILX.md","b")]);
        for i in 0..duplicate.len().saturating_sub(13){if &duplicate[i..i+14]==b"skill/SKILX.md"{duplicate[i+10]=b'L';}}
        assert!(zip_files(&duplicate).is_err());
    }
    #[test]
    fn public_bundle_rejects_links_and_expansion(){
        use std::io::Write;
        let mut z=zip::ZipWriter::new(std::io::Cursor::new(vec![]));z.add_symlink("skill/run.py","outside",zip::write::SimpleFileOptions::default()).unwrap();assert!(zip_files(&z.finish().unwrap().into_inner()).is_err());
        let mut z=zip::ZipWriter::new(std::io::Cursor::new(vec![]));z.start_file("skill/huge.txt",zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();z.write_all(&vec![b'a';8*1024*1024+1]).unwrap();assert!(zip_files(&z.finish().unwrap().into_inner()).is_err());
    }
    #[tokio::test]
    #[ignore="Real public ZIP download with FakeDNS-safe resolver, isolated skill install, no script execution"]
    async fn public_zip_download_preview_install(){
        let p=std::env::temp_dir().join(format!("nuttle-public-zip-{}",hex::encode(crate::carry::random::<16>())));let _rm=crate::store::TempDir(p.clone());let app:Shared=std::sync::Arc::new(crate::store::open(p).unwrap());
        let result=find(Map::new(),"https://codeload.github.com/obra/superpowers/zip/refs/heads/main?test_token=synthetic").await.unwrap();
        let items=result["items"].as_array().unwrap();assert!(!items.is_empty());let item=&items[0];assert_eq!(item["zip_source"]["kind"],"public-zip");assert!(!item["zip_source"]["url"].as_str().unwrap().contains('?'));assert_eq!(item["zip_source"]["archive_sha256"].as_str().unwrap().len(),64);
        let a=json!({"items":[{"repo":item["repo"],"path":item["path"],"cat":"验证","desc":"隔离公开包验证"}]});assert_eq!(preview(&a).len(),1);install(&app,&a,false).await.unwrap();
        let installed=all(&app.db());let v=installed.values().find(|v|v["src"]["kind"]=="public-zip").unwrap();assert_eq!(v["src"],item["zip_source"]);assert!(v["on"].as_bool().unwrap());assert!(!app.data.join("harness").exists());
        println!("public ZIP download + preview + isolated install PASS; candidates={}, archive_sha256={}",items.len(),v["src"]["archive_sha256"]);
    }

    #[test]
    fn secret_names_are_safe_file_names() {
        for ok in ["glasser", "citereplay", "data-for_seo2"] { assert!(secret_name_ok(ok), "{ok}"); }
        for bad in ["", "../x", "a/b", "a\\b", "A", "a.b", "-a", "a b"] { assert!(!secret_name_ok(bad), "{bad}"); }
        let d = std::env::temp_dir().join(format!("nuttle-secret-test-{}", rand_u32()));
        assert!(secret_save(&d, "x", "a\nb").is_err() && secret_save(&d, "../x", "k").is_err());
        secret_save(&d, "demo", "  k1  ").unwrap();
        assert_eq!(std::fs::read_to_string(secrets_dir(&d).join("demo.key")).unwrap(), "k1");
        assert_eq!(secret_names(&d), vec!["demo"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn skl_id_from_id_or_page_link() {
        assert_eq!(skl_id("skl_keyword-to-page").as_deref(), Some("skl_keyword-to-page"));
        assert_eq!(skl_id("https://scys.com/skillhub/skills/skl_keyword-to-page?from=x").as_deref(), Some("skl_keyword-to-page"));
        assert_eq!(skl_id("https://example.com/a/skl_x.zip"), None);
        assert_eq!(skl_id("owner/repo"), None);
    }
}
