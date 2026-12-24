//! 首页、数据浏览与搜索、导出、设置、更新与窗口。
use super::*;
use rusqlite::OptionalExtension;
use std::sync::atomic::AtomicUsize;

/// 使用统计：按路由模板计一次（如 `GET /api/work`），不带参数和 id；采集入口与 /api/usage 自己不计
pub(super) async fn usage_count(req: Request, next: Next) -> Response {
    if let Some(p) = req.extensions().get::<axum::extract::MatchedPath>().map(|p| p.as_str()) {
        if p.starts_with("/api/") && !p.starts_with("/api/usage") {
            crate::usage::hit(&format!("{} {p}", req.method()));
        }
    }
    next.run(req).await
}

pub(super) async fn api_usage() -> R {
    Ok(j(json!({ "enabled": crate::usage::enabled() })))
}

/// {enabled}：开关；{page}：界面切到某一页时记一次（页面名只收短的字母数字）
pub(super) async fn api_usage_set(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    if let Some(p) = body["page"].as_str() {
        if !p.is_empty() && p.len() <= 20 && p.bytes().all(|c| c.is_ascii_alphanumeric()) {
            crate::usage::hit(&format!("page:{p}"));
        }
        return Ok(j(json!({ "ok": true })));
    }
    // {fail}：界面发现的失败类别（某平台采集中断 stall_<平台包>），只收短的字母数字与 - _
    if let Some(f) = body["fail"].as_str() {
        if !f.is_empty() && f.len() <= 40 && f.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
            crate::usage::hit(&format!("fail:{f}"));
        }
        return Ok(j(json!({ "ok": true })));
    }
    // {funnel}：首日漏斗里只有界面知道的两步：确认平台、点出处
    if let Some(f) = body["funnel"].as_str() {
        if matches!(f, "ready" | "cite_open") {
            crate::usage::hit(&format!("f:{f}"));
        }
        return Ok(j(json!({ "ok": true })));
    }
    blocking(move || {
        crate::usage::set(&app.db(), body["enabled"].as_bool().unwrap_or(true)).map_err(ie)?;
        Ok(j(json!({ "ok": true, "enabled": crate::usage::enabled() })))
    })
    .await
}

pub(super) async fn health(State(app): State<Shared>) -> R {
    blocking(move || {
        let n = count(&*app.reader().map_err(ie)?, "SELECT COUNT(*) FROM raw", []).map_err(ie)?;
        Ok(j(json!({ "ok": true, "raw": n })))
    })
    .await
}

/// 原始数据的统计（按接口分组、总条数、总字节）：用自己的只读连接算，不占全局库锁；接口直接给上次的结果，有变化才在后台重算。
/// 整表数一遍 34 万条要 0.7~1 秒，原来每 5 秒一遍、哪个页面都在跑，开着不动也占 0.15 核——现在只数新进来的几条（见 compute_raw_stats）
pub(super) static RAW_STATS: Swr = Swr::new(1);
static RAW_CLEARS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 慢统计的缓存（由 RAW_STATS 抽出）。`ver` 是数据游标（见 `data_cursor`）：游标没变、也没超过 `max_age`
/// 就直接给上次的结果，不重算；变了或旧了——`stale` 时先给上次的、另起线程重算（同时只算一份，数据最多晚一轮，谁也不用等），
/// 否则就地重算。还没有结果的条件（key）总是就地算。按 key 最多存 `cap` 份，超了丢最早算的那份。
/// 同一个 key 正在算（后台或别的请求）时等它算完，游标对得上就直接用，不重算一遍
pub struct Swr(std::sync::Mutex<Vec<(i64, String, String, Arc<Value>)>>, std::sync::atomic::AtomicBool, usize, std::sync::Mutex<Vec<String>>, std::sync::Condvar); // [(算的时间, key, 游标, 结果)]、在后台算、份数、正在算的 key、算完了

impl Swr {
    pub const fn new(cap: usize) -> Self {
        Swr(std::sync::Mutex::new(Vec::new()), std::sync::atomic::AtomicBool::new(false), cap, std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new())
    }

    fn fresh(&self, key: &str, ver: &str, max_age: i64) -> Option<Arc<Value>> {
        let s = self.0.lock().unwrap_or_else(|p| p.into_inner());
        s.iter().find(|c| c.1 == key && c.2 == ver && now() - c.0 < max_age).map(|c| c.3.clone())
    }

    /// 上次算好的那份（不管新旧）：增量的统计接着它往下数
    fn last(&self, key: &str) -> Option<Arc<Value>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|c| c.1 == key).map(|c| c.3.clone())
    }

    fn compute(&self, key: &str, ver: &str, max_age: i64, f: impl FnOnce() -> Result<Value, String>) -> Result<Arc<Value>, String> {
        struct Done<'a>(&'a Swr, &'a str);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0 .3.lock().unwrap_or_else(|p| p.into_inner()).retain(|k| k != self.1);
                self.0 .4.notify_all();
            }
        }
        let mut busy = self.3.lock().unwrap_or_else(|p| p.into_inner());
        while busy.iter().any(|k| k == key) {
            busy = self.4.wait(busy).unwrap_or_else(|p| p.into_inner());
        }
        if let Some(v) = self.fresh(key, ver, max_age) {
            return Ok(v);
        }
        busy.push(key.to_string());
        drop(busy);
        let _done = Done(self, key);
        let v = Arc::new(f()?);
        self.put(key.to_string(), ver.to_string(), v.clone());
        Ok(v)
    }

    fn put(&self, key: String, ver: String, v: Arc<Value>) {
        let mut s = self.0.lock().unwrap_or_else(|p| p.into_inner());
        s.retain(|c| c.1 != key);
        s.push((now(), key, ver, v));
        if s.len() > self.2 {
            s.remove(0);
        }
    }

    pub fn get(&'static self, key: &str, ver: &str, max_age: i64, stale: bool, f: impl FnOnce() -> Result<Value, String> + Send + 'static) -> Result<Arc<Value>, String> {
        use std::sync::atomic::Ordering::SeqCst;
        let cached = self.0.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|c| c.1 == key).cloned(); // 单独一句：锁在这里就放开，下面算的时候不占着
        match cached {
            Some((t, _, v0, v)) if v0 == ver && now() - t < max_age => Ok(v),
            Some((.., v)) if stale => {
                if !self.1.swap(true, SeqCst) {
                    // 记的是算之前取的游标：算的过程中又进了数据，下次游标对不上会再算一遍，不会漏
                    let (key, ver) = (key.to_string(), ver.to_string());
                    std::thread::spawn(move || {
                        if let Err(e) = self.compute(&key, &ver, max_age, f) {
                            crate::elog!("[nuttle] 后台重算统计失败：{e}");
                        }
                        self.1.store(false, SeqCst);
                    });
                }
                Ok(v)
            }
            _ => self.compute(key, ver, max_age, f),
        }
    }
}

/// 原始记录只增不改：有 `prev`（上次那份）就只数编号更大的几条并进去，1 毫秒内；
/// 删过记录（触发器 raw_gone 记数）或满 10 分钟才整表重数一次
pub(super) fn compute_raw_stats(db_path: &Path, prev: Option<Arc<Value>>) -> rusqlite::Result<Value> {
    let db = store::open_reader(db_path)?;
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let gone = store::setting(&db, "raw_gone", "0");
    let prev = prev.filter(|p| p["gone"] == gone.as_str() && now() - n(&p["full_at"]) < 600);
    let mut eps: Vec<Obj> = prev.as_ref().and_then(|p| serde_json::from_value(p["eps"].clone()).ok()).unwrap_or_default();
    let had = |k: &str| prev.as_ref().map_or(0, |p| n(&p[k]));
    let (mut raw, mut until, mut bytes) = (had("raw"), had("raw_until"), had("bytes"));
    // 整表走只含这几列的索引；只数新的按编号取（NOT INDEXED：不写它会挑那条索引从头翻到尾）
    let scope = if prev.is_some() { format!("NOT INDEXED WHERE id > {until}") } else { String::new() };
    let fresh = rows(
        &db,
        &format!(
            "SELECT e.*, (SELECT id FROM raw r WHERE r.host=e.host AND r.path=e.path AND r.ts=e.last_ts ORDER BY id DESC LIMIT 1) AS latest_id \
             FROM (SELECT host, path, COUNT(*) AS hits, MAX(ts) AS last_ts, MAX(bytes) AS max_bytes, MAX(id) AS through, SUM(bytes) AS bytes \
             FROM raw {scope} GROUP BY host, path) e"
        ),
        [],
    )?;
    for mut e in fresh {
        raw += n(&e["hits"]);
        until = until.max(n(&e["through"]));
        bytes += e.remove("bytes").as_ref().map_or(0, n);
        let at = if prev.is_some() { eps.iter().position(|o| o["host"] == e["host"] && o["path"] == e["path"]) } else { None };
        let Some(i) = at else {
            eps.push(e);
            continue;
        };
        let o = &eps[i];
        e.insert("hits".into(), json!(n(&o["hits"]) + n(&e["hits"])));
        e.insert("max_bytes".into(), json!(n(&o["max_bytes"]).max(n(&e["max_bytes"]))));
        if n(&o["last_ts"]) > n(&e["last_ts"]) {
            // 补进来的旧记录（多设备同步按原来的时间入库）：最近一次还是原来那条
            e.insert("last_ts".into(), o["last_ts"].clone());
            e.insert("latest_id".into(), o["latest_id"].clone());
        }
        eps[i] = e;
    }
    eps.sort_by_key(|e| std::cmp::Reverse(n(&e["last_ts"])));
    Ok(json!({
        "eps": eps, "raw": raw, "raw_until": until, "bytes": bytes,
        "products": count(&db, "SELECT COUNT(*) FROM products", [])?,
        "entities": count(&db, "SELECT COUNT(*) FROM entities", [])?,
        "gone": gone,
        "full_at": prev.as_ref().map_or_else(now, |p| n(&p["full_at"])),
    }))
}

