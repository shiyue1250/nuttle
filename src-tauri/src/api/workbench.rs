//! 在做、任务、成品与分享、出稿、行业包。
use super::*;

// ── 知识成长（crate::kb）──

/// 知识页：分类列表、设置、最近一次编译（正在跑的也在内）
// ── 在做──

/// 在做模块的业务错误：没有这个 → 404，正在整理 → 409，其余 400
pub(super) fn wk(e: String) -> Response {
    let code = if e.starts_with("没有该") { StatusCode::NOT_FOUND } else if e.starts_with("正在整理") || e == crate::work::NOTE_STALE { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST };
    err(code, e)
}

pub(super) fn convo_key(q: &HashMap<String, String>) -> Result<(String, String), Response> {
    match (q.get("platform"), q.get("chat_id")) {
        (Some(p), Some(c)) if !p.is_empty() && !c.is_empty() => Ok((p.clone(), c.clone())),
        _ => Err(err(StatusCode::BAD_REQUEST, "缺少 platform / chat_id")),
    }
}

pub(super) async fn api_work_convo(State(app): State<Shared>, Query(q): Q) -> R {
    let (p, c) = convo_key(&q)?;
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let cfg = crate::llm::config(&db).ok();
        let mut v = crate::work::panel(&db, &p, &c, cfg.is_some()).map_err(wk)?;
        // 开关旁写明发往哪个地址
        v["model_url"] = json!(cfg.map(|c| c.base_url));
        Ok(j(v))
    })
    .await
}

/// 我的周报（第二步）：?since=&until= 实时概览（只读、不调模型）；?id= 旧格式周报「接下来」各条截至今天的状态
pub(super) async fn api_work_mine(State(app): State<Shared>, Query(q): Q) -> R {
    let n = |k: &str| q.get(k).and_then(|v| v.parse::<i64>().ok());
    let (id, range) = (n("id"), n("since").zip(n("until")));
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        if let Some(id) = id {
            return crate::work::mine_followup(&db, id).map(j).map_err(wk);
        }
        let (since, until) = range.filter(|(a, b)| b > a).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 since / until"))?;
        crate::work::mine_data(&db, since, until).map(j).map_err(wk)
    })
    .await
}

pub(super) async fn api_work_output_get(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("id").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || crate::work::output(&*app.reader().map_err(ie)?, id).map(j).map_err(wk)).await
}

pub(super) async fn api_work_convo_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let db = app.db();
        let ready = crate::llm::config(&db).is_ok();
        crate::work::set_convo(&db, &b, ready).map_err(wk)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_work_update(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, c) = (b["platform"].as_str().unwrap_or("").to_string(), b["chat_id"].as_str().unwrap_or("").to_string());
    blocking(move || {
        let started = crate::work::spawn(&app, &p, &c, b["auto"] == true).map_err(wk)?;
        Ok(j(json!({ "ok": true, "skipped": !started })))
    })
    .await
}

pub(super) async fn api_work_item(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        if b.get("delivery").is_some() {
            return crate::work::delivery(&app.db(), &b).map(j).map_err(wk);
        }
        // 合并 / 撤销合并重复事项
        if let Some(other) = b["merge"].as_i64() {
            let undo = crate::work::merge_item(&app.db(), b["id"].as_i64().unwrap_or(0), other).map_err(wk)?;
            return Ok(j(json!({ "ok": true, "undo": undo })));
        }
        if b["unmerge"].is_object() {
            crate::work::unmerge_item(&app.db(), &b["unmerge"]).map_err(wk)?;
            return Ok(j(json!({ "ok": true })));
        }
        crate::work::edit_item(&app.db(), &b).map_err(wk)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_work_register(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::work::register(&app.db(), &b).map(|id| j(json!({ "ok": true, "id": id }))).map_err(wk)).await
}

/// 每个群「@ 你的」上次算出来的。（会话, 存档条数）→（存档的修改时间 | 授权 | 从哪天起, 存档读到哪, 结果；None = 这份存档没盖住从那天起的全部消息）
type AtYou = (String, i64, Option<Value>);
static AT_YOU: std::sync::LazyLock<std::sync::Mutex<HashMap<(String, usize), AtYou>>> = std::sync::LazyLock::new(Default::default);

