//! 模型、Bot、技能、Agent、MCP。
use super::*;

/// 洞察第二期：用户自己的模型配置。Key 只回是否已存与末 4 位
pub(super) async fn api_llm(State(app): State<Shared>) -> R {
    crate::llm::refresh_enterprise(&app).await;
    blocking(move || {
        Ok(j(crate::llm::view(&app.db())))
    })
    .await
}

pub(super) async fn api_llm_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::llm::save(&app.db(), &b).map_err(|(user, e)| err(if user { StatusCode::BAD_REQUEST } else { StatusCode::INTERNAL_SERVER_ERROR }, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

// Bot 选模型的列表 = Pi 里已接好的模型（默认在前）
pub(super) async fn api_llm_more(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::llm::more_view(&app.db())))).await
}

/// 设置 → AI → 配置模型 → 对话：模型与登录都在 Pi（bot_pi/model.rs）。
/// op = catalog（已接好的模型 + 可加的服务商）/ set_key / logout / custom_save / custom_del / default（设为默认）/ test（测试连接）
pub(super) async fn api_llm_pi(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let op = b["op"].as_str().unwrap_or("").to_string();
    let args = b["args"].clone();
    let bad = |e: String| err(StatusCode::BAD_REQUEST, e);
    match op.as_str() {
        "catalog" | "catalog_cached" | "set_key" | "logout" | "custom_save" | "custom_del" => {
            let mut v = if op == "catalog_cached" {
                let k = format!("pi_catalog:{}", crate::bot_chat::pi::files::stamp(&app).map(|s| s.namespace).unwrap_or_default());
                serde_json::from_str(&store::setting(&app.db(), &k, "null")).unwrap_or(Value::Null)
            } else {
                crate::llm::refresh_enterprise(&app).await;
                crate::bot_chat::pi::model::call(&app, &op, args, json!({})).await.map_err(bad)?
            };
            if v.is_null() { return Ok(j(Value::Null)) }
            if op.starts_with("catalog") {
                let db = app.db();
                v["default"] = crate::bot_chat::pi::host::native_model(&db).unwrap_or(Value::Null);
                v["managed"] = json!(crate::llm::enterprise_cfg(&db).map(|c| c.model));
                v["presets"] = crate::llm::view(&db)["presets"].clone();
            }
            Ok(j(v))
        }
        "default" => {
            let (p, id) = (args["provider"].as_str().unwrap_or("").to_string(), args["id"].as_str().unwrap_or("").to_string());
            blocking(move || crate::bot_chat::pi::host::set_native_model(&app, &p, &id).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
        }
        // 账号登录：轻量 Pi 进程，几秒出登录网址；界面轮询 login_state
        "login" => crate::bot_chat::pi::model::login_start(&app, args["provider"].as_str().unwrap_or("")).await.map(|id| j(json!({ "id": id }))).map_err(bad),
        "login_state" => Ok(j(crate::bot_chat::pi::model::login_state(args["id"].as_str().unwrap_or("")))),
        "login_answer" => crate::bot_chat::pi::model::login_answer(args["id"].as_str().unwrap_or(""), args["ask"].as_str().unwrap_or(""), args["value"].as_str().unwrap_or("")).await.map(|_| j(json!({ "ok": true }))).map_err(bad),
        "login_cancel" => { crate::bot_chat::pi::model::login_cancel(); Ok(j(json!({ "ok": true }))) }
        "test" => {
            let id = crate::llm::pi_id(args["provider"].as_str().unwrap_or(""), args["id"].as_str().unwrap_or(""));
            let cfg = store::with_db(&app, move |db| crate::llm::cfg_of(db, &id)).await.map_err(bad)?;
            crate::llm::test(&cfg).await.map(j).map_err(test_err)
        }
        _ => Err(bad("未知操作".into())),
    }
}

pub(super) async fn api_bot_model(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::llm::set_bot_options(&app.db(), &b).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_bot_engine(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::bot_chat::pi::status(&app)))).await
}

pub(super) async fn api_bot_engine_set(State(app):State<Shared>,Json(b):Json<Value>)->R {
    crate::bot_chat::pi::select(&app,b["engine"].as_str().unwrap_or("pi")).await.map(j).map_err(|e|err(StatusCode::BAD_GATEWAY,e))
}

pub(super) async fn api_bot_cancel(State(_app):State<Shared>)->R {crate::bot_chat::pi::cancel_main();Ok(j(json!({"ok":true})))}

pub(super) async fn api_bot_memory(State(app): State<Shared>, Query(q): Query<HashMap<String,String>>) -> R {
    let lease = crate::enterprise::namespace::read_lease().await;
    blocking(move || {
        let _lease = lease;
        let field = |key: &str| q.get(key).map(String::as_str).unwrap_or("");
        let stamp = crate::bot_chat::pi::files::stamp(&app).map_err(|e| err(StatusCode::CONFLICT,e))?;
        let db = app.db();
        if field("project_id") == crate::bot_memory::TEMPLATE {
            crate::bot_memory::ensure_template(&db).map_err(|e| err(StatusCode::BAD_REQUEST,e))?;
        }
        let mut v = crate::bot_memory::browse(&db, crate::bot_memory::MemoryQuery {
            q: field("q"), project: field("project_id"), scope: field("scope"), state: field("state"),
            page: field("page").parse().unwrap_or(1), size: field("size").parse().unwrap_or(50),
            origin: field("origin"), captions: field("captions"), global: false,
        }).map_err(|e| err(StatusCode::BAD_REQUEST,e))?;
        v["namespace"] = json!(stamp.namespace);
        v["epoch"] = json!(stamp.epoch);
        v["paused"] = json!(crate::bot_memory::paused(&db));
        if !field("project_id").is_empty() { v["handoff"] = json!(crate::bot_memory::handoff(&db, field("project_id"))); }
        Ok(j(v))
    }).await
}

pub(super) async fn api_bot_runs(State(app):State<Shared>,Query(q):Query<HashMap<String,String>>)->R{
    let _lease=crate::enterprise::namespace::read_lease().await;
    blocking(move||crate::bot_chat::pi::runs(&app,&q).map(j).map_err(|e|err(StatusCode::BAD_REQUEST,e))).await
}

