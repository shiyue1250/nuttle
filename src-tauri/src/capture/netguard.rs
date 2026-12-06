//! 网络兜底：囤囤鼠接管了系统代理，代理坏了（句柄用光、卡住、连不上外网）用户整台电脑就断网——
//! Mac 实测句柄用光后浏览器全部 502；Windows 上也常断网。原则：宁可少采，绝不断网。
//! 做法：接管系统代理期间，每 20 秒同时试一次「直连」和「经本机代理」取系统联网检测页。
//! 直连通、代理不通，连续 3 次（失败后 5 秒复查，约 15 秒）→ 还原系统代理、首页「待处理」提示；直连也不通是没网，不算代理的错。
//! 还原后继续试代理：连续 2 次通了、用户仍要系统代理且没暂停 → 自动接回。1 小时内第 3 次还原就不再自动接回，等用户手动开。
//! 跑在自己的系统线程、用阻塞连接：代理卡住异步线程时它照样醒；直连因本进程句柄用光而失败，算囤囤鼠的问题（不是没网）。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use serde_json::{json, Value};

use crate::store::{self, Shared};

/// 系统自己的联网检测页（主机, 路径）：小、国内能直连、不涉及我们自己的服务（不往官网发心跳）
#[cfg(target_os = "macos")]
const PROBE: (&str, &str) = ("captive.apple.com", "/hotspot-detect.html");
#[cfg(not(target_os = "macos"))]
const PROBE: (&str, &str) = ("www.msftconnecttest.com", "/connecttest.txt");

const EVERY: Duration = Duration::from_secs(20);
const RECHECK: Duration = Duration::from_secs(5);
const TRIP_AFTER: u32 = 3;
const RESUME_AFTER: u32 = 2;
const MAX_TRIPS_PER_HOUR: usize = 3;
/// 系统代理被别的软件改走，连续几轮才算：20 秒一轮，约 40 秒
const TAKEN_AFTER: u32 = 2;

#[derive(Default)]
struct Guard {
    fails: u32,
    oks: u32,
    /// 还原系统代理的时刻（秒）；Some 表示现在处于兜底状态
    tripped: Option<i64>,
    /// 还原与「被改走后自动接回」的时刻：两者共用 1 小时 3 次的额度，不和别的代理软件来回抢
    trips: Vec<i64>,
    taken: u32,
}

#[derive(Debug, PartialEq)]
enum Act {
    None,
    Trip,
    Resume,
    /// 系统代理被别的软件改走：自动接回
    Reclaim,
    /// 被改走，但 1 小时内已用满额度：只提示
    Taken,
}

impl Guard {
    /// 一次检测的结论。direct：不走代理能不能上网；via：经本机代理能不能上网
    fn step(&mut self, now: i64, direct: bool, via: bool) -> Act {
        if self.tripped.is_none() {
            if via || !direct {
                // 代理好的，或者本来就没网（不是代理的错）
                self.fails = 0;
                return Act::None;
            }
            self.fails += 1;
            if self.fails < TRIP_AFTER {
                return Act::None;
            }
            self.fails = 0;
            self.oks = 0;
            self.tripped = Some(now);
            self.trips.retain(|t| now - t < 3600);
            self.trips.push(now);
            return Act::Trip;
        }
        if !via {
            self.oks = 0;
            return Act::None;
        }
        self.oks += 1;
        if self.oks < RESUME_AFTER || self.trips.len() >= MAX_TRIPS_PER_HOUR {
            return Act::None;
        }
        self.oks = 0;
        self.tripped = None;
        Act::Resume
    }

    /// want = 用户要系统代理、没暂停、证书与代理都好；ours = 系统代理现在是不是本机。
    /// 兜底状态下系统代理是自己还原的，不算被改走
    fn taken_step(&mut self, now: i64, want: bool, ours: bool) -> Act {
        if !want || ours || self.tripped.is_some() {
            self.taken = 0;
            return Act::None;
        }
        self.taken += 1;
        if self.taken < TAKEN_AFTER {
            return Act::None;
        }
        self.taken = 0;
        self.trips.retain(|t| now - t < 3600);
        if self.trips.len() >= MAX_TRIPS_PER_HOUR {
            return Act::Taken;
        }
        self.trips.push(now);
        Act::Reclaim
    }
}

