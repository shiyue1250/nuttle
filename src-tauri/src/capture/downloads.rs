//! 插件资源下载（插件系统 P3）：按插件的 createDownloadPlan（没有就用轨道自带的）下载，
//! 再跑插件自带的 WASM 处理器（如视频号的 isaac64-prefix 解密），存到 `<数据目录>/media/<平台>/`。
//! 现在支持：单个 http-file 输入 + plugin-wasm 处理器；HLS、多轨合并、FFmpeg 后续再做。
//! 小红书专辑（xhs_album.rs）也是这里的一条任务：路径是文件夹，bytes / total 是篇数。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::plugins::{self, Plugin};
use crate::store::Shared;

const WASM_MAX: u64 = 8 * 1024 * 1024;
const WASM_MEM: usize = 64 * 1024 * 1024;
const WASM_OPTIONS_MAX: usize = 64 * 1024;
const CHUNK: usize = 256 * 1024;
const CAPACITY: u32 = (CHUNK + 64 * 1024) as u32;
/// 单次 WASM 调用的燃料（指令预算）；超了就当作卡死中断
const FUEL_PER_CALL: u64 = 2_000_000_000;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

fn slots() -> &'static tokio::sync::Semaphore {
    static S: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    S.get_or_init(|| tokio::sync::Semaphore::new(3))
}

// 同一桌面进程的所有入口共用并发槽和队列开关。已领取的任务不停，不占用新的下载槽。
fn queue_switch() -> &'static tokio::sync::watch::Sender<bool> {
    static SW: OnceLock<tokio::sync::watch::Sender<bool>> = OnceLock::new();
    SW.get_or_init(|| tokio::sync::watch::channel(false).0)
}

pub fn paused() -> bool {
    *queue_switch().borrow()
}

pub fn set_paused(pause: bool) {
    queue_switch().send_replace(pause);
}

// None 表示仍在暂停，Some(false) 表示已取消或被其他任务领取。
// 在同一把库锁内判定开关并改状态，和清空排队、移出单条互斥。
fn claim(db: &rusqlite::Connection, did: i64, rid: i64, pause: bool) -> rusqlite::Result<Option<bool>> {
    if pause {
        return Ok(None);
    }
    let n = db.execute(
        "UPDATE downloads SET state='downloading', updated=?3 WHERE id=?1 AND resource_id=?2 AND state='queued'",
        rusqlite::params![did, rid, crate::store::now()],
    )?;
    Ok(Some(n == 1))
}

/// 进行中任务的实时字节数（按任务 id）：每块都写库太重，只在内存里；其余状态都在 downloads 表
pub(crate) fn live() -> &'static Mutex<HashMap<i64, u64>> {
    static L: OnceLock<Mutex<HashMap<i64, u64>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

const COLS: &str = "id, resource_id, plugin, title, cover, state, bytes, total, path, error, created, updated,
    (SELECT r.data FROM resources r WHERE r.id=downloads.resource_id AND downloads.plugin='xhs-album')";

fn row_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let id: i64 = r.get(0)?;
    let state: String = r.get(5)?;
    let bytes: Option<i64> = r.get(6)?;
    let live_bytes = live().lock().unwrap_or_else(|x| x.into_inner()).get(&id).copied();
    let path: Option<String> = r.get(8)?;
    let mut v = json!({
        "id": id, "resource_id": r.get::<_, Option<i64>>(1)?, "plugin": r.get::<_, Option<String>>(2)?, "title": r.get::<_, Option<String>>(3)?,
        "cover": r.get::<_, Option<String>>(4)?, "state": state, "bytes": live_bytes.map(|b| b as i64).or(bytes).unwrap_or(0),
        "total": r.get::<_, Option<i64>>(7)?, "exists": path.as_deref().is_some_and(|p| Path::new(p).exists()), "path": path,
        "error": r.get::<_, Option<String>>(9)?, "created": r.get::<_, i64>(10)?, "updated": r.get::<_, i64>(11)?,
    });
    if let Some(data) = r.get::<_, Option<String>>(12)? {
        v["album"] = crate::xhs_album::brief(&data);
    }
    Ok(v)
}

/// did = 0：专辑里的一张图、一段视频，没有自己的任务行
pub(crate) fn update(app: &Shared, did: i64, sets: &str, params: &[&dyn rusqlite::ToSql]) {
    if did == 0 {
        return;
    }
    let sql = format!("UPDATE downloads SET {sets}, updated={} WHERE id={did}", crate::store::now());
    if let Err(e) = app.db().execute(&sql, params) {
        crate::elog!("[nuttle] 下载任务 {did} 状态写入失败：{e}");
    }
}

/// 某个资源最近的下载任务（资源列表、详情、MCP 用）
pub fn job(db: &rusqlite::Connection, resource_id: i64) -> Option<Value> {
    db.query_row(&format!("SELECT {COLS} FROM downloads WHERE resource_id=?1"), [resource_id], row_json).ok()
}

pub fn get(db: &rusqlite::Connection, did: i64) -> Option<Value> {
    db.query_row(&format!("SELECT {COLS} FROM downloads WHERE id=?1"), [did], row_json).ok()
}

const ACTIVE: &str = "('queued','downloading','processing')";

