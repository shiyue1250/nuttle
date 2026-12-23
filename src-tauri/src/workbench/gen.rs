//! 生成提交与废片预检：给视频作品（21c）的镜头花钱生成片段。
//! 花钱分两步：**提议**（每镜冻结一份请求快照，报段数 · 秒数 · 预估费用；余额要去服务商控制台看）→ 用户同意后**提交**；
//! 同一份提议先只交第 1 段，人看过点「采用」才放开批量；重拍 = 对这一镜重新提议（重新报价）。
//! 提交时请求已发出、结果没回来（超时 / 断线）记为「结果不明」，**不自动重提**——人去服务商那里查过再决定。
//! 生成完下载到 `<数据目录>/gen/`，挂到那一镜的片段里；界面抽 4 帧交看图模型质检（自己烧了字幕、和商品图对不上 → 废片）。
//! 只用用户自己的密钥（系统凭据管理器 `gen:<服务商>`）；单价由用户填，没填就不报费用。
//! 服务商：阿里云百炼（DashScope）视频生成异步任务接口——模型名由用户按控制台填。

use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, now, Shared};

const DEFAULT_BASE: &str = "https://dashscope.aliyuncs.com/api/v1";
const DUR_MIN: f64 = 2.0;
const DUR_MAX: f64 = 10.0;

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 设置 `gen` = {base, model, size, price_per_sec, currency}；密钥另存
pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "gen", "{}")).unwrap_or_else(|_| json!({}));
    json!({ "provider": "dashscope", "base": v["base"].as_str().filter(|s| !s.is_empty()).unwrap_or(DEFAULT_BASE), "model": v["model"].as_str().unwrap_or(""),
            "size": v["size"].as_str().unwrap_or("1280*720"), "price_per_sec": v["price_per_sec"], "currency": v["currency"].as_str().unwrap_or("元"),
            "has_key": !key().is_empty() })
}

fn entry() -> Option<keyring::Entry> {
    keyring::Entry::new("dev.nuttle.desktop", "gen:dashscope").ok()
}

fn key() -> String {
    entry().and_then(|e| e.get_password().ok()).unwrap_or_default()
}

pub fn save_config(db: &Connection, b: &Value) -> Result<Value, String> {
    let mut v: Value = serde_json::from_str(&store::setting(db, "gen", "{}")).unwrap_or_else(|_| json!({}));
    for k in ["base", "model", "size", "currency"] {
        if let Some(s) = b[k].as_str() {
            v[k] = json!(s.trim());
        }
    }
    if !b["price_per_sec"].is_null() {
        v["price_per_sec"] = match b["price_per_sec"].as_f64() {
            Some(p) if p >= 0.0 => json!(p),
            _ => Value::Null,
        };
    }
    if let Some(k) = b["key"].as_str().filter(|s| !s.is_empty()) {
        entry().ok_or("无法打开系统凭据管理器")?.set_password(k.trim()).map_err(|e| format!("密钥无法存入系统凭据管理器：{e}"))?;
    }
    store::set_setting(db, "gen", &v.to_string()).map_err(ie)?;
    Ok(config(db))
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>("id")?, "piece_id": r.get::<_, i64>("piece_id")?, "shot": r.get::<_, i64>("shot")?, "proposal": r.get::<_, String>("proposal")?,
        "state": r.get::<_, String>("state")?, "request": serde_json::from_str::<Value>(&r.get::<_, String>("request")?).unwrap_or(Value::Null),
        "task_id": r.get::<_, Option<String>>("task_id")?, "file": r.get::<_, Option<String>>("file")?, "seconds": r.get::<_, f64>("seconds")?,
        "qc": r.get::<_, Option<String>>("qc")?.and_then(|s| serde_json::from_str::<Value>(&s).ok()), "error": r.get::<_, Option<String>>("error")?,
        "created": r.get::<_, i64>("created")?, "updated": r.get::<_, i64>("updated")?,
    }))
}

