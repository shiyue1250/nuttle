//! WebDAV：NAS（群晖、威联通）、坚果云等经 WebDAV 共享的文件夹，和本机文件夹一样只读扫描、取正文，
//! 结果同样归平台「文件」（`files.rs` 的入库与卡）。服务器地址与账号在设置 `files.webdav`，密码在系统凭据管理器。
//! 逐层 PROPFIND（Depth: 1，很多服务关了 infinity）；按修改时间 + 大小判断变没变；变了且能读文字的才下载、读完即删。

use std::time::Duration;

use serde_json::{json, Value};

/// 一台服务器最多看多少个文件、一轮最多新收多少个（与本机文件夹同口径）
const WALK_MAX: usize = 20_000;
const DEPTH_MAX: usize = 12;

pub struct Server {
    pub url: String,
    pub user: String,
    pub pass: String,
}

pub struct Item {
    pub href: String,
    pub size: i64,
    pub mtime: i64,
}

fn key_user(url: &str, user: &str) -> String {
    format!("webdav:{user}@{url}")
}

pub fn password(url: &str, user: &str) -> String {
    keyring::Entry::new("dev.nuttle.desktop", &key_user(url, user)).ok().and_then(|e| e.get_password().ok()).unwrap_or_default()
}

pub fn set_password(url: &str, user: &str, pass: &str) -> Result<(), String> {
    let e = keyring::Entry::new("dev.nuttle.desktop", &key_user(url, user)).map_err(|e| e.to_string())?;
    if pass.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(pass).map_err(|e| format!("密码无法存入系统凭据管理器：{e}"))
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())
}

