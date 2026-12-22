//! 群的今天：关注的群点开先看「今天聊了什么」——用户的模型把今天的消息归成最多 5 个话题，按条数算占比，
//! 每个话题一句标题、一句结论，点开是原话。结果按群存一份 JSON（只留当天），新消息攒到 NEW_MIN 条才重整，不是每次打开都花额度。
//! 关注的人：复用关注作者（platform = wechat-local）。有 author_id 的按微信号认（键 `id:<wxid>`，同名不串人）；
//! 只存了名字的旧关注仍按显示名认，重新关注一次即改成按微信号；他今天的发言按 SEG_GAP 切段，
//! 同一次模型调用里给每段一个类型（分享 / 解答 / 观点 / 闲聊）和一句主题，闲聊由界面折叠。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{Local, TimeZone};
use serde_json::{json, Value};

use crate::insights::{cut, parse_json};

/// 缓存之后又来了多少条才重整
const NEW_MIN: usize = 20;
// ponytail: 一天超过 1500 条只送最后 1500 条，真遇到再分批
const MAX_MSGS: usize = 1500;
/// 同一个人两条发言隔多久算新的一段（秒）
const SEG_GAP: i64 = 600;
/// 正在整理的群：同一个群同时只发一次
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

const SYS: [&str; 2] = [
    "你在替用户读一个微信群今天的聊天。把消息按话题归类：最多 5 个话题，按讨论量从多到少；寒暄、拍一拍、表情、零散闲聊不归入任何话题。\
每个话题：title 一句话标题（不超过 20 字，说清在聊什么）；summary 一句话说讨论出了什么（不超过 50 字，有结论写结论，有人给了解法写谁给了什么）；ids 属于这个话题的消息编号。\
other 用一句话列出没归入话题的零碎内容（不超过 30 字）。只回 JSON：{\"topics\":[{\"title\":\"\",\"summary\":\"\",\"ids\":[1,2]}],\"other\":\"\"}",
    "You are reading today's messages in a WeChat group for the user. Group them by topic: at most 5 topics, most discussed first; greetings, pokes, stickers and scattered small talk belong to no topic. \
Each topic: title — one line saying what was discussed (max 12 words); summary — one sentence on what came out of it (max 30 words; name who offered a fix if someone did); ids — the message numbers in it. \
other — one line listing the leftover bits (max 15 words). Reply with JSON only: {\"topics\":[{\"title\":\"\",\"summary\":\"\",\"ids\":[1,2]}],\"other\":\"\"}",
];

/// 有关注的人发言时接在系统提示后面
const SYS_PEOPLE: [&str; 2] = [
    "\n另外，输入末尾列出了用户关注的人今天的发言段。给每段一个 kind：share（分享链接、资料、经验、成果）、answer（回答别人的问题）、view（发表观点、判断）、chat（寒暄、附和、闲聊）；\
title 一句话说这段在讲什么（不超过 20 字）。在 JSON 里加 \"people\":[{\"seg\":0,\"kind\":\"share\",\"title\":\"\"}]",
    "\nAlso, the end of the input lists segments of what the people the user follows said today. Give each segment a kind: share (links, material, experience, results), answer (answering someone's question), view (an opinion or judgement), chat (greetings, agreeing, small talk); \
title — one line on what the segment is about (max 12 words). Add to the JSON \"people\":[{\"seg\":0,\"kind\":\"share\",\"title\":\"\"}]",
];

fn path(data: &Path, username: &str) -> PathBuf {
    data.join("group_today").join(format!("{}.json", username.replace(['/', '\\', ':'], "_")))
}

fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// 今天的消息（不含系统提示）
pub fn messages(chat: &Value) -> Vec<Value> {
    let day = today();
    chat["messages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|m| m["system"] != true && Local.timestamp_opt(m["ts"].as_i64().unwrap_or(0), 0).single().map(|t| t.format("%Y-%m-%d").to_string()) == Some(day.clone()))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// 存着的今天的结果；不是今天的当没有
pub fn cached(data: &Path, username: &str) -> Option<Value> {
    std::fs::read_to_string(path(data, username)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| v["date"] == today().as_str())
}

/// 要不要重整：没有今天的结果，或之后又来了 NEW_MIN 条以上，或今天发过言的关注的人里有上次没整理到的（刚关注的）
pub fn stale(c: &Option<Value>, total: usize, want: &[String]) -> bool {
    c.as_ref().map_or(total > 0, |c| {
        let had: Vec<&str> = c["people_keys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        total >= c["total"].as_u64().unwrap_or(0) as usize + NEW_MIN || want.iter().any(|w| !had.contains(&w.as_str()))
    })
}

/// 关注的人的键：有微信号用 `id:<wxid>`，旧的只有名字就用名字
pub fn follow_key(a: &Value) -> Option<String> {
    let id = a["author_id"].as_str().unwrap_or("").trim();
    if !id.is_empty() { return Some(format!("id:{id}")) }
    a["author"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(String::from)
}

/// 这条消息是不是这个人发的：按微信号的只认微信号，按名字的旧关注才比显示名
fn is(m: &Value, key: &str) -> bool {
    match key.strip_prefix("id:") { Some(id) => m["from_id"].as_str() == Some(id), None => m["from"].as_str() == Some(key) }
}

/// 关注的人里今天在这个群发过言的
pub fn present(msgs: &[Value], followed: &[String]) -> Vec<String> {
    followed.iter().filter(|n| msgs.iter().any(|m| is(m, n))).cloned().collect()
}

/// 每个关注的人的发言段：同一个人前后两条隔不到 SEG_GAP 算一段（中间夹着别人的话也算）
fn segments(msgs: &[Value], people: &[String]) -> Vec<(String, Vec<usize>)> {
    let mut out = vec![];
    for p in people {
        let mut cur: Vec<usize> = vec![];
        for (i, m) in msgs.iter().enumerate().filter(|(_, m)| is(m, p)) {
            if let Some(&last) = cur.last() {
                if m["ts"].as_i64().unwrap_or(0) - msgs[last]["ts"].as_i64().unwrap_or(0) > SEG_GAP {
                    out.push((p.clone(), std::mem::take(&mut cur)));
                }
            }
            cur.push(i);
        }
        if !cur.is_empty() {
            out.push((p.clone(), cur));
        }
    }
    out
}

fn quote(m: &Value) -> Value {
    json!({ "id": m["id"], "ts": m["ts"], "from": m["from"], "text": m["text"] })
}

/// 模型的归类 → 每个话题的条数与原话；编号去重、越界的丢掉，一条只归一个话题
fn build(msgs: &[Value], out: &Value, segs: &[(String, Vec<usize>)], want: &[String]) -> Value {
    let mut used = HashSet::new();
    let mut topics: Vec<Value> = out["topics"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .take(5)
        .filter_map(|t| {
            let ids: Vec<usize> = t["ids"].as_array()?.iter().filter_map(|i| i.as_u64().map(|i| i as usize)).filter(|&i| i < msgs.len() && used.insert(i)).collect();
            (!ids.is_empty()).then(|| {
                let quotes: Vec<Value> = ids.iter().map(|&i| quote(&msgs[i])).collect();
                json!({ "title": t["title"], "summary": t["summary"], "count": ids.len(), "msgs": quotes })
            })
        })
        .collect();
    topics.sort_by_key(|t| std::cmp::Reverse(t["count"].as_u64().unwrap_or(0)));
    let speakers = msgs.iter().filter_map(|m| m["from"].as_str()).filter(|s| !s.is_empty()).collect::<HashSet<_>>().len();
    // 关注的人：每段配上模型给的类型与主题（没给的当闲聊、用第一句当主题），每人的段新的在前
    let ai: Vec<Value> = out["people"].as_array().cloned().unwrap_or_default();
    let people: Vec<Value> = want
        .iter()
        .map(|p| {
            let mut ss: Vec<Value> = segs
                .iter()
                .enumerate()
                .filter(|(_, (n, _))| n == p)
                .map(|(k, (_, ids))| {
                    let a = ai.iter().find(|x| x["seg"].as_u64() == Some(k as u64));
                    let kind = a.and_then(|a| a["kind"].as_str()).filter(|k| ["share", "answer", "view", "chat"].contains(k)).unwrap_or("chat");
                    let title = a.and_then(|a| a["title"].as_str()).filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| cut(msgs[ids[0]]["text"].as_str().unwrap_or(""), 30));
                    json!({ "kind": kind, "title": title, "ts": msgs[ids[0]]["ts"], "msgs": ids.iter().map(|&i| quote(&msgs[i])).collect::<Vec<_>>() })
                })
                .collect();
            ss.reverse();
            let count: usize = ss.iter().map(|s| s["msgs"].as_array().map_or(0, Vec::len)).sum();
            // 按微信号认的显示这个人今天最近一次的群名片
            let name = if p.starts_with("id:") { msgs.iter().rev().find(|m| is(m, p)).and_then(|m| m["from"].as_str()).unwrap_or(p.as_str()).to_string() } else { p.clone() };
            json!({ "name": name, "key": p, "count": count, "segs": ss })
        })
        .collect();
    json!({ "date": today(), "total": msgs.len(), "speakers": speakers, "topics": topics,
        "other": { "count": msgs.len() - used.len(), "summary": out["other"] }, "people": people, "people_keys": want })
}

/// 整理完从 RUNNING 里拿掉。用 Drop：请求中途断开（用户关页面）时 future 被丢弃，后面的代码不会执行，
/// 不这样的话这个群会一直报「在整理」直到重启
struct Running(String);
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(s) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            s.remove(&self.0);
        }
    }
}

/// 整理一次并存下；同一个群正在整理时直接说在整理
pub async fn run(data: &Path, username: &str, msgs: Vec<Value>, followed: &[String], cfg: &crate::llm::Cfg, en: bool) -> Result<Value, String> {
    if !RUNNING.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashSet::new).insert(username.to_string()) {
        return Ok(json!({ "running": true }));
    }
    let _running = Running(username.to_string());
    // 存完整条数：stale() 拿完整条数比；存截断后的（最多 MAX_MSGS）会让一天超过 MAX_MSGS + NEW_MIN 条的群每次打开都重整、调模型
    let full = msgs.len();
    async {
        let msgs = &msgs[msgs.len().saturating_sub(MAX_MSGS)..];
        let want = present(msgs, followed);
        let segs = segments(msgs, &want);
        let mut input = msgs
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let t = Local.timestamp_opt(m["ts"].as_i64().unwrap_or(0), 0).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default();
                format!("{i} {t} {}：{}", m["from"].as_str().unwrap_or(""), cut(m["text"].as_str().unwrap_or(""), 200).replace('\n', " "))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut sys = SYS[en as usize].to_string();
        if !segs.is_empty() {
            sys.push_str(SYS_PEOPLE[en as usize]);
            input.push_str("\n");
            for (k, (p, ids)) in segs.iter().enumerate() {
                input.push_str(&format!("\nS{k} {p}：{}", ids.iter().map(usize::to_string).collect::<Vec<_>>().join(",")));
            }
        }
        let out = parse_json(&crate::llm::chat(cfg, &cfg.model_fast, &sys, &input).await?)?;
        let mut v = build(msgs, &out, &segs, &want);
        v["total"] = json!(full);
        let p = path(data, username);
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        std::fs::write(&p, v.to_string()).map_err(|e| e.to_string())?;
        Ok(v)
    }
    .await
}

