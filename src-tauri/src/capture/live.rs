//! 视频号直播记录。
//! 插件 nuttle.wechat-extra 把直播间接口发回来（`/nuttle/wxlive/<接口名>`；不用 /nuttle/wechat 开头，那是视频号评论卡的路径，
//! 映射卡按路径包含匹配）。平台页「视频号直播」开着时：
//! - 评论由 `shape` 整理成 comments（卡 weixin/live-comment）；
//! - 进直播间（JoinLive）就按拉流地址（FLV）在后台收声音：AAC 原样存成 `<数据目录>/media/live/<直播编号>.aac`（ADTS，可直接播、能拖动），
//!   同时解成 16k 单声道，每满一分钟交给设置里的语音转写，存成 `/nuttle/wxlive/Speech`（卡 weixin/live-speech，带在录音里的位置）；
//!   设置里选的是本机「X-ASR 160ms」时改走实时：边收边喂流式识别，一句说完就并进这一分钟的口播，
//!   没说完的半句和这一分钟已说完的句子在内存里（`status` 的 tail），详情页每 3 秒刷一次；一分钟满了（下一句落进下一分钟）才入库；
//! - 每场一条汇总 `/nuttle/wxlive/Session`（卡 weixin/live：主播、标题、看的时段、最高在线、点赞、录音时长、讲解过的商品），数据页里就是一场直播的入口。
//!
//! 进直播间不自动录：只在内存里记下这个直播间、弹通知，侧栏出「开始记录」；
//! 点了才录，录的时候可以「暂停」（停录音、停转写、评论也不存），「继续」接着往后录。没在录的时候直播间数据一概不存。
//! 商品：直播间消息里的商品卡推送（appMsg 20051 type 5，`cancel` 1 = 讲解结束）记成每件商品的讲解时段（录音里的位置），
//! 下单消息（20113）按商品计数，商品架（FinderLiveGetShopShelf）补上架序号、补进来时正在讲的那件。
//!
//! 同时只录一场：进了新的直播间，正在录的那场停掉（人只盯着一个）。离开直播间（20 秒没再收到它的消息；10 分钟内消息又回来自己接着录）、直播结束都停。
//! 关着时直播间数据一概不存（代理里直接丢）。

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use rusqlite::Connection;
use serde_json::{json, Value};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_AAC};
use symphonia::core::formats::Packet;

use crate::store::{now, Shared};

/// 每段多长（秒）
const CHUNK: usize = 60;
/// 多久没收到这个直播间的消息就当人走了（秒）。页面在直播间里每 2 秒左右拉一次消息；微信关直播窗口不触发 pagehide（实测），
/// 只能靠这个。原来 90 秒（怕网卡误停）；现在误停了消息又回来会自己接上（`Here.auto`），缩到 20 秒
const GONE: i64 = 20;
/// 没消息停了以后，多久之内消息又回来就自己接着录（秒）
const AUTO: i64 = 600;
const RATE: usize = 16000;
const BASE: &str = "https://wxapp.tc.qq.com/nuttle/wxlive/";

/// 企微直播使用带来源前缀的ID，旧视频号的数字ID及文件位置保持不变。
pub fn platform(id: &str) -> &'static str {
    if id.starts_with("wecom-") { "wechat-miniapp" } else if id.starts_with("douyin-") { "douyin" } else { "weixin" }
}

fn base(id: &str) -> &'static str {
    match platform(id) {
        "wechat-miniapp" => "https://live.work.weixin.qq.com/nuttle/wecomlive/",
        "douyin" => "https://www.douyin.com/nuttle/douyinlive/",
        _ => BASE,
    }
}

/// 各平台的直播开关（关着时什么都不录、不存）
fn platform_on(db: &Connection, id: &str) -> bool {
    match platform(id) {
        "wechat-miniapp" => wecom_enabled(db),
        "douyin" => douyin_enabled(db),
        _ => enabled(db),
    }
}

/// 关掉某个平台的直播：正在录的、侧栏里识别到的那场一起停
fn halt(plat: &str) {
    if let Some(r) = lock(&REC).as_ref().filter(|r| platform(&r.id) == plat) {
        r.stop.store(true, Ordering::Relaxed);
    }
    let mut here = lock(&HERE);
    if here.as_ref().is_some_and(|h| platform(&h.id) == plat) { *here = None; }
}

/// 抖音直播
pub fn douyin_enabled(db: &Connection) -> bool {
    crate::store::setting(db, "douyin_live", "0") == "1"
}

pub fn set_douyin_enabled(db: &Connection, on: bool) -> rusqlite::Result<()> {
    crate::store::set_setting(db, "douyin_live", if on { "1" } else { "0" })?;
    crate::douyin_live::set_cached(on);
    if !on { halt("douyin"); }
    Ok(())
}

pub fn wecom_enabled(db: &Connection) -> bool {
    crate::store::setting(db, "wecom_live", "0") == "1"
}

pub fn set_wecom_enabled(db: &Connection, on: bool) -> rusqlite::Result<()> {
    crate::store::set_setting(db, "wecom_live", if on { "1" } else { "0" })?;
    if !on { halt("wechat-miniapp"); }
    Ok(())
}

pub fn enabled(db: &Connection) -> bool {
    crate::store::setting(db, "wx_live", "0") == "1"
}

/// 同时录画面（默认关：约每小时 500 MB）。开关在直播详情里，录着的时候开关立刻生效（开了从这一刻起录一段新的）
pub fn video_enabled(db: &Connection) -> bool {
    crate::store::setting(db, "wx_live_video", "0") == "1"
}

pub fn set_video(db: &Connection, on: bool) -> rusqlite::Result<()> {
    crate::store::set_setting(db, "wx_live_video", if on { "1" } else { "0" })?;
    VIDEO.store(on, Ordering::Relaxed);
    crate::replay::set_video(on);
    Ok(())
}

/// 录着的那一路每收到一块数据看一眼：要不要录画面
static VIDEO: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(db: &Connection, on: bool) -> rusqlite::Result<()> {
    crate::store::set_setting(db, "wx_live", if on { "1" } else { "0" })?;
    if !on { halt("weixin"); }
    Ok(())
}

/// 看过的直播间：最近一次收到它的消息的时间、最高在线、点赞
#[derive(Default, Clone)]
struct Room {
    seen: i64,
    online_max: i64,
    likes: i64,
}

/// 正在录的那一场
struct Rec {
    audience: std::collections::BTreeMap<i64, (i64, i64)>,
    id: String,
    anchor: String,
    since: i64,
    /// 这次开始时已录的秒数：since 之后过了多久 + base = 录音里的位置
    base: f64,
    stop: Arc<AtomicBool>,
    /// 讲解过 / 被下单的商品：[{id, title, img, price, market_price, list_no, orders, spans: [[开始, 结束 | null]]}]
    products: Vec<Value>,
    /// 商品架上的商品（按编号），下单的那件没讲过时拿来补标题、图
    shelf: HashMap<String, Value>,
    /// 处理过的消息（clientMsgId），同一条不算两次
    msgs: HashSet<String>,
}

/// 人现在在的直播间（收到 JoinLive）：没点「开始记录」前只在内存里
#[derive(Clone)]
struct Here {
    id: String,
    stream: String,
    info: Info,
    /// JoinLive 整理后的原文：开始记录时才入库（囤囤鼠重启后接着录靠它找拉流地址）
    join: Value,
    /// 这一场之前录过：按钮是「继续记录」
    resume: bool,
    /// 上次是人点的「暂停」：再发现这场也不自动接着录
    paused: bool,
    /// 开始记录前就收到的商品架
    shelf: Option<Value>,
    /// 因为没消息停的（不是人点暂停）：这个时间之前消息又回来就自己接着录
    auto: i64,
}

static ROOMS: LazyLock<Mutex<HashMap<String, Room>>> = LazyLock::new(Default::default);
static REC: LazyLock<Mutex<Option<Rec>>> = LazyLock::new(Default::default);
/// 实时转写中这一分钟（还没入库）：已说完的句子、没说完的半句
static TAIL: LazyLock<Mutex<Option<Value>>> = LazyLock::new(Default::default);
static HERE: LazyLock<Mutex<Option<Here>>> = LazyLock::new(Default::default);
static ERROR: LazyLock<Mutex<Option<(String, String)>>> = LazyLock::new(Default::default);
/// 囤囤鼠重启后回原始记录里找过 JoinLive 的直播间（找没找到都只找一次）
static LOOKED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 侧栏那一行：正在录哪一场；没在录、人在某个直播间里就是「开始记录」
pub fn status() -> Value {
    if let Some(r) = lock(&REC).as_ref() {
        return json!({ "id": r.id, "platform": platform(&r.id), "anchor": r.anchor, "since": r.since, "recording": true, "tail": *lock(&TAIL) });
    }
    let here = lock(&HERE).clone();
    here.filter(|h| !gone(&h.id)).map_or_else(crate::replay::status, |h| {
        let error = lock(&ERROR).as_ref().filter(|(id, _)| id == &h.id).map(|(_, e)| e.clone());
        json!({ "id": h.id, "platform": platform(&h.id), "anchor": h.info.anchor, "recording": false, "resume": h.resume, "error": error })
    })
}

/// 停止 / 暂停录音（id 为空 = 正在录的不管哪一场）。人还在直播间里就回到「继续记录」
pub fn stop(id: Option<&str>) {
    if let Some(r) = lock(&REC).as_ref().filter(|r| id.is_none_or(|i| i == r.id)) {
        r.stop.store(true, Ordering::Relaxed);
    }
    if let Some(h) = lock(&HERE).as_mut().filter(|h| id.is_none_or(|i| i == h.id)) {
        h.resume = true;
    }
}

/// 人点了「暂停」：在录音旁边留一个 `<编号>.paused`（开始记录时删掉），之后再发现这场（重启、退出直播间又进来）不自动接着录。
/// 不写进直播汇总：汇总按公开映射卡入库，卡上没有这一项
pub fn pause(app: &Shared, id: Option<&str>) {
    crate::replay::pause(id);
    let id = id.map(str::to_string).or_else(|| lock(&REC).as_ref().map(|r| r.id.clone()));
    if let Some(p) = id.as_deref().and_then(|i| audio_path(&app.data, i)) {
        if let Err(e) = std::fs::write(p.with_extension("paused"), b"") {
            crate::elog!("[nuttle] 直播暂停标记没写上：{e}");
        }
    }
    stop(id.as_deref());
}

fn paused(data: &std::path::Path, id: &str) -> bool {
    audio_path(data, id).is_some_and(|p| p.with_extension("paused").exists())
}

/// 发现直播间时：之前录过、且上次不是人点的暂停（囤囤鼠重启、直播页关了又进来）→ 自动接着录；新直播不自动录
fn auto_resume(app: &Shared, h: &Here) {
    if !h.resume || h.paused || lock(&REC).as_ref().is_some_and(|r| r.id == h.id) {
        return;
    }
    match begin(app, &h.id) {
        Ok(()) => crate::slog!("[nuttle] 直播 {}：之前记过，自动接着记录", h.id),
        Err(e) => crate::elog!("[nuttle] 直播 {}：自动接着记录没成：{e}", h.id),
    }
}

