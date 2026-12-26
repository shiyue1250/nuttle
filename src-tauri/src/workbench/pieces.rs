//! 成品容器：三层里的「产出」——一篇文章、一条笔记、一份口播稿 / 分镜……统一成「成品」：
//! Markdown 正文、引用（每条带出处 nuttle: 引用与原话）、状态（草稿 → 待发 → 已发）、版本（每次改动留一份，可回到旧版）。
//! 在做里的出稿（`work_outputs` 的图文 / 口播 / 分镜 / 选题）打开成品页时补登记进来（`source = work:<id>`），原表不动。
//! 你的 AI 经 MCP 读写草稿；导出公众号（带内联样式的 HTML）与小红书文案（纯文字）。

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::insights::cut;
use crate::store::now;

// case 案例、assess 需求评估
pub const KINDS: &[&str] = &["article", "xhs", "script", "storyboard", "video", "report", "case", "assess", "other"];

/// 分享 / 发给伙伴的部分：正文里「## 内部依据」这一节及之后的不出去
pub fn public_part(md: &str) -> &str {
    let mut at = 0;
    for l in md.split_inclusive('\n') {
        // 标题以「内部依据」开头就切（「## 内部依据（不对外）」也算），正文里提到这四个字不算
        if l.starts_with('#') && l.trim_start_matches('#').trim_start().starts_with("内部依据") {
            return md[..at].trim_end();
        }
        at += l.len();
    }
    md
}
const STATUS: &[&str] = &["draft", "ready", "published"];
/// 每篇最多留几个旧版本
const KEEP_VERSIONS: i64 = 30;
const BODY_MAX: usize = 200_000;

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 在做的出稿补登记成成品：post → 图文，script → 口播，storyboard → 分镜，selection → 其他
pub fn adopt_work(db: &Connection) -> rusqlite::Result<usize> {
    let rows: Vec<(i64, String, String, String, i64, i64)> = db
        .prepare("SELECT o.id, o.kind, o.summary, o.body, o.created, o.project_id FROM work_outputs o WHERE o.kind IN ('post','script','storyboard','selection')
                  AND NOT EXISTS (SELECT 1 FROM pieces p WHERE p.source = 'work:' || o.id)")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, kind, summary, body, created, project) in &rows {
        let k = match kind.as_str() { "post" => "article", "script" => "script", "storyboard" => "storyboard", _ => "other" };
        let title = if summary.trim().is_empty() { body.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start_matches('#').trim().to_string() } else { summary.clone() };
        db.execute("INSERT INTO pieces (kind, title, body, status, refs, project_id, source, created, updated) VALUES (?1,?2,?3,'draft','[]',?4,?5,?6,?6)",
                   params![k, cut(&title, 80), body, project, format!("work:{id}"), created])?;
    }
    Ok(rows.len())
}

/// 只留带 ref 的引用：空项（null、缺 ref）进到页面会让整篇打不开
fn clean_refs(v: Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.into_iter().filter(|x| x["ref"].as_str().is_some_and(|s| !s.trim().is_empty())).collect()),
        _ => json!([]),
    }
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let refs: String = r.get("refs")?;
    Ok(json!({
        "id": r.get::<_, i64>("id")?, "kind": r.get::<_, String>("kind")?, "title": r.get::<_, String>("title")?, "body": r.get::<_, String>("body")?,
        "status": r.get::<_, String>("status")?, "refs": clean_refs(serde_json::from_str::<Value>(&refs).unwrap_or(json!([]))),
        "project_id": r.get::<_, Option<i64>>("project_id")?, "source": r.get::<_, Option<String>>("source")?, "url": r.get::<_, Option<String>>("url")?,
        "created": r.get::<_, i64>("created")?, "updated": r.get::<_, i64>("updated")?, "published_at": r.get::<_, Option<i64>>("published_at")?,
        "work": r.get::<_, Option<String>>("work")?.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        "media": r.get::<_, Option<String>>("media")?.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(json!([])),
        "observe": r.get::<_, Option<String>>("observe")?.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
    }))
}

/// 列表里的摘要：跳过标题、图片视频、分隔线，去掉 Markdown 记号再截短（先截再去会剩下半个链接）
fn excerpt(body: &str, max: usize) -> String {
    let mut out = String::new();
    for l in body.lines() {
        let l = l.trim_start_matches(['>', ' ']).trim();
        // 提示块的「[!结论]」只留后面的字
        let l = if l.starts_with("[!") { l.split_once(']').map_or("", |(_, r)| r) } else { l.trim_start_matches("- ").trim_start_matches("* ") };
        if ["#", "![", "```"].iter().any(|k| l.starts_with(k)) {
            continue;
        }
        for c in plain(l).split('|').map(str::trim).filter(|c| c.chars().any(char::is_alphanumeric)).enumerate() {
            out += if out.is_empty() { "" } else if c.0 == 0 { " " } else { " · " };
            out += c.1;
        }
        if out.chars().count() > max {
            break;
        }
    }
    cut(&out, max)
}

/// 列表（不带正文，只带开头一段）：新改的在前
/// 只读：调用方先 adopt_work（写，补登记在做的出稿）
pub fn list(db: &Connection) -> Result<Value, String> {
    let mut st = db.prepare(&format!("SELECT *, (SELECT MAX(version) FROM piece_versions WHERE piece_id=pieces.id) AS snapshot, {PROTECTED} AS protected, {DELIVERY} AS delivery FROM pieces ORDER BY updated DESC LIMIT 500")).map_err(ie)?;
    let items: Vec<Value> = st
        .query_map([], |r| {
            let mut v = row(r)?;
            v["version"] = json!(r.get::<_, Option<i64>>("snapshot")?);
            v["protected"] = json!(r.get::<_, bool>("protected")?);
            // 成品库标交付状态（NDS 28 library）：最近一次作为交付提交的那一版是待验收 / 已退回 / 已验收，以及是哪个事项
            v["delivery"] = r.get::<_, Option<String>>("delivery")?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            Ok(v)
        })
        .map_err(ie)?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(ie)?
        .into_iter()
        .map(|mut v| {
            let b = v["body"].as_str().unwrap_or("").to_string();
            // 没有封面图的拿正文开头当封面，要够铺满一页
            let bare = !v["media"].as_array().into_iter().flatten().any(|m| matches!(m["role"].as_str(), Some("cover" | "image")) && m["file"].is_string());
            v["excerpt"] = json!(excerpt(&b, if bare { 240 } else { 80 }));
            v["chars"] = json!(b.chars().count());
            // 仅返回来源平台，引用里的作者、记录编号和原话仍留在详情。
            let mut platforms = std::collections::BTreeSet::new();
            for item in v["refs"].as_array().into_iter().flatten() {
                if let Some((key, path)) = item["ref"].as_str().and_then(|s| s.strip_prefix("nuttle:")).and_then(|s| s.split_once('/')) {
                    if !key.is_empty() && key.len() <= 64 && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                        && path.split_once('/').is_some_and(|(kind, id)| !kind.is_empty() && !id.is_empty()) {
                        platforms.insert(key);
                    }
                }
            }
            let platforms = json!(platforms);
            v["platforms"] = platforms;
            v["refs"] = json!(v["refs"].as_array().map_or(0, Vec::len));
            v.as_object_mut().map(|o| o.remove("body"));
            v
        })
        .collect();
    Ok(json!({ "items": items, "kinds": KINDS }))
}

pub fn version_body(db: &Connection, id: i64, version: i64) -> Result<String, String> {
    db.query_row("SELECT body FROM piece_versions WHERE piece_id=?1 AND version=?2", params![id, version], |r| r.get(0)).optional().map_err(ie)?.ok_or_else(|| "没有该版本".into())
}

pub fn get(db: &Connection, id: i64) -> Result<Value, String> {
    let mut v = db.query_row("SELECT * FROM pieces WHERE id=?1", [id], row).optional().map_err(ie)?.ok_or("没有该成品")?;
    let versions: Vec<Value> = db
        .prepare("SELECT version, title, by, created, length(body) AS n FROM piece_versions WHERE piece_id=?1 ORDER BY version DESC")
        .map_err(ie)?
        .query_map([id], |r| Ok(json!({ "version": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "by": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?, "chars": r.get::<_, i64>(4)? })))
        .map_err(ie)?
        .flatten()
        .collect();
    v["versions"] = json!(versions);
    crate::review::attach(db, &mut v);
    if v["work"].is_object() {
        v["gen"] = json!(crate::gen::jobs(db, id).unwrap_or_default());
    }
    Ok(v)
}