pub(super) fn raw_stats(app: &Shared, db: &rusqlite::Connection) -> Arc<Value> {
    let path = app.db_path.clone();
    let key = format!("{}:{}", path.display(), RAW_CLEARS.load(std::sync::atomic::Ordering::Acquire));
    // 有新记录、删过、内容或商品条数变了才重算（都是取一行，不到 0.1 毫秒）
    let ver: String = db
        .query_row(
            "SELECT COALESCE((SELECT v FROM settings WHERE k='raw_gone'), '0') || ':' || (SELECT COALESCE(MAX(id),0) FROM raw)
               || '/' || COALESCE((SELECT v FROM settings WHERE k='entities_gone'), '0') || ':' || (SELECT COALESCE(MAX(rowid),0) FROM entities) || '/' || (SELECT COUNT(*) FROM products)",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| now().to_string());
    let prev = RAW_STATS.last(&key);
    match RAW_STATS.get(&key, &ver, 600, true, move || compute_raw_stats(&path, prev).map_err(|e| e.to_string())) {
        Ok(v) => v,
        Err(e) => {
            crate::elog!("[nuttle] 统计原始数据失败：{e}");
            Arc::new(Value::Null)
        }
    }
}

/// SSE 事件流：订阅事件总线，把后台推来的事件（如 "wx"）作为 SSE event 发给前端。
/// lagged（前端太慢丢事件）就跳过——前端还有 3 秒轮询兜底，不会漏掉最终状态。
pub(super) async fn api_events() -> axum::response::sse::Sse<impl futures_util::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use futures_util::StreamExt;
    let stream = tokio_stream::wrappers::BroadcastStream::new(crate::events::subscribe()).filter_map(|r| async move {
        r.ok().map(|kind| Ok(Event::default().event(kind).data("1")))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

pub(super) async fn api_state(State(app): State<Shared>, Query(q): Q) -> R {
    // lite：不带接口清单和映射卡（一千多条、两百多 KB），界面每 3 秒一轮只要其余的小字段；这两样在用到的页面和每隔一阵才取
    let lite = q.contains_key("lite");
    // 3 秒一轮：放阻塞线程、用只读连接（原来在全局库锁里跑，点按钮的写请求要排在它后面）
    tokio::task::spawn_blocking(move || state(&app, lite)).await.map_err(ie)?
}

pub(super) fn state(app: &Shared, lite: bool) -> R {
    let db = app.reader().map_err(ie)?;
    let st = raw_stats(app, &db);
    let n_eps = st["eps"].as_array().map_or(0, Vec::len);
    // lite 不给接口清单和映射卡，也就不做：原来照样逐条处理完再丢掉，每 3 秒一轮、每轮两百多毫秒
    let mut eps: Vec<Obj> = if lite { vec![] } else { serde_json::from_value(st["eps"].clone()).unwrap_or_default() };
    let known = store::known_patterns(&db).map_err(ie)?;
    let muted = store::muted_keys(&db).map_err(ie)?;
    for e in &mut eps {
        let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (path, host) = (s("path"), s("host"));
        e.insert("mapped".into(), json!(known.iter().any(|k| path.contains(k))));
        e.insert("muted".into(), json!(muted.contains(&format!("{host}{path}"))));
    }
    let ago = |t: i64| if t > 0 { json!(now() - t) } else { Value::Null };
    // 扩展自报 + 实时采集，都是控制台用来回答「到底有没有数据进来」的
    let ext_scripts = match app.ext_scripts.load(Relaxed) {
        n if n >= 0 => json!(n),
        _ => Value::Null,
    };
    let ext_err = match app.ext_err.lock().unwrap_or_else(|p| p.into_inner()).clone() {
        e if e.is_empty() => Value::Null,
        e => json!(e),
    };
    let recent = rows(
        &db,
        // 按时间倒序走覆盖索引 idx_raw_tsc，不回表（bytes 排在正文后面，按 id 取要把这 12 条正文的溢出页都走一遍）
        "SELECT ts, host, path, bytes, source FROM raw ORDER BY ts DESC, id DESC LIMIT 12",
        [],
    )
    .map_err(ie)?;
    let mut out = json!({
        "paused": store::setting(&db, "paused", "0") == "1",
        // 拆镜头队列里视频已下好、等着拆的条数：界面有活才去领
        "shotq_ready": crate::shotq::ready(&db),
        // 多端同步配对中：验证码与等你允许的电脑，界面弹到最前面
        "carry_pair": crate::carry::pair_view(&db),
        // 正在记录的视频号直播：侧栏「正在记录直播」
        "live_rec": crate::live::status(),
        // 同时录画面：平台页「视频号直播」下的开关
        "live_video": crate::live::video_enabled(&db),
        "win_top": store::setting(&db, "win_top", "0") == "1",
        "ui_lang": store::setting(&db, "ui_lang", ""),
        // pack：属于哪个平台包（由市场管）；plugin_domains：已启用插件覆盖的域名（「发现」里不再列这些网站）
        "platforms": store::platform_list(&db).map_err(ie)?.into_iter().map(|mut p| {
            let pack = p.get("host").and_then(Value::as_str).and_then(crate::registry::pack_of_host);
            p.insert("pack".into(), json!(pack));
            p
        }).collect::<Vec<_>>(),
        "plugin_domains": crate::plugins::loaded().iter().filter(|p| p.enabled).flat_map(|p| p.domains.clone()).collect::<Vec<_>>(),
        "endpoints": eps,
        // Which optional parts this build includes; the console hides the entries of the ones left out
        "features": { "team": cfg!(feature = "team"), "enterprise": cfg!(feature = "enterprise"), "phone": cfg!(feature = "phone") },
        "stats": {
            "raw": st["raw"].as_i64().unwrap_or(0),
            "raw_until": st["raw_until"].as_i64().unwrap_or(0),
            "products": st["products"].as_i64().unwrap_or(0),
            "entities": st["entities"].as_i64().unwrap_or(0),
            "bytes": st["bytes"].as_i64().unwrap_or(0),
        },
        "extractors": known,
        "mappings": if lite { Value::Null } else { json!(store::mapping_list(&db).map_err(ie)?) },
        "port": crate::PORT,
        "ext": {
            "config_ago": ago(app.last_config.load(Relaxed)),
            "ingest_ago": ago(app.last_ingest.load(Relaxed)),
            // 扩展自报：注入的平台数和注册错误，用来区分「插件在线」和「真的在采」
            "scripts": ext_scripts,
            "err": ext_err,
            // 插件版本 vs 本应用内置的版本：不一致时控制台提示去更新
            "version": app.ext_ver.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            "latest": ext_latest(),
        },
        // 实时采集：最近 12 条原始记录，控制台用它证明数据真的在进来
        "recent": recent,
        // 浏览器里开着的网站（插件自报），控制台据此列「发现的网站」
        "tabs": app.tabs.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        // 接口用途：市场标注 + 用户备注，控制台接口弹框里显示（用户备注优先）
        "iface_labels": rows(&db, "SELECT pack, match, label, hosts FROM iface_labels", []).map_err(ie)?,
        "iface_notes": rows(&db, "SELECT host, path, note FROM iface_notes", []).map_err(ie)?,
        // 引导：上手清单 / 页面导览 / 新功能提示的已读进度，存库里，重装应用不会重复弹
        "guide": serde_json::from_str::<Value>(&store::setting(&db, "guide", "{}")).unwrap_or_else(|_| json!({})),
        // 上手清单之后的「用起来」：设了模型（Pi 默认模型或企业模型）/ 有 AI 经 MCP 读过 / 配对过手机
        "use": {
            "llm": crate::llm::config(&db).is_ok(),
            "mcp": db.query_row("SELECT EXISTS(SELECT 1 FROM mcp_calls)", [], |r| r.get::<_, bool>(0)).unwrap_or(false),
            "phone": db.query_row("SELECT EXISTS(SELECT 1 FROM phone_pairs)", [], |r| r.get::<_, bool>(0)).unwrap_or(false),
            // 上手清单第 4 步「向 Bot 提问并查看出处」：问过一次就算
            "bot_asked": db.query_row("SELECT EXISTS(SELECT 1 FROM bot_chat WHERE role = 'user')", [], |r| r.get::<_, bool>(0)).unwrap_or(false),
        },
        "demo": crate::demo::on(),
        "proxy": app.proxy.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        // 系统代理没在采集时，扩展是唯一通道：浏览器开着才需要它的心跳（null = 系统代理在采集，扩展断开不影响）
        "browser_running": (app.proxy.lock().unwrap_or_else(|p| p.into_inner())["system_on"] != true).then(|| crate::win::any_running(&["chrome.exe", "msedge.exe", "Google Chrome", "Microsoft Edge"])),
        // 下载管理：进行中的条数给导航角标，下载目录给设置页
        "open": OPEN.lock().unwrap().take(),
        "downloads_active": count(&db, "SELECT COUNT(*) FROM downloads WHERE state IN ('queued','downloading','processing')", []).map_err(ie)?,
        "download_dir": store::setting(&db, "download_dir", ""),
        "download_dir_effective": crate::downloads::dir(&app.data, &db).to_string_lossy(),
        // 加载工具（设置→开发者）：配了外部工具就走它取钥，留空走内置
        // 微信看门狗：后台一检测到微信库写入就 bump 这个时刻；前端 poll 看它变了就重读当前打开的会话 / 会话列表（近实时）
        "wx_last_change": store::setting(&db, "wechat_local_last_change", "0"),
        "resources": count(&db, "SELECT COUNT(*) FROM resources", []).map_err(ie)?,
        // 首页「Agent 刚才读了什么」
        "mcp_calls": rows(&db, "SELECT ts, tool, args, n, bytes, ms, ok, err FROM mcp_calls ORDER BY id DESC LIMIT 12", []).map_err(ie)?,
    });
    if lite {
        out["endpoints"] = json!(null);
        out["endpoints_n"] = json!(n_eps);
    }
    Ok(j(out))
}

pub(super) async fn api_settings(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        // 下载目录：空 = 数据目录下的 media/；否则必须是能建出来的绝对路径。
        // 建目录在拿库锁之前：目录在掉线的网络盘上会卡几十秒
        if let Some(d) = body["download_dir"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
            let p = Path::new(d);
            if !p.is_absolute() {
                return Err(err(StatusCode::BAD_REQUEST, "下载目录要写完整路径，例如 E:\\视频提取"));
            }
            std::fs::create_dir_all(p).map_err(|e| err(StatusCode::BAD_REQUEST, format!("无法创建该目录：{e}")))?;
        }
        let db = app.db();
        if let Some(d) = body["download_dir"].as_str() {
            store::set_setting(&db, "download_dir", d.trim()).map_err(ie)?;
        }
        for k in ["paused", "guide", "ui_lang"] {
            let v = match &body[k] {
                Value::Null => continue,
                Value::Bool(true) => "1".to_string(),
                Value::Bool(false) => "0".to_string(),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            store::set_setting(&db, k, &v).map_err(ie)?;
        }
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 平台需求信号：同意状态 + 要发的内容原样预览
pub(super) async fn api_signal(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::signal::state(&app)))).await
}

pub(super) async fn api_signal_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let Some(yes) = b["consent"].as_bool() else { return Err(err(StatusCode::BAD_REQUEST, "consent 只能是 true / false")) };
        crate::signal::set_consent(&app.db(), yes).map_err(ie)?;
        Ok(j(crate::signal::state(&app)))
    })
    .await
}

/// 停下来、需要人知道的自动任务，全部在这一张表里：顶栏「N 待重连」、首页待办、来源卡片「连接异常」都读它。
/// 加新的自动任务：结果存进设置时过一遍 store::keep_since，再在这里列一行
fn stopped(db: &rusqlite::Connection) -> Vec<Value> {
    let mut v: Vec<Value> = crate::mail::down(db).into_iter().chain(crate::carry::down(db)).chain(crate::relay::down(db)).chain(crate::share_links::down(db)).chain(crate::push::down(db)).chain(crate::connector::down(db)).chain(crate::mcp_client::down(db)).collect();
    let last = |k: &str, f: &str| serde_json::from_str::<Value>(&store::setting(db, k, "{}")).unwrap_or_default()[f].clone();
    if store::setting(db, "feishu_enabled", "0") == "1" {
        v.extend(store::stuck("feishu", &last("feishu", "last_sync")));
    }
    if crate::files::enabled(db) {
        v.extend(store::stuck("files", &last("files", "last_scan")));
    }
    v.extend(crate::backup::down(db));
    v.extend(crate::wx_finder::down());
    v
}

pub(super) async fn api_home(State(app): State<Shared>) -> R {
    // 整表聚合要一秒上下：放到阻塞线程跑。系统代理也在异步线程上，被占住时全机网页跟着卡（实测）
    tokio::task::spawn_blocking(move || home(&app)).await.map_err(ie)?
}

pub(super) static HOME_LISTS: Swr = Swr::new(1);

