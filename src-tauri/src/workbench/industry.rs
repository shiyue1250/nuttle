//! 行业工作台：
//! 行业包是一份配置（registry/industries/），切过去只换视角不换数据——侧栏叫法、首页行业卡片（用自己的数据现算）、「先接这几处」。
//! 演示包（worker/demo-packs/）的首页卡片用同一套写法，演示时对着塞好的示例数据算

use std::collections::HashMap;

use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Value};

use crate::store::{self, Shared};

const BUILTIN: &[&str] = &[include_str!("../../../registry/industries/drama.json")];
/// 一张卡最多从多少条里挑（按最后看到倒序）：库很大时不全表算
const SCAN: i64 = 3000;

fn usable(p: &Value) -> bool {
    p["id"].as_str().is_some_and(|i| !i.is_empty() && i.len() <= 32 && i.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')) && p["cards"].is_array()
}

/// 行业包：内置一份；「更新平台列表」拿到的索引里有 industries 时同 id 以远端为准、远端新增的也列上（改内容不用发版）
pub fn packs(db: &Connection) -> Vec<Value> {
    let mut out: Vec<Value> = BUILTIN.iter().filter_map(|s| serde_json::from_str(s).ok()).collect();
    let idx: Value = serde_json::from_str(&store::setting(db, "market_index", "")).unwrap_or_default();
    for r in idx["industries"].as_array().into_iter().flatten().filter(|p| usable(p)) {
        match out.iter_mut().find(|p| p["id"] == r["id"]) {
            Some(p) => *p = r.clone(),
            None => out.push(r.clone()),
        }
    }
    out
}

/// 当前行业；空 = 个人
pub fn current_id(db: &Connection) -> String {
    let id = store::setting(db, "industry", "");
    if packs(db).iter().any(|p| p["id"] == id.as_str()) { id } else { String::new() }
}

pub fn set(db: &Connection, id: &str) -> Result<(), String> {
    if !id.is_empty() && !packs(db).iter().any(|p| p["id"] == id) {
        return Err("没有这个行业".into());
    }
    store::set_setting(db, "industry", id).map_err(|e| e.to_string())?;
    crate::usage::hit(&format!("industry:{}", if id.is_empty() { "personal" } else { id }));
    Ok(())
}

/// 正在用的配置：演示中是演示包，否则是选中的行业包
pub(crate) fn active(db: &Connection) -> Option<Value> {
    if let Some(p) = crate::demo::current() {
        return Some(p.clone());
    }
    let id = current_id(db);
    packs(db).into_iter().find(|p| p["id"] == id.as_str())
}

/// 页面：能切的行业、当前是哪个、侧栏叫法
pub fn view(db: &Connection) -> Value {
    // transition：切进这个行业时的过场（21g），由包配置，没配就只用通用转场
    let list: Vec<Value> = packs(db).iter().map(|p| json!({ "id": p["id"], "name": p["name"], "desc": p["desc"], "transition": p["transition"] })).collect();
    let a = active(db);
    json!({ "list": list, "current": current_id(db), "demo": crate::demo::on(), "nav": a.as_ref().map(|p| p["nav"].clone()).unwrap_or(Value::Null) })
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// 评论挂在哪条内容下：取那条的标题
const PARENT_KEYS: [&str; 4] = ["video_id", "note_id", "article_id", "post_id"];

/// 算一张卡：在 from 里、days 天内（给了 win 就按 win 这段时间）记下的，标题或正文含 match 之一的，按 sort 里第一个有的数字排。
/// 返回 (前 limit 条, 一共几条)
pub fn card(db: &Connection, c: &Value, win: Option<(i64, i64)>) -> (Vec<Value>, usize) {
    let from: Vec<(String, String)> = c["from"].as_array().into_iter().flatten()
        .filter_map(|f| Some((f["platform"].as_str()?.to_string(), f["kind"].as_str()?.to_string())))
        .collect();
    if from.is_empty() {
        return (vec![], 0);
    }
    let mut args: Vec<rusqlite::types::Value> = vec![];
    let ors: Vec<String> = from.iter().map(|(p, k)| {
        args.push(p.clone().into());
        args.push(k.clone().into());
        format!("(platform = ?{} AND kind = ?{})", args.len() - 1, args.len())
    }).collect();
    let days = c["days"].as_i64().unwrap_or(0);
    let (t0, t1) = win.unwrap_or((if days > 0 { store::now() - days * 86400 } else { 0 }, i64::MAX));
    args.push(t0.into());
    args.push(t1.into());
    let sql = format!("SELECT platform, kind, id, data, first_seen FROM entities WHERE ({}) AND first_seen >= ?{} AND first_seen < ?{} ORDER BY last_seen DESC LIMIT {SCAN}", ors.join(" OR "), args.len() - 1, args.len());
    let rows = store::rows(db, &sql, params_from_iter(args)).unwrap_or_default();
    let words: Vec<String> = c["match"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect();
    let sort: Vec<&str> = c["sort"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut hits: Vec<(f64, i64, Value)> = vec![];
    for r in rows {
        let d: Value = r.get("data").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let text = ["title", "content", "desc"].iter().filter_map(|k| d[*k].as_str()).collect::<Vec<_>>().join("\n");
        if !words.is_empty() {
            let low = text.to_lowercase();
            if !words.iter().any(|w| low.contains(w.as_str())) {
                continue;
            }
        }
        let metric = sort.iter().find_map(|f| num(&d[*f]).map(|v| (f.to_string(), v)));
        let seen = r.get("first_seen").and_then(Value::as_i64).unwrap_or(0);
        let author = ["author", "nickname", "account"].iter().find_map(|k| d[*k].as_str().filter(|s| !s.is_empty())).unwrap_or("");
        let parent_key = PARENT_KEYS.iter().find_map(|k| d[*k].as_str().map(|v| json!([k, v])));
        // 封面、头像：首页的行用图说话（视频封面、评论人头像），没有就由界面画平台图标
        let pick = |ks: &[&str]| ks.iter().find_map(|k| d.pointer(k).and_then(Value::as_str).filter(|s| s.starts_with("http"))).unwrap_or("").to_string();
        let item = json!({
            "cover": pick(&["/cover", "/cover_url", "/thumbnail", "/thumb"]),
            "head": pick(&["/head", "/extra/head", "/avatar", "/extra/author_head", "/author_head"]),
            "platform": r["platform"], "kind": r["kind"], "id": r["id"],
            "title": crate::insights::cut(text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim(), 80),
            "author": author,
            "at": seen,
            "metric": metric.as_ref().map(|(f, v)| json!({ "field": f, "value": v })),
            "parent_key": parent_key,
        });
        hits.push((metric.map_or(-1.0, |m| m.1), seen, item));
    }
    // 有排序字段的按数字，没有的按新到旧
    hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(b.1.cmp(&a.1)));
    let limit = c["limit"].as_u64().unwrap_or(5) as usize;
    let total = hits.len();
    let items = hits.into_iter().take(limit).map(|(_, _, mut it)| {
        if let Some(pk) = it["parent_key"].as_array().cloned() {
            let parent: Option<String> = db.query_row("SELECT json_extract(data, '$.title') FROM entities WHERE platform = ?1 AND id = ?2 AND kind <> 'comment'",
                rusqlite::params![it["platform"].as_str(), pk[1].as_str()], |r| r.get(0)).ok().flatten();
            it["parent"] = json!(parent.map(|t| crate::insights::cut(&t, 40)));
        }
        it.as_object_mut().map(|o| o.remove("parent_key"));
        it
    }).collect();
    (items, total)
}

/// 「先接这几处」：每处的模块开没开、记下了多少
fn sources(app: &Shared, p: &Value) -> Vec<Value> {
    let Ok(all) = crate::platforms::list(app) else { return vec![] };
    let by: HashMap<String, &Value> = all.iter().filter_map(|x| Some((x["id"].as_str()?.to_string(), x))).collect();
    let db = app.db();
    p["sources"].as_array().into_iter().flatten().filter_map(|s| {
        let plat = by.get(s["platform"].as_str()?)?;
        let part = plat["parts"].as_array()?.iter().find(|m| m["id"] == s["part"])?;
        let packs: Vec<String> = part["packs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let n: i64 = packs.iter().map(|k| store::count(&db, "SELECT COUNT(*) FROM entities WHERE platform = ?1", [k]).unwrap_or(0)).sum();
        // 平台下有好几个模块（微信：公众号 / 视频号 / 聊天）时显示模块名
        let name = if plat["parts"].as_array().is_some_and(|l| l.len() > 1) { &part["name"] } else { &plat["name"] };
        Some(json!({ "platform": s["platform"], "part": s["part"], "name": name, "why": s["why"],
                     "on": part["enabled"] == true, "count": n }))
    }).collect()
}

/// 拆解进度格：一条对标走到哪一步——拆过镜头 shots / 下载好了 dl / 下载中 busy / 下载失败 bad / 只刷到 seen；rid 给界面重试或开始下载
fn stage(db: &Connection, it: &Value) -> Value {
    let g = |k: &str| it[k].as_str().unwrap_or("").to_string();
    let (p, k, id) = (g("platform"), g("kind"), g("id"));
    if store::count(db, "SELECT COUNT(*) FROM parts WHERE recipe='shots' AND by <> 'deleted' AND platform=?1 AND kind=?2 AND ref_id=?3", [&p, &k, &id]).unwrap_or(0) > 0 {
        return json!({ "stage": "shots" });
    }
    let row: Option<(String, String)> = db
        .query_row("SELECT data, COALESCE(card,'') FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", [&p, &k, &id], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok();
    let rid = row.and_then(|(d, c)| {
        let data: Value = serde_json::from_str(&d).ok()?;
        crate::threads::resource_id(db, &crate::registry::bundled_card(&c)?["resource"], &data)
    });
    let st = rid.and_then(|r| crate::downloads::job(db, r)).and_then(|j| j["state"].as_str().map(String::from));
    let stage = match st.as_deref() {
        Some("done") => "dl",
        Some("failed") => "bad",
        Some(_) => "busy",
        None => "seen",
    };
    json!({ "stage": stage, "rid": rid })
}

/// 首页统计：这段时间主卡来源里的视频——几条、起量（赞 ≥ 1 万）几条、
/// 各平台几条、对标账号（按总赞前 8）、话题（# 标签前 8）、时长分布（每档条数与平均赞）；prev = 前一段同样长的条数
pub fn stats(db: &Connection, c: &Value, (t0, t1): (i64, i64)) -> Value {
    let from: Vec<(String, String)> = c["from"].as_array().into_iter().flatten()
        .filter_map(|f| Some((f["platform"].as_str()?.to_string(), f["kind"].as_str()?.to_string()))).collect();
    let end = t1.min(store::now() + 1);
    let (mut n, mut rising, mut prev) = (0i64, 0i64, 0i64);
    let mut plats: HashMap<String, i64> = HashMap::new();
    let mut authors: HashMap<String, (i64, f64)> = HashMap::new();
    let mut tags: HashMap<String, i64> = HashMap::new();
    let mut durs = [(0i64, 0f64); 4];
    for (p, k) in &from {
        prev += store::count(db, "SELECT COUNT(*) FROM entities WHERE platform=?1 AND kind=?2 AND first_seen >= ?3 AND first_seen < ?4",
            rusqlite::params![p, k, t0 - (end - t0), t0]).unwrap_or(0);
        let rows = store::rows(db, &format!("SELECT data FROM entities WHERE platform=?1 AND kind=?2 AND first_seen >= ?3 AND first_seen < ?4 LIMIT {SCAN}"),
            rusqlite::params![p, k, t0, t1]).unwrap_or_default();
        for r in rows {
            let d: Value = r.get("data").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
            let like = num(&d["like_count"]).unwrap_or(0.0);
            n += 1;
            rising += (like >= 10_000.0) as i64;
            *plats.entry(p.clone()).or_default() += 1;
            if let Some(a) = ["author", "nickname"].iter().find_map(|k| d[*k].as_str().filter(|s| !s.is_empty())) {
                let e = authors.entry(a.to_string()).or_default();
                e.0 += 1;
                e.1 += like;
            }
            let text = format!("{} {}", d["title"].as_str().unwrap_or(""), d["desc"].as_str().unwrap_or(""));
            for t in text.split('#').skip(1).filter_map(|t| t.split_whitespace().next()).map(|t| t.trim_matches(|c: char| c.is_ascii_punctuation())) {
                if (1..=12).contains(&t.chars().count()) {
                    *tags.entry(t.to_string()).or_default() += 1;
                }
            }
            if let Some(sec) = num(&d["duration_s"]) {
                let i = if sec < 15.0 { 0 } else if sec < 60.0 { 1 } else if sec < 180.0 { 2 } else { 3 };
                durs[i].0 += 1;
                durs[i].1 += like;
            }
        }
    }
    let mut au: Vec<_> = authors.into_iter().collect();
    au.sort_by(|a, b| b.1 .1.partial_cmp(&a.1 .1).unwrap_or(std::cmp::Ordering::Equal));
    let mut tg: Vec<_> = tags.into_iter().filter(|(_, c)| *c > 1).collect();
    tg.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    json!({
        "videos": n, "rising": rising, "prev": prev, "accounts": au.len(),
        "platforms": plats,
        "authors": au.iter().take(8).map(|(a, (c, l))| json!({ "name": a, "videos": c, "likes": l })).collect::<Vec<_>>(),
        "tags": tg.iter().take(8).map(|(t, c)| json!([t, c])).collect::<Vec<_>>(),
        "durations": durs.iter().map(|(c, l)| json!({ "videos": c, "avg_likes": if *c > 0 { l / *c as f64 } else { 0.0 } })).collect::<Vec<_>>(),
    })
}

/// 首页那段时间：today 今天 / yesterday 昨天 / 7d 近 7 天（含今天）
pub fn window(range: &str) -> (i64, i64) {
    let d = store::today_start();
    match range {
        "yesterday" => (d - 86400, d),
        "7d" => (d - 6 * 86400, i64::MAX),
        _ => (d, i64::MAX),
    }
}

/// 首页行业卡片：个人视角下为 null。range 定这段时间（演示里按包自己的天数，示例数据的时间是固定的）
pub fn home(app: &Shared, range: &str) -> Value {
    let a = active(&app.db());
    let Some(p) = a else { return Value::Null };
    let demo = crate::demo::on();
    let src = if demo { vec![] } else { sources(app, &p) };
    let db = app.db();
    let win = (!demo).then(|| window(range));
    // 主卡：标了 place = main 的，没标就第一张（同首页 indHome 的取法；演示包的卡片没标）
    let cs = p["cards"].as_array().cloned().unwrap_or_default();
    let main_at = cs.iter().position(|c| c["place"] == "main").unwrap_or(0);
    let cards: Vec<Value> = cs.iter().enumerate().map(|(i, c)| {
        let (mut items, total) = card(&db, c, win);
        // 主卡（对标）每条带上拆解进度，首页画成进度格
        if i == main_at {
            for it in items.iter_mut() {
                let st = stage(&db, it);
                it["stage"] = st["stage"].clone();
                it["rid"] = st["rid"].clone();
            }
        }
        json!({ "id": c["id"], "title": c["title"], "sub": c["sub"], "empty": c["empty"], "place": c["place"], "items": items, "total": total })
    }).collect();
    let (t0, t1) = win.unwrap_or((0, i64::MAX));
    let base = app.data.join("shots");
    let split = crate::parts::split_count(&db, t0, t1);
    let recent = crate::parts::recent_shots(&db, &base, 5);   // 演示包也带拆好的对标（splits）
    let main = cs.get(main_at).cloned();
    // 演示：示例数据的时间是固定的，顶上那排数按全部示例数据算（不然一进来全是 0）
    let stats = main.map_or(Value::Null, |m| stats(&db, &m, (t0, t1)));
    json!({ "id": p["id"], "name": p["name"], "sources": src, "cards": cards, "range": range, "split": split, "recent": recent, "stats": stats })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(db: &Connection, p: &str, k: &str, id: &str, d: Value, ago_days: i64) {
        let t = store::now() - ago_days * 86400;
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?5)",
                   rusqlite::params![p, k, id, d.to_string(), t]).unwrap();
    }

    #[test]
    fn cards_rank_filter_and_name_the_parent() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        put(&db, "weixin", "video", "v1", json!({ "title": "外卖小哥救老人", "like_count": 9000, "author": "阿木" }), 1);
        put(&db, "douyin", "video", "v2", json!({ "title": "修仙反派师尊", "like_count": "52000" }), 2);
        put(&db, "weixin", "video", "old", json!({ "title": "很早的", "like_count": 99999 }), 10);
        put(&db, "xiaohongshu", "note", "n1", json!({ "title": "不在来源里", "like_count": 1 }), 0);
        put(&db, "weixin", "comment", "c1", json!({ "content": "保温杯链接在哪？", "like_count": 320, "video_id": "v1" }), 0);
        put(&db, "weixin", "comment", "c2", json!({ "content": "哈哈哈", "like_count": 999 }), 0);
        let p = &packs(&db)[0];
        let (rising, n) = card(&db, &p["cards"][0], None);
        assert_eq!(n, rising.len());
        assert_eq!(rising.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), ["v2", "v1"], "3 天内、按点赞（字符串数字也认）");
        assert_eq!((rising[1]["author"].as_str(), rising[1]["metric"]["field"].as_str()), (Some("阿木"), Some("like_count")));
        let (asks, _) = card(&db, &p["cards"][1], None);
        assert_eq!(asks.len(), 1, "只要问链接 / 全集的");
        assert_eq!(asks[0]["parent"], "外卖小哥救老人");
        assert_eq!(card(&db, &p["cards"][0], Some(window("today"))).1, 0, "今天没有新视频");
        // 拆解进度：没资源可下的只算刷到；拆过镜头的算拆过；近 14 天按天计数
        assert_eq!(stage(&db, &rising[0])["stage"], "seen");
        db.execute("INSERT INTO parts (platform, kind, ref_id, recipe, type, seq, at, quote, fields, text, by, created, updated) VALUES ('weixin','video','v1','shots','shot',0,'{}','','{}','','ai',0,0)", []).unwrap();
        assert_eq!(stage(&db, &rising[1])["stage"], "shots");
        assert_eq!(card(&db, &p["cards"][0], Some(window("yesterday"))).1, 1, "昨天是 v1（正好一天前）");
        let st = stats(&db, &p["cards"][0], (0, i64::MAX));
        assert_eq!((st["videos"].as_i64(), st["rising"].as_i64(), st["accounts"].as_i64()), (Some(3), Some(2), Some(1)), "3 条视频、赞过万的 2 条、有作者的 1 个");
        assert_eq!(st["authors"][0]["name"], "阿木");
        set(&db, "drama").unwrap();
        assert_eq!(view(&db)["nav"]["navOv"]["zh"], "工作台");
        assert!(set(&db, "nope").is_err());
        set(&db, "").unwrap();
        assert!(view(&db)["nav"].is_null(), "回到个人");
        // 更新平台列表后：远端同 id 的替换内置，远端新增的列上，不合法的跳过
        let idx = json!({ "industries": [
            { "id": "drama", "name": { "zh": "短剧（新）" }, "cards": [] },
            { "id": "ecommerce", "name": { "zh": "电商" }, "cards": [] },
            { "id": "../x", "cards": [] },
        ] });
        store::set_setting(&db, "market_index", &idx.to_string()).unwrap();
        let names: Vec<String> = packs(&db).iter().map(|p| p["name"]["zh"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["短剧（新）", "电商"]);
    }
}