fn snapshot(db: &Connection, id: i64, by: &str) -> rusqlite::Result<()> {
    let (title, body, refs): (String, String, String) = db.query_row("SELECT title, body, refs FROM pieces WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    // 正文和引用都没变才不另存（只比正文的话，引用换了、或早先版本没存引用时，改前那份引用就丢了）
    let last: Option<(String, Option<String>)> = db.query_row("SELECT body, refs FROM piece_versions WHERE piece_id=?1 ORDER BY version DESC LIMIT 1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if last.as_ref().is_some_and(|(b, r)| *b == body && r.as_deref() == Some(refs.as_str())) {
        return Ok(());
    }
    db.execute("INSERT INTO piece_versions (piece_id, version, title, body, by, created, refs) VALUES (?1, COALESCE((SELECT MAX(version) FROM piece_versions WHERE piece_id=?1), 0) + 1, ?2, ?3, ?4, ?5, ?6)",
               params![id, title, body, by, now(), refs])?;
    db.execute("DELETE FROM piece_versions WHERE piece_id=?1 AND version <= (SELECT MAX(version) FROM piece_versions WHERE piece_id=?1) - ?2", params![id, KEEP_VERSIONS])?;
    Ok(())
}

/// 新建或修改：{id?, kind?, title?, body?, status?, url?, refs?, project_id?（0 = 取消关联）}；by = human / agent:xxx。正文变了先把改前那份存成版本
pub fn save(db: &Connection, b: &Value, by: &str) -> Result<Value, String> {
    let tx = db.unchecked_transaction().map_err(ie)?;
    let id = save_in(&tx, b, by)?;
    tx.commit().map_err(ie)?;
    // 标已发或改发布地址时立刻认一次是哪条（不等后台每小时那一轮）
    if b["status"] == "published" || b["url"].is_string() {
        if let Err(e) = crate::review::track_all(db) {
            crate::elog!("[nuttle] 发布后回档：{e}");
        }
    }
    get(db, id)
}

/// 调用方负责提交。与来源记录一起写入时不在内部另开一笔事务。
pub(crate) fn save_in(tx: &rusqlite::Transaction<'_>, b: &Value, by: &str) -> Result<i64, String> {
    if let Some(k) = b["kind"].as_str() {
        if !KINDS.contains(&k) {
            return Err(format!("类型只能是 {}", KINDS.join(" / ")));
        }
    }
    if let Some(s) = b["status"].as_str() {
        if !STATUS.contains(&s) {
            return Err("状态只能是 draft / ready / published".into());
        }
    }
    let body = b["body"].as_str().map(|s| s.chars().take(BODY_MAX).collect::<String>());
    let t = now();
    let id = match b["id"].as_i64() {
        Some(id) => {
            if !tx.query_row("SELECT EXISTS(SELECT 1 FROM pieces WHERE id=?1)", [id], |r| r.get::<_, bool>(0)).map_err(ie)? {
                return Err("没有该成品".into());
            }
            if body.is_some() {
                snapshot(tx, id, by).map_err(ie)?;
            }
            id
        }
        None => {
            tx.execute("INSERT INTO pieces (kind, title, body, status, refs, created, updated) VALUES (?1, ?2, '', 'draft', '[]', ?3, ?3)",
                       params![b["kind"].as_str().unwrap_or("article"), b["title"].as_str().unwrap_or("未命名"), t]).map_err(ie)?;
            tx.last_insert_rowid()
        }
    };
    let set = |col: &str, v: rusqlite::types::Value| tx.execute(&format!("UPDATE pieces SET {col}=?1, updated=?2 WHERE id=?3"), params![v, t, id]);
    if let Some(k) = b["kind"].as_str() { set("kind", k.to_string().into()).map_err(ie)?; }
    if let Some(s) = b["title"].as_str() { set("title", cut(s.trim(), 120).into()).map_err(ie)?; }
    if let Some(s) = &body { set("body", s.clone().into()).map_err(ie)?; }
    if let Some(s) = b["url"].as_str() { set("url", s.trim().to_string().into()).map_err(ie)?; }
    if b["refs"].is_array() { set("refs", clean_refs(b["refs"].clone()).to_string().into()).map_err(ie)?; }
    // 观察计划：看哪个指标、目标多少、看几天；null 取消
    if let Some(o) = b.get("observe") {
        let v = if o.is_null() { rusqlite::types::Value::Null } else {
            let metric = o["metric"].as_str().filter(|m| !m.is_empty() && m.len() <= 40).ok_or("观察指标无效")?;
            let target = o["target"].as_f64().filter(|t| *t > 0.0 && *t < 1e12).ok_or("目标要大于 0")?;
            let days = o["days"].as_i64().filter(|d| (1..=90).contains(d)).ok_or("观察天数 1～90")?;
            json!({ "metric": metric, "target": target, "days": days }).to_string().into()
        };
        set("observe", v).map_err(ie)?;
    }
    // 来源：只在新建时记，之后不改——云端 AI「只写成品」档凭它判断能不能改这篇
    if let (None, Some(s)) = (b["id"].as_i64(), b["source"].as_str()) { set("source", s.to_string().into()).map_err(ie)?; }
    // 关联项目：给项目号就挂上，0 = 取消关联，不给（或 null）不动
    if let Some(p) = b["project_id"].as_i64() {
        if p > 0 && !tx.query_row("SELECT EXISTS(SELECT 1 FROM work_projects WHERE id=?1)", [p], |r| r.get::<_, bool>(0)).map_err(ie)? {
            return Err("没有该项目".into());
        }
        set("project_id", if p > 0 { p.into() } else { rusqlite::types::Value::Null }).map_err(ie)?;
    }
    if let Some(s) = b["status"].as_str() {
        set("status", s.to_string().into()).map_err(ie)?;
        if s == "published" {
            tx.execute("UPDATE pieces SET published_at = COALESCE(published_at, ?1) WHERE id=?2", params![t, id]).map_err(ie)?;
        }
    }
    if body.is_some() {
        snapshot(tx, id, by).map_err(ie)?;
    }
    Ok(id)
}

/// 从采集内容插一段引用：正文末尾加引用块（原话 + 出处链接），引用清单记下这一条
pub fn quote(db: &Connection, id: i64, rf: &str, quote_text: &str, label: &str) -> Result<Value, String> {
    let p = get(db, id)?;
    let q = quote_text.trim();
    let block = format!("\n\n> {}\n>\n> —— [{}]({rf})\n", if q.is_empty() { label } else { q }.replace('\n', "\n> "), if label.is_empty() { rf } else { label });
    let mut refs = p["refs"].as_array().cloned().unwrap_or_default();
    refs.push(json!({ "ref": rf, "quote": cut(q, 300), "label": cut(label, 120), "at": now() }));
    save(db, &json!({ "id": id, "body": format!("{}{block}", p["body"].as_str().unwrap_or("").trim_end()), "refs": refs }), "human")
}

pub fn restore(db: &Connection, id: i64, version: i64) -> Result<Value, String> {
    let (title, body, refs): (String, String, Option<String>) = db
        .query_row("SELECT title, body, refs FROM piece_versions WHERE piece_id=?1 AND version=?2", params![id, version], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(ie)?
        .ok_or("没有该版本")?;
    // 早先的版本没存引用（NULL）就不动现有的
    let refs = refs.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
    save(db, &json!({ "id": id, "title": title, "body": body, "refs": refs }), "human")
}

/// 受保护（NDS 21）：交付版本引用过的成品不许删，删了验收记录就指向空
const DELIVERY: &str = "(SELECT json_object('item',d.item_id,'version',d.version,'decision',d.decision,'title',(SELECT title FROM work_items WHERE id=d.item_id),'project_id',(SELECT project_id FROM work_items WHERE id=d.item_id)) FROM work_deliveries d WHERE json_extract(d.piece,'$.id')=pieces.id ORDER BY d.submitted_at DESC LIMIT 1)";
const PROTECTED: &str = "EXISTS(SELECT 1 FROM work_deliveries WHERE json_extract(piece,'$.id')=pieces.id)";
pub fn delete(db: &Connection, id: i64) -> Result<(), String> {
    let protected: bool = db.query_row(&format!("SELECT {PROTECTED} FROM pieces WHERE id=?1"), [id], |r| r.get(0)).optional().map_err(ie)?.unwrap_or(false);
    if protected {
        return Err("该成品已被交付版本引用，受保护，不能删除".into());
    }
    for t in ["piece_versions", "piece_track", "piece_stats", "piece_samples", "publication_kits", "gen_jobs"] {
        db.execute(&format!("DELETE FROM {t} WHERE piece_id=?1"), [id]).map_err(ie)?;
    }
    db.execute("DELETE FROM pieces WHERE id=?1", [id]).map_err(ie)?;
    Ok(())
}

// ── 发布包的文件──
// 视频、封面、图文的图片复制进 <数据目录>/pieces/<id>/（原文件删了也不影响），`pieces.media` 记 [{file, role, name, bytes}]。
// 视频和封面每篇一份（新的替换旧的），图片可多张、按加入顺序；同名同大小的不重复加。只收视频和图片，单个不超过 2 GB——
// 云端 AI 经中继也能调 MCP，不让它把任意本机文件拷进来。只在本机：多端同步不带这些文件。

pub const ROLES: &[&str] = &["video", "cover", "image"];
const MEDIA_EXT: &[&str] = &["mp4", "mov", "m4v", "webm", "png", "jpg", "jpeg", "webp", "gif"];
const MEDIA_MAX: u64 = 2 << 30;

pub fn media_dir(base: &Path, id: i64) -> PathBuf {
    base.join("pieces").join(id.to_string())
}

fn media_of(db: &Connection, id: i64) -> Result<Vec<Value>, String> {
    let m: Option<String> = db.query_row("SELECT media FROM pieces WHERE id=?1", [id], |r| r.get(0)).optional().map_err(ie)?.ok_or("没有该成品")?;
    Ok(m.and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok()).unwrap_or_default())
}

fn store_media(db: &Connection, id: i64, m: &[Value]) -> Result<(), String> {
    db.execute("UPDATE pieces SET media=?1, updated=?2 WHERE id=?3", params![json!(m).to_string(), now(), id]).map_err(ie)?;
    Ok(())
}

/// 加一个文件：src 是本机路径，role = video / cover / image
pub fn add_media(db: &Connection, base: &Path, id: i64, src: &str, role: &str) -> Result<(), String> {
    if !ROLES.contains(&role) {
        return Err(format!("role 只能是 {}", ROLES.join(" / ")));
    }
    let src = Path::new(src.trim());
    let ext = src.extension().and_then(|e| e.to_str()).map(str::to_lowercase).unwrap_or_default();
    if !MEDIA_EXT.contains(&ext.as_str()) {
        return Err(format!("只收视频和图片：{}", MEDIA_EXT.join(" / ")));
    }
    let meta = std::fs::metadata(src).map_err(|e| format!("无法读取 {}：{e}", src.display()))?;
    if !meta.is_file() || meta.len() > MEDIA_MAX {
        return Err("不是文件，或超过 2 GB".into());
    }
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let mut m = media_of(db, id)?;
    if m.iter().any(|x| x["role"] == role && x["name"] == name.as_str() && x["bytes"] == meta.len()) {
        return Ok(());
    }
    let dir = media_dir(base, id);
    std::fs::create_dir_all(&dir).map_err(ie)?;
    if role != "image" {
        for x in m.iter().filter(|x| x["role"] == role) {
            let _ = std::fs::remove_file(dir.join(x["file"].as_str().unwrap_or("")));
        }
        m.retain(|x| x["role"] != role);
    }
    // 存的文件名：role 前缀 + 原名，重名加序号
    let stem = src.file_stem().and_then(|n| n.to_str()).unwrap_or("file");
    let mut file = format!("{role}-{stem}.{ext}");
    let mut k = 2;
    while dir.join(&file).exists() {
        file = format!("{role}-{stem}-{k}.{ext}");
        k += 1;
    }
    std::fs::copy(src, dir.join(&file)).map_err(|e| format!("复制失败：{e}"))?;
    m.push(json!({ "file": file, "role": role, "name": name, "bytes": meta.len() }));
    m.sort_by_key(|x| ROLES.iter().position(|r| x["role"] == *r).unwrap_or(9));   // 视频、封面、图片；同类按加入顺序
    store_media(db, id, &m)
}

pub fn remove_media(db: &Connection, base: &Path, id: i64, file: &str) -> Result<(), String> {
    let mut m = media_of(db, id)?;
    let n = m.len();
    m.retain(|x| x["file"] != file);
    if m.len() == n {
        return Err("没有该文件".into());
    }
    let _ = std::fs::remove_file(media_dir(base, id).join(file));
    store_media(db, id, &m)
}

/// 正文插图跟着版本走：当前正文和保留着的历史版本都不再引用的图片删掉（版本超过 KEEP_VERSIONS 被挤掉后，它独用的图也随之删）。
/// 小红书图文（xhs）的图是笔记轮播图、不写进正文，不动；封面、视频不动。返回删了几张
pub fn prune_media(db: &Connection, base: &Path, id: i64) -> Result<usize, String> {
    let (kind, body): (String, String) = db.query_row("SELECT kind, body FROM pieces WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ie)?;
    if kind == "xhs" {
        return Ok(0);
    }
    let mut texts = vec![body];
    let mut st = db.prepare("SELECT body FROM piece_versions WHERE piece_id=?1").map_err(ie)?;
    texts.extend(st.query_map([id], |r| r.get::<_, String>(0)).map_err(ie)?.filter_map(Result::ok));
    let used = |x: &Value| ["file", "name"].iter().any(|k| x[*k].as_str().is_some_and(|f| texts.iter().any(|t| t.contains(&format!("]({f})")))));
    let gone: Vec<String> = media_of(db, id)?.iter().filter(|x| x["role"] == "image" && !used(x)).filter_map(|x| x["file"].as_str().map(String::from)).collect();
    for f in &gone {
        remove_media(db, base, id, f)?;
    }
    Ok(gone.len())
}

/// 页面取文件：只给这篇已登记的
pub fn media_path(db: &Connection, base: &Path, id: i64, file: &str) -> Result<PathBuf, String> {
    if media_of(db, id)?.iter().any(|x| x["file"] == file) {
        Ok(media_dir(base, id).join(file))
    } else {
        Err("没有该文件".into())
    }
}

/// 删成品时连文件一起删
pub fn drop_files(base: &Path, id: i64) {
    let _ = std::fs::remove_dir_all(media_dir(base, id));
}

// ── 导出 ──

/// 连引号一起转：预览把结果直接放进页面，链接地址里的引号不能跑出属性（AI 经 MCP 写的正文也会到这里）
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// 成对的记号换成标签：两边要贴着字才算（「3 * 4」「不懂就问~~」不动）；单星号还要避开通配符、网址和角标（`*.ts`、`/*/`、「价格*、数量*」）
fn pair_html(s: &str, mark: &str, tag: &str) -> String {
    let in_word = |c: Option<char>| mark == "*" && c.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '='));
    let (mut out, mut rest) = (String::new(), s);
    while let Some(a) = rest.find(mark) {
        let t = &rest[a + mark.len()..];
        let end = t.find(mark).filter(|b| {
            *b > 0 && !t.starts_with([' ', '.', ',', '、', '，', '。', '；', '：', '）', ')']) && !t[..*b].ends_with(' ') && !in_word(rest[..a].chars().last()) && !in_word(t[b + mark.len()..].chars().next())
        });
        match end {
            Some(b) => {
                out += &format!("{}<{tag}>{}</{tag}>", &rest[..a], &t[..b]);
                rest = &t[b + mark.len()..];
            }
            None => {
                out += &rest[..a + mark.len()];
                rest = t;
            }
        }
    }
    out + rest
}

