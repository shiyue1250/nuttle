//! 飞书云文档：在浏览器里打开飞书文档时，正文分几段到——首段嵌在页面 HTML 里，其余由页面的
//! Web Worker 按游标请求 /space/api/docx/pages/client_vars。插件 nuttle.feishu-docs 把每段的块（精简过）交回
//! /nuttle/feishu/doc-chunks；这里把同一篇的块和库里已有的合在一起，按页面块的 children 顺序还原成 Markdown 全文，
//! 拼成 /nuttle/feishu/docs 的一条，由飞书平台包的映射卡 feishu/doc 入库（store::feishu_doc）。各段先到后到都行，缺的块到了再补上。

use rusqlite::Connection;
use serde_json::{json, Map, Value};

pub const CHUNKS: &str = "/nuttle/feishu/doc-chunks";
pub const DOCS: &str = "/nuttle/feishu/docs";
/// 文档图片：浏览器显示时走 <域>/space/api/box/stream/download/{preview,v2/cover}/<图片 token>（要登录态），
/// 代理边转发边存一份进图片缓存（proxy::tee_image），不管哪种尺寸都按 token 记成同一个地址；全文里的图片就写这个地址
pub const IMG_HOST: &str = "internal-api-drive-stream.feishu.cn";

pub fn image_url(token: &str) -> String {
    format!("https://{IMG_HOST}/space/api/box/stream/download/v2/cover/{token}")
}

/// 文档图片的另一条路（实测一篇 46 张图里 44 张走这条）：页面先 POST <域>/space/api/box/file/cdn_url/ 拿到
/// {file_token, url, secret, nonce, cipher_type:"1"}，再从 <x>-drive.feishucdn.com/object/... 下载 AES-256-GCM 密文、在页面里解密。
/// 密文对象是公开的（不带登录也能下），但带 max-age=86600，浏览器缓存约一天，看过的图不再经过代理；cdn_url 是 POST、每次打开都会调。
/// 所以代理只读 cdn_url 的返回，由囤囤鼠自己去下密文、解密，按图片 token 存进图片缓存（存过的不再下）
pub fn is_cdn_url_api(host: &str, path: &str) -> bool {
    (host == "feishu.cn" || host.ends_with(".feishu.cn")) && path.starts_with("/space/api/box/file/cdn_url")
}

/// cdn_url 的返回 → 要下的图：（CDN 地址, 图片 token, 密钥, nonce）
pub fn cdn_keys(body: &[u8]) -> Vec<(String, String, Vec<u8>, Vec<u8>)> {
    use base64::Engine;
    let Ok(v) = serde_json::from_slice::<Value>(body) else { return vec![] };
    let b64 = |s: &Value| s.as_str().and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok());
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["cipher_type"] == "1")
        .filter_map(|d| Some((d["url"].as_str()?.to_string(), d["file_token"].as_str()?.to_string(), b64(&d["secret"])?, b64(&d["nonce"])?)))
        .filter(|(u, t, k, n)| u.starts_with("https://") && !t.is_empty() && k.len() == 32 && n.len() == 12)
        .collect()
}

pub fn decrypt(key: &[u8], nonce: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit};
    aes_gcm::Aes256Gcm::new_from_slice(key).ok()?.decrypt(aes_gcm::Nonce::from_slice(nonce), data).ok()
}

/// 下密文、解密、存（逐张；存过的跳过）。失败只记日志：看不到这张图不影响全文
pub async fn fetch_images(list: Vec<(String, String, Vec<u8>, Vec<u8>)>) {
    let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build() else { return };
    for (url, tok, key, nonce) in list {
        let dest = image_url(&tok);
        if crate::imgcache::has(&dest) {
            continue;
        }
        let got = async { client.get(&url).send().await?.error_for_status()?.bytes().await }.await;
        match got.ok().and_then(|b| decrypt(&key, &nonce, &b)) {
            Some(p) => crate::imgcache::put(&dest, &p),
            None => crate::elog!("[nuttle] 飞书文档图片 {tok} 下载或解密失败"),
        }
    }
}