/// 点了「开始记录 / 继续记录」（调用方不能拿着库锁）
pub fn begin(app: &Shared, id: &str) -> Result<(), String> {
    if crate::replay::is_current(id) || crate::replay::has_saved(app,id) { return crate::replay::begin(app,id); }
    if crate::replay::status()["recording"] == true { return Err("请先暂停正在处理的回放".into()); }
    {
        let db = app.db();
        if crate::store::setting(&db, "paused", "0") == "1" || !platform_on(&db, id) {
            return Err("请先开启对应的直播采集功能".into());
        }
    }
    let h = lock(&HERE).clone().filter(|h| h.id == id && !gone(id)).ok_or("已离开该直播间")?;
    if let Some(r) = lock(&REC).as_ref().filter(|r| r.id == id) {
        // 刚点了暂停、这一场还在收尾（写最后一段口播和汇总）
        return if r.stop.load(Ordering::Relaxed) { Err("正在收尾，请两秒后重试".into()) } else { Ok(()) };
    }
    let rec = json!({ "url": format!("{}JoinLive", base(id)), "body": h.join.to_string(), "ts": now(), "source": "live" });
    crate::store::ingest_batch(&app.db(), &[rec]).map_err(|e| e.to_string())?;
    if let Some(h) = lock(&HERE).as_mut().filter(|h| h.id == id) { h.resume = true; }
    start(app, h);
    Ok(())
}

/// 录像：每次开始记录一段 `<编号>.<n>.mp4`（每段自带文件头，接不到一个文件里），
/// 各段从录音里哪一秒开始记在 `<编号>.video.json`：[{n, offset}]
pub fn video_parts(data: &std::path::Path, id: &str) -> Vec<Value> {
    audio_path(data, id)
        .and_then(|p| std::fs::read(p.with_extension("video.json")).ok())
        .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        // 空文件（开了又马上关、没等到关键帧）不算一段
        .filter(|v| video_path(data, id, v["n"].as_u64().unwrap_or(0)).and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() > 0))
        .collect()
}

pub fn video_path(data: &std::path::Path, id: &str, n: u64) -> Option<std::path::PathBuf> {
    audio_path(data, id).map(|p| p.with_extension(format!("{n}.mp4")))
}

/// 开一段新录像
fn video_part(data: &std::path::Path, id: &str, base: f64) -> Option<crate::flvmp4::Mp4> {
    let list = audio_path(data, id)?.with_extension("video.json");
    let mut parts: Vec<Value> = std::fs::read(&list).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let n = parts.iter().filter_map(|v| v["n"].as_u64()).max().unwrap_or(0) + 1;
    let path = video_path(data, id, n)?;
    let f = std::fs::File::create(&path).map_err(|e| crate::elog!("[nuttle] 直播 {id}：录像文件建不了：{e}")).ok()?;
    parts.push(json!({ "n": n, "offset": base.round() as i64 }));
    std::fs::write(&list, json!(parts).to_string()).ok()?;
    Some(crate::flvmp4::Mp4::new(f))
}

/// 录音、录像占多大（字节）
pub fn files(data: &std::path::Path, id: &str) -> Value {
    let size = |p: Option<std::path::PathBuf>| p.and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    let video: Vec<Value> = video_parts(data, id)
        .into_iter()
        .map(|v| {
            let n = v["n"].as_u64().unwrap_or(0);
            json!({ "n": n, "offset": v["offset"], "bytes": size(video_path(data, id, n)) })
        })
        .collect();
    json!({ "audio": size(audio_path(data, id)), "video": video, "recording": lock(&REC).as_ref().is_some_and(|r| r.id == id) })
}

/// 删除选择先校验；缺省兼容旧客户端全部删除。
pub(crate) fn media_selection(kind: Option<&Value>) -> Result<(bool, bool), String> {
    match kind {
        None => Ok((true, true)),
        Some(Value::String(s)) => match s.as_str() {
            "audio" => Ok((true, false)), "video" => Ok((false, true)), "all" => Ok((true, true)),
            _ => Err("删除范围须为 audio、video 或 all".into()),
        },
        _ => Err("删除范围须为 audio、video 或 all".into()),
    }
}
pub(crate) fn remove_media(path: &std::path::Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}
/// 文字、评论、商品、总结保留；正在录的不让删。
pub fn delete_files(data: &std::path::Path, id: &str, kind: Option<&Value>) -> Result<(), String> {
    let (delete_audio, delete_video) = media_selection(kind)?;
    if lock(&REC).as_ref().is_some_and(|r| r.id == id) {
        return Err("正在记录该场直播，请先暂停再删除".into());
    }
    let audio = audio_path(data, id).ok_or("直播编号无效")?;
    if delete_video {
        let index = audio.with_extension("video.json");
        let list: Vec<Value> = match std::fs::read(&index) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| "录像分段索引损坏，未删除媒体")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.to_string()),
        };
        for v in list {
            if let Some(p) = video_path(data, id, v["n"].as_u64().unwrap_or(0)) { remove_media(&p)?; }
        }
        remove_media(&index)?;
    }
    if delete_audio { remove_media(&audio)?; }
    Ok(())
}

/// 录音文件
pub fn audio_path(data: &std::path::Path, id: &str) -> Option<std::path::PathBuf> {
    let digits = id.strip_prefix("wecom-").or_else(|| id.strip_prefix("douyin-")).unwrap_or(id);
    (!digits.is_empty() && digits.len() <= 32 && digits.chars().all(|c| c.is_ascii_digit())).then(|| data.join("media").join("live").join(format!("{id}.aac")))
}

/// 入库前整理插件发回的直播间数据：去掉会话凭证 liveCookies；GetLiveMsg 里的文字评论（type 1）摊成 comments，
/// 每条带直播编号、收到的时间（消息本身没有时间）和在录音里的位置（正在录这一场时）。identity 是 liveIdentity：3 = 主播或场控（页面上标「主播」）
pub fn shape(body: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(body) else { return body.to_string() };
    for k in ["request", "data"] {
        if let Some(o) = v[k].as_object_mut() {
            o.remove("liveCookies");
        }
    }
    if v["name"] == "GetLiveMsg" {
        let id = v["request"]["liveId"].clone();
        // 在录音里的位置：详情里点评论的时间从那里听
        let offset = id.as_str().and_then(offset);
        let comments: Vec<Value> = v["data"]["msgList"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["type"] == 1 && m["content"].as_str().is_some_and(|c| !c.trim().is_empty()))
            .map(|m| json!({ "id": m["clientMsgId"], "liveId": id, "seq": m["seq"], "nickname": m["nickname"], "username": m["username"],
                             "content": m["content"], "identity": m["finderLiveContact"]["liveIdentity"], "ts": now(), "offset": offset }))
            .collect();
        v["comments"] = json!(comments);
    }
    v.to_string()
}

/// 抖音讲解中的商品：q 用和商品卡同一套字段（product_id、title、img_urls、selling_price 分、list_id），
/// 另带已售 sold；None = 没有在讲的。只记正在录的那一场
pub fn promoting(id: &str, q: Option<&Value>) {
    let mut rec = lock(&REC);
    let Some(r) = rec.as_mut().filter(|r| r.id == id) else { return };
    let at = r.base + (now() - r.since) as f64;
    let Some(q) = q else { return close(r, at) };
    promote(r, q, at);
    if let (Some(pid), Some(n)) = (q["product_id"].as_str(), q["sold"].as_i64()) {
        let g = item(r, pid);
        // 已售每变一次记一个点 [录音位置秒, 已售]：总结里的「成交时刻」按它算每分钟卖了多少
        if g["sold"].as_i64() != Some(n) {
            if !g["sales"].is_array() { g["sales"] = json!([]); }
            g["sales"].as_array_mut().unwrap().push(json!([at.round() as i64, n]));
        }
        g["sold"] = json!(n);
    }
}

/// 正在录这一场时，此刻在录音里的位置（秒）
pub fn offset(id: &str) -> Option<i64> {
    lock(&REC).as_ref().filter(|r| r.id == id).map(|r| (r.base + (now() - r.since) as f64).round() as i64)
}

/// 插件发回的一条直播间数据（代理入库时在阻塞线程里调，调用方不能拿着库锁：这里要读库）。
/// 返回要不要存：只存正在录的那一场
pub fn seen(app: &Shared, body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return false };
    let id = v["data"]["liveInfo"]["liveId"].as_str().or(v["request"]["liveId"].as_str()).unwrap_or("").to_string();
    if audio_path(&app.data, &id).is_none() {
        return false;
    }
    let recording = || lock(&REC).as_ref().is_some_and(|r| r.id == id);
    // 离开直播间：直播页关掉时插件发的 Leave——马上停，不等 20 秒没消息。微信里关直播窗口不发（实测），浏览器里关标签页会发
    if v["name"] == "Leave" {
        let rec = recording();
        lock(&ROOMS).entry(id.clone()).or_default().seen = 0;
        if lock(&HERE).as_ref().is_some_and(|h| h.id == id) {
            *lock(&HERE) = None;
        }
        stop(Some(&id));
        crate::slog!("[nuttle] 直播 {id}：直播页关掉了");
        return rec;
    }
    // 别的直播接口只有名字（插件找退出时调了哪个接口用）：不算「人还在」，在录时存下来看
    if v["other"] == true {
        return recording();
    }
    {
        let mut rooms = lock(&ROOMS);
        let r = rooms.entry(id.clone()).or_default();
        r.seen = now();
        let d = &v["data"];
        r.online_max = r.online_max.max(d["curParticipantCount"].as_i64().unwrap_or(0));
        if let Some(l) = d["curLikeCnt"].as_i64().or(d["liveInfo"]["likeCnt"].as_i64()) {
            r.likes = l;
        }
    }
    let join = v["name"] == "JoinLive";
    if let Some(viewers) = v["data"]["curParticipantCount"].as_i64().filter(|n| *n>=0) {
        if let Some(rec) = lock(&REC).as_mut().filter(|r| r.id==id && !r.stop.load(Ordering::Relaxed)) {
            let position = (rec.base + (now()-rec.since).max(0) as f64).round() as i64;
            let best = rec.audience.entry(position / 60).or_insert((position, viewers));
            if viewers > best.1 { *best = (position, viewers); }
        }
    }
    if join {
        if let Some(h) = here(app, &id, &v) {
            let fresh = lock(&HERE).as_ref().is_none_or(|o| o.id != id);
            // 离开没发 Leave（抖音退出直播间只是弹幕连接断了）、20 秒没消息停了，人又进来：同一场的 JoinLive 也按「回来了」接着录
            let back = !fresh && lock(&HERE).as_ref().is_some_and(|o| o.auto > now());
            if fresh {
                // 进了别的直播间：正在录的那场停掉
                if let Some(r) = lock(&REC).as_ref().filter(|r| r.id != id) {
                    r.stop.store(true, Ordering::Relaxed);
                }
                notify(app, &h.info.anchor, h.resume, h.resume && !h.paused);
            }
            *lock(&HERE) = Some(h.clone());
            if fresh || back {
                auto_resume(app, &h);
            }
        }
    } else if lock(&HERE).is_none() && lock(&REC).is_none() && lock(&LOOKED).insert(id.clone()) {
        // 囤囤鼠中途重启过：这个直播间录过的话 JoinLive 入了库（拉流地址带签名，约一天有效），侧栏出「继续记录」
        let path = crate::store::split_url(&format!("{}JoinLive", base(&id))).1;
        if let Some(h) = latest(app, &path, &id).and_then(|j| here(app, &id, &j)) {
            *lock(&HERE) = Some(h.clone());
            auto_resume(app, &h);
        }
    }
    // 没消息停了、消息又回来了（网卡了一下，人没走）：自己接着录
    if !join && lock(&REC).is_none() {
        let back = lock(&HERE).as_mut().filter(|h| h.id == id && h.auto > now()).map(|h| {
            h.auto = 0;
            h.clone()
        });
        if let Some(h) = back {
            crate::slog!("[nuttle] 直播 {id}：消息又来了，接着记录");
            start(app, h);
        }
    }
    if v["name"] == "FinderLiveGetShopShelf" {
        if let Some(h) = lock(&HERE).as_mut().filter(|h| h.id == id) {
            h.shelf = Some(v.clone());
        }
    }
    match lock(&REC).as_mut().filter(|r| r.id == id) {
        Some(r) => {
            goods(r, &v);
            true
        }
        None => false,
    }
}