/// 任务若干条：state = active / done / failed / album（小红书专辑）/ 空（全部），新的在前。首页只要这几条，不数各状态条数
pub fn latest(db: &rusqlite::Connection, state: &str, limit: i64) -> rusqlite::Result<Vec<Value>> {
    let filter = match state {
        "active" => format!("WHERE state IN {ACTIVE}"),
        "done" => "WHERE state='done'".into(),
        "failed" => "WHERE state='failed'".into(),
        "album" => "WHERE plugin='xhs-album'".into(),
        _ => String::new(),
    };
    let mut st = db.prepare(&format!("SELECT {COLS} FROM downloads {filter} ORDER BY created DESC LIMIT ?1"))?;
    let items = st.query_map([limit], row_json)?.collect();
    items
}

/// 下载管理列表：上面那些任务，附各状态条数
pub fn list(db: &rusqlite::Connection, state: &str, limit: i64) -> rusqlite::Result<Value> {
    let items = latest(db, state, limit)?;
    let n = |w: &str| db.query_row(&format!("SELECT COUNT(*) FROM downloads {w}"), [], |r| r.get::<_, i64>(0));
    Ok(json!({
        "items": items,
        "counts": { "all": n("")?, "active": n(&format!("WHERE state IN {ACTIVE}"))?, "done": n("WHERE state='done'")?, "failed": n("WHERE state='failed'")?, "queued": n("WHERE state='queued'")? },
    }))
}

/// 启动时：上次没跑完的任务标成中断，可重试（下载在进程里，退出就停了）
pub fn recover(db: &rusqlite::Connection) -> rusqlite::Result<usize> {
    db.execute(&format!("UPDATE downloads SET state='failed', error='应用退出时下载被中断，可以重试' WHERE state IN {ACTIVE}"), [])
}

/// 下载目录：设置里的 download_dir（绝对路径），没设就是数据目录下的 media/。
/// 传进来的是调用方已经拿着的连接——库锁不可重入，这里不能再 app.db()
pub fn dir(data: &Path, db: &rusqlite::Connection) -> PathBuf {
    let d = crate::store::setting(db, "download_dir", "");
    if d.trim().is_empty() { data.join("media") } else { PathBuf::from(d.trim()) }
}

/// 本机已下载好的文件（任务完成且文件还在）
pub fn file_of(db: &rusqlite::Connection, resource_id: i64) -> Option<(i64, PathBuf)> {
    let j = job(db, resource_id)?;
    let p = PathBuf::from(j["path"].as_str()?);
    (j["state"] == "done" && p.exists()).then(|| (j["id"].as_i64().unwrap_or(0), p))
}

/// 删除任务记录；delete_file 时连文件一起删。专辑在下的也能移出 = 取消：下完手上这一篇就停，下好的留着
pub fn delete(app: &Shared, did: i64, delete_file: bool) -> Result<bool, String> {
    let Some(j) = get(&app.db(), did) else { return Ok(false) };
    if j["state"] == "queued" {
        let changed = app.db().execute("DELETE FROM downloads WHERE id=?1 AND state='queued'", [did]).map_err(|e| e.to_string())?;
        return if changed == 1 { Ok(true) } else { Err("任务已开始或已移出，请刷新后重试".into()) };
    }
    // 排队的还没开始下，可以移出：轮到它时 start 里先看记录还在不在
    let running = j["state"] == "downloading" || j["state"] == "processing";
    if running && j["album"].is_null() {
        return Err("正在下载，等它结束再删".into());
    }
    if delete_file && !running {
        if let Some(p) = j["path"].as_str().map(Path::new).filter(|p| p.exists()) {
            // 文件夹只删专辑自己建的那一层：…/小红书专辑/<博主>/<专辑>
            let album = p.is_dir() && !j["album"].is_null() && p.ancestors().nth(2).and_then(Path::file_name).is_some_and(|n| n == crate::xhs_album::TOP);
            let r = if album { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            r.map_err(|e| format!("文件无法删除：{e}"))?;
        }
    }
    let n = app.db().execute("DELETE FROM downloads WHERE id=?1 AND (state IN ('failed','done') OR plugin='xhs-album')", [did]).map_err(|e| e.to_string())?;
    if n == 0 { return Err("任务状态已改变，请刷新后重试".into()); }
    Ok(true)
}

/// 取消所有排队中的（批量下载后几百个排队原来撤不掉）；正在下的不动
pub fn clear_queued(db: &rusqlite::Connection) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM downloads WHERE state='queued'", [])
}

/// 清理已结束（完成 + 失败）的记录，文件保留
pub fn clear_finished(db: &rusqlite::Connection) -> rusqlite::Result<usize> {
    db.execute(&format!("DELETE FROM downloads WHERE state NOT IN {ACTIVE}"), [])
}

