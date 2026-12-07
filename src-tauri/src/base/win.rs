//! 主窗口控制：控制台经本机 HTTP 调（不放宽 IPC 权限，同 updater.rs）。
//! 聚焦模式 = 把窗口缩成手机大小、贴到屏幕右侧，只看当前活动；退出时还原原来的位置与大小。
#[cfg(feature = "gui")]
use std::sync::{Mutex, OnceLock};

#[cfg(feature = "gui")]
use serde_json::json;
use serde_json::Value;
#[cfg(feature = "gui")]
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Position, Size};

#[cfg(feature = "gui")]
static APP: OnceLock<AppHandle> = OnceLock::new();
/// 进聚焦模式前的位置与大小
#[cfg(feature = "gui")]
static PREV: Mutex<Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>> = Mutex::new(None);

#[cfg(feature = "gui")]
const NORMAL_MIN: (f64, f64) = (940.0, 620.0);
#[cfg(feature = "gui")]
const FOCUS: (f64, f64) = (400.0, 760.0);
#[cfg(feature = "gui")]
const FOCUS_MIN: (f64, f64) = (360.0, 520.0);

/// 应用句柄（演示模式重启用）
#[cfg(feature = "gui")]
pub fn handle() -> Option<&'static AppHandle> {
    APP.get()
}

#[cfg(feature = "gui")]
pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

#[cfg(feature = "gui")]
fn main_window() -> Option<tauri::WebviewWindow> {
    APP.get().and_then(|a| a.get_webview_window("main"))
}

/// 主窗口叫到前台并立刻刷新一次控制台（微信转发导入后）
#[cfg(feature = "gui")]
pub fn show_main() {
    if let Some(w) = main_window() {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.eval("poll()");
    }
}

/// 进 / 出聚焦模式；top = 聚焦时是否置顶；animate = 换形时窗口淡出淡入（启动时恢复聚焦模式不需要）
#[cfg(feature = "gui")]
pub fn focus_mode(on: bool, top: bool, animate: bool) -> Result<Value, String> {
    let w = main_window().ok_or("只在桌面应用里可用")?;
    let e = |e: tauri::Error| e.to_string();
    let (pos, size) = if on {
        let mut prev = PREV.lock().unwrap();
        if prev.is_none() {
            *prev = Some((w.outer_position().map_err(e)?, w.inner_size().map_err(e)?));
        }
        let s = w.scale_factor().map_err(e)?;
        let mut size = PhysicalSize::new((FOCUS.0 * s) as u32, (FOCUS.1 * s) as u32);
        // 贴到当前屏幕工作区（不含任务栏）右上，留出 24px 边距；高度不超过工作区——
        // 1080p 150% 时工作区只有 672 逻辑像素，原来固定 760 高、底部约 114px 压在任务栏下（实测）
        let pos = w.current_monitor().map_err(e)?.map(|m| {
            let (s, a) = (m.scale_factor(), m.work_area());
            size.height = size.height.min(a.size.height.saturating_sub((48.0 * s) as u32)).max((FOCUS_MIN.1 * s) as u32);
            PhysicalPosition::new(a.position.x + a.size.width as i32 - ((FOCUS.0 + 24.0) * s) as i32, a.position.y + (24.0 * s) as i32)
        });
        (pos, size)
    } else {
        match PREV.lock().unwrap().take() {
            Some((pos, size)) => (Some(pos), size),
            None => (None, PhysicalSize::new((1240.0 * w.scale_factor().map_err(e)?) as u32, (880.0 * w.scale_factor().map_err(e)?) as u32)),
        }
    };
    let hwnd = if animate { fade::hwnd(&w) } else { None };
    if let Some(h) = hwnd {
        fade::run(h, 255, 0, 0.12);
    }
    // 完全透明时一次换到位：不逐帧改大小（每帧网页都要重排，必然掉帧顿挫）
    let min = if on { FOCUS_MIN } else { NORMAL_MIN };
    w.set_min_size(Some(Size::Logical(LogicalSize::new(FOCUS_MIN.0, FOCUS_MIN.1)))).map_err(e)?;
    w.set_size(Size::Physical(size)).map_err(e)?;
    if let Some(p) = pos {
        w.set_position(Position::Physical(p)).map_err(e)?;
    }
    w.set_min_size(Some(Size::Logical(LogicalSize::new(min.0, min.1)))).map_err(e)?;
    w.set_always_on_top(on && top).map_err(e)?;
    // 淡入放到别的线程：接口立刻返回，页面同时播内容的缩放淡入
    if let Some(h) = hwnd {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50)); // 让网页按新尺寸排好再露出来
            fade::run(h, 0, 255, 0.22);
        });
    }
    Ok(json!({ "focus": on, "top": on && top }))
}

