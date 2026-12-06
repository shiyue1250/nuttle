//! 微信聊天记录导入：电脑版微信 4.1.13 起，多选聊天记录 → 转发 → 其他应用，会导出一个 ZIP，里面有 `聊天记录.txt`
//! （图片、文件等附件也在 ZIP 里）。用户在控制台把 ZIP 或 txt 交进来，这里解析成「聊天记录 + 消息」，
//! 走 ingest_batch + 平台包 wechat-chat 的映射卡入库。只读用户自己导出的文件，不碰微信。
//!
//! txt 格式（参考开源项目 WeChatBridge 的解析，未见官方文档）：
//! ```text
//! ·发送者
//! 2026年10月15日 14:30
//! 正文（可多行）
//! ·下一个发送者
//! ...
//! ```
//! 第一行必须就是这样的表头，否则不认（宁可报错，也不把别的 txt 当聊天记录）。

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate, TimeZone};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, now, Shared};

const MAX_TXT: u64 = 16 * 1024 * 1024;

pub struct Message {
    pub sender: String,
    pub time: i64,
    pub text: String,
}

/// `2026年10月15日 14:30` → 本机时区的 unix 秒
fn parse_time(line: &str) -> Option<i64> {
    let (date, hm) = line.trim().split_once(' ')?;
    let (y, rest) = date.split_once('年')?;
    let (m, rest) = rest.split_once('月')?;
    let d = rest.strip_suffix('日')?;
    let (h, mi) = hm.split_once(':')?;
    let num = |s: &str| s.trim().parse::<u32>().ok();
    let dt = NaiveDate::from_ymd_opt(y.trim().parse().ok()?, num(m)?, num(d)?)?.and_hms_opt(num(h)?, num(mi)?, 0)?;
    Local.from_local_datetime(&dt).earliest().map(|t| t.timestamp())
}

/// 解析 聊天记录.txt；不是这个格式返回 None
pub fn parse_txt(text: &str) -> Option<Vec<Message>> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let header = |i: usize| -> Option<(String, i64)> {
        let name = lines.get(i)?.strip_prefix('·')?;
        Some((name.to_string(), parse_time(lines.get(i + 1)?)?))
    };
    header(0)?;
    let mut out: Vec<Message> = vec![];
    let mut i = 0;
    while i < lines.len() {
        if let Some((sender, time)) = header(i) {
            out.push(Message { sender, time, text: String::new() });
            i += 2;
            continue;
        }
        if let Some(m) = out.last_mut() {
            if !m.text.is_empty() || !lines[i].trim().is_empty() {
                m.text.push_str(lines[i]);
                m.text.push('\n');
            }
        }
        i += 1;
    }
    for m in &mut out {
        m.text = m.text.trim_end().to_string();
    }
    Some(out)
}

/// 从 ZIP 里找聊天记录：优先 聊天记录.txt，否则取解析出消息最多的 txt。返回 (正文, 附件数)
fn from_zip(bytes: &[u8]) -> Result<(String, usize), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("不是有效的 ZIP：{e}"))?;
    let (mut best, mut best_n, mut attachments) = (None::<(bool, String)>, 0usize, 0usize);
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().to_string();
        if !name.to_lowercase().ends_with(".txt") || f.size() > MAX_TXT {
            attachments += 1;
            continue;
        }
        let mut s = String::new();
        if f.read_to_string(&mut s).is_err() {
            attachments += 1;
            continue;
        }
        let Some(msgs) = parse_txt(&s) else {
            attachments += 1;
            continue;
        };
        let native = name.rsplit('/').next() == Some("聊天记录.txt");
        let better = match &best {
            None => true,
            Some((was_native, _)) => (native && !was_native) || (native == *was_native && msgs.len() > best_n),
        };
        if better {
            best_n = msgs.len();
            best = Some((native, s));
        }
    }
    best.map(|(_, s)| (s, attachments)).ok_or_else(|| "ZIP 中未找到微信导出的聊天记录（聊天记录.txt）".into())
}

