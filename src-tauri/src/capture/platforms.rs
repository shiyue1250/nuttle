//! 平台入口：把平台包、插件、本机模块拼成用户心里的一个平台，下面挂模块。
//! 只做编排，下面三层原样复用。人（控制台）与 AI（MCP）调同一组函数；AI 的改动先进 approvals，由人批准。

use std::collections::{HashMap, HashSet};

use axum::http::StatusCode;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::api::Fail;
use crate::plugins::host_match;
use crate::store::{self, now, Shared};

fn fail(code: StatusCode, msg: impl Into<String>) -> Fail {
    (code, msg.into())
}

fn fi(e: impl std::fmt::Display) -> Fail {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn index(db: &Connection) -> Value {
    crate::registry::current_index(db)
}

/// 清单是远端来的，不可信：id 不合法或重复的平台跳过；引用了索引里没有的平台包的模块跳过；没有模块的平台跳过
fn clean(list: &Value, packs: &HashSet<String>) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for p in list.as_array().into_iter().flatten() {
        let id = p["id"].as_str().unwrap_or("");
        if !valid_id(id) || !seen.insert(id.to_string()) || !p["name"]["zh"].is_string() || !p["name"]["en"].is_string() {
            crate::elog!("[nuttle] 平台清单：跳过不合法的平台 {id:?}");
            continue;
        }
        let mut part_ids = HashSet::new();
        let parts: Vec<Value> = p["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| {
                let pid = m["id"].as_str().unwrap_or("");
                let missing: Vec<String> = strs(&m["packs"]).into_iter().filter(|x| !packs.contains(x)).collect();
                let local_ok = m["local"].is_null() || matches!(m["local"].as_str(), Some("wechat-local" | "wechat-chat" | "feishu" | "mail" | "files" | "http" | "wx-live" | "wecom-live" | "douyin-live"));
                let ok = valid_id(pid) && part_ids.insert(pid.to_string()) && missing.is_empty() && local_ok && m["name"]["zh"].is_string();
                if !ok {
                    crate::elog!("[nuttle] 平台清单：跳过 {id}/{pid}（id 不合法、重复，或引用了不存在的平台包 {missing:?}）");
                }
                ok
            })
            .cloned()
            .collect();
        if parts.is_empty() {
            continue;
        }
        let mut p = p.clone();
        p["parts"] = json!(parts);
        out.push(p);
    }
    out
}

/// 当前平台清单：远端索引带了就用远端（检查更新后），否则内置
pub fn catalog(db: &Connection) -> Vec<Value> {
    let idx = index(db);
    let packs: HashSet<String> = idx["packs"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(String::from)).chain(crate::registry::PACKS.iter().map(|p| p.id.to_string())).collect();
    let remote = clean(&idx["platforms"], &packs);
    if remote.is_empty() {
        clean(&crate::registry::bundled_catalog(), &packs)
    } else {
        remote
    }
}

fn find(db: &Connection, id: &str) -> Result<Value, Fail> {
    if id.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "缺少 id"));
    }
    catalog(db).into_iter().find(|p| p["id"] == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "该平台不存在"))
}

fn part<'a>(plat: &'a Value, pid: &str) -> Result<&'a Value, Fail> {
    plat["parts"].as_array().into_iter().flatten().find(|m| m["id"] == pid).ok_or_else(|| fail(StatusCode::BAD_REQUEST, format!("该平台没有模块 {pid}")))
}

/// 算状态要用的现场：已装的平台包与插件、可装的版本、域名开关、本机模块开关
struct World {
    packs: HashMap<String, String>,
    pack_src: HashMap<String, (String, Vec<String>)>,
    plugins: HashMap<String, (String, bool, Vec<String>)>,
    plugin_src: HashMap<String, (String, bool)>,
    hosts: HashMap<String, bool>,
    /// 微信「聊天与群聊」「收藏」各自的开关
    wechat_local: bool,
    wechat_fav: bool,
    /// 飞书群聊同步开关
    feishu: bool,
    /// 视频号直播记录开关
    wx_live: bool,
    wecom_live: bool,
    /// 抖音直播记录开关
    douyin_live: bool,
    /// 邮箱总开关开着、有开着的账户
    mail: bool,
    /// 本机文件夹开着、选了文件夹
    files: bool,
    /// 声明式 HTTP 连接器开着的平台包
    http_on: HashSet<String>,
    /// 用户关掉的模块（平台/模块）。共用同一域名的模块光看域名分不清谁关了，要单独记
    off: HashSet<String>,
    /// 视频号识别异常：近 24 小时官方插件报了几次播放（≥ 2 才算），却一条视频号视频都没识别出来。
    /// 官方「微信视频号」插件改写法、配套插件没开 / 没更新、映射卡失配都会落到这里
    channels_stalled: i64,
}

impl World {
    fn load(app: &Shared) -> Result<Self, Fail> {
        let db = app.db();
        let packs = crate::registry::installed(&db).map_err(fi)?.iter().map(|p| (p["id"].as_str().unwrap_or("").to_string(), p["version"].as_str().unwrap_or("").to_string())).collect();
        let pack_src = index(&db)["packs"].as_array().into_iter().flatten().chain(crate::registry::bundled_index()["packs"].as_array().into_iter().flatten()).fold(HashMap::new(), |mut m, p| {
            m.entry(p["id"].as_str().unwrap_or("").to_string()).or_insert_with(|| (p["version"].as_str().unwrap_or("").to_string(), strs(&p["hosts"])));
            m
        });
        let plugins = crate::plugins::list(&app.data).iter().map(|p| (p["id"].as_str().unwrap_or("").to_string(), (p["version"].as_str().unwrap_or("").to_string(), p["enabled"].as_bool().unwrap_or(false), strs(&p["domains"])))).collect();
        let plugin_src = crate::plugins::bundled_plugins().iter().map(|p| (p, true)).chain(crate::plugin_store::cached_entries(&app.data).iter().map(|p| (p, false)).collect::<Vec<_>>()).fold(HashMap::new(), |mut m, (p, b)| {
            m.entry(p["id"].as_str().unwrap_or("").to_string()).or_insert_with(|| (p["version"].as_str().unwrap_or("").to_string(), b));
            m
        });
        let hosts = store::platform_list(&db).map_err(fi)?.iter().map(|h| (h["host"].as_str().unwrap_or("").to_string(), h["enabled"].as_i64().unwrap_or(0) == 1)).collect();
        let (wechat_local, wechat_fav) = (crate::wechat_local::chats_on(&db), crate::wechat_local::fav_on(&db));
        let off = serde_json::from_str::<Vec<String>>(&store::setting(&db, "platform_parts_off", "[]")).unwrap_or_default().into_iter().collect();
        let feishu = store::setting(&db, "feishu_enabled", "0") == "1";
        let wx_live = crate::live::enabled(&db);
        let mail = crate::mail::enabled(&db);
        let files = crate::files::enabled(&db);
        let http_on = crate::connector::enabled_packs(&db);
        let channels_stalled = db
            .query_row(
                "SELECT CASE WHEN EXISTS (SELECT 1 FROM entities WHERE platform='weixin' AND kind='video' AND last_seen > ?1) THEN 0
                        ELSE (SELECT count(*) FROM raw WHERE path='/res-downloader/wechat' AND ts > ?1) END",
                [store::now() - 86400],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(World { packs, pack_src, plugins, plugin_src, hosts, wechat_local, wechat_fav, feishu, wx_live, wecom_live: crate::live::wecom_enabled(&db), douyin_live: crate::live::douyin_enabled(&db), mail, files, http_on, off, channels_stalled })
    }

    fn pack_hosts(&self, id: &str) -> Vec<String> {
        self.pack_src.get(id).map(|s| s.1.clone()).unwrap_or_default()
    }

    /// 模块引用的 (类型, id) 里还没装的
    fn missing(&self, m: &Value) -> Vec<(&'static str, String)> {
        let packs = strs(&m["packs"]).into_iter().filter(|p| !self.packs.contains_key(p)).map(|p| ("pack", p));
        let plugins = strs(&m["plugins"]).into_iter().filter(|p| !self.plugins.contains_key(p)).map(|p| ("plugin", p));
        packs.chain(plugins).collect()
    }

    fn installed(&self, m: &Value) -> bool {
        self.missing(m).is_empty()
    }

    fn enabled(&self, plat: &str, m: &Value) -> bool {
        if !self.installed(m) || (m["local"].is_null() && self.off.contains(&format!("{plat}/{}", m["id"].as_str().unwrap_or("")))) {
            return false;
        }
        match m["local"].as_str() {
            // 聊天与群聊、收藏各有开关
            Some("wechat-local") if m["scope"] == "favorites" => self.wechat_fav,
            Some("wechat-local") => self.wechat_local,
            Some("feishu") => self.feishu,
            Some("wx-live") => self.wx_live,
            Some("wecom-live") => self.wecom_live,
            Some("douyin-live") => self.douyin_live,
            Some("mail") => self.mail,
            Some("files") => self.files,
            Some("http") => strs(&m["packs"]).iter().all(|p| self.http_on.contains(p)),
            Some(_) => true,
            None => strs(&m["plugins"]).iter().all(|p| self.plugins.get(p).is_some_and(|x| x.1)) && strs(&m["packs"]).iter().flat_map(|p| self.pack_hosts(p)).all(|h| self.hosts.get(&h).copied().unwrap_or(false)),
        }
    }

    fn updates(&self, m: &Value) -> Vec<Value> {
        let newer = |have: &str, src: &str| crate::registry::semver(src).zip(crate::registry::semver(have)).is_some_and(|(s, h)| s > h);
        let packs = strs(&m["packs"]).into_iter().filter_map(|p| Some(("pack", self.packs.get(&p)?.clone(), self.pack_src.get(&p)?.0.clone(), p)));
        let plugins = strs(&m["plugins"]).into_iter().filter_map(|p| Some(("plugin", self.plugins.get(&p)?.0.clone(), self.plugin_src.get(&p)?.0.clone(), p)));
        packs.chain(plugins).filter(|(_, h, s, _)| newer(h, s)).map(|(k, h, s, id)| json!({ "kind": k, "id": id, "from": h, "to": s })).collect()
    }

    /// 已开启模块用到的域名（平台包域名 + 插件域名），可排除某个模块
    fn hosts_in_use(&self, cat: &[Value], except: (&str, &str)) -> Vec<String> {
        cat.iter()
            .flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default().into_iter().map(move |m| (p["id"].as_str().unwrap_or("").to_string(), m)))
            .filter(|(pid, m)| (pid.as_str(), m["id"].as_str().unwrap_or("")) != except && self.enabled(pid, m))
            .flat_map(|(_, m)| {
                let ph: Vec<String> = strs(&m["packs"]).iter().flat_map(|p| self.pack_hosts(p)).collect();
                let dh: Vec<String> = strs(&m["plugins"]).iter().flat_map(|p| self.plugins.get(p).map(|x| x.2.clone()).unwrap_or_default()).collect();
                ph.into_iter().chain(dh)
            })
            .collect()
    }
}