pub fn jobs(db: &Connection, piece: i64) -> Result<Vec<Value>, String> {
    db.prepare("SELECT * FROM gen_jobs WHERE piece_id=?1 ORDER BY id").map_err(ie)?.query_map([piece], row).map_err(ie)?.collect::<rusqlite::Result<_>>().map_err(ie)
}

fn job(db: &Connection, id: i64) -> Result<Value, String> {
    db.query_row("SELECT * FROM gen_jobs WHERE id=?1", [id], row).optional().map_err(ie)?.ok_or_else(|| "没有该生成任务".into())
}

fn set_state(db: &Connection, id: i64, state: &str, extra: &[(&str, Value)]) -> Result<(), String> {
    db.execute("UPDATE gen_jobs SET state=?1, updated=?2 WHERE id=?3", params![state, now(), id]).map_err(ie)?;
    for (col, v) in extra {
        let v: rusqlite::types::Value = match v {
            Value::Null => rusqlite::types::Value::Null,
            Value::String(s) => s.clone().into(),
            x => x.to_string().into(),
        };
        db.execute(&format!("UPDATE gen_jobs SET {col}=?1 WHERE id=?2"), params![v, id]).map_err(ie)?;
    }
    Ok(())
}

/// 还在等服务商结果（查进度时才能改它的状态）
fn still_polling(db: &Connection, id: i64) -> bool {
    db.query_row("SELECT state FROM gen_jobs WHERE id=?1", [id], |r| r.get::<_, String>(0)).is_ok_and(|s| matches!(s.as_str(), "submitted" | "running" | "unknown"))
}

/// 这一镜的提示词：画面 + 景别 + 作用，末尾固定要求不要文字（自己烧字幕是最常见的废片）
fn prompt(s: &Value) -> String {
    let mut p = s["visual"].as_str().unwrap_or("").trim().to_string();
    if let Some(z) = s["size"].as_str().filter(|z| !z.is_empty()) {
        p += &format!("。{z}");
    }
    if let Some(r) = s["role"].as_str().filter(|z| !z.is_empty()) {
        p += &format!("。这一镜的作用：{r}");
    }
    p + "。画面里不要出现任何文字、字幕或水印。"
}

/// 提议：给作品的这几镜（空 = 还没有采用片段的镜）各冻结一份请求快照，返回报价。不花钱
pub fn propose(db: &Connection, piece: i64, shots: &[u64]) -> Result<Value, String> {
    let cfg = config(db);
    if cfg["model"].as_str().is_none_or(str::is_empty) {
        return Err("请先在「生成设置」中填写模型名（以服务商控制台为准）".into());
    }
    let p = crate::pieces::get(db, piece)?;
    let list = p["work"]["shots"].as_array().cloned().ok_or("这不是视频作品，没有镜头")?;
    let pick: Vec<&Value> = list.iter().filter(|s| {
        let n = s["n"].as_u64().unwrap_or(0);
        if shots.is_empty() { !s["clips"].as_array().is_some_and(|c| c.iter().any(|x| x["used"] == true)) } else { shots.contains(&n) }
    }).filter(|s| s["visual"].as_str().is_some_and(|v| !v.trim().is_empty())).collect();
    if pick.is_empty() {
        return Err("没有可生成的镜头（要有「画面」描述；已采用片段的镜默认跳过）".into());
    }
    // 精确到毫秒（原来到秒，同一秒两次提议并成一份，批量时同一镜生成两次）
    let proposal = format!("p{}-{piece}", chrono::Utc::now().timestamp_millis());
    let t = now();
    let mut secs = 0.0;
    for s in &pick {
        let d = (s["t1"].as_f64().unwrap_or(0.0) - s["t0"].as_f64().unwrap_or(0.0)).round().clamp(DUR_MIN, DUR_MAX);
        let req = json!({ "provider": "dashscope", "base": cfg["base"], "model": cfg["model"], "prompt": prompt(s), "duration": d, "size": cfg["size"] });
        let hash = hex::encode(Sha256::digest(req.to_string().as_bytes()));
        db.execute("INSERT INTO gen_jobs (piece_id, shot, proposal, state, request, req_hash, seconds, created, updated) VALUES (?1,?2,?3,'proposed',?4,?5,?6,?7,?7)",
                   params![piece, s["n"].as_i64().unwrap_or(0), proposal, req.to_string(), hash, d, t]).map_err(ie)?;
        secs += d;
    }
    let cost = cfg["price_per_sec"].as_f64().map(|p| (p * secs * 100.0).round() / 100.0);
    Ok(json!({ "proposal": proposal, "segments": pick.len(), "seconds": secs, "cost": cost, "currency": cfg["currency"], "model": cfg["model"],
               "balance": "去服务商控制台看", "has_key": cfg["has_key"], "first_only": true }))
}

