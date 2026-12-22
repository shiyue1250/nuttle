//! Per-edition publication material. A link records a publication the user
//! made elsewhere. This module does no network or platform work.
use super::*;
use crate::pieces;
use rusqlite::Row;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Debug)]
pub(crate) struct Error(pub u16, pub String);
type Out<T> = Result<T, Error>;

fn bad(message: &str) -> Error {
    Error(400, message.into())
}
fn conflict(message: &str) -> Error {
    Error(409, message.into())
}
fn missing() -> Error {
    Error(404, "没有这条记录 / Record not found".into())
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        crate::elog!("[nuttle] publication: {error}");
        Error(
            500,
            "保存或读取失败 / Could not store or read the publication".into(),
        )
    }
}
fn field<'a>(b: &'a Value, k: &str) -> &'a str {
    b[k].as_str().unwrap_or("")
}
fn positive(b: &Value, k: &str) -> Out<i64> {
    b[k].as_i64()
        .filter(|i| *i > 0)
        .ok_or_else(|| bad("缺少编号 / Missing identifier"))
}

fn public_url(input: &str) -> Out<String> {
    let invalid = || bad("请填写完整的网页链接 / Enter the full web address");
    let input = input.trim();
    if input.len() > 4096 || input.chars().any(char::is_whitespace) || !input.contains("://") {
        return Err(invalid());
    }
    let u = reqwest::Url::parse(input).map_err(|_| invalid())?;
    if !matches!(u.scheme(), "https" | "http")
        || !u.username().is_empty()
        || u.password().is_some()
        || !u.host_str().is_some_and(|s| s.contains('.'))
    {
        return Err(invalid());
    }
    Ok(input.to_owned())
}

fn unique_address(db: &Connection, url: &str, kind: &str, id: i64) -> Out<()> {
    let duplicates:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM publication_kits WHERE url=?1 AND (?2<>'kit' OR id<>?3)
          UNION ALL SELECT 1 FROM pieces WHERE status='published' AND url=?1 AND (?2<>'piece' OR id<>?3))",
        params![url,kind,id], |r|r.get(0))?;
    if duplicates {
        return Err(conflict("此链接已关联其他记录 / Link already in use"));
    }
    Ok(())
}

fn edition(db: &Connection, pid: i64) -> Out<(Value, i64, String)> {
    let mut piece = pieces::get(db, pid).map_err(|_| missing())?;
    // Reading a piece drops damaged navigation links. Their private labels and
    // quotes still belong to the publication check and the original's version.
    let raw: String = db.query_row(
        "SELECT COALESCE(refs,'[]') FROM pieces WHERE id=?1",
        [pid],
        |row| row.get(0),
    )?;
    if !raw.trim().is_empty() {
        let refs: Value = serde_json::from_str(&raw)
            .map_err(|_| bad("请先修复原稿引用 / Repair the source references"))?;
        if !refs.is_array() && !refs.is_null() {
            return Err(bad("请先修复原稿引用 / Repair the source references"));
        }
        if refs.is_array() {
            piece["refs"] = refs;
        }
    }
    if !matches!(field(&piece, "kind"), "article" | "xhs") || piece["work"].is_object() {
        return Err(bad("请选择图文或笔记 / Choose an article or note"));
    }
    let version = piece["versions"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|x| x["version"].as_i64())
        .unwrap_or(0)
        + 1;
    let state = json!([
        pid,
        version,
        piece["kind"],
        piece["title"],
        piece["body"],
        piece["media"],
        piece["refs"]
    ]);
    let key = hex::encode(Sha256::digest(state.to_string()));
    Ok((piece, version, key))
}

fn files(piece: &Value) -> Vec<&Value> {
    piece["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| {
            let name = field(x, "file");
            matches!(field(x, "role"), "image" | "cover")
                && !name.is_empty()
                && Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
        })
        .collect()
}
fn source(db: &Connection, pid: i64) -> Out<Value> {
    let (p, v, key) = edition(db, pid)?;
    let mut stmt = db.prepare(
        "SELECT id,rev,channel,account,title,body,media FROM publication_kits
        WHERE piece_id=?1 AND source_key=?2 AND posted IS NULL ORDER BY updated DESC, id DESC",
    )?;
    let drafts=stmt.query_map(params![pid,key],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"rev":r.get::<_,i64>(1)?,
        "channel":r.get::<_,String>(2)?,"account":r.get::<_,String>(3)?,"title":r.get::<_,String>(4)?,
        "body":r.get::<_,String>(5)?,"media":json_list(r,6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"piece_id":pid,"version":v,"source_key":key,"title":p["title"],"kind":p["kind"],
        "body":pieces::public_part(field(&p,"body")),"images":files(&p),"drafts":drafts}),
    )
}

