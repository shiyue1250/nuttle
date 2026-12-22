//! 洞察第二期：用户自己的 OpenAI 兼容模型。
//! 地址与模型名在 settings；Key 在系统凭据管理器（Windows 凭据管理器 / macOS 钥匙串），不进库、不进日志、不回给界面。
//! 囤囤鼠不提供模型：不填就没有应用内处理。

use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::store;

const KEY_SERVICE: &str = "dev.nuttle.desktop";
const KEY_USER: &str = "llm_api_key";
tokio::task_local! { pub(crate) static USAGE_SINK: std::sync::Arc<std::sync::Mutex<Vec<Value>>>; }
/// 语音转写（拆镜头补台词）的 Key；不填就用上面模型的
const ASR_KEY_USER: &str = "asr_api_key";

/// 预设只填地址：模型名各家常换，让用户照自己账号里的填
const PRESETS: &[(&str, &str, &str, &str)] = &[
    ("openai", "OpenAI", "OpenAI", "https://api.openai.com/v1"),
    ("deepseek", "DeepSeek", "DeepSeek", "https://api.deepseek.com"),
    ("qwen", "通义千问", "Qwen", "https://dashscope.aliyuncs.com/compatible-mode/v1"),
    ("kimi", "Kimi（月之暗面）", "Kimi (Moonshot)", "https://api.moonshot.cn/v1"),
    ("zhipu", "智谱", "Zhipu", "https://open.bigmodel.cn/api/paas/v4"),
    ("siliconflow", "硅基流动", "SiliconFlow", "https://api.siliconflow.cn/v1"),
    ("openrouter", "OpenRouter", "OpenRouter", "https://openrouter.ai/api/v1"),
    ("ollama", "本机 Ollama", "Local Ollama", "http://localhost:11434/v1"),
];

// —— 囤囤鼠自己调模型的 token 记账——
// 所有调用都走 complete()：按「天 · 服务商 · 模型 · 用途」累计，用途 = Bot（囤囤鼠 Bot 一轮里的调用）/ 任务类型名（tasks.rs）/ 数据处理（其余）。
// 先记在内存，每分钟（subs::run）与用量回复（quota::report）时并进库表 llm_usage；退出最多丢一分钟。
tokio::task_local! {
    /// 这次调用算哪个用途；不在 scope 里 = 数据处理
    pub static TAG: &'static str;
}
type UsageKey = (String, String, String, String);
static USAGE: std::sync::Mutex<Option<std::collections::HashMap<UsageKey, ([i64; 4], f64)>>> = std::sync::Mutex::new(None);

fn record_usage(cfg: &Cfg, body: &Value, v: &Value) {
    let _=USAGE_SINK.try_with(|sink|sink.lock().unwrap_or_else(|e|e.into_inner()).push(v.get("usage").cloned().unwrap_or(Value::Null)));
    let u = &v["usage"];
    if !u.is_object() {
        return;
    }
    let n = |k: &str| u[k].as_i64().unwrap_or(0);
    // OpenAI 兼容：prompt_tokens 含缓存命中（prompt_tokens_details.cached_tokens / DeepSeek prompt_cache_hit_tokens）
    let cached = u["prompt_tokens_details"]["cached_tokens"].as_i64().or_else(|| u["prompt_cache_hit_tokens"].as_i64()).unwrap_or(0);
    let input = (n("prompt_tokens") - cached).max(0);
    let output = n("completion_tokens");
    let tag = TAG.try_with(|t| *t).unwrap_or("数据处理");
    let model = body["model"].as_str().unwrap_or(&cfg.model).to_string();
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut g = USAGE.lock().unwrap_or_else(|e| e.into_inner());
    let cost = deepseek_cost(&cfg.base_url, &model, input, cached, output, chrono::Utc::now());
    let (e, c) = g.get_or_insert_with(Default::default).entry((day, provider_name(&cfg.base_url), model, tag.to_string())).or_insert(([0; 4], 0.0));
    e[0] += input;
    e[1] += output;
    e[2] += cached;
    e[3] += 1;
    *c += cost;
    drop(g);
    // 在某个任务里调的，token 也记到那个任务（任务卡上写、用量按任务类型拆）
    crate::tasks::add_tokens(input + cached + output);
}

/// DeepSeek 官方价（美元 / 百万 token，高峰价；非高峰减半）：缓存命中输入、未命中输入、输出。
/// 来源 https://api-docs.deepseek.com/quick_start/pricing（查；执行）。
/// 旧名 deepseek-v4-flash / deepseek-v4-flash-vision-exp 官方说按 Flash 价计费。只认官方地址；别家、别的模型返回 0（界面标「未计价」）
const DEEPSEEK_PRICES: &[(&str, [f64; 3])] = &[
    ("deepseek-flash", [0.006, 0.3, 1.2]),
    ("deepseek-v4-flash", [0.006, 0.3, 1.2]),
    ("deepseek-v4-flash-vision-exp", [0.006, 0.3, 1.2]),
    ("deepseek-v4-pro", [0.044, 1.32, 3.96]),
];
pub fn deepseek_cost(base: &str, model: &str, miss: i64, hit: i64, out: i64, at: chrono::DateTime<chrono::Utc>) -> f64 {
    use chrono::{Datelike, Timelike};
    let official = reqwest::Url::parse(base).ok().is_some_and(|u| u.scheme() == "https" && u.host_str() == Some("api.deepseek.com"));
    let Some((_, p)) = DEEPSEEK_PRICES.iter().find(|(m, _)| official && *m == model) else { return 0.0 };
    // 高峰：周一至周五 UTC 01:00–04:00、06:00–10:00（官方另排除中国法定节假日，这里不认节假日，节假日按高峰算，偏高）
    let h = at.hour();
    let peak = at.weekday().number_from_monday() <= 5 && ((1..4).contains(&h) || (6..10).contains(&h));
    let k = if peak { 1.0 } else { 0.5 };
    (hit as f64 * p[0] + miss as f64 * p[1] + out as f64 * p[2]) * k / 1_000_000.0
}