pub(super) fn home(app: &Shared) -> R {
    let day = store::today_start();
    let db = app.reader().map_err(ie)?; // 只读：整表聚合不占全局库锁（曾在锁里跑 4.7 秒）
    // 各平台条数、最近几条、近 14 天每天新囤只跟实体 / 资源 / 商品有关：按数据游标缓存，没进新数据直接给，进了先给上次的、后台重算（最多晚一轮轮询）
    let ver = data_cursor(&db);
    let a = app.clone();
    let lists = HOME_LISTS.get(&format!("{}:{day}", app.db_path.display()), &ver, 300, true, move || a.reader().and_then(|db| home_lists(&db, day)).map_err(|e| e.to_string())).map_err(ie)?;
    let downloads = crate::downloads::latest(&db, "", 4).map_err(ie)?;
    let insight = crate::insights::home(&db).map_err(ie)?;
    // 首页「要你处理」：下载失败的任务，每条一个「重试」
    let failed = crate::downloads::latest(&db, "failed", 5).map_err(ie)?;
    // 首页链路带（取代近 24 小时活动条）：近 14 天每天新囤（按平台，d = 0 是 13 天前、13 是今天）与 Agent 每天的调用 / 读出条数
    let d0 = day - 13 * 86400;
    let mut agent_daily = vec![[0i64; 2]; 14];
    for r in rows(&db, "SELECT (ts - ?1) / 86400 AS d, COUNT(*) AS calls, COALESCE(SUM(n), 0) AS n FROM mcp_calls WHERE ts >= ?1 GROUP BY d", [d0]).map_err(ie)? {
        let g = |k: &str| r.get(k).and_then(Value::as_i64).unwrap_or(0);
        if let Some(slot) = agent_daily.get_mut(g("d") as usize) {
            *slot = [g("calls"), g("n")];
        }
    }
    // ponytail: mcp_calls 只留最近 500 次，调用很密时 14 天里早的几天会被截掉；要全量再另记按天的计数
    let agent = json!({ "daily": agent_daily,
        "last": count(&db, "SELECT COALESCE(MAX(ts), 0) FROM mcp_calls", []).map_err(ie)? });
    Ok(j(json!({ "groups": lists["groups"], "recent_entities": lists["recent_entities"], "downloads": downloads, "insight": insight, "failed": failed,
        "flow": { "day0": d0, "seen": lists["seen"], "agent": agent },
        // AI 的申请：放在「要你处理」最前
        "approvals": crate::platforms::pending(&db),
        // 项目会话等你答的：AI 停着等，排「待决定」最前
        "agent_asks": crate::agent::pending(&db),
        // AI 提的决定（一次回答释放多个事项）：未答的 + 暂缓到点的
        "decisions": crate::decisions::pending(&db),
        // 反馈有了新回复
        "feedback_unread": crate::feedback::unread(&db),
        // 首页「出口」（方案第五节首页结构）：每个推送地址已推 / 失败 / 排队数
        "push": crate::push::for_agent(&db)["targets"],
        // 在做：参与的会话数、还在做的件数（侧栏「在做」据此出现）、等我做的；AI 认为状态变了
        "work": crate::work::home(&db),
        // 要你拍板的知识方案：矛盾、想取代你确认过的
        "kb_conflicts": crate::kb::conflicts(&db), "things_pending": crate::things::pending(&db, 100), "account": crate::account::status(&db),
        // 团队：邀请我加入的，「待处理」按团队名分组；第二期派给我的、等我验收的、要我知悉的
        "team_invites": crate::team::invites(&db), "team_todo": crate::team::todo(&db),
        // 微信本机读取读不了：立刻进「待处理」
        "wechat_local": crate::wechat_local::home_alert(&db),
        // 停下来的自动任务
        "down": stopped(&db),
        // 网络兜底还原过系统代理：首页「待处理」说明采集暂停了、网络没受影响
        "proxy_guard": crate::netguard::home_alert(&app),
        // 系统代理被别的软件改走：已自动接回，或额度用满要手动接
        "proxy_taken": crate::netguard::taken_alert(&app),
        // 浏览器绕开了采集：说哪个浏览器、怎么恢复
        "proxy_bypass": crate::netguard::bypass_alert(&app) })))
}

/// 首页里只跟实体 / 资源 / 商品有关的几块（从 home 拆出，按数据游标缓存；去掉封面墙用的最近资源）
pub(super) fn home_lists(db: &rusqlite::Connection, day: i64) -> rusqlite::Result<Value> {
    // 计数：实体按平台 + 类型，商品（带货助手）归微信，插件资源按插件 + 类型
    let mut groups = rows(db, "SELECT platform AS key, 'entity' AS src, kind, COUNT(*) AS n FROM entities GROUP BY platform, kind", [])?;
    // 「刚囤到」只列主体（帖子、笔记、一段聊天），评论和聊天里的单条消息不逐条上首页——转发 100 条就会刷屏。
    // 每个平台 × 类型各取最近 4 条，逐组在索引 idx_ent_time 上取（合计 15 毫秒；原来对整张索引开窗排序要 300 毫秒）
    let mut recent_ent: Vec<Obj> = vec![];
    for g in groups.iter().filter(|g| !matches!(g["kind"].as_str(), Some("comment" | "message" | "live_comment" | "live_speech" | "live_member"))) {
        recent_ent.extend(rows(
            db,
            "SELECT id, platform AS key, kind, COALESCE(json_extract(data,'$.title'), json_extract(data,'$.content'), json_extract(data,'$.name')) AS title,
                    json_extract(data,'$.cover') AS cover, last_seen AS ts,
                    COALESCE(json_extract(data,'$.message_count'), json_extract(data,'$.image_count')) AS n
             FROM entities WHERE rowid IN (SELECT rowid FROM entities WHERE platform = ?1 AND kind = ?2 ORDER BY last_seen DESC LIMIT 4)",
            [g["key"].as_str().unwrap_or(""), g["kind"].as_str().unwrap_or("")],
        )?);
    }
    recent_ent.sort_by_key(|r| std::cmp::Reverse(r["ts"].as_i64().unwrap_or(0)));
    groups.extend(rows(db, "SELECT 'weixin' AS key, 'entity' AS src, 'product' AS kind, COUNT(*) AS n FROM products HAVING COUNT(*) > 0", [])?);
    // 资源只数视频 / 图片 / 音频：插件还会产出图集、正文这类辅助资源（如小红书），它们不是用户眼里的一类内容
    groups.extend(rows(db, "SELECT plugin AS key, 'resource' AS src, kind, COUNT(*) AS n FROM resources WHERE kind IN ('media.video','media.image','media.audio') GROUP BY plugin, kind", [])?);
    // 近 14 天每天新囤：和侧栏「我的数据」同一口径——主体内容，不含评论和聊天里的单条消息；商品算微信。
    // 原来连评论、消息一起数（14 天 11,718 条，比侧栏全部 7,107 条还多，看着像算错）
    let seen = rows(
        db,
        "SELECT platform AS key, (first_seen - ?1) / 86400 AS d, COUNT(*) AS n FROM entities WHERE first_seen >= ?1 AND kind NOT IN ('comment', 'message', 'live_comment', 'live_speech', 'live_member') GROUP BY platform, d
         UNION ALL SELECT 'weixin', (first_seen - ?1) / 86400, COUNT(*) FROM products WHERE first_seen >= ?1 GROUP BY 2",
        [day - 13 * 86400],
    )?;
    Ok(json!({ "groups": groups, "recent_entities": recent_ent, "seen": seen }))
}

/// 「刚记下」通知（只给平台和标题，不再计数）：after 之后第一次进库的内容（按 rowid；重看已记过的不算）里最新的一条。
/// 不带 after 只回当前游标——界面第一次调用拿个起点，之后每次轮询带上
pub(super) async fn api_new(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let cursor = count(&db, "SELECT COALESCE(MAX(rowid), 0) FROM entities", []).map_err(ie)?;
        let Some(after) = q.get("after").and_then(|a| a.parse::<i64>().ok()).filter(|a| *a < cursor) else {
            return Ok(j(json!({ "cursor": cursor, "latest": null })));
        };
        // 最新一条：优先内容本身（笔记、帖子、文章），只有评论 / 消息时取最新的那条；直播评论、口播不弹（开始记录时已有系统通知）
        let latest = rows(&db, "SELECT platform, kind, id, data FROM entities WHERE rowid > ?1 AND kind NOT IN ('live_comment','live_speech','live_member') ORDER BY kind IN ('comment','message'), rowid DESC LIMIT 1", [after]).map_err(ie)?;
        let latest = latest.into_iter().next().map(|r| {
            let d: Value = r.get("data").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
            json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"], "title": crate::insights::cut(&crate::insights::s(&d, &["title", "content", "desc", "account"]), 80) })
        });
        Ok(j(json!({ "cursor": cursor, "latest": latest })))
    })
    .await
}

/// 右上角「最近记下」面板（每个平台 × 类型各 8 条，界面按应用叠成一摞）：通知收起后还能翻到最近记下了什么，新的在前。
/// 评论不单列（翻一次评论区就是几百条；直播评论、口播同理，只列那场直播）；聊天消息按会话合成一行：最晚的一句 + seen 之后进来的条数。
/// seen 是界面上次打开面板时的游标（同 /api/new 的 cursor），之后进来的标 new
pub(super) async fn api_new_recent(State(app): State<Shared>, Query(q): Q) -> R {
    tokio::task::spawn_blocking(move || new_recent(&app, &q)).await.map_err(ie)?
}

pub(super) fn new_recent(app: &Shared, q: &HashMap<String, String>) -> R {
    let seen: i64 = q.get("seen").and_then(|s| s.parse().ok()).unwrap_or(i64::MAX);
    let db = app.reader().map_err(ie)?;
    let cursor = count(&db, "SELECT COALESCE(MAX(rowid), 0) FROM entities", []).map_err(ie)?;
    // 面板每次打开都来取：按数据游标缓存（含最近一次看到），没有新记下、也没有重新看到的直接给
    let a = app.clone();
    let items = RECENT_ITEMS
        .get(&seen.to_string(), &data_cursor(&db), 60, false, move || a.reader().and_then(|db| recent_items(&db, seen)).map_err(|e| e.to_string()))
        .map_err(ie)?;
    Ok(j(json!({ "cursor": cursor, "items": *items })))
}

pub(super) static RECENT_ITEMS: Swr = Swr::new(2);

/// 「最近记下」面板的行（从 new_recent 拆出）
pub(super) fn recent_items(db: &rusqlite::Connection, seen: i64) -> rusqlite::Result<Value> {
    let data = |r: &Obj| r.get("data").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or(Value::Null);
    let rid = |r: &Obj| r.get("rid").and_then(Value::as_i64).unwrap_or(0);
    // 每个平台 × 类型各取最近看到的 8 条（界面按应用叠成一摞，展开看一摞里的；刷了一晚视频号也挤不掉别的平台）。
    // 按最近一次看到排，和数据页一致（以前存过、这次又刷到的笔记数据页排在最上面，这里却没有）；第一次进库的标「新」。
    // 窗口只排序号和时间，选中的几十条再回表取 data（连 data 一起开窗要把整表正文读一遍，真实库 727 ms → 49 ms）
    let mut out: Vec<(i64, Value)> = rows(db, "SELECT rowid AS rid, platform, kind, id, last_seen, data FROM entities WHERE rowid IN (SELECT rid FROM (SELECT rowid AS rid, \
         ROW_NUMBER() OVER (PARTITION BY platform, kind ORDER BY last_seen DESC, rowid DESC) AS rn FROM entities WHERE kind NOT IN ('comment','message','chat','live_comment','live_speech','live_member')) WHERE rn <= 8)", [])?
        .iter()
        .map(|r| {
            let d = data(r);
            (r["last_seen"].as_i64().unwrap_or(0), json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"], "time": r["last_seen"], "new": rid(r) > seen,
                "title": crate::insights::cut(&crate::insights::s(&d, &["title", "content", "desc", "account"]), 80),
                "sub": crate::insights::s(&d, &["author", "nickname", "account"]) }))
        })
        .collect();
    // ponytail: 只看最近进库的 3000 条消息；一个会话一次进来更多时，「N 条新」在这里封顶
    // 平台、会话、最大 rowid、新进来的条数、最晚的一句、它的发送时间（记下来比，不再每条把最晚那句重新解析一遍）
    let mut chats: Vec<(String, String, i64, i64, Obj, i64)> = vec![];
    for r in rows(db, "SELECT rowid AS rid, platform, id, first_seen, data FROM entities WHERE kind='message' ORDER BY rowid DESC LIMIT 3000", [])? {
        let d = data(&r);
        let (plat, chat) = (r["platform"].as_str().unwrap_or("").to_string(), crate::insights::s(&d, &["chat_id", "chat"]));
        let t = d["create_time"].as_i64().unwrap_or(0);
        let full = chats.len() >= 10;
        match chats.iter_mut().find(|c| c.0 == plat && c.1 == chat) {
            Some(c) => {
                c.3 += (rid(&r) > seen) as i64;
                if t > c.5 {
                    (c.4, c.5) = (r, t);
                }
            }
            None if !full => chats.push((plat, chat, rid(&r), (rid(&r) > seen) as i64, r, t)),
            None => {}
        }
    }
    for (plat, chat, top, fresh, r, _) in chats {
        let d = data(&r);
        let name = rows(db, "SELECT json_extract(data,'$.title') AS t FROM entities WHERE platform=?1 AND kind='chat' AND id=?2", params![plat, chat])?
            .first()
            .and_then(|c| c["t"].as_str().map(String::from))
            .unwrap_or_default();
        let nick = crate::insights::s(&d, &["nickname"]);
        out.push((r["first_seen"].as_i64().unwrap_or(top), json!({ "platform": plat, "kind": "message", "id": r["id"], "chat": chat, "time": r["first_seen"], "new": fresh > 0, "fresh": fresh,
            "title": crate::insights::cut(&crate::insights::s(&d, &["content", "text"]), 80), "msg_time": d["create_time"], "chat_name": name, "nick": nick,
            "sub": if name.is_empty() { nick.clone() } else { format!("{name} · {nick}") } })));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(json!(out.into_iter().map(|(_, v)| v).collect::<Vec<_>>()))
}

