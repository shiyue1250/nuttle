//! 抖音直播：只读本人打开的直播页，复用 live 的记录链路。
//! - 进直播间：插件 official.douyin 读到的 `live.douyin.com/webcast/room/web/enter/` → 合成 JoinLive 交给 `live::seen`；
//! - 弹幕：代理里的 WebSocket（`*.douyin.com/webcast/im/push*?room_id=…`）服务器发来的帧，解 PushFrame → gzip → Response → Message。
//!   帧一律原样转发，这里只读副本。任一方向有帧就算人还在直播间（浏览器每 10 秒发心跳）。
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};

use serde_json::{json, Value};

use crate::store::{now, Shared};

/// 这一场的主播与场控（评论里标「主播」，同视频号 identity 3）
static STAFF: LazyLock<Mutex<HashMap<String, HashSet<u64>>>> = LazyLock::new(Default::default);
/// 本次运行已认出（或已回库里找过）的直播间
static KNOWN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// 开关缓存（0 未读、1 关、2 开）：弹幕帧一秒好几条，不能每条都拿库锁读设置
static ON: AtomicU8 = AtomicU8::new(0);

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn set_cached(on: bool) {
    ON.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

fn on(app: &Shared) -> bool {
    match ON.load(Ordering::Relaxed) {
        0 => {
            let on = crate::live::douyin_enabled(&app.db());
            set_cached(on);
            on
        }
        n => n == 2,
    }
}

pub fn matches(host: &str, path: &str) -> bool {
    host == "live.douyin.com" && matches!(path, "/webcast/room/web/enter/" | "/live/promotions/pop/v3/")
}

/// 严格限定抖音拉流 CDN，不把接口里的任意地址变成后台请求
fn stream_ok(s: &str) -> bool {
    reqwest::Url::parse(s).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| h.ends_with(".douyincdn.com"))
            && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.path().ends_with(".flv")
    })
}

/// enter 响应 → (JoinLive, 主播与场控 ID)。不在播、编号不对、没有合格的 FLV 地址都不算
fn normalize(body: &str) -> Option<(Value, HashSet<u64>)> {
    let v: Value = serde_json::from_str(body).ok()?;
    let r = &v["data"]["data"][0];
    if r["status"] != 2 { return None; }
    let room = r["id_str"].as_str().filter(|s| !s.is_empty() && s.len() <= 32 && s.bytes().all(|c| c.is_ascii_digit()))?;
    let flv = &r["stream_url"]["flv_pull_url"];
    let pick = r["stream_url"]["default_resolution"].as_str().into_iter().chain(["HD1", "FULL_HD1", "SD2", "SD1"]);
    let stream = pick.filter_map(|k| flv[k].as_str()).find(|s| stream_ok(s))?;
    let staff = std::iter::once(&r["owner"]["id_str"]).chain(r["admin_user_ids_str"].as_array().into_iter().flatten())
        .filter_map(|x| x.as_str()?.parse().ok()).collect();
    let join = json!({ "name": "JoinLive", "author": r["owner"]["nickname"], "coverUrl": r["cover"]["url_list"][0],
        "data": { "liveInfo": { "liveId": format!("douyin-{room}"), "streamUrl": stream }, "liveDescription": r["title"] } });
    Some((join, staff))
}

fn discover(app: &Shared, body: &str) -> bool {
    let Some((join, staff)) = normalize(body) else { return false };
    let id = join["data"]["liveInfo"]["liveId"].as_str().unwrap_or("").to_string();
    lock(&KNOWN).insert(id.clone());
    lock(&STAFF).insert(id, staff);
    crate::live::seen(app, &join.to_string());
    true
}

/// 插件读到的 enter / 讲解商品响应（调用方不能拿着库锁）
pub fn observe(app: &Shared, url: &str, body: &str) {
    if !on(app) { return; }
    if !url.contains("/live/promotions/pop/v3/") { discover(app, body); return; }
    let Some(room) = reqwest::Url::parse(url).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "room_id").map(|(_, v)| v.into_owned())) else { return };
    let Ok(v) = serde_json::from_str::<Value>(body) else { return };
    crate::live::promoting(&format!("douyin-{room}"), promotion(&v).as_ref());
}