/// 今天 @ 了你的消息（消息自带的 @ 名单，不靠模型认）：谁、几点、原话；你引用回复过它（引用的消息编号对得上）就带上你回的那句。
/// 没回的排前面（没认出的不标，用户自己看）
pub fn at_you(msgs: &[Value]) -> Value {
    let replies: Vec<&Value> = msgs.iter().filter(|m| m["self"] == true && m["quote"]["id"].is_string()).collect();
    let mut out: Vec<Value> = msgs
        .iter()
        .filter(|m| m["at_me"] == true)
        .map(|m| {
            let mut x = json!({ "id": m["id"], "who": m["from"], "ts": m["ts"], "text": m["text"] });
            if let Some(r) = m["svr"].as_str().and_then(|s| replies.iter().find(|r| r["quote"]["id"] == s)) {
                x["re"] = json!({ "ts": r["ts"], "text": r["text"] });
            }
            x
        })
        .collect();
    out.sort_by_key(|x| (x["re"].is_object(), x["ts"].as_i64().unwrap_or(0)));
    json!(out)
}

/// 怎么取「群的今天」：界面看（auto = 攒够新消息且这一类是自动时顺手整理）、界面点「整理今天」（强制）、Bot 派的（有新消息才整理、不过三档）
#[derive(Clone, Copy, PartialEq)]
pub enum Ask {
    View { auto: bool },
    Force,
    Chat,
}

