//! 发布后数据回档与复盘：成品标「已发」后，在采到的内容里认出它是哪条
//! （发布地址里的编号 / 地址一致优先；否则标题 + 发布时间前后 2 天），人可改绑、解绑；
//! 每天把那条的播放、点赞、评论、分享、收藏、成交额记一笔，和对标并排；发布满 3 天给复盘建议（放大 / 换品 / 换脚本），
//! 每条写明依据的数字与出处（nuttle: 引用）。不认后台接口的结构：以后在视频号助手 / TikTok 后台采到的作品同样落在 entities 里被认出。

use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::{self, now, Shared};

pub(crate) mod publication;

/// 认得出的指标（各平台映射卡已统一成这些名字）
const METRICS: &[(&str, &[&str])] = &[
    ("views", &["view_count", "play_count"]),
    ("likes", &["like_count"]),
    ("comments", &["comment_count"]),
    ("shares", &["share_count", "forward_count"]),
    ("collects", &["collect_count"]),
    ("sales", &["sales", "gmv"]),
];
const KINDS: &str = "'video','note','post','article','aweme'";

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 数字，或平台给的文字数：「386」「1,234」「1.2万」「3亿」「1万+」（小红书笔记的点赞 / 收藏 / 评论 / 分享是文字，原来一律当没有，回档那天记成空）
fn count(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    let s = v.as_str()?.trim().replace([',', '+'], "");
    let (n, k) = match s.strip_suffix('万') {
        Some(x) => (x, 1e4),
        None => match s.strip_suffix('亿') {
            Some(x) => (x, 1e8),
            None => (s.as_str(), 1.0),
        },
    };
    n.trim().parse::<f64>().ok().map(|f| (f * k).round())
}

fn metrics(data: &Value) -> Value {
    let mut m = serde_json::Map::new();
    for (k, keys) in METRICS {
        if let Some(v) = keys.iter().find_map(|x| count(&data[*x])) {
            m.insert((*k).into(), json!(v));
        }
    }
    Value::Object(m)
}

