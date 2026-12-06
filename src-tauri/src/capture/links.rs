//! 跨平台关联 · 一期：同一条。
//! 同一篇内容在多处出现——公众号文章本身、微信收藏、聊天里转发、转进多个群——认成同一条：详情页「也出现在」，
//! 知识编译 / 简报 / 洞察只算一次（`insights::resolve` 里去重），完整导出带上关联。
//! 规整键：公众号长链接 mp.weixin.qq.com/s?__biz=…&mid=…&idx=… → `{biz}_{mid}_{idx}`（正好等于公众号文章实体的 id）；
//! 其他链接（知识星球、公众号短链接…）去掉跟踪参数与 # 片段后整条比（`canon_url`，原在 kb.rs，「反复出现的」也用这一个，两处口径一致）。
//! ponytail: 两个人发的不同短链接指向同一篇认不出（要联网展开短链）；按标题认在二期事物层

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store::rows;

/// 链接的规整键：公众号长链接 → `{biz}_{mid}_{idx}`，其他 http 链接 → `canon_url`；不是链接返回 None
pub fn url_key(url: &str) -> Option<String> {
    let u = url.trim();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return None;
    }
    // 微信的占位链接（「当前微信版本不支持展示该内容」、合并转发的说明页）：几十条不同的消息共用一个，不是同一条内容
    if PLACEHOLDER.iter().any(|h| u.split('/').nth(2).is_some_and(|host| host.eq_ignore_ascii_case(h))) {
        return None;
    }
    mp_key(u).or_else(|| Some(canon_url(u)))
}

const PLACEHOLDER: &[&str] = &["support.weixin.qq.com"];