/// 整窗透明度过渡（Windows 分层窗口，WebView2 的内容一起变）：透明度由系统合成器处理，不触发网页重排
#[cfg(all(windows, feature = "gui"))]
mod fade {
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA, WS_EX_LAYERED};

    /// 跨线程只传窗口句柄的数值（HWND 本身不是 Send）
    pub fn hwnd(w: &tauri::WebviewWindow) -> Option<isize> {
        w.hwnd().ok().map(|h| h.0 as isize)
    }

    /// 从 from 到 to（0~255），按时间推进；淡出先慢后快、淡入先快后慢。回到 255 时撤掉分层样式（分层窗口有额外开销）
    pub fn run(h: isize, from: u8, to: u8, secs: f64) {
        let hwnd = HWND(h as *mut _);
        // SAFETY: h 是本进程主窗口的句柄，窗口在过渡期间一直存在；只改扩展样式里的分层位与整窗透明度
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
            let start = std::time::Instant::now();
            loop {
                let t = (start.elapsed().as_secs_f64() / secs).min(1.0);
                let k = if to > from { 1.0 - (1.0 - t).powi(3) } else { t * t };
                let a = from as f64 + (to as f64 - from as f64) * k;
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a.round() as u8, LWA_ALPHA);
                if t >= 1.0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            if to == 255 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize));
            }
        }
    }
}

#[cfg(all(not(windows), feature = "gui"))]
mod fade {
    pub fn hwnd(_w: &tauri::WebviewWindow) -> Option<isize> {
        None
    }
    pub fn run(_h: isize, _from: u8, _to: u8, _secs: f64) {}
}

/// 有没有这些名字的进程在跑（不区分大小写）。「浏览器扩展已断开」只在浏览器开着却收不到心跳时才算问题（Chrome 没开也弹）
#[cfg(windows)]
pub fn any_running(names: &[&str]) -> bool {
    process_names().values().any(|exe| names.iter().any(|n| exe.eq_ignore_ascii_case(n)))
}

/// 进程号 → 可执行文件名（如 chrome.exe）。只读进程快照，不起子进程
#[cfg(windows)]
pub fn process_names() -> std::collections::HashMap<u32, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut out = std::collections::HashMap::new();
    // SAFETY: 只读进程快照，用完关掉句柄；entry 按要求先填 dwSize
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                out.insert(entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..end]));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// 已建立、对方端口是 443 的 TCP 连接：(进程号, 对方地址)，IPv4 + IPv6。读系统连接表（GetExtendedTcpTable），不起子进程
#[cfg(windows)]
pub fn tcp_443() -> Vec<(u32, std::net::IpAddr)> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL};
    const ESTAB: u32 = 5; // MIB_TCP_STATE_ESTAB
    // 返回整张表：开头一个 u32 行数，后面紧跟各行
    fn table(af: u32) -> Vec<u8> {
        let mut size = 0u32;
        let mut buf: Vec<u8> = vec![];
        for _ in 0..3 {
            buf.resize(size as usize, 0);
            // SAFETY: buf 至少 size 字节；第一次 size=0 拿到所需大小，连接数变多就重试
            let r = unsafe { GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, af, TCP_TABLE_OWNER_PID_ALL, 0) };
            if r == 0 {
                return buf;
            }
        }
        vec![]
    }
    fn rows<T>(buf: &[u8]) -> Vec<T> {
        if buf.len() < 4 {
            return vec![];
        }
        let n = u32::from_ne_bytes(buf[..4].try_into().unwrap()) as usize;
        let sz = std::mem::size_of::<T>();
        (0..n)
            .map(|i| 4 + i * sz)
            .take_while(|off| off + sz <= buf.len())
            // SAFETY: 行在缓冲区范围内，按未对齐读
            .map(|off| unsafe { std::ptr::read_unaligned(buf[off..].as_ptr().cast::<T>()) })
            .collect()
    }
    let mut out = vec![];
    for r in rows::<MIB_TCPROW_OWNER_PID>(&table(2)) {
        if r.dwState == ESTAB && u16::from_be(r.dwRemotePort as u16) == 443 {
            out.push((r.dwOwningPid, std::net::IpAddr::from(r.dwRemoteAddr.to_ne_bytes())));
        }
    }
    for r in rows::<MIB_TCP6ROW_OWNER_PID>(&table(23)) {
        if r.dwState == ESTAB && u16::from_be(r.dwRemotePort as u16) == 443 {
            let ip = std::net::Ipv6Addr::from(r.ucRemoteAddr);
            out.push((r.dwOwningPid, ip.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(std::net::IpAddr::V6(ip))));
        }
    }
    out
}

