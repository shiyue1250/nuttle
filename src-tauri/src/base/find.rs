//! 搜索索引：哪个词在哪几条记录里。Ctrl K、MCP search、小窗、数据页、项目里搜、AI 整理按关键词挑内容，都从 like_any 走。
//! 索引只管挑出「可能有」的那几条，有没有仍由 text_like 逐条核对：挑多了不要紧，结果和整库翻一遍一条不差。
//! 真实库 17.5 万条：索引 34 MB，搜一次从 0.2~0.8 秒（没有缓存时几秒）降到 0.05 秒以内。
//!
//! 跟上变化：触发器只把变了的行号记进 find_due，后台攒够一批写进索引（keep_up）；还没写进去的，搜索时直接去看原记录。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection};

use crate::store::{count, like, Shared};

/// 一条记录里哪些字算文字（j = json_tree）。核对和建索引用同一份；改了要把 find_idx、find_due 一起删掉，开库时会重建
const TEXT: &str = "j.key NOT IN ('html','t','bypass','media_v2') AND j.key NOT LIKE '%type' AND j.key NOT LIKE '%token' \
    AND (j.atom NOT LIKE 'http%' OR j.atom LIKE '% %' OR j.key IN ('url','link','source_url','title','content','text','x'))";
/// 含这个词就算；其余的（编号、数字）要整个对上
const PART: &str = "j.type='text' AND j.key NOT LIKE '%id'";
/// 每条消息在索引里多记的一个记号，找内容和找消息时各挑各的。用户的文字里切不出它
const MSG: &str = "\u{e000}m";

/// 头一次：建表，把已有的记录全部记成等着写（17.5 万条约 0.4 秒，文件不在缓存里要几秒），后台再慢慢写。都在一个事务里，断在中间下次重来。
/// 触发器里不能写 INSERT OR IGNORE：外层是 ON CONFLICT DO UPDATE 时它不生效，会报重复，那次采集就丢了（实测）。
/// 行号就是 entities 的 rowid；哪天要 VACUUM，先删掉 find_idx、find_due，VACUUM 会改行号
pub fn init_schema(db: &Connection) -> rusqlite::Result<()> {
    if count(db, "SELECT COUNT(*) FROM sqlite_master WHERE name='find_due'", [])? > 0 {
        return Ok(());
    }
    db.execute_batch(
        "SAVEPOINT find;
         CREATE VIRTUAL TABLE find_idx USING fts5(x, content='', contentless_delete=1, detail=none, tokenize='ascii');
         CREATE TABLE find_due (rid INTEGER PRIMARY KEY);
         CREATE TRIGGER IF NOT EXISTS find_new AFTER INSERT ON entities
         BEGIN INSERT INTO find_due VALUES (NEW.rowid) ON CONFLICT (rid) DO NOTHING; END;
         CREATE TRIGGER IF NOT EXISTS find_changed AFTER UPDATE OF data ON entities WHEN NEW.data IS NOT OLD.data
         BEGIN INSERT INTO find_due VALUES (NEW.rowid) ON CONFLICT (rid) DO NOTHING; END;
         CREATE TRIGGER IF NOT EXISTS find_gone AFTER DELETE ON entities
         BEGIN INSERT INTO find_due VALUES (OLD.rowid) ON CONFLICT (rid) DO NOTHING; END;
         -- 消息从最近发的往前找。data<>'' 永远成立，只有找消息那一句也写了它：别的查询不会改走这条索引
         CREATE INDEX IF NOT EXISTS idx_ent_sent ON entities(CAST(json_extract(data,'$.create_time') AS INTEGER) DESC) WHERE kind='message' AND data<>'';
         INSERT INTO find_due SELECT rowid FROM entities;
         RELEASE find;",
    )
}