pub(super) async fn api_bot_memory_save(State(app):State<Shared>,Json(b):Json<Value>)->R {
    let lease = crate::enterprise::namespace::read_lease().await;
    blocking(move || {
        let _lease = lease;
        let stamp = crate::bot_chat::pi::files::stamp(&app).map_err(|e| err(StatusCode::CONFLICT,e))?;
        if b["namespace"] != stamp.namespace || b["epoch"] != stamp.epoch {
            return Err(err(StatusCode::CONFLICT,"记忆身份已改变，请刷新后重试"))
        }
        if let (Some(id), Some(state)) = (b["id"].as_i64(), b["set_state"].as_str()) {
            return crate::bot_memory::set_state(&app.db(), id, b["revision"].as_i64().unwrap_or(-1), state).map(j).map_err(|e| err(if e.contains("刷新") { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST }, e));
        }
        if let (Some(id), true) = (b["id"].as_i64(), b["restore"] == true) {
            return crate::bot_memory::restore(&app.db(), id).map(j).map_err(|e| err(StatusCode::CONFLICT, e));
        }
        if let Some(off) = b["paused"].as_bool() {
            return crate::bot_memory::set_paused(&app.db(), off).map(|_| j(json!({"paused": off}))).map_err(|e| err(StatusCode::BAD_REQUEST, e));
        }
        crate::bot_memory::save(&app.db(),&b,true).map(j).map_err(|e|err(if e.contains("刷新"){StatusCode::CONFLICT}else{StatusCode::BAD_REQUEST},e))
    }).await
}

/// 现在就整理一个项目的规则（不等每小时那次）：出的建议进「待确认」
pub(super) async fn api_bot_memory_review(State(app):State<Shared>,Json(b):Json<Value>)->R {
    let _lease=crate::enterprise::namespace::read_lease().await;
    let p=b["project_id"].as_str().unwrap_or("").to_owned();
    crate::bot_memory::review_rules(&app,&p).await.map(|n|j(json!({"added":n}))).map_err(|e|err(StatusCode::CONFLICT,e))
}

/// 把通用规则补进一个已有项目
pub(super) async fn api_bot_memory_template(State(app):State<Shared>,Json(b):Json<Value>)->R {
    let _lease=crate::enterprise::namespace::read_lease().await;
    let id=b["project_id"].as_i64().ok_or_else(||err(StatusCode::BAD_REQUEST,"缺少 project_id"))?;
    crate::bot_memory::apply_template(&app.db(),id).map(|n|j(json!({"added":n}))).map_err(|e|err(StatusCode::BAD_REQUEST,e))
}

pub(super) async fn api_bot_memory_delete(State(app):State<Shared>,Json(b):Json<Value>)->R {
    let lease = crate::enterprise::namespace::read_lease().await;
    blocking(move || {
        let _lease = lease;
        let stamp = crate::bot_chat::pi::files::stamp(&app).map_err(|e| err(StatusCode::CONFLICT,e))?;
        if b["namespace"] != stamp.namespace || b["epoch"] != stamp.epoch {
            return Err(err(StatusCode::CONFLICT,"记忆身份已改变，请刷新后重试"))
        }
        crate::bot_memory::delete(&app.db(),b["id"].as_i64().unwrap_or(0),b["revision"].as_i64().unwrap_or(0)).map(j).map_err(|e|err(StatusCode::CONFLICT,e))
    }).await
}

pub(super) async fn api_bot_packages(State(app):State<Shared>,Query(q):Q)->R{
    let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    if q.contains_key("q")||q.get("discover").is_some_and(|v|v=="1"){
        let mut v=crate::bot_chat::pi::packages::discover(q.get("q").map(String::as_str).unwrap_or(""),q.get("page").and_then(|s|s.parse().ok()).unwrap_or(1),q.get("size").and_then(|s|s.parse().ok()).unwrap_or(20)).await.map_err(|e|err(StatusCode::BAD_GATEWAY,e))?;
        let _lease=crate::enterprise::namespace::read_lease().await;stamp.check(&app.db()).map_err(|e|err(StatusCode::CONFLICT,e))?;v["namespace"]=json!(stamp.namespace);v["epoch"]=json!(stamp.epoch);return Ok(j(v))
    }
    let _lease=crate::enterprise::namespace::read_lease().await;let mut v=crate::bot_chat::pi::packages::list(&app,&stamp).map_err(|e|err(StatusCode::BAD_REQUEST,e))?;
    let page=q.get("page").and_then(|s|s.parse::<usize>().ok()).unwrap_or(1).max(1);let size=q.get("size").and_then(|s|s.parse::<usize>().ok()).unwrap_or(20).clamp(1,50);
    v["list"]=json!(v["list"].as_array().unwrap().iter().skip((page-1).saturating_mul(size)).take(size).cloned().collect::<Vec<_>>());v["page"]=json!(page);v["size"]=json!(size);Ok(j(v))
}

pub(super) async fn api_bot_packages_set(State(app):State<Shared>,Json(b):Json<Value>)->R{
    let _lease=crate::enterprise::namespace::read_lease().await;let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    if b["namespace"]!=stamp.namespace||b["epoch"]!=stamp.epoch{return Err(err(StatusCode::CONFLICT,"插件身份已改变，请刷新"))}
    crate::bot_chat::pi::packages::mutate(&app,stamp,&b).await.map(j).map_err(|e|err(if e.contains("刷新"){StatusCode::CONFLICT}else{StatusCode::BAD_REQUEST},e))
}

pub(super) async fn api_bot_methods(State(app):State<Shared>,Query(q):Q)->R{
    let _lease=crate::enterprise::namespace::read_lease().await;let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    crate::bot_chat::pi::methods::list(&app,&stamp,&q).map(j).map_err(|e|err(if e=="方法不存在"{StatusCode::NOT_FOUND}else{StatusCode::BAD_REQUEST},e))
}

