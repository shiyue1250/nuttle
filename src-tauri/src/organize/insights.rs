//! 洞察：人划一批内容 + 选一种做法 → 用户自己的 Agent 经 MCP 读数据、交结果 → 存回来。
//! 桥不在这里分析（「只做桥」）：只负责划范围、给做法说明、收结果并逐条核对引用。
//! 内容 / 评论的父子关系、内嵌回复全按内置卡的 `relations` 读，与详情页（threads.rs）同一套。
//! 第二期：也可以用用户自己填的模型在应用内跑（`run_builtin`），结果走同一个 `submit` 核对。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection};
use serde_json::{json, Value};

use crate::store;

pub struct Scenario {
    pub id: &'static str,
    pub title: [&'static str; 2],
    pub desc: [&'static str; 2],
    md: [&'static str; 2],
}

pub const SCENARIOS: &[Scenario] = &[
    Scenario {
        id: "demand",
        title: ["需求发现", "Demand discovery"],
        desc: ["人们想要什么、在问什么、愿意为什么付钱", "What people want, ask about, and would pay for"],
        md: [include_str!("../../insights/demand.md"), include_str!("../../insights/demand.en.md")],
    },
    Scenario {
        id: "pain",
        title: ["痛点归类", "Pain points"],
        desc: ["抱怨、不满、踩过的坑，按主题归类", "Complaints and traps, grouped by theme"],
        md: [include_str!("../../insights/pain.md"), include_str!("../../insights/pain.en.md")],
    },
    Scenario {
        id: "summary",
        title: ["评论总结", "Comment summary"],
        desc: ["主要观点、高赞观点、争议点", "Main views, most-liked views, points of contention"],
        md: [include_str!("../../insights/summary.md"), include_str!("../../insights/summary.en.md")],
    },
    // 常见问题：群里反复被问的问题，合并各次的回答与不同意见
    Scenario {
        id: "faq",
        title: ["常见问题", "FAQ"],
        desc: ["反复被问的问题，合并各次的回答与不同意见", "Questions asked again and again, with the answers and disagreements merged"],
        md: [include_str!("../../insights/faq.md"), include_str!("../../insights/faq.en.md")],
    },
    // 定期整理（每天 / 每周 / 每月）：通常由定时器按关注范围建，也可以手动选
    Scenario {
        id: "digest",
        title: ["定期整理", "Periodic digest"],
        desc: ["这一期有什么值得看、为什么；一周、一个月的还归纳反复出现的话题", "What is worth a look this period, and why; weekly and monthly ones also sum up recurring topics"],
        md: [include_str!("../../insights/digest.md"), include_str!("../../insights/digest.en.md")],
    },
];
const COMMON: [&str; 2] = [include_str!("../../insights/_common.md"), include_str!("../../insights/_common.en.md")];

/// 每页最多交给 Agent 的条数：一页 200 条评论约几万字，再多就挤占 Agent 的上下文
pub const PAGE_MAX: usize = 200;
const ITEMS_MAX: usize = 500;

fn scenario(id: &str) -> Option<&'static Scenario> {
    SCENARIOS.iter().find(|s| s.id == id)
}

pub fn scenarios_json() -> Value {
    json!(SCENARIOS.iter().map(|s| json!({ "id": s.id, "title": s.title[0], "title_en": s.title[1], "desc": s.desc[0], "desc_en": s.desc[1] })).collect::<Vec<_>>())
}

/// 给 Agent 的任务书：做法 + 通用的读数据 / 交结果说明
pub fn instructions(id: &str, en: bool) -> Option<String> {
    let s = scenario(id)?;
    let i = en as usize;
    Some(format!("{}\n{}", s.md[i], COMMON[i]))
}

/// 复制给 Agent 的一句话
pub fn prompt(id: i64, en: bool) -> String {
    if en {
        format!("Use nuttle to process insight job #{id}: call get_insight_job to read the instructions, read all the data page by page with get_insight_data, analyze it as instructed, then submit with submit_insight_result.")
    } else {
        format!("用 nuttle 处理分析任务 #{id}：先 get_insight_job 读任务说明，再用 get_insight_data 分页读完数据，按说明分析后用 submit_insight_result 交回。")
    }
}

#[derive(Default, Debug, Clone)]
pub struct Scope {
    platforms: Vec<String>,
    days: i64,
    /// 自定义起止（秒，含 since、不含 until；0 = 不限）
    since: i64,
    until: i64,
    fav: bool,
    items: Vec<(String, String, String)>,
    /// 关键词：内容任一字段包含任一关键词即算（作者名、标题、正文都能匹配）
    keywords: Vec<String>,
    /// 只算这段时间新进库的（定期整理与知识编译）：老帖子重看一次不算新，只有新进来的评论跟着它进来
    fresh: bool,
    /// 带上首页「关注」的会话、作者、关键词（定期整理）：不受平台与关键词筛选限制，条目标 followed
    follows: bool,
}

pub fn parse_scope(v: &Value) -> Result<Scope, String> {
    let strs = |k: &str| -> Result<Vec<String>, String> {
        match &v[k] {
            Value::Null => Ok(vec![]),
            Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or(format!("{k} 只能是字符串数组"))).collect(),
            _ => Err(format!("{k} 只能是字符串数组")),
        }
    };
    let days = v["days"].as_i64().unwrap_or(0);
    if ![0, 7, 30, 90].contains(&days) {
        return Err("days 只能是 0 / 7 / 30 / 90".into());
    }
    let (since, until) = (v["since"].as_i64().unwrap_or(0), v["until"].as_i64().unwrap_or(0));
    if since < 0 || until < 0 || (since > 0 && until > 0 && until <= since) {
        return Err("since / until 是秒级时间戳，结束要晚于开始".into());
    }
    let items: Vec<(String, String, String)> = match &v["items"] {
        Value::Null => vec![],
        Value::Array(a) => a
            .iter()
            .map(|x| match (x["platform"].as_str(), x["kind"].as_str(), x["id"].as_str()) {
                (Some(p), Some(k), Some(i)) => Ok((p.to_string(), k.to_string(), i.to_string())),
                _ => Err("items 的每一项要有 platform / kind / id 三个字符串".to_string()),
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("items 只能是数组".into()),
    };
    if items.len() > ITEMS_MAX {
        return Err(format!("一次最多挑 {ITEMS_MAX} 条内容"));
    }
    let keywords: Vec<String> = strs("keywords")?.into_iter().map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
    let flag = |k: &str| v[k].as_bool().unwrap_or(false);
    Ok(Scope { platforms: strs("platforms")?, days, since, until, fav: flag("fav"), items, keywords, fresh: flag("fresh"), follows: flag("follows") })
}

pub(crate) fn s(v: &Value, keys: &[&str]) -> String {
    keys.iter().filter_map(|k| match &v[*k] {
        Value::String(x) if !x.trim().is_empty() => Some(x.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }).next().unwrap_or_default()
}

pub(crate) fn cut(t: &str, n: usize) -> String {
    // 不逐字收集（洞察一次要截上万段，开发版逐字收集要一两百毫秒）；字节数不超过 n 的一定不超过 n 个字
    if t.len() <= n {
        return t.to_string();
    }
    match t.char_indices().nth(n) {
        Some((i, _)) => t[..i].to_string(),
        None => t.to_string(),
    }
}

fn likes(v: &Value) -> Value {
    ["like_count", "score", "like_num"].iter().map(|k| v[*k].clone()).find(|x| !x.is_null()).unwrap_or(Value::Null)
}

/// 商品表在 AI 加工里的「平台」：商品表不分平台，引用写成 products/product/<商品 id>
pub const PRODUCTS: &str = "products";

/// 引用对应的原文 JSON：实体；商品表、没有对应内容的资源。核对引用的原话、打开详情都走这里
pub(crate) fn ref_data(db: &Connection, p: &str, k: &str, i: &str) -> Option<String> {
    match k {
        "product" if p == PRODUCTS => db
            .query_row("SELECT json_object('title', title, 'shop', shop, 'price', price, 'month_sales', month_sales, 'extra', extra) FROM products WHERE id=?1", [i], |r| r.get(0))
            .ok(),
        "resource" => db.query_row("SELECT json_object('title', title, 'kind', kind) FROM resources WHERE id=?1", [i], |r| r.get(0)).ok(),
        _ => db.query_row("SELECT data FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![p, k, i], |r| r.get(0)).ok(),
    }
}

/// 范围 → 交给 Agent 的条目：一条内容，紧跟它的评论（一级按赞，回复按时间，与详情页同一棵树）。
/// 内容 = 内置卡里没有 relations.parent 的实体，加上不是内置卡写的实体（自己登记的映射、远端新卡）；
/// 评论 = 声明了 parent 的子卡实体 + 评论里内嵌的回复。之后再接商品表和没有对应内容的视频资源。
/// ponytail: 每次现算全量再切页，几千条毫秒级；到几十万条再改成按内容分页取
pub fn resolve(db: &Connection, scope: &Scope) -> rusqlite::Result<Vec<Value>> {
    let cards = crate::registry::all_bundled_cards();
    let id_of = |c: &Value| c["id"].as_str().map(str::to_string);
    let tops: Vec<String> = cards.iter().filter(|c| !c["relations"]["parent"].is_object()).filter_map(id_of).collect();
    let bundled: Vec<String> = cards.iter().filter_map(id_of).collect();
    if tops.is_empty() {
        return Ok(vec![]);
    }
    let follow = if scope.follows { crate::follows::match_sql(db) } else { None };
    let mut sql = format!(
        "SELECT platform, kind, id, {}, card, first_seen, {} FROM entities e WHERE (card IN ({}) OR COALESCE(card, '') NOT IN ({}))",
        slim(&["title", "account", "content", "desc", "like_count", "score", "like_num", "author", "nickname", "create_time", "url"]),
        follow.as_ref().map_or("0".to_string(), |(w, _)| format!("CASE WHEN {w} THEN 1 ELSE 0 END")),
        vec!["?"; tops.len()].join(","),
        vec!["?"; bundled.len()].join(",")
    );
    let mut args: Vec<Sql> = follow.as_ref().map(|(_, a)| a.clone()).unwrap_or_default();
    args.extend(tops.iter().cloned().map(Sql::Text));
    args.extend(bundled.into_iter().map(Sql::Text));
    let wanted: HashSet<(String, String, String)> = scope.items.iter().cloned().collect();
    // 时间范围：聊天这类子实体有先后的（卡里 relations.order），按每条消息的发送时间筛，会话本身不按「最后看到」筛——
    // 关注的群每次存新消息都会刷新会话的最后看到，按它筛，上个月的消息会因为这个月又存过而被月报漏掉
    let (lo, hi) = (scope.since.max(if scope.days > 0 { store::now() - scope.days * 86400 } else { 0 }), if scope.until > 0 { scope.until } else { i64::MAX });
    let windowed = lo > 0 || hi < i64::MAX;
    let fresh = scope.fresh && windowed;
    let chat_cards: Vec<String> = tops.iter().filter(|t| crate::registry::child_cards(t).iter().any(|c| c["relations"]["order"].is_string())).cloned().collect();
    if windowed {
        // 只算新进来的：这段时间里进库或又被看到的都是候选（新评论跟着老帖子进来），下面再按进库时间筛
        sql += if fresh { " AND (first_seen < ? AND last_seen >= ?" } else { " AND (last_seen >= ? AND last_seen < ?" };
        args.extend(if fresh { [Sql::Integer(hi), Sql::Integer(lo)] } else { [Sql::Integer(lo), Sql::Integer(hi)] });
        if !chat_cards.is_empty() {
            sql += &format!(" OR card IN ({})", vec!["?"; chat_cards.len()].join(","));
            args.extend(chat_cards.iter().cloned().map(Sql::Text));
        }
        sql += ")";
    }
    if scope.fav {
        sql += " AND EXISTS (SELECT 1 FROM entity_tags t WHERE t.platform=e.platform AND t.kind=e.kind AND t.id=e.id AND t.tag='收藏')";
    }
    // 筛选条件总是生效；勾选的内容只在筛选结果里再收窄 —— 选了「只看收藏」就不可能混进收藏外的内容
    let (mut cond, mut cargs) = (String::new(), vec![]);
    if !scope.platforms.is_empty() {
        cond += &format!(" AND platform IN ({})", vec!["?"; scope.platforms.len()].join(","));
        cargs.extend(scope.platforms.iter().cloned().map(Sql::Text));
    }
    // 邮件只读往来信：通知 / 订阅 / 广告不进 AI 加工，关注的发件人（下面的 OR）和手动挑的除外
    if scope.items.is_empty() {
        cond += " AND NOT (platform = 'mail' AND COALESCE(json_extract(data, '$.category'), 'personal') <> 'personal')";
    }
    // 关键词同理：会话按消息里有没有这个词，不按会话名
    if !scope.keywords.is_empty() {
        let (has, a) = crate::find::like_any("+e.rowid", &scope.keywords, args.len() + cargs.len(), None, "");
        cond += &format!(" AND ({has}");
        cargs.extend(a);
        if !chat_cards.is_empty() {
            cond += &format!(" OR card IN ({})", vec!["?"; chat_cards.len()].join(","));
            cargs.extend(chat_cards.iter().cloned().map(Sql::Text));
        }
        cond += ")";
    }
    match &follow {
        Some((w, a)) if !cond.is_empty() => {
            sql += &format!(" AND ((1=1{cond}) OR {w})");
            args.extend(cargs);
            args.extend(a.iter().cloned());
        }
        _ => {
            sql += &cond;
            args.extend(cargs);
        }
    }
    // 勾选了内容就只读这几条（原来读出全部内容再挑，勾一条要等近一秒）；下面的 retain 照旧
    if !scope.items.is_empty() {
        sql += &format!(" AND (platform, kind, id) IN (VALUES {})", vec!["(?,?,?)"; scope.items.len()].join(","));
        args.extend(scope.items.iter().flat_map(|(p, k, i)| [Sql::Text(p.clone()), Sql::Text(k.clone()), Sql::Text(i.clone())]));
    }
    let kws: Vec<String> = scope.keywords.iter().map(|k| k.to_lowercase()).collect();
    sql += " ORDER BY last_seen DESC";
    // (平台, 类型, id, 数据, 卡, 进库时间, 是不是关注的)
    let mut contents: Vec<(String, String, String, Value, String, i64, bool)> = db
        .prepare(&sql)?
        .query_map(params_from_iter(args), |r| {
            let d: String = r.get(3)?;
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, serde_json::from_str(&d).unwrap_or(Value::Null), r.get::<_, Option<String>>(4)?.unwrap_or_default(), r.get(5)?, r.get::<_, i64>(6)? == 1))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if !scope.items.is_empty() {
        contents.retain(|(p, k, i, ..)| wanted.contains(&(p.clone(), k.clone(), i.clone())));
    }

    // 每种（平台, 内容卡）取一次它的全部子实体，按父 id 分组；同一类子实体来自几张卡时只按类型查一次（同 threads.rs）。
    // 同一平台几张内容卡挂的是同一批子实体（小红书笔记有 4 张卡）：按（平台, 子卡）只读一遍，几张卡共用
    type Kids = std::rc::Rc<HashMap<String, Vec<Value>>>;
    let mut children: HashMap<(String, String), Vec<(Value, Kids)>> = HashMap::new();
    let mut read: HashMap<(String, String), Kids> = HashMap::new();
    let pairs: HashSet<(String, String)> = contents.iter().map(|(p, _, _, _, c, ..)| (p.clone(), c.clone())).collect();
    for (platform, card) in pairs {
        let mut groups = vec![];
        let mut kinds = HashSet::new();
        for cc in crate::registry::child_cards(&card) {
            let ckind = cc["entity"].as_str().unwrap_or("").to_string();
            let field = cc["relations"]["parent"]["field"].as_str().unwrap_or("").to_string();
            if field.is_empty() || !kinds.insert(ckind.clone()) {
                continue;
            }
            if let Some(m) = read.get(&(platform.clone(), cc["id"].as_str().unwrap_or("").to_string())) {
                groups.push((cc["relations"].clone(), m.clone()));
                continue;
            }
            let mut by_parent: HashMap<String, Vec<Value>> = HashMap::new();
            // threads::build_tree 与下面 push 用到的全部字段（那两处多用一个字段要加到这里）；回复整段带上
            let rel = &cc["relations"];
            let keys = [field.as_str(), rel["reply_to"].as_str().unwrap_or("reply_to"), rel["replies"].as_str().unwrap_or("replies"), rel["order"].as_str().unwrap_or("id"),
                        "id", "create_time", "like_count", "score", "like_num", "content", "nickname", "author", "url"];
            let mut st = db.prepare(&format!("SELECT id, {}, first_seen FROM entities WHERE platform=?1 AND kind=?2", slim(&keys)))?;
            for row in st.query_map(params![platform, ckind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))? {
                let (eid, d, first) = row?;
                let Ok(mut v) = serde_json::from_str::<Value>(&d) else { continue };
                let pid = match &v[&field] {
                    Value::String(x) => x.clone(),
                    Value::Null => continue,
                    other => other.to_string(),
                };
                v["__kind"] = json!(ckind);
                v["__id"] = json!(eid);
                v["__first_seen"] = json!(first);
                by_parent.entry(pid).or_default().push(v);
            }
            let m: Kids = std::rc::Rc::new(by_parent);
            read.insert((platform.clone(), cc["id"].as_str().unwrap_or("").to_string()), m.clone());
            groups.push((cc["relations"].clone(), m));
        }
        children.insert((platform, card), groups);
    }

    let mut out = vec![];
    // 同一条只算一次：公众号文章本身、收藏、聊天里转发、转进多个群，按规整键认，先出现的留下
    let mut same: HashSet<String> = HashSet::new();
    for (platform, kind, id, data, card, first_seen, followed) in &contents {
        let title = s(data, &["title", "account"]);
        let body = s(data, &["content", "desc"]);
        let text = [title.as_str(), body.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join("\n");
        let mut kids = vec![];
        let parent = cut(if title.is_empty() { &body } else { &title }, 80);
        for (rel, by_parent) in children.get(&(platform.clone(), card.clone())).into_iter().flatten() {
            let Some(items) = by_parent.get(id) else { continue };
            let (tree, orphans) = crate::threads::build_tree(items.clone(), rel);
            let ordered = rel["order"].is_string();
            let mut push = |c: &Value, owner: &Value| {
                let text = s(c, &["content"]);
                if text.is_empty() {
                    return;
                }
                // 聊天消息按发送时间落在范围里才算；评论跟着它的帖子走，不按时间筛
                if ordered && windowed && c["create_time"].as_i64().is_some_and(|t| t < lo || t >= hi) {
                    return;
                }
                // 关注的会话整段都要，不按关键词挑
                if ordered && !*followed && !kws.is_empty() && !kws.iter().any(|k| text.to_lowercase().contains(k)) {
                    return;
                }
                // 内嵌回复没有自己的实体：引用指向它所在的那条一级评论，打开详情时能定位到
                let own = c["__kind"].is_string();
                let r = if own { c } else { owner };
                // 只算新进来的：评论按它自己进库的时间，内嵌回复跟它那条一级评论
                if fresh && !ordered && r["__first_seen"].as_i64().is_some_and(|t| t < lo || t >= hi) {
                    return;
                }
                // 只对聊天消息：评论带的 url 是所在帖子的地址，不是它自己
                if own && c["__kind"] == "message" && c["url"].as_str().and_then(crate::links::url_key).is_some_and(|k| !same.insert(k)) {
                    return;
                }
                let mut u = json!({
                    "ref": { "platform": platform, "kind": r["__kind"], "id": r["__id"] }, "type": "comment",
                    "parent": parent, "text": cut(&text, 1000), "likes": likes(c),
                    "author": s(c, &["nickname", "author"]), "time": c["create_time"],
                });
                if !own {
                    u["embedded"] = json!(true);
                }
                if *followed {
                    u["followed"] = json!(true);
                }
                kids.push(u);
            };
            for t in tree.iter().chain(orphans.iter()) {
                push(t, t);
                for r in t["replies"].as_array().into_iter().flatten() {
                    push(r, t);
                }
            }
        }
        // 有时间范围或关键词时，范围里一句话都没有的会话不交
        if (windowed || !kws.is_empty()) && kids.is_empty() && chat_cards.contains(card) {
            continue;
        }
        // 只算新进来的：老内容又被看到、也没带来新评论，不交；带来了新评论的，内容本身留着作上下文
        if fresh && kids.is_empty() && !chat_cards.contains(card) && (*first_seen < lo || *first_seen >= hi) {
            continue;
        }
        // 别处已经算过的同一条，没带来新评论就不再交；带了评论的留着作上下文（评论跟在它后面）
        if crate::links::key_of(platform, kind, id, data).is_some_and(|k| !same.insert(k)) && kids.is_empty() {
            continue;
        }
        if !text.is_empty() {
            let mut u = json!({
                "ref": { "platform": platform, "kind": kind, "id": id }, "type": "content",
                "title": cut(&title, 120), "text": cut(&text, 2000), "likes": likes(data),
                "author": s(data, &["author", "nickname", "account"]), "time": data["create_time"],
            });
            if *followed {
                u["followed"] = json!(true);
            }
            out.push(u);
        }
        out.append(&mut kids);
    }
    // 商品表与资源没有收藏、没有关注，只看平台、时间、关键词。勾选里没有商品和资源时这两段一条也进不来，不扫
    let picks_extra = scope.items.is_empty() || scope.items.iter().any(|(_, k, _)| k == "product" || k == "resource");
    if !scope.fav && picks_extra {
        let take = |p: &str, text: &str, last: i64, first: i64| {
            (scope.platforms.is_empty() || scope.platforms.iter().any(|x| x == p))
                && (!windowed || if fresh { first >= lo && first < hi } else { last >= lo && last < hi })
                && (kws.is_empty() || kws.iter().any(|k| text.to_lowercase().contains(k)))
        };
        let mut st = db.prepare("SELECT id, title, shop, price, month_sales, extra, COALESCE(last_seen, 0), COALESCE(first_seen, 0) FROM products ORDER BY last_seen DESC")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<f64>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?))
        })?;
        for (id, title, shop, price, sales, extra, last, first) in rows.flatten() {
            let ex: Value = extra.and_then(|e| serde_json::from_str(&e).ok()).unwrap_or(Value::Null);
            let mut text = title.clone();
            for (k, v) in [("店铺", shop.clone()), ("价格", price.map(|p| format!("¥{p}")).unwrap_or_default()), ("月销", sales.map(|s| s.to_string()).unwrap_or_default()), ("佣金", s(&ex, &["commission_desc"]))] {
                if !v.is_empty() {
                    text += &format!("\n{k}：{v}");
                }
            }
            if title.is_empty() || !take(PRODUCTS, &text, last, first) || (!scope.items.is_empty() && !wanted.contains(&(PRODUCTS.into(), "product".into(), id.clone()))) {
                continue;
            }
            out.push(json!({ "ref": { "platform": PRODUCTS, "kind": "product", "id": id }, "type": "content", "title": cut(&title, 120), "text": cut(&text, 2000), "likes": sales, "author": shop, "time": Value::Null }));
        }
        out.extend(orphan_resources(db)?.into_iter().filter(|(p, rid, title, last, first)| take(p, title, *last, *first) && (scope.items.is_empty() || wanted.contains(&(p.clone(), "resource".into(), rid.to_string())))).map(|(p, rid, title, ..)| {
            json!({ "ref": { "platform": p, "kind": "resource", "id": rid.to_string() }, "type": "content", "title": cut(&title, 120), "text": cut(&title, 2000), "likes": Value::Null, "author": "", "time": Value::Null })
        }));
    }
    Ok(out)
}

/// 只取这几个顶层字段拼成一份小 JSON 代替整份 data：整份在 Rust 里解析开发版要近一秒，SQLite 里取字段快得多。
/// 不是合法 JSON 的给 null（同原来解析失败）；字段名不是纯字母数字下划线的（远端卡）照旧取整份
fn slim(keys: &[&str]) -> String {
    if !keys.iter().all(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
        return "data".into();
    }
    let mut ks = keys.to_vec();
    ks.sort_unstable();
    ks.dedup();
    format!("IIF(json_valid(data), json_object({}), 'null')", ks.iter().map(|k| format!("'{k}', data -> '$.{k}'")).collect::<Vec<_>>().join(", "))
}

/// 没有对应内容的资源：卡声明了「这个插件的资源对应哪条实体」，却找不到那条实体的（如只装了视频号下载插件、
/// 没装完整数据插件时的视频号视频）。它们的标题是别处没有的文字。(平台, 资源 id, 标题, 最后看到, 首次看到)
/// ponytail: 其余资源（图集、文章配图）是已有内容的附件，标题与内容重复，不另交；要交图片本身得换能看图的模型
type Orphan = (String, i64, String, i64, i64);

fn orphan_resources(db: &Connection) -> rusqlite::Result<Vec<Orphan>> {
    let mut out = vec![];
    let (mut seen, mut done) = (HashSet::new(), HashSet::new());
    let cards = crate::registry::all_bundled_cards();
    for card in cards.iter().filter(|c| c["resource"]["plugin"].is_string()) {
        let (platform, kind, plugin) = (card["platform"].as_str().unwrap_or(""), card["entity"].as_str().unwrap_or(""), card["resource"]["plugin"].as_str().unwrap_or(""));
        let by = crate::threads::resource_match(&card["resource"]);
        // 同平台几张卡对同一插件、同一字段（小红书 4 张笔记卡）：查过一遍，再查也只会碰到已经收下或已经排除的资源
        if by.is_empty() || !done.insert((platform, kind, plugin, by.clone())) {
            continue;
        }
        // 每条资源用它第一个有值的键（编号，没有编号才是标题），前面加上是第几项，两种键不混
        let mut keys: HashSet<String> = HashSet::new();
        for (n, (_, field)) in by.iter().enumerate() {
            keys.extend(db
                .prepare("SELECT ?4 || CAST(json_extract(data, '$.' || ?3) AS TEXT) FROM entities WHERE platform=?1 AND kind=?2")?
                .query_map(params![platform, kind, field, format!("{n}:")], |r| r.get::<_, Option<String>>(0))?
                .flatten()
                .flatten());
        }
        let key = by.iter().enumerate().map(|(n, (expr, _))| format!("'{n}:' || CAST({expr} AS TEXT)")).chain(["NULL".into()]).collect::<Vec<_>>().join(", ");
        let mut st = db.prepare(&format!("SELECT id, COALESCE(title, ''), COALESCE({key}), COALESCE(last_seen, 0), COALESCE(first_seen, 0) FROM resources WHERE plugin=?1 ORDER BY last_seen DESC"))?;
        let rows = st.query_map([plugin], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?)))?;
        for (rid, title, key, last, first) in rows.flatten() {
            if !title.trim().is_empty() && !key.is_some_and(|k| keys.contains(&k)) && seen.insert(rid) {
                out.push((platform.to_string(), rid, title, last, first));
            }
        }
    }
    Ok(out)
}

