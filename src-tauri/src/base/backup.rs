//! 主库备份：每周一次，边读边压缩写进用户选的文件夹；写完解回来核对过，才删旧的。
//! 内容取自一条只读连接的一个读事务（sqlite_dbpage，编译开关在 desktop/.cargo/config.toml）：应用照常写，
//! 备份停在同一刻；不用先拷一份出来，不另占空间。实测 3.67 GB 的库压成 0.20 GB。
//! 恢复：解开放在主库旁边，重启后开库之前换上（store::open 调 swap）；原来的库改名留着，能换回。

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::store::{self, now, App, Shared, DB_FILE};

const EXT: &str = ".db.zst";
/// 解好了、等下次启动换上的那份
const READY: &str = "nuttle.db.restored";
/// 恢复之前的主库
const BEFORE: &str = "nuttle-before-restore-";
/// 最近一份好备份的完整路径。主库坏到打不开时读不到设置，靠它把选择框停在那一份上
const LAST: &str = "nuttle-last-backup.txt";
const WEEK: i64 = 7 * 86400;
/// 往回找重复的范围：2 的 27 次方 = 128 MB，解压工具默认认到这么大。同一份库不开是 10.2%，开了 5.5%
const WINDOW: u32 = 27;

/// 选了恢复、但没换上：原因
static UNDONE: OnceLock<&str> = OnceLock::new();

/// 正在做哪一步、百分之几；备份和恢复同时只做一件
static BUSY: Mutex<Option<(&'static str, u64)>> = Mutex::new(None);

fn busy() -> std::sync::MutexGuard<'static, Option<(&'static str, u64)>> {
    BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

fn step(what: &'static str, done: u64, all: u64) {
    *busy() = Some((what, (done * 100 / all.max(1)).min(100)));
}

/// 占住「正在做」，离开时放开
struct Busy;

impl Busy {
    fn start(what: &'static str) -> Result<Busy, String> {
        let mut b = busy();
        if b.is_some() {
            return Err("正在备份或恢复，请稍候".into());
        }
        *b = Some((what, 0));
        Ok(Busy)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        *busy() = None;
    }
}

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn config(db: &Connection) -> Value {
    serde_json::from_str(&store::setting(db, "backup", "{}")).unwrap_or_else(|_| json!({}))
}

fn put(db: &Connection, f: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut c = config(db);
    f(&mut c);
    store::set_setting(db, "backup", &c.to_string()).map_err(s)
}

fn dir(c: &Value) -> Option<PathBuf> {
    c["dir"].as_str().filter(|d| !d.is_empty()).map(PathBuf::from)
}

fn keep(c: &Value) -> u64 {
    c["keep"].as_u64().unwrap_or(1).max(1)
}

fn short(b: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(b))[..3].to_string()
}

/// 这台电脑（3 位）。不存在库里，备份恢复到别的电脑上不会跟过去
fn here() -> String {
    #[cfg(target_os = "macos")]
    let id = unsafe {
        extern "C" {
            fn gethostuuid(id: *mut u8, wait: *const i64) -> i32;
        }
        let mut b = [0u8; 16];
        gethostuuid(b.as_mut_ptr(), [0i64; 2].as_ptr());
        b
    };
    #[cfg(not(target_os = "macos"))]
    let id = std::env::var("COMPUTERNAME").or_else(|_| std::fs::read_to_string("/etc/machine-id")).unwrap_or_default();
    short(id)
}