pub(super) async fn api_bot_methods_set(State(app):State<Shared>,Json(b):Json<Value>)->R{
    let stamp={let _lease=crate::enterprise::namespace::read_lease().await;let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;if b["namespace"]!=stamp.namespace||b["epoch"]!=stamp.epoch{return Err(err(StatusCode::CONFLICT,"方法身份已改变，请刷新"))}stamp};
    crate::bot_chat::pi::methods::mutate(&app,stamp,&b).await.map(j).map_err(|e|err(if e.contains("刷新"){StatusCode::CONFLICT}else if e=="方法不存在"{StatusCode::NOT_FOUND}else{StatusCode::BAD_REQUEST},e))
}

pub(super) async fn api_pi_host(State(app):State<Shared>,Query(q):Q)->R{
    let _lease=crate::enterprise::namespace::read_lease().await;
    let s=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    if let Some(run)=q.get("run_id"){return crate::bot_chat::pi::host::detail(&app,&s,run).map(j).map_err(|e|err(StatusCode::NOT_FOUND,e))}
    if q.get("resources").is_some_and(|v|v=="1"){return crate::bot_chat::pi::host::resource_choices(&app,&s).map(j).map_err(|e|err(StatusCode::BAD_REQUEST,e))}
    crate::bot_chat::pi::host::list(&app,&s,q.get("page").and_then(|v|v.parse().ok()).unwrap_or(1).max(1),q.get("size").and_then(|v|v.parse().ok()).unwrap_or(20).clamp(1,50)).map(j).map_err(|e|err(StatusCode::BAD_REQUEST,e))
}

pub(super) async fn api_pi_host_set(State(app):State<Shared>,Json(b):Json<Value>)->R{
    let s={let _lease=crate::enterprise::namespace::read_lease().await;let s=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
        if b["namespace"]!=s.namespace||b["epoch"]!=s.epoch{return Err(err(StatusCode::CONFLICT,"Pi身份已改变，请刷新"))}s};
    let result=match b["action"].as_str(){
        Some("save")=>{let _lease=crate::enterprise::namespace::read_lease().await;crate::bot_chat::pi::host::save(&app,&s,&b)},
        Some("start")=>crate::bot_chat::pi::host::start(&app,s.clone(),b.clone()).await,
        Some("project")=>{let session=b["session_id"].as_str().ok_or_else(||err(StatusCode::BAD_REQUEST,"缺少项目会话"))?;crate::agent::pi::check_owner(&app.db(),session).map_err(|e|err(StatusCode::NOT_FOUND,e))?;crate::bot_chat::pi::project::control(&app,session,s.clone(),json!({"action":b["operation"],"arguments":b["arguments"]})).await},
        Some("control")=>crate::bot_chat::pi::host::command(&app,&s,b["run_id"].as_str().unwrap_or(""),json!({"action":b["operation"],"arguments":b["arguments"]})).await,
        Some("answer")=>crate::bot_chat::pi::host::command(&app,&s,b["run_id"].as_str().unwrap_or(""),json!({"action":"ui_response","request_id":b["request_id"],"arguments":b["arguments"]})).await,
        _=>Err("未知Pi管理操作".into())
    };
    s.check(&app.db()).map_err(|e|err(StatusCode::CONFLICT,e))?;
    result.map(j).map_err(|e|err(if e.contains("刷新"){StatusCode::CONFLICT}else if e.contains("不存在"){StatusCode::NOT_FOUND}else{StatusCode::BAD_REQUEST},e))
}

pub(super) async fn api_llm_test(State(app): State<Shared>) -> R {
    let cfg = store::with_db(&app, |db| crate::llm::config(db)).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    crate::llm::test(&cfg).await.map(j).map_err(test_err)
}

// 本机文件夹
// 声明式 HTTP 连接器（20e）：平台包里声明、这里填输入与密钥、立即跑一次
/// 外部 MCP 服务：列表 / 新增修改删除（{remove: true}）/ 重新连接取工具 / 调一个工具
pub(super) async fn api_mcp_servers(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, crate::mcp_client::list).await))
}

pub(super) async fn api_mcp_servers_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if b["remove"] == true {
        let id = b["id"].as_str().unwrap_or("").to_string();
        return blocking(move || crate::mcp_client::remove(&app.db(), &id).map(|_| j(json!({ "ok": true }))).map_err(ie)).await;
    }
    let id = {
        let app = app.clone();
        tokio::task::spawn_blocking(move || crate::mcp_client::save(&app.db(), &b)).await.map_err(ie)?.map_err(|e| err(StatusCode::BAD_REQUEST, e))?
    };
    // 新增 / 改了地址或令牌：顺手连一次取工具；连不上也先存着，界面显示原因
    let r = crate::mcp_client::refresh(&app.db, &id).await;
    // need_auth：连不上是因为要授权（没填令牌的 OAuth 服务）——界面接着就去浏览器授权
    let need = r.as_ref().err().is_some_and(|e| e == crate::mcp_oauth::NEED || ["Auth required", "401", "Unauthorized", "invalid_token"].iter().any(|k| e.contains(k)));
    Ok(j(json!({ "id": id, "tools": r.as_ref().ok().map(|v| v["tools"].clone()), "error": r.err(), "need_auth": need })))
}

/// 电脑端用量：与手机用量同一份（quota::report），只算本机。
/// probe=1 时等各家额度读完（抽屉打开时用）；不带时先回记录里的用量，额度过期就在后台重读、回 pending
pub(super) async fn api_ai_usage(State(app): State<Shared>, Query(q): Q) -> R {
    if q.get("lite").is_some_and(|v| v == "1") {
        return Ok(j(store::with_db(&app, crate::quota::own_usage).await));
    }
    Ok(j(crate::quota::report(&app, q.get("probe").is_some_and(|v| v == "1"), false).await))
}

/// OAuth 登录：{id} → 发现授权服务、注册客户端、在浏览器打开授权页；回 {url}（打不开浏览器时界面可以自己开）
pub(super) async fn api_mcp_oauth_start(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_str().unwrap_or("");
    let url = crate::mcp_oauth::start(&app.db, id).await.map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    let opened = open_url(&url).is_ok();
    Ok(j(json!({ "url": url, "opened": opened })))
}

