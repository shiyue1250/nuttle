//! 本机文件夹：用户在「平台 → 文件」选几个文件夹，只读扫描，
//! 文件名、路径、大小、修改时间与正文文字交给平台包 `files` 的映射卡（`/nuttle/files/files`）。
//! NAS / 局域网共享（SMB）在系统里挂载后当本机文件夹选进来；经 WebDAV 共享的（群晖、坚果云）在 `webdav.rs`，结果同样收到这里。
//! 不改、不删、不移动任何文件；删掉的文件已收的记录保留。
//! 设置 `files` = {on, folders: [绝对路径], webdav: [{url, user}], last_scan: {at, files, new} | {at, error}}；WebDAV 密码在系统凭据管理器。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, now, Shared};

/// 大于这个的不读正文，只记名字和大小
pub(crate) const READ_MAX: u64 = 20 * 1024 * 1024;
/// 正文超过这么多字截断（与邮件一致）
const TEXT_MAX: usize = 20_000;
/// 一轮最多新收 / 更新多少个文件，其余下一轮接着（首次选了大文件夹不至于一次卡很久）
const PER_SCAN: usize = 500;
/// 一个文件夹最多看多少个文件（防止误选整个磁盘）
const WALK_MAX: usize = 20_000;
const URL: &str = "https://files.local/nuttle/files/files";

pub fn config(db: &Connection) -> Value {
    let v: Value = serde_json::from_str(&store::setting(db, "files", "{}")).unwrap_or_else(|_| json!({}));
    let count = store::count(db, "SELECT COUNT(*) FROM entities WHERE platform = 'files'", []).unwrap_or(0);
    json!({ "on": v["on"] == true, "folders": v["folders"].as_array().cloned().unwrap_or_default(), "webdav": v["webdav"].as_array().cloned().unwrap_or_default(), "last_scan": v["last_scan"], "count": count, "roots": v["roots"] })
}

pub(crate) fn put(db: &Connection, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut v: Value = serde_json::from_str(&store::setting(db, "files", "{}")).unwrap_or_else(|_| json!({}));
    f(&mut v);
    store::set_setting(db, "files", &v.to_string()).map_err(|e| e.to_string())
}

pub fn enabled(db: &Connection) -> bool {
    let c: Value = serde_json::from_str(&store::setting(db, "files", "{}")).unwrap_or_default();
    c["on"] == true && ["folders", "webdav"].iter().any(|k| c[*k].as_array().is_some_and(|a| !a.is_empty()))
}

/// 加一台 WebDAV 服务器：先连一次，列得出根目录才存；加了第一个来源就打开
pub async fn add_webdav(app: &Shared, url: &str, user: &str, pass: &str) -> Result<Value, String> {
    let url = url.trim().trim_end_matches('/').to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("WebDAV 地址要以 http:// 或 https:// 开头".into());
    }
    let s = crate::webdav::Server { url: url.clone(), user: user.trim().to_string(), pass: pass.to_string() };
    crate::webdav::check(&s).await?;
    crate::webdav::set_password(&s.url, &s.user, pass)?;
    let db = app.db();
    let first = !enabled(&db) && config(&db)["folders"].as_array().is_none_or(Vec::is_empty);
    put(&db, |v| {
        let mut l: Vec<Value> = v["webdav"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x["url"] != url.as_str()).collect();
        l.push(crate::webdav::entry(&url, &s.user));
        v["webdav"] = json!(l);
        if first {
            v["on"] = json!(true);
        }
    })?;
    Ok(config(&db))
}

pub fn remove_webdav(db: &Connection, url: &str) -> Result<Value, String> {
    let c = config(db);
    if let Some(x) = c["webdav"].as_array().into_iter().flatten().find(|x| x["url"] == url) {
        crate::webdav::set_password(url, x["user"].as_str().unwrap_or(""), "").ok();
    }
    put(db, |v| {
        let l: Vec<Value> = v["webdav"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x["url"] != url).collect();
        v["webdav"] = json!(l);
    })?;
    Ok(config(db))
}

/// 这种扩展名能不能读出正文（WebDAV 先看这个，读不了的不下载）
pub fn readable(ext: &str) -> bool {
    ["txt", "md", "markdown", "csv", "tsv", "json", "log", "yaml", "yml", "xml", "srt", "vtt", "ini", "conf", "docx", "pptx", "xlsx", "html", "htm", "pdf"].contains(&ext)
}

pub fn set_enabled(db: &Connection, on: bool) -> Result<(), String> {
    put(db, |v| v["on"] = json!(on))
}

