//! 系统代理采集（插件系统 P1）：本机 MITM 代理，让微信电脑版等桌面应用里的数据也能进来。
//! 只解密「采集范围里开启的平台」的 TLS，其余 CONNECT 原样透传；看到的 JSON 响应按与 Chrome 插件
//! 同一套规则过滤后，进同一条入库管道（来源记为 proxy）。代理只观察本机已有的流量，不发任何请求。

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use http_body_util::BodyExt;
use hudsucker::certificate_authority::RcgenAuthority;
use hudsucker::hyper::{header, Request, Response, StatusCode};
use hudsucker::rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose, SerialNumber};
use hudsucker::rustls::crypto::aws_lc_rs;
use hudsucker::tokio_tungstenite::tungstenite::Message;
use hudsucker::{decode_response, Body, HttpContext, HttpHandler, Proxy, RequestOrResponse, WebSocketContext, WebSocketHandler};
use serde_json::{json, Value};

use crate::plugins;
use crate::store::{self, now, Shared};

pub const PROXY_PORT: u16 = 8789;
/// 与 Chrome 插件同一上限：超过就不存（大文件多半不是业务 JSON）
const MAX_BODY: usize = 2 * 1024 * 1024;
const CA_NAME: &str = "Nuttle Local Capture CA";

fn ca_paths(data: &Path) -> (PathBuf, PathBuf, PathBuf) {
    (data.join("proxy-ca.crt"), data.join("proxy-ca.key"), data.join("proxy-ca.serial"))
}

/// 本机根证书：第一次需要时生成，之后复用。私钥只在数据目录里
fn load_or_create_ca(data: &Path) -> Result<Issuer<'static, KeyPair>, String> {
    let (crt, key, serial) = ca_paths(data);
    if !(crt.exists() && key.exists()) {
        let pair = KeyPair::generate().map_err(|e| e.to_string())?;
        let mut p = CertificateParams::new(Vec::<String>::new()).map_err(|e| e.to_string())?;
        p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
        p.distinguished_name.push(DnType::CommonName, CA_NAME);
        p.distinguished_name.push(DnType::OrganizationName, "Nuttle (this computer only)");
        let year = chrono::Datelike::year(&chrono::Local::now());
        p.not_before = hudsucker::rcgen::date_time_ymd(year - 1, 1, 1);
        p.not_after = hudsucker::rcgen::date_time_ymd(year + 10, 1, 1);
        // 序列号用来在系统证书库里认出它（安装检查 / 卸载）
        let sn: Vec<u8> = format!("{:032x}", now() as u128 * 1_000_003 + std::process::id() as u128)
            .as_bytes()
            .chunks(2)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap_or("00"), 16).unwrap_or(0))
            .collect();
        p.serial_number = Some(SerialNumber::from_slice(&sn));
        let cert = p.self_signed(&pair).map_err(|e| e.to_string())?;
        std::fs::write(&crt, cert.pem()).map_err(|e| format!("无法写入 {}: {e}", crt.display()))?;
        std::fs::write(&key, pair.serialize_pem()).map_err(|e| format!("无法写入 {}: {e}", key.display()))?;
        std::fs::write(&serial, sn.iter().map(|b| format!("{b:02x}")).collect::<String>()).map_err(|e| e.to_string())?;
    }
    let pem = std::fs::read_to_string(&crt).map_err(|e| e.to_string())?;
    let pair = KeyPair::from_pem(&std::fs::read_to_string(&key).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Issuer::from_ca_cert_pem(&pem, pair).map_err(|e| e.to_string())
}

#[derive(Clone)]
struct Capture {
    app: Shared,
    url: String,
    method: String,
    headers: Value,
    wecom_body: Option<Value>,
    /// 这个页面请求要注入的插件页面脚本，响应阶段取走
    inject: Vec<plugins::Injection>,
}

/// 请求的完整地址，形状与 Chrome 插件上报的一致：解密后的 HTTPS 请求可能只有路径（从 Host 头补全），
/// 也可能带着默认端口（https://x.com:443/a）——去掉默认端口，否则 host 变成 x.com:443，平台和接口都对不上
fn full_url(req: &Request<Body>) -> String {
    let uri = req.uri();
    let scheme = uri.scheme_str().unwrap_or("https");
    let auth = uri
        .authority()
        .map(|a| a.as_str().to_string())
        .or_else(|| req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).map(str::to_string))
        .unwrap_or_default();
    let auth = match (scheme, auth.rsplit_once(':')) {
        ("https", Some((h, "443"))) | ("http", Some((h, "80"))) => h.to_string(),
        _ => auth,
    };
    format!("{scheme}://{auth}{}", uri.path_and_query().map(|p| p.as_str()).unwrap_or("/"))
}

/// Header 快照：名字 → 字符串数组（与 res-downloader 的 HeaderMap 同形）
fn headers_json(h: &header::HeaderMap) -> Value {
    let mut m = serde_json::Map::new();
    for (k, v) in h {
        let e = m.entry(k.as_str().to_string()).or_insert_with(|| json!([]));
        if let (Some(a), Ok(v)) = (e.as_array_mut(), v.to_str()) {
            a.push(json!(v));
        }
    }
    Value::Object(m)
}

/// 调一个插件（QuickJS 是同步的，放到阻塞线程），上报的资源直接入库；出错只记日志、本次作废
async fn run_plugin(app: &Shared, p: std::sync::Arc<plugins::Plugin>, obs: Value) -> Option<Value> {
    let a = app.clone();
    let out = tokio::task::spawn_blocking(move || {
        let r = plugins::observe(&p, &obs);
        match r {
            Ok((ret, res)) => {
                if !res.is_empty() {
                    if let Err(e) = plugins::save_resources(&a.db(), &p, &res) {
                        crate::elog!("[nuttle] 插件 {} 的资源入库失败：{e}", p.id);
                    }
                }
                // 插件交回的合成记录：与插件读到的原始正文走同一条入库路（暂停、接口关闭、去重都照旧）
                for (url, body) in plugins::emitted_records(&p, obs["request"]["host"].as_str().unwrap_or(""), &ret) {
                    plugin_raw(&a, &url, &p.id, body.as_bytes());
                }
                Some(ret)
            }
            Err(e) => {
                crate::elog!("[nuttle] 插件 {} 调用失败：{e}", p.id);
                None
            }
        }
    })
    .await;
    out.ok().flatten()
}

/// 插件读到的 JSON 正文也存一份进 raw：插件只取了几个字段，原始数据留着给「原始接口」、映射卡和 Agent 用。
/// 只存能解析的 JSON 对象 / 数组；暂停、接口被关时不存；来源记为 plugin:<插件 id>
fn plugin_raw(app: &Shared, url: &str, plugin: &str, body: &[u8]) {
    if body.len() > MAX_BODY || !matches!(serde_json::from_slice::<Value>(body), Ok(Value::Object(_) | Value::Array(_))) {
        return;
    }
    let Ok(text) = std::str::from_utf8(body) else { return };
    // 同一地址、同样内容只存一次（视频号的钩子挂在 get media() 上，同一条会反复发）
    {
        use std::hash::{Hash, Hasher};
        static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::VecDeque<u64>>> = std::sync::OnceLock::new();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (url, text).hash(&mut h);
        let k = h.finish();
        let mut seen = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|x| x.into_inner());
        if seen.contains(&k) {
            return;
        }
        // ponytail: 只记最近 5000 条，重启后清空；更早的重复会再存一次
        if seen.len() >= 5000 {
            seen.pop_front();
        }
        seen.push_back(k);
    }
    let rec = json!({ "url": url, "body": text, "ts": now(), "source": format!("plugin:{plugin}") });
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        let (host, path) = store::split_url(rec["url"].as_str().unwrap_or(""));
        let live = path.starts_with("/nuttle/wxlive/");
        // 库锁只在这个块里拿：下面直播间的处理（live::seen）自己要拿库锁。曾在块外拿锁、只在直播路径上放，
        // 别的插件数据一来就自己等自己，整个囤囤鼠卡死、代理不通，微信里网页全打不开
        {
            let db = a.db();
            if store::setting(&db, "paused", "0") == "1" || store::muted_keys(&db).unwrap_or_default().contains(&format!("{host}{path}")) {
                return;
            }
            // 「视频号直播」关着：直播间数据不存
            if live && !crate::live::enabled(&db) {
                return;
            }
        }
        // 抖音直播间：进直播页的 enter 响应认出这一场；原始数据照常存
        if crate::douyin_live::matches(&host, &path) {
            crate::douyin_live::observe(&a, rec["url"].as_str().unwrap_or(""), rec["body"].as_str().unwrap_or(""));
        }
        // 视频号直播间：整理评论、去会话凭证；只存正在记录的那一场（点「开始记录」才录）
        let mut rec = rec;
        if live {
            let body = crate::live::shape(rec["body"].as_str().unwrap_or(""));
            if !crate::live::seen(&a, &body) {
                return;
            }
            rec["body"] = json!(body);
        }
        a.last_ingest.store(now(), Relaxed);
        if let Err(e) = store::ingest_batch(&a.db(), &[rec]) {
            crate::elog!("[nuttle] 插件数据入库失败: {e}");
        }
    });
}

/// 页面内嵌数据最多读这么大的 HTML（Amazon 商品页常见 1~3 MB）
const MAX_PAGE: usize = 8 * 1024 * 1024;
/// 代理顺手存的图片最大这么大（同 imgcache 的上限）
const MAX_IMG: usize = 10 * 1024 * 1024;

/// 读正文，最多 max 字节。没有 Content-Length（chunked / 解压后）时只能边读边数：
/// 超了就放弃读取，把已读部分接回剩下的流原样交还（客户端照常收到完整正文，gzip 炸弹也吃不满内存）
async fn read_capped(mut body: Body, max: usize) -> Result<Result<hudsucker::hyper::body::Bytes, Body>, String> {
    let mut buf: Vec<u8> = vec![];
    while let Some(f) = body.frame().await {
        let Ok(data) = f.map_err(|e| e.to_string())?.into_data() else { continue };
        buf.extend_from_slice(&data);
        if buf.len() > max {
            use futures_util::StreamExt;
            let head = futures_util::stream::iter([Ok::<_, hudsucker::Error>(hudsucker::hyper::body::Bytes::from(buf))]);
            return Ok(Err(Body::from_stream(head.chain(body.into_data_stream()))));
        }
    }
    Ok(Ok(buf.into()))
}

/// 页面内嵌数据：服务端渲染的页面（Amazon 前台是典型）数据不走接口，而是写在 <script> 里。
/// 规则与浏览器插件 content.js 的 extractEmbeddedJson 一致——同样三种写法、同样大小范围、同样键名，
/// 两条通道产出的地址相同，映射卡不用分通道写。返回 (键名, JSON 正文)。
/// ponytail: 大小按字节算（插件按 UTF-16 码元），只在 100 B / 2 MB 边界上可能差一点
pub fn embedded_json(html: &str) -> Vec<(String, String)> {
    const MIN: usize = 100;
    const MAX: usize = 2 * 1024 * 1024;
    // 只改 ASCII 大小写，字节偏移与原文一致
    let lower = html.to_ascii_lowercase();
    let (mut out, mut at) = (vec![], 0);
    while let Some(i) = lower[at..].find("<script") {
        let start = at + i;
        if !matches!(lower.as_bytes().get(start + 7), Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')) {
            at = start + 7;
            continue;
        }
        let Some(gt) = lower[start..].find('>') else { break };
        let body_at = start + gt + 1;
        let Some(end) = lower[body_at..].find("</script") else { break };
        at = body_at + end + 8;
        let text = html[body_at..body_at + end].trim();
        if text.len() < MIN || text.len() > MAX {
            continue;
        }
        let attrs = tag_attrs(&html[start + 7..start + gt]);
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
        let ty = get("type").to_ascii_lowercase();
        let (key, body) = match ty.as_str() {
            "application/json" | "application/ld+json" => {
                let fallback = if ty == "application/ld+json" { "ld+json" } else { "json" };
                (if get("id").is_empty() { fallback.to_string() } else { get("id").to_string() }, text)
            }
            // Amazon：<script type="a-state" data-a-state='{"key":"xxx"}'>{...}</script>
            "a-state" => {
                let k = serde_json::from_str::<Value>(get("data-a-state")).ok().and_then(|v| v["key"].as_str().map(str::to_string));
                (format!("a-state:{}", k.filter(|k| !k.is_empty()).unwrap_or_else(|| "unknown".into())), text)
            }
            // window.__INITIAL_STATE__ = {...}; / window.__NEXT_DATA__ = {...}; 这类全局状态
            "" | "text/javascript" | "module" => match global_state(text) {
                Some((k, b)) => (k.to_string(), b),
                None => continue,
            },
            _ => continue,
        };
        if !(body.starts_with('{') || body.starts_with('[')) {
            continue;
        }
        let ok = |b: &str| serde_json::from_str::<serde::de::IgnoredAny>(b).is_ok();
        let body = if ok(body) {
            body.to_string()
        } else {
            // 全局状态是 JS 对象字面量，常带 undefined、new Map（如小红书的 __INITIAL_STATE__），转成 JSON 再试
            match js_to_json(body) {
                Some(b) if ok(&b) => b,
                _ => continue,
            }
        };
        out.push((key, body));
    }
    out
}

