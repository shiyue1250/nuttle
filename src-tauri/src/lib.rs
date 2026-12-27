//! Nuttle 桌面应用：一个进程装下采集入口 POST /ingest、MCP 出口 /mcp、控制台窗口。
//! 关掉窗口 = 服务停止。
// 不带窗口的编译（关掉 gui，Docker 里的 `nuttle mcp`）：桌面端后台任务都从窗口启动那条路走，这里调不到，不报「未使用」
#![cfg_attr(not(feature = "gui"), allow(dead_code, unused_imports))]

mod base;
mod capture;
mod organize;
mod workbench;
mod ai;
mod devices;
mod collab;
// 各分组里的模块在这里重新导出，crate::store 这类路径照旧可用
use base::*;
use capture::*;
use organize::*;
use workbench::*;
use ai::*;
use devices::*;
use collab::*;
mod api;

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(feature = "gui")]
use tauri::Manager;

pub const PORT: u16 = 8787;
pub(crate) const ADDR: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), PORT);

/// 单实例锁：锁住临时目录里的一个文件，进程退出（含被强杀）时系统自动放开。
/// 更新安装、演示进出都是「新进程先起、旧的再退」：拿不到先等最多 5 秒，旧的退了就拿得到
fn instance_lock() -> bool {
    static LOCK: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(std::env::temp_dir().join("nuttle-instance.lock")) else {
        return true; // 锁文件都开不了：不挡启动
    };
    for _ in 0..25 {
        match f.try_lock() {
            Ok(()) => {
                let _ = LOCK.set(f);
                return true;
            }
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => return true,
        }
    }
    false
}

async fn serve(app: store::Shared) {
    // 演示模式：不跑任何后台联网与读本机数据的任务，只起本机服务
    if !demo::on() {
        background(&app);
    }
    match tokio::net::TcpListener::bind(ADDR).await {
        Ok(listener) => {
            if let Err(e) = axum::serve(listener, api::router(app)).await {
                crate::elog!("[nuttle] 服务异常退出: {e}");
            }
        }
        Err(e) => crate::elog!("[nuttle] 服务未能占用端口 {PORT}: {e}"),
    }
}

