//! 知识、分析、简报、事物、拆解、群聊问答。
use super::*;

/// 首页：今天新增、各平台囤到的（按平台 / 类型计数 + 最近几条）、最近的下载
// ---- 洞察：划范围、建任务、看结果；分析由用户自己的 Agent 经 MCP 做 ----

/// 洞察的范围要把全部内容解析一遍（开发版几秒）：按数据游标缓存。
pub(super) static INSIGHT_BASE: Swr = Swr::new(4);

/// 去掉平台与勾选之后的范围算出的全部条目（平台在结果上再筛，见 Scope::without_platforms）。游标一变就当场重算，不给上次的
pub(super) fn insight_base(app: &Shared, wide: crate::insights::Scope, ver: &str) -> Result<Arc<Value>, String> {
    let a = app.clone();
    INSIGHT_BASE.get(&format!("{wide:?}"), ver, 600, false, move || a.reader().and_then(|db| crate::insights::resolve(&db, &wide)).map(Value::Array).map_err(|e| e.to_string()))
}

pub(super) async fn api_insights(State(app): State<Shared>) -> R {
    tokio::task::spawn_blocking(move || {
        let db = app.reader().map_err(ie)?;
        Ok(j(json!({
            "scenarios": crate::insights::scenarios_json(),
            "jobs": crate::insights::list(&db, None).map_err(ie)?,
        })))
    })
    .await
    .map_err(ie)?
}

pub(super) async fn api_insight_create(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let scope = crate::insights::parse_scope(&body["scope"]).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    tokio::task::spawn_blocking(move || {
        // 条数与预览同样取法、取同一份缓存：与刚看到的「将分析 N 条」一致，也不在全局写锁里把全部内容再算一遍
        let db = app.reader().map_err(ie)?;
        let n = if scope.has_items() {
            crate::insights::counts(&crate::insights::resolve(&db, &scope).map_err(ie)?)
        } else {
            let all = insight_base(&app, scope.without_platforms(), &data_cursor(&db)).map_err(ie)?;
            crate::insights::counts(&scope.keep_platforms(all.as_array().map(Vec::as_slice).unwrap_or_default()))
        };
        let id = crate::insights::create(&app.db(), body["scenario"].as_str().unwrap_or(""), &body["scope"], body["title"].as_str().unwrap_or(""), n)
            .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "id": id })))
    })
    .await
    .map_err(ie)?
}

pub(super) fn insight_id(q: &HashMap<String, String>) -> Result<i64, Response> {
    q.get("id").and_then(|s| s.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))
}

pub(super) async fn api_insight_job(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = insight_id(&q)?;
        let db = app.reader().map_err(ie)?;
        let mut job = crate::insights::get(&db, id).map_err(ie)?.ok_or_else(|| err(StatusCode::NOT_FOUND, format!("分析 {id} 不存在")))?;
        job["prompt"] = json!(crate::insights::prompt(id, store::setting(&db, "ui_lang", "zh") == "en"));
        // 定时分析：这个分析在不在按期自动跑
        job["watching"] = json!(crate::digest::watching(&db, id, &job["scope"]));
        Ok(j(job))
    })
    .await
}

/// 定时分析开 / 关：{job_id, on}
pub(super) async fn api_insight_watch(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = b["job_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 job_id"))?;
        crate::digest::set_watch(&app.db(), id, b["on"].as_bool().unwrap_or(true)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_insight_delete(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = insight_id(&q)?;
        if !crate::insights::delete(&app.db(), id).map_err(ie)? {
            return Err(err(StatusCode::NOT_FOUND, format!("分析 {id} 不存在")));
        }
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 用用户自己的模型处理一个任务：校验完立刻返回，后台跑；进度与失败原因在任务对象的 `run` 里
pub(super) async fn api_insight_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
        let (cfg, en) = {
            let db = app.db();
            if crate::insights::get(&db, id).map_err(ie)?.is_none() {
                return Err(err(StatusCode::NOT_FOUND, format!("分析 {id} 不存在")));
            }
            let cfg = crate::llm::config(&db).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            // 首次发往这个地址要用户确认（方案第七节）；地址一改就要重新确认
            if !crate::llm::consented(&db, &cfg) {
                if b["consent"] != true {
                    return Err(err(StatusCode::BAD_REQUEST, format!("需先确认：该任务的数据将发送到 {}", cfg.base_url)));
                }
                crate::llm::consent(&db, &cfg).map_err(ie)?;
            }
            (cfg, store::setting(&db, "ui_lang", "zh") == "en")
        };
        spawn_builtin(&app, id, cfg, en, "ui").map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_kb(State(app): State<Shared>) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        Ok(j(json!({ "topics": crate::kb::topics(&db).map_err(ie)?, "config": crate::kb::config(&db),
                     "run": crate::kb::last_run(&db).map_err(ie)?, "running": crate::kb::running() })))
    })
    .await
}