/// 全局状态是 JS 对象字面量，不是 JSON：字符串之外独立成词的 `undefined` 换成 `null`，
/// `new Map([...])` / `new Set([...])` 去掉外壳只留里面的数组（小红书的 `__INITIAL_STATE__` 两种都有）。
/// JSON 本身不会在字符串外出现括号，所以字符串外的 `)` 一律是这层外壳的结尾。没有可换的返回 None
pub fn js_to_json(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let (mut out, mut i, mut last, mut in_str, mut hit) = (String::with_capacity(s.len()), 0, 0, false, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if (i == 0 || !ident(b[i - 1])) && (b[i..].starts_with(b"new Map(") || b[i..].starts_with(b"new Set(") || c == b')' || (b[i..].starts_with(b"undefined") && !b.get(i + 9).is_some_and(|&n| ident(n)))) {
            let (skip, with) = match c {
                b')' => (1, ""),
                b'n' => (8, ""),
                _ => (9, "null"),
            };
            out.push_str(&s[last..i]);
            out.push_str(with);
            i += skip;
            last = i;
            hit = true;
            continue;
        }
        i += 1;
    }
    hit.then(|| out + &s[last.min(s.len())..])
}

/// `[window.]__NAME__ = {...};`：NAME 为 3~40 个大写字母或下划线（与插件的正则同义）
fn global_state(text: &str) -> Option<(&str, &str)> {
    let t = text.trim();
    let t = t.strip_prefix("window.").unwrap_or(t);
    let n = t.bytes().take_while(|b| b.is_ascii_uppercase() || *b == b'_').count();
    let name = &t[..n];
    if !((7..=44).contains(&name.len()) && name.starts_with("__") && name.ends_with("__")) {
        return None;
    }
    let rest = t[n..].trim_start().strip_prefix('=')?.trim_start();
    if !rest.starts_with('{') {
        return None;
    }
    // 按花括号配对取到对象结束（字符串里的不算）：B站 视频页写的是 `window.__INITIAL_STATE__={...};(function(){...}());`，
    // 对象后面还跟着一段 JS，原来要求整段以 } 结尾就整段丢了
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, c) in rest.bytes().enumerate() {
        if in_str {
            match c {
                _ if esc => esc = false,
                b'\\' => esc = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((name, &rest[..=i]));
                }
            }
            _ => {}
        }
    }
    None
}

/// 开始标签里的属性（名字转小写，值做常见实体还原）
fn tag_attrs(tag: &str) -> Vec<(String, String)> {
    let b = tag.as_bytes();
    let (mut i, mut out) = (0, vec![]);
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let s = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if s == i {
            i += 1;
            continue;
        }
        let name = tag[s..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = "";
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let vs = i + 1;
                i = vs;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                val = &tag[vs..i];
                i += 1;
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                val = &tag[vs..i];
            }
        }
        let v = val.replace("&quot;", "\"").replace("&#34;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        out.push((name, v));
    }
    out
}

/// 页面地址去掉查询串与末尾的 /，接上 /_dom/<键名>（与插件同形）
fn dom_url(page: &str, key: &str) -> String {
    let base = page.split(['?', '#']).next().unwrap_or(page);
    format!("{}/_dom/{key}", base.strip_suffix('/').unwrap_or(base))
}

fn cut(bytes: &[u8], limit: usize) -> (String, bool) {
    let trunc = bytes.len() > limit;
    (String::from_utf8_lossy(&bytes[..bytes.len().min(limit)]).into_owned(), trunc)
}

fn synthetic(v: &Value) -> Response<Body> {
    let mut b = Response::builder().status(v["statusCode"].as_u64().and_then(|c| StatusCode::from_u16(c as u16).ok()).unwrap_or(StatusCode::OK));
    for (k, val) in v["headers"].as_object().into_iter().flatten() {
        if let Some(val) = val.as_str() {
            b = b.header(k.as_str(), val);
        }
    }
    b.body(Body::from(v["body"].as_str().unwrap_or("").to_string())).unwrap_or_else(|_| Response::new(Body::empty()))
}

impl HttpHandler for Capture {
    /// 只解密开启的平台与已启用插件声明的域名；其余 CONNECT 原样透传，代理看不到内容
    async fn should_intercept_connect(&mut self, _ctx: &HttpContext, req: &Request<Body>) -> bool {
        let host = req.uri().host().unwrap_or("").to_string();
        store::platform_of(&snap(&self.app).hosts, &host).is_some() || plugins::wants_host(&host)
    }

    async fn handle_request(&mut self, _ctx: &HttpContext, req: Request<Body>) -> RequestOrResponse {
        // hudsucker 对 CONNECT 本身也会先调这里：那不是一次真实请求，不能交给插件观察或被合成响应替换
        if req.method() == hudsucker::hyper::Method::CONNECT {
            return req.into();
        }
        // WebSocket：hudsucker 转发帧用的 tungstenite 不支持 permessage-deflate。浏览器提出压缩、服务器答应后，第一帧压缩数据就让
        // 转发报「Reserved bits are non-zero」断开，网页随即重连，如此往复（实测小红书推送 apppush-rws 一分钟二十多次）。
        // 去掉压缩提议，服务器就按不压缩回，两头都认
        let mut req = req;
        if req.headers().contains_key(header::UPGRADE) {
            req.headers_mut().remove(header::SEC_WEBSOCKET_EXTENSIONS);
        }
        self.url = full_url(&req);
        self.method = req.method().to_string();
        self.headers = headers_json(req.headers());
        let (host, path) = store::split_url(&self.url);
        self.wecom_body = None;
        if host == "channels.weixin.qq.com" {
            crate::wx_finder::check(&self.app);
        }
        if matches!(host.as_str(), "channels.weixin.qq.com" | "wxapp.tc.qq.com") {
            crate::wx_finder::seen(self.method == "POST", &path);
        }
        // 飞书文档附件要登录态才下得到：记下 Cookie（只在内存里，见 feishu_docs::remember_cookie）
        if host.ends_with("feishu.cn") && plugins::loaded().iter().any(|p| p.id == "nuttle.feishu-docs" && p.enabled) {
            crate::feishu_docs::remember_cookie(&host, &self.headers);
        }
        if crate::wecom_live::watches(&host, &path) && self.method == "POST" {
            let (parts, b) = req.into_parts();
            req = match read_capped(b, 64 * 1024).await {
                Ok(Ok(bytes)) => { self.wecom_body = Some(crate::wecom_live::request_body(&bytes)); Request::from_parts(parts, Body::from(bytes)) },
                Ok(Err(whole)) => Request::from_parts(parts, whole),
                Err(e) => return bad_gateway(&format!("读取直播请求失败：{e}")).into(),
            };
        }
        // 页面桥：注入的页面脚本发来的同源请求，代理自己处理，不发给网站
        if path.starts_with(plugins::BRIDGE_PREFIX) {
            return bridge(&self.app, req, &host, &path).await.into();
        }
        let r = plugins::Req { method: &self.method, url: &self.url, host: &host, path: &path };
        self.inject = if self.method == "GET" { plugins::page_scripts(&r) } else { vec![] };
        let hits = plugins::matches("request", &r, "");
        if hits.is_empty() {
            return req.into();
        }
        // 有插件要读请求体：读出来再原样放回去
        let (req, body) = if hits.iter().any(|(_, rb)| *rb) {
            let (parts, b) = req.into_parts();
            match read_capped(b, MAX_PAGE).await {
                Ok(Ok(bytes)) => (Request::from_parts(parts, Body::from(bytes.clone())), Some(bytes)),
                // 大上传：不读了，插件照常收到观察，只是没有正文
                Ok(Err(whole)) => (Request::from_parts(parts, whole), None),
                Err(e) => return bad_gateway(&format!("读取请求失败 {}: {e}", self.url)).into(),
            }
        } else {
            (req, None)
        };
        if let (Some(b), Some((p, _))) = (body.as_ref(), hits.iter().find(|(_, rb)| *rb)) {
            plugin_raw(&self.app, &self.url, &p.id, b);
        }
        for (p, rb) in hits {
            let snap = body.as_ref().filter(|_| rb).map(|b| cut(b, p.body_limit));
            let obs = plugins::observation(&p, "request", &r, &self.headers, snap.as_ref().map(|(t, tr)| (t.as_str(), *tr)), None);
            let can_intercept = p.can("intercept-request");
            let Some(ret) = run_plugin(&self.app, p, obs).await else { continue };
            if can_intercept && ret["syntheticResponse"].is_object() {
                return synthetic(&ret["syntheticResponse"]).into();
            }
            if ret["decision"] == "stop" {
                break;
            }
        }
        req.into()
    }

