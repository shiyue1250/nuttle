//! HEVC 视频扩展：微信视频约八成是 H.265，WebView2 没装微软的 HEVC 扩展只有声音没画面。
//! 两条路：① 商店装免费的「设备制造商」版；② 商店装不上（本机实测显示「无法工作」）就装官网托管的同一个安装包——
//! 下载后核对写死的 SHA-256 与微软签名，都对才 Add-AppxPackage，不对就删掉。不给付费版。只做 Windows。

pub const STORE_URL: &str = "ms-windows-store://pdp/?ProductId=9N4WGH0Z6VHQ";
/// R2 models/hevc/…（官网 /models 路由原样发），从 store.rg-adguard.net 按 ProductId / Retail 下的 2.5.48.0
#[cfg(windows)]
/// 本包的服务器下发（国内包 tuntunshu.cn、海外包 nuttle.dev）
const BUNDLE_PATH: &str = "/models/hevc/HEVCVideoExtension-2.5.48.0.AppxBundle";
#[cfg(windows)]
const BUNDLE_SHA256: &str = "275fb4c0ae406d51892e87281eff0bb3b9456d9a9493813cc059eeb8a83d39ba";
#[cfg(windows)]
const STORE_PKG: &str = "Microsoft.WindowsStore_8wekyb3d8bbwe";

#[cfg(windows)]
fn run(cmd: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    // 去掉 PSModulePath：从 PowerShell 7 里启动的囤囤鼠会把 7 的模块路径传给 5.1，Get-AuthenticodeSignature 所在模块加载失败（实测）
    std::process::Command::new(cmd).args(args).env_remove("PSModulePath").creation_flags(0x0800_0000).output() // CREATE_NO_WINDOW
}

/// 打开商店的扩展页。系统代理指着 8789 时商店连不上网（UWP 默认不能连回环）：先给商店加回环例外，要管理员，弹一次 UAC；加过就跳过
#[cfg(windows)]
pub fn open_store() -> Result<(), String> {
    let listed = run("CheckNetIsolation", &["LoopbackExempt", "-s"]).map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&STORE_PKG.to_lowercase())).unwrap_or(false);
    if !listed {
        // UAC 点了「否」Start-Process 报错：照样打开商店（没走囤囤鼠代理时商店本来就能用），只记日志
        let ps = format!("Start-Process CheckNetIsolation -ArgumentList 'LoopbackExempt','-a','-n={STORE_PKG}' -Verb RunAs -WindowStyle Hidden -Wait");
        match run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps]) {
            Ok(o) if o.status.success() => crate::slog!("[nuttle] 已给微软商店加回环例外"),
            Ok(o) => crate::elog!("[nuttle] 给微软商店加回环例外未完成：{}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => crate::elog!("[nuttle] 给微软商店加回环例外失败：{e}"),
        }
    }
    crate::api::open_url(STORE_URL).map_err(|e| format!("打开微软商店失败：{e}"))
}

/// 下载托管的安装包 → 核对 SHA-256 → 核对微软签名 → Add-AppxPackage。任何一步不对就删文件、如实报错
#[cfg(windows)]
pub async fn install(data: std::path::PathBuf) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let c = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20)).timeout(std::time::Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
    let r = c.get(format!("{}{BUNDLE_PATH}", crate::service::base())).send().await.map_err(|e| format!("下载失败：{}", crate::downloads::net_why(e)))?;
    if !r.status().is_success() {
        return Err(format!("下载失败：HTTP {}", r.status().as_u16()));
    }
    // 按流读、超 256 MiB 就停（安装包约几 MB；自检：原来整块读进内存）
    let b = crate::connector::read_capped(r, 256 << 20).await.map_err(|e| format!("下载失败：{e}"))?.ok_or("下载失败：安装包超过 256 MiB")?;
    let got: String = Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect();
    if got != BUNDLE_SHA256 {
        return Err("安装包校验不通过（SHA-256 不符），已放弃安装".into());
    }
    let f = data.join("HEVCVideoExtension.AppxBundle");
    std::fs::write(&f, &b).map_err(|e| format!("保存安装包失败：{e}"))?;
    let p = f.display().to_string().replace('\'', "''");
    // 签名：Valid 且签名者是微软（Subject 以「CN=Microsoft Corporation,」开头）；不对退出 3
    let ps = format!(
        "$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath '{p}'; \
         if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch '^CN=Microsoft Corporation,') {{ exit 3 }}; \
         Add-AppxPackage -Path '{p}'"
    );
    let out = tokio::task::spawn_blocking(move || run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps])).await.map_err(|e| e.to_string())?;
    std::fs::remove_file(&f).ok();
    let out = out.map_err(|e| format!("启动安装失败：{e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(3) => Err("安装包签名不是微软，已删除".into()),
        _ => Err(format!("安装失败：{}", String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("未知错误").trim())),
    }
}

/// 设置「组件」页：装了给版本号，没装给 None
#[cfg(windows)]
pub fn installed() -> Option<String> {
    let o = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", "(Get-AppxPackage Microsoft.HEVCVideoExtension* | Select-Object -First 1).Version"]).ok()?;
    let v = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

#[cfg(not(windows))]
pub fn installed() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn open_store() -> Result<(), String> {
    Err("仅 Windows 需要".into())
}

#[cfg(not(windows))]
pub async fn install(_data: std::path::PathBuf) -> Result<(), String> {
    Err("仅 Windows 需要".into())
}
