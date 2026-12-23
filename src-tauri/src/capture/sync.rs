//! 多设备同步第一期：经一个几台电脑都能访问的文件夹（NAS、网盘同步目录）同步**采集内容**。
//! 每台电脑只往 `<同步文件夹>/nuttle-sync/<设备编号>/` 写不可变的压缩文件（一批新的原始记录，`000001.jsonl.gz` 递增），
//! 读别的电脑写的、走和采集同一个入库函数（`store::ingest_rows`），整理结果一致。
//! 同步进来的原始记录 `source = sync`，不再写出去；它们产生的实体行号区间记进 `sync_skip`，推送跳过（同步来的不再推送）。
//! 媒体文件、标记 / 主题 / 在做 / 分析（第二期）不同步。启动 1 分钟后一次，之后每 5 分钟。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::store::{self, Shared};

/// 一个文件最多装多少条原始记录
const PER_FILE: i64 = 2000;
/// 一轮最多写出几个文件、读入几个文件（其余下一轮）
const FILES_PER_RUN: usize = 20;
/// 推送要跳过的实体行号区间，只留最近这么多段
const SKIP_KEEP: usize = 200;

fn config(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "sync", "{}")).unwrap_or_else(|_| json!({}))
}

fn put(db: &Connection, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut c = config(db);
    f(&mut c);
    store::set_setting(db, "sync", &c.to_string()).map_err(|e| e.to_string())
}

/// 本机的设备编号（第一次用时生成）
fn device(db: &Connection) -> String {
    let d = config(db)["device"].as_str().unwrap_or("").to_string();
    if !d.is_empty() {
        return d;
    }
    let mut b = [0u8; 6];
    getrandom::fill(&mut b).ok();
    let d: String = b.iter().map(|x| format!("{x:02x}")).collect();
    put(db, |c| c["device"] = json!(d.clone())).ok();
    d
}

/// 设置页：开没开、文件夹、本机编号、上次同步、看到的其他设备
pub fn view(db: &Connection) -> Value {
    let c = config(db);
    let dir = c["dir"].as_str().unwrap_or("");
    let others: Vec<Value> = if dir.is_empty() {
        vec![]
    } else {
        let me = device(db);
        std::fs::read_dir(Path::new(dir).join("nuttle-sync"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().to_string();
                (id != me).then(|| {
                    let files = files_of(&e.path());
                    let at = files.last().and_then(|f| f.metadata().ok()).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
                    json!({ "device": id, "name": read_name(&e.path()), "files": files.len(), "at": at, "read": c["read"][&id] })
                })
            })
            .collect()
    };
    json!({ "on": c["on"] == true, "dir": dir, "device": device(db), "name": c["name"], "last": c["last"], "others": others })
}

fn read_name(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join("device.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).map(|v| v["name"].clone()).unwrap_or(Value::Null)
}

/// {on?, dir?, name?}：文件夹要已存在、绝对路径；打开时没选文件夹报错
pub fn save(db: &Connection, b: &Value) -> Result<Value, String> {
    // 传空 = 不用同步文件夹了：清掉路径和进度、关掉（以前选过就清不回去）
    if b["dir"].as_str().is_some_and(|d| d.trim().is_empty()) {
        put(db, |c| {
            c["dir"] = json!("");
            c["on"] = json!(false);
            c["sent"] = json!(0);
            c["read"] = json!({});
            c["bad"] = json!([]);
            c["last"] = Value::Null;
        })?;
        return Ok(view(db));
    }
    if let Some(d) = b["dir"].as_str() {
        let p = Path::new(d.trim());
        if !p.is_absolute() || !p.is_dir() {
            return Err(format!("不是存在的文件夹：{d}"));
        }
        let d = d.trim().trim_end_matches(['/', '\\']).to_string();
        // 换了文件夹：写出、读入的进度都从头算（原来不清，换了文件夹历史永远写不过去、别人的新文件被跳过）
        put(db, |c| {
            if c["dir"].as_str() != Some(d.as_str()) {
                c["sent"] = json!(0);
                c["read"] = json!({});
                c["bad"] = json!([]);
            }
            c["dir"] = json!(d);
        })?;
    }
    if let Some(n) = b["name"].as_str() {
        put(db, |c| c["name"] = json!(n.trim().chars().take(40).collect::<String>()))?;
    }
    if let Some(on) = b["on"].as_bool() {
        if on && config(db)["dir"].as_str().unwrap_or("").is_empty() {
            return Err("请先选择同步文件夹".into());
        }
        put(db, |c| c["on"] = json!(on))?;
    }
    Ok(view(db))
}

/// 一台设备目录里的同步文件，按序号排
fn files_of(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".jsonl.gz")).collect();
    v.sort();
    v
}

