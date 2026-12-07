//! Windows 分享目标：微信「转发到其他应用 → 囤囤鼠」时，系统以分享方式启动 nuttle.exe。
//! 这个进程只做搬运：取出微信给的 ZIP，交给正在运行的囤囤鼠导入（没开就先启动它），然后退出。
//! 前提是 sparse package 已注册，否则系统不会把它列进分享菜单。在应用里点「启用」注册（下面的 register），
//! 包由 share-target/build.ps1 打好签名、编译时内嵌；卸载时安装包把它一起删掉（share-target/hooks.nsh）。
use std::net::TcpStream;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::ApplicationModel::Activation::{ActivationKind, ShareTargetActivatedEventArgs};
use windows::ApplicationModel::AppInstance;
use windows::ApplicationModel::DataTransfer::StandardDataFormats;

use crate::ADDR;

/// 不是分享启动返回 None，照常进主程序；是分享启动返回退出码
pub fn handle() -> Option<i32> {
    // 没有包身份（普通双击、开发版直接跑）时这里会报错，当作普通启动
    let act = AppInstance::GetActivatedEventArgs().ok()?;
    if act.Kind().ok()? != ActivationKind::ShareTarget {
        return None;
    }
    let op = act.cast::<ShareTargetActivatedEventArgs>().ok()?.ShareOperation().ok()?;
    let result = files(&op).and_then(|fs| deliver(&fs));
    let _ = op.ReportCompleted();
    Some(match result {
        Ok(()) => 0,
        Err(e) => {
            alert(&e);
            1
        }
    })
}

/// 分享里的文件：(文件名, 内容)。微信每次先发一个 0 字节的 share_target_probe_N.zip 探测，跳过空文件
fn files(op: &windows::ApplicationModel::DataTransfer::ShareTarget::ShareOperation) -> Result<Vec<(String, Vec<u8>)>, String> {
    let data = op.Data().map_err(|e| e.to_string())?;
    if !data.Contains(&StandardDataFormats::StorageItems().map_err(|e| e.to_string())?).unwrap_or(false) {
        return Err("囤囤鼠只接收微信「转发到其他应用」导出的聊天记录文件".into());
    }
    let mut out = vec![];
    for item in data.GetStorageItemsAsync().and_then(|a| a.join()).map_err(|e| e.to_string())? {
        let path = item.Path().map_err(|e| e.to_string())?.to_string();
        let bytes = std::fs::read(&path).map_err(|e| format!("无法读取 {path}：{e}"))?;
        if !bytes.is_empty() {
            out.push((item.Name().map_err(|e| e.to_string())?.to_string(), bytes));
        }
    }
    if out.is_empty() {
        return Err("转发过来的文件是空的".into());
    }
    Ok(out)
}

fn deliver(files: &[(String, Vec<u8>)]) -> Result<(), String> {
    ensure_running()?;
    let client = reqwest::Client::new();
    let job = async {
        for (name, bytes) in files {
            let r = client
                .post(format!("http://{ADDR}/api/wechat-chat/import"))
                .header("x-file-name", urlencode(name))
                .header("x-open", "1")
                .body(bytes.clone())
                .send()
                .await
                .map_err(|e| format!("无法连接囤囤鼠：{e}"))?;
            if !r.status().is_success() {
                return Err(format!("{name} 导入失败：{}", r.text().await.unwrap_or_default()));
            }
        }
        Ok(())
    };
    #[cfg(feature = "gui")]
    return tauri::async_runtime::block_on(job);
    #[cfg(not(feature = "gui"))]
    tokio::runtime::Runtime::new().map_err(|e| e.to_string())?.block_on(job)
}

/// 囤囤鼠没开：以普通方式启动一个，等它的端口起来（首次启动要建库、装插件，给足 30 秒）
fn ensure_running() -> Result<(), String> {
    if TcpStream::connect_timeout(&ADDR, Duration::from_millis(300)).is_ok() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).spawn().map_err(|e| format!("启动囤囤鼠失败：{e}"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&ADDR, Duration::from_millis(300)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err("囤囤鼠未能在 30 秒内启动".into())
}

// ── 注册：以前要管理员手动跑脚本、安装包也不带。现在按当前程序所在目录注册内嵌的包 ──

const MSIX: &[u8] = include_bytes!("../../share-target/nuttle-share.msix");
const CER: &[u8] = include_bytes!("../../share-target/nuttle-share.cer");
const PKG: &str = "Nuttle.ShareTarget";

/// PowerShell 单引号字符串
fn q(p: &std::path::Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "''"))
}