/// 地址认得是哪家就写名字（DeepSeek、通义千问…），认不得写主机名
pub fn record_native_usage(provider:&str,model:&str,u:&Value,tag:&str){
    let n=|key:&str|u[key].as_i64().unwrap_or(0).max(0);let day=chrono::Local::now().format("%Y-%m-%d").to_string();let mut g=USAGE.lock().unwrap_or_else(|e|e.into_inner());let e=g.get_or_insert_with(Default::default).entry((day,format!("Pi/{provider}"),model.into(),tag.into())).or_insert(([0;4],0.0));e.0[0]+=n("input");e.0[1]+=n("output");e.0[2]+=n("cacheRead");e.0[3]+=1;
    // Pi 的 deepseek 就是官方接口：照官方价记费用（以前直连时也记）
    if provider=="deepseek"{e.1+=deepseek_cost("https://api.deepseek.com",model,n("input"),n("cacheRead"),n("output"),chrono::Utc::now());}drop(g);crate::tasks::add_tokens(n("input")+n("output")+n("cacheRead")+n("cacheWrite"));
}
pub fn provider_name(base: &str) -> String {
    if let Some(p) = PRESETS.iter().find(|p| base.trim_end_matches('/').starts_with(p.3.trim_end_matches('/'))) {
        return p.1.to_string();
    }
    base.split("://").nth(1).unwrap_or(base).split(['/', ':']).next().unwrap_or(base).to_string()
}

/// 把内存里的并进库表（用量回复前调）
pub fn flush_usage(db: &Connection) {
    let Some(m) = USAGE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    for ((day, prov, model, tag), ([i, o, c, k], cost)) in m {
        let _ = db.execute(
            "INSERT INTO llm_usage (day, provider, model, tag, input, output, cached, calls, cost) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(day, provider, model, tag) DO UPDATE SET input = input + ?5, output = output + ?6, cached = cached + ?7, calls = calls + ?8, cost = cost + ?9",
            rusqlite::params![day, prov, model, tag, i, o, c, k, cost],
        );
    }
}

#[derive(Clone)]
pub struct Cfg {
    pub base_url: String,
    pub model: String,
    /// 分批抽要点用的快速模型；没填就是主模型
    pub model_fast: String,
    pub key: String,
}

fn entry_of(user: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEY_SERVICE, user).map_err(|e| e.to_string())
}

fn key_of(user: &str) -> Option<String> {
    entry_of(user).ok()?.get_password().ok().filter(|k| !k.is_empty())
}

fn key() -> Option<String> {
    key_of(KEY_USER)
}

fn set_key(k: &str) -> Result<(), String> {
    set_key_of(KEY_USER, k)
}

fn set_key_of(user: &str, k: &str) -> Result<(), String> {
    let e = entry_of(user)?;
    if k.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(x) => Err(x.to_string()),
        };
    }
    e.set_password(k).map_err(|x| x.to_string())
}

/// 本机模型服务（Ollama 之类）可以不填 Key
fn is_local(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1")
}

/// GET /api/llm：Key 只回是否已存与末 4 位
/// 对话模型是 Pi 的默认模型（2026-12-11 起）：base_url = pi-native://<服务商>，Key 在 Pi 里，这里只说配没配
pub fn view(db: &Connection) -> Value {
    let c = config(db).ok();
    let base = c.as_ref().map(|c| c.base_url.clone()).unwrap_or_default();
    json!({
        "base_url": base,
        "model": c.as_ref().map(|c| c.model.clone()).unwrap_or_default(),
        "model_fast": c.as_ref().map(|c| c.model_fast.clone()).unwrap_or_default(),
        "has_key": c.is_some(),
        "managed": enterprise_cfg(db).map(|c| c.model),
        "key_tail": "",
        // 给人看的去向：服务商名（同意发送的提示里用，不写 pi-native://）
        "to": c.as_ref().and_then(|c| { let p = c.base_url.strip_prefix("pi-native://")?; pi_models(db).into_iter().find(|m| m["provider"] == p).and_then(|m| m["providerName"].as_str().map(String::from)).or(Some(p.to_string())) }).or_else(|| enterprise_cfg(db).map(|_| "企业模型".to_string())),
        "consented": !base.is_empty() && store::setting(db, "llm_consent", "") == base,
        "asr_base_url": store::setting(db, "asr_base_url", ""),
        "asr_model": store::setting(db, "asr_model", ""),
        "asr_has_key": key_of(ASR_KEY_USER).is_some(),
        "presets": PRESETS.iter().map(|(id, zh, en, url)| json!({ "id": id, "name": zh, "name_en": en, "base_url": url })).collect::<Vec<_>>(),
    })
}

/// POST /api/llm：api_key 缺省 = 不改，"" = 删除。Err((是否用户输入错误, 原因))
pub fn save(db: &Connection, b: &Value) -> Result<(), (bool, String)> {
    // asr_only：只存语音转写（验证时发现：没配对话模型时，语音页的「保存」被对话地址的校验挡住，本机转写的人存不了）
    let asr_only = b["asr_only"].as_bool() == Some(true);
    let base = b["base_url"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
    let model = b["model"].as_str().unwrap_or("").trim();
    if !asr_only {
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            return Err((true, "地址要以 http:// 或 https:// 开头，如 https://api.deepseek.com".into()));
        }
        if model.is_empty() {
            return Err((true, "未填写主模型".into()));
        }
        if let Some(k) = b["api_key"].as_str() {
            set_key(k.trim()).map_err(|e| (false, format!("Key 存进系统凭据管理器失败：{e}")))?;
        }
    }
    // 语音转写（可选）：地址、Key 不填用上面的
    let asr_base = b["asr_base_url"].as_str().unwrap_or("").trim().trim_end_matches('/');
    if !asr_base.is_empty() && !(asr_base.starts_with("https://") || asr_base.starts_with("http://")) {
        return Err((true, "转写地址要以 http:// 或 https:// 开头".into()));
    }
    if let Some(k) = b["asr_api_key"].as_str() {
        set_key_of(ASR_KEY_USER, k.trim()).map_err(|e| (false, format!("转写 Key 存进系统凭据管理器失败：{e}")))?;
    }
    for (k, v) in [("asr_base_url", asr_base), ("asr_model", b["asr_model"].as_str().unwrap_or("").trim())] {
        store::set_setting(db, k, v).map_err(|e| (false, e.to_string()))?;
    }
    if asr_only {
        return Ok(());
    }
    let fast = b["model_fast"].as_str().unwrap_or("").trim();
    // 保存即同意发往这个地址（设置行里写明；配了模型就直接处理，不再弹确认）
    for (k, v) in [("llm_base_url", base.as_str()), ("llm_model", model), ("llm_model_fast", fast), ("llm_consent", base.as_str())] {
        store::set_setting(db, k, v).map_err(|e| (false, e.to_string()))?;
    }
    Ok(())
}

// ── 更多对话模型──
// 默认的仍是上面那套（llm_*，拆解、分析等都用它）；另外几个存设置 `llm_more` = [{id, base_url, model}]，Key 存凭据 `llm:<id>`。
// Bot 按设置 `bot_model` 用哪个（空 = 默认）

const MORE: &str = "llm_more";

