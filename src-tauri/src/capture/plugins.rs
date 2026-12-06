//! 插件运行时（插件系统 P2）：兼容 res-downloader 插件 API v1。
//! 插件住在 `<数据目录>/plugins/<id>/`（plugin.json + main.js），代理在请求 / 响应两个阶段按插件的 match 规则
//! 调用 `onObservation`；插件可上报资源、合成响应（intercept-request）、改写响应（modify-response）。
//! JS 跑在 QuickJS 沙箱里：每次调用一个新运行时，单次 5 秒、内存 64 MiB，没有 fetch、文件、命令。
//! （P4）：页面脚本注入（pageScripts）与页面桥（pageApi.send / onMessage ↔ onPageMessage / api.page），
//! api.capture.save 把插件给的内容存进 `<数据目录>/captures/<插件>/`，留给下载用。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::store::{self, now};

const SCRIPT_MAX: u64 = 1024 * 1024;
const FILE_MAX: u64 = 16 * 1024 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const MEM_LIMIT: usize = 64 * 1024 * 1024;
const DEFAULT_BODY_LIMIT: usize = 1024 * 1024;
const PAGE_SCRIPT_MAX: u64 = 256 * 1024;
const CAPTURE_MAX: usize = 64 * 1024 * 1024;
/// 连续失败这么多次就暂停该插件，免得一个坏插件拖慢所有请求
const FAIL_PAUSE: u32 = 20;

const CAPS: &[&str] = &[
    "observe-request", "read-request-body", "intercept-request", "observe-response", "read-response-body",
    "modify-response", "emit-resource", "process-download", "media.basic", "media.ffmpeg", "media.ffmpeg.network",
    "inject-page-script", "page-bridge", "capture-response-body", "enqueue-download", "emit-record",
];
/// 安装确认里标红的敏感能力
pub const SENSITIVE: &[&str] = &["intercept-request", "modify-response", "inject-page-script", "enqueue-download", "media.ffmpeg.network"];

#[derive(Debug, Clone)]
pub struct Rule {
    pub stage: String,
    pub host: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub method: Option<String>,
    pub content_types: Vec<String>,
    pub read_body: bool,
}

#[derive(Debug, Clone)]
pub struct PageScript {
    pub id: String,
    pub source: String,
    pub all_frames: bool,
    pub bridge: bool,
    /// (host, path, url) 任一条命中即注入
    pub matches: Vec<(String, Option<String>, Option<String>)>,
}

#[derive(Debug)]
pub struct Plugin {
    pub id: String,
    pub version: String,
    pub dir: PathBuf,
    pub manifest: Value,
    pub script: String,
    pub enabled: bool,
    pub domains: Vec<String>,
    pub caps: HashSet<String>,
    pub rules: Vec<Rule>,
    pub body_limit: usize,
    pub priority: i64,
    pub settings: Value,
    pub page_scripts: Vec<PageScript>,
    fails: Mutex<u32>,
    /// 最近的报错（时间, 内容），最多 ERR_KEEP 条，反馈诊断用
    errors: Mutex<std::collections::VecDeque<(i64, String)>>,
}

const ERR_KEEP: usize = 20;

impl Plugin {
    pub fn can(&self, cap: &str) -> bool {
        self.caps.contains(cap)
    }
}

// ---------------------------------------------------------------------------
// 通配匹配：* 匹配任意串；*.x 同时匹配 x 本身（与 res-downloader 的域名写法一致）
// ---------------------------------------------------------------------------

pub fn glob(pat: &str, s: &str) -> bool {
    let (p, s) = (pat.as_bytes(), s.as_bytes());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn host_match(pat: &str, host: &str) -> bool {
    // 比的是主机名：去掉端口（x.com:443），与 res-downloader 的 hostname() 一致
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && !h.contains(':') => h,
        _ => host,
    };
    let (pat, host) = (pat.to_ascii_lowercase(), host.to_ascii_lowercase());
    glob(&pat, &host) || pat.strip_prefix("*.").is_some_and(|base| host == base)
}

// ---------------------------------------------------------------------------
// Manifest 校验与加载
// ---------------------------------------------------------------------------

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// 校验 plugin.json，返回给安装确认用的摘要；拒绝的理由写给人看
pub fn validate(manifest: &Value, dir: &Path, official_source: bool) -> Result<Value, String> {
    let id = s(manifest, "id").ok_or("plugin.json 缺少 id")?;
    let lower = id.to_ascii_lowercase();
    if lower.starts_with("builtin.") {
        return Err(format!("插件 ID {id} 使用了保留前缀 builtin."));
    }
    if lower.starts_with("official.") && !official_source {
        return Err(format!("插件 ID {id} 使用了 official.，但来源不是 res-downloader 官方"));
    }
    // 首字符必须是字母数字："" "." ".." 拼进 plugins/ 会指向插件根或数据目录，安装时会被整个删掉
    if !id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) || id.len() > 100 {
        return Err(format!("插件 ID 不合法：{id}"));
    }
    s(manifest, "version").ok_or("plugin.json 缺少 version")?;
    if manifest["apiVersion"].as_i64() != Some(1) {
        return Err("只支持 apiVersion 1".into());
    }
    let runtime = s(manifest, "runtime").unwrap_or_default();
    if runtime != "javascript" {
        return Err(format!("暂只支持 javascript 运行时（该插件为 {runtime}）"));
    }
    let entry = s(manifest, "entry").unwrap_or_else(|| "main.js".into());
    let entry_path = safe_join(dir, &entry)?;
    let meta = std::fs::symlink_metadata(&entry_path).map_err(|_| format!("入口文件 {entry} 不存在"))?;
    if !meta.is_file() || meta.len() > SCRIPT_MAX {
        return Err(format!("入口文件 {entry} 不是普通文件或超过 1 MiB"));
    }
    let perms = &manifest["permissions"];
    let domains: Vec<String> = perms["domains"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if domains.is_empty() {
        return Err("permissions.domains 不能为空".into());
    }
    // "*.*"、"**"、"*com" 这类等同全域名（会让代理解密所有 HTTPS），只接受合法域名或 *.域名
    if let Some(bad) = domains.iter().find(|d| store::normalize_host(d).as_deref() != Some(d.as_str())) {
        return Err(format!("不接受的域名权限：{bad}（只接受 example.com 或 *.example.com）"));
    }
    let caps: Vec<String> = perms["capabilities"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if let Some(bad) = caps.iter().find(|c| !CAPS.contains(&c.as_str())) {
        return Err(format!("未知的能力：{bad}"));
    }
    if let Some(list) = manifest.get("pageScripts").filter(|v| !v.is_null()) {
        let list = list.as_array().ok_or("pageScripts 必须是数组")?;
        if !list.is_empty() && !caps.iter().any(|c| c == "inject-page-script") {
            return Err("声明了 pageScripts，但没有 inject-page-script 能力".into());
        }
        for ps in list {
            let sid = s(ps, "id").filter(|x| !x.is_empty()).ok_or("pageScripts 缺少 id")?;
            let entry = s(ps, "entry").ok_or(format!("页面脚本 {sid} 缺少 entry"))?;
            let meta = std::fs::symlink_metadata(safe_join(dir, &entry)?).map_err(|_| format!("页面脚本 {entry} 不存在"))?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > PAGE_SCRIPT_MAX {
                return Err(format!("页面脚本 {entry} 不是普通文件或超过 256 KiB"));
            }
            let m = ps["match"].as_array().filter(|a| !a.is_empty()).ok_or(format!("页面脚本 {sid} 的 match 不能为空"))?;
            for x in m {
                let h = s(x, "host").unwrap_or_default();
                if h.is_empty() || !domains.iter().any(|d| d == &h || host_match(d, &h)) {
                    return Err(format!("页面脚本 {sid} 的域名 {h} 不在 permissions.domains 里"));
                }
            }
        }
    }
    Ok(summarize(manifest))
}

/// 给安装确认 / 卡片用的摘要（不碰文件，商店条目也能用）
pub fn summarize(manifest: &Value) -> Value {
    let id = s(manifest, "id").unwrap_or_default();
    let version = s(manifest, "version").unwrap_or_default();
    let perms = &manifest["permissions"];
    let domains: Vec<String> = perms["domains"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let caps: Vec<String> = perms["capabilities"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let name = manifest["locales"]["zh-CN"]["name"].as_str().or(manifest["locales"]["zh"]["name"].as_str()).or(manifest["name"].as_str()).unwrap_or(&id).to_string();
    let name_en = manifest["locales"]["en"]["name"].as_str().or(manifest["name"].as_str()).unwrap_or(&id).to_string();
    let desc = manifest["locales"]["zh-CN"]["description"].as_str().or(manifest["locales"]["zh"]["description"].as_str()).unwrap_or("").to_string();
    json!({
        "id": id, "version": version, "name": name, "name_en": name_en, "description": desc,
        "author": manifest["author"], "domains": domains, "capabilities": caps,
        "sensitive": caps.iter().filter(|c| SENSITIVE.contains(&c.as_str())).collect::<Vec<_>>(),
        // 下载里的媒体合并 / FFmpeg / 自动下载还没做（process-download 的 WASM 处理器已支持）
        "unsupported": caps.iter().filter(|c| ["enqueue-download", "media.basic", "media.ffmpeg", "media.ffmpeg.network"].contains(&c.as_str())).collect::<Vec<_>>(),
    })
}

/// 插件目录内的相对路径：不许绝对路径、..、盘符
fn safe_join(dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    // Windows 上 "\x"、"/x" 不算 is_absolute 却会落到盘根，只放行普通路径段；
    // 反斜杠在 macOS 是普通字符，插件包两边通用，统一拒绝，免得同一个包 Windows 拒、Mac 收
    if rel.contains("..") || rel.contains(':') || rel.contains('\\') || !p.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("路径越界：{rel}"));
    }
    Ok(dir.join(p))
}

fn settings_defaults(manifest: &Value) -> Value {
    let mut out = Map::new();
    if let Some(props) = manifest["settingsSchema"]["properties"].as_object() {
        for (k, v) in props {
            if let Some(d) = v.get("default") {
                out.insert(k.clone(), d.clone());
            }
        }
    }
    Value::Object(out)
}

pub(crate) fn load_one(dir: &Path, enabled: bool) -> Result<Plugin, String> {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("plugin.json")).map_err(|e| e.to_string())?).map_err(|e| format!("plugin.json 不是合法 JSON：{e}"))?;
    let entry = s(&manifest, "entry").unwrap_or_else(|| "main.js".into());
    let script = std::fs::read_to_string(safe_join(dir, &entry)?).map_err(|e| e.to_string())?;
    let perms = &manifest["permissions"];
    let rules = manifest["match"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| Rule {
                    stage: s(r, "stage").unwrap_or_else(|| "response".into()),
                    host: s(r, "host"),
                    path: s(r, "path"),
                    url: s(r, "url"),
                    method: s(r, "method"),
                    content_types: r["contentTypes"].as_array().map(|c| c.iter().filter_map(|x| x.as_str().map(str::to_ascii_lowercase)).collect()).unwrap_or_default(),
                    read_body: r["readBody"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Plugin {
        id: s(&manifest, "id").unwrap_or_default(),
        version: s(&manifest, "version").unwrap_or_default(),
        dir: dir.to_path_buf(),
        domains: perms["domains"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        caps: perms["capabilities"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        body_limit: perms["bodyLimit"].as_u64().map(|n| n as usize).unwrap_or(DEFAULT_BODY_LIMIT),
        priority: manifest["priority"].as_i64().unwrap_or(0),
        settings: settings_defaults(&manifest),
        page_scripts: manifest["pageScripts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|ps| {
                Some(PageScript {
                    id: s(ps, "id")?,
                    source: std::fs::read_to_string(safe_join(dir, &s(ps, "entry")?).ok()?).ok()?,
                    all_frames: s(ps, "frames").as_deref() == Some("all"),
                    bridge: ps["bridge"].as_bool() == Some(true),
                    matches: ps["match"].as_array().into_iter().flatten().map(|m| (s(m, "host").unwrap_or_default(), s(m, "path"), s(m, "url"))).collect(),
                })
            })
            .collect(),
        script,
        rules,
        manifest,
        enabled,
        fails: Mutex::new(0),
        errors: Mutex::new(Default::default()),
    })
}

/// 数据目录（api.capture.save 写文件用），第一次 reload 时记下
static DATA: OnceLock<PathBuf> = OnceLock::new();

pub fn plugins_dir(data: &Path) -> PathBuf {
    data.join("plugins")
}

/// 插件注册表是进程里一份：单测并行跑时，会重新加载它的测试排队（platforms 的补装测试偶发失败，
/// 是被同时跑的退役测试把注册表换成了别的临时目录）
#[cfg(test)]
pub(crate) static REGISTRY_TEST: Mutex<()> = Mutex::new(());

fn registry() -> &'static RwLock<Arc<Vec<Arc<Plugin>>>> {
    static R: OnceLock<RwLock<Arc<Vec<Arc<Plugin>>>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(Arc::new(vec![])))
}

