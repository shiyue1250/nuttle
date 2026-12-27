//! 飞书群聊：用用户自己在飞书开放平台建的企业自建应用，经官方接口同步关注的群消息。
//! 只读：换 tenant_access_token → 列出机器人所在的群 → 按游标增量拉选中群的消息 → 交回 /nuttle/feishu/*，由平台包 feishu 解析。
//! App Secret 存系统凭据管理器，不进库。没有真实应用验证过之前，界面与文档都写明「待用你的应用验证」。

use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

const DEFAULT_BASE: &str = "https://open.feishu.cn";
const KEY_SERVICE: &str = "dev.nuttle.desktop";
/// 第一次同步一个群时往回取几天
const FIRST_BACK: i64 = 7 * 86400;
/// 每个群每次最多取几页（每页 50 条）
const MAX_PAGES: usize = 20;

thread_local! {
    // 单测不碰系统凭据管理器
    static TEST_SECRET: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn secret() -> Option<String> {
    if cfg!(test) {
        return TEST_SECRET.with(|s| s.borrow().clone());
    }
    keyring::Entry::new(KEY_SERVICE, "feishu_app_secret").ok()?.get_password().ok().filter(|k| !k.is_empty())
}

fn set_secret(k: &str) -> Result<(), String> {
    if cfg!(test) {
        TEST_SECRET.with(|s| *s.borrow_mut() = (!k.is_empty()).then(|| k.to_string()));
        return Ok(());
    }
    let e = keyring::Entry::new(KEY_SERVICE, "feishu_app_secret").map_err(|e| e.to_string())?;
    if k.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(k).map_err(|e| e.to_string())
}

/// 控制台看的配置：不回密钥本身
pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "feishu", "{}")).unwrap_or_else(|_| json!({}));
    json!({
        "app_id": v["app_id"].as_str().unwrap_or(""),
        "base": v["base"].as_str().filter(|b| !b.is_empty()).unwrap_or(DEFAULT_BASE),
        "chats": v["chats"].as_array().cloned().unwrap_or_default(),
        "has_secret": secret().is_some(),
        "enabled": store::setting(db, "feishu_enabled", "0") == "1",
        "last_sync": v["last_sync"].clone(),
    })
}

/// 保存凭据与关注的群。secret 不传 = 不改，"" = 删除
pub fn save(db: &Connection, b: &Value) -> Result<Value, String> {
    let mut v: Value = serde_json::from_str(&store::setting(db, "feishu", "{}")).unwrap_or_else(|_| json!({}));
    if let Some(id) = b["app_id"].as_str() {
        let id = id.trim();
        if !id.is_empty() && !id.starts_with("cli_") {
            return Err("App ID 是飞书开放平台里以 cli_ 开头的那串".into());
        }
        v["app_id"] = json!(id);
    }
    if let Some(base) = b["base"].as_str() {
        let base = base.trim().trim_end_matches('/');
        if !base.is_empty() && !crate::api::safe_url(base) {
            return Err("接口地址只能是 http(s) 链接".into());
        }
        v["base"] = json!(base);
    }
    if let Some(chats) = b["chats"].as_array() {
        let ok: Vec<Value> = chats.iter().filter(|c| c["chat_id"].as_str().is_some_and(|i| !i.is_empty())).map(|c| json!({ "chat_id": c["chat_id"], "name": c["name"].as_str().unwrap_or("") })).take(50).collect();
        v["chats"] = json!(ok);
    }
    if let Some(k) = b["secret"].as_str() {
        set_secret(k.trim())?;
    }
    store::set_setting(db, "feishu", &v.to_string()).map_err(|e| e.to_string())?;
    Ok(config(db))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_default()
}

/// 飞书接口统一返回 {code, msg, data}；code 非 0 是业务错误
async fn call(req: reqwest::RequestBuilder) -> Result<Value, String> {
    let r = req.send().await.map_err(|e| format!("无法连接飞书：{}", crate::downloads::net_why(e)))?;
    let status = r.status();
    let v: Value = r.json().await.map_err(|e| format!("飞书返回的不是 JSON（{status}）：{e}"))?;
    if v["code"].as_i64().unwrap_or(-1) != 0 {
        return Err(format!("飞书返回错误 {}：{}", v["code"], v["msg"].as_str().unwrap_or("")));
    }
    Ok(v)
}