/// 打开文件（默认程序）或在文件管理器里选中它
pub(crate) fn open_path(p: &Path, select: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer");
        if select {
            c.raw_arg(format!("/select,\"{}\"", p.display()));
        } else {
            c.arg(p);
        }
        c.spawn().map(|_| ())
    }
    #[cfg(not(windows))]
    {
        let target = if select { p.parent().unwrap_or(p) } else { p };
        std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(target).spawn().map(|_| ())
    }
}

// ---------------------------------------------------------------------------
// 收藏（控制台侧，只有人点；标签只留收藏）
// ---------------------------------------------------------------------------

/// 一批条目的数字字段 + 是否收藏：扩展在平台页面上给帖子挂标记用（X 页面的「破圈」「选题」）。只给数字和是 / 否，不给正文
pub(super) async fn api_entity_lookup(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| body[k].as_str().unwrap_or("").to_string();
        let ids: Vec<&str> = body["ids"].as_array().map(|a| a.iter().filter_map(Value::as_str).take(100).collect()).unwrap_or_default();
        let got = rows(
            &*app.reader().map_err(ie)?,
            "SELECT e.id, e.data, e.last_seen AS seen, EXISTS(SELECT 1 FROM entity_tags t WHERE t.platform=e.platform AND t.kind=e.kind AND t.id=e.id AND t.tag='收藏') AS fav \
             FROM entities e WHERE e.platform=?1 AND e.kind=?2 AND e.id IN (SELECT value FROM json_each(?3))",
            params![s("platform"), s("kind"), json!(ids).to_string()],
        )
        .map_err(ie)?;
        let mut out = Obj::new();
        for r in got {
            let mut v: Obj = r["data"].as_str().and_then(|d| serde_json::from_str::<Obj>(d).ok()).unwrap_or_default();
            v.retain(|k, x| x.is_number() || x.is_boolean() || k == "quote_of");   // quote_of：引用了哪一条，扩展据此给引用卡片也标上
            v.insert("fav".into(), json!(r["fav"] == 1));
            v.insert("seen".into(), r["seen"].clone());   // 这些数字是什么时候采到的
            out.insert(r["id"].as_str().unwrap_or("").to_string(), Value::Object(v));
        }
        Ok(j(json!({ "items": out })))
    })
    .await
}

pub(super) async fn api_entity_tag(method: Method, State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| body[k].as_str().unwrap_or("").trim().to_string();
        let (platform, kind, id, tag) = (s("platform"), s("kind"), s("id"), s("tag"));
        let db = app.db();
        if method == Method::DELETE {
            store::untag_entity(&db, &platform, &kind, &id, &tag).map_err(ie)?;
        } else {
            store::tag_entity(&db, &platform, &kind, &id, &tag, &s("note")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        }
        Ok(j(json!({ "ok": true, "tags": store::entity_tags(&db, &platform, &kind, &id).map_err(ie)? })))
    })
    .await
}

/// 把命中某接口的映射导出成映射卡 + 脱敏样本。传 pattern 精确指定，或传 path 让服务端找命中它的映射。
pub(super) async fn api_mapping_export(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let pattern = match body["pattern"].as_str().filter(|s| !s.is_empty()) {
            Some(p) => p.to_string(),
            None => {
                let path = body["path"].as_str().unwrap_or("");
                store::mapping_list(&app.db())
                    .map_err(ie)?
                    .into_iter()
                    .filter_map(|m| m.get("pattern").and_then(Value::as_str).map(str::to_string))
                    .find(|p| !p.is_empty() && path.contains(p.as_str()))
                    .ok_or_else(|| err(StatusCode::NOT_FOUND, "该接口没有对应的映射"))?
            }
        };
        crate::registry::export_mapping(&app, &pattern, body["platform"].as_str(), body["entity"].as_str())
            .map(j)
            .map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

/// 带 q 时只取正文含该关键词的记录 —— 内容搜索命中后「查看」直接打开命中的那条
pub(super) async fn api_raw(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let index: i64 = q.get("index").and_then(|s| s.parse().ok()).unwrap_or(0);
        let kw = q.get("q").map(|s| s.trim()).unwrap_or("");
        let path = q.get("path").map(String::as_str).unwrap_or("");
        // 带 host 就是界面接口列表里那一个接口：精确匹配，走 (host, path, ts) 索引（原来 path LIKE '%…%' 用不上索引，
        // 冷门接口翻一页要把原始记录全扫一遍）；不带 host（Agent / 旧调用）照旧按路径片段
        let (mut cond, mut args) = match q.get("host").filter(|h| !h.is_empty()) {
            Some(h) => ("host = ?1 AND path = ?2".to_string(), vec![Sql::Text(h.clone()), Sql::Text(path.to_string())]),
            None => ("path LIKE ?1 ESCAPE '\\'".to_string(), vec![Sql::Text(like(path))]),
        };
        if !kw.is_empty() {
            cond += &format!(" AND body LIKE ?{} ESCAPE '\\'", args.len() + 1);
            args.push(Sql::Text(like(kw)));
        }
        let db = app.reader().map_err(ie)?;
        let r = rows(
            &db,
            &format!("SELECT url, ts, body FROM raw WHERE {cond} ORDER BY ts DESC LIMIT 1 OFFSET {index}"),
            params_from_iter(args.clone()),
        )
        .map_err(ie)?;
        // 翻页时界面把第一页拿到的总数带回来，不再重数（带关键词时要把这个接口的正文全读一遍）
        let total = match q.get("total").and_then(|t| t.parse::<i64>().ok()) {
            Some(t) if index > 0 => t,
            _ => count(&db, &format!("SELECT COUNT(*) FROM raw WHERE {cond}"), params_from_iter(args)).map_err(ie)?,
        };
        let Some(r) = r.into_iter().next() else {
            return Err(err(StatusCode::NOT_FOUND, "no record"));
        };
        Ok(j(json!({ "url": r["url"], "ts": r["ts"], "total": total, "body": r["body"] })))
    })
    .await
}

/// 接口页搜响应内容：从最新的往回搜，每次最多搜 0.2 秒就交这一段，界面带着 next 接着要。
/// 换了关键词界面不再往下要，不用中止：原来靠连接的中止把手，连接还回池里以后会中止到别人正在跑的查询
pub(super) async fn api_search(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let kw = q.get("q").map(|s| s.trim()).unwrap_or("");
        if kw.is_empty() {
            return Ok(j(json!({ "items": [], "next": null })));
        }
        let before = q.get("before").and_then(|v| v.parse().ok());
        let (items, next) = store::search_raw(&*app.reader().map_err(ie)?, kw, before, std::time::Duration::from_millis(200)).map_err(ie)?;
        Ok(j(json!({ "items": items, "next": next })))
    })
    .await
}

/// 清哪些：确认时看到的那些（编号不大于 through），之后新进来的不动——备份时还在采集，一有新记录就清不成
fn clear_scope<'a>(target: &'a Option<(&'a str, &'a str)>, through: &'a i64) -> (&'static str, Vec<&'a dyn rusqlite::ToSql>) {
    match target {
        Some((host, path)) => ("id<=? AND host=? AND path=?", vec![through, host, path]),
        None => ("id<=?", vec![through]),
    }
}

// The endpoints page confirms the exact scope it displayed. Recheck that
// snapshot inside a write transaction after the backup has finished.
fn checked_clear(
    db: &rusqlite::Connection,
    target: Option<(&str, &str)>,
    expected: (i64, i64),
    write: bool,
) -> Result<usize, Response> {
    let (cond, args) = clear_scope(&target, &expected.1);
    let current: i64 = db
        .query_row(&format!("SELECT COUNT(*) FROM raw WHERE {cond}"), &args[..], |row| row.get(0))
        .map_err(ie)?;
    if current != expected.0 {
        return Err(err(
            StatusCode::CONFLICT,
            "记录已变化，请刷新后重新核对 / Records changed. Refresh and check again.",
        ));
    }
    if !write {
        return Ok(0);
    }
    db.execute(&format!("DELETE FROM raw WHERE {cond}"), &args[..]).map_err(ie)
}

pub(super) async fn api_raw_delete(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let scoped = ["host", "through", "expected", "all"].iter().any(|key| q.contains_key(*key));
        let path = q.get("path").map(String::as_str).unwrap_or("");
        if scoped {
            let invalid = || err(StatusCode::BAD_REQUEST, "请核对清理范围 / Check the selected records");
            let target = match (q.get("host"), q.get("all").map(String::as_str)) {
                (Some(h), None) if !h.is_empty() && !path.is_empty() => Some((h.as_str(), path)),
                (None, Some("1")) if path.is_empty() => None,
                _ => return Err(invalid()),
            };
            let number = |key: &str| {
                q.get(key)
                    .and_then(|s| s.parse::<i64>().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(invalid)
            };
            let expected = (number("expected")?, number("through")?);
            checked_clear(&*app.reader().map_err(ie)?, target, expected, false)?;
            let (cond, args) = clear_scope(&target, &expected.1);
            let saved = store::backup_rows(&app, "before-clear-raw", &[("raw", cond, &args)]).map_err(ie)?;
            let mut db = app.db();
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(ie)?;
            let n = checked_clear(&tx, target, expected, true)?;
            tx.commit().map_err(ie)?;
            RAW_CLEARS.fetch_add(1, std::sync::atomic::Ordering::Release);
            return Ok(j(json!({ "ok": true, "deleted": n, "backup": saved })));
        }
        let pat = like(path);
        let cond = "path LIKE ?1 ESCAPE '\\'";
        let saved = store::backup_rows(&app, "before-clear-raw", &[("raw", cond, &[&pat])]).map_err(ie)?;
        let n = app.db().execute(&format!("DELETE FROM raw WHERE {cond}"), [&pat]).map_err(ie)?;
        Ok(j(json!({ "ok": true, "deleted": n, "backup": saved })))
    })
    .await
}


/// 清解析结果。原始记录还在的话，随时可以 reparse 重新生成。
pub(super) async fn api_parsed_delete(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let src = q.get("source").map(String::as_str).unwrap_or("");
        let set = source_set(&app, src);
        let (mut products, mut entities) = (("1", vec![]), ("1", vec![]));
        if !src.is_empty() {
            let (a, b): (&dyn rusqlite::ToSql, &dyn rusqlite::ToSql) = (&src, &set);
            (products, entities) = (("COALESCE(source,'')=?1", vec![a]), (store::source_cond(&set), vec![b]));
        }
        let saved = store::backup_rows(&app, "before-clear-parsed", &[("products", products.0, &products.1), ("entities", entities.0, &entities.1)]).map_err(ie)?;
        let db = app.db();
        let n = db.execute(&format!("DELETE FROM products WHERE {}", products.0), &products.1[..]).map_err(ie)?
            + db.execute(&format!("DELETE FROM entities WHERE {}", entities.0), &entities.1[..]).map_err(ie)?;
        Ok(j(json!({ "ok": true, "deleted": n, "backup": saved })))
    })
    .await
}