fn background(app: &store::Shared) {
    store::checkpoint_loop(app.db_path.clone());
    find::keep_up(app.clone());
    let a = app.clone();
    std::thread::spawn(move || { store::late_indexes(&a); store::reparse_due(&a) });
    let team_ready=match account::initialize_team_namespace(app){Ok(())=>true,Err(error)=>{crate::elog!("[nuttle] 团队身份初始化失败：{error}");false}};
    // Bot 调度：上次退出时在排 / 在跑的任务记成没跑完，清掉过期的任务行
    let (bot_cut, tasks_cut) = tasks::recover(&app.db());
    if bot_cut || !tasks_cut.is_empty() {
        let a = app.clone();
        tokio::spawn(async move {
            // 等界面与本机服务起来再接着做
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            for id in tasks_cut { tasks::spawn_custom(&a, id); }
            if bot_cut {
                let en = store::setting(&a.db(), "ui_lang", "zh") == "en";
                if let Err(e) = bot_chat::send(&a, if en { "Continue (Nuttle restarted and the last turn was cut off)" } else { "继续（囤囤鼠重启了，上一轮被打断）" }, &[], en).await { crate::elog!("[nuttle] Bot 重启后自动接续没发出去：{e}"); }
            }
        });
    }
    bot_chat::pi::model::init(&app);
    // 对话模型只有 Pi 一份：旧配置搬进 Pi（只一次），再读一遍 Pi 已接好的模型给各处选模型用（Pi 还没装、也没有要搬的就不动）
    { let a = app.clone(); tokio::spawn(async move {
        llm::migrate_to_pi(&a).await;
        if bot_chat::pi::runtime::installed_at(&a.data) { let _ = bot_chat::pi::model::call(&a, "catalog", serde_json::json!({}), serde_json::json!({})).await; }
    }); }
    tokio::spawn(subs::run(app.clone()));
    tokio::spawn(agent::live_cleanup(app.clone()));
    { let a = app.clone(); std::thread::spawn(move || agent::relink_old(&a)); }
    // 上次没发出去的反馈，启动时补发；再取回已发反馈的处理状态与回复（只此一次，不轮询）
    let fa = app.clone();
    tokio::spawn(async move {
        feedback::flush(fa.clone()).await;
        feedback::sync_status(fa).await;
    });
    // Webhook 推送：没有推送地址时每轮只做一次轻查询
    tokio::spawn(push::run(app.clone()));
    // 账号：启动时验本机授权，之后每天换一张
    tokio::spawn(account::run(app.clone()));
    // 简报：每分钟看一次到点没有；到点先更新知识再出简报
    tokio::spawn(digest::run(app.clone()));
    tokio::spawn(work::schedule(app.clone()));
    tokio::spawn(bot_memory::run_maintenance(app.clone()));
    tokio::spawn(bot_memory::run_rule_review(app.clone()));
    tokio::spawn(agent::run_deps(app.clone()));
    bot_chat::pi::runtime::prewarm(&app);
    // 平台需求信号：用户同意后每天最多一次
    tokio::spawn(signal::run(app.clone()));
    // 飞书群聊：开着且选了群，每 10 分钟同步
    tokio::spawn(feishu::run(app.clone()));
    // 微信看门狗：开着微信本机数据时盯库文件变化，一来消息就主动刷新（事件驱动，非轮询）
    tokio::spawn(wx_watch::run(app.clone()));
    // 视频号短视频：微信下发的原生播放开关改回网页，代理才采得到
    { let a = app.clone(); tokio::task::spawn_blocking(move || wx_finder::check(&a)); }
    tokio::spawn(wecom_live::run(app.clone()));
    // 邮箱：配了账号的邮箱平台每 10 分钟增量同步
    tokio::spawn(mail::run(app.clone()));
    // 主库备份：开着且选了位置，每周一次
    tokio::spawn(backup::schedule(app.clone()));
    // 本机文件夹：开着且选了文件夹，每 10 分钟扫一次
    tokio::spawn(files::run(app.clone()));
    // 邮箱 Bot：开着邮箱时每天到点出一份邮件简报
    tokio::spawn(mailbot::run(app.clone()));
    // 云端 AI 的本地数据中继：开着才连
    tokio::spawn(relay::run(app.clone()));
    // 保持唤醒：按上次的设置接上
    devlink::awake_sync(&app.db());
    // 多设备同步：开着才同步
    tokio::spawn(sync::run(app.clone()));
    tokio::spawn(connector::run(app.clone()));
    tokio::spawn(review::run(app.clone()));
    // 关注：有关注且开着本机数据时，每 30 分钟刷新微信会话的未读与摘要
    tokio::spawn(follows::run(app.clone()));
    tokio::spawn(wx_collect::run(app.clone()));
    // 本机转写模型：以前下好、没核对过 SHA-256 的补核一次，不对的删掉重下
    tokio::spawn(asr_local::verify_old(app.data.clone()));
    // 设置跟着人走：登录了且开着（或账号在别的电脑开了）才同步，每 5 分钟一轮
    tokio::spawn(carry::run(app.clone()));
    // 多端同步的推送通道：配对时官网推消息过来，不等 30 分钟一次的同步
    tokio::spawn(carry::live(app.clone()));
    // 团队：登录了才跑；在团队里每 10 分钟一轮、有推送立刻一轮，不在团队里每 30 分钟看一次邀请
    if team_ready {
        tokio::spawn(team::run(app.clone()));
        tokio::spawn(team_sources::run(app.clone()));
        tokio::spawn(enterprise::lifecycle::run(app.clone()));
        tokio::spawn(enterprise::hosted_ai::run(app.clone()));
        tokio::spawn(enterprise::sso::run(app.clone()));
    }
    // 自动囤：外部服务选定的只读工具按间隔调用，结果进原始记录
    tokio::spawn(mcp_client::run_collect(app.clone()));
    // 一起用：分享出去的对象随内容更新
    tokio::spawn(share_links::run_refresh(app.clone()));
    // 手机对话：生成了配对链接就取手机的消息（推送通道叫醒时马上取）
    // 网页版手机已撤掉：以前配过的作废官网链接、清本机记录（phone.rs）
    tokio::spawn(phone::cleanup(app.clone()));
    // 项目会话：回收空闲的 Claude Code / Codex 进程
    agent::recall(&app.db());
    tokio::spawn(agent::run(app.clone()));
    tokio::spawn(phone_todo::run(app.clone()));
    // 拆镜头队列：上次在拆的回到排队；之前拆过的视频补进底稿表
    let qa = app.clone();
    tokio::task::spawn_blocking(move || {
        let db = qa.db();
        let _ = shotq::reset(&db);
        parts::base_backfill(&db, &qa.data.join("shots"));
    });
    // 事物被谁提到：升级后第一次要翻整库，等界面起来后在后台先跟上，打开「事物」就不用等
    let oa = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        let r = tokio::task::spawn_blocking(move || objects::ensure(&oa)).await;
        if let Ok(Err(e)) = r { crate::elog!("[nuttle] 对象关联没跟上：{e}"); }
    });
    // 使用统计：按天汇总各功能用了几次，每天最多发一次
    tokio::spawn(usage::run(app.clone()));
    // 微信收藏：开关开着就在启动时读一次；没密钥、没装微信只记日志
    let wa = app.clone();
    tokio::task::spawn_blocking(move || {
        wechat_local::load_account(&wa.db());   // 取到钥匙的那个微信账号（同一台电脑登过几个账号时读它）
        if wechat_local::fav_on(&wa.db()) {
            if let Err(e) = wechat_local::sync_saved(&wa) {
                crate::elog!("[nuttle] 启动时读取微信收藏失败: {e}");
            }
        }
    });
}

