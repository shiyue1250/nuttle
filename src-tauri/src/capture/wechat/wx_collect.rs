//! 文件传输助手里转发的公众号文章、视频号，自动采下来（「我每天在手机浏览微信，会看到很多可用的素材，
//! 动作就是把他们转发给文件传输助手，但是后面也没有真的去做一个收藏整理」；定：不另做收集箱，采下来后走现有的知识流程）。
//! - 视频号：卡片 XML 的 <finderFeed> 里有完整描述、作者、时长、封面、视频编号，存成同一编号的视频号视频
//!   （`/nuttle/wechat-local/finder`）。视频文件要在电脑微信里播放一次才拿得到：卡片里的地址没有 token，直接取返回 400（实测）。
//!   播放后采集代理按同一编号补全，两条合成一条。
//! - 公众号：消息里有文章网址。应用自己取文章页，交给公众号文章插件解析，和点开过一样；
//!   贴图（image_detail）与部分文章会遇到微信的「环境异常」验证页，记下失败，等你在微信里点开一次由代理接住。
//!   每轮最多取 4 篇、间隔 8 秒，失败的隔 6 小时再试、最多 3 次。

use std::time::Duration;

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::store::{self, now, Shared};

const CHAT: &str = "filehelper";
const LIMIT: usize = 500;
const KEY: &str = "wx_collect";
const PER_TICK: usize = 4;
const TRIES: i64 = 3;
// 微信电脑版内置浏览器的 UA：普通桌面 UA 取文章页更容易被要求验证（实测）
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36 NetType/WIFI MicroMessenger/7.0.20.1781(0x6700143B) WindowsWechat(0x63090c11) XWEB/11275 Flue";

/// 卡片里的视频号 → 视频号视频（已有同编号的不动：采集代理采到的更全）。返回新存的条数
pub fn save_finders(db: &Connection, msgs: &[Value]) -> rusqlite::Result<usize> {
    let ver = crate::registry::bundled_card("weixin/channels-video").and_then(|c| c["version"].as_str().map(String::from)).unwrap_or_default();
    let mut n = 0;
    for m in msgs {
        let f = &m["finder"];
        let Some(id) = f["object_id"].as_str().filter(|s| !s.is_empty()) else { continue };
        let data = json!({ "id": id, "title": f["desc"], "author": f["nickname"], "author_id": f["username"], "author_head": f["avatar"],
                           "cover": f["cover"], "duration_s": f["duration"], "width": f["width"], "height": f["height"],
                           "shared_in": "文件传输助手", "shared_at": m["ts"] });
        let t = m["ts"].as_i64().unwrap_or_else(now);
        n += db.execute(
            "INSERT OR IGNORE INTO entities (platform, kind, id, source, data, card, card_version, first_seen, last_seen) VALUES ('weixin', 'video', ?1, '/nuttle/wechat-local/finder', ?2, 'weixin/channels-video', ?3, ?4, ?4)",
            params![id, data.to_string(), ver, t],
        )?;
    }
    Ok(n)
}

/// 公众号文章的编号（与文章卡一致：__biz_mid_idx）；短链接（/s/xxxx）算不出来
fn article_id(url: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    let get = |k: &str| q.split('&').find_map(|p| p.strip_prefix(&format!("{k}=")).map(|v| v.replace("%3D", "=")));
    Some(format!("{}_{}_{}", get("__biz")?, get("mid")?, get("idx").unwrap_or_else(|| "1".into())))
}