/// 代理看到的响应是不是飞书文档里的图片：是就给出图片 token
pub fn image_token<'a>(host: &str, path: &'a str) -> Option<&'a str> {
    if !(host == "feishu.cn" || host.ends_with(".feishu.cn")) {
        return None;
    }
    let rest = path.strip_prefix("/space/api/box/stream/download/")?;
    let tok = rest.strip_prefix("preview/").or_else(|| rest.strip_prefix("v2/cover/"))?.split(['/', '?']).next()?;
    (!tok.is_empty() && tok.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then_some(tok)
}

/// 一批交回的段 → 合并后的整篇文档，交给调用方（store::feishu_doc）按映射卡入库
pub fn assemble(db: &Connection, data: &Value) -> Vec<Value> {
    data["chunks"].as_array().into_iter().flatten().filter_map(|c| merge(db, c)).collect()
}

fn merge(db: &Connection, c: &Value) -> Option<Value> {
    let id = c["doc"].as_str().filter(|s| !s.is_empty())?;
    let old: Value = db
        .query_row("SELECT data FROM entities WHERE platform='feishu' AND kind='doc' AND id=?1", [id], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let mut blocks: Map<String, Value> = old["blocks"].as_object().cloned().unwrap_or_default();
    blocks.extend(c["blocks"].as_object()?.iter().map(|(k, v)| (k.clone(), v.clone())));
    let (text, missing) = render(&blocks, id);
    // 标题、链接、时间只有首段带：这一段没带就沿用库里的
    let pick = |k: &str| if c[k].is_null() || c[k] == "" { old[k].clone() } else { c[k].clone() };
    Some(json!({ "id": id, "title": pick("title"), "url": pick("url"), "edit_time": pick("edit_time"), "create_time": pick("create_time"),
        "text": text, "block_count": blocks.len(), "complete": blocks.contains_key(id) && missing == 0, "blocks": blocks }))
}

const LIST: &[&str] = &["bullet", "ordered", "todo"];

/// 从页面块（id = 文档 id）往下走，还原成 Markdown；返回（全文, 引用了但还没到的块数）
pub fn render(blocks: &Map<String, Value>, root: &str) -> (String, usize) {
    let mut out = vec![];
    let mut missing = 0;
    walk(blocks, root, 0, 0, &mut out, &mut missing);
    // 连续空行压成一行；有序列表按同一层连续的项编号（飞书是自动编号，块里不带序号）
    let mut text = String::new();
    let mut nums: Vec<usize> = vec![];
    for l in out {
        if l.is_empty() && (text.is_empty() || text.ends_with("\n\n")) {
            continue;
        }
        let ind = (l.len() - l.trim_start().len()) / 2;
        let line = match l.trim_start().strip_prefix("1. ") {
            Some(rest) => {
                nums.resize(ind + 1, 0);
                nums[ind] += 1;
                format!("{}{}. {rest}", "  ".repeat(ind), nums[ind])
            }
            None => {
                if !l.is_empty() {
                    nums.truncate(ind);
                }
                l
            }
        };
        text.push_str(&line);
        text.push('\n');
    }
    (text.trim().to_string(), missing)
}

fn walk(blocks: &Map<String, Value>, id: &str, indent: usize, level: usize, out: &mut Vec<String>, missing: &mut usize) {
    // ponytail: 层级封顶 40，坏数据成环时不至于栈溢出
    if level > 40 {
        return;
    }
    let Some(b) = blocks.get(id) else {
        *missing += 1;
        return;
    };
    let (t, x) = (b["t"].as_str().unwrap_or(""), b["x"].as_str().unwrap_or(""));
    match t {
        "table" => {
            let (rows, cols) = (strs(&b["rows"]), strs(&b["cols"]));
            out.push(String::new());
            for (i, r) in rows.iter().enumerate() {
                let cells: Vec<String> = cols
                    .iter()
                    .map(|c| {
                        let mut lines = vec![];
                        if let Some(cell) = b["cells"][format!("{r}{c}")].as_str() {
                            match blocks.get(cell) {
                                Some(cb) => strs(&cb["c"]).iter().for_each(|k| walk(blocks, k, 0, level + 1, &mut lines, missing)),
                                None => *missing += 1,
                            }
                        }
                        lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ").replace('|', "/")
                    })
                    .collect();
                out.push(format!("| {} |", cells.join(" | ")));
                if i == 0 {
                    out.push(format!("|{}", " --- |".repeat(cols.len())));
                }
            }
            out.push(String::new());
            return;
        }
        "page" => {}
        // 图片写成 Markdown 图片（地址见 image_url）；图注作说明文字
        "image" => out.push(match b["img"].as_str() {
            Some(tok) => format!("![{}]({})", if x.is_empty() { "图片" } else { x }, image_url(tok)),
            None => "[图片]".into(),
        }),
        // 没有文字的内嵌块：写个占位，不悄悄丢掉（字段名来自飞书块结构，暂无真实样本核对的类型只写类型名）
        "iframe" => out.push(b["url"].as_str().map_or("[嵌入内容]".into(), |u| format!("[嵌入内容]({u})"))),
        "file" => out.push(b["name"].as_str().map_or("[附件]".into(), |n| format!("[附件：{n}]"))),
        "sheet" => out.push("[电子表格]".into()),
        "bitable" => out.push("[多维表格]".into()),
        "board" | "whiteboard" | "diagram" => out.push("[画板]".into()),
        "mindnote" => out.push("[思维笔记]".into()),
        "isv" | "add_ons" => out.push("[小组件]".into()),
        "chat_card" => out.push("[群名片]".into()),
        "divider" => out.push("---".into()),
        "code" => out.push(format!("```\n{x}\n```")),
        "quote" => out.push(format!("> {x}")),
        "bullet" => out.push(format!("{}- {x}", "  ".repeat(indent))),
        "ordered" => out.push(format!("{}1. {x}", "  ".repeat(indent))),
        "todo" => out.push(format!("{}- [ ] {x}", "  ".repeat(indent))),
        h if h.starts_with("heading") => {
            let n: usize = h["heading".len()..].parse().unwrap_or(1).clamp(1, 6);
            out.push(String::new());
            out.push(format!("{} {x}", "#".repeat(n)));
        }
        _ if !x.is_empty() => out.push(x.to_string()),
        _ => {}
    }
    let next = if LIST.contains(&t) { indent + 1 } else { indent };
    for c in strs(&b["c"]) {
        walk(blocks, &c, next, level + 1, out, missing);
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn renders_in_page_order_and_counts_missing() {
        let b = blocks(json!({
            "D": { "t": "page", "x": "手册", "c": ["h", "p", "l", "t"] },
            "h": { "t": "heading2", "x": "第一章" },
            "p": { "t": "text", "x": "正文一段" },
            "l": { "t": "bullet", "x": "要点", "c": ["l2"] },
            "l2": { "t": "ordered", "x": "子项" },
            "t": { "t": "table", "rows": ["r1", "r2"], "cols": ["c1", "c2"], "cells": { "r1c1": "a", "r1c2": "b", "r2c1": "c", "r2c2": "d" } },
            "a": { "t": "table_cell", "c": ["a1"] }, "a1": { "t": "text", "x": "目标" },
            "b": { "t": "table_cell", "c": ["b1"] }, "b1": { "t": "text", "x": "路径 | 说明" },
            "c": { "t": "table_cell", "c": ["c1x"] }, "c1x": { "t": "text", "x": "推文" },
            "d": { "t": "table_cell", "c": ["d1"] }
        }));
        let (text, missing) = render(&b, "D");
        assert_eq!(text, "## 第一章\n正文一段\n- 要点\n  1. 子项\n\n| 目标 | 路径 / 说明 |\n| --- | --- |\n| 推文 |  |");
        assert_eq!(missing, 1, "d1 还没到");
    }

    #[test]
    fn images_and_embeds_are_kept() {
        let b = blocks(json!({
            "D": { "t": "page", "c": ["i", "j", "f", "s"] },
            "i": { "t": "image", "img": "Tok_1", "x": "登录页" }, "j": { "t": "image" },
            "f": { "t": "file", "name": "教程.mp4" }, "s": { "t": "sheet" }
        }));
        let img = image_url("Tok_1");
        assert_eq!(render(&b, "D").0, format!("![登录页]({img})\n[图片]\n[附件：教程.mp4]\n[电子表格]"));
        assert_eq!(image_token("internal-api-drive-stream.feishu.cn", "/space/api/box/stream/download/preview/Tok_1"), Some("Tok_1"));
        assert_eq!(image_token("x.feishu.cn", "/space/api/box/stream/download/v2/cover/Tok_1/"), Some("Tok_1"));
        assert_eq!(image_token("evil.com", "/space/api/box/stream/download/preview/Tok_1"), None);
        assert_eq!(image_token("x.feishu.cn", "/space/api/box/stream/download/preview/../a"), None);
    }

    #[test]
    fn learns_cdn_keys_and_decrypts() {
        use aes_gcm::aead::{Aead, KeyInit};
        use base64::Engine;
        let (key, nonce) = ([7u8; 32], [9u8; 12]);
        let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
        let enc = aes_gcm::Aes256Gcm::new_from_slice(&key).unwrap().encrypt(aes_gcm::Nonce::from_slice(&nonce), png.as_slice()).unwrap();
        let b = |x: &[u8]| base64::engine::general_purpose::STANDARD.encode(x);
        let body = json!({ "code": 0, "data": [
            { "file_token": "Tok_9", "url": "https://lf3-drive.feishucdn.com/object/1000/box-file/abc", "secret": b(&key), "nonce": b(&nonce), "cipher_type": "1" },
            { "file_token": "Plain", "url": "https://lf3-drive.feishucdn.com/object/1000/box-file/def", "secret": "", "nonce": "", "cipher_type": "0" }
        ] });
        let keys = cdn_keys(body.to_string().as_bytes());
        assert_eq!(keys.len(), 1, "不加密 / 没有密钥的不要");
        let (url, tok, k, n) = &keys[0];
        assert_eq!((url.as_str(), tok.as_str(), decrypt(k, n, &enc)), ("https://lf3-drive.feishucdn.com/object/1000/box-file/abc", "Tok_9", Some(png)));
        assert!(decrypt(k, n, b"tampered").is_none());
        assert!(is_cdn_url_api("x.feishu.cn", "/space/api/box/file/cdn_url/") && !is_cdn_url_api("evil.com", "/space/api/box/file/cdn_url/"));
    }

    #[test]
    fn numbers_consecutive_ordered_items_per_level() {
        let b = blocks(json!({
            "D": { "t": "page", "c": ["a", "b", "x", "c"] },
            "a": { "t": "ordered", "x": "一" }, "b": { "t": "ordered", "x": "二", "c": ["b1", "b2"] },
            "b1": { "t": "ordered", "x": "二之一" }, "b2": { "t": "ordered", "x": "二之二" },
            "x": { "t": "text", "x": "中间一段" }, "c": { "t": "ordered", "x": "重新开始" }
        }));
        assert_eq!(render(&b, "D").0, "1. 一\n2. 二\n  1. 二之一\n  2. 二之二\n中间一段\n1. 重新开始");
    }

    #[test]
    fn later_chunk_fills_in_and_order_does_not_matter() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE entities (platform TEXT, kind TEXT, id TEXT, data TEXT)").unwrap();
        // 后一段先到：还没有页面块，不算完整
        let late = json!({ "chunks": [{ "doc": "D", "blocks": { "q": { "t": "text", "x": "后半段" } } }] });
        let d = assemble(&db, &late)[0].clone();
        assert_eq!((d["complete"].as_bool(), d["text"].as_str()), (Some(false), Some("")));
        db.execute("INSERT INTO entities VALUES ('feishu','doc','D',?1)", [d.to_string()]).unwrap();
        // 首段到了：带页面块、标题、链接，和库里的后半段合起来
        let first = json!({ "chunks": [{ "doc": "D", "title": "手册", "url": "https://x.feishu.cn/docx/D", "edit_time": 1792000000,
            "blocks": { "D": { "t": "page", "x": "手册", "c": ["p", "q"] }, "p": { "t": "text", "x": "前半段" } } }] });
        let d = assemble(&db, &first)[0].clone();
        assert_eq!(d["text"], "前半段\n后半段");
        assert_eq!((d["complete"].as_bool(), d["block_count"].as_u64(), d["title"].as_str()), (Some(true), Some(3), Some("手册")));
        assert!(assemble(&db, &json!({ "chunks": [{ "doc": "" }] })).is_empty(), "没有文档 id 的段不要");
    }
}