async fn token(base: &str, app_id: &str) -> Result<String, String> {
    let secret = secret().ok_or("未填写 App Secret")?;
    if app_id.is_empty() {
        return Err("未填写 App ID".into());
    }
    let v = call(client().post(format!("{base}/open-apis/auth/v3/tenant_access_token/internal")).json(&json!({ "app_id": app_id, "app_secret": secret }))).await?;
    v["tenant_access_token"].as_str().map(String::from).ok_or_else(|| "飞书没有返回 tenant_access_token".into())
}

fn creds(app: &Shared) -> (String, String) {
    let c = config(&app.db());
    (c["base"].as_str().unwrap_or(DEFAULT_BASE).to_string(), c["app_id"].as_str().unwrap_or("").to_string())
}

// ---------------------------------------------------------------------------
// 推送到多维表格：推送地址填多维表格链接，用同一个自建应用写入（应用要有多维表格权限，并被加为该表格协作者）
// ---------------------------------------------------------------------------

/// 写入的列：全部是文本列，表里没有就先建
const BT_FIELDS: [&str; 7] = ["标题", "平台", "作者", "正文", "链接", "采集时间", "来源"];

/// 多维表格链接 → (app_token, table_id)：`https://xxx.feishu.cn/base/<app_token>?table=<table_id>`
pub fn bitable_ref(url: &str) -> Option<(String, String)> {
    let u = reqwest::Url::parse(url).ok()?;
    let mut seg = u.path_segments()?;
    seg.find(|s| *s == "base")?;
    let app = seg.next().filter(|s| !s.is_empty())?.to_string();
    let table = u.query_pairs().find(|(k, _)| k == "table").map(|(_, v)| v.to_string()).filter(|s| !s.is_empty())?;
    Some((app, table))
}

/// 推送正文 → 一行。洞察、知识更新、关注的新消息与群机器人同一段正文
fn bitable_row(body: &Value, en: bool) -> Value {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let s = |k: &str| body[k].as_str().unwrap_or("").to_string();
    let at = |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    let kind = match (body["event"].as_str(), en) {
        (Some("insight"), false) => "分析",
        (Some("knowledge"), false) => "知识",
        (Some("follow"), false) => "关注",
        (Some("insight"), true) => "Analysis",
        (Some("knowledge"), true) => "Knowledge",
        (Some("follow"), true) => "Following",
        _ => "",
    };
    if !kind.is_empty() {
        let (title, text) = crate::push::summary(body, "", en);
        return json!({ "标题": title, "平台": kind, "正文": cut(&text, 5000), "采集时间": at(now()), "来源": s("ref") });
    }
    let title = if s("title").is_empty() { cut(&s("text"), 60) } else { s("title") };
    json!({ "标题": title, "平台": s("platform"), "作者": s("author"), "正文": cut(&s("text"), 5000), "链接": s("url"), "采集时间": at(body["captured_at"].as_i64().unwrap_or(0)), "来源": s("ref") })
}

/// 写一行。ponytail: 每行都取一次令牌、查一次列；推送量小（每轮最多 20 条）够用，量大再缓存令牌与列
pub async fn bitable_add(app: &Shared, url: &str, body: &Value) -> Result<(), String> {
    let (a, t) = bitable_ref(url).ok_or("不是多维表格链接（应形如 https://xxx.feishu.cn/base/…?table=…）")?;
    let ap = app.clone();
    let (base, app_id) = tokio::task::spawn_blocking(move || creds(&ap)).await.map_err(|e| e.to_string())?;
    let en = store::with_db(app, |db| store::setting(db, "ui_lang", "zh") == "en").await;
    let tk = token(&base, &app_id).await?;
    let api = format!("{base}/open-apis/bitable/v1/apps/{a}/tables/{t}");
    let c = client();
    let have = call(c.get(format!("{api}/fields?page_size=100")).bearer_auth(&tk)).await?;
    let names: Vec<&str> = have["data"]["items"].as_array().into_iter().flatten().filter_map(|f| f["field_name"].as_str()).collect();
    for f in BT_FIELDS.iter().filter(|f| !names.contains(f)) {
        call(c.post(format!("{api}/fields")).bearer_auth(&tk).json(&json!({ "field_name": f, "type": 1 }))).await?;
    }
    call(c.post(format!("{api}/records")).bearer_auth(&tk).json(&json!({ "fields": bitable_row(body, en) }))).await?;
    Ok(())
}