/// 群的今天（界面 GET / POST 与 Bot 派活共用）。返回存着的或刚整理的结果，另带：
/// now_total（现在今天几条）、reused（Bot 派的：今天已整理过且没攒够新消息，直接用、没调模型）、
/// covered（实际整理到哪段：from / to 是第一、最后一条的时间，cut_before = 这个时间之前的没取到——本机只读最近 READ 条、一次最多送 MAX_MSGS 条）
pub async fn load(app: &crate::store::Shared, username: &str, ask: Ask, cfg: Option<(crate::llm::Cfg, bool)>) -> Result<Value, (u16, String)> {
    const READ: usize = 2000;
    let (a, u) = (app.clone(), username.to_string());
    let chat = tokio::task::spawn_blocking(move || {
        let dir = crate::store::setting(&a.db(), "wechat_local_dir", "");
        crate::wechat_local::chat_cached(&a.data, (!dir.is_empty()).then_some(dir.as_str()), &u, READ, false)
    })
    .await
    .map_err(|e| (500, e.to_string()))?
    .map_err(|e| (400, e))?;
    let mut chat = chat;
    crate::api::msg_ids(&mut chat);
    let msgs = messages(&chat);
    let old = cached(&app.data, username);
    let total = msgs.len();
    let followed: Vec<String> = crate::follows::authors(&app.db()).iter().filter(|a| a["platform"] == "wechat-local").filter_map(follow_key).collect();
    let want = present(&msgs, &followed);
    let gname = chat["name"].as_str().unwrap_or(username).to_string();
    // 没取全：本机缓存读满 READ 条且第一条就是今天的 → 更早的没读到；一天超过 MAX_MSGS 条只送最后 MAX_MSGS 条
    let read_full = chat["messages"].as_array().is_some_and(|m| m.len() >= READ) && msgs.first().is_some_and(|m| chat["messages"][0]["ts"] == m["ts"]);
    let first_sent = msgs.get(total.saturating_sub(MAX_MSGS)).and_then(|m| m["ts"].as_i64());
    let cut_before = if total > MAX_MSGS { first_sent } else if read_full { msgs.first().and_then(|m| m["ts"].as_i64()) } else { None };
    let covered = json!({ "from": first_sent, "to": msgs.last().map(|m| m["ts"].clone()), "cut_before": cut_before });
    let title = format!("整理「{gname}」的今天");
    let due = total > 0 && stale(&old, total, &want);
    let go = match ask {
        Ask::Force => true,
        Ask::Chat => stale(&old, total, &want),
        Ask::View { auto } => auto && due && crate::tasks::gate(app, "group_today", &title),
    };
    if let Some((cfg, en)) = cfg.filter(|_| go && total > 0) {
        let origin = match ask { Ask::Force => "ui", Ask::Chat => "chat", Ask::View { .. } => "auto" };
        let at_src = msgs.clone();
        let run = run(&app.data, username, msgs, &followed, &cfg, en);
        let mut v = crate::tasks::track(app, "group_today", origin, username, &title, run, |_| format!("「{gname}」今天的要点整理好了")).await.map_err(|e| (502, e))?;
        v["now_total"] = json!(total);
        v["name"] = json!(gname);
        v["covered"] = covered;
        v["at_you"] = at_you(&at_src);
        return Ok(v);
    }
    let mut v = old.unwrap_or_else(|| json!({}));
    v["now_total"] = json!(total);
    // 界面先拿存着的显示，该重整时再要一次 auto=1
    v["stale"] = json!(due);
    v["name"] = json!(gname);
    v["covered"] = covered;
    v["reused"] = json!(ask == Ask::Chat && v["topics"].is_array());
    v["at_you"] = at_you(&msgs);
    // 刚关注、还没整理到的人：界面写「重新整理后出现」
    v["people_pending"] = json!(want.iter().filter(|w| !v["people_keys"].as_array().is_some_and(|a| a.iter().any(|x| x == w.as_str()))).collect::<Vec<_>>());
    Ok(v)
}

