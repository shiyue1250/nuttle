//! 企业微信直播小程序：只从本人已打开的直播信息识别房间，复用 live 的记录链路。
use std::sync::{LazyLock, Mutex};
use serde_json::{json, Value};
use crate::store::{now, Shared};

static WINDOW: LazyLock<Mutex<Option<(String, isize)>>> = LazyLock::new(Default::default);
static PENDING: LazyLock<Mutex<Option<(i64, Value)>>> = LazyLock::new(Default::default);
#[derive(Clone)]
pub(crate) struct Context { pub url: String, pub headers: Value, pub body: Value, pub at: i64, pub method:String }
static CONTEXT: LazyLock<Mutex<Option<Context>>> = LazyLock::new(Default::default);

pub(crate) fn watches(host: &str, path: &str) -> bool {
    host == "live.work.weixin.qq.com" && matches!(path, "/live_hiweb/new_get_liveinfo" | "/live_hiweb/xcx_get_living_detail" | "/live_hiweb/xcx_get_replay_commentlist")
}

pub(crate) fn context() -> Option<Context> {
    CONTEXT.lock().unwrap_or_else(|p| p.into_inner()).as_ref().filter(|c| now()-c.at < 3600).cloned()
}
pub(crate) fn request_body(bytes:&[u8])->Value {
    if let Ok(v)=serde_json::from_slice::<Value>(bytes){return v}
    let text=String::from_utf8_lossy(bytes);
    let mut url=reqwest::Url::parse("https://local.invalid/").expect("constant URL");url.set_query(Some(&text));
    let fields:serde_json::Map<String,Value>=url.query_pairs().map(|(k,v)|(k.into_owned(),json!(v.into_owned()))).collect();
    if fields.keys().any(|k|k.is_empty()||k.len()>128||!k.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b))){return json!({"_unsupported_encoding":true})}
    json!({"_form":fields})
}

fn safe_capture(app: &Shared, url: &str, body: &str, ctx: Option<Context>) {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return };
    let (_, path) = crate::store::split_url(url);
    let d = &v["data"];
    let mut media = vec![];
    fn urls(v: &Value, key: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => for (k, x) in m { urls(x, k, out); },
            Value::Array(a) => for x in a { urls(x, key, out); },
            Value::String(s) if (key.contains("video_url") || key.contains("play_url") || key.contains("playurl")) && s.starts_with("https://") => {
                if crate::replay::media_url(s) && !out.contains(s) { out.push(s.clone()); }
            }
            _ => {}
        }
    }
    urls(d, "", &mut media);
    let request = ctx.as_ref().map(|c| c.body.clone()).unwrap_or(Value::Null);
    let request_fields=request.get("_form").unwrap_or(&request);
    fn names(v:&Value,prefix:&str,depth:u8,out:&mut Vec<String>){
        if depth>6||out.len()>256{return}let decoded=v.as_str().and_then(|s|serde_json::from_str::<Value>(s).ok());let v=decoded.as_ref().unwrap_or(v);
        for(k,x)in v.as_object().into_iter().flatten(){if k.len()>128||!k.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b)){continue}let p=if prefix.is_empty(){k.clone()}else{format!("{prefix}.{k}")};out.push(p.clone());names(x,&p,depth+1,out);}
    }
    let mut request_names=vec![];names(request_fields,"",0,&mut request_names);
    let safe_request: serde_json::Map<String,Value> = request_fields.as_object().into_iter().flatten()
        .filter(|(k, _)| matches!(k.as_str(), "livingid"|"living_id"|"roomid"|"liveid"|"live_id"|"time"|"start_time"|"last_time"|"next_time"|"limit"|"count"|"begin_time"|"beg_time"|"end_time"))
        .map(|(k,v)| (k.clone(),v.clone())).collect();
    let event = json!({"path":path,"info":{"livingid":d["info"]["livingid"],"theme":d["info"]["theme"]},"title":d["live_config"]["theme"],"living_id":d["live_config"]["living_id"],
        "anchor":d["username"],"cover":d["iconurl"],"isend":d["isend"],"start":d["live_start"],"end":d["live_end"],"duration":d["live_duration"],"comment_count":d["comment_count"],"comments_disabled":d["disablecomment"],
        "summary": {"start":d["summary_info"]["start_time"],"end":d["summary_info"]["end_time"],"has_replay":d["summary_info"]["reply_addr"].as_str().is_some_and(|s|!s.is_empty())},
        "media":media,"comments":v["comments"],"has_more":v["has_more"],"next_time":v["next_time"],"request":safe_request,
        "request_keys":request_names,"request_form":request.get("_form").is_some(),
        "request_method":ctx.as_ref().map(|c|&c.method),"request_header_names":ctx.as_ref().and_then(|c|c.headers.as_object()).map(|m|m.keys().cloned().collect::<Vec<_>>())});
    if path.ends_with("xcx_get_replay_commentlist") {
        if let Some(ctx) = ctx { *CONTEXT.lock().unwrap_or_else(|p| p.into_inner()) = Some(ctx); }
    }
    let rec = json!({"url":format!("https://live.work.weixin.qq.com/nuttle/wecomlive/Observed/{}",path.rsplit('/').next().unwrap_or("info")),"body":event.to_string(),"ts":now(),"source":"wecom-observe"});
    if let Err(e) = crate::store::ingest_batch(&app.db(), &[rec]) { crate::elog!("[nuttle] 企业微信回放信息保存失败：{e}"); }
}