/// 两个域名模式是否有交集：*.weixin.qq.com 覆盖 mp.weixin.qq.com
fn overlap(a: &str, b: &str) -> bool {
    host_match(a, b.trim_start_matches("*.")) || host_match(b, a.trim_start_matches("*."))
}

/// 关一个模块时，它的平台包域名还有没有别的已开启模块要用（共享域名按引用计数）
fn still_needed(host: &str, in_use: &[String]) -> bool {
    in_use.iter().any(|h| overlap(host, h))
}

fn state_of(w: &World, plat: &Value, counts: &HashMap<String, i64>) -> Value {
    let parts: Vec<Value> = plat["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let missing: Vec<Value> = w.missing(m).into_iter().map(|(k, id)| json!({ "kind": k, "id": id })).collect();
            let enabled = w.enabled(plat["id"].as_str().unwrap_or(""), m);
            let n = w.channels_stalled;
            let warn = (plat["id"] == "weixin" && m["id"] == "channels" && enabled && n >= 2).then(|| json!({
                "zh": format!("近 24 小时视频号播放了 {n} 次，但一条视频都没识别出来：可能是「微信视频号」插件改了写法，或「视频号完整数据」没开 / 不是最新版。先点「更新」，仍不行请反馈"),
                "en": format!("{n} Channels plays in the last 24 hours, but no video was recognized: the WeChat Channels plugin may have changed, or the Channels full data plugin is off or outdated. Try Update first; report it if that doesn't help"),
            }));
            json!({ "id": m["id"], "name": m["name"], "desc": m["desc"], "risk": m["risk"], "local": m["local"], "scope": m["scope"], "packs": m["packs"], "plugins": m["plugins"],
                    "installed": w.installed(m), "enabled": enabled, "missing": missing, "updates": w.updates(m), "warn": warn })
        })
        .collect();
    let any = |k: &str| parts.iter().any(|m| m[k] == true);
    let updates: Vec<Value> = parts.iter().filter(|m| m["installed"] == true).flat_map(|m| m["updates"].as_array().cloned().unwrap_or_default()).fold(vec![], |mut v, u| {
        if !v.contains(&u) {
            v.push(u);
        }
        v
    });
    // 数据量按平台算一次：同一平台包被两个模块引用时不重复相加（统计口径：平台 × 模块）
    let packs: HashSet<String> = plat["parts"].as_array().into_iter().flatten().flat_map(|m| strs(&m["packs"])).collect();
    let plugins: HashSet<String> = plat["parts"].as_array().into_iter().flatten().flat_map(|m| strs(&m["plugins"])).collect();
    let n = |set: &HashSet<String>, pre: &str| set.iter().map(|k| counts.get(&format!("{pre}{k}")).copied().unwrap_or(0)).sum::<i64>();
    // 近 14 天每天新进的内容（平台页入口卡的迷你柱）
    let days: Vec<i64> = (0..14).map(|d| n(&packs, &format!("d{d}:"))).collect();
    json!({
        "id": plat["id"], "name": plat["name"], "letter": plat["letter"], "desc": plat["desc"], "group": plat["group"],
        "installed": any("installed"), "enabled": any("enabled"), "updates": updates,
        "counts": { "entities": n(&packs, "e:"), "resources": n(&plugins, "r:") }, "days": days, "parts": parts,
    })
}

fn counts(db: &Connection) -> HashMap<String, i64> {
    let mut m = HashMap::new();
    for (sql, pre) in [("SELECT platform, COUNT(*) FROM entities GROUP BY platform", "e:"), ("SELECT plugin, COUNT(*) FROM resources GROUP BY plugin", "r:")] {
        if let Ok(mut st) = db.prepare(sql) {
            if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                m.extend(rows.flatten().map(|(k, v)| (format!("{pre}{k}"), v)));
            }
        }
    }
    // 按天：键是 d{第几天}:{平台包}，第 0 天 = 13 天前
    let d0 = store::today_start() - 13 * 86400;
    if let Ok(mut st) = db.prepare("SELECT platform, (first_seen - ?1) / 86400, COUNT(*) FROM entities WHERE first_seen >= ?1 GROUP BY 1, 2") {
        if let Ok(rows) = st.query_map([d0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))) {
            m.extend(rows.flatten().map(|(k, d, v)| (format!("d{d}:{k}"), v)));
        }
    }
    m
}

/// 开着的平台 id（有一个模块开着就算）：插件据此决定在哪些网站放悬浮按钮。
/// 插件每 2 秒拉一次配置，这里要读插件目录与库，缓存 10 秒
/// 设置跟着人走：浏览器 / 代理采集类模块（不含本机微信、邮箱、文件夹、连接器这类跟电脑走的）
/// 里开着的（「平台/模块」），和这台装了的
pub fn carry_state(app: &Shared) -> Result<(Vec<String>, HashSet<String>), Fail> {
    let w = World::load(app)?;
    let (mut on, mut have) = (vec![], HashSet::new());
    for p in catalog(&app.db()) {
        let id = p["id"].as_str().unwrap_or("");
        for m in p["parts"].as_array().into_iter().flatten().filter(|m| m["local"].is_null()) {
            let key = format!("{id}/{}", m["id"].as_str().unwrap_or(""));
            if w.installed(m) {
                have.insert(key.clone());
            }
            if w.enabled(id, m) {
                on.push(key);
            }
        }
    }
    Ok((on, have))
}

pub fn enabled_ids(app: &Shared) -> Vec<String> {
    static CACHE: std::sync::Mutex<Option<(i64, Vec<String>)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, v)) = c.as_ref().filter(|(t, _)| store::now() - t < 10) {
        return v.clone();
    }
    let Ok(w) = World::load(app) else { return vec![] };
    let db = app.db();
    let ids: Vec<String> = catalog(&db)
        .iter()
        .filter(|p| p["parts"].as_array().into_iter().flatten().any(|m| w.enabled(p["id"].as_str().unwrap_or(""), m)))
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    *c = Some((store::now(), ids.clone()));
    ids
}

