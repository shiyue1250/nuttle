//! 采集入口、扩展、平台与插件、下载、微信本机数据、直播、邮件与同步。
use super::*;

pub(super) async fn ingest(State(app): State<Shared>, Json(payload): Json<Value>) -> R {
    // 演示模式不收采集：回成功，免得扩展一直重试
    if crate::demo::on() {
        return Ok(j(json!({ "ok": true, "saved": 0, "demo": true })));
    }
    let batch = match payload {
        Value::Array(a) => a,
        v => vec![v],
    };
    app.last_ingest.store(now(), Relaxed);
    // 解析正文、抽字段放阻塞线程（原来在异步线程上拿锁做，系统代理也在这组线程上）；代理那几路入库本来就是这样
    // 一条一个事务、一条拿一次锁：扩展攒够 20 条才发、应用没起时积压的最多 500 条一次补发，
    // 整批在一把锁里写，开发版一条 30~55 ms，一批就是一秒到几秒，期间所有按钮都在排队
    blocking(move || {
        let mut saved = 0;
        for (i, rec) in batch.iter().enumerate() {
            if crate::wecom_live::observe(&app, rec["url"].as_str().unwrap_or(""), rec["body"].as_str().unwrap_or("")) {
                continue;
            }
            if i > 0 {
                // 让排队的请求先拿到锁：std 的锁不保证先来先得，放开立刻再拿，等着的会一直拿不到
                std::thread::sleep(Duration::from_millis(1));
            }
            saved += store::ingest_batch(&app.db(), std::slice::from_ref(rec)).map_err(ie)?;
        }
        // 插件也跑一遍，放后台不拖慢扩展；系统代理开着时同一个响应插件已经在代理里跑过，不重跑
        let via_proxy = app.proxy.lock().unwrap_or_else(|p| p.into_inner())["system_on"].as_bool().unwrap_or(false);
        if !via_proxy {
            let a = app.clone();
            tokio::task::spawn_blocking(move || crate::plugins::on_ingest(|| a.db(), &batch));
        }
        Ok(j(json!({ "ok": true, "saved": saved })))
    })
    .await
}

/// 扩展每 2 秒来拉：暂停状态 + 关掉的接口 + 开着的平台。
/// 顺带收扩展的自报（注入了几个平台、注册有没有报错），控制台用它区分「插件在线但没注入」
pub(super) async fn config(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        // 首日漏斗「备好采集」：扩展接上了；每次启动后第一次来拉时记一次
        if app.last_config.swap(now(), Relaxed) == 0 && !crate::demo::on() {
            crate::usage::hit("f:ready");
        }
        if let Some(n) = q.get("scripts").and_then(|s| s.parse::<i64>().ok()) {
            app.ext_scripts.store(n, Relaxed);
        }
        if let Some(e) = q.get("err") {
            let mut slot = app.ext_err.lock().unwrap_or_else(|p| p.into_inner());
            *slot = e.chars().take(200).collect();
        }
        if let Some(v) = q.get("v") {
            let mut slot = app.ext_ver.lock().unwrap_or_else(|p| p.into_inner());
            // 几份扩展轮流来拉：旧的那份不顶掉还在报的新版本，不然「需要更新」一会儿有一会儿没有
            if now() - slot.1 > 10 || !ver_older(v, &slot.0) {
                *slot = (v.chars().take(20).collect(), now());
            }
            drop(slot);
            if *v != ext_latest() {
                ext_sync(&app);
            }
        }
        // 浏览器里开着的网站；老版插件不报这个参数，就保持上次的
        if let Some(t) = q.get("tabs").and_then(|t| serde_json::from_str::<Value>(t).ok()).filter(Value::is_array) {
            *app.tabs.lock().unwrap_or_else(|p| p.into_inner()) = t;
        }
        // 开着的平台 id：插件按它放评论「一键展开」悬浮按钮，含只走本机代理、没有网页域名的平台（YouTube、X 等）。
        // 它自己拿库锁，必须在下面拿锁之前算：拿着锁再调它就是同一线程锁两次，整个应用卡死、窗口白屏
        let on = crate::platforms::enabled_ids(&app);
        let db = app.db();
        let hosts = store::enabled_hosts(&db).map_err(ie)?;
        let groups = ext_groups(&hosts);
        Ok(j(json!({
            "paused": store::setting(&db, "paused", "0") == "1",
            "muted": store::muted_keys(&db).map_err(ie)?,
            "platforms": hosts,
            "groups": groups,
            "on": on,
            // 插件版本对不上时，插件把手上的数据发完后重新加载自己，读插件目录里的新文件
            "ext_latest": ext_latest(),
            // Bot 要在这个浏览器里做的事（browser.rs）；老版插件不认这个字段
            // 版本不是最新的扩展马上要自动重载，指令给它会丢（实测：换版后第一次调用 90 秒没结果），留给重载后的那次
            "cmds": if q.get("v").is_some_and(|v| !ver_older(v, &ext_latest())) { crate::browser::take() } else { vec![] },
        })))
    })
    .await
}

/// 扩展交回 Bot 浏览器指令的结果
pub(super) async fn browser_result(Json(b): Json<Value>) -> R {
    crate::browser::done(b);
    Ok(j(json!({ "ok": true })))
}

/// 占用鼠标 / 键盘时屏幕顶部那个小标签的页面（win::hint 开的小窗口加载它）
pub(super) async fn hint_page() -> Response {
    ([(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")], r#"<!doctype html><meta charset="utf-8"><style>
html,body{margin:0;height:100%;background:transparent;overflow:hidden}
body{display:flex;align-items:center;justify-content:center;font:600 14px/1 "Microsoft YaHei UI","PingFang SC","Segoe UI",sans-serif}
div{display:flex;align-items:center;gap:10px;padding:0 18px;height:38px;border-radius:10px;background:#161a18;color:#fff;box-shadow:0 4px 14px rgba(0,0,0,.28);white-space:nowrap}
i{width:9px;height:9px;border-radius:50%;background:#6db69b;animation:p 1s ease-in-out infinite}
@keyframes p{50%{opacity:.25;transform:scale(.7)}}
</style><div><i></i><span id="t"></span></div><script>document.getElementById('t').textContent=/^zh/i.test(navigator.language)?'囤囤鼠正在操作，请先别动鼠标和键盘':'Nuttle is working — please leave the mouse and keyboard for a moment'</script>"#).into_response()
}

/// 浏览器工具的系统级输入后备（见 browser::os_input）。凭据是一条正在执行的浏览器指令的编号，别的网页猜不到，不能借这个口子动用户的鼠标键盘
pub(super) async fn browser_input(Query(q): Q, Json(b): Json<Value>) -> R {
    if !q.get("id").is_some_and(|id| crate::browser::pending(id)) { return Err(err(StatusCode::FORBIDDEN, "no such command")); }
    crate::browser::notify_input();
    // 屏幕顶部的置顶标签：从把窗口提到最前开始显示，点完 / 按完 / 放弃后收起
    let end = b["click"] == true || b["back"] == true || b["vk"].is_u64();
    if !end { crate::win::hint(true); }
    let r = tokio::task::spawn_blocking(move || crate::browser::os_input(&b)).await.map_err(ie)?;
    if end || r.is_err() { crate::win::hint(false); }
    Ok(j(match r { Ok(()) => json!({ "ok": true }), Err(e) => json!({ "error": e }) }))
}

/// upload 指令要传的文件，扩展按块来取（每块最多 16MB），凭据是正在执行的指令编号
pub(super) async fn browser_part(Query(q): Q) -> Response {
    use axum::response::IntoResponse;
    let g = |k: &str| q.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let id = q.get("id").cloned().unwrap_or_default();
    let (i, off, len) = (g("i") as usize, g("off"), g("len"));
    match tokio::task::spawn_blocking(move || crate::browser::upload_part(&id, i, off, len)).await {
        Ok(Some(b)) => ([(axum::http::header::CONTENT_TYPE, "application/octet-stream")], b).into_response(),
        _ => (StatusCode::FORBIDDEN, "no such upload").into_response(),
    }
}

/// Bot 在浏览器里引起的下载，Chrome 停在「另存为」上时由扩展取下来交到这里，存进囤囤鼠的下载目录。
/// 凭据是一条正在执行的浏览器指令的编号（随机、用完即废），别的网页猜不到，不能借这个口子往磁盘上放文件
pub(super) async fn browser_file(State(app): State<Shared>, Query(q): Q, body: axum::body::Bytes) -> R {
    let Some(save) = q.get("id").and_then(|id| crate::browser::save_to(id)) else { return Err(err(StatusCode::FORBIDDEN, "no such command")) };
    let name: String = q.get("name").map(String::as_str).unwrap_or("download").chars().filter(|c| !c.is_control() && !"\\/:*?\"<>|".contains(*c)).take(120).collect();
    let name = if name.trim_matches(|c| c == '.' || c == ' ').is_empty() { "download".to_string() } else { name };
    let dir = if save.is_empty() { crate::downloads::dir(&app.data, &app.db()) } else { save.into() };
    std::fs::create_dir_all(&dir).map_err(ie)?;
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")), _ => (name.clone(), String::new()) };
    let path = (0..1000).map(|i| dir.join(if i == 0 { name.clone() } else { format!("{stem} ({i}){ext}") })).find(|p| !p.exists()).ok_or_else(|| ie("too many files with this name"))?;
    std::fs::write(&path, &body).map_err(ie)?;
    Ok(j(json!({ "file": path.to_string_lossy(), "bytes": body.len() })))
}

/// 域名规则 → 组：扩展核对记录和发来它的页面同属一组。平台包的域名归包；
/// 自己加的网站按主域名（最后两段，movie.douban.com 与 *.douban.com 同组），主域名和某个包的域名相同就并进那个包。
/// ponytail: 主域名取最后两段，co.uk 这类后缀会把不同网站并成一组（只是放宽，不会误挡）
pub(super) fn ext_groups(hosts: &[String]) -> serde_json::Map<String, Value> {
    let base = |h: &str| {
        let b = h.trim_start_matches("*.");
        let p: Vec<&str> = b.rsplitn(3, '.').collect();
        if p.len() >= 2 { format!("{}.{}", p[1], p[0]) } else { b.to_string() }
    };
    let packs: std::collections::HashMap<String, String> = hosts.iter().filter_map(|h| Some((base(h), crate::registry::pack_of_host(h)?))).collect();
    hosts.iter().map(|h| (h.clone(), json!(crate::registry::pack_of_host(h).or_else(|| packs.get(&base(h)).cloned()).unwrap_or_else(|| base(h))))).collect()
}

/// 平台：POST 新增 / 改备注 / 开关，DELETE 移除。插件按开着的域名动态注入采集脚本。
pub(super) async fn api_platform(method: Method, State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let Some(host) = store::normalize_host(body["host"].as_str().unwrap_or("")) else {
            return Err(err(StatusCode::BAD_REQUEST, "域名无效：格式如 store.weixin.qq.com，或用 *.weixin.qq.com 匹配全部子域"));
        };
        let db = app.db();
        if method == Method::DELETE {
            db.execute("DELETE FROM platforms WHERE host=?1", [&host]).map_err(ie)?;
        } else {
            // 没传的字段保持原值：开关和备注可以分别改
            let label = body["label"].as_str();
            let enabled = body["enabled"].as_bool().map(|b| b as i64);
            db.execute(
                "INSERT INTO platforms (host,label,enabled,created) VALUES (?1,COALESCE(?2,''),COALESCE(?3,1),?4)              ON CONFLICT(host) DO UPDATE SET label=COALESCE(?2,label), enabled=COALESCE(?3,enabled)",
                params![host, label, enabled, now()],
            )
            .map_err(ie)?;
            // 首日漏斗「备好采集」：主动开关 / 添加过平台
            crate::usage::hit("f:ready");
        }
        drop(db);
        reopen_later(&app);
        let db = app.db();
        Ok(j(json!({ "ok": true, "platforms": store::platform_list(&db).map_err(ie)? })))
    })
    .await
}

/// 接口开关：`{items:[{host,path}], enabled}`。关 = 记进 muted，插件不再上报；开 = 删掉。批量用于「全开 / 全关」
pub(super) async fn api_interface(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let Some(items) = body["items"].as_array() else {
            return Err(err(StatusCode::BAD_REQUEST, "items 必须是 [{host,path}] 数组"));
        };
        let on = body["enabled"].as_bool().unwrap_or(true);
        let db = app.db();
        let tx = db.unchecked_transaction().map_err(ie)?;
        for it in items {
            let (h, p) = (it["host"].as_str().unwrap_or(""), it["path"].as_str().unwrap_or(""));
            if h.is_empty() || p.is_empty() {
                return Err(err(StatusCode::BAD_REQUEST, "host / path 不能为空"));
            }
            if on {
                tx.execute("DELETE FROM muted WHERE host=?1 AND path=?2", [h, p]).map_err(ie)?;
            } else {
                tx.execute("INSERT OR IGNORE INTO muted VALUES(?1,?2,?3)", params![h, p, now()]).map_err(ie)?;
            }
        }
        tx.commit().map_err(ie)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 用户给接口填的用途：`{host, path, note}`，note 为空即删除
pub(super) async fn api_interface_note(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| body[k].as_str().unwrap_or("").trim().to_string();
        let (host, path, note) = (s("host"), s("path"), s("note"));
        if host.is_empty() || path.is_empty() {
            return Err(err(StatusCode::BAD_REQUEST, "host / path 不能为空"));
        }
        let db = app.db();
        if note.is_empty() {
            db.execute("DELETE FROM iface_notes WHERE host=?1 AND path=?2", [&host, &path]).map_err(ie)?;
        } else {
            db.execute(
                "INSERT INTO iface_notes VALUES (?1,?2,?3) ON CONFLICT(host,path) DO UPDATE SET note=excluded.note",
                [&host, &path, &note],
            )
            .map_err(ie)?;
        }
        Ok(j(json!({ "ok": true })))
    })
    .await
}

// ---------------------------------------------------------------------------
// 映射市场：只下不上。「检查更新」= 读公开仓库里的 index.json 和卡文件，不上传任何采集数据。
// ---------------------------------------------------------------------------

pub(super) const DEFAULT_REGISTRY: &str = "https://raw.githubusercontent.com/shiyue1250/nuttle-registry/main";

pub(super) async fn fetch_json(url: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let bytes = client.get(url).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("不是合法 JSON: {e}"))
}

/// 配方是 markdown，不是 JSON，单独一个取纯文本的
pub(super) async fn fetch_text(url: &str) -> Result<String, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    client.get(url).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())
}

pub(super) fn market_index(db: &rusqlite::Connection) -> Value {
    crate::registry::current_index(db)
}

pub(super) fn market_state(app: &Shared) -> R {
    let db = app.reader().map_err(ie)?;
    let index = market_index(&db);
    Ok(j(json!({
        "registry_url": store::setting(&db, "registry_url", DEFAULT_REGISTRY),
        "fetched_at": store::setting(&db, "market_fetched_at", ""),
        "source": index["source"],
        "available": index["packs"],
        // 社区包：作者在自己仓库发布、打 nuttle-pack 标签，由 registry 的 CI 发现后写进索引
        "community": index["community"].as_array().cloned().unwrap_or_default(),
        "installed": crate::registry::installed(&db).map_err(ie)?,
        // 已装成 Claude Code 技能的配方 id
        "skills": crate::skills::root().map(|r| crate::skills::installed(&r)).unwrap_or_default(),
        "skills_root": crate::skills::root().map(|r| r.to_string_lossy().into_owned()),
    })))
}

pub(super) async fn api_market(State(app): State<Shared>) -> R {
    blocking(move || market_state(&app)).await
}

pub(super) async fn api_market_refresh(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let u = body["registry_url"].as_str().map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty());
    let url = store::with_db(&app, move |db| -> Result<String, Response> {
        if let Some(u) = &u {
            store::set_setting(db, "registry_url", u).map_err(ie)?;
        }
        Ok(store::setting(db, "registry_url", DEFAULT_REGISTRY))
    })
    .await?;
    let mut idx = fetch_json(&format!("{url}/index.json"))
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("拉取索引失败（只读取 {url}/index.json，不上传任何数据）: {e}")))?;
    if !idx["packs"].is_array() {
        return Err(err(StatusCode::BAD_GATEWAY, "索引格式错误：缺少 packs 数组"));
    }
    idx["source"] = json!(url);
    blocking(move || {
        {
            let db = app.db();
            store::set_setting(&db, "market_index", &idx.to_string()).map_err(ie)?;
            store::set_setting(&db, "market_fetched_at", &now().to_string()).map_err(ie)?;
        }
        market_state(&app)
    })
    .await
}

pub(super) async fn api_market_install(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let id = body["id"].as_str().unwrap_or("").trim().to_string();
    if id.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "缺少 id"));
    }
    install_pack(&app, &id).await.map(j).map_err(|(c, m)| err(c, m))
}