/// 主窗口有没有系统材质（侧栏透出来）：macOS 毛玻璃总有；Windows 只有 11（内部版本 ≥ 22000）有 Mica，10 没有
pub fn vibrant() -> bool {
    #[cfg(windows)]
    {
        static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *V.get_or_init(|| {
            use std::os::windows::process::CommandExt;
            // 启动时问一次注册表（CREATE_NO_WINDOW，不弹黑框）
            let out = std::process::Command::new("reg")
                .args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "/v", "CurrentBuildNumber"])
                .creation_flags(0x0800_0000)
                .output();
            let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
            text.split_whitespace().last().and_then(|n| n.parse::<u32>().ok()).is_some_and(|b| b >= 22000)
        })
    }
    #[cfg(not(windows))]
    cfg!(target_os = "macos")
}

/// macOS：进程列表与进程名都走系统调用，不起子进程（/api/state 定时会调）。进程名没有 .exe，如「Google Chrome」
#[cfg(target_os = "macos")]
pub fn any_running(names: &[&str]) -> bool {
    // SAFETY: 第一次传空指针只取进程数；缓冲区按它多留余量分配，传入实际字节数；proc_name 写入不超过给定长度
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if n <= 0 {
            return false;
        }
        let mut pids = vec![0 as libc::pid_t; n as usize + 64];
        let n = libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * std::mem::size_of::<libc::pid_t>()) as i32);
        let mut buf = [0u8; 256];
        pids.iter().take(n.max(0) as usize).any(|&pid| {
            let len = libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32);
            len > 0 && names.iter().any(|name| name.as_bytes().eq_ignore_ascii_case(&buf[..len as usize]))
        })
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn any_running(_names: &[&str]) -> bool {
    true
}

#[cfg(all(test, windows))]
mod tcp_tests {
    /// Windows 版：连接表的字节序 / 进程号读对了——本机 443 起个监听自己连上去，表里要有「本进程 → 127.0.0.1」；进程表里有本进程
    #[test]
    fn reads_own_443_connection() {
        let pid = std::process::id();
        assert!(super::process_names().contains_key(&pid));
        let Ok(l) = std::net::TcpListener::bind("127.0.0.1:443") else { return }; // 443 被占（装了本地服务）就跳过
        let _c = std::net::TcpStream::connect("127.0.0.1:443").unwrap();
        let _s = l.accept().unwrap();
        let rows = super::tcp_443();
        assert!(rows.iter().any(|(p, ip)| *p == pid && ip.to_string() == "127.0.0.1"), "{rows:?}");
    }
}

/// Windows 的系统通知要先在系统里登记过应用身份才弹得出来：安装包会登记，开发版 / 免安装版没有——通知被系统直接丢掉、不报错
/// （实测：本机开发版的通知一条都没弹过）。启动时没登记就在当前用户下补上；已经有了（安装包登记的）就不动
#[cfg(all(windows, feature = "gui"))]
pub fn register_toast_id(id: &str, name: &str) {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (key, val, data) = (w(&format!(r"Software\Classes\AppUserModelId\{id}")), w("DisplayName"), w(name));
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 { return; }
        if RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) != 0 { crate::elog!("[nuttle] 系统通知的应用身份没登记上，通知可能弹不出来"); }
    }
}

