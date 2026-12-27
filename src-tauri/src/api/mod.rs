//! HTTP 路由：采集入口 /ingest、扩展配置 /config、控制台 /api/*、MCP /mcp。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter};
use serde_json::{json, Value};

use crate::mcp::McpServer;
use crate::store::{self, count, data_cursor, like, now, rows, Obj, Shared};

type Q = Query<HashMap<String, String>>;

type R = Result<Response, Response>;

mod base;
mod capture;
mod organize;
mod workbench;
mod ai;
mod workflow;
pub(crate) mod desk;
mod devices;
mod collab;
pub(crate) use {base::*, capture::*, organize::*, workbench::*, ai::*, devices::*, collab::*};
#[cfg(test)]
#[path="api_scope_tests.rs"]
mod team_scope_tests;

fn j(v: Value) -> Response {
    Json(v).into_response()
}

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({ "error": plain(msg.into()) }))).into_response()
}

/// SQLite 的报错原话是英文，换成能照着做的一句。读到坏数据时同时记日志：
/// 坏的可能只是系统内存里缓存的那一页、硬盘上是好的，重启电脑就重新读（2026-12-23 主库遇到过，「事物」一直打不开）
fn plain(msg: String) -> String {
    if msg.contains("database disk image is malformed") {
        crate::elog!("[nuttle] 读数据库时遇到坏数据：{msg}");
        return "读取数据库时遇到损坏的数据，请重启电脑后重试".into();
    }
    match msg.as_str() {
        m if m.contains("database or disk is full") => "磁盘空间不足，请清理后重试".into(),
        m if m.contains("disk I/O error") => "硬盘读写出错，请稍后重试".into(),
        m if m.contains("database is locked") => "数据库繁忙，请稍后重试".into(),
        _ => msg,
    }
}

#[cfg(test)]
#[test]
fn sqlite_faults_read_as_plain_words() {
    assert_eq!(plain("database or disk is full".into()), "磁盘空间不足，请清理后重试");
    assert_eq!(plain("database disk image is malformed".into()), "读取数据库时遇到损坏的数据，请重启电脑后重试");
    assert_eq!(plain("缺少 id".into()), "缺少 id");
}

/// 要用到服务器的功能（分享链接、手机配对、云端中继）进门先看登录：没登录回 401 {error, need_login}，界面弹登录、登录完把这个请求重发一次
fn signed_in() -> Result<(), Response> {
    if crate::account::active() {
        return Ok(());
    }
    Err((StatusCode::UNAUTHORIZED, Json(json!({ "error": crate::account::NEED_LOGIN, "need_login": true }))).into_response())
}

/// 测模型连接的报错
fn test_err(e: String) -> Response {
    err(StatusCode::BAD_GATEWAY, e)
}