/// 文件名里的编号：电脑 3 位 + 安装 3 位，都对上才是自己的。几台电脑备到同一个文件夹、或重装后选了原来的文件夹，都只删自己的旧份
fn tag(db: &Connection) -> String {
    here() + &short(crate::feedback::install_id(db))
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

fn time(t: &str) -> Option<i64> {
    Some(chrono::NaiveDateTime::parse_from_str(t, "%Y%m%d-%H%M%S").ok()?.and_local_timezone(chrono::Local).earliest()?.timestamp())
}

/// nuttle-<本机编号>-20261224-142732.db.zst → (编号, 时间)。列清单、删旧的都只认这个名字
fn parse(name: &str) -> Option<(&str, i64)> {
    let (tag, t) = name.strip_prefix("nuttle-")?.strip_suffix(EXT)?.split_once('-')?;
    Some((tag, time(t)?))
}

/// 文件夹里的备份，新的在前。own 自己的；away 别的电脑的
fn copies(dir: &Path, tag: &str) -> Vec<Value> {
    let mut v: Vec<Value> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let (t, at) = parse(&name)?;
        let (own, away) = (t == tag, away(&name));
        Some(json!({ "name": name, "at": at, "bytes": e.metadata().ok()?.len(), "db": content(&e.path()), "own": own, "away": away }))
    }).collect();
    v.sort_by_key(|c| std::cmp::Reverse(c["at"].as_i64()));
    v
}

fn away(name: &str) -> bool {
    parse(name).is_some_and(|(t, _)| !t.starts_with(&here()))
}

/// 解开后多少字节（写在压缩文件开头）
fn content(from: &Path) -> Option<u64> {
    let mut head = vec![];
    File::open(from).ok()?.take(18).read_to_end(&mut head).ok()?;
    zstd::zstd_safe::get_frame_content_size(&head).ok().flatten()
}

/// 恢复之前的主库，放在数据目录里
fn before(data: &Path) -> Vec<Value> {
    std::fs::read_dir(data).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let at = time(name.strip_prefix(BEFORE)?.strip_suffix(".db")?)?;
        Some(json!({ "name": name, "at": at, "bytes": e.metadata().ok()?.len(), "before": true }))
    }).collect()
}

fn pages(db: &Connection) -> Result<(u64, u64), String> {
    let n = |k: &str| db.query_row(&format!("PRAGMA {k}"), [], |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(s);
    Ok((n("page_size")?, n("page_count")?))
}

fn encoder<W: Write>(w: W, size: u64) -> std::io::Result<zstd::Encoder<'static, W>> {
    let mut z = zstd::Encoder::new(w, 3)?;
    z.set_pledged_src_size(Some(size))?;
    z.include_checksum(true)?;
    z.long_distance_matching(true)?;
    z.window_log(WINDOW)?;
    Ok(z)
}

/// 只数写了多少
struct Count(u64);

impl Write for Count {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 += b.len() as u64;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 还没有备份时估一下压完剩几成：均匀抽 8 段、每段 16 MB 压一遍，小库就是整份
fn sample(db: &Connection) -> Result<f64, String> {
    let (size, all) = pages(db)?;
    let gap = all.div_ceil(8).max(1);
    let seg = gap.min((16 << 20) / size);
    let ids: Vec<u64> = (0..8).flat_map(|i| (i * gap + 1)..=(i * gap + seg)).filter(|p| *p <= all).collect();
    let total = ids.len() as u64 * size;
    let mut z = encoder(Count(0), total).map_err(s)?;
    let mut st = db.prepare("SELECT data FROM sqlite_dbpage WHERE pgno=?1").map_err(s)?;
    for p in ids {
        st.query_row([p as i64], |r| Ok(z.write_all(r.get_ref(0)?.as_blob()?))).map_err(s)?.map_err(s)?;
    }
    Ok(z.finish().map_err(s)?.0 as f64 / total.max(1) as f64)
}

/// 每份大约多大。有本机的备份就按最近那份的比例算，没有就抽样，抽一次管一周
fn estimate(app: &App, c: &Value, list: &[Value]) -> Result<u64, String> {
    let db = app.reader().map_err(s)?;
    let (size, all) = pages(&db)?;
    let known = list.iter().filter(|c| c["own"] == true).find_map(|c| Some(c["bytes"].as_f64()? / c["db"].as_f64()?));
    let old = c["ratio"][0].as_f64().filter(|_| (now() - c["ratio"][1].as_i64().unwrap_or(0)).abs() < WEEK);
    let r = match known.or(old) {
        Some(r) => r,
        None => {
            let r = sample(&db)?;
            put(&app.db(), |c| c["ratio"] = json!([r, now()]))?;
            r
        }
    };
    Ok(((size * all) as f64 * r) as u64)
}

/// 和主库在不在同一个盘（同盘坏了会一起丢）
fn same_disk(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let d = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").chars().next().map(|c| c.to_ascii_uppercase());
        d(a) == d(b)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if a.dev() == b.dev())
    }
}

