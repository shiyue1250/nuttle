//! 完整导出：用户的数据随时能用开放格式全部带走——离不开要靠价值，不靠锁数据（方案 v4 第〇·六节第 4 条）。
//! 一个 ZIP：每张表一份 JSON Lines（一行一条），外加 manifest.json 说明。原始接口响应与配置不在里面（见 manifest）。

use std::io::Write;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;

use crate::store;

/// (文件名, SQL, 哪些列是 JSON 文本要展开成对象)
const TABLES: &[(&str, &str, &[&str])] = &[
    ("entities.jsonl", "SELECT platform, kind, id, card, first_seen, last_seen, seen_count, data FROM entities ORDER BY rowid", &["data"]),
    // 收藏（标签只留收藏）
    ("entity_tags.jsonl", "SELECT platform, kind, id, tag, note, by, ts FROM entity_tags ORDER BY ts", &[]),
    ("products.jsonl", "SELECT * FROM products ORDER BY first_seen", &[]),
    ("resources.jsonl", "SELECT plugin, kind, title, cover, first_seen, last_seen, data FROM resources ORDER BY id", &["data"]),
    ("entity_versions.jsonl", "SELECT platform, kind, id, seen_until, replaced_at, data FROM entity_versions ORDER BY replaced_at", &["data"]),
    ("approvals.jsonl", "SELECT id, action, platform, part, payload, reason, state, note, created, decided FROM approvals ORDER BY id", &["payload"]),
    // 知识：分类、归进来的内容、方案（含人的采纳 / 驳回与演进）、每次编译
    ("kb_topics.jsonl", "SELECT * FROM kb_topics ORDER BY id", &["keywords"]),
    ("kb_links.jsonl", "SELECT * FROM kb_links ORDER BY topic_id, ts", &[]),
    ("kb_claims.jsonl", "SELECT * FROM kb_claims ORDER BY id", &["evidence"]),
    ("kb_runs.jsonl", "SELECT * FROM kb_runs ORDER BY id", &[]),
    // 在做（原来漏了，违反本文件第 1 行的原则）：会话设置（enabled = 1 即「参与」，「关注」在 follows.json）、项目、事项、
    // 事项的每次状态变化与原话、周报 / 客户交付报告 / 出稿。运行时的游标与报错不算用户数据，不导
    ("work_convos.jsonl", "SELECT platform, chat_id, name, enabled, since, roles, created, updated FROM work_convos ORDER BY created", &["roles"]),
    ("work_projects.jsonl", "SELECT * FROM work_projects ORDER BY id", &["convos", "topics"]),
    ("work_items.jsonl", "SELECT * FROM work_items ORDER BY id", &[]),
    ("work_events.jsonl", "SELECT * FROM work_events ORDER BY id", &[]),
    ("work_outputs.jsonl", "SELECT * FROM work_outputs ORDER BY id", &["meta"]),
    // 零件：一条内容按拆解配方拆出的步骤 / 参数 / 判断…，at + quote 是在原文里的位置与原话
    // 成品：正文、状态、带出处的引用；历史版本
    ("pieces.jsonl", "SELECT * FROM pieces ORDER BY id", &["refs", "work"]),
    ("publication_kits.jsonl", "SELECT * FROM publication_kits ORDER BY id", &["media"]),
    ("piece_samples.jsonl", "SELECT * FROM piece_samples ORDER BY piece_id, publication_id, at", &["data"]),
    ("piece_stats.jsonl", "SELECT * FROM piece_stats ORDER BY piece_id, day", &["data"]),
    ("piece_versions.jsonl", "SELECT * FROM piece_versions ORDER BY piece_id, version", &[]),
    ("parts.jsonl", "SELECT * FROM parts WHERE by <> 'deleted' ORDER BY platform, kind, ref_id, recipe, seq", &["at", "fields"]),
    // 事物：事物、别名（含等你拍板的）、你拆开过的写法
    ("things.jsonl", "SELECT * FROM things ORDER BY id", &[]),
    ("thing_aliases.jsonl", "SELECT * FROM thing_aliases ORDER BY thing_id, created", &[]),
    ("thing_sources.jsonl", "SELECT * FROM thing_sources ORDER BY thing_id, created", &[]),
    ("thing_splits.jsonl", "SELECT * FROM thing_splits ORDER BY created", &[]),
];