/// 机器人所在的群（要先把应用的机器人拉进群）
pub async fn list_chats(app: &Shared) -> Result<Vec<Value>, String> {
    let ap = app.clone();
    let (base, app_id) = tokio::task::spawn_blocking(move || creds(&ap)).await.map_err(|e| e.to_string())?;
    let tk = token(&base, &app_id).await?;
    let (mut out, mut page) = (vec![], String::new());
    for _ in 0..10 {
        let url = reqwest::Url::parse_with_params(&format!("{base}/open-apis/im/v1/chats"), &[("page_size", "100"), ("page_token", page.as_str())]).map_err(|e| e.to_string())?;
        let v = call(client().get(url).bearer_auth(&tk)).await?;
        out.extend(v["data"]["items"].as_array().cloned().unwrap_or_default().into_iter().map(|c| json!({ "chat_id": c["chat_id"], "name": c["name"] })));
        page = v["data"]["page_token"].as_str().unwrap_or("").to_string();
        if v["data"]["has_more"] != true || page.is_empty() {
            break;
        }
    }
    Ok(out)
}

/// 消息正文：文本取 text；富文本把标题和各段文字拼起来；其他类型记一个标记
fn text_of(msg_type: &str, content: &str) -> String {
    let c: Value = serde_json::from_str(content).unwrap_or(Value::Null);
    match msg_type {
        "text" => c["text"].as_str().unwrap_or("").to_string(),
        "post" => {
            // 富文本：可能直接是 {title, content}，也可能按语言包一层 {zh_cn: {...}}
            let body = if c["content"].is_array() { &c } else { c.as_object().and_then(|o| o.values().next()).unwrap_or(&Value::Null) };
            let mut parts: Vec<String> = body["title"].as_str().filter(|t| !t.is_empty()).map(|t| vec![t.to_string()]).unwrap_or_default();
            for line in body["content"].as_array().into_iter().flatten() {
                // 链接段留下地址（月度回顾按链接认「反复出现的」）
                let l: String = line
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|seg| match (seg["text"].as_str().unwrap_or(""), seg["href"].as_str()) {
                        (t, Some(h)) if !t.contains(h) => format!("{t} {h} "),
                        (t, _) => t.to_string(),
                    })
                    .collect();
                if !l.trim().is_empty() {
                    parts.push(l.trim_end().to_string());
                }
            }
            parts.join("\n")
        }
        other => format!("[{other}]"),
    }
}