/// 严格限定现场已验证的CDN，不把接口里的任意地址变成后台请求。
fn stream_url(v: &Value) -> Option<String> {
    ["cdn_flv_url_264", "livingurl", "cdn_flv_url"].iter().find_map(|k| {
        let s = v[*k].as_str()?;
        let u = reqwest::Url::parse(s).ok()?;
        (u.scheme() == "https" && u.host_str() == Some("liveplay-xcx.rtxapp.com") && u.username().is_empty()
            && u.password().is_none() && u.port().is_none() && u.path().starts_with("/live/") && u.path().ends_with(".flv"))
            .then(|| s.to_string())
    })
}

fn normalize(body: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v["statusCode"].as_u64().is_some_and(|n| n != 200) { return None; }
    let d = &v["data"];
    if d["isend"] == true { return None; }
    let id = d["info"]["livingid"].as_str()?;
    if id.is_empty() || id.len() > 32 || !id.bytes().all(|c| c.is_ascii_digit()) { return None; }
    Some(json!({"name":"JoinLive", "author":d["username"], "coverUrl":d["iconurl"],
        "data":{"liveInfo":{"liveId":format!("wecom-{id}"),"streamUrl":stream_url(d)?},"liveDescription":d["info"]["theme"]}}))
}

pub fn matches(host: &str, path: &str) -> bool {
    host == "live.work.weixin.qq.com" && path == "/live_hiweb/new_get_liveinfo"
}

/// true表示本响应已专门处理，不再把带登录签名的原文写进raw。
pub fn observe(app: &Shared, url: &str, body: &str) -> bool {
    observe_context(app, url, body, None)
}

pub(crate) fn observe_context(app: &Shared, url: &str, body: &str, ctx: Option<Context>) -> bool {
    let (host, path) = crate::store::split_url(url);
    if !watches(&host, &path) { return false; }
    let enabled = {
        let db = app.db();
        crate::live::wecom_enabled(&db) && crate::store::setting(&db, "paused", "0") != "1"
            && !crate::store::muted_keys(&db).unwrap_or_default().contains(&format!("{host}{path}"))
    };
    if enabled {
        safe_capture(app, url, body, ctx);
        if !matches(&host, &path) { return true; }
        if let Ok(v) = serde_json::from_str::<Value>(body) {
            if v["data"]["isend"] == true {
                if let Some(n) = v["data"]["info"]["livingid"].as_str() {
                    let id = format!("wecom-{n}");
                    if crate::live::audio_path(&app.data, &id).is_some() {
                        crate::live::stop(Some(&id));
                        let mut w = WINDOW.lock().unwrap_or_else(|p| p.into_inner());
                        if w.as_ref().is_some_and(|(room, _)| room == &id) { *w = None; }
                    }
                }
                return true;
            }
        }
        if let Some(join) = normalize(body) {
            // 接口返回时窗口可能尚未创建；在内存里等窗口，不把新场写成已记录。
            *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some((now(), join.clone()));
            discover(app, join);
        }
    }
    true
}