/// 行内：`代码`、**粗体**、*斜体*、~~删除线~~、[文字](链接)；nuttle: 的出处链接只留文字（公众号外链点不开）。
/// 代码先摘出来，里面的星号、方括号原样
fn inline_html(s: &str) -> String {
    let (mut out, mut rest, mut code) = (String::new(), esc(s), Vec::<String>::new());
    while let Some(a) = rest.find('`') {
        let n = rest[a..].bytes().take_while(|b| *b == b'`').count();
        let end = rest[a + n..].find(&"`".repeat(n)).filter(|b| *b > 0);
        out += &rest[..a];
        rest = match end {
            Some(b) => {
                out += &format!("\u{2}{}\u{2}", code.len());
                code.push(rest[a + n..a + n + b].trim().to_string());
                rest[a + 2 * n + b..].to_string()
            }
            None => {
                out += &rest[a..a + n];
                rest[a + n..].to_string()
            }
        };
    }
    out += &rest;
    while let (Some(a), Some(b)) = (out.find("**"), out.find("**").and_then(|a| out[a + 2..].find("**").map(|b| a + 2 + b))) {
        out = format!("{}<strong>{}</strong>{}", &out[..a], &out[a + 2..b], &out[b + 2..]);
    }
    out = pair_html(&pair_html(&out, "~~", "s"), "*", "em");
    while let Some(i) = out.find("](") {
        let Some(s0) = out[..i].rfind('[') else { break };
        let Some(e) = out[i..].find(')').map(|e| i + e) else { break };
        let (text, url) = (out[s0 + 1..i].to_string(), out[i + 2..e].to_string());
        let rep = if (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(char::is_whitespace) { format!("<a href=\"{url}\" style=\"color:#576b95\">{text}</a>") } else { text };
        out = format!("{}{rep}{}", &out[..s0], &out[e + 1..]);
    }
    for (i, c) in code.iter().enumerate() {
        out = out.replace(&format!("\u{2}{i}\u{2}"), &format!("<code style=\"background:#f2f4f3;padding:1px 4px;border-radius:3px;font-size:.92em\">{c}</code>"));
    }
    out
}

/// 接在上一个列表项里面（补充说明、引用、代码块）；前面不是列表项就直接放
fn into_item(out: &mut String, h: &str) {
    let li = out.ends_with("</li>");
    if li {
        out.truncate(out.len() - 5);
    }
    out.push_str(h);
    if li {
        out.push_str("</li>");
    }
}

/// 还没收尾的代码块或卡片（```卡片 <类型>）
struct Fence {
    mark: String,
    card: Option<String>,
    pad: usize,
    /// 里面又套着几个没收尾的代码块
    deep: usize,
    body: Vec<String>,
}

/// 代码块：公众号编辑器不认换行和连着的空格，导出时换成 <br> 和不断行空格；成品页照原样，复制出来还是原文
fn fence_html(out: &mut String, f: &Fence, edit: bool) {
    if let Some(kind) = &f.card {
        return out.push_str(&card_html(kind, &f.body));
    }
    let t = f.body.iter().map(|l| esc(&l[l.bytes().take_while(|b| *b == b' ').count().min(f.pad)..])).collect::<Vec<_>>().join("\n");
    let t = if edit { t } else { t.replace("  ", "&nbsp; ").replace('\n', "<br>") };
    let gap = if out.ends_with("</li>") { "8px 0" } else { "20px 16px" };
    into_item(out, &format!("<section style=\"margin:{gap};padding:14px 16px;border-radius:8px;background:#f5f6f7;text-indent:0\"><pre style=\"margin:0;font-family:Consolas,Menlo,monospace;font-size:13px;line-height:22px;letter-spacing:0;word-spacing:0;white-space:pre-wrap;word-break:break-word;color:#1f2a25\">{t}</pre></section>"));
}

/// 公众号：Markdown → 带内联样式的 HTML（粘进公众号编辑器样式不丢）。
/// 版式同 nuttle-article（稿）：主色 #009874、正文 16/32、小标题左竖条、强调绿色粗体；
/// `> 句子` 是金句（三行以内；更长的、带列表或代码的是引文，照正文排、左边一条线），`> 【注】` 灰色注释框，`> 【配图】` / `△ 图` 是配图位，```卡片 <类型> 块画成卡片
pub fn to_wechat(md: &str) -> String {
    to_wechat_with(md, &|_| None)
}

/// 正文里单独一行 `![说明](文件名)` 引用这篇发布物料里的图片 / 视频（文件名对 media 的 file 或原名 name）：
/// 本机预览给出地址就原地显示；复制到公众号给不出（本机地址外面打不开）就照配图位画；分享链接把文件加密传官网（share_links.rs）（成品能插图）
pub fn media_url(id: i64, media: &Value) -> impl Fn(&str) -> Option<String> + '_ {
    move |src: &str| {
        let m = media.as_array()?.iter().rev().find(|x| x["file"] == src || x["name"] == src)?;
        let f = m["file"].as_str()?;
        let enc: String = f.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        Some(format!("/api/pieces/media?id={id}&file={enc}"))
    }
}

pub fn to_wechat_with(md: &str, img: &dyn Fn(&str) -> Option<String>) -> String {
    render(md, img, false)
}

/// 成品页阅读用：同一份排版，表格每行多带正文里的行号（data-l），界面据此就地改单元格、加行加列
pub fn to_preview(md: &str, img: &dyn Fn(&str) -> Option<String>) -> String {
    render(md, img, true)
}

/// 表格里的状态胶囊 [文字]：颜色按词义定，也可写明 [绿:…] [红:…] [黄:…] [蓝:…] [灰:…]。s 已转义
fn pill_html(s: &str) -> String {
    const TONE: [(&str, &str, &str); 5] = [("绿", "#e6f5ef", "#00735a"), ("红", "#fdecea", "#b3261e"), ("黄", "#fdf3e0", "#8a5a12"), ("蓝", "#e8f0fe", "#1a56b0"), ("灰", "#eef1f0", "#55615c")];
    let (tone, text) = match s.split_once([':', '：']) {
        Some((k, v)) if TONE.iter().any(|x| x.0 == k.trim()) && !v.trim().is_empty() => (k.trim(), v.trim()),
        _ => ("", s.trim()),
    };
    let low = text.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| low.contains(w));
    let is = |ws: &[&str]| ws.contains(&low.as_str());
    let tone = if !tone.is_empty() {
        tone
    } else if has(&["失败", "拒", "风险", "错", "不", "未", "放下", "放弃", "停", "否", "过期", "逾期", "阻", "无效", "取消"]) || is(&["no", "fail", "failed", "error", "rejected", "blocked", "canceled", "cancelled", "expired"]) {
        "红"
    } else if has(&["待", "备选", "进行", "注意", "观望", "部分", "暂", "处理中"]) || is(&["pending", "warn", "warning", "in progress", "partial", "draft", "trial"]) {
        "黄"
    } else if has(&["成功", "生效", "通过", "完成", "可以", "推荐", "是", "正常", "已"]) || is(&["ok", "yes", "done", "success", "succeeded", "active", "paid", "pass", "passed", "live"]) {
        "绿"
    } else {
        "灰"
    };
    let (_, bg, fg) = TONE.iter().find(|x| x.0 == tone).unwrap();
    format!("<span style=\"display:inline-block;padding:0 8px;border-radius:10px;background:{bg};color:{fg};font-size:12px;line-height:20px;font-weight:700;letter-spacing:0;white-space:nowrap\">{text}</span>")
}

/// 单元格：行内排版 + [文字] 胶囊（纯数字的 [1] 是脚注、[ ] [x] 是勾选，不算）+ <br> 换行，换行后的字变小变淡（主副两行）
fn cell_html(c: &str) -> String {
    let mut h = inline_html(c).replace("&lt;br/&gt;", "&lt;br&gt;").replace("&lt;br /&gt;", "&lt;br&gt;");
    let mut out = String::new();
    while let Some(a) = h.find('[') {
        let Some(b) = h[a..].find(']').map(|b| a + b) else { break };
        let inner = h[a + 1..b].to_string();
        let n = inner.chars().count();
        if n > 16 || inner.trim().is_empty() || inner == "x" || inner.contains(['[', '<']) || inner.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&h[..=a]);
            h = h[a + 1..].to_string();
            continue;
        }
        out.push_str(&h[..a]);
        out.push_str(&pill_html(&inner));
        h = h[b + 1..].to_string();
    }
    out.push_str(&h);
    match out.split_once("&lt;br&gt;") {
        Some((a, b)) => format!("{a}<br><span style=\"font-size:12px;line-height:18px;color:#7a8a83;font-weight:400\">{}</span>", b.replace("&lt;br&gt;", "<br>")),
        None => out,
    }
}

/// 这一格是不是数（带千分位、货币符号、% 万 k 这类单位，「90 / 1,881」也算）；空着或一个横杠 = None，不影响这一列的判断
fn cell_num(s: &str) -> Option<bool> {
    let t = s.trim();
    if t.is_empty() || matches!(t, "-" | "—" | "–" | "/") {
        return None;
    }
    let t = t.trim_start_matches("US").trim_start_matches(['$', '¥', '￥', '€', '£', '+', '-', '~', '≈', '<', '>']).trim_end_matches("USD").trim();
    let t = t.trim_end_matches(|c: char| "%％万亿kKwWmM元天个次条人倍秒分+".contains(c)).trim();
    Some(t.chars().any(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | ' ' | '/')))
}

/// 表格：数字列右对齐（分隔行写了 :-- / --: / :-: 的照写的来）；一行里有一格以「! 」开头就整行高亮；列多时横向滚动
fn table_html(out: &mut String, rows: &mut Vec<(usize, Vec<String>)>, align: &mut Vec<char>, edit: bool) {
    const C: &str = "#009874";
    if rows.is_empty() {
        align.clear();
        return;
    }
    let n = rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
    let al: Vec<&str> = (0..n).map(|j| match align.get(j) {
        Some('r') => "right",
        Some('c') => "center",
        Some('l') => "left",
        _ => {
            let col: Vec<Option<bool>> = rows[1..].iter().map(|r| cell_num(r.1.get(j).map(|s| s.as_str()).unwrap_or(""))).collect();
            if j > 0 && col.contains(&Some(true)) && !col.contains(&Some(false)) { "right" } else { "left" }
        }
    }).collect();
    // 每列最长的一行有几个字（行内记号不算）：短列不折行；第一列是长句时照常折行，否则别的列会被挤成一个字宽
    let len: Vec<usize> = (0..n).map(|j| rows.iter().filter_map(|r| r.1.get(j)).flat_map(|c| c.split("<br>")).map(|l| l.chars().filter(|c| !"*`[]! ".contains(*c)).count()).max().unwrap_or(0)).collect();
    // 长文字的列给个最小宽度：列多、或旁边有不折行的短列时，宁可横向滚动，也不把一句话挤成一竖条
    let wide: Vec<u32> = (0..n).map(|j| if !rows[1..].iter().any(|r| r.1.get(j).is_some_and(|c| c.chars().count() > 24)) { 0 } else if n >= 5 { 220 } else if len[1..].iter().any(|&k| k <= 8) { 140 } else { 0 }).collect();
    out.push_str(&format!("<section{} style=\"margin:20px 16px;overflow-x:auto\"><table style=\"width:100%;margin:0;border-collapse:collapse;font-size:14px;line-height:24px;letter-spacing:0.5px;color:#1a1a1a\">", if edit { " data-tb" } else { "" }));
    for (i, (ln, r)) in rows.iter().enumerate() {
        out.push_str(&if edit { format!("<tr data-l=\"{ln}\">") } else { "<tr>".to_string() });
        let hi = i > 0 && r.iter().any(|c| c.starts_with("! "));
        for (j, c) in r.iter().enumerate() {
            let ta = al[j];
            let nw = if len[j] <= 12 && j == 0 || len[j] <= 8 && j > 0 && ta != "right" { "white-space:nowrap;" } else if j == 0 { "min-width:140px;" } else { "" };
            let c = c.strip_prefix("! ").filter(|_| hi).unwrap_or(c);
            if i == 0 {
                out.push_str(&format!("<th style=\"{nw}padding:8px 10px;background:{C};color:#fff;font-weight:700;text-align:{ta};border:0\">{}</th>", cell_html(c)));
            } else {
                let num = if ta == "right" { ";white-space:nowrap;font-variant-numeric:tabular-nums" } else { "" };
                let bg = if hi { ";background:#fff7ea" } else { "" };
                let num = if wide[j] > 0 { format!("{num};min-width:{}px", wide[j]) } else { num.to_string() };
                out.push_str(&format!("<td style=\"{nw}padding:8px 10px;border:0;border-bottom:1px solid #e3e6ea;vertical-align:top;text-align:{ta}{num}{bg}\">{}</td>", cell_html(c)));
            }
        }
        out.push_str("</tr>");
    }
    out.push_str("</table></section>");
    rows.clear();
    align.clear();
}