/// 授权页跳回来：换令牌、连一次取工具，给浏览器一页「可以关掉了」
pub(super) async fn api_mcp_oauth_callback(State(app): State<Shared>, Query(q): Q) -> Html<String> {
    let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let r = if !g("error").is_empty() {
        Err(format!("授权没有完成：{}", if g("error_description").is_empty() { g("error") } else { g("error_description") }))
    } else {
        match crate::mcp_oauth::finish(&app.db, g("state"), g("code")).await {
            Ok(id) => crate::mcp_client::refresh(&app.db, &id).await.map(|_| ()),
            Err(e) => Err(e),
        }
    };
    let (title, msg) = match &r {
        Ok(()) => ("授权成功", "囤囤鼠已连上，可以关掉这一页。".to_string()),
        Err(e) => ("授权没有成功", format!("{e}。回到囤囤鼠的「设置 → AI → 外部服务与技能」再试一次。")),
    };
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Html(format!(r#"<!doctype html><meta charset="utf-8"><title>{title}</title><body style="font-family:system-ui,'PingFang SC','Microsoft YaHei',sans-serif;display:grid;place-items:center;height:90vh;margin:0;background:#f4f5f6;color:#1f2622"><div style="text-align:center"><h2 style="margin:0 0 8px">{title}</h2><p style="color:#555">{}</p></div></body>"#, esc(&msg)))
}

/// 默认最近 200 条；`limit` 往前翻（对话记录本身一直留在库里，压缩的只是发给模型的上下文）
pub(super) async fn api_bot_chat(State(app): State<Shared>, Query(q): Q) -> R {
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(200).clamp(1, 20000);
    Ok(j(store::with_db(&app, move |db| crate::bot_chat::list(db, limit)).await))
}

pub(super) async fn api_bot_chat_send(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    super::desk::sends::track(app,b,"bot", |app,b| async move {
        if let Some(id)=b["retry_id"].as_i64(){return crate::bot_chat::retry(&app,id,b["lang"]=="en").await.map_err(|e|err(StatusCode::BAD_REQUEST,e))}
        let images: Vec<String> = b["images"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let r = crate::bot_chat::send(&app, b["text"].as_str().unwrap_or(""), &images, b["lang"] == "en").await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        // 首日漏斗「问过 Bot」：只计成功发出的提问；演示模式不算
        if !crate::demo::on() {
            crate::usage::hit("f:bot_ask");
        }
        Ok(r)
    }).await
}

/// Bot 对话里的图（待办 ①）：?n=<文件名>
pub(super) async fn api_bot_file(State(app): State<Shared>, Query(q): Q) -> axum::response::Response {
    use axum::response::IntoResponse;
    match crate::bot_chat::file(&app, q.get("n").map(|s| s.as_str()).unwrap_or("")) {
        Some((b, mime)) => ([(axum::http::header::CONTENT_TYPE, mime), (axum::http::header::CACHE_CONTROL, "max-age=86400")], b).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) async fn api_bot_chat_decide(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let pick = b["pick"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect());
    crate::bot_chat::decide_pick(&app, b["ok"] == true, b["lang"] == "en", pick).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

// ── Bot 技能──
pub(super) async fn api_bot_skills(State(app): State<Shared>, Query(q): Q) -> R {
    let en = q.get("lang").is_some_and(|l| l == "en");
    store::with_reader(&app, move |db| crate::bot_skills::list(db, en)).await.map(j).map_err(ie)
}

/// 看原文：{path, text, files}
pub(super) async fn api_bot_skills_source(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || crate::bot_skills::source(&app, q.get("id").map_or("", |s| s.as_str()), q.get("path").map(|s| s.as_str())).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))).await
}

pub(super) async fn api_bot_skills_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::bot_skills::set_on(&app.db(), b["id"].as_str().unwrap_or(""), b["on"] == true).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(crate::bot_skills::list(&app.db(), b["lang"] == "en")))
    }).await
}

/// 改技能正文：{id, path?, text, reset?} → 新的技能列表
pub(super) async fn api_bot_skills_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::bot_skills::save_file(&app, b["id"].as_str().unwrap_or(""), b["path"].as_str().unwrap_or(""), b["text"].as_str().unwrap_or(""), b["reset"] == true).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(crate::bot_skills::list(&app.db(), b["lang"] == "en")))
    }).await
}

/// 共用密钥：GET 回 {dir, names}（不回密钥内容）；POST {name, value} 把人在弹窗里填的写成 data/secrets/<name>.key
pub(super) async fn api_secrets(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(json!({ "dir": crate::bot_skills::secrets_dir(&app.data).to_string_lossy(), "names": crate::bot_skills::secret_names(&app.data) })))).await
}

pub(super) async fn api_secret_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::bot_skills::secret_save(&app.data, b["name"].as_str().unwrap_or(""), b["value"].as_str().unwrap_or("")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    }).await
}

pub(super) async fn api_bot_skills_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::bot_skills::remove(&app, b["id"].as_str().unwrap_or("")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(crate::bot_skills::list(&app.db(), b["lang"] == "en")))
    }).await
}

/// 技能版本库：GET ?id= 列快照；POST {id, version} 退回那一版
pub(super) async fn api_bot_memory_history(State(app): State<Shared>, Query(q): Q) -> R {
    let id = q.get("id").and_then(|v| v.parse().ok()).unwrap_or(0);
    blocking(move || crate::bot_memory::history(&app.db(), id).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}
pub(super) async fn api_bot_skills_versions(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || crate::bot_skills::versions(&app, q.get("id").map_or("", |s| s.as_str())).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))).await
}
pub(super) async fn api_bot_skills_restore(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = b["id"].as_str().unwrap_or("").to_string();
        crate::bot_skills::restore(&app, &id, b["version"].as_i64().unwrap_or(0)).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        crate::bot_skills::versions(&app, &id).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

/// 检查更新：{id, apply?} → {changed, version, pushed}；连不上 GitHub 502
pub(super) async fn api_bot_skills_update(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::bot_skills::update(&app, b["id"].as_str().unwrap_or(""), b["apply"] == true, b["lang"] == "en").await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 拖进来的文件 {files: {相对路径: 内容}}，或 {pick: true} 弹选文件夹 → {token, skills}；选框取消回 {token: null}
pub(super) async fn api_bot_skills_stage(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if b["pick"] == true {
        let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
        let dir = tokio::task::spawn_blocking(move || crate::files::pick(en, false)).await.map_err(ie)?.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let Some(dir) = dir else { return Ok(j(json!({ "token": null }))) };
        return tokio::task::spawn_blocking(move || crate::bot_skills::stage_dir(std::path::Path::new(&dir))).await.map_err(ie)?.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e));
    }
    let files: std::collections::BTreeMap<String, String> = b["files"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
    crate::bot_skills::stage(files).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 新对话（旧记录保留）；带 compact_at 则只改压缩线
pub(super) async fn api_bot_chat_new(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        if let Some(n) = b["compact_at"].as_i64() { store::set_setting(&app.db(), "bot_compact_at", &n.clamp(20_000, 2_000_000).to_string()).map_err(ie)?; return Ok(j(json!({ "ok": true }))); }
        crate::bot_chat::fresh(&app).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::CONFLICT, e))
    }).await
}

