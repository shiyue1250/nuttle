//! 演示模式（21a 起公开）：入口是侧栏行业切换里的「看演示」，选行业直接进，不要演示码；
//! 演示码可选（商务给客户的，官网核对、可过期），以后多下发给这个客户准备的数据。行业包 JSON 见 `worker/demo-packs/`，首页卡片按示例数据现算（`industry::card`）。
//! - 进演示 = 带环境变量 NUTTLE_DEMO=<行业> 重启本程序，数据目录换成 <数据目录>/demo/run，真实库一行不读；
//!   不开代理、不接管系统代理、不收扩展的采集、不跑任何后台联网任务（推送、账号、统计、更新……）。
//! - 演示状态不写进设置：退出应用就结束，下次打开一定是正常模式。退出时删掉 demo/run；崩溃来不及删的，下次正常启动先清掉。
//! - 下载过的行业包和口令的哈希留在 demo/packs：没网时同一个口令（未过期）仍能进。
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, Shared};

pub fn default_endpoint() -> String { crate::service::url("/api/v1/demo") }
const ENV: &str = "NUTTLE_DEMO";
/// 重启时新进程要等旧进程放开端口（值是旧进程的 pid，只用来写日志）
const RELAUNCH: &str = "NUTTLE_RELAUNCH";

static REAL: OnceLock<PathBuf> = OnceLock::new();

/// 这次运行是不是演示（值是行业包 id）
pub fn pack() -> Option<&'static str> {
    static P: OnceLock<Option<String>> = OnceLock::new();
    P.get_or_init(|| std::env::var(ENV).ok().filter(|s| valid_id(s))).as_deref()
}