fn json_list(row: &Row<'_>, n: usize) -> rusqlite::Result<Value> {
    let json = row.get::<_, String>(n)?;
    Ok(serde_json::from_str(&json).unwrap_or(json!([])))
}

fn has_source_text(p: &Value, text: &str) -> bool {
    p["refs"].as_array().into_iter().flatten().any(|r| {
        ["quote", "label"].iter().any(|k| {
            let needle = field(r, k).trim();
            needle.chars().count() > 1 && text.contains(needle)
        })
    })
}

fn save(db: &Connection, base: &Path, b: &Value, link: bool) -> Out<Value> {
    let pid = positive(b, "piece_id")?;
    let (p, v, key) = edition(db, pid)?;
    if b["source_key"] != key {
        return Err(conflict(
            "原稿已变动，请重新选择版本 / Source changed. Reopen this version",
        ));
    }
    let channel = field(b, "channel");
    let limit = match channel {
        "xhs" => 20,
        "wechat" => 64,
        _ => return Err(bad("请选择平台 / Choose a platform")),
    };
    let title = field(b, "title").trim();
    let body = field(b, "body");
    let account = field(b, "account").trim();
    if title.chars().count() > 120 || account.chars().count() > 80 || body.chars().count() > 200_000
    {
        return Err(bad("物料超出长度限制 / Material is too long"));
    }
    let media = b["media"]
        .as_array()
        .filter(|a| a.len() <= 120)
        .ok_or_else(|| bad("图片列表无效 / Invalid images"))?;
    let mut seen = std::collections::HashSet::new();
    let allowed = files(&p);
    for f in media {
        let Some(file) = f.as_str() else {
            return Err(bad("图片名称无效 / Invalid filename"));
        };
        if !seen.insert(file) || !allowed.iter().any(|x| x["file"] == file) {
            return Err(conflict("图片已变更 / Images changed"));
        }
        if link && !pieces::media_dir(base, pid).join(file).is_file() {
            return Err(conflict(
                "找不到图片，请先修复或移除 / Repair or remove missing images",
            ));
        }
    }
    let at = now();
    let url = if link {
        if b["confirmed"] != true
            || title.is_empty()
            || title.chars().count() > limit
            || body.trim().is_empty()
        {
            return Err(bad("请先核对标题和正文 / Review title and text first"));
        }
        let text = format!("{title}\n{body}").to_lowercase();
        if has_source_text(&p, &format!("{title}\n{body}"))
            || pieces::public_part(&text) != text
            || text.contains("nuttle:")
            || text.contains("nuttle@")
            || text.contains("file://")
            || text.contains("/api/pieces/media")
            || text.contains("<!--")
        {
            return Err(bad(
                "请移除内部链接或标注 / Remove internal links and markup",
            ));
        }
        let url = public_url(field(b, "url"))?;
        unique_address(db, &url, "kit", 0)?;
        url
    } else {
        String::new()
    };
    let posted = link.then_some(at);
    let order = b["media"].to_string();
    let id = if let Some(id) = b["id"].as_i64().filter(|i| *i > 0) {
        let rev = positive(b, "rev")?;
        let changed=db.execute("UPDATE publication_kits SET title=?1,body=?2,account=?3,media=?4,url=?5,
          posted=?6,updated=?7,rev=rev+1 WHERE id=?8 AND rev=?9 AND channel=?10 AND piece_id=?11 AND source_key=?12 AND posted IS NULL",
          params![title,body,account,order,url,posted,at,id,rev,channel,pid,key])?;
        if changed != 1 {
            return Err(conflict(
                "物料已更新，请重新读取 / Draft changed. Reload it",
            ));
        }
        id
    } else {
        let saved=db.execute("INSERT OR IGNORE INTO publication_kits(piece_id,version,source_key,channel,account,title,body,media,url,posted,updated,rev)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,1)",params![pid,v,key,channel,account,title,body,order,url,posted,at])?;
        if saved != 1 {
            return Err(conflict(
                "此平台已保存草稿，请重新读取 / A draft already exists for this platform",
            ));
        }
        db.last_insert_rowid()
    };
    let rev = db.query_row("SELECT rev FROM publication_kits WHERE id=?1", [id], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(json!({"id":id,"rev":rev,"kind":"kit","piece_id":pid,"linked":link}))
}

fn list(db: &Connection) -> Out<Value> {
    let mut stmt=db.prepare("SELECT 'kit',id,piece_id,version,channel,account,title,url,posted,media,rev
      FROM publication_kits WHERE posted IS NOT NULL
      UNION ALL SELECT 'piece',id,id,1+COALESCE((SELECT max(version) FROM piece_versions WHERE piece_id=pieces.id),0),
        kind,'',title,COALESCE(url,''),COALESCE(published_at,updated),COALESCE(media,'[]'),updated
      FROM pieces WHERE status='published' ORDER BY 9 DESC,2 DESC")?;
    let items=stmt.query_map([],|r|{
        let kind=r.get::<_,String>(0)?;
        let media=json_list(r,9)?;
        let cover=media.as_array().and_then(|a|if kind=="kit"{a.first().and_then(|f|f.as_str())}
            else{a.iter().find(|f| f["role"]=="cover"||f["role"]=="image").and_then(|f|f["file"].as_str())});
        Ok(json!({"kind":kind,"id":r.get::<_,i64>(1)?,"piece_id":r.get::<_,i64>(2)?,"version":r.get::<_,i64>(3)?,
          "channel":r.get::<_,String>(4)?,"account":r.get::<_,String>(5)?,"title":r.get::<_,String>(6)?,
          "url":r.get::<_,String>(7)?,"posted":r.get::<_,i64>(8)?,"cover":cover,"rev":r.get::<_,i64>(10)?}))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"items":items}))
}

fn target(db: &Connection, b: &Value) -> Out<(i64, i64, String, i64)> {
    let id = positive(b, "id")?;
    let sql = match field(b, "kind") {
        "piece" => {
            "SELECT id,0,COALESCE(url,''),updated FROM pieces WHERE id=?1 AND status='published'"
        }
        "kit" => {
            "SELECT piece_id,id,url,rev FROM publication_kits WHERE id=?1 AND posted IS NOT NULL"
        }
        _ => return Err(bad("选择发布记录 / Select a publication")),
    };
    db.query_row(sql, [id], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })
    .optional()?
    .ok_or_else(missing)
}