fn more_list(db: &Connection) -> Vec<Value> {
    serde_json::from_str::<Value>(&store::setting(db, MORE, "[]")).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn more_key(id: &str) -> String {
    format!("llm:{id}")
}

fn bot_id(db: &Connection) -> String {
    let id = store::setting(db, "bot_model", "");
    if pi_find(db, &id).is_some() { id } else { String::new() }
}

// —— 对话模型只有 Pi 这一份（用户 2026-12-11 定）——
// 编号 pi-native:<服务商>/<模型>；列表是上一次读 Pi 模型目录时记下的（配置模型打开、改 Key / 服务商、迁移后都会重读，bot_pi/model.rs），按身份分开
fn pi_cache_key(db: &Connection) -> String { format!("pi_models:{}", crate::enterprise::namespace::active(db).map(|v| v.0).unwrap_or_default()) }
/// Pi 里已接好的模型：[{provider,id,name,reasoning,image}]
pub fn pi_models(db: &Connection) -> Vec<Value> {
    serde_json::from_str::<Value>(&store::setting(db, &pi_cache_key(db), "[]")).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}
pub fn set_pi_models(db: &Connection, models: &Value) { let _ = store::set_setting(db, &pi_cache_key(db), &models.to_string()); }
/// 测试用：当前身份在 Pi 里接好这些模型 [(服务商, 模型, 有思考)]，第一个设为默认
#[cfg(test)]
pub fn test_pi_models(db: &Connection, models: &[(&str, &str, bool)]) {
    set_pi_models(db, &Value::Array(models.iter().map(|(p, id, r)| json!({ "provider": p, "id": id, "name": id, "reasoning": r, "image": false })).collect()));
    let ns = crate::enterprise::namespace::active(db).unwrap().0;
    let (p, id, _) = models[0];
    db.execute("INSERT INTO bot_pi_host VALUES(?1,1,?2,0) ON CONFLICT(namespace) DO UPDATE SET config=excluded.config", rusqlite::params![ns, json!({ "nativeModel": { "provider": p, "id": id } }).to_string()]).unwrap();
}
pub fn pi_id(provider: &str, id: &str) -> String { format!("pi-native:{provider}/{id}") }
/// 编号对应的那个模型（不在 Pi 已接好的列表里 = None）
fn pi_find(db: &Connection, id: &str) -> Option<Value> {
    let (p, m) = id.strip_prefix("pi-native:")?.split_once('/')?;
    pi_models(db).into_iter().find(|x| x["provider"] == p && x["id"] == m)
}
fn pi_cfg(provider: &str, id: &str) -> Cfg { Cfg { base_url: format!("pi-native://{provider}"), model: id.into(), model_fast: id.into(), key: String::new() } }
/// 交给 Pi 的模型选择与临时服务商：(nativeModel, providers)。企业模型临时注册成 enterprise 服务商（钥匙在企业服务器，这里只带成员凭证）
pub fn pi_target(cfg: &Cfg, effort: &str) -> (Value, Value) {
    let level = match effort { "off" | "minimal" | "low" | "medium" | "high" => Some(effort), "xhigh" | "max" => Some("high"), _ => None };
    if is_enterprise(cfg) {
        return (json!({ "provider": "enterprise", "id": cfg.model }), json!({ "enterprise": { "api": "openai-completions", "baseUrl": cfg.base_url, "apiKey": cfg.key,
            "models": [{ "id": cfg.model, "name": cfg.model, "input": ["text", "image"], "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 }, "contextWindow": 128000, "maxTokens": 16384 }] } }));
    }
    let mut m = json!({ "provider": cfg.base_url.trim_start_matches("pi-native://"), "id": cfg.model });
    if let Some(l) = level { m["thinkingLevel"] = json!(l); }
    (m, json!({}))
}

/// Bot 与项目会话选模型用的列表：Pi 里已接好的，默认的排第一
pub fn more_view(db: &Connection) -> Value {
    let def = crate::bot_chat::pi::host::native_model(db);
    let is_def = |m: &Value| def.as_ref().is_some_and(|d| d["provider"] == m["provider"] && d["id"] == m["id"]);
    let mut list = pi_models(db);
    list.sort_by_key(|m| !is_def(m));
    let items: Vec<Value> = list.iter().map(|m| {
        let (p, id) = (m["provider"].as_str().unwrap_or(""), m["id"].as_str().unwrap_or(""));
        let base = format!("pi-native://{p}");
        json!({ "id": pi_id(p, id), "provider": p, "provider_name": m["providerName"], "base_url": base, "model": id, "name": m["name"], "has_key": true, "default": is_def(m), "available": true,
            "reasoning_levels": bot_reasoning_levels(db, &base, id), "reasoning_effort": bot_reasoning(db, &base, id) })
    }).collect();
    json!({ "items": items, "bot": bot_id(db) })
}

/// 官方 DeepSeek 这两个模型的思考参数由囤囤鼠自己加（apply_bot_reasoning，已对着接口验证过）
fn deepseek_official(base:&str,model:&str)->bool{
    reqwest::Url::parse(base).ok().is_some_and(|u|u.scheme()=="https"&&u.host_str()==Some("api.deepseek.com")&&u.port_or_known_default()==Some(443)&&matches!(u.path().trim_end_matches('/'),""|"/v1"))&&matches!(model,"deepseek-flash"|"deepseek-v4-pro")
}
/// 其他模型跟着 Pi 自带的模型目录走：同一个服务地址（主机名相同）、同名、目录里登记为支持思考的，
/// 取它的条目——档位照 Pi 的规则算，请求参数由 Pi 按这个条目自己生成，囤囤鼠只转发（THINKING_KEYS）。目录里没有的不给档位
pub fn catalog_entry(db:&Connection,base:&str,model:&str)->Option<Value>{
    let host=reqwest::Url::parse(base).ok()?.host_str()?.to_owned();
    let dir=crate::bot_chat::pi::runtime::catalog_at(std::path::Path::new(db.path()?).parent()?);
    fn walk(v:&Value,id:&str,host:&str,out:&mut Option<Value>){if out.is_some(){return}match v{
        Value::Object(m)=>{
            if m.get("id").and_then(Value::as_str)==Some(id)&&m.get("api").and_then(Value::as_str)==Some("openai-completions")&&m.get("reasoning")==Some(&json!(true))
                &&m.get("baseUrl").and_then(Value::as_str).and_then(|u|reqwest::Url::parse(u).ok()).and_then(|u|u.host_str().map(str::to_owned)).as_deref()==Some(host){*out=Some(v.clone());return}
            for x in m.values(){walk(x,id,host,out)}},
        Value::Array(a)=>for x in a{walk(x,id,host,out)},_=>{}}}
    let mut out=None;
    for e in std::fs::read_dir(dir).ok()?.flatten(){if e.path().extension().is_some_and(|x|x=="json"){if let Some(v)=std::fs::read(e.path()).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok()){walk(&v,model,&host,&mut out);if out.is_some(){break}}}}
    out
}
/// 能选的思考档位；空 = 这个模型没有档位可选（用服务商默认）
pub fn bot_reasoning_levels(db:&Connection,base:&str,model:&str)->Vec<String>{
    // Pi 的模型：支持思考的给 Pi 的通用档位（Pi 按模型自己换成各家参数）
    if let Some(p)=base.strip_prefix("pi-native://"){return if pi_find(db,&pi_id(p,model)).is_some_and(|m|m["reasoning"]==true){["auto","off","low","medium","high"].map(String::from).to_vec()}else{vec![]}}
    if deepseek_official(base,model){return ["auto","off","low","high","max"].map(String::from).to_vec()}
    let Some(entry)=catalog_entry(db,base,model) else{return vec![]};
    // 与 pi-ai getSupportedThinkingLevels 同一条规则：映射成 null 的不支持；xhigh / max 要明确登记才算
    let map=&entry["thinkingLevelMap"];
    std::iter::once("auto").chain(["off","minimal","low","medium","high","xhigh","max"].into_iter().filter(|l|match map.get(*l){Some(Value::Null)=>false,None=>!matches!(*l,"xhigh"|"max"),_=>true})).map(String::from).collect()
}
/// 交给 Pi 的思考配置：选了具体档位、且不是囤囤鼠自己加参数的模型时才有
pub fn pi_thinking(db:&Connection,cfg:&Cfg,effort:&str)->Value{
    if effort=="auto"||deepseek_official(&cfg.base_url,&cfg.model)||cfg.base_url.starts_with("pi-native://"){return Value::Null}
    match catalog_entry(db,&cfg.base_url,&cfg.model){Some(e)=>json!({"level":effort,"thinkingLevelMap":e["thinkingLevelMap"],"compat":e["compat"]}),None=>Value::Null}
}
fn bot_reasoning_key(base:&str,model:&str)->String{
    use sha2::{Digest,Sha256};hex::encode(Sha256::digest(format!("{}\n{model}",base.trim_end_matches('/')).as_bytes()))
}
pub fn bot_reasoning(db:&Connection,base:&str,model:&str)->String{
    let map:Value=serde_json::from_str(&store::setting(db,"bot_reasoning","{}")).unwrap_or(json!({}));
    let value=map[bot_reasoning_key(base,model)].as_str().unwrap_or("auto");
    if bot_reasoning_levels(db,base,model).iter().any(|l|l==value){value.to_string()}else{"auto".into()}
}
pub fn set_bot_options(db:&Connection,b:&Value)->Result<(),String>{
    let current=bot_id(db);let id=match b.get("id"){None=>current.as_str(),Some(v)=>v.as_str().ok_or("模型编号必须是字符串")?};
    if !id.is_empty()&&pi_find(db,id).is_none(){return Err("这个模型不在了".into())}
    let cfg=cfg_of(db,id)?;
    let effort=match b.get("effort"){None=>None,Some(v)=>{let v=v.as_str().ok_or("思考强度必须是字符串")?;if !bot_reasoning_levels(db,&cfg.base_url,&cfg.model).iter().any(|l|l==v){return Err("这个模型不支持所选思考强度".into())}Some(v)}};
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    if let Some(effort)=effort{
        let mut map:Value=serde_json::from_str(&store::setting(&tx,"bot_reasoning","{}")).ok().filter(Value::is_object).unwrap_or(json!({}));
        map[bot_reasoning_key(&cfg.base_url,&cfg.model)]=json!(effort);
        store::set_setting(&tx,"bot_reasoning",&map.to_string()).map_err(|e|e.to_string())?;
    }
    store::set_setting(&tx,"bot_model",id).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e|e.to_string())
}

/// 以前在囤囤鼠里配的地址认得是 Pi 内置的哪一家；认不得的（通义千问、智谱、硅基流动、Ollama、其他）按自定义服务商写进 Pi 的 models.json
fn pi_builtin(base: &str) -> Option<&'static str> {
    let host = reqwest::Url::parse(base).ok()?.host_str()?.to_owned();
    [("api.deepseek.com", "deepseek"), ("api.openai.com", "openai"), ("api.moonshot.cn", "moonshotai-cn"), ("openrouter.ai", "openrouter"),
     ("api.anthropic.com", "anthropic"), ("generativelanguage.googleapis.com", "google")].iter().find(|(h, _)| *h == host).map(|(_, p)| *p)
}
fn pi_custom(base: &str) -> (String, String) {
    match PRESETS.iter().find(|p| p.3.trim_end_matches('/') == base.trim_end_matches('/')) {
        Some(p) => (p.0.to_string(), p.1.to_string()),
        None => {
            let host = reqwest::Url::parse(base).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| "custom".into());
            (format!("custom-{}", host.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).take(30).collect::<String>()), host)
        }
    }
}

/// 一次性（用户 2026-12-11 定：对话模型只有 Pi 一份）：以前在囤囤鼠里配的对话模型（默认 + 更多）搬进当前个人身份的 Pi，
/// 原来的默认成为 Pi 的默认模型。系统凭据里的旧 Key 不删，出了问题还找得回。企业身份下先不搬，等回到个人身份
pub async fn migrate_to_pi(app: &crate::store::Shared) {
    let items: Vec<(String, String, String, bool)> = {
        let db = app.db();
        if store::setting(&db, "llm_pi_migrated", "") == "1" || crate::tasks::enterprise_ns(&db).is_some() { return }
        let mut v = vec![];
        let (base, model) = (store::setting(&db, "llm_base_url", ""), store::setting(&db, "llm_model", ""));
        if !base.is_empty() && !model.is_empty() { v.push((base, model, key().unwrap_or_default(), true)); }
        for m in more_list(&db) {
            let (b, md) = (m["base_url"].as_str().unwrap_or("").to_string(), m["model"].as_str().unwrap_or("").to_string());
            if !b.is_empty() && !md.is_empty() { v.push((b, md, key_of(&more_key(m["id"].as_str().unwrap_or(""))).unwrap_or_default(), false)); }
        }
        v
    };
    let mut ok = true;
    let mut default = None;
    let mut custom: std::collections::BTreeMap<String, (String, String, String, Vec<String>)> = Default::default();
    for (base, model, key, is_default) in &items {
        let provider = match pi_builtin(base) {
            Some(p) => {
                if !key.is_empty() {
                    if let Err(e) = crate::bot_chat::pi::model::call(app, "set_key", json!({ "provider": p, "key": key }), json!({})).await {
                        eprintln!("[llm] 模型搬进 Pi 失败（{p}）：{e}");
                        ok = false;
                    }
                }
                p.to_string()
            }
            None => {
                let (id, name) = pi_custom(base);
                let e = custom.entry(id.clone()).or_insert((name, base.clone(), key.clone(), vec![]));
                if !e.3.contains(model) { e.3.push(model.clone()); }
                id
            }
        };
        if *is_default { default = Some((provider, model.clone(), base.clone())); }
    }
    for (id, (name, base, key, models)) in custom {
        if let Err(e) = crate::bot_chat::pi::model::call(app, "custom_save", json!({ "id": id, "name": name, "baseUrl": base, "apiKey": key, "models": models }), json!({})).await {
            eprintln!("[llm] 模型搬进 Pi 失败（{id}）：{e}");
            ok = false;
        }
    }
    if let Some((provider, model, base)) = default {
        if crate::bot_chat::pi::host::native_model(&app.db()).is_none() {
            if let Err(e) = crate::bot_chat::pi::host::set_native_model(app, &provider, &model) { eprintln!("[llm] Pi 默认模型没设上：{e}"); ok = false; }
        }
        // 同意过发给原来那家，换成 Pi 的同一家后不再问一遍
        let db = app.db();
        if store::setting(&db, "llm_consent", "") == base { let _ = store::set_setting(&db, "llm_consent", &format!("pi-native://{provider}")); }
    }
    if ok { let _ = store::set_setting(&app.db(), "llm_pi_migrated", "1"); }
}

/// 指定的那个（空或不在了 = 默认）
pub fn cfg_of(db: &Connection, id: &str) -> Result<Cfg, String> {
    match pi_find(db, id) {
        Some(m) => Ok(pi_cfg(m["provider"].as_str().unwrap_or(""), m["id"].as_str().unwrap_or(""))),
        None => config(db),
    }
}

/// Bot 用的：企业身份下用企业统一配置的模型，否则 Bot 自己选的（没选 = 默认）
pub fn bot_cfg(db: &Connection) -> Result<Cfg, String> {
    if let Some(c) = enterprise_cfg(db) { return Ok(c) }
    cfg_of(db, &bot_id(db))
}

/// 企业统一配置的对话模型：(身份, 企业服务地址, 成员凭证, 模型名)。钥匙只在企业服务器上，这里只有成员自己的登录凭证
static ENTERPRISE: std::sync::Mutex<Option<(String, String, String, String)>> = std::sync::Mutex::new(None);
const ENTERPRISE_PATH: &str = "/enterprise/v1/llm";
fn is_enterprise(cfg: &Cfg) -> bool { cfg.base_url.ends_with(ENTERPRISE_PATH) }
/// 当前身份是企业、且企业开放了成员对话模型时的配置；否则 None（回落本机配置）
pub fn enterprise_cfg(db: &Connection) -> Option<Cfg> {
    let ns = crate::tasks::enterprise_ns(db)?;
    let (_, base, token, model) = ENTERPRISE.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|v| v.0 == ns)?;
    Some(Cfg { base_url: format!("{base}{ENTERPRISE_PATH}"), model_fast: model.clone(), model, key: token })
}
/// 向企业服务问一次「成员能用哪个对话模型」。Bot 每轮开始、读设置时调；企业没开放或服务端还没这个入口 = 清空
pub async fn refresh_enterprise(app: &crate::store::Shared) {
    let _lease = crate::enterprise::namespace::read_lease().await;
    let auth = if crate::enterprise::session::is_private(&app.db()) { crate::enterprise::session::Auth::load(app).ok() } else { None };
    let mut found = None;
    if let Some(a) = auth {
        if let Ok((200, v)) = crate::enterprise::transport::request(&a.base, reqwest::Method::POST, "/enterprise/v1/llm/model", Some(&a.token), Some(json!({})), 65536).await {
            if let Some(model) = v["model"].as_str().filter(|m| !m.is_empty()) { found = Some((a.namespace.clone(), a.base.clone(), a.token.clone(), model.to_owned())); }
        }
    }
    *ENTERPRISE.lock().unwrap_or_else(|e| e.into_inner()) = found;
}


/// 跑任务 / 测试连接前取完整配置：企业下发的模型优先，否则是 Pi 里设为默认的模型（设置 → AI 与用量 → 配置模型）
pub fn config(db: &Connection) -> Result<Cfg, String> {
    if let Some(c) = enterprise_cfg(db) { return Ok(c) }
    // ponytail: 单测不起 Pi 进程，写了旧设置 llm_base_url 就直连假模型；正式编译里对话模型只有 Pi
    #[cfg(test)]
    { let b = store::setting(db, "llm_base_url", ""); if !b.is_empty() { return Ok(Cfg { model: store::setting(db, "llm_model", ""), model_fast: store::setting(db, "llm_model_fast", ""), base_url: b, key: String::new() }) } }
    let m = crate::bot_chat::pi::host::native_model(db).ok_or("尚未配置模型。在「设置 → AI 与用量 → 配置模型」中添加")?;
    let (provider, id) = (m["provider"].as_str().unwrap_or(""), m["id"].as_str().unwrap_or(""));
    Ok(Cfg { base_url: format!("pi-native://{provider}"), model: id.into(), model_fast: id.into(), key: String::new() })
}

pub fn consented(db: &Connection, cfg: &Cfg) -> bool {
    store::setting(db, "llm_consent", "") == cfg.base_url
}

pub fn consent(db: &Connection, cfg: &Cfg) -> rusqlite::Result<()> {
    store::set_setting(db, "llm_consent", &cfg.base_url)
}

/// 一次 chat/completions，返回回复正文。429 / 5xx / 超时 / 连不上 / 回复没读完或不是 JSON 重试 2 次（3 秒、10 秒后）；错误原文截 300 字，不带 Key。
/// DeepSeek 忙时非流式请求先一直回空行占着连接，等到超时就只读到空正文——以前当成不可重试的错误，整个任务停在半路
pub async fn chat(cfg: &Cfg, model: &str, system: &str, user: &str) -> Result<String, String> {
    chat_content(cfg, model, system, json!(user)).await
}

/// 同上，user 可以是 OpenAI 格式的多段内容（文字 + image_url），给看图模型用
pub async fn chat_content(cfg: &Cfg, model: &str, system: &str, user: Value) -> Result<String, String> {
    if cfg.base_url.starts_with("pi-native://") || is_enterprise(cfg) { return pi_chat(cfg, model, system, user).await }
    let body = json!({ "model": model, "temperature": 0.2, "messages": [
        { "role": "system", "content": system }, { "role": "user", "content": user } ] });
    let m = complete(cfg, &body).await?;
    m["content"].as_str().map(str::to_string).ok_or_else(|| "模型服务的回复中没有正文".to_string())
}

/// 经 Pi 调一次（bot_pi/model.rs）。OpenAI 格式的多段内容换成 Pi 的：图片只认 data: 地址（各处都先读成 data:）。
/// 企业模型临时注册成 Pi 的服务商：钥匙在企业服务器，这里只带成员凭证
async fn pi_chat(cfg: &Cfg, model: &str, system: &str, user: Value) -> Result<String, String> {
    let app = crate::bot_chat::pi::model::app().ok_or("囤囤鼠还没准备好")?;
    let user = match user {
        Value::Array(parts) => json!(parts.iter().filter_map(|p| match p["type"].as_str() {
            Some("text") => Some(json!({ "type": "text", "text": p["text"] })),
            Some("image_url") => {
                let (mime, data) = p["image_url"]["url"].as_str()?.strip_prefix("data:")?.split_once(";base64,")?;
                Some(json!({ "type": "image", "mimeType": mime, "data": data }))
            }
            _ => None,
        }).collect::<Vec<_>>()),
        Value::String(t) => json!(t),
        v => json!(v.to_string()),
    };
    let (target, providers) = pi_target(&Cfg { model: model.to_string(), ..cfg.clone() }, "auto");
    let provider = target["provider"].as_str().unwrap_or("").to_string();
    let args = json!({ "provider": provider, "id": model, "system": system, "user": user });
    let mut last = String::new();
    // 同直连时：连不上 / 429 / 5xx 隔 3 秒、10 秒再试；Key 不对、模型没有这类不重试
    for wait in [0u64, 3, 10] {
        if wait > 0 { tokio::time::sleep(Duration::from_secs(wait)).await; }
        if crate::tasks::cancelled() { return Err("已取消".into()) }
        match crate::bot_chat::pi::model::call(app, "complete", args.clone(), providers.clone()).await {
            Ok(v) => {
                let _ = USAGE_SINK.try_with(|sink| sink.lock().unwrap_or_else(|e| e.into_inner()).push(json!({ "prompt_tokens": v["usage"]["input"], "completion_tokens": v["usage"]["output"] })));
                record_native_usage(&provider, model, &v["usage"], TAG.try_with(|t| *t).unwrap_or("数据处理"));
                return v["text"].as_str().filter(|t| !t.is_empty()).map(str::to_string).ok_or_else(|| "模型服务的回复中没有正文".to_string());
            }
            Err(e) => {
                if ["401", "403", "Model not available", "No API key", "not configured"].iter().any(|k| e.contains(k)) { return Err(e) }
                last = e;
            }
        }
    }
    Err(last)
}

/// 模型聊天客户端：回环请求直连，其它地址沿用代理。
fn model_client(cfg:&Cfg)->Result<reqwest::Client,String>{
    let mut builder=reqwest::Client::builder().timeout(Duration::from_secs(300));
    let loopback=reqwest::Url::parse(&cfg.base_url).ok().and_then(|u|u.host_str().map(str::to_owned)).is_some_and(|host|host.eq_ignore_ascii_case("localhost")||host.trim_matches(['[',']']).parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback()));
    // Keep local model traffic on the machine; external endpoints retain their proxy configuration.
    if loopback{builder=builder.no_proxy();}
    // 带着企业登录凭证的请求不跟随重定向
    if is_enterprise(cfg){builder=builder.redirect(reqwest::redirect::Policy::none());}
    builder.build().map_err(|e|e.to_string())
}
/// 发一次 chat/completions，返回 choices[0].message
async fn complete(cfg: &Cfg, body: &Value) -> Result<Value, String> {
    // 任务被取消了，下一次调模型前就停（各流程不用自己查）
    if crate::tasks::cancelled() {
        return Err("已取消".into());
    }
    let client=model_client(cfg)?;
    let mut last = String::new();
    for wait in [0u64, 3, 10] {
        if wait > 0 {
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        let mut req = client.post(format!("{}/chat/completions", cfg.base_url)).json(body);
        if !cfg.key.is_empty() {
            req = req.bearer_auth(&cfg.key);
        }
        let res = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                last = format!("无法连接模型服务：{e}");
                continue;
            }
        };
        let status = res.status();
        let text = match res.text().await {
            Ok(t) => t,
            Err(e) => {
                last = format!("模型服务的回复读取不完整：{e}");
                continue;
            }
        };
        if status.is_success() {
            match serde_json::from_str::<Value>(&text) {
                Ok(v) if v["choices"][0]["message"].is_object() => {
                    record_usage(cfg, body, &v);
                    return Ok(v["choices"][0]["message"].clone());
                }
                Ok(_) => return Err(format!("模型服务的回复中没有正文：{}", cut(&text))),
                Err(_) => {
                    last = format!("模型服务回的不是 JSON：{}", if text.trim().is_empty() { "（空的）".to_string() } else { cut(&text) });
                    continue;
                }
            }
        }
        last = format!("模型服务返回 {}：{}", status.as_u16(), cut(&text));
        if !(status.as_u16() == 429 || status.is_server_error()) {
            break;
        }
    }
    Err(last)
}