/// 同步选中的群：从上次的位置往后取，交回入库。返回 {chats, messages}
pub async fn sync(app: &Shared) -> Result<Value, String> {
    let c = store::with_db(app, |db| config(db)).await;
    let chats = c["chats"].as_array().cloned().unwrap_or_default();
    if chats.is_empty() {
        return Err("未选择要关注的群".into());
    }
    let ap = app.clone();
    let (base, app_id) = tokio::task::spawn_blocking(move || creds(&ap)).await.map_err(|e| e.to_string())?;
    let tk = token(&base, &app_id).await?;
    let mut total = 0usize;
    for chat in &chats {
        let cid = chat["chat_id"].as_str().unwrap_or("").to_string();
        let ckey = format!("feishu_cursor_{cid}");
        // 游标是毫秒；飞书的 start_time 参数是秒
        let k2 = ckey.clone();
        let from_ms: i64 = store::with_db(app, move |db| store::setting(db, &k2, "0")).await.parse().unwrap_or(0);
        let start = if from_ms > 0 { from_ms / 1000 } else { now() - FIRST_BACK };
        let (mut msgs, mut page, mut last_ms) = (vec![], String::new(), from_ms);
        for _ in 0..MAX_PAGES {
            let st = start.to_string();
            let url = reqwest::Url::parse_with_params(
                &format!("{base}/open-apis/im/v1/messages"),
                &[("container_id_type", "chat"), ("container_id", cid.as_str()), ("start_time", st.as_str()), ("sort_type", "ByCreateTimeAsc"), ("page_size", "50"), ("page_token", page.as_str())],
            )
            .map_err(|e| e.to_string())?;
            let v = call(client().get(url).bearer_auth(&tk)).await?;
            for m in v["data"]["items"].as_array().into_iter().flatten() {
                let ms: i64 = m["create_time"].as_str().and_then(|t| t.parse().ok()).unwrap_or(0);
                if ms <= from_ms || m["deleted"] == true {
                    continue;
                }
                last_ms = last_ms.max(ms);
                let mt = m["msg_type"].as_str().unwrap_or("");
                msgs.push(json!({ "id": m["message_id"], "chat_id": cid, "seq": ms, "nickname": m["sender"]["id"], "msg_type": mt,
                                  "content": text_of(mt, m["body"]["content"].as_str().unwrap_or("")), "create_time": ms / 1000 }));
            }
            page = v["data"]["page_token"].as_str().unwrap_or("").to_string();
            if v["data"]["has_more"] != true || page.is_empty() {
                break;
            }
        }
        total += msgs.len();
        let ts = now();
        let (cid, name) = (cid.clone(), chat["name"].clone());
        store::with_db(app, move |db| -> Result<(), String> {
            if !msgs.is_empty() {
                store::ingest_batch(&db, &[json!({ "url": "https://feishu.local/nuttle/feishu/messages", "source": "feishu", "ts": ts, "body": json!({ "messages": msgs }).to_string() })])
                    .map_err(|e| e.to_string())?;
            }
            let n = store::count(&db, "SELECT COUNT(*) FROM entities WHERE platform='feishu' AND kind='message' AND json_extract(data,'$.chat_id')=?1", [&cid]).unwrap_or(0);
            let chat_row = json!({ "id": cid, "title": name, "message_count": n, "last_time": if last_ms > 0 { json!(last_ms / 1000) } else { Value::Null }, "synced_at": ts });
            store::ingest_batch(&db, &[json!({ "url": "https://feishu.local/nuttle/feishu/chats", "source": "feishu", "ts": ts, "body": json!({ "chats": [chat_row] }).to_string() })])
                .map_err(|e| e.to_string())?;
            store::set_setting(db, &ckey, &last_ms.to_string()).map_err(|e| e.to_string())
        })
        .await?;
    }
    let r = json!({ "chats": chats.len(), "messages": total, "at": now() });
    let r2 = r.clone();
    store::with_db(app, move |db| {
        let mut v: Value = serde_json::from_str(&store::setting(db, "feishu", "{}")).unwrap_or_else(|_| json!({}));
        v["last_sync"] = r2;
        store::set_setting(db, "feishu", &v.to_string()).ok();
    })
    .await;
    Ok(r)
}