/// 全部平台的状态（控制台与 MCP list_platforms 共用）
pub fn list(app: &Shared) -> Result<Vec<Value>, Fail> {
    let w = World::load(app)?;
    // 大表分组计数走只读连接，不占全局库锁（慢库锁日志里单次最长 2.1 秒）
    let c = app.reader().map(|r| counts(&r)).unwrap_or_else(|_| counts(&app.db()));
    let db = app.db();
    Ok(catalog(&db).iter().map(|p| state_of(&w, p, &c)).collect())
}

pub fn one(app: &Shared, id: &str) -> Result<Value, Fail> {
    let plat = find(&app.db(), id)?;
    let w = World::load(app)?;
    let c = app.reader().map(|r| counts(&r)).unwrap_or_else(|_| counts(&app.db()));
    Ok(state_of(&w, &plat, &c))
}

/// 按平台安装。不传 parts = 全部不带风险说明的模块（带风险的由人单独开启）。已装的跳过、有新版的更新；
/// 任一步失败，撤回本次新装的部分（此前已装的不动）
/// 查库、读清单在阻塞线程里做，装包 / 插件的网络部分在异步线程上
pub async fn install(app: &Shared, id: &str, parts: Option<Vec<String>>) -> Result<Value, Fail> {
    let (a, i2) = (app.clone(), id.to_string());
    let (chosen, w, todo) = blocking(move || -> Result<_, Fail> {
        let plat = find(&a.db(), &i2)?;
        let chosen: Vec<Value> = match &parts {
            Some(ids) => ids.iter().map(|pid| part(&plat, pid).cloned()).collect::<Result<_, _>>()?,
            None => plat["parts"].as_array().into_iter().flatten().filter(|m| m["risk"].is_null()).cloned().collect(),
        };
        let w = World::load(&a)?;
        let mut todo: Vec<(&'static str, String, bool)> = vec![];
        for m in &chosen {
            let stale: Vec<Value> = w.updates(m);
            for (k, list) in [("pack", strs(&m["packs"])), ("plugin", strs(&m["plugins"]))] {
                for x in list {
                    let installed = if k == "pack" { w.packs.contains_key(&x) } else { w.plugins.contains_key(&x) };
                    let old = stale.iter().any(|u| u["id"] == x.as_str());
                    if (!installed || old) && !todo.iter().any(|t| t.1 == x) {
                        todo.push((k, x, installed));
                    }
                }
            }
        }
        Ok((chosen, w, todo))
    })
    .await?;
    let mut done: Vec<(&'static str, String)> = vec![];
    for (k, x, was) in &todo {
        let r = if *k == "pack" {
            crate::api::install_pack(app, x).await.map(|_| ())
        } else {
            crate::api::install_plugin(app, x, w.plugin_src.get(x).is_some_and(|s| s.1)).await.map(|_| ())
        };
        match r {
            Ok(()) if !was => done.push((k, x.clone())),
            Ok(()) => {}
            Err((code, msg)) => {
                let (a, n) = (app.clone(), done.len());
                blocking(move || -> Result<(), Fail> {
                    for (k, x) in &done {
                        let _ = remove(&a, k, x);
                    }
                    Ok(())
                })
                .await?;
                return Err((code, format!("安装失败，已撤回本次装上的 {n} 项：{msg}")));
            }
        }
    }
    // 装上即开启：本机模块开总开关；之前被关掉的模块从已关闭名单里去掉
    let (a, id) = (app.clone(), id.to_string());
    blocking(move || {
        let mut off = World::load(&a)?.off;
        for m in &chosen {
            off.remove(&format!("{id}/{}", m["id"].as_str().unwrap_or("")));
            if m["local"] == "wechat-local" {
                crate::wechat_local::set_enabled(&a.db(), &a.data, m["scope"].as_str().unwrap_or(""), true).map_err(fi)?;
            }
        }
        store::set_setting(&a.db(), "platform_parts_off", &json!(off.into_iter().collect::<Vec<_>>()).to_string()).map_err(fi)?;
        let installed: Vec<Value> = todo.iter().map(|(k, x, _)| json!({ "kind": k, "id": x })).collect();
        Ok(json!({ "ok": true, "platform": one(&a, &id)?, "installed": installed }))
    })
    .await
}

/// 平台入口里的同步部分放阻塞线程
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(fi)?
}

fn remove(app: &Shared, kind: &str, id: &str) -> Result<(), Fail> {
    if kind == "pack" {
        let hosts = World::load(app)?.pack_hosts(id);
        crate::api::uninstall_pack(app, id)?;
        let db = app.db();
        for h in hosts {
            db.execute("DELETE FROM platforms WHERE host=?1", [&h]).map_err(fi)?;
        }
    } else {
        crate::plugins::uninstall(&app.db(), &app.data, id).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    }
    Ok(())
}

/// 开关一个模块。插件启停、平台包域名启停（共享域名按引用计数）、微信本机数据改总开关
pub fn set_part(app: &Shared, id: &str, pid: &str, on: bool) -> Result<Value, Fail> {
    let db_cat = catalog(&app.db());
    let plat = db_cat.iter().find(|p| p["id"] == id).cloned().ok_or_else(|| if id.is_empty() { fail(StatusCode::BAD_REQUEST, "缺少 id") } else { fail(StatusCode::NOT_FOUND, "该平台不存在") })?;
    let m = part(&plat, pid)?.clone();
    let w = World::load(app)?;
    // 留痕：模块开关直接决定采不采得到，原来开 / 关都不写日志，出事后查不出是谁、什么时候动的
    crate::slog!("[nuttle] 平台模块 {id}/{pid} {}", if on { "开启" } else { "关闭" });
    if !w.installed(&m) {
        return Err(fail(StatusCode::BAD_REQUEST, "该模块未安装"));
    }
    match m["local"].as_str() {
        Some("wechat-local") => crate::wechat_local::set_enabled(&app.db(), &app.data, m["scope"].as_str().unwrap_or(""), on).map_err(fi)?,
        Some("feishu") => store::set_setting(&app.db(), "feishu_enabled", if on { "1" } else { "0" }).map_err(fi)?,
        Some("wx-live") => crate::live::set_enabled(&app.db(), on).map_err(fi)?,
        Some("wecom-live") => {
            let db = app.db();
            if on {
                db.execute("INSERT INTO platforms(host,label,enabled,created) VALUES('live.work.weixin.qq.com','',1,?1) ON CONFLICT(host) DO UPDATE SET enabled=1", [now()]).map_err(fi)?;
            }
            crate::live::set_wecom_enabled(&db, on).map_err(fi)?;
        }
        Some("douyin-live") => crate::live::set_douyin_enabled(&app.db(), on).map_err(fi)?,
        Some("mail") => crate::mail::set_enabled(&app.db(), on).map_err(fi)?,
        Some("files") => crate::files::set_enabled(&app.db(), on).map_err(fi)?,
        Some("http") => {
            for p in strs(&m["packs"]) {
                crate::connector::set_enabled(&app.db(), &p, on).map_err(fi)?;
            }
        }
        Some(_) => return Err(fail(StatusCode::BAD_REQUEST, "该模块无需开关")),
        None => {
            let in_use = if on { vec![] } else { w.hosts_in_use(&db_cat, (id, pid)) };
            let others_plugins: HashSet<String> = if on {
                HashSet::new()
            } else {
                db_cat.iter().flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default().into_iter().map(move |x| (p["id"].clone(), x))).filter(|(p, x)| !(p == id && x["id"] == pid) && w.enabled(p.as_str().unwrap_or(""), x)).flat_map(|(_, x)| strs(&x["plugins"])).collect()
            };
            for p in strs(&m["plugins"]).into_iter().filter(|p| on || !others_plugins.contains(p)) {
                crate::plugins::set_enabled(&app.db(), &app.data, &p, on).map_err(fi)?;
                if on {
                    crate::api::backfill_later(app, &p);
                }
            }
            let db = app.db();
            let mut off = w.off.clone();
            let key = format!("{id}/{pid}");
            if on {
                off.remove(&key);
            } else {
                off.insert(key);
            }
            store::set_setting(&db, "platform_parts_off", &json!(off.into_iter().collect::<Vec<_>>()).to_string()).map_err(fi)?;
            for h in strs(&m["packs"]).iter().flat_map(|p| w.pack_hosts(p)).filter(|h| on || !still_needed(h, &in_use)) {
                db.execute("INSERT INTO platforms (host,label,enabled,created) VALUES (?1,'',?2,?3) ON CONFLICT(host) DO UPDATE SET enabled=?2", params![h, on as i64, now()]).map_err(fi)?;
            }
        }
    }
    one(app, id)
}