/// 取一次检测页，拿到 2xx 状态行就算通。via：经本机代理（代理要真的接连接、连外网，每次新连接）；否则直连。
/// Err(true) 表示本进程句柄用光（EMFILE）——那是囤囤鼠自己的问题，不能当成没网
fn probe(via: bool) -> Result<(), bool> {
    let (host, path) = PROBE;
    let t = Duration::from_secs(8);
    let emfile = |e: &std::io::Error| e.raw_os_error() == Some(if cfg!(windows) { 10024 } else { 24 });
    let addr = if via {
        std::net::SocketAddr::from(([127, 0, 0, 1], crate::proxy::PROXY_PORT))
    } else {
        (host, 80).to_socket_addrs().map_err(|e| emfile(&e))?.next().ok_or(false)?
    };
    let mut s = TcpStream::connect_timeout(&addr, t).map_err(|e| emfile(&e))?;
    s.set_read_timeout(Some(t)).ok();
    s.set_write_timeout(Some(t)).ok();
    let target = if via { format!("http://{host}{path}") } else { path.to_string() };
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).map_err(|_| false)?;
    let mut head = [0u8; 12];
    s.read_exact(&mut head).map_err(|_| false)?;
    // 「HTTP/1.1 200」
    if head.starts_with(b"HTTP/1.") && head[9] == b'2' {
        Ok(())
    } else {
        Err(false)
    }
}

fn system_on(app: &Shared) -> bool {
    app.proxy.lock().unwrap_or_else(|p| p.into_inner())["system_on"] == true
}

fn set_guard(app: &Shared, v: Value) {
    if let Some(o) = app.proxy.lock().unwrap_or_else(|p| p.into_inner()).as_object_mut() {
        o.insert("guard".into(), v);
    }
}

/// 首页「待处理」与反馈诊断用：兜底还原过、还没接回时给 {since, auto}，否则 null
pub fn home_alert(app: &Shared) -> Value {
    app.proxy.lock().unwrap_or_else(|p| p.into_inner()).get("guard").cloned().unwrap_or(Value::Null)
}

/// 首页「待处理」：系统代理被别的软件改走——{since, auto}：auto 表示已自动接回，否则 null
pub fn taken_alert(app: &Shared) -> Value {
    app.proxy.lock().unwrap_or_else(|p| p.into_inner()).get("taken").cloned().unwrap_or(Value::Null)
}

fn set_taken(app: &Shared, v: Value) {
    if let Some(o) = app.proxy.lock().unwrap_or_else(|p| p.into_inner()).as_object_mut() {
        o.insert("taken".into(), v);
    }
}

/// 首页「待处理」：系统代理开着、浏览器却直连着在采的网站——给出浏览器名，否则 null
pub fn bypass_alert(app: &Shared) -> Value {
    app.proxy.lock().unwrap_or_else(|p| p.into_inner()).get("bypass").cloned().unwrap_or(Value::Null)
}

fn set_bypass(app: &Shared, names: &[String]) {
    if let Some(o) = app.proxy.lock().unwrap_or_else(|p| p.into_inner()).as_object_mut() {
        o.insert("bypass".into(), if names.is_empty() { Value::Null } else { json!(names) });
    }
}

/// 绕开采集的浏览器：囤囤鼠退出 / 重启 / 兜底还原时系统代理关着，这几秒里浏览器直连了网站，
/// 之后一直复用那条连接、不再经代理（Mac 实测 Safari 一下午没采到 X）。
/// 看法：在采的网站解析出地址，浏览器进程有直连这些地址 443 的连接，就是绕开了。只在接上系统代理后与提示还在时查
#[cfg(any(target_os = "macos", windows))]
fn target_ips(app: &Shared) -> Option<std::collections::HashSet<String>> {
    let mut hosts = store::enabled_hosts(&*app.try_db()?).ok()?;
    hosts.extend(crate::plugins::loaded().iter().filter(|p| p.enabled).flat_map(|p| p.domains.clone()));
    Some(hosts.iter().map(|h| h.trim_start_matches("*.")).filter_map(|h| (h, 443).to_socket_addrs().ok()).flatten().map(|a| a.ip().to_string()).collect())
}