fn render(md: &str, img: &dyn Fn(&str) -> Option<String>, edit: bool) -> String {
    const C: &str = "#009874";
    const BODY: &str = "font-size:16px;line-height:32px;letter-spacing:1px;word-spacing:1px;color:#1a1a1a;";
    let p = format!("margin:20px 16px;{BODY}");
    let mut out = String::new();
    let (mut list, mut quote, mut rows, mut align) = (false, Vec::<String>::new(), Vec::<(usize, Vec<String>)>::new(), Vec::<char>::new());
    let mut fence: Option<Fence> = None;
    // gap：上面隔了空行；ind：各层列表从第几格开始
    let (mut gap, mut ind) = (false, Vec::<usize>::new());
    let slot = |t: &str| format!("<section style=\"margin:24px 16px;padding:1.6em 0;border-top:1px solid #e3e6ea;border-bottom:1px solid #e3e6ea;text-align:center\"><p style=\"margin:0;font-size:14px;line-height:1.7;color:#9aa0a8\">▢ {}</p></section>", inline_html(t.trim()));
    let flush = |out: &mut String, quote: &mut Vec<String>| {
        if quote.is_empty() {
            return;
        }
        let first = quote[0].clone();
        if let Some(t) = first.strip_prefix("【配图】") {
            out.push_str(&slot(t));
        } else if let Some(t) = first.strip_prefix("【图").and_then(|r| r.split_once('】')).map(|(_, c)| c) {
            out.push_str(&slot(t));
        } else if let Some((kind, title)) = first.strip_prefix("[!").and_then(|r| r.split_once(']')) {
            // 提示条 `> [!结论] 标题`（GitHub 的写法）：结论 / 提示 绿，注意 黄，风险 红，其余灰；没写标题就用类型那个词
            let (bg, fg) = match kind.trim().to_lowercase().as_str() {
                "结论" | "提示" | "建议" | "tip" | "important" => ("#f4faf7", C),
                "注意" | "警告" | "warning" => ("#fdf6ea", "#8a5a12"),
                "风险" | "危险" | "caution" => ("#fdf1f0", "#b3261e"),
                _ => ("#f5f6f7", "#55615c"),
            };
            let head = if title.trim().is_empty() { esc(kind.trim()) } else { inline_html(title.trim()) };
            let rest: Vec<String> = quote[1..].iter().filter(|x| !x.is_empty()).map(|x| inline_html(x.trim())).collect();
            let body = if rest.is_empty() { String::new() } else { format!("<p style=\"margin:4px 0 0;font-size:15px;line-height:1.8;color:#1f2a25\">{}</p>", rest.join("<br>")) };
            out.push_str(&format!("<section style=\"margin:24px 16px;padding:14px 16px;border-radius:8px;background:{bg}\"><p style=\"margin:0;font-size:16px;line-height:1.6;font-weight:700;color:{fg}\">{head}</p>{body}</section>"));
        } else if let Some(t) = first.strip_prefix("【注】") {
            let rest: Vec<String> = std::iter::once(t).chain(quote[1..].iter().map(|x| x.as_str())).filter(|x| !x.is_empty()).map(|x| inline_html(x.trim())).collect();
            out.push_str(&format!("<section style=\"margin:10px 16px 30px;padding:10px;border-radius:3px;background:#f8f8f8\"><p style=\"margin:0;font-size:14px;line-height:28px;letter-spacing:1px;color:#333\">{}</p></section>", rest.join("<br>")));
        } else if quote.iter().filter(|x| !x.is_empty()).count() > 3
            || quote.iter().any(|x| ["- ", "* ", "#", "```", "~~~", "|"].iter().any(|k| x.starts_with(k)) || x.split_once(". ").is_some_and(|(n, _)| (1..4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())))
        {
            // 表格不带行号：引文里的行号和正文对不上，不能就地改
            out.push_str(&format!("<blockquote style=\"margin:24px 16px;padding:0;border:0;border-left:3px solid #d5dbd8\">{}</blockquote>", render(&quote.join("\n"), img, false)));
        } else {
            let lines: Vec<String> = quote.iter().filter(|x| !x.is_empty()).map(|x| inline_html(x.trim())).collect();
            out.push_str(&format!("<blockquote style=\"margin:32px 24px;padding:1em 0;border:0;border-top:1px solid {C};border-bottom:1px solid {C};text-align:center;font-size:17px;line-height:1.8;letter-spacing:1px;color:#1a1a1a;font-weight:bold\">{}</blockquote>", lines.join("<br>")));
        }
        quote.clear();
    };
    for (ln, line) in md.lines().enumerate() {
        let l = line.trim_end();
        let t = l.trim_start_matches([' ', '\t']);
        let at: usize = l[..l.len() - t.len()].bytes().map(|b| if b == b'\t' { 4 } else { 1 }).sum();
        let run = t.bytes().take_while(|b| matches!(b, b'`' | b'~') && *b == t.as_bytes()[0]).count();
        let info = if run > 2 && !t[run..].contains('`') { Some(t[run..].trim()) } else { None };
        if let Some(f) = fence.as_mut() {
            // 里面再开的代码块带着语言名，光秃秃的记号先给它收尾（AI 常把一整段 Markdown 连同里面的代码块再包一层）
            let info = info.filter(|_| t.starts_with(&f.mark));
            if info == Some("") && f.deep == 0 {
                fence_html(&mut out, f, edit);
                fence = None;
            } else {
                f.deep = if info == Some("") { f.deep - 1 } else { f.deep + info.is_some() as usize };
                f.body.push(l.to_string());
            }
            continue;
        }
        let li = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).map(|x| ("•".to_string(), x)).or_else(|| {
            let d = t.chars().take_while(|c| c.is_ascii_digit()).count();
            (d > 0 && d < 4 && t[d..].starts_with(". ")).then(|| (format!("{}.", &t[..d]), &t[d + 2..]))
        });
        if !t.starts_with('|') {
            table_html(&mut out, &mut rows, &mut align, edit);
        }
        if !t.starts_with('>') {
            flush(&mut out, &mut quote);
        }
        if t.is_empty() {
            gap = true;
            continue;
        }
        // 缩进的行归上一项；空行之后又顶格写的，另起一段
        let sub = list && at > 1;
        if list && !sub && (gap || li.is_none()) {
            out += "</ul>";
            list = false;
        }
        gap = false;
        if t.starts_with('|') {
            let cells: Vec<String> = l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect();
            if !cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':')) {
                rows.push((ln, cells));
            } else if rows.len() == 1 {
                align = cells.iter().map(|c| match (c.starts_with(':'), c.ends_with(':')) { (true, true) => 'c', (false, true) => 'r', (true, false) => 'l', _ => ' ' }).collect();
            }
            continue;
        }
        // 连续的引用行合成一个，中间的空行不单独成框；写在列表项下面的，接在那一项里
        if let Some(q) = t.strip_prefix('>') {
            if sub && !q.trim().is_empty() {
                let q = q.trim();
                let h = match (q.strip_prefix("- "), q.strip_prefix('#')) {
                    (Some(x), _) => format!("• {}", inline_html(x)),
                    (_, Some(x)) => format!("<strong>{}</strong>", inline_html(x.trim_start_matches('#').trim())),
                    _ => inline_html(q),
                };
                into_item(&mut out, &format!("<span style=\"display:block;padding-left:12px;border-left:2px solid #d5dbd8;text-indent:0;color:#55615c\">{h}</span>"));
            } else if !sub && !(quote.is_empty() && q.trim().is_empty()) {
                quote.push(q.strip_prefix(' ').unwrap_or(q).to_string());
            }
            continue;
        }
        if let Some(info) = info {
            fence = Some(Fence { mark: t[..run].to_string(), card: info.strip_prefix("卡片").map(|k| k.trim().to_string()), pad: at, deep: 0, body: vec![] });
            continue;
        }
        // 分隔线（补：分享页 / 公众号排版里 --- 原样露出三个横杠）
        if matches!(l.trim(), "---" | "***" | "___") {
            out += "<hr style=\"margin:32px 16px;border:0;border-top:1px solid #e5e7eb\">";
            continue;
        }
        if let Some(h) = ["#### ", "##### ", "###### "].iter().find_map(|k| l.strip_prefix(k)) {
            out += &format!("<h5 style=\"margin:24px 16px 12px;font-size:16px;line-height:28px;font-weight:700;letter-spacing:1px;color:#3e3e3e\">{}</h5>", inline_html(h));
        } else if let Some(h) = l.strip_prefix("### ") {
            out += &format!("<h4 style=\"margin:32px 16px 16px;padding:0 0 0 12px;border-left:4px solid {C};font-size:17px;line-height:28px;font-weight:700;letter-spacing:1px;color:#3e3e3e\">{}</h4>", inline_html(h));
        } else if let Some(h) = l.strip_prefix("## ") {
            out += &format!("<h3 style=\"margin:40px 16px 24px;padding:0 0 0 15px;border-left:6px solid {C};font-size:20px;line-height:30px;font-weight:700;letter-spacing:1px;color:#3e3e3e\">{}</h3>", inline_html(h));
        } else if let Some(h) = l.strip_prefix("# ") {
            out += &format!("<h2 style=\"margin:24px 16px 16px;font-size:22px;line-height:1.5;font-weight:700;color:#1a1a1a\">{}</h2>", inline_html(h));
        } else if let Some((m, x)) = li {
            if !list {
                out += "<ul style=\"margin:20px 16px;padding:0;list-style:none\">";
                list = true;
                ind = vec![at];
            }
            while ind.len() > 1 && at < ind[ind.len() - 1] {
                ind.pop();
            }
            if at > ind[ind.len() - 1] + 1 {
                ind.push(at);
            }
            let (m, x) = [("[ ] ", "□"), ("[x] ", "✓"), ("[X] ", "✓")].iter().find_map(|(k, m)| x.strip_prefix(k).map(|x| (m.to_string(), x))).unwrap_or((if ind.len() > 1 && m == "•" { "◦".into() } else { m }, x));
            let left = if ind.len() > 1 { format!("margin-left:{:.1}em;", 1.4 * (ind.len() - 1) as f32) } else { String::new() };
            out += &format!("<li style=\"display:block;margin:8px 0;{left}padding-left:1.4em;text-indent:-1.4em;{BODY}\"><span style=\"display:inline-block;width:1.4em;text-indent:0;color:{C};font-weight:700\">{m}</span>{}</li>", inline_html(x));
        } else if let Some((alt, src)) = l.trim().strip_prefix("![").and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once("](")) {
            out += &match img(src.trim()) {
                Some(u) => {
                    let u = esc(&u);
                    let media = if [".mp4", ".mov", ".m4v", ".webm"].iter().any(|e| src.to_lowercase().ends_with(e)) {
                        format!("<video controls preload=\"metadata\" src=\"{u}\" style=\"display:block;width:100%;border-radius:4px\"></video>")
                    } else {
                        format!("<img src=\"{u}\" alt=\"{}\" style=\"display:block;width:100%;border-radius:4px\">", esc(alt))
                    };
                    let cap = if alt.trim().is_empty() { String::new() } else { format!("<figcaption style=\"margin-top:8px;font-size:13px;line-height:1.6;color:#9aa0a8;text-align:center\">{}</figcaption>", inline_html(alt.trim())) };
                    format!("<figure style=\"margin:24px 16px\">{media}{cap}</figure>")
                }
                None => slot(if alt.trim().is_empty() { src } else { alt }),
            };
        } else if let Some(t) = l.strip_prefix("△ 图").map(|r| r.trim_start_matches(|c: char| c != '：' && c != ':').trim_start_matches(['：', ':'])) {
            out += &slot(t);
        } else if sub {
            into_item(&mut out, &format!("<span style=\"display:block;text-indent:0\">{}</span>", inline_html(t)));
        } else {
            out += &format!("<p style=\"{p}\">{}</p>", inline_html(l));
        }
    }
    if let Some(f) = fence.take() {
        fence_html(&mut out, &f, edit);
    }
    table_html(&mut out, &mut rows, &mut align, edit);
    if list {
        out += "</ul>";
    }
    flush(&mut out, &mut quote);
    out.replace("<strong>", &format!("<strong style=\"color:{C};font-weight:700\">"))
}

/// 卡片里「名：值」一行。冒号全角半角都行；半角后面没空格的，前面得是卡片自己的几个名字才拆，网址和「12:30」不拆
fn card_kv(l: &str) -> Option<(&str, &str)> {
    let own = |k: &str| matches!(k, "标题" | "单位" | "列" | "出处" | "原话" | "从" | "到" | "说明") || ["数 ", "左 ", "右 "].iter().any(|p| k.starts_with(p));
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    l.match_indices([':', '：'])
        .find(|&(i, c)| c == "：" || !(digit(l[..i].chars().last()) && digit(l[i + 1..].chars().next())))
        .map(|(i, c)| (l[..i].trim(), l[i + c.len()..].trim()))
        .filter(|(k, _)| own(k))
        .or_else(|| l.split_once('：').or_else(|| l.split_once(": ")).map(|(k, v)| (k.trim(), v.trim())))
}