/// 生成图片的配置（模型按对话 / 生成图片 / 生成视频三种能力配）：OpenAI 兼容的 images/generations 地址、模型、Key。
/// 先只存配置，囤囤鼠 Bot 对话里「出张图」时接上
pub fn img_view(db: &Connection) -> Value {
    json!({ "base_url": store::setting(db, "img_base_url", ""), "model": store::setting(db, "img_model", ""), "has_key": key_of("img_key").is_some_and(|k| !k.is_empty()) })
}

pub fn img_save(db: &Connection, b: &Value) -> Result<(), String> {
    let base = b["base_url"].as_str().unwrap_or("").trim().trim_end_matches('/');
    if !base.is_empty() && !(base.starts_with("https://") || is_local(base)) {
        return Err("地址要以 https:// 开头".into());
    }
    store::set_setting(db, "img_base_url", base).map_err(|e| e.to_string())?;
    store::set_setting(db, "img_model", b["model"].as_str().unwrap_or("").trim()).map_err(|e| e.to_string())?;
    match b["key"].as_str().map(str::trim) {
        Some(k) if !k.is_empty() => set_key_of("img_key", k),
        _ => Ok(()),
    }
}

/// 语音转写的配置：没填转写模型就是没配
#[derive(Clone)]
pub struct Asr {
    pub base_url: String,
    pub model: String,
    pub key: String,
    /// 本机转写（asr_local.rs）：Some(数据目录) 时 model 是本机模型 id，不走网络
    pub local: Option<std::path::PathBuf>,
    /// 常用语当热词（英文逗号分隔）；只有本机 Qwen3-ASR 用
    pub hotwords: String,
}

