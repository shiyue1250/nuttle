//! Read-only source checks. The first request never configures a source.
//! Only the explicitly selected directory is scanned on confirmation.
use super::*;
use crate::{files, webdav};
use std::collections::BTreeMap;

fn rollup(db: &Connection) -> ResultOf<BTreeMap<String, (i64, i64)>> {
    let mut stmt = db.prepare(
        "SELECT json_extract(data,'$.folder'), count(*), coalesce(max(last_seen),0)
        FROM entities WHERE platform='files' AND kind='file' AND json_type(data,'$.folder')='text'
        GROUP BY json_extract(data,'$.folder')",
    )?;
    let counts = stmt
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(counts)
}
fn listing(db: &Connection, s: &Stamp) -> ResultOf<Value> {
    briefs::personal(db, &s.namespace)?;
    let cfg = files::config(db);
    let mut items = vec![];
    let counts = rollup(db)?;
    let mut add = |path: &str, remote: bool, user: &str| {
        let meta = &cfg["roots"][path];
        let (count, latest) = counts.get(path).copied().unwrap_or_default();
        if path.is_empty() {
            return;
        }
        let rev = fingerprint(&json!([
            s.namespace,
            s.epoch,
            path,
            remote,
            user,
            count,
            latest,
            meta
        ]));
        items.push(
            json!({"root":path,"remote":remote,"user":user,"count":count,"rev":rev,
            "deep":meta["deep"]!=false,"paused":meta["paused"]==true,"last":meta["last"],
            "scans":meta["scans"].as_u64().unwrap_or(0)}),
        );
    };
    for f in cfg["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        add(f, false, "");
    }
    for w in cfg["webdav"].as_array().into_iter().flatten() {
        add(string(w, "url"), true, string(w, "user"));
    }
    Ok(json!({"items":items,"on":cfg["on"],"count":cfg["count"]}))
}
fn lookup<'a>(cfg: &'a Value, root: &str, remote: bool) -> Option<&'a Value> {
    cfg["items"]
        .as_array()?
        .iter()
        .find(|v| v["root"] == root && v["remote"] == remote)
}
fn stale() -> Failure {
    conflict("目录或索引已经改变，请刷新 / Folder or index changed. Refresh.")
}
fn check_current(cfg: &Value, b: &Value, remote: bool, root: &str) -> ResultOf<()> {
    match lookup(cfg, root, remote) {
        Some(v) if v["rev"] == b["rev"] => Ok(()),
        None if b["rev"].is_null() => Ok(()),
        _ => Err(stale()),
    }
}