impl Scope {
    /// 只留筛选条件（平台、时间、收藏），去掉勾选：列出可勾选的候选内容用
    pub fn filters_only(&self) -> Scope {
        Scope { items: vec![], ..self.clone() }
    }

    pub fn has_items(&self) -> bool {
        !self.items.is_empty()
    }

    /// 预览的底：平台不进 resolve，算完用 keep_platforms 再筛——同一组时间、收藏条件下换平台不用重算。
    /// 带关注时平台筛选管不到关注的那些，只能照原样算
    pub fn without_platforms(&self) -> Scope {
        if self.follows { self.filters_only() } else { Scope { items: vec![], platforms: vec![], ..self.clone() } }
    }

    /// 在 without_platforms 的结果上按平台筛：评论的 ref.platform 与它所属的内容相同，筛完与直接按平台算一致。
    /// 只借用不复制（上万条，复制一遍开发版要一百多毫秒）
    pub fn keep_platforms<'a>(&self, units: &'a [Value]) -> Vec<&'a Value> {
        let all = self.follows || self.platforms.is_empty();
        units.iter().filter(|u| all || u["ref"]["platform"].as_str().is_some_and(|p| self.platforms.iter().any(|x| x == p))).collect()
    }
}

/// (内容数, 评论数)
pub fn counts<T: std::borrow::Borrow<Value>>(units: &[T]) -> (usize, usize) {
    let c = units.iter().filter(|u| u.borrow()["type"] == "content").count();
    (c, units.len() - c)
}