pub(super) async fn api_kb_topic_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = crate::kb::save_topic(&app.db(), &b).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true, "id": id })))
    })
    .await
}

pub(super) async fn api_kb_topic_delete(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = q.get("id").and_then(|s| s.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
        crate::kb::delete_topic(&app.db(), id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_kb_topic(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = q.get("id").and_then(|s| s.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
        crate::kb::topic_page(&*app.reader().map_err(ie)?, id).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))
    })
    .await
}

pub(super) async fn api_kb_claims(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let ids: Vec<i64> = q.get("ids").map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
        if ids.is_empty() { return Err(err(StatusCode::BAD_REQUEST, "缺少 ids")); }
        crate::kb::claims_by_ids(&*app.reader().map_err(ie)?, &ids).map(|c| j(json!({ "claims": c }))).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
}

pub(super) async fn api_kb_link(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
        let topic = b["topic_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 topic_id"))?;
        crate::kb::link(&app.db(), topic, &s("platform"), &s("kind"), &s("id"), b["on"].as_bool().unwrap_or(true)).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_kb_links(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
        Ok(j(json!(crate::kb::links_of(&*app.reader().map_err(ie)?, g("platform"), g("kind"), g("id")).map_err(ie)?)))
    })
    .await
}

pub(super) async fn api_kb_verdict(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = b["claim_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 claim_id"))?;
        let db = app.db();
        if let Some(expected) = b.get("expected") {
            if !crate::kb::matches_review(&db, id, expected).map_err(ie)? {
                return Err(err(StatusCode::CONFLICT, "结论或证据已变化，请重新核对 / The conclusion or evidence has changed. Review again."));
            }
        }
        crate::kb::set_verdict(&db, id, b["verdict"].as_str()).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

/// 要用用户的模型：没配就说明；第一次发往这个地址要用户确认（同洞察）
pub(super) fn kb_model(app: &Shared, b: &Value) -> Result<(crate::llm::Cfg, bool), Response> {
    let db = app.db();
    let cfg = crate::llm::config(&db).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    if !crate::llm::consented(&db, &cfg) {
        if b["consent"] != true {
            return Err(err(StatusCode::BAD_REQUEST, format!("需先确认：内容将发送到 {}", cfg.base_url)));
        }
        crate::llm::consent(&db, &cfg).map_err(ie)?;
    }
    Ok((cfg, store::setting(&db, "ui_lang", "zh") == "en"))
}

pub(super) async fn api_kb_compile(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let (cfg, en) = kb_model(&app, &b)?;
        if let Some(m) = b["mode"].as_str() {
            crate::know::prepare_run(&app.db(), m).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        }
        let run = crate::kb::spawn(&app, cfg, en, "ui").map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true, "run": run })))
    })
    .await
}

/// 只合并一个主题：不读新原文，用你的模型把页上说同一件事的方案并成一条
pub(super) async fn api_kb_consolidate(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let topic = b["topic_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 topic_id"))?;
        let (cfg, en) = kb_model(&app, &b)?;
        let run = crate::kb::spawn_consolidate(&app, topic, cfg, en).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true, "run": run })))
    })
    .await
}