pub(super) async fn api_bot_chat_clear(State(app): State<Shared>) -> R {
    blocking(move || crate::bot_chat::clear(&app).map(|_| j(json!({ "ok": true }))).map_err(ie)).await
}

pub(super) async fn api_mcp_servers_refresh(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::mcp_client::refresh(&app.db, b["id"].as_str().unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 自动囤：{id, tool, every: 0|1|6|24}；every > 0 时立刻先取一次，不等第一个间隔
pub(super) async fn api_mcp_servers_collect(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (id, tool, every) = (b["id"].as_str().unwrap_or("").to_string(), b["tool"].as_str().unwrap_or("").to_string(), b["every"].as_i64().unwrap_or(0));
    let (a, i, t) = (app.clone(), id.clone(), tool.clone());
    blocking(move || crate::mcp_client::set_collect(&a.db(), &i, &t, every).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await?;
    if every > 0 {
        // 记成「上次 = 0」，后台下一分钟就取；这里不等网络
        let _ = crate::store::with_db(&app, move |db| crate::mcp_client::mark_due(db, &id, &tool)).await;
    }
    Ok(j(crate::store::with_db(&app, |db| crate::mcp_client::list(db)).await))
}

// ── 项目会话──
pub(super) fn agent_err((code, e): (u16, String)) -> Response {
    err(StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST), e)
}

/// 这台电脑上的 AI：recheck=1 重新查一遍
pub(super) async fn api_agent_ai(State(app):State<Shared>,Query(q): Q) -> R {
    Ok(j(crate::agent::ai_list(&app,q.get("recheck").is_some_and(|v| v == "1")).await))
}

pub(super) fn ag_fail((code, e): crate::agent::Fail) -> Response {
    err(if code.starts_with("no_") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e)
}

async fn agent_message(app: &Shared, mut b: Value) -> Result<(Value, String), Response> {
    let lease = crate::enterprise::namespace::shared_read_lease().await;
    lease.blocking(app, move |app| {
        crate::enterprise::namespace::check_sender(&app.db()).map_err(|e| err(StatusCode::CONFLICT, e))?;
        let images = b["images"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let imgs = crate::agent::save_imgs(&app.data, images).map_err(ag_fail)?;
        let text = format!("{}{imgs}", b["text"].as_str().unwrap_or(""));
        if let Some(obj) = b.as_object_mut() {
            obj.remove("images");
        }
        Ok((b, text))
    }).await
}

/// 电脑上开会话（原来只有手机能说话）：project 是目录连接器的编号；图片是 data URL；item 是从哪张卡片交给 AI 的
pub(super) async fn api_agent_open(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    super::desk::sends::track(app,b,"open", |app,b| async move {
        let (b, text) = agent_message(&app, b).await?;
        let pick = (b["model"].as_str(), b["effort"].as_str());
        let id = crate::agent::open(&app, b["project"].as_str().unwrap_or(""), b["agent"].as_str().unwrap_or("claude"), &text, None, pick).await.map_err(ag_fail)?;
        if b["item"].is_i64() || b["team_item"].is_object() {
            let lease = crate::enterprise::namespace::shared_read_lease().await;
            let sid = id.clone();
            lease.blocking(&app, move |app| {
                crate::enterprise::namespace::check_sender(&app.db()).map_err(|e| err(StatusCode::CONFLICT, e))?;
                if let Some(item) = b["item"].as_i64() {
                    crate::agent::set_item(app, &sid, item);
                }
                if b["team_item"].is_object() {
                    crate::team::ai_link(&app.db(), &sid, &b["team_item"], b["agent"].as_str().unwrap_or("claude")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
                }
                Ok::<(), Response>(())
            }).await?;
        }
        Ok(json!({ "session": id }))
    }).await
}

pub(super) async fn api_agent_say(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    super::desk::sends::track(app,b,"say", |app,b| async move {
        if crate::term::open_now(b["session"].as_str().unwrap_or("")) {
            return Err(err(StatusCode::CONFLICT, "终端仍在运行，退出后回到此处继续对话"));
        }
        let (b, text) = agent_message(&app, b).await?;
        crate::agent::say(&app, b["session"].as_str().unwrap_or(""), &text, None).await.map_err(ag_fail)?;
        Ok(json!({ "ok": true }))
    }).await
}

/// 换这个会话的模型 / 思考强度（同手机的 set）：空闲就关，下一句按新参数接着起
pub(super) async fn api_agent_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::agent::set(&app, b["session"].as_str().unwrap_or(""), b["model"].as_str(), b["effort"].as_str()).map_err(ag_fail)?;
    Ok(j(json!({ "ok": true })))
}

/// 切到终端：分出新会话、起内嵌终端；已经开着就直接接上
pub(super) async fn api_agent_term(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let s = b["session"].as_str().unwrap_or("").to_string();
        crate::term::open(&app, &s, b["cols"].as_u64().unwrap_or(100) as u16, b["rows"].as_u64().unwrap_or(30) as u16).map(|cmd| j(json!({ "cmd": cmd }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_agent_term_close(Json(b): Json<Value>) -> R {
    crate::term::kill(b["session"].as_str().unwrap_or(""));
    Ok(j(json!({ "ok": true })))
}

/// 终端的字节流：先补发已有输出，再一边转发新输出、一边把键盘输入（文本帧 {t:in,d} / {t:size,c,r}）写进终端
pub(super) async fn api_agent_term_ws(State(app): State<Shared>, ws: axum::extract::ws::WebSocketUpgrade, Query(q): Q) -> Response {
    use axum::extract::ws::Message;
    let session = q.get("session").cloned().unwrap_or_default();
    ws.on_upgrade(move |mut sock| async move {
        let Some((first, mut rx)) = crate::term::attach(&session) else {
            let _ = sock.send(Message::Text("\r\n[终端没有开着]\r\n".into())).await;
            return;
        };
        if !first.is_empty() && sock.send(Message::Binary(first.into())).await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                got = rx.recv() => match got {
                    Ok(b) => if sock.send(Message::Binary(b.into())).await.is_err() { break },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => { let _ = sock.send(Message::Text("\r\n[终端已退出]\r\n".into())).await; break }
                },
                m = sock.recv() => match m {
                    Some(Ok(Message::Text(t))) => {
                        let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
                        match v["t"].as_str() {
                            Some("in") => crate::term::input(&session, v["d"].as_str().unwrap_or("").as_bytes()),
                            Some("size") => crate::term::resize(&session, v["c"].as_u64().unwrap_or(100) as u16, v["r"].as_u64().unwrap_or(30) as u16),
                            // 粘贴的图：存成文件，路径按「粘贴」送进去，Claude Code / Codex 都把图片路径认成附图
                            Some("img") => match crate::agent::save_imgs(&app.data, std::slice::from_ref(&v["d"])) {
                                Ok(s) => {
                                    let path = s.trim().trim_start_matches("[[img:").trim_end_matches("]]");
                                    if !path.is_empty() {
                                        crate::term::input(&session, format!("\x1b[200~{path}\x1b[201~").as_bytes());
                                    }
                                }
                                Err((_, e)) => { let _ = sock.send(Message::Text(format!("\r\n[图片粘贴失败：{e}]\r\n").into())).await; }
                            },
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Binary(b))) => crate::term::input(&session, &b),
                    Some(Ok(_)) => {}
                    _ => break,
                }
            }
        }
    })
}

/// 会话里的图：只给 数据目录/agent-img 下的文件
pub(super) async fn api_agent_img(State(app): State<Shared>, Query(q): Q) -> R {
    let name = q.get("f").cloned().unwrap_or_default();
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return Err(err(StatusCode::BAD_REQUEST, "文件名无效"));
    }
    let b = tokio::fs::read(app.data.join("agent-img").join(&name)).await.map_err(|_| err(StatusCode::NOT_FOUND, "图片不在了"))?;
    let ct = if name.ends_with(".png") { "image/png" } else if name.ends_with(".gif") { "image/gif" } else if name.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
    Ok(([(header::CONTENT_TYPE, ct)], b).into_response())
}

const MEDIA_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif", "mp4", "webm", "mov", "m4v", "mp3", "wav", "m4a", "ogg", "flac"];

fn ext_in(p: &std::path::Path, list: &[&str]) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| list.contains(&e.to_ascii_lowercase().as_str())) }

/// 回复里写到的本机文件：要完整路径，不去别的主机；「main.rs:12」「#L12」是第几行，不算文件名
fn said_file(p: &str) -> Option<std::path::PathBuf> {
    let bare = &p[..p.char_indices().skip(2).find(|(_, c)| matches!(c, ':' | '#')).map_or(p.len(), |x| x.0)];
    [p, bare].into_iter().filter(|p| !crate::agent::link_is_net(p)).map(std::path::PathBuf::from).find(|p| p.is_absolute() && p.exists())
}

/// 点回复里的文件名：网页和文档用默认程序打开；程序、脚本、压缩包和不认识的只在文件夹里选中，不运行
pub(super) async fn api_agent_file(Json(b): Json<Value>) -> R {
    const DOC: &[&str] = &["html", "htm", "pdf", "md", "markdown", "txt", "log", "csv", "tsv", "json", "jsonl", "yaml", "yml", "toml", "docx", "xlsx", "pptx", "svg"];
    blocking(move || {
        let p = said_file(b["p"].as_str().unwrap_or("")).and_then(|p| std::path::absolute(p).ok()).ok_or_else(|| err(StatusCode::NOT_FOUND, "文件已经不在了"))?;
        open_path(&p, p.is_file() && !ext_in(&p, DOC) && !ext_in(&p, MEDIA_EXT)).map_err(ie)?;
        Ok(j(json!({ "ok": true })))
    }).await
}

/// 回复里指到本机的图片 / 视频 / 音频（支持 Range）：只给这几类文件，要完整路径
pub(super) async fn api_agent_media(Query(q): Q, req: axum::extract::Request) -> axum::response::Response {
    use tower::ServiceExt;
    let Some(path) = said_file(q.get("p").map_or("", String::as_str)).filter(|p| ext_in(p, MEDIA_EXT) && p.is_file()) else { return (StatusCode::NOT_FOUND, "not found").into_response() };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub(super) async fn api_agent(State(app): State<Shared>, Query(q): Q) -> R {
    let mut v = crate::agent::view(&app, q.get("sid").map(String::as_str).unwrap_or("")).await;
    v["crews"] = json!(store::with_reader(&app, crate::crew::list).await.map_err(ie)?);
    Ok(j(v))
}

pub(super) async fn api_agent_add(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::agent::add_project(&app, &b).await.map(j).map_err(agent_err)
}

pub(super) async fn api_agent_update(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::agent::update_project(&app, &b).await.map(j).map_err(agent_err)
}

pub(super) async fn api_agent_project_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::remove_project(&app, b["id"].as_str().unwrap_or("")).map(j).map_err(agent_err)
    }).await
}