fn ie(e: impl std::fmt::Display) -> Response {
    err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

/// 阻塞活儿（整表扫描、解析大量正文、读写文件）放阻塞线程：不占系统代理所在的异步线程
async fn blocking(f: impl FnOnce() -> R + Send + 'static) -> R {
    tokio::task::spawn_blocking(f).await.map_err(ie)?
}

/// 可被多个入口复用的操作的失败：状态码 + 文案，由调用方决定包成 HTTP 响应还是 MCP 结果
pub(crate) type Fail = (StatusCode, String);

fn fail(code: StatusCode, msg: impl Into<String>) -> Fail {
    (code, msg.into())
}

fn fi(e: impl std::fmt::Display) -> Fail {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

/// 控制台页面 = server/ui/ 下的分片按 parts.rs 的顺序首尾相接，编译时拼好内嵌
macro_rules! ui_page {
    ($($part:literal)*) => {
        const PAGE: &str = concat!($(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../server/ui/", $part))),*);
    };
}
include!("../../../server/ui/parts.rs");

/// 从磁盘现拼。路径给 server/ui；拆分前的写法 server/ui.html 也认
fn page_from_disk(path: &str) -> Result<String, String> {
    let dir = std::path::Path::new(path.strip_suffix(".html").unwrap_or(path));
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).map_err(|e| format!("{}: {e}", dir.join(f).display()));
    read("parts.rs")?.lines().filter_map(|l| l.trim().strip_prefix('"')?.split('"').next()).map(read).collect()
}

/// 首页。开发时设环境变量 NUTTLE_UI_FILE 指向 server/ui，就从磁盘现拼，改了界面刷新即生效、不用重编；读不到时页面上写出是哪个文件。
/// 没设（正式版）用随 exe 内嵌的那份。
/// 国内包（service.rs）：页面里的 nuttle.dev（隐私政策、群二维码、代理直连规则等）换成本包的服务器
async fn index_html() -> Html<String> {
    let page = match std::env::var("NUTTLE_UI_FILE") {
        Ok(p) => page_from_disk(&p).unwrap_or_else(|e| e),
        Err(_) => PAGE.to_string(),
    };
    // macOS 的系统 WebKit 只认带前缀的 user-select
    let page = if cfg!(target_os = "macos") { page.replace("user-select:", "-webkit-user-select:") } else { page };
    let host = crate::service::host();
    Html(if host == "nuttle.dev" { page } else { page.replace("nuttle.dev", host) })
}

pub fn router(app: Shared) -> Router {
    let _ = OLD_EXT.set(path_ext_origin(&app.data.join("extension")));
    let for_mcp = app.clone();
    let mcp = StreamableHttpService::new(
        move || Ok(McpServer::new(for_mcp.clone())),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default(),
    );
    let base = Router::new()
        .route("/", get(index_html))
        // 引导库 driver.js（MIT，vendored），随 exe 内嵌，离线可用
        .route("/vendor/driver.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../../../server/vendor/driver.js")) }))
        // 英文界面对照表，与控制台一起内嵌
        .route("/i18n-en.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../../../server/i18n-en.js")) }))
        // 后端报错的英文，只有英文界面会取
        .route("/i18n-en-err.json", get(|| async { ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], include_str!("../../../server/i18n-en-err.json")) }))
        // 直播总结报告的排版（按 Gemini 设计稿）：样式 + 排版函数；开发时同首页一样从磁盘读（NUTTLE_UI_FILE 同目录）
        .route("/live-report.js", get(|| async {
            let f = std::env::var("NUTTLE_UI_FILE").ok().and_then(|p| std::fs::read_to_string(std::path::Path::new(&p).with_file_name("live-report.js")).ok());
            ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], f.unwrap_or_else(|| include_str!("../../../server/live-report.js").to_string()))
        }))
        .route("/vendor/driver.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../../../server/vendor/driver.css")) }))
        // 界面 Latin 字体 Inter（SIL OFL 1.1，见 server/vendor/Inter-OFL.txt；latin 子集可变字重，48KB），随 exe 内嵌
        .route("/vendor/xterm.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "max-age=86400")], include_str!("../../../server/vendor/xterm.js")) }))
        .route("/vendor/xterm-fit.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "max-age=86400")], include_str!("../../../server/vendor/xterm-fit.js")) }))
        .route("/vendor/xterm.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::CACHE_CONTROL, "max-age=86400")], include_str!("../../../server/vendor/xterm.css")) }))
        .route("/vendor/nut.png", get(|| async { ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], include_bytes!("../../../server/vendor/nut.png").as_slice()) }))
        .route("/vendor/inter-latin.woff2", get(|| async { ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "max-age=31536000, immutable")], include_bytes!("../../../server/vendor/inter-latin.woff2").as_slice()) }))
        // 界面 Latin 字体 Niphra Sans（SIL OFL 1.1，见 server/vendor/Niphra-OFL.txt）；缺的字符退回 Inter
        .route("/vendor/niphra-latin.woff2", get(|| async { ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "max-age=31536000, immutable")], include_bytes!("../../../server/vendor/niphra-latin.woff2").as_slice()) }))
        .route("/health", get(health))
        // 扩展单条最大 2MB、一批最多 500 条且 JSON 转义后会变大，axum 默认 2MB 上限会让整批永远 413
        .route("/ingest", post(ingest).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/config", get(config))
        .route("/browser/result", post(browser_result).layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024)))
        .route("/browser/input", post(browser_input))
        .route("/hint", get(hint_page))
        .route("/browser/part", get(browser_part))
        .route("/browser/file", post(browser_file).layer(axum::extract::DefaultBodyLimit::max(320 * 1024 * 1024)))
        .route("/api/state", get(api_state))
        .route("/api/slow", get(api_slow))
        // SSE 事件流：后台一有微信新动态就推，前端 EventSource 立刻刷新（DB→界面真推，不等轮询）
        .route("/api/events", get(api_events))
        .route("/api/settings", post(api_settings))
        .route("/api/platform", post(api_platform).delete(api_platform))
        .route("/api/interface", post(api_interface))
        .route("/api/interface/note", post(api_interface_note))
        .route("/api/mapping/export", post(api_mapping_export))
        .route("/api/market", get(api_market))
        .route("/api/market/refresh", post(api_market_refresh))
        .route("/api/market/install", post(api_market_install))
        .route("/api/market/uninstall", post(api_market_uninstall))
        .route("/api/skills", post(api_skill_install).delete(api_skill_remove))
        // 平台入口：一个平台一个总入口；AI 的申请在这里批准
        .route("/api/platforms", get(api_platforms))
        .route("/api/platforms/install", post(api_platforms_install))
        .route("/api/platforms/part", post(api_platforms_part))
        .route("/api/platforms/uninstall", post(api_platforms_uninstall))
        .route("/api/approvals/decide", post(api_approvals_decide))
        .route("/api/approvals/policy", get(api_policy).post(api_policy_set))
        // Webhook 推送
        .route("/api/push", get(api_push).post(api_push_save).delete(api_push_delete))
        .route("/api/push/test", post(api_push_test))
        // 完整导出：开放格式，随时带走
        .route("/api/export/all", post(api_export_all))
        // 原貌版本
        .route("/api/versions", get(api_versions))
        .route("/api/plugins", get(api_plugins).delete(api_plugin_uninstall))
        .route("/api/plugins/install", post(api_plugin_install))
        .route("/api/plugins/store", get(api_plugin_store))
        .route("/api/plugins/toggle", post(api_plugin_toggle))
        // 洞察
        .route("/api/insights", get(api_insights).post(api_insight_create).delete(api_insight_delete))
        .route("/api/insights/job", get(api_insight_job))
        .route("/api/insights/run", post(api_insight_run))
        .route("/api/insights/watch", post(api_insight_watch))
        .route("/api/insights/stop", post(api_insight_stop))
        .route("/api/insights/verdict", post(api_insights_verdict))
        .route("/api/digest", get(api_digest).post(api_digest_save))
        .route("/api/digest/run", post(api_digest_run))
        .route("/api/brief/act", post(api_brief_act))
        .route("/api/kb", get(api_kb))
        .route("/api/kb/topics", post(api_kb_topic_save).delete(api_kb_topic_delete))
        .route("/api/kb/topic", get(api_kb_topic))
        .route("/api/kb/claims", get(api_kb_claims))
        .route("/api/kb/link", post(api_kb_link))
        .route("/api/kb/links", get(api_kb_links))
        .route("/api/kb/verdict", post(api_kb_verdict))
        .route("/api/kb/compile", post(api_kb_compile))
        .route("/api/kb/stop", post(api_kb_stop))
        .route("/api/kb/suggest", post(api_kb_suggest))
        .route("/api/kb/analyze", post(api_kb_analyze))
        .route("/api/kb/consolidate", post(api_kb_consolidate))
        .route("/api/kb/export", post(api_kb_export))
        .route("/api/work/convo", get(api_work_convo).post(api_work_convo_set))
        .route("/api/work/convo/update", post(api_work_update))
        .route("/api/work/item", post(api_work_item))
        .route("/api/work/register", post(api_work_register))
        .route("/api/work/today", get(api_work_today))
        .route("/api/work/projects", get(api_work_projects).post(api_work_project_save))
        .route("/api/work/project", get(api_work_project))
        .route("/api/work/notes", get(api_work_notes).post(api_work_note_save))
        .route("/api/work/rules", get(api_work_rules))
        .route("/api/decisions", get(api_decisions).post(api_decision_act))
        .route("/api/work/prep", get(api_work_prep))
        .route("/api/work/rules/take", post(api_work_rule_take))
        .route("/api/work/output", get(api_work_output_get).post(api_work_output))
        .route("/api/work/mine", get(api_work_mine))
        .route("/api/work/output/deliver", post(api_work_deliver))
        .route("/api/work/output/html", get(api_work_output_html))
        .route("/api/signal", get(api_signal).post(api_signal_set))
        .route("/api/feishu", get(api_feishu).post(api_feishu_save))
        .route("/api/feishu/chats", get(api_feishu_chats))
        .route("/api/feishu/sync", post(api_feishu_sync))
        // 邮箱：账号、文件夹、立即同步
        .route("/api/mail", get(api_mail).post(api_mail_save))
        .route("/api/mail/remove", post(api_mail_remove))
        .route("/api/mail/folders", post(api_mail_folders))
        .route("/api/mail/sync", post(api_mail_sync))
        .route("/api/files", get(api_files).post(api_files_save))
        .route("/api/connectors", get(api_connectors).post(api_connectors_save))
        .route("/api/mcp-servers", get(api_mcp_servers).post(api_mcp_servers_save))
        .route("/api/mcp-servers/refresh", post(api_mcp_servers_refresh))
        .route("/api/mcp-servers/oauth", post(api_mcp_oauth_start))
        .route("/api/tasks", get(api_tasks))
        .route("/api/tasks/cancel", post(api_tasks_cancel))
        .route("/api/tasks/answer", post(api_tasks_answer))
        .route("/api/tasks/modes", get(api_tasks_modes).post(api_tasks_modes_set))
        .route("/api/subs", get(api_subs).post(api_subs_set))
        .route("/api/ai-usage", get(api_ai_usage))
        .route(crate::mcp_oauth::CALLBACK, get(api_mcp_oauth_callback))
        .route("/api/mcp-servers/collect", post(api_mcp_servers_collect))
        .route("/api/bot/chat", get(api_bot_chat).post(api_bot_chat_send).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/imggen/config", get(api_imggen).post(api_imggen_save))
        .route("/api/asr/local", get(api_asr_local).post(api_asr_local_set))
        .route("/api/asr/local/download", post(api_asr_local_download))
        .route("/api/asr/vocab", get(|State(app): State<Shared>| async move { j(store::with_db(&app, crate::vocab::view).await) })
            .post(|State(app): State<Shared>, Json(b): Json<Value>| async move {
                blocking(move || crate::vocab::set_manual(&app.db(), b["text"].as_str().unwrap_or("")).map(|_| j(json!({ "ok": true }))).map_err(ie)).await
            }))
        .route("/api/wx-collect/run", post(|State(app): State<Shared>| async move { crate::wx_collect::tick(&app).await.map(j).map_err(|e| err(StatusCode::BAD_GATEWAY, e)) }))
        .route("/api/bot/chat/decide", post(api_bot_chat_decide))
        .route("/api/bot/chat/clear", post(api_bot_chat_clear))
        .route("/api/bot/chat/new", post(api_bot_chat_new))
        .route("/api/secrets", get(api_secrets).post(api_secret_save))
        .route("/api/bot/skills", get(api_bot_skills))
        .route("/api/bot/skills/source", get(api_bot_skills_source))
        .route("/api/bot/skills/set", post(api_bot_skills_set))
        .route("/api/bot/skills/save", post(api_bot_skills_save))
        .route("/api/bot/skills/remove", post(api_bot_skills_remove))
        .route("/api/bot/skills/update", post(api_bot_skills_update))
        .route("/api/bot/skills/versions", get(api_bot_skills_versions).post(api_bot_skills_restore))
        .route("/api/bot/skills/stage", post(api_bot_skills_stage).layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/api/bot/file", get(api_bot_file))
        .route("/api/asr/transcribe", post(api_asr_transcribe).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/connectors/run", post(api_connectors_run))
        .route("/api/files/pick", post(api_files_pick))
        .route("/api/files/webdav", post(api_files_webdav))
        .route("/api/files/webdav/remove", post(api_files_webdav_remove))
        .route("/api/files/scan", post(api_files_scan))
        .route("/api/parts", get(api_parts))
        .route("/api/industry", get(api_industry).post(api_industry_set))
        .route("/api/relay", get(api_relay).post(api_relay_set))
        .route("/api/devices/access", get(api_dev_access).post(api_dev_access_set))
        .route("/api/sync", get(api_sync).post(api_sync_set))
        .route("/api/backup", get(api_backup).post(api_backup_set))
        .route("/api/backup/run", post(api_backup_run))
        .route("/api/backup/restore", post(api_backup_restore))
        .route("/api/backup/forget", post(api_backup_forget))
        .route("/api/pieces", get(api_pieces).post(api_pieces_save))
        .route("/api/pieces/one", get(api_pieces_one))
        .route("/api/pieces/quote", post(api_pieces_quote))
        .route("/api/pieces/restore", post(api_pieces_restore))
        .route("/api/pieces/delete", post(api_pieces_delete))
        .route("/api/pieces/export", get(api_pieces_export))
        .route("/api/pieces/media", get(api_pieces_media_file))
        .route("/api/pieces/media/remove", post(api_pieces_media_remove))
        .route("/api/share-links", get(api_share_links).post(api_share_link))
        .route("/api/share-links/stop", post(api_share_link_stop))
        .route("/api/share-links/comments", get(api_share_link_comments))
        .route("/api/works/from_bench", post(api_works_from_bench))
        .route("/api/works/folder", post(api_works_folder))
        .route("/api/works/scan", post(api_works_scan))
        .route("/api/works/shots", post(api_works_shots))
        .route("/api/works/clip", post(api_works_clip))
        .route("/api/works/file", get(api_works_file))
        .route("/api/pieces/publication", post(api_publication))
        .route("/api/review/bind", post(api_review_bind))
        .route("/api/gen/config", get(api_gen_config).post(api_gen_config_save))
        .route("/api/gen/propose", post(api_gen_propose))
        .route("/api/gen/submit", post(api_gen_submit))
        .route("/api/gen/cancel", post(api_gen_cancel))
        .route("/api/gen/poll", post(api_gen_poll))
        .route("/api/gen/mark", post(api_gen_mark))
        .route("/api/gen/qc", post(api_gen_qc))
        .route("/api/works/product", post(api_works_product))
        .route("/api/sync/run", post(api_sync_run))
        .route("/api/industry/home", get(api_industry_home))
        .route("/api/parts/run", post(api_parts_run))
        .route("/api/parts/edit", post(api_parts_edit))
        .route("/api/parts/scan", post(api_parts_scan).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/parts/speech", post(api_parts_speech).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/parts/rows", post(api_parts_rows).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/parts/frame", get(api_parts_frame))
        .route("/api/parts/kind", post(api_parts_kind))
        .route("/api/shotq", get(api_shotq).post(api_shotq_post))
        .route("/api/carry", get(api_carry).post(api_carry_post))
        .route("/api/teams", get(api_teams).post(api_teams_post).layer(axum::extract::DefaultBodyLimit::max(3 * 1024 * 1024)))
        .route("/api/enterprise", get(api_enterprise).post(api_enterprise_post))
        .route("/api/teams/object", get(api_team_object))
        .route("/api/teams/sources", get(api_team_sources).post(api_team_sources_post))
        .route("/api/teams/sources/state", post(api_team_sources_refresh))
        .route("/api/teams/messages", get(api_team_messages))
        .route("/api/teams/media", get(api_team_media))
        .route("/api/objects", get(api_objects))
        .route("/api/parts/export", post(api_parts_export))
        .route("/api/mailbot", get(api_mailbot).post(api_mailbot_save))
        .route("/api/me", get(api_me))
        .route("/api/me/portrait", post(api_me_portrait))
        .route("/api/mailbot/brief", get(api_mailbot_brief))
        .route("/api/mailbot/run", post(api_mailbot_run))
        .route("/api/mailbot/dismiss", post(api_mailbot_dismiss))
        .route("/api/follows", get(api_follows).post(api_follows_set))
        .route("/api/follows/refresh", post(api_follows_refresh))
        .route("/api/follows/remote", get(api_follows_remote))
        .route("/api/wechat-local/remote_chat", get(api_wx_remote_chat))
        .route("/api/follows/seen", post(api_follows_seen))
        .route("/api/follows/author", post(api_follows_author))
        .route("/api/llm", get(api_llm).post(api_llm_save))
        .route("/api/llm/test", post(api_llm_test))
        .route("/api/llm/pi", post(api_llm_pi))
        .route("/api/llm/more", get(api_llm_more))
        .route("/api/bot/model", post(api_bot_model))
        .route("/api/bot/engine", get(api_bot_engine).post(api_bot_engine_set))
        .route("/api/bot/memory", get(api_bot_memory).post(api_bot_memory_save))
        .route("/api/bot/workflow",post(workflow::workflow))
        .route("/api/bot/desk", post(desk::handle))
        .route("/api/bot/runs",get(api_bot_runs))
        .route("/api/bot/packages",get(api_bot_packages).post(api_bot_packages_set))
        .route("/api/bot/methods",get(api_bot_methods).post(api_bot_methods_set))
        .route("/api/bot/pi",get(api_pi_host).post(api_pi_host_set))
        .route("/api/bot/pi/interaction",get(api_pi_host).post(api_pi_host_set))
        .route("/api/bot/memory/delete", post(api_bot_memory_delete))
        .route("/api/bot/memory/history", get(api_bot_memory_history))
        .route("/api/bot/memory/template", post(api_bot_memory_template))
        .route("/api/bot/memory/review", post(api_bot_memory_review))
        .route("/api/bot/cancel", post(api_bot_cancel))
        .route("/api/bot/inputs",post(api_bot_input).layer(axum::extract::DefaultBodyLimit::max(10*1024*1024)))
        .route("/api/bot/inputs/info",get(api_bot_input_info))
        .route("/api/bot/files/task",post(api_bot_file_task))
        .route("/api/bot/artifacts",get(api_bot_artifact))
        .route("/api/bot/artifacts/save",post(api_bot_artifact_save))
        .route("/api/bot/artifacts/preview",get(api_bot_artifact_preview))
        .route("/api/downloads", get(api_downloads).post(api_download_start).delete(api_download_delete))
        .route("/api/downloads/retry", post(api_download_retry))
        .route("/api/downloads/clear", post(api_download_clear))
        .route("/api/downloads/link", post(api_download_link))
        .route("/api/components", get(api_components).post(api_components_update))
        .route("/api/downloads/open", post(api_download_open))
        .route("/api/downloads/file", get(api_download_file))
        .route("/api/feishu/file", get(crate::feishu_docs::serve))
        .route("/api/feishu/file/save", post(crate::feishu_docs::save))
        .route("/api/thread", get(api_thread))
        .route("/api/home", get(api_home))
        // 账号
        .route("/api/account", get(api_account))
        .route("/api/account/code", post(api_account_code))
        .route("/api/account/verify", post(api_account_verify))
        .route("/api/account/logout", post(api_account_logout))
        .route("/api/account/delete", post(api_account_delete))
        .route("/api/new", get(api_new))
        .route("/api/products/values", get(api_field_values))
        .route("/api/proxy/cert", post(api_proxy_cert))
        .route("/api/proxy/system", post(api_proxy_system))
        .route("/api/capture", post(api_capture))
        .route("/api/recipe", get(api_recipe))
        .route("/api/entity/tag", post(api_entity_tag).delete(api_entity_tag))
        .route("/api/entity/lookup", post(api_entity_lookup))
        .route("/api/raw", get(api_raw).delete(api_raw_delete))
        .route("/api/search", get(api_search))
        .route("/api/things", get(api_things).post(api_thing_from_record))
        .route("/api/things/one", get(api_things_one))
        .route("/api/things/decide", post(api_things_decide))
        .route("/api/things/alias", post(api_things_alias))
        .route("/api/things/delete", post(api_things_delete))
        .route("/api/things/merge", post(api_things_merge))
        .route("/api/things/maturity", post(api_things_maturity))
        .route("/api/partners", get(api_partners).post(api_partner_add))
        .route("/api/partners/remove", post(api_partner_remove))
        .route("/api/partners/send", post(api_partner_send))
        .route("/api/partners/pull", post(api_partner_pull))
        // 手机对话：配对、channel 脚本取消息与回复、Stop 钩子兜底
        .route("/api/phone", get(api_phone))
        .route("/api/phone/pair", post(api_phone_pair))
        .route("/api/phone/pair/cancel", post(api_phone_pair_cancel))
        .route("/api/phone/revoke", post(api_phone_revoke))
        .route("/api/agent", get(api_agent))
        .route("/api/agent/projects", post(api_agent_add))
        .route("/api/agent/projects/update", post(api_agent_update))
        .route("/api/agent/projects/remove", post(api_agent_project_remove))
        .route("/api/agent/custom", post(api_agent_custom))
        .route("/api/agent/custom/remove", post(api_agent_custom_remove))
        .route("/api/agent/session", get(api_agent_session))
        .route("/api/agent/decide", post(api_agent_decide))
        .route("/api/agent/stop", post(api_agent_stop))
        .route("/api/agent/now", post(api_agent_now))
        .route("/api/agent/handoff", post(api_agent_handoff))
        .route("/api/agent/remove", post(api_agent_remove))
        .route("/api/agent/rename", post(api_agent_rename))
        .route("/api/agent/assign", post(api_agent_assign))
        .route("/api/agent/crew", get(api_agent_crew))
        .route("/api/agent/crew/say", post(api_agent_crew_say))
        .route("/api/agent/crew/member", post(api_agent_crew_member))
        .route("/api/work/deps", post(api_work_deps))
        .route("/api/agent/ai", get(api_agent_ai))
        .route("/api/agent/open", post(api_agent_open).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/agent/say", post(api_agent_say).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/agent/set", post(api_agent_set))
        .route("/api/agent/img", get(api_agent_img))
        .route("/api/agent/media", get(api_agent_media))
        .route("/api/agent/file", post(api_agent_file))
        .route("/api/agent/term", post(api_agent_term))
        .route("/api/agent/term/close", post(api_agent_term_close))
        .route("/api/agent/term/ws", get(api_agent_term_ws))
        .route("/api/projects", get(api_projects))
        .route("/api/projects/records", post(api_project_records))
        .route("/api/projects/found", get(api_projects_found))
        .route("/api/work/item/ai", get(api_item_ai))
        .route("/api/know", get(api_know))
        .route("/api/know/ask", post(api_know_ask))
        .route("/api/know/ability", get(api_know_ability))
        .route("/api/know/ability/merge", post(api_know_merge))
        .route("/api/know/assess", get(api_know_assess))
        .route("/api/know/assess/convert", post(api_know_convert))
        .route("/api/know/records", get(api_know_records))
        .route("/api/know/case/link", post(api_know_case_link))
        .route("/api/know/changes", get(api_know_changes))
        .route("/api/kb/plan", get(api_kb_plan))
        .route("/api/work/item/draft", post(api_item_draft))
        .route("/api/parsed", delete(api_parsed_delete))
        .route("/api/export", post(api_export))
        .route("/api/covers", post(api_covers))
        .route("/api/img", get(api_img))
        .route("/api/img/save", post(api_img_save))
        .route("/api/media", get(api_media))
        .route("/api/media/download", post(api_media_download))
        .route("/api/open", post(api_open))
        .route("/api/open-url", post(api_open_url))
        .route("/api/url-frame", get(api_url_frame))
        // HEVC 视频扩展：商店装 / 商店装不上直接装官网托管的安装包（核对 SHA-256 与微软签名）
        .route("/api/hevc", get(|| async { blocking(|| Ok(j(json!({ "supported": cfg!(windows), "version": crate::hevc::installed() })))).await }))
        .route("/api/hevc/store", post(|| async { blocking(|| crate::hevc::open_store().map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e))).await }))
        .route("/api/hevc/install", post(|State(app): State<Shared>| async move { crate::hevc::install(app.data.clone()).await.map(|_| j(json!({ "ok": true }))).map_err(|e| err(StatusCode::BAD_GATEWAY, e)) }))
        .route("/api/mcp/claude-code", post(api_mcp_claude_code))
        .route("/api/update", get(api_update_check).post(api_update_install))
        .route("/api/update/progress", get(|| async { j(crate::updater::progress()) }))
        .route("/api/update/download", post(api_update_download))
        .route("/api/update/auto", post(api_update_auto))
        // 演示模式：口令进入、切换行业、退出
        .route("/api/demo", get(|| async { j(crate::demo::status()) }))
        .route("/api/demo/open", post(api_demo_open))
        .route("/api/demo/list", get(api_demo_list))
        .route("/api/demo/switch", post(api_demo_switch))
        // 版本说明：编译时嵌入的 CHANGELOG.md，不联网、不碰库
        .route("/api/changelog", get(|| async { j(crate::updater::changelog()) }))
        .route("/api/feedback", get(api_feedback_list).post(api_feedback_submit))
        .route("/api/mcp/tools", get(|| async { j(json!({ "tools": crate::mcp::tool_list() })) }))
        .route("/api/feedback/diag", post(api_feedback_diag))
        .route("/api/share-target", get(api_share_target).post(api_share_target_set))
        .route("/api/wechat-chat/import", post(api_wechat_chat_import).layer(axum::extract::DefaultBodyLimit::max(512 * 1024 * 1024)))
        .route("/api/window", post(api_window))
        .route("/api/find", get(api_find))
        .route("/api/wechat-chat", get(api_wechat_chat_info))
        .route("/api/wechat-chat/merge", post(api_wechat_chat_merge))
        .route("/api/wechat-chat/unmerge", post(api_wechat_chat_unmerge))
        .route("/api/wechat-chat/split", post(api_wechat_chat_split))
        .route("/api/wechat-chat/name", post(api_wechat_chat_name))
        .route("/api/wechat-chat/self", post(api_wechat_chat_self))
        .route("/api/wechat-local", get(api_wechat_local_status))
        // 人工粘贴总密钥：外部取钥器取到一把，用户粘进来，验证能开库后保存（壳不取钥）
        .route("/api/wechat-local/passphrase", post(|State(app): State<Shared>, Json(body): Json<Value>| async move {
            let hex = body["hex"].as_str().unwrap_or("").to_string();
            blocking(move || {
                let dir = store::setting(&app.db(), "wechat_local_dir", "");
                let d = (!dir.is_empty()).then_some(dir.as_str());
                crate::wechat_local::set_passphrase(&app, &hex, d).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))
            }).await
        }))
        // 清除已存密钥（换账号 / 重新粘贴前）
        .route("/api/wechat-local/key-clear", post(|State(app): State<Shared>| async move {
            blocking(move || crate::wechat_local::clear_keys(&app).map(j).map_err(|e| err(StatusCode::BAD_REQUEST, e))).await
        }))
        .route("/api/wechat-local/dir", post(api_wechat_local_dir))
        .route("/api/wechat-local/chats", get(api_wechat_local_chats))
        .route("/api/wechat-local/chat", get(api_wechat_local_chat))
        .route("/api/wechat-local/fda", post(|| async { crate::wechat_local::open_fda_settings(); j(json!({ "ok": true })) }))
        .route("/api/wechat-local/today", get(api_group_today_get).post(api_group_today_run))
        .route("/api/wechat-local/members", get(api_group_members))
        .route("/api/shares", get(api_shares).post(api_shares_run))
        .route("/api/qa", get(api_qa).post(api_qa_run))
        .route("/api/wechat-local/img", get(api_wechat_local_img))
        .route("/api/wechat-local/video", get(api_wechat_local_video).post(api_wechat_local_video_open))
        .route("/api/wechat-local/voice", get(api_wechat_local_voice).post(api_wechat_local_voice_text))
        .route("/api/live/audio", get(api_live_audio))
        .route("/api/live/stop", post(|State(app): State<Shared>, Json(b): Json<Value>| async move { crate::live::pause(&app, b["id"].as_str()); j(json!({ "ok": true })) }))
        .route("/api/live/start", post(api_live_start))
        .route("/api/live/files", get(api_live_files).delete(api_live_files_delete))
        .route("/api/live/video", get(api_live_video).post(api_live_video_set))
        .route("/api/live/summary", get(api_live_summary_get).post(api_live_summary))
        .route("/api/live/list", get(api_live_list))
        .route("/api/live/share-html", post(api_live_share_html))
        .route("/api/wechat-local/import", post(api_wechat_local_import))
        .route("/api/wechat-local/sync", post(api_wechat_local_sync))
        .route("/api/extension/install", post(api_ext_install))
        .route("/api/products", get(api_products))
        .route("/api/usage", get(api_usage).post(api_usage_set));
    base.route_layer(middleware::from_fn(usage_count))
        .nest_service("/mcp", mcp)
        .layer(middleware::from_fn(cors))
        .with_state(app)
}