/// 装一个平台包（内置快照或远端索引），装完重跑历史、同步技能。市场与平台入口共用
pub(crate) async fn install_pack(app: &Shared, id: &str) -> Result<Value, Fail> {
    let id = id.to_string();
    let i2 = id.clone();
    let index = store::with_db(app, move |db| -> Result<Value, Fail> {
        crate::registry::unpin_pack(db, &i2).map_err(fi)?;
        Ok(market_index(db))
    })
    .await?;
    let source = index["source"].as_str().unwrap_or("bundled").to_string();
    let result = if source == "bundled" {
        let i2 = id.clone();
        store::with_db(app, move |db| crate::registry::install_bundled(db, &i2)).await.map_err(fi)?.ok_or_else(|| fail(StatusCode::NOT_FOUND, "内置快照中不存在该包"))?
    } else {
        let official = index["packs"].as_array().into_iter().flatten().find(|p| p["id"] == id.as_str()).cloned();
        let community = index["community"].as_array().into_iter().flatten().find(|p| p["id"] == id.as_str()).cloned();
        let pack = official.clone().or(community).ok_or_else(|| fail(StatusCode::NOT_FOUND, "索引中不存在该包，需先「检查更新」"))?;
        if official.is_none() && crate::registry::official_ids(&index).contains(&id) {
            return Err(fail(StatusCode::CONFLICT, format!("社区包不能使用官方包的 id：{id}")));
        }
        // 社区包的文件在作者自己的仓库（jsDelivr 对应 tag），官方包在 registry
        let base = crate::registry::pack_base(&pack, &source).to_string();
        let fetch = |rel: String| {
            let base = base.clone();
            async move { fetch_json(&format!("{base}/{rel}")).await }
        };
        let plat = fetch(pack["path"].as_str().unwrap_or("").to_string()).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
        // 包里自己写的 id 必须和索引里的一致：不然社区包能顶着官方包的名字装（自检 High）
        if plat["id"].as_str() != Some(id.as_str()) {
            return Err(fail(StatusCode::CONFLICT, format!("包里的 id 和索引里的不一致：{id}")));
        }
        let mut cards = vec![];
        for c in pack["cards"].as_array().into_iter().flatten() {
            let rel = c["path"].as_str().unwrap_or("").to_string();
            cards.push(fetch(rel).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))?);
        }
        let installed = store::with_db(app, move |db| crate::registry::install_pack(db, &plat, &cards)).await.map_err(fi)?;
        // 配方正文也拉下来缓存，否则装了远端包却读不到配方全文。
        // 失败不阻断装包 —— 配方是 Agent 侧的提示模板，缺了不影响采集与提取这条主线。
        let mut recipes: Vec<(String, String)> = vec![];
        let mut failed: Vec<String> = vec![];
        for r in pack["recipes"].as_array().into_iter().flatten() {
            let (rid, rel) = (r["id"].as_str().unwrap_or(""), r["path"].as_str().unwrap_or(""));
            let Some(name) = rid.rsplit('/').next().filter(|n| !n.is_empty()) else { continue };
            if rel.is_empty() {
                continue;
            }
            match fetch_text(&format!("{base}/{rel}")).await {
                Ok(md) => recipes.push((name.to_string(), md)),
                Err(e) => {
                    crate::elog!("[nuttle] 配方 {rid} 下载失败（包已安装，配方名仍可见）: {e}");
                    failed.push(rid.to_string());
                }
            }
            // 英文版：下载失败就只有中文，取英文时回退中文
            if let Some(en) = r["locales"]["en"]["path"].as_str().filter(|p| !p.is_empty()) {
                match fetch_text(&format!("{base}/{en}")).await {
                    Ok(md) => recipes.push((format!("{name}.en"), md)),
                    Err(e) => crate::elog!("[nuttle] 配方 {rid} 英文版下载失败（取英文时回退中文）: {e}"),
                }
            }
        }
        let (a, i2) = (app.clone(), id.clone());
        let cached = tokio::task::spawn_blocking(move || crate::registry::cache_recipes(&a.data, &i2, &recipes).unwrap_or(0)).await.map_err(fi)?;
        // 记下来源：市场页据此显示「官方 / 社区」和来源仓库
        let (i2, from) = (id.clone(), json!({ "official": official.is_some(), "repo": pack["repo"], "tag": pack["tag"] }));
        store::with_db(app, move |db| {
            let mut src: store::Obj = serde_json::from_str(&store::setting(db, "installed_sources", "{}")).unwrap_or_default();
            src.insert(i2, from);
            store::set_setting(db, "installed_sources", &Value::Object(src).to_string())
        })
        .await
        .map_err(fi)?;
        let mut installed = installed;
        if let Some(o) = installed.as_object_mut() {
            o.insert("recipes_cached".into(), json!(cached));
            o.insert("recipes_failed".into(), json!(failed));
        }
        installed
    };
    // 装完对历史原始包重跑，装上就能看到实体。只重跑这个包里改动过的卡涉及的接口，不全量重跑几十万行原始记录
    let pats: Vec<String> = result["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let reparse = if pats.is_empty() {
        json!({ "reparsed_items": 0 })
    } else {
        let a = app.clone();
        tokio::task::spawn_blocking(move || store::reparse_paths_shared(&a, &pats)).await.map_err(fi)?.map_err(fi)?
    };
    let (a, i2) = (app.clone(), id.clone());
    tokio::task::spawn_blocking(move || sync_skills(&a, &i2, false)).await.map_err(fi)?;
    Ok(json!({ "result": result, "reparse": reparse }))
}

// ---------------------------------------------------------------------------
// 平台入口：编排在 platforms.rs，这里只是 HTTP 外壳，与 MCP 共用同一组函数
// ---------------------------------------------------------------------------

pub(super) fn pf(r: Result<Value, Fail>) -> R {
    r.map(j).map_err(|(c, m)| err(c, m))
}

pub(super) async fn api_platforms(State(app): State<Shared>) -> R {
    blocking(move || {
        let list = crate::platforms::list(&app).map_err(|(c, m)| err(c, m))?;
        Ok(j(json!({ "platforms": list, "approvals": crate::platforms::pending(&*app.reader().map_err(ie)?) })))
    })
    .await
}

pub(super) async fn api_platforms_install(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let parts = body["parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
    let r = crate::platforms::install(&app, body["id"].as_str().unwrap_or("").trim(), parts).await;
    // 首日漏斗「备好采集」：主动装了平台
    if r.is_ok() {
        crate::usage::hit("f:ready");
    }
    reopen_later(&app);
    pf(r)
}

pub(super) async fn api_platforms_part(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| body[k].as_str().unwrap_or("").trim().to_string();
        let r = crate::platforms::set_part(&app, &s("id"), &s("part"), body["enabled"].as_bool().unwrap_or(true));
        reopen_later(&app);
        pf(r.map(|p| json!({ "ok": true, "platform": p })))
    })
    .await
}

pub(super) async fn api_platforms_uninstall(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || pf(crate::platforms::uninstall(&app, body["id"].as_str().unwrap_or("").trim()))).await
}

pub(super) async fn api_policy(State(app): State<Shared>) -> R {
    blocking(move || {
        Ok(j(crate::platforms::policy(&app.db())))
    })
    .await
}

pub(super) async fn api_policy_set(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        pf(crate::platforms::set_policy(&app.db(), &body))
    })
    .await
}

pub(super) async fn api_approvals_decide(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let Some(id) = body["id"].as_i64() else { return Err(err(StatusCode::BAD_REQUEST, "缺少 id")) };
    // 「始终允许这个工具」：先记下工具名，以后 Bot 调它不再问，再按批准处理这一次
    if body["always"].as_bool() == Some(true) && body["approve"].as_bool() == Some(true) {
        crate::bot_chat::pi::native_approval::allow_always(&app, id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    }
    pf(crate::platforms::decide(&app, id, body["approve"].as_bool().unwrap_or(false), body["note"].as_str().unwrap_or("")).await)
}

// ---------------------------------------------------------------------------
// 插件运行时：兼容 res-downloader 插件 API v1
// ---------------------------------------------------------------------------

/// 已装插件 + 本机 res-downloader 里可导入的插件（带校验摘要，给安装确认用）
pub(super) async fn api_plugins(State(app): State<Shared>) -> R {
    Ok(j(json!({ "installed": crate::plugins::list(&app.data), "resd": crate::plugins::resd_plugins(), "bundled": crate::plugins::bundled_plugins() })))
}

/// res-downloader 扩展商店里可装的插件；refresh=1 强制联网
pub(super) async fn api_plugin_store(State(app): State<Shared>, Query(q): Q) -> R {
    let c = crate::plugin_store::index(&app.data, q.get("refresh").is_some_and(|v| v == "1")).await;
    Ok(j(json!({ "items": crate::plugin_store::entries(&c), "fetched_at": c["fetched_at"], "error": c["error"] })))
}

/// {path}：从插件文件夹安装。来源是本机 res-downloader 的插件目录时才允许 official. 前缀。
/// {store: id}：从商店下载安装，官方身份按商店仓库归属判定
pub(super) async fn api_plugin_install(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    // {bundled: id}：随应用内置的插件；{store: id}：商店
    for (k, bundled) in [("bundled", true), ("store", false)] {
        if let Some(id) = body[k].as_str() {
            let r = install_plugin(&app, id, bundled).await.map_err(|(c, m)| err(c, m))?;
            return Ok(j(json!({ "ok": true, "plugin": r })));
        }
    }
    let path = std::path::PathBuf::from(body["path"].as_str().unwrap_or("").trim());
    if !path.join("plugin.json").exists() {
        return Err(err(StatusCode::BAD_REQUEST, "该文件夹中没有 plugin.json"));
    }
    let official = crate::plugins::resd_root().is_some_and(|r| path.starts_with(r));
    blocking(move || {
        let summary = crate::plugins::install_dir(&app.db(), &app.data, &path, official).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        if let Some(id) = summary["id"].as_str() {
            backfill_later(&app, id);
        }
        reopen_later(&app);
        Ok(j(json!({ "ok": true, "plugin": summary })))
    })
    .await
}

/// 装一个内置或商店插件，装完在后台补跑。插件页与平台入口共用
pub(crate) async fn install_plugin(app: &Shared, id: &str, bundled: bool) -> Result<Value, Fail> {
    let r = if bundled {
        let (a, i2) = (app.clone(), id.to_string());
        store::with_db(app, move |db| crate::plugins::install_bundled_plugin(db, &a.data, &i2)).await.map_err(|e| fail(StatusCode::BAD_REQUEST, e))?
    } else {
        let (root, official, tmp) = crate::plugin_store::install(&app.data, id).await.map_err(|e| fail(StatusCode::BAD_GATEWAY, e))?;
        let a = app.clone();
        store::with_db(app, move |db| {
            let r = crate::plugins::install_dir(db, &a.data, &root, official);
            std::fs::remove_dir_all(&tmp).ok();
            r
        })
        .await
        .map_err(|e| fail(StatusCode::BAD_REQUEST, e))?
    };
    backfill_later(app, id);
    reopen_later(app);
    Ok(r)
}

/// 开启平台 / 插件后关掉该域名开启前建的透传连接，放阻塞线程，不在异步线程上拿库锁
pub(crate) fn reopen_later(app: &Shared) {
    let a = app.clone();
    tokio::task::spawn_blocking(move || crate::proxy::reopen_tunnels(&a.db()));
}

/// 会交回记录的插件装上 / 启用后，在后台对已采到的原始数据补跑一遍；其他插件什么也不做
pub(crate) fn backfill_later(app: &Shared, id: &str) {
    let Some(p) = crate::plugins::loaded().iter().find(|p| p.id == id && p.enabled).cloned() else { return };
    if !p.can("emit-record") && !p.can("emit-resource") {
        return;
    }
    let a = app.clone();
    tokio::task::spawn_blocking(move || match crate::plugins::backfill(|| a.db(), &p) {
        Ok(n) => crate::slog!("[nuttle] 插件 {} 补跑完成：交回 {n} 条记录", p.id),
        Err(e) => crate::elog!("[nuttle] 插件 {} 补跑失败：{e}", p.id),
    });
}

pub(super) async fn api_plugin_toggle(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let id = body["id"].as_str().unwrap_or("").trim();
        crate::plugins::set_enabled(&app.db(), &app.data, id, body["enabled"].as_bool().unwrap_or(true)).map_err(ie)?;
        backfill_later(&app, id);
        reopen_later(&app);
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_plugin_uninstall(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let id = body["id"].as_str().unwrap_or("").trim();
        let removed = crate::plugins::uninstall(&app.db(), &app.data, id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true, "removed": removed })))
    })
    .await
}

/// 关注：首页「关注的群 / 人有没有新动静」
/// 关注卡：要按每个关注的会话、作者、关键词扫内容表（0.15~0.3 s），首页每 20 秒取一次、每次关注操作后也取。
/// 数据（游标）与关注相关的设置都没变就给上次的
pub(super) static FOLLOWS: Swr = Swr::new(1);

pub(super) async fn api_follows(State(app): State<Shared>) -> R {
    // 只读连接 + 阻塞线程，不占全局库锁
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let sig: String = db
            .query_row(
                "SELECT COALESCE(group_concat(k || '=' || v, char(1)), '') FROM settings WHERE k LIKE 'follow%' OR k IN ('feishu', 'wechat_local_enabled')",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let a = app.clone();
        // 关注设置变了（关注 / 取消 / 看过，都在 sig 里）当场重算；只是进了新数据就先给上次的、后台重算，且最多 20 秒算一次：
        // 直播、微信一两秒就进一批，原来每次都当场重算（十几秒），请求排队越叠越多（实测 35 秒）
        static VER: std::sync::Mutex<(String, i64)> = std::sync::Mutex::new((String::new(), 0));
        let ver = {
            let mut g = VER.lock().unwrap_or_else(|p| p.into_inner());
            // 微信会话缓存的刷新时间算「进了新数据」，不算「设置变了」：它几乎每次请求都变，原来放在 sig 里，等于每次都当场重算（实测 2.4~7.5 秒）
            let wx: i64 = db.query_row("SELECT COALESCE(json_extract(v, '$.refreshed_at'), 0) FROM settings WHERE k = 'wechat_chats_cache'", [], |r| r.get(0)).unwrap_or(0);
            let cur = format!("{}|{wx}", data_cursor(&db));
            if g.0 != cur && now() - g.1 >= 20 {
                *g = (cur, now());
            }
            g.0.clone()
        };
        let v = FOLLOWS
            .get(&sig, &ver, 600, true, move || {
                let db = a.reader().map_err(|e| e.to_string())?;
                let mut s = crate::follows::status(&db);
                s["wechat"] = json!(crate::follows::list(&db));
                s["authors"] = json!(crate::follows::authors(&db));
                Ok(s)
            })
            .map_err(ie)?;
        Ok(j((*v).clone()))
    })
    .await
}

/// 另一台工具结果的正文（content[0].text）解成 JSON
pub(super) fn tool_json(v: &Value) -> Value {
    v["content"][0]["text"].as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Null)
}

/// 关注跨电脑：本机读不到的关注会话，问每台在线的其他电脑（它的 get_follow_updates）谁有、动静如何。
/// 只在打开关注页、点刷新时调，不轮询。回 {devices:[{id,name,online}], items:{会话 id: {device,name,summary,unread,last_time,hits,is_group}}}
pub(super) async fn api_follows_remote(State(app): State<Shared>) -> R {
    let a = app.clone();
    let want: Vec<String> = tokio::task::spawn_blocking(move || a.reader().map(|db| crate::follows::missing(&db))).await.map_err(ie)?.map_err(ie)?;
    let devs = crate::devlink::view_live(&app).await["devices"].as_array().cloned().unwrap_or_default();
    let mut asks = vec![];
    for d in devs.iter().filter(|d| !want.is_empty() && d["online"] == true) {
        let (app, id) = (app.clone(), d["id"].as_str().unwrap_or("").to_string());
        asks.push(tokio::spawn(async move { (id.clone(), crate::devlink::call(&app, &id, "get_follow_updates", json!({})).await) }));
    }
    let mut ok = std::collections::HashSet::new();
    let mut items = serde_json::Map::new();
    for t in asks {
        let Ok((id, r)) = t.await else { continue };
        let Ok((_, v)) = r else { continue };
        ok.insert(id.clone());
        for it in tool_json(&v)["items"].as_array().into_iter().flatten() {
            let u = it["id"].as_str().unwrap_or("");
            if it["source"] == "wechat" && it["missing"] != true && want.iter().any(|w| w == u) && !items.contains_key(u) {
                items.insert(u.to_string(), json!({ "device": id, "name": it["name"], "summary": it["summary"], "unread": it["unread"], "last_time": it["last_time"], "hits": it["hits"], "is_group": it["is_group"] }));
            }
        }
    }
    let devices: Vec<Value> = devs.iter().map(|d| json!({ "id": d["id"], "name": d["name"], "online": ok.contains(d["id"].as_str().unwrap_or("")) })).collect();
    Ok(j(json!({ "devices": devices, "items": items })))
}