/// 报价时点了取消：删掉这份提议里还没交的（交过的留着，钱可能已经花了）（原来取消后列表里还能直接点生成、不再报价）
pub fn cancel(db: &Connection, proposal: &str) -> Result<Value, String> {
    let n = db.execute("DELETE FROM gen_jobs WHERE proposal=?1 AND state='proposed'", [proposal]).map_err(ie)?;
    Ok(json!({ "removed": n }))
}

/// 提交：这份提议里还没有「采用」过的，只交第 1 段；采用过一段后才交其余的。返回交了哪些
pub async fn submit(app: &Shared, proposal: &str) -> Result<Value, String> {
    let p = proposal.to_string();
    let (todo, accepted): (Vec<Value>, bool) = store::with_db(app, move |db| -> Result<_, String> {
        let all: Vec<Value> = db.prepare("SELECT * FROM gen_jobs WHERE proposal=?1 ORDER BY shot").map_err(ie)?.query_map([&p], row).map_err(ie)?.collect::<rusqlite::Result<_>>().map_err(ie)?;
        let accepted = all.iter().any(|j| j["state"] == "accepted");
        // 被服务商明确拒绝（4xx）的没花钱，可以再交（原来第 1 段被拒后整份提议卡死）
        Ok((all.into_iter().filter(|j| j["state"] == "proposed" || j["state"] == "failed").collect(), accepted))
    }).await?;
    if todo.is_empty() {
        return Err("该提议已没有待提交的内容".into());
    }
    let started = store::with_db(app, {
        let p = proposal.to_string();
        move |db| db.query_row("SELECT COUNT(*) FROM gen_jobs WHERE proposal=?1 AND state NOT IN ('proposed', 'failed')", [&p], |r| r.get::<_, i64>(0)).unwrap_or(0)
    }).await;
    if started > 0 && !accepted {
        return Err("请先查看第 1 段，点击「采用」后再批量生成".into());
    }
    let batch: Vec<Value> = if accepted { todo } else { todo.into_iter().take(1).collect() };
    let k = tokio::task::spawn_blocking(key).await.unwrap_or_default();
    if k.is_empty() {
        return Err("请先在「生成设置」中填写百炼 API Key".into());
    }
    let client = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().map_err(ie)?;
    let mut out = vec![];
    for j in batch {
        let id = j["id"].as_i64().unwrap_or(0);
        let r = &j["request"];
        // 先记「发送中」：进程中途退出也看得出这一段可能已经花了钱。只认还是「待提交」的那一行——
        // 两个窗口同时点，只有一个改得动，另一个跳过（原来先读后改，会交两次、扣两次钱）
        let claimed = store::with_db(app, move |db| db.execute("UPDATE gen_jobs SET state='sending', updated=?1 WHERE id=?2 AND state IN ('proposed', 'failed')", params![now(), id]).map_err(ie)).await?;
        if claimed == 0 {
            continue;
        }
        let body = json!({ "model": r["model"], "input": { "prompt": r["prompt"] }, "parameters": { "size": r["size"], "duration": r["duration"] } });
        let url = format!("{}/services/aigc/video-generation/video-synthesis", r["base"].as_str().unwrap_or(DEFAULT_BASE).trim_end_matches('/'));
        let res = client.post(url).bearer_auth(&k).header("X-DashScope-Async", "enable").json(&body).send().await;
        let (state, extra) = match res {
            Ok(res) if res.status().is_success() => {
                let v: Value = res.json().await.unwrap_or(Value::Null);
                match v["output"]["task_id"].as_str() {
                    Some(t) => ("submitted", vec![("task_id", json!(t))]),
                    None => ("unknown", vec![("error", json!(format!("服务商返回 200，但没有任务编号：{}", crate::insights::cut(&v.to_string(), 200))))]),
                }
            }
            // 明确拒绝（4xx）：没花钱，可以改了再提
            Ok(res) if res.status().is_client_error() => {
                let s = res.status().as_u16();
                let t = res.text().await.unwrap_or_default();
                ("failed", vec![("error", json!(format!("服务商拒绝（{s}）：{}", crate::insights::cut(&t, 300))))])
            }
            Ok(res) => ("unknown", vec![("error", json!(format!("服务商返回 {}，无法确认是否已受理", res.status().as_u16())))]),
            Err(e) => ("unknown", vec![("error", json!(format!("已发出但未收到回复（{}），可能已扣费；请到控制台核对，不会自动重新提交", e.without_url())))]),
        };
        store::with_db(app, move |db| set_state(db, id, state, &extra)).await?;
        out.push(json!({ "id": id, "shot": j["shot"], "state": state }));
    }
    Ok(json!({ "submitted": out }))
}

