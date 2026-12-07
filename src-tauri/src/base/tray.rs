//! Mac 菜单栏状态（DESIGN §20）：托盘图标换成橡果模板图（黑 + 透明，系统按亮暗自己上色），按 AI 会话状态切换。
//! 优先级：出错 > 等你（掀盖）> 在做（空心）> 做好了 > 收好了（关着）。
//! 刚有一件做完、又没别的在做：先「做好了」（✓）2.5 秒再关上；刚出错：左右各摆 4° 抖两下再停在「!」。
//! 两个数是初始值，真机看过再调。Windows 托盘仍是应用图标（黑色模板图在深色任务栏上看不见），这里只管 macOS。
use std::sync::Mutex;
use std::time::Duration;

const DONE_HOLD: Duration = Duration::from_millis(2500);
const SHAKE_STEP: Duration = Duration::from_millis(90);

#[cfg(any(all(target_os = "macos", feature = "gui"), test))]
fn png(name: &str) -> &'static [u8] {
    match name {
        "waiting" => include_bytes!("../../../assets/brand/export/mac-tray/tray-waiting@2x.png"),
        "busy" => include_bytes!("../../../assets/brand/export/mac-tray/tray-busy@2x.png"),
        "error" => include_bytes!("../../../assets/brand/export/mac-tray/tray-error@2x.png"),
        "error-l" => include_bytes!("../../../assets/brand/export/mac-tray/tray-error-l@2x.png"),
        "error-r" => include_bytes!("../../../assets/brand/export/mac-tray/tray-error-r@2x.png"),
        "done" => include_bytes!("../../../assets/brand/export/mac-tray/tray-done@2x.png"),
        _ => include_bytes!("../../../assets/brand/export/mac-tray/tray-idle@2x.png"),
    }
}

/// 启动时的图（收好了）
#[cfg(all(target_os = "macos", feature = "gui"))]
pub fn idle_icon() -> Option<tauri::image::Image<'static>> {
    tauri::image::Image::from_bytes(png("idle")).ok()
}

/// (上次的状态, 上次在做的件数, 代数：新状态一来，旧的「做好了」「抖」就作废)
static LAST: Mutex<(&'static str, i64, u64)> = Mutex::new(("idle", 0, 0));

/// 会话的状态归约成菜单栏的一个状态
pub fn pick(error: bool, waiting: bool, running: i64) -> &'static str {
    if error {
        "error"
    } else if waiting {
        "waiting"
    } else if running > 0 {
        "busy"
    } else {
        "idle"
    }
}

fn set(name: &str) {
    #[cfg(all(target_os = "macos", feature = "gui"))]
    if let (Some(app), Ok(img)) = (crate::win::handle(), tauri::image::Image::from_bytes(png(name))) {
        if let Some(t) = app.tray_by_id("main") {
            let _ = t.set_icon(Some(img));
            let _ = t.set_icon_as_template(true);
        }
    }
    #[cfg(not(all(target_os = "macos", feature = "gui")))]
    let _ = name;
}

/// 会话状态变了（agent.rs 一览合并后调）
pub fn sync(error: bool, waiting: bool, running: i64) {
    let now = pick(error, waiting, running);
    let (gen, finished, newly_error) = {
        let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let finished = now == "idle" && g.1 > running;
        let newly_error = now == "error" && g.0 != "error";
        if now == g.0 && running == g.1 {
            return;
        }
        g.2 += 1;
        *g = (now, running, g.2);
        (g.2, finished, newly_error)
    };
    let current = move || LAST.lock().unwrap_or_else(|e| e.into_inner()).2 == gen;
    if finished {
        set("done");
        std::thread::spawn(move || {
            std::thread::sleep(DONE_HOLD);
            if current() {
                set("idle");
            }
        });
    } else if newly_error {
        std::thread::spawn(move || {
            for f in ["error-l", "error-r", "error-l", "error-r", "error"] {
                if !current() {
                    return;
                }
                set(f);
                std::thread::sleep(SHAKE_STEP);
            }
        });
    } else {
        set(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority() {
        assert_eq!(pick(true, true, 3), "error");
        assert_eq!(pick(false, true, 3), "waiting");
        assert_eq!(pick(false, false, 3), "busy");
        assert_eq!(pick(false, false, 0), "idle");
    }

    #[test]
    fn icons_are_png() {
        for n in ["idle", "waiting", "busy", "error", "error-l", "error-r", "done"] {
            assert_eq!(&png(n)[1..4], b"PNG", "{n}");
        }
    }
}