/// 从 JoinLive 认出一个直播间（没有拉流地址就录不了，不算）
fn here(app: &Shared, id: &str, join: &Value) -> Option<Here> {
    let stream = join["data"]["liveInfo"]["streamUrl"].as_str().filter(|s| !s.is_empty())?.to_string();
    let title = join["data"]["liveDescription"].as_str().unwrap_or("").to_string();
    // 主播名、封面在官方「微信视频号」插件的上报里（event live-stream）
    let ev = latest(app, "/res-downloader/wechat", id).unwrap_or(Value::Null);
    let meta = if platform(id) == "weixin" { &ev } else { join };
    let info = Info { title, anchor: meta["author"].as_str().unwrap_or("").to_string(), cover: meta["coverUrl"].as_str().unwrap_or("").to_string() };
    let old: Option<Value> = app.db().query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id, platform(id)], |r| r.get::<_, String>(0)).ok().and_then(|d| serde_json::from_str(&d).ok());
    Some(Here { id: id.to_string(), stream, info, join: join.clone(), resume: old.is_some(), paused: paused(&app.data, id), shelf: None, auto: 0 })
}

/// base64 里的 JSON（直播间消息的 payload、商品信息都这样包着）
fn b64json(v: &Value) -> Value {
    use base64::Engine;
    v.as_str()
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

/// 讲解中的商品、下单。时间是录音里的位置
fn goods(r: &mut Rec, v: &Value) {
    let at = r.base + (now() - r.since) as f64;
    if v["name"] == "FinderLiveGetShopShelf" {
        return shelf(r, v, at);
    }
    for m in v["data"]["appMsgList"].as_array().into_iter().flatten() {
        if !r.msgs.insert(m["clientMsgId"].as_str().unwrap_or("").to_string()) {
            continue;
        }
        let p = b64json(&m["payload"]);
        match m["msgType"].as_i64() {
            // 商品卡：讲解开始 / 结束
            Some(20051) if p["type"] == 5 => {
                if p["cancel"] == 1 {
                    close(r, at);
                } else {
                    promote(r, &b64json(&p["promote_info_buffer"]), at);
                }
            }
            // 「XX 下单了 N号商品」
            Some(20113) => {
                let Some(pid) = p["product_id"].as_str().filter(|s| !s.is_empty()) else { continue };
                let info = r.shelf.get(pid).cloned();
                let g = item(r, pid);
                g["orders"] = json!(g["orders"].as_i64().unwrap_or(0) + 1);
                if p["list_id"].as_i64().is_some() {
                    g["list_no"] = p["list_id"].clone();
                }
                if let Some(q) = info {
                    fill(g, &q);
                }
            }
            _ => {}
        }
    }
}

/// 商品架：补上架序号；还没有讲解记录时，架上标着「讲解中」的就是正在讲的（人中途进来、或开始记录前就在讲）
fn shelf(r: &mut Rec, v: &Value, at: f64) {
    let resp = b64json(&v["data"]["respdata"]);
    for it in resp["item_list"].as_array().into_iter().flatten() {
        let q = b64json(&it["ext_info"]);
        let Some(pid) = q["product_id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else { continue };
        if let Some(g) = r.products.iter_mut().find(|g| g["id"] == pid.as_str()) {
            fill(g, &q);
        }
        let open = r.products.iter().any(|g| g["spans"].as_array().and_then(|s| s.last()).is_some_and(|s| s[1].is_null()));
        if q["is_promoting"] == 1 && !open {
            promote(r, &q, at);
        }
        r.shelf.insert(pid, q);
    }
}

fn item<'a>(r: &'a mut Rec, pid: &str) -> &'a mut Value {
    let i = match r.products.iter().position(|g| g["id"] == pid) {
        Some(i) => i,
        None => {
            r.products.push(json!({ "id": pid, "orders": 0, "spans": [] }));
            r.products.len() - 1
        }
    };
    &mut r.products[i]
}

/// 商品信息（商品卡与商品架同一套字段，价格单位是分）
fn fill(g: &mut Value, q: &Value) {
    if let Some(t) = q["title"].as_str().filter(|t| !t.is_empty()) {
        g["title"] = json!(t);
    }
    if let Some(u) = q["img_urls"][0].as_str() {
        g["img"] = json!(u);
    }
    for (k, f) in [("price", "selling_price"), ("market_price", "market_price")] {
        if let Some(n) = q[f].as_f64().filter(|n| *n > 0.0) {
            g[k] = json!(n / 100.0);
        }
    }
    if q["list_id"].as_i64().is_some() {
        g["list_no"] = q["list_id"].clone();
    }
}

/// 开始讲这件：别的在讲的结束；同一件刚结束 15 秒内又推（主播重推一次商品卡）算接着讲
fn promote(r: &mut Rec, q: &Value, at: f64) {
    let Some(pid) = q["product_id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else { return };
    for g in r.products.iter_mut().filter(|g| g["id"] != pid.as_str()) {
        end_span(g, at);
    }
    let at = at.round() as i64;
    let g = item(r, &pid);
    fill(g, q);
    let Some(spans) = g["spans"].as_array_mut() else { return };
    match spans.last_mut() {
        Some(s) if s[1].is_null() => {}
        Some(s) if s[1].as_i64().is_some_and(|e| at - e <= 15) => s[1] = Value::Null,
        _ => spans.push(json!([at, null])),
    }
}

/// 讲解结束（商品卡收起、暂停 / 停止记录）
fn close(r: &mut Rec, at: f64) {
    for g in r.products.iter_mut() {
        end_span(g, at);
    }
}

fn end_span(g: &mut Value, at: f64) {
    if let Some(s) = g["spans"].as_array_mut().and_then(|s| s.last_mut()).filter(|s| s[1].is_null()) {
        s[1] = json!(at.round() as i64);
    }
}

/// 某路径下带这个直播编号的最近一条原始记录（6 小时内）
fn latest(app: &Shared, path: &str, id: &str) -> Option<Value> {
    let db = app.db();
    db.query_row(
        "SELECT body FROM raw WHERE path = ?1 AND ts > ?2 AND body LIKE ?3 ORDER BY ts DESC LIMIT 1",
        rusqlite::params![path, now() - 6 * 3600, format!("%{id}%")],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|b| serde_json::from_str(&b).ok())
}

#[derive(Clone)]
struct Info {
    title: String,
    anchor: String,
    cover: String,
}

fn start(app: &Shared, h: Here) {
    let Here { id, stream, info, shelf: first, .. } = h;
    *lock(&ERROR) = None;
    if let Some(p) = audio_path(&app.data, &id) {
        let _ = std::fs::remove_file(p.with_extension("paused")); // 没有就算了
    }
    // 接着这一场已录的往后：口播、商品的位置从已录时长算起
    let old: Value = {
        let db = app.db();
        db.query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id.as_str(), platform(&id)], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or(Value::Null)
    };
    let base = old["audio_secs"].as_f64().unwrap_or(0.0);
    let products = old["products"].as_array().cloned().unwrap_or_default();
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut rec = lock(&REC);
        // 同时只录一场：旧的那场停掉
        if let Some(old) = rec.take() {
            old.stop.store(true, Ordering::Relaxed);
        }
        let mut r = Rec { audience: Default::default(), id: id.clone(), anchor: info.anchor.clone(), since: now(), base, stop: flag.clone(), products, shelf: HashMap::new(), msgs: HashSet::new() };
        if let Some(v) = first {
            shelf(&mut r, &v, base);
        }
        *rec = Some(r);
    }
    let app = app.clone();
    tokio::spawn(async move {
        crate::slog!("[nuttle] 直播 {id}：开始记录");
        let mut offset = base;
        let mut attempts = 0;
        let r = loop {
            let began = std::time::Instant::now();
            let result = record(&app, &id, &stream, &info, offset, &flag).await;
            // 流断了自己重连（中间断了都自动继续）：各平台一样；连上后稳定记了一分钟以上，重连次数重新算
            if began.elapsed().as_secs() >= 60 { attempts = 0; }
            if flag.load(Ordering::Relaxed) || gone(&id) || attempts >= 3 { break result; }
            attempts += 1;
            crate::slog!("[nuttle] 直播 {id}：流断开，准备第 {attempts} 次重连");
            tokio::time::sleep(std::time::Duration::from_secs(2 * attempts)).await;
            if flag.load(Ordering::Relaxed) || gone(&id) { break result; }
            offset = app.db().query_row("SELECT CAST(json_extract(data,'$.audio_secs') AS REAL) FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id.as_str(), platform(&id)], |r| r.get(0)).unwrap_or(offset);
            if let Some(r) = lock(&REC).as_mut().filter(|r| Arc::ptr_eq(&r.stop, &flag)) { r.base = offset; r.since = now(); }
        };
        {
            let mut rec = lock(&REC);
            if rec.as_ref().is_some_and(|r| Arc::ptr_eq(&r.stop, &flag)) {
                *rec = None;
            }
        }
        // 不是人点的暂停、是没消息了：一段时间内消息又回来就自己接上
        if !flag.load(Ordering::Relaxed) && gone(&id) {
            if let Some(h) = lock(&HERE).as_mut().filter(|h| h.id == id) {
                h.auto = now() + AUTO;
                h.resume = true;
            }
        }
        match r {
            Ok(()) => crate::slog!("[nuttle] 直播 {id}：停止记录"),
            Err(e) => {
                *lock(&ERROR) = Some((id.clone(), e.clone()));
                crate::elog!("[nuttle] 直播 {id}：记录出错，停了：{e}");
            }
        }
    });
}

/// 进了直播间弹系统通知：新直播要记就去侧栏点「开始记录」（不点什么都不存）；之前记过的已自动接着记（auto）
fn notify(app: &Shared, anchor: &str, resume: bool, auto: bool) {
    let en = crate::store::setting(&app.db(), "ui_lang", "zh") == "en";
    let who = if anchor.is_empty() { String::new() } else if en { format!("“{anchor}” ") } else { format!("「{anchor}」") };
    let (title, body) = match (en, resume) {
        (true, true) if auto => ("Live stream detected".to_string(), format!("{who}— recorded before, resumed recording automatically")),
        (false, true) if auto => ("发现直播".to_string(), format!("{who}之前记过，已自动接着记录")),
        (true, false) => ("Live stream detected".to_string(), format!("{who}— click “Start recording” in the Nuttle sidebar to record it")),
        (true, true) => ("Live stream detected".to_string(), format!("{who}— click “Resume recording” in the Nuttle sidebar to continue")),
        (false, false) => ("发现直播".to_string(), format!("{who}要记录的话，在囤囤鼠侧栏点「开始记录」")),
        (false, true) => ("发现直播".to_string(), format!("{who}之前记过，在囤囤鼠侧栏点「继续记录」接着记")),
    };
    if let Err(e) = crate::win::notify(title, body) {
        crate::elog!("[nuttle] 直播通知没弹出来：{e}");
    }
}

fn remember_audience(db: &Connection, id: &str, position: i64, viewers: i64) -> rusqlite::Result<()> {
    if position < 0 || viewers < 0 { return Ok(()) }
    db.execute(
        "INSERT INTO live_audience(platform,live_id,minute,position,viewers) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(platform,live_id,minute) DO UPDATE SET position=excluded.position,viewers=excluded.viewers
         WHERE excluded.viewers>live_audience.viewers OR
              (excluded.viewers=live_audience.viewers AND excluded.position<live_audience.position)",
        rusqlite::params![platform(id),id,position/60,position,viewers],
    )?;
    Ok(())
}