/// 语音转写的配置：asr_mode = local 用本机模型（模型没下完视为没配）；否则按在线服务（没填转写模型就是没配）
pub fn asr_config(db: &Connection, data: &std::path::Path) -> Option<Asr> {
    if store::setting(db, "asr_mode", "") == "local" {
        let id = store::setting(db, "asr_local_model", "sensevoice");
        let hotwords = crate::vocab::terms(db, 60).iter().map(|w| w.replace(',', " ")).collect::<Vec<_>>().join(",");
        return crate::asr_local::ready(data, &id).then(|| Asr { base_url: String::new(), model: id, key: String::new(), local: Some(data.to_path_buf()), hotwords });
    }
    let model = store::setting(db, "asr_model", "");
    if model.is_empty() {
        return None;
    }
    let own = store::setting(db, "asr_base_url", "");
    let base_url = if own.is_empty() { store::setting(db, "llm_base_url", "") } else { own };
    let key = key_of(ASR_KEY_USER).or_else(key).unwrap_or_default();
    (!base_url.is_empty()).then_some(Asr { base_url, model, key, local: None, hotwords: String::new() })
}

/// 直播可单独指定实时模型；未设置时跟随普通语音，配置失效时不暗中更换。
pub fn live_asr_config(db: &Connection, data: &std::path::Path) -> Option<Asr> {
    let id=store::setting(db,"asr_live_model","");
    if id.is_empty(){return asr_config(db,data)}
    if id!="xasr"{return None}
    let hotwords=crate::vocab::terms(db,60).iter().map(|w|w.replace(','," ")).collect::<Vec<_>>().join(",");
    crate::asr_local::ready(data,&id).then(||Asr{base_url:String::new(),model:id,key:String::new(),local:Some(data.to_path_buf()),hotwords})
}

