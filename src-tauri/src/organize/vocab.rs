//! 常用语：专有名词与行业用语。
//! 两处用：本机 Qwen3-ASR 的热词（asr_local，最多 60 个，热词写进模型的提示，占识别长度）；拆镜头交给看图模型改正读音相近的错字（parts，最多 200 个）。
//! 来源按这个顺序合并去重：你手填的（设置 `asr_vocab`，一行一个或逗号分隔）→ 当前行业包的 `vocab` → 事物里确认过的名字与别名。

use rusqlite::Connection;

use crate::store;

const KEY: &str = "asr_vocab";

fn split(s: &str) -> Vec<String> {
    s.split(['\n', ',', '，', '、']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty() && x.chars().count() <= 20).collect()
}

pub fn manual(db: &Connection) -> String {
    store::setting(db, KEY, "")
}

pub fn set_manual(db: &Connection, text: &str) -> rusqlite::Result<()> {
    store::set_setting(db, KEY, &split(text).join("\n"))
}

/// 自动带上的：当前行业包的 vocab + 事物里确认过的名字与别名
fn auto(db: &Connection) -> Vec<String> {
    let mut v: Vec<String> = crate::industry::active(db)
        .and_then(|p| p["vocab"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|x| x.as_str().map(String::from))
        .collect();
    let things = store::rows(
        db,
        "SELECT t.name AS w FROM things t WHERE t.state = 'confirmed' \
         UNION ALL SELECT a.alias AS w FROM thing_aliases a JOIN things t ON t.id = a.thing_id WHERE t.state = 'confirmed' AND a.confirmed = 1",
        [],
    )
    .unwrap_or_default();
    v.extend(things.into_iter().filter_map(|r| r.get("w").and_then(|w| w.as_str()).map(String::from)));
    v
}

/// 合并去重（不分大小写），最多 cap 个
pub fn terms(db: &Connection, cap: usize) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    split(&manual(db)).into_iter().chain(auto(db)).filter(|w| seen.insert(w.to_lowercase())).take(cap).collect()
}

/// 界面：手填的原文 + 自动带上的个数
pub fn view(db: &Connection) -> serde_json::Value {
    let a = auto(db);
    serde_json::json!({ "manual": manual(db), "auto": a.len(), "auto_sample": a.into_iter().take(8).collect::<Vec<_>>() })
}

/// 拆镜头提示里的一行；没有常用语时为空
pub fn line(words: &[String], en: bool) -> String {
    if words.is_empty() {
        return String::new();
    }
    if en {
        format!("Glossary (names and trade terms; fix similar-sounding words in the speech transcript to these): {}\n", words.join(", "))
    } else {
        format!("常用语（专有名词与行业用语，语音转写里读音相近的按这里的写法改）：{}\n", words.join("、"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_and_cap() {
        let dir = std::env::temp_dir().join(format!("nuttle-vocab-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        set_manual(&db, "囤囤鼠\n生财有术，投流、 \n囤囤鼠").unwrap();
        assert_eq!(manual(&db), "囤囤鼠\n生财有术\n投流\n囤囤鼠");
        db.execute("INSERT INTO things (id, name, kind, state, created, updated) VALUES (1, 'Claude Code', 'tool', 'confirmed', 0, 0)", []).unwrap();
        db.execute("INSERT INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) VALUES (1, 'cc', 'CC', 1, 'human', 0)", []).unwrap();
        db.execute("INSERT INTO things (id, name, kind, state, created, updated) VALUES (2, '没确认的', 'tool', 'pending', 0, 0)", []).unwrap();
        assert_eq!(terms(&db, 10), ["囤囤鼠", "生财有术", "投流", "Claude Code", "CC"]);
        assert_eq!(terms(&db, 2).len(), 2);
        assert!(line(&terms(&db, 10), false).contains("囤囤鼠、生财有术"));
        assert_eq!(line(&[], false), "");
    }
}