pub(super) fn archive_days(db: &Connection, pid: i64) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT OR IGNORE INTO piece_samples(piece_id,publication_id,day,at,data)
      SELECT piece_id,0,day,at,data FROM piece_stats old WHERE piece_id=?1
      AND NOT EXISTS (SELECT 1 FROM piece_samples s WHERE s.piece_id=old.piece_id
      AND s.publication_id=0 AND s.day=old.day)",
        [pid],
    )
}

fn change_url(db: &Connection, b: &Value) -> Out<Value> {
    let (pid, kit, old, rev) = target(db, b)?;
    if b["confirmed"] != true || b["before"] != old || b["rev"] != rev {
        return Err(conflict(
            "发布记录已变化，请重新核对 / Review this publication again",
        ));
    }
    let raw = b["url"]
        .as_str()
        .ok_or_else(|| bad("请核对链接 / Check URL"))?
        .trim();
    let url = if raw.is_empty() {
        String::new()
    } else {
        let new = public_url(raw)?;
        unique_address(db, &new, field(b, "kind"), positive(b, "id")?)?;
        new
    };
    if url == old {
        return Err(bad("链接没有变化 / No changes to the link"));
    }
    if kit > 0 {
        db.execute(
            "UPDATE publication_kits SET url=?1,rev=rev+1,updated=?2 WHERE id=?3",
            params![url, now(), kit],
        )?;
    } else {
        archive_days(db, pid)?;
        db.execute(
            "UPDATE pieces SET url=?1,updated=?2 WHERE id=?3",
            params![url, now(), pid],
        )?;
        db.execute("DELETE FROM piece_track WHERE piece_id=?1", [pid])?;
        if url.is_empty() {
            db.execute(
                "INSERT INTO piece_track (piece_id,how,at) VALUES(?1,'none',?2)",
                params![pid, now()],
            )?;
        }
    }
    Ok(json!({"ok":true}))
}