fn entity(db: &Connection, p: &str, k: &str, id: &str) -> Option<Value> {
    db.query_row("SELECT data FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, id], |r| r.get::<_, String>(0))
        .optional().ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
}

/// 认作品：地址一致或地址里含编号（≥ 6 位）优先；再按标题（去掉「同款：」）+ 发布时间 ±2 天。返回 (平台, 类型, 编号, 怎么认的)
fn find(db: &Connection, title: &str, url: &str, published: i64) -> Option<(String, String, String, &'static str)> {
    let q = |sql: &str, a: &dyn rusqlite::ToSql, b: &dyn rusqlite::ToSql| {
        db.query_row(sql, params![a, b], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().ok().flatten()
    };
    if !url.trim().is_empty() {
        let sql = format!("SELECT platform, kind, id FROM entities WHERE kind IN ({KINDS}) AND json_extract(data,'$.url') = ?1 AND ?2 = ?2 ORDER BY last_seen DESC LIMIT 1");
        if let Some((p, k, i)) = q(&sql, &url.trim(), &0) {
            return Some((p, k, i, "url"));
        }
        // 地址里的编号要是完整的一段（按非字母数字切开），不认半截（原来只要包含就认，一串数字里恰好含某条的编号会认错）
        let sql = format!("SELECT platform, kind, id FROM entities WHERE kind IN ({KINDS}) AND id = ?1 AND ?2 = ?2 ORDER BY last_seen DESC LIMIT 1");
        for tok in url.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-').filter(|t| t.len() >= 6).take(20) {
            if let Some((p, k, i)) = q(&sql, &tok, &0) {
                return Some((p, k, i, "url"));
            }
        }
    }
    let t = title.trim().trim_start_matches("同款：").trim();
    if t.chars().count() >= 6 && published > 0 {
        let sql = format!("SELECT platform, kind, id FROM entities WHERE kind IN ({KINDS}) AND json_extract(data,'$.title') = ?1
                           AND abs(COALESCE(json_extract(data,'$.create_time'), first_seen) - ?2) <= 2 * 86400 ORDER BY last_seen DESC LIMIT 1");
        if let Some((p, k, i)) = q(&sql, &t, &published) {
            return Some((p, k, i, "title"));
        }
    }
    None
}

fn day(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// 跑一遍：已发的成品没认出的去认（人解绑过的不再自动认），认出的记今天的数（同一天覆盖成最新）
pub fn track_all(db: &Connection) -> Result<usize, String> {
    let rows: Vec<(i64, String, String, i64)> = db
        .prepare("SELECT id, title, COALESCE(url,''), COALESCE(published_at, updated) FROM pieces WHERE status = 'published'").map_err(ie)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(ie)?
        .collect::<rusqlite::Result<_>>().map_err(ie)?;
    let mut n = 0;
    for (id, title, url, published) in rows {
        let tr: Option<(Option<String>, Option<String>, Option<String>, String)> = db.query_row("SELECT platform, kind, ref_id, COALESCE(how,'') FROM piece_track WHERE piece_id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().map_err(ie)?;
        let (p, k, rid) = match tr {
            Some((_, _, _, how)) if how == "candidate" => continue, // 只按标题对上的：等人确认，不记数（NDS 28 approve）
            Some((Some(p), Some(k), Some(r), _)) => (p, k, r),
            Some(_) => continue, // 人解绑了
            None => match find(db, &title, &url, published) {
                Some((p, k, r, how)) => {
                    let how = if how == "title" { "candidate" } else { how };
                    db.execute("INSERT INTO piece_track (piece_id, platform, kind, ref_id, how, at) VALUES (?1,?2,?3,?4,?5,?6)", params![id, p, k, r, how, now()]).map_err(ie)?;
                    if how == "candidate" { continue; }
                    (p, k, r)
                }
                None => continue,
            },
        };
        if let Some(d) = entity(db, &p, &k, &rid) {
            let at=now();
            publication::archive_days(db, id).map_err(ie)?;
            let seen = db.query_row("SELECT COALESCE(last_seen,first_seen) FROM entities WHERE platform=?1 AND kind=?2 AND id=?3",
                params![p,k,rid],|r|r.get::<_,Option<i64>>(0)).map_err(ie)?.filter(|t|*t>0).unwrap_or(at);
            publication::write_sample(db,id,0,seen,&metrics(&d)).map_err(ie)?;
            db.execute("INSERT INTO piece_stats (piece_id, day, data, at) VALUES (?1,?2,?3,?4) ON CONFLICT(piece_id, day) DO UPDATE SET data=excluded.data, at=excluded.at",
                       params![id, day(at), metrics(&d).to_string(), at]).map_err(ie)?;
            n += 1;
        }
    }
    publication::track_copies(db).map_err(ie)?;
    Ok(n)
}

/// 人改绑（ref = nuttle:<平台>/<类型>/<编号>）或解绑（ref 为空：记一条空的，之后不再自动认）
pub fn bind(db: &Connection, id: i64, rf: &str) -> Result<(), String> {
    let rf = rf.trim();
    if !rf.is_empty() {
        let mut parts=rf.trim_start_matches("nuttle:").splitn(3,'/');
        let (Some(p),Some(k),Some(r))=(parts.next(),parts.next(),parts.next()) else {return Err("引用格式无效".into())};
        if entity(db,p,k,r).is_none() {return Err("没有采到这一条".into());}
    }
    publication::archive_days(db,id).map_err(ie)?;
    db.execute("DELETE FROM piece_track WHERE piece_id=?1", [id]).map_err(ie)?;
    db.execute("DELETE FROM piece_stats WHERE piece_id=?1", [id]).map_err(ie)?;
    if rf.is_empty() {
        db.execute("INSERT INTO piece_track (piece_id, how, at) VALUES (?1, 'none', ?2)", params![id, now()]).map_err(ie)?;
        return Ok(());
    }
    let mut it = rf.trim_start_matches("nuttle:").splitn(3, '/');
    let (Some(p), Some(k), Some(r)) = (it.next(), it.next(), it.next()) else { return Err("引用要像 nuttle:<平台>/<类型>/<编号>".into()) };
    if entity(db, p, k, r).is_none() {
        return Err("没有采到这一条".into());
    }
    db.execute("INSERT INTO piece_track (piece_id, platform, kind, ref_id, how, at) VALUES (?1,?2,?3,?4,'human',?5)", params![id, p, k, r, now()]).map_err(ie)?;
    track_all(db).map(|_| ())
}

fn num(v: &Value, k: &str) -> Option<f64> {
    v[k].as_f64()
}

fn fmt(x: f64) -> String {
    if x >= 10000.0 { format!("{:.1} 万", x / 10000.0) } else { format!("{}", x.round() as i64) }
}

/// 复盘建议：发布满 3 天、至少有一天的数才给。按「触达比对标、互动率比对标、最近一天增量」三条规则，写明依据
fn advise(published: i64, stats: &[Value], mine_ref: &str, bench: Option<(&str, &Value)>, hooks: &[String]) -> Value {
    let Some(last) = stats.last() else { return json!({ "ready": false, "why": "尚未识别到已发布的内容，或尚未记录到数据" }) };
    let days = (now() - published) / 86400;
    if days < 3 {
        return json!({ "ready": false, "why": format!("发布第 {} 天，满 3 天给复盘", days + 1) });
    }
    // 没有对标就没有「不到对标」可说：不下结论（图文笔记没对标也落到「换脚本」）
    if bench.is_none() {
        return json!({ "ready": false, "nobench": true, "why": "未关联对标作品，无法判断问题在脚本、选题还是发布时间。" });
    }
    let m = &last["data"];
    let reach = |x: &Value| num(x, "views").or_else(|| num(x, "likes"));
    let eng = |x: &Value| Some((num(x, "likes")? + num(x, "comments").unwrap_or(0.0) + num(x, "shares").unwrap_or(0.0)) / num(x, "views").filter(|v| *v > 0.0)?);
    let mut basis = vec![];
    let unit = if num(m, "views").is_some() { "播放" } else { "点赞" };
    let my_reach = reach(m).unwrap_or(0.0);
    basis.push(json!({ "text": format!("你的作品：{unit} {}", fmt(my_reach)), "ref": mine_ref }));
    let ratio = bench.and_then(|(_, b)| reach(b).filter(|x| *x > 0.0)).map(|b| my_reach / b);
    if let (Some(r), Some((bref, b))) = (ratio, bench) {
        basis.push(json!({ "text": format!("对标：{unit} {}，你是它的 {:.0}%", fmt(reach(b).unwrap_or(0.0)), r * 100.0), "ref": bref }));
    }
    // 最近一天的增量与前一天比：还在涨就是放大的信号
    let grow = |i: usize| -> Option<f64> { Some(reach(&stats.get(i)?["data"])? - reach(&stats.get(i.checked_sub(1)?)?["data"])?) };
    let n = stats.len();
    let (g1, g0) = (n.checked_sub(1).and_then(grow), n.checked_sub(2).and_then(grow));
    if let Some(g) = g1 {
        basis.push(json!({ "text": format!("最近一天新增 {unit} {}{}", fmt(g), g0.map(|p| format!("（前一天 {}）", fmt(p))).unwrap_or_default()), "ref": mine_ref }));
    }
    let my_eng = eng(m);
    let b_eng = bench.and_then(|(_, b)| eng(b));
    if let (Some(e), Some(be)) = (my_eng, b_eng) {
        basis.push(json!({ "text": format!("互动率（赞 + 评 + 转 ÷ 播放）：你 {:.1}%，对标 {:.1}%", e * 100.0, be * 100.0), "ref": mine_ref }));
    }
    let sales = num(m, "sales");
    let accelerating = matches!((g1, g0), (Some(a), Some(b)) if a >= b && a > 0.0);
    let (action, say) = if ratio.is_some_and(|r| r >= 0.5) || accelerating {
        ("放大", "触达已到对标一半以上或还在加速：加投流、趁热再发一条同款（同钩子换场景）。")
    } else if sales == Some(0.0) && ratio.is_some_and(|r| r >= 0.2) {
        ("换品", "有人看但没成交：内容能留人，问题多半在货——换更贴这批观众的品，脚本先不动。")
    } else if my_eng.zip(b_eng).is_some_and(|(e, b)| e >= b) {
        ("换脚本（只换开头）", "看了的人互动不差，但触达上不去：问题在前几秒没留住人，照对标的钩子重做开头。")
    } else {
        ("换脚本", "触达和互动都不到对标：照对标的钩子与节奏重写脚本，再发一版。")
    };
    let hook_basis: Vec<Value> = if action.starts_with("换脚本") {
        hooks.iter().take(2).map(|h| json!({ "text": format!("对标的钩子：{h}"), "ref": bench.map(|b| b.0).unwrap_or("") })).collect()
    } else {
        vec![]
    };
    basis.extend(hook_basis);
    json!({ "ready": true, "action": action, "say": say, "basis": basis, "day": days + 1 })
}

/// 给成品详情：认出的是哪条、每天的数、对标的数、复盘建议
pub fn attach(db: &Connection, v: &mut Value) {
    let Some(id) = v["id"].as_i64() else { return };
    if v["status"] != "published" {
        return;
    }
    let tr = db.query_row("SELECT platform, kind, ref_id, how FROM piece_track WHERE piece_id=?1", [id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))).optional().ok().flatten();
    let stats: Vec<Value> = db.prepare("SELECT day, data FROM piece_stats WHERE piece_id=?1 ORDER BY day").and_then(|mut s| {
        s.query_map([id], |r| Ok(json!({ "day": r.get::<_, String>(0)?, "data": serde_json::from_str::<Value>(&r.get::<_, String>(1)?).unwrap_or(json!({})) })))?.collect()
    }).unwrap_or_default();
    let mine = match &tr {
        Some((Some(p), Some(k), Some(r), how)) => {
            let d = entity(db, p, k, r).unwrap_or(Value::Null);
            json!({ "ref": format!("nuttle:{p}/{k}/{r}"), "platform": p, "kind": k, "id": r, "how": how, "title": d["title"] })
        }
        Some((_, _, _, how)) => json!({ "how": how }),
        None => Value::Null,
    };
    let b = &v["work"]["bench"];
    let bench = b["id"].as_str().and_then(|i| entity(db, b["platform"].as_str()?, b["kind"].as_str()?, i)).map(|d| (b["ref"].as_str().unwrap_or("").to_string(), metrics(&d)));
    let hooks: Vec<String> = b["id"].as_str().map(|i| crate::parts::items(db, b["platform"].as_str().unwrap_or(""), b["kind"].as_str().unwrap_or(""), i).unwrap_or_default())
        .unwrap_or_default().iter().filter(|x| x["recipe"] == "shots" && x["type"] == "hook").filter_map(|x| x["fields"]["what"].as_str().map(String::from)).collect();
    let published = v["published_at"].as_i64().unwrap_or(0);
    let review = advise(published, &stats, mine["ref"].as_str().unwrap_or(""), bench.as_ref().map(|(r, m)| (r.as_str(), m)), &hooks);
    v["after"] = json!({ "track": mine, "stats": stats, "bench": bench.map(|(r, m)| json!({ "ref": r, "data": m })), "review": review });
}

/// 发布在外部服务上的作品没有网页可采（生财有术不抓网页，只走它的官方 MCP）：回档前经已接的 MCP 拉一次详情存进原始记录，
/// 映射卡 scys/topic-detail 把它认成内容，track_all 再按地址里的编号认出是哪条、记当天的数。
/// ponytail: 只认 scys.com/articleDetail/<类型>/<编号> → scys.topicDetail；别的外部服务要回档时在这里加一行
pub async fn refresh_external(app: &Shared) {
    let urls: Vec<String> = {
        let db = app.db();
        db.prepare("SELECT url FROM pieces WHERE status = 'published' AND url LIKE '%scys.com/articleDetail/%'")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default()
    };
    for u in urls {
        let mut it = u.split("scys.com/articleDetail/").nth(1).unwrap_or("").split(['/', '?', '#']);
        let (Some(t), Some(id)) = (it.next(), it.next()) else { continue };
        if t.is_empty() || id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Err(e) = crate::mcp_client::collect_once(app, "scys", "topicDetail", json!({ "entityType": t, "entityId": id })).await {
            crate::elog!("[nuttle] 发布后回档（生财有术 {id}）：{e}");
        }
    }
    if let Err(e) = store::with_db(app, track_all).await {
        crate::elog!("[nuttle] 发布后回档：{e}");
    }
}

/// 后台：启动 2 分钟后、之后每小时跑一遍（演示模式不跑）
pub async fn run(app: Shared) {
    if crate::demo::on() {
        return;
    }
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        refresh_external(&app).await; // 含 track_all
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_read_text_counts() {
        let m = metrics(&json!({ "like_count": "1.2万", "comment_count": "3", "share_count": 5, "collect_count": "1,234", "view_count": "1万+", "sales": "abc" }));
        assert_eq!(m, json!({ "likes": 12000.0, "comments": 3.0, "shares": 5.0, "collects": 1234.0, "views": 10000.0 }));
        assert_eq!(metrics(&json!({ "like_count": "0" }))["likes"], 0.0, "小红书刚发的笔记：「0」也要记成 0");
    }

    fn ent(db: &Connection, p: &str, id: &str, d: Value) {
        db.execute("INSERT OR REPLACE INTO entities (platform, kind, id, source, data, card, card_version, first_seen, last_seen) VALUES (?1,'video',?2,'s',?3,'c','1',1,1)", params![p, id, d.to_string()]).unwrap();
    }

    #[test]
    fn url_match_needs_the_whole_id() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        ent(&db, "douyin", "7400000001", json!({ "title": "某条" }));
        assert_eq!(find(&db, "", "https://www.douyin.com/video/7400000001?from=share", 0).map(|x| x.2), Some("7400000001".into()));
        assert!(find(&db, "", "https://www.douyin.com/video/97400000001234", 0).is_none(), "编号只是一长串数字的一截：不认");
    }

    #[test]
    fn recognizes_published_work_logs_days_and_advises_with_sources() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let t = now();
        // 对标：播放 100 万；我的作品：标题对得上、发布时间在 2 天内
        ent(&db, "douyin", "b1", json!({ "title": "对标", "view_count": 1_000_000, "like_count": 50_000, "comment_count": 1000, "share_count": 1000 }));
        ent(&db, "douyin", "7400000001", json!({ "title": "妈妈冲进病房那一刻", "create_time": t - 4 * 86400, "view_count": 20_000, "like_count": 400 }));
        let p = crate::pieces::save(&db, &json!({ "kind": "video", "title": "同款：妈妈冲进病房那一刻" }), "human").unwrap();
        let id = p["id"].as_i64().unwrap();
        db.execute("UPDATE pieces SET status='published', published_at=?1, work=?2 WHERE id=?3", params![t - 4 * 86400, json!({ "bench": { "platform": "douyin", "kind": "video", "id": "b1", "ref": "nuttle:douyin/video/b1" }, "shots": [] }).to_string(), id]).unwrap();
        assert_eq!(track_all(&db).unwrap(), 0, "只按标题对上：算候选，不记数");
        let v = crate::pieces::get(&db, id).unwrap();
        assert_eq!((v["after"]["track"]["ref"].as_str(), v["after"]["track"]["how"].as_str()), (Some("nuttle:douyin/video/7400000001"), Some("candidate")));
        bind(&db, id, "nuttle:douyin/video/7400000001").unwrap(); // 人确认候选
        // 补两天的数：增量在掉 → 不是放大；触达只有对标 2%、互动率也低 → 换脚本，依据里有对标的出处
        db.execute("INSERT OR REPLACE INTO piece_stats (piece_id, day, data, at) VALUES (?1,'2026-10-28',?2,1),(?1,'2026-10-29',?3,1)", params![id, json!({ "views": 8000.0 }).to_string(), json!({ "views": 15000.0 }).to_string()]).unwrap();
        let r = &crate::pieces::get(&db, id).unwrap()["after"]["review"];
        assert_eq!((r["ready"].as_bool(), r["action"].as_str()), (Some(true), Some("换脚本")), "{r}");
        assert!(r["basis"].as_array().unwrap().iter().any(|b| b["ref"] == "nuttle:douyin/video/b1" && b["text"].as_str().unwrap().contains("2%")));
        // 人解绑 → 不再自动认；改绑到地址
        bind(&db, id, "").unwrap();
        track_all(&db).unwrap();
        assert!(crate::pieces::get(&db, id).unwrap()["after"]["track"]["ref"].is_null());
        assert!(bind(&db, id, "nuttle:douyin/video/nope").is_err());
        bind(&db, id, "nuttle:douyin/video/7400000001").unwrap();
        assert_eq!(crate::pieces::get(&db, id).unwrap()["after"]["stats"].as_array().unwrap().len(), 1, "改绑后从今天重新记");
        // 地址认：发布地址里有编号
        let q = crate::pieces::save(&db, &json!({ "kind": "video", "title": "另一条" }), "human").unwrap();
        crate::pieces::save(&db, &json!({ "id": q["id"], "status": "published", "url": "https://www.douyin.com/video/7400000001" }), "human").unwrap();
        track_all(&db).unwrap();
        let w = crate::pieces::get(&db, q["id"].as_i64().unwrap()).unwrap();
        assert_eq!((w["after"]["track"]["how"].as_str(), w["after"]["review"]["ready"].as_bool()), (Some("url"), Some(false)), "刚发的不给复盘");
        // 没对标：满 3 天、数全是 0 也不下「换脚本」
        let r = advise(t - 10 * 86400, &[json!({ "day": "2026-11-13", "data": { "likes": 0.0 } })], "nuttle:xiaohongshu/note/x", None, &[]);
        assert_eq!((r["ready"].as_bool(), r["nobench"].as_bool()), (Some(false), Some(true)), "{r}");
    }
}