/// 另一台电脑上的会话：取那台最近的消息，转成聊天页的格式，只读。用那台的 query_entities 按会话 id 找（旧版的 get_thread 只给最早的几条）
pub(super) async fn api_wx_remote_chat(State(app): State<Shared>, Query(q): Q) -> R {
    let (dev, u) = (q.get("device").cloned().unwrap_or_default(), q.get("username").cloned().unwrap_or_default());
    if dev.is_empty() || u.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "缺 device 或 username"));
    }
    let limit: i64 = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(500).clamp(1, 2000);
    let (_, v) = crate::devlink::call(&app, &dev, "query_entities", json!({ "platform": "wechat-local", "kind": "message", "keyword": u, "limit": limit }))
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    if v["isError"] == true {
        return Err(err(StatusCode::BAD_GATEWAY, v["content"][0]["text"].as_str().unwrap_or("对方电脑未提供").to_string()));
    }
    let r = tool_json(&v);
    let list = r.as_array().cloned().or_else(|| r["entities"].as_array().cloned()).unwrap_or_default();
    let mut msgs: Vec<Value> = list
        .iter()
        .map(|e| (e, if e["fields"].is_object() { &e["fields"] } else { e }))
        .filter(|(_, f)| f["chat_id"].as_str() == Some(u.as_str()))
        .map(|(e, f)| json!({ "id": if f["id"].is_null() { &e["id"] } else { &f["id"] }, "from": f["nickname"], "text": f["content"], "self": f["self"] == true, "time": f["create_time"] }))
        .collect();
    msgs.sort_by_key(|m| m["time"].as_i64().unwrap_or(0));
    Ok(j(json!({ "messages": msgs, "remote": true })))
}

pub(super) async fn api_follows_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    store::with_db(&app, move |db| crate::follows::set(db, &b)).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    api_follows(State(app)).await
}

/// 重新读微信会话表（约十几秒，放阻塞线程）
pub(super) async fn api_follows_refresh(State(app): State<Shared>) -> R {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        crate::follows::refresh(&a)?;
        a.reader().map(|db| crate::follows::status(&db)).map_err(|e| e.to_string())
    })
    .await
    .map_err(ie)?
    .map(j)
    .map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_follows_author(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    store::with_db(&app, move |db| crate::follows::set_author(db, &b)).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    api_follows(State(app)).await
}

pub(super) async fn api_follows_seen(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::follows::mark_seen(&app.db(), b["source"].as_str().unwrap_or(""), b["id"].as_str().unwrap_or("")).map_err(ie)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 飞书群聊：凭据与关注的群；列群、立即同步都直接调飞书接口，失败原因原样回给界面
pub(super) async fn api_mail(State(app): State<Shared>) -> R {
    blocking(move || {
        Ok(j(crate::mail::config(&*app.reader().map_err(ie)?)))
    }).await
}

pub(super) async fn api_mail_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::mail::save(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_mail_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::mail::remove(&app.db(), b["user"].as_str().unwrap_or("")).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_mail_folders(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let u = b["user"].as_str().unwrap_or("");
    crate::mail::folders(&app, u).await.map(|f| j(json!({ "folders": f }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// {user?}：只同步这一个账户；不带就同步所有开着的
pub(super) async fn api_mail_sync(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    // {user, back_days}：往前补拉
    let back = b["back_days"].as_i64().map(|d| d.clamp(1, 3650));
    Ok(j(crate::mail::sync_with(&app, false, b["user"].as_str(), back).await))
}

/// 囤囤鼠 Bot 对话：取最近的消息 / 发一句（跑到出答案或遇到要批准的调用）/ 批准或拒绝 / 清空。{lang: "en"} 让它用英文回答
/// 本机语音转写（asr_local.rs）：模型列表与下载状态、当前用哪个；{mode: local|online, model, remove?} 切换 / 删除；下载在后台跑，界面取状态看进度
pub(super) async fn api_asr_local(State(app): State<Shared>) -> R {
    blocking(move || {
        let mut v = crate::asr_local::status(&app.data);
        let db = app.db();
        v["mode"] = json!(store::setting(&db, "asr_mode", "online"));
        v["model"] = json!(store::setting(&db, "asr_local_model", "sensevoice"));
        v["live_model"] = json!(store::setting(&db, "asr_live_model", ""));
        Ok(j(v))
    }).await
}

pub(super) async fn api_asr_local_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        if b.get("live_model").is_some() && !matches!(b["live_model"].as_str(),Some(""|"xasr")){return Err(err(StatusCode::BAD_REQUEST,"不支持的实时转写模型"))}
        if let Some(id) = b["remove"].as_str() {
            crate::asr_local::remove(&app.data, id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        }
        let db = app.db();
        if let Some(m) = b["mode"].as_str().filter(|m| ["local", "online"].contains(m)) {
            store::set_setting(&db, "asr_mode", m).map_err(ie)?;
        }
        if let Some(id) = b["model"].as_str().filter(|id| crate::asr_local::MODELS.iter().any(|x| x.id == *id)) {
            store::set_setting(&db, "asr_local_model", id).map_err(ie)?;
        }
        if let Some(id)=b["live_model"].as_str(){store::set_setting(&db,"asr_live_model",id).map_err(ie)?;}
        Ok(j(json!({ "ok": true })))
    }).await
}

pub(super) async fn api_asr_local_download(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_str().unwrap_or("").to_string();
    if !crate::asr_local::MODELS.iter().any(|m| m.id == id) {
        return Err(err(StatusCode::BAD_REQUEST, "没有该模型"));
    }
    let data = app.data.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::asr_local::download(data, id.clone()).await {
            crate::elog!("[nuttle] 本机转写模型 {id} 下载失败：{e}");
        }
    });
    Ok(j(json!({ "ok": true })))
}

/// 转写一段声音（待办 ②：Bot 对话里发视频）：正文是界面解好的 16k 单声道 WAV → {text}。没配转写 400；在线转写要登录
pub(super) async fn api_asr_transcribe(State(app): State<Shared>, body: axum::body::Bytes) -> R {
    let data = app.data.clone();
    let asr = store::with_db(&app, move |db| crate::llm::asr_config(db, &data)).await.ok_or_else(|| err(StatusCode::BAD_REQUEST, "尚未配置语音转写"))?;
    if asr.local.is_none() {
    }
    let (text, _) = crate::llm::transcribe(&asr, &body).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "text": text })))
}

pub(super) async fn api_connectors(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, crate::connector::view).await))
}

pub(super) async fn api_connectors_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::connector::save(&app.db(), b["pack"].as_str().unwrap_or(""), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_connectors_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let pid = b["pack"].as_str().unwrap_or("").to_string();
    crate::connector::run_once(&app, &pid, true).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_files(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, |db| crate::files::config(db)).await))
}

pub(super) async fn api_files_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::files::save_checked(&app, &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 加一台 WebDAV 服务器：先连一次，账号密码不对 400
pub(super) async fn api_files_webdav(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let g = |k: &str| b[k].as_str().unwrap_or("").to_string();
    crate::files::add_webdav(&app, &g("url"), &g("user"), &g("password")).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_files_webdav_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::files::remove_webdav(&app.db(), b["url"].as_str().unwrap_or("")).map(j).map_err(ie)).await
}

/// {save?}：save = 选的文件夹要往里写（备份、同步）
pub(super) async fn api_files_pick(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    // 语言先读出来放掉库锁：写在同一个表达式里，库锁会一直拿到选择框关掉，这期间整个应用读不了库
    let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
    let r = tokio::task::spawn_blocking(move || crate::files::pick(en, b["save"] == true)).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    r.map(|p| j(json!({ "path": p }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_files_scan(State(app): State<Shared>) -> R {
    let a = app.clone();
    Ok(j(tokio::task::spawn_blocking(move || crate::files::scan(&a)).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?))
}

// 主库备份
pub(super) async fn api_backup(State(app): State<Shared>) -> R {
    blocking(move || crate::backup::view(&app).map(j).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))).await
}

/// {on?, dir?, keep?}
pub(super) async fn api_backup_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::backup::save(&app, &b).and_then(|_| crate::backup::view(&app)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 立即备份：在后台跑，进度看 GET
pub(super) async fn api_backup_run(State(app): State<Shared>) -> R {
    blocking(move || crate::backup::start(&app).and_then(|_| crate::backup::view(&app)).map(j).map_err(|e| err(StatusCode::CONFLICT, e))).await
}

/// {name}：解好才回话，随后重启应用换上
pub(super) async fn api_backup_restore(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let a = app.clone();
    blocking(move || crate::backup::restore(&a, b["name"].as_str().unwrap_or("")).map(|_| j(json!({}))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await?;
    relaunch_soon(None);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        crate::backup::shelve(&app.data, "应用未能重启，请退出并重新打开后再试");
    });
    Ok(j(json!({ "ok": true })))
}

/// {name}：删掉恢复之前的主库
pub(super) async fn api_backup_forget(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::backup::forget(&app, b["name"].as_str().unwrap_or("")).and_then(|_| crate::backup::view(&app)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

// 多设备同步
pub(super) async fn api_sync(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::sync::view(&app.db())))).await
}

pub(super) async fn api_sync_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::sync::save(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_sync_run(State(app): State<Shared>) -> R {
    blocking(move || {
        let r = crate::sync::run_once(&app.db);
        Ok(j(json!({ "last": r, "view": crate::sync::view(&app.db()) })))
    })
    .await
}

/// 统一对象层：不带 ref 列全部对象；?ref=topic:3 一个对象的相关对象与时间线
pub(super) async fn api_objects(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        crate::objects::ensure(&app).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let db = app.reader().map_err(ie)?;
        match q.get("ref") {
            Some(r) => crate::objects::one(&db, &app.data, r).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e)),
            None => Ok(j(crate::objects::list(&db))),
        }
    })
    .await
}

pub(super) async fn api_feishu(State(app): State<Shared>) -> R {
    blocking(move || {
        Ok(j(crate::feishu::config(&app.db())))
    })
    .await
}