pub(super) fn csv_cell(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        other => other.to_string(),
    };
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// 导出成本地文件。桌面窗口里没有下载管理器，由服务端直接落盘，前端只展示路径。
pub(super) async fn api_export(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let path = body["path"].as_str().unwrap_or("");
        let kind = body["kind"].as_str().unwrap_or("json");
        std::fs::create_dir_all(&app.exports).map_err(ie)?;
        let stamp = store::stamp();

        if kind == "csv" {
            let recs = rows(
                &*app.reader().map_err(ie)?,
                "SELECT id,title,short_title,shop,price,commission,commission_rate,month_sales,\
                 cumulative_sales,stock,shop_rating,cover,first_seen,last_seen \
                 FROM products ORDER BY COALESCE(commission,0) DESC",
                [],
            )
            .map_err(ie)?;
            let cols: Vec<String> = recs.first().map(|r| r.keys().cloned().collect()).unwrap_or_else(|| vec!["id".into()]);
            let mut out = String::from("\u{feff}"); // BOM: Excel 认中文
            out.push_str(&cols.join(","));
            out.push_str("\r\n");
            for r in &recs {
                let line: Vec<String> = cols.iter().map(|c| csv_cell(r.get(c).unwrap_or(&Value::Null))).collect();
                out.push_str(&line.join(","));
                out.push_str("\r\n");
            }
            let f = app.exports.join(format!("商品-{stamp}.csv"));
            std::fs::write(&f, out).map_err(ie)?;
            return Ok(j(json!({ "ok": true, "file": f.to_string_lossy(), "rows": recs.len() })));
        }

        if kind == "entities" {
            // 实体 CSV：字段并集 + 标签 + 备注两列，人的判断跟着数据走
            let src = body["source"].as_str().unwrap_or("");
            let set = source_set(&app, src);
            let ents = store::query_entities(&*app.reader().map_err(ie)?, "", "", &set, "", "", "", true, 100_000, 0).map_err(ie)?;
            let mut cols: Vec<String> = vec!["platform".into(), "kind".into(), "id".into()];
            for e in &ents {
                for k in e["fields"].as_object().map(|o| o.keys()).into_iter().flatten() {
                    if !cols.contains(k) {
                        cols.push(k.clone());
                    }
                }
            }
            let mut out = String::from("\u{feff}");
            out.push_str(&cols.join(","));
            out.push_str(",tags,notes\r\n");
            for e in &ents {
                let line: Vec<String> = cols
                    .iter()
                    // 只有前三列是实体顶层值；其余是卡字段，卡里叫 source / tags 的字段不能被元数据盖掉
                    .map(|c| csv_cell(if ["platform", "kind", "id"].contains(&c.as_str()) { e.get(c) } else { e["fields"].get(c) }.unwrap_or(&Value::Null)))
                    .collect();
                let tags = e["tags"].as_array().into_iter().flatten();
                let names: Vec<&str> = tags.clone().filter_map(|t| t["tag"].as_str()).collect();
                let notes: Vec<String> = tags
                    .filter(|t| t["note"].as_str().is_some_and(|n| !n.is_empty()))
                    .map(|t| format!("{}: {}", t["tag"].as_str().unwrap_or(""), t["note"].as_str().unwrap_or("")))
                    .collect();
                out.push_str(&line.join(","));
                out.push(',');
                out.push_str(&csv_cell(&json!(names.join(";"))));
                out.push(',');
                out.push_str(&csv_cell(&json!(notes.join(";"))));
                out.push_str("\r\n");
            }
            let name = file_part(src, "entities");
            let f = app.exports.join(format!("实体-{name}-{stamp}.csv"));
            std::fs::write(&f, out).map_err(ie)?;
            return Ok(j(json!({ "ok": true, "file": f.to_string_lossy(), "rows": ents.len() })));
        }

        let db = app.reader().map_err(ie)?;
        let mut recs = if let Some(host) = body.get("host") {
            let host = host.as_str().filter(|s| !s.is_empty() && !path.is_empty())
                .ok_or_else(||err(StatusCode::BAD_REQUEST, "请核对站点和路径 / Check the site and path"))?;
            rows(&db,"SELECT ts, url, body FROM raw WHERE host=? AND path=? ORDER BY ts,id",[host,path])
        } else {
            rows(&db,"SELECT ts, url, body FROM raw WHERE path LIKE ?1 ESCAPE '\\' ORDER BY ts",[like(path)])
        }.map_err(ie)?;
        drop(db);
        for r in &mut recs {
            if let Some(parsed) = r.get("body").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()) {
                r.insert("body".into(), parsed); // 不是 JSON 就原样留字符串
            }
        }
        let name = if let Some(host) = body["host"].as_str() {
            format!("{}-{}-{}",file_part(host, "source").chars().take(36).collect::<String>(),file_part(path,"raw").chars().take(42).collect::<String>(),hex::encode(crate::carry::random::<5>()))
        } else { file_part(path,"raw") };
        let f = app.exports.join(format!("{name}-{stamp}.json"));
        std::fs::write(&f, serde_json::to_string_pretty(&recs).map_err(ie)?).map_err(ie)?;
        Ok(j(json!({ "ok": true, "file": f.to_string_lossy(), "rows": recs.len() })))
    })
    .await
}

/// 接口路径的最后一段做导出文件名：去掉 Windows 文件名不允许的字符（\ / : * ? " < > | 与控制字符）和开头的点。
/// 以前只按 / 切，`x/..\..` 能写到导出目录外；`items:batchGet` 的冒号会写进同名文件的附加数据流，看到的文件是空的
pub(super) fn file_part(path: &str, fallback: &str) -> String {
    let last = path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("");
    let s: String = last.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim_start_matches('.').trim();
    if s.is_empty() { fallback.to_string() } else { s.chars().take(80).collect() }
}

#[cfg(test)]
#[test]
pub(super) fn export_names_stay_inside_the_folder() {
    assert_eq!(file_part("/api/sns/web/v2/comment/page", "raw"), "page");
    assert_eq!(file_part("x/..\\..\\..\\Windows\\a", "raw"), "a");
    assert_eq!(file_part("/v1/items:batchGet", "raw"), "items_batchGet");
    assert_eq!(file_part("/..", "raw"), "raw");
}

#[cfg(test)]
#[test]
pub(super) fn home_seen_counts_main_content_like_the_sidebar() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&db).unwrap();
    let day = store::today_start();
    for (k, id) in [("note", "n1"), ("comment", "c1"), ("message", "m1")] {
        db.execute("INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES ('xiaohongshu', ?1, ?2, 't', '{}', 'c', ?3, ?3)", rusqlite::params![k, id, day]).unwrap();
    }
    db.execute("INSERT INTO products (id, title, first_seen, last_seen) VALUES ('g1', '湿巾', ?1, ?1)", [day]).unwrap();
    let v = home_lists(&db, day).unwrap();
    let mut got: Vec<(String, i64)> = v["seen"].as_array().unwrap().iter().map(|r| (r["key"].as_str().unwrap().to_string(), r["n"].as_i64().unwrap())).collect();
    got.sort();
    assert_eq!(got, vec![("weixin".to_string(), 1), ("xiaohongshu".to_string(), 1)], "评论、消息不算；商品算微信");
}

/// 聚焦模式：{focus, top}；记下来，下次启动照原样打开
pub(super) async fn api_window(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    // 再次启动应用时，新实例让已在运行的这个把窗口叫到前台（lib.rs，自检：以前双击图标毫无反应）
    if b["show"] == true {
        crate::win::show_main();
        return Ok(j(json!({ "ok": true })));
    }
    // 关窗口只藏到托盘以后，脚本 / 重编前要退出就调这个（和托盘「退出」一样先还原系统代理）；先回话再退
    // 重启：在囤囤鼠里开的会话开发囤囤鼠自己时，会话是它的子进程，「退出 → 启动新版」做不完。
    // 这里先起一个不随囤囤鼠退出的帮手：等本进程放开端口 → 启动 exe → 90 秒内没起来就把同目录的 nuttle-old.exe 拉回来；
    // 正在跑的项目会话记下来，新进程启动后自动发一句「继续」（agent::run）。然后走下面同一条退出路径
    if b["restart"] == true {
        let running: Vec<String> = { let db = app.db(); db.prepare("SELECT id FROM agent_sessions WHERE st IN ('running','waiting')").and_then(|mut st| st.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.filter_map(Result::ok).collect())).unwrap_or_default() };
        restart_helper().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let _ = store::set_setting(&app.db(), "resume_sessions", &json!(running).to_string());
    }
    if b["quit"] == true || b["restart"] == true {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            crate::proxy::restore_if_ours(&app.db());
            // 同托盘「退出」：项目会话的子进程一并关掉
            crate::agent::shutdown(&app);
            crate::bot_chat::pi::kill_warm();
            // 演示中经接口退出也要删演示数据（Windows 实测：原来只有托盘「退出」走 quit_app 会删，这里漏了，退出 50 秒后 demo/run 还在）
            crate::demo::cleanup_on_quit();
            std::process::exit(0);
        });
        return Ok(j(json!({ "ok": true })));
    }
    // 窗口过渡要逐帧等，放到阻塞线程上，不占 tokio 工作线程
    let (on, top) = (b["focus"].as_bool().unwrap_or(false), b["top"].as_bool().unwrap_or(false));
    blocking(move || {
        let v = crate::win::focus_mode(on, top, true).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let db = app.db();
        for k in ["focus", "top"] {
            if let Err(e) = store::set_setting(&db, &format!("win_{k}"), if v[k] == true { "1" } else { "0" }) {
                crate::elog!("[nuttle] 记录聚焦模式失败：{e}");
            }
        }
        Ok(j(v))
    })
    .await
}