/// 当前加载的插件（按优先级从高到低）
pub fn loaded() -> Arc<Vec<Arc<Plugin>>> {
    registry().read().unwrap_or_else(|p| p.into_inner()).clone()
}

fn state(db: &Connection) -> Map<String, Value> {
    serde_json::from_str(&store::setting(db, "plugin_state", "{}")).unwrap_or_default()
}

/// 从磁盘重新加载全部插件（启动、安装、启停、卸载后调用）
pub fn reload(db: &Connection, data: &Path) {
    let _ = DATA.set(data.to_path_buf());
    let st = state(db);
    let mut list = vec![];
    if let Ok(dirs) = std::fs::read_dir(plugins_dir(data)) {
        // 点开头的是安装用的临时目录（.bundled-<id>、.<id>.tmp），不当插件加载
        for d in dirs.filter_map(Result::ok).filter(|d| d.path().is_dir() && !d.file_name().to_string_lossy().starts_with('.')) {
            let id = d.file_name().to_string_lossy().into_owned();
            let enabled = st.get(&id).and_then(|v| v["enabled"].as_bool()).unwrap_or(true);
            match load_one(&d.path(), enabled) {
                Ok(p) => list.push(Arc::new(p)),
                Err(e) => crate::elog!("[nuttle] 插件 {id} 加载失败：{e}"),
            }
        }
    }
    list.sort_by(|a, b| b.priority.cmp(&a.priority));
    *registry().write().unwrap_or_else(|p| p.into_inner()) = Arc::new(list);
}

/// 已安装插件清单（给控制台）
pub fn list(data: &Path) -> Vec<Value> {
    loaded()
        .iter()
        .map(|p| {
            let mut v = validate(&p.manifest, &p.dir, true).unwrap_or_else(|e| json!({ "id": p.id, "error": e }));
            v["enabled"] = json!(p.enabled);
            v["source"] = json!(if p.id.starts_with("official.") { "official" } else { "community" });
            v["paused"] = json!(*p.fails.lock().unwrap_or_else(|x| x.into_inner()) >= FAIL_PAUSE);
            v["errors"] = json!(p.errors.lock().unwrap_or_else(|x| x.into_inner()).iter().map(|(t, e)| json!({ "ts": t, "error": e })).collect::<Vec<_>>());
            v["dir"] = json!(p.dir.strip_prefix(data).unwrap_or(&p.dir).to_string_lossy());
            v
        })
        .collect()
}

/// 从一个插件文件夹安装（复制进数据目录）。`official_source` 只在来源是 res-downloader 官方目录时为 true
pub fn install_dir(db: &Connection, data: &Path, src: &Path, official_source: bool) -> Result<Value, String> {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(src.join("plugin.json")).map_err(|_| "文件夹里没有 plugin.json".to_string())?).map_err(|e| format!("plugin.json 不是合法 JSON：{e}"))?;
    let summary = validate(&manifest, src, official_source)?;
    let id = summary["id"].as_str().unwrap_or_default().to_string();
    let dest = plugins_dir(data).join(&id);
    let tmp = plugins_dir(data).join(format!(".{id}.tmp"));
    std::fs::remove_dir_all(&tmp).ok();
    copy_tree(src, &tmp, 0)?;
    // copy_tree 跳过 dist/tests 等目录，入口若在里面会「装成功却加载失败」：对复制结果再验一次
    if let Err(e) = validate(&manifest, &tmp, official_source) {
        std::fs::remove_dir_all(&tmp).ok();
        return Err(e);
    }
    std::fs::remove_dir_all(&dest).ok();
    std::fs::rename(&tmp, &dest).map_err(|e| format!("安装失败：{e}"))?;
    reload(db, data);
    Ok(summary)
}

/// 复制插件文件：不跟符号链接、单文件 ≤ 16 MiB、跳过 .git、tests、dist（打包产物）
fn copy_tree(src: &Path, dst: &Path, depth: usize) -> Result<(), String> {
    if depth > 6 {
        return Err("插件目录层级过深".into());
    }
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())?.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        if [".git", ".github", "tests", "node_modules", "dist"].contains(&name.as_str()) {
            continue;
        }
        let meta = std::fs::symlink_metadata(e.path()).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err(format!("不接受符号链接：{name}"));
        }
        if meta.is_dir() {
            copy_tree(&e.path(), &dst.join(&name), depth + 1)?;
        } else if meta.len() > FILE_MAX {
            return Err(format!("文件超过 16 MiB：{name}"));
        } else {
            std::fs::copy(e.path(), dst.join(&name)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn set_enabled(db: &Connection, data: &Path, id: &str, enabled: bool) -> rusqlite::Result<()> {
    let mut st = state(db);
    st.insert(id.to_string(), json!({ "enabled": enabled }));
    store::set_setting(db, "plugin_state", &Value::Object(st).to_string())?;
    reload(db, data);
    Ok(())
}

pub fn uninstall(db: &Connection, data: &Path, id: &str) -> Result<bool, String> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) || id.starts_with('.') {
        return Err("插件 ID 不合法".into());
    }
    let dir = plugins_dir(data).join(id);
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    reload(db, data);
    Ok(true)
}

/// 随应用内置的插件：源码在仓库 plugins/ 下，编译进程序，市场里一键安装
const BUNDLED: &[(&str, &[(&str, &str)])] = &[
    (
        "nuttle.wechat-extra",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.wechat-extra/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.wechat-extra/main.js")),
        ],
    ),
    (
        "nuttle.x-extra",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.x-extra/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.x-extra/main.js")),
        ],
    ),
    (
        "nuttle.amazon",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.amazon/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.amazon/main.js")),
        ],
    ),
    (
        "nuttle.reddit",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.reddit/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.reddit/main.js")),
        ],
    ),
    (
        "nuttle.wechat-mp",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.wechat-mp/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.wechat-mp/main.js")),
            ("page.js", include_str!("../../../plugins/nuttle.wechat-mp/page.js")),
        ],
    ),
    (
        "nuttle.xiaohongshu",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.xiaohongshu/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.xiaohongshu/main.js")),
        ],
    ),
    (
        "nuttle.youtube",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.youtube/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.youtube/main.js")),
        ],
    ),
    (
        "nuttle.kuaishou",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.kuaishou/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.kuaishou/main.js")),
        ],
    ),
    (
        "nuttle.tiktok",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.tiktok/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.tiktok/main.js")),
        ],
    ),
    (
        "nuttle.instagram",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.instagram/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.instagram/main.js")),
        ],
    ),
    (
        "nuttle.feishu-docs",
        &[
            ("plugin.json", include_str!("../../../plugins/nuttle.feishu-docs/plugin.json")),
            ("main.js", include_str!("../../../plugins/nuttle.feishu-docs/main.js")),
        ],
    ),
];

/// 内置插件取代的第三方插件：装上内置版后停用旧的，旧插件存下的资源改记到内置版名下（groupKey 相同，接着合并）
const REPLACES: &[(&str, &str)] = &[("nuttle.xiaohongshu", "official.xiaohongshu")];

/// 内置插件清单（带摘要），市场据此显示版本与可更新
pub fn bundled_plugins() -> Vec<Value> {
    BUNDLED
        .iter()
        .filter_map(|(_, files)| files.iter().find(|(n, _)| *n == "plugin.json").and_then(|(_, t)| serde_json::from_str::<Value>(t).ok()))
        .map(|m| {
            let mut v = summarize(&m);
            v["bundled"] = json!(true);
            v
        })
        .collect()
}

/// 安装内置插件：先写到临时目录，再走和文件夹安装同一套校验
pub fn install_bundled_plugin(db: &Connection, data: &Path, id: &str) -> Result<Value, String> {
    let (_, files) = BUNDLED.iter().find(|(i, _)| *i == id).ok_or(format!("没有内置插件 {id}"))?;
    let tmp = plugins_dir(data).join(format!(".bundled-{id}"));
    std::fs::remove_dir_all(&tmp).ok();
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    for (name, text) in files.iter() {
        std::fs::write(tmp.join(name), text).map_err(|e| e.to_string())?;
    }
    let r = install_dir(db, data, &tmp, false);
    std::fs::remove_dir_all(&tmp).ok();
    if r.is_ok() {
        retire_replaced(db, data)?;
    }
    r
}

