//! 账号、设备互联、手机、推送。
use super::*;

/// 定时任务：列表；{id, on} 开关、{id, remove: true} 删、{id, run: true} 立即跑一次（照常按来源比新内容；上一次没结束就不开）
pub(super) async fn api_subs(State(app): State<Shared>) -> R {
    Ok(j(store::with_db(&app, |db| {
        crate::subs::settle(db);
        crate::subs::list(db)
    }).await))
}

pub(super) async fn api_subs_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    if b["run"] == true {
        let (a, id) = (app.clone(), b["id"].as_i64().unwrap_or(0));
        store::with_db(&app, move |db| crate::subs::begin(db, id, None)).await.map_err(|e| err(StatusCode::CONFLICT, e))?;
        tokio::spawn(async move { crate::subs::fire(&a, id).await });
        return Ok(j(store::with_db(&app, crate::subs::list).await));
    }
    if b["title"].is_string() {
        crate::subs::create(&app, &b).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
        return Ok(j(store::with_db(&app, crate::subs::list).await));
    }
    blocking(move || crate::subs::set(&app.db(), &b).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
}

// 云端 AI 的本地数据中继：{on, renew?}
pub(super) async fn api_relay(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::relay::view(&app)))).await
}

/// 谁能访问这台：名册里的其他电脑、这台给它的档位与范围、有没有在等的申请
pub(super) async fn api_dev_access(State(app): State<Shared>) -> R {
    Ok(j(crate::devlink::view_live(&app).await))
}

/// {id, level: none | read | full, scope?: all | no_wechat}，或 {keep_awake}
pub(super) async fn api_dev_access_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    blocking(move || {
        let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
        let db = app.db();
        // {keep_awake: bool} 让这台保持唤醒
        let r = if let Some(k) = b["keep_awake"].as_bool() {
            crate::devlink::set_awake(&db, k)
        } else {
            crate::devlink::set_grant(&db, &s("id"), &s("level"), b["scope"].as_str())
        };
        r.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
    })
    .await
}

pub(super) async fn api_relay_set(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    // 云端 AI 一把一把地管：client 是哪一把（默认那把为空）；level / scope 只改它的档位、范围，下一次调用就按新的；
    // add = 加一个（给名字）；remove / renew_client = 删掉它、给它换一把
    let client = b["client"].as_str().unwrap_or("").to_string();
    let bad = |e: String| err(StatusCode::BAD_REQUEST, e);
    if let Some(l) = b["level"].as_str().map(str::to_string) {
        return blocking(move || { crate::relay::set_level(&app.db(), &client, &l).map_err(bad)?; Ok(j(crate::relay::view(&app))) }).await;
    }
    if let Some(s) = b["scope"].as_str().map(str::to_string) {
        return blocking(move || { crate::relay::set_scope(&app.db(), &client, &s).map_err(bad)?; Ok(j(crate::relay::view(&app))) }).await;
    }
    if let Some(n) = b["add"].as_str().map(str::to_string) {
        return blocking(move || { crate::relay::add_client(&app.db(), &n).map_err(bad)?; Ok(j(crate::relay::view(&app))) }).await;
    }
    if let Some(id) = b["remove"].as_str().or(b["renew_client"].as_str()).map(str::to_string) {
        let renew = b["renew_client"].is_string();
        return blocking(move || { crate::relay::drop_client(&app.db(), &id, renew).map_err(bad)?; Ok(j(crate::relay::view(&app))) }).await;
    }
    // 打开要登录（中继占官网资源）；关掉不拦
    if b["on"] == true {
        signed_in()?;
    }
    blocking(move || { crate::relay::set(&app.db(), b["on"] == true, b["renew"] == true).map_err(|e| err(StatusCode::BAD_REQUEST, e))?; Ok(j(crate::relay::view(&app))) }).await
}

pub(super) async fn api_phone(State(app): State<Shared>) -> R {
    // 上次官网没收回成功的手机 App 配对，借打开抽屉再试
    let a = app.clone();
    tokio::spawn(async move { crate::phone_app::retry_revokes(&a).await });
    blocking(move || {
        let db = app.db();
        let mut v = json!({});
        let more = crate::phone_app::view(&db);
        v["phones"] = more["phones"].clone();
        v["pairing"] = more["pairing"].clone();
        v["pair_err"] = more["pair_err"].clone();
        Ok(j(v))
    })
    .await
}