/// ```卡片 <类型> 块（样式同 nuttle-article 的卡片模板）：引用、数字、三个数、对照、清单；认不出的类型原样放进灰框
fn card_html(kind: &str, lines: &[String]) -> String {
    if matches!(kind, "走势" | "柱状" | "占比") {
        if let Some(h) = chart_html(kind, lines) {
            return h;
        }
    }
    let (mut kv, mut cols, mut groups): (Vec<(String, String)>, Vec<(String, String)>, Vec<(String, Vec<String>)>) = (vec![], vec![], vec![]);
    enum Last { Kv, Col, Item, None }
    let mut last = Last::None;
    for raw in lines {
        let l = raw.trim();
        if l.is_empty() {
            continue;
        }
        if let Some(g) = l.strip_prefix("组 ") {
            groups.push((g.trim_end_matches(['：', ':']).trim().to_string(), vec![]));
            last = Last::None;
        } else if let Some(i) = l.strip_prefix("- ").filter(|_| !groups.is_empty()) {
            groups.last_mut().unwrap().1.push(i.to_string());
            last = Last::Item;
        } else if let Some((k, v)) = card_kv(l) {
            if let Some(h) = k.strip_prefix("左 ").or_else(|| k.strip_prefix("右 ")).or_else(|| k.strip_prefix("数 ")) {
                cols.push((h.trim().to_string(), v.to_string()));
                last = Last::Col;
            } else {
                kv.push((k.to_string(), v.to_string()));
                last = Last::Kv;
            }
        } else {
            match last {
                Last::Kv => kv.last_mut().unwrap().1.push_str(&format!("\n{l}")),
                Last::Col => cols.last_mut().unwrap().1.push_str(&format!("\n{l}")),
                Last::Item => groups.last_mut().unwrap().1.last_mut().unwrap().push_str(&format!(" {l}")),
                Last::None => kv.push((String::new(), l.to_string())),
            }
        }
    }
    let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1.as_str()).unwrap_or("");
    let br = |s: &str| s.lines().map(inline_html).collect::<Vec<_>>().join("<br>");
    let one = |k: &str, t: String| if t.is_empty() { String::new() } else { tpl(k, &[("text", t)]) };
    let title = |k: &str| ("title", one(k, inline_html(get("标题"))));
    let source = |k: &str| ("source", one(k, inline_html(get("出处"))));
    match kind {
        "引用" => tpl("quote", &[("text", br(get("原话"))), source("source-line")]),
        "数字" => tpl("number", &[("from", inline_html(get("从"))), ("to", inline_html(get("到"))), ("label", br(get("说明"))), source("source-line")]),
        // 几个都行（「数字卡」是同一种）；说明的第二行起是小字补充
        "三个数" | "数字卡" => tpl("stats", &[title("title"), ("cells", cols.iter().map(|(n, l)| {
            let (a, b) = l.split_once('\n').unwrap_or((l.as_str(), ""));
            let sub = if b.is_empty() { String::new() } else { format!("<br><span style=\"font-size:12px;color:#009874\">{}</span>", br(b)) };
            // 数字长（「4,910 / 76.3万」）就缩字号，不让它在窄格子里断成三行
            let size = match n.chars().count() { 0..=5 => "34", 6..=8 => "26", _ => "20" };
            tpl("stat", &[("size", size.to_string()), ("n", inline_html(n)), ("text", format!("{}{sub}", inline_html(a)))])
        }).collect()), source("source")]),
        "对照" => tpl("compare", &[title("title"), ("cols", cols.iter().enumerate().map(|(i, (h, b))| tpl("col", &[("head", one(if i == 0 { "head-good" } else { "head" }, inline_html(h))), ("text", br(b))])).collect()), source("source")]),
        "清单" => tpl("checklist", &[title("title-big"), ("groups", groups.iter().map(|(h, items)| tpl("group", &[("head", one("head-good", inline_html(h))), ("items", items.iter().map(|i| tpl("item", &[("text", inline_html(i))])).collect())])).collect()), source("source")]),
        _ => tpl("plain", &[title("title"), ("text", lines.iter().map(|l| inline_html(l)).collect::<Vec<_>>().join("<br>")), source("source")]),
    }
}

// ── 图表卡片：```卡片 走势 / 柱状 / 占比，画成内联 SVG（阅读、分享页、公众号同一份；
// 复制到公众号时界面把 SVG 转成图片）。写法：标题：/ 单位：/ 出处：/ 列：名 | 系列… ，数据行「名 | 数 | 数」。
// 颜色跟文章配图同一套（别另搞一套）：品牌绿、橡果、薄荷、深橡果（dataviz 校验过：相邻色弱 ΔE ≥ 8.2，
// 橡果和薄荷对白底 < 3:1，所以每个图都带数值标签 / 图例）；折线同配图用平滑曲线，只有一条时下面铺一层渐变；
// 最多 4 个系列，占比多于 4 块的并成「其他」。
const PAL: [&str; 4] = ["#009874", "#D49242", "#5AC99A", "#9A5F1F"];
const INK: &str = "#1f2a25";
const MUTE: &str = "#7a8a83";
const GRID: &str = "#e6ece9";

fn chart_num(s: &str) -> f64 {
    s.trim().trim_end_matches(['%', '％']).replace([',', '，', ' '], "").parse().unwrap_or(f64::NAN)
}

fn chart_fmt(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if (v - v.round()).abs() < 1e-9 {
        let s = (v.round() as i64).abs().to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        return if v < 0.0 { format!("-{out}") } else { out };
    }
    format!("{v:.1}").trim_end_matches('0').trim_end_matches('.').to_string()
}

/// 纵轴：步长取 1 / 2 / 5 × 10ⁿ（10 以上也可 2.5 × 10ⁿ），最多 5 格，小于 1 的步长只在数据有小数时用；回 (上限, 格数)
fn chart_axis(m: f64, frac: bool) -> (f64, usize) {
    if !(m > 0.0) {
        return (1.0, 1);
    }
    let raw = m / 5.0;
    let p = 10f64.powf(raw.log10().floor());
    let mut step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|k| k * p).filter(|v| (*v - 2.5 * p).abs() > 1e-12 || p >= 10.0).find(|v| *v >= raw - 1e-12).unwrap_or(10.0 * p);
    if !frac {
        step = step.max(1.0);
    }
    let n = ((m / step) - 1e-9).ceil().max(1.0) as usize;
    (n as f64 * step, n)
}

/// 汉字算一个宽，ASCII 算半个（估标签占多宽）
fn chart_w(s: &str) -> f64 {
    s.chars().map(|c| if c.is_ascii() { 0.58 } else { 1.0 }).sum()
}

fn chart_cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// 单调三次曲线（Fritsch–Carlson）：平滑但不冲出相邻两点之间，0 不会画到 0 以下
fn chart_smooth(p: &[(f64, f64)]) -> String {
    let n = p.len();
    let mut out = format!("M{:.1},{:.1}", p[0].0, p[0].1);
    if n < 2 {
        return out;
    }
    let d: Vec<f64> = (0..n - 1).map(|i| (p[i + 1].1 - p[i].1) / (p[i + 1].0 - p[i].0)).collect();
    let mut t: Vec<f64> = (0..n).map(|i| if i == 0 { d[0] } else if i == n - 1 { d[n - 2] } else if d[i - 1] * d[i] <= 0.0 { 0.0 } else { (d[i - 1] + d[i]) / 2.0 }).collect();
    for i in 0..n - 1 {
        if d[i] == 0.0 {
            t[i] = 0.0;
            t[i + 1] = 0.0;
            continue;
        }
        let (a, b) = (t[i] / d[i], t[i + 1] / d[i]);
        let q = a * a + b * b;
        if q > 9.0 {
            let k = 3.0 / q.sqrt();
            t[i] = k * a * d[i];
            t[i + 1] = k * b * d[i];
        }
    }
    for i in 0..n - 1 {
        let h = (p[i + 1].0 - p[i].0) / 3.0;
        out += &format!(" C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}", p[i].0 + h, p[i].1 + t[i] * h, p[i + 1].0 - h, p[i + 1].1 - t[i + 1] * h, p[i + 1].0, p[i + 1].1);
    }
    out
}