fn discover(app: &Shared, join: Value) {
    let Some(id) = join["data"]["liveInfo"]["liveId"].as_str() else { return };
    if !id.starts_with("wecom-") || crate::live::audio_path(&app.data, id).is_none()
        || stream_url(&json!({"livingurl":join["data"]["liveInfo"]["streamUrl"]})).is_none() { return; }
    let Some(handle) = window() else { return };
    *WINDOW.lock().unwrap_or_else(|p| p.into_inner()) = Some((id.into(), handle));
    crate::live::seen(app, &join.to_string());
}

pub fn present(id: &str) -> bool {
    let found = WINDOW.lock().unwrap_or_else(|p| p.into_inner()).clone();
    found.is_some_and(|(room, handle)| room == id && window_alive(handle))
}
pub(crate) fn has_window()->bool { window().is_some() }

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn IsWindow(handle: isize) -> i32;
    fn IsWindowVisible(handle: isize) -> i32;
    fn GetWindowTextW(handle: isize, text: *mut u16, max: i32) -> i32;
}

#[cfg(windows)]
fn window() -> Option<isize> {
    let title: Vec<u16> = "企业微信直播".encode_utf16().chain(Some(0)).collect();
    // SAFETY: title在调用期间持有以NUL结尾的UTF-16缓冲区；不限制窗口类名。
    let h = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    (h != 0 && window_alive(h)).then_some(h)
}

#[cfg(windows)]
fn window_alive(h: isize) -> bool {
    let mut text = [0u16; 128];
    // SAFETY: HWND只交给User32验证，不解引用；text是长度明确的可写UTF-16缓冲区。
    unsafe {
        if IsWindow(h) == 0 || IsWindowVisible(h) == 0 { return false; }
        let n = GetWindowTextW(h, text.as_mut_ptr(), text.len() as i32);
        n > 0 && String::from_utf16_lossy(&text[..n as usize]) == "企业微信直播"
    }
}

#[cfg(not(windows))]
fn window() -> Option<isize> { Some(0) }
#[cfg(not(windows))]
fn window_alive(_: isize) -> bool { true }