/// 规整过的链接：去掉 # 片段和跟踪参数（utm_、spm、from、share、scene…）、末尾斜杠；只有协议和域名转小写——
/// 路径区分大小写（短链接的 token 大小写不同就是不同的链接，t.zsxq.com/l6Nsa ≠ /L6nsa），这里判的是「是不是同一条」，误并就指错
pub fn canon_url(u: &str) -> String {
    let u = u.trim();
    let (base, _) = u.split_once('#').unwrap_or((u, ""));
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let keep: Vec<&str> = query
        .split('&')
        .filter(|kv| {
            let k = kv.split('=').next().unwrap_or("").to_ascii_lowercase();
            !k.is_empty() && !["utm_", "spm", "from", "share", "scene", "src", "source", "xsec", "ref", "_t", "timestamp"].iter().any(|p| k.starts_with(p))
        })
        .collect();
    let path = path.trim_end_matches('/');
    let path = match path.split_once("://") {
        Some((scheme, rest)) => {
            let (host, tail) = rest.split_once('/').map_or((rest, ""), |(h, t)| (h, t));
            let sep = if rest.contains('/') { "/" } else { "" };
            format!("{}://{}{sep}{tail}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase())
        }
        None => path.to_string(),
    };
    if keep.is_empty() { path } else { format!("{path}?{}", keep.join("&")) }
}

fn mp_key(u: &str) -> Option<String> {
    let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
    let q = rest.strip_prefix("mp.weixin.qq.com/s?").or_else(|| rest.strip_prefix("mp.weixin.qq.com/s/?"))?;
    let q = q.split('#').next().unwrap_or("");
    let get = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=').map(|v| v.replace("%3D", "=").replace("%3d", "=")));
    let (biz, mid, idx) = (get("__biz")?, get("mid")?, get("idx")?);
    let ok = |s: &str, f: fn(char) -> bool| !s.is_empty() && s.len() <= 64 && s.chars().all(f);
    (ok(&biz, |c| c.is_ascii_alphanumeric() || "=+/".contains(c)) && ok(&mid, |c| c.is_ascii_digit()) && ok(&idx, |c| c.is_ascii_digit()))
        .then(|| format!("{biz}_{mid}_{idx}"))
}

/// 一条实体的规整键：公众号文章就是它的 id，其余看它的 url
pub fn key_of(platform: &str, kind: &str, id: &str, data: &Value) -> Option<String> {
    if platform == "weixin-mp" && kind == "article" {
        return Some(id.to_string());
    }
    // 评论的 url 是它所在那篇帖子的地址（小红书等），不是评论本身
    if kind == "comment" {
        return None;
    }
    data["url"].as_str().and_then(url_key)
}

/// 「也出现在」：和这一条同一规整键的其他实体（文章 / 收藏 / 聊天消息），带会话名与转发人，新的在前
pub fn also(db: &Connection, platform: &str, kind: &str, id: &str, data: &Value) -> rusqlite::Result<Vec<Value>> {
    let Some(key) = key_of(platform, kind, id, data) else { return Ok(vec![]) };
    // 先粗筛再逐条算键比对：url 按前缀走 url 索引（store 的 idx_ent_url；前是整条正文 LIKE、整表扫，打开详情 0.6~1.8 秒）。
    // 公众号是 mp.weixin.qq.com/s 前缀再按 mid 筛，别的是去掉协议与参数的路径前缀；http、https 各查一段
    // ponytail: 前缀区分大小写，主机名带大写的链接认不出（真实库 1.25 万条 url 里 0 条）
    let (path, mid) = match key.split_once("://") {
        Some((_, rest)) => (rest.split('?').next().unwrap_or(rest).to_string(), "%".to_string()),
        None => ("mp.weixin.qq.com/s".to_string(), crate::store::like(&format!("mid={}", key.rsplit('_').nth(1).unwrap_or("")))),
    };
    let range = |scheme: &str| [format!("{scheme}://{path}"), format!("{scheme}://{path}\u{10FFFF}")];
    let ([a, b], [c, d]) = (range("http"), range("https"));
    let by_url = |lo: &str, hi: &str| {
        format!("SELECT platform, kind, id, data FROM entities WHERE json_extract(data, '$.url') >= {lo} AND json_extract(data, '$.url') < {hi} \
                 AND kind <> 'comment' AND json_extract(data, '$.url') LIKE ?6 ESCAPE '\\'")
    };
    let cand = rows(
        db,
        &format!("SELECT platform, kind, id, data FROM entities WHERE platform='weixin-mp' AND kind='article' AND id=?1 UNION {} UNION {}", by_url("?2", "?3"), by_url("?4", "?5")),
        rusqlite::params![key, a, b, c, d, mid],
    )?;
    let mut out: Vec<Value> = cand
        .into_iter()
        .filter_map(|r| {
            let (p, k, i) = (r["platform"].as_str()?.to_string(), r["kind"].as_str()?.to_string(), r["id"].as_str()?.to_string());
            if (p.as_str(), k.as_str(), i.as_str()) == (platform, kind, id) {
                return None;
            }
            let d: Value = r["data"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
            (key_of(&p, &k, &i, &d).as_deref() == Some(key.as_str())).then(|| {
                let chat = d["chat_id"].as_str().map(|c| chat_name(db, c)).unwrap_or_default();
                json!({ "platform": p, "kind": k, "id": i, "chat": chat, "from": d["nickname"], "time": d["create_time"] })
            })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["time"].as_i64().unwrap_or(0)));
    Ok(out)
}

fn chat_name(db: &Connection, chat: &str) -> String {
    db.query_row("SELECT COALESCE(json_extract(data,'$.title'), id) FROM entities WHERE platform='wechat-local' AND kind='chat' AND id=?1", [chat], |r| r.get(0))
        .unwrap_or_else(|_| chat.to_string())
}

/// 全部关联（完整导出用）：同一规整键下有两处及以上的，每组一行 {key, refs}
pub fn groups(db: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in rows(
        db,
        "SELECT platform, kind, id, json_object('url', json_extract(data,'$.url')) AS data FROM entities \
         WHERE (platform='weixin-mp' AND kind='article') OR (kind <> 'comment' AND json_extract(data,'$.url') LIKE 'http%')",
        [],
    )? {
        let (p, k, i) = (r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""));
        let d: Value = r["data"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        if let Some(key) = key_of(p, k, i, &d) {
            by.entry(key).or_default().push(format!("nuttle:{p}/{k}/{i}"));
        }
    }
    Ok(by.into_iter().filter(|(_, v)| v.len() > 1).map(|(key, refs)| json!({ "key": key, "refs": refs })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp_long_links_normalize_to_the_article_id() {
        let u = "https://mp.weixin.qq.com/s?__biz=MzkxNDg0OTQ2Mg==&mid=2247486037&idx=2&sn=78&chksm=c0&mpshare=1&scene=24#rd";
        assert_eq!(url_key(u).as_deref(), Some("MzkxNDg0OTQ2Mg==_2247486037_2"));
        assert_eq!(url_key("http://mp.weixin.qq.com/s?__biz=MzA%3D%3D&mid=1&idx=1").as_deref(), Some("MzA==_1_1"), "转义的 = 还原");
        assert_eq!(url_key("https://mp.weixin.qq.com/s/AbCdEfGh").as_deref(), Some("https://mp.weixin.qq.com/s/AbCdEfGh"), "短链接整条比，token 大小写不改");
        assert_ne!(canon_url("https://t.zsxq.com/l6Nsa"), canon_url("https://t.zsxq.com/L6nsa"), "路径区分大小写");
        assert_eq!(canon_url("HTTPS://T.ZSXQ.com/l6Nsa/"), canon_url("https://t.zsxq.com/l6Nsa"), "协议、域名不分大小写，末尾斜杠不算");
        assert_eq!(url_key("https://t.zsxq.com/l6Nsa?utm_source=x#top"), url_key("https://t.zsxq.com/l6Nsa"), "知识星球同一条链接");
        assert_eq!(url_key("https://www.youtube.com/watch?v=x").as_deref(), Some("https://www.youtube.com/watch?v=x"));
        assert_eq!(url_key("https://mp.weixin.qq.com/s?__biz=x&mid=abc&idx=1").as_deref(), Some("https://mp.weixin.qq.com/s?__biz=x&mid=abc&idx=1"), "mid 不是数字就整条比");
        assert_eq!(url_key("不是链接"), None);
        assert_eq!(url_key("https://support.weixin.qq.com/update"), None, "微信占位链接");
        assert_eq!(key_of("xiaohongshu", "comment", "c1", &json!({ "url": "https://www.xiaohongshu.com/explore/n1" })), None, "评论带的是帖子的地址");
        assert_eq!(canon_url("https://Mp.Weixin.qq.com/s/abc?utm_source=x&id=1&scene=2#frag"), "https://mp.weixin.qq.com/s/abc?id=1");
        assert_eq!(key_of("weixin-mp", "article", "MzA==_1_1", &Value::Null).as_deref(), Some("MzA==_1_1"));
    }

    #[test]
    fn same_article_in_three_places_links_up() {
        let dir = std::env::temp_dir().join(format!("nuttle-links-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir).unwrap();
        let db = app.db();
        let url = "https://mp.weixin.qq.com/s?__biz=MzA==&mid=2247&idx=1&sn=a#rd";
        let ins = |p: &str, k: &str, i: &str, d: Value| db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,1,1)", rusqlite::params![p, k, i, d.to_string()]).unwrap();
        ins("weixin-mp", "article", "MzA==_2247_1", json!({ "title": "文章", "url": url }));
        ins("wechat-local", "favorite", "fav:1", json!({ "title": "文章", "url": url }));
        ins("wechat-local", "message", "g:1", json!({ "content": "文章", "url": url, "chat_id": "g@chatroom", "nickname": "阿青", "create_time": 5 }));
        ins("wechat-local", "chat", "g@chatroom", json!({ "title": "产品群" }));
        ins("wechat-local", "message", "g:2", json!({ "content": "别的", "url": "https://mp.weixin.qq.com/s?__biz=MzA==&mid=2247&idx=2", "chat_id": "g@chatroom" }));
        // 知识星球同一条链接转进两个群（真实库里最常见的那种）
        ins("wechat-local", "message", "g:3", json!({ "content": "星球", "url": "https://t.zsxq.com/l6Nsa", "chat_id": "g@chatroom", "create_time": 7 }));
        ins("wechat-local", "message", "h:3", json!({ "content": "星球", "url": "https://t.zsxq.com/l6Nsa", "chat_id": "h@chatroom", "create_time": 8 }));
        let z = also(&db, "wechat-local", "message", "g:3", &json!({ "url": "https://t.zsxq.com/l6Nsa" })).unwrap();
        assert_eq!(z.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), vec!["h:3"]);
        let a = also(&db, "wechat-local", "favorite", "fav:1", &json!({ "url": url })).unwrap();
        let ids: Vec<&str> = a.iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["g:1", "MzA==_2247_1"], "同一篇的另外两处，idx 不同的不算");
        assert_eq!(a[0]["chat"], "产品群");
        let g = groups(&db).unwrap();
        assert_eq!(g.len(), 2, "公众号一组、知识星球一组");
        assert!(g.iter().any(|x| x["refs"].as_array().unwrap().len() == 3));
    }
}