pub(super) async fn api_feishu_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::feishu::save(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_feishu_chats(State(app): State<Shared>) -> R {
    crate::feishu::list_chats(&app).await.map(|c| j(json!({ "chats": c }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_feishu_sync(State(app): State<Shared>) -> R {
    crate::feishu::sync(&app).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 视频 + 评论树：platform/kind/id 指向父实体或子实体都行；也可以传 resource=<资源 id> 从「资源」页进来
/// 另一台回来的详情（XDEV01，Codex 复核）：资源编号、下载任务、相对路径的文件地址都只在那台有意义，
/// 原样交给页面会被当成本机的（播放读到本机同号的下载、下载按钮拿那台的编号建本机任务）。
/// 资源编号改名 remote_id、下载状态只留 remote_state、相对地址去掉（标 remote_file）；平台的绝对地址（CDN、封面）照留
pub(super) fn remote_media(v: &mut Value) {
    if let Some(r) = v.get_mut("resource").and_then(Value::as_object_mut) {
        if let Some(id) = r.remove("id") {
            r.insert("remote_id".into(), id);
        }
        if let Some(d) = r.remove("download") {
            r.insert("remote_state".into(), d["state"].clone());
        }
    }
    fn walk(v: &mut Value) {
        match v {
            Value::Object(o) => {
                for k in ["file_url", "preview_url"] {
                    if o.get(k).and_then(Value::as_str).is_some_and(|u| u.starts_with('/')) {
                        o.remove(k);
                        o.insert("remote_file".into(), json!(true));
                    }
                }
                o.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(v);
}

/// Local list reader. Do not expand a selected message to the entire chat or adopt a missing cache entry.
fn read_local_record(app:&Shared,p:&str,k:&str,id:&str,skip:&[&str]) -> R {
    if [p,k,id].iter().any(|s|s.trim().is_empty()) {return Err(err(StatusCode::BAD_REQUEST,"缺少原文标识"));}
    let db = app.reader().map_err(ie)?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    let row = crate::threads::reader_record(&tx,p,k,id).map_err(ie)?
        .ok_or_else(||err(StatusCode::NOT_FOUND,"原文已不可用"))?;
    let links = crate::work::record_matches(&tx,p,k,id,&row.item).map_err(ie)?;
    let context = if k!="message" || row.read_position().is_none() {
        json!([])
    } else if skip.contains(&"reader_context") {
        Value::Null
    } else {
        crate::threads::reader_context(&tx,p,id,&row).map_err(ie)?
    };
    tx.commit().map_err(ie)?;
    drop(db);
    let mut out = if k=="message" {
        json!({"platform":p,"kind":k,"id":id,"item":row.item,"children":[]})
    } else {
        let mut detail = crate::threads::thread_skip(app,p,k,id,skip,None).map_err(|e|err(StatusCode::NOT_FOUND,e))?;
        // A comment's original is the comment, rather than the parent article.
        if detail["id"]!=id || detail["kind"]!=k {
            detail=json!({"platform":p,"kind":k,"id":id,"item":row.item,"children":[]});
        }
        detail
    };
    out["reader"]=json!({"revision":row.revision,"context":context,"links":links,"can_register":!row.text.is_empty()});
    Ok(j(out))
}

fn registered_rows(db:&rusqlite::Connection,items:&mut [Obj])->rusqlite::Result<()> {
    let key = |it:&Obj| {
        let field=|k:&str| it.get(k).and_then(Value::as_str).unwrap_or("");
        crate::work::record_key(field("__platform"),field("__kind"),field("__id"))
    };
    let refs:Vec<_> = items.iter().map(key).collect();
    let mut st=db.prepare("SELECT DISTINCT e.platform,e.ref_id FROM work_events e JOIN work_items i ON i.id=e.item_id
        WHERE i.dismissed=0 AND e.applied=1 AND e.platform IS NOT NULL AND e.quote<>'' AND e.ref_id IN (SELECT json_extract(value,'$[1]') FROM json_each(?1))")?;
    let hits=st.query_map([json!(refs).to_string()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    for (it,reference) in items.iter_mut().zip(refs) {
        it.insert("__registered".into(),json!(hits.contains(&reference)));
    }
    Ok(())
}

pub(super) async fn api_thread(State(app): State<Shared>, Query(q): Q) -> R {
    let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("").to_string();
    let rid = q.get("resource").and_then(|r| r.parse::<i64>().ok());
    let (platform, kind, id) = (g("platform"), g("kind"), g("id"));
    // 同步来的成品 / 知识出处，原文在采到它的那台（双机实测）：带 device 就经设备互访去那台读，用那台给本机的只读权限
    let device = g("device");
    if !device.is_empty() {
        let (_, r) = crate::devlink::call(&app, &device, "get_thread", json!({ "platform": platform, "kind": kind, "id": id }))
            .await
            .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("原文在另一台电脑上，无法读取：{e}")))?;
        let text = r["content"][0]["text"].as_str().unwrap_or("");
        if r["isError"] == true {
            return Err(err(StatusCode::BAD_GATEWAY, format!("原文在另一台电脑上，无法读取：{text}")));
        }
        let mut v: Value = serde_json::from_str(text).map_err(|_| err(StatusCode::BAD_GATEWAY, "另一台电脑回的不是详情"))?;
        if v["error"].is_string() {
            return Err(err(StatusCode::NOT_FOUND, v["error"].as_str().unwrap_or("").to_string()));
        }
        remote_media(&mut v);
        v["device"] = json!(device);
        return Ok(j(v));
    }
    let reader = g("reader")=="1" && rid.is_none();
    let skip = g("skip");
    let newer = q.get("newer").and_then(|n| n.parse::<i64>().ok());   // 只要这之后新进来 / 更新过的子实体（秒）   // 只给条数的子实体类型，逗号分隔（直播详情的评论 / 进场切到页签才取）
    tokio::task::spawn_blocking(move || {
        let (platform, kind, id) = match rid {
            Some(rid) => crate::threads::entity_for_resource(&app, rid).ok_or_else(|| err(StatusCode::NOT_FOUND, "该资源暂无对应的视频数据（需要「视频号完整数据」插件）"))?,
            None => (platform, kind, id),
        };
        let skip: Vec<&str> = skip.split(',').filter(|k| !k.is_empty()).collect();
        if reader { return read_local_record(&app,&platform,&kind,&id,&skip); }
        crate::threads::thread_skip(&app, &platform, &kind, &id, &skip, newer).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))
    })
    .await
    .map_err(ie)?
}

// ---------------------------------------------------------------------------
// 下载管理：任务入库，下载页统一查看、打开、重试、删除
// ---------------------------------------------------------------------------

/// 任务列表：state = active / done / failed / album（小红书专辑）/ 空；附各状态条数与当前下载目录。
/// 回带 state：扩展比应用新时，旧应用不认得 album、会给出全部任务，扩展靠它分辨
pub(super) async fn api_downloads(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let state = q.get("state").map(String::as_str).unwrap_or("");
        let limit = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(500);
        let db = app.reader().map_err(ie)?;
        let mut v = crate::downloads::list(&db, state, limit).map_err(ie)?;
        v["dir"] = json!(crate::downloads::dir(&app.data, &db).to_string_lossy());
        v["paused"] = json!(crate::downloads::paused());
        v["state"] = json!(state);
        Ok(j(v))
    })
    .await
}

/// 下载：{resource_id} 一条；{resource_ids:[…]} 一批；{source, author?, keyword?} 当前筛选结果全部（最多 1000 条）。
/// 按插件的下载计划下载，需要时跑插件自带的解密，存到下载目录 / <平台>/；同时最多 3 个在下，其余排队
pub(super) async fn api_download_start(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    if let Some(value) = body.get("paused") {
        let pause = value.as_bool().filter(|_| body.as_object().is_some_and(|o| o.len() == 1))
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "只传 paused 布尔值，不可同时创建任务"))?;
        return blocking(move || {
            crate::downloads::set_paused(pause);
            Ok(j(json!({ "ok": true, "paused": pause })))
        }).await;
    }
    if let Some(rid) = body["resource_id"].as_i64() {
        let job = crate::downloads::start(&app, rid).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        return Ok(j(json!({ "ok": true, "download": job })));
    }
    let ids: Vec<i64> = if let Some(a) = body["resource_ids"].as_array() {
        a.iter().filter_map(Value::as_i64).collect()
    } else if let Some(src) = body["source"].as_str() {
        let (filters, src, kw) = (store::parse_filters(&body["filters"].to_string()), src.to_string(), body["keyword"].as_str().unwrap_or("").to_string());
        let set = source_set(&app, &src);
        store::with_reader(&app, move |db| download_ids(db, &src, &set, &filters, &kw)).await.map_err(ie)?.map_err(ie)?
    } else {
        return Err(err(StatusCode::BAD_REQUEST, "缺少 resource_id / resource_ids / source"));
    };
    // started 照旧是「受理」总数（新加入 + 已有）；另按资源编号分开：added 新加入、existing 本来就有的任务（带当时状态）、failed 失败
    let (mut started, mut added, mut existing, mut failed) = (0, vec![], vec![], vec![]);
    for rid in ids {
        let had = crate::store::with_db(&app, move |db| crate::downloads::usable(db, rid).is_some()).await;
        match crate::downloads::start(&app, rid).await {
            Ok(v) => {
                started += 1;
                // 文件早就在、之前没登记过的：start 当场登记成已完成，也算已有
                if had || v["state"] == "done" { existing.push(json!({ "id": rid, "state": v["state"] })) } else { added.push(rid) }
            }
            Err(e) => failed.push(json!({ "id": rid, "error": e })),
        }
    }
    Ok(j(json!({ "ok": true, "started": started, "added": added, "existing": existing, "failed": failed })))
}

/// 规则名 → 市场卡 id（取卡的显示名、列顺序、对应资源）
pub(super) fn source_cards(db: &rusqlite::Connection) -> std::collections::HashMap<String, String> {
    store::mapping_list(db)
        .unwrap_or_default()
        .iter()
        .map(|m| (m.get("pattern").and_then(Value::as_str).unwrap_or("").to_string(), store::mapping_meta(m).2))
        .filter(|(_, c)| !c.is_empty())
        .collect()
}

/// 资源来源的列 → SQL 表达式（排序、筛选、取值共用）
pub(super) fn res_expr(field: &str) -> Option<&'static str> {
    Some(match field {
        "title" => "title",
        "author" => "json_extract(data, '$.metadata.author')",
        "duration_s" => "COALESCE(json_extract(data, '$.metadata.durationMillis') / 1000, json_extract(data, '$.metadata.duration'))",
        "kind" => "kind",
        "last_seen" => "last_seen",
        _ => return None,
    })
}

/// 表头某一列的取值与条数：source、field、filters（其他列的筛选）
pub(super) async fn api_field_values(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
        let (src, field, kw) = (get("source"), get("field"), get("q").trim());
        let filters = store::parse_filters(get("filters"));
        let db = app.reader().map_err(ie)?;
        let values = if let Some(plugin) = src.strip_prefix("resource:") {
            let Some(expr) = res_expr(field) else { return Ok(j(json!({ "values": [] }))) };
            let others: Vec<store::Filt> = filters.into_iter().filter(|f| f.field != field).collect();
            let (mut w, mut args) = resource_filter(plugin, "", &others);
            if !kw.is_empty() {
                w += &format!(" AND CAST({expr} AS TEXT) LIKE ? ESCAPE '\\'");
                args.push(Sql::Text(like(kw)));
            }
            rows(&db, &format!("SELECT {expr} AS value, COUNT(*) AS n FROM resources{w} AND {expr} IS NOT NULL AND CAST({expr} AS TEXT) <> '' GROUP BY value ORDER BY n DESC LIMIT 50"), rusqlite::params_from_iter(args)).map_err(ie)?
        } else if field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !field.is_empty() {
            store::entity_field_values(&db, &view_set(&app, src), field, &filters, kw).map_err(ie)?
        } else {
            vec![]
        };
        Ok(j(json!({ "values": values })))
    })
    .await
}

/// 资源来源的筛选：插件、标题关键词、表头筛选
pub(super) fn resource_filter(plugin: &str, keyword: &str, filters: &[store::Filt]) -> (String, Vec<rusqlite::types::Value>) {
    let (mut w, mut args) = (" WHERE plugin = ?".to_string(), vec![rusqlite::types::Value::Text(plugin.into())]);
    if !keyword.is_empty() {
        w += " AND title LIKE ? ESCAPE '\\'";
        args.push(rusqlite::types::Value::Text(like(keyword)));
    }
    for f in filters {
        if let Some(expr) = res_expr(&f.field) {
            store::push_filter(expr, f, &mut w, &mut args);
        }
    }
    (w, args)
}

/// 实体行对应的资源 id（卡的 resource 声明：资源字段 = 实体字段，目前按标题）
/// 当前筛选结果对应的全部资源 id（批量下载用，最多 1000 条）
pub(super) fn download_ids(db: &rusqlite::Connection, src: &str, set: &str, filters: &[store::Filt], keyword: &str) -> rusqlite::Result<Vec<i64>> {
    if let Some(plugin) = src.strip_prefix("resource:") {
        let (w, args) = resource_filter(plugin, keyword, filters);
        let mut st = db.prepare(&format!("SELECT id FROM resources{w} ORDER BY last_seen DESC LIMIT 1000"))?;
        return st.query_map(rusqlite::params_from_iter(args), |r| r.get(0))?.collect();
    }
    let cards = source_cards(db);
    let Some(spec) = cards.get(src).and_then(|c| crate::registry::bundled_card(c)).map(|c| c["resource"].clone()).filter(|r| r.is_object()) else {
        return Ok(vec![]);
    };
    let ents = store::query_entities_by(db, "", "", set, keyword, "", filters, "", true, 1000, 0)?;
    let fields: Vec<&Value> = ents.iter().map(|e| e.get("fields").unwrap_or(&Value::Null)).collect();
    Ok(crate::threads::resource_ids(db, &spec, &fields).into_iter().flatten().collect())
}

/// {id, video}：再下一次；video 只对小红书专辑有用 = 视频笔记连视频一起下
pub(super) async fn api_download_retry(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let did = body["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    let rid = store::with_db(&app, move |db| crate::downloads::get(db, did)).await.and_then(|j| j["resource_id"].as_i64()).ok_or_else(|| err(StatusCode::NOT_FOUND, "该下载任务不存在"))?;
    if body["video"].as_bool() == Some(true) {
        store::with_db(&app, move |db| crate::xhs_album::want_video(db, rid)).await.map_err(ie)?;
    }
    let job = crate::downloads::start(&app, rid).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "ok": true, "download": job })))
}

/// {id, delete_file}：删记录；delete_file 时连文件一起删
pub(super) async fn api_download_delete(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let did = body["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || {
        let removed = crate::downloads::delete(&app, did, body["delete_file"].as_bool().unwrap_or(false)).map_err(|e| err(StatusCode::CONFLICT, e))?;
        Ok(j(json!({ "ok": true, "removed": removed })))
    })
    .await
}

/// 粘贴链接下载：{url, preview:true} 只读预览；{url} 确认后建资源、排进下载。
pub(super) async fn api_download_link(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    if let Some(value) = body.get("preview") {
        if value.as_bool().ok_or_else(|| err(StatusCode::BAD_REQUEST, "preview 必须是布尔值"))? {
            let preview = crate::ytdlp::preview_link(&app, body["url"].as_str().unwrap_or("")).await
                .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            return Ok(j(json!({ "ok": true, "preview": preview })));
        }
    }
    let job = crate::ytdlp::add_link(&app, body["url"].as_str().unwrap_or(""), body["title"].as_str().unwrap_or("")).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "ok": true, "download": job })))
}

/// 视频下载组件：状态；POST = 装上或更新到最新
pub(super) async fn api_components(State(app): State<Shared>) -> R {
    Ok(j(crate::ytdlp::status(&app.data)))
}

pub(super) async fn api_components_update(State(app): State<Shared>) -> R {
    let st = crate::ytdlp::update(&app).await.map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    Ok(j(st))
}

pub(super) async fn api_download_clear(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        // {queued: true} 取消所有排队中的；默认清理已结束的
        let db = app.db();
        let n = if body["queued"].as_bool() == Some(true) { crate::downloads::clear_queued(&db) } else { crate::downloads::clear_finished(&db) }.map_err(ie)?;
        Ok(j(json!({ "ok": true, "removed": n })))
    })
    .await
}

/// {id, folder}：用系统默认程序打开下载好的文件，或在文件夹里选中它；{dir: true} 打开下载目录。
/// 只认任务记录里的路径，不接受任意路径
pub(super) async fn api_download_open(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        if body["dir"].as_bool() == Some(true) {
            let d = crate::downloads::dir(&app.data, &app.db());
            std::fs::create_dir_all(&d).map_err(ie)?;
            open_path(&d, false).map_err(ie)?;
            return Ok(j(json!({ "ok": true })));
        }
        let did = body["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
        let path = crate::downloads::get(&app.db(), did).and_then(|j| j["path"].as_str().map(PathBuf::from)).ok_or_else(|| err(StatusCode::NOT_FOUND, "该下载任务不存在"))?;
        let folder = body["folder"].as_bool().unwrap_or(false);
        if !path.exists() {
            // 文件没了：打开所在目录（如果还在）
            let parent = path.parent().map(Path::to_path_buf).filter(|p| p.exists()).ok_or_else(|| err(StatusCode::NOT_FOUND, "文件已经不在了"))?;
            open_path(&parent, false).map_err(ie)?;
            return Err(err(StatusCode::NOT_FOUND, "文件已经不在了，已打开它原来所在的目录"));
        }
        open_path(&path, folder).map_err(ie)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 下载好的文件（支持 Range，播放器能拖动）；按任务 id 取，只给记录里的文件
pub(super) async fn api_download_file(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> axum::response::Response {
    use axum::response::IntoResponse;
    use tower::ServiceExt;
    let did = q.get("id").and_then(|i| i.parse::<i64>().ok());
    let path = store::with_db(&app, move |db| did.and_then(|did| crate::downloads::get(db, did)))
        .await
        .filter(|j| j["state"] == "done")
        .and_then(|j| j["path"].as_str().map(PathBuf::from))
        .filter(|p| p.is_file());
    let Some(path) = path else { return (StatusCode::NOT_FOUND, "not found").into_response() };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

// ---------------------------------------------------------------------------
// 系统代理采集：状态只读缓存；证书与系统代理只在用户点击时改
// ---------------------------------------------------------------------------

pub(super) async fn api_proxy(State(app): State<Shared>) -> R {
    Ok(j(app.proxy.lock().unwrap_or_else(|p| p.into_inner()).clone()))
}

/// {install: true|false}：装进 / 移出当前用户的受信任根证书库（Windows 会弹窗确认）
pub(super) async fn api_proxy_cert(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let install = body["install"].as_bool().unwrap_or(true);
    let a = app.clone();
    tokio::task::spawn_blocking(move || crate::proxy::set_cert(&a, install))
        .await
        .map_err(ie)?
        .map_err(|e| err(StatusCode::CONFLICT, e))?;
    // 首日漏斗「备好采集」：装好采集证书
    if install {
        crate::usage::hit("f:ready");
    }
    api_proxy(State(app)).await
}

/// {on: true|false}：开 / 关系统代理。开之前记下原值，关时还原
/// 采集总开关 {on}：暂停 / 恢复采集，同时关 / 开系统代理（证书已装时）
pub(super) async fn api_capture(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let on = body["on"].as_bool().unwrap_or(true);
    let a = app.clone();
    tokio::task::spawn_blocking(move || crate::proxy::set_capture(&a, on))
        .await
        .map_err(ie)?
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    api_proxy(State(app)).await
}

pub(super) async fn api_proxy_system(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let on = body["on"].as_bool().unwrap_or(false);
    // 记住用户的选择：退出时会关掉系统代理，下次启动按这个恢复（lib.rs）
    let a = app.clone();
    crate::netguard::reset(&app);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        store::set_setting(&a.db(), "proxy_system_want", if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
        crate::proxy::set_system(&a, on)
    })
        .await
        .map_err(ie)?
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    api_proxy(State(app)).await
}

pub(super) async fn api_recipe(State(app): State<Shared>, Query(q): Q) -> R {
    let id = q.get("id").map(String::as_str).unwrap_or("");
    let en = q.get("lang").map(String::as_str) == Some("en");
    match crate::registry::recipe(&app.data, id, en) {
        Some((title, md, source, lang)) => Ok(j(json!({ "id": id, "title": title, "markdown": md, "source": source, "lang": lang }))),
        // id 非法与不存在一律同一个回答：不把校验规则透露给调用方
        None => Err(err(StatusCode::NOT_FOUND, "该配方不存在")),
    }
}

pub(super) async fn api_market_uninstall(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let id = body["id"].as_str().unwrap_or("").trim();
        if id.is_empty() {
            return Err(err(StatusCode::BAD_REQUEST, "缺少 id"));
        }
        uninstall_pack(&app, id).map(j).map_err(|(c, m)| err(c, m))
    })
    .await
}

/// 卸一个平台包，连同配方缓存与装成的技能。市场与平台入口共用
pub(crate) fn uninstall_pack(app: &Shared, id: &str) -> Result<Value, Fail> {
    let out = crate::registry::uninstall_pack(&app.db(), id).map_err(fi)?;
    // 配方缓存跟着包走：卸了就删，否则 list_recipes 还会列出已卸载包的配方；装成的技能也一起删
    crate::registry::drop_cached_recipes(&app.data, id);
    sync_skills(app, id, true);
    Ok(out)
}

/// 内置的商店版 .crx 读得出版本号（注册表 version 必须和包内一致，Chrome 才装）；编号在扩展来源白名单里
#[cfg(test)]
#[test]
pub(super) fn store_crx_readable() {
    assert!(crx_version(EXT_STORE_CRX).is_some_and(|v| !v.is_empty()));
    assert!(EXT_ORIGINS.contains(&format!("chrome-extension://{EXT_STORE_ID}").as_str()));
}

#[cfg(test)]
#[test]
pub(super) fn ext_groups_merge_same_site() {
    let h = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let g = ext_groups(&h(&["*.xiaohongshu.com", "www.xiaohongshu.com", "movie.douban.com", "*.douban.com", "api.bilibili.com", "www.bilibili.com", "*.reddit.com"]));
    assert_eq!((g["*.xiaohongshu.com"].as_str(), g["www.xiaohongshu.com"].as_str()), (Some("xiaohongshu"), Some("xiaohongshu")), "自己加的子域名并进同主域名的平台包");
    assert_eq!(g["movie.douban.com"], g["*.douban.com"]);
    assert_eq!(g["api.bilibili.com"], g["www.bilibili.com"]);
    assert_ne!(g["*.reddit.com"], g["*.douban.com"]);
}

/// 导入微信「转发到其他应用」导出的 ZIP 或 聊天记录.txt：正文就是文件本身，文件名放在 x-file-name（URL 编码）
pub(super) async fn api_wechat_chat_import(State(app): State<Shared>, headers: HeaderMap, body: axum::body::Bytes) -> R {
    let name = headers.get("x-file-name").and_then(|v| v.to_str().ok()).map(|s| urlencoding_decode(s)).unwrap_or_default();
    let open = headers.contains_key("x-open");
    let r = tokio::task::spawn_blocking(move || crate::wechat_chat::import(&app, &body, &name)).await.map_err(ie)?;
    let v = r.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    // 从微信转发过来的：把窗口叫到前台，控制台下次轮询时打开这段聊天
    if open {
        *OPEN.lock().unwrap() = Some(json!({ "platform": v["platform"], "kind": v["kind"], "id": v["id"] }));
        crate::win::show_main();
    }
    Ok(j(v))
}

/// 聊天记录详情要的：「我」是谁、可合并的其他聊天
pub(super) async fn api_wechat_chat_info(State(app): State<Shared>) -> R {
    blocking(move || {
        let db = app.db();
        let d = crate::wechat_chat::decisions(&db);
        let chats = rows(
            &db,
            "SELECT id, json_extract(data,'$.title') AS title, json_extract(data,'$.participants') AS participants, json_extract(data,'$.message_count') AS message_count,          json_extract(data,'$.start_time') AS start_time, json_extract(data,'$.end_time') AS end_time, json_array_length(json_extract(data,'$.files')) AS files          FROM entities WHERE platform='wechat-chat' AND kind='chat' ORDER BY json_extract(data,'$.end_time') DESC",
            [],
        )
        .map_err(ie)?;
        Ok(j(json!({ "self": d.me, "manual": d.merge.values().collect::<std::collections::BTreeSet<_>>(), "chats": chats })))
    })
    .await
}

pub(super) async fn wc_run(app: Shared, f: impl FnOnce(&Shared) -> Result<(), String> + Send + 'static) -> R {
    tokio::task::spawn_blocking(move || f(&app)).await.map_err(ie)?.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "ok": true })))
}