fn audience(db: &Connection, id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut q = db.prepare("SELECT position,viewers FROM live_audience WHERE platform=?1 AND live_id=?2 ORDER BY minute")?;
    let rows = q.query_map(rusqlite::params![platform(id),id], |r| {
        Ok(json!({"offset":r.get::<_,i64>(0)?, "viewers":r.get::<_,i64>(1)?}))
    })?;
    rows.collect()
}

/// 这一场的汇总（一场一条）。开始时间、录音时长接着库里已有的那条往后记（同一场退出再进）
fn session(app: &Shared, id: &str, info: &Info, audio_secs: f64, recording: bool) {
    let db = app.db();
    let old: Value = db
        .query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id, platform(id)], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(Value::Null);
    let room = lock(&ROOMS).get(id).cloned().unwrap_or_default();
    // 停了的时候还在讲的那件，讲到录音结尾为止
    let mut pending = Default::default();
    let products = lock(&REC).as_mut().filter(|r| r.id == id).map(|r| {
        pending = std::mem::take(&mut r.audience);
        if !recording {
            close(r, audio_secs);
        }
        json!(r.products)
    });
    let pick = |new: &str, k: &str| if new.is_empty() { old[k].as_str().unwrap_or("").to_string() } else { new.to_string() };
    let body = json!({
        "liveId": id, "title": pick(&info.title, "title"), "anchor": pick(&info.anchor, "author"), "cover": pick(&info.cover, "cover"),
        "start": old["start"].as_i64().unwrap_or(now()), "end": now(),
        "online_max": room.online_max.max(old["online_max"].as_i64().unwrap_or(0)), "likes": room.likes.max(old["likes"].as_i64().unwrap_or(0)),
        "audio_secs": audio_secs.round() as i64, "recording": recording, "products": products.unwrap_or_else(|| old["products"].clone()),
    })
    .to_string();
    if let Err(e) = crate::store::ingest_batch(&db, &[json!({ "url": format!("{}Session", base(id)), "body": body, "ts": now(), "source": "live" })]) {
        crate::elog!("[nuttle] 直播汇总入库失败: {e}");
    } else {
        for (_, (position, viewers)) in pending {
            if let Err(e) = remember_audience(&db, id, position, viewers) {
                crate::elog!("[nuttle] 保存在线人数失败: {e}");
            }
        }
    }
}

fn gone(id: &str) -> bool {
    if platform(id) == "wechat-miniapp" { return !crate::wecom_live::present(id); }
    lock(&ROOMS).get(id).is_none_or(|r| now() - r.seen > GONE)
}

async fn record(app: &Shared, id: &str, url: &str, info: &Info, base: f64, stop: &AtomicBool) -> Result<(), String> {
    // 录音文件追加（ADTS 一帧一帧，接起来照样能播）
    let path = audio_path(&app.data, id).ok_or("直播编号无效")?;
    std::fs::create_dir_all(path.parent().unwrap_or(&app.data)).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    session(app, id, info, base, true);
    let mut flv = Flv::default();
    VIDEO.store(video_enabled(&app.db()), Ordering::Relaxed);
    let mut mp4 = None;
    let mut pcm: Vec<i16> = vec![];
    // 这一次进来以后已经转过的样本数
    let mut done = 0usize;
    let mut live = streaming(app, id, base).await;
    let r = pull(app, id, url, info, stop, base, &mut file, &mut flv, &mut mp4, &mut pcm, &mut done, live.as_ref().map(|l| &l.0)).await;
    if let Some(m) = mp4.as_mut() {
        if let Err(e) = m.finish() {
            crate::elog!("[nuttle] 直播 {id}：录像收尾失败：{e}");
        }
    }
    // 实时那一路收尾：剩下的半句、没满的这一分钟也入库
    if let Some((tx, h)) = live.take() {
        drop(tx);
        let _ = tokio::task::spawn_blocking(move || h.join()).await;
        // 录完放掉模型（Windows 实测约 250 MB），下次进直播间再载入，多等几秒
        crate::asr_local::release_online();
    }
    session(app, id, info, base + ((done + pcm.len()) / RATE) as f64, false);
    r
}

type LiveAsr = (std::sync::mpsc::Sender<Vec<i16>>, std::thread::JoinHandle<()>);