    async fn handle_response(&mut self, _ctx: &HttpContext, res: Response<Body>) -> Response<Body> {
        let ctype = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let len = res.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok());
        let (host, path) = store::split_url(&self.url);
        let r = plugins::Req { method: &self.method, url: &self.url, host: &host, path: &path };
        let hits = plugins::matches("response", &r, &ctype);
        let mut inject = std::mem::take(&mut self.inject);
        let html = !inject.is_empty() && res.status() == StatusCode::OK && ctype.starts_with("text/html");
        // 流式类型（SSE、ndjson、长轮询）要读到流结束才有完整正文，等于把客户端憋住：不当成可采集的 JSON
        let streaming = ["event-stream", "ndjson", "stream+json", "json-seq"].iter().any(|s| ctype.contains(s));
        let jsonish = !streaming && (ctype.contains("json") || ctype.starts_with("text/plain"));
        let capture = res.status().is_success() && jsonish && !len.is_some_and(|n| n > MAX_BODY) && snap(&self.app).wanted(&self.url);
        // 页面内嵌数据：开启平台的网页，抠出 <script> 里的 JSON
        let page = res.status() == StatusCode::OK
            && self.method == "GET"
            && ctype.starts_with("text/html")
            && !len.is_some_and(|n| n > MAX_PAGE)
            && snap(&self.app).wanted(&self.url);
        // 飞书文档里的图片：要登录态、多数还加密，囤囤鼠自己拉不到；浏览器显示时经过这里，留一份进图片缓存
        if res.status() == StatusCode::OK && plugins::loaded().iter().any(|p| p.id == "nuttle.feishu-docs" && p.enabled) {
            use crate::feishu_docs as fd;
            // ① cdn_url 的返回（小 JSON）：照常转给浏览器，读完后由囤囤鼠自己去下密文、解密、存（见 feishu_docs::fetch_images）
            if fd::is_cdn_url_api(&host, &path) {
                let Ok(res) = decode_response(res) else { return bad_gateway(&format!("解压响应失败 {}", self.url)) };
                let (parts, body) = res.into_parts();
                let n = content_len(&parts.headers);
                let rt = tokio::runtime::Handle::current();
                return Response::from_parts(parts, tee(body, n, MAX_IMG, move |b| {
                    rt.spawn(fd::fetch_images(fd::cdn_keys(&b)));
                }));
            }
            // ② 直接显示的图片（download/preview、v2/cover）
            if ctype.starts_with("image/") && res.headers().get(header::CONTENT_ENCODING).is_none() {
                if let Some(tok) = fd::image_token(&host, &path) {
                    let url = fd::image_url(tok);
                    let (parts, body) = res.into_parts();
                    return Response::from_parts(parts, tee(body, len, MAX_IMG, move |b| crate::imgcache::put(&url, &b)));
                }
            }
        }
        if hits.is_empty() && !capture && !html && !page {
            return res;
        }
        let status = res.status().as_u16();
        let res_headers = headers_json(res.headers());
        // 只有要读正文时才整段收进来；视频这类大流不读正文，原样流过
        if !capture && !html && !page && !hits.iter().any(|(_, rb)| *rb) {
            for (p, _) in hits {
                let obs = plugins::observation(&p, "response", &r, &self.headers, None, Some((status, &res_headers, &ctype, None)));
                if run_plugin(&self.app, p, obs).await.is_some_and(|ret| ret["decision"] == "stop") {
                    break;
                }
            }
            return res;
        }
        // hudsucker 只认 gzip/x-gzip/deflate/br/zstd/identity（区分大小写），别的编码解不了：放弃采集原样放行，不能让页面变 502
        let decodable = res.headers().get_all(header::CONTENT_ENCODING).iter().all(|v| {
            v.to_str().is_ok_and(|s| s.split(',').all(|e| matches!(e.trim(), "gzip" | "x-gzip" | "deflate" | "br" | "zstd" | "identity")))
        });
        if !decodable {
            return res;
        }
        let res = match decode_response(res) {
            Ok(r) => r,
            Err(e) => return bad_gateway(&format!("解压响应失败 {}: {e}", self.url)),
        };
        // 只为抽内嵌数据的网页（不注入、没有插件要读正文）：边转给浏览器边留一份，读完再抽。
        // 以前整页（最多 8MB）读完才交给浏览器，开启平台的每个网页首屏都要多等
        if page && !html && !capture && hits.is_empty() {
            let (parts, body) = res.into_parts();
            let n = content_len(&parts.headers);
            return Response::from_parts(parts, tee_page(body, n, self.app.clone(), self.url.clone()));
        }
        let (mut parts, body) = res.into_parts();
        let original = match read_capped(body, MAX_PAGE).await {
            Ok(Ok(b)) => b,
            // 超出能采 / 能注入的上限：原样放行，命中的插件照常收到不带正文的观察
            Ok(Err(whole)) => {
                for (p, _) in hits {
                    let obs = plugins::observation(&p, "response", &r, &self.headers, None, Some((status, &res_headers, &ctype, None)));
                    if run_plugin(&self.app, p, obs).await.is_some_and(|ret| ret["decision"] == "stop") {
                        break;
                    }
                }
                return Response::from_parts(parts, whole);
            }
            Err(e) => return bad_gateway(&format!("读取响应失败 {}: {e}", self.url)),
        };
        if !capture {
            if let Some((p, _)) = hits.iter().find(|(_, rb)| *rb) {
                plugin_raw(&self.app, &self.url, &p.id, &original);
            }
        }
        let mut out = original.clone();
        for (p, rb) in hits {
            let snap = rb.then(|| cut(&out, p.body_limit));
            let obs = plugins::observation(&p, "response", &r, &self.headers, None, Some((status, &res_headers, &ctype, snap.as_ref().map(|(t, tr)| (t.as_str(), *tr)))));
            let can_modify = p.can("modify-response");
            let pid = p.id.clone();
            let truncated = snap.as_ref().is_some_and(|(_, tr)| *tr);
            let Some(ret) = run_plugin(&self.app, p, obs).await else { continue };
            // 改写响应：要有 modify-response，且正文没被截断
            if can_modify && !truncated && ret["patch"].is_object() {
                let patch = &ret["patch"];
                if let Some(code) = patch["statusCode"].as_u64().and_then(|c| StatusCode::from_u16(c as u16).ok()) {
                    parts.status = code;
                }
                for (k, v) in patch["headers"].as_object().into_iter().flatten() {
                    if let (Ok(k), Some(Ok(v))) = (header::HeaderName::from_bytes(k.as_bytes()), v.as_str().map(header::HeaderValue::from_str)) {
                        parts.headers.insert(k, v);
                    }
                }
                if let Some(b) = patch["body"].as_str() {
                    out = hudsucker::hyper::body::Bytes::from(b.to_string());
                    parts.headers.remove(header::CONTENT_LENGTH);
                    crate::elog!("[nuttle] 插件 {} 改写了 {}", pid, self.url);
                }
            }
            if ret["decision"] == "stop" {
                break;
            }
        }
        if html {
            let csp: Vec<String> = parts.headers.get_all(header::CONTENT_SECURITY_POLICY).iter().filter_map(|v| v.to_str().ok()).map(str::to_string).collect();
            plugins::open_bridges(&mut inject, &self.url, &host);
            if let Some(t) = std::str::from_utf8(&out).ok().and_then(|t| plugins::inject_html(t, &csp, &inject)) {
                out = hudsucker::hyper::body::Bytes::from(t);
                for h in [header::CONTENT_LENGTH, header::ETAG, header::HeaderName::from_static("content-md5")] {
                    parts.headers.remove(h);
                }
            }
        }
        if capture && original.len() <= MAX_BODY {
            if let Ok(text) = std::str::from_utf8(&original) {
                let rec = json!({ "url": self.url, "body": text, "ts": now(), "source": "proxy" });
                let app = self.app.clone();
                let context = crate::wecom_live::watches(&host,&path).then(|| crate::wecom_live::Context { url:self.url.clone(),headers:self.headers.clone(),body:self.wecom_body.clone().unwrap_or_else(||{let u=reqwest::Url::parse(&self.url).ok();json!(u.map(|u|u.query_pairs().map(|(k,v)|(k.into_owned(),json!(v.into_owned()))).collect::<serde_json::Map<String,Value>>()).unwrap_or_default())}),at:now(),method:self.method.clone() });
                tokio::task::spawn_blocking(move || {
                    if crate::wecom_live::observe_context(&app, rec["url"].as_str().unwrap_or(""), rec["body"].as_str().unwrap_or(""), context) {
                        return;
                    }
                    app.last_ingest.store(now(), Relaxed);
                    if let Err(e) = store::ingest_batch(&app.db(), &[rec]) {
                        crate::elog!("[nuttle] 代理采集入库失败: {e}");
                    }
                });
            }
        }
        if page && original.len() <= MAX_PAGE {
            if let Ok(text) = std::str::from_utf8(&original) {
                ingest_page(self.app.clone(), self.url.clone(), text.to_string());
            }
        }
        // 解压后的完整内容（或插件改写后的）交还客户端（decode_response 已去掉 Content-Encoding）
        Response::from_parts(parts, Body::from(out))
    }
}

/// WebSocket 帧原样转发；抖音直播的弹幕连接留一份副本给 douyin_live 解析，解析在阻塞线程里做，不耽误转发
#[derive(Clone)]
struct Ws {
    app: Shared,
}

impl WebSocketHandler for Ws {
    async fn handle_message(&mut self, ctx: &WebSocketContext, msg: Message) -> Option<Message> {
        let (uri, inbound) = match ctx {
            WebSocketContext::ServerToClient { src, .. } => (src, true),
            WebSocketContext::ClientToServer { dst, .. } => (dst, false),
        };
        if let Some(id) = crate::douyin_live::room_of(uri) {
            let data = match &msg { Message::Binary(b) if inbound => Some(b.clone()), _ => None };
            let app = self.app.clone();
            tokio::task::spawn_blocking(move || crate::douyin_live::frame(&app, &id, data.as_deref()));
        }
        Some(msg)
    }
}

fn json_res(status: u16, v: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(v.to_string()))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

/// 页面桥：`/.well-known/nuttle/page-bridge/<会话>/<令牌>/<动作>`。
/// 只接受注入页面所在站点发来的请求；message → onPageMessage，events → 插件发给页面的消息（SSE），close → 结束会话
async fn bridge(app: &Shared, req: Request<Body>, host: &str, path: &str) -> Response<Body> {
    let parts: Vec<&str> = path[plugins::BRIDGE_PREFIX.len()..].split('/').collect();
    if parts.len() != 3 {
        return json_res(404, json!({ "ok": false, "error": "page bridge not found" }));
    }
    let Some(s) = plugins::page_session(parts[0], parts[1]) else {
        return json_res(403, json!({ "ok": false, "error": "page bridge session is invalid" }));
    };
    let origin_ok = req.headers().get(header::ORIGIN).and_then(|o| o.to_str().ok()).is_none_or(|o| {
        (o.starts_with("https://") || o.starts_with("http://")) && o.split_once("://").is_some_and(|(_, h)| h.eq_ignore_ascii_case(&s.host))
    });
    if !host.eq_ignore_ascii_case(&s.host) || !origin_ok {
        return json_res(403, json!({ "ok": false, "error": "page bridge request origin is invalid" }));
    }
    let post = req.method() == hudsucker::hyper::Method::POST;
    match parts[2] {
        "message" if post => {
            if !s.allow_message() {
                return json_res(429, json!({ "ok": false, "error": "page message rate limit exceeded" }));
            }
            let body = match http_body_util::Limited::new(req.into_body(), plugins::PAGE_MSG_MAX + 1).collect().await {
                Ok(c) => c.to_bytes(),
                Err(_) => return json_res(413, json!({ "ok": false, "error": "page message is too large" })),
            };
            let Ok(message) = serde_json::from_slice::<Value>(&body) else {
                return json_res(400, json!({ "ok": false, "error": "page message must be valid JSON" }));
            };
            let a = app.clone();
            match tokio::task::spawn_blocking(move || plugins::page_message(|| a.db(), &s, message)).await {
                Ok(v) => json_res(200, v),
                Err(_) => json_res(500, json!({ "ok": false, "error": "plugin page message failed" })),
            }
        }
        "events" if !post => {
            if s.tx.receiver_count() >= 2 {
                return json_res(429, json!({ "ok": false, "error": "too many page event connections" }));
            }
            let mut rx = s.tx.subscribe();
            let (tx, out) = tokio::sync::mpsc::channel::<Result<String, hudsucker::Error>>(16);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
                tick.tick().await;
                if tx.send(Ok(": connected\n\n".into())).await.is_err() {
                    return;
                }
                loop {
                    let line = tokio::select! {
                        m = rx.recv() => match m {
                            Ok(m) => format!("event: message\ndata: {m}\n\n"),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        },
                        _ = tick.tick() => {
                            if !plugins::page_alive(&s.id) {
                                break;
                            }
                            ": keepalive\n\n".into()
                        }
                        _ = tx.closed() => break,
                    };
                    s.touch();
                    if tx.send(Ok(line)).await.is_err() {
                        break;
                    }
                }
            });
            Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(out)))
                .unwrap_or_else(|_| Response::new(Body::empty()))
        }
        "close" if post => {
            plugins::close_session(&s.id);
            json_res(200, json!({ "ok": true }))
        }
        "message" | "events" | "close" => json_res(405, json!({ "ok": false })),
        // 页面命令与页面分段抓取属于下载（P3）
        a if a.starts_with("command-") || a.starts_with("capture-") => json_res(403, json!({ "ok": false, "error": "not available yet" })),
        _ => json_res(404, json!({ "ok": false })),
    }
}