/// 占用用户鼠标 / 键盘期间，屏幕顶部正中的置顶小标签（系统通知一闪而过、远程时还不弹，「不够明显、不是常驻」）。
/// 一个无边框、透明、置顶、不抢焦点、点击穿透的小窗口：占用开始时建，还回鼠标一秒后关；最长 8 秒自己关（指令中途断了也不会留在屏幕上）
#[cfg(feature = "gui")]
pub fn hint(on: bool) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static GEN: AtomicU64 = AtomicU64::new(0);
    let Some(h) = handle() else { return };
    let gen = GEN.fetch_add(1, Relaxed) + 1;
    let close_after = move |ms: u64| { tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        if GEN.load(Relaxed) == gen { if let Some(w) = handle().and_then(|h| h.get_webview_window("hint")) { let _ = w.close(); } }
    }); };
    if !on { close_after(1000); return; }
    close_after(8000);
    if h.get_webview_window("hint").is_some() { return; }
    let (w, ht) = (380.0, 48.0);
    // 主显示器顶部正中（逻辑像素）
    let x = h.primary_monitor().ok().flatten().map(|m| (m.size().width as f64 / m.scale_factor() - w) / 2.0).unwrap_or(400.0);
    let Ok(url) = format!("http://{}/hint", crate::ADDR).parse() else { return };
    let mut b = tauri::WebviewWindowBuilder::new(h, "hint", tauri::WebviewUrl::External(url));
    // 启动参数必须和主窗口一模一样：同一个程序里 WebView2 不允许两个窗口用不同的参数（实测报 0x8007139F、窗口建不出来）
    if let Some(a) = webview_args() { b = b.additional_browser_args(&a); }
    match b
        .title("").decorations(false).transparent(true).shadow(false).always_on_top(true).skip_taskbar(true)
        .focused(false).focusable(false).resizable(false).inner_size(w, ht).position(x.max(0.0), 10.0).build() {
        Ok(win) => { let _ = win.set_ignore_cursor_events(true); }
        Err(e) => crate::elog!("[nuttle] 占用鼠标的屏幕标签没显示出来：{e}"),
    }
}

/// WebView2 的启动参数：主窗口和别的小窗口（屏幕标签）共用同一份——同一个程序里各窗口的参数必须一致
#[cfg(feature = "gui")]
pub(crate) fn webview_args() -> Option<String> {
    let extra = std::env::var("NUTTLE_WEBVIEW_ARGS").ok();
    // WebView2 默认要用户先点过页面才让出声；OverscrollHistoryNavigation：触控板两指横滑默认是「整页往左右拖去前进 / 后退」，连侧栏一起动。
    // 设了 additional_browser_args 会盖掉 wry 自带的参数，所以带上它们。NUTTLE_WEBVIEW_ARGS 是测试钩子（如 --remote-debugging-port=9340）
    #[cfg(windows)]
    { Some(format!("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,OverscrollHistoryNavigation --autoplay-policy=no-user-gesture-required{}", extra.map(|a| format!(" {a}")).unwrap_or_default())) }
    #[cfg(not(windows))]
    { extra }
}

/// 弹一条系统通知；窗口还没起来时不弹
#[cfg(feature = "gui")]
pub fn notify(title: impl Into<String>, body: impl Into<String>) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    match handle() {
        Some(h) => h.notification().builder().title(title).body(body).show().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// 不带窗口的编译（`nuttle mcp`）：没有窗口可叫、没有屏幕标签、不弹通知
#[cfg(not(feature = "gui"))]
pub fn show_main() {}
#[cfg(not(feature = "gui"))]
pub fn focus_mode(_on: bool, _top: bool, _animate: bool) -> Result<Value, String> {
    Err("只在桌面应用里可用".into())
}
#[cfg(not(feature = "gui"))]
pub fn hint(_on: bool) {}
#[cfg(not(feature = "gui"))]
pub fn notify(_title: impl Into<String>, _body: impl Into<String>) -> Result<(), String> {
    Ok(())
}