/// 端口通了才开窗口，否则窗口停在一张连接被拒的错误页上。
/// 已经有一个实例在跑（比如 Python 版）就直接复用它，不抢端口。
fn wait_ready() -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&ADDR, Duration::from_millis(200)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 数据目录：环境变量 NUTTLE_DIR 优先；开发期用仓库里的 data/（和 smoke.py 共用一份库）；
/// 打包后放安装目录下的 data\（见下）；老用户沿用用户数据目录（Win: %APPDATA%\dev.nuttle.desktop）
#[cfg(feature = "gui")]
fn data_dir(app: &tauri::App) -> tauri::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("NUTTLE_DIR") {
        Ok(PathBuf::from(dir))
    } else if cfg!(debug_assertions) {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap_or(Path::new(".")).join("data"))
    } else {
        // 数据（库、下载、导出）跟随安装目录：<安装目录>\data。卸载与更新都不删这个子目录（NSIS 只删自己的文件，RMDir 不带 /r）。
        // 已经在 AppData 里有库的老用户继续用 AppData，不悄悄搬（库和下载可能很大）；装在不可写的位置（Program Files）也退回 AppData
        let appdata = app.path().app_data_dir()?;
        // macOS：exe 在 Nuttle.app/Contents/MacOS 里，替换 / 更新 .app 会连 data 一起删掉，只用 Application Support
        if cfg!(target_os = "macos") {
            adopt_legacy_dir(&appdata);
            return Ok(appdata);
        }
        // 安装目录下已经有库：一直用它。以前首次启动时旧目录搬不动（旧版还开着 / 被占用）就选了 data\，
        // 下次搬成功、AppData 非空，又切回 AppData，data\ 里攒的数据被悄悄丢在一边
        if let Some(d) = std::env::current_exe()?.parent().map(|p| p.join("data")).filter(|d| d.join(store::DB_FILE).exists()) {
            return Ok(d);
        }
        adopt_legacy_dir(&appdata);
        let used = std::fs::read_dir(&appdata).map(|mut d| d.next().is_some()).unwrap_or(false);
        let beside = std::env::current_exe()?.parent().map(|p| p.join("data"));
        Ok(match beside {
            Some(d) if !used && writable(&d) => d,
            _ => appdata,
        })
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(".write-test");
    let ok = std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, b"").is_ok();
    std::fs::remove_file(&probe).ok();
    ok
}

/// 历届发布版的数据目录，新到旧：io.databridge.desktop（2026-09～10）、io.localdata.desktop（更早）。
/// 新目录还不存在就把最新一代整个搬过来，老用户升级后看到的还是自己那份库。搬不动（占用 / 权限）不阻断启动，按空库起。
fn adopt_legacy_dir(new: &Path) {
    if new.exists() {
        return;
    }
    let Some(parent) = new.parent() else {
        return;
    };
    let Some(old) = ["io.databridge.desktop", "io.localdata.desktop"].iter().map(|n| parent.join(n)).find(|p| p.is_dir()) else {
        return;
    };
    if let Err(e) = std::fs::rename(&old, new) {
        crate::elog!("[nuttle] 旧数据目录 {} 迁移失败，按新库启动: {e}", old.display());
    }
}

/// `nuttle card new|lint|replay ...`：写卡与发布前检查（规则见 registry/SPEC.md）。退出码 0 / 1 / 2
pub fn cli_card(args: &[String]) -> i32 {
    attach_console();
    const USAGE: &str = "用法:\n  nuttle card new <目录> <包id> <域名> [显示名]   生成社区平台包骨架\n  \
nuttle card lint <包目录>                          发布前静态检查\n  \
nuttle card replay <包目录|卡.json>... [--update]  用样本回放每张卡（等同 --check）";
    let pos: Vec<&String> = args.iter().skip(1).filter(|a| !a.starts_with("--")).collect();
    match args.first().map(String::as_str) {
        Some("new") if pos.len() >= 3 => {
            let dir = std::path::Path::new(pos[0]);
            match registry::scaffold_pack(dir, pos[1], pos[2], pos.get(3).map(|s| s.as_str()).unwrap_or("")) {
                Ok(files) => {
                    println!("已生成 {}：{}", dir.display(), files.join("、"));
                    println!("下一步：浏览目标网站，用 Agent 的 add_mapping / export_mapping 产出卡，放进 mappings/，再跑 nuttle card lint {}", dir.display());
                    0
                }
                Err(e) => {
                    println!("FAIL  {e}");
                    1
                }
            }
        }
        Some("lint") if pos.len() == 1 => {
            let (errs, warns) = registry::lint_pack(std::path::Path::new(pos[0]));
            for w in &warns {
                println!("WARN  {w}");
            }
            for e in &errs {
                println!("FAIL  {e}");
            }
            if errs.is_empty() {
                println!("OK  {} 可以发布（{} 条提示）", pos[0], warns.len());
                0
            } else {
                println!("{} 个错误，修好后再发布", errs.len());
                1
            }
        }
        Some("replay") if !pos.is_empty() => {
            let mut files: Vec<String> = vec![];
            for p in &pos {
                files.extend(registry::card_files(std::path::Path::new(p.as_str())).iter().map(|f| f.to_string_lossy().to_string()));
            }
            if files.is_empty() {
                println!("FAIL  没有找到映射卡（目录下的 mappings/*.json）");
                return 1;
            }
            if args.iter().any(|a| a == "--update") {
                files.push("--update".into());
            }
            cli_check(&files)
        }
        _ => {
            crate::elog!("{USAGE}");
            2
        }
    }
}