/// 囤囤鼠扩展的编号：① 应用装的（扩展清单写了 key，各台、Chrome / Edge 都一样）；
/// ② Chrome 应用商店版（上传包去掉了 key，商店另分配编号）。
/// 只认这些：原来认任何 chrome-extension://，别人装的扩展也能读本机数据、调 MCP
const EXT_ORIGINS: &[&str] = &["chrome-extension://abcedoocjfacongnlifpfoieediloghk", "chrome-extension://kakhjbngjpohajceaacgpgclejfphanl"];

/// 清单没写 key 时，Chrome 按「加载已解压」的文件夹路径算扩展编号：路径的 SHA-256 前 16 字节，每半字节 0–f 记成 a–p
/// （Windows 上路径按 UTF-16 算、盘符大写）。0.5.19 以前由应用装的囤囤鼠扩展是这个编号：认它，升级后扩展才拿得到 /config、
/// 知道要重新加载自己，重载后换成 key 定的固定编号。这个文件夹里只会是囤囤鼠自己的扩展
static OLD_EXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn path_ext_origin(dir: &std::path::Path) -> String {
    #[cfg(windows)]
    let bytes: Vec<u8> = {
        let mut s = dir.to_string_lossy().into_owned();
        if s.as_bytes().get(1) == Some(&b':') {
            s = s[..1].to_ascii_uppercase() + &s[1..];
        }
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    };
    #[cfg(not(windows))]
    let bytes: Vec<u8> = dir.to_string_lossy().into_owned().into_bytes();
    let h = <sha2::Sha256 as sha2::Digest>::digest(&bytes);
    let id: String = h[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect();
    format!("chrome-extension://{id}")
}

fn our_ext(origin: &str) -> bool {
    EXT_ORIGINS.contains(&origin) || OLD_EXT.get().is_some_and(|o| o == origin)
}

/// 只给囤囤鼠扩展放行跨源。控制台同源不需要；开成 `*` 等于任何网站都能读走、删库。
/// 另外两道闸（自检发现）：
/// - Host 只认本机地址：挡 DNS 重绑定（攻击者域名先解析到自己、再解析到 127.0.0.1，浏览器就把它当同源，CORS 形同虚设）
/// - 别的网站发来的请求一律拒绝：<img>、<form> 不受 CORS 管，能直接触发写操作
///   （例如 GET /config?err=<脚本> 会把内容写进控制台提示）。浏览器扩展、控制台自身、MCP 客户端与命令行不受影响
async fn cors(req: Request, next: Next) -> Response {
    let blocked = {
        let hdr = |k: &str| req.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
        let host_ok = [format!("127.0.0.1:{}", crate::PORT), format!("localhost:{}", crate::PORT)].iter().any(|h| h == hdr("host"));
        let from_ext = our_ext(hdr("origin"));
        // 别人的扩展直接拒：扩展有本机的访问权限时不受跨源限制，光不回跨源头挡不住它读
        let other_ext = ["chrome-extension://", "moz-extension://", "safari-web-extension://"].iter().any(|p| hdr("origin").starts_with(p)) && !from_ext;
        let cross = matches!(hdr("sec-fetch-site"), "cross-site" | "same-site");
        // OAuth 回调是授权页跳回来的顶层跳转，天然跨站；只放这一个 GET，且要带本机发出的 state 才认
        let oauth_cb = req.method() == Method::GET && req.uri().path() == crate::mcp_oauth::CALLBACK;
        !host_ok || other_ext || (cross && !from_ext && !oauth_cb)
    };
    if blocked {
        return StatusCode::FORBIDDEN.into_response();
    }
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .filter(|o| our_ext(o))
        .map(str::to_owned);
    let mut res = if req.method() == Method::OPTIONS {
        StatusCode::OK.into_response()
    } else {
        next.run(req).await
    };
    if let Some(o) = origin.and_then(|o| HeaderValue::from_str(&o).ok()) {
        let h = res.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type"));
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET,POST,DELETE,OPTIONS"));
    }
    res
}

#[cfg(test)]
#[test]
fn every_ui_part_is_listed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../server/ui");
    assert!(page_from_disk(dir).unwrap() == PAGE);
    assert!(page_from_disk(&format!("{dir}.html")).unwrap() == PAGE);
    assert!(page_from_disk("no-such-dir").unwrap_err().contains("parts.rs"));
    // 目录里有、清单里没写的文件不会生效
    let list = std::fs::read_to_string(format!("{dir}/parts.rs")).unwrap();
    let mut dirs = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("html" | "css" | "js")) {
                let name = p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                assert!(list.contains(&format!("\"{name}\"")), "server/ui/{name} is not in parts.rs");
            }
        }
    }
}