/// 地址里的路径部分（href 多是只带路径的），用来拼完整地址、算相对路径
fn origin(url: &str) -> (&str, &str) {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let i = rest.find('/').unwrap_or(rest.len());
    let cut = url.len() - (rest.len() - i);
    (&url[..cut], &url[cut..])
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            // 按字节取两位，`%` 后面跟中文时不切到字符中间（原来 panic）
            if let Some(x) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(x);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// PROPFIND 的 multistatus → [(href, 是不是目录, 大小, 修改时间)]
fn parse(xml: &str) -> Vec<(String, bool, i64, i64)> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    let (mut out, mut buf) = (vec![], vec![]);
    let (mut href, mut dir, mut size, mut mt, mut cur) = (String::new(), false, 0i64, 0i64, String::new());
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let n = e.local_name().as_ref().to_string();
                if n == "response" {
                    (href, dir, size, mt) = (String::new(), false, 0, 0);
                }
                if n == "collection" {
                    dir = true;
                }
                cur = n;
            }
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == "collection" {
                    dir = true;
                }
            }
            Ok(Event::Text(t)) => {
                let v = t.xml10_content().to_string();
                match cur.as_str() {
                    "href" => href.push_str(v.trim()),
                    "getcontentlength" => size = v.trim().parse().unwrap_or(0),
                    "getlastmodified" => mt = chrono::DateTime::parse_from_rfc2822(v.trim()).map(|d| d.timestamp()).unwrap_or(0),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "response" && !href.is_empty() {
                    out.push((std::mem::take(&mut href), dir, size, mt));
                }
                cur.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

const BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/></d:prop></d:propfind>"#;

async fn propfind(c: &reqwest::Client, s: &Server, url: &str, depth: &str) -> Result<String, String> {
    let m = reqwest::Method::from_bytes(b"PROPFIND").map_err(|e| e.to_string())?;
    let r = c.request(m, url).basic_auth(&s.user, Some(&s.pass)).header("Depth", depth).header("Content-Type", "application/xml").body(BODY).send().await
        .map_err(|e| format!("无法连接 {}：{}", s.url, e.without_url()))?;
    match r.status().as_u16() {
        207 | 200 => r.text().await.map_err(|e| e.to_string()),
        401 | 403 => Err(format!("{} 用户名或密码不正确", s.url)),
        n => Err(format!("{} 返回 {n}", s.url)),
    }
}

/// 加服务器前试一次：根目录列得出来才算
pub async fn check(s: &Server) -> Result<(), String> {
    let c = client()?;
    propfind(&c, s, &s.url, "0").await.map(|_| ())
}

/// 逐层列出所有文件（跳过隐藏目录与 skip 判定的目录、`.` / `~` 开头的文件）
pub async fn walk(s: &Server, skip: impl Fn(&str) -> bool) -> Result<Vec<Item>, String> {
    let c = client()?;
    let (host, _) = origin(&s.url);
    let mut queue = vec![(format!("{}/", s.url.trim_end_matches('/')), 0usize)];
    let mut out = vec![];
    while let Some((dir, depth)) = queue.pop() {
        let xml = propfind(&c, s, &dir, "1").await?;
        let me = origin(&dir).1.trim_end_matches('/').to_string();
        for (href, is_dir, size, mt) in parse(&xml) {
            let path = if href.starts_with("http") { origin(&href).1.to_string() } else { href.clone() };
            let p = path.trim_end_matches('/');
            // Only the direct children of this listing belong to a Depth: 1
            // response. Never follow siblings sharing the same directory prefix.
            let decoded = pct_decode(p);
            let parent = pct_decode(&me);
            let Some(name) = decoded.strip_prefix(&parent).and_then(|t|t.strip_prefix('/')) else { continue };
            if name.is_empty() || name.contains(['/', '\\', '\0']) || matches!(name, "." | "..") {
                continue;
            }
            if is_dir {
                if depth + 1 < DEPTH_MAX && !skip(name) {
                    queue.push((format!("{host}{p}/"), depth + 1));
                }
            } else if !name.starts_with(['.', '~']) {
                out.push(Item { href: format!("{host}{p}"), size, mtime: mt });
                if out.len() >= WALK_MAX {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// 下载一个文件到临时位置（扩展名照原样，取正文用），返回路径
pub async fn fetch(s: &Server, href: &str, to: &std::path::Path) -> Result<(), String> {
    let c = client()?;
    let r = c.get(href).basic_auth(&s.user, Some(&s.pass)).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("下载失败：{}", crate::downloads::net_why(e)))?;
    // 按流读、超过文件转文字的上限就停：服务器自报的大小不可信
    let b = crate::connector::read_capped(r, crate::files::READ_MAX as usize).await?.ok_or("文件过大，未下载")?;
    std::fs::write(to, &b).map_err(|e| e.to_string())
}

/// 给界面看的相对路径、文件名
pub fn names(server: &str, href: &str) -> (String, String) {
    let full = pct_decode(href);
    let base = pct_decode(server.trim_end_matches('/'));
    let rel = full.strip_prefix(&base).unwrap_or(&full).trim_start_matches('/').to_string();
    let name = rel.rsplit('/').next().unwrap_or("").to_string();
    (rel, name)
}

pub fn servers(cfg: &Value) -> Vec<Server> {
    cfg["webdav"].as_array().into_iter().flatten().filter_map(|x| {
        let (url, user) = (x["url"].as_str()?.to_string(), x["user"].as_str().unwrap_or("").to_string());
        let pass = password(&url, &user);
        Some(Server { url, user, pass })
    }).collect()
}

pub fn entry(url: &str, user: &str) -> Value {
    json!({ "url": url.trim_end_matches('/'), "user": user })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::{Request, Response, StatusCode}, Router};
    use std::sync::{Arc, Mutex};

    fn resp(href: &str, dir: bool, size: i64) -> String {
        let rt = if dir { "<d:resourcetype><d:collection/></d:resourcetype>" } else { "<d:resourcetype/>" };
        format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop>{rt}<d:getcontentlength>{size}</d:getcontentlength><d:getlastmodified>Fri, 30 Oct 2026 08:00:00 GMT</d:getlastmodified></d:prop></d:propstat></d:response>")
    }

    /// 假 NAS：/dav/ 下有 笔记.md、子文件夹 资料/报价.csv、隐藏目录 .cache/x.md、一张图；要账号密码；记下每次 GET
    #[tokio::test(flavor = "multi_thread")]
    async fn scans_a_webdav_share_like_a_local_folder() {
        let gets = Arc::new(Mutex::new(vec![]));
        let g2 = gets.clone();
        let srv = Router::new().fallback(move |req: Request<Body>| {
            let gets = g2.clone();
            async move {
                let ok = req.headers().get("authorization").and_then(|v| v.to_str().ok()) == Some("Basic dTpw");
                if !ok {
                    return Response::builder().status(StatusCode::UNAUTHORIZED).body(Body::empty()).unwrap();
                }
                let path = req.uri().path().to_string();
                if req.method().as_str() == "PROPFIND" {
                    let body = match path.as_str() {
                        "/dav" | "/dav/" => [resp("/dav/", true, 0), resp("/dav/%E7%AC%94%E8%AE%B0.md", false, 12), resp("/dav/%E8%B5%84%E6%96%99/", true, 0), resp("/dav/.cache/", true, 0), resp("/dav/a.png", false, 5)].concat(),
                        "/dav/%E8%B5%84%E6%96%99/" => [resp("/dav/%E8%B5%84%E6%96%99/", true, 0), resp("/dav/%E8%B5%84%E6%96%99/%E6%8A%A5%E4%BB%B7.csv", false, 9)].concat(),
                        "/dav/.cache/" => [resp("/dav/.cache/", true, 0), resp("/dav/.cache/x.md", false, 3)].concat(),
                        _ => String::new(),
                    };
                    return Response::builder().status(207).body(Body::from(format!("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">{body}</d:multistatus>"))).unwrap();
                }
                gets.lock().unwrap().push(path.clone());
                let text = if path.ends_with(".md") { "# 露营清单\n带帐篷" } else { "名称,价格\n沙发,3200" };
                Response::builder().status(200).body(Body::from(text)).unwrap()
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, srv).await.unwrap() });
        let url = format!("http://127.0.0.1:{port}/dav");
        assert!(check(&Server { url: url.clone(), user: "u".into(), pass: "wrong".into() }).await.unwrap_err().contains("用户名或密码不正确"));
        let dir = std::env::temp_dir().join(format!("nuttle-webdav-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = Arc::new(crate::store::open(dir).unwrap());
        crate::files::add_webdav(&app, &url, "u", "p").await.unwrap();
        assert!(crate::files::enabled(&app.db()), "加了第一个来源就打开");
        let a = app.clone();
        let r = tokio::task::spawn_blocking(move || crate::files::scan(&a)).await.unwrap();
        assert_eq!((r["files"].as_u64(), r["new"].as_u64()), (Some(3), Some(3)), "{r}");
        let rows = crate::store::rows(&app.db(), "SELECT json_extract(data,'$.title') t, json_extract(data,'$.rel') rel, json_extract(data,'$.text_state') st, json_extract(data,'$.content') c FROM entities WHERE platform='files' ORDER BY t", []).unwrap();
        let got: Vec<(String, String, String)> = rows.iter().map(|r| (r["t"].as_str().unwrap().into(), r["rel"].as_str().unwrap().into(), r["st"].as_str().unwrap().into())).collect();
        assert_eq!(got, [("a.png".into(), "a.png".into(), "unsupported".into()), ("报价.csv".into(), "资料/报价.csv".into(), "ok".into()), ("笔记.md".into(), "笔记.md".into(), "ok".into())], "隐藏目录不进、图片只记名字");
        assert!(rows[1]["c"].as_str().unwrap().contains("3200"));
        assert_eq!(gets.lock().unwrap().len(), 2, "图片不下载");
        let a = app.clone();
        let r = tokio::task::spawn_blocking(move || crate::files::scan(&a)).await.unwrap();
        assert_eq!(r["new"], 0, "没变的不再读");
        assert_eq!(gets.lock().unwrap().len(), 2, "也不再下载");
        crate::files::remove_webdav(&app.db(), &url).unwrap();
        assert!(password(&url, "u").is_empty(), "删服务器连密码一起删");
    }
}