/// ⌘K 命令面板的内容搜索：按关键词搜全部实体，返回能直接打开详情的精简条目。
/// 整表 LIKE 走只读连接，不排在全局库锁后面：后台在采集、检查关注时也不卡
pub(super) async fn api_find(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let kw = q.get("q").map(|s| s.trim()).unwrap_or("");
        let plat = q.get("platform").map(|s| s.trim()).unwrap_or("");
        let chat = q.get("chat").map(|s| s.trim()).unwrap_or("");
        let db = app.reader().map_err(ie)?;
        let with_fields = |mut r: Obj| {
            let f = r.remove("data").and_then(|d| d.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok())).unwrap_or(Value::Null);
            r.insert("fields".into(), f);
            Value::Object(r)
        };
        let project = q.get("project_id").map(|s| {
            s.parse::<i64>().ok().filter(|id| *id > 0 && plat.is_empty())
                .ok_or_else(|| err(StatusCode::BAD_REQUEST, "请选择一个有效的项目"))
        }).transpose()?;
        let verbatim = q.get("verbatim").is_some_and(|s| s == "1");
        let list: Vec<Value> = if let Some(pid) = project {
            project_find_rows(&db, pid, chat, kw).map_err(ie)?.into_iter().map(with_fields).collect()
        } else if !chat.is_empty() {
            // 微信对话框里按 Ctrl K：只搜这个会话存下的消息，新的在前
            if kw.is_empty() {
                return Ok(j(json!([])));
            }
            rows(&db, &format!("SELECT platform, kind, id, last_seen, data FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.chat_id')=?1 AND {} \
                       ORDER BY CAST(json_extract(data,'$.create_time') AS INTEGER) DESC LIMIT 50", store::text_like("?2")), params![chat, like(kw)])
                .map_err(ie)?
                .into_iter()
                .map(with_fields)
                .collect()
        } else if !plat.is_empty() {
            // 聚焦模式「数据」（续）：按平台列主体内容（不含评论、聊天里的单条消息），每页 20，关键词可空
            let page: i64 = q.get("page").and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
            let mut sql = String::from("SELECT platform, kind, id, last_seen, data FROM entities WHERE platform=?1 AND kind NOT IN ('comment','message','live_comment','live_speech','live_member')");
            let mut args = vec![Sql::Text(plat.to_string())];
            // 带 kind 时只列这一类（小窗一个来源一个页签，微信本机的收藏和会话分开）
            if let Some(k) = q.get("kind").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                args.push(Sql::Text(k.to_string()));
                sql += &format!(" AND kind=?{}", args.len());
            }
            if !kw.is_empty() {
                args.push(Sql::Text(like(kw)));
                sql += &format!(" AND {}", store::text_like(&format!("?{}", args.len())));
            }
            sql += &format!(" ORDER BY last_seen DESC LIMIT 20 OFFSET {}", (page - 1) * 20);
            rows(&db, &sql, params_from_iter(args)).map_err(ie)?.into_iter().map(with_fields).collect()
        } else if verbatim && kw.is_empty() {
            rows(&db, "SELECT platform,kind,id,last_seen,data FROM entities ORDER BY first_seen DESC,rowid DESC LIMIT 20", [])
                .map_err(ie)?.into_iter().map(with_fields).collect()
        } else if kw.is_empty() {
            return Ok(j(json!([])));
        } else {
            find_rows(&db, kw).map_err(ie)?
        };
        let items = list.iter().map(|r| {
            if verbatim { find_quote(r, project) }
            else {
                let mut item = find_item(r);
                if let Some(pid) = project { item["project_id"] = json!(pid); }
                item
            }
        }).collect::<Vec<_>>();
        Ok(j(Value::Array(items)))
    })
    .await
}

/// 按关键词搜全部实体（控制台 Ctrl K 与 MCP search 共用）。
/// 聊天消息单独一组、最多 10 条：关注的群一次存进几百条、「最后看到」都是刚才，混排会把帖子文章全挤掉。
/// 内容从最近看到的往前一段一段找，够 20 条就停；消息按发送时间取，要全部看一遍。两样都由几条线程分着读（store::sweep）
pub(crate) fn find_rows(db: &rusqlite::Connection, kw: &str) -> rusqlite::Result<Vec<Value>> {
    // 词是确认过的事物的名字或别名时，按它全部确认过的别名一起搜（搜「CC」和「Claude Code」命中同一批）
    let terms: Vec<Sql> = crate::things::expand(db, kw).iter().map(|t| Sql::Text(like(t))).collect();
    let ors = (1..=terms.len()).map(|i| store::text_like(&format!("?{i}"))).collect::<Vec<_>>().join(" OR ");
    // 视频的转写稿也搜（底稿）：台词里说过的一句话能找到这条视频。先把对上的几条查好，不逐行去问
    let said = (1..=terms.len()).map(|i| format!("v.transcript LIKE ?{i} ESCAPE '\\'")).collect::<Vec<_>>().join(" OR ");
    let ors = format!("({ors} OR rowid IN (SELECT e.rowid FROM video_base v JOIN entities e ON e.platform = v.platform AND e.kind = v.kind AND e.id = v.id WHERE {said}))");
    // 一段：by 从 from（含）到 to（不含）
    let (a, b) = (terms.len() + 1, terms.len() + 2);
    let find = |db: &rusqlite::Connection, by: &str, from: i64, to: i64, rest: &str| {
        let args = terms.iter().cloned().chain([Sql::Integer(from), Sql::Integer(to)]);
        rows(db, &format!("SELECT platform, kind, id, last_seen, data, CAST(json_extract(data,'$.create_time') AS INTEGER) AS sent FROM entities \
             WHERE {by}>=?{a} AND {by}<?{b} AND {ors} AND {rest}"), params_from_iter(args))
    };
    // 内容按最后看到的时间切，每段约 5000 条
    let mut cuts = vec![i64::MAX];
    let mut st = db.prepare_cached("SELECT last_seen FROM entities WHERE last_seen<?1 ORDER BY last_seen DESC LIMIT 1 OFFSET 5000")?;
    while let Some(t) = st.query_row([cuts[cuts.len() - 1]], |r| r.get(0)).optional()? {
        cuts.push(t);
    }
    cuts.push(i64::MIN);
    let found = AtomicUsize::new(0);
    let parts = store::sweep(db, cuts.len() - 1, || found.load(Relaxed) >= 20, |db, i| {
        let v = find(db, "last_seen", cuts[i + 1], cuts[i], "kind<>'message' ORDER BY last_seen DESC, rowid LIMIT 20")?;
        found.fetch_add(v.len(), Relaxed);
        Ok(v)
    })?;
    let mut hits: Vec<Obj> = parts.into_iter().flatten().take(20).collect();
    // 消息按行号切，各段最晚的几条合起来再排一次
    let (first, last) = store::ends(db, "entities")?;
    let step = ((last - first) / 16).max(5000) + 1;
    let parts = store::sweep(db, ((last - first) / step + 1) as usize, || false, |db, i| {
        let from = first + i as i64 * step;
        find(db, "rowid", from, from + step, "kind='message' ORDER BY sent DESC, rowid LIMIT 10")
    })?;
    let mut msgs: Vec<Obj> = parts.into_iter().flatten().collect();
    msgs.sort_by_key(|r| std::cmp::Reverse(r["sent"].as_i64()));
    hits.extend(msgs.into_iter().take(10));
    Ok(hits
        .into_iter()
        .map(|mut r| {
            r.remove("sent");
            let f = r.remove("data").and_then(|d| d.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok())).unwrap_or(Value::Null);
            r.insert("fields".into(), f);
            Value::Object(r)
        })
        .collect())
}

/// 一条搜索结果的精简样子：标题、作者、时间、封面；本机微信的消息带会话 id（点开回到对话框里那一句）
pub(crate) fn find_item(r: &Value) -> Value {
    let pick = |f: &Value, ks: &[&str]| ks.iter().find_map(|k| f[*k].as_str().filter(|s| !s.trim().is_empty()).map(String::from)).unwrap_or_default();
    let f = &r["fields"];
    json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"],
        "title": pick(f, &["title", "content", "text", "nickname", "name"]).chars().take(120).collect::<String>(),
        "author": pick(f, &["author", "nickname", "account", "handle"]),
        "time": f["create_time"].as_i64().or(r["last_seen"].as_i64()),
        "cover": pick(f, &["cover", "image", "head"]),
        "chat": f["chat_id"] })
}

/// Apply the project before the result limit. A recent message in another room
/// must not displace a match from this project. Only resolve local entity keys.
fn project_find_rows(
    db: &rusqlite::Connection, project: i64, chat: &str, kw: &str,
) -> rusqlite::Result<Vec<Obj>> {
    let mut args = vec![Sql::Integer(project), Sql::Text(chat.to_owned())];
    let mut filter = String::new();
    if !kw.is_empty() {
        let mut terms = Vec::new();
        for term in crate::things::expand(db, kw) {
            args.push(Sql::Text(like(&term)));
            terms.push(store::text_like(&format!("?{}", args.len())));
        }
        if terms.is_empty() { return Ok(Vec::new()); }
        filter = format!(" AND ({})", terms.join(" OR "));
    }
    rows(db, &format!(
        "WITH project AS (SELECT id,convos FROM work_projects WHERE id=?1),
         rooms AS (
             SELECT json_extract(c.value,'$.platform') AS platform, json_extract(c.value,'$.chat_id') AS chat
             FROM project p, json_each(p.convos) c WHERE c.type='object'
         ),
         refs AS (
             SELECT substr(json_extract(r.value,'$.ref'),8) AS key
               FROM project p JOIN pieces b ON b.project_id=p.id, json_each(b.refs) r
              WHERE r.type='object' AND substr(json_extract(r.value,'$.ref'),1,7)='nuttle:'
         ),
         parts AS (
             SELECT substr(key,1,instr(key,'/')-1) AS platform, substr(key,instr(key,'/')+1) AS tail
               FROM refs WHERE instr(key,'/')>1
         ),
         linked AS (
             SELECT r.platform,r.kind,r.entity_id AS id
               FROM project p JOIN project_record_refs r ON r.project_id=p.id
             UNION
             SELECT platform,substr(tail,1,instr(tail,'/')-1),substr(tail,instr(tail,'/')+1)
               FROM parts WHERE instr(tail,'/')>1
         ),
         matches AS (
             SELECT e.rowid AS rid FROM rooms r JOIN entities e
               ON e.platform=r.platform AND e.kind='message'
              AND json_extract(e.data,'$.chat_id') IS NOT NULL
              AND json_extract(e.data,'$.chat_id')=r.chat WHERE r.chat<>''
             UNION
             SELECT e.rowid AS rid FROM linked l CROSS JOIN entities e
               ON e.platform=l.platform AND e.kind=l.kind AND e.id=l.id
         )
         SELECT e.platform,e.kind,e.id,e.last_seen,e.data FROM matches m CROSS JOIN entities e ON e.rowid=m.rid
          WHERE (?2='' OR (e.platform='wechat-local' AND e.kind='message' AND json_extract(e.data,'$.chat_id')=?2)){filter}
          ORDER BY COALESCE(CAST(json_extract(e.data,'$.create_time') AS INTEGER),e.last_seen) DESC,e.rowid DESC LIMIT 50"
    ), params_from_iter(args.iter()))
}

/// The 120-character label is for lists only. Hash the uncut source, including
/// the hidden tail of a long excerpt, so it can be checked again before citing.
fn find_quote(r: &Value, project: Option<i64>) -> Value {
    use sha2::{Digest, Sha256};
    let mut item = find_item(r);
    let f = &r["fields"];
    let text = ["content", "text", "body", "description", "desc", "title"]
        .iter().find_map(|k| f[*k].as_str().filter(|s| !s.trim().is_empty())).unwrap_or("");
    const MAX: usize = 16_384;
    let excerpt: String = text.chars().take(MAX).collect();
    item["source_truncated"] = json!(excerpt.len() < text.len());
    item["source_text"] = Value::String(excerpt);
    item["source_version"] = Value::String(format!("{:x}", Sha256::digest(text.as_bytes())));
    if let Some(id) = project { item["project_id"] = json!(id); }
    item
}