fn state(db: &Connection) -> Map<String, Value> {
    serde_json::from_str::<Value>(&store::setting(db, KEY, "{}")).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// 还要取的文章：消息里的公众号链接，去掉已采到的、已取过的、失败满次数或刚失败过的；新的在前
fn pending(db: &Connection, msgs: &[Value]) -> Vec<String> {
    let st = state(db);
    let mut seen = std::collections::HashSet::new();
    let mut v: Vec<&Value> = msgs.iter().collect();
    v.sort_by_key(|m| std::cmp::Reverse(m["ts"].as_i64().unwrap_or(0)));
    v.into_iter()
        .filter_map(|m| m["url"].as_str().filter(|u| u.starts_with("https://mp.weixin.qq.com/")).map(String::from))
        .filter(|u| seen.insert(u.clone()))
        .filter(|u| {
            let s = st.get(u.as_str()).cloned().unwrap_or(Value::Null);
            if s["ok"] == true {
                return false;
            }
            let (tries, at) = (s["tries"].as_i64().unwrap_or(0), s["at"].as_i64().unwrap_or(0));
            tries < TRIES && (tries == 0 || now() - at > 6 * 3600)
        })
        .filter(|u| !saved(db, u))
        .collect()
}

fn saved(db: &Connection, url: &str) -> bool {
    article_id(url).is_some_and(|id| db.query_row("SELECT 1 FROM entities WHERE platform='weixin-mp' AND kind='article' AND id=?1", [&id], |_| Ok(())).is_ok())
}

/// 取过没成、库里也还没有的文章，在聊天里那条消息上带 miss = 原因，卡片标「未收录」。
/// 2026-12 查到 57 篇（贴图 51 篇：微信对微信以外的浏览器一律要人拖滑块）几周没收进来，哪里都看不到
pub(crate) fn mark_missing(db: &Connection, r: &mut Value) {
    if r["username"] != CHAT {
        return;
    }
    let st = state(db);
    for m in r["messages"].as_array_mut().into_iter().flatten() {
        let why = m["url"].as_str().and_then(|u| st.get(u).filter(|s| s["ok"] != true && !saved(db, u))).map(|s| s["err"].clone());
        if let Some(e) = why {
            m["miss"] = e;
        }
    }
}

fn mark(db: &Connection, url: &str, ok: bool, err: &str) {
    let mut st = state(db);
    let tries = st.get(url).and_then(|s| s["tries"].as_i64()).unwrap_or(0) + 1;
    st.insert(url.into(), json!({ "ok": ok, "tries": tries, "at": now(), "err": err }));
    // 只留最近 2000 条，免得设置越存越大
    if st.len() > 2000 {
        let mut keys: Vec<(String, i64)> = st.iter().map(|(k, v)| (k.clone(), v["at"].as_i64().unwrap_or(0))).collect();
        keys.sort_by_key(|(_, at)| *at);
        for (k, _) in keys.into_iter().take(st.len() - 2000) {
            st.remove(&k);
        }
    }
    if let Err(e) = store::set_setting(db, KEY, &Value::Object(st).to_string()) {
        crate::elog!("[nuttle] 文件传输助手采集进度存不下：{e}");
    }
}

/// 取文章页（不走系统代理：采集开着时系统代理就是自己，证书也不在 rustls 的信任列表里）
async fn fetch(url: &str) -> Result<String, String> {
    let c = reqwest::Client::builder().no_proxy().user_agent(UA).timeout(Duration::from_secs(25)).build().map_err(|e| e.to_string())?;
    let r = c.get(url).send().await.map_err(|e| format!("无法打开文章页：{}", crate::downloads::net_why(e)))?;
    if !r.status().is_success() {
        return Err(format!("文章页返回 {}", r.status().as_u16()));
    }
    let h = r.text().await.map_err(|e| format!("文章页读取不完整：{}", crate::downloads::net_why(e)))?;
    if h.contains("环境异常") || h.contains("secitptpage") {
        return Err("微信要求验证，需在微信中打开一次".into());
    }
    if !(h.contains("js_content") || h.contains("cgiDataNew")) {
        return Err("文章页没有正文（可能已删除）".into());
    }
    Ok(h)
}

/// 一轮：读文件传输助手（缓存超过 5 分钟就重读），存视频号卡片，再取几篇还没采到的文章
pub async fn tick(app: &Shared) -> Result<Value, String> {
    let dir = store::setting(&app.db(), "wechat_local_dir", "");
    let data = app.data.clone();
    let path = crate::wechat_local::chat_cache_path(&data, CHAT, LIMIT);
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 300);
    let v = tokio::task::spawn_blocking(move || crate::wechat_local::chat_cached(&data, (!dir.is_empty()).then_some(dir.as_str()), CHAT, LIMIT, !fresh))
        .await
        .map_err(|e| e.to_string())??;
    let msgs = v["messages"].as_array().cloned().unwrap_or_default();
    let videos = save_finders(&app.db(), &msgs).map_err(|e| e.to_string())?;
    let todo: Vec<String> = app.read(|db| pending(db, &msgs)).into_iter().take(PER_TICK).collect();
    let mut got = 0;
    for (i, url) in todo.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(Duration::from_secs(8)).await;
        }
        match fetch(url).await {
            Ok(html) => {
                let n = crate::plugins::run_response(|| app.db(), url, "text/html", &html);
                mark(&app.db(), url, n > 0, if n > 0 { "" } else { "插件未解析出文章" });
                got += usize::from(n > 0);
            }
            Err(e) => mark(&app.db(), url, false, &e),
        }
    }
    if videos > 0 || got > 0 {
        crate::slog!("[nuttle] 文件传输助手：新存视频号 {videos} 条、公众号文章 {got} 篇");
    }
    Ok(json!({ "videos": videos, "articles": got, "tried": todo.len() }))
}