/// 内置插件取代了旧插件：旧插件卸掉，资源与下载记录改记到新插件，两边都有的（同 gkey）只留新的。
/// 安装内置插件时、以及每次启动时都跑一遍——只停用不卸载的话，旧插件会被重新启用、接着重复采集，
/// 插件页还会多出一张同名卡（小红书出过）。
pub fn retire_replaced(db: &Connection, data: &Path) -> Result<(), String> {
    let installed = |id: &str| plugins_dir(data).join(id).join("plugin.json").exists();
    for (new, old) in REPLACES.iter().filter(|(n, o)| installed(n) && (installed(o) || has_resources(db, o))) {
        let q = |sql: &str| db.execute(sql, params![new, old]).map_err(|e| e.to_string());
        q("UPDATE OR IGNORE resources SET plugin=?1 WHERE plugin=?2")?;
        // 留下的旧行都和新插件重复：先把它们的下载记录改指到新插件的同一条，再删
        q("UPDATE OR IGNORE downloads SET resource_id=(SELECT n.id FROM resources n JOIN resources o ON n.gkey=o.gkey            WHERE o.id=downloads.resource_id AND n.plugin=?1) WHERE resource_id IN (SELECT id FROM resources WHERE plugin=?2)")?;
        q("DELETE FROM resources WHERE plugin=?2 AND ?1 IS NOT NULL")?;
        q("UPDATE downloads SET plugin=?1 WHERE plugin=?2")?;
        uninstall(db, data, old)?;
    }
    Ok(())
}

fn has_resources(db: &Connection, plugin: &str) -> bool {
    db.query_row("SELECT 1 FROM resources WHERE plugin=?1 LIMIT 1", [plugin], |_| Ok(())).is_ok()
}

/// res-downloader 的插件目录。Win：%APPDATA%\res-downloader\plugins；
/// macOS：它的数据目录是 ~/Library/Preferences/res-downloader（见其），插件在下面的 plugins
pub fn resd_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Preferences/res-downloader/plugins"));
    #[cfg(not(target_os = "macos"))]
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("res-downloader").join("plugins"))
}

/// 本机 res-downloader 已装的插件（见 resd_root），供「从 res-downloader 导入」
pub fn resd_plugins() -> Vec<Value> {
    let Some(root) = resd_root() else { return vec![] };
    let Ok(dirs) = std::fs::read_dir(&root) else { return vec![] };
    dirs.filter_map(Result::ok)
        .filter(|d| d.path().join("plugin.json").exists())
        .filter_map(|d| {
            let m: Value = serde_json::from_str(&std::fs::read_to_string(d.path().join("plugin.json")).ok()?).ok()?;
            let mut v = validate(&m, &d.path(), true).unwrap_or_else(|e| json!({ "id": m["id"], "error": e }));
            v["path"] = json!(d.path().to_string_lossy());
            Some(v)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 匹配与调用
// ---------------------------------------------------------------------------

/// 有已启用插件声明了这个域名：代理需要解密它
pub fn wants_host(host: &str) -> bool {
    loaded().iter().any(|p| p.enabled && p.domains.iter().any(|d| host_match(d, host)))
}

pub struct Req<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub host: &'a str,
    pub path: &'a str,
}

/// 这一阶段命中的插件与规则（插件已启用、域名在权限内、有观察能力、规则匹配）
pub fn matches(stage: &str, r: &Req, content_type: &str) -> Vec<(Arc<Plugin>, bool)> {
    let need = if stage == "request" { "observe-request" } else { "observe-response" };
    let ctype = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    loaded()
        .iter()
        .filter(|p| p.enabled && p.can(need) && *p.fails.lock().unwrap_or_else(|x| x.into_inner()) < FAIL_PAUSE)
        .filter(|p| p.domains.iter().any(|d| host_match(d, r.host)))
        .filter_map(|p| {
            let hit: Vec<&Rule> = p
                .rules
                .iter()
                .filter(|x| x.stage == stage)
                .filter(|x| x.host.as_deref().is_none_or(|h| host_match(h, r.host)))
                .filter(|x| x.path.as_deref().is_none_or(|g| glob(g, r.path)))
                .filter(|x| x.url.as_deref().is_none_or(|g| glob(g, r.url)))
                .filter(|x| x.method.as_deref().is_none_or(|m| m.eq_ignore_ascii_case(r.method)))
                .filter(|x| x.content_types.is_empty() || x.content_types.iter().any(|c| glob(c, &ctype)))
                .collect();
            if hit.is_empty() {
                return None;
            }
            let body_cap = if stage == "request" { "read-request-body" } else { "read-response-body" };
            Some((p.clone(), hit.iter().any(|x| x.read_body) && p.can(body_cap)))
        })
        .collect()
}

fn correlations() -> &'static Mutex<HashMap<String, Vec<Value>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<Value>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

const PRELUDE: &str = r#"
var __emitted = [];
var __page = __canPage ? {
  send: function (id, m) { return __pageSend(String(id), JSON.stringify(m)); },
  broadcast: function (f, m) { return __pageBroadcast(JSON.stringify(f || {}), JSON.stringify(m)); },
  sessions: function (f) { return JSON.parse(__pageSessions(JSON.stringify(f || {}))); }
} : undefined;
var __capture = __canCapture ? {
  save: function (d) {
    var r = typeof d === 'string' ? __capText(d)
      : __capBytes(Array.from(d instanceof ArrayBuffer ? new Uint8Array(d) : new Uint8Array(d.buffer, d.byteOffset, d.byteLength)));
    if (!r) throw new Error('capture save failed');
    return JSON.parse(r);
  }
} : undefined;
var api = {
  pluginVersion: __ver,
  log: function (m) { __log(String(m)); },
  emit: function (r) { __emitted.push(r); },
  upsert: function (r) { __emitted.push(r); },
  correlate: {
    register: function (v) { __corrReg(JSON.stringify(v)); },
    find: function (u) { return JSON.parse(__corrFind(String(u))); }
  }
};
if (__page) api.page = __page;
if (__capture) api.capture = __capture;
"#;

/// 调一次 onObservation：返回 (插件返回值, 上报的资源)。超时、异常都给出原因
pub fn observe(p: &Plugin, observation: &Value) -> Result<(Value, Vec<Value>), String> {
    call_hook(p, "onObservation", &[observation.clone()])
}

/// 调插件的任意全局钩子（onObservation / createDownloadPlan / refreshResource），最后一个参数是 api。
/// 钩子不存在时返回 null（与 res-downloader 一致：没实现就走宿主默认）
pub fn call_hook(p: &Plugin, hook: &str, args: &[Value]) -> Result<(Value, Vec<Value>), String> {
    if !hook.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("钩子名不合法：{hook}"));
    }
    use rquickjs::{Context, Function, Runtime};
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(MEM_LIMIT);
    let deadline = Instant::now() + CALL_TIMEOUT;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    let log_on = p.settings["enableLog"].as_bool() == Some(true);
    let id = p.id.clone();
    let res = ctx.with(|ctx| -> Result<String, String> {
        let g = ctx.globals();
        let fail = |ctx: &rquickjs::Ctx, what: &str| {
            let e = ctx.catch();
            let msg = e.as_exception().and_then(|x| x.message()).unwrap_or_else(|| format!("{e:?}"));
            format!("{what}：{msg}")
        };
        g.set("__ver", p.version.clone()).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__log", Function::new(ctx.clone(), move |m: String| {
            if log_on {
                crate::elog!("[plugin {pid}] {m}");
            }
        }).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__corrReg", Function::new(ctx.clone(), move |v: String| {
            if let Ok(v) = serde_json::from_str::<Value>(&v) {
                let mut c = correlations().lock().unwrap_or_else(|x| x.into_inner());
                let list = c.entry(pid.clone()).or_default();
                list.push(v);
                if list.len() > 5000 {
                    list.drain(..1000);
                }
            }
        }).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__corrFind", Function::new(ctx.clone(), move |u: String| -> String {
            let c = correlations().lock().unwrap_or_else(|x| x.into_inner());
            let hits: Vec<Value> = c.get(&pid).into_iter().flatten()
                .filter(|v| v["aliases"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(u.as_str()))))
                .map(|v| json!({ "groupKey": v["groupKey"], "trackId": v["trackId"], "role": v["role"] }))
                .collect();
            Value::Array(hits).to_string()
        }).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        g.set("__canPage", p.can("page-bridge")).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__pageSend", Function::new(ctx.clone(), move |sid: String, m: String| page_send(&pid, &sid, &m)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__pageBroadcast", Function::new(ctx.clone(), move |f: String, m: String| -> u32 {
            let f: Value = serde_json::from_str(&f).unwrap_or(Value::Null);
            page_targets(&pid, &f).iter().filter(|x| page_send(&pid, &x.id, &m)).count() as u32
        }).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__pageSessions", Function::new(ctx.clone(), move |f: String| -> String {
            let f: Value = serde_json::from_str(&f).unwrap_or(Value::Null);
            Value::Array(page_targets(&pid, &f).iter().map(|x| x.info()).collect()).to_string()
        }).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        g.set("__canCapture", p.can("capture-response-body")).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__capText", Function::new(ctx.clone(), move |t: String| capture_save(&pid, t.as_bytes())).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let pid = id.clone();
        g.set("__capBytes", Function::new(ctx.clone(), move |b: Vec<u8>| capture_save(&pid, &b)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        g.set("__argsJson", Value::Array(args.to_vec()).to_string()).map_err(|e| e.to_string())?;
        ctx.eval::<(), _>(PRELUDE).map_err(|_| fail(&ctx, "运行环境初始化失败"))?;
        ctx.eval::<(), _>(p.script.as_str()).map_err(|_| fail(&ctx, "插件脚本出错"))?;
        ctx.eval::<String, _>(format!(
            "JSON.stringify({{ r: (typeof {hook} === 'function' ? {hook}.apply(null, JSON.parse(__argsJson).concat([api])) : null) || null, e: __emitted }})"
        ))
        .map_err(|_| fail(&ctx, &format!("{hook} 出错")))
    });
    let mut fails = p.fails.lock().unwrap_or_else(|x| x.into_inner());
    match res {
        Ok(text) => {
            *fails = 0;
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let mut resources: Vec<Value> = v["e"].as_array().cloned().unwrap_or_default();
            resources.extend(v["r"]["resources"].as_array().cloned().unwrap_or_default());
            Ok((v["r"].clone(), resources))
        }
        Err(e) => {
            *fails += 1;
            let e = if Instant::now() > deadline { format!("执行超过 {} 秒，已中断", CALL_TIMEOUT.as_secs()) } else { e };
            let mut errs = p.errors.lock().unwrap_or_else(|x| x.into_inner());
            if errs.len() >= ERR_KEEP {
                errs.pop_front();
            }
            errs.push_back((chrono::Utc::now().timestamp(), e.chars().take(300).collect()));
            Err(e)
        }
    }
}