#[cfg(test)]
#[test]
fn meeting_search_limits_after_scope_and_preserves_quote_body() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&db).unwrap();
    let rooms = json!([{"platform":"wechat-local","chat_id":"r"}]).to_string();
    db.execute("INSERT INTO work_projects(id,name,convos,created,updated) VALUES(1,'A',?1,1,1),(2,'B','[]',2,2)", [rooms]).unwrap();
    let insert = |platform: &str, id: &str, room: &str, content: &str, time: i64| {
        let data = json!({"title":"标题","chat_id":room,"content":content,"create_time":time});
        db.execute("INSERT INTO entities(platform,kind,id,source,data,card,first_seen,last_seen) VALUES(?1,'message',?2,'s',?3,'c',?4,?4)",
                   params![platform,id,data.to_string(),time]).unwrap();
    };
    let long = format!("{}会议{}", "字".repeat(220), "甲".repeat(16_400));
    insert("wechat-local","old","r",&long,1);
    insert("another","other","r","会议",2);
    for i in 0..24 { insert("wechat-local",&format!("outside{i}"),"x","会议",i+10); }
    insert("wechat-local","linked","z","会议范围",4);
    insert("wechat-local","from-piece","z","会议纪要",5);
    db.execute("INSERT INTO project_notes(project_id,body,created,updated) VALUES(1,'会议笔记',6,6)", []).unwrap();
    db.execute("INSERT INTO project_record_refs(project_id,platform,kind,entity_id,created) VALUES(1,'wechat-local','message','linked',1)", []).unwrap();
    db.execute("INSERT INTO pieces(kind,title,body,status,refs,project_id,created,updated) VALUES('article','t','b','draft',?1,1,1,1)",
        [json!([{"ref":"nuttle:wechat-local/message/from-piece"},{"ref":"nuttle:wechat-local/message/old"}]).to_string()]).unwrap();
    let ids = |pid, chat, kw| project_find_rows(&db,pid,chat,kw).unwrap().into_iter().map(|e|e["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert!(find_rows(&db,"会议").unwrap().iter().all(|r| r["id"]!="old"));
    assert_eq!(ids(1,"","会议"),["from-piece","linked","old"]);
    assert_eq!(ids(1,"",""),["from-piece","linked","old"]);
    assert_eq!(ids(1,"r","会议"),["old"]);
    assert_eq!(ids(1,"","范围"),["linked"]);
    assert!(ids(1,"","%").is_empty());
    assert!(ids(2,"","").is_empty());
    assert!(ids(999,"","会议").is_empty());
    let mut r = json!({"fields":{"title":"tag","content":long}});
    let q = find_quote(&r, Some(1));
    assert_eq!(q["title"],"tag");
    assert_eq!(q["project_id"],1);
    assert_eq!(q["source_text"].as_str().unwrap().chars().count(),16_384);
    assert_eq!(q["source_truncated"],true);
    assert_eq!(q["source_version"].as_str().unwrap().len(),64);
    r["fields"]["content"] = json!(format!("{}乙", long));
    let changed = find_quote(&r, None);
    assert_ne!(changed["source_version"],q["source_version"]);
    assert_eq!(changed["source_text"],q["source_text"]);
    assert!(find_item(&r).get("source_text").is_none());
}

/// 等控制台打开的详情（微信转发导入后），`/api/state` 取走一次即清
pub(super) static OPEN: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

/// x-file-name 用 encodeURIComponent 传中文文件名；解不开就原样
pub(crate) fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

pub(super) async fn api_covers(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let limit = body["limit"].as_i64().unwrap_or(200);
    // ids 优先：给了就只下这些商品（控制台按「本页」下载走的是这条）。
    // 空数组等同没给 —— 页面还没加载出商品时会传空数组，退回 limit 比报错友好。
    let ids: Option<Vec<String>> = body["ids"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
        .filter(|v| !v.is_empty());
    Ok(j(fetch_covers(&app, limit, ids).await))
}

/// 绝对路径 + 消掉 . 和 ..，目标不存在也能算
pub(super) fn normalize(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// 在系统文件管理器里打开目录。只允许 data 目录以内 —— 这个接口能弹窗口，不能接受任意路径。
pub(super) async fn api_open(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let target = body["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| app.exports.clone());
    // 数据目录下的相对路径（如邮件附件 mail/<账户>/<信>/<文件名>）按数据目录补全；下面照样只放行数据目录里的
    let target = if target.is_relative() { app.data.join(target) } else { target };
    let target = if target.extension().is_some() {
        target.parent().map(Path::to_path_buf).unwrap_or(target)
    } else {
        target
    };
    let target = normalize(&target);
    if !target.starts_with(normalize(&app.data)) {
        crate::elog!("[nuttle] 拒绝打开 data 目录之外的路径: {}", target.display());
        return Err(err(StatusCode::BAD_REQUEST, "只能打开数据目录内的路径"));
    }
    std::fs::create_dir_all(&target).map_err(ie)?;
    let opener = match std::env::consts::OS {
        "windows" => "explorer",
        "macos" => "open",
        _ => "xdg-open",
    };
    std::process::Command::new(opener).arg(&target).spawn().map_err(ie)?;
    Ok(j(json!({ "ok": true })))
}

pub(super) async fn api_feedback_diag(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let ids = |k: &str| body[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
        let mut d = crate::feedback::diag(&app.db(), body["platform"].as_str().unwrap_or(""), &ids("packs"), &ids("plugins"));
        // 整机状态与最近日志：平台卡上点反馈，问题常常不在这个平台本身
        d["health"] = crate::feedback::health(&app);
        d["log"] = json!(crate::logfile::tail(60));
        Ok(j(d))
    })
    .await
}

/// 存本机并立刻试推一次；推不出去也算提交成功（留着下次推）
pub(super) async fn api_feedback_submit(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let b2 = body.clone();
    let saved = match store::with_db(&app, move |db| crate::feedback::save(db, &b2)).await {
        Ok(v) => v,
        // 库写不进去时不丢这条，直接发
        Err(e) if e.starts_with(crate::feedback::DB_FAIL) => {
            crate::elog!("[nuttle] {e}");
            let push = crate::feedback::send_direct(app.clone(), body).await;
            return Ok(j(json!({ "ok": push["sent"] == 1, "saved": Value::Null, "push": push, "error": (push["sent"] != 1).then_some(e) })));
        }
        Err(e) => return Err(err(StatusCode::BAD_REQUEST, &e)),
    };
    let sent = crate::feedback::flush(app.clone()).await;
    Ok(j(json!({ "ok": true, "saved": saved, "push": sent })))
}

/// 我提交过的反馈：先向服务器取回处理状态与回复（最多等 5 秒，连不上就给上次的）；seen=1 表示人看过了，回复不再算新的
pub(super) async fn api_feedback_list(State(app): State<Shared>, Query(q): Q) -> R {
    crate::feedback::sync_status(app.clone()).await;
    blocking(move || {
        let db = app.db();
        let v = crate::feedback::list(&db);
        if q.get("seen").is_some_and(|s| s == "1") {
            crate::feedback::mark_seen(&db);
        }
        Ok(j(v))
    })
    .await
}

/// 用系统默认浏览器打开原文链接。桌面窗口（WebView2）里 target=_blank 不会交给系统浏览器，所以统一走这里。
/// 只放行 http(s) 和 Cursor 的「添加 MCP」链接，且不含空白 / 引号，不拼命令行。
pub(super) async fn api_open_url(Json(body): Json<Value>) -> R {
    let url = body["url"].as_str().unwrap_or("");
    let cursor = url.starts_with("cursor://anysphere.cursor-deeplink/mcp/install?") && url.len() < 4096 && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'' || c.is_control());
    if !safe_url(url) && !cursor {
        return Err(err(StatusCode::BAD_REQUEST, "只能打开 http(s) 链接"));
    }
    open_url(url).map_err(ie)?;
    Ok(j(json!({ "ok": true })))
}

/// 这个网页能不能嵌在应用里看（成品阅读区的网页预览）：取一次响应头，X-Frame-Options 或 CSP frame-ancestors 拦了就不行，
/// 取不到也当不行（交给系统浏览器）。ponytail: 只看响应头，页面用脚本自己跳出框架的少数站点照样嵌，预览里有「在浏览器打开」兜底
pub(super) async fn api_url_frame(Query(q): Q) -> R {
    let url = q.get("u").map(String::as_str).unwrap_or("");
    if !safe_url(url) {
        return Err(err(StatusCode::BAD_REQUEST, "只能是 http(s) 链接"));
    }
    let frame = async {
        let c = reqwest::Client::builder().timeout(std::time::Duration::from_secs(8)).build().ok()?;
        let r = c.get(url).send().await.ok()?;
        let h = |k: &str| r.headers().get_all(k).iter().filter_map(|v| v.to_str().ok()).collect::<Vec<_>>().join(";").to_ascii_lowercase();
        let xfo = h("x-frame-options");
        let fa = h("content-security-policy").split(';').map(str::trim).find(|d| d.starts_with("frame-ancestors")).map(String::from);
        Some(r.status().is_success() && !xfo.contains("deny") && !xfo.contains("sameorigin") && fa.is_none_or(|d| d.contains('*') && !d.contains("'none'")))
    }
    .await
    .unwrap_or(false);
    Ok(j(json!({ "frame": frame })))
}

pub(super) async fn api_versions(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
        if g("platform").is_empty() || g("kind").is_empty() || g("id").is_empty() {
            return Err(err(StatusCode::BAD_REQUEST, "缺少 platform / kind / id"));
        }
        store::versions(&*app.reader().map_err(ie)?, g("platform"), g("kind"), g("id")).map_err(ie)?.map(j).ok_or_else(|| err(StatusCode::NOT_FOUND, "没有该内容"))
    })
    .await
}

pub(super) async fn api_export_all(State(app): State<Shared>) -> R {
    let a = app.clone();
    let r = tokio::task::spawn_blocking(move || a.reader().map_err(|e| e.to_string()).and_then(|db| crate::export::export_all(&db, &a.exports))).await.map_err(ie)?.map_err(ie)?;
    Ok(j(r))
}

/// 可以交给系统浏览器打开的 http(s) 链接：不含空白、引号、控制字符，长度有限
pub(crate) fn safe_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && url.len() < 4096 && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'' || c.is_control())
}

/// 用系统默认浏览器打开（人的浏览器、人的账号）。单测里不真开
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let (opener, args): (&str, Vec<&str>) = match std::env::consts::OS {
        "windows" => ("rundll32", vec!["url.dll,FileProtocolHandler", url]),
        "macos" => ("open", vec![url]),
        _ => ("xdg-open", vec![url]),
    };
    std::process::Command::new(opener).args(args).spawn().map(|_| ())
}