/// 一个群从 since 起「@ 你的」。不等微信：存档比会话表（last）旧就在后台重读，首页隔十来秒再来取就是新的。
/// 后台一直跟着更新的是 500 条那份，两天超过 500 条的群才用 2000 条的
fn at_you(app: &Shared, dir: Option<&str>, id: &str, last: i64, since: i64, access: i64) -> Option<Value> {
    for limit in [500, 2000] {
        let file = std::fs::metadata(crate::wechat_local::chat_cache_path(&app.data, id, limit)).and_then(|m| m.modified()).ok();
        let (key, stamp) = ((id.to_string(), limit), format!("{file:?}|{access}|{since}"));
        // 存档没变就用上次算的：一个群 2000 条，解析加编号要两三百毫秒
        let known = AT_YOU.lock().unwrap_or_else(|e| e.into_inner()).get(&key).filter(|k| file.is_some() && k.0 == stamp).cloned();
        let (_, upto, list) = match known {
            Some(k) => k,
            None => {
                let Ok(Some(mut chat)) = crate::wechat_local::chat_saved(&app.data, dir, id, limit) else {
                    let _ = crate::wechat_local::read_later(&app.data, dir, id, limit);
                    return None;
                };
                let all = chat["messages"].as_array_mut()?;
                let whole = limit == 2000 || all.len() < limit || all.first().is_some_and(|m| m["ts"].as_i64().unwrap_or(0) < since);
                all.retain(|m| m["system"] != true && m["ts"].as_i64().unwrap_or(0) >= since);
                msg_ids(&mut chat);
                let k = (stamp, chat["last"].as_i64().unwrap_or(-1), chat["messages"].as_array().filter(|_| whole).map(|m| crate::group_today::at_you(m)));
                AT_YOU.lock().unwrap_or_else(|e| e.into_inner()).insert(key, k.clone());
                k
            }
        };
        if upto < last {
            let _ = crate::wechat_local::read_later(&app.data, dir, id, limit);
        }
        if list.is_some() {
            return list;
        }
    }
    None
}

/// 首页「今天」：事项 + 跟进的群里昨天到现在 @ 你的消息（消息自带的 @ 名单，引用回复过的带你回的那句，同 group_today::at_you）
/// ?have= 界面手里那份的版本号：没变就只回「@你」，事项和项目不重做
pub(super) async fn api_work_today(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        // 只读连接：几百条事项逐条带经过，在全局库锁里组装曾占锁 2.7 秒
        let db = app.reader().map_err(ie)?;
        let ver = crate::work::today_ver(&db).map_err(wk)?;
        let mut v = if q.get("have") == Some(&ver) { json!({}) } else { crate::work::today(&db).map_err(wk)? };
        let convos = store::rows(&db, "SELECT chat_id, name FROM work_convos WHERE platform=?1 AND enabled=1", [crate::work::PLATFORM]).map_err(ie)?;
        let dir = store::setting(&db, "wechat_local_dir", "");
        let access = crate::wechat_local::chat_access(&db).ok();
        let lasts: Vec<i64> = convos.iter().map(|c| crate::follows::last_time(&db, c["chat_id"].as_str().unwrap_or(""))).collect();
        drop(db);
        let since = chrono::Local::now().date_naive().pred_opt().and_then(|d| d.and_hms_opt(0, 0, 0)).and_then(|d| d.and_local_timezone(chrono::Local).single()).map(|d| d.timestamp()).unwrap_or(0);
        let dir = (!dir.is_empty()).then_some(dir.as_str());
        let at: Vec<Value> = convos
            .iter()
            .zip(lasts)
            .filter_map(|(c, last)| {
                let id = c.get("chat_id")?.as_str()?;
                let list = at_you(&app, dir, id, last, since, access?).filter(|v| v.as_array().is_some_and(|l| !l.is_empty()))?;
                Some(json!({ "chat_id": id, "name": c.get("name").cloned().unwrap_or(json!("")), "list": list }))
            })
            .collect();
        v["at"] = json!(at);
        v["ver"] = json!(ver);
        Ok(j(v))
    })
    .await
}