pub(super) async fn api_wechat_chat_merge(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (from, into) = (b["from"].as_str().unwrap_or("").to_string(), b["into"].as_str().unwrap_or("").to_string());
    let v = tokio::task::spawn_blocking(move || crate::wechat_chat::merge(&app, &from, &into)).await.map_err(ie)?.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(v))
}

pub(super) async fn api_wechat_chat_unmerge(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let into = b["into"].as_str().unwrap_or("").to_string();
    let undo = b["undo"].as_object().cloned().unwrap_or_default();
    wc_run(app, move |a| crate::wechat_chat::unmerge(a, &into, &undo)).await
}

pub(super) async fn api_wechat_chat_split(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let chat = b["chat"].as_str().unwrap_or("").to_string();
    wc_run(app, move |a| crate::wechat_chat::split(a, &chat)).await
}

pub(super) async fn api_wechat_chat_name(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (chat, name) = (b["chat"].as_str().unwrap_or("").to_string(), b["name"].as_str().unwrap_or("").to_string());
    wc_run(app, move |a| crate::wechat_chat::rename(a, &chat, &name)).await
}

pub(super) async fn api_wechat_chat_self(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let names: Vec<String> = b["names"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    wc_run(app, move |a| crate::wechat_chat::set_self(a, &names)).await
}

/// 反馈：诊断信息预览 —— 界面先给用户看，勾选了才随反馈发出
// 微信本地库：收藏 + 聊天记录。只读本地加密库，密钥由用户粘贴，不碰微信。默认关闭。
pub(super) async fn api_wechat_local_status(State(app): State<Shared>) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        Ok(j(json!({
            // 两个模块任一开着（旧插件卡「同步」一行用）；关之前给人看会删多少
            "enabled": crate::wechat_local::chats_on(&db) || crate::wechat_local::fav_on(&db),
            "chats": crate::wechat_local::chats_on(&db), "favorites": crate::wechat_local::fav_on(&db),
            "stored": crate::wechat_local::stored_chats(&db),
            "linked_quotes": crate::wechat_local::linked_quotes(&db).map_err(ie)?,
            "dir": store::setting(&db, "wechat_local_dir", ""),
            "platform": if cfg!(windows) { "windows" } else { "unsupported" },
            "last_sync": store::setting(&db, "wechat_local_last_sync", ""),
            "key_saved": serde_json::from_str::<Value>(&store::setting(&db, "wechat_local_key_saved", "")).unwrap_or(Value::Null),
            // 最近一次读取失败的原因：平台卡显示；成功一次就清掉
            "last_error": crate::wechat_local::last_error(&db),
            // FDA 失效（macOS）：平台卡「读取失败」后给「去授权」入口
            "fda_missing": crate::wechat_local::fda_missing(),
        })))
    })
    .await
}

/// 用户自己选微信数据目录（db_storage）；空 = 回到自动查找
pub(super) async fn api_wechat_local_dir(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let d = body["dir"].as_str().unwrap_or("").trim().to_string();
    let dir = if d.is_empty() {
        String::new()
    } else {
        crate::wechat_local::check_dir(&d).ok_or_else(|| err(StatusCode::BAD_REQUEST, format!("此处不是微信的数据目录，请选择 {}（{d}）", if cfg!(windows) { "xwechat_files\\<wxid>\\db_storage" } else { "xwechat_files/<wxid>/db_storage" })))?
    };
    let db = app.db();
    let tx = db.unchecked_transaction().map_err(ie)?;
    if store::setting(&tx, "wechat_local_dir", "") != dir {
        store::set_setting(&tx, "wechat_chats_cache", "").map_err(ie)?;
        store::set_setting(&tx, "wechat_local_dir", &dir).map_err(ie)?;
    }
    tx.commit().map_err(ie)?;
    Ok(j(json!({ "ok": true, "dir": dir })))
}

// Store state can change after the chat list was cached. Do not persist this
// decoration or return entries outside the already authorized list.
fn wx_chat_status(db: &rusqlite::Connection, mut data: Value) -> R {
    if let Some(chats) = data["chats"].as_array_mut() {
        let mut query = db
            .prepare(
                "SELECT id, CAST(json_extract(data,'$.message_count') AS INTEGER)
             FROM entities WHERE platform='wechat-local' AND kind='chat'",
            )
            .map_err(ie)?;
        let counts = query
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?)))
            .map_err(ie)?
            .collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(ie)?;
        for chat in chats {
            if let Some(name) = chat["username"].as_str() {
                let count = counts.get(name);
                chat["imported"] = json!(count.is_some());
                chat["message_count"] = json!(count.copied().flatten());
            }
        }
    }
    Ok(j(data))
}

/// 列出所有聊天会话。默认返回缓存；?refresh=1 才刷新会话列表。
pub(super) async fn api_wechat_local_chats(State(app): State<Shared>, Query(q): Q) -> R {
    let refresh = q.get("refresh").map(|v| v == "1").unwrap_or(false);
    let generation = {
        let db = app.reader().map_err(ie)?;
        let current = crate::wechat_local::chat_access(&db).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        if !refresh {
            let cached = store::setting(&db, "wechat_chats_cache", "");
            if let Ok(v) = serde_json::from_str::<Value>(&cached) {
                return wx_chat_status(&db, v);
            }
        }
        current
    };
    let r = tokio::task::spawn_blocking({
        let app = app.clone();
        move || {
            let dir = store::setting(&app.db(), "wechat_local_dir", "");
            let dir_opt = (!dir.is_empty()).then_some(dir.as_str());
            crate::wechat_local::chats(dir_opt, &app.data.join("wechat-tmp"))
        }
    })
    .await
    .map_err(ie)?;
    let body = r.as_ref().map(Value::to_string).unwrap_or_default();   // 几百 KB，先拼好再拿库锁
    let r = {
        let db = app.db();
        crate::wechat_local::check_chat_access(&db, generation).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        crate::wechat_local::note(&db, "chats", &r);
        let r = r.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        store::set_setting(&db, "wechat_chats_cache", &body).map_err(ie)?;
        r
    };
    wx_chat_status(&*app.reader().map_err(ie)?, r)
}

/// 查看单个会话的消息（对话框用，带「我/对方」标记）。首次解密后缓存到文件，再看秒开；?refresh=1 重读。
/// ?limit=2000 默认最近 2000 条，?limit=all 全部（解密所有分片、慢）。
pub(super) async fn api_wechat_local_chat(State(app): State<Shared>, Query(q): Q) -> R {
    let generation = crate::wechat_local::chat_access(&*app.reader().map_err(ie)?).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let username = q.get("username").cloned().unwrap_or_default();
    if username.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "缺少 username"));
    }
    let refresh = q.get("refresh").map(|v| v == "1").unwrap_or(false);
    let limit: usize = match q.get("limit").map(String::as_str) {
        Some("all") => 1_000_000,
        Some(n) => n.parse().unwrap_or(2000),
        None => 2000,
    };
    let r = tokio::task::spawn_blocking({
        let app = app.clone();
        move || {
            let dir = app.read(|db| store::setting(db, "wechat_local_dir", ""));
            let dir = (!dir.is_empty()).then_some(dir.as_str());
            // 存着的先给；旧了已经在后台重读，界面见到 updating 过一会儿再来取
            if !refresh {
                if let Some(v) = crate::wechat_local::chat_saved(&app.data, dir, &username, limit)? {
                    return Ok(v);
                }
            }
            crate::wechat_local::chat_cached(&app.data, dir, &username, limit, refresh)
        }
    })
    .await
    .map_err(ie)?
    .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    // 从原话跳回群里那一句：只给那句往前 30 条到现在，不把几万条全送给界面
    let mut r = r;
    if let Some(since) = q.get("since").and_then(|s| s.parse::<i64>().ok()) {
        if let Some(m) = r["messages"].as_array_mut() {
            let i = m.iter().position(|x| x["ts"].as_i64().unwrap_or(0) >= since).unwrap_or(m.len()).saturating_sub(30);
            m.drain(..i);
            r["count"] = json!(m.len());
        }
    }
    msg_ids(&mut r);
    crate::wx_collect::mark_missing(&*app.reader().map_err(ie)?, &mut r);
    crate::wechat_local::check_chat_access(&*app.reader().map_err(ie)?, generation).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(r))
}

/// 每条带上编号：悬停复制给 AI，和存进库里的是同一个
pub(crate) fn msg_ids(r: &mut Value) {
    let u = r["username"].as_str().unwrap_or_default().to_string();
    if let Some(m) = r["messages"].as_array_mut() {
        for x in m.iter_mut().filter(|x| x["system"] != true) {
            if !x["id"].is_string() {x["id"] = json!(crate::wechat_local::default_message_id(&u,x));}
        }
    }
}

/// 聊天媒体每次取当前授权。库忙时让阻塞线程等，不在异步工作线程排队，也不沿用旧目录。
#[derive(PartialEq)]
struct ChatMedia {
    dir: String,
    generation: i64,
}

impl ChatMedia {
    fn read(db: &rusqlite::Connection) -> Option<Self> {
        let generation = crate::wechat_local::chat_access(db).ok()?;
        Some(Self { dir: store::setting(db, "wechat_local_dir", ""), generation })
    }

    async fn current(app: &Shared) -> Option<Self> {
        if let Some(db) = app.try_db() {
            return Self::read(&db);
        }
        let app = app.clone();
        tokio::task::spawn_blocking(move || Self::read(&app.db())).await.ok().flatten()
    }

    async fn valid(&self, app: &Shared) -> bool {
        Self::current(app).await.as_ref() == Some(self)
    }

    fn transcript(&self, data: &std::path::Path, id: i64) -> std::path::PathBuf {
        let dir = data.join("wechat-chat-cache").join("voice");
        let dir = if self.generation == 0 { dir } else { dir.join(self.generation.to_string()) };
        dir.join(format!("{id}.txt"))
    }
}

#[cfg(test)]
#[tokio::test]
async fn chat_revocation_invalidates_media_and_cached_transcripts() {
    let dir = std::env::temp_dir().join(format!("nuttle-media-grant-{}", hex::encode(crate::carry::random::<12>())));
    std::fs::create_dir(&dir).unwrap();
    let _cleanup = crate::store::TempDir(dir.clone());
    let app = std::sync::Arc::new(crate::store::open(dir.clone()).unwrap());
    assert!(ChatMedia::current(&app).await.is_none());
    crate::wechat_local::set_enabled(&app.db(), &dir, "chats", true).unwrap();
    let first = ChatMedia::current(&app).await.unwrap();
    assert_eq!(first.transcript(&dir, 8), dir.join("wechat-chat-cache/voice/8.txt"));
    crate::wechat_local::set_enabled(&app.db(), &dir, "chats", false).unwrap();
    assert!(!first.valid(&app).await);
    crate::wechat_local::set_enabled(&app.db(), &dir, "chats", true).unwrap();
    let newer = ChatMedia::current(&app).await.unwrap();
    assert!(newer.valid(&app).await);
    assert!(!first.valid(&app).await);
    assert_ne!(first.transcript(&dir, 8), newer.transcript(&dir, 8));
}