/// 升级补齐：平台清单给已连接的模块新加了内置插件（如快手加了「快手视频与评论」），启动时直接装上；
/// 用户关掉过的模块，新插件也保持关闭。没连接过的模块（一个插件都没装）不动。返回装上的插件 id
pub fn complete_bundled(app: &Shared) -> Vec<String> {
    let Ok(w) = World::load(app) else { return vec![] };
    let mut done = vec![];
    // 先取出清单：写在 for 头里的话，临时锁会活到循环结束，循环里再拿锁就是自己等自己
    let cat = catalog(&app.db());
    for plat in cat {
        let id = plat["id"].as_str().unwrap_or("");
        for m in plat["parts"].as_array().into_iter().flatten() {
            let missing = w.missing(m);
            // 连接过 = 模块里的插件装过一个。模块标了 plugins_follow_packs（原来只有平台包、后来才加插件，如 Amazon）
            // 时，包都装着也算——只看插件的话老用户永远补不上。不能对所有模块这样算：带插件的模块（飞书文档、公众号……）
            // 没装插件就是用户没连接，平台包是新库都种着的
            let packs = strs(&m["packs"]);
            let connected = strs(&m["plugins"]).iter().any(|p| w.plugins.contains_key(p))
                || (m["plugins_follow_packs"] == true && !packs.is_empty() && packs.iter().all(|p| w.packs.contains_key(p)));
            if missing.is_empty() || !connected || !missing.iter().all(|(k, p)| *k == "plugin" && w.plugin_src.get(p).is_some_and(|s| s.1)) {
                continue;
            }
            let off = w.off.contains(&format!("{id}/{}", m["id"].as_str().unwrap_or("")));
            for (_, p) in missing {
                // 同一插件被两个平台的模块引用（如测试清单与内置的 Amazon）：缺什么是开头算的，只装一次
                if done.contains(&p) {
                    continue;
                }
                let db = app.db();
                match crate::plugins::install_bundled_plugin(&db, &app.data, &p) {
                    Ok(_) => {
                        if off {
                            crate::plugins::set_enabled(&db, &app.data, &p, false).ok();
                        }
                        done.push(p);
                    }
                    Err(e) => crate::elog!("[nuttle] 补装内置插件 {p} 失败：{e}"),
                }
            }
        }
    }
    done
}

/// 卸载整个平台。被其他已安装平台共用的平台包 / 插件不卸；本机模块关掉总开关。已采集的数据、下载的文件保留
pub fn uninstall(app: &Shared, id: &str) -> Result<Value, Fail> {
    let cat = catalog(&app.db());
    let plat = cat.iter().find(|p| p["id"] == id).cloned().ok_or_else(|| if id.is_empty() { fail(StatusCode::BAD_REQUEST, "缺少 id") } else { fail(StatusCode::NOT_FOUND, "该平台不存在") })?;
    let w = World::load(app)?;
    let shared: HashSet<String> = cat.iter().filter(|p| p["id"] != id).flat_map(|p| p["parts"].as_array().cloned().unwrap_or_default()).filter(|m| w.installed(m)).flat_map(|m| strs(&m["packs"]).into_iter().chain(strs(&m["plugins"]))).collect();
    let mut removed = vec![];
    for m in plat["parts"].as_array().into_iter().flatten() {
        for (k, list) in [("pack", strs(&m["packs"])), ("plugin", strs(&m["plugins"]))] {
            for x in list {
                let have = if k == "pack" { w.packs.contains_key(&x) } else { w.plugins.contains_key(&x) };
                if have && !shared.contains(&x) && !removed.iter().any(|r: &Value| r["id"] == x.as_str()) {
                    remove(app, k, &x)?;
                    removed.push(json!({ "kind": k, "id": x }));
                }
            }
        }
        if m["local"] == "wechat-local" {
            crate::wechat_local::set_enabled(&app.db(), &app.data, m["scope"].as_str().unwrap_or(""), false).map_err(fi)?;
        }
        if m["local"] == "feishu" {
            store::set_setting(&app.db(), "feishu_enabled", "0").map_err(fi)?;
        }
        if m["local"] == "wx-live" {
            crate::live::set_enabled(&app.db(), false).map_err(fi)?;
        }
        if m["local"] == "wecom-live" {
            crate::live::set_wecom_enabled(&app.db(), false).map_err(fi)?;
        }
        if m["local"] == "douyin-live" {
            crate::live::set_douyin_enabled(&app.db(), false).map_err(fi)?;
        }
        if m["local"] == "mail" {
            crate::mail::set_enabled(&app.db(), false).map_err(fi)?;
        }
        if m["local"] == "files" {
            crate::files::set_enabled(&app.db(), false).map_err(fi)?;
        }
        if m["local"] == "http" {
            for p in strs(&m["packs"]) {
                crate::connector::set_enabled(&app.db(), &p, false).map_err(fi)?;
            }
        }
    }
    Ok(json!({ "ok": true, "removed": removed }))
}

// ---------------------------------------------------------------------------
// 待批准：AI 发起的改动不直接生效
// ---------------------------------------------------------------------------

const ACTIONS: &[&str] = &["install", "uninstall", "part_on", "part_off"];

fn approval_row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?, "action": r.get::<_, String>(1)?, "platform": r.get::<_, Option<String>>(2)?, "part": r.get::<_, Option<String>>(3)?,
        "reason": r.get::<_, String>(4)?, "state": r.get::<_, String>(5)?, "note": r.get::<_, String>(6)?, "created": r.get::<_, i64>(7)?, "decided": r.get::<_, Option<i64>>(8)?,
        "payload": serde_json::from_str::<Value>(&r.get::<_, String>(9)?).unwrap_or_else(|_| json!({})),
    }))
}

const COLS: &str = "id, action, platform, part, reason, state, note, created, decided, payload";

pub fn approval(db: &Connection, id: i64) -> Option<Value> {
    db.query_row(&format!("SELECT {COLS} FROM approvals WHERE id=?1"), [id], approval_row).ok().filter(|v|pi_scope(db,v))
}

fn pi_scope(db:&Connection,v:&Value)->bool {
    if v["action"]!="pi_script"&&v["action"]!="pi_native"{return true;}
    crate::enterprise::namespace::active(db).is_ok_and(|(ns,epoch)|v["payload"]["namespace"]==ns&&v["payload"]["epoch"]==epoch)
}

pub fn pending(db: &Connection) -> Vec<Value> {
    let Ok(mut st) = db.prepare(&format!("SELECT {COLS} FROM approvals WHERE state='pending' ORDER BY created DESC, id DESC")) else { return vec![] };
    st.query_map([], approval_row).map(|r| r.flatten().filter(|v|pi_scope(db,v)).collect()).unwrap_or_default()
}

/// AI 申请改动：校验后记为待批准，平台状态不变
pub fn request(db: &Connection, platform: &str, action: &str, pid: Option<&str>, reason: &str) -> Result<Value, Fail> {
    if !ACTIONS.contains(&action) {
        return Err(fail(StatusCode::BAD_REQUEST, format!("action 只能是 {}", ACTIONS.join(" / "))));
    }
    let plat = find(db, platform)?;
    let pid = pid.filter(|p| !p.is_empty());
    match (action.starts_with("part_"), pid) {
        (true, None) => return Err(fail(StatusCode::BAD_REQUEST, "part_on / part_off 要指定模块")),
        (_, Some(p)) => {
            part(&plat, p)?;
        }
        _ => {}
    }
    if reason.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "要写理由，给人看"));
    }
    db.execute("INSERT INTO approvals (action, platform, part, reason, created) VALUES (?1,?2,?3,?4,?5)", params![action, platform, pid, reason.trim(), now()]).map_err(fi)?;
    let id = db.last_insert_rowid();
    Ok(json!({ "approval_id": id, "state": "pending", "message": "已提交，等用户在囤囤鼠里批准；用 get_approval 查结果" }))
}

// ---------------------------------------------------------------------------
// 审批规则：哪类申请要人批、哪类直接做，由人定（方案 v4 第〇·六节第 2 条：每个人不一样）
// ---------------------------------------------------------------------------

/// 默认：AI 关掉模块是在缩小自己能看的范围，直接做；其余要人批
const POLICY_DEFAULT: &[(&str, &str)] = &[
    ("install", "ask"), ("uninstall", "ask"), ("part_on", "ask"), ("part_off", "auto"), ("visit", "ask"),
    ("follow_keyword", "ask"), ("follow_author", "ask"), ("wechat_read", "ask"), ("discover", "ask"), ("capture", "ask"),
    // Bot 执行工具：auto = 全部放行，不再逐次批准
    // ——Bot 执行工具默认直接执行，设置 → AI 权限可改回逐次询问
    ("pi_native", "auto"),
];