pub(super) async fn api_work_projects(State(app): State<Shared>) -> R {
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        // convos 给 Bot 页：参与的会话最近一次整理，算微信 Bot 的「群聊整理」产出
        let convos = store::rows(&db, "SELECT platform, chat_id, name, last_run_at, last_stats FROM work_convos WHERE enabled=1 AND last_run_at IS NOT NULL ORDER BY last_run_at DESC", []).map_err(ie)?;
        Ok(j(json!({ "projects": crate::work::projects(&db).map_err(ie)?, "loose": crate::work::loose(&db).map_err(wk)?, "tracked": crate::work::tracked(&db).len(), "mine": crate::work::mine_outputs(&db), "convos": convos })))
    })
    .await
}

pub(super) async fn api_work_project_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let id = crate::work::save_project(&app.db(), &b).map_err(wk)?;
        Ok(j(json!({ "ok": true, "id": id })))
    })
    .await
}

pub(super) async fn api_work_project(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("id").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    let span = match (q.get("since"), q.get("until")) {
        (None, None) => None,
        (Some(s), Some(u)) => Some((s.parse().map_err(|_| err(StatusCode::BAD_REQUEST, "周报起始时间无效"))?,
                                    u.parse().map_err(|_| err(StatusCode::BAD_REQUEST, "周报结束时间无效"))?)),
        _ => return Err(err(StatusCode::BAD_REQUEST, "请选择完整的周报日期范围")),
    };
    blocking(move || {
        let db = app.reader().map_err(ie)?;
        let mut page = crate::work::project_page(&db, id).map_err(wk)?;
        page["sessions"] = crate::projects::sessions_of(&db, id).map_err(ie)?;
        if let Some((since, until)) = span {
            page["weekly"] = crate::work::weekly_choices(&db, id, since, until).map_err(wk)?;
        }
        Ok(j(page))
    }).await
}

/// 项目个人笔记（只本机界面用，不进 MCP / 互访）
pub(super) async fn api_work_notes(State(app): State<Shared>, Query(q): Q) -> R {
    let p: i64 = q.get("project").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 project"))?;
    blocking(move || crate::work::notes(&*app.reader().map_err(ie)?, p).map(j).map_err(wk)).await
}

/// 等你拍板的决定（AI 用 ask_decision 提的）：GET 列未答的；POST answer / defer / cancel
pub(super) async fn api_decisions(State(app): State<Shared>, Query(q): Q) -> R {
    // ?status=open|deferred|done；不带 = 待处理（旧调用照旧）
    let status = q.get("status").cloned().unwrap_or_default();
    blocking(move || { let db = app.reader().map_err(ie)?; Ok(j(json!({ "list": crate::decisions::list(&db, &status), "counts": crate::decisions::counts(&db) }))) }).await
}
pub(super) async fn api_work_prep(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("item").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 item"))?;
    blocking(move || crate::decisions::prep(&*app.reader().map_err(ie)?, id).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}
pub(super) async fn api_decision_act(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let _lease = crate::enterprise::namespace::read_lease().await;
    blocking(move || crate::decisions::act(&app.db(), &b).map(j).map_err(|e| err(if e.contains("刷新") || e.contains("处理过") { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST }, e))).await
}

/// 项目各工作目录里 agent 自己会读的规则文件（CLAUDE.md / AGENTS.md）：项目页「规则」里给人看；parts 是拆好的段，列表项可以逐项收进规则
pub(super) async fn api_work_rules(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("id").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || {
        let dirs: Vec<String> = { let db = app.reader().map_err(ie)?; let mut st = db.prepare("SELECT dir FROM agent_projects WHERE project_id=?1 ORDER BY created").map_err(|e| wk(e.to_string()))?; let v = st.query_map([id], |r| r.get(0)).map_err(|e| wk(e.to_string()))?.flatten().collect(); v };
        let mut files = vec![];
        for d in &dirs {
            for name in ["CLAUDE.md", "AGENTS.md"] {
                let p = Path::new(d).join(name);
                let Ok(t) = std::fs::read_to_string(&p) else { continue };
                let updated = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |x| x.as_secs());
                files.push(json!({ "dir": d, "name": name, "path": p.to_string_lossy(), "text": t.chars().take(20000).collect::<String>(), "clipped": t.chars().count() > 20000, "updated": updated,
                    "parts": if t.chars().count() > 20000 { Value::Null } else { json!(crate::work::rule_parts(&t).into_iter().map(|(item, text)| json!({ "item": item, "text": text })).collect::<Vec<_>>()) } }));
            }
        }
        Ok(j(json!({ "dirs": dirs, "files": files })))
    }).await
}