fn seq_of(p: &Path) -> u64 {
    p.file_name().and_then(|n| n.to_str()).and_then(|n| n.split('.').next()).and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn locked(db: &std::sync::Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

/// 写出：本机新采到（不是同步进来）的原始记录，每 PER_FILE 条一个文件；先写临时文件再改名，别的电脑读不到半截。
/// 只在查库、记进度时拿库锁，写网络文件夹（NAS 掉线时可能挂几十秒）不拿
fn export(db: &std::sync::Mutex<Connection>, root: &Path, me: &str) -> Result<usize, String> {
    let dir = root.join(me);
    std::fs::create_dir_all(&dir).map_err(|e| format!("同步文件夹无法写入：{e}"))?;
    let (name, mut cur) = {
        let c = config(&locked(db));
        (c["name"].clone(), c["sent"].as_i64().unwrap_or(0))
    };
    std::fs::write(dir.join("device.json"), json!({ "name": name, "app": env!("CARGO_PKG_VERSION") }).to_string()).ok();
    let mut next = files_of(&dir).last().map(|p| seq_of(p)).unwrap_or(0) + 1;
    let mut n = 0;
    for _ in 0..FILES_PER_RUN {
        let rows: Vec<(i64, i64, String, String, String)> = locked(db)
            .prepare("SELECT id, ts, source, url, body FROM raw WHERE id > ?1 AND source <> 'sync' ORDER BY id LIMIT ?2")
            .and_then(|mut s| s.query_map(params![cur, PER_FILE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect())
            .map_err(|e| e.to_string())?;
        let Some(last) = rows.last().map(|r| r.0) else { break };
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        for (_, ts, source, url, body) in &rows {
            writeln!(gz, "{}", json!({ "ts": ts, "source": source, "url": url, "body": body })).map_err(|e| e.to_string())?;
        }
        let bytes = gz.finish().map_err(|e| e.to_string())?;
        let (tmp, done) = (dir.join(format!("{next:06}.tmp")), dir.join(format!("{next:06}.jsonl.gz")));
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &done)).map_err(|e| format!("同步文件无法写入：{e}"))?;
        n += rows.len();
        cur = last;
        next += 1;
        put(&locked(db), |c| c["sent"] = json!(cur))?;
    }
    Ok(n)
}

/// 10 分钟内写出 / 改过的文件：可能还在经网盘同步过来
fn young(f: &Path) -> bool {
    // ponytail: 单测当场写文件、全都「刚写出」，测试里不按新旧等
    if cfg!(test) {
        return false;
    }
    std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < 600)
}

/// 读一个同步文件（在锁外）：坏的 / 半截的返回 Err，由调用方记下跳过
fn read_file(f: &Path) -> Result<Vec<Value>, String> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(f).map_err(|e| e.to_string())?).read_to_string(&mut text).map_err(|e| e.to_string())?;
    Ok(text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|mut v| {
        v["source"] = json!("sync");
        v
    }).collect())
}