pub(super) async fn api_agent_custom(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::agent::add_custom(&app, &b).await.map(j).map_err(agent_err)
}

pub(super) async fn api_agent_custom_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::remove_custom(&app, b["id"].as_str().unwrap_or("")).map(j).map_err(agent_err)
    }).await
}

pub(super) async fn api_agent_session(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = q.get("id").cloned().unwrap_or_default();
        let before = q.get("before").and_then(|b| b.parse().ok());
        let limit = q.get("limit").and_then(|b| b.parse().ok()).unwrap_or(100);
        crate::llm::flush_usage(&app.db());   // 今天用了多少 token 要算上还没写进库的
        crate::agent::hist(&*app.reader().map_err(ie)?, &id, before, limit).map(j).ok_or_else(|| err(StatusCode::NOT_FOUND, "没有该会话"))
    }).await
}

pub(super) async fn api_agent_decide(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        match crate::agent::decide(&app, b["rid"].as_str().unwrap_or(""), b["choice"].as_str().unwrap_or(""), &b["answers"], b["text"].as_str(), "pc") {
            Ok(r) => Ok(j(json!({ "result": r }))),
            Err(("no_session", e)) => Err(err(StatusCode::NOT_FOUND, e)),
            Err((_, e)) => Err(err(StatusCode::BAD_REQUEST, e)),
        }
    }).await
}