/// api.capture.save：存进 `<数据目录>/captures/<插件>/<key>`，返回 `{captureKey, size}`；失败返回空串（JS 侧抛错）
fn capture_save(plugin: &str, data: &[u8]) -> String {
    let (Some(root), Some(key)) = (DATA.get(), random_hex(16)) else { return String::new() };
    if data.len() > CAPTURE_MAX {
        return String::new();
    }
    let dir = root.join("captures").join(plugin);
    match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(&key), data)) {
        Ok(()) => json!({ "captureKey": key, "size": data.len() }).to_string(),
        Err(e) => {
            crate::elog!("[nuttle] 插件 {plugin} 的 capture 写入失败：{e}");
            String::new()
        }
    }
}

fn random_hex(n: usize) -> Option<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

// ---------------------------------------------------------------------------
// 页面脚本与页面桥（与 res-downloader 同语义）：HTML 响应里注入插件的页面脚本；
// 页面通过同源地址 `<页面>/.well-known/nuttle/page-bridge/<会话>/<令牌>/<动作>` 和插件对话，
// 这个地址由代理拦下处理，不会发到网站。
// ---------------------------------------------------------------------------

pub const BRIDGE_PREFIX: &str = "/.well-known/nuttle/page-bridge/";
pub const PAGE_MSG_MAX: usize = 64 * 1024;
const PAGE_SESSIONS_PER_PLUGIN: usize = 32;
const PAGE_IDLE: Duration = Duration::from_secs(300);

pub struct PageSession {
    pub id: String,
    token: String,
    pub plugin: String,
    pub script: String,
    pub page_url: String,
    pub host: String,
    pub origin: String,
    created: Instant,
    last: Mutex<Instant>,
    window: Mutex<(Instant, u32)>,
    /// 发给页面的消息（事件流订阅；没人订阅时消息丢弃）
    pub tx: tokio::sync::broadcast::Sender<String>,
}

impl PageSession {
    /// 有事件流连着就算忙，不会被清掉
    pub fn busy(&self) -> bool {
        self.tx.receiver_count() > 0
    }
    pub fn touch(&self) {
        *self.last.lock().unwrap_or_else(|x| x.into_inner()) = Instant::now();
    }
    fn idle(&self) -> Duration {
        self.last.lock().unwrap_or_else(|x| x.into_inner()).elapsed()
    }
    pub fn info(&self) -> Value {
        json!({ "pageSessionId": self.id, "scriptId": self.script, "pageUrl": self.page_url, "origin": self.origin })
    }
    /// 每 10 秒最多 100 条页面消息
    pub fn allow_message(&self) -> bool {
        let mut w = self.window.lock().unwrap_or_else(|x| x.into_inner());
        if w.0.elapsed() >= Duration::from_secs(10) {
            *w = (Instant::now(), 0);
        }
        w.1 += 1;
        self.touch();
        w.1 <= 100
    }
}

fn pages() -> &'static Mutex<HashMap<String, Arc<PageSession>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<PageSession>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn prune(m: &mut HashMap<String, Arc<PageSession>>) {
    m.retain(|_, s| s.busy() || s.idle() <= PAGE_IDLE);
}

fn create_session(plugin: &str, script: &str, page_url: &str, host: &str) -> Option<Arc<PageSession>> {
    let mut m = pages().lock().unwrap_or_else(|x| x.into_inner());
    prune(&mut m);
    let mine: Vec<&Arc<PageSession>> = m.values().filter(|s| s.plugin == plugin).collect();
    if mine.len() >= PAGE_SESSIONS_PER_PLUGIN {
        // 满了：挤掉最早的空闲会话；全都忙就不给新页面开桥
        let oldest = mine.iter().filter(|s| !s.busy()).min_by_key(|s| s.created)?.id.clone();
        m.remove(&oldest);
    }
    let (scheme, rest) = page_url.split_once("://").unwrap_or(("https", page_url));
    let s = Arc::new(PageSession {
        id: random_hex(16)?,
        token: random_hex(24)?,
        plugin: plugin.into(),
        script: script.into(),
        page_url: page_url.into(),
        host: host.into(),
        origin: format!("{scheme}://{}", rest.split('/').next().unwrap_or("")),
        created: Instant::now(),
        last: Mutex::new(Instant::now()),
        window: Mutex::new((Instant::now(), 0)),
        tx: tokio::sync::broadcast::channel(64).0,
    });
    m.insert(s.id.clone(), s.clone());
    Some(s)
}

/// 会话 + 令牌都对上才算数
pub fn page_session(id: &str, token: &str) -> Option<Arc<PageSession>> {
    let mut m = pages().lock().unwrap_or_else(|x| x.into_inner());
    prune(&mut m);
    let s = m.get(id).filter(|s| s.token == token)?.clone();
    s.touch();
    Some(s)
}

pub fn page_alive(id: &str) -> bool {
    pages().lock().unwrap_or_else(|x| x.into_inner()).contains_key(id)
}

pub fn close_session(id: &str) {
    pages().lock().unwrap_or_else(|x| x.into_inner()).remove(id);
}

fn page_targets(plugin: &str, f: &Value) -> Vec<Arc<PageSession>> {
    let want = |k: &str| f[k].as_str().filter(|v| !v.is_empty());
    pages()
        .lock()
        .unwrap_or_else(|x| x.into_inner())
        .values()
        .filter(|s| s.plugin == plugin)
        .filter(|s| want("pageSessionId").is_none_or(|v| v == s.id))
        .filter(|s| want("scriptId").is_none_or(|v| v == s.script))
        .filter(|s| want("pageUrl").is_none_or(|v| glob(v, &s.page_url)))
        .filter(|s| want("host").is_none_or(|v| host_match(v, &s.host)))
        .cloned()
        .collect()
}

/// api.page.send：发给本插件的某个页面会话；会话不在、没人在听、消息过大都返回 false
fn page_send(plugin: &str, sid: &str, msg: &str) -> bool {
    if msg.len() > PAGE_MSG_MAX {
        return false;
    }
    let s = pages().lock().unwrap_or_else(|x| x.into_inner()).get(sid).filter(|s| s.plugin == plugin).cloned();
    s.is_some_and(|s| s.tx.send(msg.to_string()).is_ok())
}

/// 页面发来的一条消息交给插件的 onPageMessage；插件产出的资源入库
/// `db` 是取锁的函数而不是连接：插件 JS 最多跑 5 秒，期间不能持着全局库锁（代理每个请求都要拿它判断要不要解密），
/// 只在入库那一下拿
pub fn page_message<G: std::ops::Deref<Target = Connection>>(db: impl Fn() -> G, s: &PageSession, message: Value) -> Value {
    let Some(p) = loaded().iter().find(|p| p.id == s.plugin && p.enabled && p.can("page-bridge")).cloned() else {
        return json!({ "ok": false, "error": "plugin is not active" });
    };
    let ctx = json!({ "settings": p.settings, "pageSessionId": s.id, "scriptId": s.script, "pageUrl": s.page_url, "origin": s.origin });
    match call_hook(&p, "onPageMessage", &[message, ctx]) {
        Err(e) => {
            crate::elog!("[nuttle] 插件 {} 的 onPageMessage 失败：{e}", p.id);
            json!({ "ok": false, "error": "plugin page message failed" })
        }
        Ok((mut ret, res)) => {
            if !res.is_empty() {
                if let Err(e) = save_resources(&db(), &p, &res) {
                    crate::elog!("[nuttle] 插件 {} 的资源入库失败：{e}", p.id);
                }
            }
            let Some(o) = ret.as_object_mut() else {
                return json!({ "ok": false, "error": "plugin does not handle page messages" });
            };
            o.remove("resources");
            // ponytail: 自动下载等 P3 的下载器做完再接
            if o.get("autoDownload") == Some(&json!(true)) && o.get("ok") == Some(&json!(true)) {
                o.insert("ok".into(), json!(false));
                o.insert("error".into(), json!("automatic download is not available yet"));
            }
            ret
        }
    }
}

/// 一段要注入页面的脚本（已建好页面桥会话）
#[derive(Clone)]
pub struct Injection {
    plugin: String,
    version: String,
    script: String,
    source: String,
    all_frames: bool,
    /// 要页面桥；会话等确认响应真是要注入的 HTML 时才开（open_bridges），见那里的说明
    bridge: bool,
    bridge_base: String,
}

/// 这个页面请求要注入哪些页面脚本（只是候选：请求阶段还不知道响应是不是 HTML）
pub fn page_scripts(r: &Req) -> Vec<Injection> {
    let mut out = vec![];
    for p in loaded().iter().filter(|p| p.enabled && p.can("inject-page-script") && !p.page_scripts.is_empty()) {
        if *p.fails.lock().unwrap_or_else(|x| x.into_inner()) >= FAIL_PAUSE {
            continue;
        }
        for ps in &p.page_scripts {
            let hit = ps.matches.iter().any(|(h, path, url)| {
                host_match(h, r.host) && path.as_deref().is_none_or(|g| glob(g, r.path)) && url.as_deref().is_none_or(|g| glob(g, r.url))
            });
            if !hit {
                continue;
            }
            let bridge = ps.bridge && p.can("page-bridge");
            out.push(Injection { plugin: p.id.clone(), version: p.version.clone(), script: ps.id.clone(), source: ps.source.clone(), all_frames: ps.all_frames, bridge, bridge_base: String::new() });
        }
    }
    out
}