fn title_of(senders: &[String], file_name: &str) -> String {
    // 文件名有意义（不是默认的「聊天记录」）就用文件名
    let stem = Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or("").trim();
    if !stem.is_empty() && !stem.starts_with("聊天记录") && !stem.starts_with("WeixinShare") {
        return stem.to_string();
    }
    match senders.len() {
        0 => "聊天记录".into(),
        1..=3 => format!("{} 的聊天记录", senders.join("、")),
        n => format!("{} 等 {n} 人的聊天记录", senders[..2].join("、")),
    }
}

/// 一份导出文件解析后的样子
struct Export {
    id: String,
    name: String,
    msgs: Vec<Message>,
    attachments: usize,
    /// 导入时间（原始文件的修改时间）
    at: i64,
}

fn read_export(bytes: &[u8]) -> Result<(String, usize), String> {
    if bytes.starts_with(b"PK") {
        from_zip(bytes)
    } else {
        Ok((String::from_utf8(bytes.to_vec()).map_err(|_| "不是 UTF-8 文本，也不是 ZIP")?, 0))
    }
}

/// 用户对聊天记录做过的决定（settings `wechat_chat`）：手动合并（文件 id → 并入的聊天 id）、改名、「我」是哪些昵称。
/// 聊天与消息都由「原始导出文件 + 这些决定」重新算出来，所以合并、拆开、改名都不丢数据
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Decisions {
    #[serde(default)]
    pub merge: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub names: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "self")]
    pub me: Vec<String>,
}

pub fn decisions(db: &rusqlite::Connection) -> Decisions {
    serde_json::from_str(&store::setting(db, "wechat_chat", "{}")).unwrap_or_default()
}

fn save_decisions(db: &rusqlite::Connection, d: &Decisions) -> Result<(), String> {
    store::set_setting(db, "wechat_chat", &serde_json::to_string(d).unwrap_or_default()).map_err(|e| e.to_string())
}

/// 一条消息的身份：发送者 + 时间 + 正文 + 同一分钟里第几条一模一样的（微信时间只到分钟，连发两个「哈哈」要分得开）
type Key = (String, i64, String, usize);

fn keys(msgs: &[Message]) -> Vec<Key> {
    let mut seen: HashMap<(&str, i64, &str), usize> = HashMap::new();
    msgs.iter()
        .map(|m| {
            let n = seen.entry((m.sender.as_str(), m.time, m.text.as_str())).or_default();
            *n += 1;
            (m.sender.clone(), m.time, m.text.clone(), *n)
        })
        .collect()
}

struct Chat {
    id: String,
    files: Vec<String>,
    names: Vec<String>,
    attachments: usize,
    imported_at: i64,
    /// (时间, 文件序, 文件内序) 排序；同一条消息只留一份
    msgs: std::collections::BTreeMap<(i64, usize, usize), Key>,
    seen: HashSet<Key>,
}

/// 按导入顺序把导出文件归到聊天里：手动合并过的进指定聊天；和已有聊天有一条以上相同消息的自动并入（同一个群 / 同一个人分几次转发）；
/// 其余各自成一个聊天，聊天 id = 第一份文件的 id（以前一份文件就是一个聊天，id 不变）
fn group(exports: &[Export], d: &Decisions) -> Vec<Chat> {
    let ids: HashSet<&str> = exports.iter().map(|e| e.id.as_str()).collect();
    let mut chats: Vec<Chat> = vec![];
    for (fi, e) in exports.iter().enumerate() {
        let ks = keys(&e.msgs);
        // 手动合并的目标先认（目标文件导入得更晚也行，聊天 id 就用目标的）；目标文件已不在了就当没合并过
        let manual = d.merge.get(&e.id).filter(|to| ids.contains(to.as_str()));
        let want = manual.unwrap_or(&e.id);
        let target = chats
            .iter()
            .position(|c| &c.id == want)
            .or_else(|| if manual.is_some() { None } else { chats.iter().position(|c| ks.iter().any(|k| c.seen.contains(k))) });
        let c = match target {
            Some(i) => &mut chats[i],
            None => {
                chats.push(Chat { id: want.clone(), files: vec![], names: vec![], attachments: 0, imported_at: 0, msgs: Default::default(), seen: Default::default() });
                chats.last_mut().unwrap()
            }
        };
        c.files.push(e.id.clone());
        c.names.push(e.name.clone());
        c.attachments += e.attachments;
        c.imported_at = c.imported_at.max(e.at);
        for (mi, k) in ks.into_iter().enumerate() {
            if c.seen.insert(k.clone()) {
                c.msgs.insert((k.1, fi, mi), k);
            }
        }
    }
    chats
}