/// 全部脚本拼成一页，顶层名字共用一个作用域：两个文件重名，const 会让整页打不开，function 会悄悄盖掉另一个，按钮点了没反应。
/// 日期都走 core.js 的 fmtDay / fmtAt / fmtSpan / fmtAgo，写法才一致、行尾不断开；要自己拼的只有 own_dates 这几个文件
#[cfg(test)]
#[test]
fn ui_scripts_share_one_scope() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../server/ui/js");
    let own_dates = ["core.js", "shell.js", "project-setup.js", "publish.js", "me.js"];
    let mut seen = std::collections::HashMap::<String, String>::new();
    for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        let file = p.file_name().unwrap().to_string_lossy().into_owned();
        for (i, line) in std::fs::read_to_string(&p).unwrap().lines().enumerate() {
            let at = format!("{file}:{}", i + 1);
            // 只看顶格写的声明；一行声明几个的，只看第一个
            let l = line.strip_prefix("async ").unwrap_or(line);
            let rest = ["function ", "function* ", "const ", "let ", "var ", "class "].iter().find_map(|k| l.strip_prefix(*k)).unwrap_or("");
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$')).collect();
            if !name.is_empty() {
                if let Some(first) = seen.insert(name.clone(), at.clone()) {
                    panic!("`{name}` is declared in both {first} and {at}");
                }
            }
            let own = line.replace("toLocaleDateString('sv')", "");   // 'sv' 是给程序用的 2026-12-26，不显示
            assert!(own_dates.contains(&file.as_str()) || !own.contains("toLocaleDateString(") && !own.contains("toLocaleTimeString("), "{at}: use fmtDay / fmtAt / fmtSpan / fmtAgo from core.js");
        }
    }
}