/// 页面内嵌数据入库：先在锁外解析整页 HTML（几 MB 的页面要一会儿），再拿数据库锁——否则解析期间所有请求都在排队
fn ingest_page(app: Shared, url: String, text: String) {
    tokio::task::spawn_blocking(move || {
        let blocks = embedded_json(&text);
        if blocks.is_empty() {
            return;
        }
        let db = app.db();
        // 每块按自己的地址判一次（暂停、接口被关），与插件的 wanted 一致
        let recs: Vec<Value> = blocks
            .into_iter()
            .map(|(k, body)| json!({ "url": dom_url(&url, &k), "body": body, "ts": now(), "source": "dom" }))
            .filter(|r| store::capture_wanted(&db, r["url"].as_str().unwrap_or("")))
            .collect();
        if recs.is_empty() {
            return;
        }
        app.last_ingest.store(now(), Relaxed);
        if let Err(e) = store::ingest_batch(&db, &recs) {
            crate::elog!("[nuttle] 页面内嵌数据入库失败 {url}: {e}");
        }
    });
}

/// 把网页正文原样流给浏览器，同时攒一份副本；读完后抽内嵌数据。超过 MAX_PAGE 就不攒了（与整段读取的上限一致）。
/// 浏览器中途断开、没读完的页面不抽。以前自己接流尾，带 Content-Length 的页面（没压缩的）流尾不跑、一页都没抽过
fn tee_page(body: Body, len: Option<usize>, app: Shared, url: String) -> Body {
    tee(body, len, MAX_PAGE, move |b| {
        if let Ok(text) = String::from_utf8(b) {
            ingest_page(app, url, text);
        }
    })
}

fn content_len(h: &hudsucker::hyper::HeaderMap) -> Option<usize> {
    h.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok())
}

/// 正文原样转给浏览器，读完后把整段交给 done（超过 max 就不交）；done 放到阻塞线程跑（解密、写盘），不占代理的异步线程。
/// 带 Content-Length 的响应，hyper 发够字节就不再读流，接在流尾的 tail 根本不跑（实测：直链图片一张没存下）——
/// 有长度就按长度判断读完；没长度（分块传输）才靠流尾。len 要取解压之后的响应头（解压后 hudsucker 会去掉长度）
fn tee<F: FnOnce(Vec<u8>) + Send + 'static>(body: Body, len: Option<usize>, max: usize, done: F) -> Body {
    use futures_util::StreamExt;
    use std::sync::{Arc, Mutex};
    fn finish<F: FnOnce(Vec<u8>) + Send + 'static>(st: &Mutex<Option<(Vec<u8>, F)>>) {
        if let Some((b, f)) = st.lock().unwrap_or_else(|p| p.into_inner()).take() {
            tokio::task::spawn_blocking(move || f(b));
        }
    }
    let st = Arc::new(Mutex::new(Some((Vec::new(), done))));
    let copy = st.clone();
    let data = body.into_data_stream().map(move |chunk| {
        if let Ok(c) = &chunk {
            let mut g = copy.lock().unwrap_or_else(|p| p.into_inner());
            let full = match g.as_mut() {
                Some((b, _)) if b.len() + c.len() <= max => {
                    b.extend_from_slice(c);
                    len == Some(b.len())
                }
                _ => {
                    *g = None;
                    false
                }
            };
            drop(g);
            if full {
                finish(&copy);
            }
        }
        chunk
    });
    let tail = futures_util::stream::once(async move {
        if len.is_none() {
            finish(&st);
        }
    })
    .filter_map(|()| async { None });
    Body::from_stream(data.chain(tail))
}

/// 「要不要采」用到的设置快照：暂停、开启的平台、关掉的接口。代理每条连接、每个响应都要判断，又跑在 tokio 线程上——
/// 直接拿库锁的话，库被长任务占着（全量重跑、写大批数据）时全机经代理的网页一起卡住。
/// 2 秒刷新一次；刷新时拿不到锁就沿用旧快照
#[derive(Clone, Default)]
struct Snap {
    paused: bool,
    hosts: Vec<String>,
    muted: Vec<String>,
}

impl Snap {
    fn wanted(&self, url: &str) -> bool {
        let (host, path) = store::split_url(url);
        !self.paused && store::platform_of(&self.hosts, &host).is_some() && !self.muted.contains(&format!("{host}{path}"))
    }
}

/// 开启平台或插件后调用：网站开着时才开启采集，浏览器会一直复用开启前建好的透传连接（刷新也不换），
/// 永远采不到。把那些现在该解密的域名的透传连接关掉，浏览器自动重连，新连接就走解密。返回关掉的条数
pub fn reopen_tunnels(db: &rusqlite::Connection) -> usize {
    let hosts = store::enabled_hosts(db).unwrap_or_default();
    let n = hudsucker::tunnels::close_where(|h| store::platform_of(&hosts, h).is_some() || plugins::wants_host(h));
    if n > 0 {
        crate::slog!("[nuttle] 关掉 {n} 条开启前建的透传连接，浏览器重连后开始采集");
    }
    n
}

// R1 例外：代理热路径（异步线程上每个请求都调）。结果缓存 2 秒，只用 try_db 不等锁、拿不到沿用旧值。
// 启动后第一次也不等：原来第一次要等锁，启动时别的任务拿着库锁读钥匙串、弹授权框等人点，第一个请求卡死一个工作线程、
// 后面的请求全排在 CACHE 上——代理整个不回应，网络兜底一分钟后还原系统代理，期间打开的浏览器直连网站、之后一直不经代理。
// 还没拿到过就按空设置：不采集、照常转发；插件网站照样解密（wants_host 只看内存）
static BLIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn snap(app: &Shared) -> Snap {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Snap)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let fresh = c.as_ref().is_some_and(|(at, _)| at.elapsed() < std::time::Duration::from_secs(2));
    if !fresh {
        if let Some(db) = app.try_db() {
            let s = Snap {
                paused: store::setting(&db, "paused", "0") == "1",
                hosts: store::enabled_hosts(&db).unwrap_or_default(),
                muted: store::muted_keys(&db).unwrap_or_default(),
            };
            // 按空设置放行期间建的透传连接（平台包网站当时没解密）关掉重连，不然浏览器一直复用、永远采不到
            if c.is_none() && BLIND.load(Relaxed) {
                hudsucker::tunnels::close_where(|h| store::platform_of(&s.hosts, h).is_some());
            }
            *c = Some((std::time::Instant::now(), s));
        } else if c.is_none() {
            BLIND.store(true, Relaxed);
        }
    }
    c.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
}

fn bad_gateway(msg: &str) -> Response<Body> {
    crate::elog!("[nuttle] {msg}");
    Response::builder().status(StatusCode::BAD_GATEWAY).body(Body::from(msg.to_string())).unwrap_or_else(|_| Response::new(Body::empty()))
}

fn set_status(app: &Shared, patch: Value) {
    let mut s = app.proxy.lock().unwrap_or_else(|p| p.into_inner());
    if let (Some(o), Value::Object(p)) = (s.as_object_mut(), patch) {
        o.extend(p);
    } else {
        *s = json!({});
    }
}

/// 启动代理（应用启动时调一次）。端口被占或证书出错只记状态，不影响 8787 服务与 Chrome 插件通道
pub async fn serve(app: Shared) {
    set_status(&app, json!({ "port": PROXY_PORT, "running": false, "error": null }));
    let issuer = match load_or_create_ca(&app.data) {
        Ok(i) => i,
        Err(e) => return set_status(&app, json!({ "error": format!("证书生成失败：{e}") })),
    };
    refresh_cert_status(&app);
    refresh_system_status(&app);
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, PROXY_PORT));
    // 先试着占一下端口：hudsucker 绑定失败要等 start() 才报，先探一次好给出明确原因
    if let Err(e) = std::net::TcpListener::bind(addr) {
        return set_status(&app, json!({ "error": format!("端口 {PROXY_PORT} 被占用：{e}") }));
    }
    let ca = RcgenAuthority::new(issuer, 1_000, aws_lc_rs::default_provider());
    let proxy = match Proxy::builder()
        .with_addr(addr)
        .with_ca(ca)
        .with_rustls_connector(aws_lc_rs::default_provider())
        .with_http_handler(Capture { app: app.clone(), url: String::new(), method: String::new(), headers: json!({}), wecom_body: None, inject: vec![] })
        .with_websocket_handler(Ws { app: app.clone() })
        .build()
    {
        Ok(p) => p,
        Err(e) => return set_status(&app, json!({ "error": format!("代理启动失败：{e}") })),
    };
    set_status(&app, json!({ "running": true }));
    // 采集总开关开着、上次也开着系统代理、证书在：启动时自动接上。退出时照旧还原
    // 只看一处意愿：proxy_system_want（设置页的系统代理开关、采集总开关都会写它）；老版本只写过 proxy_wanted 的沿用它。
    // 以前这里只看 proxy_wanted、lib.rs 另看 proxy_system_want，用户手动关掉的系统代理下次启动又被打开，暂停采集时也会被打开
    // 读设置、改注册表（起 reg.exe）都是阻塞活，放阻塞线程
    // 先开始监听、端口连得上了再接系统代理：原来先接后听，中间浏览器的请求被拒，会改走直连并一直复用那条直连
    let run = tokio::spawn(proxy.start());
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        let want = {
            let db = a.db();
            let sys = store::setting(&db, "proxy_system_want", "");
            let wanted = if sys.is_empty() { store::setting(&db, "proxy_wanted", "0") == "1" } else { sys == "1" };
            wanted && store::setting(&db, "paused", "0") != "1"
        };
        let cert = a.proxy.lock().unwrap_or_else(|p| p.into_inner())["cert_installed"] == true;
        if want && cert {
            if let Err(e) = set_system(&a, true) {
                crate::elog!("[nuttle] 启动时开启系统代理失败：{e}");
            }
        }
    })
    .await
    .ok();
    // 没配停止信号，start() 一返回就是代理没了：panic（JoinError）和正常返回原来都不还原，整机断网
    let why = match run.await {
        Ok(Err(e)) => e.to_string(),
        Ok(Ok(())) => "监听已停止".to_string(),
        Err(e) => format!("内部错误：{e}"),
    };
    {
        let e = why;
        set_status(&app, json!({ "running": false, "error": format!("代理异常退出：{e}") }));
        // 系统代理是在 start() 之前开的：代理起不来 / 中途退出时还指着 8789，整机断网。立刻还原
        let a = app.clone();
        tokio::task::spawn_blocking(move || {
            restore_if_ours(&a.db());
            refresh_system_status(&a);
        })
        .await
        .ok();
    }
}

// ---------------------------------------------------------------------------
// 证书与系统代理：只在用户点击时动系统设置；状态缓存在 app.proxy，轮询不再起进程
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn run(cmd: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(cmd).args(args).creation_flags(0x0800_0000).output() // CREATE_NO_WINDOW
}

fn serial(app: &Shared) -> String {
    std::fs::read_to_string(ca_paths(&app.data).2).unwrap_or_default().trim().to_string()
}

#[cfg(windows)]
pub fn refresh_cert_status(app: &Shared) {
    let sn = serial(app);
    let installed = !sn.is_empty() && run("certutil", &["-user", "-store", "Root", &sn]).is_ok_and(|o| o.status.success());
    set_status(app, json!({ "cert_installed": installed, "cert_path": ca_paths(&app.data).0.to_string_lossy() }));
}

/// 装进 / 移出「当前用户」受信任根证书库。Windows 会弹窗让用户确认，取消就如实返回
#[cfg(windows)]
pub fn set_cert(app: &Shared, install: bool) -> Result<(), String> {
    let (crt, _, _) = ca_paths(&app.data);
    let sn = serial(app);
    let out = if install {
        run("certutil", &["-user", "-addstore", "Root", &crt.to_string_lossy()])
    } else {
        run("certutil", &["-user", "-delstore", "Root", &sn])
    }
    .map_err(|e| format!("调用 certutil 失败：{e}"))?;
    refresh_cert_status(app);
    if out.status.success() {
        Ok(())
    } else {
        Err(if install { "证书未安装（可能在系统弹窗中选择了「否」）".into() } else { "证书未能移除".into() })
    }
}