pub fn policy(db: &Connection) -> Value {
    let saved: Value = serde_json::from_str(&store::setting(db, "approval_policy", "{}")).unwrap_or_else(|_| json!({}));
    let m: serde_json::Map<String, Value> = POLICY_DEFAULT
        .iter()
        .map(|(k, d)| (k.to_string(), json!(saved[*k].as_str().filter(|v| *v == "ask" || *v == "auto").unwrap_or(d))))
        .collect();
    Value::Object(m)
}

pub fn set_policy(db: &Connection, v: &Value) -> Result<Value, Fail> {
    let mut cur = policy(db);
    for (k, val) in v.as_object().into_iter().flatten() {
        if !POLICY_DEFAULT.iter().any(|(a, _)| a == k) {
            return Err(fail(StatusCode::BAD_REQUEST, format!("不存在此类申请：{k}")));
        }
        match val.as_str() {
            Some(x @ ("ask" | "auto")) => cur[k] = json!(x),
            _ => return Err(fail(StatusCode::BAD_REQUEST, "只能是 ask（要我批）或 auto（直接做）")),
        }
    }
    store::set_setting(db, "approval_policy", &cur.to_string()).map_err(fi)?;
    Ok(cur)
}

/// 这条申请能不能按规则直接做。带风险说明的模块（如读取本机微信数据库）不管规则怎么设，始终要人批
pub fn auto_ok(db: &Connection, approval_id: i64) -> bool {
    let Some(a) = approval(db, approval_id) else { return false };
    let action = a["action"].as_str().unwrap_or("");
    if policy(db)[action] != "auto" {
        return false;
    }
    let risky = a["part"].as_str().is_some_and(|pid| {
        find(db, a["platform"].as_str().unwrap_or("")).ok().is_some_and(|p| part(&p, pid).is_ok_and(|m| !m["risk"].is_null()))
    });
    // 读本机微信库同理：始终要人批
    !(risky && (action == "part_on" || action == "install")) && action != "wechat_read"
}

/// AI 请人去看一个页面（方案 v4 第〇·六节）：AI 不替人浏览，只说"去哪看、为什么"；人用自己的浏览器和账号打开，
/// 浏览时照常采集，AI 再用 wait_for_capture 接着处理。人可以不去
pub fn request_visit(db: &Connection, url: &str, reason: &str) -> Result<Value, Fail> {
    let url = url.trim();
    if !crate::api::safe_url(url) {
        return Err(fail(StatusCode::BAD_REQUEST, "只能是 http(s) 链接"));
    }
    if reason.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "要写理由，给人看"));
    }
    db.execute("INSERT INTO approvals (action, payload, reason, created) VALUES ('visit',?1,?2,?3)", params![json!({ "url": url }).to_string(), reason.trim(), now()]).map_err(fi)?;
    let id = db.last_insert_rowid();
    Ok(json!({ "approval_id": id, "state": "pending", "message": "已请用户去看；用户打开后 get_approval 为 approved，再用 wait_for_capture 等数据进来。用户也可能不去（rejected）" }))
}

/// AI 申请其他改动（方案 v4 第〇·五节能力缺口）：关注关键词 / 作者（扩大关注范围）、读入一个已关注的微信会话、
/// 开启某个网站的发现、开关采集。和平台申请一样进审核台，批准才执行
pub const ACCESS: &[&str] = &["follow_keyword", "follow_author", "wechat_read", "discover", "capture"];

pub fn request_access(db: &Connection, action: &str, value: &str, platform: &str, author_id: &str, reason: &str) -> Result<Value, Fail> {
    let value = value.trim();
    let bad = |m: &str| Err(fail(StatusCode::BAD_REQUEST, m.to_string()));
    let payload = match action {
        "follow_keyword" if value.is_empty() || value.chars().count() > 20 => return bad("关键词 1～20 个字"),
        "follow_keyword" => json!({ "keyword": value }),
        "follow_author" if platform.trim().is_empty() || (value.is_empty() && author_id.trim().is_empty()) => return bad("要给平台和作者"),
        "follow_author" => json!({ "platform": platform.trim(), "author": value, "author_id": author_id.trim() }),
        // 只能读人已经关注的会话：AI 本来就只看得到这些（get_follow_updates）
        "wechat_read" if !crate::follows::list(db).iter().any(|u| u == value) => return bad("只能申请读入已关注的微信会话（get_follow_updates 里 source 为 wechat 的 id）"),
        "wechat_read" => json!({ "username": value }),
        "discover" => match store::normalize_host(value) {
            Some(h) => json!({ "host": h }),
            None => return bad("域名不合法：填 example.com 这种"),
        },
        "capture" if value != "on" && value != "off" => return bad("value 只能是 on / off"),
        "capture" => json!({ "on": value == "on" }),
        _ => return bad(&format!("action 只能是 {}", ACCESS.join(" / "))),
    };
    if reason.trim().is_empty() {
        return bad("要写理由，给人看");
    }
    db.execute("INSERT INTO approvals (action, payload, reason, created) VALUES (?1,?2,?3,?4)", params![action, payload.to_string(), reason.trim(), now()]).map_err(fi)?;
    Ok(json!({ "approval_id": db.last_insert_rowid(), "state": "pending", "message": "已提交，等用户在囤囤鼠里批准；用 get_approval 查结果" }))
}

/// 批准后执行这类申请
async fn run_access(app: &Shared, action: &str, p: &Value) -> Result<(), Fail> {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    match action {
        "follow_keyword" => {
            let kw = s("keyword");
            store::with_db(app, move |db| {
                let mut k = crate::follows::keywords(db);
                k.push(kw);
                crate::follows::set(db, &json!({ "keywords": k })).map(|_| ()).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
            })
            .await
        }
        "follow_author" => {
            let b = json!({ "platform": s("platform"), "author": s("author"), "author_id": s("author_id") });
            store::with_db(app, move |db| crate::follows::set_author(db, &b)).await.map(|_| ()).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
        }
        "discover" => {
            let h = s("host");
            store::with_db(app, move |db| db.execute("INSERT INTO platforms (host,label,enabled,created) VALUES (?1,'',1,?2) ON CONFLICT(host) DO UPDATE SET enabled=1", params![h, now()]))
                .await
                .map_err(fi)?;
            Ok(())
        }
        "wechat_read" => {
            let a = app.clone();
            let u = s("username");
            tokio::task::spawn_blocking(move || {
                let dir = {
                    let db = a.db();
                    if !crate::wechat_local::chats_on(&db) {
                        return Err("微信「聊天与群聊」未开启".to_string());
                    }
                    store::setting(&db, "wechat_local_dir", "")
                };
                crate::wechat_local::import_chats(&a, (!dir.is_empty()).then_some(dir.as_str()), &a.data.join("wechat-tmp"), &[u], 2000).map(|_| ())
            })
            .await
            .map_err(fi)?
            .map_err(|e| fail(StatusCode::BAD_REQUEST, e))
        }
        _ => {
            let (a, on) = (app.clone(), p["on"].as_bool().unwrap_or(true));
            tokio::task::spawn_blocking(move || crate::proxy::set_capture(&a, on)).await.map_err(fi)?.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))
        }
    }
}

