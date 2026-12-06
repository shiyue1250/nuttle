//! 本机日志文件：正式版没有控制台（Windows 是 GUI 程序、Mac 从访达打开），以前报错全丢，
//! 时什么也查不到。`elog!` 照常打到标准错误，同时写进 `<数据目录>/logs/nuttle-日期.log`。
//! 只记报错与状态变化，不记采到的内容；网址去掉 ? 之后的参数。按天一个文件、留 7 天、每天最多 5 MB。
//! 反馈附带诊断时取最近几十行（`tail`），用户在反馈框里能先看到再决定发不发。

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const KEEP_DAYS: i64 = 7;
const DAY_MAX: u64 = 5 * 1024 * 1024;

struct Log {
    dir: PathBuf,
    day: String,
    file: Option<File>,
    bytes: u64,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// 写到 `<数据目录>/logs/`；没调用过（命令行工具、单测）时 `write` 什么也不做。顺手删 7 天前的
pub fn init(data: &Path) {
    let dir = data.join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let cutoff = (chrono::Local::now() - chrono::Duration::days(KEEP_DAYS)).format("nuttle-%Y-%m-%d.log").to_string();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with("nuttle-") && n.ends_with(".log") && n < cutoff {
            std::fs::remove_file(e.path()).ok();
        }
    }
    *LOG.lock().unwrap_or_else(|p| p.into_inner()) = Some(Log { dir, day: String::new(), file: None, bytes: 0 });
}

/// 用户目录换成 ~（路径里带着电脑用户名）
fn home() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default())
}

/// 网址只留到路径：参数里常有令牌、关键词；用户目录换成 ~
fn scrub(s: &str) -> String {
    let h = home();
    let s = &if h.len() > 3 { s.replace(h, "~") } else { s.to_string() };
    let mut out = String::with_capacity(s.len());
    for (i, part) in s.split("://").enumerate() {
        if i > 0 {
            out.push_str("://");
            let end = part.find(char::is_whitespace).unwrap_or(part.len());
            let (url, rest) = part.split_at(end);
            out.push_str(url.split(['?', '#']).next().unwrap_or(url));
            out.push_str(rest);
        } else {
            out.push_str(part);
        }
    }
    out
}

pub fn write(msg: &str) {
    let mut g = LOG.lock().unwrap_or_else(|p| p.into_inner());
    let Some(l) = g.as_mut() else { return };
    let now = chrono::Local::now();
    let day = now.format("%Y-%m-%d").to_string();
    if l.day != day || l.file.is_none() {
        let path = l.dir.join(format!("nuttle-{day}.log"));
        l.bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        l.file = OpenOptions::new().create(true).append(true).open(path).ok();
        l.day = day;
    }
    if l.bytes >= DAY_MAX {
        return;
    }
    let line = format!("{} {}\n", now.format("%H:%M:%S"), scrub(msg).replace('\n', " ⏎ "));
    if let Some(f) = l.file.as_mut() {
        if f.write_all(line.as_bytes()).is_ok() {
            l.bytes += line.len() as u64;
            if l.bytes >= DAY_MAX {
                f.write_all("……今天的日志已到 5 MB，之后的不再写\n".as_bytes()).ok();
            }
        }
    }
}

/// 最近 n 行（今天不够就往前一天补），每行带日期
pub fn tail(n: usize) -> Vec<String> {
    let dir = match LOG.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        Some(l) => l.dir.clone(),
        None => return vec![],
    };
    tail_in(&dir, n)
}

fn tail_in(dir: &Path, n: usize) -> Vec<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("nuttle-")))
        .collect();
    files.sort();
    let mut out: Vec<String> = vec![];
    for f in files.iter().rev() {
        let day = f.file_stem().map(|s| s.to_string_lossy().trim_start_matches("nuttle-").to_string()).unwrap_or_default();
        let Ok(file) = File::open(f) else { continue };
        let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).map(|l| format!("{day} {}", l.chars().take(300).collect::<String>())).collect();
        let take = n - out.len();
        let mut part: Vec<String> = lines.into_iter().rev().take(take).collect();
        part.reverse();
        part.extend(out);
        out = part;
        if out.len() >= n {
            break;
        }
    }
    out
}

/// 报错照常打到标准错误，同时进日志文件
#[macro_export]
macro_rules! elog {
    ($($t:tt)*) => {{
        let s = format!($($t)*);
        eprintln!("{s}");
        $crate::logfile::write(&s);
    }};
}

/// 状态变化（「补跑完成」「关掉 N 条透传连接」）：打到标准输出，同时进日志文件
#[macro_export]
macro_rules! slog {
    ($($t:tt)*) => {{
        let s = format!($($t)*);
        println!("{s}");
        $crate::logfile::write(&s);
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_query_and_tails() {
        assert_eq!(scrub("失败 https://a.com/x/y?token=1&q=2 之后"), "失败 https://a.com/x/y 之后");
        assert_eq!(scrub("无网址"), "无网址");
        if home().len() > 3 {
            assert_eq!(scrub(&format!("db={}/x.db", home())), "db=~/x.db");
        }
        // 不碰全局 LOG（别的单测并行时也会写日志）
        let dir = std::env::temp_dir().join(format!("nuttle_log_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nuttle-2026-10-01.log"), "a\nb\n").unwrap();
        std::fs::write(dir.join("nuttle-2026-10-02.log"), "c\n").unwrap();
        let t = tail_in(&dir, 2);
        assert_eq!(t, vec!["2026-10-01 b".to_string(), "2026-10-02 c".to_string()], "今天不够往前一天补");
        std::fs::remove_dir_all(&dir).ok();
    }
}