/// 确认响应是要注入的 HTML 后再开页面桥会话。以前在请求阶段就开：页面上几十个命中的 GET（图片、JS、XHR）
/// 每个都建一个空闲会话，按每插件 32 个上限把真正页面那个挤掉，页面脚本随后的桥接请求全是 403
pub fn open_bridges(list: &mut [Injection], page_url: &str, host: &str) {
    for i in list.iter_mut().filter(|i| i.bridge && i.bridge_base.is_empty()) {
        i.bridge_base = create_session(&i.plugin, &i.script, page_url, host).map(|s| format!("{BRIDGE_PREFIX}{}/{}/", s.id, s.token)).unwrap_or_default();
    }
}

/// 把页面脚本插到 `<head ...>` 之后。页面有 CSP 时：能拿到 nonce 就带上，不允许内联脚本又没 nonce 就不注入（返回 None）
pub fn inject_html(body: &str, csp: &[String], list: &[Injection]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    let head = lower.find("<head")?;
    let at = head + lower[head..].find('>')? + 1;
    let nonce = script_nonce(body, &lower).or_else(|| csp.iter().find_map(|c| c.split("'nonce-").nth(1).and_then(|x| x.split('\'').next()).map(str::to_string)));
    if nonce.is_none() && !csp.is_empty() && !csp.iter().any(|c| c.to_ascii_lowercase().contains("'unsafe-inline'")) {
        return None;
    }
    let tags: String = list.iter().map(|i| script_tag(i, nonce.as_deref())).collect();
    Some(format!("{}{tags}{}", &body[..at], &body[at..]))
}

/// 页面里第一个 `<script nonce="...">` 的 nonce
fn script_nonce(body: &str, lower: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = lower[from..].find("<script") {
        let start = from + i;
        let end = start + lower[start..].find('>')?;
        if let Some(n) = lower[start..end].find("nonce=") {
            let v = &body[start + n + 6..end];
            let q = v.chars().next()?;
            let v = if q == '"' || q == '\'' { v[1..].split(q).next()? } else { v.split(|c: char| c.is_whitespace()).next()? };
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
        from = end;
    }
    None
}

fn esc_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 页面脚本外壳：提供 pageApi（send / onMessage；commands 与 capture 属下载，P3 前返回不可用），
/// 插件脚本作为 async 函数体执行。与 res-downloader 的 buildPageScriptTag 同构
fn script_tag(i: &Injection, nonce: Option<&str>) -> String {
    let js = |v: &str| Value::String(v.into()).to_string();
    // 插件源码里的 </script 会提前结束标签
    let mut src = String::with_capacity(i.source.len());
    let mut rest = i.source.as_str();
    while let Some(k) = rest.to_ascii_lowercase().find("</script") {
        src.push_str(&rest[..k]);
        src.push_str("<\\/script");
        rest = &rest[k + 8..];
    }
    src.push_str(rest);
    let safe = |v: &str| v.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect::<String>();
    let boot = BOOT
        .replace("%CFG%", &format!(
            "var pluginId={},pluginVersion={},scriptId={},pageSessionId={},bridgeBase={};{}",
            js(&i.plugin), js(&i.version), js(&i.script),
            js(i.bridge_base.split('/').nth(4).unwrap_or("")), js(&i.bridge_base),
            if i.all_frames { "" } else { "if(window.top!==window)return;" }
        ))
        .replace("%SOURCE%", &src)
        .replace("%NAME%", &format!("{}/{}", safe(&i.plugin), safe(&i.script)));
    let nonce = nonce.map(|n| format!(" nonce=\"{}\"", esc_attr(n))).unwrap_or_default();
    format!("<script data-nuttle-page-script=\"{}\"{nonce}>{boot}</script>", esc_attr(&format!("{}:{}", i.plugin, i.script)))
}

const BOOT: &str = r#"(function(){"use strict";%CFG%
var listeners=[],nativeFetch=window.fetch&&window.fetch.bind(window),NativeEventSource=window.EventSource;
function unavailable(what){return Promise.reject(new Error(what+" is unavailable"));}
var pageApi=Object.freeze({pluginId:pluginId,pluginVersion:pluginVersion,scriptId:scriptId,pageSessionId:pageSessionId,
commands:Object.freeze({claim:function(){return unavailable("page command");},report:function(){return unavailable("page command");}}),
send:function(message){if(!bridgeBase||!nativeFetch)return unavailable("page bridge");var body=JSON.stringify(message);if(body.length>65536)return Promise.reject(new Error("page message is too large"));return nativeFetch(bridgeBase+"message",{method:"POST",headers:{"Content-Type":"application/json"},body:body,credentials:"same-origin",cache:"no-store"}).then(function(r){return r.json();});},
capture:Object.freeze({start:function(){return unavailable("page capture");},write:function(){return unavailable("page capture");},complete:function(){return unavailable("page capture");},abort:function(){return unavailable("page capture");}}),
onMessage:function(listener){if(typeof listener!=="function")throw new TypeError("listener must be a function");listeners.push(listener);return function(){var i=listeners.indexOf(listener);if(i>=0)listeners.splice(i,1);};}});
if(bridgeBase&&NativeEventSource){var events=new NativeEventSource(bridgeBase+"events");events.addEventListener("message",function(event){try{var message=JSON.parse(event.data);listeners.slice().forEach(function(l){try{l(message);}catch(e){console.warn("nuttle page listener failed",e);}});}catch(e){console.warn("nuttle page message is invalid",e);}});window.addEventListener("pagehide",function(){try{if(navigator.sendBeacon)navigator.sendBeacon(bridgeBase+"close","");events.close();}catch(e){}},{once:true});}
Promise.resolve((async function(pageApi){
%SOURCE%
}).call(window,pageApi)).catch(function(error){console.warn("nuttle page script failed",error);});
})();
//# sourceURL=nuttle://%NAME%.js
"#;

/// 观察结果快照（与 res-downloader Observation 同形）
pub fn observation(p: &Plugin, stage: &str, r: &Req, req_headers: &Value, req_body: Option<(&str, bool)>, res: Option<(u16, &Value, &str, Option<(&str, bool)>)>) -> Value {
    let mut request = json!({ "method": r.method, "url": r.url, "host": r.host, "path": r.path, "headers": req_headers });
    if let Some((b, trunc)) = req_body {
        request["body"] = json!(b);
        request["truncated"] = json!(trunc);
    }
    let mut o = json!({ "stage": stage, "request": request, "settings": p.settings });
    if let Some((status, headers, ctype, body)) = res {
        let mut response = json!({ "statusCode": status, "headers": headers, "contentType": ctype });
        if let Some((b, trunc)) = body {
            response["body"] = json!(b);
            response["truncated"] = json!(trunc);
        }
        o["response"] = response;
    }
    o
}

/// 某条观察结果是否命中这个插件的规则；命中时返回「要不要读正文」（回放与代理同一套规则）
fn rule_hit(p: &Plugin, obs: &Value) -> Option<bool> {
    let stage = obs["stage"].as_str().unwrap_or("response");
    let req = &obs["request"];
    let r = Req {
        method: req["method"].as_str().unwrap_or("GET"),
        url: req["url"].as_str().unwrap_or(""),
        host: req["host"].as_str().unwrap_or(""),
        path: req["path"].as_str().unwrap_or(""),
    };
    let ctype = obs["response"]["contentType"].as_str().unwrap_or("");
    let need = if stage == "request" { "observe-request" } else { "observe-response" };
    if !p.can(need) || !p.domains.iter().any(|d| host_match(d, r.host)) {
        return None;
    }
    let ct = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let hit: Vec<&Rule> = p
        .rules
        .iter()
        .filter(|x| x.stage == stage)
        .filter(|x| x.host.as_deref().is_none_or(|h| host_match(h, r.host)))
        .filter(|x| x.path.as_deref().is_none_or(|g| glob(g, r.path)))
        .filter(|x| x.url.as_deref().is_none_or(|g| glob(g, r.url)))
        .filter(|x| x.method.as_deref().is_none_or(|m| m.eq_ignore_ascii_case(r.method)))
        .filter(|x| x.content_types.is_empty() || x.content_types.iter().any(|c| glob(c, &ct)))
        .collect();
    let body_cap = if stage == "request" { "read-request-body" } else { "read-response-body" };
    (!hit.is_empty()).then(|| hit.iter().any(|x| x.read_body) && p.can(body_cap))
}

/// 插件交回的合成记录（`emit-record`）：onObservation 返回 `records: [{path, data}]`，
/// 宿主把它当作同一域名下的一条原始记录（`https://<host><path>`）入库，再交给映射卡解析——
/// 与视频号插件把数据发到 /nuttle/wechat 是同一条链路，只是不用绕页面脚本。
/// 路径限定在 /nuttle/ 下，免得插件冒充网站真实接口；data 必须是对象或数组。返回 (地址, 正文)
pub fn emitted_records(p: &Plugin, host: &str, ret: &Value) -> Vec<(String, String)> {
    if !p.can("emit-record") || host.is_empty() {
        return vec![];
    }
    ret["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let path = r["path"].as_str().filter(|x| x.starts_with("/nuttle/") && !x.contains(".."))?;
            matches!(r["data"], Value::Object(_) | Value::Array(_)).then(|| (format!("https://{host}{path}"), r["data"].to_string()))
        })
        .collect()
}