/// 人批准或驳回。批准即执行；执行失败记 failed，平台状态不变
static TEAM_DECISIONS:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
pub async fn decide(app: &Shared, id: i64, approve: bool, note: &str) -> Result<Value, Fail> {
    let first = store::with_db(app, move |db| approval(db, id)).await.ok_or_else(|| fail(StatusCode::NOT_FOUND, "该申请不存在"))?;
    if first["action"]=="pi_script" {
        return crate::bot_chat::pi::execution::decide(app,id,approve,note).await;
    }
    if first["action"]=="pi_native" {
        return crate::bot_chat::pi::native_approval::decide(app,id,approve,note).await;
    }
    let team=matches!(first["action"].as_str(),Some("team_reveal"|"team_hand_back"));
    let scope=if team{Some(crate::enterprise::namespace::read_lease().await)}else{None};
    let _serial=if team{Some(TEAM_DECISIONS.lock().await)}else{None};
    let a=if team {
        store::with_db(app,move|db|{
            let a=approval(db,id).ok_or_else(||fail(StatusCode::NOT_FOUND,"该申请不在当前团队身份中"))?;
            crate::enterprise::namespace::approval_scope(db,&a["payload"]).map_err(|e|fail(StatusCode::CONFLICT,e))?;Ok::<_,Fail>(a)
        }).await?
    }else{first};
    if a["state"] != "pending" {
        return Err(fail(StatusCode::BAD_REQUEST, "该申请已处理"));
    }
    // 团队里有人申请看原话：不出示也记进那条事项的团队记录，申请的人看得到
    if !approve && a["action"] == "team_reveal" {
        let (a2, p2) = (app.clone(), a["payload"].clone());
        blocking(move || crate::team::reveal_decided(&a2, &p2, false).map_err(|e| fail(StatusCode::BAD_REQUEST, e))).await?;
    }
    let (state, note) = if !approve {
        ("rejected", note.to_string())
    } else {
        let (p, m) = (a["platform"].as_str().unwrap_or(""), a["part"].as_str());
        let r = match a["action"].as_str().unwrap_or("") {
            x if ACCESS.contains(&x) => run_access(app, x, &a["payload"]).await,
            // 交回结果：确认 = 事项改成交付了、结果记进历史
            "hand_back" => {
                let (a2, p2) = (app.clone(), a["payload"].clone());
                blocking(move || {
                    let db = a2.db();
                    crate::work::hand_back(&db, &p2).map(|_| crate::team::local_hand_back(&db, &p2)).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
                })
                .await
            }
            // 另一台电脑想读这台（devlink.rs 发起，AI 申请不了这一种）：允许 = 只读、范围全部
            "device_access" => {
                let (a2, install) = (app.clone(), a["payload"]["install"].as_str().unwrap_or("").to_string());
                blocking(move || {
                    let db = a2.db();
                    // 设备移除会在同一把库锁内作废旧申请。重新配对后不能继续批准旧编号。
                    let pending = approval(&db, id).is_some_and(|row| {
                        row["state"] == "pending" && row["action"] == "device_access" && row["payload"]["install"] == install
                    });
                    if !pending {
                        return Err(fail(StatusCode::BAD_REQUEST, "该申请已处理"));
                    }
                    crate::devlink::set_grant(&db, &install, "read", None).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
                }).await.map(|_| ())
            }
            "visit" => crate::api::open_url(a["payload"]["url"].as_str().unwrap_or("")).map_err(fi),
            // 伙伴页上留的需求：「交给 Bot 评估」= 批准，界面接着把需求发给 Bot；本身不执行什么
            "partner_ask" => Ok(()),
            // 团队（team.rs 发起，AI 申请不了这两种）：出示原话 = 这条事项的原话放进团队那边；团队交回 = 发一条交回的改动
            "team_reveal" => {
                let (a2, p2) = (app.clone(), a["payload"].clone());
                blocking(move || crate::team::reveal_decided(&a2, &p2, true).map_err(|e| fail(StatusCode::BAD_REQUEST, e))).await
            }
            "team_hand_back" => crate::team::hand_back_under_lease(app, &a["payload"],scope.as_ref().ok_or_else(||fail(StatusCode::CONFLICT,"团队身份租约已失效"))?).await.map_err(|e| fail(StatusCode::BAD_GATEWAY, e)),
            "install" => install(app, p, m.map(|x| vec![x.to_string()])).await.map(|_| ()),
            "uninstall" => {
                let (a2, p2) = (app.clone(), p.to_string());
                blocking(move || uninstall(&a2, &p2)).await.map(|_| ())
            }
            "part_on" => {
                let (a2, p2, m2) = (app.clone(), p.to_string(), m.unwrap_or("").to_string());
                let installed = blocking(move || Ok(one(&a2, &p2)?["parts"].as_array().into_iter().flatten().any(|x| x["id"] == m2.as_str() && x["installed"] == true))).await?;
                if installed {
                    let (a2, p2, m2) = (app.clone(), p.to_string(), m.unwrap_or("").to_string());
                    blocking(move || set_part(&a2, &p2, &m2, true)).await.map(|_| ())
                } else {
                    install(app, p, m.map(|x| vec![x.to_string()])).await.map(|_| ())
                }
            }
            _ => {
                let (a2, p2, m2) = (app.clone(), p.to_string(), m.unwrap_or("").to_string());
                blocking(move || set_part(&a2, &p2, &m2, false)).await.map(|_| ())
            }
        };
        match r {
            Ok(()) => ("approved", note.to_string()),
            Err((_, e)) => ("failed", e),
        }
    };
    store::with_db(app, move |db| -> Result<Value, Fail> {
        db.execute("UPDATE approvals SET state=?1, note=?2, decided=?3 WHERE id=?4", params![state, note, now(), id]).map_err(fi)?;
        Ok(json!({ "ok": true, "approval": approval(db, id) }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miniapp_live_has_an_independent_default_off_switch() {
        let (_rm, a) = app("miniapp-live");
        assert!(!crate::live::wecom_enabled(&a.db()));
        assert!(!crate::live::enabled(&a.db()));
        let cat = catalog(&a.db());
        assert!(cat.iter().any(|p| p["id"] == "wechat-miniapp" && p["parts"][0]["local"] == "wecom-live"));
        set_part(&a, "wechat-miniapp", "wecom-live", true).unwrap();
        assert!(crate::live::wecom_enabled(&a.db()));
        assert!(!crate::live::enabled(&a.db()));
        crate::live::set_enabled(&a.db(), true).unwrap();
        set_part(&a, "wechat-miniapp", "wecom-live", false).unwrap();
        assert!(crate::live::enabled(&a.db()));
        assert!(!crate::live::wecom_enabled(&a.db()));
    }

    fn app(tag: &str) -> (store::TempDir, Shared) {
        let dir = std::env::temp_dir().join(format!("nuttle-pf-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        (store::TempDir(dir.clone()), std::sync::Arc::new(store::open(dir).unwrap()))
    }

    /// 用一份测试清单替换当前清单（写进 market_index，和"检查更新"后的形态一样）
    fn use_catalog(app: &Shared, platforms: Value) {
        let mut idx = crate::registry::bundled_index();
        idx["platforms"] = platforms;
        store::set_setting(&app.db(), "market_index", &idx.to_string()).unwrap();
    }

    /// 已连接的模块新加了内置插件 → 启动时补装；关掉过的模块补装后仍关着；没连接过的不动
    #[test]
    fn completes_bundled_plugins_for_connected_parts() {
        let _g = crate::plugins::REGISTRY_TEST.lock().unwrap_or_else(|p| p.into_inner());
        let (_rm, a) = app("complete");
        crate::plugins::install_bundled_plugin(&a.db(), &a.data, "nuttle.reddit").unwrap();
        crate::plugins::install_bundled_plugin(&a.db(), &a.data, "nuttle.x-extra").unwrap();
        use_catalog(&a, json!([
            { "id": "on", "name": { "zh": "开", "en": "on" }, "parts": [{ "id": "m", "name": { "zh": "m" }, "plugins": ["nuttle.reddit", "nuttle.youtube"] }] },
            { "id": "off", "name": { "zh": "关", "en": "off" }, "parts": [{ "id": "m", "name": { "zh": "m" }, "plugins": ["nuttle.x-extra", "nuttle.kuaishou"] }] },
            { "id": "new", "name": { "zh": "新", "en": "new" }, "parts": [{ "id": "m", "name": { "zh": "m" }, "plugins": ["nuttle.instagram"] }] },
            // 原来只有平台包（新库都种着）的模块新加了插件，也要补装
            { "id": "pk", "name": { "zh": "包", "en": "pk" }, "parts": [{ "id": "m", "name": { "zh": "m" }, "packs": ["amazon"], "plugins": ["nuttle.amazon"], "plugins_follow_packs": true }] },
            // 没打标记的：包装着（新库都种着）、插件没装 = 用户没连接，不装（飞书文档就是这种）
            { "id": "pk2", "name": { "zh": "包2", "en": "pk2" }, "parts": [{ "id": "m", "name": { "zh": "m" }, "packs": ["feishu"], "plugins": ["nuttle.feishu-docs"] }] }
        ]));
        store::set_setting(&a.db(), "platform_parts_off", &json!(["off/m"]).to_string()).unwrap();
        let mut added = complete_bundled(&a);
        added.sort();
        assert_eq!(added, vec!["nuttle.amazon", "nuttle.kuaishou", "nuttle.youtube"], "没连接过的 instagram 不装");
        let on = |id: &str| crate::plugins::list(&a.data).iter().find(|p| p["id"] == id).map(|p| p["enabled"] == true);
        assert_eq!((on("nuttle.youtube"), on("nuttle.kuaishou"), on("nuttle.instagram")), (Some(true), Some(false), None), "关掉过的模块补装后仍关着");
        assert!(complete_bundled(&a).is_empty(), "装齐了不再重复");
    }

    /// 官方插件报了播放、却一条视频号视频都没识别出来 → 计数；识别出过一条就不算
    #[test]
    fn channels_stall_counts_plays_without_videos() {
        let (_rm, a) = app("stall");
        let stalled = || World::load(&a).unwrap().channels_stalled;
        assert_eq!(stalled(), 0, "没播放");
        let now = store::now();
        for (t, path) in [(now - 60, "/res-downloader/wechat"), (now - 30, "/res-downloader/wechat"), (now - 90_000, "/res-downloader/wechat"), (now - 10, "/nuttle/wechat/res-downloader/wechat")] {
            a.db().execute("INSERT INTO raw (ts, source, host, path, url, body) VALUES (?1, 'proxy', 'channels.weixin.qq.com', ?2, '', '{}')", params![t, path]).unwrap();
        }
        assert_eq!(stalled(), 2, "只数 24 小时内官方插件的上报，配套插件的不算");
        a.db().execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('weixin', 'video', '1', 's', '{}', ?1, ?1)", [now - 20]).unwrap();
        assert_eq!(stalled(), 0, "识别出视频就不算异常");
    }

    /// 老用户缓存过远端索引，应用升级后新加的平台（邮箱、TikTok）不能被旧缓存盖掉（原来掉进「清单外的插件」）
    #[test]
    fn stale_remote_index_keeps_new_bundled_platforms() {
        let (_rm, a) = app("stale");
        let mut old = crate::registry::bundled_index();
        for k in ["platforms", "packs"] {
            let l: Vec<Value> = old[k].as_array().unwrap().iter().filter(|p| p["id"] != "mail" && p["id"] != "tiktok" && p["id"] != "wechat-miniapp").cloned().collect();
            old[k] = json!(l);
        }
        old["platforms"][0]["name"]["zh"] = json!("远端改过的名字");
        // 旧缓存的微信没有「视频号直播」模块
        for p in old["platforms"].as_array_mut().unwrap().iter_mut().filter(|p| p["id"] == "weixin") {
            let parts: Vec<Value> = p["parts"].as_array().unwrap().iter().filter(|m| m["id"] != "live").cloned().collect();
            p["parts"] = json!(parts);
        }
        old["source"] = json!("https://example.com/registry");
        store::set_setting(&a.db(), "market_index", &old.to_string()).unwrap();
        let ids: Vec<String> = catalog(&a.db()).iter().map(|p| p["id"].as_str().unwrap().to_string()).collect();
        let pos = |id: &str| ids.iter().position(|x| x == id);
        assert!(pos("mail").is_some() && pos("tiktok").is_some(), "{ids:?}");
        assert!(pos("wechat-miniapp").is_some(), "旧索引也要补入微信小程序：{ids:?}");
        assert_eq!(pos("mail"), pos("feishu").map(|n| n + 1), "补在内置顺序里前一个的后面：{ids:?}");
        assert_eq!(catalog(&a.db())[0]["name"]["zh"], "远端改过的名字", "同 id 以远端为准");
        let wx: Vec<String> = catalog(&a.db()).into_iter().find(|p| p["id"] == "weixin").unwrap()["parts"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(wx.iter().position(|x| x == "live"), wx.iter().position(|x| x == "channels").map(|n| n + 1), "同一平台内置新加的模块也补上：{wx:?}");
        let idx = crate::registry::current_index(&a.db());
        assert!(idx["packs"].as_array().unwrap().iter().any(|p| p["id"] == "mail"), "平台包也补上（市场页的可装版本）");
        assert_eq!(idx["source"], "https://example.com/registry");
    }

    #[test]
    fn catalog_skips_bad_refs_and_falls_back() {
        let packs: HashSet<String> = ["weixin".to_string()].into();
        let list = json!([
            { "id": "ok", "name": { "zh": "好", "en": "ok" }, "parts": [
                { "id": "a", "name": { "zh": "a" }, "packs": ["weixin"] },
                { "id": "b", "name": { "zh": "b" }, "packs": ["nope"] } ] },
            { "id": "Bad Id", "name": { "zh": "坏", "en": "bad" }, "parts": [ { "id": "a", "name": { "zh": "a" } } ] },
            { "id": "ok", "name": { "zh": "重复", "en": "dup" }, "parts": [ { "id": "a", "name": { "zh": "a" } } ] },
            { "id": "empty", "name": { "zh": "空", "en": "empty" }, "parts": [ { "id": "x", "name": { "zh": "x" }, "packs": ["nope"] } ] },
            { "id": "badlocal", "name": { "zh": "本机", "en": "local" }, "parts": [ { "id": "x", "name": { "zh": "x" }, "local": "rm -rf" } ] }
        ]);
        let out = clean(&list, &packs);
        assert_eq!(out.len(), 1, "只留合法、不重复、有模块的平台");
        assert_eq!(out[0]["parts"].as_array().unwrap().len(), 1, "引用不存在平台包的模块跳过");
        // 远端索引没有 platforms：回退内置清单
        let (_rm, a) = app("cat");
        store::set_setting(&a.db(), "market_index", &json!({ "packs": [], "source": "x" }).to_string()).unwrap();
        let cat = catalog(&a.db());
        assert!(cat.iter().any(|p| p["id"] == "weixin"), "回退到内置清单");
        let wx = cat.iter().find(|p| p["id"] == "weixin").unwrap();
        assert_eq!(wx["parts"].as_array().unwrap().len(), 6, "微信合成一个平台、六个模块（M090 加了视频号直播）");
    }

    #[test]
    fn shared_host_stays_on_while_referenced() {
        assert!(overlap("*.weixin.qq.com", "mp.weixin.qq.com"));
        assert!(overlap("mp.weixin.qq.com", "*.weixin.qq.com"));
        assert!(!overlap("*.weixin.qq.com", "*.xiaohongshu.com"));
        // 视频号（*.weixin.qq.com）关掉时，公众号插件还在用 mp.weixin.qq.com → 域名不停
        assert!(still_needed("*.weixin.qq.com", &["mp.weixin.qq.com".to_string()]));
        assert!(!still_needed("*.weixin.qq.com", &[]), "没有别的模块在用 → 停");
        // 端到端：两个模块共用同一平台包域名，关一个不停、两个都关才停
        let (_rm, a) = app("host");
        use_catalog(&a, json!([{ "id": "wx", "name": { "zh": "微信", "en": "WeChat" }, "parts": [
            { "id": "one", "name": { "zh": "一" }, "packs": ["weixin"] },
            { "id": "two", "name": { "zh": "二" }, "packs": ["weixin"] } ] }]));
        let host = |a: &Shared| a.db().query_row("SELECT enabled FROM platforms WHERE host='*.weixin.qq.com'", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(host(&a), 1, "内置平台包种入时域名开着");
        set_part(&a, "wx", "one", false).unwrap();
        assert_eq!(host(&a), 1, "另一个模块还在用，不停");
        set_part(&a, "wx", "two", false).unwrap();
        assert_eq!(host(&a), 0, "都关了才停");
        set_part(&a, "wx", "one", true).unwrap();
        assert_eq!(host(&a), 1);
    }

    #[tokio::test]
    async fn install_rolls_back_only_new_parts() {
        let (_rm, a) = app("rollback");
        // 商店缓存里什么都没有：装商店插件会立刻失败（不联网）
        std::fs::write(a.data.join("plugin-store-cache.json"), json!({ "fetched_at": now(), "index": { "extensions": [] } }).to_string()).unwrap();
        crate::api::uninstall_pack(&a, "keepa").unwrap();
        use_catalog(&a, json!([{ "id": "t", "name": { "zh": "测", "en": "t" }, "parts": [
            { "id": "p", "name": { "zh": "包" }, "packs": ["weixin", "keepa"], "plugins": ["nuttle.no-such-plugin"] } ] }]));
        let e = install(&a, "t", None).await.unwrap_err();
        assert!(e.1.contains("已撤回本次装上的 1 项"), "{}", e.1);
        let ids: Vec<String> = crate::registry::installed(&a.db()).unwrap().iter().map(|p| p["id"].as_str().unwrap().to_string()).collect();
        assert!(!ids.contains(&"keepa".to_string()), "本次新装的被撤回");
        assert!(ids.contains(&"weixin".to_string()), "此前已装的不动");
    }

    #[test]
    /// 聊天与群聊、收藏各有开关；关聊天删读进来的会话与消息，收藏不动
    fn wechat_local_parts_switch_separately() {
        let (_rm, a) = app("wxl");
        let parts = |a: &Shared| one(a, "weixin").unwrap()["parts"].as_array().unwrap().iter().filter(|m| m["local"] == "wechat-local").map(|m| (m["id"].as_str().unwrap_or("").to_string(), m["enabled"] == true)).collect::<Vec<_>>();
        let on = |a: &Shared, id: &str| parts(a).into_iter().any(|(i, e)| i == id && e);
        assert!(!on(&a, "chats") && !on(&a, "favorites"), "默认关闭");
        set_part(&a, "weixin", "favorites", true).unwrap();
        assert!(on(&a, "favorites") && !on(&a, "chats"), "开收藏不连带开聊天");
        set_part(&a, "weixin", "chats", true).unwrap();
        crate::wechat_local::ingest_msgs(&a.db(), "g@chatroom", "群", &[json!({ "ts": 1, "from": "张三", "text": "明文", "type": "文本", "self": false })]).unwrap();
        a.db().execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','favorite','f1','t','{}',1,1)", []).unwrap();
        assert_eq!(crate::wechat_local::stored_chats(&a.db()), json!({ "chats": 1, "messages": 1 }));
        set_part(&a, "weixin", "favorites", false).unwrap();
        assert!(on(&a, "chats") && crate::wechat_local::stored_chats(&a.db())["messages"] == 1, "关收藏不停聊天、不删聊天");
        set_part(&a, "weixin", "chats", false).unwrap();
        assert_eq!(crate::wechat_local::stored_chats(&a.db()), json!({ "chats": 0, "messages": 0 }), "关聊天删读进来的会话与消息");
        assert_eq!(store::count(&a.db(), "SELECT COUNT(*) FROM entities WHERE kind='favorite'", []).unwrap(), 1, "收藏不动");
        assert_eq!(set_part(&a, "weixin", "export", true).unwrap_err().1, "该模块无需开关");
    }

    #[tokio::test]
    async fn approval_flow() {
        let (_rm, a) = app("appr");
        let db = || a.db();
        assert_eq!(request(&db(), "weixin", "delete_all", None, "x").unwrap_err().0, StatusCode::BAD_REQUEST);
        assert_eq!(request(&db(), "nope", "install", None, "x").unwrap_err().0, StatusCode::NOT_FOUND);
        assert_eq!(request(&db(), "weixin", "part_on", None, "x").unwrap_err().1, "part_on / part_off 要指定模块");
        assert_eq!(request(&db(), "weixin", "part_on", Some("zzz"), "x").unwrap_err().1, "该平台没有模块 zzz");
        assert_eq!(request(&db(), "weixin", "part_on", Some("favorites"), " ").unwrap_err().1, "要写理由，给人看");
        // 申请不直接生效
        let id = request(&db(), "weixin", "part_on", Some("favorites"), "用户让我整理收藏").unwrap()["approval_id"].as_i64().unwrap();
        assert_eq!(store::setting(&db(), "wechat_fav_enabled", "0"), "0", "申请不改状态");
        assert_eq!(pending(&db()).len(), 1);
        // 驳回后不能再批
        decide(&a, id, false, "").await.unwrap();
        assert_eq!(approval(&db(), id).unwrap()["state"], "rejected");
        assert_eq!(decide(&a, id, true, "").await.unwrap_err().1, "该申请已处理");
        // 批准即执行
        let id = request(&db(), "weixin", "part_on", Some("favorites"), "用户让我整理收藏").unwrap()["approval_id"].as_i64().unwrap();
        decide(&a, id, true, "").await.unwrap();
        assert_eq!(approval(&db(), id).unwrap()["state"], "approved");
        // 一条语句里只拿一次库锁
        let fav = store::setting(&db(), "wechat_fav_enabled", "0");
        assert!(fav == "1" && !crate::wechat_local::chats_on(&db()), "只开收藏");
        // 执行失败记 failed：导出导入模块没有开关
        let id = request(&db(), "weixin", "part_off", Some("export"), "测试").unwrap()["approval_id"].as_i64().unwrap();
        decide(&a, id, true, "").await.unwrap();
        let r = approval(&db(), id).unwrap();
        assert_eq!(r["state"], "failed");
        assert_eq!(r["note"], "该模块无需开关");
        assert!(pending(&db()).is_empty());
        assert_eq!(decide(&a, 99999, true, "").await.unwrap_err().0, StatusCode::NOT_FOUND);
        // 审批规则：默认只有关模块直接做；带风险的模块不管怎么设都要人批
        let p = policy(&db());
        assert_eq!((p["part_off"].as_str(), p["part_on"].as_str(), p["visit"].as_str()), (Some("auto"), Some("ask"), Some("ask")));
        let off = request(&db(), "weixin", "part_off", Some("mp"), "x").unwrap()["approval_id"].as_i64().unwrap();
        assert!(auto_ok(&db(), off));
        set_policy(&db(), &json!({ "part_on": "auto" })).unwrap();
        let risky = request(&db(), "weixin", "part_on", Some("favorites"), "x").unwrap()["approval_id"].as_i64().unwrap();
        assert!(!auto_ok(&db(), risky), "读本机微信库始终要人批");
        let plain = request(&db(), "weixin", "part_on", Some("mp"), "x").unwrap()["approval_id"].as_i64().unwrap();
        assert!(auto_ok(&db(), plain));
        assert_eq!(set_policy(&db(), &json!({ "delete_all": "auto" })).unwrap_err().1, "不存在此类申请：delete_all");
        assert_eq!(set_policy(&db(), &json!({ "visit": "yes" })).unwrap_err().1, "只能是 ask（要我批）或 auto（直接做）");
        db().execute("DELETE FROM approvals", []).unwrap();
        // AI 请人去看：只收 http(s)；人打开 = approved，不去 = rejected
        assert_eq!(request_visit(&db(), "file:///C:/x", "看看").unwrap_err().1, "只能是 http(s) 链接");
        assert_eq!(request_visit(&db(), "https://x.com/a b", "看看").unwrap_err().1, "只能是 http(s) 链接");
        let id = request_visit(&db(), "https://www.reddit.com/r/x/comments/1", "这条帖子的评论还没采到").unwrap()["approval_id"].as_i64().unwrap();
        assert_eq!(pending(&db())[0]["payload"]["url"], "https://www.reddit.com/r/x/comments/1");
        decide(&a, id, true, "").await.unwrap();
        assert_eq!(approval(&db(), id).unwrap()["state"], "approved");
        // 其他申请：关注关键词批准后生效；读微信会话只能是已关注的，且始终要人批；发现批准后域名开启
        assert_eq!(request_access(&db(), "follow_keyword", "帐篷", "", "", " ").unwrap_err().1, "要写理由，给人看");
        assert_eq!(request_access(&db(), "delete", "x", "", "", "r").unwrap_err().0, StatusCode::BAD_REQUEST);
        let k = request_access(&db(), "follow_keyword", "帐篷", "", "", "你最近常看露营").unwrap()["approval_id"].as_i64().unwrap();
        assert!(crate::follows::keywords(&db()).is_empty(), "没批之前不生效");
        decide(&a, k, true, "").await.unwrap();
        assert_eq!(crate::follows::keywords(&db()), vec!["帐篷"]);
        assert!(request_access(&db(), "wechat_read", "stranger", "", "", "r").is_err(), "没关注的会话不能申请");
        crate::follows::set(&db(), &json!({ "wechat": ["g@chatroom"] })).unwrap();
        set_policy(&db(), &json!({ "wechat_read": "auto" })).unwrap();
        let w = request_access(&db(), "wechat_read", "g@chatroom", "", "", "r").unwrap()["approval_id"].as_i64().unwrap();
        assert!(!auto_ok(&db(), w), "读本机微信库不管规则怎么设都要人批");
        decide(&a, w, true, "").await.unwrap();
        assert_eq!(approval(&db(), w).unwrap()["state"], "failed", "「聊天与群聊」没开就执行不了，原因记在 note");
        let d = request_access(&db(), "discover", "Example.com", "", "", "你常用这个站").unwrap()["approval_id"].as_i64().unwrap();
        decide(&a, d, true, "").await.unwrap();
        assert_eq!(store::count(&db(), "SELECT COUNT(*) FROM platforms WHERE host='example.com' AND enabled=1", []).unwrap(), 1);
    }

    #[test]
    fn days_count_new_content_per_platform() {
        let (_rm, a) = app("days");
        a.db().execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('xiaohongshu','note','n1','t','{}',?1,?1)", [store::now()]).unwrap();
        let ps = list(&a).unwrap();
        let x = ps.iter().find(|p| p["id"] == "xiaohongshu").unwrap();
        assert_eq!(x["days"].as_array().unwrap().len(), 14);
        assert_eq!(x["days"][13], 1, "今天新进的算在最后一天");
    }
}