#[cfg(target_os = "macos")]
fn bypassing(app: &Shared) -> Option<Vec<String>> {
    let ips = target_ips(app)?;
    let out = std::process::Command::new("/usr/sbin/lsof").args(["+c", "0", "-nP", "-iTCP:443", "-sTCP:ESTABLISHED", "-Fcn"]).output().ok()?;
    let mut names: Vec<String> = vec![];
    let mut cmd = String::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(c) = line.strip_prefix('c') {
            cmd = c.to_string();
        } else if let Some(n) = line.strip_prefix('n') {
            // 「本机:端口->对方:443」；IPv6 带方括号
            let remote = n.rsplit_once("->").map(|(_, r)| r.trim_end_matches(":443").trim_matches(['[', ']'])).unwrap_or("");
            let name = browser(&cmd);
            if let Some(b) = name.filter(|_| ips.contains(remote)) {
                if !names.iter().any(|x| x == b) {
                    names.push(b.to_string());
                }
            }
        }
    }
    Some(names)
}

/// Windows 版（交 Windows）：读系统 TCP 连接表 + 进程快照，不起 netstat 之类的子进程
#[cfg(windows)]
fn bypassing(app: &Shared) -> Option<Vec<String>> {
    let ips = target_ips(app)?;
    let procs = crate::win::process_names();
    let mut names: Vec<String> = vec![];
    for (pid, ip) in crate::win::tcp_443() {
        let b = procs.get(&pid).and_then(|exe| browser_win(exe));
        if let Some(b) = b.filter(|_| ips.contains(&ip.to_string())) {
            if !names.iter().any(|x| x == b) {
                names.push(b.to_string());
            }
        }
    }
    Some(names)
}

/// 可执行文件名 → 浏览器名；不是浏览器的不管（别的应用本来就可以不走系统代理）
#[cfg(windows)]
fn browser_win(exe: &str) -> Option<&'static str> {
    [("chrome.exe", "Chrome"), ("msedge.exe", "Edge"), ("firefox.exe", "Firefox"), ("brave.exe", "Brave"), ("opera.exe", "Opera")]
        .iter()
        .find(|(k, _)| exe.eq_ignore_ascii_case(k))
        .map(|(_, v)| *v)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn bypassing(_app: &Shared) -> Option<Vec<String>> {
    None
}

/// 进程名 → 浏览器名；不是浏览器的不管（别的应用本来就可以不走系统代理）
#[cfg(target_os = "macos")]
fn browser(cmd: &str) -> Option<&'static str> {
    [("WebKit.Networking", "Safari"), ("Google Chrome", "Chrome"), ("Microsoft Edge", "Edge"), ("firefox", "Firefox"), ("Arc", "Arc"), ("ego", "ego")]
        .iter()
        .find(|(k, _)| cmd.contains(k))
        .map(|(_, v)| *v)
}

/// 用户自己开 / 关了系统代理：兜底状态作废（开了就重新开始盯）
pub fn reset(app: &Shared) {
    set_guard(app, Value::Null);
    set_taken(app, Value::Null);
    RESET.store(true, Relaxed);
}

static RESET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 备用句柄：句柄用光时还原系统代理要起 networksetup，起进程本身也要句柄（管道），会失败。
/// 启动时先占住几个，还原前放掉腾位置，还原完再占回（服务器软件的常见做法）。Windows 句柄上限很高，不需要
#[cfg(unix)]
static RESERVE: std::sync::Mutex<Vec<std::fs::File>> = std::sync::Mutex::new(Vec::new());