/// 一段 WAV 交给 OpenAI 兼容的 /audio/transcriptions（要 verbose_json，带分句时间就一起回）。
/// 返回 (全文, [(起, 止, 句子)])；服务不给时间的分句为空。走付费闸门，同 chat
pub async fn transcribe(c: &Asr, wav: &[u8]) -> Result<(String, Vec<(f64, f64, String)>), String> {
    // 本机转写：长音频切窗转，按逐字时间分句，拆镜头直接按句子时间落到镜头。不要登录（登录检查放在它后面）
    if let Some(data) = &c.local {
        let (rate, pcm) = crate::parts::pcm(wav)?;
        let (data, id, hw) = (data.clone(), c.model.clone(), c.hotwords.clone());
        return tokio::task::spawn_blocking(move || crate::asr_local::transcribe_segments(&data, &id, &hw, rate, &pcm)).await.map_err(|e| e.to_string())?;
    }
    let b = "nuttle-asr-boundary-7c2f";
    let mut body: Vec<u8> = vec![];
    for (k, v) in [("model", c.model.as_str()), ("response_format", "verbose_json"), ("timestamp_granularities[]", "segment")] {
        body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend(wav);
    body.extend(format!("\r\n--{b}--\r\n").as_bytes());
    let client = reqwest::Client::builder().timeout(Duration::from_secs(300)).build().map_err(|e| e.to_string())?;
    let mut req = client.post(format!("{}/audio/transcriptions", c.base_url)).header("Content-Type", format!("multipart/form-data; boundary={b}")).body(body);
    if !c.key.is_empty() {
        req = req.bearer_auth(&c.key);
    }
    let res = req.send().await.map_err(|e| format!("连不上转写服务：{}", crate::downloads::net_why(e)))?;
    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("转写服务返回 {}：{}", status.as_u16(), cut(&text)));
    }
    // 有的服务按 response_format 回纯文字
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return Ok((text.trim().to_string(), vec![])) };
    let segs = v["segments"].as_array().into_iter().flatten()
        .filter_map(|s| Some((s["start"].as_f64()?, s["end"].as_f64()?, s["text"].as_str()?.trim().to_string())))
        .filter(|s| !s.2.is_empty())
        .collect();
    Ok((v["text"].as_str().unwrap_or("").trim().to_string(), segs))
}