#[cfg(test)]
mod tests {
    /// @ 了你的消息由消息自带的 @ 名单认；你引用回复过（引用的编号对得上）带上你回的那句，没回的排前面
    #[test]
    fn at_you_marks_replied() {
        let msgs = vec![
            json!({ "id": "1", "from": "Amy", "ts": 100, "text": "加两个类目", "at_me": true, "svr": "s1" }),
            json!({ "id": "2", "from": "小林", "ts": 200, "text": "你看下", "at_me": true, "svr": "s2" }),
            json!({ "id": "3", "from": "我", "ts": 150, "text": "好", "self": true, "quote": { "id": "s1", "from": "Amy", "text": "加两个类目" } }),
            json!({ "id": "4", "from": "丙", "ts": 120, "text": "没 @ 你" }),
        ];
        let v = at_you(&msgs);
        let a = v.as_array().unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["who"], "小林", "没回的在前");
        assert_eq!(a[1]["re"]["text"], "好");
    }

    use super::*;

    #[test]
    fn build_counts_and_dedups() {
        let msgs: Vec<Value> = (0..6).map(|i| json!({ "id": i, "ts": 0, "from": if i % 2 == 0 { "a" } else { "b" }, "text": "x" })).collect();
        let out = json!({ "topics": [ { "title": "小", "ids": [5] }, { "title": "大", "ids": [0, 1, 2, 9] }, { "title": "重复", "ids": [1] } ], "other": "零碎" });
        let v = build(&msgs, &out, &[], &[]);
        assert_eq!(v["topics"].as_array().unwrap().len(), 2, "越界、全重复的话题丢掉");
        assert_eq!(v["topics"][0]["title"], "大");
        assert_eq!(v["topics"][0]["count"], 3);
        assert_eq!(v["other"]["count"], 2);
        assert_eq!(v["speakers"], 2);
        assert!(stale(&None, 1, &[]) && !stale(&None, 0, &[]));
        assert!(!stale(&Some(v.clone()), 6 + NEW_MIN - 1, &[]) && stale(&Some(v.clone()), 6 + NEW_MIN, &[]));
        assert!(stale(&Some(v), 6, &["a".into()]), "刚关注的人要重整");
    }

    #[test]
    fn running_released_when_dropped() {
        let g = Running("g1".into());
        RUNNING.lock().unwrap().get_or_insert_with(HashSet::new).insert("g1".into());
        drop(g);
        assert!(!RUNNING.lock().unwrap().as_ref().unwrap().contains("g1"), "中途丢弃也要放开");
    }

    #[test]
    fn people_segments() {
        let m = |ts: i64, from: &str| json!({ "id": ts, "ts": ts, "from": from, "text": format!("{from}{ts}") });
        let msgs = vec![m(0, "a"), m(100, "b"), m(300, "a"), m(2000, "a"), m(2100, "c")];
        let want = present(&msgs, &["a".into(), "z".into()]);
        assert_eq!(want, vec!["a".to_string()], "没发言的不算");
        let segs = segments(&msgs, &want);
        assert_eq!(segs.iter().map(|s| s.1.clone()).collect::<Vec<_>>(), vec![vec![0, 2], vec![3]], "隔 10 分钟以上切段，中间夹别人的话不切");
        let v = build(&msgs, &json!({ "topics": [], "people": [{ "seg": 0, "kind": "share", "title": "发了链接" }, { "seg": 1, "kind": "bad" }] }), &segs, &want);
        let p = &v["people"][0];
        assert_eq!(p["count"], 3);
        assert_eq!(p["segs"][0]["kind"], "chat", "新的在前；不认识的类型当闲聊");
        assert_eq!(p["segs"][0]["title"], "a2000", "没给主题用第一句");
        assert_eq!(p["segs"][1]["title"], "发了链接");
        assert_eq!(v["people_keys"], json!(["a"]));
        // 同名两个人：按微信号关注的只认那一个
        let n = |ts: i64, id: &str| json!({ "id": ts, "ts": ts, "from": "同名", "from_id": id, "text": "x" });
        let two = vec![n(0, "wx1"), n(10, "wx2")];
        let segs = segments(&two, &present(&two, &["id:wx1".into()]));
        assert_eq!(segs, vec![("id:wx1".to_string(), vec![0])], "同名不串人");
        assert_eq!(follow_key(&json!({ "author": "老名字" })).as_deref(), Some("老名字"));
    }
}