/// release 版是 GUI 子系统，没有控制台；挂到父进程的控制台上输出才看得见
fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: 只传常量参数的 Win32 调用，失败（没有父控制台）时返回 0，无副作用
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// `nuttle --check 卡.json [...] [--update]`：用运行时同一份提取引擎跑映射卡的样本。
/// registry 仓库的 CI 和本机安装前都调它。退出码 0 = 全部通过。
/// `nuttle plugin replay <插件目录>`：用插件自带的 fixtures 回放（兼容 res-downloader 插件），全部通过退出码 0
/// `nuttle mcp`：按 NUTTLE_DIR 开（没有就新建）本地库，用标准输入输出提供 MCP，工具与桌面端 /mcp 同一套。
/// 只开库：不起本机服务、不开代理、不采集、不读微信。必须显式给 NUTTLE_DIR，免得和开着的桌面端抢同一个库
pub fn cli_mcp() -> i32 {
    let Some(dir) = std::env::var_os("NUTTLE_DIR") else {
        crate::elog!("用法: NUTTLE_DIR=<数据目录> nuttle mcp");
        return 2;
    };
    let data = PathBuf::from(dir);
    // 标准输出只留给协议：之后的日志（slog! 等 println!）改写到标准错误
    #[cfg(unix)]
    let out = {
        use std::os::fd::FromRawFd;
        // SAFETY: dup 出一个新的描述符交给 File 独占；dup2 只把 1 号改指向标准错误
        unsafe {
            let fd = libc::dup(1);
            if fd < 0 || libc::dup2(2, 1) < 0 {
                crate::elog!("[nuttle] 重定向标准输出失败");
                return 1;
            }
            tokio::fs::File::from_std(std::fs::File::from_raw_fd(fd))
        }
    };
    // ponytail: Windows 没挪日志，调到会 println! 的工具时会混进协议；要在 Windows 用再换 SetStdHandle
    #[cfg(not(unix))]
    let out = tokio::io::stdout();
    logfile::init(&data);
    keyscope::install(&data);
    let state = match store::open(data) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            crate::elog!("[nuttle] 打开数据目录失败：{e}");
            return 1;
        }
    };
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            crate::elog!("[nuttle] {e}");
            return 1;
        }
    };
    rt.block_on(async move {
        use rmcp::ServiceExt;
        let svc = match mcp::McpServer::new(state).serve((tokio::io::stdin(), out)).await {
            Ok(s) => s,
            Err(e) => {
                crate::elog!("[nuttle] MCP 启动失败：{e}");
                return 1;
            }
        };
        match svc.waiting().await {
            Ok(_) => 0,
            Err(e) => {
                crate::elog!("[nuttle] MCP 中止：{e}");
                1
            }
        }
    })
}

pub fn cli_plugin(args: &[String]) -> i32 {
    let (Some("replay"), Some(dir)) = (args.first().map(String::as_str), args.get(1)) else {
        crate::elog!("用法: nuttle plugin replay <插件目录>");
        return 2;
    };
    match plugins::replay_dir(Path::new(dir)) {
        Ok(list) => {
            let bad = list.iter().filter(|(_, r)| r.is_err()).count();
            for (name, r) in &list {
                match r {
                    Ok(()) => println!("OK    {name}"),
                    Err(e) => println!("FAIL  {name}  {e}"),
                }
            }
            println!("{} 个样本，{} 个失败", list.len(), bad);
            i32::from(bad > 0)
        }
        Err(e) => {
            crate::elog!("{e}");
            2
        }
    }
}

/// `nuttle --proxy-guard ...`：系统代理兜底还原（见 proxy.rs），不开窗口
/// 被 Windows 以分享方式启动（微信转发到囤囤鼠）时处理完返回退出码；普通启动返回 None
pub fn share_target_activation() -> Option<i32> {
    #[cfg(windows)]
    return share_target::handle();
    #[cfg(not(windows))]
    None
}