fn short_hash(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// 数据目录里保存的全部原始导出文件，按导入时间排
fn load_exports(dir: &Path) -> Vec<Export> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "zip" || x == "txt"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    files.sort();
    let names: HashMap<String, String> = std::fs::read_to_string(dir.join("names.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    files
        .into_iter()
        .filter_map(|(t, p)| {
            let id = p.file_stem()?.to_str()?.to_string();
            let at = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            let (text, attachments) = read_export(&std::fs::read(&p).ok()?).ok()?;
            let msgs = parse_txt(&text)?;
            Some(Export { name: names.get(&id).cloned().unwrap_or_default(), id, msgs, attachments, at })
        })
        .collect()
}

/// 从原始导出文件重新算出全部聊天与消息，替换库里 wechat-chat 的原始记录与实体。
/// 读文件、分组、算行都在全局库锁外，只在替换写入时拿锁
pub fn rebuild(app: &Shared) -> Result<Vec<Value>, String> {
    let dir = app.data.join("wechat-chat");
    let exports = load_exports(&dir);
    let d = decisions(&app.db());
    let chats = group(&exports, &d);
    let ts = now();
    let mut chat_rows = vec![];
    let mut msg_rows = vec![];
    for c in &chats {
        let mut senders: Vec<String> = vec![];
        for (seq, k) in c.msgs.values().enumerate() {
            if !senders.contains(&k.0) {
                senders.push(k.0.clone());
            }
            msg_rows.push(json!({ "id": format!("{}:{}", c.id, short_hash(&format!("{}\u{1}{}\u{1}{}\u{1}{}", k.0, k.1, k.2, k.3))),
                "chat_id": c.id, "seq": seq + 1, "nickname": k.0, "content": k.2, "create_time": k.1 }));
        }
        let file_name = c.names.iter().find(|n| !n.is_empty()).cloned().unwrap_or_default();
        let title = d.names.get(&c.id).cloned().unwrap_or_else(|| title_of(&senders, &file_name));
        chat_rows.push(json!({
            "id": c.id, "title": title, "participants": senders, "message_count": c.msgs.len(),
            "start_time": c.msgs.keys().next().map(|k| k.0), "end_time": c.msgs.keys().last().map(|k| k.0),
            "file_name": file_name, "attachments": c.attachments, "imported_at": c.imported_at, "files": c.files,
        }));
    }
    let db = app.db();
    db.execute_batch("SAVEPOINT wc").map_err(|e| e.to_string())?;
    let r = (|| -> rusqlite::Result<()> {
        // 重算不算「新采到」：保留原来的首次入库时间（首页「今天 +N」按它算）
        db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wc_seen (kind TEXT, id TEXT, first_seen INTEGER); DELETE FROM wc_seen;
            INSERT INTO wc_seen SELECT kind, id, first_seen FROM entities WHERE platform='wechat-chat';")?;
        // 只删导入的聊天记录自己的原始记录（原来按 host 删，把本机微信的收藏、会话、消息的原始记录也一起删了）
        db.execute("DELETE FROM raw WHERE host='wechat.local' AND path LIKE '/nuttle/wechat-chat/%'", [])?;
        db.execute("DELETE FROM entities WHERE platform='wechat-chat'", [])?;
        store::ingest_rows(&db, &[
            json!({ "url": "https://wechat.local/nuttle/wechat-chat/chats", "source": "wechat-chat", "ts": ts, "body": json!({ "chats": chat_rows }).to_string() }),
            json!({ "url": "https://wechat.local/nuttle/wechat-chat/messages", "source": "wechat-chat", "ts": ts, "body": json!({ "messages": msg_rows }).to_string() }),
        ])?;
        db.execute("UPDATE entities SET first_seen = (SELECT w.first_seen FROM wc_seen w WHERE w.kind = entities.kind AND w.id = entities.id)
                    WHERE platform='wechat-chat' AND EXISTS (SELECT 1 FROM wc_seen w WHERE w.kind = entities.kind AND w.id = entities.id)", [])?;
        Ok(())
    })();
    match r {
        Ok(()) => db.execute_batch("RELEASE wc").map_err(|e| e.to_string())?,
        Err(e) => {
            db.execute_batch("ROLLBACK TO wc; RELEASE wc").ok();
            return Err(e.to_string());
        }
    }
    Ok(chat_rows)
}

/// 导入一份 ZIP 或 txt：原文件另存到 <数据目录>/wechat-chat/<id>.<ext>（id = 正文哈希，同一份重复导入不重复），
/// 然后整体重算。返回这份文件最后归到的聊天（可能并进了已有的聊天）
pub fn import(app: &Shared, bytes: &[u8], file_name: &str) -> Result<Value, String> {
    let (text, attachments) = read_export(bytes)?;
    let msgs = parse_txt(&text).ok_or("不是微信导出的聊天记录：第一行应是「·发送者」，第二行是「2026年10月15日 14:30」这样的时间")?;
    if msgs.is_empty() {
        return Err("聊天记录是空的".into());
    }
    let id = short_hash(&text);
    let dir = app.data.join("wechat-chat");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{id}.{}", if bytes.starts_with(b"PK") { "zip" } else { "txt" })), bytes).map_err(|e| e.to_string())?;
    // 文件名只在有意义时当标题用，记下来（重算时文件已改名为 id）
    let names_path = dir.join("names.json");
    let mut names: HashMap<String, String> = std::fs::read_to_string(&names_path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    names.insert(id.clone(), file_name.to_string());
    std::fs::write(&names_path, serde_json::to_string(&names).unwrap_or_default()).map_err(|e| e.to_string())?;

    let chats = rebuild(app)?;
    let chat = chats.iter().find(|c| c["files"].as_array().is_some_and(|f| f.iter().any(|x| x == &json!(id)))).cloned().unwrap_or_default();
    let cid = chat["id"].as_str().unwrap_or(&id).to_string();
    Ok(json!({ "platform": "wechat-chat", "kind": "chat", "id": cid, "messages": msgs.len(), "attachments": attachments,
               "merged": cid != id, "total": chat["message_count"], "ref": format!("nuttle:wechat-chat/chat/{cid}") }))
}

/// 之前导入的聊天没有 files、消息 id 按序号编：启动时发现就整体重算一次（之后 id 稳定，不再重算）
pub fn migrate(app: &Shared) {
    let old = app.db().query_row("SELECT COUNT(*) FROM entities WHERE platform='wechat-chat' AND kind='chat' AND json_extract(data, '$.files') IS NULL", [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    if old > 0 {
        if let Err(e) = rebuild(app) {
            crate::elog!("[nuttle] 微信聊天记录重算失败：{e}");
        }
    }
}

/// 手动合并：把 from 这个聊天的全部文件并进 into。返回 `{undo: {文件 id: 原来并进哪 | null}}`，给提示条里的「撤销」用
pub fn merge(app: &Shared, from: &str, into: &str) -> Result<Value, String> {
    if from == into {
        return Err("不能和自己合并".into());
    }
    let files = chat_files(app, from)?;
    let db = app.db();
    let mut d = decisions(&db);
    let mut undo = serde_json::Map::new();
    for f in files {
        let old = d.merge.insert(f.clone(), into.to_string());
        undo.insert(f, old.map_or(Value::Null, Value::String));
    }
    // 被并掉的聊天身上挂的合并也一起转过去
    for (k, v) in d.merge.iter_mut().filter(|(_, v)| v.as_str() == from) {
        undo.entry(k.clone()).or_insert_with(|| json!(from));
        *v = into.to_string();
    }
    save_decisions(&db, &d)?;
    drop(db);
    rebuild(app)?;
    Ok(json!({ "ok": true, "undo": undo }))
}

/// 撤销某一次合并（验证：原来「撤销」调 split，把并进 into 的手动合并全拆开，之前那几次也没了）：
/// 只把那次改过、现在仍并在 into 的恢复原样
pub fn unmerge(app: &Shared, into: &str, undo: &serde_json::Map<String, Value>) -> Result<(), String> {
    let db = app.db();
    let mut d = decisions(&db);
    for (k, old) in undo {
        if d.merge.get(k).map(String::as_str) != Some(into) {
            continue;
        }
        match old.as_str() {
            Some(to) => d.merge.insert(k.clone(), to.to_string()),
            None => d.merge.remove(k),
        };
    }
    save_decisions(&db, &d)?;
    drop(db);
    rebuild(app).map(|_| ())
}

/// 拆开：撤销并进这个聊天的手动合并（内容重叠自动并入的拆不开——那本来就是同一段聊天）
pub fn split(app: &Shared, chat: &str) -> Result<(), String> {
    let db = app.db();
    let mut d = decisions(&db);
    d.merge.retain(|_, v| v != chat);
    save_decisions(&db, &d)?;
    drop(db);
    rebuild(app).map(|_| ())
}

pub fn rename(app: &Shared, chat: &str, name: &str) -> Result<(), String> {
    let db = app.db();
    let mut d = decisions(&db);
    match name.trim() {
        "" => d.names.remove(chat),
        n => d.names.insert(chat.to_string(), n.chars().take(100).collect()),
    };
    save_decisions(&db, &d)?;
    drop(db);
    rebuild(app).map(|_| ())
}

/// 「我」是哪些昵称：气泡靠右显示。不影响数据，只存决定
pub fn set_self(app: &Shared, names: &[String]) -> Result<(), String> {
    let db = app.db();
    let mut d = decisions(&db);
    d.me = names.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    save_decisions(&db, &d)
}

fn chat_files(app: &Shared, chat: &str) -> Result<Vec<String>, String> {
    let db = app.db();
    let data: String = db
        .query_row("SELECT data FROM entities WHERE platform='wechat-chat' AND kind='chat' AND id=?1", [chat], |r| r.get(0))
        .map_err(|_| format!("聊天记录 {chat} 不存在"))?;
    let v: Value = serde_json::from_str(&data).unwrap_or_default();
    Ok(v["files"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_else(|| vec![chat.to_string()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}·张三\r\n2026年10月15日 14:30\r\n明天几点出发？\r\n·李四\r\n2026年10月15日 14:31\r\n八点\r\n\r\n带上驱蚊水\r\n·张三\r\n2026年10月15日 14:31\r\n[图片]\r\n";

    #[test]
    fn parses_wechat_export_txt() {
        let m = parse_txt(SAMPLE).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!((m[0].sender.as_str(), m[0].text.as_str()), ("张三", "明天几点出发？"));
        assert_eq!(m[1].text, "八点\n\n带上驱蚊水", "多行正文与中间空行原样保留");
        assert_eq!(m[2].text, "[图片]");
        assert_eq!(m[1].time - m[0].time, 60);
        assert!(parse_txt("随便一个 txt\n内容").is_none(), "不是这个格式就不认");
        assert!(parse_txt("·张三\n不是时间\n正文").is_none());
    }

    #[test]
    fn finds_transcript_in_zip_and_counts_attachments() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("说明.txt", o).unwrap();
            std::io::Write::write_all(&mut w, "不是聊天记录".as_bytes()).unwrap();
            w.start_file("x/聊天记录.txt", o).unwrap();
            std::io::Write::write_all(&mut w, SAMPLE.as_bytes()).unwrap();
            w.start_file("x/a.jpg", o).unwrap();
            std::io::Write::write_all(&mut w, b"jpg").unwrap();
            w.finish().unwrap();
        }
        let (text, n) = from_zip(buf.get_ref()).unwrap();
        assert_eq!(parse_txt(&text).unwrap().len(), 3);
        assert_eq!(n, 2, "图片和不认识的 txt 都算附件");
    }

    fn ex(id: &str, txt: &str) -> Export {
        Export { id: id.into(), name: String::new(), msgs: parse_txt(txt).unwrap(), attachments: 0, at: 0 }
    }

    #[test]
    fn groups_exports_into_chats() {
        let a = "·张三
2026年10月15日 14:30
哈哈
·张三
2026年10月15日 14:30
哈哈
·李四
2026年10月15日 14:31
走";
        let b = "·李四
2026年10月15日 14:31
走
·张三
2026年10月15日 14:40
到了";
        let c = "·王五
2026年10月16日 09:00
早";
        let d = Decisions::default();
        let g = group(&[ex("a", a), ex("b", b), ex("c", c)], &d);
        assert_eq!(g.len(), 2, "b 和 a 有一条相同消息，自动并入；c 没有重叠，自成一段");
        assert_eq!((g[0].id.as_str(), g[0].files.len(), g[0].msgs.len()), ("a", 2, 4), "重叠的那条只留一份，同一分钟连发的两个「哈哈」都在");
        assert_eq!(g[0].msgs.values().last().unwrap().2, "到了", "按时间排");

        let mut d = Decisions::default();
        d.merge.insert("c".into(), "a".into());
        let g = group(&[ex("a", a), ex("b", b), ex("c", c)], &d);
        assert_eq!((g.len(), g[0].msgs.len()), (1, 5), "手动合并");
        let g = group(&[ex("c", c), ex("a", a)], &d);
        assert_eq!((g.len(), g[0].id.as_str(), g[0].msgs.len()), (1, "a", 4), "要并入的聊天导入得更晚也并得进去，聊天 id 用目标的");
        let g = group(&[ex("c", c)], &d);
        assert_eq!(g[0].id, "c", "目标文件已不在：当没合并过");
    }

    /// 重建只换掉导入聊天自己的原始记录，本机微信（同一个 host wechat.local）的收藏、消息原始记录不能跟着删
    #[test]
    fn rebuild_keeps_local_wechat_raw() {
        let dir = std::env::temp_dir().join(format!("nuttle-wc-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let _rm = store::TempDir(dir.clone());
        let app: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        let local = json!({ "url": "https://wechat.local/nuttle/wechat-local/favorites", "source": "wechat-local", "ts": 1, "body": json!({ "favorites": [] }).to_string() });
        store::ingest_rows(&app.db(), &[local]).unwrap();
        import(&app, SAMPLE.as_bytes(), "聊天记录.txt").unwrap();
        rebuild(&app).unwrap();
        let n = |p: &str| store::count(&app.db(), "SELECT COUNT(*) FROM raw WHERE host='wechat.local' AND path=?1", [p]).unwrap();
        assert_eq!(n("/nuttle/wechat-local/favorites"), 1, "本机微信的原始记录还在");
        assert_eq!(n("/nuttle/wechat-chat/messages"), 1, "导入聊天的原始记录换成重建的一份");
    }

    /// 验证：提示条里的「撤销」只退这一次合并，这个聊天之前的手动合并不动；被并掉的聊天身上挂的合并回到原处
    #[test]
    fn unmerge_undoes_one_merge_only() {
        let dir = std::env::temp_dir().join(format!("nuttle-wc-um-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let _rm = store::TempDir(dir.clone());
        let app: Shared = std::sync::Arc::new(store::open(dir).unwrap());
        let txt = |who: &str, day: u32| format!("·{who}\n2026年10月{day}日 14:30\n{who}的第一条\n\n·{who}\n2026年10月{day}日 14:31\n{who}的第二条\n");
        let add = |name: &str, day: u32| import(&app, txt(name, day).as_bytes(), &format!("{name}.txt")).unwrap()["id"].as_str().unwrap().to_string();
        let (a, b, c, x) = (add("甲", 11), add("乙", 12), add("丙", 13), add("丁", 14));
        merge(&app, &a, &c).unwrap();
        merge(&app, &x, &b).unwrap();
        let r = merge(&app, &b, &c).unwrap();
        let m = |k: &str| decisions(&app.db()).merge.get(k).cloned();
        assert_eq!((m(&b), m(&x)), (Some(c.clone()), Some(c.clone())), "乙连同挂在它身上的丁一起并进丙");
        unmerge(&app, &c, r["undo"].as_object().unwrap()).unwrap();
        assert_eq!(m(&a), Some(c.clone()), "之前并进丙的甲不动");
        assert_eq!((m(&b), m(&x)), (None, Some(b.clone())), "乙回到独立，丁回到乙");
        let n = store::count(&app.db(), "SELECT COUNT(*) FROM entities WHERE platform='wechat-chat' AND kind='chat'", ()).unwrap();
        assert_eq!(n, 2, "丙（含甲）、乙（含丁）");
    }

    #[test]
    fn titles() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(title_of(&s(&["张三", "李四"]), "聊天记录.zip"), "张三、李四 的聊天记录");
        assert_eq!(title_of(&s(&["a", "b", "c", "d"]), ""), "a、b 等 4 人的聊天记录");
        assert_eq!(title_of(&s(&["a"]), "露营群.zip"), "露营群");
    }
}