fn reserve(fill: bool) {
    #[cfg(unix)]
    {
        let mut r = RESERVE.lock().unwrap_or_else(|p| p.into_inner());
        if !fill {
            r.clear();
            return;
        }
        while r.len() < 16 {
            match std::fs::File::open("/dev/null") {
                Ok(f) => r.push(f),
                Err(_) => break,
            }
        }
    }
    #[cfg(not(unix))]
    let _ = fill;
}

/// 起兜底线程（应用启动时调一次）
trait EmfileOk {
    fn is_ok_or_else_emfile(&self) -> bool;
}
impl EmfileOk for Result<(), bool> {
    /// 通了，或者是本进程句柄用光才没通
    fn is_ok_or_else_emfile(&self) -> bool {
        matches!(self, Ok(()) | Err(true))
    }
}

/// 句柄用量：(在用, 上限)。数 /dev/fd（Mac）或 /proc/self/fd（Linux）；Windows 句柄上限很高，不数
pub fn fd_usage() -> Option<(usize, usize)> {
    #[cfg(unix)]
    {
        let dir = if cfg!(target_os = "macos") { "/dev/fd" } else { "/proc/self/fd" };
        let used = std::fs::read_dir(dir).ok()?.count();
        // 拿不到上限记 0：只显示用量，不触发降级
        return Some((used, libc_rlimit().unwrap_or(0)));
    }
    #[cfg(not(unix))]
    None
}

#[cfg(target_os = "macos")]
fn libc_rlimit() -> Option<usize> {
    let mut r = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY：只读写本地结构体
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) } == 0).then_some(r.rlim_cur as usize)
}
#[cfg(all(unix, not(target_os = "macos")))]
fn libc_rlimit() -> Option<usize> {
    None
}

/// 句柄用了八成以上：可有可无的活先停（目前是封面预取），把句柄留给代理主路径。兜底线程每轮更新
static PRESSURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn under_pressure() -> bool {
    PRESSURE.load(Relaxed)
}

fn check_pressure() {
    let Some((used, limit)) = fd_usage() else { return };
    let high = limit > 0 && used * 10 >= limit * 8;
    if PRESSURE.swap(high, Relaxed) != high {
        if high {
            crate::elog!("[nuttle] 句柄用量 {used}/{limit} 超过八成，暂停封面预取；代理连接 {}", hudsucker::tunnels::active_conns());
        } else {
            crate::slog!("[nuttle] 句柄用量回落到 {used}/{limit}，恢复封面预取");
        }
    }
}

pub fn spawn(app: Shared) {
    if let Err(e) = std::thread::Builder::new().name("netguard".into()).spawn(move || run(app)) {
        crate::elog!("[nuttle] 网络兜底线程启动失败：{e}");
    }
}