/// 讲解中的商品（页面约每 12 秒问一次）→ 商品卡字段。一个链接下轮流讲好几件、只改价格的很常见（实测同一 promotion_id 29.9→69→79.9），
/// 所以按「链接 + 价格」算一件：价格一变就是开始讲下一件。没在讲（只有 status_code）返回 None
fn promotion(v: &Value) -> Option<Value> {
    let p = &v["promotions"][0];
    let pid = p["promotion_id"].as_str().filter(|s| !s.is_empty())?;
    let price = p["min_price"].as_i64()?;
    let sold = p["hot_atmosphere"]["sale_num"].as_str().and_then(|s| s.parse::<i64>().ok()).filter(|n| *n > 0);
    Some(json!({ "product_id": format!("{pid}-{price}"), "title": p["title"], "img_urls": [p["cover"]], "selling_price": price,
        "list_id": p["index"].as_i64().map(|i| i + 1), "sold": sold }))
}

/// 这场里讲解过的商品的已售变化 {商品 id: [(抓到的时间, 已售)]}，从原始记录里现算：
/// 之前录的场次商品卡只留了最后一个已售，总结的「成交时刻」靠它补
pub fn sales_from_raw(db: &rusqlite::Connection, id: &str) -> HashMap<String, Vec<(i64, i64)>> {
    let mut out: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    let Some(room) = id.strip_prefix("douyin-").filter(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit())) else { return out };
    let rows: Vec<(i64, String)> = db
        .prepare("SELECT ts, body FROM raw WHERE path = '/live/promotions/pop/v3/' AND url LIKE ?1 ORDER BY ts")
        .and_then(|mut s| s.query_map([format!("%room_id={room}%")], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    for (ts, body) in rows {
        let Some(q) = serde_json::from_str::<Value>(&body).ok().as_ref().and_then(promotion) else { continue };
        if let (Some(pid), Some(n)) = (q["product_id"].as_str(), q["sold"].as_i64()) {
            let v = out.entry(pid.to_string()).or_default();
            if v.last().is_none_or(|l| l.1 != n) { v.push((ts, n)); }
        }
    }
    out
}

/// 弹幕连接的直播间编号（URL 查询里的 room_id）
pub fn room_of(uri: &hudsucker::hyper::Uri) -> Option<String> {
    if !uri.host().is_some_and(|h| h.ends_with(".douyin.com")) || !uri.path().contains("/webcast/im/push") { return None; }
    uri.query()?.split('&').find_map(|kv| kv.strip_prefix("room_id="))
        .filter(|s| !s.is_empty() && s.len() <= 32 && s.bytes().all(|c| c.is_ascii_digit())).map(|s| format!("douyin-{s}"))
}

/// 一帧（inbound = 服务器发来的；浏览器发的只算在场）。在阻塞线程里调
pub fn frame(app: &Shared, id: &str, data: Option<&[u8]>) {
    if !on(app) { return; }
    // 囤囤鼠中途重启、直播页早就开着：回原始记录里找这场的 enter 响应（只找一次，找到也不自动开始新场）
    if lock(&KNOWN).insert(id.to_string()) {
        let room = id.trim_start_matches("douyin-");
        let body: Option<String> = app.db().query_row(
            "SELECT body FROM raw WHERE host='live.douyin.com' AND path='/webcast/room/web/enter/' AND ts>?1 AND body LIKE ?2 ORDER BY ts DESC LIMIT 1",
            rusqlite::params![now() - 6 * 3600, format!("%\"id_str\":\"{room}\"%")], |r| r.get(0)).ok();
        // 最新的 enter 说已经下播（status 4）：留暂停标记，页面没关、弹幕连接还在发心跳，也不自动续录这场（实测：拉流 404 三次才停）
        if let Some(b) = body.filter(|b| !discover(app, b)) {
            if serde_json::from_str::<Value>(&b).is_ok_and(|v| v["data"]["data"][0]["status"].as_i64().is_some_and(|s| s != 2)) {
                crate::live::pause(app, Some(id));
            }
        }
    }
    let ev = match data.map(parse) {
        Some(Ok(ev)) => ev,
        Some(Err(e)) => { crate::elog!("[nuttle] 抖音直播 {id}：弹幕帧解析失败：{e}"); Events::default() }
        None => Events::default(),
    };
    if ev.ended {
        // 下播：同上，留暂停标记
        crate::live::pause(app, Some(id));
        crate::live::seen(app, &json!({ "name": "Leave", "request": { "liveId": id } }).to_string());
        return;
    }
    let tick = json!({ "name": "Frame", "request": { "liveId": id }, "data": { "curParticipantCount": ev.online, "curLikeCnt": ev.likes } });
    if !crate::live::seen(app, &tick.to_string()) || (ev.chats.is_empty() && ev.gifts.is_empty() && ev.members.is_empty()) { return; }
    // 正在记录这一场：弹幕与礼物入库（卡 douyin/live-comment）、进场入库（卡 douyin/live-member），带录音位置与两种等级
    let offset = crate::live::offset(id);
    let staff = lock(&STAFF).get(id).cloned().unwrap_or_default();
    let person = |w: &Who, at_ms: u64| json!({ "liveId": id, "seq": at_ms, "ts": at_ms / 1000, "offset": offset, "nickname": w.nick, "username": w.uid.to_string(),
        "identity": if staff.contains(&w.uid) { 3 } else { 1 }, "pay_level": w.pay, "fans_level": w.fans, "fans_club": w.club });
    let mut comments: Vec<Value> = ev.chats.iter().map(|c| {
        let mut v = person(&c.who, c.at_ms);
        v["id"] = json!(format!("{id}-{}", c.msg_id));
        v["type"] = json!("chat");
        v["content"] = json!(c.text);
        v
    }).collect();
    // 连击礼物会一条条推（数量递增）：同一组用同一个编号，入库时后来的覆盖前面的，留下的是最终数量
    comments.extend(ev.gifts.iter().map(|g| {
        let mut v = person(&g.who, g.at_ms);
        v["id"] = json!(format!("{id}-gift-{}-{}", g.who.uid, g.group));
        v["type"] = json!("gift");
        v["content"] = json!(format!("送出 {} ×{}", g.name, g.count));
        v["gift_name"] = json!(g.name);
        v["gift_count"] = json!(g.count);
        v["gift_diamonds"] = json!(g.diamonds * g.count);
        v
    }));
    let members: Vec<Value> = ev.members.iter().map(|m| {
        let mut v = person(&m.who, m.at_ms);
        v["id"] = json!(format!("{id}-{}", m.msg_id));
        v
    }).collect();
    let mut recs = vec![];
    for (path, key, list) in [("Comments", "comments", comments), ("Members", "members", members)] {
        if !list.is_empty() {
            recs.push(json!({ "url": format!("https://www.douyin.com/nuttle/douyinlive/{path}"), "body": json!({ key: list }).to_string(), "ts": now(), "source": "live" }));
        }
    }
    let db = app.db();
    if crate::store::setting(&db, "paused", "0") == "1" { return; }
    if let Err(e) = crate::store::ingest_batch(&db, &recs) {
        crate::elog!("[nuttle] 抖音直播弹幕入库失败：{e}");
    }
}

#[derive(Default, Debug)]
struct Events {
    chats: Vec<Chat>,
    gifts: Vec<Gift>,
    members: Vec<Member>,
    online: Option<i64>,
    likes: Option<i64>,
    ended: bool,
}

/// 发消息的人：财富等级（PayGrade，页面上蓝色菱形里的数字）、本主播粉丝团等级与团名（金色心形）
#[derive(Debug, Default)]
struct Who {
    uid: u64,
    nick: String,
    pay: Option<u64>,
    fans: Option<u64>,
    club: String,
}

#[derive(Debug)]
struct Chat {
    msg_id: u64,
    at_ms: u64,
    who: Who,
    text: String,
}

#[derive(Debug)]
struct Gift {
    group: u64,
    at_ms: u64,
    who: Who,
    name: String,
    count: u64,
    /// 单个礼物值多少抖币
    diamonds: u64,
}

#[derive(Debug)]
struct Member {
    msg_id: u64,
    at_ms: u64,
    who: Who,
}

/// User：1 id、3 昵称、23 PayGrade（6 level）、24 FansClub（1 data：1 团名、2 level）
fn who(raw: Option<&[u8]>) -> Who {
    let Some(raw) = raw else { return Who::default() };
    let u = fields(raw).unwrap_or_default();
    let fans = bytes(&u, 24).and_then(fields).and_then(|f| bytes(&f, 1).and_then(fields));
    Who {
        uid: num(&u, 1).unwrap_or(0),
        nick: text(&u, 3),
        pay: bytes(&u, 23).and_then(fields).and_then(|g| num(&g, 6)).filter(|&n| n > 0).or_else(|| grade_in(raw)),
        fans: fans.as_ref().and_then(|d| num(d, 2)).filter(|&n| n > 0),
        club: fans.as_ref().map(|d| text(d, 1)).unwrap_or_default(),
    }
}

/// 等级图标地址里带着等级（`new_user_grade_level_v1_8.png`）：PayGrade 没给等级时从这里认
fn grade_in(raw: &[u8]) -> Option<u64> {
    let pat = b"user_grade_level_v";
    let rest = &raw[raw.windows(pat.len()).position(|w| w == pat)? + pat.len()..];
    let j = rest.iter().position(|&c| c == b'_')?;
    if j == 0 || !rest[..j].iter().all(u8::is_ascii_digit) { return None; }
    let d: String = rest[j + 1..].iter().take_while(|c| c.is_ascii_digit()).map(|&c| c as char).collect();
    d.parse().ok()
}

/// protobuf 线格式的一个字段：变长整数（含 64/32 位定长）或一段字节
enum F<'a> { N(u64), B(&'a [u8]) }