/// 写到 <exports>/全部数据-<时间>.zip，返回 {file, counts}
pub fn export_all(db: &Connection, exports: &std::path::Path) -> Result<Value, String> {
    std::fs::create_dir_all(exports).map_err(|e| e.to_string())?;
    let en = store::setting(db, "ui_lang", "zh") == "en";
    let t = |zh: &'static str, e: &'static str| if en { e } else { zh };
    let file: PathBuf = exports.join(format!("{}-{}.zip", t("全部数据", "all-data"), store::stamp()));
    let mut z = zip::ZipWriter::new(std::fs::File::create(&file).map_err(|e| e.to_string())?);
    let opt = SimpleFileOptions::default();
    let mut counts = serde_json::Map::new();
    for (name, sql, json_cols) in TABLES {
        z.start_file(*name, opt).map_err(|e| e.to_string())?;
        let rows = store::rows(db, sql, []).map_err(|e| e.to_string())?;
        counts.insert(name.trim_end_matches(".jsonl").to_string(), json!(rows.len()));
        for mut r in rows {
            for c in *json_cols {
                if let Some(Value::String(t)) = r.get(*c) {
                    let v = serde_json::from_str(t).unwrap_or(Value::String(t.clone()));
                    r.insert(c.to_string(), v);
                }
            }
            writeln!(z, "{}", Value::Object(r)).map_err(|e| e.to_string())?;
        }
    }
    // 洞察：任务 + 结论 + 原话 + 人的判断，一个任务一行
    z.start_file("insights.jsonl", opt).map_err(|e| e.to_string())?;
    let ids: Vec<i64> = store::rows(db, "SELECT id FROM insight_jobs ORDER BY id", []).map_err(|e| e.to_string())?.iter().filter_map(|r| r["id"].as_i64()).collect();
    for id in &ids {
        if let Ok(Some(j)) = crate::insights::get(db, *id) {
            writeln!(z, "{j}").map_err(|e| e.to_string())?;
        }
    }
    counts.insert("insights".into(), json!(ids.len()));
    // 跨平台关联：同一条在多处出现的，每组一行 {key: 规整键, refs: [nuttle:…]}
    z.start_file("links.jsonl", opt).map_err(|e| e.to_string())?;
    let groups = crate::links::groups(db).map_err(|e| e.to_string())?;
    for g in &groups {
        writeln!(z, "{g}").map_err(|e| e.to_string())?;
    }
    counts.insert("links".into(), json!(groups.len()));
    // 关注（首页「关注」）与简报的时间表（简报没有自己的平台、关键词范围）：存在设置里，但它是人的关注意图，不是配置，没有密钥
    z.start_file("follows.json", opt).map_err(|e| e.to_string())?;
    let digest = crate::digest::config(db);
    let follows = json!({
        "wechat": crate::follows::list(db), "authors": crate::follows::authors(db), "keywords": crate::follows::keywords(db),
        "digest": { "freqs": digest["freqs"], "time": digest["time"], "enabled": digest["enabled"] },
        // 定时分析：盯着哪些范围按期自动跑
        "insight_watches": crate::digest::watches(db),
    });
    z.write_all(serde_json::to_string_pretty(&follows).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
    z.start_file("manifest.json", opt).map_err(|e| e.to_string())?;
    let manifest = json!({
        "app": t("Nuttle 囤囤鼠", "Nuttle"), "version": env!("CARGO_PKG_VERSION"), "exported_at": store::now(), "format": t("JSON Lines（每行一条 JSON）", "JSON Lines (one JSON per line)"),
        "files": counts,
        "not_included": [t("原始接口响应（raw）：体量大，需要时在「设置 → 关于 → 高级接口 → 原始接口」按接口导出", "Raw endpoint responses: large; export them per endpoint under Settings → About → Advanced interfaces → Raw endpoints"),
                          t("配置（推送地址、模型、其余设置项）：地址里可能带密钥；关注的会话、作者、关键词和简报的时间表在 follows.json", "Configuration (push addresses, models, other settings): addresses can carry keys. Followed chats, authors, keywords and the brief schedule are in follows.json"),
                          t("下载的媒体文件：在下载目录里", "Downloaded media: in the downloads folder")],
        "ref": t("每条内容的唯一引用是 nuttle:<platform>/<kind>/<id>，与「复制给 Agent」一致", "Each item's unique reference is nuttle:<platform>/<kind>/<id>, the same one that copying to an agent gives"),
        "links": t("跨平台关联：同一条内容（公众号文章本身、微信收藏、聊天里转发）在多处出现的一组；key 是公众号链接规整成的 {biz}_{mid}_{idx}，等于公众号文章的 id", "The same item seen in several places (the article itself, a WeChat favorite, a forward in a chat), one group per line; key is the article link reduced to {biz}_{mid}_{idx}, which equals the article's id"),
        "work": t("在做：work_convos 是会话设置（enabled 1 = 参与，整理成事项；关注的会话在 follows.json 的 wechat），work_projects 是在做的事，work_items 是事项（需求 / 待办 / 卡点 / 决定），work_events 是事项每次状态变化与当时的原话，work_outputs 是周报、客户交付报告与出稿", "work_convos holds the chat settings (enabled 1 = you take part and it is organized into items; chats you only follow are in follows.json under wechat), work_projects the projects, work_items the items (request / to-do / blocker / decision), work_events every status change with the words behind it, work_outputs the weekly reports, client reports and drafts"),
        "pieces": t("成品：pieces 每行是一篇产出（kind 图文 / 小红书 / 口播 / 分镜 / 视频 / 报告，status 草稿 / 待发 / 已发，body 是 Markdown，refs 是引用的出处与原话，source = work:<id> 表示来自在做的出稿；视频作品的 work 是对标、剪辑文件夹、镜头与片段、成片）；piece_versions 是每次改动前后的版本（refs 为当时的引用清单，早先的版本为空）", "Each line of pieces is one finished piece (kind, status, a Markdown body, refs = the sources quoted; source = work:<id> means it came from a project's draft; for a video, work holds the reference video, editing folder, shots, clips and final cut); piece_versions holds the version before and after each edit (refs = the sources at that time, empty in early versions)"),
        "parts": t("零件：parts 每行是一条内容（platform/kind/ref_id）按一份拆解配方（recipe）拆出的一块，type 与 fields 的列由配方定义，at.para 是原文第几段、quote 是那段里的原话，by = human 表示人改过", "Each line of parts is one block an item (platform/kind/ref_id) was broken into by a recipe; the recipe defines the columns of type and fields, at.para is the paragraph in the original, quote its exact words, by = human means a person edited it"),
    });
    z.write_all(serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
    z.finish().map_err(|e| e.to_string())?;
    Ok(json!({ "file": file.to_string_lossy(), "counts": counts }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn exports_every_table_as_jsonl() {
        let dir = std::env::temp_dir().join(format!("nuttle-export-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = store::open(dir.clone()).unwrap();
        let db = app.db();
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('reddit','post','p1','t','{\"title\":\"标题\"}',1,1)", []).unwrap();
        db.execute("INSERT INTO entity_tags (platform, kind, id, tag, by, ts) VALUES ('reddit','post','p1','收藏','human',1)", []).unwrap();
        db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated) VALUES ('demand','需求','{}','done',1,1)", []).unwrap();
        db.execute("INSERT INTO kb_topics (name, need, keywords, created, updated) VALUES ('本地模型','24G 显卡跑代码模型','[\"Qwen\"]',1,1)", []).unwrap();
        db.execute("INSERT INTO kb_claims (topic_id, title, valid_from, evidence, verdict, created, updated) VALUES (1,'Q4 量化',1,'[{\"quote\":\"q\"}]','adopt',1,1)", []).unwrap();
        crate::store::set_setting(&db, "follows_keywords", "[\"显卡\"]").unwrap();
        // 在做：项目、事项、带原话的状态变化、周报都要带走
        db.execute("INSERT INTO work_convos (platform, chat_id, name, enabled, roles, created, updated) VALUES ('wechat-local','g@chatroom','项目群',1,'{\"阿青\":{\"role\":\"client\"}}',1,1)", []).unwrap();
        db.execute("INSERT INTO work_projects (name, convos, topics, created, updated) VALUES ('官网改版','[{\"platform\":\"wechat-local\",\"chat_id\":\"g@chatroom\"}]','[]',1,1)", []).unwrap();
        db.execute("INSERT INTO work_items (project_id, platform, chat_id, kind, title, status, created, updated) VALUES (1,'wechat-local','g@chatroom','need','首页加价格说明','raised',1,1)", []).unwrap();
        db.execute("INSERT INTO work_events (item_id, to_status, by, quote, msg_ts, created) VALUES (1,'raised','ai','首页能不能加个价格说明',1,1)", []).unwrap();
        db.execute("INSERT INTO work_outputs (project_id, kind, since, until, body, created) VALUES (1,'weekly',0,1,'本周',1)", []).unwrap();
        let r = export_all(&db, &app.exports).unwrap();
        assert_eq!((r["counts"]["entities"].as_i64(), r["counts"]["entity_tags"].as_i64(), r["counts"]["insights"].as_i64()), (Some(1), Some(1), Some(1)));
        let mut z = zip::ZipArchive::new(std::fs::File::open(r["file"].as_str().unwrap()).unwrap()).unwrap();
        let mut s = String::new();
        z.by_name("entities.jsonl").unwrap().read_to_string(&mut s).unwrap();
        let e: Value = serde_json::from_str(s.lines().next().unwrap()).unwrap();
        assert_eq!(e["data"]["title"], "标题", "data 展开成对象，不是转义过的字符串");
        let mut m = String::new();
        z.by_name("manifest.json").unwrap().read_to_string(&mut m).unwrap();
        assert!(m.contains("not_included"));
        // 英文界面：文件名与说明都是英文
        crate::store::set_setting(&db, "ui_lang", "en").unwrap();
        let e = export_all(&db, &app.exports).unwrap();
        let path = std::path::PathBuf::from(e["file"].as_str().unwrap());
        assert!(path.file_name().unwrap().to_str().unwrap().starts_with("all-data-"), "{path:?}");
        let mut m = String::new();
        zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap().by_name("manifest.json").unwrap().read_to_string(&mut m).unwrap();
        assert!(m.contains("one JSON per line") && !m.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "{m}");
        for f in ["products.jsonl", "resources.jsonl", "approvals.jsonl", "insights.jsonl", "kb_topics.jsonl", "kb_links.jsonl", "kb_runs.jsonl"] {
            assert!(z.by_name(f).is_ok(), "{f}");
        }
        let mut c = String::new();
        z.by_name("kb_claims.jsonl").unwrap().read_to_string(&mut c).unwrap();
        let c: Value = serde_json::from_str(c.lines().next().unwrap()).unwrap();
        assert_eq!((c["verdict"].as_str(), c["evidence"][0]["quote"].as_str()), (Some("adopt"), Some("q")), "知识方案连同人的判断带走，原话展开成对象");
        let mut fl = String::new();
        z.by_name("follows.json").unwrap().read_to_string(&mut fl).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&fl).unwrap()["keywords"], json!(["显卡"]));
        for k in ["work_convos", "work_projects", "work_items", "work_events", "work_outputs"] {
            assert_eq!(r["counts"][k].as_i64(), Some(1), "{k}");
        }
        let mut w = String::new();
        z.by_name("work_events.jsonl").unwrap().read_to_string(&mut w).unwrap();
        assert_eq!(serde_json::from_str::<Value>(w.lines().next().unwrap()).unwrap()["quote"], "首页能不能加个价格说明", "事项的原话带走");
        let mut cv = String::new();
        z.by_name("work_convos.jsonl").unwrap().read_to_string(&mut cv).unwrap();
        assert_eq!(serde_json::from_str::<Value>(cv.lines().next().unwrap()).unwrap()["roles"]["阿青"]["role"], "client", "成员角色展开成对象");
    }
}