/// 测试连接：发一句「只回 ok」
pub async fn test(cfg: &Cfg) -> Result<Value, String> {
    let t = Instant::now();
    let reply = chat(cfg, &cfg.model, "You are a connectivity check.", "Reply with exactly: ok").await?;
    Ok(json!({ "ok": true, "model": cfg.model, "ms": t.elapsed().as_millis() as u64, "reply": cut(&reply) }))
}

fn cut(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() > 300 {
        format!("{}…", s.chars().take(300).collect::<String>())
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn realtime_asr_inherits_or_overrides_without_changing_normal_audio(){
        let dir=std::env::temp_dir().join(format!("nuttle-asr-scopes-{}",std::process::id()));let _rm=crate::store::TempDir(dir.clone());
        let app=store::open(dir.clone()).unwrap();let db=app.db();
        // 配置解析夹具，只写就绪标记，不加载识别器、不调用网络或系统凭据。
        for id in ["sensevoice","xasr","qwen3"]{let p=dir.join("asr").join(id);std::fs::create_dir_all(&p).unwrap();std::fs::write(p.join(".done"),"sha256").unwrap();}
        store::set_setting(&db,"asr_mode","local").unwrap();store::set_setting(&db,"asr_local_model","sensevoice").unwrap();
        assert_eq!(live_asr_config(&db,&dir).unwrap().model,"sensevoice");
        store::set_setting(&db,"asr_live_model","xasr").unwrap();
        assert_eq!(live_asr_config(&db,&dir).unwrap().model,"xasr");assert_eq!(asr_config(&db,&dir).unwrap().model,"sensevoice");
        store::set_setting(&db,"asr_local_model","qwen3").unwrap();assert_eq!(live_asr_config(&db,&dir).unwrap().model,"xasr");
        store::set_setting(&db,"asr_live_model","").unwrap();assert_eq!(live_asr_config(&db,&dir).unwrap().model,"qwen3");
        store::set_setting(&db,"asr_live_model","xasr").unwrap();std::fs::remove_file(dir.join("asr/xasr/.done")).unwrap();
        assert!(live_asr_config(&db,&dir).is_none());assert_eq!(asr_config(&db,&dir).unwrap().model,"qwen3");
        std::fs::write(dir.join("asr/xasr/.done"),"sha256").unwrap();std::fs::remove_file(dir.join("asr/qwen3/.done")).unwrap();
        assert!(asr_config(&db,&dir).is_none());assert_eq!(live_asr_config(&db,&dir).unwrap().model,"xasr");
    }

    /// 更多对话模型：只用本机地址（不要 Key，不碰凭据里真实的 Key）——加、改、Bot 选用、删了退回默认
    #[test]
    fn more_models_for_bot() {
        let dir = std::env::temp_dir().join(format!("nuttle-llm-more-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = store::open(dir).unwrap();
        let db = app.db();
        assert!(config(&db).is_err(), "Pi 里没接模型 = 没配");
        test_pi_models(&db, &[("deepseek", "deepseek-flash", true), ("fixture", "other", false)]);
        let v = more_view(&db);
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!((v["items"][0]["default"].as_bool(), v["items"][1]["model"].as_str()), (Some(true), Some("other")));
        assert_eq!(bot_cfg(&db).unwrap().model, "deepseek-flash", "没选过就是默认");
        assert!(set_bot_options(&db, &json!({ "id": "pi-native:x/没有这个" })).is_err());
        set_bot_options(&db, &json!({ "id": pi_id("fixture", "other") })).unwrap();
        let c = bot_cfg(&db).unwrap();
        assert_eq!((c.base_url.as_str(), c.model.as_str()), ("pi-native://fixture", "other"));
        assert_eq!(config(&db).unwrap().model, "deepseek-flash", "其他功能仍用默认");
        test_pi_models(&db, &[("deepseek", "deepseek-flash", true)]);
        assert_eq!(bot_cfg(&db).unwrap().model, "deepseek-flash", "移除了退回默认");
    }

    /// 200 却是空正文（忙时空行占着连接、读到超时）重试，不让整个任务停在半路
    #[tokio::test]
    async fn retries_empty_success_body() {
        use axum::{routing::post, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let stub = Router::new().route("/v1/chat/completions", post(move || {
            let first = n2.fetch_add(1, Ordering::SeqCst) == 0;
            async move { if first { "\n\n".to_string() } else { json!({ "choices": [{ "message": { "content": "ok" } }] }).to_string() } }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let cfg = Cfg { base_url: format!("http://localhost:{port}/v1"), model: "m".into(), model_fast: "m".into(), key: String::new() };
        assert_eq!(chat(&cfg, "m", "s", "u").await.unwrap(), "ok");
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn local_hosts_need_no_key() {
        assert!(is_local("http://localhost:11434/v1"));
        assert!(is_local("http://127.0.0.1:8000/v1"));
        assert!(!is_local("https://api.deepseek.com"));
        assert!(!is_local("https://localhost.evil.com/v1"));
    }

    #[test]
    fn bot_reasoning_options_validate_and_persist() {
        let dir=std::env::temp_dir().join(format!("nuttle-effort-{}-{}",std::process::id(),hex::encode(crate::carry::random::<8>())));let _rm=store::TempDir(dir.clone());let app=store::open(dir).unwrap();let db=app.db();
        assert_eq!(bot_reasoning_levels(&db,"https://api.deepseek.com","deepseek-flash"),vec!["auto","off","low","high","max"]);
        // 官方价：高峰（周五 UTC 02:00）与非高峰（周六）差一倍；别家地址、不认识的模型不计价
        use chrono::TimeZone;let peak=chrono::Utc.with_ymd_and_hms(2026,11,20,2,0,0).unwrap();let off=chrono::Utc.with_ymd_and_hms(2026,11,21,2,0,0).unwrap();
        let p=deepseek_cost("https://api.deepseek.com","deepseek-flash",1_000_000,1_000_000,1_000_000,peak);assert!((p-(0.3+0.006+1.2)).abs()<1e-9);
        assert!((deepseek_cost("https://api.deepseek.com","deepseek-flash",1_000_000,1_000_000,1_000_000,off)-p/2.0).abs()<1e-9);
        assert_eq!(deepseek_cost("https://api.deepseek.com.evil","deepseek-flash",1,1,1,peak),0.0);assert_eq!(deepseek_cost("https://api.deepseek.com","deepseek-chat",1,1,1,peak),0.0);
        assert!(bot_reasoning_levels(&db,"https://api.deepseek.com.evil/v1","deepseek-flash").is_empty());
        assert!(bot_reasoning_levels(&db,"https://other.example/v1","deepseek-flash").is_empty());
        assert!(bot_reasoning_levels(&db,"https://api.deepseek.com","unknown-model").is_empty());
        // Pi catalog: same host + same id + reasoning => levels by Pi's rule; the entry is handed to Pi only for a concrete level
        let cat=crate::bot_chat::pi::runtime::catalog_at(std::path::Path::new(db.path().unwrap()).parent().unwrap());std::fs::create_dir_all(&cat).unwrap();
        std::fs::write(cat.join("x.json"),json!({"models":[{"id":"think-1","api":"openai-completions","baseUrl":"https://api.example.test/v1","reasoning":true,"thinkingLevelMap":{"minimal":null,"max":"max"},"compat":{"thinkingFormat":"qwen"}},{"id":"plain-1","api":"openai-completions","baseUrl":"https://api.example.test/v1","reasoning":false}]}).to_string()).unwrap();
        assert_eq!(bot_reasoning_levels(&db,"https://api.example.test/v1","think-1"),vec!["auto","off","low","medium","high","max"]);
        assert!(bot_reasoning_levels(&db,"https://api.example.test/v1","plain-1").is_empty());assert!(bot_reasoning_levels(&db,"https://other.example/v1","think-1").is_empty());
        let c=Cfg{base_url:"https://api.example.test/v1".into(),model:"think-1".into(),model_fast:String::new(),key:String::new()};
        assert!(pi_thinking(&db,&c,"auto").is_null());assert_eq!(pi_thinking(&db,&c,"high")["compat"]["thinkingFormat"],"qwen");
        let base="https://api.deepseek.com";let model="deepseek-flash";
        let map=json!({bot_reasoning_key(base,model):"high"});store::set_setting(&db,"bot_reasoning",&map.to_string()).unwrap();
        assert_eq!(bot_reasoning(&db,base,model),"high");assert_eq!(bot_reasoning(&db,base,"deepseek-v4-pro"),"auto");
        test_pi_models(&db,&[("fixture","fixture",false),("fixture","other",false)]);let id=pi_id("fixture","other");
        assert!(set_bot_options(&db,&json!({"id":id,"effort":"max"})).is_err());assert_eq!(bot_id(&db),"","invalid effort must not partially change the model");
        set_bot_options(&db,&json!({"id":id})).unwrap();assert_eq!(bot_id(&db),id);
        assert!(set_bot_options(&db,&json!({"id":42})).is_err());
    }

}