/// 问一次任务进度；成了就下载到 <数据目录>/gen/ 并挂到那一镜。返回最新的任务
pub async fn poll(app: &Shared, id: i64) -> Result<Value, String> {
    let j = store::with_db(app, move |db| job(db, id)).await?;
    let Some(task) = j["task_id"].as_str().map(String::from) else { return Ok(j) };
    if !matches!(j["state"].as_str(), Some("submitted" | "running" | "unknown")) {
        return Ok(j);
    }
    let k = tokio::task::spawn_blocking(key).await.unwrap_or_default();
    let base = j["request"]["base"].as_str().unwrap_or(DEFAULT_BASE).trim_end_matches('/').to_string();
    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().map_err(ie)?;
    let v: Value = client.get(format!("{base}/tasks/{task}")).bearer_auth(&k).send().await.map_err(|e| e.without_url().to_string())?.json().await.map_err(ie)?;
    match v["output"]["task_status"].as_str().unwrap_or("") {
        "SUCCEEDED" => {
            let url = v["output"]["video_url"].as_str().ok_or("任务成功但没有视频地址")?;
            let bytes = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("下载失败：{}", crate::downloads::net_why(e)))?.bytes().await.map_err(ie)?;
            let dir = app.data.join("gen").join(j["piece_id"].to_string());
            // 异步写盘，不占着运行时线程
            tokio::fs::create_dir_all(&dir).await.map_err(ie)?;
            let f = dir.join(format!("镜{:02}-{id}.mp4", j["shot"].as_i64().unwrap_or(0)));
            tokio::fs::write(&f, &bytes).await.map_err(ie)?;
            let fs = f.to_string_lossy().to_string();
            let (piece, shot) = (j["piece_id"].as_i64().unwrap_or(0), j["shot"].as_u64().unwrap_or(0));
            store::with_db(app, move |db| {
                // 两次查询重叠时，晚回来的那次不把已采用 / 废片改回「生成完」
                if !still_polling(db, id) {
                    return Ok(());
                }
                set_state(db, id, "done", &[("file", json!(fs.clone()))])?;
                crate::works::add_clip(db, piece, shot, &fs)
            }).await?;
        }
        "FAILED" | "CANCELED" => {
            let e = format!("服务商说失败：{}", v["output"]["message"].as_str().or(v["message"].as_str()).unwrap_or(""));
            store::with_db(app, move |db| if still_polling(db, id) { set_state(db, id, "failed", &[("error", json!(e))]) } else { Ok(()) }).await?;
        }
        // UNKNOWN 多是任务查询过期（超过 24 小时），可能已经生成并扣费：记成「结果不明」，不进可再交的 failed
        "UNKNOWN" => {
            let e = "服务商查不到这个任务了（多半超过 24 小时），可能已经扣费：先去控制台查，不会自动重提".to_string();
            store::with_db(app, move |db| if still_polling(db, id) { set_state(db, id, "unknown", &[("error", json!(e))]) } else { Ok(()) }).await?;
        }
        _ => store::with_db(app, move |db| if still_polling(db, id) { set_state(db, id, "running", &[]) } else { Ok(()) }).await?,
    }
    store::with_db(app, move |db| job(db, id)).await
}