const INET: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

#[cfg(windows)]
fn reg_get(name: &str) -> Option<String> {
    let out = run("reg", &["query", INET, "/v", name]).ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().find(|l| l.trim_start().starts_with(name))?;
    // 形如「    ProxyServer    REG_SZ    127.0.0.1:8789」
    let mut parts = line.split_whitespace().skip(2);
    Some(parts.next().map(|first| std::iter::once(first).chain(parts).collect::<Vec<_>>().join(" ")).unwrap_or_default())
}

#[cfg(windows)]
fn reg_set(name: &str, kind: &str, value: &str) -> Result<(), String> {
    let out = run("reg", &["add", INET, "/v", name, "/t", kind, "/d", value, "/f"]).map_err(|e| e.to_string())?;
    out.status.success().then_some(()).ok_or_else(|| format!("写注册表 {name} 失败"))
}

/// 通知 WinINet 设置变了，浏览器和桌面应用立即用上新代理
#[cfg(windows)]
fn notify_settings_changed() {
    use windows_sys::Win32::Networking::WinInet::{InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED};
    // SAFETY: 两个选项都不带缓冲区（空指针 + 长度 0），句柄为空表示全局设置，WinINet 文档规定的用法
    unsafe {
        InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null(), 0);
        InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_REFRESH, std::ptr::null(), 0);
    }
}

fn ours() -> String {
    format!("127.0.0.1:{PROXY_PORT}")
}

/// 系统代理现在是不是本机（网络兜底每 20 秒读一次，用注册表 API、不起 reg.exe）
#[cfg(windows)]
fn system_is_ours() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = w(INET.trim_start_matches(r"HKCU\"));
    let (mut en, mut n) = (0u32, 4u32);
    // SAFETY: 缓冲区与长度都是本地变量，长度按字节给；值类型不符或不存在时返回非 0
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), w("ProxyEnable").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut en as *mut u32).cast(), &mut n) } == 0;
    if !ok || en != 1 {
        return false;
    }
    let mut buf = [0u16; 512];
    let mut n = (buf.len() * 2) as u32;
    // SAFETY: 同上；RRF_RT_REG_SZ 保证结果以 0 结尾，n 返回含结尾 0 的字节数
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), w("ProxyServer").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) } == 0;
    ok && String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]) == ours()
}

#[cfg(windows)]
pub fn refresh_system_status(app: &Shared) {
    set_status(app, json!({ "system_on": system_is_ours() }));
}