pub(super) async fn api_agent_stop(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::stop(&app, b["session"].as_str().unwrap_or("")).map(|_| j(json!({ "ok": true }))).map_err(|(_, e)| err(StatusCode::NOT_FOUND, e))
    }).await
}

pub(super) async fn api_agent_now(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::send_now(&app, b["session"].as_str().unwrap_or("")).map(|_| j(json!({ "ok": true }))).map_err(|(_, e)| err(StatusCode::CONFLICT, e))
    }).await
}

pub(super) async fn api_agent_handoff(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::handoff(&app, b["session"].as_str().unwrap_or("")).map(j).map_err(agent_err)
    }).await
}

pub(super) async fn api_agent_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::remove_session(&app, b["session"].as_str().unwrap_or("")).map(j).map_err(agent_err)
    }).await
}

/// 看板「交给…」：把事项交给项目里的一个会话
pub(super) async fn api_agent_assign(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::agent::assign_item(&app, b["session"].as_str().unwrap_or(""), b["item"].as_i64().unwrap_or(0)).await.map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 项目小组：session = 这个会话在的群（按它自己的项目在前）；project = 指定的群；before 往前翻
pub(super) async fn api_agent_crew(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let before = q.get("before").and_then(|b| b.parse().ok());
        let groups = match q.get("project").and_then(|p| p.parse::<i64>().ok()) {
            Some(p) => vec![p],
            None => crate::crew::groups_of(&db, q.get("session").map(String::as_str).unwrap_or("")),
        };
        Ok(j(json!({ "groups": groups.iter().map(|g| { let mut v = crate::crew::read(&db, *g, before, 50); crate::crew::answers(&db, &mut v); v }).collect::<Vec<_>>() })))
    }).await
}

/// 人在小组里说一句（to 空 = 只记录）
pub(super) async fn api_agent_crew_say(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let to: Vec<String> = b["to"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let (b, text) = agent_message(&app, b).await?;
    crate::crew::say(&app, b["project"].as_i64().unwrap_or(0), "me", &to, &text).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 人拉进 / 移出成员
pub(super) async fn api_agent_crew_member(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::crew::set_member(&app.db(), b["project"].as_i64().unwrap_or(0), b["session"].as_str().unwrap_or(""), b["on"].as_bool().unwrap_or(true)).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

/// 看板「等…」：设事项的上游（after 是 id 数组，空 = 不等）
pub(super) async fn api_work_deps(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let r = crate::work::agent_item(&app.db(), &json!({ "id": b["id"], "after": b["after"] }), "你").map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e));
        crate::agent::DEP_KICK.notify_one();
        r
    }).await
}

pub(super) async fn api_agent_rename(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::agent::rename(&app, b["session"].as_str().unwrap_or(""), b["title"].as_str().unwrap_or("")).map(|_| j(json!({ "ok": true }))).map_err(|(_, e)| err(StatusCode::BAD_REQUEST, e))
    }).await
}

/// 首页「你」：时间屏 + 这周的画像（没有就 null）+ 画像屏出不出现
pub(super) async fn api_me(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let range = if q.get("range").map(String::as_str) == Some("today") { "today" } else { "week" };
        let r = crate::me::raw(&app, range);
        let db = app.reader().map_err(ie)?;
        Ok(j(json!({ "time": crate::me::time(&db, range, &r), "portrait": crate::me::stored(&db), "can": crate::me::can(&db) })))
    })
    .await
}

/// act = new（这周还没有、或刚说了「不像我」就生成）/ line（换一种表达）/ not_me（不像我：记下理由 why，以后避开）
pub(super) async fn api_me_portrait(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let act = b["act"].as_str().unwrap_or("new").to_string();
    if act == "not_me" {
        let why = b["why"].as_str().unwrap_or("").to_string();
        return blocking(move || crate::me::not_me(&app.db(), &why).map(|_| j(json!({ "ok": true }))).map_err(ie)).await;
    }
    if act == "new" {
        if let Some(p) = store::with_db(&app, |db| crate::me::stored(db)).await.filter(|p| p["not_me"] != json!(true)) {
            return Ok(j(p));
        }
    }
    crate::me::generate(&app, &act).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 平台包装上 / 更新后，已装成 Claude Code 技能的配方跟着重写；卸载时删掉。失败只打日志
pub(super) fn sync_skills(app: &Shared, pack_id: &str, uninstall: bool) {
    let Some(root) = crate::skills::root() else { return };
    let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
    for rid in crate::skills::installed(&root).into_iter().filter(|r| r.split('/').next() == Some(pack_id)) {
        let res = if uninstall {
            crate::skills::remove(&root, &rid).map(|_| ())
        } else {
            match crate::registry::recipe(&app.data, &rid, en) {
                Some((title, md, _, _)) => crate::skills::install(&root, &rid, &title, &md).map(|_| ()),
                None => Ok(()),
            }
        };
        if let Err(e) = res {
            crate::elog!("[nuttle] 同步技能 {rid} 失败: {e}");
        }
    }
}

pub(super) fn skills_root() -> Result<std::path::PathBuf, Response> {
    crate::skills::root().ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "未找到用户主目录，无法定位 Claude Code 的技能目录"))
}