/// 本机已有窗口时恢复已采到的元数据；不向企微主动请求接口，不自动开始新场。
pub async fn run(app: Shared) {
    #[cfg(not(windows))]
    { let _ = app; return; }
    #[cfg(windows)]
    {
        let mut checked = None;
        let mut resumed = false;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let enabled = { let db = app.db(); crate::live::wecom_enabled(&db) && crate::store::setting(&db, "paused", "0") != "1" };
            if !enabled {
                crate::replay::pause(None);
                checked = None;
                let s = crate::live::status();
                if s["platform"] == "wechat-miniapp" { crate::live::stop(s["id"].as_str()); }
                continue;
            }
            let a=app.clone(); let _=tokio::task::spawn_blocking(move||crate::replay::refresh(&a)).await;
            if !resumed { resumed = true; crate::replay::auto_resume(&app); }
            let Some(h) = window() else { checked = None; continue };
            if checked == Some(h) { continue; }
            checked = Some(h);
            let pending = PENDING.lock().unwrap_or_else(|p| p.into_inner()).as_ref().filter(|(at, _)| now() - at < 30).map(|(_, j)| j.clone());
            if let Some(join) = pending { discover(&app, join); continue; }
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let raw: Option<(String, String)> = {
                    let db = a.db();
                    db.query_row("SELECT path,body FROM raw WHERE host='live.work.weixin.qq.com' AND path IN ('/live_hiweb/new_get_liveinfo','/nuttle/wecomlive/JoinLive') AND ts>?1 ORDER BY ts DESC LIMIT 1", [now()-21600], |r| Ok((r.get(0)?,r.get(1)?))).ok()
                };
                if let Some((path, body)) = raw {
                    if path == "/nuttle/wecomlive/JoinLive" {
                        if let Ok(join) = serde_json::from_str(&body) { discover(&a, join); }
                    } else { observe(&a, "https://live.work.weixin.qq.com/live_hiweb/new_get_liveinfo", &body); }
                }
            }).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_json_and_form_without_interpreting_credentials(){
        let v=request_body(br#"{"livingid":"1","time":0,"signature":"keep-in-memory"}"#);assert_eq!(v["time"],0);
        let form=request_body(b"time=0&livingid=123&token=a%2Bb%3D");assert_eq!(form["_form"]["token"],"a+b=");
        assert!(request_body(&[0xff,0,0x0a])["_unsupported_encoding"]==true);
    }
    #[test]
    fn observation_does_not_store_cookie_or_request_signatures(){
        let dir=std::env::temp_dir().join(format!("nuttle-wecom-privacy-{}",std::process::id()));
        let _rm=crate::store::TempDir(dir.clone());let app:Shared=std::sync::Arc::new(crate::store::open(dir).unwrap());
        let body=json!({"data":{"isend":true,"info":{"livingid":"123","theme":"测试"},"sig":"response-secret"}});
        safe_capture(&app,"https://live.work.weixin.qq.com/live_hiweb/new_get_liveinfo",&body.to_string(),Some(Context{url:"https://live.work.weixin.qq.com/live_hiweb/new_get_liveinfo".into(),headers:json!({"cookie":["cookie-secret"]}),body:json!({"livingid":"123","time":0,"signature":"request-secret"}),at:now(),method:"POST".into()}));
        let saved:String=app.db().query_row("SELECT body FROM raw WHERE source='wecom-observe' ORDER BY id DESC LIMIT 1",[],|r|r.get(0)).unwrap();
        for secret in ["response-secret","request-secret","cookie-secret"]{assert!(!saved.contains(secret),"{secret}");}
        assert!(saved.contains("request_keys"));
    }
    #[test]
    fn normalizes_only_safe_metadata_and_verified_streams() {
        let mut v = json!({"statusCode":200,"data":{"info":{"livingid":"123","theme":"现场"},"username":"主播","sig":"secret", "livingurl":"https://liveplay-xcx.rtxapp.com/live/abc.flv", "cdn_flv_url_264":"https://liveplay-xcx.rtxapp.com/live/abc_livesd264.flv"}});
        let j = normalize(&v.to_string()).unwrap();
        assert_eq!(j["data"]["liveInfo"]["liveId"], "wecom-123");
        assert!(j.to_string().contains("livesd264.flv"));
        assert!(!j.to_string().contains("secret"));
        v["data"]["isend"] = json!(true); assert!(normalize(&v.to_string()).is_none());
        v["data"]["isend"] = json!(false);
        v["data"]["info"]["livingid"] = json!("../1"); assert!(normalize(&v.to_string()).is_none());
        for u in ["http://liveplay-xcx.rtxapp.com/live/a.flv", "https://127.0.0.1/live/a.flv", "https://liveplay-xcx.rtxapp.com.evil.test/live/a.flv", "https://user@liveplay-xcx.rtxapp.com/live/a.flv", "https://liveplay-xcx.rtxapp.com/live/a.m3u8"] {
            assert!(stream_url(&json!({"livingurl":u})).is_none(), "{u}");
        }
    }
}