fn chart_html(kind: &str, lines: &[String]) -> Option<String> {
    let (mut title, mut unit, mut src, mut head) = (String::new(), String::new(), String::new(), Vec::<String>::new());
    let mut rows: Vec<(String, Vec<f64>)> = vec![];
    let split = |s: &str| s.split(['|', '｜']).map(|x| x.trim().to_string()).collect::<Vec<_>>();
    for l in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        match card_kv(l) {
            Some(("标题", v)) => title = v.to_string(),
            Some(("单位", v)) => unit = v.to_string(),
            Some(("出处", v)) => src = v.to_string(),
            Some(("列", v)) => head = split(v),
            _ if l.contains('|') || l.contains('｜') => {
                let c = split(l);
                rows.push((c[0].clone(), c[1..].iter().map(|x| chart_num(x)).collect()));
            }
            _ => {}
        }
    }
    rows.retain(|(_, v)| v.iter().any(|x| x.is_finite()));
    if rows.is_empty() {
        return None;
    }
    let k = rows.iter().map(|r| r.1.len()).max().unwrap_or(1).clamp(1, 4);
    let names: Vec<String> = (0..k).map(|i| head.get(i + 1).cloned().unwrap_or_else(|| if k == 1 { "数值".into() } else { format!("系列 {}", i + 1) })).collect();
    let val = |r: &(String, Vec<f64>), i: usize| r.1.get(i).copied().unwrap_or(f64::NAN);
    let tip = |x: &str, i: usize, v: f64| esc(&format!("{x} · {} {}{unit}", names[i], chart_fmt(v)));
    let text = |x: f64, y: f64, anchor: &str, size: u32, fill: &str, weight: u32, s: &str| {
        format!("<text x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"{anchor}\" font-size=\"{size}\" font-weight=\"{weight}\" fill=\"{fill}\">{}</text>", esc(s))
    };
    let legend = |items: &[(String, &str)]| -> String {
        let s: String = items.iter().map(|(n, c)| format!("<span style=\"display:inline-block;margin:0 14px 4px 0;font-size:13px;color:#3f4a45\"><span style=\"display:inline-block;width:10px;height:10px;margin-right:6px;border-radius:2px;background:{c};vertical-align:-1px\"></span>{}</span>", esc(n))).collect();
        format!("<p style=\"margin:0 0 8px;line-height:1.6\">{s}</p>")
    };
    let frac = rows.iter().flat_map(|r| r.1.iter()).any(|v| v.is_finite() && (v - v.round()).abs() > 1e-9);
    let grid = |x0: f64, x1: f64, y: &dyn Fn(f64) -> f64, ymax: f64, gn: usize| -> String {
        (0..=gn).map(|g| {
            let v = ymax * g as f64 / gn as f64;
            format!("<line x1=\"{x0}\" x2=\"{x1}\" y1=\"{:.1}\" y2=\"{:.1}\" stroke=\"{GRID}\" stroke-width=\"1\"/>", y(v), y(v)) + &text(x0 - 8.0, y(v) + 4.0, "end", 12, MUTE, 400, &chart_fmt(v))
        }).collect()
    };
    let mut lg = String::new();
    let (w, h, body) = match kind {
        "走势" => {
            let (w, h, l, r, t, b) = (640.0, 260.0, 48.0, if k > 1 { 104.0 } else { 64.0 }, 14.0, 30.0);
            let n = rows.len();
            let (ymax, gn) = chart_axis(rows.iter().flat_map(|r| r.1.iter().copied()).filter(|v| v.is_finite()).fold(0.0, f64::max), frac);
            let x = |i: usize| if n == 1 { (l + w - r) / 2.0 } else { l + i as f64 * (w - l - r) / (n - 1) as f64 };
            let y = |v: f64| t + (1.0 - v / ymax) * (h - t - b);
            let mut s = grid(l, w - r, &y, ymax, gn);
            // 横轴最多写 7 个：等距取，最后一个一定写；离上一个太近就把上一个换成最后一个，免得叠字
            let step = n.div_ceil(7).max(1);
            let mut xs: Vec<usize> = (0..n).step_by(step).collect();
            if xs.last() != Some(&(n - 1)) {
                if n - 1 - xs.last().unwrap() < step {
                    xs.pop();
                }
                xs.push(n - 1);
            }
            for i in xs {
                s += &text(x(i), h - 8.0, "middle", 12, MUTE, 400, &chart_cut(&rows[i].0, 8));
            }
            let mut ends: Vec<(f64, f64, String)> = vec![];
            for si in 0..k {
                let c = PAL[si];
                // 空格子把线断开，每段各画一条平滑曲线
                let mut segs: Vec<Vec<(f64, f64)>> = vec![vec![]];
                for (i, row) in rows.iter().enumerate() {
                    let v = val(row, si);
                    if v.is_finite() {
                        segs.last_mut().unwrap().push((x(i), y(v)));
                    } else if !segs.last().unwrap().is_empty() {
                        segs.push(vec![]);
                    }
                }
                for seg in segs.iter().filter(|g| !g.is_empty()) {
                    let d = chart_smooth(seg);
                    if k == 1 && seg.len() > 1 {
                        s += &format!("<path d=\"{d} L{:.1},{:.1} L{:.1},{:.1} Z\" fill=\"{c}\" fill-opacity=\".12\"/>", seg[seg.len() - 1].0, y(0.0), seg[0].0, y(0.0));
                    }
                    s += &format!("<path d=\"{d}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"2.4\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>");
                }
                for (i, row) in rows.iter().enumerate() {
                    let v = val(row, si);
                    if v.is_finite() && (n <= 31 || i == n - 1) {
                        s += &format!("<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" fill=\"{c}\" stroke=\"#fff\" stroke-width=\"2\"><title>{}</title></circle>", x(i), y(v), tip(&row.0, si, v));
                    }
                }
                if let Some((i, v)) = rows.iter().enumerate().rev().map(|(i, r)| (i, val(r, si))).find(|(_, v)| v.is_finite()) {
                    ends.push((x(i) + 8.0, y(v) + 4.0, if k > 1 { format!("{} {}", chart_cut(&names[si], 4), chart_fmt(v)) } else { chart_fmt(v) }));
                }
            }
            ends.sort_by(|a, b| a.1.total_cmp(&b.1));   // 末端数值标签按高度排开，至少隔 14
            for i in 1..ends.len() {
                if ends[i].1 - ends[i - 1].1 < 14.0 {
                    ends[i].1 = ends[i - 1].1 + 14.0;
                }
            }
            for (ex, ey, v) in &ends {
                s += &text(*ex, *ey, "start", 12, INK, 600, v);
            }
            if k > 1 {
                lg = legend(&names.iter().cloned().zip(PAL).collect::<Vec<_>>());
            }
            (w, h, s)
        }
        "柱状" if k == 1 => {
            // 一个系列：横条（中文标签长、排名一眼看清）
            let lw = (rows.iter().map(|r| chart_w(&chart_cut(&r.0, 12))).fold(0.0, f64::max) * 13.0 + 8.0).clamp(40.0, 200.0);
            let (w, rh) = (640.0, 30.0);
            let (x0, x1) = (lw + 8.0, w - 64.0);
            let h = rows.len() as f64 * rh + 6.0;
            let m = rows.iter().map(|r| val(r, 0)).filter(|v| v.is_finite()).fold(0.0, f64::max).max(1e-9);
            let mut s = String::new();
            for (i, row) in rows.iter().enumerate() {
                let v = val(row, 0);
                let yy = 3.0 + i as f64 * rh;
                s += &text(x0 - 8.0, yy + 19.0, "end", 13, INK, 400, &chart_cut(&row.0, 12));
                if !v.is_finite() {
                    continue;
                }
                let bw = (v.max(0.0) / m * (x1 - x0)).max(1.0);
                let (by, bh) = (yy + 6.0, 18.0);
                let d = if bw > 4.0 {
                    format!("M{x0:.1},{by:.1}h{:.1}a4,4 0 0 1 4,4v{:.1}a4,4 0 0 1 -4,4h{:.1}z", bw - 4.0, bh - 8.0, -(bw - 4.0))
                } else {
                    format!("M{x0:.1},{by:.1}h{bw:.1}v{bh:.1}h{:.1}z", -bw)
                };
                s += &format!("<path d=\"{d}\" fill=\"{}\"><title>{}</title></path>", PAL[0], tip(&row.0, 0, v));
                s += &text(x0 + bw + 6.0, yy + 19.0, "start", 12, INK, 600, &format!("{}{unit}", chart_fmt(v)));
            }
            (w, h, s)
        }
        "柱状" => {
            // 多个系列：竖着分组，系列之间留 2px 白缝
            let (w, h, l, r, t, b) = (640.0, 260.0, 48.0, 16.0, 18.0, 30.0);
            let m = rows.len();
            let (ymax, gn) = chart_axis(rows.iter().flat_map(|r| r.1.iter().copied()).filter(|v| v.is_finite()).fold(0.0, f64::max), frac);
            let y = |v: f64| t + (1.0 - v / ymax) * (h - t - b);
            let band = (w - l - r) / m as f64;
            let bw = ((band * 0.7 - 2.0 * (k - 1) as f64) / k as f64).clamp(3.0, 28.0);
            let mut s = grid(l, w - r, &y, ymax, gn);
            let show = m * k <= 12;
            for (ci, row) in rows.iter().enumerate() {
                let cx = l + band * (ci as f64 + 0.5);
                let gx = cx - (bw * k as f64 + 2.0 * (k - 1) as f64) / 2.0;
                for si in 0..k {
                    let v = val(row, si);
                    if !v.is_finite() {
                        continue;
                    }
                    let (bx, top, base) = (gx + si as f64 * (bw + 2.0), y(v.max(0.0)), y(0.0));
                    let bh = (base - top).max(1.0);
                    let d = if bh > 4.0 && bw > 8.0 {
                        format!("M{bx:.1},{base:.1}v{:.1}a4,4 0 0 1 4,-4h{:.1}a4,4 0 0 1 4,4v{:.1}z", -(bh - 4.0), bw - 8.0, bh - 4.0)
                    } else {
                        format!("M{bx:.1},{base:.1}v{:.1}h{bw:.1}v{bh:.1}z", -bh)
                    };
                    s += &format!("<path d=\"{d}\" fill=\"{}\"><title>{}</title></path>", PAL[si], tip(&row.0, si, v));
                    if show {
                        s += &text(bx + bw / 2.0, top - 4.0, "middle", 11, INK, 600, &chart_fmt(v));
                    }
                }
                s += &text(cx, h - 8.0, "middle", 12, MUTE, 400, &chart_cut(&row.0, (band / 13.0).max(2.0) as usize));
            }
            lg = legend(&names.iter().cloned().zip(PAL).collect::<Vec<_>>());
            (w, h, s)
        }
        _ => {
            // 占比：环形图 + 右侧图例（名、数、百分比）；多于 4 块的从第 4 块起并成「其他」
            let mut parts: Vec<(String, f64)> = rows.iter().map(|r| (r.0.clone(), val(r, 0))).filter(|p| p.1.is_finite() && p.1 > 0.0).collect();
            parts.sort_by(|a, b| b.1.total_cmp(&a.1));
            if parts.len() > 4 {
                let rest: f64 = parts[3..].iter().map(|p| p.1).sum();
                parts.truncate(3);
                parts.push(("其他".into(), rest));
            }
            let total: f64 = parts.iter().map(|p| p.1).sum();
            if total <= 0.0 {
                return None;
            }
            let color = |i: usize, n: &str| if n == "其他" && i == 3 { "#b8c2bd" } else { PAL[i] };
            let (cx, cy, ro, ri) = (112.0, 112.0, 96.0, 60.0);
            let h = (parts.len() as f64 * 34.0 + 24.0).max(224.0);
            let mut s = String::new();
            if parts.len() == 1 {
                s += &format!("<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"><title>{}</title></circle>", (ro + ri) / 2.0, PAL[0], ro - ri, tip(&parts[0].0, 0, parts[0].1));
            } else {
                let mut a0 = -std::f64::consts::FRAC_PI_2;
                for (i, (n, v)) in parts.iter().enumerate() {
                    let a1 = a0 + v / total * std::f64::consts::TAU;
                    let large = if a1 - a0 > std::f64::consts::PI { 1 } else { 0 };
                    let p = |r: f64, a: f64| (cx + r * a.cos(), cy + r * a.sin());
                    let ((x0, y0), (x1, y1), (x2, y2), (x3, y3)) = (p(ro, a0), p(ro, a1), p(ri, a1), p(ri, a0));
                    s += &format!("<path d=\"M{x0:.2},{y0:.2}A{ro},{ro} 0 {large} 1 {x1:.2},{y1:.2}L{x2:.2},{y2:.2}A{ri},{ri} 0 {large} 0 {x3:.2},{y3:.2}z\" fill=\"{}\" stroke=\"#fff\" stroke-width=\"2\"><title>{}</title></path>",
                        color(i, n), esc(&format!("{n} {}{unit}（{:.0}%）", chart_fmt(*v), v / total * 100.0)));
                    a0 = a1;
                }
            }
            s += &text(cx, cy + 2.0, "middle", 22, INK, 700, &chart_fmt(total));
            s += &text(cx, cy + 22.0, "middle", 12, MUTE, 400, &if unit.is_empty() { "合计".to_string() } else { format!("合计（{unit}）") });
            let ly0 = (h - parts.len() as f64 * 34.0) / 2.0 + 20.0;
            for (i, (n, v)) in parts.iter().enumerate() {
                let ly = ly0 + i as f64 * 34.0;
                s += &format!("<rect x=\"252\" y=\"{:.1}\" width=\"12\" height=\"12\" rx=\"2\" fill=\"{}\"/>", ly - 11.0, color(i, n));
                s += &text(274.0, ly, "start", 14, INK, 400, &chart_cut(n, 14));
                s += &text(600.0, ly, "end", 14, INK, 600, &format!("{}{unit}", chart_fmt(*v)));
                s += &text(636.0, ly, "end", 13, MUTE, 400, &format!("{:.0}%", v / total * 100.0));
            }
            (640.0, h, s)
        }
    };
    let label = format!("{}：{}，{} 行数据", if title.is_empty() { kind } else { &title }, kind, rows.len());
    let svg = format!("<svg class=\"nt-chart\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" style=\"display:block;width:100%;height:auto\" role=\"img\" aria-label=\"{}\" font-family=\"PingFang SC,Microsoft YaHei,Helvetica Neue,sans-serif\">{body}</svg>", esc(&label));
    let one = |k: &str, t: &str| if t.is_empty() { String::new() } else { tpl(k, &[("text", inline_html(t))]) };
    Some(format!("<section style=\"margin:24px 16px;padding:24px 20px 20px;border-radius:8px;background:#f4faf7\">{}{lg}<section style=\"padding:12px 8px 6px;border-radius:8px;background:#fff\">{svg}</section>{}</section>", one("title", &title), one("source", &src)))
}

/// 卡片模板（assets/article-cards.html，nuttle-article 出图也用这一份）：取 @名字 那段，填 {{键}}
fn tpl(name: &str, vals: &[(&str, String)]) -> String {
    static T: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| include_str!("../../../assets/article-cards.html").split("<!--@").skip(1)
        .filter_map(|s| s.split_once("-->").map(|(k, v)| (k.to_string(), v.trim().to_string()))).collect());
    let mut s = t.get(name).cloned().unwrap_or_default();
    for (k, v) in vals {
        s = s.replace(&format!("{{{{{k}}}}}"), v);
    }
    s
}

/// 一行 Markdown 去掉记号只留文字
fn plain(s: &str) -> String {
    // inline_html 加的标签先去掉，再把转义换回来：反过来做，正文里的「< 100 元」会被当成标签吃掉
    let s = inline_html(s);
    let mut t = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => t.push(c),
            _ => {}
        }
    }
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// 小红书：纯文字，去掉 Markdown 符号，小标题前加「▌」，引用用「」，出处链接只留文字
pub fn to_xhs(md: &str) -> String {
    let mut out: Vec<String> = vec![];
    for line in md.lines() {
        let l = line.trim();
        if l.is_empty() {
            if out.last().is_some_and(|x| !x.is_empty()) {
                out.push(String::new());
            }
            continue;
        }
        if l.starts_with("```") || l.starts_with("~~~") {
            continue;
        }
        let x = if let Some(h) = l.strip_prefix('#').and_then(|h| h.trim_start_matches('#').strip_prefix(' ')) {
            format!("▌{}", plain(h))
        } else if let Some(q) = l.strip_prefix('>') {
            let q = plain(q.trim());
            if q.is_empty() { continue } else { format!("「{q}」") }
        } else if l.starts_with("- ") || l.starts_with("* ") {
            format!("· {}", plain(&l[2..]))
        } else {
            plain(l)
        };
        out.push(x);
    }
    out.join("\n").trim().to_string()
}