/// 改选的文件夹：先在库锁外核对路径（NAS 掉线时 is_dir 等几十秒，拿着锁会卡住全应用），再存
pub fn save_checked(app: &Shared, b: &Value) -> Result<Value, String> {
    let out = check_folders(b)?;
    let db = app.db();
    store_folders(&db, out)
}

/// {folders: [路径]}：要是已存在的文件夹、绝对路径、不是整个磁盘；去重
pub(crate) fn check_folders(b: &Value) -> Result<Vec<String>, String> {
    let Some(list) = b["folders"].as_array() else { return Err("folders 是文件夹路径的数组".into()) };
    let mut out: Vec<String> = vec![];
    for f in list {
        let p = f.as_str().unwrap_or("").trim();
        let path = Path::new(p);
        if !path.is_absolute() || !path.is_dir() {
            return Err(format!("不是存在的文件夹：{p}"));
        }
        if path.parent().is_none() {
            return Err("不能选整个磁盘，选具体的文件夹".into());
        }
        let p = p.trim_end_matches(['/', '\\']).to_string();
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

/// 加了第一个文件夹就打开
fn store_folders(db: &Connection, out: Vec<String>) -> Result<Value, String> {
    let first = !out.is_empty() && config(db)["folders"].as_array().is_none_or(Vec::is_empty);
    put(db, |v| {
        v["folders"] = json!(out);
        if first {
            v["on"] = json!(true);
        }
    })?;
    Ok(config(db))
}

/// 系统的选文件夹框，取消回 None。macOS 在应用进程里弹 NSOpenPanel（拿不到应用句柄时退回 AppleScript），
/// Windows 用 PowerShell 的 FolderBrowserDialog。说明跟界面语言走；save = 要往里写（备份、同步），不写只读的承诺
pub fn pick(en: bool, save: bool) -> Result<Option<String>, String> {
    let (note, _ok) = match (en, save) {
        (true, true) => ("Choose where to save", "Choose"),
        (false, true) => ("选择保存位置", "选择"),
        (true, false) => ("Nuttle only reads, never modifies", "Add"),
        (false, false) => ("囤囤鼠只读取，不修改", "添加"),
    };
    #[cfg(all(target_os = "macos", feature = "gui"))]
    if let Some(app) = crate::win::handle() {
        return mac_panel(app, note, _ok);
    }
    #[cfg(target_os = "macos")]
    let out = std::process::Command::new("osascript").args(["-e", &format!("POSIX path of (choose folder with prompt \"{note}\")")]).output();
    #[cfg(windows)]
    let out = dialog(&format!("New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{note}'"), "SelectedPath", None);
    #[cfg(not(any(target_os = "macos", windows)))]
    let out: std::io::Result<std::process::Output> = Err(std::io::Error::other("该系统不支持，请直接填写路径"));
    let out = out.map_err(|e| format!("无法打开选择框：{e}"))?;
    let p = String::from_utf8_lossy(&out.stdout).trim().trim_end_matches(['/', '\\']).to_string();
    Ok((!p.is_empty()).then_some(p))
}

/// 选一份主库备份：主库坏到打不开、界面进不去时用（backup::rescue）。last = 最近备好的那份，框停在它上面。取消回 None
#[cfg(feature = "gui")]
pub fn pick_backup(en: bool, last: Option<&Path>) -> Result<Option<String>, String> {
    let note = if en { "The Nuttle database is damaged. Choose a backup to restore" } else { "囤囤鼠的主库已损坏，选择一份备份恢复" };
    #[cfg(target_os = "macos")]
    let out = {
        let at = if last.is_some() { " default location (POSIX file (item 1 of argv))" } else { "" };
        let ask = format!("POSIX path of (choose file with prompt \"{note}\"{at})");
        std::process::Command::new("osascript").args(["-e", "on run argv", "-e", &ask, "-e", "end run"]).args(last.and_then(Path::parent)).output()
    };
    #[cfg(windows)]
    let out = dialog(&format!("New-Object System.Windows.Forms.OpenFileDialog; $d.Title = '{note}'; $d.Filter = '*.db.zst|*.db.zst'; if ($env:NUTTLE_AT) {{ $f = Get-Item -LiteralPath $env:NUTTLE_AT; $d.InitialDirectory = $f.DirectoryName; $d.FileName = $f.Name }}"), "FileName", last);
    #[cfg(not(any(target_os = "macos", windows)))]
    let out: std::io::Result<std::process::Output> = Err(std::io::Error::other(note));
    let p = String::from_utf8_lossy(&out.map_err(|e| format!("无法打开选择框：{e}"))?.stdout).trim().to_string();
    Ok((!p.is_empty()).then_some(p))
}

/// Windows 的系统选择框：make 建好 $d（at 在环境变量 NUTTLE_AT 里），确定后把它的 field 写到标准输出
#[cfg(windows)]
fn dialog(make: &str, field: &str, at: Option<&Path>) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    let ps = format!("Add-Type -AssemblyName System.Windows.Forms; $d = {make}; if ($d.ShowDialog((New-Object System.Windows.Forms.Form -Property @{{TopMost=$true}})) -eq 'OK') {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8; $d.{field} }}");
    std::process::Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &ps]).env("NUTTLE_AT", at.unwrap_or(Path::new(""))).creation_flags(0x0800_0000).output()
}