/// 应用内更新（updater.rs）：GET 检查，POST 下载安装（成功时进程被安装包接手，不会返回）
pub(super) async fn api_update_check() -> R {
    crate::updater::check().await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 重启帮手：脱离本进程（及它的作业对象）单独跑，囤囤鼠退出后它还在
#[cfg(windows)]
pub(super) fn restart_helper() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // 重编时先把运行中的 exe 改名成 nuttle-old.exe 再编，所以启动时记下的路径现在指向新编的那个
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = exe.with_file_name("nuttle-old.exe");
    let q = |p: &std::path::Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$up={{try{{(Invoke-WebRequest -UseBasicParsing -TimeoutSec 3 -Proxy $null http://127.0.0.1:8787/).StatusCode -eq 200}}catch{{$false}}}};\
         for($i=0;$i -lt 40 -and (& $up);$i++){{Start-Sleep 1}};Start-Sleep 2;\
         $p=Start-Process -PassThru '{}';for($i=0;$i -lt 45 -and -not (& $up);$i++){{Start-Sleep 2}};\
         if(-not (& $up) -and (Test-Path '{}')){{try{{Stop-Process -Id $p.Id -Force}}catch{{}};Start-Process '{}'}}",
        q(&exe), q(&old), q(&old));
    // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB。不能用 DETACHED_PROCESS：没有控制台时 PowerShell 不执行脚本（实测，囤囤鼠退了却没被拉起来）
    std::process::Command::new("powershell.exe").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .env_remove("PSModulePath").creation_flags(0x0800_0000 | 0x0000_0200 | 0x0100_0000)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().map(|_| ()).map_err(|e| format!("重启助手未能启动：{e}"))
}

#[cfg(not(windows))]
pub(super) fn restart_helper() -> Result<(), String> { Err("重启接口目前只支持 Windows".into()) }

/// 先把响应回给页面，再重启
pub(super) fn relaunch_soon(pack: Option<String>) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        #[cfg(feature = "gui")]
        match crate::win::handle() {
            Some(h) => {
                if let Err(e) = crate::demo::relaunch(h, pack.as_deref()) {
                    crate::elog!("[nuttle] {e}");
                }
            }
            None => crate::elog!("[nuttle] 演示模式只在桌面应用里可用"),
        }
        #[cfg(not(feature = "gui"))]
        crate::elog!("[nuttle] 演示模式只在桌面应用里可用（{pack:?}）");
    });
}

/// 自动下载更新开关
pub(super) async fn api_update_auto(Json(b): Json<Value>) -> R {
    crate::updater::set_auto(b["on"] != false).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_update_download(Json(body): Json<Value>) -> R {
    let action = body["action"].as_str().unwrap_or_default();
    let version = body["version"].as_str().unwrap_or_default();
    if !matches!(action, "start" | "pause") || version.is_empty() || version.len() > 120 {
        return Err(err(StatusCode::BAD_REQUEST, "请先核对版本 / Check version first"));
    }
    crate::updater::prepare_download(version, action == "pause")
        .await.map(j).map_err(|(busy, e)| err(if busy { StatusCode::CONFLICT } else { StatusCode::BAD_GATEWAY }, e))
}

pub(super) async fn api_update_install() -> R {
    crate::updater::install().await.map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 一个下载任务：key 用来回报结果，dest 已存在且非空就跳过
pub struct Job {
    pub key: String,
    pub url: String,
    pub dest: PathBuf,
    pub referer: String,
}

/// 并发 3 个下载 —— 文件不大，也不想给对方图床压力
pub async fn download_all(jobs: Vec<Job>) -> (Obj, Vec<String>) {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().ok();
    let sem = Arc::new(tokio::sync::Semaphore::new(3));
    let mut set = tokio::task::JoinSet::new();
    for job in jobs {
        let (sem, client) = (sem.clone(), client.clone());
        set.spawn(async move {
            let _permit = sem.acquire().await;
            if job.dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                return (job.key, Some(job.dest));
            }
            let Some(client) = client else { return (job.key, None) };
            let got = async {
                let mut req = client.get(&job.url);
                if !job.referer.is_empty() {
                    req = req.header(header::REFERER, &job.referer);
                }
                Ok::<_, reqwest::Error>(req.send().await?.error_for_status()?.bytes().await?)
            }
            .await;
            match got {
                Ok(bytes) if std::fs::write(&job.dest, &bytes).is_ok() => (job.key, Some(job.dest)),
                Ok(_) => (job.key, None),
                Err(e) => {
                    crate::elog!("[nuttle] 下载失败 {}: {e}", job.url);
                    (job.key, None)
                }
            }
        });
    }
    let (mut files, mut failed) = (Obj::new(), Vec::<String>::new());
    while let Some(r) = set.join_next().await {
        match r {
            Ok((key, Some(f))) => {
                files.insert(key, json!(f.to_string_lossy()));
            }
            Ok((key, None)) => failed.push(key),
            Err(_) => {}
        }
    }
    (files, failed)
}

/// 把商品主图下载到本地，是 download_media 的特例：按商品 id 命名
pub async fn fetch_covers(app: &Shared, limit: i64, ids: Option<Vec<String>>) -> Value {
    let _ = std::fs::create_dir_all(&app.covers);
    let recs = store::with_db(app, move |db| {
        match &ids {
            Some(ids) if !ids.is_empty() => {
                let sql = format!("SELECT id, cover FROM products WHERE id IN ({})", vec!["?"; ids.len()].join(","));
                rows(&db, &sql, params_from_iter(ids))
            }
            _ => rows(
                &db,
                "SELECT id, cover FROM products WHERE COALESCE(cover,'') != '' \
                 ORDER BY COALESCE(commission,0) DESC LIMIT ?1",
                [limit],
            ),
        }
        .unwrap_or_default()
    })
    .await;
    let jobs = recs
        .iter()
        .map(|r| {
            let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            Job { key: s("id"), url: s("cover"), dest: store::cover_file(&app.covers, &s("id")), referer: "https://store.weixin.qq.com/".into() }
        })
        .collect();
    let (files, failed) = download_all(jobs).await;
    json!({ "downloaded": files.len(), "failed": failed, "dir": app.covers.to_string_lossy(), "files": files })
}

/// 平台图片（封面等）经本地缓存给界面：链接过期后也还能显示，见 imgcache
pub(super) async fn api_img(Query(q): Q) -> Response {
    let raw = q.get("u").map(String::as_str).unwrap_or("");
    let Some(u) = crate::imgcache::allowed(raw) else {
        // 不在平台图床名单里的：让浏览器自己去取原地址（服务端不代取任意地址）
        if raw.starts_with("https://") || raw.starts_with("http://") {
            return (StatusCode::FOUND, [(header::LOCATION, raw.to_string())]).into_response();
        }
        return (StatusCode::BAD_REQUEST, "不是图片地址").into_response();
    };
    match crate::imgcache::fetch(&u).await {
        Ok(b) => {
            let ct = crate::imgcache::mime(&b).unwrap_or("application/octet-stream");
            ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "max-age=31536000, immutable")], b).into_response()
        }
        // 多半是链接已过期、本地又没存过
        Err(e) => (StatusCode::NOT_FOUND, e).into_response(),
    }
}

/// 看图弹窗里的「下载」：平台图床的图存进下载目录（重名加编号），在访达 / 资源管理器里选中
pub(super) async fn api_img_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let u = crate::imgcache::allowed(b["u"].as_str().unwrap_or("")).ok_or_else(|| err(StatusCode::BAD_REQUEST, "这张图不能下载"))?;
    // 小红书的图存没有水印的原图；取不到再存记下的这张
    let mut got = match crate::xhs_album::original_jpg(&u, 0) {
        Some(o) => crate::imgcache::fetch(&o).await.inspect_err(|e| crate::elog!("[nuttle] 小红书原图没取到，改存记下的这张：{e}")),
        None => Err(String::new()),
    };
    if got.is_err() {
        got = crate::imgcache::fetch(&u).await;
    }
    let bytes = got.map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    blocking(move || {
        let ext = match crate::imgcache::mime(&bytes) {
            Some("image/png") => "png",
            Some("image/gif") => "gif",
            Some("image/webp") => "webp",
            Some("image/avif") => "avif",
            _ => "jpg",
        };
        let name: String = b["name"].as_str().unwrap_or("").chars().filter(|c| !r#"/\:*?"<>|"#.contains(*c) && !c.is_control()).take(60).collect();
        let name = if name.trim().is_empty() { "图片".to_string() } else { name.trim().to_string() };
        let d = crate::downloads::dir(&app.data, &app.db());
        std::fs::create_dir_all(&d).map_err(ie)?;
        let mut p = d.join(format!("{name}.{ext}"));
        let mut i = 2;
        while p.exists() {
            p = d.join(format!("{name} ({i}).{ext}"));
            i += 1;
        }
        std::fs::write(&p, &bytes).map_err(ie)?;
        open_path(&p, true).map_err(ie)?;
        Ok(j(json!({ "ok": true, "path": p })))
    })
    .await
}

/// 某接口响应里出现过的图片 / 视频链接，不依赖 JSON 结构
pub(super) static MEDIA: Swr = Swr::new(4);

pub(super) async fn api_media(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let path = q.get("path").cloned().unwrap_or_default();
        let host = q.get("host").cloned().unwrap_or_default();
        if path.is_empty() {
            return Err(err(StatusCode::BAD_REQUEST, "缺少 path"));
        }
        if host.is_empty() {
            return Ok(j(json!({ "items": store::media_for(&app, "", &path).map_err(ie)? })));
        }
        // 要把这个接口最近 800 条正文逐条解析（开发版约 1 秒）：按这个接口最新的一条记录缓存，没进新数据再开直接给
        let ver: i64 = app
            .reader()
            .map_err(ie)?
            .query_row("SELECT COALESCE((SELECT id FROM raw WHERE host=?1 AND path=?2 ORDER BY ts DESC LIMIT 1), 0)", [&host, &path], |r| r.get(0))
            .map_err(ie)?;
        let a = app.clone();
        let (h, p) = (host.clone(), path.clone());
        let v = MEDIA
            .get(&format!("{host}{path}"), &ver.to_string(), 3600, false, move || {
                Ok(json!({ "items": store::media_for(&a, &h, &p).map_err(|e| e.to_string())? }))
            })
            .map_err(ie)?;
        Ok(j((*v).clone()))
    })
    .await
}

/// 下载某接口里的媒体：不传 urls 就全下；kind 可选 image / video。落到 data/media/<接口名>/
pub async fn download_media(app: &Shared, path: &str, urls: Option<Vec<String>>, kind: &str, limit: usize) -> Result<Value, String> {
    let (a, p) = (app.clone(), path.to_string());
    let mut items = tokio::task::spawn_blocking(move || store::media_for(&a, "", &p)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    if let Some(urls) = &urls {
        items.retain(|m| urls.iter().any(|u| m["url"] == *u));
    }
    if !kind.is_empty() {
        items.retain(|m| m["kind"] == kind);
    }
    items.truncate(limit);
    let name = path.trim_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("media");
    let dir = app.data.join("media").join(name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect::<String>());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let jobs = items
        .iter()
        .map(|m| {
            let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            Job { key: s("url"), dest: dir.join(store::media_filename(&s("url"), &s("kind"))), url: s("url"), referer: s("referer") }
        })
        .collect();
    let (files, failed) = download_all(jobs).await;
    Ok(json!({ "downloaded": files.len(), "failed": failed, "dir": dir.to_string_lossy(), "files": files }))
}

pub(super) async fn api_media_download(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let path = body["path"].as_str().unwrap_or("");
    let urls = body["urls"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let kind = body["kind"].as_str().unwrap_or("");
    let limit = body["limit"].as_u64().unwrap_or(500) as usize;
    download_media(&app, path, urls, kind, limit).await.map(j).map_err(ie)
}

#[cfg(test)]
mod endpoint_scope_tests {
    use super::*;

    /// 只数新进来的，结果要和整表重数一样：老接口又来、补进旧时间的、新接口、删掉一条
    #[test]
    fn counting_only_new_rows_gives_the_same_figures() {
        let dir = std::env::temp_dir().join(format!("nuttle-raw-stats-{}", hex::encode(crate::carry::random::<8>())));
        let _cleanup = store::TempDir(dir.clone());
        let app: Shared = Arc::new(store::open(dir).unwrap());
        let add = |ts: i64, path: &str, bytes: i64| {
            app.db().execute("INSERT INTO raw (ts,source,host,path,url,body,bytes) VALUES (?1,'t','a.test',?2,'','',?3)", rusqlite::params![ts, path, bytes]).unwrap();
        };
        let check = |prev: Value, raw: i64| {
            let (next, full) = (compute_raw_stats(&app.db_path, Some(Arc::new(prev))).unwrap(), compute_raw_stats(&app.db_path, None).unwrap());
            for k in ["eps", "raw", "raw_until", "bytes", "products", "entities"] {
                assert_eq!(next[k], full[k], "{k}");
            }
            assert_eq!(next["raw"], raw);
            next
        };
        add(10, "/a", 5);
        add(20, "/b", 7);
        let one = compute_raw_stats(&app.db_path, None).unwrap();
        add(30, "/a", 3);
        add(15, "/b", 9);
        add(40, "/c", 1);
        let two = check(one, 5);
        app.db().execute("DELETE FROM raw WHERE path='/a' AND ts=30", []).unwrap();
        check(two, 4);
    }

    #[test]
    fn clears_only_the_reviewed_host_path_and_version() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE raw(id INTEGER PRIMARY KEY,host TEXT,path TEXT);
            INSERT INTO raw VALUES(1,'a.test','/item'),(2,'a.test','/item/more'),(3,'b.test','/item');",
        )
        .unwrap();
        let scope = Some(("a.test", "/item"));
        checked_clear(&db, scope, (1, 1), false).unwrap();
        db.execute("INSERT INTO raw VALUES(4,'a.test','/item')", []).unwrap();
        assert_eq!(checked_clear(&db, scope, (1, 1), true).unwrap(), 1, "核对之后新进来的不挡、也不删");
        assert_eq!(
            checked_clear(&db, scope, (2, 4), true).unwrap_err().status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            checked_clear(&db, None, (3, 3), true).unwrap_err().status(),
            StatusCode::CONFLICT,
            "看到的那些里已经少了一条"
        );
        assert_eq!(checked_clear(&db, scope, (1, 4), true).unwrap(), 1);
        assert_eq!(checked_clear(&db, Some(("b.test", "/item")), (1, 3), false).unwrap(), 0);
        assert_eq!(checked_clear(&db, None, (2, 3), true).unwrap(), 2);
    }
}