/// 开始下载一个资源；进行中、或已下好且文件还在，直接返回当前任务（不重复下载）。失败的、文件被删的重新下。
/// 查库、算下载计划、登记任务都是阻塞活，一次放阻塞线程做完；异步线程上只跑真正的下载
pub async fn start(app: &Shared, id: i64) -> Result<Value, String> {
    let a = app.clone();
    let (did, engine, target) = match tokio::task::spawn_blocking(move || queue(&a, id)).await.map_err(|e| e.to_string())?? {
        Queued::Now(v) => return Ok(v),
        Queued::Job(q) => q,
    };
    let a = app.clone();
    tokio::spawn(async move {
        let pool = if matches!(engine, Engine::Album) { crate::xhs_album::slot() } else { slots() };
        let mut sw = queue_switch().subscribe();
        let _permit = loop {
            if sw.wait_for(|paused| !paused).await.is_err() {
                return;
            }
            let Ok(permit) = pool.acquire().await else { return };
            // 等空位时可能又暂停，或被用户清掉。只领取仍在排队的这一条。
            let task = a.clone();
            match tokio::task::spawn_blocking(move || {
                let db = task.db();
                let pause = queue_switch().borrow();
                claim(&db, did, id, *pause)
            }).await {
                Ok(Ok(Some(true))) => break permit,
                Ok(Ok(Some(false))) => return,
                Ok(Ok(None)) => continue,
                err => {
                    crate::elog!("[nuttle] 下载任务 {did} 无法开始：{err:?}");
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = a.db().execute("UPDATE downloads SET state='failed', error='队列读取失败，可以重试' WHERE id=?1 AND state='queued'", [did]);
                    }).await;
                    return;
                }
            }
        };
        let r = match &engine {
            Engine::Plugin(p, plan, input) => run(&a, did, p, plan, input, &target).await.map(|_| target.clone()),
            Engine::Ytdlp(url) => run_ytdlp(&a, did, id, url, &target).await,
            Engine::Album => crate::xhs_album::run(&a, did, id, &target).await,
        };
        let bytes = live().lock().unwrap_or_else(|x| x.into_inner()).remove(&did).unwrap_or(0) as i64;
        tokio::task::spawn_blocking(move || match r {
            Ok(path) => {
                // yt-dlp 下的扩展名以实际格式为准，路径可能和登记时不同。专辑是文件夹，记的是篇数
                let size = std::fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len() as i64).unwrap_or(bytes);
                let ps = path.to_string_lossy().to_string();
                update(&a, did, "state='done', bytes=?1, path=?2, error=NULL", &[&size, &ps]);
                crate::shotq::on_downloaded(&a, id);
            }
            Err(e) => {
                crate::elog!("[nuttle] 资源 {id} 下载失败：{e}");
                update(&a, did, "state='failed', bytes=?1, error=?2", &[&bytes, &e]);
            }
        })
        .await
        .ok();
    });
    Ok(crate::store::with_db(app, move |db| get(db, did)).await.unwrap_or(Value::Null))
}

/// start 的同步部分：要么已有可用的任务（Now），要么登记好一个新任务等下载（Job：任务 id、怎么下、目标文件）
enum Queued {
    Now(Value),
    Job((i64, Engine, PathBuf)),
}

/// 怎么下：插件的下载计划（插件、计划、输入轨道），交给视频下载组件 yt-dlp（页面地址），或小红书专辑（一篇篇下）
enum Engine {
    Plugin(std::sync::Arc<Plugin>, Value, Value),
    Ytdlp(String),
    Album,
}

/// 这条资源已有可用的任务（在下 / 处理中 / 排队 / 已下好且文件还在）：start 直接返回它，不新建。
/// 批量下载按它区分「新加入」与「已有」，和 queue 用同一个口径。下好的专辑可以再来一次：只补新收藏的
pub fn usable(db: &rusqlite::Connection, id: i64) -> Option<Value> {
    job(db, id).filter(|j| j["state"] == "downloading" || j["state"] == "processing" || j["state"] == "queued" || (j["state"] == "done" && j["exists"] == true && j["album"].is_null()))
}