/// 浏览器扩展交来的 JSON 响应也过一遍插件：X、Reddit 这些平台的卡只认插件交回的记录，
/// 以前插件只在系统代理里跑，只装扩展时原始包存下了、实体却出不来。规则与代理收到响应时同一套；
/// 扩展拿不到响应头，按 application/json 观察。交回的记录、资源照常入库
pub fn on_ingest<G: std::ops::Deref<Target = Connection>>(db: impl Fn() -> G, batch: &[Value]) {
    for rec in batch.iter().filter(|r| r["source"] == "extension") {
        let Some(url) = rec["url"].as_str() else { continue };
        let body = match &rec["body"] {
            Value::Null => continue,
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        run_response(&db, url, "application/json", &body);
    }
}

/// 一个响应交给命中的插件：资源入库、交回的记录入库解析。返回交回的记录条数。
/// 浏览器扩展交来的 JSON（上面）与应用自己取的页面（文件传输助手里的公众号文章）共用
pub fn run_response<G: std::ops::Deref<Target = Connection>>(db: impl Fn() -> G, url: &str, ctype: &str, body: &str) -> usize {
    let mut n = 0;
    {
        let (host, path) = store::split_url(url);
        let r = Req { method: "GET", url, host: &host, path: &path };
        for (p, _) in matches("response", &r, ctype) {
            let obs = observation(&p, "response", &r, &json!({}), None, Some((200, &json!({}), ctype, Some((body, false)))));
            let ret = match observe(&p, &obs) {
                Ok((ret, res)) => {
                    if !res.is_empty() {
                        if let Err(e) = save_resources(&db(), &p, &res) {
                            crate::elog!("[nuttle] 插件 {} 的资源入库失败：{e}", p.id);
                        }
                    }
                    ret
                }
                Err(e) => {
                    crate::elog!("[nuttle] 插件 {} 处理 {path} 失败：{e}", p.id);
                    continue;
                }
            };
            let source = format!("plugin:{}", p.id);
            let recs: Vec<Value> = emitted_records(&p, &host, &ret).into_iter().map(|(u, b)| json!({ "url": u, "body": b, "ts": store::now(), "source": source })).collect();
            if !recs.is_empty() {
                match store::ingest_batch(&db(), &recs) {
                    Ok(_) => n += recs.len(),
                    Err(e) => crate::elog!("[nuttle] 插件 {} 交回的记录入库失败：{e}", p.id),
                }
            }
            if ret["decision"] == "stop" {
                break;
            }
        }
    }
    n
}

/// 补跑：会交回记录的插件装上、升级或启用后，把已采到、命中它规则的原始数据再喂一遍，
/// 产出的记录照常入库解析——装上就能看到以前浏览过的内容。合成记录都由原始数据推出，
/// 所以先删掉它以前交回的那些再补，可以重复执行。返回补出的记录条数
/// `db` 是取锁的函数：每行插件 JS 最多 5 秒、行数可能上千，整段持锁会让代理和界面停摆几分钟，只在读写库时短暂拿锁
pub fn backfill<G: std::ops::Deref<Target = Connection>>(db: impl Fn() -> G, p: &Plugin) -> Result<usize, String> {
    // "backfill": false —— 数据来源没法重放的插件（如公众号：文章页 HTML 不入库、页面钩子的上报是输入不是产出），
    // 补跑只会先删掉它以前交回的记录而补不回来
    // 只交回资源的插件（如 TikTok 下载）也补跑：升级前搜到、刷到的视频，升级后点开详情也能下载（M015）
    let (records, resources) = (p.can("emit-record"), p.can("emit-resource"));
    if !(records || resources) || p.manifest["backfill"] == false {
        return Ok(0);
    }
    let source = format!("plugin:{}", p.id);
    // 旧的合成记录等全部跑完、和新的一起换（同一次拿锁）：原来先删后跑，中途出错或退出应用，删掉的补不回来。
    // 不能先存新的再删旧的：10 分钟内同内容的原始记录不重复存，新的会被当重复丢掉。读原始记录时跳过旧的合成记录，免得喂回去
    let old_max: i64 = db().query_row("SELECT COALESCE(MAX(id), 0) FROM raw", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    // 列全部原始记录走只读连接（几万行，原来拿着全局库锁读）；内存库（单测）退回用 db()
    let read = |c: &Connection| -> rusqlite::Result<Vec<(i64, String, String, String, i64)>> {
        c.prepare("SELECT id, host, path, url, ts FROM raw WHERE id <= ?1 AND NOT (source = ?2 AND path LIKE '/nuttle/%') ORDER BY ts")
            .and_then(|mut st| st.query_map(rusqlite::params![old_max, source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect())
    };
    let path = db().path().filter(|p| !p.is_empty()).map(std::path::PathBuf::from);
    let rows = match path.and_then(|p| store::open_reader(&p).ok()) {
        Some(r) => read(&r),
        None => read(&db()),
    }
    .map_err(|e| e.to_string())?;
    let mut all = vec![];
    for (id, host, path, url, ts) in rows {
        let r = Req { method: "GET", url: &url, host: &host, path: &path };
        let probe = observation(p, "response", &r, &json!({}), None, Some((200, &json!({}), "application/json", None)));
        if rule_hit(p, &probe) != Some(true) {
            continue;
        }
        let Ok(body) = db().query_row("SELECT body FROM raw WHERE id=?1", [id], |r| r.get::<_, String>(0)) else { continue };
        let obs = observation(p, "response", &r, &json!({}), None, Some((200, &json!({}), "application/json", Some((&body, false)))));
        let ret = match observe(p, &obs) {
            Ok((ret, res)) => {
                if resources {
                    backfill_resources(&db(), p, &res, ts).map_err(|e| e.to_string())?;
                }
                ret
            }
            Err(e) => {
                crate::elog!("[nuttle] 插件 {} 补跑 {path} 失败（跳过这一条）：{e}", p.id);
                continue;
            }
        };
        let recs: Vec<Value> = emitted_records(p, &host, &ret)
            .into_iter()
            .map(|(u, b)| json!({ "url": u, "body": b, "ts": store::now(), "source": source }))
            .collect();
        all.extend(recs);
    }
    if !records {
        return Ok(0);
    }
    let g = db();
    g.execute("DELETE FROM raw WHERE source = ?1 AND path LIKE '/nuttle/%' AND id <= ?2", rusqlite::params![source, old_max]).map_err(|e| e.to_string())?;
    store::ingest_batch(&g, &all).map_err(|e| e.to_string())
}

/// 回放一份样本（fixtures/*.json），规则与 res-downloader `plugin replay` 一致：
/// 资源数、资源地址、下载处理器类型、decision、改写正文片段
pub fn replay_fixture(p: &Plugin, fixture: &Value) -> Result<(), String> {
    let list: Vec<Value> = match fixture["observations"].as_array() {
        Some(a) if !a.is_empty() => a.clone(),
        _ => vec![fixture["observation"].clone()],
    };
    let mut decision = "continue".to_string();
    let mut patch = Value::Null;
    let mut resources: Vec<Value> = vec![];
    let mut records: Vec<String> = vec![];
    for (i, raw) in list.iter().enumerate() {
        let wants_body = rule_hit(p, raw).ok_or_else(|| format!("第 {i} 条观察不匹配插件的 match 规则"))?;
        let mut obs = raw.clone();
        let mut settings = p.settings.clone();
        if let (Some(s), Some(o)) = (settings.as_object_mut(), raw["settings"].as_object()) {
            s.extend(o.clone());
        }
        obs["settings"] = settings;
        if !wants_body {
            if let Some(o) = obs["request"].as_object_mut() {
                o.remove("body");
            }
            if let Some(o) = obs["response"].as_object_mut() {
                o.remove("body");
            }
        }
        let (ret, mut emitted) = observe(p, &obs)?;
        records.extend(emitted_records(p, obs["request"]["host"].as_str().unwrap_or(""), &ret).into_iter().map(|(_, body)| body));
        decision = ret["decision"].as_str().unwrap_or("continue").to_string();
        patch = ret["patch"].clone();
        for r in emitted.drain(..) {
            match r["groupKey"].as_str().and_then(|k| resources.iter().position(|x| x["groupKey"].as_str() == Some(k))) {
                Some(i) => resources[i] = merge_resource(&resources[i], &r),
                None => resources.push(r),
            }
        }
    }
    let exp = &fixture["expected"];
    if let Some(n) = exp["resourceCount"].as_u64() {
        if resources.len() as u64 != n {
            return Err(format!("资源数是 {}，期望 {n}", resources.len()));
        }
    }
    for u in exp["resourceUrls"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !resources.iter().any(|r| r["tracks"].as_array().is_some_and(|t| t.iter().any(|x| x["url"].as_str() == Some(u)))) {
            return Err(format!("没有产出期望的资源地址 {u}"));
        }
    }
    if let Some(types) = exp["processorTypes"].as_array().filter(|a| !a.is_empty()) {
        let first = resources.first().ok_or("期望有下载处理器，但插件没产出资源")?;
        let (plan, _) = call_hook(p, "createDownloadPlan", &[json!({ "resource": first, "options": { "settings": p.settings } })])?;
        // 插件没实现 createDownloadPlan：宿主默认计划 = 各轨道自带的处理器
        let steps: Vec<Value> = if plan.is_object() {
            plan["output"]["processors"].as_array().into_iter().flatten().chain(plan["inputs"].as_array().into_iter().flatten().flat_map(|i| i["processors"].as_array().into_iter().flatten())).cloned().collect()
        } else {
            first["tracks"].as_array().into_iter().flatten().flat_map(|t| t["processors"].as_array().into_iter().flatten()).cloned().collect()
        };
        let got: Vec<&str> = steps.iter().filter_map(|s| s["type"].as_str()).collect();
        let want: Vec<&str> = types.iter().filter_map(Value::as_str).collect();
        if got != want {
            return Err(format!("下载处理器是 {got:?}，期望 {want:?}"));
        }
    }
    if let Some(n) = exp["recordCount"].as_u64() {
        if records.len() as u64 != n {
            return Err(format!("交回的记录数是 {}，期望 {n}", records.len()));
        }
    }
    // 交回的内容里必须有 / 不能有的片段（按 JSON 正文查）
    let all = records.join("\n");
    for x in exp["recordsContain"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !all.contains(x) {
            return Err(format!("交回的记录里没有 {x}"));
        }
    }
    for x in exp["recordsExclude"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if all.contains(x) {
            return Err(format!("交回的记录里不该有 {x}"));
        }
    }
    if let Some(d) = exp["decision"].as_str() {
        if decision != d {
            return Err(format!("decision 是 {decision}，期望 {d}"));
        }
    }
    if let Some(sub) = exp["patchBodyContains"].as_str() {
        if !patch["body"].as_str().is_some_and(|b| b.contains(sub)) {
            return Err(format!("改写后的正文不含 {sub}"));
        }
    }
    Ok(())
}

/// `nuttle plugin replay <插件目录>`：回放 fixtures/ 下全部样本，返回 (样本名, 结果)
pub fn replay_dir(dir: &Path) -> Result<Vec<(String, Result<(), String>)>, String> {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("plugin.json")).map_err(|_| "没有 plugin.json".to_string())?).map_err(|e| e.to_string())?;
    validate(&manifest, dir, true)?;
    let p = load_one(dir, true)?;
    // 回放时 api.capture.save 写到临时目录
    let _ = DATA.set(std::env::temp_dir().join("nuttle-replay"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("fixtures")).map_err(|_| "没有 fixtures/ 目录".to_string())?
        .filter_map(Result::ok).map(|e| e.path()).filter(|x| x.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    Ok(files
        .iter()
        .map(|f| {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let r = std::fs::read_to_string(f).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())).and_then(|fx| replay_fixture(&p, &fx));
            (name, r)
        })
        .collect())
}

// ---------------------------------------------------------------------------
// 资源目录：插件上报的 ResourceCandidate 按 groupKey / dedupeKey 合并
// ---------------------------------------------------------------------------

/// 同一资源再次上报：合并而不是覆盖（与 res-downloader mergeResourceCandidate 一致）——
/// 空值不覆盖；metadata 逐键合并；tracks 按 id 合并；traits / requiredTracks / capabilities 取并集
pub fn merge_resource(cur: &Value, upd: &Value) -> Value {
    fn empty(v: &Value) -> bool {
        match v {
            Value::Null => true,
            Value::String(s) => s.is_empty(),
            Value::Number(n) => n.as_f64().is_some_and(|x| x <= 0.0),
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            Value::Bool(_) => false,
        }
    }
    fn flat(cur: &mut Value, upd: &Value) {
        for (k, v) in upd.as_object().into_iter().flatten().filter(|(_, v)| !empty(v)) {
            cur[k] = v.clone();
        }
    }
    let mut out = if cur.is_object() { cur.clone() } else { json!({}) };
    for (k, v) in upd.as_object().into_iter().flatten().filter(|(_, v)| !empty(v)) {
        match k.as_str() {
            "metadata" => {
                if !out[k].is_object() {
                    out[k] = json!({});
                }
                flat(&mut out[k], v);
            }
            "tracks" => {
                let mut tracks = out[k].as_array().cloned().unwrap_or_default();
                for t in v.as_array().into_iter().flatten() {
                    match tracks.iter_mut().find(|x| x["id"] == t["id"]) {
                        Some(x) => flat(x, t),
                        None => tracks.push(t.clone()),
                    }
                }
                out[k] = Value::Array(tracks);
            }
            "traits" | "requiredTracks" | "capabilities" => {
                let mut list = out[k].as_array().cloned().unwrap_or_default();
                for x in v.as_array().into_iter().flatten() {
                    if !list.contains(x) {
                        list.push(x.clone());
                    }
                }
                out[k] = Value::Array(list);
            }
            _ => out[k] = v.clone(),
        }
    }
    out
}

fn resource_key(r: &Value) -> Option<String> {
    ["groupKey", "dedupeKey", "id"]
        .iter()
        .find_map(|k| r[*k].as_str().filter(|s| !s.is_empty()).map(str::to_string))
        .or_else(|| r["tracks"][0]["url"].as_str().map(str::to_string))
}

/// 补跑只补以前没有的资源，已有的不动（不然下载页「最近采到」的先后全被刷成补跑那一刻）；新补的按原始数据的采集时间记
fn backfill_resources(db: &Connection, p: &Plugin, list: &[Value], ts: i64) -> rusqlite::Result<()> {
    let new: Vec<Value> = list
        .iter()
        .filter(|r| resource_key(r).is_some_and(|k| db.query_row("SELECT 1 FROM resources WHERE plugin=?1 AND gkey=?2", params![p.id, k], |_| Ok(())).is_err()))
        .cloned()
        .collect();
    save_resources(db, p, &new)?;
    for k in new.iter().filter_map(resource_key) {
        db.execute("UPDATE resources SET first_seen=?3, last_seen=?3 WHERE plugin=?1 AND gkey=?2", params![p.id, k, ts])?;
    }
    Ok(())
}

/// 入库插件上报的资源；没有 emit-resource 能力的插件上报一律丢弃。返回入库条数
pub fn save_resources(db: &Connection, p: &Plugin, list: &[Value]) -> rusqlite::Result<usize> {
    if !p.can("emit-resource") {
        return Ok(0);
    }
    let mut n = 0;
    for r in list.iter().filter(|r| r.is_object() && r["kind"].is_string()).take(200) {
        let Some(key) = resource_key(r) else { continue };
        let old: Option<String> = db.query_row("SELECT data FROM resources WHERE plugin=?1 AND gkey=?2", params![p.id, key], |x| x.get(0)).ok();
        let r = &match old.and_then(|o| serde_json::from_str::<Value>(&o).ok()) {
            Some(o) => merge_resource(&o, r),
            None => r.clone(),
        };
        let data = r.to_string();
        if data.len() > 256 * 1024 {
            continue;
        }
        let title: String = r["title"].as_str().unwrap_or("").chars().take(500).collect();
        let cover = r["coverUrl"].as_str().unwrap_or("");
        let t = now();
        db.execute(
            "INSERT INTO resources (plugin, gkey, kind, title, cover, data, first_seen, last_seen) VALUES (?1,?2,?3,?4,?5,?6,?7,?7)
             ON CONFLICT(plugin, gkey) DO UPDATE SET kind=excluded.kind,
               title=CASE WHEN excluded.title<>'' THEN excluded.title ELSE resources.title END,
               cover=CASE WHEN excluded.cover<>'' THEN excluded.cover ELSE resources.cover END,
               data=excluded.data, last_seen=excluded.last_seen",
            params![p.id, key, r["kind"].as_str().unwrap_or(""), title, cover, data, t],
        )?;
        // 平台封面链接几天后过期：采到就预取一份到本地（imgcache）
        crate::imgcache::prefetch(cover);
        n += 1;
    }
    Ok(n)
}

pub fn list_resources(db: &Connection, kind: &str, kw: &str, limit: i64) -> rusqlite::Result<Vec<store::Obj>> {
    store::rows(
        db,
        "SELECT id, plugin, kind, title, cover, data, first_seen, last_seen FROM resources
         WHERE (?1='' OR kind LIKE ?1 || '%') AND (?2='' OR title LIKE '%' || ?2 || '%')
         ORDER BY last_seen DESC LIMIT ?3",
        params![kind, kw, limit.clamp(1, 500)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escaping_paths() {
        let d = Path::new("p");
        for bad in [r"\x", "/x", "../x", "C:x", "a/../../x"] {
            assert!(safe_join(d, bad).is_err(), "{bad}");
        }
        assert!(safe_join(d, "src/main.js").is_ok());
    }

    #[test]
    fn globs_like_res_downloader() {
        assert!(host_match("*.qq.com", "res.wx.qq.com"));
        assert!(host_match("*.qq.com", "qq.com"));
        assert!(host_match("v23-3.kwaicdn.com", "v23-3.kwaicdn.com:443"), "带端口也要认");
        let a = json!({ "title": "t", "metadata": { "a": 1 }, "tracks": [{ "id": "v", "url": "u1", "size": 9 }], "traits": ["x"] });
        let b = json!({ "title": "", "metadata": { "b": 2 }, "tracks": [{ "id": "v", "url": "u2", "size": 0 }, { "id": "a", "url": "u3" }], "traits": ["x", "y"] });
        assert_eq!(merge_resource(&a, &b), json!({ "title": "t", "metadata": { "a": 1, "b": 2 },
            "tracks": [{ "id": "v", "url": "u2", "size": 9 }, { "id": "a", "url": "u3" }], "traits": ["x", "y"] }), "空值不覆盖、轨道按 id 合并");
        assert!(!host_match("*.qq.com", "evilqq.com"));
        assert!(glob("*/res-downloader/wechat*", "/res-downloader/wechat"));
        assert!(glob("*web/web-finder/res/js/virtual_svg-icons-register.publish*", "/t/wxv/web/web-finder/res/js/virtual_svg-icons-register.publish.c1a2.js"));
        assert!(glob("*.js?v=*", "https://res.wx.qq.com/a/b.js?v=1.0.2-1"));
        assert!(!glob("*.js?v=*", "https://res.wx.qq.com/a/b.css?v=1"));
        assert!(glob("video/*", "video/mp4"));
    }

    fn sample(dir: &Path, script: &str, extra: Value) {
        std::fs::create_dir_all(dir).unwrap();
        let mut m = json!({
            "id": "com.example.test", "version": "1.0.0", "apiVersion": 1, "runtime": "javascript", "entry": "main.js",
            "permissions": { "domains": ["*.example.com"], "capabilities": ["observe-response", "read-response-body", "emit-resource"] },
            "match": [{ "stage": "response", "host": "api.example.com", "path": "/videos*", "readBody": true }]
        });
        if let (Some(o), Some(e)) = (m.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
        std::fs::write(dir.join("main.js"), script).unwrap();
    }

    #[test]
    fn backfills_resources_only_new_ones() {
        let dir = std::env::temp_dir().join(format!("nuttle_pl_br_{}", std::process::id()));
        sample(&dir, r#"
            function onObservation(o, api) {
              var d = JSON.parse(o.response.body);
              return { decision: "continue", resources: d.list.map(function (x) { return { groupKey: "v" + x.id, kind: "media.video", title: "t" + x.id }; }) };
            }"#, json!({}));
        let p = load_one(&dir, true).unwrap();
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute("INSERT INTO raw (ts,source,host,path,url,body) VALUES (5,'proxy','api.example.com','/videos/1','https://api.example.com/videos/1','{\"list\":[{\"id\":1},{\"id\":2}]}')", []).unwrap();
        db.execute("INSERT INTO resources (plugin, gkey, kind, title, data, first_seen, last_seen) VALUES ('com.example.test','v1','media.video','old','{}',9,9)", []).unwrap();
        assert_eq!(backfill(|| &db, &p).unwrap(), 0, "只交回资源，没有记录");
        let row = |k: &str| db.query_row("SELECT title, last_seen FROM resources WHERE gkey=?1", [k], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap();
        assert_eq!(row("v1"), ("old".into(), 9), "已有的资源不动");
        assert_eq!(row("v2"), ("t2".into(), 5), "新补的按原始数据的采集时间记");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn emits_records_and_backfills() {
        let dir = std::env::temp_dir().join(format!("nuttle_pl_b_{}", std::process::id()));
        sample(&dir, r#"
            function onObservation(o, api) {
              var d = JSON.parse(o.response.body);
              return { decision: "continue", records: [
                { path: "/nuttle/t/items", data: { items: d.list } },
                { path: "/api/fake", data: {} },
                { path: "/nuttle/t/bad", data: "x" } ] };
            }"#, json!({ "permissions": { "domains": ["*.example.com"], "capabilities": ["observe-response", "read-response-body", "emit-record"] } }));
        let mut p = load_one(&dir, true).unwrap();
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let raw = |path: &str, body: &str| {
            db.execute("INSERT INTO raw (ts,source,host,path,url,body) VALUES (1,'ext','api.example.com',?1,?2,?3)",
                params![path, format!("https://api.example.com{path}"), body]).unwrap();
        };
        raw("/videos/1", r#"{"list":[{"id":1},{"id":2}]}"#);
        raw("/other", r#"{"list":[{"id":3}]}"#);
        let synthetic = || db.query_row("SELECT COUNT(*), MIN(url) FROM raw WHERE source='plugin:com.example.test'", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))).unwrap();
        assert_eq!(backfill(|| &db, &p).unwrap(), 1, "只有命中规则的那条被补跑；/nuttle/ 之外的路径、非对象 data 都不收");
        assert_eq!(synthetic(), (1, Some("https://api.example.com/nuttle/t/items".into())));
        assert_eq!(backfill(|| &db, &p).unwrap(), 1);
        assert_eq!(synthetic().0, 1, "重复补跑先删旧的合成记录，不累积");
        p.caps.remove("emit-record");
        assert_eq!(backfill(|| &db, &p).unwrap(), 0, "既不交回记录也不交回资源的插件不补跑");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn validates_manifests() {
        let dir = std::env::temp_dir().join(format!("nuttle_pl_v_{}", std::process::id()));
        sample(&dir, "function onObservation(o, api) {}", json!({}));
        let m: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("plugin.json")).unwrap()).unwrap();
        assert!(validate(&m, &dir, false).is_ok());
        let mut bad = m.clone();
        bad["id"] = json!("official.fake");
        assert!(validate(&bad, &dir, false).is_err(), "社区来源不许用 official.");
        assert!(validate(&bad, &dir, true).is_ok());
        bad["id"] = json!("builtin.x");
        assert!(validate(&bad, &dir, true).is_err());
        let mut bad = m.clone();
        for d in ["*", "*.*", "**", "*com"] {
            bad["permissions"]["domains"] = json!([d]);
            assert!(validate(&bad, &dir, false).is_err(), "{d}");
        }
        for id in ["", ".", ".."] {
            let mut bad = m.clone();
            bad["id"] = json!(id);
            assert!(validate(&bad, &dir, false).is_err(), "id {id:?}");
        }
        let mut bad = m.clone();
        bad["entry"] = json!("../evil.js");
        assert!(validate(&bad, &dir, false).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn runs_observation_in_sandbox() {
        let dir = std::env::temp_dir().join(format!("nuttle_pl_r_{}", std::process::id()));
        sample(&dir, r#"
            function onObservation(o, api) {
              var d = JSON.parse(o.response.body);
              api.emit({ groupKey: "v:" + d.id, kind: "media.video", title: d.title, tracks: [{ id: "v", role: "video", url: d.url }] });
              api.correlate.register({ groupKey: "v:" + d.id, trackId: "v", role: "video", aliases: [d.url] });
              return { decision: "continue", handled: true, patch: { body: "patched:" + api.pluginVersion }, found: api.correlate.find(d.url).length };
            }"#, json!({}));
        let p = load_one(&dir, true).unwrap();
        let obs = json!({ "stage": "response", "request": {}, "response": { "statusCode": 200, "body": "{\"id\":7,\"title\":\"标题\",\"url\":\"https://cdn.example.com/7.mp4\"}" } });
        let (r, res) = observe(&p, &obs).unwrap();
        assert_eq!(r["patch"]["body"], "patched:1.0.0");
        assert_eq!(r["found"], 1, "correlate.find 要能找回刚登记的");
        assert_eq!(res.len(), 1);
        assert_eq!(res[0]["title"], "标题");
        // 资源入库：同 groupKey 合并
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        assert_eq!(save_resources(&db, &p, &res).unwrap(), 1);
        assert_eq!(save_resources(&db, &p, &res).unwrap(), 1);
        assert_eq!(list_resources(&db, "media", "", 10).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retire_replaced_uninstalls_old_and_merges_resources() {
        let _g = REGISTRY_TEST.lock().unwrap_or_else(|p| p.into_inner());
        // 与 runs_observation_in_sandbox 的目录分开：并行跑时会互相覆盖
        let data = std::env::temp_dir().join(format!("nuttle_pl_rr_{}", std::process::id()));
        for id in ["nuttle.xiaohongshu", "official.xiaohongshu"] {
            std::fs::create_dir_all(plugins_dir(&data).join(id)).unwrap();
            std::fs::write(plugins_dir(&data).join(id).join("plugin.json"), "{}").unwrap();
        }
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let res = |plugin: &str, gkey: &str| {
            db.execute("INSERT INTO resources (plugin, gkey, data) VALUES (?1, ?2, '{}')", params![plugin, gkey]).unwrap();
            db.last_insert_rowid()
        };
        res("nuttle.xiaohongshu", "same");
        let dup = res("official.xiaohongshu", "same");
        res("official.xiaohongshu", "only-old");
        db.execute("INSERT INTO downloads (resource_id, plugin, state, created, updated) VALUES (?1, 'official.xiaohongshu', 'done', 0, 0)", [dup]).unwrap();

        retire_replaced(&db, &data).unwrap();
        assert!(!plugins_dir(&data).join("official.xiaohongshu").exists(), "旧插件要卸掉");
        let n = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(n("SELECT COUNT(*) FROM resources WHERE plugin='official.xiaohongshu'"), 0);
        assert_eq!(n("SELECT COUNT(*) FROM resources WHERE plugin='nuttle.xiaohongshu'"), 2, "旧插件独有的并过来，重复的只留新的");
        assert_eq!(n("SELECT COUNT(*) FROM downloads d JOIN resources r ON r.id=d.resource_id WHERE d.plugin='nuttle.xiaohongshu'"), 1,
            "重复资源上的下载记录改指到新插件那条");
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn sandbox_has_no_escape_hatches_and_times_out() {
        let dir = std::env::temp_dir().join(format!("nuttle_pl_s_{}", std::process::id()));
        sample(&dir, "function onObservation() { return { t: typeof fetch + typeof require + typeof process + typeof std + typeof os }; }", json!({}));
        let p = load_one(&dir, true).unwrap();
        let (r, _) = observe(&p, &json!({})).unwrap();
        assert_eq!(r["t"], "undefinedundefinedundefinedundefinedundefined");
        std::fs::write(dir.join("main.js"), "function onObservation() { while (true) {} }").unwrap();
        let p = load_one(&dir, true).unwrap();
        let t = Instant::now();
        assert!(observe(&p, &json!({})).unwrap_err().contains("超过"));
        assert!(t.elapsed() < Duration::from_secs(8));
        std::fs::remove_dir_all(&dir).ok();
    }

    fn inj(plugin: &str, bridge: &str, all: bool) -> Injection {
        Injection { plugin: plugin.into(), version: "1.0.0".into(), script: "s".into(), source: "pageApi.send({a:1}); var x='</script>';".into(), all_frames: all, bridge: false, bridge_base: bridge.into() }
    }

    #[test]
    fn injects_page_scripts_like_res_downloader() {
        let page = "<!doctype html><HTML><Head lang=\"zh\"><title>t</title></head><body></body></html>";
        let out = inject_html(page, &[], &[inj("p.x", "/.well-known/nuttle/page-bridge/aa/bb/", false)]).unwrap();
        let at = out.find("<Head lang=\"zh\">").unwrap() + "<Head lang=\"zh\">".len();
        assert!(out[at..].starts_with("<script data-nuttle-page-script=\"p.x:s\">"), "{out}");
        assert!(out.contains(r"var x='<\/script>'"), "源码里的 </script 要转义");
        assert!(out.contains("if(window.top!==window)return;") && out.contains("pageSessionId=\"aa\""));
        assert!(!inject_html(page, &[], &[inj("p.x", "", true)]).unwrap().contains("window.top!==window"), "frames=all 不加顶层判断");
        // CSP：不允许内联又拿不到 nonce → 不注入；页面脚本带 nonce → 沿用
        assert!(inject_html(page, &["script-src 'self'".into()], &[inj("p", "", false)]).is_none());
        let withn = "<html><head><script nonce=\"N1\">1</script></head></html>";
        assert!(inject_html(withn, &["script-src 'nonce-N1'".into()], &[inj("p", "", false)]).unwrap().contains("nonce=\"N1\""));
        assert!(inject_html(page, &["script-src 'nonce-H2'".into()], &[inj("p", "", false)]).unwrap().contains("nonce=\"H2\""));
        assert!(inject_html(page, &["script-src 'unsafe-inline'".into()], &[inj("p", "", false)]).is_some());
        assert!(inject_html("no head here", &[], &[inj("p", "", false)]).is_none());
    }

    #[test]
    fn page_sessions_need_token_and_reach_sandbox() {
        let s = create_session("com.example.page", "s1", "https://www.example.com/a", "www.example.com").unwrap();
        assert!(page_session(&s.id, "wrong").is_none(), "令牌不对不认");
        assert!(page_session(&s.id, &s.token.clone()).is_some());
        assert_eq!(s.origin, "https://www.example.com");
        let mut rx = s.tx.subscribe();
        let dir = std::env::temp_dir().join(format!("nuttle_pl_p_{}", std::process::id()));
        sample(&dir, r#"
            function onPageMessage(m, ctx, api) {
              var list = api.page.sessions({ scriptId: "s1" });
              api.page.send(ctx.pageSessionId, { echo: m.n });
              var cap = api.capture.save("hello");
              return { ok: true, data: { n: list.length, url: list[0].pageUrl, size: cap.size, key: cap.captureKey.length } };
            }"#, json!({ "id": "com.example.page", "permissions": { "domains": ["*.example.com"], "capabilities": ["page-bridge", "capture-response-body", "inject-page-script"] } }));
        let _ = DATA.set(std::env::temp_dir().join(format!("nuttle_pl_data_{}", std::process::id())));
        let p = load_one(&dir, true).unwrap();
        let ctx = json!({ "pageSessionId": s.id, "scriptId": "s1" });
        let (ret, _) = call_hook(&p, "onPageMessage", &[json!({ "n": 7 }), ctx]).unwrap();
        assert_eq!(ret["data"], json!({ "n": 1, "url": "https://www.example.com/a", "size": 5, "key": 32 }), "{ret}");
        assert_eq!(rx.try_recv().unwrap(), r#"{"echo":7}"#);
        // 没有 page-bridge 能力的插件拿不到 api.page
        sample(&dir, "function onObservation(o, api) { return { has: typeof api.page, cap: typeof api.capture }; }", json!({}));
        let (ret, _) = call_hook(&load_one(&dir, true).unwrap(), "onObservation", &[json!({})]).unwrap();
        assert_eq!(ret, json!({ "has": "undefined", "cap": "undefined" }));
        close_session(&s.id);
        assert!(!page_alive(&s.id));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(std::env::temp_dir().join(format!("nuttle_pl_data_{}", std::process::id()))).ok();
    }
}