/// 在主线程弹 NSOpenPanel 等它关掉（调用方在 spawn_blocking 里，阻塞等没关系）。应用在前台时面板直接拿到键盘焦点；
/// osascript 起的窗口抢不到焦点，要先点一下，Esc 还会落到设置弹窗上
#[cfg(all(target_os = "macos", feature = "gui"))]
fn mac_panel(app: &tauri::AppHandle, note: &str, ok: &str) -> Result<Option<String>, String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::NSString;
    let (tx, rx) = std::sync::mpsc::channel();
    let (note, ok) = (note.to_string(), ok.to_string());
    app.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let p = NSOpenPanel::openPanel(mtm);
        p.setCanChooseDirectories(true);
        p.setCanChooseFiles(false);
        p.setAllowsMultipleSelection(false);
        p.setMessage(Some(&NSString::from_str(&note)));
        p.setPrompt(Some(&NSString::from_str(&ok)));
        let path = if p.runModal() == NSModalResponseOK { p.URL().and_then(|u| u.path()).map(|s| s.to_string()) } else { None };
        let _ = tx.send(path);
    })
    .map_err(|e| format!("无法打开选择框：{e}"))?;
    // 没送回来（不在主线程）按打不开处理，页面改为手填
    let p = rx.recv().map_err(|_| "无法打开选择框".to_string())?;
    Ok(p.map(|p| p.trim_end_matches('/').to_string()).filter(|p| !p.is_empty()))
}

/// 跳过的目录：隐藏的、依赖与编译产物、系统回收站、应用数据（选了用户目录时 AppData / Library 里的配置可能带令牌）
fn skip_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with(['.', '~']) || lower.ends_with(".tmp") || lower.ends_with(".part") || lower.ends_with(".crdownload")
}

fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "node_modules" | "target" | "__pycache__" | "$RECYCLE.BIN" | "System Volume Information" | "AppData" | "Library")
}

/// Windows 上带「隐藏」或「系统」属性的目录也跳过
#[cfg(windows)]
fn hidden_attr(e: &walkdir::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    e.metadata().is_ok_and(|m| m.file_attributes() & 0x6 != 0)
}
#[cfg(not(windows))]
fn hidden_attr(_: &walkdir::DirEntry) -> bool {
    false
}

/// 文本：UTF-8，不是就按 GBK（国内 Windows 上的 txt / csv 多是 GBK）
fn decode(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
        Err(_) => encoding_rs::GBK.decode(b).0.into_owned(),
    }
}

/// Office 文件里的 XML 取文字：text 标签里的文字，para 标签结束换行，tab 标签是制表符
fn xml_text(xml: &[u8], text: &str, para: &str, tab: &str) -> String {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_reader(xml);
    let (mut out, mut buf, mut inside) = (String::new(), vec![], false);
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.local_name().as_ref() == text => inside = true,
            Ok(Event::End(e)) if e.local_name().as_ref() == text => inside = false,
            Ok(Event::End(e)) if e.local_name().as_ref() == para => out.push('\n'),
            Ok(Event::Empty(e)) if e.local_name().as_ref() == tab => out.push('\t'),
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "br" => out.push('\n'),
            Ok(Event::Text(t)) if inside => out += &t.xml10_content(),
            Ok(Event::GeneralRef(g)) if inside => out += &entity(&g),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn entity(g: &quick_xml::events::BytesRef) -> String {
    if let Ok(Some(c)) = g.resolve_char_ref() {
        return c.to_string();
    }
    match g.as_ref() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => "",
    }
    .to_string()
}

/// 一个 zip 条目最多解压多少（几十万行的 xlsx 解压出几百 MB，整机卡住）；截断的 XML 照样能取到前面的文字
const ENTRY_MAX: u64 = 64 * 1024 * 1024;