/// 人点：采用（放开批量）/ 废弃
pub fn mark(db: &Connection, id: i64, state: &str) -> Result<Value, String> {
    if !matches!(state, "accepted" | "dropped") {
        return Err("只能采用或废弃".into());
    }
    let j = job(db, id)?;
    if !matches!(j["state"].as_str(), Some("done" | "qc_fail" | "accepted" | "dropped")) {
        return Err("尚未生成完成".into());
    }
    set_state(db, id, state, &[])?;
    if let Some(f) = j["file"].as_str() {
        crate::works::use_clip(db, j["piece_id"].as_i64().unwrap_or(0), j["shot"].as_u64().unwrap_or(0), f, state == "accepted").ok();
    }
    job(db, id)
}

/// 质检：界面抽的 4 帧（jpeg base64）+ 可选商品图，交看图模型；烧了字幕或对不上商品 → 废片（qc_fail）
pub async fn qc(db: &std::sync::Mutex<Connection>, cfg: &crate::llm::Cfg, id: i64, frames: &[String], product: Option<&Path>) -> Result<Value, String> {
    let j = job(&db.lock().unwrap_or_else(|e| e.into_inner()), id)?;
    // 只质检刚生成完的（原来不看状态，已采用的被判废片前后矛盾、还在生成的判了废片就不再查、付了钱的视频不下载）
    if j["state"] != "done" {
        return Err("仅可质检刚生成完成、尚未采用或废弃的片段".into());
    }
    let mut c = vec![json!({ "type": "text", "text": format!("这是 AI 生成的一段视频里均匀抽出的 {} 帧{}。要求的画面：{}\n逐项判断，只回 JSON：{{\"subtitles\": 帧里有没有字幕 / 文字 / 水印（true/false）, \"product_match\": {}, \"ok\": 能不能用（true/false）, \"issues\": [一句话的问题]}}",
        frames.len(), if product.is_some() { "，最后一张是商品图" } else { "" }, j["request"]["prompt"].as_str().unwrap_or(""),
        if product.is_some() { "画面里的商品和商品图是不是同一件（true/false）" } else { "null" }) })];
    for f in frames.iter().take(4) {
        c.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", f.trim_start_matches("data:image/jpeg;base64,")) } }));
    }
    if let Some(p) = product {
        use base64::Engine;
        let b = std::fs::read(p).map_err(|e| format!("商品图无法读取：{e}"))?;
        c.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)) } }));
    }
    let t = crate::llm::chat_content(cfg, &cfg.model, "你是短视频质检员，只回 JSON。", json!(c)).await?;
    let v: Value = t.find('{').zip(t.rfind('}')).and_then(|(a, b)| serde_json::from_str(&t[a..=b]).ok()).ok_or("质检模型未返回 JSON")?;
    let bad = v["subtitles"] == true || v["product_match"] == false || v["ok"] == false;
    let db = db.lock().unwrap_or_else(|e| e.into_inner());
    let state = if bad { "qc_fail" } else { j["state"].as_str().unwrap_or("done") };
    set_state(&db, id, state, &[("qc", v.clone())])?;
    job(&db, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::{get, post}, Router};
    use std::sync::{Arc, Mutex};

    /// 假百炼：提交回任务号、查询回成功 + 视频地址；第 2 次提交断线（结果不明）。走一遍：提议报价 → 只交第 1 段 → 批量被拦 → 采用 → 批量
    #[tokio::test(flavor = "multi_thread")]
    async fn propose_then_first_segment_then_batch_and_unknown_is_never_resubmitted() {
        let hits = Arc::new(Mutex::new(0));
        let h2 = hits.clone();
        let srv = Router::new()
            .route("/api/v1/services/aigc/video-generation/video-synthesis", post(move |body: String| {
                let h2 = h2.clone();
                async move {
                    let n = { let mut g = h2.lock().unwrap(); *g += 1; *g };
                    assert!(body.contains("不要出现任何文字"));
                    // 第 3 次：网关错误，收没收到不知道
                    if n == 3 { return (axum::http::StatusCode::BAD_GATEWAY, axum::Json(json!({}))); }
                    (axum::http::StatusCode::OK, axum::Json(json!({ "output": { "task_id": format!("t{n}"), "task_status": "PENDING" } })))
                }
            }))
            .route("/api/v1/tasks/{t}", get(|| async { axum::Json(json!({ "output": { "task_status": "SUCCEEDED", "video_url": "VIDEO" } })) }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-gen-{}", std::process::id()));
        let _rm = store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(store::open(dir).unwrap());
        let piece = {
            let db = app.db();
            let p = crate::pieces::save(&db, &json!({ "kind": "video", "title": "同款" }), "human").unwrap();
            let shots: Vec<Value> = (1..=3).map(|n| json!({ "n": n, "t0": 0, "t1": if n == 1 { 1.2 } else { 30.0 }, "visual": format!("第 {n} 镜画面"), "clips": [] })).collect();
            db.execute("UPDATE pieces SET work=?1 WHERE id=?2", params![json!({ "shots": shots }).to_string(), p["id"].as_i64()]).unwrap();
            assert!(propose(&db, p["id"].as_i64().unwrap(), &[]).unwrap_err().contains("模型名"));
            save_config(&db, &json!({ "base": format!("http://127.0.0.1:{port}/api/v1"), "model": "wan-test", "price_per_sec": 0.5, "key": "sk-test" })).unwrap();
            p["id"].as_i64().unwrap()
        };
        let q = propose(&app.db(), piece, &[]).unwrap();
        // 第 1 镜 1.2 秒按最短 2 秒、其余 30 秒按最长 10 秒：共 22 秒 × 0.5 = 11 元
        assert_eq!((q["segments"].as_u64(), q["seconds"].as_f64(), q["cost"].as_f64()), (Some(3), Some(22.0), Some(11.0)));
        let pid = q["proposal"].as_str().unwrap().to_string();
        let r = submit(&app, &pid).await.unwrap();
        assert_eq!(r["submitted"].as_array().unwrap().len(), 1, "先只交第 1 段");
        assert!(submit(&app, &pid).await.unwrap_err().contains("采用"));
        let first = r["submitted"][0]["id"].as_i64().unwrap();
        // 查询：成功，但视频地址是假的（VIDEO）→ 下载失败报错，任务停在原状态不丢
        assert!(poll(&app, first).await.is_err());
        // 直接把第 1 段标成生成完（下载在真实环境测）
        { let db = app.db(); set_state(&db, first, "done", &[("file", json!("/tmp/x.mp4"))]).unwrap(); mark(&db, first, "accepted").unwrap(); }
        let r = submit(&app, &pid).await.unwrap();
        let st: Vec<&str> = r["submitted"].as_array().unwrap().iter().map(|x| x["state"].as_str().unwrap()).collect();
        assert_eq!(st, ["submitted", "unknown"], "第 3 段网关错误 = 结果不明");
        assert!(submit(&app, &pid).await.unwrap_err().contains("没有待提交"), "结果不明的不再自动提交");
        assert_eq!(*hits.lock().unwrap(), 3);
        let _ = std::fs::remove_file("/tmp/x.mp4");
        let _ = entry().map(|e| e.delete_credential());
    }

    #[test]
    fn prompt_asks_for_no_text() {
        let p = prompt(&json!({ "visual": "病床上的孩子", "size": "近景", "role": "钩子" }));
        assert_eq!(p, "病床上的孩子。近景。这一镜的作用：钩子。画面里不要出现任何文字、字幕或水印。");
    }
}