/// 规则文件里的一项收进项目规则，文件里那段同时删掉 {id, path, index, text}
pub(super) async fn api_work_rule_take(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::work::take_rule(&app.db(), b["id"].as_i64().unwrap_or(0), b["path"].as_str().unwrap_or(""), b["index"].as_u64().unwrap_or(u64::MAX) as usize, b["text"].as_str().unwrap_or("")).map(j).map_err(wk)).await
}

pub(super) async fn api_work_note_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::work::save_note(&app.db(), &b).map(j).map_err(wk)).await
}

/// 生成草稿 {project_id, kind, since?, until?}；或改总结 {id, summary}（按新总结重出正文）
pub(super) async fn api_work_output(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if let Some(id) = b["id"].as_i64() {
        let summary = b["summary"].as_str().unwrap_or("").to_string();
        return blocking(move || {
            let db = app.db();
            crate::work::resummarize(&db, id, &summary).map_err(wk)?;
            crate::work::output(&db, id).map(j).map_err(wk)
        })
        .await;
    }
    // 出交付物要模型写（付费）；改总结、取已有的不用
    // 我的周报不属于哪件在做
    let project = if b["kind"] == "mine" { 0 } else { b["project_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 project_id"))? };
    let kind = b["kind"].as_str().unwrap_or("").to_string();
    let selection = b.get("weekly_selection").map(|v| serde_json::from_value::<Vec<(i64, i64)>>(v.clone()))
        .transpose().map_err(|_| err(StatusCode::BAD_REQUEST, "周报交付选择无效"))?;
    let out = crate::work::make_scoped_output(&app, project, &kind, b["since"].as_i64(), b["until"].as_i64(), b["brief"].as_str().unwrap_or(""), selection);
    crate::tasks::track(&app, "work", "ui", &format!("{project}:{kind}"), &format!("出稿（{kind}）"), out, |_| "稿件已生成，在项目的「成品」里".to_string()).await.map(j).map_err(wk)
}

/// 记成已交付。via=push 时同步推送，推不出去 502、不记
pub(super) async fn api_work_deliver(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    let via = b["via"].as_str().unwrap_or("").to_string();
    let out = store::with_db(&app, move |db| crate::work::output(db, id)).await.map_err(wk)?;
    let via = match via.as_str() {
        "copy" | "download" => via,
        "push" => {
            let tid = b["push_id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 push_id"))?;
            let body = out["body"].as_str().unwrap_or("");
            let (title, text) = body.split_once('\n').unwrap_or((body, ""));
            crate::push::send_text(&app, tid, title, text.trim_start()).await.map_err(|(code, e)| err(code, e))?;
            format!("push:{tid}")
        }
        _ => return Err(err(StatusCode::BAD_REQUEST, "via 只能是 copy / download / push")),
    };
    blocking(move || {
        crate::work::mark_delivered(&app.db(), id, &via).map_err(wk)?;
        Ok(j(json!({ "ok": true })))
    })
    .await
}

pub(super) async fn api_work_output_html(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("id").and_then(|v| v.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || {
        let o = crate::work::output(&app.db(), id).map_err(wk)?;
        if o["kind"] != "client_report" {
            return Err(err(StatusCode::NOT_FOUND, "该内容不是客户交付报告"));
        }
        // 正文可能经模型改写（手机「回一句」）：同源打开时禁止脚本，防报告里混进的 <script> 调本机接口
        Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CONTENT_SECURITY_POLICY, "sandbox allow-modals allow-popups")], o["body"].as_str().unwrap_or("").to_string()).into_response())
    })
    .await
}

/// Bot 调度：任务卡列表（新的在前，before 翻页）、取消、回答「等你决定」、每类自动任务的三档与执行位
pub(super) async fn api_tasks(State(app): State<Shared>, Query(q): Q) -> R {
    let before = q.get("before").and_then(|s| s.parse().ok());
    let limit = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50i64).clamp(1, 200);
    // target：一个定时任务的历次报告（报告弹窗前后翻）
    if let Some(t) = q.get("target").filter(|t| crate::tasks::is_report(t)).cloned() {
        return blocking(move || crate::tasks::reports(&*app.reader().map_err(ie)?, &t, limit).map(j).map_err(ie)).await;
    }
    // offset：任务抽屉按页翻；不带 offset 照旧按 before 往前取（手机、时间线）
    if let Some(off) = q.get("offset").and_then(|s| s.parse::<i64>().ok()) {
        return blocking(move || crate::tasks::page(&*app.reader().map_err(ie)?, off.max(0), limit).map(j).map_err(ie)).await;
    }
    blocking(move || crate::tasks::list(&*app.reader().map_err(ie)?, before, limit).map(j).map_err(ie)).await
}