/// 设置页：开关、位置、份数、每份预计多大、上次结果、正在做的一步、已有的备份
pub fn view(app: &App) -> Result<Value, String> {
    let (c, tag) = {
        let db = app.db();
        (config(&db), tag(&db))
    };
    let dir = dir(&c);
    let old = dir.as_deref().map(|d| copies(d, &tag)).unwrap_or_default();
    let est = estimate(app, &c, &old)?;
    let mut list = before(&app.data); // 恢复前的主库占地方，排最前
    list.extend(old);
    let run = *busy();
    Ok(json!({ "on": c["on"] == true, "dir": c["dir"], "keep": keep(&c), "est": est, "last": c["last"], "list": list,
        "run": run.map(|(k, p)| json!({ "k": k, "p": p })),
        "free": dir.as_deref().filter(|d| d.is_dir()).map(crate::xhs_album::free).filter(|n| *n < u64::MAX),
        "same": dir.as_deref().is_some_and(|d| same_disk(d, &app.data)) }))
}

fn stale(c: &Value, now: i64) -> bool {
    (now - c["ok"].as_i64().unwrap_or(0)).abs() >= WEEK
}

/// 到点没有：满一周，等没人用电脑时备；等了两天还没等到就照备。失败后隔 6 小时再试
fn due(c: &Value, now: i64, idle: u64) -> bool {
    c["on"] == true && stale(c, now) && (now - c["last"]["at"].as_i64().unwrap_or(0)).abs() >= 6 * 3600
        && (idle >= 600 || now - c["ok"].as_i64().unwrap_or(0) >= WEEK + 2 * 86400)
}

/// {on?, dir?, keep?}。刚打开或刚换位置、一周内又没备过的，马上备一份
pub fn save(app: &Shared, b: &Value) -> Result<(), String> {
    let d = b["dir"].as_str().map(str::trim);
    // 先看文件夹再拿库锁：网络盘醒过来要几秒
    if let Some(d) = d.filter(|d| !Path::new(d).is_absolute() || !Path::new(d).is_dir()) {
        return Err(format!("不是存在的文件夹：{d}"));
    }
    let c = {
        let db = app.db();
        let mut c = config(&db);
        if let Some(d) = d.filter(|d| c["dir"] != *d) {
            c["dir"] = json!(d);
            c["ok"] = json!(0); // 新位置还没有备份
            c["last"] = Value::Null;
        }
        if let Some(n) = b["keep"].as_u64().filter(|n| [1, 2, 4, 8].contains(n)) {
            c["keep"] = json!(n);
        }
        if let Some(on) = b["on"].as_bool() {
            if on && dir(&c).is_none() {
                return Err("请先选择备份文件夹".into());
            }
            c["on"] = json!(on);
        }
        store::set_setting(&db, "backup", &c.to_string()).map_err(s)?;
        c
    };
    if c["on"] == true && b["keep"].is_null() && stale(&c, now()) && busy().is_none() {
        start(app)?;
    }
    Ok(())
}

/// 在后台备一份
pub fn start(app: &Shared) -> Result<(), String> {
    let (one, a) = (Busy::start("check")?, app.clone());
    std::thread::spawn(move || run(&a, one));
    Ok(())
}

pub async fn schedule(app: Shared) {
    if crate::demo::on() {
        return;
    }
    loop {
        tokio::time::sleep(Duration::from_secs(600)).await;
        let c = store::with_db(&app, |db| config(db)).await;
        if due(&c, now(), idle()) {
            if let Err(e) = start(&app) {
                crate::elog!("[nuttle] 主库备份：{e}");
            }
        }
    }
}

/// 一直备不成的、恢复没换上的，进顶栏
pub fn down(db: &Connection) -> Vec<Value> {
    let c = config(db);
    let stuck = (c["on"] == true).then(|| store::stuck("backup", &c["last"])).flatten();
    let undone = UNDONE.get().map(|e| json!({ "k": "restore", "err": e }));
    stuck.into_iter().chain(undone).collect()
}