fn remove_index(db: &Connection, root: &str) -> ResultOf<usize> {
    // Files are indexed through ingest_rows. Trim just this directory's file
    // entries from the local index input so raw search/reparse can't revive it.
    let mut last = 0;
    loop {
        let next=db.query_row("SELECT id,body FROM raw WHERE id>?1 AND host='files.local' AND path='/nuttle/files/files'
                AND source='files' ORDER BY id LIMIT 1",[last],|r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
        let Some((id, body)) = next else { break };
        last = id;
        let Ok(mut data) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        let Some(entries) = data["files"].as_array_mut() else {
            continue;
        };
        let n = entries.len();
        entries.retain(|v| v["folder"] != root);
        if entries.len() == n {
            continue;
        }
        if entries.is_empty() {
            db.execute("DELETE FROM raw WHERE id=?1", [id])?;
        } else {
            let body = data.to_string();
            db.execute(
                "UPDATE raw SET body=?2,bytes=?3 WHERE id=?1",
                params![id, body, body.len() as i64],
            )?;
        }
    }
    let n=db.execute("DELETE FROM entities WHERE platform='files' AND kind='file' AND json_extract(data,'$.folder')=?1",[root])?;
    files::put(db, |v| v["roots"][root]["paused"] = json!(true)).map_err(store_error)?;
    Ok(n)
}

fn remove(
    app: &Shared,
    s: &Stamp,
    b: &Value,
    remote: bool,
    root: &str,
    detach: bool,
) -> ResultOf<Value> {
    if b["confirmed"] != true || b["rev"].is_null() {
        return Err(denied());
    }
    let mut detached = None;
    let result = {
        let db = app.db();
        let tx = db.unchecked_transaction()?;
        let cfg = listing(&tx, s)?;
        check_current(&cfg, b, remote, root)?;
        let item = lookup(&cfg, root, remote).ok_or_else(missing)?;
        let removed = if detach {
            if remote {
                detached = Some(string(item, "user").to_owned());
            }
            files::put(&tx, |v| {
                if remote {
                    if let Some(a) = v["webdav"].as_array_mut() {
                        a.retain(|w| w["url"] != root);
                    }
                } else if let Some(a) = v["folders"].as_array_mut() {
                    a.retain(|w| w != root);
                }
                if let Some(o) = v["roots"].as_object_mut() {
                    o.remove(root);
                }
            })
            .map_err(store_error)?;
            0
        } else {
            if b["count"] != item["count"] || item["count"] == 0 {
                return Err(stale());
            }
            let n = remove_index(&tx, root)?;
            if n as i64 != item["count"].as_i64().unwrap_or(-1) {
                return Err(stale());
            }
            n
        };
        tx.commit()?;
        let mut updated = listing(&db, s)?;
        updated["removed"] = json!(removed);
        updated
    };
    if let Some(user) = detached {
        webdav::set_password(root, &user, "").map_err(|_| {
            bad("已断开，凭据需要手动清理 / Disconnected. Remove the credential manually.")
        })?;
    }
    Ok(result)
}

fn server(root: &str, user: &str, pass: &str, saved: Option<&Value>) -> ResultOf<webdav::Server> {
    let url =
        reqwest::Url::parse(root).map_err(|_| bad("请填写 WebDAV 地址 / Enter a WebDAV URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.has_host()
    {
        return Err(bad("地址请使用 http 或 https，不要附加账号、密码与参数 / Use an HTTP(S) URL without credentials or query"));
    }
    let pass = if pass.is_empty() && saved.is_some_and(|v| v["user"] == user) {
        webdav::password(root, user)
    } else {
        pass.to_owned()
    };
    Ok(webdav::Server {
        url: root.into(),
        user: user.into(),
        pass,
    })
}
fn check_local(root: &str) -> ResultOf<()> {
    files::check_folders(&json!({"folders":[root]})).map_err(|_| {
        bad("请选择存在的文件夹，不可选择整个磁盘 / Choose an existing directory, not a drive")
    })?;
    let path = std::path::Path::new(root);
    let actual = path
        .canonicalize()
        .map_err(|_| bad("目录不可访问，请重新连接 / Cannot reach this directory"))?;
    if actual.parent().is_none() || std::fs::read_dir(path).is_err() {
        return Err(bad(
            "无法读取该目录，请检查权限与路径 / Check directory access and path",
        ));
    }
    Ok(())
}

pub(super) fn dispatch(app: &Shared, s: &Stamp, action: &str, b: &Value) -> ResultOf<Value> {
    let cfg = listing(&*app.reader().map_err(store_error)?, s)?;
    if action == "control.folders" {
        return Ok(cfg);
    }
    let remote = b["remote"]
        .as_bool()
        .ok_or_else(|| bad("选择来源 / Choose a source"))?;
    let raw = text(b, "root", 4096)?;
    let root = if remote {
        raw.trim_end_matches('/')
    } else {
        raw.trim_end_matches(['/', '\\'])
    };
    if root.is_empty() {
        return Err(bad("请选择目录 / Choose a directory"));
    }
    check_current(&cfg, b, remote, root)?;
    let existing = lookup(&cfg, root, remote);
    if matches!(action, "control.remove" | "control.detach") {
        let _lease = files::scan_lock()
            .ok_or_else(|| conflict("扫描进行中，请稍后再试 / Scan in progress"))?;
        return remove(app, s, b, remote, root, action == "control.detach");
    }
    let deep = b["deep"]
        .as_bool()
        .ok_or_else(|| bad("请选择扫描范围 / Select the scan scope"))?;
    let user = if remote { string(b, "user").trim() } else { "" };
    if user.len() > 512 || string(b, "password").len() > 4096 {
        return Err(bad("账号信息过长 / Account details too long"));
    }
    let tag = fingerprint(&json!([
        s.namespace,
        s.epoch,
        root,
        remote,
        user,
        deep,
        b["rev"]
    ]));
    if action == "control.scan" && (b["confirmed"] != true || b["ticket"] != tag) {
        return Err(stale());
    }
    let connection = if remote {
        let client = server(root, user, string(b, "password"), existing)?;
        tokio::runtime::Handle::current().block_on(webdav::check(&client))
            .map_err(|_|bad("无法读取 WebDAV，检查地址、网络和凭据 / Check WebDAV address, connection and credentials"))?;
        Some(client)
    } else {
        check_local(root)?;
        None
    };
    if action == "control.check" {
        return Ok(json!({"ok":true,"root":root,"ticket":tag}));
    }
    if action != "control.scan" {
        return Err(denied());
    }
    let _lease =
        files::scan_lock().ok_or_else(|| conflict("已有扫描在进行中 / Scan in progress"))?;
    check_current(&listing(&app.db(), s)?, b, remote, root)?;
    if let Some(client) = &connection {
        if existing.is_none()
            || !string(b, "password").is_empty()
            || existing.is_some_and(|v| v["user"] != user)
        {
            webdav::set_password(root, user, &client.pass).map_err(|_| {
                bad("无法保存凭据，未开始扫描 / Couldn't save credentials. Scan cancelled.")
            })?;
        }
    }
    {
        let db = app.db();
        let tx = db.unchecked_transaction()?;
        check_current(&listing(&tx, s)?, b, remote, root)?;
        files::put(&tx, |v| {
            if remote {
                let mut list = v["webdav"].as_array().cloned().unwrap_or_default();
                list.retain(|w| w["url"] != root);
                list.push(webdav::entry(root, user));
                v["webdav"] = json!(list);
            } else {
                let mut folders = v["folders"].as_array().cloned().unwrap_or_default();
                if !folders.iter().any(|f| f == root) {
                    folders.push(json!(root));
                }
                v["folders"] = json!(folders);
            }
            if v["on"].is_null() {
                v["on"] = json!(b["auto"] == true);
            }
            v["roots"][root]["paused"] = json!(false);
            v["roots"][root]["deep"] = json!(deep);
        })
        .map_err(store_error)?;
        tx.commit()?;
    }
    if remote {
        if let Some(old) = existing
            .map(|v| string(v, "user"))
            .filter(|old| *old != user)
        {
            let _ = webdav::set_password(root, old, "");
        }
    }
    let scan = files::scan_selected(app, Some(root));
    let mut result = listing(&app.db(), s)?;
    result["scan"] = scan;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checking_scope_and_removing_only_one_index_never_change_originals() {
        let dir = std::env::temp_dir().join(format!(
            "nuttle-control-{}",
            hex::encode(crate::carry::random::<8>())
        ));
        let _guard = store::TempDir(dir.clone());
        let root = dir.join("A");
        let other = dir.join("B");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for p in [
            root.join("a.md"),
            root.join("sub/nested.md"),
            root.join(".hidden"),
            root.join("tmp.tmp"),
            other.join("b.md"),
        ] {
            std::fs::write(p, "test").unwrap();
        }
        let app = std::sync::Arc::new(store::open(dir.join("data")).unwrap());
        let scope = crate::bot_chat::pi::files::stamp(&app).unwrap();
        let scan = |mut b: Value| {
            let ticket = dispatch(&app, &scope, "control.check", &b).unwrap();
            b["confirmed"] = json!(true);
            b["ticket"] = ticket["ticket"].clone();
            dispatch(&app, &scope, "control.scan", &b).unwrap()
        };
        let mut b = json!({"root":root,"remote":false,"deep":false});
        let ticket = dispatch(&app, &scope, "control.check", &b).unwrap();
        assert!(files::config(&app.db())["folders"]
            .as_array()
            .unwrap()
            .is_empty());
        b["ticket"] = ticket["ticket"].clone();
        assert!(dispatch(&app, &scope, "control.scan", &b).is_err());
        let first = scan(b.clone());
        assert_eq!(first["scan"]["new"], 1);
        b["rev"] = first["items"][0]["rev"].clone();
        b["deep"] = json!(true);
        b["confirmed"] = json!(true);
        assert!(dispatch(&app, &scope, "control.scan", &b).is_err());
        let second = scan(b.clone());
        assert_eq!(second["scan"]["new"], 1);
        assert_eq!(second["scan"]["skipped"], 1);
        assert_eq!(second["items"][0]["count"], 2);
        let third = scan(json!({"root":other,"remote":false,"deep":true}));
        assert_eq!(third["count"], 3);
        b["count"] = json!(2);
        assert!(dispatch(&app, &scope, "control.remove", &b).is_err());
        b["rev"] = second["items"][0]["rev"].clone();
        assert_eq!(
            dispatch(&app, &scope, "control.remove", &b).unwrap()["removed"],
            2
        );
        assert_eq!(files::scan(&app)["new"], 0);
        assert_eq!(files::config(&app.db())["count"], 1);
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "test");
        assert!(dispatch(&app, &scope, "control.remove", &b).is_err());
    }
}