pub(super) fn task_err((code, msg): (u16, String)) -> Response {
    err(StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST), msg)
}

pub(super) async fn api_tasks_cancel(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::tasks::cancel(&app, b["id"].as_i64().unwrap_or(0)).map(|_| j(json!({ "ok": true }))).map_err(task_err)).await
}

pub(super) async fn api_tasks_answer(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    let text = b["text"].as_str().unwrap_or("").to_string();
    crate::tasks::answer(&app, id, &text).await.map(|_| j(json!({ "ok": true }))).map_err(task_err)
}

pub(super) async fn api_tasks_modes(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, crate::tasks::modes).await))
}

pub(super) async fn api_tasks_modes_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::tasks::set_mode(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_imggen(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, crate::llm::img_view).await))
}

pub(super) async fn api_imggen_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::llm::img_save(&app.db(), &b).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

// 成品
pub(super) async fn api_pieces(State(app): State<Shared>) -> R {
    blocking(move || {
        // 补登记要写库，拿全局锁（没东西可补时很快）；读几百篇正文算摘要走只读连接（曾在锁里跑 1.3 秒）
        crate::pieces::adopt_work(&app.db()).map_err(ie)?;
        crate::pieces::list(&*app.reader().map_err(ie)?).map(j).map_err(ie)
    })
    .await
}

pub(super) fn qid(q: &std::collections::HashMap<String, String>) -> Result<i64, Response> {
    q.get("id").and_then(|s| s.parse().ok()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))
}

pub(super) async fn api_pieces_one(State(app): State<Shared>, Query(q): Q) -> R {
    let id = qid(&q)?;
    blocking(move || crate::pieces::get(&*app.reader().map_err(ie)?, id).map(j).map_err(|e| err(StatusCode::NOT_FOUND, e))).await
}

pub(super) async fn api_pieces_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    // 标已发 / 改发布地址：发布在外部服务上的（生财有术）马上拉一次数，不等每小时那一轮
    if b["status"] == "published" || b["url"].is_string() {
        let a = app.clone();
        tokio::spawn(async move { crate::review::refresh_external(&a).await });
    }
    blocking(move || {
        let db = app.db();
        let v = crate::pieces::save(&db, &b, "human").map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let id = v["id"].as_i64().unwrap_or(0);
        // 改了正文就清掉哪一版都不再用的图（正文插图跟着版本走）
        if b["body"].is_string() && crate::pieces::prune_media(&db, &app.data, id).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))? > 0 {
            return crate::pieces::get(&db, id).map(j).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e));
        }
        Ok(j(v))
    }).await
}