/// 聊天里的图片：现场解开微信存的 .dat 给界面显示。不留明文：不写盘，也不让 WebView 缓存
pub(super) async fn api_wechat_local_img(State(app): State<Shared>, Query(q): Q) -> Response {
    // 收藏的本机缓存：开着「收藏」就能看
    if let Some(f) = q.get("fav").cloned() {
        let dir = { let db = app.db(); crate::wechat_local::fav_on(&db).then(|| store::setting(&db, "wechat_local_dir", "")) };
        let Some(dir) = dir else { return (StatusCode::NOT_FOUND, "微信收藏未开启").into_response() };
        return match tokio::task::spawn_blocking(move || crate::wechat_local::fav_image((!dir.is_empty()).then_some(dir.as_str()), &f)).await {
            Ok(Ok((b, ct))) => ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-store")], b).into_response(),
            Ok(Err(e)) => (StatusCode::NOT_FOUND, e).into_response(),
            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };
    }
    let Some(access) = ChatMedia::current(&app).await else { return (StatusCode::NOT_FOUND, "微信本地数据未开启").into_response() };
    let dir = access.dir.clone();
    let (u, md5, hd) = (q.get("u").cloned().unwrap_or_default(), q.get("md5").cloned().unwrap_or_default(), q.get("hd").is_some_and(|v| v == "1"));
    let result = tokio::task::spawn_blocking(move || crate::wechat_local::chat_image((!dir.is_empty()).then_some(dir.as_str()), &u, &md5, hd)).await;
    if !access.valid(&app).await {
        return (StatusCode::NOT_FOUND, crate::wechat_local::CHAT_CHANGED).into_response();
    }
    match result {
        // 要原图却只有缩略图时标出来，查看器据此告诉人怎么看原图
        Ok(Ok((b, ct, why))) => ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-store"), (header::HeaderName::from_static("x-nuttle-thumb"), if why.is_empty() { "0" } else { why })], b).into_response(),
        Ok(Err(e)) => (StatusCode::NOT_FOUND, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// 视频号直播的录音：ADTS 的 .aac，按 Range 给播放器（能拖动）
pub(super) async fn api_live_audio(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> Response {
    use tower::ServiceExt;
    let id=q.get("id").map(String::as_str).unwrap_or("");
    let file=if q.get("replay").is_some_and(|v|v=="1"){crate::replay::path(&app.data,id,"aac")}else{crate::live::audio_path(&app.data,id)};
    let Some(path) = file.filter(|p| p.is_file()) else {
        return (StatusCode::NOT_FOUND, "没有该场直播的录音").into_response();
    };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// 总结页签的分享页快照（界面在点分享、重新总结时写；分享页原样显示，见 share_links::render_live）
pub(super) async fn api_live_share_html(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (id, html) = (b["id"].as_str().unwrap_or(""), b["html"].as_str().unwrap_or(""));
    if html.is_empty() || html.len() > 4 << 20 {
        return Err(err(StatusCode::BAD_REQUEST, "快照为空或过大"));
    }
    let path = crate::live::share_html_path(&app.data, id).ok_or_else(|| err(StatusCode::BAD_REQUEST, "直播编号无效"))?;
    std::fs::write(path, html).map_err(ie)?;
    Ok(j(json!({ "ok": true })))
}

/// 首页直播复盘的场次选择（几百场时要能按名字搜）：全部直播按最近记录倒序，q 按名称模糊匹配，最多 200 场
pub(super) async fn api_live_list(State(app): State<Shared>, Query(q): Q) -> R {
    if q.get("desk").is_some_and(|v|v=="1") {
        let offset = q.get("offset").and_then(|v|v.parse::<i64>().ok()).unwrap_or(0).clamp(0,1_000_000);
        let kw = q.get("q").map(|v|v.trim().replace(' ', "")).unwrap_or_default();
        return blocking(move || {
            let db=app.reader().map_err(ie)?;
            let mut items=rows(&db,
                "WITH sessions AS (SELECT e.id,e.platform AS key,coalesce(json_extract(e.data,'$.title'),json_extract(e.data,'$.name'),'') AS title,
                    coalesce(json_extract(e.data,'$.author'),json_extract(e.data,'$.anchor'),'') AS author,
                    coalesce(json_extract(e.data,'$.start'),e.last_seen,e.first_seen,0) AS ts,
                    CAST(coalesce(nullif(json_extract(e.data,'$.audio_secs'),0),json_extract(e.data,'$.replay.duration')) AS INTEGER) AS secs,json_extract(e.data,'$.online_max') AS peak,
                    json_extract(e.data,'$.replay.expired') AS expired,json_extract(e.data,'$.recording') AS recording
                    FROM entities e WHERE e.kind='live')
                 SELECT * FROM sessions WHERE ?1='' OR instr(lower(replace(title||author||id,' ','')),lower(?1))>0 OR
                    instr(strftime('%Y%m%d',ts,'unixepoch','localtime'),?1)>0
                 ORDER BY ts DESC,key,id LIMIT 201 OFFSET ?2",
                rusqlite::params![kw,offset]).map_err(ie)?;
            let more=items.len()>200;
            items.truncate(200);
            Ok(j(json!({"items":items,"more":more})))
        }).await;
    }
    let kw = format!("%{}%", q.get("q").map(|s| s.trim()).unwrap_or("").replace(['%', '_'], ""));
    blocking(move || {
        rows(&*app.reader().map_err(ie)?, "SELECT id, platform AS key, COALESCE(json_extract(data,'$.title'), json_extract(data,'$.name'), '') AS title, last_seen AS ts
             FROM entities WHERE kind = 'live' AND COALESCE(json_extract(data,'$.title'), json_extract(data,'$.name'), '') LIKE ?1 ORDER BY last_seen DESC LIMIT 200", [kw])
            .map(|items| j(json!({ "items": items })))
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
}

pub(super) async fn api_live_summary_get(State(app): State<Shared>, Query(q): Q) -> R {
    // moments：每分钟成交 / 评论 / 进场，总结页签「成交时刻」画图用（只读连接、阻塞线程）
    blocking(move || {
        let id = q.get("id").map(String::as_str).unwrap_or("");
        let mo = crate::live::moments(&*app.reader().map_err(ie)?, id);
        Ok(j(json!({ "text": crate::live::saved_summary(&app.data, id), "report": crate::live::saved_report(&app.data, id), "moments": mo })))
    })
    .await
}

/// 这场的录音、录像占多大
pub(super) async fn api_live_files(State(app): State<Shared>, Query(q): Q) -> R {
    let id=q.get("id").map(String::as_str).unwrap_or("");
    Ok(j(if q.get("replay").is_some_and(|v|v=="1"){crate::replay::files(&app.data,id)}else{crate::live::files(&app.data,id)}))
}

/// 删掉这场的录音、录像（文字、评论、商品、总结留着）
pub(super) async fn api_live_files_delete(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id=b["id"].as_str().unwrap_or("");
        if b["replay"]==true{crate::replay::delete_files(&app.data,id,b.get("kind"))}else{crate::live::delete_files(&app.data,id,b.get("kind"))}.map_err(|e| err(StatusCode::BAD_REQUEST,e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 一段录像（MP4，支持拖动）
pub(super) async fn api_live_video(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> Response {
    use tower::ServiceExt;
    let n = q.get("n").and_then(|n| n.parse().ok()).unwrap_or(0);
    let id=q.get("id").map(String::as_str).unwrap_or("");
    let file=if q.get("replay").is_some_and(|v|v=="1"){crate::replay::path(&app.data,id,"mp4")}else{crate::live::video_path(&app.data,id,n)};
    let Some(path) = file.filter(|p| p.is_file()) else {
        return (StatusCode::NOT_FOUND, "没有该段录像").into_response();
    };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// 开关「同时录画面」
pub(super) async fn api_live_video_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::live::set_video(&app.db(), b["on"] == true).map_err(ie)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 开始 / 继续记录人现在在的直播间
pub(super) async fn api_live_start(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::live::begin(&app, b["id"].as_str().unwrap_or("")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 生成这场直播的总结（对话模型，几十秒）
pub(super) async fn api_live_summary(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let lid = b["id"].as_str().unwrap_or("").to_string();
    let text = crate::tasks::track(&app, "live", "ui", &lid, "总结直播", crate::live::summarize(&app, &lid), |t| t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("总结已生成").chars().take(200).collect())
        .await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "text": text })))
}

/// 聊天里的语音：解出来给播放器（WAV）
pub(super) async fn api_wechat_local_voice(State(app): State<Shared>, Query(q): Q) -> Response {
    let Some(id) = q.get("id").and_then(|v| v.parse().ok()) else { return (StatusCode::BAD_REQUEST, "缺少 id").into_response() };
    match voice_wav(&app, id).await {
        Ok(b) => ([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "no-store")], b).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e).into_response(),
    }
}

pub(super) async fn voice_wav(app: &Shared, id: i64) -> Result<Vec<u8>, String> {
    let access = ChatMedia::current(app).await.ok_or("微信本地数据未开启")?;
    let dir = access.dir.clone();
    let tmp = app.data.join("wechat-tmp");
    let wav = tokio::task::spawn_blocking(move || crate::wechat_local::chat_voice((!dir.is_empty()).then_some(dir.as_str()), &tmp, id)).await.map_err(|e| e.to_string())??;
    if !access.valid(app).await {
        return Err(crate::wechat_local::CHAT_CHANGED.into());
    }
    Ok(wav)
}

/// 语音转写按当次授权缓存，关闭并重新开启后不复用上次的文字。
pub(super) async fn api_wechat_local_voice_text(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let id = body["id"].as_str().and_then(|v| v.parse::<i64>().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少语音编号"))?;
    let access = ChatMedia::current(&app).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "微信本地数据未开启"))?;
    let changed = || err(StatusCode::NOT_FOUND, crate::wechat_local::CHAT_CHANGED);
    let f = access.transcript(&app.data, id);
    if let Ok(text) = std::fs::read_to_string(&f) {
        if !access.valid(&app).await { return Err(changed()); }
        return Ok(j(json!({ "text": text })));
    }
    let asr = crate::llm::asr_config(&app.db(), &app.data).ok_or_else(|| err(StatusCode::BAD_REQUEST, "尚未设置语音转写，请前往「设置 → AI → 配置模型 → 语音转写」选择本机模型或填写在线服务"))?;
    let wav = voice_wav(&app, id).await.map_err(|e| err(StatusCode::NOT_FOUND, &e))?;
    if !access.valid(&app).await { return Err(changed()); }
    let (text, _) = crate::llm::transcribe(&asr, &wav).await.map_err(|e| err(StatusCode::BAD_GATEWAY, &e))?;
    // 关闭与迟到的转写结果按库锁排序，关闭之后不能再写回旧文字。
    let text = tokio::task::spawn_blocking(move || {
        let db = app.db();
        if ChatMedia::read(&db).as_ref() != Some(&access) { return None; }
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(&app.data)).and_then(|_| std::fs::write(&f, &text));
        Some(text)
    }).await.map_err(ie)?.ok_or_else(changed)?;
    Ok(j(json!({ "text": text })))
}

/// 聊天里的视频：微信存的 mp4 本来就没加密，按 Range 给播放器（能拖动）；thumb=1 给封面
pub(super) async fn api_wechat_local_video(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> Response {
    use tower::ServiceExt;
    let Some(access) = ChatMedia::current(&app).await else { return (StatusCode::NOT_FOUND, "微信本地数据未开启").into_response() };
    let dir = access.dir.clone();
    let (md5, thumb) = (q.get("md5").cloned().unwrap_or_default(), q.get("thumb").is_some_and(|v| v == "1"));
    let path = match tokio::task::spawn_blocking(move || crate::wechat_local::chat_video((!dir.is_empty()).then_some(dir.as_str()), &md5, thumb)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return (StatusCode::NOT_FOUND, e).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !access.valid(&app).await {
        return (StatusCode::NOT_FOUND, crate::wechat_local::CHAT_CHANGED).into_response();
    }
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => ([(header::CACHE_CONTROL, "no-store")], r).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// {md5}：内嵌播放器放不了的视频（H.265，WebView2 没有 HEVC 解码）交给系统默认播放器
pub(super) async fn api_wechat_local_video_open(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let access = ChatMedia::current(&app).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "微信本地数据未开启"))?;
    let dir = access.dir.clone();
    let md5 = body["md5"].as_str().unwrap_or_default().to_string();
    let p = tokio::task::spawn_blocking(move || crate::wechat_local::chat_video((!dir.is_empty()).then_some(dir.as_str()), &md5, false)).await.map_err(ie)?.map_err(|e| err(StatusCode::NOT_FOUND, e))?;
    if !access.valid(&app).await {
        return Err(err(StatusCode::NOT_FOUND, crate::wechat_local::CHAT_CHANGED));
    }
    open_path(&p, false).map_err(ie)?;
    Ok(j(json!({ "ok": true })))
}

/// 读入选中会话的消息（解密 message 分片，首次 ~2GB 几分钟）；放 spawn_blocking
pub(super) async fn api_wechat_local_import(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let generation = crate::wechat_local::chat_access(&app.db()).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let usernames: Vec<String> = body["usernames"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let limit: usize = match body["limit"].as_str() {
        Some("all") => 1_000_000,
        _ => body["limit"].as_u64().map(|n| n as usize).unwrap_or(2000),
    };
    let r = tokio::task::spawn_blocking({
        let app = app.clone();
        move || {
            let dir = store::setting(&app.db(), "wechat_local_dir", "");
            let dir_opt = (!dir.is_empty()).then_some(dir.as_str());
            crate::wechat_local::import_chats(&app, dir_opt, &app.data.join("wechat-tmp"), &usernames, limit)
        }
    })
    .await
    .map_err(ie)?;
    let db = app.db();
    crate::wechat_local::check_chat_access(&db, generation).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    crate::wechat_local::note(&db, "chats", &r);
    let r = r.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(r))
}

pub(super) async fn api_wechat_local_sync(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    {
        let db = app.db();
        // 开关只在平台详情（两个模块各自开关，`/api/platforms/part`）；前弹窗总开关走这里的 `enabled`
        if let Some(d) = body["dir"].as_str() {
            store::set_setting(&db, "wechat_local_dir", d.trim()).map_err(ie)?;
        }
        if !crate::wechat_local::fav_on(&db) {
            return Ok(j(json!({ "ok": true, "enabled": false })));
        }
    }
    // 解密本地库是重活（消息分片可能几百 MB），放 spawn_blocking，别卡 axum 线程
    let report = tokio::task::spawn_blocking(move || crate::wechat_local::sync_saved(&app))
        .await
        .map_err(ie)?
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(j(json!({ "ok": true, "enabled": true, "report": report })))
}

/// 微信「转发到其他应用 → 囤囤鼠」的注册状态
pub(super) async fn api_share_target() -> R {
    #[cfg(windows)]
    let v = tokio::task::spawn_blocking(crate::share_target::status).await.map_err(ie)?;
    #[cfg(not(windows))]
    let v = json!({ "supported": false });
    Ok(j(v))
}

/// {on: true} 按当前程序所在目录注册（首次弹一次管理员确认）；{on: false} 取消
pub(super) async fn api_share_target_set(Json(body): Json<Value>) -> R {
    #[cfg(windows)]
    {
        let on = body["on"].as_bool().unwrap_or(true);
        let r = tokio::task::spawn_blocking(move || if on { crate::share_target::register() } else { crate::share_target::unregister() }).await.map_err(ie)?;
        r.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }
    #[cfg(not(windows))]
    {
        let _ = body;
        Err(err(StatusCode::BAD_REQUEST, "仅 Windows 提供此入口"))
    }
}

/// 插件文件编译进 exe，发布版用户手里没有源码目录也能装
pub(super) const EXT_FILES: &[(&str, &[u8])] = &[
    ("manifest.json", include_bytes!("../../../extension/manifest.json")),
    ("background.js", include_bytes!("../../../extension/background.js")),
    ("content.js", include_bytes!("../../../extension/content.js")),
    ("inject.js", include_bytes!("../../../extension/inject.js")),
    ("float.js", include_bytes!("../../../extension/float.js")),
    ("xbadge.js", include_bytes!("../../../extension/xbadge.js")),
    ("icon16.png", include_bytes!("../../../extension/icon16.png")),
    ("icon32.png", include_bytes!("../../../extension/icon32.png")),
    ("icon48.png", include_bytes!("../../../extension/icon48.png")),
    ("icon128.png", include_bytes!("../../../extension/icon128.png")),
];

/// 应用内置插件的版本号（取自编译进来的 manifest.json）
/// a 比 b 旧（按点分的数字比）
pub(super) fn ver_older(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split('.').map(|x| x.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    n(a) < n(b)
}

pub(crate) fn ext_latest() -> String {
    serde_json::from_slice::<Value>(EXT_FILES[0].1)
        .ok()
        .and_then(|m| m["version"].as_str().map(str::to_string))
        .unwrap_or_default()
}

pub(super) fn ext_write(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in EXT_FILES {
        std::fs::write(dir.join(name), bytes)?;
    }
    Ok(())
}

/// 应用升级只换 exe：Chrome 按「已解压」从插件目录加载，那里还是旧文件，在 Chrome 里刷新也只是重读旧的。
/// 插件报的版本不是内置版本时，把内置的写回插件目录；目录不在（插件从别处加载的）就不动
pub(super) fn ext_sync(app: &Shared) {
    let dir = app.data.join("extension");
    let manifest = dir.join("manifest.json");
    if !manifest.exists() || std::fs::read(&manifest).ok().as_deref() == Some(EXT_FILES[0].1) {
        return;
    }
    if let Err(e) = ext_write(&dir) {
        crate::elog!("[nuttle] 更新插件目录失败：{e}");
    }
}

/// 商店下发的 .crx（上架）：编号由商店定，只有这份文件装出来的编号对得上。
/// 扩展发新版并在商店上线后，重新下一份覆盖：
/// curl -L -o src-tauri/vendor/nuttle-ext-store.crx "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0&acceptformat=crx2,crx3&x=id%3Dkakhjbngjpohajceaacgpgclejfphanl%26uc"
pub(super) const EXT_STORE_ID: &str = "kakhjbngjpohajceaacgpgclejfphanl";

pub(super) const EXT_STORE_CRX: &[u8] = include_bytes!("../../vendor/nuttle-ext-store.crx");

/// .crx 3 = "Cr24" + 版本 + 头长 + 头 + zip；取 zip 里 manifest.json 的版本号
pub(super) fn crx_version(crx: &[u8]) -> Option<String> {
    let n = u32::from_le_bytes(crx.get(8..12)?.try_into().ok()?) as usize;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(crx.get(12 + n..)?)).ok()?;
    let m: Value = serde_json::from_reader(z.by_name("manifest.json").ok()?).ok()?;
    m["version"].as_str().map(str::to_string)
}

/// 把商店版 .crx 释放到数据目录，返回（文件，版本）
pub(super) fn ext_crx_file(app: &Shared) -> Result<(std::path::PathBuf, String), String> {
    let ver = crx_version(EXT_STORE_CRX).ok_or("内置扩展包无法读取")?;
    let dir = app.data.join("extension-store");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let crx = dir.join(format!("nuttle-{ver}.crx"));
    std::fs::write(&crx, EXT_STORE_CRX).map_err(|e| e.to_string())?;
    Ok((crx, ver))
}

/// 浏览器：（注册表位置，进程名，扩展页地址）
pub(super) fn ext_browser(b: &str) -> (&'static str, &'static str, &'static str) {
    match b {
        "edge" => (r"Microsoft\Edge", "msedge", "edge://extensions/"),
        _ => (r"Google\Chrome", "chrome", "chrome://extensions/"),
    }
}

/// 一键安装（UiBot 同款）：写 HKCU\Software\<浏览器>\Extensions\<商店编号>（path、version），浏览器启动时读到会提示「已添加新扩展」，
/// 点启用即可；不用开发者模式，也不用连得上商店，之后由商店自动更新。
/// 浏览器只在启动时读这里：进程还在（关了窗口但后台常驻）就装不上（Chrome 实测），所以写完结束进程再重新打开——前端先征得用户同意
#[cfg(windows)]
pub(super) fn ext_install_store(crx: &std::path::Path, ver: &str, browser: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let (root, exe, _) = ext_browser(browser);
    let key = format!(r"HKCU\Software\{root}\Extensions\{EXT_STORE_ID}");
    for (name, val) in [("path", crx.display().to_string()), ("version", ver.to_string())] {
        let ok = std::process::Command::new("reg")
            .args(["add", &key, "/v", name, "/t", "REG_SZ", "/d", &val, "/f"])
            .creation_flags(NO_WINDOW)
            .status()
            .map_err(|e| e.to_string())?
            .success();
        if !ok {
            return Err(format!("写入注册表失败：{root} {name}"));
        }
    }
    // 没在运行时 taskkill 返回非零，不算失败
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/IM", &format!("{exe}.exe")])
        .creation_flags(NO_WINDOW)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(1500)); // ponytail: 等进程退净；慢机器仍未退净时用户手动重开浏览器即可
    let _ = std::process::Command::new("cmd").args(["/c", "start", "", exe]).creation_flags(NO_WINDOW).spawn();
    Ok(())
}

/// Mac 一键安装：写 ~/Library/Application Support/<浏览器>/External Extensions/<商店编号>.json（external_crx、external_version），
/// 效果同 Windows 注册表：浏览器启动时读到、提示启用（Mac Chrome 157 独立配置目录实测：装上、等用户启用）。
/// 同样只在启动时读：先正常退出浏览器再打开
#[cfg(target_os = "macos")]
pub(super) fn ext_install_store(crx: &std::path::Path, ver: &str, browser: &str) -> Result<(), String> {
    let (dir, app) = if browser == "edge" { ("Microsoft Edge", "Microsoft Edge") } else { ("Google/Chrome", "Google Chrome") };
    let home = std::env::var("HOME").map_err(|e| e.to_string())?;
    let ext = std::path::Path::new(&home).join("Library/Application Support").join(dir).join("External Extensions");
    std::fs::create_dir_all(&ext).map_err(|e| format!("建扩展目录失败：{e}"))?;
    let body = json!({ "external_crx": crx.display().to_string(), "external_version": ver });
    std::fs::write(ext.join(format!("{EXT_STORE_ID}.json")), body.to_string()).map_err(|e| format!("写扩展文件失败：{e}"))?;
    let running = || std::process::Command::new("pgrep").args(["-x", app]).output().is_ok_and(|o| o.status.success());
    if running() {
        let _ = std::process::Command::new("osascript").args(["-e", &format!("tell application \"{app}\" to quit")]).status();
        for _ in 0..20 {
            if !running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    let _ = std::process::Command::new("open").args(["-a", app]).spawn();
    Ok(())
}

/// Windows / Mac：一键装商店版（先关后开浏览器）。写不进去或其他系统：打开扩展页并在文件夹里选中这份 .crx，用户拖进扩展页即可
/// （商店签名的 .crx 拖入能装、编号就是商店编号，Chrome、Edge 实测）。
pub(super) async fn api_ext_install(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let browser = b["browser"].as_str().unwrap_or("chrome").to_string();
    let (crx, ver) = ext_crx_file(&app).map_err(ie)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        let (c, v, br) = (crx.clone(), ver.clone(), browser.clone());
        match tokio::task::spawn_blocking(move || ext_install_store(&c, &v, &br)).await.map_err(ie)? {
            Ok(()) => return Ok(j(json!({ "ok": true, "mode": "store", "version": ver }))),
            Err(e) => crate::elog!("[nuttle] 扩展一键安装失败，改用拖入：{e}"),
        }
    }
    let shown = match std::env::consts::OS {
        "windows" => std::process::Command::new("explorer").arg(format!("/select,{}", crx.display())).spawn(),
        "macos" => std::process::Command::new("open").arg("-R").arg(&crx).spawn(),
        _ => std::process::Command::new("xdg-open").arg(crx.parent().unwrap_or(&crx)).spawn(),
    };
    shown.map_err(ie)?;
    let (_, exe, page) = ext_browser(&browser);
    let mac_app = if exe == "msedge" { "Microsoft Edge" } else { "Google Chrome" };
    let lnx = if exe == "msedge" { "microsoft-edge" } else { "google-chrome" };
    let cmd: &[&str] = match std::env::consts::OS {
        "windows" => &["cmd", "/c", "start", "", exe, page],
        "macos" => &["open", "-a", mac_app, page],
        _ => &[lnx, page],
    };
    // 打不开浏览器不算失败：文件已释放，弹窗提示手动打开扩展页
    let opened = std::process::Command::new(cmd[0]).args(&cmd[1..]).spawn().is_ok();
    Ok(j(json!({ "ok": true, "mode": "crx", "version": ver, "file": crx.display().to_string(), "opened": opened })))
}

pub(super) async fn api_products(State(app): State<Shared>, Query(q): Q) -> R {
    // 整表分组放阻塞线程，不占系统代理所在的异步线程（同 api_home）
    tokio::task::spawn_blocking(move || products(&app, &q)).await.map_err(ie)?
}

pub(super) static PR_SOURCES: Swr = Swr::new(1);

/// 数据页的来源下拉：商品表、各采集规则的实体、没对上卡的插件资源各算一个来源，带条数，按条数从多到少（从 products 拆出）
pub(super) fn product_sources(db: &rusqlite::Connection) -> rusqlite::Result<Vec<Obj>> {
    // 来源清单：商品表和通用表的都列出来，前端一个下拉切换
    let cards = source_cards(db);
    let display = |src: &str| cards.get(src).and_then(|c| crate::registry::card_display(c));
    // 自己登记的规则没有卡名：用登记时写的说明（括号里的补充不要），总好过露出接口地址
    let noted = |src: &str| {
        let note: Option<String> = db.query_row("SELECT note FROM mappings WHERE pattern=?1", [src], |r| r.get(0)).ok().flatten();
        note.and_then(|n| n.split(['（', '(']).next().map(str::trim).filter(|n| !n.is_empty()).map(String::from))
    };
    // 子实体（卡声明了 relations.parent，如各平台的评论）不单列：按平台原本的样子，评论在所属视频 / 帖子 / 文章的详情里看。
    // 先把来源名跳着列出来，再只数要列的（5 毫秒）：评论、弹幕占了内容的九成，原来数完再丢掉要 140~310 毫秒
    let is_child = |name: &str| cards.get(name).and_then(|c| crate::registry::bundled_card(c)).is_some_and(|c| c["relations"]["parent"].is_object());
    let mut own: Vec<Obj> = vec![];
    for r in rows(
        db,
        "WITH RECURSIVE s(name) AS (SELECT MIN(source) FROM entities UNION ALL SELECT (SELECT MIN(source) FROM entities WHERE source > s.name) FROM s WHERE s.name IS NOT NULL)
         SELECT name FROM s WHERE name IS NOT NULL",
        [],
    )? {
        let name = r["name"].as_str().unwrap_or("");
        if !is_child(name) {
            own.extend(rows(
                db,
                "SELECT ?1 AS name, COUNT(*) AS n, (SELECT platform FROM entities WHERE source = ?1 LIMIT 1) AS platform, (SELECT kind FROM entities WHERE source = ?1 LIMIT 1) AS entity
                 FROM entities WHERE source = ?1",
                [name],
            )?);
        }
    }
    let mut sources: Vec<Obj> = rows(db, "SELECT COALESCE(source,'') AS name, COUNT(*) AS n FROM products GROUP BY name", [])?
        .into_iter()
        .map(|mut s| {
            s.insert("kind".into(), json!("product"));
            s.insert("label".into(), s["name"].clone());
            s
        })
        .chain(
            own.into_iter()
            .map(|mut s| {
                // 市场卡产出的实体用「平台 · 类型」做显示名，旧的按规则名
                let (p, e) = (s["platform"].as_str().unwrap_or(""), s["entity"].as_str().unwrap_or(""));
                let rule = s["name"].as_str().unwrap_or("");
                let label = if p != "local" && !p.is_empty() { format!("{p} · {e}") } else { noted(rule).unwrap_or_else(|| rule.to_string()) };
                // 有卡名就用卡名（如「视频号视频」）
                let d = display(s["name"].as_str().unwrap_or(""));
                s.insert("label".into(), d.as_ref().and_then(|d| d["name"].as_str()).map(|n| json!(n)).unwrap_or(json!(label)));
                s.insert("label_en".into(), d.as_ref().map(|d| d["name_en"].clone()).unwrap_or(Value::Null));
                s.insert("kind".into(), json!("record"));
                s
            }),
        )
        .collect();
    // 插件识别的媒体也是来源（「资源」并进「数据」）。已经由卡对上的插件（如视频号）不单列，下载按钮在卡的行里；
    // 小红书专辑只是下载任务，不是采到的内容
    let linked: Vec<String> = crate::registry::all_bundled_cards().iter().filter_map(|c| c["resource"]["plugin"].as_str().map(str::to_string)).collect();
    for mut r in rows(db, "SELECT 'resource:' || plugin AS name, plugin, COUNT(*) AS n FROM resources WHERE plugin <> 'xhs-album' GROUP BY plugin", [])? {
        if r.get("plugin").and_then(Value::as_str).is_some_and(|p| linked.iter().any(|l| l == p)) {
            continue;
        }
        r.insert("kind".into(), json!("resource"));
        r.insert("label".into(), r["plugin"].clone());
        sources.push(r);
    }
    // 同一平台同一类内容只列一个来源（从哪个接口、哪种方式进来的是实现细节）：平台按目录里的平台算
    // （微信本机会话与转发进来的聊天记录是两个平台包、一个「微信」），条数相加，各规则名记进 members，查询按 members 筛（source_set）；
    // 名字与显示名取显示名最短的那个——小红书的「搜索结果 / 首页推荐 / 笔记 / 笔记（直接打开）」合成「小红书笔记」
    // ponytail: 「最短的显示名」够用；哪天同类卡的名字长短不再说明问题，就给卡加一个平台级的类型名
    let fam: HashMap<String, String> = crate::platforms::catalog(db)
        .iter()
        .flat_map(|c| {
            let id = c["id"].as_str().unwrap_or("").to_string();
            c["parts"].as_array().into_iter().flatten().flat_map(|p| p["packs"].as_array().into_iter().flatten()).filter_map(|p| p.as_str()).map(move |p| (p.to_string(), id.clone())).collect::<Vec<_>>()
        })
        .collect();
    let plat = |o: &Obj| o.get("platform").and_then(Value::as_str).map(|p| fam.get(p).cloned().unwrap_or_else(|| p.to_string()));
    let mut merged: Vec<Obj> = vec![];
    for mut s in sources {
        if s["kind"] != "record" {
            merged.push(s);
            continue;
        }
        let len = |o: &Obj| o.get("label").and_then(Value::as_str).map_or(usize::MAX, |l| l.chars().count());
        if let Some(m) = merged.iter_mut().find(|m| m["kind"] == "record" && plat(m) == plat(&s) && m["entity"] == s["entity"]) {
            let n = m.get("n").and_then(Value::as_i64).unwrap_or(0) + s.get("n").and_then(Value::as_i64).unwrap_or(0);
            let mut members = m.get("members").and_then(Value::as_array).cloned().unwrap_or_default();
            members.push(s["name"].clone());
            if len(&s) < len(m) {
                std::mem::swap(m, &mut s);
            }
            m.insert("n".into(), json!(n));
            m.insert("members".into(), json!(members));
            continue;
        }
        s.insert("members".into(), json!([s["name"].clone()]));
        merged.push(s);
    }
    let mut sources = merged;
    sources.sort_by_key(|s| -s.get("n").and_then(Value::as_i64).unwrap_or(0));
    Ok(sources)
}

/// 数据页的来源（可能是合并的）→ 交给 store 筛的成员：只有一个规则就是规则名本身，几个就是 JSON 数组（store::source_cond）
pub(super) fn members_of(sources: &[Obj], src: &str) -> String {
    let m: Vec<&str> = sources
        .iter()
        .find(|s| s.get("members").and_then(Value::as_array).is_some_and(|m| m.iter().any(|x| x.as_str() == Some(src))))
        .and_then(|s| s.get("members").and_then(Value::as_array))
        .map(|m| m.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if m.len() > 1 { json!(m).to_string() } else { src.to_string() }
}

/// 来源清单，从缓存取（没进新数据就不重算）
fn sources_now(app: &Shared) -> Vec<Obj> {
    let a = app.clone();
    let cur = app.reader().map(|db| data_cursor(&db)).unwrap_or_default();
    let list = PR_SOURCES.get("", &cur, 300, false, move || a.reader().and_then(|db| product_sources(&db)).map(|v| json!(v)).map_err(|e| e.to_string()));
    list.ok().and_then(|v| serde_json::from_value((*v).clone()).ok()).unwrap_or_default()
}

/// 同 members_of，来源清单从缓存取
pub(super) fn source_set(app: &Shared, src: &str) -> String {
    if src.is_empty() { String::new() } else { members_of(&sources_now(app), src) }
}

/// 「全部来源」（source=*）有哪些：chat sessions are not content: they live on the chats page, never in the "all" list; WeChat favorites stay out of it too (still reachable as their own source)
fn all_members(sources: &[Obj]) -> Vec<Value> {
    sources.iter().filter(|s| s["kind"] == "record" && s["entity"] != "chat" && s["entity"] != "favorite").flat_map(|s| s.get("members").and_then(Value::as_array).cloned().unwrap_or_default()).collect()
}

/// 同 source_set，也认「全部来源」：筛选的候选值、导出用。清空解析结果不用它：那里收到 * 一条也不该删
pub(super) fn view_set(app: &Shared, src: &str) -> String {
    if src == "*" { json!(all_members(&sources_now(app))).to_string() } else { source_set(app, src) }
}

/// 各项目用到的内容：项目的成品引用过的那些（引用是 nuttle:平台/类型/编号 的直接认，是网址的按内容的 url 对）。
/// 只算数据页「全部」里有的来源（members）；一条也没有的项目不出现。没被引用的内容就是没有项目，不另外归类。
pub(super) async fn api_project_records(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    if matches!(body["action"].as_str(),Some("register"|"append"|"undo")) {
        use crate::work::RecordIssue;
        return blocking(move || crate::work::follow_record(&app.db(),&body).map(j).map_err(|e|match e{
            RecordIssue::Storage(db)=>ie(db),
            RecordIssue::Invalid=>err(StatusCode::BAD_REQUEST,"请核对原文、项目、名称和日期"),
            RecordIssue::Missing=>err(StatusCode::NOT_FOUND,"原文已不可用"),
            RecordIssue::Conflict(msg)=>err(StatusCode::CONFLICT,msg),
        })).await;
    }
    blocking(move || record_batch(&app.db(), &body).map(j)).await
}

fn record_batch(db: &rusqlite::Connection, body: &Value) -> Result<Value, Response> {
    let invalid = || err(StatusCode::BAD_REQUEST, "请选择有效操作和 1 至 500 条记录");
    let items = body["items"].as_array().filter(|a| (1..=500).contains(&a.len())).ok_or_else(invalid)?;
    let action = body["action"].as_str().ok_or_else(invalid)?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    let project = match action {
        "link" | "unlink" => {
            let id = body["project_id"].as_i64().ok_or_else(invalid)?;
            let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM work_projects WHERE id=?1)", [id], |r| r.get(0)).map_err(ie)?;
            if !exists { return Err(err(StatusCode::BAD_REQUEST, "项目已不可用")); }
            id
        }
        "star" | "unstar" => 0,
        _ => return Err(invalid()),
    };
    let mut changed = 0usize;
    for item in items {
        let field = |key: &str| item[key].as_str().filter(|v| !v.is_empty()).ok_or_else(invalid);
        let (p, k, id) = (field("platform")?, field("kind")?, field("id")?);
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM entities WHERE platform=?1 AND kind=?2 AND id=?3)",
            [p,k,id], |r| r.get(0)).map_err(ie)?;
        if !exists { return Err(err(StatusCode::BAD_REQUEST, "原文已不可用，请刷新后重新选择")); }
        changed += match action {
            "link" => tx.execute("INSERT OR IGNORE INTO project_record_refs(project_id,platform,kind,entity_id,created) VALUES (?1,?2,?3,?4,?5)",
                rusqlite::params![project,p,k,id,now()]),
            "unlink" => tx.execute("DELETE FROM project_record_refs WHERE project_id=?1 AND platform=?2 AND kind=?3 AND entity_id=?4",
                rusqlite::params![project,p,k,id]),
            "star" => tx.execute("INSERT OR IGNORE INTO entity_tags(platform,kind,id,tag,note,by,ts) VALUES (?1,?2,?3,'收藏','','human',?4)",
                rusqlite::params![p,k,id,now()]),
            _ => tx.execute("DELETE FROM entity_tags WHERE platform=?1 AND kind=?2 AND id=?3 AND tag='收藏'", [p,k,id]),
        }.map_err(ie)?;
    }
    tx.commit().map_err(ie)?;
    Ok(json!({"changed":changed,"skipped":items.len()-changed}))
}

#[test]
fn record_batch_is_atomic_and_keeps_piece_references() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&db).unwrap();
    db.execute_batch("INSERT INTO work_projects(id,name,created,updated) VALUES (1,'p',1,1);
        INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen) VALUES ('p','k','a','s','{}',1,1);").unwrap();
    let a = json!({"platform":"p","kind":"k","id":"a"});
    let missing = json!({"platform":"p","kind":"k","id":"b"});
    let apply = |action:&str, items:Value| record_batch(&db,&json!({"action":action,"project_id":1,"items":items}));
    assert!(apply("star",json!([a,missing])).is_err());
    assert_eq!(apply("star",json!([a,a])).unwrap()["changed"],1);
    assert_eq!(apply("unstar",json!([a])).unwrap()["changed"],1);
    assert_eq!(apply("link",json!([a,a])).unwrap()["skipped"],1);
    let keys = || project_content(&db,&[json!("s")]).unwrap();
    assert_eq!(keys()[&1],["p/k/a"]);
    db.execute("INSERT INTO pieces(kind,title,body,status,refs,project_id,created,updated) VALUES ('article','t','b','draft',?1,1,1,1)",
        [json!([{"ref":"nuttle:p/k/a"}]).to_string()]).unwrap();
    assert_eq!(keys()[&1].len(),1);
    assert_eq!(apply("unlink",json!([a])).unwrap()["changed"],1);
    assert_eq!(keys()[&1],["p/k/a"]);
}

fn project_content(db: &rusqlite::Connection, members: &[Value]) -> rusqlite::Result<HashMap<i64, Vec<String>>> {
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    let personal = rows(db, "SELECT r.project_id AS pid, e.platform || '/' || e.kind || '/' || e.id AS k, e.source
        FROM project_record_refs r JOIN work_projects p ON p.id=r.project_id
        JOIN entities e ON e.platform=r.platform AND e.kind=r.kind AND e.id=r.entity_id", [])?;
    for row in personal {
        if let (Some(pid), Some(key)) = (row["pid"].as_i64(), row["k"].as_str()) {
            if members.contains(&row["source"]) { out.entry(pid).or_default().push(key.into()); }
        }
    }
    let refs = rows(db, "SELECT p.project_id AS pid, json_extract(r.value, '$.ref') AS ref FROM pieces p, json_each(p.refs) r WHERE p.project_id IS NOT NULL", [])?;
    for r in refs {
        let (Some(pid), Some(rf)) = (r.get("pid").and_then(Value::as_i64), r.get("ref").and_then(Value::as_str)) else { continue };
        let hit = if let Some(k) = rf.strip_prefix("nuttle:") {
            let mut p = k.splitn(3, '/');
            let (Some(a), Some(b), Some(c)) = (p.next(), p.next(), p.next()) else { continue };
            rows(db, "SELECT platform || '/' || kind || '/' || id AS k, source FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", [a, b, c])?
        } else if rf.starts_with("http") {
            rows(db, "SELECT platform || '/' || kind || '/' || id AS k, source FROM entities WHERE json_extract(data, '$.url') = ?1", [rf])?
        } else {
            continue;
        };
        for e in hit {
            let Some(k) = e.get("k").and_then(Value::as_str) else { continue };
            if members.contains(&e["source"]) && !out.get(&pid).is_some_and(|v| v.iter().any(|x| x == k)) {
                out.entry(pid).or_default().push(k.to_string());
            }
        }
    }
    Ok(out)
}

pub(super) fn products(app: &Shared, q: &HashMap<String, String>) -> R {
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let col = match get("order_by") {
        c @ ("commission" | "commission_rate" | "month_sales" | "cumulative_sales" | "shop_rating" | "price") => c,
        _ => "commission",
    };
    let (src, keyword) = (get("source"), get("keyword"));
    // 分页按 03-系统架构/05 的口径：page 从 1，size 默认 25、上限 200。
    // 越界取边界值而不报错 —— 翻页参数由控制台生成，人改不到，报 400 只会让页面白屏。
    let page = q.get("page").and_then(|s| s.parse::<i64>().ok()).unwrap_or(1).max(1);
    // size 缺失或 <1 都退回默认 25（不是 clamp 到 1 —— 那会把「参数写错」变成「一页一条」）
    let size = q.get("size").and_then(|s| s.parse::<i64>().ok()).filter(|n| *n >= 1).unwrap_or(25).min(200);
    let offset = (page - 1).saturating_mul(size);
    // 只读连接：带关键词时是整表 LIKE，不占全局库锁（同 api_find）
    let db = app.reader().map_err(ie)?;

    let cards = source_cards(&db);
    // 表头筛选与排序
    let filters = store::parse_filters(get("filters"));
    let (sort, desc) = (get("sort"), get("desc") != "0");
    let display = |src: &str| cards.get(src).and_then(|c| crate::registry::card_display(c));
    // 来源清单（各来源条数）：整表分组，按数据游标缓存——没进新数据直接给，进了、删了就当场重算
    let a = app.clone();
    let cur = data_cursor(&db);
    let cached = PR_SOURCES
        .get("", &cur, 300, false, move || a.reader().and_then(|db| product_sources(&db)).map(|v| json!(v)).map_err(|e| e.to_string()))
        .map_err(ie)?;
    let sources: Vec<Obj> = serde_json::from_value((*cached).clone()).unwrap_or_default();
    let is_child = |name: &str| cards.get(name).and_then(|c| crate::registry::bundled_card(c)).is_some_and(|c| c["relations"]["parent"].is_object());

    // 默认视图：库里没有商品时直接落到实体最多的来源，别让实体页一打开就是「还没有解析出商品」；
    // 第一次打开数据页（auto=1）也落到条数最多的来源，商品合起来最多时才是商品
    // 旧链接指向已不单列的评论来源：按没指定处理
    let src = if is_child(src) { "" } else { src };
    let num = |s: &Obj| s.get("n").and_then(Value::as_i64).unwrap_or(0);
    let goods: i64 = sources.iter().filter(|s| s["kind"] == "product").map(num).sum();
    let src: String = if src.is_empty() && (get("auto") == "1" || goods == 0) {
        sources.iter().find(|s| s["kind"] != "product").filter(|s| num(s) >= goods).and_then(|s| s["name"].as_str()).unwrap_or("").to_string()
    } else {
        src.to_string()
    };
    // 旧链接、记住的选择可能是合并前某个接口的来源名：换成合并后列出来的那个
    let src = sources
        .iter()
        .find(|s| s.get("members").and_then(Value::as_array).is_some_and(|m| m.iter().any(|x| x.as_str() == Some(src.as_str()))))
        .and_then(|s| s["name"].as_str())
        .unwrap_or(src.as_str())
        .to_string();
    let src = src.as_str();
    // source=*: every record source at once (the data page's "all" option) - the same query with all their members
    let all = src == "*";
    let all_members = all_members(&sources);
    let set = if all { json!(all_members).to_string() } else { members_of(&sources, src) };
    let by_project = project_content(&db, &all_members).map_err(ie)?;
    let proj = q.get("project").and_then(|s| s.parse::<i64>().ok());

    let kind = if all { "record" } else { sources
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(src))
        .and_then(|s| s.get("kind").and_then(Value::as_str))
        .unwrap_or("product") };

    if let Some(plugin) = src.strip_prefix("resource:") {
        // 插件识别的媒体：封面、标题、作者、时长、类型、最近；行内下载
        let (w, args) = resource_filter(plugin, keyword, &filters);
        let total = count(&db, &format!("SELECT COUNT(*) FROM resources{w}"), rusqlite::params_from_iter(args.clone())).map_err(ie)?;
        let mut a2 = args.clone();
        a2.push(rusqlite::types::Value::Integer(size));
        a2.push(rusqlite::types::Value::Integer(offset));
        let list: Vec<Value> = rows(
            &db,
            &format!(
                "SELECT id, title, cover, kind, last_seen, json_extract(data, '$.metadata.author') AS author,
                        COALESCE(json_extract(data, '$.metadata.durationMillis') / 1000, json_extract(data, '$.metadata.duration')) AS duration_s
                 FROM resources{w} ORDER BY {} {} LIMIT ? OFFSET ?",
                res_expr(sort).unwrap_or("last_seen"),
                if desc { "DESC" } else { "ASC" }
            ),
            rusqlite::params_from_iter(a2),
        )
        .map_err(ie)?
        .into_iter()
        .map(|mut r| {
            let rid = r.get("id").and_then(Value::as_i64).unwrap_or(0);
            r.insert("__rid".into(), json!(rid));
            r.insert("__download".into(), json!(crate::downloads::job(&db, rid)));
            Value::Object(r)
        })
        .collect();
        return Ok(j(json!({
            "kind": "resource", "source": src, "list": list, "total": total, "page": page, "size": size, "sources": sources,
            "columns": ["cover", "title", "author", "duration_s", "kind", "last_seen"],
            "labels": { "zh": { "cover": "封面", "title": "标题", "author": "作者", "duration_s": "时长", "kind": "类型", "last_seen": "最近" },
                        "en": { "cover": "Cover", "title": "Title", "author": "Author", "duration_s": "Duration", "kind": "Type", "last_seen": "Last seen" } },
            "types": { "cover": "image", "duration_s": "duration_s", "last_seen": "unix_s", "kind": "kind" },
            "downloadable": true, "thread": false,
        })));
    }

    if kind == "record" {
        // 实体页：三段键和标签跟着每行走，控制台靠它们打标
        // total 必须是过滤之后的条数，和取页用同一套过滤条件，否则分页器页数是错的
        let sort = if sort.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { sort } else { "" };
        let mut filters = filters.clone();
        if let Some(pid) = proj {
            filters.push(store::Filt { field: "_keys".into(), op: "eq".into(), value: json!(by_project.get(&pid).cloned().unwrap_or_default()) });
        }
        let (page_rows, total) = if keyword.is_empty() {
            let page_rows = store::query_entities_by(&db, "", "", &set, keyword, get("tag"), &filters, sort, desc, size, offset).map_err(ie)?;
            // 没取满就是最后一页，总数现成；取满了才数（带筛选时数一遍等于把这个来源再扫一遍）
            let n = page_rows.len() as i64;
            let total = if n < size && (n > 0 || offset == 0) { offset + n } else { store::count_entities_by(&db, "", "", &set, keyword, get("tag"), &filters).map_err(ie)? };
            (page_rows, total)
        } else {
            // 最近搜的那一次：翻页时条件没变、也没进新数据，不再比对
            static LAST: std::sync::LazyLock<std::sync::Mutex<(String, Arc<Vec<i64>>)>> = std::sync::LazyLock::new(Default::default);
            let key = format!("{}|{cur}|{set}|{keyword}|{}|{filters:?}|{sort}|{desc}", app.data.display(), get("tag"));
            let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ids = if last.0 == key { last.1 } else {
                let ids = Arc::new(store::entity_ids(&db, &set, keyword, get("tag"), &filters, sort, desc).map_err(ie)?);
                *LAST.lock().unwrap_or_else(|e| e.into_inner()) = (key, ids.clone());
                ids
            };
            let from = ids.len().min(offset as usize);
            (store::entity_at(&db, &ids[from..ids.len().min(from + size as usize)]).map_err(ie)?, ids.len() as i64)
        };
        // 列表不带正文排版：25 篇公众号文章光 html 和 blocks 就占 1.35 MB 里的 0.95 MB，只有详情用得到。卡把它们列成列的照给
        let shown = display(src).and_then(|d| d["columns"].as_array().cloned()).unwrap_or_default();
        let heavy = |k: &str| matches!(k, "html" | "blocks") && !shown.iter().any(|c| c == k);
        let items: Vec<Obj> = page_rows
            .into_iter()
            .map(|r| {
                let mut it = Obj::new();
                if let Some(f) = r.get("fields").and_then(Value::as_object) {
                    it.extend(f.iter().filter(|(k, _)| !k.starts_with("__") && !heavy(k)).map(|(k, v)| (k.clone(), v.clone())));
                }
                // last_seen：默认就按它排，界面要写得出「多久前记下」
                for k in ["platform", "kind", "id", "tags", "last_seen"] {
                    it.insert(format!("__{k}"), r.get(k).cloned().unwrap_or(Value::Null));
                }
                it
            })
            .collect();
        // 卡声明了对应的可下载资源（如视频号视频）：每行带上资源 id 与下载状态，行内就能下载
        let res_spec = cards.get(src).and_then(|c| crate::registry::bundled_card(c)).map(|c| c["resource"].clone()).filter(|r| r.is_object());
        let mut items = items;
        if let Some(spec) = &res_spec {
            let rows: Vec<Value> = items.iter().map(|it| Value::Object(it.clone())).collect();
            let rids = crate::threads::resource_ids(&db, spec, &rows.iter().collect::<Vec<_>>());
            for (it, rid) in items.iter_mut().zip(rids) {
                if let Some(rid) = rid {
                    it.insert("__rid".into(), json!(rid));
                    it.insert("__download".into(), json!(crate::downloads::job(&db, rid)));
                }
            }
        }
        if get("follow")=="1" { registered_rows(&db,&mut items).map_err(ie)?; }
        let mut cols: Vec<&String> = vec![];
        for it in &items {
            for k in it.keys().filter(|k| !k.starts_with("__")) {
                if !cols.contains(&k) {
                    cols.push(k);
                }
            }
        }
        // 卡给了列顺序就按卡的来（只显示这些列），并带上列名与字段类型
        // all sources at once: field types and labels merged from every card (first one wins), so the content view can tell title / time / cover apart
        let d = if all {
            let (mut t, mut l) = (serde_json::Map::new(), json!({ "zh": {}, "en": {} }));
            for x in cards.values().filter_map(|c| crate::registry::card_display(c)) {
                for (k, v) in x["types"].as_object().into_iter().flatten() { t.entry(k.clone()).or_insert(v.clone()); }
                for lang in ["zh", "en"] { for (k, v) in x["labels"][lang].as_object().into_iter().flatten() { if l[lang].get(k).is_none() { l[lang][k] = v.clone(); } } }
            }
            Some(json!({ "types": t, "labels": l }))
        } else { display(src) };
        let cols: Vec<Value> = match d.as_ref().and_then(|d| d["columns"].as_array()) {
            Some(c) => c.clone(),
            None => cols.into_iter().map(|c| json!(c)).collect(),
        };
        // 概览条：这个来源近 14 天每天新进多少，点柱子筛那一天
        let d0 = store::today_start() - 13 * 86400;
        let mut days = [0i64; 14];
        let sql = format!("SELECT (first_seen - ?) / 86400 AS d, COUNT(*) AS n FROM entities WHERE {} AND first_seen >= ? GROUP BY d", store::source_cond(&set));
        for r in rows(&db, &sql, rusqlite::params![d0, set, d0]).map_err(ie)? {
            if let Some(slot) = r.get("d").and_then(Value::as_i64).and_then(|d| days.get_mut(d as usize)) {
                *slot = r.get("n").and_then(Value::as_i64).unwrap_or(0);
            }
        }
        return Ok(j(json!({
            "kind": "record", "source": src, "list": items, "total": total, "page": page, "size": size,
            "columns": cols, "sources": sources, "days": { "day0": d0, "n": days },
            "projects": by_project.iter().map(|(id, k)| json!({ "id": id, "n": k.len() })).collect::<Vec<_>>(),
            "labels": d.as_ref().map(|d| d["labels"].clone()).unwrap_or(Value::Null),
            // 行能点开详情；没有评论的（如微信收藏）也能点，详情只有一栏
            "thread": all || cards.contains_key(src),
            "types": d.as_ref().map(|d| d["types"].clone()).unwrap_or(Value::Null),
            "downloadable": res_spec.is_some(),
        })));
    }

    // 页内搜索下沉到服务端。三列与控制台原先的客户端过滤等价（title / shop / short_title）——
    // 只搜 title 会让「搜店铺名」这个既有行为失效。
    let kw = like(keyword);
    let mut where_sql = " WHERE (title LIKE ? ESCAPE '\\' OR COALESCE(shop,'') LIKE ? ESCAPE '\\' \
                          OR COALESCE(short_title,'') LIKE ? ESCAPE '\\')"
        .to_string();
    let mut args = vec![Sql::Text(kw.clone()), Sql::Text(kw.clone()), Sql::Text(kw)];
    if !src.is_empty() {
        where_sql += " AND COALESCE(source,'') = ?";
        args.push(Sql::Text(src.into()));
    }
    let total: i64 = db
        .query_row(&format!("SELECT COUNT(*) FROM products{where_sql}"), params_from_iter(args.clone()), |r| r.get(0))
        .map_err(ie)?;
    let sql = format!("SELECT * FROM products{where_sql} ORDER BY COALESCE({col},0) DESC LIMIT ? OFFSET ?");
    args.push(Sql::Integer(size));
    args.push(Sql::Integer(offset));
    let items = rows(&db, &sql, params_from_iter(args)).map_err(ie)?;
    Ok(j(json!({ "kind": "product", "source": src, "list": items, "total": total,
                 "page": page, "size": size, "sources": sources })))
}

#[cfg(test)]
mod remote_media_tests {
    use super::*;
    #[test]
    fn remote_ids_and_local_paths_never_reach_the_page() {
        let mut v = json!({ "resource": { "id": 54, "download": { "id": 9, "state": "done" }, "file_url": "/api/downloads/file?id=54", "preview_url": "https://cdn/x.mp4", "tracks": [{ "url": "https://cdn/x.mp4" }] },
                            "item": { "live": { "file_url": "/api/media?f=1" }, "cover": "https://img/c.jpg" } });
        remote_media(&mut v);
        let r = &v["resource"];
        assert!(r.get("id").is_none() && r.get("download").is_none() && r.get("file_url").is_none(), "{v}");
        assert_eq!((r["remote_id"].clone(), r["remote_state"].clone(), r["remote_file"].clone()), (json!(54), json!("done"), json!(true)));
        assert_eq!(r["preview_url"], "https://cdn/x.mp4", "平台的绝对地址照留");
        assert!(v["item"]["live"].get("file_url").is_none() && v["item"]["cover"] == "https://img/c.jpg", "{v}");
    }

    #[test]
    fn own_rule_is_named_by_its_note() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute_batch("INSERT INTO mappings (pattern,item_path,fields,note,created) VALUES ('api/hot','','{}','热门列表（示例）',0);
            INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen) VALUES ('local','api/hot','a','api/hot','{}',1,1),('local','api/raw','b','api/raw','{}',1,1);").unwrap();
        let names: Vec<Value> = product_sources(&db).unwrap().iter().map(|s| s["label"].clone()).collect();
        assert!(names.contains(&json!("热门列表")) && names.contains(&json!("api/raw")), "{names:?}");
    }
}
