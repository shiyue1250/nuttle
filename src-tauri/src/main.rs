#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `nuttle --check 卡.json [...] [--update]`：校验映射卡，不开窗口
    if args.get(1).map(String::as_str) == Some("--check") {
        std::process::exit(nuttle_lib::cli_check(&args[2..]));
    }
    // `nuttle --proxy-guard <pid> ...`：等主进程结束后兜底还原系统代理（proxy.rs），不开窗口
    if args.get(1).map(String::as_str) == Some("--proxy-guard") {
        std::process::exit(nuttle_lib::cli_proxy_guard(&args[2..]));
    }
    // `nuttle card new|lint|replay ...`：写卡与发布前检查，不开窗口
    if args.get(1).map(String::as_str) == Some("card") {
        std::process::exit(nuttle_lib::cli_card(&args[2..]));
    }
    // `NUTTLE_DIR=<目录> nuttle mcp`：不开窗口，用标准输入输出提供 MCP（Docker、只会起命令的客户端）
    if args.get(1).map(String::as_str) == Some("mcp") {
        std::process::exit(nuttle_lib::cli_mcp());
    }
    // `nuttle plugin replay <目录>`：兼容 res-downloader 插件的样本回放
    if args.get(1).map(String::as_str) == Some("plugin") {
        std::process::exit(nuttle_lib::cli_plugin(&args[2..]));
    }
    // 微信「转发到其他应用 → 囤囤鼠」：分享启动没有命令行参数，处理完就退出，不开窗口
    if args.len() == 1 {
        if let Some(code) = nuttle_lib::share_target_activation() {
            std::process::exit(code);
        }
    }
    #[cfg(feature = "gui")]
    nuttle_lib::run();
    // 不带窗口的编译（Docker）只有命令行入口
    #[cfg(not(feature = "gui"))]
    {
        eprintln!("这个版本不带窗口，用法：NUTTLE_DIR=<数据目录> nuttle mcp（另有 --check / card / plugin）");
        std::process::exit(2);
    }
}