/// 给人看的话里写「设置 → 组 → 项」的，设置页上要真有这一组、这一项；改过名的页面，旧名字不许再出现
#[cfg(test)]
#[test]
fn messages_point_to_real_places() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    let settings = read("server/ui/js/settings.js");
    let groups = settings.split("const SC_IN").next().unwrap();
    let rows = read("server/ui/html/pages.html") + &settings + &read("server/ui/js/account.js") + &read("server/ui/js/account-devices.js");
    let old = ["平台 → ", "数据 → ", "洞察 → ", "知识 → ", "囤囤鼠首页", "「插件」页", "「数据」页", "「平台」页", "AI 与用量", "采集与下载", "手机与设备", "推送与导出"];
    let mut todo: Vec<_> = ["server/ui/js", "server/ui/html", "server/i18n-en.js", "server/i18n-en-err.json", "src-tauri/src", "registry/platforms", "registry/recipes", "registry/catalog.json"].iter().map(|p| root.join(p)).collect();
    // 英文那一句也要点对：组名、行名的译名从界面自己的对照表里取，只认整行的名字（「模型」两个字也有译名，不算）
    let pairs = |s: &str, mid: &str, q: char| -> Vec<(String, String)> {
        s.match_indices(mid).map(|(i, _)| (s[..i].rsplit(q).next().unwrap().into(), s[i + mid.len()..].split(q).next().unwrap().into())).collect()
    };
    let en = [pairs(&read("server/i18n-en.js"), "\": \"", '"'), pairs(&read("server/ui/js/lang.js"), "\": \"", '"'), pairs(&settings, "','", '\'')].concat();
    let named = |zh: &dyn Fn(&str) -> bool| -> Vec<String> { en.iter().filter(|(a, _)| !a.is_ascii() && zh(a)).map(|(_, b)| b.clone()).collect() };
    let (mut en_groups, en_rows) = (named(&|a| groups.contains(&format!("'{a}'"))), named(&|a| [format!(">{a}<"), format!(">{a} <"), format!("'{a}'")].iter().any(|x| rows.contains(x))));
    en_groups.push("AI".into());   // 中英文同名
    let (mut bad, mut seen) = (vec![], 0);
    while let Some(p) = todo.pop() {
        if p.is_dir() {
            todo.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let file = p.to_string_lossy().replace('\\', "/");
        let text = matches!(p.extension().and_then(|x| x.to_str()), Some("js" | "html" | "json" | "rs" | "md"));
        if !text || file.contains("fixture") || file.ends_with("src/api/mod.rs") {
            continue;
        }
        for (i, line) in std::fs::read_to_string(&p).unwrap().lines().enumerate() {
            let line = line.split(" //").next().unwrap();
            if line.trim_start().starts_with("//") {
                continue;
            }
            bad.extend(old.iter().filter(|o| line.contains(*o)).map(|o| format!("{file}:{}: 旧名字 {o}", i + 1)));
            for (at, mark) in line.match_indices("设置 → ") {
                let path = line[at + mark.len()..].split(|c: char| "」”\"'`<，。；、（）()\\".contains(c)).next().unwrap();
                let (group, item) = path.split_once(" → ").map_or((path.trim(), ""), |(g, r)| (g.trim(), r.split(" → ").next().unwrap().trim()));
                // 别的软件自己的设置：系统设置、网页邮箱、GitHub、各家 AI 的 MCP 设置
                if ["系统", "网页版：", "GitHub "].iter().any(|x| line[..at].ends_with(*x)) || group.starts_with("MCP") || group.starts_with("POP3") {
                    continue;
                }
                seen += 1;
                if !groups.contains(&format!("'{group}'")) || !rows.contains(item) {
                    bad.push(format!("{file}:{}: 设置里没有 {path}", i + 1));
                }
            }
            for (at, mark) in line.match_indices("Settings → ") {
                let path = &line[at + mark.len()..];
                if ["MCP", "POP3", "Privacy & Security", "Developer settings", "Account → "].iter().any(|x| path.starts_with(x)) {
                    continue;   // 别的软件自己的设置
                }
                let item = en_groups.iter().find_map(|g| path.strip_prefix(g.as_str())?.strip_prefix(" → "));
                if !item.is_some_and(|x| en_rows.iter().any(|r| x.strip_prefix(r.as_str()).is_some_and(|y| !y.starts_with(char::is_alphanumeric)))) {
                    bad.push(format!("{file}:{}: 英文里没有这个设置 {}", i + 1, path.chars().take(40).collect::<String>()));
                }
            }
        }
    }
    assert!(seen > 20, "只找到 {seen} 处，匹配规则可能失效");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 浏览器那道闸：囤囤鼠扩展放行并回跨源头；别人的扩展、别的网站、非本机 Host 都拒；命令行（不带 Origin）照常
#[cfg(test)]
#[tokio::test]
async fn only_our_extension_gets_through() {
    use tower::ServiceExt;
    let app = Router::new().route("/x", get(|| async { "ok" })).layer(middleware::from_fn(cors));
    let send = |origin: Option<&str>, site: Option<&str>, host: &str| {
        let mut b = Request::builder().uri("/x").header("host", host.to_string());
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        if let Some(s) = site {
            b = b.header("sec-fetch-site", s);
        }
        app.clone().oneshot(b.body(axum::body::Body::empty()).unwrap())
    };
    let host = format!("127.0.0.1:{}", crate::PORT);
    let ours = EXT_ORIGINS[0];
    let r = send(Some(ours), Some("none"), &host).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), ours);
    assert_eq!(send(Some("chrome-extension://abc"), Some("none"), &host).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(send(Some("https://evil.example"), Some("cross-site"), &host).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(send(None, None, "evil.example").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(send(None, None, &host).await.unwrap().status(), StatusCode::OK);
}

/// 按路径算的编号和 Chrome 一致（本机 Chrome 里从这个文件夹加载的扩展实测就是这个编号）
#[cfg(all(test, not(windows)))]
#[test]
fn path_ext_id_matches_chrome() {
    assert_eq!(path_ext_origin(std::path::Path::new("/Users/M/CCProjects/Nuttle/extension")), "chrome-extension://hoecijcmbehgeccmcjpkofldddokdkdl");
}

/// Windows 上按路径算（UTF-16、盘符大写）也和 Chrome 一致：Windows 本机 Chrome「加载已解压」F:\CCProjects\Nuttle\extension 实测编号（读 Chrome 的 Secure Preferences 核对）
#[cfg(all(test, windows))]
#[test]
fn path_ext_id_matches_chrome_windows() {
    assert_eq!(path_ext_origin(std::path::Path::new(r"F:\CCProjects\Nuttle\extension")), "chrome-extension://mklnomklkonojjdhhlnkimilbpmaalkc");
    assert_eq!(path_ext_origin(std::path::Path::new(r"f:\CCProjects\Nuttle\extension")), "chrome-extension://mklnomklkonojjdhhlnkimilbpmaalkc", "盘符小写按大写算");
}