fn sample(db: &Connection, pid: i64, kit: i64, url: &str) -> rusqlite::Result<bool> {
    let mut prior = None;
    let mut disabled = false;
    if kit == 0 {
        let row = db
            .query_row(
                "SELECT platform,kind,ref_id,how FROM piece_track WHERE piece_id=?1",
                [pid],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((_, _, _, how)) if how == "candidate" => (), // 候选不算关联
            Some((Some(p), Some(k), Some(i), _)) => prior = Some((p, k, i)),
            Some(_) => disabled = true,
            _ => (),
        }
    }
    if prior.is_none() && !disabled && !url.is_empty() {
        prior = find(db, "", url, 0).map(|(p, k, i, _)| (p, k, i));
    }
    let Some((p, k, i)) = prior else {
        return Ok(false);
    };
    let found=db.query_row("SELECT data,COALESCE(last_seen,first_seen) FROM entities WHERE platform=?1 AND kind=?2 AND id=?3",
        params![p,k,i],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<i64>>(1)?))).optional()?;
    let Some((raw, Some(at))) = found else {
        return Ok(false);
    };
    if at <= 0 {
        return Ok(false);
    }
    if let Ok(data) = serde_json::from_str::<Value>(&raw) {
        write_sample(db, pid, kit, at, &metrics(&data))?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn write_sample(
    db: &Connection,
    pid: i64,
    kit: i64,
    at: i64,
    m: &Value,
) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO piece_samples(piece_id,publication_id,day,at,data) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(piece_id,publication_id,at) DO UPDATE SET data=excluded.data",
        params![pid, kit, day(at), at, m.to_string()],
    )
}

pub(super) fn track_copies(db: &Connection) -> rusqlite::Result<()> {
    let mut s = db.prepare(
        "SELECT piece_id,id,url FROM publication_kits WHERE posted IS NOT NULL AND url<>''",
    )?;
    let rows = s.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (pid, id, url) = row?;
        sample(db, pid, id, &url)?;
    }
    Ok(())
}