fn queue(app: &Shared, id: i64) -> Result<Queued, String> {
    if let Some(j) = usable(&app.db(), id) {
        return Ok(Queued::Now(j));
    }
    let (plugin_id, title, cover, data): (String, String, Option<String>, String) = app
        .db()
        .query_row("SELECT plugin, title, cover, data FROM resources WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| format!("资源 {id} 不存在"))?;
    let resource: Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
    let album = plugin_id == crate::xhs_album::PLUGIN;
    // YouTube 视频与粘贴的链接交给视频下载组件，不看插件（也不要求插件还装着）
    let (engine, ext) = if album {
        (Engine::Album, String::new())
    } else if let Some(url) = crate::ytdlp::url_for(&plugin_id, &resource) {
        (Engine::Ytdlp(url), ".mp4".to_string())
    } else {
        let p = plugins::loaded().iter().find(|p| p.id == plugin_id).cloned().ok_or(format!("插件 {plugin_id} 未安装"))?;
        let plan = plan_for(&p, &resource)?;
        let input = check_plan(&p, &plan)?;
        let ext = [plan["output"]["extension"].as_str(), input["extension"].as_str()].into_iter().flatten().find(|e| !e.is_empty()).unwrap_or(".bin").to_string();
        (Engine::Plugin(p, plan, input), ext)
    };
    // 扩展名来自插件 / 资源数据，不可信：只收 1~8 位字母数字，否则 "/../x" 之类能把文件写出下载目录
    let bare = ext.trim_start_matches('.');
    let ext = if (1..=8).contains(&bare.len()) && bare.chars().all(|c| c.is_ascii_alphanumeric()) { ext } else { ".bin".to_string() };
    let base = dir(&app.data, &app.db()).join(plugin_id.trim_start_matches("official."));
    let now = crate::store::now();
    // 同名文件已在（例如有任务记录之前下好的）且没有进行中的任务：直接登记成已完成，不重复下载
    let dot = if ext.starts_with('.') { ext.clone() } else { format!(".{ext}") };
    let plain = base.join(format!("{}{dot}", file_name(&title, id)));
    // 文件名只来自标题：别的资源（同标题）登记过的文件不能认成这条的
    if !album && plain.is_file() && job(&app.db(), id).is_none() && !path_taken(&app.db(), &plain, id) {
        let size = std::fs::metadata(&plain).map(|m| m.len() as i64).unwrap_or(0);
        let did: i64 = app
            .db()
            .query_row(
                "INSERT INTO downloads (resource_id, plugin, title, cover, state, bytes, total, path, created, updated) VALUES (?1,?2,?3,?4,'done',?5,?5,?6,?7,?7) RETURNING id",
                rusqlite::params![id, plugin_id, title, cover, size, plain.to_string_lossy(), now],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        return Ok(Queued::Now(get(&app.db(), did).unwrap_or(Value::Null)));
    }
    // 专辑的文件夹名要读到列表才知道：这里只带上次下到的那个（第一次是空的）
    let target = if album {
        job(&app.db(), id).and_then(|j| j["path"].as_str().map(PathBuf::from)).unwrap_or_default()
    } else {
        unique(&base, &file_name(&title, id), &ext, |p| path_taken(&app.db(), p, id))
    };
    // 只在没有进行中的任务时才（重新）排队：双击 / 界面与 MCP 同时下同一资源不会起两个任务写同一个 .part
    let did: Option<i64> = app
        .db()
        .query_row(
            "INSERT INTO downloads (resource_id, plugin, title, cover, state, bytes, total, path, error, created, updated)
             VALUES (?1,?2,?3,?4,'queued',0,NULL,?5,NULL,?6,?6)
             ON CONFLICT(resource_id) DO UPDATE SET state='queued', bytes=0, total=NULL, path=excluded.path, error=NULL,
               title=excluded.title, cover=excluded.cover, created=excluded.created, updated=excluded.updated
             WHERE downloads.state NOT IN ('queued','downloading','processing')
             RETURNING id",
            rusqlite::params![id, plugin_id, title, cover, target.to_string_lossy(), now],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(did) = did else {
        return job(&app.db(), id).map(Queued::Now).ok_or_else(|| "下载任务状态读取失败".to_string());
    };
    Ok(Queued::Job((did, engine, target)))
}

/// 插件给的下载计划；插件没写 createDownloadPlan 时用首个轨道
pub(crate) fn plan_for(p: &Plugin, resource: &Value) -> Result<Value, String> {
    let (plan, _) = plugins::call_hook(p, "createDownloadPlan", &[json!({ "resource": resource, "options": { "settings": p.settings } })])?;
    if plan.is_object() {
        return Ok(mux_to_merge(plan));
    }
    // 画面、声音分开的（如 Reddit 视频）：两路都下，下完合成一个 mp4
    let tracks = resource["tracks"].as_array().cloned().unwrap_or_default();
    let role = |r: &str| tracks.iter().find(|t| t["role"] == r).cloned();
    if let (Some(v), Some(a)) = (role("video"), role("audio")) {
        let input = |t: &Value| json!({ "id": t["id"], "executor": "http-file", "url": t["url"], "headers": t["headers"], "extension": ".mp4" });
        return Ok(json!({ "inputs": [input(&v), input(&a)], "output": { "merge": [v["id"], a["id"]], "extension": ".mp4" } }));
    }
    let t = resource["tracks"].get(0).ok_or("资源没有可下载的轨道（视频需在网页上播放后才能获取地址）")?;
    let id = t["id"].as_str().unwrap_or("primary");
    // 小红书图片记下的地址带水印、会过期：换成图片服务器上的原图
    let url = crate::xhs_album::original_jpg(t["url"].as_str().unwrap_or(""), t["width"].as_i64().unwrap_or(0)).map_or_else(|| t["url"].clone(), Value::from);
    Ok(json!({
        "inputs": [{ "id": id, "executor": t["executor"].as_str().unwrap_or("http-file"), "url": url, "headers": t["headers"], "extension": t["extension"], "processors": t["processors"] }],
        "output": { "input": id, "extension": t["extension"] }
    }))
}

/// res-downloader 插件的音画合成写法：inputs 里列画面、声音（可能还带预览等辅助输入），
/// pipeline 一步 `builtin.media.mux`，output 取合成结果。翻成我们自己的 `output.merge`，交给 mp4merge 合成；
/// 辅助输入不下载。其它形态原样返回，由 check_plan 判断
fn mux_to_merge(plan: Value) -> Value {
    let steps = plan["pipeline"].as_array().cloned().unwrap_or_default();
    let [step] = steps.as_slice() else { return plan };
    let ids: Vec<&str> = step["inputs"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if step["executor"] != "builtin.media.mux" || ids.len() != 2 || plan["output"]["input"] != step["id"] {
        return plan;
    }
    let pick = |id: &str| plan["inputs"].as_array().and_then(|a| a.iter().find(|i| i["id"] == id).cloned());
    let (Some(v), Some(a)) = (pick(ids[0]), pick(ids[1])) else { return plan };
    json!({ "inputs": [v, a], "output": { "merge": [ids[0], ids[1]], "extension": ".mp4" } })
}

/// 只接单个 http-file 输入 + plugin-wasm 处理器，或「画面 + 声音」两路 http-file 合并成 mp4；其余明确告诉用户暂不支持
pub(crate) fn check_plan(p: &Plugin, plan: &Value) -> Result<Value, String> {
    let inputs = plan["inputs"].as_array().ok_or("下载计划没有 inputs")?;
    let http = |i: &Value| i["executor"] == "http-file" && i["url"].as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"));
    if inputs.len() == 2 && plan["output"]["merge"].is_array() {
        if !inputs.iter().all(http) || inputs.iter().any(|i| i["processors"].as_array().is_some_and(|a| !a.is_empty())) {
            return Err("音画合并只支持两路直接下载的 mp4".into());
        }
        return Ok(inputs[0].clone());
    }
    if inputs.len() != 1 || plan["pipeline"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err("暂不支持这种多轨下载计划".into());
    }
    let input = inputs[0].clone();
    if input["executor"] != "http-file" || !input["url"].as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://")) {
        return Err(format!("暂不支持 {} 方式的下载", input["executor"]));
    }
    for step in steps(plan, &input) {
        if step["type"] != "plugin-wasm" {
            return Err(format!("暂不支持 {} 处理步骤", step["type"]));
        }
        if !p.can("process-download") {
            return Err(format!("插件 {} 没有 process-download 能力", p.id));
        }
    }
    Ok(input)
}

fn steps(plan: &Value, input: &Value) -> Vec<Value> {
    input["processors"].as_array().into_iter().flatten().chain(plan["output"]["processors"].as_array().into_iter().flatten()).cloned().collect()
}

pub(crate) async fn run(app: &Shared, did: i64, p: &Arc<Plugin>, plan: &Value, input: &Value, target: &Path) -> Result<(), String> {
    let dir = target.parent().ok_or("目标目录无效")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建下载目录（{}）：{e}", dir.display()))?;
    let part = target.with_extension("part");
    let r = async {
        if let Some(audio) = plan["output"]["merge"].is_array().then(|| plan["inputs"][1].clone()) {
            // 画面、声音各下一份，合成一个 mp4
            let (pv, pa) = (target.with_extension("v.part"), target.with_extension("a.part"));
            let r = async {
                fetch(app, did, input, &pv).await?;
                fetch(app, did, &audio, &pa).await?;
                tokio::task::block_in_place(|| update(app, did, "state='processing'", &[]));
                let (pv2, pa2, part2) = (pv.clone(), pa.clone(), part.clone());
                tokio::task::spawn_blocking(move || crate::mp4merge::merge_files(&pv2, &pa2, &part2)).await.map_err(|e| e.to_string())?
            }
            .await;
            std::fs::remove_file(&pv).ok();
            std::fs::remove_file(&pa).ok();
            r?;
            return std::fs::rename(&part, target).map_err(|e| e.to_string());
        }
        fetch(app, did, input, &part).await?;
        for step in steps(plan, input) {
            tokio::task::block_in_place(|| update(app, did, "state='processing'", &[]));
            let (pp, s, src) = (p.clone(), step.clone(), part.clone());
            let out = tokio::task::spawn_blocking(move || run_wasm(&pp, &s, &src)).await.map_err(|e| e.to_string())??;
            std::fs::rename(&out, &part).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&part, target).map_err(|e| e.to_string())
    }
    .await;
    if r.is_err() {
        std::fs::remove_file(&part).ok();
    }
    r
}

/// 交给视频下载组件：进度按字节记进内存，总大小、「合成中」写库；粘贴链接建的资源拿到标题、封面后补上
async fn run_ytdlp(app: &Shared, did: i64, rid: i64, url: &str, target: &Path) -> Result<PathBuf, String> {
    let dir = target.parent().ok_or("目标目录无效")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建下载目录（{}）：{e}", dir.display()))?;
    tokio::task::block_in_place(|| update(app, did, "state='downloading'", &[]));
    let on_bytes = |n: u64| {
        live().lock().unwrap_or_else(|x| x.into_inner()).insert(did, n);
    };
    crate::ytdlp::download(
        app,
        url,
        target,
        |t| tokio::task::block_in_place(|| update(app, did, "total=?1", &[&t])),
        &on_bytes,
        || tokio::task::block_in_place(|| update(app, did, "state='processing'", &[])),
        |info| {
            let (title, cover) = (info["title"].as_str().unwrap_or(""), info["thumbnail"].as_str().unwrap_or(""));
            if title.is_empty() {
                return;
            }
            tokio::task::block_in_place(|| {
                let db = app.db();
                let n = db
                    .execute(
                        "UPDATE resources SET title=?1, cover=CASE WHEN ifnull(cover,'')='' THEN ?2 ELSE cover END WHERE id=?3 AND plugin=?4 AND (title IS NULL OR title='' OR title LIKE 'http%')",
                        rusqlite::params![title, cover, rid, crate::ytdlp::LINK_PLUGIN],
                    )
                    .unwrap_or(0);
                if n > 0 {
                    db.execute("UPDATE downloads SET title=?1, cover=?2 WHERE id=?3", rusqlite::params![title, cover, did]).ok();
                }
            });
        },
    )
    .await
}

/// 平台给的下载地址都带签名、有时效：被拒（400 / 401 / 403 / 404 / 410）多半是地址过期了。
/// 真实：视频号记下的是微信缓存里三天前的地址，重试也一直 400；回微信刷新后重新记下就好了
pub const EXPIRED: &str = "下载地址已过期";

fn refused(url: &str, status: u16) -> Option<String> {
    if status < 400 {
        return None;
    }
    if !matches!(status, 400 | 401 | 403 | 404 | 410) {
        return Some(format!("下载失败：服务器返回 {status}"));
    }
    let host = url.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
    let plat = [("video.qq.com", "微信视频号"), ("weixin", "微信"), ("douyin", "抖音"), ("xhscdn", "小红书"), ("xiaohongshu", "小红书"), ("tiktok", "TikTok"), ("bilibili", "哔哩哔哩"), ("kuaishou", "快手")]
        .iter()
        .find(|(k, _)| host.contains(k))
        .map_or("原平台", |(_, n)| n);
    Some(format!("{EXPIRED}（服务器返回 {status}）：请回到{plat}重新打开该内容并刷新，重新记下后点击「重试」"))
}

/// 网络错误换成能看懂的一句，原文（去掉带签名的网址）进日志
pub(crate) fn net_why(e: reqwest::Error) -> String {
    let s = if let Some(code) = e.status() {
        format!("服务器返回 {}", code.as_u16())
    } else if e.is_timeout() {
        "连接超时".into()
    } else if e.is_connect() {
        "网络不通，请检查网络或代理".into()
    } else if e.is_body() || e.is_decode() {
        "连接断开，没有收完".into()
    } else {
        "网络请求没有成功".into()
    };
    crate::elog!("[nuttle] 网络：{s}（{}）", e.without_url());
    s
}

/// 流式下载到 .part；默认带浏览器 UA 和站点 Referer（与 res-downloader 一致），插件给的请求头优先
pub(crate) async fn fetch(app: &Shared, did: i64, input: &Value, part: &Path) -> Result<(), String> {
    let url = input["url"].as_str().unwrap_or("");
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).read_timeout(Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    // header() 是追加不是替换：插件给过的就不带默认的。两个 Referer 一起发，服务器认的是前一个，会回 403
    let own = |k: &str| input["headers"].as_object().is_some_and(|h| h.keys().any(|x| x.eq_ignore_ascii_case(k)));
    let mut req = client.get(url);
    if !own("User-Agent") {
        req = req.header("User-Agent", UA);
    }
    if let Some((scheme, rest)) = url.split_once("://").filter(|_| !own("Referer")) {
        req = req.header("Referer", format!("{scheme}://{}/", rest.split('/').next().unwrap_or("")));
    }
    for (k, v) in input["headers"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            req = req.header(k.as_str(), v);
        }
    }
    let mut resp = req.send().await.map_err(|e| format!("下载失败：{}", net_why(e)))?;
    if let Some(e) = refused(url, resp.status().as_u16()) {
        return Err(e);
    }
    let total = resp.content_length().map(|t| t as i64);
    tokio::task::block_in_place(|| update(app, did, "state='downloading', total=?1", &[&total]));
    let mut f = std::fs::File::create(part).map_err(|e| e.to_string())?;
    let mut n: u64 = 0;
    while let Some(c) = resp.chunk().await.map_err(|e| format!("下载中断：{}", net_why(e)))? {
        f.write_all(&c).map_err(|e| e.to_string())?;
        n += c.len() as u64;
        live().lock().unwrap_or_else(|x| x.into_inner()).insert(did, n);
    }
    f.sync_all().map_err(|e| e.to_string())
}

/// 跑插件声明的 WASM 处理器（ABI v1，与 res-downloader 一致）：rd_init(options JSON) 后按 256 KiB 分块 rd_transform。
/// 模块不能有任何导入（无网络、文件、时钟），内存 ≤ 64 MiB，单次调用有燃料上限。返回输出临时文件
pub fn run_wasm(p: &Plugin, step: &Value, src: &Path) -> Result<PathBuf, String> {
    use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};
    let pid = step["options"]["processor"].as_str().ok_or("plugin-wasm 缺少 options.processor")?;
    let def = &p.manifest["processors"][pid];
    if def["runtime"] != "wasm" || def["apiVersion"] != 1 {
        return Err(format!("插件 {} 没有声明处理器 {pid}", p.id));
    }
    let entry = def["entry"].as_str().unwrap_or("");
    if entry.contains("..") || entry.contains(':') || Path::new(entry).is_absolute() {
        return Err(format!("处理器路径越界：{entry}"));
    }
    let path = p.dir.join(entry);
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > WASM_MAX {
        return Err("WASM 模块超过 8 MiB".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("无法读取 {entry}：{e}"))?;
    // 传给模块的参数去掉宿主字段 processor
    let mut opts = step["options"].clone();
    if let Some(o) = opts.as_object_mut() {
        o.remove("processor");
    }
    let opts = opts.to_string().into_bytes();
    if opts.len() > WASM_OPTIONS_MAX {
        return Err("WASM 参数超过 64 KiB".into());
    }

    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    let engine = Engine::new(&cfg);
    let module = Module::new(&engine, &bytes[..]).map_err(|e| format!("WASM 模块无效：{e}"))?;
    let mut store: Store<StoreLimits> = Store::new(&engine, StoreLimitsBuilder::new().memory_size(WASM_MEM).build());
    store.limiter(|l| l);
    let fuel = |store: &mut Store<StoreLimits>| store.set_fuel(FUEL_PER_CALL).map_err(|e| e.to_string());
    fuel(&mut store)?;
    let inst = Linker::<StoreLimits>::new(&engine).instantiate_and_start(&mut store, &module).map_err(|e| format!("WASM 实例化失败（不允许导入）：{e}"))?;
    let mem = inst.get_memory(&store, "memory").ok_or("WASM 没有导出 memory")?;
    let f = |name: &str| format!("WASM 缺少导出 {name}");
    let version: TypedFunc<(), i32> = inst.get_typed_func(&store, "rd_abi_version").map_err(|_| f("rd_abi_version"))?;
    let alloc: TypedFunc<i32, i32> = inst.get_typed_func(&store, "rd_alloc").map_err(|_| f("rd_alloc"))?;
    let init: TypedFunc<(i32, i32), i32> = inst.get_typed_func(&store, "rd_init").map_err(|_| f("rd_init"))?;
    let transform: TypedFunc<(i32, i32, i32, i32, i32, i32), i32> = inst.get_typed_func(&store, "rd_transform").map_err(|_| f("rd_transform"))?;
    let call_err = |what: &str, e: wasmi::Error| format!("{what} 失败：{e}");

    if version.call(&mut store, ()).map_err(|e| call_err("rd_abi_version", e))? != 1 {
        return Err("不支持的 WASM ABI 版本".into());
    }
    let in_range = |store: &Store<StoreLimits>, ptr: u32, len: u32| (ptr as usize).checked_add(len as usize).is_some_and(|end| end <= mem.data_size(store));
    fuel(&mut store)?;
    let optr = alloc.call(&mut store, opts.len() as i32).map_err(|e| call_err("rd_alloc", e))? as u32;
    if !in_range(&store, optr, opts.len() as u32) {
        return Err("rd_alloc 返回的地址越界".into());
    }
    mem.write(&mut store, optr as usize, &opts).map_err(|e| e.to_string())?;
    fuel(&mut store)?;
    let st = init.call(&mut store, (optr as i32, opts.len() as i32)).map_err(|e| call_err("rd_init", e))?;
    if st != 0 {
        return Err(format!("rd_init 返回 {st}"));
    }
    fuel(&mut store)?;
    let ptr = alloc.call(&mut store, CAPACITY as i32).map_err(|e| call_err("rd_alloc", e))? as u32;
    if !in_range(&store, ptr, CAPACITY) {
        return Err("rd_alloc 返回的地址越界".into());
    }

    let out_path = src.with_extension("wasm-out");
    let r = (|| -> Result<(), String> {
        let mut input = std::fs::File::open(src).map_err(|e| e.to_string())?;
        let mut output = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; CHUNK];
        let mut offset: u64 = 0;
        loop {
            // 读满一块（或到文件尾）
            let mut n = 0;
            while n < CHUNK {
                let k = input.read(&mut buf[n..]).map_err(|e| e.to_string())?;
                if k == 0 {
                    break;
                }
                n += k;
            }
            let fin = n < CHUNK;
            mem.write(&mut store, ptr as usize, &buf[..n]).map_err(|e| e.to_string())?;
            fuel(&mut store)?;
            let len = transform
                .call(&mut store, (ptr as i32, n as i32, CAPACITY as i32, offset as u32 as i32, (offset >> 32) as u32 as i32, fin as i32))
                .map_err(|e| call_err(&format!("rd_transform（偏移 {offset}）"), e))?;
            if len < 0 || len as u32 > CAPACITY {
                return Err(format!("rd_transform 在偏移 {offset} 返回 {len}"));
            }
            let mut out = vec![0u8; len as usize];
            mem.read(&store, ptr as usize, &mut out).map_err(|e| e.to_string())?;
            output.write_all(&out).map_err(|e| e.to_string())?;
            offset += n as u64;
            if fin {
                break;
            }
        }
        output.sync_all().map_err(|e| e.to_string())
    })();
    if r.is_err() {
        std::fs::remove_file(&out_path).ok();
    }
    r.map(|_| out_path)
}

/// 文件名：资源标题去掉非法字符和换行，最长 60 字；空标题用资源 id
pub(crate) fn file_name(title: &str, id: i64) -> String {
    let t: String = title
        .chars()
        .map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
    let t = t.trim_end_matches('.').trim().to_string();
    if t.is_empty() { format!("resource-{id}") } else { t }
}

/// 别的资源的下载记录占着这个路径（含还没落盘的排队 / 进行中任务）；自己重下沿用原名
pub(crate) fn path_taken(db: &rusqlite::Connection, p: &Path, own: i64) -> bool {
    db.query_row("SELECT 1 FROM downloads WHERE path=?1 AND resource_id<>?2", rusqlite::params![p.to_string_lossy(), own], |_| Ok(())).is_ok()
}

/// 同名文件已存在、或已被别的任务占用就加 (2)、(3)…（文件要下完才出现，只看磁盘会让同标题的排队任务撞名）
fn unique(dir: &Path, stem: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let ext = if ext.starts_with('.') { ext.to_string() } else { format!(".{ext}") };
    let mut p = dir.join(format!("{stem}{ext}"));
    let mut i = 2;
    while p.exists() || taken(&p) {
        p = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_download_says_address_expired() {
        let e = refused("https://finder.video.qq.com/251/20302/stodownload?token=x", 400).unwrap();
        assert!(e.starts_with(EXPIRED) && e.contains("微信视频号") && !e.contains("token"), "{e}");
        assert!(refused("https://v3-dy.douyinvod.com/a.mp4", 403).unwrap().contains("抖音"));
        assert_eq!(refused("https://x.com/a", 500).unwrap(), "下载失败：服务器返回 500");
        assert!(refused("https://x.com/a", 206).is_none());
    }

    /// 小红书插件（res-downloader 写法）：画面 + 声音 + 预览三路输入、一步 builtin.media.mux → 翻成两路 merge，预览不下
    #[test]
    fn translates_resd_mux_pipeline_to_merge() {
        let inp = |id: &str| json!({ "id": id, "executor": "http-file", "url": format!("https://sns-video-qc.xhscdn.com/{id}.mp4"), "headers": {}, "extension": ".mp4" });
        let plan = json!({
            "inputs": [inp("video"), inp("audio"), inp("preview")],
            "pipeline": [{ "id": "merged", "executor": "builtin.media.mux", "inputs": ["video", "audio"], "options": { "extension": ".mp4" } }],
            "output": { "input": "merged", "extension": ".mp4", "mime": "video/mp4" }
        });
        let got = mux_to_merge(plan);
        assert_eq!(got["output"]["merge"], json!(["video", "audio"]));
        assert_eq!(got["inputs"].as_array().unwrap().len(), 2, "预览这类辅助输入不下载");
        assert_eq!(got["inputs"][1]["id"], "audio");
        // 不是这种写法的原样返回
        let single = json!({ "inputs": [inp("video")], "output": { "input": "video" } });
        assert_eq!(mux_to_merge(single.clone()), single);
        let other = json!({ "inputs": [inp("a"), inp("b")], "pipeline": [{ "id": "x", "executor": "builtin.hls", "inputs": ["a", "b"] }], "output": { "input": "x" } });
        assert_eq!(mux_to_merge(other.clone()), other, "别的执行器不碰");
    }

    #[test]
    fn names_files_safely() {
        assert_eq!(file_name("不挨骂长不大\n#职场/管理?", 3), "不挨骂长不大 #职场 管理");
        assert_eq!(file_name("  ...  ", 7), "resource-7");
        assert_eq!(file_name(&"长".repeat(100), 1).chars().count(), 60);
    }

    #[test]
    fn paused_queue_claims_only_live_items_once() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE downloads(id INTEGER PRIMARY KEY, resource_id INTEGER, state TEXT, updated INTEGER);
            INSERT INTO downloads VALUES(4,40,'queued',0),(5,50,'queued',0)").unwrap();
        assert_eq!(claim(&db, 4, 40, true).unwrap(), None);
        assert_eq!(claim(&db, 4, 42, false).unwrap(), Some(false));
        assert_eq!(claim(&db, 4, 40, false).unwrap(), Some(true));
        assert_eq!(claim(&db, 4, 40, false).unwrap(), Some(false));
        assert_eq!(clear_queued(&db).unwrap(), 1);
        assert_eq!(claim(&db, 5, 50, false).unwrap(), Some(false));
    }

    /// 任务入库：重启后进行中的标成中断；分状态计数；清理已结束只删记录
    #[test]
    fn persists_tasks_and_recovers() {
        let dir = std::env::temp_dir().join(format!("nuttle-dl-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        for (rid, st) in [(1, "downloading"), (2, "done"), (3, "failed"), (4, "queued")] {
            db.execute("INSERT INTO downloads (resource_id, plugin, title, state, created, updated) VALUES (?1,'p','t',?2,?1,?1)", rusqlite::params![rid, st]).unwrap();
        }
        assert_eq!(recover(&db).unwrap(), 2);
        let l = list(&db, "", 50).unwrap();
        assert_eq!(l["counts"], json!({ "all": 4, "active": 0, "done": 1, "failed": 3, "queued": 0 }));
        assert_eq!(l["items"][0]["resource_id"], 4, "新的在前");
        assert!(job(&db, 1).unwrap()["error"].as_str().unwrap().contains("中断"));
        assert_eq!(clear_finished(&db).unwrap(), 4);
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 「已有可用任务」口径：在下 / 处理中 / 排队 / 已下好且文件还在 = 已有；失败、文件丢了 = 要重新下
    #[test]
    fn tells_usable_jobs_from_ones_to_redo() {
        let dir = std::env::temp_dir().join(format!("nuttle-dl-usable-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        let kept = dir.join("kept.mp4");
        std::fs::write(&kept, b"x").unwrap();
        let gone = dir.join("gone.mp4").to_string_lossy().to_string();
        for (rid, st, path) in [(1, "queued", None), (2, "downloading", None), (3, "processing", None), (4, "done", Some(kept.to_string_lossy().to_string())), (5, "done", Some(gone)), (6, "failed", None)] {
            db.execute("INSERT INTO downloads (resource_id, plugin, title, state, path, created, updated) VALUES (?1,'p','t',?2,?3,?1,?1)", rusqlite::params![rid, st, path]).unwrap();
        }
        let got: Vec<i64> = (1..=7).filter(|&i| usable(&db, i).is_some()).collect();
        assert_eq!(got, vec![1, 2, 3, 4], "文件丢了的已完成、失败的、没有任务的都要重新下");
        drop(db);
    }

    /// ABI v1：用 res-downloader 示例 wasm-xor（每字节异或 key），跨 3 个分块，输出与逐字节异或一致
    #[test]
    fn runs_wasm_processor_abi_v1() {
        let dir = std::env::temp_dir().join(format!("nuttle_wasm_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("decrypt.wasm"), include_bytes!("../../tests/fixtures/wasm-xor.wasm")).unwrap();
        std::fs::write(dir.join("main.js"), "").unwrap();
        std::fs::write(dir.join("plugin.json"), json!({
            "id": "example.wasm-xor", "version": "1.0.0", "apiVersion": 1, "runtime": "javascript", "entry": "main.js",
            "permissions": { "domains": ["api.example.com"], "capabilities": ["process-download"] },
            "processors": { "xor": { "runtime": "wasm", "entry": "decrypt.wasm", "apiVersion": 1 } }
        }).to_string()).unwrap();
        let p = plugins::load_one(&dir, true).unwrap();
        let data: Vec<u8> = (0..600 * 1024).map(|i| (i % 251) as u8).collect();
        let src = dir.join("in.part");
        std::fs::write(&src, &data).unwrap();
        let out = run_wasm(&p, &json!({ "type": "plugin-wasm", "options": { "processor": "xor", "key": 90 } }), &src).unwrap();
        let got = std::fs::read(&out).unwrap();
        assert_eq!(got.len(), data.len());
        assert!(got.iter().zip(&data).all(|(g, d)| *g == d ^ 90));
        assert!(run_wasm(&p, &json!({ "options": { "processor": "nope" } }), &src).is_err(), "没声明的处理器要拒");
        std::fs::remove_dir_all(&dir).ok();
    }
}