/// 把一份配方装成 Claude Code 技能：只在用户点击时调用
pub(super) async fn api_skill_install(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let id = body["id"].as_str().unwrap_or("").trim();
        let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
        let (title, md, _, _) = crate::registry::recipe(&app.data, id, en).ok_or_else(|| err(StatusCode::NOT_FOUND, "该配方不存在"))?;
        let root = skills_root()?;
        let dir = crate::skills::install(&root, id, &title, &md).map_err(|e| err(StatusCode::CONFLICT, e))?;
        Ok(j(json!({ "ok": true, "name": crate::skills::skill_name(id), "path": dir.to_string_lossy() })))
    })
    .await
}

pub(super) async fn api_skill_remove(Json(body): Json<Value>) -> R {
    let id = body["id"].as_str().unwrap_or("").trim();
    let removed = crate::skills::remove(&skills_root()?, id).map_err(|e| err(StatusCode::CONFLICT, e))?;
    Ok(j(json!({ "ok": true, "removed": removed })))
}

/// 设置页「添加到 Claude Code」：替用户执行一次 claude mcp add（user 范围，所有项目都能用）。
/// 已经加过算成功；没装 Claude Code 就把原话报回去，界面上仍可复制命令手动执行。
pub(super) async fn api_mcp_claude_code() -> R {
    let out = tokio::task::spawn_blocking(|| {
        let url = format!("http://127.0.0.1:{}/mcp", crate::PORT);
        let args = ["mcp", "add", "--transport", "http", "--scope", "user", "nuttle", url.as_str()];
        // claude 在 Windows 上多是 npm 装的 claude.cmd，要经 cmd 才找得到
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("cmd").arg("/C").arg("claude").args(args)
                .creation_flags(0x0800_0000).output() // CREATE_NO_WINDOW
        }
        #[cfg(not(windows))]
        std::process::Command::new("claude").args(args).output()
    })
    .await
    .map_err(ie)?
    .map_err(ie)?;
    let msg = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
    if out.status.success() {
        return Ok(j(json!({ "ok": true, "already": false })));
    }
    if msg.contains("already exists") {
        return Ok(j(json!({ "ok": true, "already": true })));
    }
    Err(err(StatusCode::BAD_REQUEST, if msg.is_empty() { "claude 命令执行失败".into() } else { msg }))
}

pub(super) async fn api_bot_input(State(app):State<Shared>,Query(q):Q,body:axum::body::Bytes)->R {
    let name=q.get("name").cloned().unwrap_or_default();
    let _lease=crate::enterprise::namespace::read_lease().await;
    crate::bot_chat::pi::files::upload(&app,&name,&body).map(j).map_err(|e|err(StatusCode::BAD_REQUEST,e))
}

pub(super) async fn api_bot_input_info(State(app):State<Shared>,Query(q):Q)->R {
    let _lease=crate::enterprise::namespace::read_lease().await;
    let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    crate::bot_chat::pi::files::info(&app,&stamp,"inputs",q.get("id").map(String::as_str).unwrap_or("")).map(j).map_err(|e|err(StatusCode::BAD_REQUEST,e))
}

pub(super) async fn api_bot_file_task(State(app):State<Shared>,Json(b):Json<Value>)->R {
    super::desk::sends::track(app,b,"files", |app,b| async move {
        let ids=b["input_ids"].as_array().ok_or_else(||err(StatusCode::BAD_REQUEST,"缺少input_ids"))?.iter().map(|v|v.as_str().map(String::from).ok_or_else(||err(StatusCode::BAD_REQUEST,"文件编号必须是字符串"))).collect::<Result<Vec<_>,_>>()?;
        crate::bot_chat::dispatch_files(&app,b["text"].as_str().unwrap_or(""),&ids,b["lang"]=="en").await.map_err(|e|err(StatusCode::BAD_REQUEST,e))
    }).await
}

pub(super) async fn api_bot_artifact(State(app):State<Shared>,Query(q):Q)->R {
    let _lease=crate::enterprise::namespace::read_lease().await;
    let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
    let(m,bytes)=crate::bot_chat::pi::files::get(&app,&stamp,"artifacts",q.get("id").map(String::as_str).unwrap_or("")).map_err(|e|err(StatusCode::NOT_FOUND,e))?;
    let filename=m["name"].as_str().unwrap_or("download");
    let encoded=filename.as_bytes().iter().map(|b|format!("%{b:02X}")).collect::<String>();
    let mut response=bytes.into_response();let h=response.headers_mut();
    h.insert(header::CONTENT_TYPE,HeaderValue::from_static("application/octet-stream"));
    h.insert(header::CONTENT_DISPOSITION,HeaderValue::from_str(&format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded}")).map_err(|_|err(StatusCode::BAD_REQUEST,"文件名无效"))?);
    h.insert("x-content-type-options",HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
    Ok(response)
}

pub(super) async fn api_bot_artifact_save(State(app):State<Shared>,Json(b):Json<Value>)->R{
    let id=b["id"].as_str().filter(|id|crate::bot_chat::pi::files::valid_id(id)).ok_or_else(||err(StatusCode::BAD_REQUEST,"文件编号不正确"))?.to_string();
    let _lease=crate::enterprise::namespace::read_lease().await;
    blocking(move||{
        let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;
        crate::bot_chat::pi::files::info(&app,&stamp,"artifacts",&id).map_err(|e|err(StatusCode::NOT_FOUND,e))?;
        crate::bot_chat::pi::files::save_artifact(&app,&stamp,&id).map(j).map_err(ie)
    }).await
}

pub(super) async fn api_bot_artifact_preview(State(app):State<Shared>,Query(q):Q)->R{
    let id=q.get("id").filter(|id|crate::bot_chat::pi::files::valid_id(id)).ok_or_else(||err(StatusCode::BAD_REQUEST,"文件编号不正确"))?.to_string();
    let sheet=q.get("sheet").map(|s|s.parse::<usize>()).transpose().map_err(|_|err(StatusCode::BAD_REQUEST,"工作表编号无效"))?.unwrap_or(0);
    let _lease=crate::enterprise::namespace::read_lease().await;
    blocking(move||{let stamp=crate::bot_chat::pi::files::stamp(&app).map_err(|e|err(StatusCode::CONFLICT,e))?;crate::bot_chat::pi::preview::artifact(&app,&stamp,&id,sheet).map(j).map_err(|e|err(StatusCode::NOT_FOUND,e))}).await
}