/// 备一次，结果记下来
fn run(app: &App, _one: Busy) {
    let (c, tag) = {
        let db = app.db();
        (config(&db), tag(&db))
    };
    let r = dir(&c).ok_or_else(|| "请先选择备份文件夹".to_string()).and_then(|d| {
        let est = estimate(app, &c, &copies(&d, &tag))?;
        // 单开一条线程：排在别人后面跑，跑完连同优先级一起没了，记结果时不会低优先级拿着库锁
        std::thread::scope(|t| t.spawn(|| {
            step_aside();
            copy(&app.db_path, &d, &tag, keep(&c), est)
        }).join()).unwrap_or_else(|_| Err("备份意外中断".into()))
    });
    let mut last = r.unwrap_or_else(|e| {
        crate::elog!("[nuttle] 主库备份失败：{e}");
        json!({ "error": e })
    });
    last["at"] = json!(now());
    let saved = put(&app.db(), |c| {
        store::keep_since(&c["last"], &mut last);
        if last["error"].is_null() {
            c["ok"] = last["at"].clone();
        }
        c["last"] = last;
    });
    if let Err(e) = saved {
        crate::elog!("[nuttle] 主库备份的结果没记下：{e}");
    }
}

/// 查主库完好（坏库不许顶掉好备份）→ 边读边压 → 解回来核对 → 改成正式名字、删掉多出来的旧份
fn copy(db_path: &Path, dir: &Path, tag: &str, keep: u64, est: u64) -> Result<Value, String> {
    let t0 = std::time::Instant::now();
    if !dir.is_dir() {
        return Err(format!("找不到备份文件夹：{}", dir.display()));
    }
    // 上次写到一半退出留下的
    for e in std::fs::read_dir(dir).map_err(s)?.flatten() {
        if e.file_name().to_str().and_then(|n| parse(n.strip_suffix(".part")?)).is_some_and(|(t, _)| t == tag) {
            std::fs::remove_file(e.path()).map_err(s)?;
        }
    }
    let (need, left) = (est + est / 2 + (64 << 20), crate::xhs_album::free(dir));
    if left < need {
        return Err(format!("备份文件夹空间不足：需要 {} MB，剩余 {} MB", need >> 20, left >> 20));
    }
    let name = format!("nuttle-{tag}-{}{EXT}", stamp());
    let part = dir.join(format!("{name}.part"));
    let db = store::open_reader(db_path).map_err(s)?;
    db.execute_batch("BEGIN").map_err(s)?; // 从第一次读起，后面读到的都停在那一刻
    let (size, all) = pages(&db)?;
    let size = size * all;
    let state: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(s)?;
    if state != "ok" {
        return Err(format!("主库校验未通过，请重启电脑后再试；原有备份已保留。{state}"));
    }
    let r = write(&db, &part, size).and_then(|_| {
        drop(db);
        unzip(&part, std::io::sink(), "verify")
    }).and_then(|n| if n == size { std::fs::rename(&part, dir.join(&name)).map_err(s) } else { Err("备份核对不一致，原有备份保留".into()) });
    if let Err(e) = r {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Err(e) = std::fs::write(db_path.with_file_name(LAST), dir.join(&name).to_string_lossy().as_bytes()) {
        crate::elog!("[nuttle] 备份的位置没记下：{e}");
    }
    for c in copies(dir, tag).iter().filter(|c| c["own"] == true).skip(keep as usize) {
        if let Err(e) = std::fs::remove_file(dir.join(c["name"].as_str().unwrap_or(""))) {
            crate::elog!("[nuttle] 旧备份没删掉：{e}");
        }
    }
    let bytes = dir.join(&name).metadata().map_err(s)?.len();
    crate::slog!("[nuttle] 主库已备份：{} MB → {} MB，{} 秒", size >> 20, bytes >> 20, t0.elapsed().as_secs());
    Ok(json!({ "bytes": bytes, "db": size, "ms": t0.elapsed().as_millis() as u64 }))
}

fn write(db: &Connection, to: &Path, size: u64) -> Result<(), String> {
    let mut z = encoder(File::create(to).map_err(s)?, size).map_err(s)?;
    let mut st = db.prepare("SELECT data FROM sqlite_dbpage").map_err(s)?;
    let mut rows = st.query([]).map_err(s)?;
    let (mut buf, mut n) = (Vec::with_capacity(1 << 20), 0u64);
    loop {
        let row = rows.next().map_err(s)?;
        if let Some(r) = row {
            buf.extend_from_slice(r.get_ref(0).map_err(s)?.as_blob().map_err(s)?);
        }
        if row.is_none() || buf.len() >= 1 << 20 {
            z.write_all(&buf).map_err(s)?;
            n += buf.len() as u64;
            buf.clear();
            step("write", n, size);
        }
        if row.is_none() {
            break;
        }
    }
    z.finish().and_then(|f| f.sync_all()).map_err(s)
}

/// 解压到 to，返回多少字节。内容和压的时候对不上（校验码）、文件不完整都报错
fn unzip(from: &Path, mut to: impl Write, what: &'static str) -> Result<u64, String> {
    let bad = |e: std::io::Error| format!("备份文件不完整或已损坏：{e}");
    let f = File::open(from).map_err(s)?;
    let mut z = zstd::Decoder::new(&f).map_err(bad)?;
    z.window_log_max(WINDOW).map_err(s)?;
    let all = content(from).unwrap_or(0);
    let (mut buf, mut n) = (vec![0; 1 << 20], 0u64);
    loop {
        let k = z.read(&mut buf).map_err(bad)?;
        if k == 0 {
            return Ok(n);
        }
        to.write_all(&buf[..k]).map_err(s)?;
        n += k as u64;
        step(what, n, all);
    }
}

/// 解开一份备份放在主库旁边，等重启后换上。别的电脑的备份，恢复后仍用本机的安装编号 id（空 = 开库时另生成）：
/// 两台用同一个编号，设备同步会互相顶掉、收不到对方的内容，备份会互删
fn unpack(from: &Path, data: &Path, id: &str) -> Result<(), String> {
    let _one = Busy::start("restore")?;
    let (need, left) = (content(from).unwrap_or(0) + (256 << 20), crate::xhs_album::free(data));
    if left < need {
        return Err(format!("磁盘空间不足：需要 {} MB，剩余 {} MB", need >> 20, left >> 20));
    }
    let tmp = data.join("nuttle.db.restoring");
    let r = File::create(&tmp).map_err(s).and_then(|f| {
        unzip(from, &f, "restore")?;
        f.sync_all().map_err(s)
    }).and_then(|_| settle(&tmp)).and_then(|c| {
        if from.file_name().and_then(|n| n.to_str()).is_some_and(away) {
            store::set_setting(&c, "install_id", id).map_err(s)?;
            c.execute("UPDATE settings SET v=json_remove(v,'$.device') WHERE k='sync'", []).map_err(s)?; // 同步文件夹里的编号，用到时另生成
        }
        c.close().map_err(|(_, e)| s(e))
    }).and_then(|_| std::fs::rename(&tmp, data.join(READY)).map_err(s));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// 备份那一刻在跑的都算没跑完：不然恢复后会自动接着做，发过的再发一遍
fn settle(db: &Path) -> Result<Connection, String> {
    let c = Connection::open(db).map_err(s)?;
    c.execute_batch("UPDATE bot_pi_runs SET status='failed',result='囤囤鼠退出时执行未确认完成，保留检查点；不会自动重放' WHERE status='running' OR result LIKE '执行被中断%';
        UPDATE bot_tasks SET status='failed',summary='囤囤鼠退出时未完成' WHERE status IN ('queued','running');
        DELETE FROM settings WHERE k='resume_sessions'").map_err(s)?;
    Ok(c)
}

/// 把选的那份（备份，或恢复之前的主库）放好；随后重启应用，开库之前换上
pub fn restore(app: &App, name: &str) -> Result<(), String> {
    if before(&app.data).iter().any(|c| c["name"] == name) {
        return rename(&app.data.join(name), &app.data.join(READY)).map_err(s);
    }
    let (c, tag, id) = {
        let db = app.db();
        (config(&db), tag(&db), crate::feedback::install_id(&db))
    };
    let d = dir(&c).filter(|d| copies(d, &tag).iter().any(|c| c["name"] == name)).ok_or("找不到这份备份")?;
    unpack(&d.join(name), &app.data, &id)
}

/// 没换上：放好的那份收进清单，免得哪天启动时突然换上；原因进顶栏
pub fn shelve(data: &Path, why: &'static str) {
    if data.join(READY).exists() {
        let _ = UNDONE.set(why);
        if let Err(e) = rename(&data.join(READY), &data.join(format!("{BEFORE}{}.db", stamp()))) {
            crate::elog!("[nuttle] 恢复没做完，解好的那份也没收好：{e}");
        }
    }
}

/// 删掉恢复之前的主库
pub fn forget(app: &App, name: &str) -> Result<(), String> {
    if !before(&app.data).iter().any(|c| c["name"] == name) {
        return Err("找不到这份备份".into());
    }
    for x in ["", "-wal", "-shm"] {
        let p = app.data.join(format!("{name}{x}"));
        if p.exists() {
            std::fs::remove_file(p).map_err(s)?;
        }
    }
    Ok(())
}

/// 上一个进程刚退、杀毒软件正扫着时改不了名，等一会儿再试
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut r = std::fs::rename(from, to);
    for _ in 0..20 {
        if r.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
        r = std::fs::rename(from, to);
    }
    r
}

/// 恢复的最后一步，开库之前：原来的库改名留在旁边，换上解好的那份。中途断了，下次启动接着做
pub fn swap(data: &Path) -> std::io::Result<()> {
    let (ready, db) = (data.join(READY), data.join(DB_FILE));
    if !ready.exists() {
        return Ok(());
    }
    let old = data.join(format!("{BEFORE}{}.db", stamp())).to_string_lossy().into_owned();
    if db.exists() {
        // 写前日志先并进库里，留下来的就是一个完整文件；坏到打不开的，下面连日志一起挪
        if let Ok(c) = Connection::open(&db) {
            let _ = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        if let Err(e) = rename(&db, Path::new(&old)) {
            crate::elog!("[nuttle] 主库被别的程序占着，没换上备份：{e}");
            shelve(data, "主库被其他程序占用，请关闭占用它的程序后重试");
            return Ok(());
        }
    }
    // 旧日志不挪走会被当成新库的
    for x in ["-wal", "-shm"] {
        let from = data.join(format!("{DB_FILE}{x}"));
        if from.exists() {
            rename(&from, Path::new(&format!("{old}{x}")))?;
        }
    }
    rename(&ready, &db)?;
    crate::slog!("[nuttle] 主库已换成备份，原来的留在 {old}");
    Ok(())
}

fn broken(e: &(dyn std::error::Error + 'static)) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    e.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code()).is_some_and(|c| matches!(c, DatabaseCorrupt | NotADatabase))
}

/// 主库坏到打不开时设置页进不去，在这里救。true = 再开一次库。
/// 先排除「盘上是好的，只是系统缓存坏了一页」（2026-12-23 本机遇到过）；真坏了才请用户选一份备份
#[cfg(feature = "gui")]
pub fn rescue(data: &Path, e: &(dyn std::error::Error + 'static)) -> bool {
    if !broken(e) {
        return false;
    }
    crate::elog!("[nuttle] 主库打不开：{e}");
    let db = data.join(DB_FILE);
    #[cfg(windows)]
    {
        // 不经缓存打开一次（FILE_FLAG_NO_BUFFERING），没有别的程序占着时系统会丢掉这个文件的缓存
        use std::os::windows::fs::OpenOptionsExt;
        let _ = std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(&db);
    }
    if store::open_reader(&db).and_then(|c| c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))).is_ok_and(|s| s == "ok") {
        crate::slog!("[nuttle] 主库文件完好，重新打开");
        return true;
    }
    let en = !sys_locale::get_locale().is_some_and(|l| l.to_lowercase().starts_with("zh"));
    let last = std::fs::read_to_string(data.join(LAST)).ok().map(PathBuf::from).filter(|p| p.is_file());
    match crate::files::pick_backup(en, last.as_deref()).and_then(|f| f.map(|f| unpack(Path::new(&f), data, "")).transpose()) {
        Ok(f) => f.is_some(),
        Err(e) => {
            crate::elog!("[nuttle] 备份没恢复成：{e}");
            false
        }
    }
}

/// 这条线程的处理器和读写都排在别人后面
fn step_aside() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        pthread_set_qos_class_self_np(0x09, 0); // QOS_CLASS_BACKGROUND
    }
}

/// 键盘鼠标多少秒没动；Linux 上不查，当作没人用
fn idle() -> u64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{System::SystemInformation::GetTickCount, UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}};
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if GetLastInputInfo(&mut i) != 0 {
            return (GetTickCount().wrapping_sub(i.dwTime) / 1000) as u64;
        }
    }
    #[cfg(target_os = "macos")]
    unsafe {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
        }
        return CGEventSourceSecondsSinceLastEventType(0, u32::MAX) as u64;
    }
    #[cfg(not(target_os = "macos"))]
    u64::MAX
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    /// 备份时照常写；每份都是同一刻的完整内容；只留要的份数、不碰别的电脑的；坏文件不恢复；恢复后原来的库能换回
    #[test]
    fn backs_up_while_writing_and_restores() {
        let root = std::env::temp_dir().join(format!("nuttle-backup-{}", std::process::id()));
        let _rm = store::TempDir(root.clone());
        std::fs::remove_dir_all(&root).ok();
        let (data, out) = (root.join("data"), root.join("out"));
        std::fs::create_dir_all(&out).unwrap();
        let app = std::sync::Arc::new(store::open(data.clone()).unwrap());
        let add = |n: i64| {
            let body = (0..200).map(|i| format!("{}", (n * 7919 + i * 104729) % 1_000_003)).collect::<String>();
            app.db().execute("INSERT INTO raw (ts, source, host, path, url, body) VALUES (?1, 't', 'h.test', '/a', '', ?2)", rusqlite::params![n, body]).unwrap();
        };
        (0..2000).for_each(add);
        app.db().execute_batch(r#"INSERT INTO settings VALUES ('resume_sessions', '["x"]'), ('sync', '{"device":"d1","sent":7}')"#).unwrap();
        let other = out.join("nuttle-ffffff-20200101-000000.db.zst");
        std::fs::write(&other, b"x").unwrap();
        assert!(save(&app, &json!({ "on": true })).unwrap_err().contains("请先选择"));
        save(&app, &json!({ "dir": out.to_str().unwrap(), "keep": 2 })).unwrap();
        let stop = AtomicBool::new(false);
        std::thread::scope(|t| {
            t.spawn(|| (2000..).take_while(|_| !stop.load(Relaxed)).for_each(|n| { add(n); std::thread::sleep(Duration::from_millis(1)) }));
            for _ in 0..3 {
                run(&app, Busy::start("check").unwrap());
                std::thread::sleep(Duration::from_millis(1100)); // 文件名精确到秒
            }
            stop.store(true, Relaxed);
        });
        let v = view(&app).unwrap();
        assert!(v["last"]["error"].is_null() && v["run"].is_null(), "{v}");
        let list: Vec<&Value> = v["list"].as_array().unwrap().iter().filter(|c| c["own"] == true).collect();
        assert_eq!((list.len(), other.exists()), (2, true), "留两份，别的电脑的不动");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3, "没有半截文件");
        assert_eq!(std::fs::read_to_string(data.join(LAST)).unwrap(), out.join(list[0]["name"].as_str().unwrap()).to_str().unwrap());
        let (real, guess) = (list[0]["bytes"].as_f64().unwrap() / list[0]["db"].as_f64().unwrap(), sample(&app.reader().unwrap()).unwrap());
        assert!(guess > real / 2.0 && guess < real * 2.0, "估 {guess}，实际 {real}");

        let count = |db: &Connection| db.query_row("SELECT COUNT(*) FROM raw", [], |r| r.get::<_, i64>(0)).unwrap();
        let (name, all) = (list[0]["name"].as_str().unwrap().to_string(), count(&app.db()));
        let bad = out.join("bad.zst");
        let mut b = std::fs::read(out.join(&name)).unwrap();
        let mid = b.len() / 2;
        b[mid] ^= 1;
        std::fs::write(&bad, &b).unwrap();
        assert!(unpack(&bad, &data, "").is_err(), "改了一位");
        std::fs::write(&bad, &b[..mid]).unwrap();
        assert!(unpack(&bad, &data, "").is_err(), "只有半截");
        assert!(!data.join(READY).exists() && !data.join("nuttle.db.restoring").exists() && busy().is_none());
        assert!(restore(&app, "../data/nuttle.db").is_err());

        restore(&app, &name).unwrap();
        drop(app);
        let app = store::open(data.clone()).unwrap();
        let n = count(&app.db());
        assert!((2000..all).contains(&n), "备份那一刻 {n} 条，后来 {all} 条");
        assert_eq!(app.db().query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        assert_eq!(store::setting(&app.db(), "resume_sessions", "-"), "-", "备份时在跑的不接着跑");
        let old = before(&data);
        assert_eq!(old.len(), 1);
        restore(&app, old[0]["name"].as_str().unwrap()).unwrap();
        drop(app);
        let app = store::open(data.clone()).unwrap();
        assert_eq!(count(&app.db()), all, "换回来一条不少");
        forget(&app, before(&data)[0]["name"].as_str().unwrap()).unwrap();
        assert!(before(&data).is_empty());

        // 重装过：本机原来的备份恢复后接着用原来的安装编号；别的电脑的，仍用本机现在的
        let far = "nuttle-zzz000-20200102-000000.db.zst";
        std::fs::copy(out.join(&name), out.join(far)).unwrap();
        let id = |from: &str| {
            unpack(&out.join(from), &data, "now").unwrap();
            let c = Connection::open(data.join(READY)).unwrap();
            let id = (store::setting(&c, "install_id", ""), store::setting(&c, "sync", ""));
            drop(c);
            std::fs::remove_file(data.join(READY)).unwrap();
            id
        };
        assert_eq!(id(&name), (crate::feedback::install_id(&app.db()), r#"{"device":"d1","sent":7}"#.into()));
        assert_eq!(id(far), ("now".into(), r#"{"sent":7}"#.into()));

        // 别的程序占着主库（Windows 上改不了名）：原来的库照旧打开，顶栏有提示，解好的那份在清单里
        #[cfg(windows)]
        let app = {
            let hold = Connection::open(data.join(DB_FILE)).unwrap();
            assert_eq!(count(&hold), all);
            restore(&app, &name).unwrap();
            drop(app);
            let app = store::open(data.clone()).unwrap();
            let db = app.db();
            assert_eq!((count(&db), down(&db).len(), before(&data).len()), (all, 1, 1));
            drop(db);
            app
        };

        // 坏到打不开时认得出来
        drop(app);
        std::fs::write(data.join(DB_FILE), [7u8; 9000]).unwrap();
        assert!(broken(&*store::open(data).err().unwrap()));
    }

    #[test]
    fn runs_weekly_and_waits_for_a_quiet_moment() {
        let t = 1_800_000_000;
        let c = |ago: i64, tried: i64| json!({ "on": true, "ok": t - ago, "last": { "at": t - tried } });
        assert!(!due(&json!({}), t, 9999), "默认关");
        assert!(!due(&c(6 * 86400, 6 * 86400), t, 9999), "不到一周");
        assert!(!due(&c(WEEK, WEEK), t, 60), "有人在用，等");
        assert!(due(&c(WEEK, WEEK), t, 600));
        assert!(due(&c(WEEK + 2 * 86400, WEEK), t, 0), "等了两天，照备");
        assert!(!due(&c(WEEK + 2 * 86400, 3600), t, 9999), "一小时前刚失败过");
        assert_eq!(parse("nuttle-ab12cd-20261224-142732.db.zst").map(|x| x.0), Some("ab12cd"));
        assert!(parse("nuttle-20261224-142732.db.zst").is_none() && parse("nuttle-ab12cd-20261224-142732.db.zst.part").is_none());
    }
}