/// 范围里的 (内容数, 评论数)
pub fn count(db: &Connection, scope_v: &Value) -> Result<(usize, usize), String> {
    Ok(counts(&resolve(db, &parse_scope(scope_v)?).map_err(|e| e.to_string())?))
}

/// 建任务。条数由调用方先算好（在只读连接上算或取预览的缓存——原来在这里拿全局写锁现算，开发版近两秒挡住采集写入）
pub fn create(db: &Connection, scenario_id: &str, scope_v: &Value, title: &str, (c, k): (usize, usize)) -> Result<i64, String> {
    let sc = scenario(scenario_id).ok_or("未知的做法")?;
    parse_scope(scope_v)?;
    if c + k == 0 {
        return Err("所选范围里没有可分析的内容".into());
    }
    let title = if title.trim().is_empty() { sc.title[0] } else { title.trim() };
    let now = store::now();
    db.execute(
        "INSERT INTO insight_jobs (scenario, title, scope, status, contents, comments, created, updated) VALUES (?1,?2,?3,'waiting',?4,?5,?6,?6)",
        params![scenario_id, cut(title, 200), scope_v.to_string(), c as i64, k as i64, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(db.last_insert_rowid())
}

// headline、scope 给 Bot 页：一句结论当产出摘要，范围决定归哪个平台 Bot
const JOB_COLS: &str = "id, scenario, title, status, contents, comments, dropped, executor, created, updated, headline, scope, \
                        (SELECT COUNT(*) FROM insight_items i WHERE i.job_id = j.id) AS items";

pub fn list(db: &Connection, status: Option<&str>) -> rusqlite::Result<Vec<store::Obj>> {
    let mut jobs = match status.filter(|s| !s.is_empty()) {
        Some(s) => store::rows(db, &format!("SELECT {JOB_COLS} FROM insight_jobs j WHERE status=?1 ORDER BY id DESC"), [s]),
        None => store::rows(db, &format!("SELECT {JOB_COLS} FROM insight_jobs j ORDER BY id DESC"), []),
    }?;
    jobs.iter_mut().for_each(with_progress);
    Ok(jobs)
}

/// Agent 读到哪了：get_insight_data 每读一页记一次 (已读到第几条, 总条数, 时间)，控制台据此显示「读取中 120/300」。
// ponytail: 只存内存，重启后显示回「等待」；要跨重启再给 insight_jobs 加列
static READ: std::sync::Mutex<Option<HashMap<i64, (usize, usize, i64)>>> = std::sync::Mutex::new(None);

fn note_read(id: i64, through: usize, total: usize) {
    let mut m = READ.lock().unwrap();
    let e = m.get_or_insert_with(HashMap::new).entry(id).or_insert((0, total, 0));
    // 翻回前面的页不倒退
    *e = (e.0.max(through), total, store::now());
}

/// 只给等待中的任务带 progress：{read, total, at}；Agent 还没读过为 null
fn with_progress(job: &mut store::Obj) {
    let id = job.get("id").and_then(Value::as_i64).unwrap_or(0);
    let p = (job.get("status").and_then(Value::as_str) == Some("waiting"))
        .then(|| READ.lock().unwrap().as_ref().and_then(|m| m.get(&id).copied()))
        .flatten()
        .map(|(read, total, at)| json!({ "read": read, "total": total, "at": at }));
    job.insert("progress".into(), p.unwrap_or(Value::Null));
    let run = RUN.lock().unwrap().as_ref().and_then(|m| m.get(&id).cloned());
    job.insert("run".into(), run.unwrap_or(Value::Null));
}

/// `undecided_first`：没判断的排前面（首页只取几条，原来按名次取前 5 条，这 5 条都判过就说「这次的都决策过了」，其实后面还有没判的）
/// skip_rejected：首页只要人没判「这条不对」的（不再有「待决策」）
fn entries(db: &Connection, id: i64, limit: i64, skip_rejected: bool) -> rusqlite::Result<Vec<Value>> {
    let skip = if skip_rejected { " AND COALESCE(v.verdict, '') <> 'reject'" } else { "" };
    let mut st = db.prepare(&format!("SELECT i.rank, i.title, i.detail, i.count, i.platforms, i.evidence, i.level, i.tag, v.verdict, v.note, v.at, i.support, i.src FROM insight_items i LEFT JOIN insight_verdicts v ON v.job_id = i.job_id AND v.title = i.title WHERE i.job_id=?1{skip} ORDER BY i.rank LIMIT ?2"))?;
    let v = st
        .query_map(params![id, limit], |r| {
            let js = |i: usize| -> rusqlite::Result<Value> { Ok(r.get::<_, Option<String>>(i)?.and_then(|x| serde_json::from_str(&x).ok()).unwrap_or(json!([]))) };
            Ok(json!({ "rank": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "detail": r.get::<_, Option<String>>(2)?,
                       "count": r.get::<_, Option<i64>>(3)?, "platforms": js(4)?, "evidence": js(5)?,
                       "level": r.get::<_, Option<String>>(6)?, "tag": r.get::<_, Option<String>>(7)?,
                       // 人的判断：没判断过是 null
                       "verdict": match r.get::<_, Option<String>>(8)? { Some(v) => json!({ "verdict": v, "note": r.get::<_, String>(9)?, "at": r.get::<_, i64>(10)? }), None => Value::Null },
                       // 印证度；老结果没有，为 null
                       "support": r.get::<_, Option<String>>(11)?.and_then(|x| serde_json::from_str::<Value>(&x).ok()).unwrap_or(Value::Null),
                       // 简报条目的来源；分析的结论为 null
                       "src": r.get::<_, Option<String>>(12)?.and_then(|x| serde_json::from_str::<Value>(&x).ok()).unwrap_or(Value::Null) }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

/// 一个任务：列表字段 + 范围、报告、全部条目
pub fn get(db: &Connection, id: i64) -> rusqlite::Result<Option<Value>> {
    let Some(mut job) = store::rows(db, &format!("SELECT {JOB_COLS}, scope, report, headline FROM insight_jobs j WHERE id=?1"), [id])?.into_iter().next() else {
        return Ok(None);
    };
    let scope = job.get("scope").and_then(Value::as_str).and_then(|x| serde_json::from_str(x).ok()).unwrap_or(Value::Null);
    job.insert("scope".into(), scope);
    job.insert("entries".into(), json!(entries(db, id, i64::MAX, false)?));
    with_progress(&mut job);
    Ok(Some(Value::Object(job)))
}

pub fn delete(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.execute("DELETE FROM insight_items WHERE job_id=?1", [id])?;
    db.execute("DELETE FROM insight_verdicts WHERE job_id=?1", [id])?;
    Ok(db.execute("DELETE FROM insight_jobs WHERE id=?1", [id])? > 0)
}

fn job_scope(db: &Connection, id: i64) -> Result<(String, Scope), String> {
    let (scenario, scope): (String, String) = db
        .query_row("SELECT scenario, scope FROM insight_jobs WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| format!("no insight job {id}"))?;
    // 简报由程序拼成：没有要读的数据，也不能交回结果
    if scenario == "brief" {
        return Err(format!("insight job {id} is a brief assembled by Nuttle; there is nothing to process"));
    }
    Ok((scenario, parse_scope(&serde_json::from_str(&scope).unwrap_or(Value::Null))?))
}

/// MCP get_insight_job：任务书 + 当前条数（库在建任务后可能又进了新评论）
/// 人对一条结论的判断：adopt / reject，None = 撤销。只有控制台能写
pub fn set_verdict(db: &Connection, id: i64, title: &str, verdict: Option<&str>, note: &str) -> Result<(), String> {
    let has = db.query_row("SELECT 1 FROM insight_items WHERE job_id=?1 AND title=?2", params![id, title], |_| Ok(())).is_ok();
    if !has {
        return Err("没有该结论".into());
    }
    match verdict {
        None => db.execute("DELETE FROM insight_verdicts WHERE job_id=?1 AND title=?2", params![id, title]),
        Some(v @ ("adopt" | "reject")) => db.execute(
            "INSERT INTO insight_verdicts (job_id, title, verdict, note, at) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(job_id, title) DO UPDATE SET verdict=?3, note=?4, at=?5",
            params![id, title, v, note.trim().chars().take(500).collect::<String>(), store::now()],
        ),
        Some(_) => return Err("verdict 只能是 adopt / reject".into()),
    }
    .map_err(|e| e.to_string())?;
    // 简报条目「这条不对」有后果：方案同时判不对；「其他」从简报来源里摘掉。撤销一并撤回
    let src: Option<Value> = db
        .query_row("SELECT src FROM insight_items WHERE job_id=?1 AND title=?2", params![id, title], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok());
    let Some(src) = src else { return Ok(()) };
    let wrong = verdict == Some("reject");
    match src["type"].as_str() {
        Some("claim") => {
            let c = src["id"].as_i64().unwrap_or(0);
            let was: Option<String> = db.query_row("SELECT verdict FROM kb_claims WHERE id=?1", [c], |r| r.get(0)).ok().flatten();
            if wrong || was.as_deref() == Some("reject") {
                crate::kb::set_verdict(db, c, wrong.then_some("reject"))?;
            }
        }
        Some("other") => {
            let r = &src["ref"];
            crate::kb::other_removed(db, r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""), wrong)?;
        }
        _ => {}
    }
    Ok(())
}

/// 存一份简报：程序拼好的条目直接写成完成的任务。items：[{title, detail, tag, evidence, src}]
pub fn insert_brief(db: &Connection, title: &str, headline: &str, executor: &str, items: &[Value]) -> rusqlite::Result<i64> {
    insert_brief_with(db, title, headline, executor, items, |_, _| Ok(()))
}

/// Advance the matching schedule only if all rows of this edition were written.
pub(crate) fn insert_brief_with(
    db: &Connection, title: &str, headline: &str, executor: &str, items: &[Value],
    finish: impl FnOnce(&Connection, i64) -> rusqlite::Result<()>,
) -> rusqlite::Result<i64> {
    let t = store::now();
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO insight_jobs (scenario, title, scope, status, contents, comments, headline, executor, created, updated) VALUES ('brief',?1,'{}','done',?2,0,?3,?4,?5,?5)",
        params![cut(title, 200), items.len() as i64, cut(headline, 300), executor, t],
    )?;
    let id = tx.last_insert_rowid();
    for (rank, e) in items.iter().enumerate() {
        let plats: Vec<&str> = e["evidence"].as_array().into_iter().flatten().filter_map(|q| q["platform"].as_str()).collect::<HashSet<_>>().into_iter().collect();
        tx.execute(
            "INSERT INTO insight_items (job_id, rank, title, detail, tag, platforms, evidence, src) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id, rank as i64, cut(e["title"].as_str().unwrap_or(""), 300), e["detail"].as_str().unwrap_or(""), e["tag"].as_str(), json!(plats).to_string(), e["evidence"].to_string(), e["src"].to_string()],
        )?;
    }
    finish(&tx, id)?;
    tx.commit()?;
    Ok(id)
}

/// 简报条目「记进主题」「交给在做」：to = topic（只给「其他」）/ work（方案或其他）。做过的记在 src.done，不能再做。返回主题 / 在做的名字
pub fn brief_act(db: &Connection, job: i64, rank: i64, to: &str, target: i64) -> Result<String, String> {
    let (title, ev, src): (String, String, Option<String>) = db
        .query_row("SELECT title, evidence, src FROM insight_items WHERE job_id=?1 AND rank=?2", params![job, rank], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|_| "没有该条目".to_string())?;
    let mut src: Value = src.and_then(|s| serde_json::from_str(&s).ok()).ok_or("这一条不是简报条目")?;
    if !src["done"].is_null() {
        return Err("这一条已经处理过".into());
    }
    let ev: Value = serde_json::from_str::<Value>(&ev).unwrap_or_default()[0].clone();
    let kind = src["type"].as_str().unwrap_or("");
    let name = match (to, kind) {
        ("topic", "other") => {
            let r = &src["ref"];
            crate::kb::file_other(db, target, r["platform"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or(""))?
        }
        ("work", "claim" | "other") => crate::work::add_todo(db, target, &title, &ev)?,
        _ => return Err("这一条不能这样处理".into()),
    };
    src["done"] = json!({ "to": to, "id": target, "name": name });
    db.execute("UPDATE insight_items SET src=?1 WHERE job_id=?2 AND rank=?3", params![src.to_string(), job, rank]).map_err(|e| e.to_string())?;
    Ok(name)
}

/// 给 AI 读的结果：结论、报告与人的判断。AI 能看到哪些被采纳、哪些被驳回，但改不了
pub fn result_for_agent(db: &Connection, id: i64) -> Result<Value, String> {
    let job = get(db, id).map_err(|e| e.to_string())?.ok_or(format!("no insight job {id}"))?;
    Ok(json!({ "id": id, "title": job["title"], "status": job["status"], "headline": job["headline"], "report": job["report"], "findings": job["entries"] }))
}

/// 同一个任务、库没变时，Agent 分页读的各页共用一份条目（原来每读一页都把整个范围现算一遍）
fn job_units(db: &Connection, id: i64, scope: &Scope) -> Result<std::sync::Arc<Vec<Value>>, String> {
    static C: std::sync::Mutex<Option<(i64, String, std::sync::Arc<Vec<Value>>)>> = std::sync::Mutex::new(None);
    let ver = store::data_cursor(db);
    if let Some((j, v, u)) = C.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        if *j == id && *v == ver {
            return Ok(u.clone());
        }
    }
    let u = std::sync::Arc::new(resolve(db, scope).map_err(|e| e.to_string())?);
    *C.lock().unwrap_or_else(|p| p.into_inner()) = Some((id, ver, u.clone()));
    Ok(u)
}

pub fn for_agent(db: &Connection, id: i64, en: bool) -> Result<Value, String> {
    let (scenario_id, scope) = job_scope(db, id)?;
    let units = job_units(db, id, &scope)?;
    let (c, k) = counts(&units);
    let mut job = get(db, id).map_err(|e| e.to_string())?.ok_or(format!("no insight job {id}"))?;
    if let Some(o) = job.as_object_mut() {
        o.remove("report");
        o.remove("entries");
        o.insert("contents".into(), json!(c));
        o.insert("comments".into(), json!(k));
        o.insert("total".into(), json!(units.len()));
        o.insert("pages".into(), json!(units.len().div_ceil(PAGE_MAX)));
        o.insert("instructions".into(), json!(instructions(&scenario_id, en)));
        // 重新处理时 AI 要知道人已经判断过的：驳回的别原样再交，采纳的保留
        o.insert("human_verdicts".into(), json!(verdicts(db, id)));
        // 同一种做法以前任务的判断：定期整理每期是新任务，驳回过的下一期别原样再出
        o.insert("earlier_verdicts".into(), json!(earlier_verdicts(db, id)));
    }
    Ok(job)
}

fn verdicts(db: &Connection, id: i64) -> Vec<Value> {
    let Ok(mut st) = db.prepare("SELECT title, verdict, note FROM insight_verdicts WHERE job_id=?1 ORDER BY at") else { return vec![] };
    st.query_map([id], |r| Ok(json!({ "title": r.get::<_, String>(0)?, "verdict": r.get::<_, String>(1)?, "note": r.get::<_, String>(2)? })))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

/// 用户对同一种做法以前任务的结论下的判断：驳回的、采纳的各取最近 20 条，不含这个任务自己的
fn earlier_verdicts(db: &Connection, id: i64) -> Vec<Value> {
    let Ok(mut st) = db.prepare(
        "SELECT v.title, v.verdict, v.note FROM insight_verdicts v JOIN insight_jobs j ON j.id = v.job_id
         WHERE j.scenario = (SELECT scenario FROM insight_jobs WHERE id=?1) AND v.job_id <> ?1 AND v.verdict = ?2 ORDER BY v.at DESC LIMIT 20",
    ) else {
        return vec![];
    };
    let mut out = vec![];
    for v in ["reject", "adopt"] {
        if let Ok(rows) = st.query_map(params![id, v], |r| Ok(json!({ "title": r.get::<_, String>(0)?, "verdict": r.get::<_, String>(1)?, "note": r.get::<_, String>(2)? }))) {
            out.extend(rows.flatten());
        }
    }
    out
}

/// 交给自己的模型时，以前的判断写进合并那一步的说明里（MCP 那边看 earlier_verdicts）
fn verdicts_note(v: &[Value], en: bool) -> String {
    if v.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = v
        .iter()
        .map(|x| {
            let mark = match (x["verdict"].as_str(), en) {
                (Some("reject"), false) => "已驳回",
                (Some("reject"), true) => "rejected",
                (_, false) => "已采纳",
                (_, true) => "adopted",
            };
            let note = x["note"].as_str().filter(|n| !n.trim().is_empty()).map(|n| if en { format!(" (they said: {n})") } else { format!("（用户说：{n}）") }).unwrap_or_default();
            format!("- [{mark}] {}{note}", x["title"].as_str().unwrap_or(""))
        })
        .collect();
    if en {
        format!("\n\n## The person's earlier verdicts on this kind of job\nDon't bring back rejected findings as they were — only with new evidence, and say why in detail. Don't present adopted ones as new findings; mention them only if something changed.\n{}", lines.join("\n"))
    } else {
        format!("\n\n## 用户以前对同类结论的判断\n已驳回的不要原样再提，有新证据才提，并在 detail 里说明为什么；已采纳的不要当成新发现重复，有新进展再提。\n{}", lines.join("\n"))
    }
}

pub fn data_page(db: &Connection, id: i64, page: usize, size: usize) -> Result<Value, String> {
    let (_, scope) = job_scope(db, id)?;
    let units = job_units(db, id, &scope)?;
    let size = size.clamp(1, PAGE_MAX);
    let page = page.max(1);
    let items: Vec<&Value> = units.iter().skip((page - 1).saturating_mul(size)).take(size).collect();
    note_read(id, ((page - 1) * size + items.len()).min(units.len()), units.len());
    Ok(json!({ "job_id": id, "page": page, "size": size, "total": units.len(), "items": items }))
}

/// 引用的原话是否真出现在这条实体里：比对实体 JSON 里所有字符串（内嵌回复也在里面），
/// 忽略大小写、空白差异和首尾引号；「...」「…」省略的部分逐段比对。空引用不算编造，放行
pub(crate) fn quote_found(data: &str, quote: &str) -> bool {
    fn norm(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
    }
    fn strings(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(norm(s)),
            Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            Value::Object(o) => o.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }
    let q = quote.trim().trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '「' | '」' | '‘' | '’'));
    let parts: Vec<String> = q.split("...").flat_map(|x| x.split('…')).map(norm).filter(|x| !x.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    let mut texts = vec![];
    strings(&serde_json::from_str(data).unwrap_or(Value::Null), &mut texts);
    parts.iter().all(|p| texts.iter().any(|t| t.contains(p.as_str())))
}

/// Agent 交回结果：逐条核对引用（实体不存在、或原话不在这条实体里，就丢弃并计数），平台分布按有效引用算；整体覆盖上一次
pub fn submit(db: &mut Connection, id: i64, report: &str, headline: &str, items: &[Value], executor: &str) -> Result<Value, String> {
    job_scope(db, id)?;
    if items.len() > 200 {
        return Err("at most 200 items".into());
    }
    if report.chars().count() > 200_000 {
        return Err("report is longer than 200,000 characters".into());
    }
    let data_of = ref_data;
    let (mut kept, mut dropped, mut mismatched) = (0usize, 0usize, 0usize);
    let mut rows = vec![];
    for (rank, it) in items.iter().enumerate() {
        let title = it["title"].as_str().unwrap_or("").trim();
        if title.is_empty() {
            return Err(format!("item {} has no title", rank + 1));
        }
        let ev = it["evidence"].as_array().cloned().unwrap_or_default();
        if ev.len() > 20 {
            return Err(format!("item {} has more than 20 evidence entries", rank + 1));
        }
        let mut good = vec![];
        let mut plats: Vec<String> = vec![];
        // 印证度：支持这条结论的原话来自几个平台、几个不同的人；反方原话另计
        let mut people: HashSet<String> = HashSet::new();
        let mut against = 0usize;
        for e in ev {
            let (p, k, i) = (e["platform"].as_str().unwrap_or(""), e["kind"].as_str().unwrap_or(""), &s(&e, &["id"]));
            let quote = e["quote"].as_str().unwrap_or("");
            let data = data_of(db, p, k, i);
            if data.as_deref().is_some_and(|d| !quote_found(d, quote)) {
                mismatched += 1;
            }
            if data.as_deref().is_some_and(|d| quote_found(d, quote)) {
                let anti = e["stance"] == "against";
                if anti {
                    against += 1;
                } else {
                    if !plats.iter().any(|x| x == p) {
                        plats.push(p.to_string());
                    }
                    let d: Value = serde_json::from_str(data.as_deref().unwrap_or("")).unwrap_or(Value::Null);
                    let who = s(&d, &["author", "nickname", "user_name", "author_name", "sender", "uname", "screen_name"]);
                    people.insert(if who.is_empty() { format!("{p}/{k}/{i}") } else { format!("{p}:{who}") });
                }
                let mut g = json!({ "platform": p, "kind": k, "id": i, "quote": cut(e["quote"].as_str().unwrap_or(""), 500) });
                if anti {
                    g["stance"] = json!("against");
                }
                good.push(g);
            } else {
                dropped += 1;
            }
        }
        kept += good.len();
        let count = it["count"].as_i64().unwrap_or(good.len() as i64);
        let level = it["level"].as_str().filter(|l| ["high", "mid", "low"].contains(l));
        let tag = it["tag"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| cut(t, 12));
        let support = json!({ "platforms": plats.len(), "people": people.len(), "against": against }).to_string();
        rows.push((rank as i64, cut(title, 300), it["detail"].as_str().map(|d| cut(d, 3000)), count, level, tag, json!(plats).to_string(), json!(good).to_string(), support));
    }
    let tx = db.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM insight_items WHERE job_id=?1", [id]).map_err(|e| e.to_string())?;
    for (rank, title, detail, count, level, tag, plats, ev, support) in &rows {
        tx.execute(
            "INSERT INTO insight_items (job_id, rank, title, detail, count, level, tag, platforms, evidence, support) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![id, rank, title, detail, count, level, tag, plats, ev, support],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        "UPDATE insight_jobs SET status='done', report=?1, headline=?2, executor=?3, dropped=?4, updated=?5 WHERE id=?6",
        params![report, Some(cut(headline.trim(), 200)).filter(|h| !h.is_empty()), executor, dropped as i64, store::now(), id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true, "items": rows.len(), "evidence_kept": kept, "evidence_dropped": dropped, "quote_mismatch": mismatched }))
}

/// 首页「洞察」卡：最近一次完成的任务前 5 条结论（去掉人判不对的、按名次）；还有没处理的任务时带上最新一个
pub fn home(db: &Connection) -> rusqlite::Result<Value> {
    let done = store::rows(db, &format!("SELECT {JOB_COLS} FROM insight_jobs j WHERE status='done' ORDER BY updated DESC LIMIT 1"), [])?.into_iter().next();
    // 等 Agent 的全部任务（首页「要你处理」）
    let waiting = list(db, Some("waiting"))?;
    let id = done.as_ref().and_then(|d| d.get("id")).and_then(Value::as_i64);
    let top = match id {
        Some(id) => entries(db, id, 5, true)?,
        None => vec![],
    };
    // 这一期共几条（去掉人判不对的）：首页卡写「这一期共 N 条」
    let n: i64 = match id {
        Some(id) => db.query_row(
            "SELECT COUNT(*) FROM insight_items i LEFT JOIN insight_verdicts v ON v.job_id = i.job_id AND v.title = i.title WHERE i.job_id = ?1 AND COALESCE(v.verdict, '') <> 'reject'",
            [id],
            |r| r.get(0),
        )?,
        None => 0,
    };
    // 全部已完成分析的结论数（不再算采纳 / 驳回）
    let stats = db.query_row(
        "SELECT COUNT(*), COUNT(DISTINCT i.job_id) FROM insight_items i JOIN insight_jobs j ON j.id = i.job_id AND j.status = 'done'",
        [],
        |r| Ok(json!({ "items": r.get::<_, i64>(0)?, "jobs": r.get::<_, i64>(1)? })),
    )?;
    Ok(json!({ "done": done, "top": top, "n": n, "waiting": waiting, "stats": stats }))
}

// ── 第二期：用户自己的模型在应用内处理──
// 与 MCP 同一份数据（resolve）、同一份做法说明、同一个 submit 核对；模型只回编号，编号由这里换回真实的 ref

const BUILTIN: [&str; 2] = [include_str!("../../insights/_builtin.md"), include_str!("../../insights/_builtin.en.md")];
/// 每批交给快速模型的字数上限（单条正文在 resolve 里已截到 2000 字）
const BATCH_CHARS: usize = 12_000;
/// 合并时交给主模型的要点 JSON 上限（字节）
// ponytail: 一次合并的上限，超出按顺序截断并在报告里注明；量大再改分层合并
const MERGE_BYTES: usize = 150_000;
const STOPPED: &str = "已停止";

/// 正在跑 / 刚失败的应用内处理（只存内存，重启即丢）：{stage, done, total, at, error, model}
static RUN: std::sync::Mutex<Option<HashMap<i64, Value>>> = std::sync::Mutex::new(None);
/// 同一时间只跑一个任务：(任务 id, 停止标记)
// ponytail: 全局一个执行位；要并行再按任务分
static ACTIVE: std::sync::Mutex<Option<(i64, Arc<AtomicBool>)>> = std::sync::Mutex::new(None);

fn set_run(id: i64, stage: &str, done: usize, total: usize, model: &str, error: Option<&str>) {
    RUN.lock().unwrap().get_or_insert_with(HashMap::new).insert(
        id,
        json!({ "stage": stage, "done": done, "total": total, "at": store::now(), "error": error, "model": model }),
    );
}

/// 占住唯一的执行位，返回停止标记；已有任务在跑时报错
pub fn begin(id: i64, model: &str) -> Result<Arc<AtomicBool>, String> {
    let mut a = ACTIVE.lock().unwrap();
    if a.is_some() {
        return Err("已有任务正在使用模型，请等待完成或先停止".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    *a = Some((id, stop.clone()));
    set_run(id, "extract", 0, 0, model, None);
    Ok(stop)
}

/// 放开执行位：成功就清掉运行状态（结果已在库里），失败留下原因给界面
pub fn finish(id: i64, model: &str, result: &Result<Value, String>) {
    *ACTIVE.lock().unwrap() = None;
    match result {
        Ok(_) => {
            RUN.lock().unwrap().get_or_insert_with(HashMap::new).remove(&id);
        }
        Err(e) => {
            let (stage, done, total) = RUN.lock().unwrap().as_ref().and_then(|m| m.get(&id)).map_or(("extract".to_string(), 0, 0), |r| {
                (r["stage"].as_str().unwrap_or("extract").to_string(), r["done"].as_u64().unwrap_or(0) as usize, r["total"].as_u64().unwrap_or(0) as usize)
            });
            set_run(id, &stage, done, total, model, Some(e));
        }
    }
}

/// 模型正在跑某个分析（执行位只有一个；定时分析与简报据此等）
pub fn busy() -> bool {
    ACTIVE.lock().unwrap().is_some()
}

/// 定时分析：同一条定时的上一期结论，交给模型时写进合并那一步的说明——只写新出现的或有明显变化的
fn previous_findings(db: &Connection, id: i64) -> Vec<String> {
    db.prepare(
        "SELECT i.title FROM insight_items i WHERE i.job_id = (SELECT p.id FROM insight_jobs p, insight_jobs j WHERE j.id = ?1
           AND json_extract(j.scope,'$.watch') IS NOT NULL AND json_extract(p.scope,'$.watch') = json_extract(j.scope,'$.watch')
           AND p.id < j.id AND p.status = 'done' ORDER BY p.id DESC LIMIT 1) ORDER BY i.rank LIMIT 30",
    )
    .and_then(|mut st| st.query_map([id], |r| r.get::<_, String>(0))?.collect())
    .unwrap_or_default()
}

fn previous_note(prev: &[String], en: bool) -> String {
    if prev.is_empty() {
        return String::new();
    }
    let list = prev.iter().map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n");
    if en {
        format!("\n\nThis is a scheduled run over new content only. Findings from the previous run of the same scope are below; report only what is new or has clearly changed, and do not repeat these:\n{list}")
    } else {
        format!("\n\n这是按期自动跑的一期，只读了上次之后新进来的内容。同一范围上一期已有的结论如下：只写新出现的或有明显变化的，不要重复：\n{list}")
    }
}

/// 让正在跑的这个任务在下一批开始前停下
pub fn stop(id: i64) {
    if let Some((a, flag)) = ACTIVE.lock().unwrap().as_ref() {
        if *a == id {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// 给模型读的一行：`[编号] 内容 · 平台：正文` / `[编号] 评论 · 赞 N 《所属内容》：正文`
pub(crate) fn line(n: usize, u: &Value, en: bool) -> String {
    let text = u["text"].as_str().unwrap_or("").replace(['\n', '\r'], " ");
    // 首页「关注」的：用自己的模型处理时也要看得到
    let fol = if u["followed"] == true { if en { " · followed" } else { " · 关注的" } } else { "" };
    // 聊天消息带上发送者：谁说的，对判断「几个人这么说」「是不是在回答别人」有用；
    // 带上日期：常见问题要分清哪种说法是最近的
    if u["ref"]["kind"] == "message" {
        let t = u["time"].as_f64().or_else(|| u["time"].as_str().and_then(|s| s.parse().ok()));
        let day = t.and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0)).map(|d| d.with_timezone(&chrono::Local).format(" %m-%d").to_string()).unwrap_or_default();
        return format!("[{n}] {}{day}{fol} 《{}》 {}：{text}", if en { "Message" } else { "消息" }, u["parent"].as_str().unwrap_or(""), u["author"].as_str().unwrap_or(""));
    }
    if u["type"] == "comment" {
        let likes = u["likes"].as_i64().filter(|l| *l > 0).map(|l| format!(" · {} {l}", if en { "likes" } else { "赞" })).unwrap_or_default();
        format!("[{n}] {}{fol}{likes} 《{}》：{text}", if en { "Comment" } else { "评论" }, u["parent"].as_str().unwrap_or(""))
    } else {
        format!("[{n}] {}{fol} · {}：{text}", if en { "Content" } else { "内容" }, u["ref"]["platform"].as_str().unwrap_or(""))
    }
}

/// 按字数切批，一条不跨批；编号从 1 起，与 units 的下标一一对应
fn batches(units: &[Value], en: bool, budget: usize) -> Vec<String> {
    let (mut out, mut cur, mut len) = (vec![], String::new(), 0usize);
    for (i, u) in units.iter().enumerate() {
        let l = line(i + 1, u, en);
        let n = l.chars().count() + 1;
        if len > 0 && len + n > budget {
            out.push(std::mem::take(&mut cur));
            len = 0;
        }
        cur.push_str(&l);
        cur.push('\n');
        len += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 模型回复里取 JSON：容忍 ```json 围栏和前后的客套话
pub(crate) fn parse_json(text: &str) -> Result<Value, String> {
    match (text.find('{'), text.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str(&text[a..=b]).map_err(|e| format!("模型回的不是合法 JSON：{e}")),
        _ => Err("模型没有按要求回 JSON".into()),
    }
}

/// 抽一批：停止了就不发；成功一批进度 +1
async fn extract_one(cfg: &crate::llm::Cfg, sys: &str, part: &str, (id, total): (i64, usize), done: &std::sync::atomic::AtomicUsize, stop: &AtomicBool) -> Result<Vec<Value>, String> {
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.to_string());
    }
    let points = |v: Value| v["points"].as_array().cloned().unwrap_or_default();
    let out = match parse_json(&crate::llm::chat(cfg, &cfg.model_fast, sys, part).await?) {
        Ok(v) => points(v),
        // 回复被截断（这一批要点太多，超出模型单次能输出的长度，真实整理时遇到）：对半拆开各问一次，只拆一层
        Err(e) => {
            let lines: Vec<&str> = part.lines().collect();
            if lines.len() < 2 {
                return Err(e);
            }
            let (a, b) = lines.split_at(lines.len() / 2);
            let mut all = vec![];
            for half in [a.join("\n"), b.join("\n")] {
                all.extend(points(parse_json(&crate::llm::chat(cfg, &cfg.model_fast, sys, &half).await?)?));
            }
            all
        }
    };
    set_run(id, "extract", done.fetch_add(1, Ordering::Relaxed) + 1, total, &cfg.model_fast, None);
    Ok(out)
}

/// 应用内处理一个任务：分批抽要点（快速模型，最多 3 批并发）→ 主模型合并 → 编号换回 ref → submit。
/// 失败或停止时什么都不写（结果只在最后一步整体写入）
pub async fn run_builtin(db: &std::sync::Mutex<Connection>, id: i64, cfg: &crate::llm::Cfg, en: bool, stop: &AtomicBool) -> Result<Value, String> {
    use futures_util::StreamExt;
    // 拿全局库锁的几步都在 block_in_place 里：这个任务跑在异步线程上，等锁、查库不能占着它
    let (scenario_id, scope, earlier, prev) = tokio::task::block_in_place(|| -> Result<_, String> {
        let c = db.lock().unwrap_or_else(|e| e.into_inner());
        let (sid, scope) = job_scope(&c, id)?;
        Ok((sid, scope, earlier_verdicts(&c, id), previous_findings(&c, id)))
    })?;
    let units = tokio::task::block_in_place(|| store::read_outside(db, |c| resolve(c, &scope))).map_err(|e| e.to_string())?;
    let sc = scenario(&scenario_id).ok_or("unknown scenario")?;
    let lang = en as usize;
    let (extract, merge) = BUILTIN[lang].split_once("===MERGE===").unwrap_or((BUILTIN[lang], ""));
    let (sys_extract, sys_merge) = (format!("{}\n\n{}", sc.md[lang], extract.trim()), format!("{}\n\n{}{}{}", sc.md[lang], merge.trim(), verdicts_note(&earlier, en), previous_note(&prev, en)));
    let parts = batches(&units, en, BATCH_CHARS);
    let total = parts.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    set_run(id, "extract", 0, total, &cfg.model_fast, None);
    // 先建好全部 future 再交给 buffered：闭包里的 async 块在 tokio::spawn 下会撞上高阶生命周期的 Send 推断
    let futs: Vec<_> = parts.iter().map(|p| extract_one(cfg, &sys_extract, p, (id, total), &done, stop)).collect();
    let results: Vec<Result<Vec<Value>, String>> = futures_util::stream::iter(futs).buffered(3).collect().await;
    let mut points = vec![];
    for r in results {
        points.extend(r?);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let n_of = |q: &Value| q["n"].as_u64().or_else(|| q["n"].as_str().and_then(|s| s.trim().parse().ok()));
    let (report, headline, items) = if points.is_empty() {
        ((if en { "Nothing in this data matches the task." } else { "这批数据里没有找到符合要求的内容。" }).to_string(), String::new(), vec![])
    } else {
        set_run(id, "merge", total, total, &cfg.model, None);
        let (mut input, mut cut_at) = (String::from("["), None);
        for (i, p) in points.iter().enumerate() {
            let q: Vec<Value> = p["quotes"].as_array().into_iter().flatten().map(|q| json!([n_of(q), q["quote"]])).collect();
            let s = json!({ "t": p["title"], "d": p["detail"], "q": q }).to_string();
            if input.len() + s.len() > MERGE_BYTES {
                cut_at = Some(i);
                break;
            }
            if i > 0 {
                input.push(',');
            }
            input.push_str(&s);
        }
        input.push(']');
        let out = parse_json(&crate::llm::chat(cfg, &cfg.model, &sys_merge, &input).await?)?;
        let mut report = out["report"].as_str().unwrap_or("").to_string();
        if let Some(k) = cut_at {
            let n = points.len();
            report.push_str(&if en { format!("\n\n> Too many points: merged the first {k} of {n}.") } else { format!("\n\n> 要点过多，只合并了前 {k} 条（共 {n} 条）。") });
        }
        let items: Vec<Value> = out["items"].as_array().into_iter().flatten().filter(|it| it["title"].as_str().is_some_and(|t| !t.trim().is_empty())).take(200).map(|it| {
            let ev: Vec<Value> = it["quotes"].as_array().into_iter().flatten().take(20).map(|q| {
                // 越界编号给一个查不到的引用，交给 submit 统一丢弃并计数
                let r = n_of(q).and_then(|n| units.get((n as usize).wrapping_sub(1))).map_or(json!({ "platform": "", "kind": "", "id": "" }), |u| u["ref"].clone());
                json!({ "platform": r["platform"], "kind": r["kind"], "id": r["id"], "quote": q["quote"] })
            }).collect();
            json!({ "title": it["title"], "detail": it["detail"], "count": it["count"], "level": it["level"], "tag": it["tag"], "evidence": ev })
        }).collect();
        (report, out["headline"].as_str().unwrap_or("").to_string(), items)
    };
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    tokio::task::block_in_place(|| submit(&mut db.lock().unwrap_or_else(|e| e.into_inner()), id, &report, &headline, &items, &format!("builtin:{}", cfg.model)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(db: &Connection, s: &str, scope: &Value, title: &str) -> Result<i64, String> {
        create(db, s, scope, title, count(db, scope)?)
    }

    fn ent(db: &Connection, p: &str, k: &str, id: &str, card: &str, data: Value, seen: i64) {
        db.execute(
            "INSERT INTO entities (platform, kind, id, source, data, card, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?6,?6)",
            params![p, k, id, data.to_string(), card, seen],
        )
        .unwrap();
    }

    /// 同一种做法以前任务的判断带给下一次（MCP 看 earlier_verdicts，自己的模型看合并那一步的说明）
    #[test]
    fn earlier_verdicts_carry_to_next_job() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        for (s, t) in [("digest", 1), ("digest", 2), ("demand", 3)] {
            db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated) VALUES (?1,'t','{}','done',?2,?2)", params![s, t]).unwrap();
        }
        db.execute("INSERT INTO insight_verdicts (job_id, title, verdict, note, at) VALUES (1,'露营帐篷涨价','reject','老新闻',1), (3,'别的做法','reject','',1), (2,'自己的','reject','',1)", []).unwrap();
        let j = for_agent(&db, 2, false).unwrap();
        assert_eq!(j["earlier_verdicts"], json!([{ "title": "露营帐篷涨价", "verdict": "reject", "note": "老新闻" }]), "只带同一种做法、别的任务的");
        assert!(verdicts_note(j["earlier_verdicts"].as_array().unwrap(), false).contains("[已驳回] 露营帐篷涨价（用户说：老新闻）"));
        assert_eq!(verdicts_note(&[], false), "", "没有就不写");
    }

    /// （取代 的「没判断的排前面」）：首页按名次取前 5 条，去掉人判不对的；n = 这一期没判不对的条数
    #[test]
    fn home_top_skips_rejected() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated) VALUES ('digest','t','{}','done',1,1)", []).unwrap();
        for r in 1..=7 {
            db.execute("INSERT INTO insight_items (job_id, rank, title) VALUES (1, ?1, ?2)", params![r, format!("结论{r}")]).unwrap();
        }
        db.execute("INSERT INTO insight_verdicts (job_id, title, verdict, note, at) VALUES (1, '结论1', 'adopt', '', 1)", []).unwrap();
        db.execute("INSERT INTO insight_verdicts (job_id, title, verdict, note, at) VALUES (1, '结论2', 'reject', '', 1)", []).unwrap();
        let h = home(&db).unwrap();
        let ranks: Vec<i64> = h["top"].as_array().unwrap().iter().map(|e| e["rank"].as_i64().unwrap()).collect();
        assert_eq!(ranks, vec![1, 3, 4, 5, 6], "按名次，判不对的 2 不出现；以前采纳的 1 照常");
        assert_eq!(h["n"], 6, "这一期没判不对的 6 条");
        assert_eq!(get(&db, 1).unwrap().unwrap()["entries"][0]["rank"], 1, "任务详情仍按名次");
    }

    fn sample() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let now = store::now();
        ent(&db, "weixin", "video", "v1", "weixin/channels-video", json!({ "id": "v1", "title": "视频一", "like_count": 9 }), now);
        ent(&db, "weixin", "video", "v2", "weixin/channels-video", json!({ "id": "v2", "title": "老视频" }), now - 40 * 86400);
        // 一级评论内嵌一条回复（按卡的 reply_fields 读），另有一条单独采到的回复
        ent(&db, "weixin", "comment", "c1", "weixin/channels-comment", json!({ "id": "c1", "video_id": "v1", "content": "求链接", "like_count": 3,
            "replies": [{ "commentId": "r1", "content": "同求", "nickname": "b", "replyCommentId": "c1" }] }), now);
        ent(&db, "weixin", "comment", "c2", "weixin/channels-comment", json!({ "id": "c2", "video_id": "v1", "content": "多少钱", "reply_to": "c1" }), now);
        ent(&db, "weixin", "comment", "c3", "weixin/channels-comment", json!({ "id": "c3", "video_id": "v2", "content": "旧评论" }), now);
        ent(&db, "x", "post", "p1", "x/post", json!({ "id": "p1", "title": "X 帖子" }), now);
        db
    }

    /// 关键词匹配内容本身的任一字段；与平台、时间条件同时生效
    #[test]
    fn scope_keywords_match_content_fields() {
        let db = sample();
        let titles = |v: &Value| resolve(&db, &parse_scope(v).unwrap()).unwrap().iter().filter(|u| u["type"] == "content").map(|u| u["title"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        assert_eq!(titles(&json!({ "keywords": ["视频一"] })), vec!["视频一"]);
        assert_eq!(titles(&json!({ "keywords": ["视频一", "X 帖子"] })).len(), 2, "任一关键词命中即算");
        assert!(titles(&json!({ "keywords": ["不存在的词"] })).is_empty());
        assert!(titles(&json!({ "keywords": ["视频"], "platforms": ["x"] })).is_empty(), "关键词与平台同时生效");
        assert_eq!(titles(&json!({ "keywords": ["  "] })).len(), titles(&json!({})).len(), "空白关键词忽略");
    }

    /// 邮件只读往来信，手动挑的照读
    #[test]
    fn scope_skips_bulk_mail() {
        let db = sample();
        for (id, c) in [("a", "personal"), ("b", "subscription"), ("c", "ad"), ("d", "notification")] {
            ent(&db, "mail", "mail", id, "mail/message", json!({ "id": id, "title": format!("信{id}"), "category": c }), store::now());
        }
        let titles = |v: &Value| resolve(&db, &parse_scope(v).unwrap()).unwrap().iter().filter(|u| u["type"] == "content").map(|u| u["title"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        assert_eq!(titles(&json!({ "platforms": ["mail"] })), vec!["信a"]);
        assert_eq!(titles(&json!({ "items": [{ "platform": "mail", "kind": "mail", "id": "c" }] })), vec!["信c"]);
    }

    #[test]
    fn resolves_contents_comments_and_embedded_replies() {
        let db = sample();
        let all = resolve(&db, &Scope::default()).unwrap();
        assert_eq!(counts(&all), (3, 4), "3 条内容；v1 下 c1 + 内嵌 r1 + c2，v2 下 c3");
        let r1 = all.iter().find(|u| u["text"] == "同求").unwrap();
        assert_eq!(r1["ref"]["id"], "c1", "内嵌回复引用它所在的一级评论");
        assert_eq!(r1["embedded"], true);
        let c2 = all.iter().find(|u| u["text"] == "多少钱").unwrap();
        assert_eq!(c2["ref"]["id"], "c2", "单独采到的回复用自己的实体");
        assert_eq!(c2["parent"], "视频一");

        let only = |v: Value| counts(&resolve(&db, &parse_scope(&v).unwrap()).unwrap());
        assert_eq!(only(json!({ "platforms": ["x"] })), (1, 0));
        assert_eq!(only(json!({ "days": 30 })), (2, 3), "近 30 天只剩 v1 和 p1，v2 的评论跟着 v2 一起出去");
        let now = store::now();
        assert_eq!(only(json!({ "since": now - 50 * 86400, "until": now - 30 * 86400 })), (1, 1), "自定义区间只剩 v2 和它的评论");
        assert_eq!(only(json!({ "items": [{ "platform": "weixin", "kind": "video", "id": "v2" }] })), (1, 1));
        assert_eq!(only(json!({ "days": 30, "items": [{ "platform": "weixin", "kind": "video", "id": "v2" }] })), (0, 0), "勾选的内容不在筛选结果里就不算");
        assert_eq!(only(json!({ "fav": true })), (0, 0));
        db.execute("INSERT INTO entity_tags (platform, kind, id, tag, by) VALUES ('x','post','p1','收藏','human')", []).unwrap();
        assert_eq!(only(json!({ "fav": true })), (1, 0));
        assert_eq!(only(json!({ "fav": true, "items": [{ "platform": "weixin", "kind": "video", "id": "v1" }] })), (0, 0), "只看收藏时勾不进收藏外的内容");
        // 界面默认发的范围与启动时预算的（`parse_scope({})`）去掉平台后是同一个缓存键
        let ui = json!({ "platforms": ["weixin", "x"], "days": 0, "since": 0, "until": 0, "fav": false, "items": [] });
        assert_eq!(format!("{:?}", parse_scope(&ui).unwrap().without_platforms()), format!("{:?}", parse_scope(&json!({})).unwrap().without_platforms()));
        // 预览先按时间、收藏算一遍再按平台筛，与直接按平台算一字不差
        for v in [json!({ "platforms": ["x"] }), json!({ "platforms": ["weixin"], "days": 30 }), json!({ "platforms": ["weixin", "x"], "fav": true }), json!({})] {
            let sc = parse_scope(&v).unwrap();
            let wide = resolve(&db, &sc.without_platforms()).unwrap();
            assert_eq!(sc.keep_platforms(&wide).into_iter().cloned().collect::<Vec<_>>(), resolve(&db, &sc.filters_only()).unwrap(), "{v}");
        }
        assert!(parse_scope(&json!({ "days": 3 })).is_err());
        assert!(parse_scope(&json!({ "since": 200, "until": 100 })).is_err());
        assert!(parse_scope(&json!({ "items": [{ "platform": "x" }] })).is_err());
    }

    /// 定时分析的一期交给模型时，带上同一条定时上一期的结论（别的定时、别的分析不带）
    #[test]
    fn scheduled_run_gets_previous_findings() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let job = |scope: Value, status: &str| {
            db.execute("INSERT INTO insight_jobs (scenario, title, scope, status, created, updated) VALUES ('demand','t',?1,?2,1,1)", params![scope.to_string(), status]).unwrap();
            db.last_insert_rowid()
        };
        let other = job(json!({ "watch": 2 }), "done");
        let prev = job(json!({ "watch": 1 }), "done");
        let now_ = job(json!({ "watch": 1 }), "waiting");
        let plain = job(json!({}), "waiting");
        for (j, t) in [(other, "别的定时"), (prev, "想要更轻的帐篷")] {
            db.execute("INSERT INTO insight_items (job_id, rank, title) VALUES (?1, 1, ?2)", params![j, t]).unwrap();
        }
        assert_eq!(previous_findings(&db, now_), vec!["想要更轻的帐篷".to_string()]);
        assert!(previous_findings(&db, plain).is_empty(), "不是定时跑的不带");
        assert!(previous_note(&previous_findings(&db, now_), false).contains("不要重复"));
        assert_eq!(previous_note(&[], false), "");
    }

    /// 同一篇公众号文章——读过的文章本身、收藏、转进两个群——交给 AI 时只算一次
    #[test]
    fn same_article_counts_once() {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let now = store::now();
        let url = "https://mp.weixin.qq.com/s?__biz=MzA==&mid=2247&idx=1&sn=a#rd";
        ent(&db, "weixin-mp", "article", "MzA==_2247_1", "weixin-mp/article", json!({ "title": "露营装备怎么选", "content": "正文", "url": url }), now);
        ent(&db, "wechat-local", "favorite", "fav:1", "wechat-local/favorite", json!({ "title": "露营装备怎么选", "content": "摘要", "url": url }), now);
        for g in ["g1@chatroom", "g2@chatroom"] {
            ent(&db, "wechat-local", "chat", g, "wechat-local/chat", json!({ "title": g }), now);
            ent(&db, "wechat-local", "message", &format!("{g}:1"), "wechat-local/message", json!({ "chat_id": g, "nickname": "阿青", "content": "露营装备怎么选", "create_time": now, "url": url }), now);
            ent(&db, "wechat-local", "message", &format!("{g}:2"), "wechat-local/message", json!({ "chat_id": g, "nickname": "小林", "content": "周末去哪", "create_time": now }), now);
        }
        let all = resolve(&db, &Scope::default()).unwrap();
        let same = all.iter().filter(|u| u["text"].as_str().unwrap_or("").contains("露营装备怎么选")).count();
        assert_eq!(same, 1, "四处出现只交一次：{all:#?}");
        assert_eq!(all.iter().filter(|u| u["text"] == "周末去哪").count(), 2, "没有链接的消息照常");
        // 评论的 url 是所在帖子的地址（小红书）：同一篇下的评论不能被当成同一条
        let note = "https://www.xiaohongshu.com/explore/n1";
        ent(&db, "xiaohongshu", "note", "n1", "xiaohongshu/note", json!({ "id": "n1", "title": "笔记", "url": note }), now);
        for (c, t) in [("c1", "好看"), ("c2", "求链接")] {
            ent(&db, "xiaohongshu", "comment", c, "xiaohongshu/comment-page", json!({ "id": c, "note_id": "n1", "content": t, "url": note }), now);
        }
        let all = resolve(&db, &Scope::default()).unwrap();
        assert!(["好看", "求链接"].iter().all(|t| all.iter().any(|u| u["text"] == *t)), "两条评论都在：{all:#?}");
    }

    /// 自己登记的卡、商品表、没有对应内容的视频资源都进 AI 加工，引用对得上原文
    #[test]
    fn resolves_own_cards_products_and_orphan_resources() {
        let db = sample();
        let now = store::now();
        ent(&db, "shop", "item", "s1", "", json!({ "title": "自己登记的卡写的" }), now);
        db.execute("INSERT INTO products (id, title, shop, price, month_sales, extra, first_seen, last_seen) VALUES ('g1','德佑湿巾','德佑',19.9,144,'{\"commission_desc\":\"佣金率14%\"}',?1,?1)", [now]).unwrap();
        // 视频号视频：v1 已有实体（同标题），另一条没有
        for (t, pl) in [("视频一", "official.wechat"), ("只有资源的视频", "official.wechat"), ("别的插件", "nuttle.reddit")] {
            db.execute("INSERT INTO resources (plugin, gkey, kind, title, data, first_seen, last_seen) VALUES (?1,?2,'media.video',?2,'{}',?3,?3)", params![pl, t, now]).unwrap();
        }
        let all = resolve(&db, &Scope::default()).unwrap();
        let has = |p: &str, k: &str| all.iter().filter(|u| u["ref"]["platform"] == p && u["ref"]["kind"] == k).count();
        assert_eq!((has("shop", "item"), has(PRODUCTS, "product"), has("weixin", "resource")), (1, 1, 1), "已有实体的那条视频、没声明对应关系的插件都不另交");
        let g = all.iter().find(|u| u["ref"]["kind"] == "product").unwrap();
        assert!(g["text"].as_str().unwrap().contains("月销：144") && g["text"].as_str().unwrap().contains("佣金率14%"));
        let only = |v: Value| resolve(&db, &parse_scope(&v).unwrap()).unwrap().len();
        assert_eq!(only(json!({ "platforms": [PRODUCTS] })), 1);
        // 勾选里有商品 / 资源时照常带上，只勾内容时不带
        assert_eq!(only(json!({ "items": [{ "platform": PRODUCTS, "kind": "product", "id": "g1" }] })), 1);
        assert_eq!(only(json!({ "items": [{ "platform": "x", "kind": "post", "id": "p1" }] })), 1, "只有那条帖子");
        assert_eq!(only(json!({ "keywords": ["只有资源"] })), 1);
        assert_eq!(only(json!({ "fav": true })), 0, "商品与资源没有收藏");
        let rid = all.iter().find(|u| u["ref"]["kind"] == "resource").unwrap()["ref"]["id"].as_str().unwrap().to_string();
        assert_eq!(only(json!({ "items": [{ "platform": "weixin", "kind": "resource", "id": rid }] })), 1);
        assert!(quote_found(&ref_data(&db, PRODUCTS, "product", "g1").unwrap(), "德佑湿巾"));
        assert!(quote_found(&ref_data(&db, "weixin", "resource", &rid).unwrap(), "只有资源的视频"));
    }

    #[test]
    fn submit_validates_evidence_and_overwrites() {
        let mut db = sample();
        assert!(mk(&db, "nope", &json!({}), "").is_err());
        assert_eq!(mk(&db, "demand", &json!({ "platforms": ["reddit"] }), "").unwrap_err(), "所选范围里没有可分析的内容");
        let id = mk(&db, "demand", &json!({}), "").unwrap();
        assert_eq!(for_agent(&db, id, false).unwrap()["total"], 7);
        assert_eq!(data_page(&db, id, 2, 5).unwrap()["items"].as_array().unwrap().len(), 2);
        let p = &get(&db, id).unwrap().unwrap()["progress"];
        assert_eq!((p["read"].as_i64(), p["total"].as_i64()), (Some(7), Some(7)), "读到最后一页 = 读完");
        data_page(&db, id, 1, 5).unwrap();
        assert_eq!(get(&db, id).unwrap().unwrap()["progress"]["read"], 7, "翻回前面的页不倒退");

        let items = vec![json!({ "title": "想要购买链接", "evidence": [
            { "platform": "weixin", "kind": "comment", "id": "c1", "quote": "求链接" },
            { "platform": "weixin", "kind": "comment", "id": "fake", "quote": "编的" },
            { "platform": "x", "kind": "post", "id": "p1", "quote": "X 帖子" } ] })];
        let r = submit(&mut db, id, "# 报告", "", &items, "agent:test").unwrap();
        assert_eq!((r["evidence_kept"].as_i64(), r["evidence_dropped"].as_i64()), (Some(2), Some(1)));
        let job = get(&db, id).unwrap().unwrap();
        assert_eq!(job["status"], "done");
        assert!(job["progress"].is_null(), "完成后不再显示读取进度");
        assert_eq!(job["dropped"], 1);
        assert_eq!(job["entries"][0]["platforms"], json!(["weixin", "x"]), "平台分布由有效引用算");
        assert_eq!(job["entries"][0]["count"], 2, "没给 count 时取有效引用数");

        // 原话核对：评论存在但引用改写了就丢；内嵌回复、大小写空白、引号和省略号都认
        let mut q = |quote: &str| {
            let items = vec![json!({ "title": "t", "evidence": [{ "platform": "weixin", "kind": "comment", "id": "c1", "quote": quote }] })];
            let r = submit(&mut db, id, "", "", &items, "agent:test").unwrap();
            (r["evidence_kept"].as_i64().unwrap(), r["quote_mismatch"].as_i64().unwrap())
        };
        assert_eq!(q("求链接"), (1, 0));
        assert_eq!(q("同求"), (1, 0), "内嵌回复的原话在一级评论实体里");
        assert_eq!(q("“求…接”"), (1, 0));
        assert_eq!(q(""), (1, 0), "没给原话不算编造");
        assert_eq!(q("求购买链接"), (0, 1), "改写过的原话丢弃");
        assert!(quote_found(r#"{"content":"Too   Tall for kids"}"#, "too tall for KIDS"));
        assert!(!quote_found(r#"{"content":"too tall"}"#, "too tall for kids"));


        // 人的判断：采纳 / 驳回 / 撤销；AI 重新交回后同标题的判断还在；AI 读结果时看得到
        // 印证度：支持方按平台、人去重计数；反方原话另计，不算进平台
        let units = resolve(&db, &Scope::default()).unwrap();
        let rf = |t: &str| units.iter().find(|u| u["text"] == t).map(|u| u["ref"].clone()).unwrap();
        let ev = |t: &str, anti: bool| { let mut e = rf(t); e["quote"] = json!(t); if anti { e["stance"] = json!("against"); } e };
        submit(&mut db, id, "", "", &[json!({ "title": "s", "evidence": [ev("求链接", false), ev("同求", false), ev("多少钱", true)] })], "agent:test").unwrap();
        let sp = &get(&db, id).unwrap().unwrap()["entries"][0]["support"];
        assert_eq!((sp["platforms"].as_i64(), sp["against"].as_i64()), (Some(1), Some(1)));
        assert_eq!(get(&db, id).unwrap().unwrap()["entries"][0]["evidence"][2]["stance"], "against", "反方原话保留标记");
        submit(&mut db, id, "第一版", "", &[json!({ "title": "a" }), json!({ "title": "c" })], "agent:test").unwrap();
        set_verdict(&db, id, "a", Some("adopt"), "确实要做").unwrap();
        set_verdict(&db, id, "c", Some("reject"), "").unwrap();
        assert_eq!(set_verdict(&db, id, "zzz", Some("adopt"), "").unwrap_err(), "没有该结论");
        assert_eq!(set_verdict(&db, id, "a", Some("maybe"), "").unwrap_err(), "verdict 只能是 adopt / reject");
        set_verdict(&db, id, "c", None, "").unwrap();
        assert!(get(&db, id).unwrap().unwrap()["entries"][1]["verdict"].is_null(), "撤销后没有判断");
        submit(&mut db, id, "第二版", "", &[json!({ "title": "a" }), json!({ "title": "b" })], "agent:test").unwrap();
        let r = result_for_agent(&db, id).unwrap();
        assert_eq!(r["findings"][0]["verdict"]["verdict"], "adopt", "重新交回不冲掉人的判断");
        assert_eq!(r["findings"][0]["verdict"]["note"], "确实要做");
        assert_eq!(for_agent(&db, id, false).unwrap()["human_verdicts"][0]["title"], "a");
        let job = get(&db, id).unwrap().unwrap();
        assert_eq!(job["entries"].as_array().unwrap().len(), 2, "再次提交整体覆盖");
        assert_eq!(job["report"], "第二版");
        // 首页链路带（不再算采纳 / 驳回）：全部分析的结论数
        let st = &home(&db).unwrap()["stats"];
        assert_eq!((st["items"].as_i64(), st["jobs"].as_i64()), (Some(2), Some(1)));
        assert!(submit(&mut db, 999, "", "", &[], "agent:test").is_err());
        assert!(delete(&db, id).unwrap());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM insight_items", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(db.query_row("SELECT COUNT(*) FROM insight_verdicts", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "删任务连判断一起删");
    }

    /// TC-IN-11：一条不跨批，编号 1..N 连续且与 units 下标对应
    #[test]
    fn builtin_batches_and_maps_refs() {
        let units = resolve(&sample(), &Scope::default()).unwrap();
        let parts = batches(&units, false, 40);
        assert!(parts.len() > 1, "预算很小时要切成多批");
        let all: Vec<&str> = parts.iter().flat_map(|p| p.lines()).collect();
        assert_eq!(all.len(), units.len(), "每条恰好出现一次");
        for (i, l) in all.iter().enumerate() {
            assert!(l.starts_with(&format!("[{}] ", i + 1)), "{l}");
        }
        assert!(all.iter().any(|l| l.contains("评论") && l.contains("《视频一》：求链接")));
        assert_eq!(batches(&units, false, 1_000_000).len(), 1);
        assert_eq!(parse_json("好的：\n```json\n{\"points\": []}\n```").unwrap()["points"], json!([]));
        assert!(parse_json("没有 JSON").is_err());
    }

    /// TC-IN-12：对着一个假的 OpenAI 兼容服务走完整条链路
    #[tokio::test(flavor = "multi_thread")]
    async fn builtin_runs_against_stub_model() {
        use axum::{routing::post, Json, Router};
        let db = sample();
        let id = mk(&db, "demand", &json!({}), "").unwrap();
        let units = resolve(&db, &Scope::default()).unwrap();
        let n = units.iter().position(|u| u["text"] == "求链接").unwrap() + 1;
        // 抽取：第一次回被截断的半截（要点太多超出输出上限），拆成两半再问时回带围栏的文本；
        // 合并回一条真引用 + 一条越界编号（应被丢弃）
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let app = Router::new().route("/v1/chat/completions", post(move |Json(b): Json<Value>| {
            let first = c2.fetch_add(1, Ordering::SeqCst) == 0;
            async move {
                let merge = b["messages"][0]["content"].as_str().unwrap().contains("合并成结论");
                assert_eq!(b["model"], if merge { "main" } else { "fast" });
                let user = b["messages"][1]["content"].as_str().unwrap_or("");
                let content = if merge {
                    json!({ "report": "## 结论\n有人求链接", "headline": "有人想买", "items": [{ "title": "求购买链接", "count": 2, "level": "high", "tag": "付费意愿",
                        "quotes": [{ "n": n, "quote": "求链接" }, { "n": 999, "quote": "编造的" }] }] }).to_string()
                } else if first {
                    "{\"points\": [{\"title\": \"求链接\", \"quotes\": [".to_string()
                } else if user.contains("求链接") {
                    format!("```json\n{}\n```", json!({ "points": [{ "title": "求链接", "quotes": [{ "n": n, "quote": "求链接" }] }] }))
                } else {
                    json!({ "points": [] }).to_string()
                };
                Json(json!({ "choices": [{ "message": { "content": content } }] }))
            }
        }));
        // 用 localhost：客户端会读 Windows 系统代理，ProxyOverride 里的「127.*」它不认、「localhost」认；囤囤鼠没开着时系统代理还指着 8789 就会连不上
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let cfg = crate::llm::Cfg { base_url: format!("http://localhost:{port}/v1"), model: "main".into(), model_fast: "fast".into(), key: String::new() };
        let db = std::sync::Mutex::new(db);
        let stop = AtomicBool::new(false);
        let r = run_builtin(&db, id, &cfg, false, &stop).await.unwrap();
        assert_eq!((r["evidence_kept"].as_u64(), r["evidence_dropped"].as_u64()), (Some(1), Some(1)));
        assert_eq!(calls.load(Ordering::SeqCst), 4, "截断的一批拆成两半重问 + 合并");
        let job = get(&db.lock().unwrap(), id).unwrap().unwrap();
        assert_eq!((job["status"].as_str(), job["executor"].as_str()), (Some("done"), Some("builtin:main")));
        assert_eq!(job["entries"][0]["evidence"][0]["quote"], "求链接");
        assert_eq!((job["headline"].as_str(), job["entries"][0]["level"].as_str(), job["entries"][0]["tag"].as_str()), (Some("有人想买"), Some("high"), Some("付费意愿")));
        // 停止：一批都不发，任务保持原样
        let id2 = mk(&db.lock().unwrap(), "pain", &json!({}), "").unwrap();
        stop.store(true, Ordering::Relaxed);
        assert_eq!(run_builtin(&db, id2, &cfg, false, &stop).await.unwrap_err(), STOPPED);
        assert_eq!(get(&db.lock().unwrap(), id2).unwrap().unwrap()["status"], "waiting");
    }
    /// TC-IN-46：简报条目「这条不对」带后果（方案判不对、「其他」摘掉），撤销一并撤回；「记进主题」「交给在做」各一次，做过不能再做
    #[test]
    fn brief_actions() {
        let db = sample();
        db.execute("INSERT INTO kb_topics (id, name, created, updated) VALUES (1,'部署',1,1)", []).unwrap();
        db.execute("INSERT INTO kb_claims (id, topic_id, title, valid_from, created, updated) VALUES (7,1,'48 tok/s',1,1,1)", []).unwrap();
        db.execute("INSERT INTO kb_links (topic_id, platform, kind, id, by, removed, ts, note) VALUES (0,'weixin','video','v1','ai',0,1,'值得看')", []).unwrap();
        db.execute("INSERT INTO work_projects (id, name, created, updated) VALUES (3,'官网改版项目',1,1)", []).unwrap();
        let q = json!([{ "platform": "weixin", "kind": "video", "id": "v1", "quote": "视频一" }]);
        let id = insert_brief(&db, "每日简报", "一句", "program", &[
            json!({ "title": "48 tok/s", "tag": "部署", "evidence": q, "src": { "type": "claim", "id": 7 } }),
            json!({ "title": "值得看", "tag": "其他值得看的", "evidence": q, "src": { "type": "other", "ref": { "platform": "weixin", "kind": "video", "id": "v1" } } }),
            json!({ "title": "导出 Excel", "tag": "项目 · x", "evidence": [], "src": { "type": "work", "id": 1 } }),
        ]).unwrap();
        let claim = || db.query_row("SELECT verdict FROM kb_claims WHERE id=7", [], |r| r.get::<_, Option<String>>(0)).unwrap();
        let removed = || db.query_row("SELECT removed FROM kb_links WHERE topic_id=0", [], |r| r.get::<_, i64>(0)).unwrap();
        set_verdict(&db, id, "48 tok/s", Some("reject"), "").unwrap();
        set_verdict(&db, id, "值得看", Some("reject"), "").unwrap();
        assert_eq!((claim().as_deref(), removed()), (Some("reject"), 1), "方案同时判不对，「其他」摘掉");
        set_verdict(&db, id, "48 tok/s", None, "").unwrap();
        set_verdict(&db, id, "值得看", None, "").unwrap();
        assert_eq!((claim(), removed()), (None, 0), "撤销一并撤回");
        assert!(brief_act(&db, id, 0, "topic", 1).is_err(), "方案已经在主题里，不能再记进主题");
        assert!(brief_act(&db, id, 2, "work", 3).is_err(), "事项本来就在在做里");
        assert_eq!(brief_act(&db, id, 1, "topic", 1).unwrap(), "部署");
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM kb_links WHERE topic_id=1 AND id='v1' AND by='human'", []).unwrap(), 1);
        assert_eq!(brief_act(&db, id, 0, "work", 3).unwrap(), "官网改版项目");
        assert_eq!(store::count(&db, "SELECT COUNT(*) FROM work_items WHERE project_id=3 AND title='48 tok/s' AND chat_id=''", []).unwrap(), 1, "交给在做：建一条人建的待办");
        assert_eq!(brief_act(&db, id, 0, "work", 3).unwrap_err(), "这一条已经处理过");
        let e = &get(&db, id).unwrap().unwrap()["entries"][0];
        assert_eq!((e["src"]["done"]["to"].as_str(), e["src"]["done"]["name"].as_str()), (Some("work"), Some("官网改版项目")));
    }
}