/// 只认四种线类型的极简读法（抖音的 proto 没有组）；格式不对返回 None
fn fields(mut b: &[u8]) -> Option<Vec<(u64, F<'_>)>> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let (&x, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(x & 0x7f) << (7 * i);
            if x < 0x80 { return Some(v); }
        }
        None
    }
    let mut out = vec![];
    while !b.is_empty() {
        let key = varint(&mut b)?;
        let f = match key & 7 {
            0 => F::N(varint(&mut b)?),
            1 => { let (x, r) = b.split_at_checked(8)?; b = r; F::N(u64::from_le_bytes(x.try_into().ok()?)) }
            5 => { let (x, r) = b.split_at_checked(4)?; b = r; F::N(u64::from(u32::from_le_bytes(x.try_into().ok()?))) }
            2 => { let n = usize::try_from(varint(&mut b)?).ok()?; let (x, r) = b.split_at_checked(n)?; b = r; F::B(x) }
            _ => return None,
        };
        out.push((key >> 3, f));
    }
    Some(out)
}

fn num(fs: &[(u64, F)], n: u64) -> Option<u64> {
    fs.iter().find_map(|(k, f)| match f { F::N(v) if *k == n => Some(*v), _ => None })
}
fn bytes<'a>(fs: &[(u64, F<'a>)], n: u64) -> Option<&'a [u8]> {
    fs.iter().find_map(|(k, f)| match f { F::B(v) if *k == n => Some(*v), _ => None })
}
fn text(fs: &[(u64, F)], n: u64) -> String {
    bytes(fs, n).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

fn parse(data: &[u8]) -> Result<Events, String> {
    let frame = fields(data).ok_or("PushFrame 格式不对")?;
    let mut ev = Events::default();
    // payload_type：msg = 直播间消息；hb 心跳、ack 等没有内容
    if text(&frame, 7) != "msg" { return Ok(ev); }
    let payload = bytes(&frame, 8).unwrap_or_default();
    let mut raw = vec![];
    let payload = if payload.starts_with(&[0x1f, 0x8b]) {
        // 上限 16 MB：一帧正常几 KB，防压缩炸弹
        flate2::read::GzDecoder::new(payload).take(16 << 20).read_to_end(&mut raw).map_err(|e| format!("解压失败：{e}"))?;
        &raw[..]
    } else { payload };
    let resp = fields(payload).ok_or("Response 格式不对")?;
    for (k, f) in &resp {
        let (1, F::B(m)) = (k, f) else { continue };
        let Some(m) = fields(m) else { continue };
        let Some(p) = bytes(&m, 2).and_then(fields) else { continue };
        // Common：2 消息编号、4 发出时间（毫秒）
        let common = bytes(&p, 1).and_then(fields).unwrap_or_default();
        let msg_id = num(&common, 2).or(num(&m, 3)).unwrap_or(0);
        let at_ms = num(&common, 4).filter(|&t| t > 0).unwrap_or_else(|| now() as u64 * 1000);
        match text(&m, 1).as_str() {
            "WebcastChatMessage" => {
                let t = text(&p, 3);
                if t.trim().is_empty() { continue; }
                ev.chats.push(Chat { msg_id, at_ms, who: who(bytes(&p, 2)), text: t });
            }
            // GiftMessage：4 组数、5 连击累计、6 combo 数、7 送礼人、11 组编号、15 GiftStruct（12 抖币、16 名字）
            "WebcastGiftMessage" => {
                let gift = bytes(&p, 15).and_then(fields).unwrap_or_default();
                let count = num(&p, 5).max(num(&p, 6)).unwrap_or(1).max(1) * num(&p, 4).filter(|&g| g > 1).unwrap_or(1);
                ev.gifts.push(Gift { group: num(&p, 11).filter(|&g| g > 0).unwrap_or(msg_id), at_ms, who: who(bytes(&p, 7)),
                    name: text(&gift, 16), count, diamonds: num(&gift, 12).unwrap_or(0) });
            }
            // MemberMessage：2 进来的人
            "WebcastMemberMessage" => ev.members.push(Member { msg_id, at_ms, who: who(bytes(&p, 2)) }),
            "WebcastRoomUserSeqMessage" => ev.online = num(&p, 3).map(|n| n as i64).or(ev.online),
            "WebcastLikeMessage" => ev.likes = num(&p, 3).map(|n| n as i64).or(ev.likes),
            "WebcastControlMessage" => ev.ended |= num(&p, 2) == Some(3),
            _ => {}
        }
    }
    Ok(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(mut v: u64, out: &mut Vec<u8>) {
        while v >= 0x80 { out.push(v as u8 | 0x80); v >>= 7; }
        out.push(v as u8);
    }
    fn n(k: u64, v: u64) -> Vec<u8> { let mut o = vec![]; varint(k << 3, &mut o); varint(v, &mut o); o }
    fn b(k: u64, v: &[u8]) -> Vec<u8> { let mut o = vec![]; varint(k << 3 | 2, &mut o); varint(v.len() as u64, &mut o); o.extend_from_slice(v); o }
    fn msg(method: &str, payload: Vec<u8>) -> Vec<u8> { b(1, &[b(1, method.as_bytes()), b(2, &payload)].concat()) }

    fn push(resp: Vec<u8>) -> Vec<u8> {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        gz.write_all(&resp).unwrap();
        [b(7, b"msg"), b(8, &gz.finish().unwrap())].concat()
    }

    #[test]
    fn parses_chat_online_likes_and_end() {
        let common = b(1, &[n(2, 77), n(4, 1_796_000_000_123)].concat());
        let user = [n(1, 42), b(3, "观众甲".as_bytes()), b(23, &n(6, 13)), b(24, &b(1, &[b(1, "大美团".as_bytes()), n(2, 3)].concat()))].concat();
        let chat = [common.clone(), b(2, &user), b(3, "多少钱".as_bytes())].concat();
        let gift = [common.clone(), n(4, 1), n(5, 10), b(7, &user), n(11, 9001), b(15, &[n(12, 1), b(16, "小心心".as_bytes())].concat())].concat();
        // 没有 PayGrade、只有等级图标地址的人
        let plain = [n(1, 43), b(3, b"B"), b(21, b"https://p11-webcast.douyinpic.com/img/webcast/new_user_grade_level_v1_8.png~tplv-obj.image")].concat();
        let resp = [msg("WebcastChatMessage", chat), msg("WebcastRoomUserSeqMessage", n(3, 7430)), msg("WebcastLikeMessage", n(3, 855442)),
            msg("WebcastGiftMessage", gift), msg("WebcastMemberMessage", [common, b(2, &plain)].concat())].concat();
        let ev = parse(&push(resp)).unwrap();
        assert_eq!(ev.chats.len(), 1);
        let c = &ev.chats[0];
        assert_eq!((c.msg_id, c.at_ms, c.who.uid, c.who.nick.as_str(), c.text.as_str()), (77, 1_796_000_000_123, 42, "观众甲", "多少钱"));
        assert_eq!((c.who.pay, c.who.fans, c.who.club.as_str()), (Some(13), Some(3), "大美团"));
        let g = &ev.gifts[0];
        assert_eq!((g.group, g.name.as_str(), g.count, g.diamonds, g.who.uid), (9001, "小心心", 10, 1, 42));
        let m = &ev.members[0].who;
        assert_eq!((m.uid, m.pay, m.fans), (43, Some(8), None));
        assert_eq!((ev.online, ev.likes, ev.ended), (Some(7430), Some(855442), false));
        assert!(parse(&push(msg("WebcastControlMessage", n(2, 3)))).unwrap().ended);
        // 心跳、坏数据：不报内容、不 panic
        assert!(parse(&b(7, b"hb")).unwrap().chats.is_empty());
        assert!(parse(&[0xff, 0xff, 0xff]).is_err());
        assert!(parse(&[b(7, b"msg"), b(8, &[0x1f, 0x8b, 1, 2])].concat()).is_err());
    }

    #[test]
    fn normalizes_only_live_rooms_with_douyin_cdn_flv() {
        let mut v = json!({"data":{"data":[{"id_str":"7713964599480945471","status":2,"title":"韩系 清货","owner":{"nickname":"路路","id_str":"1518846077306620"},
            "admin_user_ids_str":["939449347225209"],"cover":{"url_list":["https://p3-webcast.douyinpic.com/a.image"]},
            "stream_url":{"default_resolution":"HD1","flv_pull_url":{"HD1":"http://pull-t5.douyincdn.com/stage/stream-1_hd.flv?expire=1&sign=x","SD1":"http://pull-t5.douyincdn.com/stage/stream-1_ld.flv"}}}]}});
        let (j, staff) = normalize(&v.to_string()).unwrap();
        assert_eq!(j["data"]["liveInfo"]["liveId"], "douyin-7713964599480945471");
        assert!(j["data"]["liveInfo"]["streamUrl"].as_str().unwrap().contains("_hd.flv"));
        assert_eq!((j["author"].as_str(), j["data"]["liveDescription"].as_str()), (Some("路路"), Some("韩系 清货")));
        assert!(staff.contains(&1518846077306620) && staff.contains(&939449347225209));
        v["data"]["data"][0]["status"] = json!(4);
        assert!(normalize(&v.to_string()).is_none());
        for u in ["http://evil.test/stream.flv", "http://pull.douyincdn.com.evil.test/a.flv", "http://u@pull.douyincdn.com/a.flv", "http://pull.douyincdn.com:8080/a.flv", "http://pull.douyincdn.com/a/index.m3u8", "ftp://pull.douyincdn.com/a.flv"] {
            assert!(!stream_ok(u), "{u}");
        }
    }

    #[test]
    fn room_from_push_url_only() {
        let u = |s: &str| s.parse::<hudsucker::hyper::Uri>().unwrap();
        assert_eq!(room_of(&u("wss://webcast100-ws-web-lq.douyin.com/webcast/im/push/v2/?app_name=douyin_web&room_id=7713964599480945471&x=1")).as_deref(), Some("douyin-7713964599480945471"));
        assert!(room_of(&u("wss://evil.test/webcast/im/push/v2/?room_id=1")).is_none());
        assert!(room_of(&u("wss://a.douyin.com/webcast/im/push/v2/?room_id=../1")).is_none());
        assert!(room_of(&u("wss://a.douyin.com/other?room_id=1")).is_none());
    }

    #[test]
    fn promotion_is_link_plus_price() {
        let v = json!({"promotions":[{"promotion_id":"385","title":"外套","cover":"https://x/a.webp","min_price":7990,"index":0,"hot_atmosphere":{"sale_num":"5611"}}]});
        let q = promotion(&v).unwrap();
        assert_eq!((q["product_id"].as_str(), q["selling_price"].as_i64(), q["list_id"].as_i64(), q["sold"].as_i64()), (Some("385-7990"), Some(7990), Some(1), Some(5611)));
        assert!(promotion(&json!({"status_code":0})).is_none());
    }
}