pub fn on() -> bool {
    pack().is_some()
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn packs_dir(real: &Path) -> PathBuf {
    real.join("demo").join("packs")
}

fn run_dir(real: &Path) -> PathBuf {
    real.join("demo").join("run")
}

/// 启动时定数据目录：演示 → 清空重建 demo/run 并用它；正常 → 清掉上次演示的残留，用真实目录
pub fn data_dir(real: PathBuf) -> std::io::Result<PathBuf> {
    let run = run_dir(&real);
    if run.exists() {
        std::fs::remove_dir_all(&run)?;
    }
    let _ = REAL.set(real.clone());
    if on() {
        std::fs::create_dir_all(&run)?;
        return Ok(run);
    }
    Ok(real)
}

/// 重启出来的新进程：等旧进程放开 8787 再往下走（最多 15 秒），否则会以为「已有实例」直接退出
pub fn wait_parent() {
    if std::env::var_os(RELAUNCH).is_none() {
        return;
    }
    let until = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < until && std::net::TcpStream::connect_timeout(&crate::ADDR, Duration::from_millis(200)).is_ok() {
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// 口令统一大写、去空格和连字符，输入「abcd-efgh」「ABCDEFGH」都算同一个
pub fn norm(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// 本机已有的行业包（按 order 排）
pub fn local_packs(real: &Path) -> Vec<Value> {
    let mut v: Vec<Value> = std::fs::read_dir(packs_dir(real))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json") && e.file_name() != "key.json")
        .filter_map(|e| read_json(&e.path()))
        .filter(|p| p["id"].as_str().is_some_and(valid_id))
        .collect();
    v.sort_by_key(|p| p["order"].as_i64().unwrap_or(99));
    v
}

/// 存下核对通过的行业包与口令哈希。服务端没有的旧包删掉（换过一批）
fn save(real: &Path, code: &str, expires: i64, packs: &[Value]) -> Result<(), String> {
    let d = packs_dir(real);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
        std::fs::remove_file(e.path()).ok();
    }
    for p in packs {
        let id = p["id"].as_str().filter(|s| valid_id(s)).ok_or("行业包缺 id")?;
        std::fs::write(d.join(format!("{id}.json")), p.to_string()).map_err(|e| e.to_string())?;
    }
    std::fs::write(d.join("key.json"), json!({ "hash": sha(code), "expires": expires }).to_string()).map_err(|e| e.to_string())
}

/// 取行业包，返回能进的行业包 id（第一个是默认进的）。code 为空 = 公开演示；
/// 填了演示码：官网明确说不对（4xx）就是不对；连不上时用本机上次核对通过的哈希和有效期——本机的包是用同一个码（公开 = 空码）下的才用
pub async fn unlock(code: &str, endpoint: &str) -> Result<Vec<String>, String> {
    let real = REAL.get().ok_or("数据目录尚未确定")?.clone();
    let code = norm(code);
    if !code.is_empty() && code.len() < 6 {
        return Err("演示码不对".into());
    }
    let ids = |v: &[Value]| v.iter().filter_map(|p| p["id"].as_str().map(String::from)).collect::<Vec<_>>();
    let c = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    match c.post(endpoint).json(&json!({ "code": code })).send().await {
        Ok(r) if r.status().is_success() => {
            let b: Value = r.json().await.map_err(|e| format!("官网返回内容无法读取：{e}"))?;
            let packs = b["packs"].as_array().cloned().unwrap_or_default();
            if packs.is_empty() {
                return Err("官网尚未提供行业包".into());
            }
            save(&real, &code, b["expires"].as_i64().unwrap_or(0), &packs)?;
            Ok(ids(&local_packs(&real)))
        }
        Ok(r) if r.status().is_client_error() => {
            let s = r.status();
            let b: Value = r.json().await.unwrap_or(Value::Null);
            Err(b["error"].as_str().map(String::from).unwrap_or_else(|| format!("演示码不对（{s}）")))
        }
        other => {
            let why = match other {
                Ok(r) => format!("官网返回 {}", r.status()),
                Err(e) => e.to_string(),
            };
            let key = read_json(&packs_dir(&real).join("key.json")).unwrap_or(Value::Null);
            let packs = local_packs(&real);
            let ok_key = key["hash"].as_str() == Some(&sha(&code)) && key["expires"].as_i64().is_some_and(|t| t > store::now());
            // 本机存的包是哪个码下的（公开 = 空码）就只给哪个码用：演示码下过客户专属数据和讲稿，断网时公开演示不能拿来用
            // （原来空码一律用本机缓存，同一台笔记本断网时别人点公开演示会看到上一个客户的数据）
            if ok_key && !packs.is_empty() {
                crate::slog!("[nuttle] 连不上官网（{why}），用本机已核对过的口令");
                Ok(ids(&packs))
            } else {
                Err(format!("无法连接官网，请稍后重试（{why}）"))
            }
        }
    }
}

/// 演示进程启动时：把行业包的示例内容写进空库；`splits`（拆好的对标：切镜头结果 + 零件，`work` 为真再「做同款」出作品档案）
/// 与 `pieces`（成品：正文 + 引用）走应用里同样的写入路径。`base` 是数据目录下的 shots/
pub fn seed(db: &Connection, base: &std::path::Path, pack: &Value) -> Result<usize, String> {
    let n = seed_entities(db, pack).map_err(|e| e.to_string())?;
    for sp in pack["splits"].as_array().into_iter().flatten() {
        let (Some(p), Some(k), Some(id)) = (sp["platform"].as_str(), sp["kind"].as_str(), sp["id"].as_str()) else { continue };
        crate::parts::save_scan(base, (p, k, id), &sp["scan"])?;
        let parts = sp["parts"].as_array().cloned().unwrap_or_default();
        crate::parts::save(db, (p, k, id), "shots", &parts, "demo").map_err(|e| e.to_string())?;
        if sp["work"].as_bool() == Some(true) {
            crate::works::from_bench(db, base, p, k, id)?;
        }
    }
    for pc in pack["pieces"].as_array().into_iter().flatten() {
        let id = crate::pieces::save(db, &json!({ "kind": pc["kind"], "title": pc["title"], "body": pc["body"] }), "human")?["id"].as_i64().unwrap_or(0);
        for q in pc["quotes"].as_array().into_iter().flatten() {
            crate::pieces::quote(db, id, q["ref"].as_str().unwrap_or(""), q["quote"].as_str().unwrap_or(""), q["label"].as_str().unwrap_or(""))?;
        }
    }
    Ok(n)
}

fn seed_entities(db: &Connection, pack: &Value) -> rusqlite::Result<usize> {
    let now = store::now();
    let mut n = 0;
    for e in pack["entities"].as_array().into_iter().flatten() {
        let (Some(platform), Some(kind), Some(id)) = (e["platform"].as_str(), e["kind"].as_str(), e["data"]["id"].as_str()) else { continue };
        let card = e["card"].as_str().unwrap_or("");
        let source = e["source"].as_str().unwrap_or(card);
        // days：几天前记下的（首页「记下」那排柱按它分布）
        let t = now - e["days"].as_i64().unwrap_or(0) * 86400 - (n as i64 % 17) * 1800;
        let mut data = e["data"].clone();
        if let Some(ago) = e["created_days"].as_i64() {
            data["create_time"] = json!(t - ago * 86400);
        }
        db.execute(
            "INSERT OR REPLACE INTO entities (platform, kind, id, source, data, card, card_version, first_seen, last_seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'demo', ?7, ?7)",
            params![platform, kind, id, source, data.to_string(), card, t],
        )?;
        n += 1;
    }
    Ok(n)
}

/// 当前演示的行业包（演示进程启动时读一次）
pub fn current() -> Option<&'static Value> {
    static C: OnceLock<Option<Value>> = OnceLock::new();
    C.get_or_init(|| {
        let real = REAL.get()?;
        local_packs(real).into_iter().find(|p| p["id"].as_str() == pack())
    })
    .as_ref()
}

/// 给页面：是不是演示、当前行业的界面配置、能切换的行业
pub fn status() -> Value {
    let Some(p) = current() else { return json!({ "on": false }) };
    let list: Vec<Value> = REAL.get().map(|r| local_packs(r)).unwrap_or_default().iter().map(|p| json!({ "id": p["id"], "name": p["name"] })).collect();
    // tour：行业导览；用演示码进的包每步多 talk（讲解模式，官网不给公开演示下发）；presenter：给客户准备的包写着谁来演示
    json!({ "on": true, "id": p["id"], "name": p["name"], "note": p["note"], "nav": p["nav"], "packs": list, "tour": p["tour"], "presenter": p["presenter"] })
}

/// 重启本程序：pack 为 Some 进演示（或换行业），None 回正常模式。新进程起来后旧进程按正常退出走（还原系统代理）
#[cfg(feature = "gui")]
pub fn relaunch(app: &tauri::AppHandle, pack: Option<&str>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.env(RELAUNCH, std::process::id().to_string());
    match pack {
        Some(p) => cmd.env(ENV, p),
        None => cmd.env_remove(ENV),
    };
    cmd.spawn().map_err(|e| format!("重启失败：{e}"))?;
    crate::quit_app(app);
    Ok(())
}

/// 演示进程退出：库还开着（Windows 上删不掉打开的文件），交给一个等 2 秒再删的外部命令
pub fn cleanup_on_quit() {
    let (Some(real), true) = (REAL.get(), on()) else { return };
    let run = run_dir(real);
    #[cfg(windows)]
    let r = {
        use std::os::windows::process::CommandExt;
        let p = run.display().to_string().replace('\'', "''");
        // 等主进程退出后再删，删不掉（WebView2 子进程还占着文件）每秒重试，最多 15 次（固定等 2 秒没删成）
        let pid = std::process::id();
        let cmd = format!(
            "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; for ($i = 0; $i -lt 15; $i++) {{ Remove-Item -LiteralPath '{p}' -Recurse -Force -ErrorAction SilentlyContinue; if (-not (Test-Path -LiteralPath '{p}')) {{ break }}; Start-Sleep 1 }}"
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &cmd])
            .creation_flags(0x0800_0000)
            .spawn()
    };
    #[cfg(not(windows))]
    let r = {
        use std::os::unix::process::CommandExt;
        std::process::Command::new("/bin/sh").args(["-c", "sleep 2; rm -rf \"$0\"", &run.display().to_string()]).process_group(0).spawn()
    };
    if let Err(e) = r {
        crate::elog!("[nuttle] 演示数据没删掉，下次启动再删：{e}");
    }
}

fn endpoint(app: &Shared) -> String {
    store::setting(&app.db(), "demo_endpoint", &default_endpoint())
}

/// 「看演示」弹窗里的行业清单：官网列（不带示例数据）；连不上用本机下载过的
pub async fn list(app: &Shared) -> Result<Value, String> {
    let ep = endpoint(app);
    let c = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let remote = match c.get(&ep).send().await {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().and_then(|b| b["packs"].as_array().cloned()),
        _ => None,
    };
    let packs = match remote {
        Some(p) if !p.is_empty() => p,
        _ => {
            let local: Vec<Value> = REAL.get().map(|r| local_packs(r)).unwrap_or_default();
            if local.is_empty() {
                return Err("无法连接官网，请稍后重试".into());
            }
            local
        }
    };
    let mut l: Vec<Value> = packs.iter().map(|p| json!({ "id": p["id"], "name": p["name"], "order": p["order"], "desc": p["desc"], "cards": p["cards"].as_array().map(|c| c.iter().map(|x| x["title"]["zh"].clone()).collect::<Vec<_>>()) })).collect();
    l.sort_by_key(|p| p["order"].as_i64().unwrap_or(99));
    Ok(json!({ "packs": l }))
}

/// 页面调：选行业（可带演示码）进演示，返回要进的行业。打开次数按行业记进使用统计
pub async fn open(app: &Shared, code: &str, want: Option<&str>) -> Result<String, String> {
    let ids = unlock(code, &endpoint(app)).await?;
    let id = want.filter(|w| ids.iter().any(|i| i == w)).map(String::from).or_else(|| ids.first().cloned()).ok_or("官网尚未提供行业包")?;
    crate::usage::hit(&format!("demo:{id}{}", if code.trim().is_empty() { "" } else { ":code" }));
    crate::usage::flush(&app.db()).ok();
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_normalised_and_ids_checked() {
        assert_eq!(norm(" abcd-efgh "), "ABCDEFGH");
        assert!(valid_id("ecommerce") && valid_id("cross-border"));
        assert!(!valid_id("../x") && !valid_id("") && !valid_id("Drama"));
    }

    #[test]
    fn seed_writes_entities_with_spread_days() {
        let dir = std::env::temp_dir().join(format!("nuttle-demo-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let pack = json!({ "entities": [
            { "platform": "douyin", "kind": "video", "card": "douyin/module-feed", "days": 3, "created_days": 1, "data": { "id": "d1", "title": "示例" } },
            { "platform": "douyin", "kind": "comment", "card": "douyin/comment", "data": { "id": "c1", "video_id": "d1", "content": "求链接" } },
            { "platform": "douyin", "kind": "video", "data": { "title": "没有 id 的跳过" } },
        ] });
        assert_eq!(seed(&app.db(), &app.data.join("shots"), &pack).unwrap(), 2);
        let (fs, ct): (i64, i64) = app
            .db()
            .query_row("SELECT first_seen, json_extract(data, '$.create_time') FROM entities WHERE id = 'd1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert!(store::now() - fs >= 3 * 86400 && fs - ct == 86400);
    }

    /// 仓库里的行业包（worker/demo-packs/）：每条示例都写得进库，首页卡片点开的条目都在
    #[test]
    #[cfg_attr(not(server_fixtures), ignore = "needs the server-side test fixtures, which are not in this repository")]
    fn bundled_packs_seed_and_cards_point_at_real_items() {
        let dir = std::env::temp_dir().join(format!("nuttle-demo-packs-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let packs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../worker/demo-packs");
        let mut n = 0;
        // c/ 是 customer-new 生成的客户专属包（不进 git），不在这里核对
        for f in std::fs::read_dir(&packs).unwrap().flatten().filter(|f| f.path().is_file()) {
            let p: Value = serde_json::from_slice(&std::fs::read(f.path()).unwrap()).unwrap();
            std::fs::remove_dir_all(&dir).ok();
            let app = store::open(dir.clone()).unwrap();
            let id = p["id"].as_str().unwrap();
            assert!(valid_id(id) && f.file_name().to_string_lossy() == format!("{id}.json"));
            assert_eq!(seed(&app.db(), &app.data.join("shots"), &p).unwrap(), p["entities"].as_array().unwrap().len(), "{id}");
            // 拆好的对标：分镜页、首页「最近拆过」读得到，做同款出了作品档案；成品带引用
            for sp in p["splits"].as_array().into_iter().flatten() {
                let (pf, k, sid) = (sp["platform"].as_str().unwrap(), sp["kind"].as_str().unwrap(), sp["id"].as_str().unwrap());
                let v = crate::parts::view(&app.db(), &app.data.join("shots"), pf, k, sid).unwrap();
                assert_eq!(v["shots"].as_array().unwrap().len(), sp["scan"]["shots"].as_array().unwrap().len(), "{id} {sid}");
                assert!(crate::parts::recent_shots(&app.db(), &app.data.join("shots"), 5).as_array().unwrap().iter().any(|r| r["id"] == sid && r["hook"] != ""));
            }
            let works: i64 = app.db().query_row("SELECT count(*) FROM pieces WHERE work IS NOT NULL", [], |r| r.get(0)).unwrap();
            assert_eq!(works as usize, p["splits"].as_array().map_or(0, |a| a.iter().filter(|x| x["work"] == true).count()), "{id}");
            for pc in p["pieces"].as_array().into_iter().flatten() {
                let refs: String = app.db().query_row("SELECT refs FROM pieces WHERE title = ?1", [pc["title"].as_str().unwrap()], |r| r.get(0)).unwrap();
                assert_eq!(serde_json::from_str::<Value>(&refs).unwrap().as_array().unwrap().len(), pc["quotes"].as_array().unwrap().len(), "{id}");
            }
            assert!(p.get("home").is_none(), "{id}：首页改用 cards（按示例数据现算）");
            for c in p["cards"].as_array().unwrap() {
                let (items, _) = crate::industry::card(&app.db(), c, None);
                assert!(items.len() >= 3, "{id} {}：只算出 {} 条", c["id"], items.len());
            }
            n += 1;
        }
        assert_eq!(n, 7);
    }

    #[test]
    fn offline_unlock_needs_same_code_and_unexpired_key() {
        let real = std::env::temp_dir().join(format!("nuttle-demo-key-{}", std::process::id()));
        let _rm = crate::store::TempDir(real.clone());
        std::fs::remove_dir_all(&real).ok();
        let _ = REAL.set(real.clone());
        let real = REAL.get().unwrap().clone();
        save(&real, "ABCDEFGH", store::now() + 3600, &[json!({ "id": "drama", "order": 1 })]).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // 连不上的地址：走本机核对
        let dead = "http://127.0.0.1:9/api/v1/demo";
        assert_eq!(rt.block_on(unlock("abcd-efgh", dead)).unwrap(), ["drama"]);
        assert!(rt.block_on(unlock("ABCDEFGX", dead)).is_err());
        save(&real, "ABCDEFGH", store::now() - 1, &[json!({ "id": "drama" })]).unwrap();
        assert!(rt.block_on(unlock("ABCDEFGH", dead)).is_err(), "过期了");
        // 本机的包是演示码下的（可能有客户专属数据和讲稿）：断网时公开演示不能用
        save(&real, "ABCDEFGH", store::now() + 3600, &[json!({ "id": "drama", "talk": "讲稿" })]).unwrap();
        assert!(rt.block_on(unlock("", dead)).is_err(), "公开演示不用演示码下的包");
        save(&real, "", store::now() + 3600, &[json!({ "id": "drama" })]).unwrap();
        assert_eq!(rt.block_on(unlock("", dead)).unwrap(), ["drama"], "公开下的包：连不上时照样能进");
    }
}