fn zip_entry(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let f = z.by_name(name).ok()?;
    let mut v = vec![];
    f.take(ENTRY_MAX).read_to_end(&mut v).ok()?;
    Some(v)
}

/// 拼文字时够了就停（TEXT_MAX 是字数，按最坏每字 4 字节算）
fn enough(s: &str) -> bool {
    s.len() > TEXT_MAX * 4
}

/// 按编号排好的 zip 条目（slide1, slide2, …, slide10）
fn numbered(z: &zip::ZipArchive<std::fs::File>, prefix: &str) -> Vec<String> {
    let mut v: Vec<(u32, String)> = z
        .file_names()
        .filter_map(|n| n.strip_prefix(prefix)?.strip_suffix(".xml")?.parse().ok().map(|i| (i, n.to_string())))
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

/// 共享字符串：每个 <si> 一条（原来先拼成文字再按行切，单元格里有换行时后面全部错位）
fn shared_strings(x: &[u8]) -> Vec<String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_reader(x);
    let (mut out, mut buf, mut cur, mut inside) = (vec![], vec![], String::new(), false);
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "si" => cur.clear(),
            Ok(Event::End(e)) if e.local_name().as_ref() == "si" => out.push(std::mem::take(&mut cur)),
            Ok(Event::Start(e)) if e.local_name().as_ref() == "t" => inside = true,
            Ok(Event::End(e)) if e.local_name().as_ref() == "t" => inside = false,
            Ok(Event::Text(t)) if inside => cur += &t.xml10_content(),
            Ok(Event::GeneralRef(g)) if inside => cur += &entity(&g),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// 表格：共享字符串 + 每个工作表一行一行，单元格用制表符隔开
fn xlsx(z: &mut zip::ZipArchive<std::fs::File>) -> String {
    use quick_xml::events::Event;
    let shared = zip_entry(z, "xl/sharedStrings.xml").map(|x| shared_strings(&x)).unwrap_or_default();
    let mut out = String::new();
    for sheet in numbered(z, "xl/worksheets/sheet") {
        if enough(&out) {
            break;
        }
        let Some(x) = zip_entry(z, &sheet) else { continue };
        let mut r = quick_xml::Reader::from_reader(x.as_slice());
        let (mut buf, mut kind, mut val, mut inv, mut row) = (vec![], String::new(), String::new(), false, Vec::<String>::new());
        loop {
            match r.read_event_into(&mut buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "c" => {
                    kind = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == "t").map(|a| a.value.to_string()).unwrap_or_default();
                    val.clear();
                }
                Ok(Event::Start(e)) if matches!(e.local_name().as_ref(), "v" | "t") => inv = true,
                Ok(Event::End(e)) if matches!(e.local_name().as_ref(), "v" | "t") => inv = false,
                Ok(Event::Text(t)) if inv => val += &t.xml10_content(),
                Ok(Event::GeneralRef(g)) if inv => val += &entity(&g),
                Ok(Event::End(e)) if e.local_name().as_ref() == "c" => {
                    row.push(if kind == "s" { val.trim().parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default() } else { val.clone() });
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == "row" => {
                    while row.last().is_some_and(String::is_empty) {
                        row.pop();
                    }
                    if !row.is_empty() {
                        out += &row.join("\t");
                        out.push('\n');
                    }
                    row.clear();
                    if enough(&out) {
                        break;
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
        out.push('\n');
    }
    out
}

/// 去掉 HTML 标签与脚本 / 样式（够用来搜索与给 AI 读）
fn html_text(s: &str) -> String {
    let mut out = String::new();
    // 只转 ASCII 小写：字节下标与原串一致（to_lowercase 会把 İ 变长，切到字符中间 panic）
    let low = s.to_ascii_lowercase();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with('<') {
            let end = ["script", "style"].iter().find(|t| low[i + 1..].starts_with(*t)).and_then(|t| low[i..].find(&format!("</{t}")).map(|j| i + j));
            let from = end.unwrap_or(i);
            match s[from..].find('>') {
                Some(j) => {
                    i = from + j + 1;
                    out.push(' ');
                }
                None => break,
            }
        } else {
            let c = s[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    out.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

/// 文件 → 正文文字；状态：ok / unsupported（不认识的类型）/ too_large / failed
pub fn extract(path: &Path) -> (String, &'static str) {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let plain = ["txt", "md", "markdown", "csv", "tsv", "json", "log", "yaml", "yml", "xml", "srt", "vtt", "ini", "conf"];
    let office = ["docx", "pptx", "xlsx"];
    if !plain.contains(&ext.as_str()) && !office.contains(&ext.as_str()) && !["html", "htm", "pdf"].contains(&ext.as_str()) {
        return (String::new(), "unsupported");
    }
    if size > READ_MAX {
        return (String::new(), "too_large");
    }
    let text = if ext == "pdf" {
        match pdf_text(path) {
            // 扫描件没有文字层：读得开但一个字都没有，按「读不出文字」算，不做 OCR
            Some(t) if t.trim().is_empty() => return (String::new(), "unsupported"),
            t => t,
        }
    } else if office.contains(&ext.as_str()) {
        let Ok(mut z) = std::fs::File::open(path).map_err(|_| ()).and_then(|f| zip::ZipArchive::new(f).map_err(|_| ())) else { return (String::new(), "failed") };
        match ext.as_str() {
            "docx" => zip_entry(&mut z, "word/document.xml").map(|x| xml_text(&x, "t", "p", "tab")),
            "pptx" => {
                let mut out = String::new();
                for n in numbered(&z, "ppt/slides/slide") {
                    if enough(&out) {
                        break;
                    }
                    if let Some(x) = zip_entry(&mut z, &n) {
                        out += &(xml_text(&x, "t", "p", "tab") + "\n");
                    }
                }
                Some(out)
            }
            _ => Some(xlsx(&mut z)),
        }
    } else {
        std::fs::read(path).ok().map(|b| decode(&b)).map(|s| if ext.starts_with("htm") { html_text(&s) } else { s })
    };
    match text {
        Some(t) => {
            let t = t.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
            (if t.chars().count() > TEXT_MAX { t.chars().take(TEXT_MAX).collect::<String>() + "…" } else { t }, "ok")
        }
        None => (String::new(), "failed"),
    }
}

/// PDF 的文字层。pdf-extract 遇到用预置 CMap（如 UniGB-UCS2-H，ReportLab 一类）的中文 PDF 会 panic（Mac 实测）：接住当读失败。
/// 出来的「一 方 月 日」常是康熙部首兼容字（U+2F00 段，「第⼀条」），这些字还原成普通汉字，不然搜「第一条」搜不到
fn pdf_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf_extract::extract_text_from_mem(&bytes))) {
        // 只还原部首段（U+2E80–U+2FDF）；整段 NFKC 会把中文标点「，：」改成英文的
        Ok(Ok(t)) => Some(radicals(&t)),
        Ok(Err(e)) => {
            crate::elog!("[nuttle] PDF 读不出：{}：{e}", path.display());
            None
        }
        Err(_) => {
            crate::elog!("[nuttle] PDF 读的时候出错（这种 PDF 暂不支持）：{}", path.display());
            None
        }
    }
}

/// 康熙部首、部首补充段的字换成普通汉字（NFKC），别的字不动
fn radicals(t: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    t.chars().flat_map(|c| if ('\u{2E80}'..='\u{2FDF}').contains(&c) { c.nfkc().collect::<Vec<_>>() } else { vec![c] }).collect()
}

fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

fn id_of(path: &str) -> String {
    format!("{:x}", Sha256::digest(path.as_bytes()))[..24].to_string()
}

/// 已收的文件：id → (修改时间, 大小)，没变的不再读
fn known(db: &Connection) -> HashMap<String, (i64, i64)> {
    // 读失败的（正在保存、被占用）不算已收：下一轮再读
    let Ok(mut st) = db.prepare("SELECT id, json_extract(data, '$.mtime'), json_extract(data, '$.size') FROM entities WHERE platform = 'files' AND kind = 'file' AND json_extract(data, '$.text_state') <> 'failed'") else { return HashMap::new() };
    st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get::<_, Option<i64>>(2)?.unwrap_or(0)))))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// 扫一遍选的文件夹，新的、改过的读出来入库。阻塞（读盘），在阻塞线程里调。返回 {at, files, new} 或 {at, error}
pub fn scan(app: &Shared) -> Value {
    let Some(_lease) = scan_lock() else {
        return json!({"at":now(),"error":"已有扫描在进行中 / A scan is already in progress"});
    };
    scan_selected(app, None)
}

// A removal and any automatic or manual scan must not interleave.
pub(crate) fn scan_lock() -> Option<std::sync::MutexGuard<'static, ()>> {
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    match ACTIVE.try_lock() {
        Ok(lease) => Some(lease),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

// Caller holds scan_lock. Limit remote credential reads to the selected roots.
pub(crate) fn scan_selected(app: &Shared, selected: Option<&str>) -> Value {
    let (mut cfg, seen) = {
        let db = app.db();
        (config(&db), known(&db))
    };
    let roots = cfg["roots"].clone();
    let allowed = |key: &str| {
        selected.is_none_or(|id|key == id) && roots[key]["paused"] != true
    };
    let folders: Vec<_> = cfg["folders"].as_array().into_iter().flatten()
        .filter_map(Value::as_str).filter(|f|allowed(f)).map(PathBuf::from).collect();
    if let Some(list) = cfg["webdav"].as_array_mut() {
        list.retain(|w| w["url"].as_str().is_some_and(allowed));
    }
    let mut unchanged = 0;
    let mut truncated = false;
    let mut failed = 0;
    let (mut total, mut fresh, mut missing) = (0, 0, vec![]);
    let mut batch: Vec<Value> = vec![];
    let mut flush = |batch: &mut Vec<Value>| {
        if batch.is_empty() {
            return;
        }
        let body = json!({ "files": batch }).to_string();
        if let Err(e) = store::ingest_batch(&app.db(), &[json!({ "url": URL, "source": "files", "ts": now(), "body": body })]) {
            crate::elog!("[nuttle] 文件没收进来：{e}");
            failed += batch.len();
        }
        batch.clear();
    };
    'roots: for root in &folders {
        if !root.is_dir() {
            missing.push(root.display().to_string());
            continue;
        }
        let key = root.to_string_lossy();
        let depth = if roots[key.as_ref()]["deep"] == false { 1 } else { usize::MAX };
        let walk = walkdir::WalkDir::new(root).follow_links(false).max_depth(depth).into_iter()
            .filter_entry(|e| e.depth() == 0 || !(hidden_attr(e) || e.file_type().is_dir() && skip_dir(&e.file_name().to_string_lossy())));
        let mut visited = 0;
        for entry in walk {
            let e = match entry {
                Ok(e) => e,
                Err(_) => { missing.push(key.to_string()); continue; }
            };
            if !e.file_type().is_file() || skip_file(&e.file_name().to_string_lossy()) { continue; }
            if visited >= WALK_MAX {
                truncated = true;
                break;
            }
            visited += 1;
            total += 1;
            let Ok(meta) = e.metadata() else { missing.push(key.to_string()); continue };
            let path = e.path().to_string_lossy().to_string();
            let id = id_of(&path);
            let (mt, size) = (mtime(&meta), meta.len() as i64);
            if seen.get(&id) == Some(&(mt, size)) {
                unchanged += 1;
                continue;
            }
            if fresh >= PER_SCAN {
                truncated = true;
                break 'roots;
            }
            fresh += 1;
            let (text, state) = extract(e.path());
            let name = e.file_name().to_string_lossy().to_string();
            batch.push(json!({
                "id": id, "name": name, "path": path, "folder": root.display().to_string(),
                "rel": e.path().strip_prefix(root).map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                "ext": e.path().extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase(),
                "size": size, "mtime": mt, "text": text, "text_state": state,
            }));
            if batch.len() >= 20 {
                flush(&mut batch);
            }
        }
    }
    // WebDAV：逐台列文件，变了的、能读的下载到临时文件取正文、读完删
    // 先取设置、放掉库锁，再去系统凭据管理器读密码（macOS 钥匙串弹窗等用户点时不占着全局库锁）
    let servers = crate::webdav::servers(&cfg);
    if !servers.is_empty() && fresh < PER_SCAN {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let tmp = app.data.join("tmp");
            std::fs::create_dir_all(&tmp).ok();
            'servers: for s in &servers {
                let list = match rt.block_on(crate::webdav::walk(s, |name| roots[s.url.as_str()]["deep"] == false || skip_dir(name))) {
                    Ok(l) => l,
                    Err(e) => {
                        missing.push(e);
                        continue;
                    }
                };
                for it in list {
                    let (rel, name) = crate::webdav::names(&s.url, &it.href);
                    if skip_file(&name) || (roots[s.url.as_str()]["deep"] == false && rel.trim_matches('/').contains('/')) { continue; }
                    total += 1;
                    let id = id_of(&it.href);
                    if seen.get(&id) == Some(&(it.mtime, it.size)) {
                        unchanged += 1;
                        continue;
                    }
                    if fresh >= PER_SCAN {
                        truncated = true;
                        break 'servers;
                    }
                    fresh += 1;
                    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
                    let (text, state) = if !readable(&ext) {
                        (String::new(), "unsupported")
                    } else if it.size as u64 > READ_MAX {
                        (String::new(), "too_large")
                    } else {
                        let f = tmp.join(format!("webdav-{}.{ext}", &id[..12]));
                        let r = match rt.block_on(crate::webdav::fetch(s, &it.href, &f)) {
                            Ok(()) => extract(&f),
                            Err(e) => {
                                crate::elog!("[nuttle] WebDAV 文件没下下来 {name}：{e}");
                                (String::new(), "failed")
                            }
                        };
                        std::fs::remove_file(&f).ok();
                        r
                    };
                    batch.push(json!({
                        "id": id, "name": name, "path": crate::webdav::pct_decode(&it.href), "folder": s.url, "rel": rel, "ext": ext,
                        "size": it.size, "mtime": it.mtime, "text": text, "text_state": state,
                    }));
                    if batch.len() >= 20 {
                        flush(&mut batch);
                    }
                }
            }
        }
    }
    flush(&mut batch);
    let denied = missing.len();
    let mut r = json!({"at":now(), "files":total,"new":fresh-failed, "skipped":unchanged,
        "denied":denied,"failed":failed, "limited":truncated});
    if failed>0 {
        r["error"]=json!("部分文件未能建立索引");
    } else if denied>0 {
        missing.dedup();
        r["error"]=json!(format!("部分来源不可访问：{}",missing.iter().take(3).cloned().collect::<Vec<_>>().join("、")));
    }
    let _ = put(&app.db(), |v| {
        let mut l = r.clone();
        store::keep_since(&v["last_scan"], &mut l);
        v["last_scan"] = l;
        if let Some(key) = selected {
            let meta = &mut v["roots"][key];
            meta["last"] = r.clone();
            meta["scans"] = json!(meta["scans"].as_u64().unwrap_or(0).saturating_add(1));
        }
    });
    r
}