/// 手机 App：配一部
pub(super) async fn api_phone_pair(State(app): State<Shared>) -> R {
    signed_in()?;
    crate::phone_app::pair(&app).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_phone_pair_cancel(State(app): State<Shared>) -> R {
    crate::phone_app::cancel(&app).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn api_phone_revoke(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let id = b["id"].as_str().unwrap_or("").to_string();
    match crate::phone_app::revoke(&app, &id).await {
        Ok(v) => Ok(j(v)),
        Err(e) if e == "没有该手机" => Err(err(StatusCode::NOT_FOUND, e)),
        Err(e) => Err(err(StatusCode::BAD_GATEWAY, e)),
    }
}

/// 设置跟着人走：开没开、等不等钥匙、这台用不上的
pub(super) async fn api_carry(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::carry::view(&app)))).await
}

/// {on: bool} 开 / 关这台 | {now: true} 立即同步一轮 | {allow / deny: 安装编号} 核对数字后递不递钥匙 | {code: true} 看备用同步码 | {code: "…"} 用同步码
pub(super) async fn api_carry_post(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    let bad = |e: String| err(StatusCode::BAD_REQUEST, e);
    if let Some(on) = b["on"].as_bool() {
        return crate::carry::set_on(&app, on).await.map(j).map_err(bad);
    }
    // 管理抽屉：{item: 项, sync: bool} 这一项同步不同步
    if let Some(id) = b["item"].as_str() {
        return crate::carry::set_item(&app, id, b["sync"] != false).await.map(j).map_err(bad);
    }
    // 旧电脑上核对过 6 位数字：{allow: 安装编号} 递钥匙 | {deny: 安装编号} 不递
    if let Some(id) = b["allow"].as_str().or(b["deny"].as_str()) {
        return crate::carry::decide(&app, id, b["allow"].is_string()).await.map(j).map_err(bad);
    }
    // 管理抽屉里移除别的电脑：{remove: 安装编号}
    if let Some(id) = b["remove"].as_str() {
        return crate::carry::remove(&app, id).await.map(j).map_err(bad);
    }
    if b["now"] == true {
        crate::carry::round(&app).await.map_err(bad)?;
        return blocking(move || Ok(j(crate::carry::view(&app)))).await;
    }
    Err(bad("不认识的操作".into()))
}

// ---- 账号：邮箱验证码登录；凭证在凭据管理器、授权离线验签 ----

pub(super) async fn api_account(State(app): State<Shared>) -> R {
    blocking(move || Ok(j(crate::account::status(&*app.reader().map_err(ie)?)))).await
}

pub(super) async fn api_account_code(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::account::request_code(&app, b["email"].as_str().unwrap_or("").trim(), b["consent"] == true).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_account_verify(State(app): State<Shared>, Json(b): Json<Value>) -> R {
    crate::account::verify(&app, b["email"].as_str().unwrap_or("").trim(), b["code"].as_str().unwrap_or("")).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_account_logout(State(app): State<Shared>) -> R {
    crate::account::logout(&app).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_account_delete(State(app): State<Shared>) -> R {
    crate::account::delete(&app).await.map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
}

pub(super) async fn api_push(State(app): State<Shared>) -> R {
    blocking(move || {
        Ok(j(crate::push::state(&app.db())))
    })
    .await
}

pub(super) async fn api_push_save(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    blocking(move || {
        crate::push::save(&app.db(), &body).map(|id| j(json!({ "ok": true, "id": id }))).map_err(|(c, m)| err(c, m))
    })
    .await
}

pub(super) async fn api_push_delete(State(app): State<Shared>, Query(q): Q) -> R {
    blocking(move || {
        let Some(id) = q.get("id").and_then(|v| v.parse().ok()) else { return Err(err(StatusCode::BAD_REQUEST, "缺少 id")) };
        crate::push::delete(&app.db(), id).map(|_| j(json!({ "ok": true }))).map_err(|(c, m)| err(c, m))
    })
    .await
}

pub(super) async fn api_push_test(State(app): State<Shared>, Json(body): Json<Value>) -> R {
    let Some(id) = body["id"].as_i64() else { return Err(err(StatusCode::BAD_REQUEST, "缺少 id")) };
    crate::push::test(&app, id).await.map(j).map_err(|(c, m)| err(c, m))
}