pub(super) async fn api_kb_stop(State(app): State<Shared>) -> R {
    blocking(move || {
        crate::kb::stop(&app.db());
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_kb_suggest(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let a = app.clone();
    let (cfg, en) = tokio::task::spawn_blocking(move || kb_model(&a, &b)).await.map_err(ie)??;
    crate::tasks::track(&app, "kb", "ui", "suggest", "推荐知识主题", crate::kb::suggest(&app.db, &cfg, en), |_| "推荐了几个主题".to_string()).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 知识页导出成 Markdown，存到导出目录
pub(super) async fn api_kb_export(State(app): State<Shared>) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let md = crate::kb::to_markdown(&db).map_err(ie)?;
        std::fs::create_dir_all(&app.exports).map_err(ie)?;
        let file = app.exports.join(format!("{}-{}.md", if store::setting(&db, "ui_lang", "zh") == "en" { "knowledge" } else { "知识" }, store::stamp()));
        std::fs::write(&file, md).map_err(ie)?;
        Ok(j(json!({ "file": file.to_string_lossy() })))
    })
    .await
}

/// 从主题发起分析：范围是归进这个主题的内容（最近 500 条）；建好由界面接着「用我的模型」或交给你的 AI
pub(super) async fn api_kb_analyze(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let topic = b["topic_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 topic_id"))?;
        let scenario = b["scenario"].as_str().unwrap_or("");
        let (name, scope) = crate::kb::analyze_scope(&app.db(), topic).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let n = crate::insights::count(&*app.reader().map_err(ie)?, &scope).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let en = store::setting(&app.db(), "ui_lang", "zh") == "en";
        let sc = crate::insights::SCENARIOS.iter().find(|s| s.id == scenario).ok_or_else(|| err(StatusCode::BAD_REQUEST, "未知的做法"))?;
        let id = crate::insights::create(&app.db(), scenario, &scope, &format!("{} · {name}", sc.title[en as usize]), n).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "id": id })))
    })
    .await
}

/// 用用户自己的模型在后台处理一个洞察任务。洞察页与每日整理共用；同意与否由调用方先查
pub(crate) fn spawn_builtin(app: &Shared, id: i64, cfg: crate::llm::Cfg, en: bool, origin: &'static str) -> Result<(), String> {
    let stop = crate::insights::begin(id, &cfg.model)?;
    let a = app.clone();
    let title: String = app.db().query_row("SELECT title FROM insight_jobs WHERE id=?1", [id], |r| r.get(0)).unwrap_or_else(|_| format!("分析 #{id}"));
    tokio::spawn(async move {
        let run = crate::insights::run_builtin(&a.db, id, &cfg, en, &stop);
        let r = crate::tasks::track(&a, "insight", origin, &id.to_string(), &title, run, |_| "分析完成".to_string()).await;
        if let Err(e) = &r {
            crate::elog!("[nuttle] 洞察任务 {id} 用模型处理没完成：{e}");
        }
        crate::insights::finish(id, &cfg.model, &r);
    });
    Ok(())
}

/// 知识首页：我会的、我在跟的、更新状态、重复的能力、正在评估的需求
pub(super) async fn api_know(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::know::home(&*app.reader().map_err(ie)?)))).await
}

/// 贴进来一句：问题出做法，需求交给 Bot 评估；force = question / need（判断错了时改）
pub(super) async fn api_know_ask(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::know::ask(&app, b["text"].as_str().unwrap_or(""), b["topic_id"].as_i64(), b["force"].as_str()).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_know_ability(State(app): State<Shared>, Query(q): Q) -> R {
    let id = q.get("id").and_then(|v| v.parse().ok()).unwrap_or(0);
    blocking(move || crate::know::ability(&app.db(), id).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))).await
}

/// 重复的能力：same=true 并成一个（from 并进 into），false 记下「分开留」
pub(super) async fn api_know_merge(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let (a, c) = (b["from"].as_i64().unwrap_or(0), b["into"].as_i64().unwrap_or(0));
        let r = if b["same"] == false { crate::know::keep_apart(&app.db(), a, c).map_err(|e| e.to_string()) } else { crate::things::merge(&app.db(), a, c) };
        r.map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_know_assess(State(app): State<Shared>, Query(q): Q) -> R {
    let id = q.get("id").and_then(|v| v.parse().ok()).unwrap_or(0);
    blocking(move || crate::know::assess_page(&*app.reader().map_err(ie)?, id).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))).await
}

pub(super) async fn api_know_convert(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::know::convert(&app.db(), &b).map(j).map_err(review_error)).await
}

pub(super) async fn api_know_case_link(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::know::link_case(&app.db(), b["id"].as_i64().unwrap_or(0), b["project_id"].as_i64().unwrap_or(0)).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_know_records(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::know::records(&*app.reader().map_err(ie)?)))).await
}