/// 后台：开着就每 10 分钟扫一次
pub async fn run(app: Shared) {
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        let a = app.clone();
        if store::with_db(&app, enabled).await {
            let r = match tokio::task::spawn_blocking(move || scan(&a)).await {
                Ok(r) => r,
                Err(e) => {
                    crate::elog!("[nuttle] 文件夹扫描中断：{e}");
                    Value::Null
                }
            };
            if r["new"].as_i64().unwrap_or(0) > 0 || r["error"].is_string() {
                crate::slog!("[nuttle] 文件夹：{r}");
            }
        }
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn office(path: &Path, files: &[(&str, &str)]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, body) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn extracts_text_from_common_files() {
        let dir = std::env::temp_dir().join(format!("nuttle-files-x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _rm = store::TempDir(dir.clone());
        let p = |n: &str| dir.join(n);
        std::fs::write(p("a.md"), "# 标题\n正文").unwrap();
        std::fs::write(p("b.txt"), encoding_rs::GBK.encode("国标编码的文字").0).unwrap();
        std::fs::write(p("c.html"), "<html><style>x{}</style><body><p>你好&amp;世界</p><script>alert(1)</script></body></html>").unwrap();
        office(&p("d.docx"), &[("word/document.xml", r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>第一段</w:t></w:r><w:r><w:tab/><w:t>A&amp;B</w:t></w:r></w:p><w:p><w:r><w:t>第二段</w:t></w:r></w:p></w:body></w:document>"#)]);
        office(&p("e.pptx"), &[("ppt/slides/slide2.xml", r#"<p:sld xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>第二页</a:t></a:r></a:p></p:sld>"#), ("ppt/slides/slide1.xml", r#"<p:sld xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>第一页</a:t></a:r></a:p></p:sld>"#)]);
        office(&p("f.xlsx"), &[("xl/sharedStrings.xml", r#"<sst><si><t>名称</t></si><si><t>报价</t></si></sst>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row><c t="s"><v>0</v></c><c t="s"><v>1</v></c></row><row><c t="inlineStr"><is><t>沙发</t></is></c><c><v>3200</v></c></row></sheetData></worksheet>"#)]);
        std::fs::write(p("g.png"), [0u8; 4]).unwrap();
        std::fs::write(p("h.docx"), "不是 zip").unwrap();
        assert_eq!(extract(&p("a.md")), ("# 标题\n正文".into(), "ok"));
        assert_eq!(extract(&p("b.txt")).0, "国标编码的文字");
        let h = extract(&p("c.html")).0;
        assert!(h.contains("你好&世界") && !h.contains("alert") && !h.contains("x{}"), "{h}");
        assert_eq!(extract(&p("d.docx")).0, "第一段\tA&B\n第二段");
        assert_eq!(extract(&p("e.pptx")).0, "第一页\n\n第二页");
        assert_eq!(extract(&p("f.xlsx")).0, "名称\t报价\n沙发\t3200");
        // 单元格里有换行（Alt+Enter）：后面的单元格不错位；İ 小写后变长也不 panic
        let mut xs = vec![];
        office(&p("g.xlsx"), &[("xl/sharedStrings.xml", r#"<sst><si><t>第一行
第二行</t></si><si><r><t>富</t></r><r><t>文本</t></r></si></sst>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row><c t="s"><v>0</v></c><c t="s"><v>1</v></c></row></sheetData></worksheet>"#)]);
        xs.push(extract(&p("g.xlsx")).0);
        assert_eq!(xs[0], "第一行\n第二行\t富文本");
        std::fs::write(p("i.html"), "<p>İstanbul</p><SCRIPT>x</SCRIPT><p>ok</p>").unwrap();
        assert!(extract(&p("i.html")).0.contains("ok"));
        assert_eq!(extract(&p("g.png")).1, "unsupported");
        assert_eq!(extract(&p("h.docx")).1, "failed");
    }

    #[test]
    fn scans_folders_incrementally() {
        let dir = std::env::temp_dir().join(format!("nuttle-files-s-{}", std::process::id()));
        let docs = dir.join("docs");
        std::fs::create_dir_all(docs.join("sub")).unwrap();
        std::fs::create_dir_all(docs.join(".git")).unwrap();
        std::fs::create_dir_all(docs.join("node_modules")).unwrap();
        let _rm = store::TempDir(dir.clone());
        std::fs::write(docs.join("a.md"), "笔记一").unwrap();
        std::fs::write(docs.join("sub/b.txt"), "笔记二").unwrap();
        std::fs::write(docs.join(".git/c.txt"), "不该收").unwrap();
        std::fs::write(docs.join("node_modules/d.txt"), "不该收").unwrap();
        std::fs::write(docs.join("~$e.docx"), "临时文件").unwrap();
        let app = std::sync::Arc::new(store::open(dir.join("data")).unwrap());
        assert!(save_checked(&app, &json!({ "folders": ["relative/path"] })).is_err(), "要绝对路径");
        let c = save_checked(&app, &json!({ "folders": [docs.to_string_lossy()] })).unwrap();
        assert_eq!(c["on"], true, "选了第一个文件夹就打开");
        assert!(enabled(&app.db()));
        let r = scan(&app);
        assert_eq!((r["files"].as_i64(), r["new"].as_i64()), (Some(2), Some(2)), "{r}");
        let rows = store::count(&app.db(), "SELECT COUNT(*) FROM entities WHERE platform = 'files' AND kind = 'file'", []).unwrap();
        assert_eq!(rows, 2);
        let d: String = app.db().query_row("SELECT data FROM entities WHERE platform = 'files' AND json_extract(data, '$.title') = 'b.txt'", [], |r| r.get(0)).unwrap();
        let d: Value = serde_json::from_str(&d).unwrap();
        assert_eq!((d["content"].as_str(), d["rel"].as_str()), (Some("笔记二"), Some(if cfg!(windows) { "sub\\b.txt" } else { "sub/b.txt" })));
        // 没变的不再读；改了的重收
        assert_eq!(scan(&app)["new"], 0);
        std::fs::write(docs.join("a.md"), "笔记一（改）").unwrap();
        let t = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(docs.join("a.md")).unwrap().set_modified(t).unwrap();
        assert_eq!(scan(&app)["new"], 1);
        // 文件夹不在了：报出来，已收的保留
        save_checked(&app, &json!({ "folders": [] })).unwrap();
        put(&app.db(), |v| v["folders"] = json!([dir.join("gone").to_string_lossy()])).unwrap();
        assert_eq!(scan(&app)["error"], format!("部分来源不可访问：{}", dir.join("gone").display()));
        assert_eq!(store::count(&app.db(), "SELECT COUNT(*) FROM entities WHERE platform = 'files'", []).unwrap(), 2);
    }

    #[test]
    fn pdf_kangxi_radicals_become_normal_hanzi() {
        assert_eq!(radicals("第\u{2F00}条，\u{2F45}\u{2F49}"), "第一条，方月", "部首字还原，中文标点不动");
        let (t, st) = extract(std::path::Path::new("没有这个文件.pdf"));
        assert_eq!((t.as_str(), st), ("", "failed"));
        assert!(readable("pdf"));
    }
}