/// 选的是本机流式模型就起实时那一路（独立线程，收 16k 音频）；别的模型、或加载失败，返回 None 照旧每分钟整段转
async fn streaming(app: &Shared, id: &str, base: f64) -> Option<LiveAsr> {
    let asr = crate::llm::live_asr_config(&app.db(), &app.data).filter(|a| a.local.is_some() && a.model == "xasr")?;
    let (data, hw) = (app.data.clone(), asr.hotwords.clone());
    let mut st = match tokio::task::spawn_blocking(move || crate::asr_local::Streaming::new(&data, "xasr", &hw)).await.map_err(|e| e.to_string()).and_then(|r| r) {
        Ok(st) => st,
        Err(e) => {
            crate::elog!("[nuttle] 直播 {id}：实时转写起不来，改为每分钟整段转：{e}");
            return None;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<Vec<i16>>();
    let (app, id, t0) = (app.clone(), id.to_string(), now());
    // 起名：崩溃报告里能直接认出是这条线程（一次 abort 只能靠排除法猜）
    let h = std::thread::Builder::new().name("live-asr".into()).spawn(move || {
        // 当前这一分钟：第几分钟（从这次进来算）、已说完的句子
        let mut cur: Option<(i64, Vec<String>)> = None;
        let put = |m: i64, sents: &[String]| speech(&app, &id, t0 + m * CHUNK as i64, CHUNK, base + (m * CHUNK as i64) as f64, &sents.concat());
        let take = |sents: Vec<(f64, f64, String)>, cur: &mut Option<(i64, Vec<String>)>| {
            for (a, _, t) in sents {
                let m = (a / CHUNK as f64) as i64;
                if let Some((cm, cs)) = cur.take_if(|c| c.0 != m) {
                    put(cm, &cs);
                }
                cur.get_or_insert((m, vec![])).1.push(t);
            }
        };
        let mut shown = std::time::Instant::now();
        while let Ok(first) = rx.recv() {
            // 每喂一块就更新半句：原来积压的喂完才更新，转写跟不上（机器忙）时积压永远喂不完，
            // 界面的半句停在几分钟前不动，后面的分钟却照常入库（真机直播，停在 00:03:00）
            for pcm in std::iter::once(first).chain(rx.try_iter()) {
                let sents = st.feed(&pcm);
                let done = !sents.is_empty();
                take(sents, &mut cur);
                // 半句要做热词同音纠正（60 个热词、近百字，开发版实测一次 30 ms），直播流一秒几十块、块块都算，
                // 转写被拖成实时的三四分之一（抖音直播实测）：半句最多半秒算一次，界面本来 3 秒才刷
                if !done && shown.elapsed() < std::time::Duration::from_millis(500) { continue; }
                shown = std::time::Instant::now();
                let m = cur.as_ref().map_or((st.at() / CHUNK as f64) as i64, |c| c.0);
                let text = cur.as_ref().map(|c| c.1.concat()).unwrap_or_default();
                *lock(&TAIL) = Some(json!({ "offset": base + (m * CHUNK as i64) as f64, "text": text, "partial": st.partial() }));
            }
        }
        take(st.finish(), &mut cur);
        if let Some((m, sents)) = cur {
            put(m, &sents);
        }
        *lock(&TAIL) = None;
    });
    let h = h.map_err(|e| crate::elog!("[nuttle] 直播：实时转写线程起不来，改为每分钟整段转：{e}")).ok()?;
    Some((tx, h))
}

#[allow(clippy::too_many_arguments)]
async fn pull(
    app: &Shared, id: &str, url: &str, info: &Info, stop: &AtomicBool, base: f64, file: &mut std::fs::File, flv: &mut Flv, mp4: &mut Option<crate::flvmp4::Mp4>, pcm: &mut Vec<i16>, done: &mut usize,
    live: Option<&std::sync::mpsc::Sender<Vec<i16>>>,
) -> Result<(), String> {
    // 拉流地址不在采集范围里，不绕自己的代理
    let client = reqwest::Client::builder().no_proxy().connect_timeout(std::time::Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let request = tokio::time::timeout(std::time::Duration::from_secs(15), client.get(url).send());
    tokio::pin!(request);
    let mut res = loop {
        tokio::select! {
            result = &mut request => break result.map_err(|_| "直播连接超时".to_string())?.map_err(|e| e.without_url().to_string())?,
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                if gone(id) || stop.load(Ordering::Relaxed) { return Ok(()); }
            }
        }
    };
    if !res.status().is_success() {
        return Err(format!("拉流地址返回 {}", res.status().as_u16()));
    }
    let mut start = now();
    // 录像写失败过：这次记录不再开
    let mut broken = false;
    loop {
        // 画面开关：开了就从录音的这个位置起开一段录像；关了就收尾
        let want = VIDEO.load(Ordering::Relaxed) && !broken;
        if want && mp4.is_none() {
            *mp4 = video_part(&app.data, id, base + (*done + pcm.len()) as f64 / RATE as f64);
            broken = mp4.is_none();
            if let Some(m) = mp4.as_mut() {
                broken = flv.cfg.iter().try_for_each(|(k, ts, d)| m.tag(*k, *ts, d)).is_err();
            }
        } else if !want {
            if let Some(mut m) = mp4.take() {
                if let Err(e) = m.finish() {
                    crate::elog!("[nuttle] 直播 {id}：录像收尾失败：{e}");
                }
            }
        }
        flv.keep = mp4.is_some();
        if !flv.keep {
            flv.tags.clear();
        }
        let read = res.chunk();
        tokio::pin!(read);
        let timeout = tokio::time::sleep(std::time::Duration::from_secs(30));
        tokio::pin!(timeout);
        let chunk = loop {
            tokio::select! {
                value = &mut read => break value.map_err(|e| e.without_url().to_string())?,
                _ = &mut timeout => return Err("30 秒未收到直播数据".into()),
                _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                    if gone(id) || stop.load(Ordering::Relaxed) { break None; }
                }
            }
        };
        let end = chunk.is_none() || gone(id) || stop.load(Ordering::Relaxed);
        if let Some(c) = chunk {
            let mut aac = vec![];
            flv.feed(&c, pcm, &mut aac)?;
            file.write_all(&aac).map_err(|e| e.to_string())?;
            // 录像写失败（磁盘满等）只停录像，录音照常
            if let Some(m) = mp4.as_mut() {
                if let Err(e) = flv.tags.drain(..).try_for_each(|(k, ts, d)| m.tag(k, ts, &d)) {
                    crate::elog!("[nuttle] 直播 {id}：录像写不下去，只录声音：{e}");
                    *mp4 = None;
                    broken = true;
                }
            }
        }
        // 实时：收到就喂，汇总的录音时长每分钟更一次
        if let Some(tx) = live {
            let minute = *done / (CHUNK * RATE);
            *done += pcm.len();
            if tx.send(std::mem::take(pcm)).is_err() {
                return Err("实时转写那一路停了".into());
            }
            if *done / (CHUNK * RATE) != minute || end {
                session(app, id, info, base + (*done / RATE) as f64, !end);
            }
            if end {
                return Ok(());
            }
            continue;
        }
        // 满一分钟、或结束时剩下的够 5 秒，转一段；转写另起任务，不耽误继续收
        if pcm.len() >= CHUNK * RATE || (end && pcm.len() >= 5 * RATE) {
            let (secs, at, offset) = (pcm.len() / RATE, start, base + (*done / RATE) as f64);
            *done += pcm.len();
            start = now();
            transcribe(app, id, crate::silk::wav(&std::mem::take(pcm)), at, secs, offset);
            session(app, id, info, base + (*done / RATE) as f64, !end);
        }
        if end {
            return Ok(());
        }
    }
}

/// 一段口播转文字（另起任务）。没设语音转写就只留录音
fn transcribe(app: &Shared, id: &str, wav: Vec<u8>, at: i64, secs: usize, offset: f64) {
    let Some(asr) = crate::llm::live_asr_config(&app.db(), &app.data) else { return };
    let (app, id) = (app.clone(), id.to_string());
    tokio::spawn(async move {
        match crate::llm::transcribe(&asr, &wav).await {
            Ok((text, _)) if !text.trim().is_empty() => speech(&app, &id, at, secs, offset, text.trim()),
            Ok(_) => {}
            Err(e) => crate::elog!("[nuttle] 直播 {id}：一段口播转写失败：{e}"),
        }
    });
}

/// 一段口播入库（卡 weixin/live-speech）
fn speech(app: &Shared, id: &str, at: i64, secs: usize, offset: f64, text: &str) {
    let body = json!({ "name": "Speech", "liveId": id, "start": at, "secs": secs, "offset": offset.round() as i64, "text": text, "origin":"live" }).to_string();
    let rec = json!({ "url": format!("{}Speech", base(id)), "body": body, "ts": now(), "source": "live-asr" });
    if let Err(e) = crate::store::ingest_batch(&app.db(), &[rec]) {
        crate::elog!("[nuttle] 直播口播入库失败: {e}");
    }
}

pub(crate) fn replay_speech(app:&Shared,id:&str,at:i64,secs:usize,offset:f64,text:&str)->Result<(),String> {
    let body=json!({"name":"Speech","liveId":id,"start":at,"secs":secs,"offset":offset.round() as i64,"text":text,"origin":"replay"});
    crate::store::ingest_batch(&app.db(),&[json!({"url":format!("{}Speech",base(id)),"body":body.to_string(),"ts":now(),"source":"replay-asr"})]).map(|_|()).map_err(|e|e.to_string())
}

/// 一场直播的总结：口播（按时间）+ 主播 / 场控打的字 + 观众评论，交给设置里的对话模型。存在录音旁边（`<编号>.summary.md`）
pub async fn summarize(app: &Shared, id: &str) -> Result<String, String> {
    let path = audio_path(&app.data, id).ok_or("直播编号无效")?.with_extension("summary.md");
    let (cfg, input) = {
        let db = app.db();
        let cfg = crate::llm::config(&db)?;
        let prefer_replay:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM entities WHERE platform='wechat-miniapp' AND kind='live_speech' AND json_extract(data,'$.live_id')=?1 AND json_extract(data,'$.origin')='replay')",[id],|r|r.get(0)).unwrap_or(false);
        let rows = |kind: &str, order: &str| -> Vec<Value> {
            let sql = format!("SELECT data FROM entities WHERE platform=?3 AND kind=?1 AND json_extract(data, '$.live_id') = ?2 AND (?4=0 OR kind!='live_speech' OR json_extract(data,'$.origin')='replay') ORDER BY CAST(json_extract(data, '$.{order}') AS INTEGER)");
            db.prepare(&sql)
                .and_then(|mut s| s.query_map(rusqlite::params![kind, id, platform(id),prefer_replay], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>())
                .unwrap_or_default()
                .iter()
                .filter_map(|d| serde_json::from_str(d).ok())
                .collect()
        };
        let speech = rows("live_speech", "create_time");
        let comments = rows("live_comment", "seq");
        if speech.is_empty() && comments.is_empty() {
            return Err("该场直播尚无口播和评论".into());
        }
        let live: Value = db
            .query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id, platform(id)], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or(Value::Null);
        let mut s = String::new();
        if let Some(ps) = live["products"].as_array().filter(|p| !p.is_empty()) {
            s += "【商品（直播间商品卡的记录：讲解时段是录音里的位置，标题、价格、上架序号是平台给的，比口播准）】\n";
            for p in ps {
                let spans: Vec<String> = p["spans"].as_array().into_iter().flatten()
                    .map(|x| format!("{}–{}", clock(x[0].as_f64().unwrap_or(0.0)), x[1].as_f64().map_or("结束".into(), clock)))
                    .collect();
                let n = |k: &str, pre: &str, post: &str| p[k].as_f64().map_or(String::new(), |x| format!(" {pre}{x}{post}"));
                let when = if spans.is_empty() { "[没讲解过]".to_string() } else { format!("[{}]", spans.join("、")) };
                // 下单次数只有视频号给（抖音一直是 0），是 0 不写，免得总结里整列「0」
                let orders = p["orders"].as_i64().filter(|n| *n > 0).map_or(String::new(), |n| format!(" 下单 {n} 次"));
                s += &format!("{when}{} {}{}{}{orders}{}\n", n("list_no", "", "号"), p["title"].as_str().unwrap_or(""), n("price", "直播价 ¥", ""), n("market_price", "原价 ¥", ""), n("sold", "，链接累计已售 ", ""));
            }
            s += "\n";
        }
        // 成交（抖音讲解中的商品才有已售）：每分钟各商品卖了多少，录音位置对齐口播和评论；带这一分钟的评论数、进场数和全场平均，好比「平时」
        let mo = moments(&db, id);
        let minutes = mo["minutes"].as_array().cloned().unwrap_or_default();
        let names: Vec<String> = mo["products"].as_array().into_iter().flatten().map(|p| p["title"].as_str().unwrap_or("").chars().take(24).collect()).collect();
        let per: HashMap<i64, (i64, i64)> = minutes.iter().map(|m| (m["m"].as_i64().unwrap_or(0), (m["comments"].as_i64().unwrap_or(0), m["arrivals"].as_i64().unwrap_or(0)))).collect();
        if minutes.iter().any(|m| m["sold"].as_array().is_some_and(|a| !a.is_empty())) {
            let n = minutes.len().max(1) as i64;
            let (tc, ta) = per.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            s += "【成交（讲解中的商品每分钟卖出件数，按录音位置；只看得到正在讲解的那件；括号里是这一分钟的评论数、进场数）】\n";
            s += &format!("全场平均每分钟：评论 {} · 进场 {}\n", tc / n, ta / n);
            // 每件录制期间一共卖了多少（含没在讲时陆续付款的），下面每分钟的只是其中能对到分钟的部分
            s += "录制期间各商品卖出（已售从开录时涨到结束时）：";
            s += &mo["products"].as_array().into_iter().flatten().map(|p| format!("{} {} 件（{}→{}）", p["title"].as_str().unwrap_or("").chars().take(24).collect::<String>(), p["sold"], p["from"], p["to"])).collect::<Vec<_>>().join("；");
            s += "\n";
            for m in minutes.iter().filter(|m| m["sold"].as_array().is_some_and(|a| !a.is_empty())) {
                let v: Vec<String> = m["sold"].as_array().into_iter().flatten().map(|x| format!("{} +{}", names.get(x[0].as_u64().unwrap_or(0) as usize).map_or("", |n| n), x[1])).collect();
                let (c, a) = per.get(&m["m"].as_i64().unwrap_or(0)).copied().unwrap_or_default();
                s += &format!("[{}] {}（评论 {c} · 进场 {a}）\n", clock((m["m"].as_i64().unwrap_or(0) * 60) as f64), v.join("；"));
            }
            // 成交高峰由程序挑（模型自己挑会漏掉真正的高峰，实测把 396 件那段漏了）：卖得最多那分钟的主卖商品，
            // 前后连着在卖的分钟并进来（最多各 4 分钟），挑过的前后 8 分钟不再挑，取 3 段，按件数排
            let at: HashMap<i64, &Value> = minutes.iter().map(|m| (m["m"].as_i64().unwrap_or(0), m)).collect();
            let of = |m: i64, p: u64| at.get(&m).and_then(|x| x["sold"].as_array()).into_iter().flatten().filter(|x| x[0].as_u64() == Some(p)).map(|x| x[1].as_i64().unwrap_or(0)).sum::<i64>();
            let mut used: Vec<(i64, i64)> = vec![];
            let mut peaks: Vec<(i64, i64, u64, i64)> = vec![];
            for _ in 0..3 {
                let free = |m: i64| !used.iter().any(|&(a, b)| m >= a && m <= b);
                let Some(best) = minutes.iter().filter(|m| free(m["m"].as_i64().unwrap_or(0))).max_by_key(|m| m["sold"].as_array().into_iter().flatten().map(|x| x[1].as_i64().unwrap_or(0)).sum::<i64>()) else { break };
                let Some(top) = best["sold"].as_array().and_then(|a| a.iter().max_by_key(|x| x[1].as_i64().unwrap_or(0))) else { break };
                let (m0, p) = (best["m"].as_i64().unwrap_or(0), top[0].as_u64().unwrap_or(0));
                let (mut a, mut b) = (m0, m0);
                while m0 - a < 4 && of(a - 1, p) > 0 && free(a - 1) { a -= 1 }
                while b - m0 < 4 && of(b + 1, p) > 0 && free(b + 1) { b += 1 }
                peaks.push((a, b, p, (a..=b).map(|m| of(m, p)).sum()));
                used.push((a - 8, b + 8));
            }
            peaks.sort_by_key(|x| std::cmp::Reverse(x.3));
            s += "\n【成交高峰（waves 就写这几段，from / to 用这里的时间，顺序照抄）】\n";
            for (a, b, p, k) in &peaks {
                s += &format!("[{}–{}] {} {k} 件\n", clock((a * 60) as f64), clock(((b + 1) * 60) as f64), names.get(*p as usize).map_or("", |n| n));
            }
            s += "\n";
        }
        // 评论按分钟分组（有录音位置的）；同一分钟里一样的话并成一条标 ×n（一键评论、扣 1 刷屏）
        let secs = secs(&live).unwrap_or(i64::MAX / 2);   // 个别评论的录音位置是错的（比整场还长），不分组
        let mut groups: Vec<(Option<i64>, Vec<(String, String, usize)>)> = vec![];
        for c in &comments {
            let who = if c["identity"] == 3 { "主播".to_string() } else { c["nickname"].as_str().unwrap_or("").to_string() };
            let (m, t) = (c["offset"].as_i64().filter(|&o| o >= 0 && o <= secs + 600).map(|o| o / 60), c["content"].as_str().unwrap_or("").to_string());
            if groups.last().map(|g| g.0) != Some(m) {
                groups.push((m, vec![]));
            }
            let buf = &mut groups.last_mut().expect("刚放进去").1;
            match buf.iter_mut().find(|b| b.1 == t && (b.0 == "主播") == (who == "主播")) {
                Some(b) => b.2 += 1,
                None => buf.push((who, t, 1)),
            }
        }
        // 每分钟最多列 k 条（重复多的、主播打的先留）；主播打的字全留
        let render = |k: usize| -> String {
            let mut o = String::new();
            for (m, b) in &groups {
                if let Some(m) = m {
                    o += &format!("[{}] 评论 {} · 进场 {}\n", clock((m * 60) as f64), b.iter().map(|x| x.2).sum::<usize>(), per.get(m).map_or(0, |p| p.1));
                }
                let mut v: Vec<&(String, String, usize)> = b.iter().collect();
                if v.len() > k {
                    v.sort_by_key(|x| (x.0 != "主播", std::cmp::Reverse(x.2)));
                    v.truncate(k);
                }
                for (who, t, n) in v {
                    o += &if *n > 1 { format!("{who}：{t} ×{n}\n") } else { format!("{who}：{t}\n") };
                }
            }
            o
        };
        // 口播与评论各给一份额度：两三个小时的口播就能占满 6 万字，原来评论整段被截掉、总结说「没有评论」。
        // 评论最多 1.8 万字，超了每分钟少列几条（从 30 条往下减），口播用剩下的
        const ALL: usize = 60000;
        let mut cm = render(usize::MAX);
        let cm_room = cm.chars().count().min(18000);
        // 口播超了额度：成交高峰前 6 分钟到后 1 分钟（卖得最多那分钟的 1/3 以上算高峰）整段留，别的分钟平均截短——
        // 原来从尾巴截，两个半小时的场次 1:33 以后整段没了
        let tot = |m: &Value| m["sold"].as_array().into_iter().flatten().map(|x| x[1].as_i64().unwrap_or(0)).sum::<i64>();
        let mx = minutes.iter().map(tot).max().unwrap_or(0);
        let hot: std::collections::HashSet<i64> = minutes.iter().filter(|m| mx > 0 && tot(m) * 3 >= mx).flat_map(|m| { let t = m["m"].as_i64().unwrap_or(0); t - 6..=t + 1 }).collect();
        let lines: Vec<(bool, String)> = speech.iter().map(|x| {
            let o = x["offset"].as_f64().unwrap_or(0.0);
            (hot.contains(&(o as i64 / 60)), format!("[{}] {}", clock(o), x["content"].as_str().unwrap_or("")))
        }).collect();
        let sp_room = ALL.saturating_sub(s.chars().count() + cm_room + 200).max(10000);
        let all_len: usize = lines.iter().map(|l| l.1.chars().count() + 1).sum();
        let hot_len: usize = lines.iter().filter(|l| l.0).map(|l| l.1.chars().count() + 1).sum();
        let cold = lines.iter().filter(|l| !l.0).count().max(1);
        let cap = if all_len <= sp_room { usize::MAX } else { (sp_room.saturating_sub(hot_len) / cold).max(60) };
        let mut sp = String::new();
        for (h, l) in &lines {
            let c = crate::insights::cut(l, if *h { usize::MAX } else { cap });
            sp += &c;
            sp += if c.len() < l.len() { "…\n" } else { "\n" };
        }
        s += "【口播（机器转写，按时间；超长时成交高峰前后的整段保留，别的分钟截短，以「…」结尾）】\n";
        s += &crate::insights::cut(&sp, sp_room);
        let room = ALL.saturating_sub(s.chars().count() + 100);
        let mut k = 30;
        while cm.chars().count() > room && k > 1 {
            cm = render(k);
            k = k * 2 / 3;
        }
        s += "\n【评论区（标「主播」的是主播或场控打的字；[时间] 后是这一分钟的评论数、进场数；评论多时每分钟只列重复最多的几条）】\n";
        s += &cm;
        (cfg, crate::insights::cut(&s, ALL))
    };
    let out = crate::llm::chat(&cfg, &cfg.model, SUMMARY_PROMPT, &input).await?;
    // 回的是约定的 JSON：存结构（界面排报告）+ 转成 Markdown（AI 工具读）；不是就原样当 Markdown 存，界面照旧显示
    let json_path = path.with_extension("json");
    let md = match report_json(&out) {
        Some(v) => {
            let _ = std::fs::write(&json_path, v.to_string());
            report_md(&v)
        }
        None => {
            let _ = std::fs::remove_file(&json_path);
            out
        }
    };
    let _ = std::fs::write(&path, &md);
    Ok(md)
}