fn run(app: Shared) {
    reserve(true);
    crate::slog!("[nuttle] 网络兜底已启动（每 {} 秒检查一次）", EVERY.as_secs());
    let mut g = Guard::default();
    // 系统代理接上后第几轮查一次绕开采集的浏览器（20 秒一轮，第 2 轮约 30~40 秒后）；提示还在就每轮复查
    let mut on_rounds = 0u32;
    loop {
        let wait = if g.fails > 0 { RECHECK } else { EVERY };
        std::thread::sleep(wait);
        if RESET.swap(false, Relaxed) {
            g = Guard::default();
        }
        check_pressure();
        // 系统代理被别的软件改走（Clash 从「系统代理」切「虚拟网卡」时改写了系统代理，采集静默停了）。
        // 状态缓存只在囤囤鼠自己改时刷新，这里每轮读一次真实值（Windows 读注册表 API，Mac 一次 scutil）
        let want = {
            let s = app.proxy.lock().unwrap_or_else(|p| p.into_inner()).clone();
            s["cert_installed"] == true && s["running"] == true
        } && app.try_db().is_some_and(|db| store::setting(&db, "proxy_system_want", "0") == "1" && store::setting(&db, "paused", "0") != "1");
        if want && g.tripped.is_none() {
            crate::proxy::refresh_system_status(&app);
        }
        let now = store::now();
        let ours = system_on(&app);
        if ours && taken_alert(&app)["auto"] == false {
            set_taken(&app, Value::Null);
        }
        // 自动接回的提示留 10 分钟，说清发生过什么就够了
        if taken_alert(&app)["since"].as_i64().is_some_and(|t| taken_alert(&app)["auto"] == true && now - t > 600) {
            set_taken(&app, Value::Null);
        }
        match g.taken_step(now, want, ours) {
            Act::Reclaim => {
                let back = crate::proxy::set_system(&app, true);
                match &back {
                    Ok(()) => crate::slog!("[nuttle] 系统代理被其他软件改走，已接回（按当前系统代理重新记上游，1 小时内第 {} 次）", g.trips.len()),
                    Err(e) => crate::elog!("[nuttle] 系统代理被其他软件改走，接回失败：{e}"),
                }
                set_taken(&app, json!({ "since": now, "auto": back.is_ok() }));
            }
            Act::Taken => {
                if taken_alert(&app).is_null() {
                    crate::elog!("[nuttle] 系统代理被其他软件改走，1 小时内已接回 {MAX_TRIPS_PER_HOUR} 次，不再自动接回");
                }
                set_taken(&app, json!({ "since": now, "auto": false }));
            }
            _ => {}
        }
        if system_on(&app) && g.tripped.is_none() {
            on_rounds += 1;
            if on_rounds == 2 || !bypass_alert(&app).is_null() {
                if let Some(names) = bypassing(&app) {
                    if names.is_empty() != bypass_alert(&app).is_null() {
                        crate::slog!("[nuttle] 绕开采集的浏览器：{}", if names.is_empty() { "已恢复".to_string() } else { names.join("、") });
                    }
                    set_bypass(&app, &names);
                }
            }
        } else {
            on_rounds = 0;
            set_bypass(&app, &[]);
        }
        // 没接管系统代理、也不在兜底状态：没什么要守的
        if g.tripped.is_none() && !system_on(&app) {
            g.fails = 0;
            continue;
        }
        // 先看自己还有没有句柄：用光了解析域名也会失败、报的却不是 EMFILE（场景 4 实测），会被当成没网。
        // 用光就直接算代理坏了，不再去试
        let starved = std::fs::File::open(if cfg!(windows) { "NUL" } else { "/dev/null" }).is_err();
        let via = !starved && probe(true).is_ok();
        // 经代理通了就不必再试直连；直连因句柄用光失败也算「直连本该通」
        let direct = starved || via || probe(false).is_ok_or_else_emfile();
        match g.step(now, direct, via) {
            Act::None | Act::Reclaim | Act::Taken => {}
            Act::Trip => {
                // 先放掉备用句柄：写日志、起 networksetup 都要句柄
                reserve(false);
                crate::elog!("[nuttle] 网络兜底：直连能上网、经本机代理连续 {TRIP_AFTER} 次失败，已还原系统代理（1 小时内第 {} 次）", g.trips.len());
                // 先还原、再记状态：囤囤鼠卡住时别的锁可能被占着，最要紧的一步先做
                if let Err(e) = crate::proxy::set_system(&app, false) {
                    // 没还原成：把「已兜底」退回去，下一轮重新判、重新还原（自检 High：原来记成已兜底后再也不试，系统代理一直指着坏掉的 8789，整机断网）
                    crate::elog!("[nuttle] 网络兜底还原系统代理失败，下一轮再试：{e}");
                    g.tripped = None;
                    g.trips.pop();
                    reserve(true);
                    continue;
                }
                set_guard(&app, json!({ "since": now, "auto": g.trips.len() < MAX_TRIPS_PER_HOUR }));
                reserve(true);
            }
            Act::Resume => {
                let want = {
                    let db = app.db();
                    store::setting(&db, "proxy_system_want", "0") == "1" && store::setting(&db, "paused", "0") != "1"
                };
                let back = want && crate::proxy::set_system(&app, true).is_ok();
                crate::slog!("[nuttle] 网络兜底：本机代理恢复正常{}", if back { "，已接回系统代理" } else { "（用户已不要系统代理，不接回）" });
                set_guard(&app, Value::Null);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 数得出本进程句柄、上限已提到 10240 以内的正常值；多开文件用量跟着涨
    #[cfg(target_os = "macos")]
    #[test]
    fn counts_open_descriptors() {
        let (a, limit) = fd_usage().unwrap();
        assert!(limit > 0);
        // 测试并行跑，别的测试同时在开关文件：多开 200 个，只要求多出 150 个以上
        let keep: Vec<_> = (0..200).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
        let (b, _) = fd_usage().unwrap();
        assert!(b >= a + 150, "{a} → {b}");
        drop(keep);
    }

    #[test]
    fn trips_only_when_direct_works_and_proxy_keeps_failing() {
        let mut g = Guard::default();
        // 没网：直连也不通，不算代理的错
        for t in 0..10 {
            assert_eq!(g.step(t, false, false), Act::None);
        }
        // 偶尔一次失败不还原
        assert_eq!(g.step(10, true, false), Act::None);
        assert_eq!(g.step(11, true, true), Act::None);
        assert_eq!(g.step(12, true, false), Act::None);
        assert_eq!(g.step(13, true, false), Act::None);
        assert_eq!(g.step(14, true, false), Act::Trip);
        // 兜底中：代理还坏着不接回；连续 2 次好了才接回
        assert_eq!(g.step(20, true, false), Act::None);
        assert_eq!(g.step(21, true, true), Act::None);
        assert_eq!(g.step(22, true, true), Act::Resume);
        assert!(g.tripped.is_none());
    }

    /// 要系统代理却连续 2 轮不是本机 → 接回；和兜底共用 1 小时 3 次，超了只提示
    #[test]
    fn reclaims_when_taken_and_shares_hourly_budget() {
        let mut g = Guard::default();
        // 不要系统代理、或系统代理就是本机：不管
        assert_eq!(g.taken_step(0, false, false), Act::None);
        assert_eq!(g.taken_step(1, true, true), Act::None);
        // 一轮不算，中间恢复了重新数
        assert_eq!(g.taken_step(2, true, false), Act::None);
        assert_eq!(g.taken_step(3, true, true), Act::None);
        assert_eq!(g.taken_step(4, true, false), Act::None);
        assert_eq!(g.taken_step(5, true, false), Act::Reclaim);
        // 兜底还原中：系统代理是自己还原的，不算被改走
        g.tripped = Some(6);
        for t in 6..10 {
            assert_eq!(g.taken_step(t, true, false), Act::None);
        }
        g.tripped = None;
        // 额度：已有 1 次接回 + 1 次兜底 → 再接回 1 次就满
        g.trips.push(10);
        g.taken_step(11, true, false);
        assert_eq!(g.taken_step(12, true, false), Act::Reclaim);
        g.taken_step(13, true, false);
        assert_eq!(g.taken_step(14, true, false), Act::Taken);
        // 满额后兜底也不再自动接回（共用额度）
        assert_eq!(g.trips.len(), MAX_TRIPS_PER_HOUR);
        // 1 小时后又能接回
        g.taken_step(3700, true, false);
        assert_eq!(g.taken_step(3701, true, false), Act::Reclaim);
    }

    #[test]
    fn stops_auto_resume_after_three_trips_in_an_hour() {
        let mut g = Guard::default();
        let mut t = 0;
        for round in 1..=3 {
            for _ in 0..TRIP_AFTER {
                t += 1;
                g.step(t, true, false);
            }
            assert!(g.tripped.is_some(), "第 {round} 次应还原");
            t += 1;
            g.step(t, true, true);
            t += 1;
            let a = g.step(t, true, true);
            assert_eq!(a, if round < 3 { Act::Resume } else { Act::None });
        }
        // 第 3 次之后一直不自动接回
        for _ in 0..5 {
            t += 1;
            assert_eq!(g.step(t, true, true), Act::None);
        }
        // 1 小时后的新一次还原又能自动接回
        let mut g2 = Guard { trips: vec![0, 1, 2], ..Default::default() };
        for i in 0..TRIP_AFTER {
            g2.step(4000 + i as i64, true, false);
        }
        assert_eq!(g2.trips.len(), 1);
    }
}
