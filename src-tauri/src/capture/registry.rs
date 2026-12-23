//! 内置的映射市场快照：编译时把仓库根目录的 registry/ 打进 exe，首次启动种入平台和映射卡，离线可用。
//! 映射卡是纯数据，不含代码；「检查更新」只从 GitHub 读文件，只下不上。

use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::store::{self, now, set_setting, setting, Obj};

pub struct Pack {
    pub id: &'static str,
    pub platform: &'static str,
    /// (映射卡 JSON, 样本 JSON)
    pub cards: &'static [(&'static str, Option<&'static str>)],
    /// (配方名, 中文 markdown, 英文 markdown)：给 Agent 的提示模板，不进桥的代码
    pub recipes: &'static [(&'static str, &'static str, Option<&'static str>)],
}

macro_rules! p {
    ($f:literal) => {
        include_str!(concat!("../../../registry/platforms/", $f))
    };
}

const NO_RECIPES: &[(&str, &str, Option<&str>)] = &[];

pub const PACKS: &[Pack] = &[
    Pack {
        id: "wechat-miniapp",
        platform: p!("wechat-miniapp/platform.json"),
        cards: &[
            (p!("wechat-miniapp/mappings/live.json"), Some(p!("wechat-miniapp/mappings/live.fixture.json"))),
            (p!("wechat-miniapp/mappings/live-speech.json"), Some(p!("wechat-miniapp/mappings/live-speech.fixture.json"))),
            (p!("wechat-miniapp/mappings/live-comment.json"), Some(p!("wechat-miniapp/mappings/live-comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "weixin",
        platform: p!("weixin/platform.json"),
        cards: &[
            (p!("weixin/mappings/channels-video.json"), Some(p!("weixin/mappings/channels-video.fixture.json"))),
            (p!("weixin/mappings/channels-comment.json"), Some(p!("weixin/mappings/channels-comment.fixture.json"))),
            (p!("weixin/mappings/live.json"), Some(p!("weixin/mappings/live.fixture.json"))),
            (p!("weixin/mappings/live-comment.json"), Some(p!("weixin/mappings/live-comment.fixture.json"))),
            (p!("weixin/mappings/live-speech.json"), Some(p!("weixin/mappings/live-speech.fixture.json"))),
        ],
        recipes: &[("live-summary", p!("weixin/recipes/live-summary.md"), Some(p!("weixin/recipes/live-summary.en.md")))],
    },
    Pack {
        id: "amazon",
        platform: p!("amazon/platform.json"),
        cards: &[
            (p!("amazon/mappings/dp-twister.json"), Some(p!("amazon/mappings/dp-twister.fixture.json"))),
            (p!("amazon/mappings/product.json"), Some(p!("amazon/mappings/product.fixture.json"))),
        ],
        recipes: &[("variation-compare", p!("amazon/recipes/variation-compare.md"), Some(p!("amazon/recipes/variation-compare.en.md")))],
    },
    Pack { id: "sellersprite", platform: p!("sellersprite/platform.json"), cards: &[], recipes: NO_RECIPES },
    // 生财有术：数据经它的官方 MCP 进来，原始记录 mcp://scys/<工具名>
    Pack {
        id: "scys",
        platform: p!("scys/platform.json"),
        cards: &[
            (p!("scys/mappings/topic-footprints.json"), Some(p!("scys/mappings/topic-footprints.fixture.json"))),
            (p!("scys/mappings/topic-detail.json"), Some(p!("scys/mappings/topic-detail.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack { id: "keepa", platform: p!("keepa/platform.json"), cards: &[], recipes: NO_RECIPES },
    Pack { id: "feiyushuju", platform: p!("feiyushuju/platform.json"), cards: &[], recipes: NO_RECIPES },
    Pack {
        id: "x",
        platform: p!("x/platform.json"),
        cards: &[
            (p!("x/mappings/post.json"), Some(p!("x/mappings/post.fixture.json"))),
            (p!("x/mappings/reply.json"), Some(p!("x/mappings/reply.fixture.json"))),
        ],
        recipes: &[("feedback-triage", p!("x/recipes/feedback-triage.md"), Some(p!("x/recipes/feedback-triage.en.md")))],
    },
    Pack {
        id: "xiaohongshu",
        platform: p!("xiaohongshu/platform.json"),
        cards: &[
            (p!("xiaohongshu/mappings/note.json"), Some(p!("xiaohongshu/mappings/note.fixture.json"))),
            (p!("xiaohongshu/mappings/note-detail.json"), Some(p!("xiaohongshu/mappings/note-detail.fixture.json"))),
            (p!("xiaohongshu/mappings/comment-page.json"), Some(p!("xiaohongshu/mappings/comment-page.fixture.json"))),
            (p!("xiaohongshu/mappings/comment-sub.json"), Some(p!("xiaohongshu/mappings/comment-sub.fixture.json"))),
            (p!("xiaohongshu/mappings/search-note.json"), Some(p!("xiaohongshu/mappings/search-note.fixture.json"))),
            (p!("xiaohongshu/mappings/homefeed-note.json"), Some(p!("xiaohongshu/mappings/homefeed-note.fixture.json"))),
        ],
        recipes: &[("comment-insight", p!("xiaohongshu/recipes/comment-insight.md"), Some(p!("xiaohongshu/recipes/comment-insight.en.md")))],
    },
    Pack {
        id: "reddit",
        platform: p!("reddit/platform.json"),
        cards: &[
            (p!("reddit/mappings/post.json"), Some(p!("reddit/mappings/post.fixture.json"))),
            (p!("reddit/mappings/comment.json"), Some(p!("reddit/mappings/comment.fixture.json"))),
            (p!("reddit/mappings/listing.json"), Some(p!("reddit/mappings/listing.fixture.json"))),
        ],
        recipes: &[("pain-mining", p!("reddit/recipes/pain-mining.md"), Some(p!("reddit/recipes/pain-mining.en.md")))],
    },
    Pack {
        id: "bilibili",
        platform: p!("bilibili/platform.json"),
        cards: &[
            (p!("bilibili/mappings/video-page.json"), Some(p!("bilibili/mappings/video-page.fixture.json"))),
            (p!("bilibili/mappings/video.json"), Some(p!("bilibili/mappings/video.fixture.json"))),
            (p!("bilibili/mappings/video-wbi.json"), Some(p!("bilibili/mappings/video-wbi.fixture.json"))),
            (p!("bilibili/mappings/video-detail.json"), Some(p!("bilibili/mappings/video-detail.fixture.json"))),
            (p!("bilibili/mappings/related.json"), Some(p!("bilibili/mappings/related.fixture.json"))),
            (p!("bilibili/mappings/feed.json"), Some(p!("bilibili/mappings/feed.fixture.json"))),
            (p!("bilibili/mappings/popular.json"), Some(p!("bilibili/mappings/popular.fixture.json"))),
            (p!("bilibili/mappings/comment.json"), Some(p!("bilibili/mappings/comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "youtube",
        platform: p!("youtube/platform.json"),
        cards: &[
            (p!("youtube/mappings/video.json"), Some(p!("youtube/mappings/video.fixture.json"))),
            (p!("youtube/mappings/comment.json"), Some(p!("youtube/mappings/comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "douyin",
        platform: p!("douyin/platform.json"),
        cards: &[
            (p!("douyin/mappings/detail.json"), Some(p!("douyin/mappings/detail.fixture.json"))),
            (p!("douyin/mappings/feed.json"), Some(p!("douyin/mappings/feed.fixture.json"))),
            (p!("douyin/mappings/module-feed.json"), Some(p!("douyin/mappings/module-feed.fixture.json"))),
            (p!("douyin/mappings/post.json"), Some(p!("douyin/mappings/post.fixture.json"))),
            (p!("douyin/mappings/search.json"), Some(p!("douyin/mappings/search.fixture.json"))),
            (p!("douyin/mappings/comment.json"), Some(p!("douyin/mappings/comment.fixture.json"))),
            (p!("douyin/mappings/live.json"), Some(p!("douyin/mappings/live.fixture.json"))),
            (p!("douyin/mappings/live-speech.json"), Some(p!("douyin/mappings/live-speech.fixture.json"))),
            (p!("douyin/mappings/live-comment.json"), Some(p!("douyin/mappings/live-comment.fixture.json"))),
            (p!("douyin/mappings/live-member.json"), Some(p!("douyin/mappings/live-member.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "kuaishou",
        platform: p!("kuaishou/platform.json"),
        cards: &[
            (p!("kuaishou/mappings/video.json"), Some(p!("kuaishou/mappings/video.fixture.json"))),
            (p!("kuaishou/mappings/comment.json"), Some(p!("kuaishou/mappings/comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "tiktok",
        platform: p!("tiktok/platform.json"),
        cards: &[
            (p!("tiktok/mappings/video.json"), Some(p!("tiktok/mappings/video.fixture.json"))),
            (p!("tiktok/mappings/detail.json"), Some(p!("tiktok/mappings/detail.fixture.json"))),
            (p!("tiktok/mappings/search.json"), Some(p!("tiktok/mappings/search.fixture.json"))),
            (p!("tiktok/mappings/comment.json"), Some(p!("tiktok/mappings/comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "instagram",
        platform: p!("instagram/platform.json"),
        cards: &[
            (p!("instagram/mappings/post.json"), Some(p!("instagram/mappings/post.fixture.json"))),
            (p!("instagram/mappings/comment.json"), Some(p!("instagram/mappings/comment.fixture.json"))),
        ],
        recipes: NO_RECIPES,
    },
    Pack {
        id: "weixin-mp",
        platform: p!("weixin-mp/platform.json"),
        cards: &[
            (p!("weixin-mp/mappings/article.json"), Some(p!("weixin-mp/mappings/article.fixture.json"))),
            (p!("weixin-mp/mappings/comment.json"), Some(p!("weixin-mp/mappings/comment.fixture.json"))),
        ],
        recipes: &[("viral-breakdown", p!("weixin-mp/recipes/viral-breakdown.md"), Some(p!("weixin-mp/recipes/viral-breakdown.en.md")))],
    },
    Pack {
        id: "wechat-local",
        platform: p!("wechat-local/platform.json"),
        cards: &[
            (p!("wechat-local/mappings/favorite.json"), Some(p!("wechat-local/mappings/favorite.fixture.json"))),
            (p!("wechat-local/mappings/chat.json"), Some(p!("wechat-local/mappings/chat.fixture.json"))),
            (p!("wechat-local/mappings/message.json"), Some(p!("wechat-local/mappings/message.fixture.json"))),
        ],
        recipes: &[("inbox-triage", p!("wechat-local/recipes/inbox-triage.md"), None)],
    },
    Pack {
        id: "wechat-chat",
        platform: p!("wechat-chat/platform.json"),
        cards: &[
            (p!("wechat-chat/mappings/chat.json"), Some(p!("wechat-chat/mappings/chat.fixture.json"))),
            (p!("wechat-chat/mappings/message.json"), Some(p!("wechat-chat/mappings/message.fixture.json"))),
        ],
        recipes: &[],
    },
    // 本机文件夹：内置模块 files 扫描用户选的文件夹，交回 /nuttle/files/files
    Pack { id: "files", platform: p!("files/platform.json"), cards: &[(p!("files/mappings/file.json"), Some(p!("files/mappings/file.fixture.json")))], recipes: &[] },
    // 邮箱：一个平台多个账户，内置连接器 mail 按包里 connector.providers（各家 IMAP 服务器、开通说明）同步，交回 /nuttle/mail/messages
    Pack { id: "mail", platform: p!("mail/platform.json"), cards: &[(p!("mail/mappings/message.json"), Some(p!("mail/mappings/message.fixture.json")))], recipes: &[] },
    // 飞书（群聊、120 云文档）：群聊由用户自建应用经官方接口同步，内置模块 feishu 交回
    Pack {
        id: "feishu",
        platform: p!("feishu/platform.json"),
        cards: &[
            (p!("feishu/mappings/chat.json"), Some(p!("feishu/mappings/chat.fixture.json"))),
            (p!("feishu/mappings/message.json"), Some(p!("feishu/mappings/message.fixture.json"))),
            // 云文档：插件 nuttle.feishu-docs 交回分段，宿主合并后交 /nuttle/feishu/docs
            (p!("feishu/mappings/doc.json"), Some(p!("feishu/mappings/doc.fixture.json"))),
        ],
        recipes: &[],
    },
];

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| format!("缺少字段 {k}"))
}

/// 映射卡规范的版本。卡里不写 apiVersion 视为 1（规范 v1 之前发布的卡没有这个字段）
pub const CARD_API_VERSION: i64 = 1;

/// 必填项检查，和 registry/schema/mapping-card.schema.json 的 required 一致
pub fn validate_card(card: &Value) -> Result<(), String> {
    if let Some(v) = card.get("apiVersion") {
        if v.as_i64() != Some(CARD_API_VERSION) {
            return Err(format!("不支持的 apiVersion：{v}（这个版本的 Nuttle 只认 {CARD_API_VERSION}，请升级应用）"));
        }
    }
    let id = field(card, "id")?;
    field(card, "version")?;
    let platform = field(card, "platform")?;
    field(card, "entity")?;
    if !id.starts_with(&format!("{platform}/")) {
        return Err(format!("id 必须以 {platform}/ 开头，现在是 {id}"));
    }
    card.get("match").map(|m| field(m, "path")).unwrap_or_else(|| Err("缺少 match.path".into()))?;
    card.get("item_path").and_then(Value::as_str).ok_or_else(|| "缺少 item_path".to_string())?;
    let fields = card.get("fields").and_then(Value::as_object).ok_or_else(|| "缺少 fields".to_string())?;
    if !fields.get("id").and_then(Value::as_str).is_some_and(|v| !v.is_empty()) {
        return Err("fields 必须包含 id，否则无法去重".into());
    }
    if let Some((k, v)) = fields.iter().find(|(_, v)| !v.is_string()) {
        return Err(format!("fields.{k} 必须是字符串源路径，现在是 {v}"));
    }
    Ok(())
}

/// 映射卡 → mappings 表的一行（和 mapping_list 返回的形状一致，config_extract 直接吃）
pub fn card_to_mapping(card: &Value) -> Result<Obj, String> {
    validate_card(card)?;
    let s = |k: &str| card[k].as_str().unwrap_or("").to_string();
    let entity = s("entity");
    let mut m = Obj::new();
    m.insert("pattern".into(), card["match"]["path"].clone());
    m.insert("host".into(), json!(card["match"]["host"].as_str().unwrap_or("")));
    m.insert("item_path".into(), card["item_path"].clone());
    m.insert("fields".into(), json!(card["fields"].to_string()));
    m.insert("kind".into(), json!(if entity == "product" { "product" } else { "record" }));
    m.insert("entity".into(), json!(entity));
    m.insert("version".into(), card["version"].clone());
    m.insert("origin".into(), json!(format!("market:{}@{}", s("id"), s("version"))));
    m.insert("note".into(), json!(card["trigger"].as_str().or(card["note"].as_str()).unwrap_or("")));
    Ok(m)
}

/// 市场来的卡只覆盖**同一个包**来的同名卡；用户自己登记的、别的包（例如社区包想顶掉官方卡）的都不动。
/// 返回是否写入
pub fn upsert_mapping(db: &Connection, m: &Obj) -> rusqlite::Result<bool> {
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // origin 形如 market:<包>/<卡>@<版本>
    let pack = s("origin").trim_start_matches("market:").split('/').next().unwrap_or("").to_string();
    let n = db.execute(
        "INSERT INTO mappings (pattern,item_path,fields,note,created,kind,version,origin,entity,host) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) \
         ON CONFLICT(pattern) DO UPDATE SET item_path=excluded.item_path, fields=excluded.fields, \
         note=excluded.note, kind=excluded.kind, version=excluded.version, origin=excluded.origin, \
         entity=excluded.entity, host=excluded.host \
         WHERE COALESCE(mappings.origin,'') LIKE 'market:' || ?11 || '/%'",
        params![s("pattern"), s("item_path"), s("fields"), s("note"), now(), s("kind"), s("version"), s("origin"), s("entity"), s("host"), pack],
    )?;
    Ok(n > 0)
}

/// 安装 / 更新一个平台包：域名 INSERT OR IGNORE（用户删过的不种回），卡按 pattern 覆盖市场来的同名卡，
/// 用户改过的（origin 以 forked: 开头）跳过并回报。记到 seeded_packs 里。
pub fn install_pack(db: &Connection, plat: &Value, cards: &[Value]) -> rusqlite::Result<Value> {
    let id = plat["id"].as_str().unwrap_or("");
    // id 会拼进 LIKE 'market:<id>/%'：`%`、`_` 之外的字符一律不收，不然社区包写 `%` 就删掉全部官方卡（自检 High）
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(rusqlite::Error::InvalidParameterName(format!("平台包 id 不合法：{id}")));
    }
    let version = plat["version"].as_str().unwrap_or("0");
    let label = plat["label"].as_str().unwrap_or(id);
    // 域名过 normalize_host：`*.com` 这类整个顶级域不收，不然代理会解密所有 .com 网站（自检 High）
    for host in plat["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|h| crate::store::normalize_host(h).as_deref() == Some(*h)) {
        db.execute("INSERT OR IGNORE INTO platforms (host,label,enabled,created) VALUES (?1,?2,1,?3)", params![host, label, now()])?;
    }
    sync_labels(db, plat)?;
    let (mut installed, mut skipped, mut invalid, mut patterns) = (vec![], vec![], vec![], vec![]);
    let mut current: Vec<String> = vec![];
    for card in cards {
        let m = match card_to_mapping(card) {
            Ok(m) => {
                current.push(m["pattern"].as_str().unwrap_or("").to_string());
                m
            }
            Err(e) => {
                invalid.push(format!("{}: {e}", card["id"]));
                continue;
            }
        };
        let pattern = m["pattern"].as_str().unwrap_or("");
        let forked: i64 = db
            .query_row("SELECT COUNT(*) FROM mappings WHERE pattern=?1 AND origin LIKE 'forked:%'", [pattern], |r| r.get(0))?;
        if forked > 0 {
            skipped.push(card["id"].clone());
            continue;
        }
        if upsert_mapping(db, &m)? {
            installed.push(card["id"].clone());
            patterns.push(json!(pattern));
        } else {
            skipped.push(card["id"].clone());
        }
    }
    // 新版本里已经没有的卡（改了匹配路径或删了卡）：把这个包留下的旧规则删掉，否则新旧两条同时生效、旧的还可能先命中。
    // 用户改过的（forked:）不动；有卡解析失败时拿不到它的路径，不删，免得误删
    if invalid.is_empty() {
        let keep = serde_json::to_string(&current).unwrap_or_default();
        db.execute(
            "DELETE FROM mappings WHERE COALESCE(origin,'') LIKE 'market:' || ?1 || '/%'              AND pattern NOT IN (SELECT value FROM json_each(?2))",
            params![id, keep],
        )?;
    }
    let mut done: Obj = serde_json::from_str(&setting(db, "seeded_packs", "{}")).unwrap_or_default();
    done.insert(id.into(), json!(version));
    set_setting(db, "seeded_packs", &Value::Object(done).to_string())?;
    // 连接器参数：品牌差异在包里，基座按 kind 找连接器
    let mut conns: Obj = serde_json::from_str(&setting(db, "pack_connectors", "{}")).unwrap_or_default();
    match plat.get("connector").filter(|c| c.is_object()) {
        Some(c) => conns.insert(id.into(), c.clone()),
        None => conns.remove(id),
    };
    set_setting(db, "pack_connectors", &Value::Object(conns).to_string())?;
    let mut labels: Obj = serde_json::from_str(&setting(db, "installed_labels", "{}")).unwrap_or_default();
    labels.insert(id.into(), json!(label));
    set_setting(db, "installed_labels", &Value::Object(labels).to_string())?;
    Ok(json!({ "pack": id, "version": version, "installed": installed, "skipped_forked": skipped, "invalid": invalid, "patterns": patterns }))
}

fn obj_setting(db: &Connection, k: &str) -> Obj {
    serde_json::from_str(&setting(db, k, "{}")).unwrap_or_default()
}

/// 用户手动安装 / 更新时解除固定，之后内置包恢复随应用升级
pub fn unpin_pack(db: &Connection, id: &str) -> rusqlite::Result<()> {
    let mut o = obj_setting(db, "pack_pinned");
    if o.remove(id).is_some() {
        set_setting(db, "pack_pinned", &Value::Object(o).to_string())?;
    }
    Ok(())
}

/// 平台包里的接口用途标注（`endpoints: [{match, label}]`）整包覆盖写入；纯数据，控制台按域名 + 子串匹配显示
fn sync_labels(db: &Connection, plat: &Value) -> rusqlite::Result<()> {
    let id = plat["id"].as_str().unwrap_or("");
    let hosts = plat["hosts"].to_string();
    db.execute("DELETE FROM iface_labels WHERE pack=?1", [id])?;
    for e in plat["endpoints"].as_array().into_iter().flatten() {
        let (m, l) = (e["match"].as_str().unwrap_or(""), e["label"].as_str().unwrap_or(""));
        if !m.is_empty() && !l.is_empty() {
            db.execute("INSERT OR REPLACE INTO iface_labels VALUES (?1,?2,?3,?4)", params![id, m, l, hosts])?;
        }
    }
    Ok(())
}

/// 一个包的文件下载前缀：社区包在索引里带 `base`（jsDelivr 上作者仓库的对应 tag），官方包用 registry 地址
pub fn pack_base<'a>(pack: &'a Value, registry: &'a str) -> &'a str {
    pack["base"].as_str().filter(|b| b.starts_with("https://")).unwrap_or(registry)
}

/// 官方包的 id：内置快照里的，加上索引 packs 里的。社区包用这些 id 一律拒装，防止冒充或覆盖官方卡
pub fn official_ids(index: &Value) -> Vec<String> {
    let mut ids: Vec<String> = PACKS.iter().map(|p| p.id.to_string()).collect();
    ids.extend(index["packs"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(str::to_string)));
    ids
}

/// 卸载：删市场来的卡，不删实体、不删平台、不动用户改过的 fork
pub fn uninstall_pack(db: &Connection, id: &str) -> rusqlite::Result<Value> {
    let n = db.execute("DELETE FROM mappings WHERE origin LIKE ?1", [format!("market:{id}/%")])?;
    db.execute("DELETE FROM iface_labels WHERE pack=?1", [id])?;
    let mut done: Obj = serde_json::from_str(&setting(db, "seeded_packs", "{}")).unwrap_or_default();
    done.remove(id);
    let mut sources: Obj = serde_json::from_str(&setting(db, "installed_sources", "{}")).unwrap_or_default();
    sources.remove(id);
    set_setting(db, "installed_sources", &Value::Object(sources).to_string())?;
    // 固定住：否则下次启动 seed 看它不在 seeded_packs 里会把内置包装回来。用户手动安装时解除
    let mut pinned = obj_setting(db, "pack_pinned");
    pinned.insert(id.into(), json!("uninstalled"));
    set_setting(db, "pack_pinned", &Value::Object(pinned).to_string())?;
    set_setting(db, "seeded_packs", &Value::Object(done).to_string())?;
    Ok(json!({ "pack": id, "removed_cards": n }))
}

/// 内置平台包是编译进 exe 的常量，解析一次就够（原来下面几个查找每调一次都把全部平台包重新解析一遍，
/// 数据页一次请求要解析几十遍、/api/state 每 3 秒按平台个数各解析一遍）
fn parsed_packs() -> &'static [(Value, Vec<Value>)] {
    static P: std::sync::OnceLock<Vec<(Value, Vec<Value>)>> = std::sync::OnceLock::new();
    P.get_or_init(|| PACKS.iter().filter_map(parse_pack).collect())
}

/// 这个域名属于哪个内置平台包（「发现」只列用户自己加的网站，平台包的域名由市场管）
pub fn pack_of_host(host: &str) -> Option<String> {
    parsed_packs().iter().find(|(p, _)| p["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x == host))).and_then(|(p, _)| p["id"].as_str().map(str::to_string))
}

/// 内置卡（按 id）
pub fn bundled_card(card_id: &str) -> Option<Value> {
    parsed_packs().iter().flat_map(|(_, cards)| cards).find(|c| c["id"] == card_id).cloned()
}

pub fn all_bundled_cards() -> Vec<Value> {
    parsed_packs().iter().flat_map(|(_, cards)| cards).cloned().collect()
}

/// 声明了 `relations.parent.card == parent_id` 的内置卡（如评论卡之于视频卡）
/// 子卡认的是父实体（平台 + 实体类型），不是某一张卡：同一种实体可以有几张卡来写
/// （小红书笔记：点开走 feed 的 note，直接打开走页面内嵌数据的 note-detail），哪张卡最后写的，评论都要挂得上
pub fn child_cards(parent_id: &str) -> Vec<Value> {
    // 只克隆挑中的（原来每次先克隆全部内置卡，洞察算一次范围要调几十次，开发版一百多毫秒）
    let all = || parsed_packs().iter().flat_map(|(_, cards)| cards);
    let key = |id: &str| all().find(|c| c["id"] == id).map(|c| (&c["platform"], &c["entity"]));
    let Some(want) = key(parent_id) else { return vec![] };
    all().filter(|c| c["relations"]["parent"]["card"].as_str().and_then(key) == Some(want)).cloned().collect()
}

/// 内置卡的展示信息：卡名（中 / 英）、列顺序与列名（卡的可选 `display`）、字段类型（`schema.*.type`）。
/// 「数据」页靠它把通用表变成像样的表：按卡给的列和名字显示，时间、图片、数字按类型渲染
pub fn card_display(card_id: &str) -> Option<Value> {
    let card = bundled_card(card_id)?;
    let types: serde_json::Map<String, Value> = card["schema"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.get("type")?.clone()))).collect();
    Some(json!({
        "name": card["locales"]["zh"]["name"], "name_en": card["locales"]["en"]["name"],
        "columns": card["display"]["columns"], "labels": card["display"]["labels"], "types": types,
    }))
}

fn parse_pack(pack: &Pack) -> Option<(Value, Vec<Value>)> {
    let plat: Value = serde_json::from_str(pack.platform)
        .map_err(|e| crate::elog!("[nuttle] 内置平台包 {} 解析失败: {e}", pack.id))
        .ok()?;
    let cards = pack
        .cards
        .iter()
        .filter_map(|(c, _)| serde_json::from_str::<Value>(c).map_err(|e| crate::elog!("[nuttle] 内置映射卡解析失败（{}）: {e}", pack.id)).ok())
        .collect();
    Some((plat, cards))
}

/// 内置快照的索引，形状和 registry 的 index.json 一致；没联网时市场页显示的就是它。
/// 只算一次（原来每次调用把全部内置包重新解析一遍，平台页、市场页、发现页一次请求要调好几次，都在全局库锁里）
pub fn bundled_index() -> Value {
    static I: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    I.get_or_init(build_bundled_index).clone()
}

fn build_bundled_index() -> Value {
    let packs: Vec<Value> = parsed_packs()
        .iter()
        .map(|(plat, cards)| {
            json!({
                "id": plat["id"], "version": plat["version"], "label": plat["label"], "locales": plat["locales"], "hosts": plat["hosts"],
                "cards": cards.iter().map(|c| json!({ "id": c["id"], "version": c["version"], "entity": c["entity"], "verified": c["verified"] })).collect::<Vec<_>>(),
                "recipes": recipe_index(plat["id"].as_str().unwrap_or("")),
            })
        })
        .collect();
    json!({ "source": "bundled", "packs": packs, "platforms": bundled_catalog() })
}

/// 当前索引：「更新平台列表」存下的远端索引，缺的平台包与平台用内置的补上（同 id 以远端为准，补的插在内置顺序里前一个的后面）。
/// 远端缓存只在手动检查更新时刷新：缓存过一次的老用户，应用升级后新加的平台（如邮箱、TikTok）原来会被旧缓存盖住，
/// 包装上了却找不到所属平台，掉进「设置 → 语言与维护 → 高级接口 → 清单外的插件」（Windows 发现）。
/// ponytail: 远端有意下架的平台会被内置补回、直到应用更新；真要下架时给 index.json 加生成时间，改成按新旧取
pub fn current_index(db: &Connection) -> Value {
    let b = bundled_index();
    let Ok(mut idx) = serde_json::from_str::<Value>(&setting(db, "market_index", "")) else { return b };
    for k in ["packs", "platforms"] {
        let mut list = idx[k].as_array().cloned().unwrap_or_default();
        // 远端没有这一项：保持原样（packs 缺了「检查更新」时就拒收；platforms 缺了平台清单整体回退内置）
        if list.is_empty() {
            continue;
        }
        let ours = b[k].as_array().cloned().unwrap_or_default();
        fill(&mut list, &ours);
        // 同一个平台里内置新加的模块也补上：旧缓存的「微信」没有「视频号直播」，平台页就不显示这个开关（Windows 发现）
        if k == "platforms" {
            for p in list.iter_mut() {
                let Some(o) = ours.iter().find(|x| x["id"] == p["id"]) else { continue };
                let mut parts = p["parts"].as_array().cloned().unwrap_or_default();
                fill(&mut parts, o["parts"].as_array().map(|v| v.as_slice()).unwrap_or_default());
                p["parts"] = json!(parts);
            }
        }
        idx[k] = json!(list);
    }
    idx
}

/// 把 ours 里 list 没有的项（按 id）补进 list，插在内置顺序里前一个的后面
fn fill(list: &mut Vec<Value>, ours: &[Value]) {
    for (i, x) in ours.iter().enumerate() {
        if list.iter().any(|y| y["id"] == x["id"]) {
            continue;
        }
        let at = ours[..i].iter().rev().find_map(|p| list.iter().position(|y| y["id"] == p["id"])).map_or(0, |n| n + 1);
        list.insert(at, x.clone());
    }
}

/// 平台清单：用户心里的平台 → 模块 → 平台包 / 插件 / 本机模块。随应用内置一份，离线也能用
pub fn bundled_catalog() -> Value {
    static C: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("../../../registry/catalog.json")).unwrap_or_else(|_| json!([]))).clone()
}

/// 从内置快照安装某个包（离线路径）
pub fn install_bundled(db: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    match PACKS.iter().find(|p| p.id == id).and_then(parse_pack) {
        Some((plat, cards)) => install_pack(db, &plat, &cards).map(Some),
        None => Ok(None),
    }
}

/// 已安装的包：seeded_packs 里的每一项，带它的卡（含记账和 fork 标记）
pub fn installed(db: &Connection) -> rusqlite::Result<Vec<Value>> {
    let done: Obj = serde_json::from_str(&setting(db, "seeded_packs", "{}")).unwrap_or_default();
    let labels: Obj = serde_json::from_str(&setting(db, "installed_labels", "{}")).unwrap_or_default();
    let sources: Obj = serde_json::from_str(&setting(db, "installed_sources", "{}")).unwrap_or_default();
    let maps = store::mapping_list(db)?;
    let mut out = vec![];
    for (id, version) in &done {
        let cards: Vec<Value> = maps
            .iter()
            .filter(|m| {
                let o = m.get("origin").and_then(Value::as_str).unwrap_or("");
                o.starts_with(&format!("market:{id}/")) || o.starts_with(&format!("forked:market:{id}/"))
            })
            .map(|m| {
                let (_, entity, card, ver) = store::mapping_meta(m);
                json!({
                    "id": card, "version": ver, "entity": entity, "pattern": m["pattern"],
                    "hits": m["hits"], "produced": m["produced"], "status": m["status"], "last_hit": m["last_hit"],
                    "forked": m.get("origin").and_then(Value::as_str).unwrap_or("").starts_with("forked:"),
                })
            })
            .collect();
        // 显示名：内置包有；远端装的包记在 installed_labels 里
        let label = parsed_packs()
            .iter()
            .find(|(p, _)| p["id"] == id.as_str())
            .and_then(|(p, _)| p["label"].as_str().map(str::to_string))
            .or_else(|| labels.get(id).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| id.clone());
        // 没记来源的（内置快照、旧版本装的）都是官方包
        let src = sources.get(id).cloned().unwrap_or_else(|| json!({ "official": true }));
        // 场景跟着已装的版本走：远端索引还没有的内置场景也要列出来
        out.push(json!({ "id": id, "version": version, "label": label, "cards": cards,
                         "official": src["official"].as_bool().unwrap_or(true), "repo": src["repo"], "recipes": recipe_index(id) }));
    }
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(out)
}

/// 首次启动（或内置包升版）种入平台和映射卡。用户删掉的平台不会被同一版本重新种回。
/// 返回新装 / 升级的卡对应的接口路径（pattern），启动时只对这些路径的历史原始记录重跑
pub fn seed(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let done: Obj = serde_json::from_str(&setting(db, "seeded_packs", "{}")).unwrap_or_default();
    let pinned = obj_setting(db, "pack_pinned");
    let mut n = vec![];
    for pack in PACKS {
        // 用户卸载过的内置包固定住，不随应用启动装回来（手动安装 / 更新时解除）
        if pinned.contains_key(pack.id) {
            continue;
        }
        let Some((plat, cards)) = parse_pack(pack) else { continue };
        let version = plat["version"].as_str().unwrap_or("0");
        let have = done.get(pack.id).and_then(Value::as_str);
        if have == Some(version) {
            // 同版本不重装（用户删的平台不种回），但接口标注每次启动按内置快照刷新，便宜且幂等
            sync_labels(db, &plat)?;
            continue;
        }
        // 用户从远端装了比内置更新的版本：不降级
        if have.and_then(semver).zip(semver(version)).is_some_and(|(h, b)| h > b) {
            continue;
        }
        let r = install_pack(db, &plat, &cards)?;
        for bad in r["invalid"].as_array().into_iter().flatten() {
            crate::elog!("[nuttle] 内置映射卡无效: {bad}");
        }
        n.extend(r["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from));
    }
    Ok(n)
}

/// 接口路径最后一段变成卡名：`/api/sns/web/v2/comment/page` → `comment-page` 太长时取末两段
fn slug(pattern: &str) -> String {
    let segs: Vec<&str> = pattern.split(['/', ':']).filter(|s| !s.is_empty()).collect();
    let tail = if segs.len() >= 2 { segs[segs.len() - 2..].join("-") } else { segs.join("-") };
    let s: String = tail.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "card".into() } else { s }
}

/// 把本机一条映射导出成可发布的映射卡 + 脱敏样本，落到 data/exports/mappings/<平台>/。
/// 样本取库里最近一条命中该映射的响应，期望产出用同一引擎对脱敏后的样本算出来。
pub fn export_mapping(app: &store::App, pattern: &str, platform: Option<&str>, entity: Option<&str>) -> Result<Value, String> {
    // 只读：取样要在原始记录里按路径 LIKE 找，用只读连接，不占全局库锁
    let db = app.reader().map_err(|e| e.to_string())?;
    let m = store::mapping_list(&db)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|m| m.get("pattern").and_then(Value::as_str) == Some(pattern))
        .ok_or_else(|| format!("没有 pattern 为 {pattern} 的映射，用 list_mappings 看有哪些"))?;
    let (p0, e0, card0, v0) = store::mapping_meta(&m);
    let platform = platform.filter(|s| !s.trim().is_empty()).map(str::trim).unwrap_or(&p0).to_lowercase();
    if platform == "local" || platform.is_empty() {
        return Err("这条映射没有平台归属，请传 platform（平台包目录名，如 xiaohongshu）".into());
    }
    let entity = entity.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string()).unwrap_or(e0);
    if entity.is_empty() {
        return Err("请传 entity（实体类型，如 comment / note / order）".into());
    }
    let name = card0.split_once('/').map(|(_, n)| n.to_string()).unwrap_or_else(|| slug(pattern));
    // 两者都要拼进导出路径：platform 来自 Agent 参数、name 来自卡 id，只收 [a-z0-9-]
    if !is_id(&platform) || !is_id(&name) {
        return Err(format!("platform / 卡名只能用小写字母、数字和 -（收到 {platform} / {name}）"));
    }
    let host = m.get("host").and_then(Value::as_str).unwrap_or("");
    let mut sql = "SELECT url, body FROM raw WHERE path LIKE ?1 ESCAPE '\\'".to_string();
    // 片段里的 `*` 是通配：每段各自转义，中间接 %
    let mut args = vec![pattern.split('*').map(store::like).collect::<Vec<_>>().join("")];
    if !host.is_empty() {
        sql += " AND host LIKE ?2 ESCAPE '\\'";
        args.push(store::like(host));
    }
    sql += " ORDER BY ts DESC LIMIT 1";
    let (url, body): (String, String) = db
        .query_row(&sql, rusqlite::params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| "库里没有命中这条映射的原始响应，先浏览一次让它被采到再导出".to_string())?;
    drop(db);
    let response: Value = serde_json::from_str(&body).map_err(|e| format!("原始响应不是 JSON: {e}"))?;
    let mut red = store::Redactor::default();
    let redacted = red.redact(&response, None);
    let (ctx_host, ctx_path) = store::split_url(&url);
    let mut ctx = Obj::new();
    ctx.insert("host".into(), json!(ctx_host));
    ctx.insert("path".into(), json!(ctx_path));
    // 查询参数也进上下文（模板 `$q.x` 要用），值换占位符：令牌之类不能随样本发出去
    let mut q = store::query_obj(url.split_once('?').map_or("", |(_, q)| q));
    q.as_object_mut().into_iter().flatten().for_each(|(_, v)| *v = json!("EXAMPLE"));
    ctx.insert("q".into(), q);
    let expected = store::config_extract_ctx(&m, &redacted, &ctx);
    if expected.is_empty() {
        return Err("脱敏后的样本提取不出实体，检查映射的 item_path / fields；如果 id 字段被脱敏了，请改成不脱敏的字段".into());
    }
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let version = if v0.is_empty() { "0.1.0".to_string() } else { v0 };
    let fields: Value = serde_json::from_str(&s("fields")).unwrap_or_else(|_| json!({}));
    let mut card = json!({
        "apiVersion": CARD_API_VERSION,
        "id": format!("{platform}/{name}"),
        "version": version,
        "platform": platform,
        "entity": entity,
        "match": { "host": host, "path": pattern },
        "item_path": s("item_path"),
        "fields": fields,
        "fixture": format!("{name}.fixture.json"),
        "verified": chrono::Local::now().format("%Y-%m-%d").to_string(),
    });
    if !s("note").is_empty() {
        card["note"] = json!(s("note"));
    }
    if host.is_empty() {
        card["match"].as_object_mut().map(|o| o.remove("host"));
    }
    let page = url.split(['?', '#']).next().unwrap_or("");
    let fixture = json!({ "source_url": page, "context": ctx, "response": redacted, "expected": expected });
    let dir = app.exports.join("mappings").join(&platform);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let card_path = dir.join(format!("{name}.json"));
    let fx_path = dir.join(format!("{name}.fixture.json"));
    std::fs::write(&card_path, serde_json::to_string_pretty(&card).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::write(&fx_path, serde_json::to_string_pretty(&fixture).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(json!({
        "card": card_path.to_string_lossy(),
        "fixture": fx_path.to_string_lossy(),
        "expected": expected.len(),
        "placeholders": red.placeholders(),
        "next": format!("检查样本脱敏是否到位（第三方内容也要换占位）。官方包：把两个文件提 PR 到 registry 仓库的 platforms/{platform}/mappings/；\
社区包：放进你自己的包仓库 mappings/，补 apiVersion 与 locales，跑 nuttle card lint 和 card replay 后发 Release（规则见 registry/SPEC.md）"),
    }))
}

fn recipe_title(md: &str) -> String {
    md.lines().next().unwrap_or("").trim_start_matches('#').trim().to_string()
}

/// 某个包的配方清单：id 形如 xiaohongshu/comment-insight。有英文版的带 locales.en.title（与 index.json 同形）
pub fn recipe_index(pack_id: &str) -> Vec<Value> {
    if pack_id == "nuttle" {
        return GENERIC.iter().map(|(n, md)| json!({ "id": format!("nuttle/{n}"), "title": recipe_title(md), "source": "bundled" })).collect();
    }
    PACKS
        .iter()
        .filter(|p| p.id == pack_id)
        .flat_map(|p| p.recipes.iter())
        .map(|(name, md, en)| {
            let mut r = json!({ "id": format!("{pack_id}/{name}"), "title": recipe_title(md), "source": "bundled" });
            if let Some(en) = en {
                r["locales"] = json!({ "en": { "title": recipe_title(en) } });
                r["title_en"] = json!(recipe_title(en));
            }
            r
        })
        .collect()
}

/// 配方 id 拆成 (平台, 配方名)，只放行能安全拼进路径的形态。
///
/// id 来自远端索引，是**不可信输入**，而它要被拼成 `<data>/recipes/<平台>/<名>.md`。
/// 只允许「恰好一个 `/`，两段各自非空且只含 `[A-Za-z0-9_-]`」——
/// 这样 `..`、绝对路径、盘符、UNC 全部进不来。
fn split_recipe_id(id: &str) -> Option<(&str, &str)> {
    let (pack, name) = id.split_once('/')?;
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (ok(pack) && ok(name)).then_some((pack, name))
}

/// 不属于某个平台的配方：id 是 `nuttle/<名>`，只有中文版（英文界面也回退中文）
const GENERIC: &[(&str, &str)] = &[("assess", include_str!("../../../registry/recipes/assess.md")), ("case", include_str!("../../../registry/recipes/case.md"))];

fn builtin_recipe(pack_id: &str, name: &str, en: bool) -> Option<&'static str> {
    if pack_id == "nuttle" {
        return GENERIC.iter().find(|(n, _)| *n == name).filter(|_| !en).map(|(_, md)| *md);
    }
    PACKS
        .iter()
        .find(|p| p.id == pack_id)
        .and_then(|p| p.recipes.iter().find(|(n, _, _)| *n == name))
        .and_then(|(_, zh, e)| if en { *e } else { Some(*zh) })
}

fn cache_dir(data: &Path, pack_id: &str) -> std::path::PathBuf {
    data.join("recipes").join(pack_id)
}

/// 远端包的配方正文落盘。装包时调用；下载失败的不写，装包照常成功。
/// 名字可以带 `.en` 后缀（英文版，落成 `<名>.en.md`）；去掉后缀的部分照常按配方 id 规则校验。
pub fn cache_recipes(data: &Path, pack_id: &str, recipes: &[(String, String)]) -> std::io::Result<usize> {
    if split_recipe_id(&format!("{pack_id}/x")).is_none() {
        return Ok(0); // 平台 id 本身不合法，不落盘
    }
    let dir = cache_dir(data, pack_id);
    std::fs::create_dir_all(&dir)?;
    let mut n = 0;
    for (name, md) in recipes {
        let base = name.strip_suffix(".en").unwrap_or(name);
        if split_recipe_id(&format!("{pack_id}/{base}")).is_none() || md.trim().is_empty() {
            continue;
        }
        std::fs::write(dir.join(format!("{name}.md")), md)?;
        n += 1;
    }
    Ok(n)
}

/// 缓存里还在叫 Agent 打标签的旧配方：标签只留收藏、tag_entity 已删。删掉回退内置的新版，远端包下次更新再缓存
pub fn drop_stale_recipes(data: &Path) {
    let files = std::fs::read_dir(data.join("recipes")).into_iter().flatten().flatten().flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten());
    for f in files {
        if std::fs::read_to_string(f.path()).is_ok_and(|s| s.contains("tag_entity(")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// 卸载包时连它的配方缓存一起删。内置快照的配方在 exe 里，删不掉也不需要删。
pub fn drop_cached_recipes(data: &Path, pack_id: &str) {
    if split_recipe_id(&format!("{pack_id}/x")).is_some() {
        let _ = std::fs::remove_dir_all(cache_dir(data, pack_id));
    }
}

/// 配方全文。**缓存优先于内置**：装了远端包说明用户主动选了远端版本（可能比内置的新）；
/// 缓存缺失或为空时回退内置，这样手工删了缓存内置包仍可用。
/// `en = true` 先找英文版（同样缓存优先），没有英文版就回退中文。
/// 返回 (标题, 正文, 来源, 语言)，来源是 `cached` 或 `bundled`，语言是 `en` 或 `zh`。
pub fn recipe(data: &Path, id: &str, en: bool) -> Option<(String, String, &'static str, &'static str)> {
    let (pack_id, name) = split_recipe_id(id)?;
    let one = |file: String, en: bool| {
        let cached = std::fs::read_to_string(cache_dir(data, pack_id).join(file)).ok().filter(|s| !s.trim().is_empty());
        match cached {
            Some(md) => Some((recipe_title(&md), md, "cached")),
            None => builtin_recipe(pack_id, name, en).map(|md| (recipe_title(md), md.to_string(), "bundled")),
        }
    };
    let en_hit = if en { one(format!("{name}.en.md"), true) } else { None };
    match en_hit {
        Some((t, md, s)) => Some((t, md, s, "en")),
        None => one(format!("{name}.md"), false).map(|(t, md, s)| (t, md, s, "zh")),
    }
}

/// 配方清单：内置 + 已缓存的远端配方，同 id 时缓存优先（与 `recipe()` 的优先级一致）。
pub fn all_recipes(data: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = PACKS.iter().map(|p| p.id).chain(["nuttle"]).flat_map(recipe_index).collect();
    // 扫缓存目录：<data>/recipes/<平台>/<名>.md
    let root = data.join("recipes");
    let packs = match std::fs::read_dir(&root) {
        Ok(d) => d,
        Err(_) => return out,
    };
    for pack in packs.filter_map(Result::ok) {
        let pack_id = pack.file_name().to_string_lossy().into_owned();
        let files = match std::fs::read_dir(pack.path()) {
            Ok(f) => f,
            Err(_) => continue,
        };
        for f in files.filter_map(Result::ok) {
            let fname = f.file_name().to_string_lossy().into_owned();
            let Some(name) = fname.strip_suffix(".md") else { continue };
            let id = format!("{pack_id}/{name}");
            if split_recipe_id(&id).is_none() {
                continue;
            }
            let Ok(md) = std::fs::read_to_string(f.path()) else { continue };
            if md.trim().is_empty() {
                continue;
            }
            let mut entry = json!({ "id": id, "title": recipe_title(&md), "source": "cached" });
            let en = std::fs::read_to_string(pack.path().join(format!("{name}.en.md"))).ok().filter(|s| !s.trim().is_empty());
            if let Some(t) = en.map(|e| recipe_title(&e)).or_else(|| builtin_recipe(&pack_id, name, true).map(recipe_title)) {
                entry["title_en"] = json!(t);
            }
            match out.iter().position(|r| r["id"] == id.as_str()) {
                Some(i) => out[i] = entry, // 缓存覆盖内置的同 id
                None => out.push(entry),
            }
        }
    }
    out
}

fn read_json(path: &Path, what: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读不到{what} {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{what}不是合法 JSON {}: {e}", path.display()))
}

/// `nuttle --check 卡.json`：用运行时同一份提取引擎跑样本，比对 expected。
/// `update = true` 时把当前产出写回样本的 expected（维护者更新卡后用）。
pub fn check(card_path: &str, update: bool) -> Result<String, String> {
    let path = Path::new(card_path);
    let card = read_json(path, "映射卡")?;
    let mapping = card_to_mapping(&card)?;
    let id = card["id"].as_str().unwrap_or(card_path);
    let fx_name = card["fixture"].as_str().ok_or_else(|| format!("{id}: 没有 fixture 字段，无法校验"))?;
    let fx_path = path.parent().unwrap_or(Path::new(".")).join(fx_name);
    let mut fx = read_json(&fx_path, "样本")?;
    let response = fx.get("response").ok_or_else(|| format!("{id}: 样本缺少 response"))?;
    let ctx: Obj = fx.get("context").and_then(Value::as_object).cloned().unwrap_or_default();
    let produced = store::config_extract_ctx(&mapping, response, &ctx);
    let produced_v = Value::Array(produced.iter().cloned().map(Value::Object).collect());
    if update {
        fx["expected"] = produced_v;
        let text = serde_json::to_string_pretty(&fx).map_err(|e| e.to_string())?;
        std::fs::write(&fx_path, text).map_err(|e| format!("写不了样本 {}: {e}", fx_path.display()))?;
        return Ok(format!("UPDATED  {id}  产出 {} 条 → {}", produced.len(), fx_path.display()));
    }
    let expected = fx.get("expected").and_then(Value::as_array).cloned().unwrap_or_default();
    if expected.is_empty() {
        return Err(format!("{id}: 样本没有 expected，先用 --update 生成"));
    }
    if produced.len() != expected.len() {
        return Err(format!("{id}: 产出 {} 条，期望 {} 条", produced.len(), expected.len()));
    }
    let mut diffs = vec![];
    for (i, (p, e)) in produced.iter().zip(&expected).enumerate() {
        let Some(eo) = e.as_object() else { continue };
        for (k, ev) in eo {
            if p.get(k) != Some(ev) {
                diffs.push(format!("#{i} {k}: 期望 {ev} 实际 {}", p.get(k).unwrap_or(&Value::Null)));
            }
        }
        for k in p.keys().filter(|k| !eo.contains_key(*k)) {
            diffs.push(format!("#{i} 多出字段 {k}"));
        }
        if diffs.len() >= 8 {
            break;
        }
    }
    if diffs.is_empty() {
        Ok(format!("OK  {id}  {} 条实体与样本一致", produced.len()))
    } else {
        Err(format!("{id}: {} 处差异\n  {}", diffs.len(), diffs.join("\n  ")))
    }
}


// ---------------------------------------------------------------------------
// 卡的命令行工具：card new / lint / replay（规则与 registry/SPEC.md、scripts/discover.py 一致）
// ---------------------------------------------------------------------------

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn semver(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.split('.').map(|p| p.parse::<u64>().ok());
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(v)
}

fn is_semver(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn is_host(s: &str) -> bool {
    let bare = s.strip_prefix("*.").unwrap_or(s);
    bare.contains('.') && bare.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// 生成一个社区平台包仓库的骨架。目标目录必须不存在或为空，避免覆盖别人的文件
pub fn scaffold_pack(dir: &Path, id: &str, host: &str, label: &str) -> Result<Vec<String>, String> {
    if !is_id(id) {
        return Err(format!("包 id 只能用小写字母、数字和短横线：{id}"));
    }
    if !is_host(host) {
        return Err(format!("域名不合法：{host}（例如 shop.example.com，或 *.example.com 匹配所有子域）"));
    }
    if dir.exists() && std::fs::read_dir(dir).map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("目录 {} 不是空的，换一个新目录", dir.display()));
    }
    let label = if label.is_empty() { id } else { label };
    let platform = json!({
        "apiVersion": CARD_API_VERSION, "id": id, "version": "0.1.0", "label": label,
        "locales": { "zh": { "name": label }, "en": { "name": label } },
        "hosts": [host], "endpoints": [], "notes": ""
    });
    let readme = format!(
        "# {label}\n\nNuttle platform pack for `{host}`. Spec: https://github.com/shiyue1250/nuttle-registry/blob/main/SPEC.md\n\n\
## Add a card / 添加映射卡\n\n\
Browse the site with Nuttle running, then ask your agent to `add_mapping` for the endpoint and `export_mapping` it;\n\
copy the card and its fixture into `mappings/`. Redact third-party content in the fixture.\n\
用 Nuttle 正常浏览这个网站，让 Agent 用 `add_mapping` 登记接口、`export_mapping` 导出，把卡和样本放进 `mappings/`，样本里的第三方内容要脱敏。\n\n\
## Check before release / 发布前检查\n\n```bash\nnuttle card lint .\nnuttle card replay .\n```\n\n\
## Publish / 发布\n\n\
1. Add the GitHub topic `nuttle-pack` to this repository. / 给仓库加标签 `nuttle-pack`。\n\
2. Bump `version` in `platform.json`, commit, then create a GitHub Release tagged `v<version>`. / 改版本号、提交，发布标签为 `v<版本>` 的正式 Release。\n\
3. The registry discovers new releases daily. / registry 每天自动收录。\n"
    );
    let files: [(&str, String); 3] = [
        ("platform.json", serde_json::to_string_pretty(&platform).map_err(|e| e.to_string())? + "\n"),
        ("README.md", readme),
        (".gitignore", "*.log\n.DS_Store\nThumbs.db\n".to_string()),
    ];
    std::fs::create_dir_all(dir.join("mappings")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("recipes")).map_err(|e| e.to_string())?;
    let mut written = vec![];
    for (name, body) in files {
        std::fs::write(dir.join(name), body).map_err(|e| format!("写不了 {name}: {e}"))?;
        written.push(name.to_string());
    }
    for keep in ["mappings/.gitkeep", "recipes/.gitkeep"] {
        std::fs::write(dir.join(keep), "").map_err(|e| e.to_string())?;
        written.push(keep.to_string());
    }
    Ok(written)
}

/// 静态检查一个平台包目录：返回 (错误, 警告)。有错误就不能发布；警告只提示
pub fn lint_pack(dir: &Path) -> (Vec<String>, Vec<String>) {
    let (mut errs, mut warns) = (vec![], vec![]);
    let plat = match read_json(&dir.join("platform.json"), "platform.json") {
        Ok(v) => v,
        Err(e) => return (vec![e], warns),
    };
    let pid = plat["id"].as_str().unwrap_or("");
    if plat.get("apiVersion").and_then(Value::as_i64) != Some(CARD_API_VERSION) {
        errs.push("platform.json：必须写明 \"apiVersion\": 1".into());
    }
    if !is_id(pid) {
        errs.push(format!("platform.json：id 只能用小写字母、数字和短横线，现在是 {pid:?}"));
    }
    if !plat["version"].as_str().is_some_and(is_semver) {
        errs.push(format!("platform.json：version 必须形如 1.2.0，现在是 {}", plat["version"]));
    }
    if plat["label"].as_str().unwrap_or("").is_empty() {
        errs.push("platform.json：缺少 label".into());
    }
    let hosts: Vec<&str> = plat["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if hosts.is_empty() {
        // 数据全部经插件交回合成地址（/nuttle/…）的包可以不登记域名，如 X；其余的包要有域名浏览器插件才会采
        warns.push("platform.json：hosts 为空——只有数据全部来自插件交回的 /nuttle/… 地址时才这样写".into());
    }
    for h in hosts.iter().filter(|h| !is_host(h)) {
        errs.push(format!("platform.json：域名不合法 {h}"));
    }
    if PACKS.iter().any(|p| p.id == pid) {
        errs.push(format!("platform.json：id {pid} 与官方包重名，社区包不能使用"));
    }
    if plat["locales"]["en"]["name"].as_str().is_none() {
        warns.push("platform.json：没有英文名称 locales.en.name，海外用户看到的是 label".into());
    }

    let mut cards = 0;
    let entries = std::fs::read_dir(dir.join("mappings")).map(|r| r.filter_map(Result::ok).collect::<Vec<_>>()).unwrap_or_default();
    let mut names: Vec<String> = entries.iter().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    for name in names.iter().filter(|n| n.ends_with(".json") && !n.ends_with(".fixture.json")) {
        cards += 1;
        let path = dir.join("mappings").join(name);
        let card = match read_json(&path, "映射卡") {
            Ok(v) => v,
            Err(e) => {
                errs.push(e);
                continue;
            }
        };
        if let Err(e) = validate_card(&card) {
            errs.push(format!("{name}：{e}"));
        }
        if card.get("apiVersion").and_then(Value::as_i64) != Some(CARD_API_VERSION) {
            errs.push(format!("{name}：社区包的卡必须写明 \"apiVersion\": 1"));
        }
        if card["platform"].as_str() != Some(pid) {
            errs.push(format!("{name}：platform 必须是 {pid}"));
        }
        match card["fixture"].as_str() {
            None => errs.push(format!("{name}：缺少 fixture（样本文件名），没有样本的卡不能发布")),
            Some(fx) if !names.iter().any(|n| n == fx) => errs.push(format!("{name}：样本文件 mappings/{fx} 不存在")),
            Some(fx) => {
                if let Ok(text) = std::fs::read_to_string(dir.join("mappings").join(fx)) {
                    let lower = text.to_lowercase();
                    // 只做提示：规范第 3 条要求样本不含凭证，命中关键词不一定就是凭证
                    for kw in ["cookie", "authorization", "set-cookie", "bearer "] {
                        if lower.contains(kw) {
                            warns.push(format!("{fx}：出现 {kw:?}，确认样本里没有凭证"));
                        }
                    }
                }
            }
        }
        if card["locales"]["en"]["name"].as_str().is_none() {
            warns.push(format!("{name}：没有英文名称 locales.en.name"));
        }
    }
    if cards == 0 {
        warns.push("mappings/ 里还没有映射卡：发布后只会开启域名".into());
    }
    if let Ok(rd) = std::fs::read_dir(dir.join("recipes")) {
        for e in rd.filter_map(Result::ok) {
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".md") && std::fs::read_to_string(e.path()).unwrap_or_default().lines().next().unwrap_or("").trim().is_empty() {
                errs.push(format!("recipes/{n}：第一行必须是标题"));
            }
        }
    }
    (errs, warns)
}

/// 平台包目录里的全部卡（不含样本）；也接受直接给的卡文件
pub fn card_files(target: &Path) -> Vec<std::path::PathBuf> {
    if target.is_file() {
        return vec![target.to_path_buf()];
    }
    let mut v: Vec<_> = std::fs::read_dir(target.join("mappings"))
        .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    v.retain(|p: &std::path::PathBuf| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        n.ends_with(".json") && !n.ends_with(".fixture.json")
    });
    v.sort();
    v
}

#[cfg(test)]
mod tests {

    /// 应用自带的每个平台包都要有平台认领，否则装上后掉进「设置 → 语言与维护 → 高级接口 → 清单外的插件」
    /// （——生财有术 scys 漏登）
    #[test]
    fn every_bundled_pack_has_a_platform() {
        let cat = super::bundled_catalog();
        let used: Vec<String> = cat.as_array().into_iter().flatten()
            .flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default())
            .flat_map(|part| part["packs"].as_array().cloned().unwrap_or_default())
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
        let orphan: Vec<&str> = super::PACKS.iter().map(|p| p.id).filter(|id| !used.iter().any(|u| u == id)).collect();
        assert!(orphan.is_empty(), "这些自带平台包没有平台认领，会掉进「清单外的插件」：{orphan:?}");
    }

    #[test]
    fn every_registry_card_is_bundled() {
        // 新卡只放进 registry/ 而忘了登记进 PACKS，程序里就没有这张卡（搜索结果卡漏过一次）
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../registry/platforms");
        let bundled: Vec<String> = PACKS.iter().flat_map(|p| p.cards.iter().filter_map(|(c, _)| serde_json::from_str::<Value>(c).ok()?["id"].as_str().map(String::from))).collect();
        // 官方接入示例包只放公开 registry、不内置：内置包的域名会种进新库默认采集；示例是给开发者与 Agent 照着改的模板，应用里不列出
        const EXAMPLES: &[&str] = &["douban"];
        for pack in std::fs::read_dir(&root).unwrap().filter_map(Result::ok).filter(|p| !EXAMPLES.contains(&p.file_name().to_string_lossy().as_ref())) {
            let Ok(cards) = std::fs::read_dir(pack.path().join("mappings")) else { continue };
            for f in cards.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json") && !p.to_string_lossy().ends_with(".fixture.json")) {
                let id = serde_json::from_str::<Value>(&std::fs::read_to_string(&f).unwrap()).unwrap()["id"].as_str().unwrap().to_string();
                assert!(bundled.contains(&id), "{} 没有登记进 PACKS", f.display());
            }
        }
    }

    use super::*;

    #[test]
    fn comments_attach_to_note_whichever_card_wrote_it() {
        let ids = |p: &str| child_cards(p).iter().map(|c| c["id"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        assert!(ids("xiaohongshu/note").contains(&"xiaohongshu/comment-page".to_string()));
        assert_eq!(ids("xiaohongshu/note-detail"), ids("xiaohongshu/note"), "直接打开的笔记也挂得上评论");
    }

    #[test]
    fn bundled_packs_pass_their_fixtures() {
        for pack in PACKS {
            let plat: Value = serde_json::from_str(pack.platform).expect(pack.id);
            // 没登记域名的包，数据只能来自插件交回的 /nuttle/… 地址
            let plugin_only = !pack.cards.is_empty()
                && pack.cards.iter().all(|(c, _)| serde_json::from_str::<Value>(c).is_ok_and(|v| v["match"]["path"].as_str().is_some_and(|p| p.starts_with("/nuttle/"))));
            // 声明了 http 连接器的包，数据由连接器取回入库，不用登记浏览器域名
            let connector = plat["connector"]["kind"] == "http";
            // 数据经外部 MCP 服务进来的包：原始记录 mcp://<包 id>/<工具>，卡按主机 = 包 id 认
            let mcp = !pack.cards.is_empty() && pack.cards.iter().all(|(c, _)| serde_json::from_str::<Value>(c).is_ok_and(|v| v["match"]["host"] == pack.id));
            assert!(plat["hosts"].as_array().is_some_and(|h| !h.is_empty()) || plugin_only || connector || mcp, "{} 没有 hosts", pack.id);
            for (c, f) in pack.cards {
                let card: Value = serde_json::from_str(c).unwrap();
                assert_eq!(card["platform"], pack.id);
                let m = card_to_mapping(&card).unwrap();
                let fx: Value = serde_json::from_str(f.expect("内置卡必须带样本")).unwrap();
                let ctx: Obj = fx.get("context").and_then(Value::as_object).cloned().unwrap_or_default();
                let produced: Vec<Value> = store::config_extract_ctx(&m, &fx["response"], &ctx).into_iter().map(Value::Object).collect();
                assert!(!produced.is_empty(), "{} 样本产出为空", card["id"]);
                assert_eq!(Value::Array(produced), fx["expected"], "{} 与样本期望不一致", card["id"]);
            }
        }
    }

    #[test]
    fn seeds_fresh_db_and_extracts_with_host_filter() {
        let dir = std::env::temp_dir().join(format!("ld-seed-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok(); // Windows 会复用进程号：上次留下的库不能当新库
        let app = store::open(dir.clone()).unwrap();
        let db = app.db();
        let mappings = store::mapping_list(&db).unwrap();
        let bundled: usize = PACKS.iter().map(|p| p.cards.len()).sum();
        assert_eq!(mappings.len(), bundled, "内置的卡都要种进去");
        assert!(mappings.iter().all(|m| m["origin"].as_str().unwrap().starts_with("market:")));
        let platforms = store::platform_list(&db).unwrap();
        let initial_hosts = platforms.len();
        assert!(platforms.iter().any(|p| p["host"] == "live.work.weixin.qq.com"), "微信小程序的直播域名应种入");
        assert!(platforms.iter().any(|p| p["host"] == "keepa.com"));
        // 再开一次不重复种，也不会把用户删掉的平台种回来
        db.execute("DELETE FROM platforms WHERE host='keepa.com'", []).unwrap();
        drop(db);
        let app2 = store::open(dir.clone()).unwrap();
        let db = app2.db();
        assert_eq!(store::platform_list(&db).unwrap().len(), initial_hosts - 1, "重启不重新种入用户删掉的域名");
        // 同路径不同域名不命中，域名对了才解析
        let body = json!({"data":{"comments":[{"id":"c1","note_id":"n","content":"hi","like_count":"3",
                          "create_time":1789000000000i64,"user_info":{"user_id":"u","nickname":"k"}}]}});
        let miss = store::extract(&db, "other.example", "/api/sns/web/v2/comment/page", &body);
        assert!(miss.items.is_empty());
        let hit = store::extract(&db, "edith.xiaohongshu.com", "/api/sns/web/v2/comment/page", &body);
        assert_eq!((hit.items.len(), hit.source.as_str(), hit.kind.as_str()), (1, "/api/sns/web/v2/comment/page", "record"));
        assert_eq!((hit.platform.as_str(), hit.entity.as_str(), hit.card.as_str()), ("xiaohongshu", "comment", "xiaohongshu/comment-page"));
        assert_eq!(hit.items[0]["create_time"], json!(1789000000.0));
        // 落成实体后按平台 / 类型查得到
        store::store(&db, &hit).unwrap();
        let ents = store::query_entities(&db, "xiaohongshu", "comment", "", "", "", "", true, 10, 0).unwrap();
        assert_eq!(ents.len(), 1);
        assert_eq!(ents[0]["fields"]["nickname"], json!("k"));
        assert_eq!(ents[0]["card"], json!("xiaohongshu/comment-page"));
        // 收藏（标签只留收藏）：只能收藏，按收藏能查回来，取消后就没了
        let e = |db: &rusqlite::Connection, tag: &str| store::query_entities(db, "", "", "", "", tag, "", true, 10, 0).unwrap().len();
        assert!(store::tag_entity(&db, "xiaohongshu", "comment", "c1", "收藏", "吐槽发货慢").is_ok());
        assert!(store::tag_entity(&db, "xiaohongshu", "comment", "c1", "需求池", "").is_err(), "只能收藏");
        assert!(store::tag_entity(&db, "xiaohongshu", "comment", "nope", "收藏", "").is_err(), "实体不存在要报错");
        assert_eq!((e(&db, "收藏"), e(&db, "-")), (1, 0));
        let tags = store::query_entities(&db, "xiaohongshu", "comment", "", "", "", "", true, 10, 0).unwrap()[0]["tags"].clone();
        assert_eq!((tags[0]["tag"].as_str(), tags[0]["note"].as_str(), tags[0]["by"].as_str()), (Some("收藏"), Some("吐槽发货慢"), Some("human")));
        assert_eq!(store::untag_entity(&db, "xiaohongshu", "comment", "c1", "收藏").unwrap(), 1);
        assert_eq!(e(&db, "-"), 1);
        // 市场：fork 的卡在更新时被跳过；卸载删卡不删实体
        db.execute("UPDATE mappings SET origin='forked:' || origin WHERE pattern='/api/sns/web/v2/comment/page'", []).unwrap();
        let r = install_bundled(&db, "xiaohongshu").unwrap().unwrap();
        assert_eq!(r["skipped_forked"][0], "xiaohongshu/comment-page");
        let inst = installed(&db).unwrap();
        let xhs = inst.iter().find(|p| p["id"] == "xiaohongshu").unwrap();
        let card = |id: &str| xhs["cards"].as_array().unwrap().iter().find(|c| c["id"] == id).cloned().unwrap();
        assert_eq!(card("xiaohongshu/comment-page")["forked"], true);
        assert_eq!(card("xiaohongshu/note")["forked"], false, "同包里没改过的卡照常更新");
        let r = uninstall_pack(&db, "amazon").unwrap();
        assert_eq!(r["removed_cards"], 2, "变体卡 + 商品卡");
        assert_eq!(store::query_entities(&db, "xiaohongshu", "comment", "", "", "", "", true, 10, 0).unwrap().len(), 1);
        assert!(installed(&db).unwrap().iter().all(|p| p["id"] != "amazon"));
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn redaction_keeps_ids_and_masks_accounts() {
        let mut r = store::Redactor::default();
        let v = json!({"id":"abc123","user_info":{"user_id":"u-9","nickname":"张三"},"content":"这是一条超过二十个字的评论内容用来测试截断是否生效",
                       "like_count":"12","liked":false,"sub":[{"user_info":{"user_id":"u-9"}}]});
        let out = r.redact(&v, None);
        assert_eq!(out["id"], "abc123");
        assert_eq!(out["user_info"]["user_id"], "user_1");
        assert_eq!(out["user_info"]["nickname"], "nick_1");
        assert_eq!(out["sub"][0]["user_info"]["user_id"], "user_1", "同值同占位");
        assert_eq!(out["like_count"], "12");
        assert_eq!(out["liked"], false);
        assert_eq!(out["content"].as_str().unwrap().chars().count(), 21);
        assert_eq!(r.placeholders(), 2);
        assert_eq!(slug("/api/sns/web/v2/comment/page"), "comment-page");
        assert_eq!(slug("/_dom/a-state:desktop-twister-sort-filter-data"), "a-state-desktop-twister-sort-filter-data");
    }

    #[test]
    fn stale_after_three_empty_hits_and_export_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ld-stale-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok(); // Windows 会复用进程号：上次留下的库不能当新库
        let app = store::open(dir.clone()).unwrap();
        let db = app.db();
        let empty = json!({"data":{"comments":[]}});
        let one = json!({"data":{"comments":[{"id":"c9","note_id":"n","content":"x","user_info":{"user_id":"u","nickname":"k"}}]}});
        let status = |db: &rusqlite::Connection| -> String {
            db.query_row("SELECT COALESCE(status,'') FROM mappings WHERE pattern='/api/sns/web/v2/comment/page'", [], |r| r.get(0)).unwrap()
        };
        for _ in 0..2 {
            let hit = store::extract(&db, "edith.xiaohongshu.com", "/api/sns/web/v2/comment/page", &empty);
            store::store(&db, &hit).unwrap();
        }
        assert_eq!(status(&db), "ok", "两次空命中还不算失效");
        let hit = store::extract(&db, "edith.xiaohongshu.com", "/api/sns/web/v2/comment/page", &empty);
        store::store(&db, &hit).unwrap();
        assert_eq!(status(&db), "stale");
        let hit = store::extract(&db, "edith.xiaohongshu.com", "/api/sns/web/v2/comment/page", &one);
        store::store(&db, &hit).unwrap();
        assert_eq!(status(&db), "ok", "提出来一条就恢复");
        let _ = store::query_entities(&db, "", "", "", "", "", "", true, 1, 0).unwrap();
        let (hits, produced): (i64, i64) = db
            .query_row("SELECT hits, produced FROM mappings WHERE pattern='/api/sns/web/v2/comment/page'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((hits, produced), (4, 1));
        // 导出：库里要有一条命中的原始响应
        db.execute(
            "INSERT INTO raw (ts,source,host,path,url,body) VALUES (1,'t','edith.xiaohongshu.com','/api/sns/web/v2/comment/page','https://edith.xiaohongshu.com/api/sns/web/v2/comment/page?tok=1',?1)",
            [one.to_string()],
        )
        .unwrap();
        drop(db);
        let r = export_mapping(&app, "/api/sns/web/v2/comment/page", None, None).unwrap();
        assert_eq!(r["expected"], 1);
        let card_path = r["card"].as_str().unwrap().to_string();
        assert!(card_path.ends_with("comment-page.json"));
        let card: Value = serde_json::from_str(&std::fs::read_to_string(&card_path).unwrap()).unwrap();
        assert_eq!(card["id"], "xiaohongshu/comment-page");
        assert_eq!(card["entity"], "comment");
        // 导出的卡能被 --check 原样校验通过
        assert!(check(&card_path, false).unwrap().starts_with("OK"));
        let fx: Value = serde_json::from_str(&std::fs::read_to_string(r["fixture"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(fx["response"]["data"]["comments"][0]["user_info"]["user_id"], "user_1");
        assert_eq!(fx["source_url"], "https://edith.xiaohongshu.com/api/sns/web/v2/comment/page");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// TC-MKT-19：配方 id 来自远端索引，拼路径前必须挡住穿越
    #[test]
    fn recipe_id_rejects_path_traversal() {
        for bad in [
            "../../etc/passwd",
            "amazon/../../secret",
            "../x",
            "/abs/x",
            "C:/x",
            "C:\\x",
            "a/b/c",       // 多于一个 /
            "nopack",      // 没有 /
            "/x",          // 平台段空
            "amazon/",     // 名字段空
            "",
            "amazon/a b",  // 空格
            "amazon/a.md", // 点号（会拼出 a.md.md，且点号是穿越的原料）
            "amazon/a\\b",
        ] {
            assert!(split_recipe_id(bad).is_none(), "应当拒绝: {bad:?}");
        }
        assert_eq!(split_recipe_id("amazon/variation-compare"), Some(("amazon", "variation-compare")));
        assert_eq!(split_recipe_id("a_b/c-1"), Some(("a_b", "c-1")));
    }

    /// TC-MKT-20 / 21 / 22：缓存优先、回退内置、清单合并、卸载删缓存
    #[test]
    fn cached_recipes_win_and_merge_and_drop() {
        let data = std::env::temp_dir().join(format!("rc_cache_{}_{}", std::process::id(), now()));
        std::fs::remove_dir_all(&data).ok();

        // 没有缓存时读到的是内置那份
        let (_, md, src, _) = recipe(&data, "xiaohongshu/comment-insight", false).unwrap();
        assert_eq!(src, "bundled");
        assert!(md.contains("wait_for_capture"));

        // 缓存覆盖内置的同 id
        let n = cache_recipes(
            &data,
            "xiaohongshu",
            &[("comment-insight".into(), "# 缓存版标题\n\n缓存正文".into())],
        )
        .unwrap();
        assert_eq!(n, 1);
        let (title, md, src, _) = recipe(&data, "xiaohongshu/comment-insight", false).unwrap();
        assert_eq!((title.as_str(), src), ("缓存版标题", "cached"));
        assert!(md.contains("缓存正文"));

        // 内置里没有的配方，缓存后也能读到，且出现在清单里
        cache_recipes(&data, "keepa", &[("only-cached".into(), "# 只有缓存\n正文".into())]).unwrap();
        let (_, _, src, _) = recipe(&data, "keepa/only-cached", false).unwrap();
        assert_eq!(src, "cached");
        let all = all_recipes(&data);
        assert!(all.iter().any(|r| r["id"] == "keepa/only-cached" && r["source"] == "cached"), "{all:?}");
        // 两个来源都要带 source，别让内置那条是 null（清单是给 Agent 看的，缺字段它没法判断）
        assert!(all.iter().all(|r| r["source"] == "cached" || r["source"] == "bundled"), "{all:?}");
        assert!(all.iter().any(|r| r["id"] == "amazon/variation-compare" && r["source"] == "bundled"), "{all:?}");
        // 同 id 只出现一次，且是缓存那条
        let hits: Vec<&Value> = all.iter().filter(|r| r["id"] == "xiaohongshu/comment-insight").collect();
        assert_eq!(hits.len(), 1, "同 id 不该重复列出: {hits:?}");
        assert_eq!(hits[0]["title"], "缓存版标题");

        // 空文件不算有效缓存，回退内置
        std::fs::write(data.join("recipes").join("xiaohongshu").join("comment-insight.md"), "   \n").unwrap();
        assert_eq!(recipe(&data, "xiaohongshu/comment-insight", false).unwrap().2, "bundled");

        // 非法 id 不落盘
        assert_eq!(cache_recipes(&data, "keepa", &[("../evil".into(), "x".into())]).unwrap(), 0);
        assert!(!data.join("recipes").join("evil.md").exists());
        assert!(!data.join("evil.md").exists());

        // 卸载删缓存；内置的仍在
        drop_cached_recipes(&data, "keepa");
        assert!(recipe(&data, "keepa/only-cached", false).is_none());
        drop_cached_recipes(&data, "xiaohongshu");
        assert_eq!(recipe(&data, "xiaohongshu/comment-insight", false).unwrap().2, "bundled");

        std::fs::remove_dir_all(&data).ok();
    }

    /// 英文版优先、缺了回退中文、缓存的英文版优先于内置、带 .en 的非法名照样拒
    #[test]
    fn english_recipes_fall_back_to_chinese() {
        let data = std::env::temp_dir().join(format!("rc_en_{}_{}", std::process::id(), now()));
        std::fs::remove_dir_all(&data).ok();
        let (title, md, src, lang) = recipe(&data, "xiaohongshu/comment-insight", true).unwrap();
        assert_eq!((title.as_str(), src, lang), ("Xiaohongshu comment insights", "bundled", "en"));
        assert!(md.contains("wait_for_capture"));
        assert_eq!(recipe(&data, "xiaohongshu/comment-insight", false).unwrap().3, "zh");
        // 只有中文的配方：要英文也给中文
        cache_recipes(&data, "keepa", &[("zh-only".into(), "# 只有中文
正文".into())]).unwrap();
        assert_eq!(recipe(&data, "keepa/zh-only", true).unwrap().3, "zh");
        // 缓存的英文版优先于内置
        cache_recipes(&data, "xiaohongshu", &[("comment-insight.en".into(), "# Cached EN
body".into())]).unwrap();
        let (title, _, src, lang) = recipe(&data, "xiaohongshu/comment-insight", true).unwrap();
        assert_eq!((title.as_str(), src, lang), ("Cached EN", "cached", "en"));
        // 清单带英文标题；英文版文件不会被当成独立配方
        let all = all_recipes(&data);
        assert!(all.iter().any(|r| r["id"] == "amazon/variation-compare" && r["title_en"] == "Amazon variation comparison"), "{all:?}");
        assert!(!all.iter().any(|r| r["id"].as_str().is_some_and(|i| i.ends_with(".en"))), "{all:?}");
        assert_eq!(cache_recipes(&data, "keepa", &[("../evil.en".into(), "x".into())]).unwrap(), 0);
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn recipes_are_bundled_and_readable() {
        let empty = std::env::temp_dir().join(format!("rc_none_{}_{}", std::process::id(), now()));
        let all = all_recipes(&empty);
        assert!(all.iter().any(|r| r["id"] == "xiaohongshu/comment-insight"), "{all:?}");
        let (title, md, src, _) = recipe(&empty, "xiaohongshu/comment-insight", false).unwrap();
        assert_eq!((title.as_str(), src), ("小红书评论洞察", "bundled"));
        assert!(md.contains("wait_for_capture") && !md.contains("tag_entity"), "Agent 不再打标签");
        assert!(recipe(&empty, "nope/x", false).is_none());
        // 不属于平台的配方：在清单里，英文界面回退中文
        assert!(all.iter().any(|r| r["id"] == "nuttle/assess") && all.iter().any(|r| r["id"] == "nuttle/case"));
        let (t, md, _, lang) = recipe(&empty, "nuttle/assess", true).unwrap();
        assert!(t == "需求评估" && lang == "zh" && md.contains("submit_assessment") && md.contains("有前提"));
        // $path 上下文变量：Amazon 变体要带上来自哪个商品页
        let card: Value = serde_json::from_str(PACKS.iter().find(|p| p.id == "amazon").unwrap().cards[0].0).unwrap();
        let m = card_to_mapping(&card).unwrap();
        let mut ctx = Obj::new();
        ctx.insert("path".into(), json!("/dp/B0DJH4J6TV/_dom/a-state:desktop-twister-sort-filter-data"));
        let data = json!({"sortedDimValuesForAllDims": {"color_name": [{"defaultAsin": "B1", "dimensionValueDisplayText": "Red", "dimensionValueState": "AVAILABLE"}]}});
        let out = store::config_extract_ctx(&m, &data, &ctx);
        assert_eq!(out[0]["page_path"], "/dp/B0DJH4J6TV/_dom/a-state:desktop-twister-sort-filter-data");
        assert_eq!(store::config_extract(&m, &data)[0]["page_path"], Value::Null, "没有上下文时为空，不报错");
    }

    #[test]
    fn api_version_must_be_one_or_absent() {
        let mut card: Value = serde_json::from_str(PACKS.iter().find(|p| !p.cards.is_empty()).unwrap().cards[0].0).unwrap();
        card.as_object_mut().unwrap().remove("apiVersion");
        assert!(validate_card(&card).is_ok(), "不写 apiVersion 视为 1");
        card["apiVersion"] = json!(1);
        assert!(validate_card(&card).is_ok());
        card["apiVersion"] = json!(2);
        assert!(validate_card(&card).unwrap_err().contains("apiVersion"));
        card["apiVersion"] = json!("1");
        assert!(validate_card(&card).is_err(), "字符串 \"1\" 不算");
    }

    #[test]
    fn community_pack_uses_its_own_base_and_cannot_take_official_ids() {
        let reg = "https://raw.githubusercontent.com/x/registry/main";
        let community = json!({ "id": "acme", "base": "https://cdn.jsdelivr.net/gh/a/b@v1.0.0" });
        assert_eq!(pack_base(&community, reg), "https://cdn.jsdelivr.net/gh/a/b@v1.0.0");
        assert_eq!(pack_base(&json!({ "id": "amazon" }), reg), reg, "官方包没有 base，用 registry");
        assert_eq!(pack_base(&json!({ "base": "http://evil/x" }), reg), reg, "非 https 的 base 不认");
        let ids = official_ids(&json!({ "packs": [{ "id": "newofficial" }] }));
        assert!(ids.contains(&"amazon".to_string()) && ids.contains(&"newofficial".to_string()));
    }

    #[test]
    fn card_cli_scaffold_lints_clean_and_lint_catches_problems() {
        let dir = std::env::temp_dir().join(format!("dbcard_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        scaffold_pack(&dir, "acme-shop", "*.acme.test", "Acme").unwrap();
        let (errs, warns) = lint_pack(&dir);
        assert!(errs.is_empty(), "骨架必须直接通过 lint：{errs:?}");
        assert!(warns.iter().any(|w| w.contains("还没有映射卡")));
        assert!(scaffold_pack(&dir, "acme-shop", "*.acme.test", "").unwrap_err().contains("不是空的"), "非空目录不覆盖");

        // 放一张没写 apiVersion、样本缺失的卡，再把包 id 改成官方的
        let card = json!({ "id": "acme-shop/list", "version": "1.0.0", "platform": "acme-shop", "entity": "item",
                           "match": { "path": "/api/list" }, "item_path": "data", "fields": { "id": "id" }, "fixture": "list.fixture.json" });
        std::fs::write(dir.join("mappings/list.json"), card.to_string()).unwrap();
        let (errs, _) = lint_pack(&dir);
        assert!(errs.iter().any(|e| e.contains("必须写明 \"apiVersion\": 1")), "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("不存在")), "{errs:?}");
        let mut plat: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("platform.json")).unwrap()).unwrap();
        plat["id"] = json!("amazon");
        std::fs::write(dir.join("platform.json"), plat.to_string()).unwrap();
        assert!(lint_pack(&dir).0.iter().any(|e| e.contains("与官方包重名")));
        assert_eq!(card_files(&dir).len(), 1, "replay 只取卡，不取样本");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_card_without_id_field() {
        let bad = json!({"id":"a/b","version":"0.1.0","platform":"a","entity":"x",
                         "match":{"path":"/p"},"item_path":"","fields":{"title":"t"}});
        assert!(card_to_mapping(&bad).unwrap_err().contains("id"));
        let wrong_prefix = json!({"id":"zz/b","version":"0.1.0","platform":"a","entity":"x",
                                  "match":{"path":"/p"},"item_path":"","fields":{"id":"i"}});
        assert!(card_to_mapping(&wrong_prefix).unwrap_err().contains("开头"));
    }
}