/// 这场多长（秒）：录下来的看录音长度，回放只有 replay.duration，再没有就用起止时间
pub(crate) fn secs(live: &Value) -> Option<i64> {
    let span = || Some(live["end"].as_i64()? - live["start"].as_i64()?);
    [live["audio_secs"].as_i64(), live["replay"]["duration"].as_f64().map(|n| n.round() as i64), span()].into_iter().flatten().find(|n| *n > 0)
}

/// 一场直播每分钟的成交、评论数、进场数（录音位置，分钟）：总结的「成交时刻」输入与总结页签的图共用。
/// {products: [{title, img, sold}], minutes: [{m, sold: [[商品序号, 件数]], comments, arrivals}]}；什么都没有时 minutes 为空
pub fn moments(db: &Connection, id: &str) -> Value {
    let live: Value = db
        .query_row("SELECT data FROM entities WHERE platform=?2 AND kind='live' AND id=?1", [id, platform(id)], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(Value::Null);
    let ps = live["products"].as_array().cloned().unwrap_or_default();
    // 商品卡里有已售曲线（sales）就用它；之前录的场次从原始记录现算，抓到的时间减开始记录的时间
    let raw = if platform(id) == "douyin" && !ps.iter().any(|p| p["sales"].is_array()) { crate::douyin_live::sales_from_raw(db, id) } else { HashMap::new() };
    let t0 = live["start"].as_i64().unwrap_or(0);
    let mut by: std::collections::BTreeMap<i64, (Vec<Value>, i64, i64)> = Default::default();
    let mut prods = vec![];
    for p in &ps {
        let pts: Vec<(i64, i64)> = match p["sales"].as_array() {
            Some(a) => a.iter().filter_map(|x| Some((x[0].as_i64()?, x[1].as_i64()?))).collect(),
            // ponytail: 中途暂停过的场次，抓到时间 − 开始时间 与录音位置会差暂停的那段
            None => raw.get(p["id"].as_str().unwrap_or("")).map(|v| v.iter().map(|&(t, n)| (t - t0, n)).collect()).unwrap_or_default(),
        };
        // 只算讲解中相邻两次之间的（隔 90 秒以内）；没在讲时涨的那段说不清是哪一分钟卖的，不算
        let inc: Vec<(i64, i64)> = pts.windows(2).filter(|w| w[1].0 - w[0].0 <= 90 && w[1].1 > w[0].1 && w[1].0 >= 0).map(|w| (w[1].0 / 60, w[1].1 - w[0].1)).collect();
        // sold = 录制期间已售涨了多少（最后一次看到 − 第一次看到）：没在讲时陆续付款、中途没采到的也算进来；
        // placed = 其中能对到具体哪一分钟的（每分钟的图只画这部分）。报告写 2398、商品卡已售 6221，「数据明显不对」——
        // 6221 是链接累计（开录时已有 1945），原来只算了 placed
        let sold = pts.last().zip(pts.first()).map_or(0, |(l, f)| (l.1 - f.1).max(0));
        if sold == 0 && inc.is_empty() {
            continue;
        }
        let i = prods.len();
        prods.push(json!({ "title": p["title"], "img": p["img"], "sold": sold.max(inc.iter().map(|x| x.1).sum::<i64>()), "placed": inc.iter().map(|x| x.1).sum::<i64>(), "from": pts.first().map(|x| x.1), "to": pts.last().map(|x| x.1) }));
        for (m, k) in inc {
            by.entry(m).or_default().0.push(json!([i, k]));
        }
    }
    let secs = secs(&live).unwrap_or(0) + 600;   // 个别评论的位置是错的（比整场还长），不算
    let counts: Vec<(String, i64, i64)> = db
        .prepare("SELECT kind, CAST(json_extract(data, '$.offset') AS INTEGER) / 60, COUNT(*) FROM entities WHERE platform = ?1 AND kind IN ('live_comment', 'live_member') AND json_extract(data, '$.live_id') = ?2 AND CAST(json_extract(data, '$.offset') AS INTEGER) BETWEEN 0 AND ?3 GROUP BY 1, 2")
        .and_then(|mut s| s.query_map(rusqlite::params![platform(id), id, secs], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    for (k, m, n) in counts {
        let e = by.entry(m).or_default();
        if k == "live_comment" { e.1 = n } else { e.2 = n }
    }
    let (lo, hi) = (by.keys().next().copied().unwrap_or(0), by.keys().last().copied().unwrap_or(-1));
    let minutes: Vec<Value> = (lo..=hi)
        .map(|m| {
            let (sold, c, a) = by.remove(&m).unwrap_or_default();
            json!({ "m": m, "sold": sold, "comments": c, "arrivals": a })
        })
        .collect();
    json!({ "products": prods, "minutes": minutes, "online": audience(db,id).unwrap_or_default(), "online_max": live["online_max"], "likes": live["like_count"] })
}

/// 总结的分享页快照（`<编号>.share.html`）：界面里总结页签当时的样子连同样式，分享页原样显示（要和囤囤鼠里看到的一样）
pub fn share_html_path(data: &std::path::Path, id: &str) -> Option<std::path::PathBuf> {
    audio_path(data, id).map(|p| p.with_extension("share.html"))
}

pub fn saved_summary(data: &std::path::Path, id: &str) -> Option<String> {
    std::fs::read_to_string(audio_path(data, id)?.with_extension("summary.md")).ok()
}

fn clock(s: f64) -> String {
    let s = s as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// 总结的结构化结果（`<编号>.summary.json`）：界面按它排成报告（交 Gemini 出设计稿后按结构重做）。
/// 数字（每段卖了多少、评论 / 进场速率）界面按每分钟记录现算，这里只有时间段与文字
pub fn saved_report(data: &std::path::Path, id: &str) -> Option<Value> {
    std::fs::read_to_string(audio_path(data, id)?.with_extension("summary.json")).ok().and_then(|s| serde_json::from_str(&s).ok())
}

/// 模型回的 JSON（可能包在代码块里）：取第一个 { 到最后一个 }
fn report_json(out: &str) -> Option<Value> {
    let (a, b) = (out.find('{')?, out.rfind('}')?);
    serde_json::from_str::<Value>(out.get(a..=b)?).ok().filter(|v| v["one_line"].is_string())
}

/// 结构化总结 → Markdown（存 summary.md：AI 工具 get_live_summaries 和旧界面读它）
fn report_md(v: &Value) -> String {
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let arr = |x: &Value| x.as_array().cloned().unwrap_or_default();
    let mut o = format!("## 一句话\n{}\n", s(&v["one_line"]));
    if !arr(&v["timeline"]).is_empty() {
        o += "\n## 时间线\n";
        for t in arr(&v["timeline"]) {
            o += &format!("- [{}–{}] {}：{}\n", s(&t["from"]), s(&t["to"]), s(&t["title"]), s(&t["text"]));
        }
    }
    if !arr(&v["products"]).is_empty() {
        o += "\n## 商品\n| 商品 | 规格 | 直播价 | 原价/对比价 | 赠品 | 限时限量说法 |\n|---|---|---|---|---|---|\n";
        for p in arr(&v["products"]) {
            let c = |k: &str| s(&p[k]).replace('|', "/").replace('\n', " ");
            o += &format!("| {} | {} | {} | {} | {} | {} |\n", c("title"), c("spec"), c("price"), c("anchor"), c("gift"), c("limit"));
        }
    }
    if !arr(&v["waves"]).is_empty() {
        o += "\n## 成交时刻\n";
        for w in arr(&v["waves"]) {
            o += &format!("### [{}–{}] {}\n", s(&w["from"]), s(&w["to"]), s(&w["product"]));
            for st in arr(&w["steps"]) {
                for q in arr(&st["quotes"]) {
                    o += &format!("- {}：[{}]「{}」\n", s(&st["stage"]), s(&q["at"]), s(&q["text"]));
                }
            }
            if !s(&w["ask"]).is_empty() {
                o += &format!("- 互动：{}\n", s(&w["ask"]));
            }
            if !s(&w["noise"]).is_empty() {
                o += &format!("- 刷屏：{}\n", s(&w["noise"]));
            }
        }
        let f = &v["formula"];
        if !arr(&f["steps"]).is_empty() {
            o += &format!("\n可复用结构（{}）：{}\n", s(&f["cadence"]), arr(&f["steps"]).iter().map(|x| format!("{}（{}）", s(&x["name"]), s(&x["desc"]))).collect::<Vec<_>>().join(" → "));
        }
    }
    if !arr(&v["audience"]).is_empty() {
        o += "\n## 观众关注\n";
        for a in arr(&v["audience"]) {
            let asks: Vec<String> = arr(&a["asks"]).iter().map(|q| if q["n"].as_i64().unwrap_or(1) > 1 { format!("「{}」×{}", s(&q["text"]), q["n"]) } else { format!("「{}」", s(&q["text"])) }).collect();
            o += &format!("- **{}**（{}）：{}。{}\n", s(&a["title"]), s(&a["status_text"]), asks.join(" "), s(&a["response"]));
        }
    }
    if !arr(&v["scripts"]).is_empty() {
        o += "\n## 促单话术\n";
        for x in arr(&v["scripts"]) {
            o += &format!("- {} [{}]「{}」—— {}\n", s(&x["role"]), s(&x["at"]), s(&x["text"]), s(&x["note"]));
        }
    }
    if !arr(&v["points"]).is_empty() {
        o += "\n## 核心观点\n";
        for x in arr(&v["points"]) {
            o += &format!("- **{}** [{}]「{}」{}\n", s(&x["title"]), s(&x["at"]), s(&x["quote"]), s(&x["note"]));
        }
    }
    if !arr(&v["methods"]).is_empty() {
        o += "\n## 方法与步骤\n";
        for x in arr(&v["methods"]) {
            o += &format!("- **{}** [{}]：{}\n", s(&x["name"]), s(&x["at"]), arr(&x["steps"]).iter().map(s).collect::<Vec<_>>().join(" → "));
        }
    }
    if !arr(&v["cases"]).is_empty() {
        o += "\n## 案例与数据\n";
        for x in arr(&v["cases"]) {
            o += &format!("- [{}] **{}**：{}\n", s(&x["at"]), s(&x["title"]), s(&x["text"]));
        }
    }
    if !arr(&v["tools"]).is_empty() {
        o += "\n## 提到的工具\n";
        for x in arr(&v["tools"]) {
            o += &format!("- **{}**：{}\n", s(&x["name"]), s(&x["use"]));
        }
    }
    if !arr(&v["knowledge"]).is_empty() {
        o += "\n## 知识点\n";
        for g in arr(&v["knowledge"]) {
            o += &format!("### {}\n", s(&g["group"]));
            for i in arr(&g["items"]) {
                o += &format!("- {}\n", s(&i));
            }
        }
    }
    o
}

const SUMMARY_PROMPT: &str = r#"你在帮用户复盘一场直播或直播回放。先读完内容判断这场是什么直播：sales = 带货（讲商品、报价、促单）；knowledge = 知识分享（课程、领航、答疑、访谈、经验分享）；mixed = 两样都有（如分享里卖课、带货里讲干货）。下面是直播间商品卡的记录与每分钟成交（有的话）、主播口播的机器转写（方括号里是在录音里的位置）和评论区。转写有同音错字、数字可能转错，按上下文理解；价格、规格以主播打的字为准，对不上时两个都写。只用给出的内容，不编造；时间一律写成「时:分:秒」（录音里的位置）。
只输出一个 JSON 对象，不要代码块，不要别的字。字段：
{
 "mode": "sales|knowledge|mixed",
 "one_line": "一句话，50 字内：带货写卖什么、核心打法、主推款；知识分享写讲了什么、最核心的结论（重点可用 **加粗**）",
 "tags": ["2~4 个短标签，如 主播类型、品类"],
 "timeline": [{"from": "时:分:秒", "to": "时:分:秒", "title": "12 字内小标题或章节名", "text": "40 字内：带货写商品、价格、一个卖点；知识分享写这一段讲的要点"}],
 "waves": [{"from": "时:分:秒", "to": "时:分:秒", "product": "商品短名", "steps": [{"stage": "阶段名，如 蓄力/痛点、信任背书、稀缺控量、锚价与开价、促单、逼单/关库存、连带下一款", "kind": "pain|trust|scarce|price|push|close|other", "quotes": [{"at": "时:分:秒", "text": "逐字原话，40 字内的一句"}]}], "ask": "30 字内：观众在问什么、主播答没答", "noise": "20 字内：刷屏或一键评论的那句与次数，没有就空字符串"}],
 "formula": {"cadence": "节奏，如 每 10~20 分钟一轮", "steps": [{"name": "6 字内步骤名", "desc": "20 字内，带本场的具体说法或价格"}]},
 "products": [{"title": "商品名", "spec": "20 字内的规格、卖点", "price": "直播价", "anchor": "原价 / 对比价", "gift": "赠品", "limit": "15 字内的限时限量说法"}],
 "audience": [{"title": "这一类问题", "status": "ok|risk|noise", "status_text": "如 已稳定承接、运费险未答、刷屏口号", "asks": [{"text": "原评论", "n": 重复次数}], "response": "25 字内：主播怎么回应"}],
 "scripts": [{"role": "作用，6 字内", "at": "时:分:秒", "text": "逐字原话，40 字内", "note": "12 字内：为什么有效"}],
 "points": [{"title": "15 字内的观点", "at": "时:分:秒", "quote": "逐字原话，50 字内的一句", "note": "25 字内：为什么重要或怎么用"}],
 "methods": [{"name": "12 字内方法名", "at": "时:分:秒", "steps": ["每步 20 字内，带本场具体做法"]}],
 "cases": [{"at": "时:分:秒", "title": "12 字内", "text": "40 字内：讲者举的案例或数字，数字照原话"}],
 "tools": [{"name": "工具、设备、服务名", "use": "20 字内：讲者拿它做什么"}],
 "knowledge": [{"group": "分组名", "items": ["30 字内一条：去掉催单话术后能单独拿出来用的方法、经验、行业信息，重点可用 **加粗**"]}]
}
要求：整份报告少字、简洁，每个字段守住字数，只写有信息量的词，不写套话。timeline 按时间每 8~15 分钟一段，覆盖全场。waves 只在给了【成交高峰】时写，就按它给的几段、顺序照抄，from / to 用它的时间，steps 从开价前约 5 分钟写到收单，每步一句原话；没有【成交】给 []。formula 是这场可复用的成交或讲解结构，3~6 步。products 给了【商品】时以它为准列全，规格、赠品、限时说法从口播和评论里补；没卖东西给 []。audience 5~8 类：ok = 答好了，risk = 没答或答得不好，noise = 刷屏口号、一键评论、扣 1 打卡，不当口碑；去掉「来了」。scripts 2~4 句，只写促单、成交的话术，没卖东西给 []。points、methods、cases、tools 写讲者分享的内容：knowledge 和 mixed 必写，points 4~8 条且每条有原话，methods 0~4 个（讲者给了可照做的步骤才写），cases 0~6 条，tools 讲者推荐或在用的都列，工具名转写拿不准的加「?」；纯带货可给 []。开播前调试设备、念预告不算内容。knowledge 2~4 组，每组 2~4 条。"#;

/// FLV 流里取音频：9 字节头 + 4 字节，之后每个 tag = 11 字节头（类型、长度 u24、时间）+ 数据 + 4 字节前一 tag 长。
/// 音频 tag（类型 8）首字节高 4 位 10 = AAC，第二字节 0 = AudioSpecificConfig（建解码器）、1 = 一帧
#[derive(Default)]
pub(crate) struct Flv {
    buf: Vec<u8>,
    head: bool,
    dec: Option<Box<dyn Decoder>>,
    /// ADTS 头要的：AAC 类型、采样率序号、声道（从 AudioSpecificConfig 读）
    adts: Option<(u8, u8, u8)>,
    /// 原采样率的单声道样本，攒着按 16k 抽
    mono: Vec<f32>,
    pos: f64,
    /// 录画面时：收到的音视频 tag 原样留给 flvmp4（类型、时间戳毫秒、数据）
    keep: bool,
    tags: Vec<(u8, u32, Vec<u8>)>,
    /// 流开头才发一次的配置（onMetaData、画面编码配置、AAC 配置）：一直记着，中途打开「录画面」时先补给录像，不然它永远等不到
    cfg: Vec<(u8, u32, Vec<u8>)>,
}

impl Flv {
    pub(crate) fn feed(&mut self, data: &[u8], out: &mut Vec<i16>, aac: &mut Vec<u8>) -> Result<(), String> {
        self.buf.extend_from_slice(data);
        if !self.head {
            if self.buf.len() < 13 {
                return Ok(());
            }
            if &self.buf[..3] != b"FLV" {
                return Err("拉流不是 FLV".into());
            }
            self.buf.drain(..13);
            self.head = true;
        }
        let mut at = 0;
        while self.buf.len() >= at + 15 {
            let h = &self.buf[at..at + 11];
            let size = ((h[1] as usize) << 16) | ((h[2] as usize) << 8) | h[3] as usize;
            if self.buf.len() < at + 11 + size + 4 {
                break;
            }
            let body = &self.buf[at + 11..at + 11 + size];
            if h[0] == 18 || (matches!(h[0], 8 | 9) && body.len() > 1 && body[1] == 0) {
                self.cfg.retain(|c| c.0 != h[0]);
                self.cfg.push((h[0], 0, body.to_vec()));
            }
            if self.keep && matches!(h[0], 8 | 9 | 18) {
                let ts = u32::from_be_bytes([h[7], h[4], h[5], h[6]]);
                self.tags.push((h[0], ts, self.buf[at + 11..at + 11 + size].to_vec()));
            }
            if h[0] == 8 && size > 2 {
                let tag = self.buf[at + 11..at + 11 + size].to_vec();
                self.audio(&tag, out, aac);
            }
            at += 11 + size + 4;
        }
        self.buf.drain(..at);
        Ok(())
    }

    pub(crate) fn audio(&mut self, tag: &[u8], out: &mut Vec<i16>, aac: &mut Vec<u8>) {
        if tag[0] >> 4 != 10 {
            return;
        }
        if tag[1] == 0 {
            let asc = &tag[2..];
            if asc.len() >= 2 {
                self.adts = Some((asc[0] >> 3, ((asc[0] & 7) << 1) | (asc[1] >> 7), (asc[1] >> 3) & 0xF));
            }
            let mut p = CodecParameters::new();
            p.for_codec(CODEC_TYPE_AAC).with_extra_data(asc.to_vec().into_boxed_slice());
            self.dec = symphonia::default::get_codecs().make(&p, &DecoderOptions::default()).ok();
            return;
        }
        let frame = &tag[2..];
        // 录音：每帧前面补 7 字节 ADTS 头，存成能直接播的 .aac
        if let Some((aot, sr, ch)) = self.adts {
            let len = frame.len() + 7;
            aac.extend_from_slice(&[0xFF, 0xF1, ((aot.max(1) - 1) << 6) | (sr << 2) | (ch >> 2), ((ch & 3) << 6) | (len >> 11) as u8, (len >> 3) as u8, (((len & 7) << 5) | 0x1F) as u8, 0xFC]);
            aac.extend_from_slice(frame);
        }
        let Some(dec) = self.dec.as_mut() else { return };
        // 坏帧跳过，不中断
        let Ok(buf) = dec.decode(&Packet::new_from_slice(0, 0, 0, frame)) else { return };
        let spec = *buf.spec();
        let ch = spec.channels.count().max(1);
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        self.mono.extend(sb.samples().chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
        // 降到 16k：每个输出样本取它覆盖的那几个原样本的平均（兼做低通）
        let step = spec.rate as f64 / RATE as f64;
        while (self.pos + step).ceil() as usize <= self.mono.len() {
            let (a, b) = (self.pos as usize, ((self.pos + step) as usize).max(self.pos as usize + 1));
            let s = self.mono[a..b].iter().sum::<f32>() / (b - a) as f32;
            out.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
            self.pos += step;
        }
        let used = self.pos as usize;
        self.mono.drain(..used);
        self.pos -= used as f64;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn media_delete_separates_audio_video_and_validates_before_writes() {
        let dir=std::env::temp_dir().join(format!("nuttle-media-delete-{}",hex::encode(crate::carry::random::<8>())));
        let _rm=crate::store::TempDir(dir.clone()); let id="3141592653";
        let a=super::audio_path(&dir,id).unwrap();let index=a.with_extension("video.json");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        let v1=super::video_path(&dir,id,1).unwrap(); let v2=super::video_path(&dir,id,2).unwrap();
        let seed=||{std::fs::write(&a,b"audio").unwrap();std::fs::write(&v1,b"first").unwrap();std::fs::write(&v2,b"second").unwrap();std::fs::write(&index,br#"[{"n":1},{"n":2}]"#).unwrap();};
        seed();
        for bad in [serde_json::json!(null),serde_json::json!(false),serde_json::json!("invalid")] {
            assert!(super::delete_files(&dir,id,Some(&bad)).is_err());
            assert!(a.exists()&&v1.exists()&&v2.exists()&&index.exists());
        }
        super::delete_files(&dir,id,Some(&serde_json::json!("audio"))).unwrap();
        assert!(!a.exists()&&v1.exists()&&v2.exists()&&index.exists());
        seed();super::delete_files(&dir,id,Some(&serde_json::json!("video"))).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(),b"audio");assert!(!v1.exists()&&!v2.exists()&&!index.exists());
        seed();super::delete_files(&dir,id,None).unwrap();assert!(!a.exists()&&!v1.exists()&&!v2.exists()&&!index.exists());
        super::delete_files(&dir,id,None).unwrap();
        seed();std::fs::write(&index,b"broken").unwrap();
        assert!(super::delete_files(&dir,id,None).is_err());assert!(a.exists()&&v1.exists()&&v2.exists());
    }

    use super::*;

    #[test]
    fn miniapp_files_reject_paths_and_do_not_collide_with_channels() {
        let d = std::path::Path::new("data");
        assert_ne!(audio_path(d, "123"), audio_path(d, "wecom-123"));
        assert_eq!(platform("123"), "weixin");
        assert_eq!(platform("wecom-123"), "wechat-miniapp");
        for bad in ["", "wecom-", "wecom-../123", "../123", "wecom-123/4", "wecom-123\\4", "wecom-１２３", "123.aac"] {
            assert!(audio_path(d, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn audience_keeps_observed_peaks_at_the_original_position_and_gaps() {
        let db = Connection::open_in_memory().unwrap();
        crate::store::init_schema(&db).unwrap();
        for (pos,n) in [(4,20),(12,80),(28,42),(59,80),(60,0),(187,128),(245,-7)] {
            remember_audience(&db,"56789",pos,n).unwrap();
        }
        let values = moments(&db,"56789");
        assert_eq!(values["online"],json!([
            {"offset":12,"viewers":80},{"offset":60,"viewers":0},{"offset":187,"viewers":128}
        ]));
        assert!(audience(&db,"wecom-56789").unwrap().is_empty());
        // 回放没有 audio_secs，长度在 replay.duration：整场都要算进来，位置明显错的那条不算
        for (k,id,data) in [("live","wecom-7",json!({"audio_secs":null,"replay":{"duration":13663.0}})),("live_comment","a",json!({"live_id":"wecom-7","offset":30})),
            ("live_comment","b",json!({"live_id":"wecom-7","offset":13000})),("live_comment","c",json!({"live_id":"wecom-7","offset":99_999_999}))] {
            db.execute("INSERT INTO entities(platform,id,kind,source,data) VALUES ('wechat-miniapp',?1,?2,'test',?3)",rusqlite::params![id,k,data.to_string()]).unwrap();
        }
        let whole = moments(&db,"wecom-7")["minutes"].as_array().unwrap().iter().map(|m|m["comments"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!((whole.len(),whole.iter().sum::<i64>()),(217,2));
        db.execute("INSERT INTO entities(platform,id,kind,source,data) VALUES ('weixin','56789','live','test','{}')",[]).unwrap();
        db.execute("DELETE FROM entities WHERE kind='live'",[]).unwrap();
        assert!(audience(&db,"56789").unwrap().is_empty());
    }

    #[test]
    fn miniapp_session_speech_and_thread_keep_their_source() {
        let d = std::env::temp_dir().join(format!("nuttle-live-source-{}-{}", std::process::id(), hex::encode(crate::carry::random::<4>())));
        let app: Shared = Arc::new(crate::store::open(d.clone()).unwrap());
        let _rm = crate::store::TempDir(d);
        let info = Info { title: "集成验证".into(), anchor: "主播".into(), cover: String::new() };
        session(&app, "123456", &info, 60.0, false);
        session(&app, "wecom-123456", &info, 120.0, false);
        speech(&app, "wecom-123456", 1700000000, 60, 0.0, "这是企业微信直播的口播");
        let r = crate::threads::thread(&app, "wechat-miniapp", "live", "wecom-123456").unwrap();
        assert_eq!(r["item"]["audio_secs"], 120);
        assert_eq!(r["item"]["author"], "主播");
        let speech = r["children"].as_array().unwrap().iter().find(|r| r["kind"] == "live_speech").unwrap();
        assert_eq!(speech["items"][0]["content"], "这是企业微信直播的口播");
        let old = crate::threads::thread(&app, "weixin", "live", "123456").unwrap();
        assert_eq!(old["item"]["audio_secs"], 60);
        assert!(old["children"].as_array().unwrap().iter().filter(|r| r["kind"] == "live_speech").all(|r| r["items"].as_array().unwrap().is_empty()));
    }

    /// 发现直播间时要不要自动接着录：新直播不录；录过、上次不是人点暂停的接着录；人点过暂停的不录（重启后也认得）
    #[test]
    fn auto_resume_only_for_recorded_and_not_paused() {
        let d = std::env::temp_dir().join(format!("nuttle-live-{}-{}", std::process::id(), hex::encode(crate::carry::random::<4>())));
        let app: Shared = std::sync::Arc::new(crate::store::open(d.clone()).unwrap());
        let _rm = crate::store::TempDir(d);
        let join = json!({ "data": { "liveInfo": { "streamUrl": "http://x/live.flv" }, "liveDescription": "t" } });
        let session = |id: &str, paused: bool| {
            let body = json!({ "liveId": id, "title": "t", "anchor": "a", "start": 1, "end": 2, "audio_secs": 60, "recording": !paused }).to_string();
            crate::store::ingest_batch(&app.db(), &[json!({ "url": format!("{BASE}Session"), "body": body, "ts": now(), "source": "live" })]).unwrap();
            if paused {
                std::fs::create_dir_all(app.data.join("media").join("live")).unwrap();
                pause(&app, Some(id));
            }
        };
        let auto = |id: &str| here(&app, id, &join).map(|h| h.resume && !h.paused).unwrap();
        assert!(!auto("9001"), "新直播不自动录");
        session("9002", false);
        assert!(auto("9002"), "录过、被重启打断的接着录");
        session("9003", true);
        assert!(!auto("9003"), "上次人点了暂停的不自动录（标记在文件里，重启后也认得）");
    }

    #[test]
    fn shape_drops_cookies_and_flattens_comments() {
        let b = json!({ "name": "GetLiveMsg", "request": { "liveId": "1", "liveCookies": "x" }, "data": { "liveCookies": "y", "msgList": [
            { "type": 1, "content": "多少钱", "nickname": "a", "username": "u", "seq": "5", "clientMsgId": "c1", "finderLiveContact": { "liveIdentity": 1 } },
            { "type": 10005, "content": "来了", "seq": "6", "clientMsgId": "c2" },
        ] } });
        let v: Value = serde_json::from_str(&shape(&b.to_string())).unwrap();
        assert!(v["request"]["liveCookies"].is_null() && v["data"]["liveCookies"].is_null());
        let c = v["comments"].as_array().unwrap();
        assert_eq!(c.len(), 1, "进场提示不算评论");
        assert_eq!((c[0]["id"].as_str(), c[0]["liveId"].as_str(), c[0]["identity"].as_i64()), (Some("c1"), Some("1"), Some(1)));
    }

    /// 商品卡推送记成讲解时段（换品时上一件结束、收起后 15 秒内重推算接着讲），下单按商品计数、同一条消息不算两次，商品架补序号
    #[test]
    fn goods_from_promote_cards_and_orders() {
        use base64::Engine;
        let b = |v: Value| json!(base64::engine::general_purpose::STANDARD.encode(v.to_string()));
        let card = |pid: &str, title: &str| json!({ "msgType": 20051, "clientMsgId": format!("p-{pid}"), "payload": b(json!({ "type": 5, "cancel": 0,
            "promote_info_buffer": b(json!({ "product_id": pid, "title": title, "img_urls": ["https://wst.wxapp.tc.qq.com/a.jpg"], "selling_price": 6900, "market_price": 13900 })) })) });
        let msg = |list: Vec<Value>| json!({ "name": "GetLiveMsg", "data": { "appMsgList": list } });
        let mut r = Rec { audience: Default::default(), id: "1".into(), anchor: String::new(), since: now() - 100, base: 300.0, stop: Default::default(), products: vec![], shelf: HashMap::new(), msgs: HashSet::new() };
        goods(&mut r, &msg(vec![card("A", "水杯")]));
        goods(&mut r, &msg(vec![card("B", "炒锅")]));
        let cancel = json!({ "msgType": 20051, "clientMsgId": "x1", "payload": b(json!({ "type": 5, "cancel": 1 })) });
        let again = json!({ "msgType": 20051, "clientMsgId": "x2", "payload": card("B", "炒锅")["payload"].clone() });
        let order = json!({ "msgType": 20113, "clientMsgId": "o1", "payload": b(json!({ "product_id": "C", "list_id": 28 })) });
        goods(&mut r, &msg(vec![cancel, again, order.clone()]));
        goods(&mut r, &msg(vec![order]));
        let shelf = json!({ "name": "FinderLiveGetShopShelf", "data": { "respdata": b(json!({ "item_list": [{ "ext_info": b(json!({ "product_id": "A", "list_id": 3 })) }] })) } });
        goods(&mut r, &shelf);
        let g = |r: &Rec, id: &str| r.products.iter().find(|g| g["id"] == id).unwrap().clone();
        assert_eq!(g(&r, "A")["spans"], json!([[400, 400]]), "换到 B 时 A 结束");
        assert_eq!((g(&r, "A")["price"].as_f64(), g(&r, "A")["market_price"].as_f64(), g(&r, "A")["list_no"].as_i64()), (Some(69.0), Some(139.0), Some(3)));
        assert_eq!(g(&r, "B")["spans"], json!([[400, null]]), "收起后马上重推，接着讲");
        assert_eq!((g(&r, "C")["orders"].as_i64(), g(&r, "C")["list_no"].as_i64()), (Some(1), Some(28)), "同一条下单消息不算两次");
        close(&mut r, 460.0);
        assert_eq!(g(&r, "B")["spans"], json!([[400, 460]]));
    }

    #[test]
    fn adts_header_from_flv() {
        // FLV 头 + AAC 配置（LC、44.1k、双声道：0x12 0x10）+ 一帧 3 字节
        let mut s = b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
        for body in [&[0xAF, 0x00, 0x12, 0x10][..], &[0xAF, 0x01, 1, 2, 3][..]] {
            s.extend_from_slice(&[8, 0, 0, body.len() as u8, 0, 0, 0, 0, 0, 0, 0]);
            s.extend_from_slice(body);
            s.extend_from_slice(&[0, 0, 0, 0]);
        }
        let (mut f, mut pcm, mut aac) = (Flv::default(), vec![], vec![]);
        f.feed(&s, &mut pcm, &mut aac).unwrap();
        // 帧长 10：0x50 = LC(1)<<6 | 44.1k(4)<<2 | 声道高位 0；0x80 = 声道低位 2<<6；长度 10 → 0x01、0x5F
        assert_eq!(aac, vec![0xFF, 0xF1, 0x50, 0x80, 0x01, 0x5F, 0xFC, 1, 2, 3]);
    }
}