/// MCP 给你的 AI：列表 / 一篇的全文与引用
pub fn for_agent(db: &Connection, id: Option<i64>) -> Result<Value, String> {
    match id {
        Some(id) => {
            let mut v = get(db, id)?;
            v.as_object_mut().map(|o| o.remove("versions"));
            Ok(v)
        }
        None => list(db),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;

    #[test]
    fn excerpt_is_plain_text() {
        assert_eq!(super::excerpt("# 标题\n\n> [!结论] 该自建站\n> 做一个**能下单**的店", 80), "该自建站 做一个能下单的店");
        assert_eq!(super::excerpt("![新一集](a.mp4)\n![封面](b.jpg)\n**建议简介**\nShe said.", 80), "建议简介 She said.");
        assert_eq!(super::excerpt("---\n在 [工作台](https://a.b/c?d=1) 选 [未完", 80), "在 工作台 选 [未完");
        assert_eq!(super::excerpt("| | 开着 | 真正用了 |\n|---|---|---|\n| 昨天 | 2 台 | 2 台 |", 80), "开着 · 真正用了 昨天 · 2 台 · 2 台");
        assert!(super::excerpt(&format!("[站点]({}) {}", "x".repeat(200), "字".repeat(200)), 80).starts_with("站点 字"));
    }

    #[test]
    fn same_second_pieces_get_distinct_created() {
        let db = db();
        let a = save(&db, &json!({ "kind": "article", "title": "en", "body": "en" }), "human").unwrap()["id"].as_i64().unwrap();
        let b = save(&db, &json!({ "kind": "article", "title": "zh", "body": "zh" }), "human").unwrap()["id"].as_i64().unwrap();
        let c = |id: i64| db.query_row("SELECT created FROM pieces WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        assert_ne!(c(a), c(b), "同步按类型 + 新建时间认同一篇，同一秒新建的两篇不能撞");
    }

    #[test]
    fn list_only_exposes_source_keys_and_snapshot_numbers() {
        let db = db();
        let refs = json!([{"ref":"nuttle:wechat-local/message/a"}, {"ref":"nuttle:wechat-local/message/b"},
            {"ref":"nuttle:private@site/note/user"}, {"ref":"https://site"}, {"ref":"nuttle:x/note/"}]);
        let id = save(&db, &json!({"kind":"article", "title":"t", "body":"first", "refs":refs}), "human").unwrap()["id"].clone();
        let initial = list(&db).unwrap()["items"][0].clone();
        assert_eq!(initial["platforms"], json!(["wechat-local"]));
        assert_eq!(initial["refs"], 5);
        assert!(initial.get("body").is_none());
        save(&db, &json!({"id":id, "body":"second"}), "agent:rmcp").unwrap();
        let latest = get(&db, id.as_i64().unwrap()).unwrap()["versions"][0]["version"].clone();
        assert!(latest.is_i64());
        assert_eq!(list(&db).unwrap()["items"][0]["version"], latest);
    }

    #[test]
    fn restore_brings_back_refs() {
        let db = db();
        assert_eq!(clean_refs(json!([null, { "ref": "nuttle:x/a/1" }, { "label": "没有 ref" }, "nuttle:y"])), json!([{ "ref": "nuttle:x/a/1" }]));
        let a = json!([{ "ref": "nuttle:x/a/1" }, { "ref": "nuttle:x/a/2" }]);
        let id = save(&db, &json!({ "kind": "assess", "title": "t", "body": "v1", "refs": a }), "agent:bot").unwrap()["id"].as_i64().unwrap();
        save(&db, &json!({ "id": id, "body": "v2", "refs": [{ "ref": "nuttle:x/b/9" }] }), "agent:rmcp").unwrap();
        let v1 = get(&db, id).unwrap()["versions"].as_array().unwrap().iter().find(|v| v["chars"] == 2 && v["by"] == "agent:bot").unwrap()["version"].as_i64().unwrap();
        let p = restore(&db, id, v1).unwrap();
        assert_eq!((p["body"].as_str().unwrap(), &p["refs"]), ("v1", &a));
        // 早先没存引用的版本、正文相同：AI 重写前仍要把当前引用另存一份
        db.execute("UPDATE piece_versions SET refs=NULL WHERE piece_id=?1", [id]).unwrap();
        save(&db, &json!({ "id": id, "body": "rewritten", "refs": [] }), "agent:rmcp").unwrap();
        let vs = get(&db, id).unwrap()["versions"].clone();
        let before = vs.as_array().unwrap().iter().find(|v| v["chars"] == 2 && v["by"] == "agent:rmcp").unwrap()["version"].as_i64().unwrap();
        assert_eq!(restore(&db, id, before).unwrap()["refs"], a);
    }

    #[test]
    fn prune_media_follows_versions() {
        let db = db();
        let base = std::env::temp_dir().join(format!("nuttle-prune-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        for n in ["a.png", "b.png"] { std::fs::write(src.join(n), n).unwrap(); }
        let id = save(&db, &json!({ "kind": "article", "title": "t", "body": "![x](a.png)" }), "human").unwrap()["id"].as_i64().unwrap();
        for n in ["a.png", "b.png"] { add_media(&db, &base, id, &src.join(n).to_string_lossy(), "image").unwrap(); }
        assert_eq!(prune_media(&db, &base, id).unwrap(), 1, "正文和版本都没用过的 b 删掉");
        save(&db, &json!({ "id": id, "body": "无图" }), "human").unwrap();
        assert_eq!(prune_media(&db, &base, id).unwrap(), 0, "旧版本还引用 a 就留着");
        db.execute("DELETE FROM piece_versions WHERE piece_id=?1", [id]).unwrap();
        assert_eq!(prune_media(&db, &base, id).unwrap(), 1, "版本被挤掉后 a 也删");
        assert!(get(&db, id).unwrap()["media"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn media_copies_replaces_and_guards() {
        let db = db();
        let base = std::env::temp_dir().join(format!("nuttle-media-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        for (n, b) in [("a.mp4", "v1"), ("b.mp4", "v22"), ("c.png", "i"), ("d.txt", "x")] {
            std::fs::write(src.join(n), b).unwrap();
        }
        let id = save(&db, &json!({ "kind": "xhs", "title": "t" }), "human").unwrap()["id"].as_i64().unwrap();
        let p = |n: &str| src.join(n).to_string_lossy().to_string();
        add_media(&db, &base, id, &p("a.mp4"), "video").unwrap();
        add_media(&db, &base, id, &p("b.mp4"), "video").unwrap();          // 视频只留一份
        add_media(&db, &base, id, &p("c.png"), "image").unwrap();
        add_media(&db, &base, id, &p("c.png"), "image").unwrap();          // 同名同大小不重复
        assert!(add_media(&db, &base, id, &p("d.txt"), "image").is_err(), "只收视频和图片");
        assert!(add_media(&db, &base, id, &p("a.mp4"), "poster").is_err());
        let m = get(&db, id).unwrap()["media"].clone();
        assert_eq!(m.as_array().unwrap().len(), 2);
        assert_eq!(m[0]["role"], "video");
        assert_eq!(m[0]["name"], "b.mp4");
        assert_eq!(std::fs::read_to_string(media_path(&db, &base, id, m[0]["file"].as_str().unwrap()).unwrap()).unwrap(), "v22");
        assert!(!media_dir(&base, id).join("video-a.mp4").exists(), "被替换的旧视频删掉");
        assert!(media_path(&db, &base, id, "../x").is_err(), "只给登记过的文件");
        remove_media(&db, &base, id, m[1]["file"].as_str().unwrap()).unwrap();
        assert_eq!(get(&db, id).unwrap()["media"].as_array().unwrap().len(), 1);
        drop_files(&base, id);
        assert!(!media_dir(&base, id).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db
    }

    #[test]
    fn delivered_piece_is_protected() {
        let db = db();
        let id = save(&db, &json!({ "kind": "article", "title": "交付稿", "body": "正文" }), "human").unwrap()["id"].as_i64().unwrap();
        db.execute("INSERT INTO work_deliveries(item_id,version,body,submitted_at,piece) VALUES(1,1,'b',1,?1)", [json!({ "id": id }).to_string()]).unwrap();
        assert_eq!(list(&db).unwrap()["items"][0]["protected"], true);
        assert_eq!(list(&db).unwrap()["items"][0]["delivery"]["decision"], "review", "成品库能看出交付状态");
        assert!(delete(&db, id).is_err());
    }

    #[test]
    fn pieces_keep_versions_refs_and_adopt_work_drafts() {
        let db = db();
        let p = save(&db, &json!({ "kind": "xhs", "title": "露营清单", "body": "# 带什么\n- 帐篷" }), "human").unwrap();
        let id = p["id"].as_i64().unwrap();
        assert_eq!(p["versions"].as_array().unwrap().len(), 1);
        save(&db, &json!({ "id": id, "body": "# 带什么\n- 帐篷\n- **防潮垫**" }), "agent:cc").unwrap();
        let p = quote(&db, id, "nuttle:xiaohongshu/note/n1", "睡袋要选零度的", "小红书 · 阿青").unwrap();
        assert!(p["body"].as_str().unwrap().trim_end().ends_with("> 睡袋要选零度的\n>\n> —— [小红书 · 阿青](nuttle:xiaohongshu/note/n1)"));
        assert_eq!(p["refs"][0]["ref"], "nuttle:xiaohongshu/note/n1");
        let vs = p["versions"].as_array().unwrap();
        assert_eq!((vs.len(), vs[1]["by"].as_str()), (3, Some("agent:cc")));
        let r = restore(&db, id, 1).unwrap();
        assert_eq!(r["body"], "# 带什么\n- 帐篷", "回到第一版");
        assert!(save(&db, &json!({ "id": id, "status": "posted" }), "human").is_err());
        let p = save(&db, &json!({ "id": id, "status": "published", "url": "https://xhs.example/1" }), "human").unwrap();
        assert!(p["published_at"].as_i64().is_some());
        // 在做的出稿补登记进来，只登记一次
        db.execute("INSERT INTO work_projects (id, name, created, updated) VALUES (1, '增肌', 1, 1)", []).unwrap();
        db.execute("INSERT INTO work_outputs (project_id, kind, since, until, summary, body, created) VALUES (1, 'script', 0, 0, '', '# 增肌第一课\n先练大肌群', 5)", []).unwrap();
        db.execute("INSERT INTO work_outputs (project_id, kind, since, until, body, created) VALUES (1, 'weekly', 0, 0, '周报', 6)", []).unwrap();
        adopt_work(&db).unwrap();
        let l = list(&db).unwrap();
        assert_eq!(l["items"].as_array().unwrap().len(), 2, "周报不算成品");
        assert!(l["items"].as_array().unwrap().iter().any(|x| x["title"] == "增肌第一课" && x["kind"] == "script" && x["source"] == "work:1"));
        adopt_work(&db).unwrap();
        assert_eq!(list(&db).unwrap()["items"].as_array().unwrap().len(), 2, "不重复登记");
        // 关联项目：挂上、null 不动、0 取消、没有的项目报错
        assert_eq!(save(&db, &json!({ "id": id, "project_id": 1 }), "human").unwrap()["project_id"], 1);
        assert_eq!(save(&db, &json!({ "id": id, "project_id": null, "title": "露营" }), "agent:cc").unwrap()["project_id"], 1);
        assert!(save(&db, &json!({ "id": id, "project_id": 0 }), "human").unwrap()["project_id"].is_null());
        assert!(save(&db, &json!({ "id": id, "project_id": 99 }), "human").is_err());
    }

    #[test]
    fn chart_cards_render_svg() {
        let line = to_wechat("```卡片 走势\n标题：活跃设备\n单位：台\n列：日期 | 开着 | 用了\n12-03 | 3 | 3\n12-04 | 2 | 1,200\n12-05 | 2 |\n出处：心跳\n```");
        assert!(line.contains("class=\"nt-chart\"") && line.contains("活跃设备") && line.contains("开着") && line.contains("1,200"), "{line}");
        assert_eq!(line.matches("<circle").count(), 5, "空值不画点");
        let days: String = (1..=14).map(|d| format!("d{d:02} | {d}
")).collect();
        let long = to_wechat(&format!("```卡片 走势
列：日 | 数
{days}```"));
        assert!(long.contains(">d14<") && !long.contains(">d13<"), "最后一个日期写上，紧挨着的前一个不写");
        let bar = to_wechat("```卡片 柱状\n列：功能 | 次数\n首页 | 14\n<script>x</script> | 9\n```");
        assert!(bar.contains("&lt;script&gt;") && !bar.contains("<script>") && bar.matches("<path").count() == 2, "{bar}");
        let pie = to_wechat("```卡片 占比\n列：版本 | 台\na | 5\nb | 4\nc | 3\nd | 2\ne | 1\n```");
        assert!(pie.contains("其他") && pie.matches("<path").count() == 4 && pie.contains(">15<"), "{pie}");
        assert!(!to_wechat("```卡片 走势\n标题：空\n```").contains("nt-chart"), "没有数据退回普通卡片");
        // 半角冒号不带空格的也认：标题、单位、列名、出处都在，不会当成一行数据
        let half = to_wechat("```卡片 占比\n标题:来源，对比：两类\n单位:%\n列:来源 | 占比\na | 80\nb | 20\n出处:某文\n```");
        assert!(half.contains("来源，对比：两类") && half.contains("80%") && half.contains("某文") && half.contains("2 行数据"), "{half}");
        let nums = to_wechat("```卡片 数字卡\n数 46/46:测试通过\n数 12:30：开始\n数 3：见 https://a.b/c\n```");
        assert!(nums.contains("46/46") && nums.contains("测试通过") && nums.contains("12:30") && nums.contains("开始") && nums.contains("https://a.b/c"), "{nums}");
        let mark = to_wechat("| # | 问题 |\n|---|---|\n| 1 | ! 打不开 |\n| 2 | 正常 |");
        assert!(!mark.contains("! 打不开") && mark.matches("#fff7ea").count() == 2, "{mark}");
        assert_eq!((chart_axis(3.0, false), chart_axis(5.0, false), chart_axis(117.0, false), chart_axis(0.0, false)), ((3.0, 3), (5.0, 5), (125.0, 5), (1.0, 1)));
        let (m, g) = chart_axis(0.6, true);
        assert!((m - 0.6).abs() < 1e-9 && g == 3, "{m} {g}");
        assert_eq!((chart_fmt(12345.0), chart_fmt(2.50)), ("12,345".into(), "2.5".into()));
    }

    #[test]
    fn exports_wechat_html_and_xhs_text() {
        let md = "# 露营清单\n\n先说结论：**防潮垫**最重要。\n\n- 帐篷\n- 睡袋\n\n> 睡袋要选零度的\n>\n> —— [小红书 · 阿青](nuttle:xiaohongshu/note/n1)\n\n原文见[这里](https://example.com/a)";
        let h = to_wechat(md);
        assert!(h.contains("<h2 style=") && h.contains("<strong style=\"color:#009874;font-weight:700\">防潮垫</strong>") && h.contains("<ul style=") && h.contains("<blockquote style="));
        assert!(h.contains("小红书 · 阿青") && !h.contains("nuttle:"), "出处只留文字：{h}");
        assert_eq!(h.matches("<blockquote").count(), 1, "连续的引用行合成一个框：{h}");
        assert!(h.contains("睡袋要选零度的<br>—— 小红书 · 阿青"));
        assert!(h.contains("<a href=\"https://example.com/a\""));
        let c = to_wechat("把 `README.md` 和 `AGENTS.md` 写好，单个 ` 不动");
        assert!(c.contains(">README.md</code> 和 <code") && c.contains("单个 ` 不动"), "{c}");
        // 分层列表、项里的补充 / 引用 / 代码、勾选、四级标题、斜体与删除线
        let l = to_wechat("1. 先做\n   - 小点\n     补充一句\n   > 原话\n   ```sh\n   a  *b*\n   ```\n2. 再做\n\n- [x] 好了\n- [ ] 没好\n\n#### 小节\n*斜* ~~删~~ `*.ts` 3 * 4 谢谢~~ src/*/a 和 b/*/c");
        for k in [">1.</span>先做", "margin-left:1.4em", ">◦</span>小点<span", "补充一句</span>", ">原话</span>", ">a&nbsp; *b*</pre>", ">2.</span>再做", ">✓</span>好了", ">□</span>没好", ">小节</h5>", "<em>斜</em> <s>删</s>", ">*.ts</code> 3 * 4 谢谢~~ src/*/a 和 b/*/c"] {
            assert!(l.contains(k), "少了 {k}：{l}");
        }
        assert_eq!(l.matches("<ul").count(), 2, "空行后顶格写的另起一段：{l}");
        let q = to_wechat("> 金句\n\n> 开头\n> - 一\n> - 二\n\n```markdown\n# 外层\n```json\n{}\n```\n尾巴\n```\n后面");
        assert!(q.contains("text-align:center") && q.matches(">•</span>").count() == 2 && q.contains("# 外层<br>```json<br>{}<br>```<br>尾巴</pre>") && q.contains(">后面</p>"), "{q}");
        let hr = to_wechat("上一节\n\n---\n\n下一节");
        assert!(hr.contains("<hr ") && !hr.contains("---"), "{hr}");
        let bad = to_wechat("[点我](https://x.com/\" onmouseover=\"alert(1)) <script>alert(2)</script> [j](javascript:alert(3))");
        assert!(!bad.contains("\" onmouseover") && !bad.contains("<script") && !bad.contains("href=\"javascript"), "{bad}");
        let x = to_xhs(md);
        assert_eq!(to_xhs("他说\"先别买\"，别人的 'tips'"), "他说\"先别买\"，别人的 'tips'");
        assert_eq!(to_xhs("#### 预算\n价格 < 100 元，填 <编号>\n```\nabc\n```"), "▌预算\n价格 < 100 元，填 <编号>\nabc");
        assert_eq!(x, "▌露营清单\n\n先说结论：防潮垫最重要。\n\n· 帐篷\n· 睡袋\n\n「睡袋要选零度的」\n「—— 小红书 · 阿青」\n\n原文见这里");
    }

    #[test]
    fn body_images_show_in_preview_only() {
        let media = json!([{ "file": "image-a b.png", "name": "a b.png", "role": "image" }, { "file": "video-v.mp4", "name": "v.mp4", "role": "video" }]);
        let md = "![首页](a b.png)\n![演示](video-v.mp4)\n![没有的](x.png)";
        let h = to_wechat_with(md, &media_url(7, &media));
        assert!(h.contains("<img src=\"/api/pieces/media?id=7&amp;file=image-a%20b.png\" alt=\"首页\""), "{h}");
        assert!(h.contains("<video controls") && h.contains("file=video-v.mp4") && h.contains("▢ 没有的"), "{h}");
        let c = to_wechat(md);
        assert!(!c.contains("<img") && c.contains("▢ 首页"), "复制出去的不带本机地址：{c}");
    }

    #[test]
    fn wechat_article_layout_quote_note_slot_cards() {
        let md = "## 小标题\n\n正文**强调**。\n\n1. 第一\n2. 第二\n\n> 一句金句\n\n> 【注】样本是新闻稿\n\n> 【配图】两个开头对照\n\n△ 图（待配）：差异表\n\n| 差在哪 | 原文 |\n|---|---|\n| 开头 | 先立一个人 |\n\n```卡片 对照\n标题：两个开头\n左 原文：先立一个人\n第二行\n右 AI：先报数字\n出处：原文\n```\n\n```卡片 清单\n组 动笔前：\n- 一句判断\n- 一件事\n```";
        let h = to_wechat(md);
        assert!(h.contains("border-left:6px solid #009874") && h.contains(">小标题</h3>"), "{h}");
        assert!(h.contains("color:#009874;font-weight:700\">1.</span>第一") && h.contains("2.</span>第二"));
        assert!(h.contains("border-top:1px solid #009874") && h.contains(">一句金句</blockquote>"));
        assert!(h.contains("background:#f8f8f8") && h.contains("样本是新闻稿") && !h.contains("【注】"));
        assert!(h.contains("▢ 两个开头对照") && h.contains("▢ 差异表") && !h.contains("△"));
        assert!(h.contains("white-space:nowrap;padding:8px 10px;background:#009874") && h.contains("white-space:nowrap;padding:8px 10px;border:0"));
        assert!(h.contains("两个开头") && h.contains("先立一个人<br>第二行") && h.contains("2px solid #009874") && h.contains("先报数字") && !h.contains("```"));
        assert!(h.contains("✓</span>一句判断") && h.contains("✓</span>一件事") && h.contains(">动笔前</p>"));
        // 表格：胶囊、数字列右对齐、行高亮、主副两行；阅读版带行号；提示条；数字卡
        let tb = "前言\n\n| 词 | 月均 | 状态 | 日期 |\n|---|---|---|---|\n| a<br>副 | 1,200 | [成功] | 2026-12-07 |\n| ! b | — | [红:稳] [1] | x |";
        let h = to_wechat(tb);
        assert!(h.contains("text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums\">1,200</td>") && h.contains("text-align:left\">2026-12-07</td>"), "{h}");
        assert!(h.contains("background:#e6f5ef;color:#00735a") && h.contains(">成功</span>") && h.contains("background:#fdecea;color:#b3261e") && h.contains(">稳</span> [1]"), "{h}");
        assert!(h.contains(";background:#fff7ea\">b</td>") && h.contains("a<br><span") && !h.contains("data-l"), "{h}");
        let lg = to_wechat("| 功能点 | 结论 | 依据 |\n|---|---|---|\n| 数字人形象与声音制作（定妆照、多套造型） | ＋ 新开发 | 图像模型出定妆照与多套造型，开源语音合成做零样本音色复刻 |");
        assert!(lg.contains("<td style=\"min-width:140px;padding") && lg.contains("<td style=\"white-space:nowrap;padding:8px 10px;border:0;border-bottom:1px solid #e3e6ea;vertical-align:top;text-align:left\">＋ 新开发") && lg.contains(";min-width:140px\">图像"), "{lg}");
        let pv = to_preview(tb, &|_| None);
        assert!(pv.contains("<section data-tb") && pv.contains("<tr data-l=\"2\">") && pv.contains("<tr data-l=\"5\">"), "{pv}");
        assert!(to_wechat("| a | b |\n|:-:|--:|\n| x | y |").contains("text-align:center\">x</td><td style=\"padding:8px 10px;border:0;border-bottom:1px solid #e3e6ea;vertical-align:top;text-align:right"));
        let co = to_wechat("> [!风险] 10 个词 0 个达标\n> 都不建议立项\n\n> [!结论]\n> 先做 A");
        assert!(co.contains("background:#fdf1f0") && co.contains("color:#b3261e\">10 个词 0 个达标</p>") && co.contains(">都不建议立项</p>") && co.contains("color:#009874\">结论</p>") && !co.contains("[!") && !co.contains("<blockquote"), "{co}");
        let st = to_wechat("```卡片 数字卡\n数 4,910：总点击\n单日 13 涨到 194\n数 5：落地页\n数 10：重复页\n数 3：坑词\n```");
        assert!(st.matches("flex:1 1 120px").count() == 4 && st.contains("总点击<br><span style=\"font-size:12px;color:#009874\">单日 13 涨到 194</span>"), "{st}");
        let x = to_wechat("```卡片 未知\n<b>x</b>\n```");
        assert!(x.contains("&lt;b&gt;x") && !x.contains("<b>x"), "{x}");
    }

    #[test]
    fn assess_table_and_internal_part() {
        let md = "大部分能做，约 6～9 人天\n\n## 功能点\n| 功能点 | 结论 |\n|---|:-:|\n| 导出订单 | ✓ 现成 |\n\n## 内部依据\n- 仓库 acme/rpa\n";
        let pub_ = public_part(md);
        assert!(pub_.ends_with("| 导出订单 | ✓ 现成 |") && !pub_.contains("acme"), "{pub_}");
        assert_eq!(public_part("没有内部一节"), "没有内部一节");
        assert_eq!(public_part("对外
## 内部依据（不对外）
客户 A"), "对外");
        assert_eq!(public_part("说明里提到内部依据三个字\n正文"), "说明里提到内部依据三个字\n正文", "只认标题行");
        let h = to_wechat(pub_);
        assert!(h.contains("<th style=") && h.contains(">导出订单</td>") && !h.contains("---") && h.matches("<tr>").count() == 2, "{h}");
    }
}