fn ps(script: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        // 从 PowerShell 7 里启动的囤囤鼠会把 7 的模块路径传下来，Windows PowerShell 5.1 就加载错模块、没有 Cert: 盘（实测）
        .env_remove("PSModulePath")
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().lines().next().unwrap_or("PowerShell 出错").to_string())
    }
}

fn exe_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok()?.parent().map(std::path::Path::to_path_buf)
}

/// {registered 注册了没有, here 注册的是不是正在运行的这份程序, location 注册时给的程序目录}。
/// 这种包的 InstallLocation 是 WindowsApps 下的空壳，程序目录要从 WinRT 的 EffectiveExternalPath 读（Windows 11 22H2 起有）
pub fn status() -> serde_json::Value {
    let loc = ps(&format!(
        "$pm = [Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType=WindowsRuntime]::new(); \
         ($pm.FindPackagesForUser('') | Where-Object {{ $_.Id.Name -eq '{PKG}' }} | Select-Object -First 1).EffectiveExternalPath"
    ))
    .unwrap_or_default();
    let here = exe_dir().is_some_and(|d| !loc.is_empty() && loc.trim_end_matches('\\').eq_ignore_ascii_case(d.to_string_lossy().trim_end_matches('\\')));
    // 读不到程序目录的老系统：只知道注册了没有
    let registered = !loc.is_empty() || ps(&format!("(Get-AppxPackage {PKG}).Name")).is_ok_and(|n| !n.is_empty());
    serde_json::json!({ "supported": true, "registered": registered, "here": here, "location": loc })
}

/// 注册到当前程序所在目录。证书第一次要信任到本机「受信任的人」，这一步弹一次管理员确认（UAC）
pub fn register() -> Result<serde_json::Value, String> {
    let dir = exe_dir().ok_or("未找到程序所在目录")?;
    let tmp = std::env::temp_dir().join(format!("nuttle-share-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = (|| {
        let (msix, cer, trust) = (tmp.join("nuttle-share.msix"), tmp.join("nuttle-share.cer"), tmp.join("trust.ps1"));
        std::fs::write(&msix, MSIX).map_err(|e| e.to_string())?;
        std::fs::write(&cer, CER).map_err(|e| e.to_string())?;
        let thumb = ps(&format!("(New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 {}).Thumbprint", q(&cer)))?;
        let trusted = || ps(&format!("Test-Path Cert:\\LocalMachine\\TrustedPeople\\{thumb}")).is_ok_and(|o| o == "True");
        if !trusted() {
            std::fs::write(&trust, format!("Import-Certificate -FilePath {} -CertStoreLocation Cert:\\LocalMachine\\TrustedPeople | Out-Null", q(&cer))).map_err(|e| e.to_string())?;
            ps(&format!("Start-Process powershell -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File',{}", q(&trust)))
                .map_err(|_| "未完成管理员确认，转发入口未启用".to_string())?;
            if !trusted() {
                return Err("证书信任失败，转发入口未启用".into());
            }
        }
        ps(&format!("Get-AppxPackage {PKG} | Remove-AppxPackage; Add-AppxPackage -Path {} -ExternalLocation {}", q(&msix), q(&dir))).map_err(|e| format!("注册失败：{e}"))?;
        Ok(status())
    })();
    std::fs::remove_dir_all(&tmp).ok();
    r
}

pub fn unregister() -> Result<serde_json::Value, String> {
    ps(&format!("Get-AppxPackage {PKG} | Remove-AppxPackage")).map_err(|e| format!("取消注册失败：{e}"))?;
    Ok(status())
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn alert(msg: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
    // SAFETY: 两个参数都是活到调用结束的 HSTRING，父窗口为空
    unsafe {
        MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from("囤囤鼠"), MB_OK | MB_ICONWARNING);
    }
}

#[cfg(test)]
#[test]
fn file_names_survive_the_header() {
    assert_eq!(urlencode("聊天记录_1.zip"), "%E8%81%8A%E5%A4%A9%E8%AE%B0%E5%BD%95_1.zip");
    assert_eq!(crate::api::urlencoding_decode(&urlencode("聊天记录 (2).zip")), "聊天记录 (2).zip");
}