/// 这次更新变了什么：run 不给就取最近一次改过方案的（topic 给了只看这个主题）
pub(super) async fn api_know_changes(State(app): State<Shared>, Query(q): Q) -> R {
    let topic = q.get("topic").and_then(|v| v.parse().ok());
    let run = q.get("run").and_then(|v| v.parse().ok());
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let run = run.or_else(|| crate::know::last_change_run(&db, topic)).ok_or_else(|| err(StatusCode::NOT_FOUND, "尚无更新修改过方案"))?;
        Ok(j(crate::know::changes(&db, run, topic)))
    })
    .await
}

/// 攒了多少没编、几种跑法各估多少 token（扫一遍内容，不占库锁）
pub(super) async fn api_kb_plan(State(app): State<Shared>) -> R {
    blocking(move || store::read_outside(&app.db, crate::know::plan).map(j).map_err(ie)).await
}

// 零件：详情页「拆解」栏
pub(super) fn part_ref(q: &Value) -> Result<(String, String, String), Response> {
    let g = |k: &str| q[k].as_str().unwrap_or("").to_string();
    let (p, k, id) = (g("platform"), g("kind"), g("id"));
    if p.is_empty() || k.is_empty() || id.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "缺少 platform / kind / id"));
    }
    Ok((p, k, id))
}

pub(super) async fn api_parts(State(app): State<Shared>, Query(q): Q) -> R {
    let (p, k, id) = part_ref(&json!(q))?;
    blocking(move || crate::parts::view(&app.db(), &app.data.join("shots"), &p, &k, &id).map(j).map_err(ie)).await
}

/// 用你的模型拆一条：拆完才返回（一条内容一次请求，几十秒内）
pub(super) async fn api_parts_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    let (cfg, en) = tokio::task::block_in_place(|| kb_model(&app, &b))?;
    let rid = b["recipe"].as_str().unwrap_or("points").to_string();
    let shots = app.data.join("shots");
    let run = crate::parts::run(&app.db, &shots, (&p, &k, &id), &rid, &cfg, en);
    crate::tasks::track(&app, "parts", "ui", &format!("{p}/{k}/{id}"), &format!("拆解 {p}/{id}"), run, |_| "拆解已完成，结果在零件页".to_string()).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 按句切好的行：界面交每行的关键帧与画面组