/// 采集总开关：关 = 暂停采集并还原系统代理；开 = 恢复采集，证书已装时接上系统代理。
/// 记住「要不要系统代理」，下次启动自动接上
pub fn set_capture(app: &Shared, on: bool) -> Result<(), String> {
    crate::netguard::reset(app);
    {
        let db = app.db();
        store::set_setting(&db, "paused", if on { "0" } else { "1" }).map_err(|e| e.to_string())?;
        store::set_setting(&db, "proxy_wanted", if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
        store::set_setting(&db, "proxy_system_want", if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    }
    let (cert, system_on) = {
        let s = app.proxy.lock().unwrap_or_else(|p| p.into_inner());
        (s["cert_installed"] == true, s["system_on"] == true)
    };
    if on && cert && !system_on {
        set_system(app, true)?;
    } else if !on && system_on {
        set_system(app, false)?;
    }
    Ok(())
}

/// 开：记下原值再改成本机代理；关：还原开启前的原值（没有记录就直接关掉代理）。
/// 库锁最多等 2 秒（还原系统代理用，见 set_system）
#[cfg(any(windows, target_os = "macos"))]
fn db_soon(app: &Shared) -> Option<store::Db<'_>> {
    for _ in 0..20 {
        if let Some(db) = app.try_db() {
            return Some(db);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    None
}

/// 注册表要起好几次 reg.exe（零点几秒）：不在全局库锁里做（原来点采集开关时采集写入与别的按钮都排在后面），
/// 只在读写设置时短暂拿锁；几次切换之间靠 SYS 排队
#[cfg(windows)]
pub fn set_system(app: &Shared, on: bool) -> Result<(), String> {
    static SYS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = SYS.lock().unwrap_or_else(|p| p.into_inner());
    // 关（还原）不死等库锁：网络兜底正是在囤囤鼠卡住时还原，库锁可能被占死（实测：兜底写了「已还原」却卡在这里，
    // 微信、浏览器一直断网）。等不到就按「原值丢了」还原——只关掉指着本机的代理
    let prev = match if on { Some(app.db()) } else { db_soon(app) } {
        Some(db) => store::setting(&db, "proxy_prev", ""),
        None => String::new(),
    };
    if on {
        // 系统代理现在不是本机（被 Clash 之类改走过、或兜底还原过）：记着的原值已过时，重新读当前值当上游。
        // 守护进程带的是旧原值，结束它，下面 arm_guard 按新原值重起
        let stale = !prev.is_empty() && !system_is_ours();
        if stale {
            disarm_guard();
        }
        let prev = if prev.is_empty() || stale {
            let p = json!({
                "enable": reg_get("ProxyEnable").unwrap_or_else(|| "0x0".into()),
                "server": reg_get("ProxyServer"),
                "override": reg_get("ProxyOverride"),
            })
            .to_string();
            store::set_setting(&app.db(), "proxy_prev", &p).map_err(|e| e.to_string())?;
            p
        } else {
            prev
        };
        reg_set("ProxyServer", "REG_SZ", &ours())?;
        reg_set("ProxyOverride", "REG_SZ", "<local>;localhost;127.*;10.*;192.168.*")?;
        reg_set("ProxyEnable", "REG_DWORD", "1")?;
        arm_guard(&prev);
    } else {
        restore_regs(&prev)?;
        if let Some(db) = db_soon(app) {
            store::set_setting(&db, "proxy_prev", "").map_err(|e| e.to_string())?;
        }
    }
    notify_settings_changed();
    refresh_system_status(app);
    Ok(())
}

// ── 非正常退出的兜底（用户直接退出 / 任务管理器结束 / 崩溃后整台电脑上不了网） ──
// 正常退出由 RunEvent::Exit 还原；进程被直接结束时那段代码跑不到，系统代理就一直指着已经不在的 8789。两层兜底：
// 1) 守护进程：powershell 阻塞等本进程结束（系统等待，不轮询），再起本 exe 带 --proxy-guard，系统代理还指着本机就还原；
// 2) RunOnce：连守护进程一起没了（关机、断电），下次登录 Windows 执行一次同样的还原。正常还原时两者都撤掉。
const RUN_ONCE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce";
const RUN_ONCE_NAME: &str = "NuttleProxyRestore";
static GUARD: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn guard_args(prev: &str) -> Vec<String> {
    let p: Value = serde_json::from_str(prev).unwrap_or(Value::Null);
    // 十六进制编码：代理例外列表里有 <local>，命令行里出现 < > 会被 cmd 当成重定向
    let s = |k: &str| p[k].as_str().filter(|v| !v.is_empty()).map(|v| v.bytes().map(|b| format!("{b:02x}")).collect()).unwrap_or("-".into());
    vec!["--proxy-guard".into(), "0".into(), s("enable"), s("server"), s("override")]
}

#[cfg(windows)]
fn arm_guard(prev: &str) {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let mut g = GUARD.lock().unwrap_or_else(|p| p.into_inner());
    if g.as_mut().is_none_or(|c| c.try_wait().ok().flatten().is_some()) {
        // （Windows 侧）：守护原是 nuttle.exe 自己，`taskkill /IM nuttle.exe /F` 会连它一起杀，整机断网到下次登录。
        // 改由 powershell 等主进程结束，再起 `nuttle --proxy-guard 0 ...` 做还原（还原逻辑仍在这一份代码里）。
        // 只用 CREATE_NO_WINDOW（隐藏控制台）：powershell 带 DETACHED_PROCESS 一启动就退出（实测）
        let tail = guard_args(prev).iter().map(|a| format!("'{a}'")).collect::<Vec<_>>().join(" ");
        let script = format!(
            "Wait-Process -Id {} -ErrorAction SilentlyContinue; & '{}' {tail}",
            std::process::id(),
            exe.display().to_string().replace('\'', "''")
        );
        match std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(0x0800_0000)
            .spawn()
        {
            Ok(c) => *g = Some(c),
            Err(e) => crate::elog!("[nuttle] 代理守护进程启动失败：{e}"),
        }
    }
    let args = guard_args(prev);
    let mut cmd = std::iter::once(format!("\"{}\"", exe.display()))
        .chain(args.iter().map(|a| format!("\"{a}\"")))
        .collect::<Vec<_>>()
        .join(" ");
    // RunOnce 的命令行超过 260 字符不会执行。原来的「不走代理列表」很长时（企业环境常见，十六进制后再翻倍）
    // 把参数写进文件，命令行只带文件路径
    if cmd.len() > 250 {
        let f = std::env::temp_dir().join("nuttle-proxy-restore.txt");
        if std::fs::write(&f, args[1..].join(" ")).is_ok() {
            cmd = format!("\"{}\" \"--proxy-guard\" \"@{}\"", exe.display(), f.display());
        }
    }
    if let Err(e) = run("reg", &["add", RUN_ONCE, "/v", RUN_ONCE_NAME, "/t", "REG_SZ", "/d", &cmd, "/f"]) {
        crate::elog!("[nuttle] 写开机还原项失败：{e}");
    }
}

/// 不再需要兜底（已正常还原 / 即将安装更新）：结束守护进程，撤掉开机还原项
#[cfg(windows)]
pub fn disarm_guard() {
    if let Some(mut c) = GUARD.lock().unwrap_or_else(|p| p.into_inner()).take() {
        c.kill().ok();
        c.wait().ok();
    }
    run("reg", &["delete", RUN_ONCE, "/v", RUN_ONCE_NAME, "/f"]).ok();
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn disarm_guard() {}

/// `nuttle --proxy-guard <pid> <enable> <server> <override>`：pid 非 0 时先等那个进程结束；
/// 然后系统代理还指着本机就还原成开启前（"-" 表示原来没有这一项）。RunOnce 调用时 pid 为 0
#[cfg(windows)]
pub fn cli_proxy_guard(args: &[String]) -> i32 {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
    // `@文件`：参数太长时 RunOnce 只带文件路径（见 arm_guard）
    let from_file: Vec<String> = match args {
        [one] if one.starts_with('@') => {
            let text = std::fs::read_to_string(&one[1..]).unwrap_or_default();
            std::fs::remove_file(&one[1..]).ok();
            text.split_whitespace().map(String::from).collect()
        }
        _ => args.to_vec(),
    };
    let [pid, enable, server, over] = from_file.as_slice() else { return 2 };
    let hex = |s: &str| -> String {
        if s == "-" {
            return s.into();
        }
        let b: Vec<u8> = (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
        String::from_utf8(b).unwrap_or_else(|_| "-".into())
    };
    let (enable, server, over) = (&hex(enable), &hex(server), &hex(over));
    let pid = pid.parse::<u32>().unwrap_or(0);
    if pid != 0 {
        // SAFETY: 只申请等待权限；拿不到句柄（进程已不在）返回 0，直接往下走
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, INFINITE);
                CloseHandle(h);
            }
        }
    }
    if reg_get("ProxyServer").as_deref() == Some(ours().as_str()) && reg_get("ProxyEnable").is_some_and(|v| v == "0x1") {
        let on = enable == "0x1" && server != "-" && *server != ours();
        if server != "-" && *server != ours() {
            reg_set("ProxyServer", "REG_SZ", server).ok();
        }
        if over != "-" {
            reg_set("ProxyOverride", "REG_SZ", over).ok();
        }
        reg_set("ProxyEnable", "REG_DWORD", if on { "1" } else { "0" }).ok();
        notify_settings_changed();
    }
    run("reg", &["delete", RUN_ONCE, "/v", RUN_ONCE_NAME, "/f"]).ok();
    0
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn cli_proxy_guard(_args: &[String]) -> i32 {
    0
}

#[cfg(windows)]
fn restore(db: &rusqlite::Connection) -> Result<(), String> {
    restore_regs(&store::setting(db, "proxy_prev", ""))?;
    store::set_setting(db, "proxy_prev", "").map_err(|e| e.to_string())
}

/// 按开启前记下的原值（proxy_prev）写回注册表
#[cfg(windows)]
fn restore_regs(prev: &str) -> Result<(), String> {
    let prev: Value = serde_json::from_str(prev).unwrap_or(Value::Null);
    // 原来开着、且有一个不是本机的代理地址，才恢复成开启（与守护进程同一判断）。
    // 以前原值没有 ProxyServer 时也会写成开启，ProxyServer 却还是 127.0.0.1:8789，退出后整机断网
    let enable = if prev["enable"].as_str() == Some("0x1") && prev["server"].as_str().is_some_and(|s| s != ours()) { "1" } else { "0" };
    if let Some(s) = prev["server"].as_str().filter(|s| *s != ours()) {
        reg_set("ProxyServer", "REG_SZ", s)?;
    }
    if let Some(o) = prev["override"].as_str() {
        reg_set("ProxyOverride", "REG_SZ", o)?;
    }
    reg_set("ProxyEnable", "REG_DWORD", enable)?;
    // 注册表写成功了再撤守护进程与 RunOnce；写失败时兜底还在，进程退出后守护进程会再还原一次
    disarm_guard();
    Ok(())
}

/// 应用退出时 / 启动发现上次没还原（崩溃）时调用：系统代理还指着本机就还原
#[cfg(windows)]
pub fn restore_if_ours(db: &rusqlite::Connection) {
    if reg_get("ProxyServer").as_deref() == Some(ours().as_str()) && reg_get("ProxyEnable").is_some_and(|v| v == "0x1") {
        match restore(db) {
            Ok(()) => notify_settings_changed(),
            Err(e) => crate::elog!("[nuttle] 还原系统代理失败（请在系统设置里手动关闭代理）：{e}"),
        }
    }
}

// ── macOS：证书进「登录」钥匙串并设为信任的根（security，系统弹窗要密码）；
//    系统代理按网络服务逐个设（networksetup，不用管理员密码）。开启前记下每个服务的原值（proxy_prev），关闭时按原值写回 ──

#[cfg(target_os = "macos")]
fn run(cmd: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    std::process::Command::new(cmd).args(args).output()
}

#[cfg(target_os = "macos")]
fn login_keychain() -> String {
    format!("{}/Library/Keychains/login.keychain-db", std::env::var("HOME").unwrap_or_default())
}

#[cfg(target_os = "macos")]
pub fn refresh_cert_status(app: &Shared) {
    let crt = ca_paths(&app.data).0;
    // verify-cert 通过 = 系统把它当作信任的根；-L 只查本机、不联网
    let installed = crt.exists() && run("security", &["verify-cert", "-c", &crt.to_string_lossy(), "-p", "basic", "-L"]).is_ok_and(|o| o.status.success());
    set_status(app, json!({ "cert_installed": installed, "cert_path": crt.to_string_lossy() }));
}

#[cfg(target_os = "macos")]
pub fn set_cert(app: &Shared, install: bool) -> Result<(), String> {
    let crt = ca_paths(&app.data).0.to_string_lossy().to_string();
    let kc = login_keychain();
    let e = |e: std::io::Error| format!("调用 security 失败：{e}");
    if install {
        run("security", &["add-trusted-cert", "-r", "trustRoot", "-k", &kc, &crt]).map_err(e)?;
    } else {
        run("security", &["remove-trusted-cert", &crt]).map_err(e)?;
        // 钥匙串里同名的证书（重新生成过的旧证书）按 SHA-1 逐个删掉
        let out = run("security", &["find-certificate", "-a", "-Z", "-c", CA_NAME, &kc]).map_err(e)?;
        for h in String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.strip_prefix("SHA-1 hash: ")) {
            run("security", &["delete-certificate", "-Z", h.trim(), &kc]).ok();
        }
    }
    refresh_cert_status(app);
    // 以系统里的实际结果为准：取消了密码弹窗时命令失败，状态没变
    if (app.proxy.lock().unwrap_or_else(|p| p.into_inner())["cert_installed"] == true) == install {
        Ok(())
    } else {
        Err(if install { "证书未安装（可能在系统弹窗中取消了）".into() } else { "证书未能移除".into() })
    }
}

/// 启用中的网络服务（Wi-Fi、有线、VPN 等；带 * 的是停用的）
#[cfg(target_os = "macos")]
fn services() -> Vec<String> {
    let Ok(out) = run("networksetup", &["-listallnetworkservices"]) else { return vec![] };
    String::from_utf8_lossy(&out.stdout).lines().skip(1).filter(|l| !l.is_empty() && !l.starts_with('*')).map(String::from).collect()
}

#[cfg(target_os = "macos")]
fn ns(args: &[&str]) -> Result<String, String> {
    let out = run("networksetup", args).map_err(|e| format!("调用 networksetup 失败：{e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    // 出错时退出码不一定非 0，错误写在输出里（「** Error: …」）
    if out.status.success() && !text.contains("Error") {
        Ok(text)
    } else {
        Err(format!("networksetup {} 失败：{}", args[0], text.trim()))
    }
}

/// -getwebproxy / -getsecurewebproxy 的输出 → { on, server, port }
#[cfg(target_os = "macos")]
fn get_proxy(kind: &str, svc: &str) -> Value {
    let out = ns(&[kind, svc]).unwrap_or_default();
    let f = |k: &str| out.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string()).unwrap_or_default();
    json!({ "on": f("Enabled:") == "Yes", "server": f("Server:"), "port": f("Port:") })
}

#[cfg(target_os = "macos")]
fn get_bypass(svc: &str) -> Vec<String> {
    let out = ns(&["-getproxybypassdomains", svc]).unwrap_or_default();
    if out.starts_with("There aren't any") {
        return vec![];
    }
    out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

#[cfg(target_os = "macos")]
fn is_ours(p: &Value) -> bool {
    p["server"] == "127.0.0.1" && p["port"] == PROXY_PORT.to_string()
}

/// 当前生效的系统代理（scutil 读的是系统合并后的结果，一次调用）
#[cfg(target_os = "macos")]
fn system_is_ours() -> bool {
    let out = run("scutil", &["--proxy"]).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let f = |k: &str| out.lines().filter_map(|l| l.split_once(" : ")).find(|(key, _)| key.trim() == k).map(|(_, v)| v.trim().to_string());
    f("HTTPSEnable").as_deref() == Some("1") && f("HTTPSProxy").as_deref() == Some("127.0.0.1") && f("HTTPSPort") == Some(PROXY_PORT.to_string())
}

#[cfg(target_os = "macos")]
pub fn refresh_system_status(app: &Shared) {
    set_status(app, json!({ "system_on": system_is_ours() }));
}

#[cfg(target_os = "macos")]
pub fn set_system(app: &Shared, on: bool) -> Result<(), String> {
    static SYS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = SYS.lock().unwrap_or_else(|p| p.into_inner());
    // 关（还原）不死等库锁：网络兜底正是在囤囤鼠卡住时还原，库锁可能被占死（实测：兜底写了「已还原」却卡在这里，
    // 微信、浏览器一直断网）。等不到就按「原值丢了」还原——只关掉指着本机的代理
    let prev = match if on { Some(app.db()) } else { db_soon(app) } {
        Some(db) => store::setting(&db, "proxy_prev", ""),
        None => String::new(),
    };
    if on {
        let prev = if prev.is_empty() {
            let p: serde_json::Map<String, Value> = services()
                .into_iter()
                .map(|s| {
                    let v = json!({ "web": get_proxy("-getwebproxy", &s), "secure": get_proxy("-getsecurewebproxy", &s), "bypass": get_bypass(&s) });
                    (s, v)
                })
                .collect();
            let p = Value::Object(p).to_string();
            store::set_setting(&app.db(), "proxy_prev", &p).map_err(|e| e.to_string())?;
            p
        } else {
            prev
        };
        let port = PROXY_PORT.to_string();
        // 先挂守护再改：原来逐服务改到一半失败就直接返回，已改的服务指着 8789、守护也没挂，退出后断网
        arm_guard(&prev);
        let set = || -> Result<(), String> {
            for s in services() {
                ns(&["-setwebproxy", &s, "127.0.0.1", &port])?;
                ns(&["-setsecurewebproxy", &s, "127.0.0.1", &port])?;
                ns(&["-setproxybypassdomains", &s, "*.local", "localhost", "127.0.0.1", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"])?;
            }
            Ok(())
        };
        if let Err(e) = set() {
            if restore_services(&prev).is_ok() {
                store::set_setting(&app.db(), "proxy_prev", "").ok();
            }
            refresh_system_status(app);
            return Err(e);
        }
        // 开着的 VPN 类软件（Shadowrocket、Clash 增强模式等）用自己的配置推代理，优先级高于网络服务上的设置：
        // 写进去了也不生效。撤回、如实说原因，不留一个「开了却没在采」的状态（本机实测 Shadowrocket）
        if !system_is_ours() {
            restore_services(&prev)?;
            store::set_setting(&app.db(), "proxy_prev", "").map_err(|e| e.to_string())?;
            refresh_system_status(app);
            return Err("系统代理被其他 VPN / 代理软件接管（如 Shadowrocket、Clash 增强模式），未能接上；请先在该软件中断开，或改用浏览器扩展采集".into());
        }
    } else {
        restore_services(&prev)?;
        if let Some(db) = db_soon(app) {
            store::set_setting(&db, "proxy_prev", "").map_err(|e| e.to_string())?;
        }
    }
    refresh_system_status(app);
    Ok(())
}

/// 按开启前记下的原值写回。原值丢了（没有记录）就只把指着本机的代理关掉
#[cfg(target_os = "macos")]
fn restore_services(raw: &str) -> Result<(), String> {
    let prev: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    if !prev.is_object() {
        for s in services() {
            for (get, state) in [("-getwebproxy", "-setwebproxystate"), ("-getsecurewebproxy", "-setsecurewebproxystate")] {
                if is_ours(&get_proxy(get, &s)) {
                    ns(&[state, &s, "off"])?;
                }
            }
        }
        disarm_guard();
        return Ok(());
    }
    for a in restore_cmds(raw) {
        ns(&a.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    // 写回成功了再撤守护进程；写失败时它还在，本进程退出后会再还原一次
    disarm_guard();
    Ok(())
}

#[cfg(target_os = "macos")]
fn restore(db: &rusqlite::Connection) -> Result<(), String> {
    restore_services(&store::setting(db, "proxy_prev", ""))?;
    store::set_setting(db, "proxy_prev", "").map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
pub fn restore_if_ours(db: &rusqlite::Connection) {
    if system_is_ours() {
        if let Err(e) = restore(db) {
            crate::elog!("[nuttle] 还原系统代理失败（请在「系统设置 → 网络」里手动关闭代理）：{e}");
        }
    }
}

/// 非正常退出的兜底：起一个守护进程，阻塞读一根管道。
/// 本进程不管怎么结束（退出、崩溃、被强杀）管道都会断开，守护进程读到结尾就醒来，系统代理还指着本机就还原。不轮询。
/// 关机断电连守护进程一起没了：下次启动时 restore_if_ours 还原。
/// 守护进程原是同一个程序带 --proxy-guard，进程名也叫 nuttle、和主进程同一个进程组——`pkill nuttle`、终端 Ctrl+C 停开发版
/// 会把它一起杀掉，系统代理指着已经没人的 8789，整机断网（实测）。改为系统自带的 /bin/sh 跑一段写好的还原命令，并放进自己的进程组
#[cfg(target_os = "macos")]
fn arm_guard(prev: &str) {
    use std::os::unix::process::CommandExt;
    let mut g = GUARD.lock().unwrap_or_else(|p| p.into_inner());
    if g.as_mut().is_none_or(|c| c.try_wait().ok().flatten().is_some()) {
        let spawned = std::process::Command::new("/bin/sh")
            .args(["-c", &guard_script(prev)])
            .process_group(0)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(c) => *g = Some(c),
            Err(e) => crate::elog!("[nuttle] 代理守护进程启动失败：{e}"),
        }
    }
}

/// 守护脚本：read 等管道断开 → 系统代理还是本机的才按原值写回（与 restore_services 写回的命令一致）
#[cfg(target_os = "macos")]
fn guard_script(prev: &str) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let cmds: Vec<String> = restore_cmds(prev)
        .iter()
        .map(|a| std::iter::once("/usr/sbin/networksetup".to_string()).chain(a.iter().map(|x| q(x))).collect::<Vec<_>>().join(" "))
        .collect();
    format!(
        "read -r _\n/usr/sbin/scutil --proxy | /usr/bin/grep -q 'HTTPSProxy : 127.0.0.1' && /usr/sbin/scutil --proxy | /usr/bin/grep -q 'HTTPSPort : {PROXY_PORT}' || exit 0\n{}\n",
        cmds.join("\n")
    )
}

/// 按开启前记下的原值写回各网络服务的 networksetup 参数（不含程序名）；原值缺失时为空
#[cfg(target_os = "macos")]
fn restore_cmds(prev: &str) -> Vec<Vec<String>> {
    let prev: Value = serde_json::from_str(prev).unwrap_or(Value::Null);
    let mut out = vec![];
    for (s, p) in prev.as_object().into_iter().flatten() {
        for (kind, set, state) in [("web", "-setwebproxy", "-setwebproxystate"), ("secure", "-setsecurewebproxy", "-setsecurewebproxystate")] {
            let v = &p[kind];
            let server = v["server"].as_str().unwrap_or("");
            let theirs = !server.is_empty() && !is_ours(v);
            // 地址原样写回（原来是空的也写回空）；-setwebproxy 会顺带打开，所以再按原来的开关设
            let (server, port) = if theirs { (server, v["port"].as_str().unwrap_or("0")) } else { ("", "0") };
            out.push(vec![set.into(), s.clone(), server.into(), port.into()]);
            out.push(vec![state.into(), s.clone(), if theirs && v["on"] == true { "on" } else { "off" }.into()]);
        }
        let bypass: Vec<String> = p["bypass"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        let mut args = vec!["-setproxybypassdomains".to_string(), s.clone()];
        args.extend(if bypass.is_empty() { vec!["Empty".to_string()] } else { bypass });
        out.push(args);
    }
    out
}

#[cfg(target_os = "macos")]
pub fn disarm_guard() {
    if let Some(mut c) = GUARD.lock().unwrap_or_else(|p| p.into_inner()).take() {
        c.kill().ok();
        c.wait().ok();
    }
}

/// `nuttle --proxy-guard <原值的十六进制>`：等管道断开（主进程结束），系统代理还指着本机就按原值还原
#[cfg(target_os = "macos")]
pub fn cli_proxy_guard(args: &[String]) -> i32 {
    let [hex] = args else { return 2 };
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).ok();
    let b: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    if system_is_ours() {
        restore_services(&String::from_utf8_lossy(&b)).ok();
    }
    0
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn refresh_cert_status(_app: &Shared) {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn refresh_system_status(_app: &Shared) {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_cert(_app: &Shared, _install: bool) -> Result<(), String> {
    Err("当前只支持 Windows 与 macOS".into())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_system(_app: &Shared, _on: bool) -> Result<(), String> {
    Err("当前只支持 Windows 与 macOS".into())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn restore_if_ours(_db: &rusqlite::Connection) {}

// ── 外部下载工具（yt-dlp）该走的代理 ──
// yt-dlp 默认读系统代理；系统代理指着囤囤鼠自己时它会撞上抓包证书（实测 CERTIFICATE_VERIFY_FAILED）。
// 所以：系统代理是囤囤鼠的 → 用接管前记下的原值（用户自己的代理软件，「系统代理」模式）；原来没有 → ""（直连，
// 全局 / TUN 模式的代理软件照样接得住）。系统代理不是囤囤鼠的 → None，工具按系统设置走。

/// 返回 Some("http://host:port") / Some("") = 直连 / None = 不指定
#[cfg(target_os = "macos")]
pub fn upstream(prev: &str) -> Option<String> {
    if !system_is_ours() {
        return None;
    }
    let prev: Value = serde_json::from_str(prev).unwrap_or(Value::Null);
    // 各网络服务记的原值里，先找开着的 HTTPS 代理，再找 HTTP 代理
    let pick = |k: &str| {
        prev.as_object()?.values().map(|s| &s[k]).find(|p| p["on"] == true && !is_ours(p) && p["server"].as_str().is_some_and(|s| !s.is_empty())).cloned()
    };
    Some(pick("secure").or_else(|| pick("web")).map(|p| format!("http://{}:{}", p["server"].as_str().unwrap_or(""), p["port"].as_str().unwrap_or(""))).unwrap_or_default())
}

/// 设置 proxy_prev（开采集前的系统代理原值）：调用方用一条语句读出来就放开库锁——
/// upstream 要起 reg.exe / networksetup，原来拿着全局库锁起，下载期间界面和入库都排队
pub fn prev_setting(db: &rusqlite::Connection) -> String {
    store::setting(db, "proxy_prev", "")
}

#[cfg(windows)]
pub fn upstream(prev: &str) -> Option<String> {
    if !(reg_get("ProxyEnable").is_some_and(|v| v == "0x1") && reg_get("ProxyServer").as_deref() == Some(ours().as_str())) {
        return None;
    }
    let prev: Value = serde_json::from_str(prev).unwrap_or(Value::Null);
    let server = prev["server"].as_str().filter(|s| prev["enable"].as_str() == Some("0x1") && !s.is_empty() && *s != ours());
    Some(server.map(win_proxy_url).unwrap_or_default())
}

/// 注册表 ProxyServer 两种写法：「host:port」或按协议「http=a:1;https=b:2」（取 https，没有取 http）
#[cfg(any(windows, test))]
fn win_proxy_url(s: &str) -> String {
    let by = |k: &str| s.split(';').find_map(|p| p.strip_prefix(k)).map(str::to_string);
    let hp = if s.contains('=') { by("https=").or_else(|| by("http=")).unwrap_or_default() } else { s.to_string() };
    if hp.is_empty() { hp } else { format!("http://{hp}") }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn upstream(_prev: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    /// 守护脚本照原值写回，服务名带空格、单引号也不出错，sh 能解析
    #[cfg(target_os = "macos")]
    #[test]
    fn guard_script_restores_previous_values() {
        let prev = serde_json::json!({
            "Wi-Fi": { "web": { "on": true, "server": "10.0.0.1", "port": "7890" }, "secure": { "on": false, "server": "127.0.0.1", "port": "8789" }, "bypass": ["*.local"] },
            "USB 10/100 LAN's": { "web": { "on": false, "server": "", "port": "0" }, "secure": { "on": false, "server": "", "port": "0" }, "bypass": [] }
        })
        .to_string();
        let sc = super::guard_script(&prev);
        assert!(sc.starts_with("read -r _\n"), "先等管道断开");
        assert!(sc.contains("/usr/sbin/networksetup '-setwebproxy' 'Wi-Fi' '10.0.0.1' '7890'"));
        assert!(sc.contains("/usr/sbin/networksetup '-setwebproxystate' 'Wi-Fi' 'on'"));
        assert!(sc.contains("/usr/sbin/networksetup '-setsecurewebproxy' 'Wi-Fi' '' '0'"), "原来就是本机的不写回");
        assert!(sc.contains("'USB 10/100 LAN'\\''s'"));
        assert!(sc.contains("'-setproxybypassdomains' 'USB 10/100 LAN'\\''s' 'Empty'"));
        let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", &sc]).status().unwrap();
        assert!(ok.success(), "sh 语法检查不过：\n{sc}");
    }

    use super::*;

    /// 开启前建的透传连接按域名关掉：命中的结束、没命中的照常转发
    #[tokio::test]
    async fn closes_passthrough_tunnels_by_host() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tunnel = |host: &'static str| {
            let (mut a, b) = tokio::io::duplex(64);
            let (mut c, mut d) = tokio::io::duplex(64);
            let h = tokio::spawn(async move {
                let mut b = b;
                hudsucker::tunnels::copy(host, &mut b, &mut c).await
            });
            (h, async move {
                a.write_all(b"hi").await.unwrap();
                let mut buf = [0; 2];
                d.read_exact(&mut buf).await.unwrap();
                (a, d)
            })
        };
        let (on, on_io) = tunnel("www.m020-on.test");
        let (off, off_io) = tunnel("www.m020-off.test");
        let _keep = (on_io.await, off_io.await);
        assert_eq!(hudsucker::tunnels::close_where(|h| h == "www.m020-on.test"), 1);
        tokio::time::timeout(std::time::Duration::from_secs(2), on).await.expect("命中的隧道应结束").unwrap().unwrap();
        assert!(!off.is_finished(), "没命中的隧道照常转发");
        assert_eq!(hudsucker::tunnels::close_where(|h| h == "www.m020-off.test"), 1);
    }

    /// 透传时客户端一次发来的第一段（TLS 握手）原样一次送到，不拆成「4 个字节 + 剩下的」
    #[tokio::test]
    async fn passthrough_keeps_the_first_segment_whole() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        #[derive(Clone)]
        struct Blind;
        impl HttpHandler for Blind {
            async fn should_intercept_connect(&mut self, _: &HttpContext, _: &Request<Body>) -> bool {
                false
            }
        }
        struct NoCa;
        impl hudsucker::certificate_authority::CertificateAuthority for NoCa {
            async fn gen_server_config(&self, _: &hudsucker::hyper::http::uri::Authority) -> std::sync::Arc<hudsucker::rustls::ServerConfig> {
                unreachable!("不解密就用不到证书")
            }
        }
        let site = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to, via) = (site.local_addr().unwrap(), listener.local_addr().unwrap());
        let proxy = Proxy::builder().with_listener(listener).with_ca(NoCa).with_rustls_connector(aws_lc_rs::default_provider()).with_http_handler(Blind).build().unwrap();
        let run = tokio::spawn(proxy.start());
        let mut c = tokio::net::TcpStream::connect(via).await.unwrap();
        c.write_all(format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n\r\n").as_bytes()).await.unwrap();
        let mut buf = [0; 4096];
        let n = c.read(&mut buf).await.unwrap();
        assert!(buf[..n].starts_with(b"HTTP/1.1 200"));
        let hello = [&[0x16, 3, 1, 2, 0][..], &[7; 512]].concat();
        c.write_all(&hello).await.unwrap();
        let (mut s, _) = tokio::time::timeout(std::time::Duration::from_secs(5), site.accept()).await.expect("代理应连到网站").unwrap();
        let n = s.read(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &hello[..], "第一次就该收到整段");
        run.abort();
    }

    /// 透传隧道两个方向都 10 分钟没数据就关；有数据就一直开着
    #[tokio::test(start_paused = true)]
    async fn idle_tunnel_closes_after_ten_minutes() {
        use tokio::io::AsyncWriteExt;
        let (mut a, mut b) = tokio::io::duplex(64);
        let (mut c, _d) = tokio::io::duplex(64);
        let h = tokio::spawn(async move { hudsucker::tunnels::copy("idle.m034.test", &mut b, &mut c).await });
        a.write_all(b"x").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(540)).await;
        assert!(!h.is_finished(), "9 分钟还没到");
        a.write_all(b"y").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(540)).await;
        assert!(!h.is_finished(), "中途有数据，重新计时");
        tokio::time::sleep(std::time::Duration::from_secs(180)).await;
        assert!(h.is_finished(), "空闲超过 10 分钟应关掉");
        h.await.unwrap().unwrap();
        drop(a);
    }

    /// 自己写的双向搬运——一端写完关掉（半关闭）另一端收到结尾，反方向照常能传
    #[tokio::test]
    async fn tunnel_forwards_half_close() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut a, mut b) = tokio::io::duplex(64);
        let (mut c, mut d) = tokio::io::duplex(64);
        let h = tokio::spawn(async move { hudsucker::tunnels::copy("half.m034.test", &mut b, &mut c).await });
        a.write_all(b"req").await.unwrap();
        a.shutdown().await.unwrap();
        let mut got = Vec::new();
        d.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"req");
        d.write_all(b"resp").await.unwrap();
        drop(d);
        let mut back = Vec::new();
        a.read_to_end(&mut back).await.unwrap();
        assert_eq!(back, b"resp");
        tokio::time::timeout(std::time::Duration::from_secs(2), h).await.expect("两端都结束后隧道退出").unwrap().unwrap();
    }

    /// B站 视频页 `__INITIAL_STATE__={...};(function(){...}());`——对象后面跟着 JS 也要取出对象；字符串里的括号不算
    #[test]
    fn global_state_followed_by_script() {
        let pad = "x".repeat(120);
        let html = format!(r#"<script>window.__INITIAL_STATE__={{"videoData":{{"bvid":"BV1","title":"a}}{{b\"c{pad}"}}}};(function(){{var s;(s=document.currentScript).parentNode.removeChild(s);}}());</script>"#);
        let got = embedded_json(&html);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "__INITIAL_STATE__");
        let v: Value = serde_json::from_str(&got[0].1).unwrap();
        assert_eq!(v["videoData"]["bvid"], "BV1");
        assert!(v["videoData"]["title"].as_str().unwrap().starts_with("a}{b\"c"));
    }

    /// 交给 yt-dlp 的上游代理：注册表两种写法都认，按协议写的取 https
    #[test]
    fn reads_windows_upstream_proxy() {
        assert_eq!(win_proxy_url("127.0.0.1:7890"), "http://127.0.0.1:7890");
        assert_eq!(win_proxy_url("http=127.0.0.1:7890;https=127.0.0.1:7891;socks=127.0.0.1:7892"), "http://127.0.0.1:7891");
        assert_eq!(win_proxy_url("http=127.0.0.1:7890"), "http://127.0.0.1:7890");
        assert_eq!(win_proxy_url("socks=127.0.0.1:7892"), "");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tee_page_streams_unchanged_and_ingests_after() {
        let dir = std::env::temp_dir().join(format!("nuttle-tee-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let app: Shared = std::sync::Arc::new(store::open(dir.clone()).unwrap());
        app.db().execute("INSERT INTO platforms (host,label,enabled,created) VALUES ('t.example','t',1,0)", []).unwrap();
        let html = format!(r#"<html><script type="application/json" id="s">{{"a":"{}"}}</script></html>"#, "x".repeat(200));
        // 带 Content-Length（没压缩的页面）：像 hyper 一样只读够长度的那一帧，不读流尾，也要抽
        let mut body = tee_page(Body::from(html.clone()), Some(html.len()), app.clone(), "https://t.example/p".into());
        let got = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(got, html.as_bytes(), "浏览器拿到的内容原样不变");
        let mut n = 0;
        for _ in 0..50 {
            n = store::count(&app.db(), "SELECT COUNT(*) FROM raw WHERE source='dom'", []).unwrap();
            if n > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(n, 1, "读完后抽出内嵌数据入库");
        drop(app);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tee_hands_over_once_length_is_reached_without_reading_the_end() {
        let chunks: Vec<Result<hudsucker::hyper::body::Bytes, std::io::Error>> = vec![Ok("ab".into()), Ok("cd".into())];
        let (tx, rx) = std::sync::mpsc::channel();
        let mut body = tee(Body::from_stream(futures_util::stream::iter(chunks)), Some(4), MAX_IMG, move |b| tx.send(b).unwrap());
        // 像 hyper 一样：只读够 Content-Length 的两帧，不再往下读流尾
        for _ in 0..2 {
            body.frame().await.unwrap().unwrap();
        }
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), b"abcd");
    }

    #[test]
    fn extracts_embedded_json_like_the_extension() {
        let pad = "x".repeat(120);
        let html = format!(
            r#"<html><head>
            <script type="application/ld+json">{{"@type":"Product","name":"{pad}"}}</script>
            <SCRIPT type="application/json" id="cfg">{{"a":"{pad}"}}</SCRIPT>
            <script type="a-state" data-a-state='{{"key":"desktop-twister-sort-filter-data"}}'>{{"sortedDimValuesForAllDims":"{pad}"}}</script>
            <script type="a-state" data-a-state="{{&quot;key&quot;:&quot;quoted&quot;}}">{{"b":"{pad}"}}</script>
            <script>window.__INITIAL_STATE__ = {{"c":"{pad}"}};</script>
            <script type="module">__NEXT_DATA__={{"d":"{pad}"}}</script>
            <script>var notState = {{"e":"{pad}"}};</script>
            <script type="application/json">{{"tiny":1}}</script>
            <script type="application/json">{{broken "{pad}"</script>
            <scripts>{{"f":"{pad}"}}</scripts>
            </head></html>"#
        );
        let keys: Vec<String> = embedded_json(&html).into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["ld+json", "cfg", "a-state:desktop-twister-sort-filter-data", "a-state:quoted", "__INITIAL_STATE__", "__NEXT_DATA__"],
            "三种写法都收；普通变量、太小、坏 JSON、非 script 标签不收");
        assert!(embedded_json(&html)[4].1.ends_with('}'), "全局状态去掉末尾分号");
        assert_eq!(dom_url("https://www.amazon.com/dp/B0XX/?th=1#x", "a-state:k"), "https://www.amazon.com/dp/B0XX/_dom/a-state:k");
    }

    #[test]
    fn global_state_with_undefined_is_kept() {
        assert_eq!(js_to_json(r#"{"a":undefined,"b":[undefined],"s":"undefined","t":"x\"undefined"}"#).as_deref(),
            Some(r#"{"a":null,"b":[null],"s":"undefined","t":"x\"undefined"}"#), "字符串里的不动");
        assert_eq!(js_to_json(r#"{"undefinedX":1}"#), None);
        assert_eq!(js_to_json(r#"{"m":new Map([]),"n":new Map([["k",1]]),"s":new Set([1]),"t":"new Map(x)"}"#).as_deref(),
            Some(r#"{"m":[],"n":[["k",1]],"s":[1],"t":"new Map(x)"}"#), "Map / Set 只留里面的数组，字符串里的不动");
        let pad = "x".repeat(120);
        let html = format!(r#"<script>window.__INITIAL_STATE__={{"note":{{"noteDetailMap":{{"n1":{{"note":{{"noteId":"n1","title":"{pad}"}}}}}}}},"user":undefined}}</script>"#);
        let got = embedded_json(&html);
        assert_eq!(got.len(), 1, "小红书这类带 undefined 的全局状态也要收");
        assert!(got[0].1.contains(r#""user":null"#));
    }

    #[test]
    fn page_data_is_stored_once_across_channels() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let rec = |src: &str| json!({ "url": "https://www.amazon.com/dp/B0XX/_dom/a-state:k", "body": "{\"a\":1}", "ts": 1000, "source": src });
        assert_eq!(store::ingest_batch(&db, &[rec("dom")]).unwrap(), 1);
        assert_eq!(store::ingest_batch(&db, &[rec("dom")]).unwrap(), 0, "插件和代理各抠一份，只存一次");
        let later = json!({ "url": "https://www.amazon.com/dp/B0XX/_dom/a-state:k", "body": "{\"a\":1}", "ts": 2000, "source": "dom" });
        assert_eq!(store::ingest_batch(&db, &[later]).unwrap(), 1, "超过 10 分钟再看到算新的一次");
        assert_eq!(store::ingest_batch(&db, &[rec("proxy")]).unwrap(), 0, "同地址同内容，换来源也只存一份");
    }

    #[test]
    fn api_response_is_stored_once_across_extension_and_proxy() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let rec = |src: &str, ts: i64| json!({ "url": "https://www.bing.com/api/kw", "body": "{\"k\":1}", "ts": ts, "source": src });
        assert_eq!(store::ingest_batch(&db, &[rec("proxy", 1000)]).unwrap(), 1);
        assert_eq!(store::ingest_batch(&db, &[rec("extension", 1001)]).unwrap(), 0, "代理收过，扩展这份不再存");
        // 同一接口 10 分钟内一模一样的内容只存一份（埋点、心跳轮询把原始表撑到 97% 是重复）
        assert_eq!(store::ingest_batch(&db, &[rec("proxy", 1002)]).unwrap(), 0, "同一通道 10 分钟内的重复不再存");
        assert_eq!(store::ingest_batch(&db, &[rec("extension", 1100)]).unwrap(), 0, "换通道也一样");
        assert_eq!(store::ingest_batch(&db, &[rec("proxy", 1700)]).unwrap(), 1, "超过 10 分钟算新的一次");
        let other = json!({ "url": "https://www.bing.com/api/kw", "body": "{\"k\":2}", "ts": 1001, "source": "extension" });
        assert_eq!(store::ingest_batch(&db, &[other]).unwrap(), 1, "内容不同照存");
    }

    #[test]
    fn only_enabled_platforms_are_decrypted() {
        let enabled = vec!["*.xiaohongshu.com".to_string(), "channels.weixin.qq.com".to_string(), "*.qq.com".to_string()];
        assert_eq!(store::platform_of(&enabled, "edith.xiaohongshu.com").as_deref(), Some("*.xiaohongshu.com"));
        assert_eq!(store::platform_of(&enabled, "xiaohongshu.com").as_deref(), Some("*.xiaohongshu.com"));
        // 多个命中取最具体的
        assert_eq!(store::platform_of(&enabled, "channels.weixin.qq.com").as_deref(), Some("channels.weixin.qq.com"));
        assert_eq!(store::platform_of(&enabled, "res.wx.qq.com").as_deref(), Some("*.qq.com"));
        // 没开启的、只是后缀相似的，都不解密
        assert!(store::platform_of(&enabled, "evilxiaohongshu.com").is_none());
        assert!(store::platform_of(&enabled, "bank.example.com").is_none());
    }

    #[test]
    fn full_url_drops_default_ports() {
        let req = |uri: &str| Request::builder().uri(uri).header(header::HOST, "h.example.com").body(Body::empty()).unwrap();
        assert_eq!(full_url(&req("https://httpbin.org:443/json?a=1")), "https://httpbin.org/json?a=1");
        assert_eq!(full_url(&req("http://x.com:80/a")), "http://x.com/a");
        assert_eq!(full_url(&req("https://x.com:8443/a")), "https://x.com:8443/a");
        assert_eq!(full_url(&req("/only/path")), "https://h.example.com/only/path");
    }

    #[test]
    fn creates_ca_once_and_reuses_it() {
        let dir = std::env::temp_dir().join(format!("nuttle_ca_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        load_or_create_ca(&dir).unwrap();
        let first = std::fs::read_to_string(dir.join("proxy-ca.crt")).unwrap();
        assert!(first.starts_with("-----BEGIN CERTIFICATE-----"));
        assert_eq!(std::fs::read_to_string(dir.join("proxy-ca.serial")).unwrap().len(), 32);
        load_or_create_ca(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("proxy-ca.crt")).unwrap(), first, "第二次不该重新生成");
        std::fs::remove_dir_all(&dir).ok();
    }
}