/// 读入：别的设备写的、还没读过的文件，逐个入库；它们产生的实体行号记进推送跳过区间。
/// 读文件在锁外，入库那一下拿锁（行号区间里不会混进本机同时采到的）；坏文件记进 bad 跳过，不让整轮停
fn import(db: &std::sync::Mutex<Connection>, root: &Path, me: &str) -> Result<usize, String> {
    let mut n = 0;
    let mut budget = FILES_PER_RUN;
    for e in std::fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
        let id = e.file_name().to_string_lossy().to_string();
        if id == me || !e.path().is_dir() {
            continue;
        }
        let files = files_of(&e.path());
        let mut done = config(&locked(db))["read"][&id].as_u64().unwrap_or(0);
        // 对方目录被清空、序号从头来过：本机记的读到 N 比它现有的最大序号还大，从头读（不然前 N 个新文件被静默跳过）
        if files.last().map(|f| seq_of(f)).unwrap_or(0) < done {
            done = 0;
        }
        let todo: Vec<_> = files.into_iter().filter(|f| seq_of(f) > done).collect();
        for f in todo {
            if budget == 0 {
                return Ok(n);
            }
            let seq = seq_of(&f);
            // 网盘客户端可能先到后面的文件、或者文件还在写 / 被占用：刚出现的就等下一轮，不把进度推过去——
            // 进度只记最大序号，推过去了缺的那个就永远读不到（自检 High）。超过 10 分钟还缺 / 还读不出才当真缺了跳过
            let young = young(&f);
            if seq > done + 1 && young {
                break;
            }
            budget -= 1;
            let batch = match read_file(&f) {
                Ok(b) => b,
                Err(_) if young => break,
                Err(err) => {
                    crate::elog!("[nuttle] 多设备同步：{} 读不出，跳过：{err}", f.display());
                    done = seq;
                    put(&locked(db), |c| {
                        c["read"][&id] = json!(seq);
                        let mut bad = c["bad"].as_array().cloned().unwrap_or_default();
                        bad.push(json!(f.to_string_lossy()));
                        let len = bad.len();
                        c["bad"] = json!(bad.into_iter().skip(len.saturating_sub(50)).collect::<Vec<_>>());
                    })?;
                    continue;
                }
            };
            let db = locked(db);
            let lo: i64 = db.query_row("SELECT COALESCE(MAX(rowid), 0) FROM entities", [], |r| r.get(0)).map_err(|e| e.to_string())?;
            n += store::ingest_batch(&db, &batch).map_err(|e| e.to_string())?;
            let hi: i64 = db.query_row("SELECT COALESCE(MAX(rowid), 0) FROM entities", [], |r| r.get(0)).map_err(|e| e.to_string())?;
            done = seq;
            put(&db, |c| {
                c["read"][&id] = json!(seq);
                if hi > lo {
                    let mut skip = c["skip"].as_array().cloned().unwrap_or_default();
                    skip.push(json!([lo, hi]));
                    let len = skip.len();
                    c["skip"] = json!(skip.into_iter().skip(len.saturating_sub(SKIP_KEEP)).collect::<Vec<_>>());
                }
            })?;
        }
    }
    Ok(n)
}

/// 推送用：这一行实体是不是同步进来的
pub fn synced_rows(db: &Connection) -> Vec<(i64, i64)> {
    config(db)["skip"].as_array().into_iter().flatten().filter_map(|r| Some((r[0].as_i64()?, r[1].as_i64()?))).collect()
}

/// 同步一次：先读入再写出；读写文件不拿库锁，入库、记进度时才拿。返回 {at, sent, received, error?}
pub fn run_once(db: &std::sync::Mutex<Connection>) -> Value {
    let (dir, me) = {
        let g = locked(db);
        (config(&g)["dir"].as_str().unwrap_or("").to_string(), device(&g))
    };
    let r = (|| -> Result<(usize, usize), String> {
        if dir.is_empty() || !Path::new(&dir).is_dir() {
            return Err(format!("未找到同步文件夹：{dir}"));
        }
        let root = Path::new(&dir).join("nuttle-sync");
        std::fs::create_dir_all(&root).map_err(|e| format!("同步文件夹无法写入：{e}"))?;
        let got = import(db, &root, &me)?;
        let sent = export(db, &root, &me)?;
        Ok((sent, got))
    })();
    let last = match r {
        Ok((s, g)) => json!({ "at": store::now(), "sent": s, "received": g }),
        Err(e) => json!({ "at": store::now(), "error": e }),
    };
    put(&locked(db), |c| c["last"] = last.clone()).ok();
    last
}

pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        let a = app.clone();
        let on = store::with_db(&app, |db| config(db)["on"] == true).await;
        if on {
            let r = tokio::task::spawn_blocking(move || run_once(&a.db)).await.unwrap_or(Value::Null);
            if r["error"].is_string() {
                crate::elog!("[nuttle] 多设备同步：{}", r["error"]);
            }
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(root: &Path, name: &str) -> std::sync::Arc<store::App> {
        let dir = root.join(name);
        std::fs::remove_dir_all(&dir).ok();
        std::sync::Arc::new(store::open(dir).unwrap())
    }

    /// 两台电脑经同一个文件夹：A 采到的到了 B、整理成同样的实体；B 不再把它写出去；B 那几行推送跳过；读过的不重读
    #[test]
    fn two_devices_share_captures_through_a_folder() {
        let root = std::env::temp_dir().join(format!("nuttle-sync-{}", std::process::id()));
        let _rm = store::TempDir(root.clone());
        std::fs::remove_dir_all(&root).ok();
        let shared = root.join("nas");
        std::fs::create_dir_all(&shared).unwrap();
        let (a, b) = (dev(&root, "a"), dev(&root, "b"));
        for x in [&a, &b] {
            save(&x.db(), &json!({ "dir": shared.to_string_lossy(), "on": true })).unwrap();
        }
        // A 采到一条小红书笔记（内置卡认得的接口）
        let body = json!({ "messages": [{ "id": "m1", "subject": "报价单", "from": "z@example.com", "account": "me@example.com", "text": "见附件", "date": 1 }] });
        store::ingest_batch(&a.db(), &[json!({ "url": "https://mail.local/nuttle/mail/messages", "source": "mail", "ts": store::now(), "body": body.to_string() })]).unwrap();
        let ra = run_once(&a.db);
        assert_eq!(ra["sent"], 1, "{ra}");
        let rb = run_once(&b.db);
        assert_eq!(rb["received"], 1, "{rb}");
        let ents = |x: &std::sync::Arc<store::App>| store::count(&x.db(), "SELECT COUNT(*) FROM entities", []).unwrap();
        assert_eq!(ents(&a), ents(&b), "整理结果一致");
        assert!(ents(&b) > 0);
        assert_eq!(rb["sent"], 0, "同步进来的不再写出去");
        let skip = synced_rows(&b.db());
        let max: i64 = b.db().query_row("SELECT MAX(rowid) FROM entities", [], |r| r.get(0)).unwrap();
        assert!(skip.iter().any(|(lo, hi)| *lo < max && max <= *hi), "B 那几行推送跳过：{skip:?}");
        assert_eq!(run_once(&b.db)["received"], 0, "读过的不重读");
        let v = view(&b.db());
        assert_eq!(v["others"].as_array().unwrap().len(), 1);
        assert!(save(&b.db(), &json!({ "dir": "/no/such/dir" })).is_err());
        let v = save(&b.db(), &json!({ "dir": " " })).unwrap();
        assert_eq!((v["dir"].as_str(), v["on"].as_bool(), config(&b.db())["sent"].as_i64()), (Some(""), Some(false), Some(0)), "传空清掉文件夹并关掉");
    }

    /// 旧不盖新：B 上同一封信是新版，A 写出的旧版同步进来不改 B 的标题；坏文件跳过不卡住；换文件夹进度从头算
    #[test]
    fn older_synced_copy_does_not_overwrite_and_bad_file_is_skipped() {
        let root = std::env::temp_dir().join(format!("nuttle-sync2-{}", std::process::id()));
        let _rm = store::TempDir(root.clone());
        std::fs::remove_dir_all(&root).ok();
        let shared = root.join("nas");
        std::fs::create_dir_all(&shared).unwrap();
        let (a, b) = (dev(&root, "a"), dev(&root, "b"));
        for x in [&a, &b] {
            save(&x.db(), &json!({ "dir": shared.to_string_lossy(), "on": true })).unwrap();
        }
        let rec = |subject: &str, ts: i64| json!({ "url": "https://mail.local/nuttle/mail/messages", "source": "mail", "ts": ts,
            "body": json!({ "messages": [{ "id": "m1", "subject": subject, "from": "z@example.com", "account": "me@example.com", "text": "见附件", "date": 1 }] }).to_string() });
        store::ingest_batch(&a.db(), &[rec("旧标题", store::now() - 86400)]).unwrap();
        store::ingest_batch(&b.db(), &[rec("新标题", store::now())]).unwrap();
        run_once(&a.db);
        // A 目录里再放一个坏文件（网盘同步了半截），排在好文件后面
        let a_dir = shared.join("nuttle-sync").join(device(&a.db()));
        std::fs::write(a_dir.join("000002.jsonl.gz"), b"not gzip").unwrap();
        let rb = run_once(&b.db);
        assert!(rb["error"].is_null(), "坏文件跳过、整轮不报错：{rb}");
        let title: String = b.db().query_row("SELECT json_extract(data, '$.title') FROM entities WHERE platform='mail' AND id='m1'", [], |r| r.get(0)).unwrap();
        assert_eq!(title, "新标题", "别的电脑上的旧版不盖掉本机的新版");
        assert_eq!(config(&b.db())["bad"].as_array().unwrap().len(), 1);
        // 换文件夹：进度清零，新文件夹里重新写出历史
        let other = root.join("nas2");
        std::fs::create_dir_all(&other).unwrap();
        save(&a.db(), &json!({ "dir": other.to_string_lossy() })).unwrap();
        assert_eq!(config(&a.db())["sent"], 0);
        assert_eq!(run_once(&a.db)["sent"], 1);
    }
}
