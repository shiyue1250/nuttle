//! 本包连哪台服务器（第 1.2 步）：
//! 海外包（Nuttle）连 nuttle.dev，国内包（囤囤鼠）连 tuntunshu.cn。只编译一次：
//! 国内包打包时在资源目录放一个 service.txt（一行 https 根地址），海外包不放，用默认值。
//! 运行时不按时区 / IP 判断，界面里也不出现「海外 / 国内」。
use std::path::Path;
use std::sync::OnceLock;

pub const OVERSEAS: &str = "https://nuttle.dev";
static BASE: OnceLock<String> = OnceLock::new();

/// 启动时读一次资源目录里的 service.txt；没有、读不出或格式不对都按海外包（格式不对记日志，不静默）
pub fn init(resource_dir: Option<&Path>) {
    let Some(f) = resource_dir.map(|d| d.join("service.txt")) else { return };
    let Ok(raw) = std::fs::read_to_string(&f) else { return };
    match parse(&raw) {
        Some(b) => { let _ = BASE.set(b); }
        None => eprintln!("service.txt 格式不对，按 {OVERSEAS}：{}", f.display()),
    }
}

fn parse(raw: &str) -> Option<String> {
    let b = raw.trim().trim_end_matches('/');
    let rest = b.strip_prefix("https://")?;
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then(|| b.to_string())
}

/// 服务根地址，如 https://nuttle.dev
pub fn base() -> &'static str { BASE.get().map(String::as_str).unwrap_or(OVERSEAS) }
/// 主机名，如 nuttle.dev
pub fn host() -> &'static str { &base()["https://".len()..] }
/// 系统里显示的名字（窗口标题 = 任务栏）：国内包「囤囤鼠」，海外包「Nuttle」；界面文字仍跟语言设置走
pub fn name() -> &'static str { if base() == OVERSEAS { "Nuttle" } else { "囤囤鼠" } }
/// 服务上的完整地址：url("/api/v1/usage")
pub fn url(path: &str) -> String { format!("{}{path}", base()) }

#[cfg(test)]
mod tests {
    #[test]
    fn parse_only_https_host() {
        assert_eq!(super::parse(" https://tuntunshu.cn/\r\n").as_deref(), Some("https://tuntunshu.cn"));
        for bad in ["http://tuntunshu.cn", "https://", "https://a.cn/x", "tuntunshu.cn", "https://a b"] { assert_eq!(super::parse(bad), None, "{bad}"); }
        assert_eq!(super::host(), "nuttle.dev");
    }
}