fn timeline(db: &Connection, b: &Value) -> Out<Value> {
    let (pid, kit, url, rev) = target(db, b)?;
    if kit == 0 {
        archive_days(db, pid)?;
    }
    let matched = sample(db, pid, kit, &url)?;
    let mut query = db.prepare(
        "SELECT day,at,data FROM piece_samples WHERE piece_id=?1 AND publication_id=?2 ORDER BY at",
    )?;
    let rows = query
        .query_map(params![pid, kit], |r| {
            Ok(json!({"day":r.get::<_,String>(0)?,"at":r.get::<_,i64>(1)?,
        "data":serde_json::from_str::<Value>(&r.get::<_,String>(2)?).unwrap_or(json!({}))}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"rows":rows,"matched":matched,"rev":rev,"url":url}))
}

pub(crate) fn run(db: &Connection, base: &Path, b: &Value) -> Out<Value> {
    let tx = db.unchecked_transaction()?;
    let result = match field(b, "action") {
        "source" => source(&tx, positive(b, "piece_id")?),
        "save" | "link" => save(&tx, base, b, b["action"] == "link"),
        "list" => list(&tx),
        "timeline" => timeline(&tx, b),
        "url" => change_url(&tx, b),
        _ => Err(bad("请选择物料操作 / Choose a publication action")),
    }?;
    tx.commit()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run_here(db: &Connection, b: Value) -> Out<Value> {
        run(db, Path::new("."), &b)
    }
    fn draft() -> (Connection, Value) {
        let db = Connection::open_in_memory().unwrap();
        crate::store::init_schema(&db).unwrap();
        let p = pieces::save(
            &db,
            &json!({"kind":"article","title":"原文","body":"可以公开\n## 内部依据\n不外发"}),
            "human",
        )
        .unwrap();
        let data = run_here(&db, json!({"action":"source","piece_id":p["id"]})).unwrap();
        assert_eq!(data["body"], "可以公开");
        let b = json!({"action":"save","piece_id":p["id"],"source_key":data["source_key"],"channel":"xhs",
            "account":"读书会","media":[],"title":"独立标题","body":"独立文案"});
        (db, b)
    }

    #[test]
    fn local_draft_link_and_unlink_keep_original_and_samples() {
        let (db, mut b) = draft();
        let saved = run_here(&db, b.clone()).unwrap();
        b["id"] = saved["id"].clone();
        b["rev"] = saved["rev"].clone();
        assert_eq!(run_here(&db, b.clone()).unwrap()["rev"], 2);
        assert_eq!(run_here(&db, b.clone()).unwrap_err().0, 409);
        b["rev"] = json!(2);
        b["action"] = json!("link");
        b["confirmed"] = json!(true);
        b["url"] = json!("https://example.invalid/author/post1122");
        let linked = run_here(&db, b.clone()).unwrap();
        assert_eq!(linked["rev"], 3);
        let pid = positive(&b, "piece_id").unwrap();
        assert_eq!(pieces::get(&db, pid).unwrap()["title"], "原文");
        let mut copy = b.clone();
        copy["channel"] = json!("wechat");
        copy["id"] = Value::Null;
        assert_eq!(run_here(&db, copy).unwrap_err().0, 409);
        let post = run_here(&db, json!({"action":"list"})).unwrap()["items"][0].clone();
        assert_eq!(post["account"], "读书会");
        db.execute(
            "INSERT INTO entities (platform,kind,id,source,data,first_seen,last_seen)
            VALUES('x','note','post1122','test',?1,1700000000,1700000000)",
            [json!({"url":b["url"],"view_count":0}).to_string()],
        )
        .unwrap();
        let query = json!({"action":"timeline","id":post["id"],"kind":"kit"});
        let data = run_here(&db, query.clone()).unwrap();
        assert_eq!(data["rows"][0]["data"]["views"], 0.0);
        db.execute(
            "UPDATE entities SET last_seen=last_seen+2, data=?1",
            [json!({"url":b["url"],"collect_count":6}).to_string()],
        )
        .unwrap();
        track_copies(&db).unwrap();
        let rows = run_here(&db, query.clone()).unwrap()["rows"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert!(rows[1]["data"]["views"].is_null());
        let unlink = json!({"action":"url","kind":"kit","id":post["id"],"rev":post["rev"],"before":post["url"],"url":"","confirmed":true});
        run_here(&db, unlink.clone()).unwrap();
        assert_eq!(run_here(&db, unlink).unwrap_err().0, 409);
        let result = run_here(&db, query).unwrap();
        assert_eq!(result["url"], "");
        assert_eq!(result["rows"], rows);
    }

    #[test]
    fn manual_links_must_not_include_private_quotes_or_labels() {
        let (db, mut b) = draft();
        let refs = json!([
            {"label":"内测组", "quote":"原始建议"},
            null,
            {"ref":"nuttle:test/a/1", "label":"编辑部", "quote":"内部意见"}
        ]);
        let id = b["piece_id"].as_i64().unwrap();
        db.execute("UPDATE pieces SET refs=?1 WHERE id=?2", params![refs.to_string(), id]).unwrap();
        let source = run_here(&db, json!({"action":"source","piece_id":id})).unwrap();
        b["source_key"] = source["source_key"].clone();
        b["action"] = json!("link");
        b["confirmed"] = json!(true);
        b["url"] = json!("https://example.invalid/post");
        for content in ["摘录原始建议", "来自内测组", "引用内部意见", "来自编辑部"] {
            b["body"] = json!(content);
            assert_eq!(run_here(&db, b.clone()).unwrap_err().0, 400);
        }
        b["body"] = json!("公开文章");
        assert_eq!(run_here(&db, b).unwrap()["linked"], true);
    }

    #[test]
    fn stale_sources_invalid_files_and_private_content_cannot_be_linked() {
        let (db, mut b) = draft();
        b["action"] = json!("link");
        b["confirmed"] = json!(true);
        b["url"] = json!("https://example.invalid/post");
        for (k, v) in [
            ("url", json!("javascript:alert(1)")),
            ("body", json!("out\n## 内部依据\nprivate")),
            ("media", json!(["unknown"])),
            ("confirmed", json!(false)),
        ] {
            let mut request = b.clone();
            request[k] = v;
            assert!(run_here(&db, request).is_err());
        }
        pieces::save(&db, &json!({"id":b["piece_id"],"body":"第二版"}), "human").unwrap();
        assert_eq!(run_here(&db, b).unwrap_err().0, 409);
        assert_eq!(
            run_here(&db, json!({"action":"list"})).unwrap()["items"],
            json!([])
        );
    }

    #[test]
    fn preexisting_daily_stats_survive_unlink() {
        let (db, b) = draft();
        let p = pieces::save(
            &db,
            &json!({"id":b["piece_id"],"status":"published","url":"https://example.invalid/read"}),
            "human",
        )
        .unwrap();
        let pid = positive(&b, "piece_id").unwrap();
        db.execute(
            "INSERT INTO piece_stats (piece_id,day,at,data) VALUES (?1,'2026-10-10',123,'{}')",
            [pid],
        )
        .unwrap();
        run_here(&db,json!({"action":"url","kind":"piece","id":pid,"rev":p["updated"],"before":p["url"],"confirmed":true,"url":""})).unwrap();
        assert_eq!(
            run_here(&db, json!({"action":"timeline","id":pid,"kind":"piece"})).unwrap()["rows"][0]
                ["day"],
            "2026-10-10"
        );
    }
}