pub(super) async fn api_parts_rows(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    blocking(move || crate::parts::save_rows(&app.data.join("shots"), (&p, &k, &id), &b).map(|n| j(json!({ "rows": n }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 拆镜头第一步：界面切好的镜头和关键帧交上来存好
pub(super) async fn api_parts_scan(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    blocking(move || {
        crate::parts::save_scan(&app.data.join("shots"), (&p, &k, &id), &b).map(|n| j(json!({ "shots": n }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

/// 语音转写补台词：?platform&kind&id，正文是界面解好的 16k 单声道 WAV。没配转写模型 400
pub(super) async fn api_parts_speech(State(app): State<Shared>, Query(q): Q, body: axum::body::Bytes) -> R {
    let (p, k, id) = part_ref(&json!(q))?;
    let data = app.data.clone();
    let asr = store::with_db(&app, move |db| crate::llm::asr_config(db, &data)).await.ok_or_else(|| err(StatusCode::BAD_REQUEST, "尚未配置语音转写：在「设置 → AI → 配置模型 → 语音转写」中选本机模型并下载，或填写在线服务"))?;
    // 在线转写要登录（同生成类）；本机转写在用户电脑上跑、不花钱，不要登录
    if asr.local.is_none() {
    }
    let out = crate::parts::speech(&app.data.join("shots"), (&p, &k, &id), &asr, &body).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    // 转写稿进库，能搜
    let sd = app.data.join("shots");
    store::with_db(&app, move |db| crate::parts::base_sync(db, &sd, (&p, &k, &id))).await;
    Ok(j(out))
}

/// 底稿定类型：用快速模型只看标题、简介和开头的台词。队列在后台跑，不弹确认：
/// 没登录、没配模型、没同意过发给这个模型，就跳过（回 skipped），等用户点「拆镜头」时再定
pub(super) async fn api_parts_kind(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    let ready = store::with_db(&app, |db| {
        let cfg = crate::llm::config(db).ok().filter(|c| crate::llm::consented(db, c));
        cfg.map(|c| (c, store::setting(db, "ui_lang", "zh") == "en"))
    })
    .await;
    let Some((cfg, en)) = ready else { return Ok(j(json!({ "skipped": true }))) };
    crate::parts::base_kind(&app.db, &app.data.join("shots"), (&p, &k, &id), &cfg, en).await.map(|n| j(json!({ "kind": n }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 拆镜头队列：同时拆几个、自动拆开关、队列里的每条
pub(super) async fn api_shotq(State(app): State<Shared>) -> R {
    blocking(move || crate::shotq::list(&*app.reader().map_err(ie)?).map(j).map_err(ie)).await
}

/// {add: [{platform, kind, id, rid, title}], front} 加入（详情里点的 front=true 排最前）| {resource_ids: […]} 数据页勾选的（没下载的顺手开始下载）|
/// {take: true} 执行者领下一条 | {done: ref, err} 交回 | {cancel: ref} | {clear: true} | {par: 1~3} | {auto: bool}
pub(super) async fn api_shotq_post(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if let Some(ids) = b["resource_ids"].as_array() {
        let ids: Vec<i64> = ids.iter().filter_map(Value::as_i64).collect();
        let a = app.clone();
        let (added, skipped, todo) = tokio::task::spawn_blocking(move || {
            let (mut added, mut skipped, mut todo) = (0, 0, vec![]);
            for rid in ids {
                match crate::shotq::video_of(&a, rid) {
                    Some(((p, k, id), title)) => {
                        added += usize::from(crate::shotq::add(&a.db(), (&p, &k, &id), rid, &title, false).map_err(ie)?);
                        if crate::downloads::file_of(&a.db(), rid).is_none() {
                            todo.push(rid);
                        }
                    }
                    None => skipped += 1,
                }
            }
            Ok::<_, Response>((added, skipped, todo))
        })
        .await
        .map_err(ie)??;
        let downloading = todo.len();
        for rid in todo {
            if let Err(e) = crate::downloads::start(&app, rid).await {
                crate::elog!("[nuttle] 拆镜头前下载资源 {rid} 没开始：{e}");
            }
        }
        return Ok(j(json!({ "added": added, "skipped": skipped, "downloading": downloading })));
    }
    blocking(move || {
        let db = app.db();
        let r = |v: &Value| part_ref(v);
        if let Some(list) = b["add"].as_array() {
            let mut added = 0;
            for x in list {
                let (p, k, id) = r(x)?;
                added += usize::from(crate::shotq::add(&db, (&p, &k, &id), x["rid"].as_i64().unwrap_or(0), x["title"].as_str().unwrap_or(""), b["front"] == true).map_err(ie)?);
            }
            return Ok(j(json!({ "added": added })));
        }
        if b["take"] == true {
            return crate::shotq::take(&db).map(|x| j(json!({ "item": x }))).map_err(ie);
        }
        if b["done"].is_object() {
            let (p, k, id) = r(&b["done"])?;
            crate::shotq::finish(&db, (&p, &k, &id), b["err"].as_str().unwrap_or("")).map_err(ie)?;
        } else if b["cancel"].is_object() {
            let (p, k, id) = r(&b["cancel"])?;
            crate::shotq::cancel(&db, (&p, &k, &id)).map_err(ie)?;
        } else if let Some(list) = b["release"].as_array() {
            for x in list {
                let (p, k, id) = r(x)?;
                crate::shotq::release(&db, (&p, &k, &id)).map_err(ie)?;
            }
        } else if b["clear"] == true {
            crate::shotq::clear(&db).map_err(ie)?;
        } else if let Some(n) = b["par"].as_i64() {
            store::set_setting(&db, "shotq_par", &n.clamp(1, 3).to_string()).map_err(ie)?;
        } else if let Some(on) = b["auto"].as_bool() {
            store::set_setting(&db, "shotq_auto", if on { "1" } else { "0" }).map_err(ie)?;
        } else {
            return Err(err(StatusCode::BAD_REQUEST, "不认识的操作"));
        }
        crate::shotq::list(&db).map(j).map_err(ie)
    })
    .await
}

/// 某一镜的关键帧：?platform&kind&id&n
pub(super) async fn api_parts_frame(State(app): State<Shared>, Query(q): Q) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Ok((p, k, id)) = part_ref(&json!(q)) else { return (StatusCode::BAD_REQUEST, "缺少 platform / kind / id").into_response() };
    let n = q.get("n").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    match std::fs::read(crate::parts::frame_file(&app.data.join("shots"), (&p, &k, &id), n)) {
        Ok(b) => ([(axum::http::header::CONTENT_TYPE, "image/jpeg"), (axum::http::header::CACHE_CONTROL, "no-cache")], b).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

/// 导出成表格（CSV）到导出目录
pub(super) async fn api_parts_export(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let csv = crate::parts::csv(&db, &p, &k, &id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        std::fs::create_dir_all(&app.exports).map_err(ie)?;
        let file = app.exports.join(format!("{}-{}.csv", if store::setting(&db, "ui_lang", "zh") == "en" { "breakdown" } else { "拆解" }, store::stamp()));
        std::fs::write(&file, csv).map_err(ie)?;
        Ok(j(json!({ "file": file.to_string_lossy() })))
    })
    .await
}

pub(super) async fn api_parts_edit(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || crate::parts::edit(&app.db(), id, &b).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 每日整理：关注范围与时间
pub(super) async fn api_digest(State(app): State<Shared>) -> R {
    blocking(move || {
        Ok(j(crate::digest::config(&app.db())))
    })
    .await
}

pub(super) async fn api_digest_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::digest::save(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

/// 「现在整理一次」
pub(super) async fn api_digest_run(State(app): State<Shared>, body: Option<Json<Value>>) -> R {
    // 「现在出一份」= 每天那份；每周 / 每月平时按点出，{freq} 可以现在就出一份（验收用）。知识要先更新的返回 waiting
    let freq = body.as_ref().and_then(|b| b["freq"].as_str()).filter(|f| ["day", "week", "month"].contains(f)).unwrap_or("day").to_string();
    blocking(move || crate::digest::run_once(&app, &freq, true).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 简报条目「记进主题」「交给在做」：{job_id, rank, to: topic | work, id}
pub(super) async fn api_brief_act(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let (job, rank, target) = (b["job_id"].as_i64(), b["rank"].as_i64(), b["id"].as_i64());
        let (Some(job), Some(rank), Some(target)) = (job, rank, target) else { return Err(err(StatusCode::BAD_REQUEST, "缺少 job_id / rank / id")) };
        let name = crate::insights::brief_act(&app.db(), job, rank, b["to"].as_str().unwrap_or(""), target).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true, "name": name })))
    })
    .await
}

pub(super) async fn api_insight_stop(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
        if crate::insights::get(&app.db(), id).map_err(ie)?.is_none() {
            return Err(err(StatusCode::NOT_FOUND, format!("分析 {id} 不存在")));
        }
        crate::insights::stop(id);
        Ok(j(json!({ "ok": true })))
    })
    .await
}

// 事物
pub(super) async fn api_things(State(app): State<Shared>) -> R {
    blocking(move || {
        crate::objects::ensure(&app).map_err(ie)?;
        crate::things::list(&*app.reader().map_err(ie)?).map(j).map_err(ie)
    })
    .await
}

pub(super) async fn api_thing_from_record(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::things::from_record(&app.db(), &b).map(|id|j(json!({"id":id}))).map_err(review_error)).await
}

fn review_error(message: String) -> Response {
    let code=if message.starts_with("引用或别名已变化") || message.starts_with("原始记录已变化") ||
        message.starts_with("已有同名条目") || message.starts_with("评估内容已变化") || message.starts_with("该评估已转为项目") {
        StatusCode::CONFLICT
    } else {StatusCode::BAD_REQUEST};
    err(code,message)
}

pub(super) async fn api_things_one(State(app): State<Shared>, Query(q): Q) -> R {
    let id = q.get("id").and_then(|s| s.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || {
        crate::objects::ensure(&app).map_err(ie)?;
        crate::things::one(&*app.reader().map_err(ie)?, id).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))
    })
    .await
}

pub(super) async fn api_things_decide(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || crate::things::decide(&app.db(), id, b["same"] == true).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_things_alias(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || crate::things::alias(&app.db(), id, b["add"].as_str(), b["remove"].as_str()).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 能力成熟度：{id, maturity: 0 不是能力 / 1 产品化 / 2 有可复用代码 / 3 做过一次 / 4 只调研过}
pub(super) async fn api_things_maturity(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    let m = b["maturity"].as_i64().unwrap_or(0);
    blocking(move || crate::things::set_maturity(&app.db(), id, m).map(|_| j(json!({ "ok": true }))).map_err(ie)).await
}

pub(super) async fn api_things_delete(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || crate::things::delete(&app.db(), id).map(|_| j(json!({ "ok": true }))).map_err(ie)).await
}

pub(super) async fn api_things_merge(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (from, into) = (b["from"].as_i64(), b["into"].as_i64());
    let (Some(from), Some(into)) = (from, into) else { return Err(err(StatusCode::BAD_REQUEST, "缺少 from / into")) };
    blocking(move || crate::things::merge_checked(&app.db(), from, into,b.get("revisions")).map(|_| j(json!({ "ok": true }))).map_err(review_error)).await
}

/// 群的今天。GET：给存着的结果 + 现在今天有几条 + 能不能自动整理；auto=1 且模型已配好、已确认、已登录、攒够新消息时顺手整理。
/// POST：用户点「整理今天」，照常过登录与确认
pub(super) async fn group_today(app: Shared, username: String, force: bool, cfg: Option<(crate::llm::Cfg, bool)>) -> R {
    let ask = if force { crate::group_today::Ask::Force } else { crate::group_today::Ask::View { auto: cfg.is_some() } };
    crate::group_today::load(&app, &username, ask, cfg).await.map(j).map_err(|(c, e)| err(StatusCode::from_u16(c).unwrap_or(StatusCode::BAD_REQUEST), e))
}

/// 分享沉淀。GET：先把关注的群最近的分享并进表；auto=1 且已登录、模型确认过、有没整理的时在后台整理（界面看 running 每几秒再取）；
/// chat + since 给群的「今天」用。POST：用户点「整理」，照常过登录与发送确认
pub(super) async fn api_shares(State(app): State<Shared>, Query(q): Q) -> R {
    let auto = q.get("auto").is_some_and(|v| v == "1");
    let a = app.clone();
    let cfg = tokio::task::spawn_blocking(move || {
        let db = a.reader().map_err(ie)?;
        crate::shares::sync(&db, || a.db()).map_err(ie)?;
        Ok::<_, Response>((auto && crate::shares::pending(&db) > 0)
            .then(|| crate::llm::config(&db).ok().filter(|c| crate::llm::consented(&db, c)).map(|c| (c, store::setting(&db, "ui_lang", "zh") == "en")))
            .flatten())
    })
    .await
    .map_err(ie)??;
    if let Some((cfg, en)) = cfg.filter(|_| crate::tasks::gate(&app, "shares", "整理群里的分享")) {
        crate::shares::spawn(&app, cfg, en, "auto");
    }
    let (chat, since) = (q.get("chat").cloned(), q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0));
    // 列表走只读连接，不占全局库锁
    blocking(move || Ok(j(crate::shares::list(&*app.reader().map_err(ie)?, chat.as_deref(), since).map_err(ie)?))).await
}

/// 群里的问答。GET：auto=1 且已登录、模型确认过、有新消息时在后台整理（第一次可能十几分钟，界面看 running 每几秒再取）；
/// chat + since 给群的「今天」。POST：用户点「整理」，照常过登录与发送确认，同样后台跑
pub(super) async fn api_qa(State(app): State<Shared>, Query(q): Q) -> R {
    let auto = q.get("auto").is_some_and(|v| v == "1");
    let a = app.clone();
    // 数待整理的要扫消息表：放阻塞线程
    let cfg = tokio::task::spawn_blocking(move || {
        // 打不开只读连接就当这次不自动整理
        let db = a.reader().ok()?;
        (auto && crate::qa::pending(&db) > 0)
            .then(|| crate::llm::config(&db).ok().filter(|c| crate::llm::consented(&db, c)).map(|c| (c, store::setting(&db, "ui_lang", "zh") == "en")))
            .flatten()
    })
    .await
    .map_err(ie)?;
    if let Some((cfg, en)) = cfg.filter(|_| crate::tasks::gate(&app, "qa", "整理群里的问答")) {
        crate::qa::spawn(&app, cfg, en, "auto");
    }
    let (chat, since) = (q.get("chat").cloned(), q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0));
    blocking(move || Ok(j(crate::qa::list(&*app.reader().map_err(ie)?, chat.as_deref(), since).map_err(ie)?))).await
}

pub(super) async fn api_qa_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let a = app.clone();
    let (cfg, en) = tokio::task::spawn_blocking(move || kb_model(&a, &b)).await.map_err(ie)??;
    crate::qa::spawn(&app, cfg, en, "ui");
    blocking(move || Ok(j(crate::qa::list(&*app.reader().map_err(ie)?, None, 0).map_err(ie)?))).await
}

pub(super) async fn api_shares_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let a = app.clone();
    let (cfg, en) = tokio::task::spawn_blocking(move || {
        crate::shares::sync(&*a.reader().map_err(ie)?, || a.db()).map_err(ie)?;
        kb_model(&a, &b)
    })
    .await
    .map_err(ie)??;
    crate::shares::spawn(&app, cfg, en, "ui");
    blocking(move || Ok(j(crate::shares::list(&*app.reader().map_err(ie)?, None, 0).map_err(ie)?))).await
}

/// 群里说过话的人（「关注的人」+ 勾选用）：库里存过的这个群的消息按人数条数，再补上本机缓存里最近说过话、库里还没有的
pub(super) async fn api_group_members(State(app): State<Shared>, Query(q): Q) -> R {
    let u = q.get("username").filter(|u| !u.is_empty()).cloned().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 username"))?;
    blocking(move || {
        let (mut ms, dir) = app.read(|db| (crate::work::members(db, "wechat-local", &u), store::setting(db, "wechat_local_dir", "")));
        if let Ok(chat) = crate::wechat_local::chat_cached(&app.data, (!dir.is_empty()).then_some(dir.as_str()), &u, 2000, false) {
            // 按微信号归人（同名两个人分开列），带上 id 给界面关注时用
            let mut extra: Vec<(String, String, i64)> = vec![];
            for m in chat["messages"].as_array().into_iter().flatten().filter(|m| m["system"] != true && m["self"] != true) {
                let Some(n) = m["from"].as_str().filter(|n| !n.is_empty() && *n != "null") else { continue };
                let id = m["from_id"].as_str().unwrap_or("");
                if let Some(x) = ms.iter_mut().find(|x| x["name"] == n && (x["id"].as_str().unwrap_or("").is_empty() || x["id"] == id)) {
                    if !id.is_empty() { x["id"] = json!(id); }
                    continue;
                }
                match extra.iter_mut().find(|e| if id.is_empty() { e.0.is_empty() && e.1 == n } else { e.0 == id }) {
                    Some(e) => { e.2 += 1; e.1 = n.to_string(); }
                    None => extra.push((id.to_string(), n.to_string(), 1)),
                }
            }
            ms.extend(extra.into_iter().map(|(id, n, c)| json!({ "id": id, "name": n, "count": c })));
        }
        ms.retain(|m| m["self"] != true);
        ms.sort_by_key(|m| std::cmp::Reverse(m["count"].as_i64().unwrap_or(0)));
        Ok(j(json!({ "members": ms })))
    })
    .await
}

pub(super) async fn api_group_today_get(State(app): State<Shared>, Query(q): Q) -> R {
    let username = q.get("username").cloned().unwrap_or_default();
    // 自动整理只在不用问人的时候：已登录、模型配好、这个地址确认过；否则只给存着的，界面上给「整理今天」
    let cfg = (q.get("auto").is_some_and(|v| v == "1"))
        .then(|| {
            let db = app.db();
            crate::llm::config(&db).ok().filter(|c| crate::llm::consented(&db, c)).map(|c| (c, store::setting(&db, "ui_lang", "zh") == "en"))
        })
        .flatten();
    group_today(app, username, false, cfg).await
}

pub(super) async fn api_group_today_run(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let username = b["username"].as_str().unwrap_or_default().to_string();
    let a = app.clone();
    let (cfg, en) = tokio::task::spawn_blocking(move || kb_model(&a, &b)).await.map_err(ie)??;
    group_today(app, username, true, Some((cfg, en))).await
}

/// 人对一条洞察结论的判断：{job_id, title, verdict: "adopt"|"reject"|null, note?}
pub(super) async fn api_insights_verdict(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        let Some(id) = body["job_id"].as_i64() else { return Err(err(StatusCode::BAD_REQUEST, "缺少 job_id")) };
        crate::insights::set_verdict(&app.db(), id, body["title"].as_str().unwrap_or(""), body["verdict"].as_str(), body["note"].as_str().unwrap_or("")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}