pub fn cli_proxy_guard(args: &[String]) -> i32 {
    proxy::cli_proxy_guard(args)
}

pub fn cli_check(args: &[String]) -> i32 {
    attach_console();
    let update = args.iter().any(|a| a == "--update");
    let cards: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if cards.is_empty() {
        crate::elog!("用法: nuttle --check <映射卡.json>... [--update]");
        return 2;
    }
    let mut failed = 0;
    for card in cards {
        match registry::check(card, update) {
            Ok(report) => println!("{report}"),
            Err(e) => {
                failed += 1;
                println!("FAIL  {e}");
            }
        }
    }
    if failed > 0 {
        1
    } else {
        0
    }
}

/// 托盘「退出」：还原系统代理、直接结束进程，不等 WebView 的收尾。
/// 自检：走正常销毁偶发卡在销毁窗口之后、Exit 之前——进程不退、代理不还原，再打开又因「已有实例」直接退出
#[cfg(feature = "gui")]
pub(crate) fn quit_app(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<store::Shared>() {
        proxy::restore_if_ours(&state.db());
        // 直接 exit 走不到 RunEvent::Exit：项目会话起的 Claude Code / Codex 在这里关掉，不然留成孤儿进程
        agent::shutdown(&state);
    }
    bot_chat::pi::kill_warm();
    demo::cleanup_on_quit();
    std::process::exit(0);
}