/// 后台：聊天与群聊读取开着才跑，每 3 分钟一轮
pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        if crate::wechat_local::chats_on(&app.db()) {
            if let Err(e) = tick(&app).await {
                crate::elog!("[nuttle] 文件传输助手采集失败：{e}");
            }
        }
        tokio::time::sleep(Duration::from_secs(180)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_pending() {
        assert_eq!(article_id("https://mp.weixin.qq.com/s?__biz=MzA3MDcwNDY1Mg==&mid=2247484689&idx=1&sn=x").as_deref(), Some("MzA3MDcwNDY1Mg==_2247484689_1"));
        assert_eq!(article_id("https://mp.weixin.qq.com/s?t=pages/image_detail&scene=1&__biz=MzY5&mid=22&idx=2&sn=y").as_deref(), Some("MzY5_22_2"));
        assert_eq!(article_id("https://mp.weixin.qq.com/s/AbCd"), None);
        let dir = std::env::temp_dir().join(format!("nuttle-wxc-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        let msgs = vec![
            json!({ "ts": 10, "url": "https://mp.weixin.qq.com/s?__biz=A&mid=1&idx=1" }),
            json!({ "ts": 20, "url": "https://mp.weixin.qq.com/s?__biz=B&mid=2&idx=1" }),
            json!({ "ts": 30, "url": "https://example.com/x" }),
            json!({ "ts": 40, "finder": { "object_id": "123", "desc": "描述", "nickname": "作者" } }),
        ];
        assert_eq!(pending(&db, &msgs), ["https://mp.weixin.qq.com/s?__biz=B&mid=2&idx=1", "https://mp.weixin.qq.com/s?__biz=A&mid=1&idx=1"], "新的在前，非公众号不取");
        mark(&db, "https://mp.weixin.qq.com/s?__biz=B&mid=2&idx=1", true, "");
        mark(&db, "https://mp.weixin.qq.com/s?__biz=A&mid=1&idx=1", false, "验证");
        assert!(pending(&db, &msgs).is_empty(), "取到的不再取；刚失败的 6 小时内不重试");
        let mut chat = json!({ "username": CHAT, "messages": msgs });
        mark_missing(&db, &mut chat);
        assert_eq!((chat["messages"][0]["miss"].as_str(), chat["messages"][1]["miss"].is_null(), chat["messages"][2]["miss"].is_null()), (Some("验证"), true, true));
        assert_eq!(save_finders(&db, &msgs).unwrap(), 1);
        assert_eq!(save_finders(&db, &msgs).unwrap(), 0, "已有同编号的不动");
        let t: String = db.query_row("SELECT json_extract(data,'$.title') FROM entities WHERE platform='weixin' AND kind='video' AND id='123'", [], |r| r.get(0)).unwrap();
        assert_eq!(t, "描述");
    }
}