/// 一条记录（entities.data）的文字里有没有这个词；arg 是 LIKE 的参数（见 store::like），语句里会用到几次。
/// 先拿整份 JSON 粗筛，对上的再逐个字段核一遍：只粗筛的话，字段名和公众号文章的排版代码也算命中，
/// 搜 content 出来 149,325 条，真有这个词的 424 条。编号和数字要整个对上；类型代码、令牌、图片网址不算，原文链接算
fn text_like(arg: &str) -> String {
    // 词里的引号、反斜杠在 JSON 里前面多一个反斜杠
    let raw = format!(r#"replace(replace({arg}, '\\', '\\\\'), '"', '\\"')"#);
    format!(r#"(data LIKE {raw} ESCAPE '\' AND EXISTS (SELECT 1 FROM json_tree(data) j WHERE j.atom LIKE {arg} ESCAPE '\' AND {TEXT}
        AND ({PART} OR length(j.atom)=length(replace({arg}, '\', ''))-2)))"#)
}

/// 「记录里有这几个词中的一个」：语句条件，和要接着绑的参数。
/// `row` = 行号那一列，前面带 `+` 是不让它决定查询顺序；`n` = 前面已经用掉几个参数；`msg` = 只要消息 / 只要别的 / 都要；
/// `also` = 另外也算数的行号（子查询，里面的参数就是这几个词）
pub fn like_any(row: &str, words: &[String], n: usize, msg: Option<bool>, also: &str) -> (String, Vec<Sql>) {
    let mut args: Vec<Sql> = words.iter().map(|w| Sql::Text(like(w))).collect();
    let mut has = (1..=words.len()).map(|i| text_like(&format!("?{}", n + i))).collect::<Vec<_>>().join(" OR ");
    let mut may = "SELECT rid FROM find_due".to_string();
    if !also.is_empty() {
        has += &format!(" OR {row} IN ({also})");
        may += &format!(" UNION ALL {also}");
    }
    if let Some(q) = query(words, msg) {
        args.push(Sql::Text(q));
        has = format!("{row} IN (SELECT rowid FROM find_idx WHERE find_idx MATCH ?{} UNION ALL {may}) AND ({has})", n + args.len());
    }
    (format!("({has})"), args)
}

/// 只挑出可能有这个词的内容（不含消息）：条件，和第 n 个参数的值。有没有由调用方按自己的规则核对。None = 用不上索引，只能翻一遍
pub fn maybe(word: &str, n: usize) -> Option<(String, String)> {
    let q = query(&[word.to_string()], Some(false))?;
    Some((format!("rowid IN (SELECT rowid FROM find_idx WHERE find_idx MATCH ?{n} UNION ALL SELECT rid FROM find_due)"), q))
}

/// 连着的字母、数字、汉字是一串
fn runs(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|r| !r.is_empty())
}

/// 表情、箭头、中文标点，一个算一个；空格和英文标点不记
fn signs(s: &str) -> impl Iterator<Item = &str> {
    s.char_indices().filter(|(_, c)| !c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace()).map(move |(i, c)| &s[i..i + c.len_utf8()])
}

/// 一串切成小截：从每个字起，英文数字取 3 个字、汉字取 2 个，到末尾有几个算几个；第二个值 = 取够了。
/// 这样半个单词、两个字的中文词都查得到
fn pieces(r: &str) -> impl Iterator<Item = (&str, bool)> {
    r.char_indices().map(move |(i, c)| {
        let (rest, n) = (&r[i..], if c.is_ascii() { 3 } else { 2 });
        match rest.char_indices().nth(n) {
            Some((end, _)) => (&rest[..end], true),
            None => (rest, rest.chars().count() == n),
        }
    })
}

/// 几个词对上一个就算，写成索引的查询语句。None = 有个词只剩英文标点或一个字母数字：几乎条条都有，按时间往回找几十条就够数，用不着索引
fn query(words: &[String], msg: Option<bool>) -> Option<String> {
    // 贴一大段进来只拿前 32 截去挑，够准了
    let all = |v: Vec<String>| v.into_iter().take(32).collect::<Vec<_>>().join(" AND ");
    let mut any: Vec<String> = vec![];
    for w in words {
        let w = w.to_ascii_lowercase();
        // 长短按字节算：一个英文字母是 1，一个汉字是 3
        let mut rs: Vec<&str> = runs(&w).filter(|r| r.len() > 1).collect();
        if rs.is_empty() {
            rs = signs(&w).collect();
        }
        if rs.is_empty() {
            return None;
        }
        let part = |r: &&str| {
            let full: Vec<String> = pieces(r).filter(|p| p.1).map(|p| format!("\"{}\"", p.0)).collect();
            if full.is_empty() { vec![format!("\"{r}\"*")] } else { full }
        };
        any.push(all(rs.iter().flat_map(part).collect()));
        // 编号和数字在索引里是整串
        any.push(all(rs.iter().map(|r| format!("\"{r}\"")).collect()));
    }
    any.dedup();
    let q = any.iter().map(|a| format!("({a})")).collect::<Vec<_>>().join(" OR ");
    Some(match msg {
        None => q,
        Some(m) => format!("({q}) {} \"{MSG}\"", if m { "AND" } else { "NOT" }),
    })
}

/// 后台跟上变化。攒够 300 条才写：不够时搜索多看几百条原记录，不到 2 毫秒；一有变化就写，硬盘要多写几十倍。
/// 用应用那条连接、拿着库锁写：另开一条写，别处「先读后写」的事务会撞上，直接报库被占用。一批约 20 毫秒，歇五倍的时间再写下一批
pub fn keep_up(app: Shared) {
    std::thread::spawn(move || loop {
        let mut more = app.read(|db| count(db, "SELECT COUNT(*) FROM (SELECT 1 FROM find_due LIMIT 300)", [])).map(|n| n == 300);
        while let Ok(true) = more {
            let t = Instant::now();
            more = fill(&app.db()).map(|n| n > 0);
            std::thread::sleep(t.elapsed() * 5);
        }
        if let Err(e) = more {
            crate::elog!("[nuttle] 搜索索引没写进去，一分钟后再试（搜索照常，只是慢些）：{e}");
        }
        std::thread::sleep(Duration::from_secs(60));
    });
}

/// 写一批，满 20 毫秒就停；交回写了几条，0 = 没有等着的了
pub(crate) fn fill(db: &Connection) -> rusqlite::Result<usize> {
    let t = Instant::now();
    let tx = db.unchecked_transaction()?;
    let mut n = 0;
    {
        let due: Vec<i64> = tx.prepare_cached("SELECT rid FROM find_due LIMIT 500")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let mut read = tx.prepare_cached(&format!(
            "SELECT CAST(j.atom AS TEXT), {PART}, e.kind='message' FROM entities e, json_tree(e.data) j WHERE e.rowid=?1 AND j.atom IS NOT NULL AND {TEXT}"
        ))?;
        for rid in due {
            let atoms = read
                .query_map([rid], |r| Ok((String::from_utf8_lossy(r.get_ref(0)?.as_bytes()?).to_ascii_lowercase(), r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<(String, bool, bool)>>>()?;
            let mut x: HashSet<&str> = HashSet::new();
            for (s, part, msg) in &atoms {
                if *part {
                    x.extend(runs(s).flat_map(pieces).map(|p| p.0));
                } else {
                    x.extend(runs(s));
                }
                x.extend(signs(s));
                if *msg {
                    x.insert(MSG);
                }
            }
            // 记录删掉了，或者一个字也没有：从索引里去掉
            if x.is_empty() {
                tx.prepare_cached("DELETE FROM find_idx WHERE rowid=?1")?.execute([rid])?;
            } else {
                let x = x.into_iter().collect::<Vec<_>>().join(" ");
                tx.prepare_cached("INSERT OR REPLACE INTO find_idx (rowid, x) VALUES (?1, ?2)")?.execute(params![rid, x])?;
            }
            tx.prepare_cached("DELETE FROM find_due WHERE rid=?1")?.execute([rid])?;
            n += 1;
            if t.elapsed().as_millis() >= 20 {
                break;
            }
        }
    }
    tx.commit()?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// 走索引和整库逐条比对一条不差：还没写进索引、写进去了、改过又删过（写之前、写之后）都比一遍
    #[test]
    fn index_finds_exactly_what_a_full_scan_finds() {
        let db = Connection::open_in_memory().unwrap();
        crate::store::init_schema(&db).unwrap();
        // 和采集入库同一种写法：已有的就更新。连写两次，等着的行号重复也不许报错
        let put = |id: i64, kind: &str, d: &Value| {
            for _ in 0..2 {
                db.execute(
                    "INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('x',?1,?2,'s',?3,1,?2) \
                     ON CONFLICT (platform, kind, id) DO UPDATE SET data=json_set(excluded.data,'$.seen',seen_count+1), seen_count=seen_count+1",
                    params![kind, id, d.to_string()],
                )
                .unwrap();
            }
        };
        put(1, "post", &json!({ "title": "用 Claude Code 写囤囤鼠 v2.5", "url": "https://Example.com/a/b-c?x=1&y=%E4%BD%A0", "tags": ["露营", "户外🏕️"], "note_type": "normal" }));
        put(2, "post", &json!({ "content": "他说\"好的\"，路径 C:\\资料\\50%_off", "user_id": "AbC_123-xyz", "guid": "名字好", "price": 2980, "score": 0.75, "hot": true }));
        put(3, "message", &json!({ "content": "a名b → 哈哈哈😂😂，明天见", "chat_id": "g9@chatroom", "create_time": 1700000000 }));
        put(4, "message", &json!({ "content": "İstanbul ΣΑΣ ß ﬁ Ünïcode，第一行\n第二行", "deep": { "list": [{ "name": "嵌在里面的名字" }, 42] } }));
        put(5, "post", &json!({ "html": "<b>排版</b>", "cover": "https://img.cn/p.jpg", "media_type": "image", "x_token": "secret77" }));
        put(6, "post", &json!({}));
        let hit = [
            "claude", "CLAUDE CODE", "aude co", "囤囤鼠", "囤", "鼠 v2", "v2.5", "2.5", "example.com/a", "b-c?x=1&y", "%E4%BD", "露营", "🏕", "🏕️", "外🏕", "\"好的\"", "\"", "，", "C:\\资料", "\\", "50%_off", "%_", "_",
            "abc_123-XYZ", "名字好", "2980", "0.75", "1", "a名b", "名b", "a名", "→", "→ 哈", "哈哈哈", "😂", "😂😂，", "g9@chatroom", "1700000000", "İstanbul", "stanbul", "ΣΑΣ", "ß", "ﬁ", "Ünïc", "第二行", "嵌在里面的名字", "42", "a", "囤鼠",
        ];
        let miss = ["claudecode", "鼠囤", "ünïcode", "z", "名字好吗", "abc_123", "298", "50%xoff", "normal", "排版", "img.cn", "secret77", "content", "title", "不存在", "qzxv", "🦫", "g9"];
        let ids = |sql: String, args: Vec<Sql>| -> Vec<i64> {
            db.prepare(&sql).unwrap().query_map(rusqlite::params_from_iter(args), |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let same = |when: &str| {
            let mut n = 0;
            for w in hit.iter().chain(&miss) {
                let full = ids(format!("SELECT rowid FROM entities WHERE {} ORDER BY rowid", text_like("?1")), vec![Sql::Text(like(w))]);
                for msg in [None, Some(true), Some(false)] {
                    let (has, args) = like_any("+rowid", &[w.to_string()], 0, msg, "");
                    let only = msg.map_or("", |m| if m { " AND kind='message'" } else { " AND kind<>'message'" });
                    let want: Vec<i64> = full.iter().copied().filter(|i| msg.is_none_or(|m| m == matches!(i, 3 | 4))).collect();
                    assert_eq!(ids(format!("SELECT rowid FROM entities WHERE {has}{only} ORDER BY rowid"), args), want, "{when}：{w} {msg:?}");
                }
                n += full.len();
            }
            n
        };
        let due = || count(&db, "SELECT COUNT(*) FROM find_due", []).unwrap();
        let write = || while fill(&db).unwrap() > 0 {};

        same("还没写进索引");
        for w in hit {
            assert!(!ids(format!("SELECT rowid FROM entities WHERE {}", text_like("?1")), vec![Sql::Text(like(w))]).is_empty(), "该有的：{w}");
        }
        for w in miss {
            assert!(ids(format!("SELECT rowid FROM entities WHERE {}", text_like("?1")), vec![Sql::Text(like(w))]).is_empty(), "不该有的：{w}");
        }
        assert_eq!(due(), 6);
        write();
        assert_eq!(due(), 0);
        let all = same("写进索引以后");

        // 几个词对上一个就算；另外给的行号也算
        let (has, args) = like_any("+rowid", &["露营".into(), "哈哈哈".into(), "没有这个".into()], 0, None, "SELECT 5");
        assert_eq!(ids(format!("SELECT rowid FROM entities WHERE {has} ORDER BY rowid"), args), [1, 3, 5]);

        db.execute("UPDATE entities SET last_seen=9", []).unwrap();
        assert_eq!(due(), 0, "文字没变就不用重写");
        put(1, "post", &json!({ "title": "换过的标题" }));
        put(7, "post", &json!({ "title": "还没写进索引就删了" }));
        db.execute("DELETE FROM entities WHERE rowid IN (2, 7)", []).unwrap();
        assert_eq!(due(), 3);
        assert!(same("改过、删过，还没写") < all);
        write();
        assert_eq!(due(), 0);
        same("改过、删过，写进去以后");
        let left = |w: &str| ids("SELECT rowid FROM find_idx WHERE find_idx MATCH ?1".into(), vec![Sql::Text(query(&[w.to_string()], None).unwrap())]);
        assert_eq!((left("囤囤鼠"), left("2980"), left("换过的")), (vec![], vec![], vec![1]), "旧的词从索引里去掉了");
    }
}