pub(super) async fn api_pieces_quote(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少 id"))?;
    blocking(move || {
        crate::pieces::quote(&app.db(), id, b["ref"].as_str().unwrap_or(""), b["quote"].as_str().unwrap_or(""), b["label"].as_str().unwrap_or(""))
            .map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_pieces_restore(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::pieces::restore(&app.db(), b["id"].as_i64().unwrap_or(0), b["version"].as_i64().unwrap_or(0)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_pieces_delete(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    let a = app.clone();
    let r = blocking(move || crate::pieces::delete(&a.db(), id).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::CONFLICT, e))).await;
    if r.is_ok() {
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || crate::share_links::stop_for_piece(&a, id)).await;   // 成品没了，它的分享一并停掉
        crate::pieces::drop_files(&app.data, id);       // 发布包的文件一起删
    }
    r
}

/// 发布包的文件（支持 Range）：只给这篇已登记的（pieces::media_path 核对）
pub(super) async fn api_pieces_media_file(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> axum::response::Response {
    use axum::response::IntoResponse;
    use tower::ServiceExt;
    let id = q.get("id").and_then(|i| i.parse::<i64>().ok()).unwrap_or(0);
    let file = q.get("file").cloned().unwrap_or_default();
    let base = app.data.clone();
    let path = store::with_db(&app, move |db| crate::pieces::media_path(db, &base, id, &file).ok()).await.filter(|p| p.is_file());
    let Some(path) = path else { return (StatusCode::NOT_FOUND, "not found").into_response() };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub(super) async fn api_pieces_media_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let db = app.db();
        crate::pieces::remove_media(&db, &app.data, id, b["file"].as_str().unwrap_or("")).and_then(|_| crate::pieces::get(&db, id)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

/// 导出：fmt = wechat（带内联样式的 HTML）/ xhs（纯文字）/ md
// 作品档案（21c）：从对标做同款、绑剪辑文件夹、片段按序号挂镜头、标采用、播片段
// 生成提交（21e）：提议（冻结快照、报价）→ 提交（先第 1 段，采用后批量）→ 查询下载 → 质检 → 采用 / 废弃
pub(super) async fn api_gen_config(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, crate::gen::config).await))
}

pub(super) async fn api_gen_config_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::gen::save_config(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_gen_propose(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let shots: Vec<u64> = b["shots"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    blocking(move || crate::gen::propose(&app.db(), b["id"].as_i64().unwrap_or(0), &shots).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_gen_submit(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::gen::submit(&app, b["proposal"].as_str().unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_gen_cancel(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::gen::cancel(&app.db(), b["proposal"].as_str().unwrap_or("")).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

pub(super) async fn api_gen_poll(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::gen::poll(&app, b["id"].as_i64().unwrap_or(0)).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_gen_mark(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || crate::gen::mark(&app.db(), b["id"].as_i64().unwrap_or(0), b["state"].as_str().unwrap_or("")).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

/// 质检用你配的看图模型（同拆镜头）；frames 是界面抽的 4 帧 jpeg base64，商品图取作品里设的
pub(super) async fn api_gen_qc(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (cfg, _) = tokio::task::block_in_place(|| kb_model(&app, &b))?;
    let id = b["id"].as_i64().unwrap_or(0);
    let frames: Vec<String> = b["frames"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let product = store::with_db(&app, move |db| {
        let piece: Option<i64> = db.query_row("SELECT piece_id FROM gen_jobs WHERE id=?1", [id], |r| r.get(0)).ok();
        piece.and_then(|p| crate::pieces::get(db, p).ok()).and_then(|v| v["work"]["product"].as_str().map(PathBuf::from))
    }).await;
    let qc = crate::gen::qc(&app.db, &cfg, id, &frames, product.as_deref());
    crate::tasks::track(&app, "gen", "ui", &id.to_string(), &format!("生成预检 #{id}"), qc, |_| "预检做完了".to_string()).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_works_product(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let db = app.db();
        crate::works::set_product(&db, id, b["path"].as_str().unwrap_or("")).and_then(|_| crate::pieces::get(&db, id)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

/// 成品公开副本、发布关联与采集快照。
pub(super) async fn api_publication(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::review::publication::run(&app.db(), &app.data, &b).map(j).map_err(|e|
            err(StatusCode::from_u16(e.0).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),e.1))
    }).await
}

/// 发布后回档（21d）：改绑认出的作品（ref 空 = 解绑）
pub(super) async fn api_review_bind(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let db = app.db();
        crate::review::bind(&db, id, b["ref"].as_str().unwrap_or("")).and_then(|_| crate::pieces::get(&db, id)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_works_from_bench(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let (p, k, id) = part_ref(&b)?;
    blocking(move || {
        let base = app.data.join("shots");
        let created = match b.get("selection") {
            Some(value) => crate::works::from_selection(&app.db(), &base, &p, &k, &id, value.clone()),
            None => crate::works::from_bench(&app.db(), &base, &p, &k, &id),
        };
        created.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_works_folder(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        // 文件夹检查与遍历在锁外
        let f = b["folder"].as_str().unwrap_or("").trim().to_string();
        crate::works::check_folder(&f).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let files = crate::works::folder_files(&f);
        crate::works::bind_files(&app.db(), id, &f, files).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_works_scan(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let folder = crate::works::folder_of(&app.db(), id).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        let files = folder.map(|f| crate::works::folder_files(&f)).unwrap_or_default();
        crate::works::scan_files(&app.db(), id, files).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_works_shots(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let db = app.db();
        crate::works::set_shots(&db, id, b["shots"].as_array().map_or(&[][..], |v| v)).and_then(|_| crate::pieces::get(&db, id)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_works_clip(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_i64().unwrap_or(0);
    blocking(move || {
        let db = app.db();
        crate::works::use_clip(&db, id, b["n"].as_u64().unwrap_or(0), b["file"].as_str().unwrap_or(""), b["used"] == true)
            .and_then(|_| crate::pieces::get(&db, id)).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_pieces_export(State(app): State<Shared>, Query(q): Q) -> R {
    let id = qid(&q)?;
    let fmt = q.get("fmt").cloned().unwrap_or_else(|| "md".into());
    blocking(move || {
        let p = crate::pieces::get(&app.db(), id).map_err(|e| err(StatusCode::NOT_FOUND, e))?;
        // version=N：成品页右栏「历史版本 → 打开」看旧稿（只读）
        let old = match q.get("version").and_then(|v| v.parse::<i64>().ok()) {
            Some(v) => Some(crate::pieces::version_body(&app.db(), id, v).map_err(|e| err(StatusCode::NOT_FOUND, e))?),
            None => None,
        };
        let md = old.as_deref().unwrap_or(p["body"].as_str().unwrap_or(""));
        let text = match fmt.as_str() {
            // pv=1：本机预览，正文里引用的图片 / 视频原地显示；复制到公众号不带（本机地址粘过去打不开，照配图位）
            "wechat" if q.contains_key("pv") => crate::pieces::to_preview(md, &crate::pieces::media_url(id, &p["media"])),
            "wechat" => crate::pieces::to_wechat(md),
            "xhs" => format!("{}\n\n{}", p["title"].as_str().unwrap_or(""), crate::pieces::to_xhs(md)),
            "xhsbody" => crate::pieces::to_xhs(md),   // 发布包正文框的「复制」：小红书标题和正文是两个框
            _ => md.to_string(),
        };
        Ok(j(json!({ "text": text, "title": p["title"] })))
    })
    .await
}

// 分享链接：生成要登录；停止分享也要（没登录停不掉官网那份，报错、本机记录留着）
pub(super) async fn api_share_link(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    signed_in()?;
    // 一起用：{obj: "topic:3" | "project:1" | "chat:平台/会话", ttl, comments}
    if let Some(r) = b["obj"].as_str() {
        return crate::share_links::create_obj(&app, r, b["ttl"].as_i64().unwrap_or(30), b["comments"] == true).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e));
    }
    let piece = b["piece"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺 piece"))?;
    crate::share_links::create(&app, piece, b["ttl"].as_i64().unwrap_or(30)).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

// 伙伴网页：每个伙伴一条允许评论的分享；要登录（同分享链接）
pub(super) async fn api_partners(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::share_links::partner_list(&app.db())))).await
}

pub(super) async fn api_partner_add(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    signed_in()?;
    crate::share_links::partner_add(&app, b["name"].as_str().unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_partner_remove(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::share_links::partner_remove(&app, b["id"].as_str().unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_partner_send(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    signed_in()?;
    let piece = b["piece"].as_i64().ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺 piece"))?;
    crate::share_links::partner_send(&app, b["id"].as_str().unwrap_or(""), piece).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

/// 项目页：合并后的项目列表 + 最近的 AI 会话
pub(super) async fn api_projects(State(app): State<Shared>) -> R {
    // 只读连接：整表汇总不占全局库锁
    blocking(move || crate::projects::list(&*app.reader().map_err(ie)?).map(j).map_err(ie)).await
}

/// 发现：你用 AI 干过活、还没加进来的目录（读各家本机会话记录的目录、会话数、时间；扫文件时不占库锁）
pub(super) async fn api_projects_found(State(app): State<Shared>) -> R {
    blocking(move || {
        let known: Vec<String> = app.reader().map_err(ie)?.prepare("SELECT dir FROM agent_projects").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).map_err(ie)?;
        let (cl, cx) = crate::projects::roots();
        Ok(j(json!({ "found": crate::projects::discover(&known, (&cl, &cx)) })))
    })
    .await
}

/// 卡片交给 AI 的情况：会话、用时、用量、期间的提交、部署时间
pub(super) async fn api_item_ai(State(app): State<Shared>, Query(q): Q) -> R {
    let id: i64 = q.get("id").and_then(|v| v.parse().ok()).unwrap_or(0);
    blocking(move || {
        let r = crate::projects::item_ai_rows(&*app.reader().map_err(ie)?, id);
        Ok(j(crate::projects::item_ai(r)))
    })
    .await
}

pub(super) async fn api_item_draft(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::projects::draft(&app, b["id"].as_i64().unwrap_or(0)).await.map(|t| j(json!({ "text": t }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 马上看一次伙伴页上有没有新需求（后台每 10 分钟也看）
pub(super) async fn api_partner_pull(State(app): State<Shared>) -> R {
    crate::share_links::partner_pull(&app).await.map(|n| j(json!({ "new": n }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_share_links(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::share_links::list(&*app.reader().map_err(ie)?)))).await
}

/// 一条分享收到的评论（解开后的）：?id=
pub(super) async fn api_share_link_comments(State(app): State<Shared>, Query(q): Q) -> R {
    crate::share_links::comments(&app, q.get("id").map(|s| s.as_str()).unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_share_link_stop(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_str().unwrap_or("").to_string();
    crate::share_links::stop(&app, &id).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

// 行业工作台：切视角不切数据
pub(super) async fn api_industry(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, |db| crate::industry::view(db)).await))
}

pub(super) async fn api_industry_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::industry::set(&app.db(), b["id"].as_str().unwrap_or("")).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        Ok(j(crate::industry::view(&app.db())))
    })
    .await
}

pub(super) async fn api_industry_home(State(app): State<Shared>, Query(q): Q) -> R {
    let range = q.get("range").cloned().unwrap_or_default();
    blocking(move || Ok(j(crate::industry::home(&app, &range)))).await
}

// 邮箱 Bot
pub(super) async fn api_mailbot(State(app): State<Shared>) -> R {
    store::with_reader(&app, crate::mailbot::view).await.map(j).map_err(ie)
}

pub(super) async fn api_mailbot_save(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::mailbot::save(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

pub(super) async fn api_mailbot_brief(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let id = q.get("id").and_then(|s| s.parse().ok()).unwrap_or(0);
        crate::mailbot::brief(&app.db(), id).map(j).ok_or_else(|| err(StatusCode::NOT_FOUND, "没有该简报"))
    }).await
}

pub(super) async fn api_mailbot_run(State(app): State<Shared>) -> R {
    let a = app.clone();
    tokio::task::spawn_blocking(move || crate::mailbot::run_once(&a, "ui")).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_mailbot_dismiss(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        crate::mailbot::dismiss(&app.db(), b["id"].as_str().unwrap_or("")).map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    }).await
}

/// 作品的片段 / 成片（支持 Range）：只给这件作品已挂上的文件（works::clip_path 核对）
pub(super) async fn api_works_file(State(app): State<Shared>, Query(q): Q, req: axum::extract::Request) -> axum::response::Response {
    use axum::response::IntoResponse;
    use tower::ServiceExt;
    let id = q.get("id").and_then(|i| i.parse::<i64>().ok()).unwrap_or(0);
    let file = q.get("file").cloned().unwrap_or_default();
    let path = store::with_db(&app, move |db| crate::works::clip_path(db, id, &file).ok()).await.filter(|p| p.is_file());
    let Some(path) = path else { return (StatusCode::NOT_FOUND, "not found").into_response() };
    match tower_http::services::ServeFile::new(path).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// 演示模式：核对口令，通过就重启进第一个行业
/// 进演示 {pack?, code?}：不填演示码就是公开演示
pub(super) async fn api_demo_open(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = crate::demo::open(&app, b["code"].as_str().unwrap_or(""), b["pack"].as_str()).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    relaunch_soon(Some(id.clone()));
    Ok(j(json!({ "ok": true, "pack": id })))
}

pub(super) async fn api_demo_list(State(app): State<Shared>) -> R {
    crate::demo::list(&app).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

/// 换行业 {pack}，或 {pack:null} 退出演示回正常模式
pub(super) async fn api_demo_switch(Json(b): Json<Value>) -> R {
    let pack = b["pack"].as_str().map(String::from);
    if let Some(p) = &pack {
        if !crate::demo::status()["packs"].as_array().is_some_and(|l| l.iter().any(|x| x["id"] == p.as_str())) {
            return Err(err(StatusCode::BAD_REQUEST, "没有该行业"));
        }
    }
    relaunch_soon(pack);
    Ok(j(json!({ "ok": true })))
}