#[cfg(feature = "gui")]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // macOS：底层 HTTP 库（hyper-util）读系统代理时只读地址、不读例外列表，采集开着时连本机的请求
    // （用户自己跑的模型 / 转写服务）也会绕进采集代理（Mac 实测转写拿到 502）。它认 NO_PROXY，启动时把本机地址写进去。
    // Windows 读注册表的例外列表（开采集时已加 127.0.0.1 / localhost），不设，免得盖掉用户自己的例外
    #[cfg(target_os = "macos")]
    if std::env::var_os("NO_PROXY").is_none() && std::env::var_os("no_proxy").is_none() {
        std::env::set_var("NO_PROXY", "localhost,127.0.0.1,::1");
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            // 演示模式进出是重启：新进程先等旧进程放开端口
            demo::wait_parent();
            // 已有一个囤囤鼠在跑：直接退出。否则第二个实例会先把第一个实例的系统代理还原（关掉），
            // 再把系统代理指向那个端口，关掉第二个窗口时又还原一次，第一个实例的采集就悄悄停了。
            // 以前只看 8787 连不连得上：快速双击两次，两个进程都在服务起来之前过了检查；别的程序占着 8787 又会被当成自己。
            // 改用文件锁；连得上 8787 只用来把已有的窗口叫到前台
            if !instance_lock() {
                if let Ok(mut s) = TcpStream::connect_timeout(&ADDR, Duration::from_millis(300)) {
                // 退出前让它把窗口叫到前台：以前双击图标毫无反应，像是坏了
                use std::io::{Read, Write};
                let body = r#"{"show":true}"#;
                let req = format!("POST /api/window HTTP/1.1\r\nHost: {ADDR}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                if s.write_all(req.as_bytes()).is_ok() {
                    let _ = s.read(&mut [0u8; 64]);
                }
                }
                crate::elog!("[nuttle] 已有实例在运行，已把它叫到前台，本次启动退出");
                std::process::exit(0);
            }
            // 本包连哪台服务器（国内包资源目录里有 service.txt）：要在一切联网模块之前
            service::init(app.path().resource_dir().ok().as_deref());
            updater::init(app.handle().clone());
            win::init(app.handle().clone());
            #[cfg(windows)]
            win::register_toast_id(&app.config().identifier, service::name());
            // 演示模式换成 <数据目录>/demo/run；正常启动顺带清掉上次演示的残留
            let data = demo::data_dir(data_dir(app)?)?;
            // 正式版报错写进 <数据目录>/logs/，开发版终端里照样看得到
            logfile::init(&data);
            logfile::write(&format!("[nuttle] 启动 {} {}/{}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
            // 设了 NUTTLE_DIR 的实例凭据按数据目录隔开，不碰用户真实实例的登录与密钥（必须在任何读写凭据之前）
            keyscope::install(&data);
            #[cfg(target_os = "macos")]
            raise_nofile();
            #[cfg(all(debug_assertions, target_os = "macos"))]
            dev_secrets::install(&data);
            // 测试包（本机打包时带 NUTTLE_FILE_SECRETS=1）同开发版：密钥存文件、不走钥匙串——没有团队 ID 的签名每重打一次，
            // 钥匙串里每把密钥都要再输一次密码。正式版打包不带，照旧钥匙串
            #[cfg(all(not(debug_assertions), target_os = "macos"))]
            if option_env!("NUTTLE_FILE_SECRETS").is_some() {
                crate::slog!("[nuttle] 测试包：密钥存数据目录 .dev-secrets，不走钥匙串");
                dev_secrets::install(&data);
            } else {
                // 以前跑过测试包的机器：先把文件里的密钥搬进钥匙串（只搬一次）
                dev_secrets::import_to_keychain(&data);
                keycache::install();
            }
            let state = Arc::new(store::open(data.clone()).or_else(|e| if backup::rescue(&data, &*e) { store::open(data.clone()) } else { Err(e) })?);
            crate::slog!("[nuttle] db={}", state.db_path.display());
            // 钥匙串要弹授权框就弹在这时（还没起服务、没人拿着库锁），之后都读缓存
            #[cfg(all(not(debug_assertions), target_os = "macos"))]
            keycache::prefetch(&state.db);
            if let Some(p) = demo::current() {
                let n = demo::seed(&state.db(), &state.data.join("shots"), p)?;
                crate::slog!("[nuttle] 演示模式：{}，示例内容 {n} 条", p["name"].as_str().unwrap_or(""));
            }
            // 上次异常退出没还原系统代理：先还原，再按用户操作重新开
            proxy::restore_if_ours(&state.db());
            plugins::reload(&state.db(), &state.data);
            if let Err(e) = plugins::retire_replaced(&state.db(), &state.data) {
                crate::elog!("[nuttle] 收尾被取代的旧插件失败：{e}");
            }
            let added = platforms::complete_bundled(&state);
            if !added.is_empty() {
                crate::slog!("[nuttle] 已连接的平台补装 / 更新了内置插件：{}", added.join("、"));
            }
            // 随应用带的 Bot 技能（写文章手册）：没装就装，应用里换了新版就跟着换（本机改过的不动）
            bot_skills::seed(&state);
            // 之前导入的微信聊天记录按新规则重算一次（之后不再触发）
            wechat_chat::migrate(&state);
            // 上次没跑完的下载标成中断
            if let Err(e) = downloads::recover(&state.db()) {
                crate::elog!("[nuttle] 下载任务恢复失败：{e}");
            }
            // 演示模式不开代理、不碰系统代理
            if !demo::on() {
                tauri::async_runtime::spawn(proxy::serve(state.clone()));
                // 网络兜底：代理坏了先还原系统代理，不让用户断网
                netguard::spawn(state.clone());
            }
            // 系统代理的自动接上统一在 proxy::serve 里按 proxy_system_want 判断（端口起来、证书在、没暂停才接）
            app.manage(state.clone());
            // 自动下载更新：要用到上一行放进去的状态（设置、数据目录）
            if !demo::on() {
                updater::spawn_auto();
            }
            let state_db = state.clone();
            tauri::async_runtime::spawn(serve(state));
            if !wait_ready() {
                return Err(format!("服务启动失败：端口 {PORT} 可能被其他程序占用").into());
            }
            let url = format!("http://{ADDR}/").parse().expect("url");
            let mut win = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::External(url));
            // WebView2 默认要用户先点过页面才让出声：进演示就自动讲解、打开应用的启动过场都没有声音。
            // 设了 additional_browser_args 会盖掉 wry 自带的参数，所以带上它们
            // 测试钩子：NUTTLE_WEBVIEW_ARGS 追加 WebView2 启动参数（如 --remote-debugging-port=9340），用来自动化验证真实窗口。
            // Tauri 自带参数会盖掉 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS，所以要走这里
            if let Some(a) = win::webview_args() {
                win = win.additional_browser_args(&a);
            }
            // 拖拽交给页面：Tauri 默认接管拖放（只为收文件拖入事件），Windows 上 WebView2 的 HTML 拖拽因此全失效——
            // 看板卡片拖不动、会话里拖图片进不来。这里没用 Tauri 的拖放事件
            let win = win.disable_drag_drop_handler();
            // 主窗口永远停在控制台：页面里没拦住的外链（成品正文里的普通 <a href>）会把整个窗口跳走，且没有返回的地方
            // （2026-12-12 成品里点 Canva 链接，整个应用变成 Canva）。别的地址一律交给系统浏览器，主窗口不动；
            // 只拦顶层导航，页面里 iframe 的导航不经过这里（成品阅读区的网页预览靠它）
            let win = win.on_navigation(|u| {
                let local = matches!(u.scheme(), "http" | "https") && matches!(u.host_str(), Some("127.0.0.1" | "localhost"));
                if local || !matches!(u.scheme(), "http" | "https") {
                    return true;
                }
                if crate::api::safe_url(u.as_str()) {
                    let _ = crate::api::open_url(u.as_str());
                }
                false
            });
            let win = win.title(service::name()).inner_size(1240.0, 880.0).min_inner_size(940.0, 620.0);
            // 不要系统标题栏：控制台侧栏已有标志和名称，重复且突兀。拖动区与三个窗口按钮由控制台自己画
            #[cfg(not(target_os = "macos"))]
            let win = win.decorations(false);
            // macOS：保留系统红黄绿按钮（标题栏叠在内容上、不显示标题），侧栏透出系统毛玻璃；页面透明底，内容区自己铺底色（server/ui 的 .mac）
            #[cfg(target_os = "macos")]
            let win = win
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true)
                // 红黄绿在 44px 标题栏里上下居中（server/ui 的 .tauri.mac .winbar）
                .traffic_light_position(tauri::LogicalPosition::new(14.0, 24.0))
                .transparent(true)
                .effects(tauri::window::EffectsBuilder::new().effect(tauri::window::Effect::Sidebar).state(tauri::window::EffectState::FollowsWindowActiveState).build())
                // 不登记下载处理，页面里的「下载」「导出」会被系统直接取消。存进「下载」文件夹（重名自动加序号），存好说一声；页面自己的提示带着按钮时不盖它
                .on_download(|w, e| {
                    if let tauri::webview::DownloadEvent::Finished { success, .. } = e {
                        let _ = w.eval(if success { "document.querySelector('#toast.show .toast-act') || toast(L(['已存到「下载」文件夹', 'Saved to Downloads']))" } else { "toast(L(['文件没存成', 'Couldn’t save the file']))" });
                    }
                    true
                });
            // Windows 11：侧栏透出系统 Mica（与 macOS 毛玻璃对应）；Windows 10 没有 Mica，透明了背后什么都没有，保持实底
            #[cfg(windows)]
            let win = if win::vibrant() {
                win.transparent(true).effects(tauri::window::EffectsBuilder::new().effect(tauri::window::Effect::Mica).build())
            } else {
                win
            };
            // 窗口真有系统材质时才让页面透明（html.vibrant，见 server/ui「窗口外框」）
            let win = if win::vibrant() {
                win.initialization_script("(()=>{const f=()=>document.documentElement.classList.add('vibrant');document.documentElement?f():addEventListener('DOMContentLoaded',f)})()")
            } else {
                win
            };
            win.build()?;
            // 托盘：关窗口只是藏起来，采集照常；退出走托盘菜单
            let db = state_db.db();
            // 没设过界面语言（新装）：跟系统，中文系统用中文、其他一律英文。页面同一规则（server/ui/js/lang.js 的 LANG），
            // 这里先存下来，托盘、菜单栏、简报、MCP 从第一次启动起就和页面一致；之后用户在设置里改的为准
            if store::setting(&db, "ui_lang", "").is_empty() {
                let zh = sys_locale::get_locale().is_some_and(|l| l.to_lowercase().starts_with("zh"));
                if let Err(e) = store::set_setting(&db, "ui_lang", if zh { "zh" } else { "en" }) {
                    crate::elog!("[nuttle] 界面语言没存上，照旧按中文：{e}");
                }
            }
            let en = store::setting(&db, "ui_lang", "zh") == "en";
            let show = tauri::menu::MenuItem::with_id(app, "show", if en { "Open Nuttle" } else { "打开囤囤鼠" }, true, None::<&str>)?;
            let quit = tauri::menu::MenuItem::with_id(app, "quit", if en { "Quit" } else { "退出" }, true, None::<&str>)?;
            // Mac 菜单栏用橡果模板图，按 AI 会话状态换（tray.rs）；Windows 仍用应用图标
            #[cfg(target_os = "macos")]
            let tray_icon = tray::idle_icon().ok_or("缺菜单栏图标")?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().cloned().ok_or("缺应用图标")?;
            tauri::tray::TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip(if en { "Nuttle · recording in the background" } else { "囤囤鼠 · 后台记录中" })
                .menu(&tauri::menu::Menu::with_items(app, &[&show, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "show" => win::show_main(),
                    "quit" => quit_app(app),
                    _ => {}
                })
                .on_tray_icon_event(|_, e| {
                    if let tauri::tray::TrayIconEvent::Click { button: tauri::tray::MouseButton::Left, button_state: tauri::tray::MouseButtonState::Up, .. } = e {
                        win::show_main();
                    }
                })
                .build(app)?;
            // macOS 菜单栏：默认菜单是英文、没有「设置」。按界面语言建一份：⌘, 打开设置，⌘Q 与托盘「退出」同一条路（还原系统代理）
            #[cfg(target_os = "macos")]
            {
                use tauri::menu::{Menu, MenuItem, PredefinedMenuItem as P, Submenu};
                let t = |zh: &'static str, e: &'static str| if en { e } else { zh };
                let settings = MenuItem::with_id(app, "m_settings", t("设置…", "Settings…"), true, Some("CmdOrCtrl+,"))?;
                let quit_m = MenuItem::with_id(app, "m_quit", t("退出囤囤鼠", "Quit Nuttle"), true, Some("CmdOrCtrl+Q"))?;
                let app_menu = Submenu::with_items(
                    app,
                    "Nuttle",
                    true,
                    &[
                        &P::about(app, Some(t("关于囤囤鼠", "About Nuttle")), None)?,
                        &P::separator(app)?,
                        &settings,
                        &P::separator(app)?,
                        &P::hide(app, Some(t("隐藏囤囤鼠", "Hide Nuttle")))?,
                        &P::hide_others(app, Some(t("隐藏其他", "Hide Others")))?,
                        &P::show_all(app, Some(t("全部显示", "Show All")))?,
                        &P::separator(app)?,
                        &quit_m,
                    ],
                )?;
                let edit = Submenu::with_items(
                    app,
                    t("编辑", "Edit"),
                    true,
                    &[
                        &P::undo(app, Some(t("撤销", "Undo")))?,
                        &P::redo(app, Some(t("重做", "Redo")))?,
                        &P::separator(app)?,
                        &P::cut(app, Some(t("剪切", "Cut")))?,
                        &P::copy(app, Some(t("拷贝", "Copy")))?,
                        &P::paste(app, Some(t("粘贴", "Paste")))?,
                        &P::select_all(app, Some(t("全选", "Select All")))?,
                    ],
                )?;
                let window = Submenu::with_items(
                    app,
                    t("窗口", "Window"),
                    true,
                    &[
                        &P::minimize(app, Some(t("最小化", "Minimize")))?,
                        &P::maximize(app, Some(t("缩放", "Zoom")))?,
                        &P::separator(app)?,
                        &P::close_window(app, Some(t("关闭窗口", "Close Window")))?,
                    ],
                )?;
                app.set_menu(Menu::with_items(app, &[&app_menu, &edit, &window])?)?;
                app.on_menu_event(|app, e| match e.id.as_ref() {
                    "m_settings" => {
                        win::show_main();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.eval("tab('sc')");
                        }
                    }
                    "m_quit" => quit_app(app),
                    _ => {}
                });
            }
            // 上次是在聚焦模式里关的：照原样回到聚焦模式
            if store::setting(&db, "win_focus", "0") == "1" {
                if let Err(e) = win::focus_mode(true, store::setting(&db, "win_top", "0") == "1", false) {
                    crate::elog!("[nuttle] 恢复聚焦模式失败：{e}");
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|handle, event| {
            // 关主窗口 = 藏到托盘（采集、系统代理照常）；真正退出走托盘菜单的 quit_app
            if let tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { api, .. }, .. } = &event {
                if label == "main" {
                    api.prevent_close();
                    if let Some(w) = handle.get_webview_window("main") {
                        let _ = w.hide();
                    }
                }
            }
            // macOS：窗口藏起来后点 Dock 图标，把它叫回来
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &event {
                win::show_main();
            }
            // 别的退出路径（系统注销等）照旧在这里还原，免得应用关了浏览器还指着一个已经不在的代理
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = handle.try_state::<store::Shared>() {
                    proxy::restore_if_ours(&state.db());
                    // 项目会话起的 Claude Code / Codex 子进程一并关掉
                    agent::shutdown(&state);
                }
                demo::cleanup_on_quit();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopts_legacy_data_dir() {
        let base = std::env::temp_dir().join(format!("dbdir_{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let (old, new) = (base.join("io.localdata.desktop"), base.join("dev.nuttle.desktop"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("databridge.db"), "real").unwrap();
        adopt_legacy_dir(&new);
        assert_eq!(std::fs::read_to_string(new.join("databridge.db")).unwrap(), "real");
        assert!(!old.exists());
        // 新目录已经在了就不动旧目录
        std::fs::create_dir_all(&old).unwrap();
        adopt_legacy_dir(&new);
        assert!(old.is_dir());
        std::fs::remove_dir_all(&base).ok();
    }
}

/// macOS 图形应用默认同时只能开 256 个文件 / 连接（launchd 软上限，Windows 没有这么低的限制）。囤囤鼠是系统代理，
/// 每条浏览器连接占两个（进 + 出），开着 Chrome 就常驻一两百个；再来一批封面预取就用光——代理连不上外网（浏览器 502）、
/// 库打不开、日志时间变 UTC（实测）。启动时把软上限提到 10240（macOS 单进程上限 OPEN_MAX），不超过硬上限
#[cfg(target_os = "macos")]
fn raise_nofile() {
    let mut r = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY：只读写本地结构体
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) } != 0 {
        return;
    }
    let want = r.rlim_max.min(10240);
    if r.rlim_cur >= want {
        return;
    }
    let old = r.rlim_cur;
    r.rlim_cur = want;
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &r) } == 0 {
        crate::slog!("[nuttle] 文件句柄上限 {old} → {want}");
    } else {
        crate::elog!("[nuttle] 提高文件句柄上限失败：{}", std::io::Error::last_os_error());
    }
}