/// 后台：开着、选了群，每 10 分钟同步一次
pub async fn run(app: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(600)).await;
        let c = store::with_db(&app, |db| config(db)).await;
        if c["enabled"] != true || c["chats"].as_array().is_none_or(Vec::is_empty) {
            continue;
        }
        if let Err(e) = sync(&app).await {
            crate::elog!("[nuttle] 飞书同步失败：{e}");
            store::with_db(&app, move |db| {
                let mut v: Value = serde_json::from_str(&store::setting(db, "feishu", "{}")).unwrap_or_else(|_| json!({}));
                let mut l = json!({ "error": e, "at": now() });
                store::keep_since(&v["last_sync"], &mut l);
                v["last_sync"] = l;
                store::set_setting(db, "feishu", &v.to_string()).ok();
            })
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Query, http::HeaderMap, routing::{get, post}, Json, Router};
    use std::collections::HashMap;

    #[test]
    fn extracts_text_and_post() {
        assert_eq!(text_of("text", r#"{"text":"今天发版吗？"}"#), "今天发版吗？");
        let post = r#"{"zh_cn":{"title":"周报","content":[[{"tag":"text","text":"完成了 "},{"tag":"a","text":"链接","href":"x"}],[{"tag":"text","text":"下周计划"}]]}}"#;
        assert_eq!(text_of("post", post), "周报\n完成了 链接 x\n下周计划", "链接段留下地址");
        assert_eq!(text_of("post", r#"{"title":"","content":[[{"tag":"text","text":"直接一层"}]]}"#), "直接一层");
        assert_eq!(text_of("image", r#"{"image_key":"img_x"}"#), "[image]");
    }

    #[test]
    fn validates_config() {
        let dir = std::env::temp_dir().join(format!("nuttle-feishu-cfg-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir).unwrap();
        let db = app.db();
        assert_eq!(save(&db, &json!({ "app_id": "abc" })).unwrap_err(), "App ID 是飞书开放平台里以 cli_ 开头的那串");
        assert_eq!(save(&db, &json!({ "base": "ftp://x" })).unwrap_err(), "接口地址只能是 http(s) 链接");
        let c = save(&db, &json!({ "app_id": "cli_123", "secret": "s", "chats": [{ "chat_id": "oc_1", "name": "产品群" }, { "name": "没 id" }] })).unwrap();
        assert_eq!((c["app_id"].as_str(), c["has_secret"].as_bool(), c["chats"].as_array().unwrap().len()), (Some("cli_123"), Some(true), 1));
        assert!(c.get("secret").is_none(), "不回密钥");
    }

    /// 用本机模拟的飞书接口走一遍：换令牌 → 列群 → 同步两页消息 → 再同步不重复
    #[tokio::test]
    async fn writes_bitable_with_stub_api() {
        assert_eq!(bitable_ref("https://x.feishu.cn/base/bascn1?table=tbl1&view=v"), Some(("bascn1".into(), "tbl1".into())));
        assert_eq!(bitable_ref("https://x.feishu.cn/wiki/abc"), None);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let (s1, s2) = (seen.clone(), seen.clone());
        let stub = Router::new()
            .route("/open-apis/auth/v3/tenant_access_token/internal", post(|| async { Json(json!({ "code": 0, "tenant_access_token": "t-1" })) }))
            .route("/open-apis/bitable/v1/apps/bascn1/tables/tbl1/fields", get(|| async {
                Json(json!({ "code": 0, "data": { "items": [{ "field_name": "标题" }, { "field_name": "平台" }] } }))
            }).post(move |Json(b): Json<Value>| async move { s1.lock().unwrap().push(json!({ "field": b })); Json(json!({ "code": 0 })) }))
            .route("/open-apis/bitable/v1/apps/bascn1/tables/tbl1/records", post(move |h: HeaderMap, Json(b): Json<Value>| async move {
                assert_eq!(h.get("authorization").unwrap(), "Bearer t-1");
                s2.lock().unwrap().push(json!({ "record": b }));
                Json(json!({ "code": 0 }))
            }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-feishu-bt-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        save(&app.db(), &json!({ "app_id": "cli_1", "secret": "s", "base": format!("http://localhost:{port}") })).unwrap();
        let body = json!({ "event": "content", "ref": "nuttle:xiaohongshu/note/n1", "platform": "xiaohongshu", "title": "", "text": "露营装备怎么选", "url": "https://x/n1", "author": "博主", "captured_at": 1_700_000_000 });
        assert!(bitable_add(&app, "https://x.feishu.cn/wiki/abc", &body).await.unwrap_err().starts_with("不是多维表格链接"));
        bitable_add(&app, "https://x.feishu.cn/base/bascn1?table=tbl1", &body).await.unwrap();
        let got = seen.lock().unwrap().clone();
        let made: Vec<&str> = got.iter().filter_map(|x| x["field"]["field_name"].as_str()).collect();
        assert_eq!(made, vec!["作者", "正文", "链接", "采集时间", "来源"], "只建表里没有的列，都是文本列");
        let rec = &got.last().unwrap()["record"]["fields"];
        assert_eq!((rec["标题"].as_str(), rec["平台"].as_str(), rec["来源"].as_str()), (Some("露营装备怎么选"), Some("xiaohongshu"), Some("nuttle:xiaohongshu/note/n1")), "没标题用正文开头");
        // 洞察、知识、关注三种事件：一行的正文与群机器人同一段（push::summary；删了「采纳的结论」事件）
        let url = "https://x.feishu.cn/base/bascn1?table=tbl1";
        let events = [
            (json!({ "event": "insight", "ref": "nuttle:insight/15", "job_id": 15, "title": "每日整理", "headline": "承接情绪",
                     "findings": [{ "title": "机会在承接情绪", "level": "high", "verdict": { "verdict": "adopt" }, "evidence": [{ "quote": "不是制造情绪", "platform_name": "微信" }] }] }),
             "分析", "分析 #15 每日整理", "1. 【强】机会在承接情绪 ✅已采纳\n> 「不是制造情绪」—— 微信"),
            (json!({ "event": "knowledge", "ref": "nuttle:knowledge/run/1", "topics": [{ "name": "部署", "new": [{ "title": "48 tok/s", "relation": "improve" }], "ended": [] }] }),
             "知识", "知识更新 · 1 个分类", "- 提升：48 tok/s"),
            (json!({ "event": "follow", "ref": "nuttle:wechat-local/chat/g#9", "title": "露营群", "lines": [{ "who": "张三", "text": "周六去吗" }] }),
             "关注", "关注 · 露营群 · 1 条新消息", "张三：周六去吗"),
        ];
        for (body, kind, title, text) in events {
            bitable_add(&app, url, &body).await.unwrap();
            let rec = seen.lock().unwrap().last().unwrap()["record"]["fields"].clone();
            assert_eq!((rec["平台"].as_str(), rec["标题"].as_str(), rec["来源"].as_str()), (Some(kind), Some(title), body["ref"].as_str()));
            assert!(rec["正文"].as_str().unwrap().contains(text), "{rec}");
        }
    }

    #[tokio::test]
    async fn syncs_with_stub_api() {
        // 消息时间固定（真实飞书消息的时间不会变）；不能每次请求都按当前时间生成
        let now_ms = now() * 1000;
        let stub = Router::new()
            .route("/open-apis/auth/v3/tenant_access_token/internal", post(|Json(b): Json<Value>| async move {
                Json(if b["app_secret"] == "s3" { json!({ "code": 0, "tenant_access_token": "t-1", "expire": 7200 }) } else { json!({ "code": 10014, "msg": "app secret invalid" }) })
            }))
            .route("/open-apis/im/v1/chats", get(|h: HeaderMap| async move {
                assert_eq!(h.get("authorization").unwrap(), "Bearer t-1");
                Json(json!({ "code": 0, "data": { "items": [{ "chat_id": "oc_1", "name": "产品群" }], "has_more": false } }))
            }))
            .route("/open-apis/im/v1/messages", get(move |Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(q["container_id"], "oc_1");
                let m = |id: &str, ms: i64, t: &str| json!({ "message_id": id, "msg_type": "text", "create_time": ms.to_string(), "sender": { "id": "ou_a" }, "body": { "content": json!({ "text": t }).to_string() } });
                Json(match q.get("page_token").map(String::as_str).unwrap_or("") {
                    "" => json!({ "code": 0, "data": { "items": [m("om_1", now_ms - 3000, "第一条"), m("om_2", now_ms - 2000, "第二条")], "has_more": true, "page_token": "p2" } }),
                    _ => json!({ "code": 0, "data": { "items": [m("om_3", now_ms - 1000, "第三条")], "has_more": false } }),
                })
            }));
        // 用 localhost：客户端会读系统代理，「127.*」例外它不认
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("nuttle-feishu-sync-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        save(&app.db(), &json!({ "app_id": "cli_1", "secret": "wrong", "base": format!("http://localhost:{port}") })).unwrap();
        assert_eq!(list_chats(&app).await.unwrap_err(), "飞书返回错误 10014：app secret invalid");
        save(&app.db(), &json!({ "secret": "s3" })).unwrap();
        let chats = list_chats(&app).await.unwrap();
        assert_eq!(chats[0]["name"], "产品群");
        assert_eq!(sync(&app).await.unwrap_err(), "未选择要关注的群");
        save(&app.db(), &json!({ "chats": chats })).unwrap();
        assert_eq!(sync(&app).await.unwrap()["messages"], 3, "两页都取到");
        assert_eq!(sync(&app).await.unwrap()["messages"], 0, "游标前进，不重复");
        let n = store::count(&app.db(), "SELECT COUNT(*) FROM entities WHERE platform='feishu' AND kind='message'", []).unwrap();
        assert_eq!(n, 3);
        let chat: Value = serde_json::from_str(&app.db().query_row("SELECT data FROM entities WHERE platform='feishu' AND kind='chat'", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((chat["title"].as_str(), chat["message_count"].as_i64()), (Some("产品群"), Some(3)));
        let t = crate::threads::thread(&app, "feishu", "chat", "oc_1").unwrap();
        assert_eq!(t["children"][0]["items"][0]["content"], "第一条", "详情里按时间先后排");
    }
}
