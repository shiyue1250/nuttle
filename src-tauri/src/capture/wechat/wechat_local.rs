//! 微信本地库：收藏 + 文件传输助手。
//!
//! 和代理采集完全不同的另一条路径，**只读、不碰微信**：
//! 1. 密钥不由囤囤鼠获取：用户在微信页粘贴外部工具取到的总密钥（set_passphrase），验证能开库后存系统凭据管理器；
//! 2. 纯 Rust 做 SQLCipher 4 页级解密（AES-256-CBC），解出明文临时库；
//! 3. 用现有 bundled rusqlite 读 favorite.db 的 fav_db_item、message_*.db 里文件传输助手的会话表；
//! 4. 交回和插件一样的记录 JSON，走 ingest_batch + 平台包 wechat-local 的映射卡入库。
//!
//! 默认关闭（设置 wechat_local_enabled）。SQLCipher 4 页解密格式参考 wx-cli-again（Apache-2.0）。

use std::path::{Path, PathBuf};

use aes::cipher::{BlockDecryptMut, KeyIvInit};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};

#[cfg(test)]
#[path = "wechat_acceptance.rs"]
mod acceptance;
#[cfg(test)]
pub(crate) use acceptance::prepare as prepare_acceptance_fixture;

// ---- SQLCipher 4 页级解密 ----

const PAGE_SZ: usize = 4096;
const SALT_SZ: usize = 16;
const RESERVE_SZ: usize = 80; // IV(16) + HMAC(64)
const KDF_ROUNDS: u32 = 256_000; // SQLCipher 4 / 微信 4.1.x 的 PBKDF2-HMAC-SHA512 轮数
const SQLITE_HDR: &[u8] = b"SQLite format 3\x00";

type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

/// SQLCipher 4 的页加密 key = PBKDF2-HMAC-SHA512(passphrase, salt, 256000 轮)。
/// 微信 4.x 的总密钥是 passphrase（每账号一把全局值），不是派生后的 key，所以解密要先过这一步。
fn derive_key(passphrase: &[u8; 32], salt: &[u8; 16]) -> [u8; 32] {
    let mut out = [0u8; 32];
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA512, std::num::NonZeroU32::new(KDF_ROUNDS).unwrap(), salt, passphrase, &mut out);
    out
}

/// 解密单页。pgno 从 1 开始；第 1 页前 16 字节是 salt，解完补回 SQLite 文件头。
fn decrypt_page(key: &[u8; 32], page: &[u8], pgno: u32) -> Option<Vec<u8>> {
    if page.len() < PAGE_SZ {
        return None;
    }
    let end = PAGE_SZ - RESERVE_SZ;
    let iv: [u8; 16] = page[end..end + 16].try_into().ok()?;
    let mut out = vec![0u8; PAGE_SZ];
    if pgno == 1 {
        // 第 1 页：salt(16) 不加密；解密 [16..end]，把 SQLite 文件头补回前 16 字节
        let dec = aes_cbc_decrypt(key, &iv, &page[SALT_SZ..end])?;
        out[..16].copy_from_slice(SQLITE_HDR);
        out[16..end].copy_from_slice(&dec);
    } else {
        let dec = aes_cbc_decrypt(key, &iv, &page[..end])?;
        out[..end].copy_from_slice(&dec);
    }
    Some(out)
}

fn aes_cbc_decrypt(key: &[u8; 32], iv: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    type Block = aes::cipher::Block<aes::Aes256>;
    let mut blocks: Vec<Block> = data.chunks_exact(16).map(Block::clone_from_slice).collect();
    Aes256CbcDec::new(key.into(), iv.into()).decrypt_blocks_mut(&mut blocks);
    Some(blocks.iter().flat_map(|b| b.iter().copied()).collect())
}

/// 整库逐页解密到明文文件（流式，一次只读一页，不把整库载进内存——聊天库单片几百 MB）。
/// 解密用的密钥来源：粘贴的总密钥是一把全局 passphrase（按库 salt 现场派生）；旧版存下的 PerDb 是每库各一把已派生 enc_key（按 salt 直接查）。
#[derive(Clone)]
enum WxKeys {
    Passphrase([u8; 32]),
    PerDb(std::collections::HashMap<[u8; 16], [u8; 32]>),
}

impl WxKeys {
    /// 给定库 salt，取该库页加密 key。Passphrase 现场派生（带缓存）；PerDb 直接查，查不到 = 没有这个库的钥（账号不符）。
    fn page_key(&self, salt: &[u8; 16]) -> Option<[u8; 32]> {
        match self {
            WxKeys::Passphrase(p) => Some(page_key_derive(p, salt)),
            WxKeys::PerDb(m) => m.get(salt).copied(),
        }
    }
}

/// 按库 salt 取页加密 key（PerDb 账号不符时 salt 查不到）。
fn decrypt_db(src: &Path, out: &Path, keys: &WxKeys) -> Result<(), String> {
    use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
    let mut rf = std::fs::File::open(src).map_err(|e| format!("读 {} 失败: {e}", src.display()))?;
    let len = rf.metadata().map_err(|e| e.to_string())?.len() as usize;
    if len < PAGE_SZ {
        return Err("库文件为空或太小".into());
    }
    let mut salt = [0u8; SALT_SZ];
    rf.read_exact(&mut salt).map_err(|e| e.to_string())?;
    let key = keys.page_key(&salt).ok_or("没有该库的密钥（salt 不匹配，可能账号不符）")?;
    rf.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut reader = BufReader::with_capacity(1 << 20, rf);
    let mut writer = BufWriter::with_capacity(1 << 20, std::fs::File::create(out).map_err(|e| e.to_string())?);
    let pages = len.div_ceil(PAGE_SZ);
    let mut page = vec![0u8; PAGE_SZ];
    for pgno in 1..=pages {
        let want = PAGE_SZ.min(len - (pgno - 1) * PAGE_SZ);
        reader.read_exact(&mut page[..want]).map_err(|e| e.to_string())?;
        if want < PAGE_SZ {
            page[want..].fill(0);
        }
        let dec = decrypt_page(&key, &page, pgno as u32).ok_or("解密页失败")?;
        writer.write_all(&dec).map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// 读微信本机库的入口共用一把锁：明文副本是增量更新的，后台预热、定时检查、用户点开同时读会互相踩。
/// 打开对话框先看消息缓存（chat_cached），有缓存不拿这把锁，所以后台在读新消息时不挡人
static WX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn wx_lock() -> std::sync::MutexGuard<'static, ()> {
    WX_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// 同一把全局 key + 同一个 salt 派生出的页 key 不变；PBKDF2 25.6 万轮每次零点几秒，按 salt 记住
fn page_key_derive(passphrase: &[u8; 32], salt: &[u8; 16]) -> [u8; 32] {
    static KEYS: std::sync::Mutex<Vec<([u8; 32], [u8; 16], [u8; 32])>> = std::sync::Mutex::new(Vec::new());
    let mut ks = KEYS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, _, k)) = ks.iter().find(|(p, s, _)| p == passphrase && s == salt) {
        return *k;
    }
    let k = derive_key(passphrase, salt);
    ks.push((*passphrase, *salt, k));
    k
}

/// 明文库 = 主库 + 微信日志（-wal）里已提交、还没存回主库的新消息。在微信 4.2 上实测定案：
/// 新消息先进 -wal，约 10 秒后存回主库，日志随即换一代：头上的盐加 1、从头写起，后面的旧帧还留在文件里。
/// 所以平时只跟日志（follow_db）：新增的几页解密后写进明文库；存回主库的正是这几页，主库不用再看。
/// 原来每次变化都把明文库整份复制一遍再叠日志，存盘后又把主库整份重读：一条消息只改 6 页（24 KB），
/// 292 MB 的分片却读写两三遍（真实库上应用 19 小时共写 484 GB，微信来消息时占 1~2.6 核）；
/// 复制时还丢掉了日志里新增的页，库一变长就整份读不出（malformed），最新的消息要等存盘才看得到。
/// 触发由看门狗 wx_watch 每秒 stat -wal mtime（fsevents 抓不到微信的 -wal mmap 写）→ 跟日志 → 推 SSE，端到端 ~1 秒。
/// 只写我们自己的明文副本，绝不碰微信文件。
///
/// 按主库整份核对（第一次、跟日志接不上时、不看日志的地方用）：
/// 明文副本留在 `<wechat-tmp>/plain/`，旁边一个 `.pages` 记下源文件大小、修改时间和每页密文的指纹。
/// 源文件没变（大小、修改时间都一样）直接用副本；变了只重新解密指纹不一样的页，
/// 一片几百 MB 的聊天库从约 1 分钟降到一两秒。明文副本和 nuttle.db 一样只在本机数据目录里
fn plain_copy(src: &Path, tmp: &Path, keys: &WxKeys) -> Result<PathBuf, String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let plain = plain_path(src, tmp);
    let meta = beside(&plain, ".pages");
    std::fs::create_dir_all(plain.parent().unwrap_or(tmp)).map_err(|e| e.to_string())?;
    let md = std::fs::metadata(src).map_err(|e| format!("读 {} 失败: {e}", src.display()))?;
    let len = md.len() as usize;
    if len < PAGE_SZ {
        return Err("库文件为空或太小".into());
    }
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let pages = len.div_ceil(PAGE_SZ);
    let old = std::fs::read(&meta).unwrap_or_default();
    let stamp = |b: &[u8], i: usize| b.get(i * 8..i * 8 + 8).map(|x| u64::from_le_bytes(x.try_into().unwrap_or([0; 8])));
    // 正在写的库会一直变长：副本里已有的页照样按指纹比对，只解新增和变了的页（实测：按「页数相等」判断时每次都整片重解）
    let have = std::fs::metadata(&plain).map(|m| m.len() as usize / PAGE_SZ).unwrap_or(0);
    if have == pages && stamp(&old, 0) == Some(len as u64) && stamp(&old, 1) == Some(mtime) {
        return Ok(plain);
    }
    let mut rf = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(src).map_err(|e| e.to_string())?);
    let mut page = vec![0u8; PAGE_SZ];
    let mut salt = [0u8; SALT_SZ];
    std::fs::File::open(src).and_then(|mut f| f.read_exact(&mut salt)).map_err(|e| e.to_string())?;
    let mut key: Option<[u8; 32]> = None;
    let mut wf = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&plain).map_err(|e| e.to_string())?;
    let mut sums = Vec::with_capacity((pages + 2) * 8);
    sums.extend((len as u64).to_le_bytes());
    sums.extend(mtime.to_le_bytes());
    for pgno in 1..=pages {
        let want = PAGE_SZ.min(len - (pgno - 1) * PAGE_SZ);
        rf.read_exact(&mut page[..want]).map_err(|e| e.to_string())?;
        page[want..].fill(0);
        let sum = page_sum(&page);
        sums.extend(sum.to_le_bytes());
        if pgno <= have && stamp(&old, pgno + 1) == Some(sum) {
            continue;
        }
        let k = match key {
            Some(k) => k,
            None => {
                let kk = keys.page_key(&salt).ok_or("没有该库的密钥（salt 不匹配，可能账号不符）")?;
                key = Some(kk);
                kk
            }
        };
        let dec = decrypt_page(&k, &page, pgno as u32).ok_or("解密页失败（微信正在写入该库，稍后自动重试）")?;
        wf.seek(SeekFrom::Start(((pgno - 1) * PAGE_SZ) as u64)).map_err(|e| e.to_string())?;
        wf.write_all(&dec).map_err(|e| e.to_string())?;
    }
    wf.set_len((pages * PAGE_SZ) as u64).map_err(|e| e.to_string())?;
    wf.flush().map_err(|e| e.to_string())?;
    std::fs::write(&meta, sums).map_err(|e| e.to_string())?;
    Ok(plain)
}

/// SQLite WAL 累积校验和：按 8 字节一组滚动。be = 大端读（由 WAL 魔数末位定；Mac 微信通常小端）。
fn wal_cksum(mut s0: u32, mut s1: u32, data: &[u8], be: bool) -> (u32, u32) {
    let rd = |b: &[u8]| -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        if be { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) }
    };
    let mut i = 0;
    while i + 8 <= data.len() {
        s0 = s0.wrapping_add(rd(&data[i..i + 4]).wrapping_add(s1));
        s1 = s1.wrapping_add(rd(&data[i + 4..i + 8]).wrapping_add(s0));
        i += 8;
    }
    (s0, s1)
}

/// 这个库的明文副本放在哪
fn plain_path(src: &Path, tmp: &Path) -> PathBuf {
    let part = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    tmp.parent().unwrap_or(tmp).join("plain").join(format!("{}_{}", part(src.parent().and_then(|p| p.file_name())), part(src.file_name())))
}

/// 同一个位置、名字后面加一截：微信日志 `-wal`，明文副本的指纹 `.pages`、跟到哪里 `.at`
fn beside(p: &Path, ext: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(ext);
    s.into()
}

/// 一页密文的指纹
fn page_sum(page: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    page.hash(&mut h);
    h.finish()
}

/// 库和旁边 -wal 的大小、修改时间：都一样就是没变过
fn db_sig(src: &Path) -> String {
    let one = |p: &Path| std::fs::metadata(p).map(|m| format!("{}:{:?}", m.len(), m.modified().ok())).unwrap_or_default();
    format!("{}|{}", one(src), one(&beside(src, "-wal")))
}

/// 跟到了日志的哪里：这一代的盐、已并入几帧、到那一帧为止的校验和、校验和按大端还是小端算
#[derive(Clone, Copy)]
struct WalPos {
    salt: [u32; 2],
    frames: usize,
    ck: (u32, u32),
    be: bool,
}
/// 日志里的一帧：页号、这笔写完后库有几页（0 = 这笔还没完）、加密的页
type Frame = (u32, u32, Vec<u8>);
const FRAME_SZ: usize = 24 + PAGE_SZ;

fn be32(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// 从 off 起读满 buf；文件没那么长返回 false
fn read_at(f: &mut std::fs::File, off: usize, buf: &mut [u8]) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(off as u64))?;
    match f.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// 日志头 = 这一代的起点。空的、页大小不对、头正写到一半都是 None
fn wal_start(f: &mut std::fs::File) -> std::io::Result<Option<WalPos>> {
    let mut h = [0u8; 32];
    if !read_at(f, 0, &mut h)? {
        return Ok(None);
    }
    let (be, ck) = (be32(&h, 0) & 1 == 1, (be32(&h, 24), be32(&h, 28)));
    let ok = (be32(&h, 0) | 1) == 0x377f_0683 && be32(&h, 8) as usize == PAGE_SZ && wal_cksum(0, 0, &h[..24], be) == ck;
    Ok(ok.then_some(WalPos { salt: [be32(&h, 16), be32(&h, 20)], frames: 0, ck, be }))
}

/// 从 at 起沿校验链接得上的帧，到最后一次提交为止，和那时的位置。盐不符的是旧一代的，校验不过的还没写完
fn wal_chain(f: &mut std::fs::File, at: WalPos) -> std::io::Result<(Vec<Frame>, WalPos)> {
    let (mut got, mut pending, mut pos, mut now) = (vec![], vec![], at, at);
    let mut d = vec![0u8; FRAME_SZ];
    while read_at(f, 32 + now.frames * FRAME_SZ, &mut d)? && [be32(&d, 8), be32(&d, 12)] == at.salt {
        let ck = wal_cksum(now.ck.0, now.ck.1, &d[..8], at.be);
        let ck = wal_cksum(ck.0, ck.1, &d[24..], at.be);
        if ck != (be32(&d, 16), be32(&d, 20)) {
            break;
        }
        now = WalPos { frames: now.frames + 1, ck, ..now };
        pending.push((be32(&d, 0), be32(&d, 4), d[24..].to_vec()));
        if be32(&d, 4) != 0 {
            got.append(&mut pending);
            pos = now;
        }
    }
    Ok((got, pos))
}

/// 从 at 接着读日志里新增的帧。None = 接不上，要按主库整份核对
fn wal_follow(wal: &Path, at: WalPos) -> std::io::Result<Option<(Vec<Frame>, WalPos)>> {
    let Ok(mut f) = std::fs::File::open(wal) else { return Ok(None) };
    let Some(start) = wal_start(&mut f)? else { return Ok(None) };
    let (mut got, mut pos) = wal_chain(&mut f, at)?;
    if start.salt != at.salt {
        // 日志换了代、又从头写起：隔了不止一代，或者新的已经写到 at（没看过的旧帧可能被盖掉了），就接不上
        let mut h = [0u8; 24];
        let covered = read_at(&mut f, 32 + at.frames * FRAME_SZ, &mut h)? && [be32(&h, 8), be32(&h, 12)] == start.salt;
        if covered || start.salt[0] != at.salt[0].wrapping_add(1) {
            return Ok(None);
        }
        let (new, now) = wal_chain(&mut f, start)?;
        got.extend(new);
        pos = now;
    }
    Ok(Some((got, pos)))
}

/// 把日志里的页解密写进明文库。指纹一起换成这一页的：存回主库的就是它，以后整份核对时不用再解
fn write_frames(frames: &[Frame], src: &Path, plain: &Path, keys: &WxKeys) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Some(total) = frames.last().map(|f| f.1) else { return Ok(()) };
    let mut salt = [0u8; SALT_SZ];
    std::fs::File::open(src).and_then(|mut f| f.read_exact(&mut salt)).map_err(|e| e.to_string())?;
    let key = keys.page_key(&salt).ok_or("没有该库的密钥（salt 不匹配，可能账号不符）")?;
    // 同一页写过几次，后面的盖前面的；超出总页数的是后来又收回去的
    let latest: std::collections::HashMap<u32, &[u8]> = frames.iter().filter(|f| (1..=total).contains(&f.0)).map(|f| (f.0, f.2.as_slice())).collect();
    let run = || -> std::io::Result<()> {
        let open = |p: &Path| std::fs::OpenOptions::new().write(true).open(p);
        let (mut db, mut sums) = (open(plain)?, open(&beside(plain, ".pages"))?);
        sums.write_all(&[0; 16])?; // 明文库从这里起比主库新，记下的「源文件没变」作废
        db.set_len(u64::from(total) * PAGE_SZ as u64)?;
        for (&no, page) in &latest {
            let dec = decrypt_page(&key, page, no).ok_or(std::io::ErrorKind::InvalidData)?;
            db.seek(SeekFrom::Start((u64::from(no) - 1) * PAGE_SZ as u64))?;
            db.write_all(&dec)?;
        }
        db.sync_data()?; // 页先落盘再改指纹：断电时指纹不能说「已经是新的」而页还是旧的
        for (&no, page) in &latest {
            sums.seek(SeekFrom::Start((u64::from(no) + 1) * 8))?;
            sums.write_all(&page_sum(page).to_le_bytes())?;
        }
        Ok(())
    };
    run().map_err(|e| format!("写 {} 失败: {e}", plain.display()))
}

/// 从 at 接着读日志，把新增的页写进明文库，记下跟到了哪里。None = 接不上；Some = 有没有新内容
fn take_log(src: &Path, plain: &Path, at: WalPos, keys: &WxKeys) -> Result<Option<bool>, String> {
    let sig = db_sig(src); // 取在读之前：读的时候又变了，下次对不上会再读
    let Some((frames, p)) = wal_follow(&beside(src, "-wal"), at).map_err(|e| e.to_string())? else { return Ok(None) };
    write_frames(&frames, src, plain, keys)?;
    let mark = format!("{sig}\n{} {} {} {} {} {}", p.salt[0], p.salt[1], p.frames, p.ck.0, p.ck.1, u8::from(p.be));
    std::fs::write(beside(plain, ".at"), mark).map_err(|e| e.to_string())?;
    Ok(Some(!frames.is_empty()))
}

/// 从上次的位置接着跟。None = 没读过或接不上了，要按主库整份核对；Some = 有没有新内容
fn catch_up(src: &Path, plain: &Path, keys: &WxKeys) -> Result<Option<bool>, String> {
    let Some((sig, at)) = read_mark(plain).filter(|_| plain.is_file() && beside(plain, ".pages").is_file()) else { return Ok(None) };
    if sig == db_sig(src) {
        return Ok(Some(false));
    }
    let news = take_log(src, plain, at, keys)?;
    if news.is_none() {
        let _ = std::fs::remove_file(beside(plain, ".at"));
    }
    Ok(news)
}

/// 明文库，含还没存回主库的新消息：接着上次的位置跟日志，接不上才按主库整份核对。bool = 有没有新内容
fn follow_db(src: &Path, tmp: &Path, keys: &WxKeys) -> Result<(PathBuf, bool), String> {
    let plain = plain_path(src, tmp);
    if let Some(news) = catch_up(src, &plain, keys)? {
        return Ok((plain, news));
    }
    for _ in 0..3 {
        // 起点取在核对之前：核对的时候微信又写了、又存了盘，从这里接着跟就补得上
        let start = std::fs::File::open(beside(src, "-wal")).ok().and_then(|mut f| wal_start(&mut f).ok().flatten());
        plain_copy(src, tmp, keys)?;
        let Some(at) = start else { return Ok((plain, true)) }; // 没有日志（微信关着）：主库就是全部
        if take_log(src, &plain, at, keys)?.is_some() {
            return Ok((plain, true));
        }
    }
    Err("微信正在写入该库，稍后自动重试".into())
}

/// 跟进了新内容、还没通知界面。看门狗来看时，明文库可能已经被别的读取跟到最新了，所以谁跟进谁记上
static NEWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 打开微信的一个库：明文、只读，含还没存回主库的新消息。
/// 副本坏了就扔掉指纹和位置、从主库整份重新解：断电只写了一半、微信哪天换了写法，都能自己恢复。
/// 每个库一次运行只重解一回——源库自己坏了，重解也没用
fn open_db(src: &Path, tmp: &Path, keys: &WxKeys) -> Result<Connection, String> {
    static REBUILT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    loop {
        let (plain, news) = follow_db(src, tmp, keys)?;
        NEWS.fetch_or(news, std::sync::atomic::Ordering::SeqCst);
        let c = Connection::open_with_flags(&plain, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        crate::store::watch_slow(&c);
        let Err(e) = c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)) else { return Ok(c) };
        let mut done = REBUILT.lock().unwrap_or_else(|p| p.into_inner());
        if e.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseCorrupt) || done.contains(&plain) {
            return Err(e.to_string());
        }
        crate::elog!("[nuttle] {} 的明文副本坏了（{e}），整份重新解", src.display());
        for ext in [".pages", ".at"] {
            let _ = std::fs::remove_file(beside(&plain, ext));
        }
        done.push(plain);
    }
}

/// `.at`：上次读时库的样子，和跟到了日志哪里
fn read_mark(plain: &Path) -> Option<(String, WalPos)> {
    let t = std::fs::read_to_string(beside(plain, ".at")).ok()?;
    let (sig, pos) = t.rsplit_once('\n')?;
    let n: Vec<u32> = pos.split(' ').filter_map(|x| x.parse().ok()).collect();
    let [a, b, frames, c, d, be] = n[..] else { return None };
    Some((sig.to_string(), WalPos { salt: [a, b], frames: frames as usize, ck: (c, d), be: be == 1 }))
}

/// 微信一写，就把新增的几页跟进读过的那些明文库：隔久了，日志里没看过的旧帧会被盖掉，只能整份核对。
/// 返回有没有新内容——约 10 秒后的存盘只是把日志搬回主库，不用再通知一遍
pub fn follow_logs(data: &Path, dir: &Path) -> Result<bool, String> {
    let _g = wx_lock();
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;
    let tmp = data.join("wechat-tmp").join("x");
    let mut news = false;
    for sub in ["message", "session"] {
        for e in std::fs::read_dir(dir.join(sub)).into_iter().flatten().flatten() {
            let src = e.path();
            let plain = plain_path(&src, &tmp);
            if beside(&plain, ".at").is_file() {
                // 接不上的不在这里整份核对（一片几百 MB），等有人读
                news |= catch_up(&src, &plain, &keys)?.unwrap_or(true);
            } else if src.file_name().is_some_and(|n| n == "session.db") {
                news = true; // 每条新消息都会改会话库；还没读过它，不知道有没有新的，照样通知
            }
        }
    }
    Ok(NEWS.swap(false, std::sync::atomic::Ordering::SeqCst) | news)
}

/// 2026-12-23 前每个明文库旁边还有一份整份复制出来的 `.live`（真实库共 2.4 GB），不再用，开着时清掉
pub fn drop_live_copies(data: &Path) {
    let _g = wx_lock();
    for e in std::fs::read_dir(data.join("wechat-tmp").join("plain")).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().contains(".db.live") {
            if let Err(err) = std::fs::remove_file(e.path()) {
                crate::elog!("[nuttle] 删除 {} 失败：{err}", e.path().display());
            }
        }
    }
}

/// 关掉「微信本机数据」时删掉本机的明文副本与消息缓存：增量解密要留明文聊天库，
/// 只在开着的时候留——关了就不该还有一份解密后的聊天记录在磁盘上
pub fn purge_plain(data: &Path) {
    let _g = wx_lock();
    *CONTACTS.lock().unwrap_or_else(|p| p.into_inner()) = None;
    for d in [data.join("wechat-tmp").join("plain"), data.join("wechat-chat-cache")] {
        if let Err(e) = std::fs::remove_dir_all(&d) {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::elog!("[nuttle] 删除 {} 失败：{e}", d.display());
            }
        }
    }
}

// ---- 读明文临时库 ----

/// 收藏：favorite.db / fav_db_item。来源按联系人显示名（备注 > 昵称），查不到留 wxid；source_id 是原 wxid。
/// cover：文章的封面地址，或图片 / 视频在本机的缓存（wx = 微信账号目录）
fn read_favorites(plain: &Path, names: &std::collections::HashMap<String, String>, wx: Option<&Path>) -> Result<Vec<Value>, String> {
    let conn = Connection::open_with_flags(plain, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT local_id, type, update_time, content, fromusr, realchatname FROM fav_db_item ORDER BY update_time DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0).unwrap_or(0),
                r.get::<_, i64>(1).unwrap_or(0),
                r.get::<_, i64>(2).unwrap_or(0),
                r.get::<_, String>(3).unwrap_or_default(),
                r.get::<_, String>(4).unwrap_or_default(),
                r.get::<_, String>(5).unwrap_or_default(),
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = vec![];
    for row in rows.flatten() {
        let (id, ty, ts, content, from, chat) = row;
        // 收藏是 <favitem> 格式；老格式按聊天消息的 appmsg 取
        let (title, text, url) = if content.contains("<favitem") {
            fav_fields(&content, ty)
        } else {
            let app = parse_appmsg(&content);
            (app.title.clone().unwrap_or_default(), strip_sender(&content).to_string(), app.url.clone().unwrap_or_default())
        };
        let src = chat.or_nonempty().unwrap_or(from);
        let cover = fav_cover(&content, ty, wx);
        out.push(json!({
            "id": format!("fav:{id}"),
            "kind_label": fav_type(ty),
            "type_num": ty,
            "create_time": norm_ts(ts),
            "title": title,
            "content": text.chars().take(4000).collect::<String>(),
            "url": url,
            "source": names.get(&src).cloned().unwrap_or_else(|| src.clone()),
            "source_id": src,
            "cover": cover,
        }));
    }
    Ok(out)
}

/// 收藏的封面：文章用 XML 里的封面地址；图片 / 视频看本机缓存 business/favorite/{data,thumb}/<前两位>/<名>，
/// 名 = md5(dataid + fullmd5 + "_data") / md5(dataid + thumbfullmd5 + "_thumb")（实测反推）。
/// 缓存只有在电脑版微信里点开过才有，没有就空
fn fav_cover(xml: &str, ty: i64, wx: Option<&Path>) -> String {
    if let Some(u) = ["pagethumb_url", "cover", "thumburl", "thumbUrl"].iter().find_map(|n| tag(xml, n).filter(|u| u.starts_with("http"))) {
        return u;
    }
    let Some(wx) = wx else { return String::new() };
    for item in xml.split("<dataitem").skip(1) {
        let Some(id) = item.split(" dataid=\"").nth(1).and_then(|s| s.split('"').next()) else { continue };
        // 图片优先原图；视频、文件只有缩略图能显示
        let full = (ty == 2).then(|| ("data", md5_hex(&format!("{id}{}_data", tag(item, "fullmd5").unwrap_or_default()))));
        let thumb = ("thumb", md5_hex(&format!("{id}{}_thumb", tag(item, "thumbfullmd5").unwrap_or_default())));
        for (sub, name) in full.into_iter().chain([thumb]) {
            if wx.join("business").join("favorite").join(sub).join(&name[..2]).join(&name).is_file() {
                return format!("/api/wechat-local/img?fav={sub}/{name}");
            }
        }
    }
    String::new()
}

/// 收藏在本机缓存里的一张图：f = data/<名> 或 thumb/<名>，同聊天图片现场解 V2，不写盘
pub fn fav_image(dir_override: Option<&str>, f: &str) -> Result<(Vec<u8>, &'static str), String> {
    let (sub, name) = f.split_once('/').filter(|(s, n)| matches!(*s, "data" | "thumb") && n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit())).ok_or("图片标识无效")?;
    let wx = find_db_dir(dir_override).and_then(|d| d.parent().map(Path::to_path_buf)).ok_or_else(|| no_dir("未找到微信数据目录"))?;
    let (key, xor) = img_key(&wx).ok_or("未能计算微信图片的密钥")?;
    let raw = std::fs::read(wx.join("business").join("favorite").join(sub).join(&name[..2]).join(name)).map_err(|_| "微信尚未下载该图片")?;
    let p = decrypt_dat(&raw, &key, xor).ok_or("图片格式无法识别")?;
    if let Some(ct) = crate::imgcache::mime(&p) {
        return Ok((p, ct));
    }
    crate::wxgf::to_png(&p).map(|png| (png, "image/png")).ok_or_else(|| "图片格式无法识别".into())
}

/// 收藏 <favitem> 的标题、正文、链接。按实际数据：链接在 pagetitle / pagedesc / link，
/// 文字与笔记在 desc，文件与音乐在 datatitle / datadesc，位置在 poiname。图片、语音、视频没有文字，标题用类型名
fn fav_fields(xml: &str, ty: i64) -> (String, String, String) {
    let first = |names: &[&str]| names.iter().find_map(|n| tag(xml, n));
    let text = first(&["desc", "pagedesc", "datadesc"]).unwrap_or_default();
    let title = first(&["title", "pagetitle", "datatitle", "poiname"])
        .or_else(|| text.lines().find(|l| !l.trim().is_empty()).map(|l| l.chars().take(60).collect()))
        .unwrap_or_else(|| fav_type(ty).to_string());
    let url = first(&["link", "url"]).filter(|u| u.starts_with("http")).unwrap_or_default();
    (title, text, url)
}

/// 一次性修正：以前收藏的正文存的是 <favitem> XML 原文、标题为空。实体与原始记录原地改，
/// 不走入库流程——否则 1000 多条 XML 会被当成「旧版本」存进 entity_versions
pub fn fix_favorites(db: &Connection) -> rusqlite::Result<usize> {
    if crate::store::setting(db, "fav_xml_fixed", "") == "1" {
        return Ok(0);
    }
    let fix = |v: &mut Value| -> bool {
        let Some(c) = v["content"].as_str().filter(|c| c.trim_start().starts_with("<favitem")).map(str::to_string) else { return false };
        let (title, text, url) = fav_fields(&c, v["type_num"].as_i64().unwrap_or(0));
        if v["title"].as_str().is_none_or(str::is_empty) {
            v["title"] = json!(title);
        }
        if v["url"].as_str().is_none_or(str::is_empty) {
            v["url"] = json!(url);
        }
        v["content"] = json!(text.chars().take(4000).collect::<String>());
        true
    };
    let mut n = 0;
    let ents: Vec<(String, String)> = db.prepare("SELECT id, data FROM entities WHERE platform='wechat-local' AND kind='favorite'")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
    for (id, data) in ents {
        let Ok(mut v) = serde_json::from_str::<Value>(&data) else { continue };
        if fix(&mut v) {
            db.execute("UPDATE entities SET data=?1 WHERE platform='wechat-local' AND kind='favorite' AND id=?2", rusqlite::params![v.to_string(), id])?;
            n += 1;
        }
    }
    let raws: Vec<(i64, String)> = db.prepare("SELECT rowid, body FROM raw WHERE path LIKE '%wechat-local/favorites%'")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
    for (rowid, body) in raws {
        let Ok(mut v) = serde_json::from_str::<Value>(&body) else { continue };
        let changed = v["favorites"].as_array_mut().map(|a| a.iter_mut().map(|f| fix(f)).fold(false, |x, y| x | y)).unwrap_or(false);
        if changed {
            db.execute("UPDATE raw SET body=?1 WHERE rowid=?2", rusqlite::params![v.to_string(), rowid])?;
        }
    }
    crate::store::set_setting(db, "fav_xml_fixed", "1")?;
    Ok(n)
}

// ---- 辅助：类型、时间、appmsg、压缩 ----

trait OrNonempty {
    fn or_nonempty(self) -> Option<String>;
}
impl OrNonempty for String {
    fn or_nonempty(self) -> Option<String> {
        if self.is_empty() {
            None
        } else {
            Some(self)
        }
    }
}

/// 收藏类型号（按真实收藏核对，原来 4 标成语音，实为 mp4 视频；3 是 silk 语音）
fn fav_type(t: i64) -> String {
    match t {
        1 => "文本",
        2 => "图片",
        3 => "语音",
        4 | 16 => "视频",
        5 => "文章",
        6 => "位置",
        8 => "文件",
        14 => "聊天记录",
        18 => "笔记",
        19 => "名片",
        20 => "视频号",
        21 => "音乐",
        _ => "其他",
    }
    .into()
}

fn msg_type(t: i64, app: &AppMsg) -> String {
    // local_type 低 32 位为真实类型；49 = appmsg，再看 appmsg <type>
    match t & 0xFFFF_FFFF {
        1 => "文本".into(),
        3 => "图片".into(),
        34 => "语音".into(),
        42 | 66 | 67 => "名片".into(),
        43 => "视频".into(),
        47 => "表情".into(),
        48 => "位置".into(),
        49 => app.sub_label(),
        50 => "通话".into(),
        10000 | 10002 => "系统".into(),
        _ => "其他".into(),
    }
}

/// 没有标题、或标题没说内容的消息：群公告、笔记的正文，通话时长，位置和名片的名字，转账的金额
fn bare_text(ty: i64, app: &AppMsg, body: &str) -> Option<String> {
    let attr = |name: &str| body.split(&format!(" {name}=\"")).nth(1)?.split('"').next().map(unescape).filter(|v| !v.trim().is_empty());
    match ty & 0xFFFF_FFFF {
        42 | 66 | 67 => attr("nickname"),
        // 只钉了图钉、没选地点时 poiname 就是「[位置]」
        48 => Some([attr("poiname").filter(|p| p != "[位置]"), attr("label")].into_iter().flatten().collect::<Vec<_>>().join(" · ")).filter(|t| !t.is_empty()),
        50 => tag(body, "msg"),
        49 => match app.sub {
            Some(87) => tag(body, "textannouncement"),
            Some(2000) => tag(body, "feedesc"),
            _ if app.title.is_none() => app.desc.clone(),
            _ => None,
        },
        _ => None,
    }
}

/// 系统提示（撤回、入群、拍一拍……）：正文是纯文本或包在 XML 里。XML 里还有别的标签带数值（实测撤回提示后面跟一个「0」），
/// 所以按标签切开，取最长的那段文字
fn sys_text(body: &str) -> String {
    let mut segs = vec![String::new()];
    let mut in_tag = false;
    for ch in body.chars() {
        match ch {
            '<' => {
                in_tag = true;
                segs.push(String::new());
            }
            '>' => in_tag = false,
            _ if !in_tag => segs.last_mut().map_or((), |s| s.push(ch)),
            _ => {}
        }
    }
    let best = segs.into_iter().map(|t| t.trim().to_string()).filter(|t| !t.chars().all(|c| c.is_ascii_digit())).max_by_key(|t| t.chars().count()).unwrap_or_default();
    let t = best.replace("&quot;", "\"").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">");
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

fn norm_ts(ts: i64) -> Value {
    let s = if ts > 9_999_999_999 { ts / 1000 } else { ts };
    if s > 0 {
        json!(s)
    } else {
        Value::Null
    }
}

/// message_content 开头常有 "wxid_xxx:\n" 发送者前缀，去掉。
fn strip_sender(s: &str) -> &str {
    if let Some(p) = s.find(":\n") {
        if p < 64 && !s[..p].contains('<') {
            return &s[p + 2..];
        }
    }
    s
}

#[derive(Default)]
struct AppMsg {
    title: Option<String>,
    desc: Option<String>,
    url: Option<String>,
    source: Option<String>,
    sub: Option<i64>,
    file_ext: Option<String>,
}
impl AppMsg {
    fn sub_label(&self) -> String {
        match self.sub {
            Some(5) => "链接",
            Some(6) => self.file_ext.as_deref().map(|_| "文件").unwrap_or("文件"),
            Some(8) => "表情",
            Some(19) => "合并转发",
            Some(24) => "笔记",
            Some(33) | Some(36) => "小程序",
            Some(51) | Some(63) => "视频号",
            Some(57) => "引用",
            Some(87) => "群公告",
            Some(2000) => "转账",
            _ => "分享",
        }
        .into()
    }
}

/// 合并转发的聊天记录（appmsg type 19）：`<recorditem>` 里是一份 recordinfo，每条 `<dataitem datatype="…">` 有发送人和内容。
/// 取成 [{from, text, time?, avatar?, record?}]：文字用 datadesc，链接用 datatitle，图片 / 视频 / 文件等给占位。
/// 嵌套的聊天记录（datatype 17，真实库 1458 条里 166 条有）在这一条的 `<recordxml>` 里，取成它的 record，最多三层
fn record_items(text: &str) -> Vec<Value> {
    tag(text, "recorditem").map_or(vec![], |info| record_list(&info, 0))
}

fn record_list(info: &str, level: usize) -> Vec<Value> {
    let attr = |head: &str, name: &str| -> Option<String> {
        let k = format!("{name}=\"");
        let i = head.find(&k)? + k.len();
        Some(head[i..].split('"').next()?.to_string())
    };
    top_items(info).into_iter().take(200).filter_map(|item| {
        let head = item.split('>').next().unwrap_or("");
        // 自己的字段只在 <recordxml> 前后取，不然拿到的是里面第一条的发送人、时间
        let (body, inner) = match (item.find("<recordxml>"), item.rfind("</recordxml>")) {
            (Some(a), Some(b)) if b > a => (format!("{}{}", &item[..a], &item[b..]), Some(&item[a..b])),
            _ => (item.to_string(), None),
        };
        // 引用（回复了谁的哪句）在 <refermsgitem> 里，里面的 <content> 是被引用消息的原 XML：整段挖出来单独解析，自己的字段在剩下的里取。
        // 它在条目里的位置不固定（实测有的在最后、有的在 datadesc / sourcename 前面——按「在最后」切曾把这类回复整条丢掉）
        let (body, refer) = match (body.find("<refermsgitem>"), body.find("</refermsgitem>")) {
            (Some(a), Some(b)) if b > a => (format!("{}{}", &body[..a], &body[b..]), body[a..b].to_string()),
            _ => (body, String::new()),
        };
        let (body, refer) = (body.as_str(), refer.as_str());
        let from = tag(body, "sourcename").unwrap_or_default();
        let kind = attr(head, "datatype").and_then(|t| t.parse::<i64>().ok()).unwrap_or(1);
        let t = match kind {
            1 => tag(body, "datadesc"),
            2 => Some("[图片]".into()),
            3 => Some("[语音]".into()),
            4 => Some("[视频]".into()),
            5 => tag(body, "datatitle").map(|t| format!("[链接] {t}")).or(Some("[链接]".into())),
            8 => tag(body, "datatitle").map(|t| format!("[文件] {t}")).or(Some("[文件]".into())),
            17 => tag(body, "datatitle").map(|t| format!("[聊天记录] {t}")).or(Some("[聊天记录]".into())),
            _ => tag(body, "datadesc").or_else(|| tag(body, "datatitle")).or(Some("[其他]".into())),
        }?;
        // 点开单独弹窗看，正文不再截在 300 字（同长消息的上限）；带上原消息时间与头像（真实数据里有 srcMsgCreateTime、sourceheadurl）
        let mut o = json!({ "from": from, "text": t.chars().take(TEXT_MAX).collect::<String>() });
        if let Some(ts) = tag(body, "srcMsgCreateTime").and_then(|s| s.parse::<i64>().ok()) {
            o["time"] = json!(ts);
        }
        if let Some(u) = tag(body, "sourceheadurl").filter(|u| u.starts_with("https://")) {
            o["avatar"] = json!(u);
        }
        // id 与引用（被引用人、那句的显示文字、原消息 id）。真实数据 3598 条引用里 92% 被引用的那条就在同一份记录里，界面点了能跳过去
        if let Some(id) = tag(body, "fromnewmsgid") {
            o["id"] = json!(id);
        }
        if !refer.is_empty() {
            let r = match (refer.find("<content>"), refer.find("</content>")) {
                (Some(a), Some(b)) if b > a => format!("{}{}", &refer[..a], &refer[b..]),
                _ => refer.to_string(),
            };
            if let Some(q) = tag(&r, "referdesc").filter(|q| !q.is_empty()) {
                let who = tag(&r, "displayname").unwrap_or_default();
                // referdesc 常带「名字：」前缀（实测「懂懂：我今天亏20万了」），名字已单独给，去掉免得显示两遍
                let q = [format!("{who}："), format!("{who}:")].iter().find_map(|p| q.strip_prefix(p.as_str()).filter(|_| !who.is_empty())).unwrap_or(&q).trim_start();
                o["quote"] = json!({ "from": who, "text": q.chars().take(500).collect::<String>(), "id": tag(&r, "svrid") });
            }
        }
        if let Some(sub) = inner.filter(|_| kind == 17 && level < 2).map(|s| record_list(s, level + 1)).filter(|v| !v.is_empty()) {
            o["record"] = json!(sub);
        }
        Some(o)
    }).collect()
}

/// 这一层的条目（整段 `<dataitem …>…</dataitem>`），按开闭标签计深度切，嵌套的不单列；`<dataitemsource>` 不算开标签
fn top_items(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut marks: Vec<(usize, bool)> = s.match_indices("<dataitem").filter(|(i, _)| matches!(b.get(i + 9), Some(b' ' | b'>'))).map(|(i, _)| (i, true))
        .chain(s.match_indices("</dataitem>").map(|(i, _)| (i, false)))
        .collect();
    marks.sort_unstable();
    let (mut depth, mut start, mut out) = (0usize, 0usize, vec![]);
    for (i, open) in marks {
        if open {
            if depth == 0 {
                start = i;
            }
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
            if depth == 0 {
                out.push(&s[start..i + "</dataitem>".len()]);
            }
        }
    }
    out
}

/// 从 appmsg XML 里抠标题 / 链接 / 类型 / 来源（简单取标签内文本，不引 XML 库）。
fn parse_appmsg(text: &str) -> AppMsg {
    let mut a = AppMsg::default();
    if !text.contains("<appmsg") {
        return a;
    }
    a.title = tag(text, "title");
    a.desc = tag(text, "des").filter(|d| !d.trim().is_empty());
    a.url = tag(text, "url").filter(|u| crate::links::url_key(u).is_some());   // 微信的「请升级」占位页不算链接
    a.source = tag(text, "sourcedisplayname").or_else(|| tag(text, "appname"));
    a.sub = tag(text, "type").and_then(|t| t.trim().parse().ok());
    a.file_ext = tag(text, "fileext");
    a
}

/// 视频号卡片 → {object_id, nickname, username, avatar, desc, duration, cover, width, height}，直播（<finderLive>）多一个 live；没有编号返回 None。
/// 卡片里的视频地址没有 token（直接取返回 400），不存
fn finder_of(xml: &str) -> Option<Value> {
    let part = |t: &str| {
        let s = xml.find(&format!("<{t}>"))?;
        Some(&xml[s..xml[s..].find(&format!("</{t}>")).map_or(xml.len(), |e| s + e)])
    };
    let num_id = |f: &str, t: &str| tag(f, t).filter(|x| x.chars().all(|c| c.is_ascii_digit()));
    let Some(f) = part("finderFeed") else {
        let f = part("finderLive")?;
        return Some(json!({ "live": true, "object_id": num_id(f, "finderObjectID")?, "nickname": tag(f, "nickname"), "username": tag(f, "finderUsername"),
                            "avatar": tag(f, "headUrl"), "desc": tag(f, "desc"), "cover": tag(f, "coverUrl") }));
    };
    let id = num_id(f, "objectId")?;
    let num = |k: &str| tag(f, k).and_then(|x| x.trim().parse::<f64>().ok());
    Some(json!({ "object_id": id, "nickname": tag(f, "nickname"), "username": tag(f, "username"), "avatar": tag(f, "avatar"),
                 "desc": tag(f, "desc"), "duration": num("videoPlayDuration"), "cover": tag(f, "coverUrl").or_else(|| tag(f, "thumbUrl")),
                 "width": num("width"), "height": num("height") }))
}

/// 取第一个 `<tag>…</tag>` 里的文本，去 CDATA 和实体。
/// 消息的 source 里 <atuserlist> 有没有自己（逗号分隔的 wxid，可能包在 CDATA 里；@所有人 不算）
fn at_me(source: &str, self_wxid: &str) -> bool {
    !self_wxid.is_empty()
        && source.split("<atuserlist>").nth(1).and_then(|x| x.split("</atuserlist>").next()).is_some_and(|l| {
            l.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").split(',').any(|u| clean_wxid(u.trim()) == self_wxid)
        })
}

/// 引用回复（appmsg type 57）：被引用人、那句（不是文字的写占位）、原消息编号 svrid
fn refer_of(body: &str) -> Option<Value> {
    let r = body.split("<refermsg>").nth(1)?.split("</refermsg>").next()?;
    let id = tag(r, "svrid")?;
    let text = tag(r, "content").filter(|t| !t.trim().is_empty() && !t.trim_start().starts_with('<')).unwrap_or_else(|| "[引用的内容]".into());
    Some(json!({ "from": tag(r, "displayname").unwrap_or_default(), "text": text.chars().take(500).collect::<String>(), "id": id }))
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    let mut v = xml[s..e].trim().to_string();
    if let Some(inner) = v.strip_prefix("<![CDATA[").and_then(|x| x.strip_suffix("]]>")) {
        v = inner.to_string();
    }
    let v = unescape(&v);
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

fn unescape(v: &str) -> String {
    v.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x0A;", "\n")
        .replace("&#x0D;", "")
        .replace("&#10;", "\n")
}

fn md5_hex(s: &str) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}

/// `wxid_abc_123` → `wxid_abc`（去掉设备后缀，和微信派生 key 时用的一致）。
fn clean_wxid(wxid: &str) -> String {
    if !wxid.starts_with("wxid_") {
        return wxid.to_string();
    }
    let parts: Vec<&str> = wxid.split('_').collect();
    if parts.len() >= 3 {
        parts[..2].join("_")
    } else {
        wxid.to_string()
    }
}

/// message_content：WCDB_CT 非 0 时为 zstd 压缩的 BLOB，否则是 TEXT。
fn decompress(raw: &[u8], ct: i64) -> String {
    if ct != 0 {
        if let Ok(d) = zstd::decode_all(raw) {
            return String::from_utf8_lossy(&d).into_owned();
        }
    }
    // 没标压缩、或解压失败：可能本身就是 zstd（有些版本 ct 不可靠），再试一次
    if raw.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        if let Ok(d) = zstd::decode_all(raw) {
            return String::from_utf8_lossy(&d).into_owned();
        }
    }
    String::from_utf8_lossy(raw).into_owned()
}

fn blob_or_text(r: &rusqlite::Row, i: usize) -> Vec<u8> {
    use rusqlite::types::ValueRef;
    match r.get_ref(i) {
        Ok(ValueRef::Blob(b)) => b.to_vec(),
        Ok(ValueRef::Text(t)) => t.to_vec(),
        _ => vec![],
    }
}

// ---- 找微信数据目录 ----

/// 找不到 db_storage 时的报错。macOS 上多半是没给「完全磁盘访问」（库在微信沙盒容器里，读不了），先说这个，别让人去填路径
/// 开头保留「未找到微信数据目录」，fail_kind 按它归类
fn no_dir(msg: &str) -> String {
    #[cfg(target_os = "macos")]
    if !mac::fda_ok() {
        return "未找到微信数据目录：囤囤鼠没有「完全磁盘访问」权限，无法读取微信的数据。请在「系统设置 → 隐私与安全性 → 完全磁盘访问权限」中开启「囤囤鼠」（列表中已存在时，先选中并点击「−」移除，再重新添加；升级后旧授权失效，仅关闭再开启无效），然后彻底退出并重新打开囤囤鼠".into();
    }
    // 说清找过哪里（用户已登录、目录也在，只说「确认已登录」没用）
    #[cfg(windows)]
    {
        let looked: Vec<String> = wx_roots().iter().filter(|r| r.is_dir()).map(|r| r.display().to_string()).collect();
        let where_ = if looked.is_empty() { "各盘与文档目录下都没有 xwechat_files".to_string() } else { format!("找过 {}", looked.join("、")) };
        return format!("{msg}：{where_}。如微信存储位置已更改，请点击「选择 db_storage 目录」重新选择");
    }
    #[allow(unreachable_code)]
    msg.into()
}

/// 微信 4.x 自己记的存储位置：%APPDATA%\Tencent\xwechat\config\<哈希>.ini，内容就是「设置 → 存储位置」选的根目录
/// （Windows 实测：这台是 `E:\`，库在 E:\xwechat_files\<wxid>\db_storage；用户另一台改到 E:\Tencent\weixin 时扫不到）
#[cfg_attr(not(windows), allow(dead_code))]
fn wechat_set_roots(config: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(config) else { return vec![] };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| String::from_utf8(b).ok())
        .map(|t| t.trim().trim_matches('\0').trim().to_string())
        .filter(|t| t.len() >= 2 && t.len() < 260 && !t.contains('\n'))
        .map(|t| PathBuf::from(t).join("xwechat_files"))
        .collect()
}

/// 可能放着 xwechat_files 的地方（Windows）：先微信自己记的存储位置，再文档目录、各盘根与盘下常见的一两层
#[cfg(windows)]
fn wx_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![];
    if let Some(ad) = std::env::var_os("APPDATA") {
        roots.extend(wechat_set_roots(&PathBuf::from(ad).join("Tencent").join("xwechat").join("config")));
    }
    if let Some(up) = std::env::var_os("USERPROFILE") {
        roots.push(PathBuf::from(&up).join("Documents").join("xwechat_files"));
        roots.push(PathBuf::from(&up).join("xwechat_files"));
    }
    for c in 'C'..='Z' {
        let drive = PathBuf::from(format!("{c}:\\"));
        if !drive.is_dir() {
            continue;
        }
        roots.push(drive.join("xwechat_files"));
        roots.push(drive.join("Tencent").join("weixin").join("xwechat_files"));
        roots.push(drive.join("Tencent").join("xwechat_files"));
        // 盘根下一层（如 D:\WeChat\xwechat_files），不递归
        // ponytail: 只看一层；更深的靠微信的 ini 或手选目录
        if let Ok(rd) = std::fs::read_dir(&drive) {
            roots.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).map(|p| p.join("xwechat_files")));
        }
    }
    let mut seen = std::collections::HashSet::new();
    roots.retain(|r| seen.insert(r.to_string_lossy().to_lowercase()));
    roots
}

/// 返回含 favorite/ 与 message/ 的 db_storage 目录。先用设置里指定的，再在本机找。
/// 取到密钥的那个账号（wxid 目录名）：读收藏、聊天、图片都用它，不再每次按「最近在写」猜（切回旧账号时，旧账号最新，可钥匙是另一个账号的）。
/// 取钥成功时记下，启动时从设置 wechat_local_key_saved 读回（load_account）
static KEY_ACCT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn load_account(db: &rusqlite::Connection) {
    let w = serde_json::from_str::<Value>(&crate::store::setting(db, "wechat_local_key_saved", "")).ok().and_then(|v| v["wxid"].as_str().map(String::from));
    if let Ok(mut a) = KEY_ACCT.lock() {
        *a = w;
    }
}

fn find_db_dir(override_dir: Option<&str>) -> Option<PathBuf> {
    let acct = KEY_ACCT.lock().ok().and_then(|a| a.clone());
    pick_account(db_dir_candidates(override_dir), acct.as_deref())
}

/// 对外暴露 db_storage 目录定位：看门狗 wx_watch 据此盯目录，和读路径同一套解析，保证「盯的就是读的」。
pub fn db_dir(override_dir: Option<&str>) -> Option<PathBuf> {
    find_db_dir(override_dir)
}

fn provider_key(account:&str)->String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256,format!("nuttle-wechat:{}",clean_wxid(account)).as_bytes()).as_ref())
}
pub(crate) fn provider_identity(override_dir:Option<&str>)->Result<String,String> {
    provider_directory(override_dir).map(|(_,id)|id)
}
pub(crate) fn provider_directory(override_dir:Option<&str>)->Result<(PathBuf,String),String> {
    let dir=find_db_dir(override_dir).ok_or("当前微信账号尚未就绪，不能确认共享来源")?
        .canonicalize().map_err(|_|"微信来源目录无法解析，不能确认共享来源")?;
    let account=dir.parent().and_then(|p|p.file_name()).and_then(|s|s.to_str()).filter(|s|!s.is_empty()).ok_or("无法识别当前微信账号")?;
    let id=provider_key(account);Ok((dir,id))
}
fn message_provider(message:&Value)->Option<&str> {
    message["_provider"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))
}

/// 用户自己选的微信数据目录（微信存储位置改到别处时自动找不到）：
/// 选的是 db_storage 本身就用它；选到上一层（<wxid>）也认，补上 db_storage。不像微信库的回 None
pub fn check_dir(d: &str) -> Option<String> {
    let p = PathBuf::from(d.trim());
    [p.clone(), p.join("db_storage")]
        .into_iter()
        .find(|x| !db_dir_candidates(Some(&x.to_string_lossy())).is_empty())
        // 选到 xwechat_files 这层也认：取下面最近在写的那个账号
        .or_else(|| accounts(&[p]).into_iter().next())
        .map(|x| x.to_string_lossy().into_owned())
}

/// 有取到钥匙的账号就用它，没有（还没取过钥 / 那个账号的目录不在了）就用最近在写的
fn pick_account(cands: Vec<PathBuf>, acct: Option<&str>) -> Option<PathBuf> {
    let name = |d: &PathBuf| d.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned());
    acct.and_then(|a| cands.iter().find(|d| name(d).as_deref() == Some(a)).cloned()).or_else(|| cands.into_iter().next())
}

/// 所有像微信库的 <wxid>/db_storage，最近在写的在前；手填了目录就只有它
fn db_dir_candidates(override_dir: Option<&str>) -> Vec<PathBuf> {
    let looks_ok = |d: &Path| d.join("favorite").is_dir() || d.join("message").is_dir();
    if let Some(d) = override_dir.filter(|s| !s.is_empty()) {
        let p = PathBuf::from(d);
        return if looks_ok(&p) { vec![p] } else { vec![] };
    }
    // xwechat_files/<wxid>/db_storage —— 先微信自己记的存储位置，再各盘根、文档目录下找
    #[cfg(windows)]
    #[allow(unused_mut)]
    let mut roots: Vec<PathBuf> = wx_roots();
    #[cfg(not(windows))]
    let mut roots: Vec<PathBuf> = vec![];
    // macOS：微信 4.x 在沙盒容器里，账号库在 Documents/app_data/<wxid>/db_storage（实测 4.1.15）。
    // 读容器需要「完全磁盘访问」，否则这里 read_dir 直接 Operation not permitted，looks_ok 全 false → 返回 None
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        let c = PathBuf::from(&home).join("Library/Containers/com.tencent.xinWeChat/Data/Documents");
        roots.push(c.join("app_data")); // <wxid>/db_storage
        roots.push(c.join("app_data").join("xwechat_files")); // 其它版本的布局
        roots.push(c.join("xwechat_files"));
    }
    accounts(&roots)
}

/// 同一台电脑登过几个微信账号时，xwechat_files 下有几个 <wxid>/db_storage：最近还在写库的排前面（正在登录的微信一直在写自己的库）。
/// 原来按目录顺序拿第一个，用户另一台电脑上拿到的是去年的旧账号（wxid_hplc… 排在 wxid_v34u… 前面），
/// 钥匙是现在那个账号的，对不上旧账号的库。
/// 这只是顺序：之后读数据用钥匙对得上的那个账号（KEY_ACCT）
fn accounts(roots: &[PathBuf]) -> Vec<PathBuf> {
    let looks_ok = |d: &Path| d.join("favorite").is_dir() || d.join("message").is_dir();
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = vec![];
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for e in entries.flatten() {
            let d = e.path().join("db_storage");
            if looks_ok(&d) && !all.iter().any(|(_, x)| x == &d) {
                all.push((last_write(&d), d));
            }
        }
    }
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|(_, d)| d).collect()
}

/// db_storage 里消息库、收藏库、MMKV 中最新的修改时间
fn last_write(d: &Path) -> std::time::SystemTime {
    let mut t = std::time::UNIX_EPOCH;
    for sub in ["message", "favorite", "MMKV"] {
        let Ok(rd) = std::fs::read_dir(d.join(sub)) else { continue };
        for e in rd.flatten() {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                t = t.max(m);
            }
        }
    }
    t
}

#[cfg(test)]
#[test]
fn user_picked_dir() {
    let acct = std::env::temp_dir().join(format!("nuttle-wxpick-{}", std::process::id())).join("wxid_sampleacct0001_65bf");
    let db = acct.join("db_storage");
    std::fs::create_dir_all(db.join("message")).unwrap();
    let want = Some(db.to_string_lossy().into_owned());
    assert_eq!(check_dir(&db.to_string_lossy()), want, "选 db_storage");
    assert_eq!(check_dir(&acct.to_string_lossy()), want, "选到 wxid 这层也认");
    assert_eq!(check_dir(&acct.parent().unwrap().to_string_lossy()), want, "选到 xwechat_files 这层也认");
    assert_eq!(check_dir(&acct.parent().unwrap().parent().unwrap().to_string_lossy()), None, "再上一层不认");
    let _ = std::fs::remove_dir_all(acct.parent().unwrap());
}

/// 微信「存储位置」改到自定义目录（如 E:\\Tencent\\weixin）：读它的 ini 找到 <根>\\xwechat_files
#[cfg(test)]
#[test]
fn reads_wechat_storage_setting() {
    let base = std::env::temp_dir().join(format!("nuttle-wxini-{}", std::process::id()));
    let (config, root) = (base.join("config"), base.join("Tencent").join("weixin"));
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(root.join("xwechat_files").join("wxid_a_1").join("db_storage").join("message")).unwrap();
    std::fs::write(config.join("51a1fffea11325a1e4104c6b3de47af7.ini"), root.to_string_lossy().as_bytes()).unwrap();
    std::fs::write(config.join("other.dat"), b"x").unwrap();
    let roots = wechat_set_roots(&config);
    assert_eq!(roots, vec![root.join("xwechat_files")]);
    assert_eq!(accounts(&roots), vec![root.join("xwechat_files").join("wxid_a_1").join("db_storage")]);
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(test)]
#[test]
fn picks_the_account_still_being_written() {
    let root = std::env::temp_dir().join(format!("nuttle-wxacct-{}", std::process::id()));
    let mk = |acct: &str, secs_ago: u64| {
        let m = root.join(acct).join("db_storage").join("message");
        std::fs::create_dir_all(&m).unwrap();
        let f = m.join("message_0.db");
        std::fs::write(&f, b"x").unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(at).unwrap();
    };
    mk("wxid_sampleacct0002_0283", 400 * 86400);   // 旧账号，名字排在前面
    mk("wxid_sampleacct0003_334d", 60);            // 正在用的账号
    std::fs::create_dir_all(root.join("all_users")).unwrap();   // 不是账号的目录不算
    let all = accounts(std::slice::from_ref(&root));
    assert_eq!(all.len(), 2, "all_users 不算账号");
    let name = |d: &PathBuf| d.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(name(&all[0]), "wxid_sampleacct0003_334d", "最近在写的排前面");
    // 还没取过钥：用最近在写的；钥匙是旧账号的（切回旧账号取的钥）：哪怕新账号更新，也用旧账号
    assert_eq!(name(&pick_account(all.clone(), None).unwrap()), "wxid_sampleacct0003_334d");
    assert_eq!(name(&pick_account(all.clone(), Some("wxid_sampleacct0002_0283")).unwrap()), "wxid_sampleacct0002_0283");
    assert_eq!(name(&pick_account(all, Some("wxid_gone")).unwrap()), "wxid_sampleacct0003_334d", "钥匙的账号目录不在了就退回最近在写的");
    let _ = std::fs::remove_dir_all(&root);
}

// macOS：只保留「完全磁盘访问」检查 / 打开设置页（权限检查，非取钥）。取钥不在本程序里，由外部工具完成。
#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CONTAINER: &str = "Library/Containers/com.tencent.xinWeChat/Data/Documents";

    /// 读库要「完全磁盘访问」（库在微信沙盒容器里）。没授权时 read_dir 报 PermissionDenied。
    pub fn fda_ok() -> bool {
        let Some(home) = std::env::var_os("HOME") else { return true };
        match std::fs::read_dir(PathBuf::from(home).join(CONTAINER)) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
        }
    }

    /// 打开「完全磁盘访问权限」设置页，并在访达里定位本 app，方便用户拖进去。
    pub fn open_fda_settings() {
        let _ = Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles").spawn();
        let app = std::env::current_exe().ok().and_then(|e| e.ancestors().nth(3).map(Path::to_path_buf)).filter(|p| p.extension().is_some_and(|x| x == "app"));
        if let Some(app) = app {
            let _ = Command::new("open").arg("-R").arg(app).spawn();
        }
    }
}

// ---- 同步编排 ----

/// 列出所有聊天会话（只解密 session.db + contact.db 两个小库，不碰 ~2GB 的 message 大库）：
/// 显示名（备注>昵称>username）、最后消息摘要、最后时间、未读数、是否群。供用户勾选要读入分析的会话。
pub fn chats(dir_override: Option<&str>, tmp_dir: &Path) -> Result<Value, String> {
    let _g = wx_lock();
    let dir = find_db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage），需确认微信 4.x 已登录"))?;
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;
    std::fs::create_dir_all(tmp_dir).map_err(|e| e.to_string())?;
    let tmp = tmp_dir.join("wechat-chats.tmp");

    let names = read_contact_names(&dir, &tmp, &keys)?;

    // 会话列表：session.db 的 SessionTable，按最近活跃排序
    let chats = {
        let c = open_db(&dir.join("session").join("session.db"), &tmp, &keys)?;
        // 旧版微信没有「最后一条是什么类型」这两列时照旧，摘要空着
        let kind = if c.prepare("SELECT last_msg_type, last_msg_sub_type FROM SessionTable LIMIT 0").is_ok() { "COALESCE(last_msg_type,0), COALESCE(last_msg_sub_type,0)" } else { "0, 0" };
        let mut st = c
            .prepare(&format!("SELECT username, COALESCE(summary,''), COALESCE(last_timestamp,0), COALESCE(unread_count,0), {kind} FROM SessionTable ORDER BY sort_timestamp DESC"))
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map([], |r| {
                let sum: String = r.get(1)?;
                Ok((r.get::<_, String>(0)?, if sum.trim().is_empty() { last_label(r.get(4)?, r.get(5)?) } else { sum }, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
            })
            .map_err(|e| e.to_string())?;
        let mut v = vec![];
        for row in rows.flatten() {
            let (username, summary, last_ts, unread) = row;
            // 跳过公众号（gh_）和系统/服务账号。文件传输助手留着：人拿它给自己记待办，可以开 AI 跟进
            if username.starts_with("gh_")
                || matches!(username.as_str(), "weixin" | "newsapp" | "floatbottle" | "fmessage" | "medianote" | "qqmail" | "tmessage" | "qmessage" | "mphelper")
            {
                continue;
            }
            let name = chat_name(&names, &username);
            // sys：通讯录里没有、名字是按身份给的微信自带入口（界面悬停给原 ID）；文件传输助手照旧不算
            let sys = !names.contains_key(&username) && username != "filehelper" && name != username;
            v.push(json!({
                "username": username,
                "name": name,
                "sys": sys,
                "summary": summary.chars().take(40).collect::<String>(),
                "last_time": last_ts,
                "unread": unread,
                "is_group": username.ends_with("@chatroom"),
            }));
        }
        v
    };
    let _ = std::fs::remove_file(&tmp);

    Ok(json!({ "total": chats.len(), "chats": chats }))
}

/// 最后一条是图片、语音这类时微信不写摘要：按类型给占位，和微信列表里看到的一样；文本、系统提示、认不出的不猜
fn last_label(kind: i64, sub: i64) -> String {
    match msg_type(kind, &AppMsg { sub: Some(sub), ..Default::default() }).as_str() {
        "文本" | "系统" | "其他" => String::new(),
        t => format!("[{t}]"),
    }
}

#[cfg(test)]
#[test]
fn last_label_names_media_only() {
    assert_eq!([last_label(3, 0), last_label(34, 0), last_label(49, 6)], ["[图片]", "[语音]", "[文件]"]);
    assert_eq!([last_label(0, 0), last_label(1, 0), last_label(10000, 0)], ["", "", ""], "没有类型、文本、系统提示不猜");
}

/// 会话显示名：备注 > 昵称；通讯录里没有的几个微信自带入口按真实摘要核过的身份给名字（G05）。
/// 只改显示：username（稳定 ID）不变，原话定位、跟进与绑定都按 ID；界面搜索也能按原 ID 搜
fn chat_name(names: &std::collections::HashMap<String, String>, u: &str) -> String {
    if let Some(n) = names.get(u) {
        return n.clone();
    }
    match u {
        "filehelper" => "文件传输助手",
        "brandsessionholder" => "公众号",                  // 摘要是「公众号名: 最新一篇」
        "brandservicesessionholder" => "服务号消息",       // 摘要是服务号推送
        "@placeholder_foldgroup" => "折叠的群聊",          // 微信把折叠的群收进这一个入口，自己没有摘要
        "@opencustomerservicemsg" => "微信客服消息",       // 摘要是商家客服发来的
        _ if u.ends_with("@qy_u") => "企业微信联系人",     // 通讯录里没有名字的企业微信联系人
        _ => return u.to_string(),
    }
    .to_string()
}

#[cfg(test)]
#[test]
fn chat_name_keeps_contacts_and_ids() {
    let names = std::collections::HashMap::from([("wxid_a".to_string(), "老王".to_string()), ("brandsessionholder".to_string(), "订阅号".to_string())]);
    assert_eq!(chat_name(&names, "wxid_a"), "老王");
    assert_eq!(chat_name(&names, "brandsessionholder"), "订阅号", "通讯录里有名字就用通讯录的");
    assert_eq!(chat_name(&Default::default(), "@placeholder_foldgroup"), "折叠的群聊");
    assert_eq!(chat_name(&Default::default(), "ww_1_2@qy_u"), "企业微信联系人");
    assert_eq!(chat_name(&Default::default(), "wxid_unknown"), "wxid_unknown", "认不出的照旧显示原 ID");
}

/// chat_room.ext_buffer（protobuf）里的成员，按顺序：字段 1 重复，每个成员里字段 1 = wxid、字段 2 = 群昵称（可能没有）。
/// 只认这两个字段，其余跳过；读坏了就返回已读到的部分
fn room_members(buf: &[u8]) -> Vec<(String, String)> {
    fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
        let (mut r, mut s) = (0u64, 0);
        while *i < b.len() && s < 64 {
            let x = b[*i];
            *i += 1;
            r |= u64::from(x & 0x7f) << s;
            if x < 0x80 {
                return Some(r);
            }
            s += 7;
        }
        None
    }
    // 一层字段：(字段号, 长度定界的字节)；varint 字段只跳过
    fn fields(b: &[u8]) -> Vec<(u64, &[u8])> {
        let (mut i, mut out) = (0, vec![]);
        while i < b.len() {
            let Some(key) = varint(b, &mut i) else { break };
            match key & 7 {
                0 => {
                    if varint(b, &mut i).is_none() {
                        break;
                    }
                }
                2 => {
                    let Some(n) = varint(b, &mut i).and_then(|n| usize::try_from(n).ok()) else { break };
                    let Some(v) = b.get(i..i.saturating_add(n)) else { break };
                    out.push((key >> 3, v));
                    i += n;
                }
                _ => break,
            }
        }
        out
    }
    fields(buf)
        .into_iter()
        .filter(|(f, _)| *f == 1)
        .filter_map(|(_, m)| {
            let fs = fields(m);
            let get = |n: u64| fs.iter().find(|(f, _)| *f == n).map(|(_, v)| String::from_utf8_lossy(v).into_owned());
            get(1).filter(|u| !u.is_empty()).map(|u| (u, get(2).unwrap_or_default()))
        })
        .collect()
}

type Names = std::sync::Arc<std::collections::HashMap<String, String>>;
/// 上次读好的通讯录，和当时文件的样子。关掉「微信本机数据」时一起清
static CONTACTS: std::sync::Mutex<Option<(String, Names)>> = std::sync::Mutex::new(None);
/// 路径，加上库的样子：都一样就是同一份
fn contact_sig(src: &Path) -> String {
    format!("{}|{}", src.display(), db_sig(src))
}

/// 解密 contact.db 读「username → 显示名（备注 > 昵称 > username）」。
/// 通讯录很少变，没变就用上次读的：原来每读一次会话都把这 50 多 MB 的库连同群成员整份读一遍，常年占掉两成 CPU
fn read_contact_names(dir: &Path, tmp: &Path, keys: &WxKeys) -> Result<Names, String> {
    let src = dir.join("contact").join("contact.db");
    let sig = contact_sig(&src); // 取在读之前：读的时候又变了，下次对不上会再读
    let mut last = CONTACTS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((s, m)) = last.as_mut() {
        if *s == sig {
            return Ok(m.clone());
        }
        // 微信改完约 10 秒后存盘，文件又变一次、内容没变：不重读（原来改一次读两遍）。只有这里跟这个库，所以「没有新内容」作数
        let (_, news) = follow_db(&src, tmp, keys)?;
        NEWS.fetch_or(news, std::sync::atomic::Ordering::SeqCst);
        if !news {
            *s = sig;
            return Ok(m.clone());
        }
    }
    *last = None; // 有新内容：万一没读成，下次照样要读
    drop(last);
    let (mut m, mut nick) = (std::collections::HashMap::new(), std::collections::HashMap::new());
    {
        let c = open_db(&src, tmp, keys)?;
        // 显示名（备注在前）和群里用的昵称（昵称在前）一遍读完：这张表几十 MB，读一遍 0.5 秒
        let mut st = c
            .prepare("SELECT username, COALESCE(NULLIF(remark,''), NULLIF(nick_name,''), username), COALESCE(NULLIF(nick_name,''), NULLIF(remark,''), username) FROM contact")
            .map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(|e| e.to_string())?;
        for (u, shown, own) in rows.flatten() {
            nick.insert(u.clone(), own);
            m.insert(u, shown);
        }
        // 没起名字的群（微信里显示成「成员甲、成员乙」）：联系人表里昵称为空，只剩 xxx@chatroom，搜不到。
        // 按微信的显示方式拼：chat_room.ext_buffer 里按顺序是成员，每人优先用群昵称，没有就用他的昵称（不是你给的备注——
        // 实测备注 / 昵称为「al」的成员，微信群名里显示的是他的群昵称「菜鸡程序员」）；去掉自己，前三个，「、」连接。
        // 表结构对不上（旧版微信）就跳过，名字照旧
        let me = clean_wxid(&dir.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let rooms: Vec<(String, Vec<u8>)> = c
            .prepare("SELECT username, ext_buffer FROM chat_room")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default())))?.collect())
            .unwrap_or_default();
        for (room, ext) in rooms {
            if m.get(&room).is_some_and(|n| *n != room) {
                continue;
            }
            let names: Vec<String> = room_members(&ext)
                .into_iter()
                .filter(|(u, _)| *u != me)
                .take(3)
                .map(|(u, shown)| if shown.is_empty() { nick.get(&u).cloned().unwrap_or(u) } else { shown })
                .collect();
            if !names.is_empty() {
                m.insert(room, names.join("、"));
            }
        }
    }
    let _ = std::fs::remove_file(tmp);
    let m = Names::new(m);
    *CONTACTS.lock().unwrap_or_else(|p| p.into_inner()) = Some((sig, m.clone()));
    Ok(m)
}

/// 读一张会话表的最近 limit 条消息，每条带微信排消息的序号。real_sender_id 经本分片 Name2Id → username → 显示名；
/// 发送者 username == 登录账号 self_wxid 则标记为「我」（对话框里排右边）。
fn read_chat_msgs(c: &Connection, table: &str, names: &std::collections::HashMap<String, String>, self_wxid: &str, limit: usize) -> Result<Vec<(i64, Value)>, String> {
    let has = |cols: &str| c.prepare(&format!("SELECT {cols} FROM [{table}] LIMIT 0")).is_ok();
    // source 里的 <atuserlist> 是这条 @ 了谁（「@你」块）；老表没有这两列就不取，免得整张表读不出来
    let src = if has("source, WCDB_CT_source") { "source, COALESCE(WCDB_CT_source,0)" } else { "NULL, 0" };
    // sort_seq 是微信自己排消息的序号，有索引。按时间排要扫整张表（十几万条的群 2 秒），同一秒发的几条顺序还会反
    let by = if has("sort_seq") { "sort_seq" } else { "create_time*1000" };
    let sql = format!("SELECT local_type, create_time, COALESCE(real_sender_id,0), message_content, COALESCE(WCDB_CT_message_content,0), packed_info_data, COALESCE(server_id,0), {src}, {by} FROM [{table}] ORDER BY {by} DESC LIMIT {limit}");
    let mut st = c.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0).unwrap_or(0), r.get::<_, i64>(1).unwrap_or(0), r.get::<_, i64>(2).unwrap_or(0), blob_or_text(r, 3), r.get::<_, i64>(4).unwrap_or(0), blob_or_text(r, 5), r.get::<_, i64>(6).unwrap_or(0), blob_or_text(r, 7), r.get::<_, i64>(8).unwrap_or(0), r.get::<_, i64>(9).unwrap_or(0))))
        .map_err(|e| e.to_string())?;
    // 编号 → 发送者：只查出现过的那几个（整张表上万行，每片每次读一遍要几十毫秒）。第一列是 username，各片列名不一样
    let mut who = c.prepare("SELECT * FROM Name2Id WHERE rowid=?1").ok();
    let mut n2i: std::collections::HashMap<i64, String> = Default::default();
    let mut v = vec![];
    for row in rows.flatten() {
        let (ty, ts, sid, raw, ct, packed, svr, src, src_ct, seq) = row;
        let text = decompress(&raw, ct);
        let body = strip_sender(&text);
        let app = parse_appmsg(body);
        let su = n2i.entry(sid).or_insert_with(|| who.as_mut().and_then(|s| s.query_row([sid], |r| r.get(0)).ok()).unwrap_or_default()).clone();
        let is_self = !su.is_empty() && clean_wxid(&su) == self_wxid;
        let from_id = clean_wxid(&su).to_string();
        let from = if is_self {
            "我".to_string()
        } else if su.is_empty() {
            String::new()
        } else {
            names.get(&su).cloned().unwrap_or(su)
        };
        let kind = msg_type(ty, &app);
        // 文本直接显示；appmsg（链接/文件等）显示标题；其它（图片/语音/通话…）显示类型占位，不露原始 XML
        let system = kind == "系统";
        let msg_text = if ty == 1 {
            // 长消息整条留着（以前截在 500 字，长文只剩半截）；上限只防异常数据
            body.chars().take(TEXT_MAX).collect()
        } else if system {
            Some(sys_text(body)).filter(|t| !t.is_empty()).unwrap_or_else(|| "[系统消息]".into())
        } else if let Some(t) = bare_text(ty, &app, body) {
            format!("[{kind}] {}", t.chars().take(TEXT_MAX).collect::<String>())
        } else if let Some(t) = app.title.clone().filter(|s| !s.is_empty()) {
            t
        } else {
            format!("[{kind}]")
        };
        let mut m = json!({ "ts": ts, "time": norm_ts(ts), "from": if system { String::new() } else { from }, "from_id": if system { String::new() } else { from_id }, "self": is_self && !system, "system": system, "type": kind, "text": msg_text,
            "_provider":(!self_wxid.is_empty()).then(||provider_key(self_wxid)) });
        // 消息编号（引用回复靠它对上原消息）、@ 了你、引用了谁的哪句（「@你」块由程序拼，回过的变淡带你回的那句）
        if svr != 0 {
            m["svr"] = json!(svr.to_string());
        }
        if !is_self && at_me(&decompress(&src, src_ct), self_wxid) {
            m["at_me"] = json!(true);
        }
        if let Some(q) = refer_of(body) {
            m["quote"] = q;
        }
        // 链接、公众号文章：带上地址与来源（跨平台认同一条）
        if let Some(u) = &app.url {
            m["url"] = json!(u);
            m["link_source"] = json!(app.source);
            m["link_desc"] = json!(app.desc);
        }
        // 视频号卡片：作者、完整描述、时长、封面、视频编号在 <finderFeed> 里；卡片标题只是「当前微信版本不支持展示该内容」
        if kind == "视频号" {
            if let Some(f) = finder_of(body) {
                m["finder"] = f;
            }
        }
        if app.sub == Some(19) {
            let items = record_items(body);
            if !items.is_empty() {
                m["record"] = json!(items);
            }
        }
        // 语音：声音在 media_*.db 的 VoiceInfo，按 server_id 取；时长（毫秒）在 <voicemsg voicelength="…">
        if ty & 0xFFFF_FFFF == 34 && svr != 0 {
            m["voice"] = json!(svr.to_string());
            if let Some(ms) = body.split("voicelength=\"").nth(1).and_then(|x| x.split('"').next()).and_then(|x| x.parse::<i64>().ok()) {
                m["secs"] = json!((ms + 500) / 1000);
            }
        }
        // 图片、视频：文件名用的 md5 在 packed_info_data 里，界面按它取
        if ty == 3 || ty == 43 {
            if let Some(h) = packed_md5(&packed) {
                m[if ty == 3 { "img" } else { "video" }] = json!(h);
            }
        }
        if app.sub == Some(6) {
            m["file"] = json!({"name": app.title, "md5": tag(body,"md5"),
                "size": tag(body,"totallen").and_then(|s|s.parse::<u64>().ok())});
        }
        v.push((seq, m));
    }
    Ok(v)
}

/// 一个消息分片：从什么时候开始的、有哪些会话表，和看的时候库的样子
struct Shard {
    sig: String,
    start: i64,
    chats: std::collections::HashSet<String>,
}

/// 这次运行里看过的分片。库没变、又没有要找的会话，就不用打开：光读一片的结构就要几十毫秒，
/// 而多数会话只在一两片里、旧的几片很少再变
fn shards_seen() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<PathBuf, Shard>> {
    static SEEN: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Shard>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    SEEN.lock().unwrap_or_else(|p| p.into_inner())
}

/// 打开一个消息分片，记下它从什么时候开始、有哪些会话
fn open_shard(src: &Path, tmp: &Path, keys: &WxKeys) -> Result<Connection, String> {
    let sig = db_sig(src); // 取在读之前：读的时候又变了，下次对不上会再读
    let c = open_db(src, tmp, keys)?;
    let chats = c
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'Msg\\_%' ESCAPE '\\'")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())?;
    let start = c.query_row("SELECT * FROM Timestamp LIMIT 1", [], |r| r.get(0)).unwrap_or(0);
    shards_seen().insert(src.to_path_buf(), Shard { sig, start, chats });
    Ok(c)
}

/// 读入选中会话的消息：消息按时间散在多个 message 分片，逐片解密、读每个会话的 Msg_<md5(username)> 表，
/// 合并后按时间倒序截到上限，每会话入一条记录。首次解密 ~2GB 几分钟。
/// 遍历 message 分片（从新到旧，某会话读够 limit 就不再解密更老分片），读出指定会话的消息。
/// 返回每会话的最近 limit 条，从新到旧。
fn read_chats_from_shards(dir: &Path, tmp: &Path, keys: &WxKeys, usernames: &[String], names: &std::collections::HashMap<String, String>, limit: usize) -> Result<std::collections::HashMap<String, Vec<Value>>, String> {
    let resolved=dir.canonicalize().map_err(|_|"微信来源目录无法解析")?;
    let dir=resolved.as_path();
    // 自己在 Name2Id 里的 user_name 不带设备后缀（wxid_xxx），而目录名带（wxid_xxx_218a），比对前都清洗
    let self_wxid = clean_wxid(&dir.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let targets: Vec<(String, String)> = usernames.iter().map(|u| (u.clone(), format!("Msg_{}", md5_hex(u)))).collect();
    let mut by_user: std::collections::HashMap<String, Vec<(i64, Value)>> = usernames.iter().map(|u| (u.clone(), vec![])).collect();

    let mut shards: Vec<PathBuf> = vec![];
    if let Ok(rd) = std::fs::read_dir(dir.join("message")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("message_") && n.ends_with(".db") && n["message_".len()..n.len() - 3].chars().all(|c| c.is_ascii_digit()) {
                shards.push(e.path());
            }
        }
    }
    // 正在写的那片最新，看文件时间就知道；旧的几片微信也会改到，已经知道不是最新的不算
    shards.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
    let start = |p: &PathBuf| shards_seen().get(p).map(|s| s.start);
    let last = shards.iter().filter_map(start).max();
    if let Some(i) = shards.iter().position(|p| start(p).is_none_or(|s| Some(s) == last)) {
        shards[..=i].rotate_right(1);
    }
    let skip = |p: &Path, e: &str| crate::elog!("[nuttle] 微信消息库 {} 读不出，跳过：{e}", p.display());
    for i in 0.. {
        let pending: Vec<&(String, String)> = targets.iter().filter(|(u, _)| by_user.get(u).map_or(0, |v| v.len()) < limit).collect();
        if pending.is_empty() {
            break;
        }
        // 再往前的按各片从什么时候开始的排：按文件时间读、够了条数就停，中间会漏掉一整年
        if i == 1 {
            let mut older = shards.split_off(1);
            older.retain(|p| start(p).is_some() || open_shard(p, tmp, keys).map_err(|e| skip(p, &e)).is_ok());
            older.sort_by_key(|p| std::cmp::Reverse(start(p)));
            shards.append(&mut older);
        }
        let Some(shard) = shards.get(i) else { break };
        if shards_seen().get(shard).is_some_and(|s| s.sig == db_sig(shard) && !pending.iter().any(|(_, t)| s.chats.contains(t))) {
            continue;
        }
        let c = match open_shard(shard, tmp, keys) {
            Ok(c) => c,
            // 最新的一片读不出就报错：当成读完了，会把已有的缓存盖成只剩旧消息。更早的几片跳过，别的消息照看
            Err(e) if i > 0 => {
                skip(shard, &e);
                continue;
            }
            Err(e) => return Err(e),
        };
        for (u, table) in &pending {
            if shards_seen().get(shard).is_some_and(|s| s.chats.contains(table)) {
                let got = read_chat_msgs(&c, table, names, &self_wxid, limit);
                if let Err(e) = &got {
                    // 原来静默跳过：这个会话在这个分片里的消息全丢，界面上看着像「没有更早的消息」
                    crate::elog!("[nuttle] 微信会话 {table} 在一个分片里读不出，跳过：{e}");
                }
                if let Ok(msgs) = got {
                    if let Some(bucket) = by_user.get_mut(u) {
                        bucket.extend(msgs);
                    }
                }
            }
        }
        drop(c);
        let _ = std::fs::remove_file(tmp);
    }
    // 调用方不要再按时间排：同一秒发的几条会乱
    Ok(by_user.into_iter().map(|(u, mut v)| {
        v.sort_by_key(|(seq, _)| std::cmp::Reverse(*seq));
        v.truncate(limit);
        (u, v.into_iter().map(|(_, m)| m).collect())
    }).collect())
}

/// 读入选中会话的消息入库供分析。limit = 每会话最多条数（UI 传 2000 或「全部」的大数）。
/// 解密读消息（首次几分钟）时不拿全局库锁，每个会话入库时才拿一下（原来整段都在锁里，读入期间采集写入与所有按钮都在排队）
pub fn import_chats(app: &crate::store::Shared, dir_override: Option<&str>, tmp_dir: &Path, usernames: &[String], limit: usize) -> Result<Value, String> {
    let generation = chat_access(&app.db())?;
    let _g = wx_lock();
    let dir = find_db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage）"))?;
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;
    if usernames.is_empty() {
        return Err("未选中任何会话".into());
    }
    std::fs::create_dir_all(tmp_dir).map_err(|e| e.to_string())?;
    let tmp = tmp_dir.join("wechat-import.tmp");
    let names = read_contact_names(&dir, &tmp, &keys)?;
    let by_user = read_chats_from_shards(&dir, &tmp, &keys, usernames, &names, limit)?;

    let (mut chats_n, mut total_msgs) = (0usize, 0usize);
    for (u, msgs) in by_user {
        if msgs.is_empty() {
            continue;
        }
        let name = chat_name(&names, &u);
        let db = app.db();
        check_chat_access(&db, generation)?;
        total_msgs += ingest_msgs(&db, &u, &name, &msgs).map_err(|e| e.to_string())?;
        chats_n += 1;
    }
    Ok(json!({ "chats": chats_n, "messages": total_msgs }))
}

/// 历史消息的弱编号回退；带原始svr的新消息由default_message_id和message_ids解析。
pub fn msg_id(username: &str, from: &str, ts: i64, text: &str) -> String {
    format!("{username}:{}", &md5_hex(&format!("{from}\u{1}{ts}\u{1}{text}"))[..12])
}

/// Original WeChat server IDs survive renamed senders and distinguish identical same-second
/// messages. Keep existing Nuttle IDs when strengthening an old, unnumbered history entry.
pub(crate) fn server_id(message: &Value) -> Option<String> {
    let text=message["svr"].as_str()?;
    if let Some(digits)=text.strip_prefix('-') {
        if digits.is_empty()||!digits.bytes().all(|b|b.is_ascii_digit()){return None}
        // SQLite exposes this native 64-bit identifier as i64. Preserve the same bits when
        // another reader uses its unsigned representation; zero alone means no server ID.
        return text.parse::<i64>().ok().filter(|n|*n!=0).map(|n|(n as u64).to_string())
    }
    text.parse::<u64>().ok().filter(|n|*n!=0&&!text.is_empty()&&text.bytes().all(|b|b.is_ascii_digit())).map(|n|n.to_string())
}
pub(crate) fn default_message_id(username: &str, message: &Value) -> String {
    server_id(message).map(|id|match message_provider(message){Some(p)=>format!("{username}:wx:{p}:svr:{id}"),None=>format!("{username}:svr:{id}")}).unwrap_or_else(||
        msg_id(username,message["from"].as_str().unwrap_or(""),message["ts"].as_i64().unwrap_or(0),message["text"].as_str().unwrap_or("")))
}
fn message_content(m:&Value)->String {
    let text=m["text"].as_str().unwrap_or("");
    match m["record"].as_array().filter(|r|!r.is_empty()) {
        Some(rec)=>{
            let inner:Vec<String>=rec.iter().map(|x|format!("{}：{}",x["from"].as_str().unwrap_or(""),x["text"].as_str().unwrap_or(""))).collect();
            crate::insights::cut(&format!("{text}\n{}",inner.join("\n")),3000)
        }
        // 视频号的标题只是「当前微信版本不支持展示该内容」
        None if m["finder"].is_object()=>{
            let f=|k:&str|m["finder"][k].as_str().unwrap_or("");
            let line=format!("{} · {}：{}",if m["finder"]["live"]==true{"视频号直播"}else{"视频号"},f("nickname"),f("desc"));
            crate::insights::cut(line.trim_end_matches('：'),3000)
        }
        None=>text.to_string(),
    }
}

fn message_ids(db: &Connection, username: &str, messages: &[Value]) -> rusqlite::Result<Vec<String>> {
    use std::collections::{HashMap, HashSet};
    if messages.is_empty() {return Ok(vec![])}
    let (lo,hi)=messages.iter().filter_map(|m|m["ts"].as_i64()).fold((i64::MAX,i64::MIN),|(lo,hi),t|(lo.min(t),hi.max(t)));
    let mut statement=db.prepare("SELECT e.id,CAST(json_extract(e.data,'$.create_time') AS INTEGER),
        COALESCE(json_extract(r.locator,'$.text'),json_extract(e.data,'$.content'),''),r.server_id,r.provider_id
        FROM entities e LEFT JOIN wechat_message_refs r ON r.chat_id=?1 AND r.entity_id=e.id
        WHERE e.platform='wechat-local' AND e.kind='message' AND json_extract(e.data,'$.chat_id')=?1
        AND CAST(json_extract(e.data,'$.create_time') AS INTEGER) BETWEEN ?2 AND ?3 ORDER BY e.rowid")?;
    let existing=statement.query_map(rusqlite::params![username,lo,hi],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,Option<String>>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut strong:HashMap<(Option<String>,String),String>=existing.iter().filter_map(|(id,_,_,svr,p)|svr.as_ref().map(|svr|((p.clone(),svr.clone()),id.clone()))).collect();
    let mut legacy:HashMap<(Option<String>,i64,String),Vec<String>>=HashMap::new();
    for (id,ts,text,svr,p) in existing {if svr.is_none(){legacy.entry((p,ts,text)).or_default().push(id);}}
    let mut claimed=HashSet::new();
    Ok(messages.iter().map(|message|{
        let ts=message["ts"].as_i64().unwrap_or(0);
        let text=message["text"].as_str().unwrap_or("");
        let provider=message_provider(message).map(String::from);
        let weak=msg_id(username,message["from"].as_str().unwrap_or(""),ts,text);
        let old=legacy.get(&(provider.clone(),ts,text.to_string())).or_else(||legacy.get(&(provider.clone(),ts,message_content(message))))
            .or_else(||legacy.get(&(None,ts,text.to_string()))).or_else(||legacy.get(&(None,ts,message_content(message))));
        if let Some(svr)=server_id(message) {
            if let Some(id)=strong.get(&(provider.clone(),svr.clone())).or_else(||strong.get(&(None,svr.clone()))){return id.clone()}
            let id=old.and_then(|ids|ids.iter().find(|id|**id==weak&&!claimed.contains(*id))
                .or_else(||ids.iter().find(|id|!claimed.contains(*id)))).cloned()
                .unwrap_or_else(||default_message_id(username,message));
            claimed.insert(id.clone());strong.insert((provider,svr),id.clone());id
        } else {
            old.and_then(|ids|ids.first()).cloned().unwrap_or(weak)
        }
    }).collect())
}

fn native_locator(message:&Value)->Value {
    let mut locator=json!({"text":message["text"].as_str().unwrap_or(""),"content":message_content(message),
        "create_time":message["ts"],"nickname":message["from"].as_str().unwrap_or(""),"self":message["self"]==true,
        "type":message["type"].as_str().unwrap_or("其他")});
    if let Some(url)=message["url"].as_str().and_then(safe_message_url){locator["url"]=json!(url);}
    if let Some(source)=message["link_source"].as_str().filter(|s|s.chars().count()<=200){locator["link_source"]=json!(source);}
    if let Some(svr)=server_id(message){locator["svr"]=json!(svr);}
    for field in ["img","video"] {
        if let Some(hash)=message[field].as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())) {
            locator[field]=json!(hash.to_ascii_lowercase());
        }
    }
    if let Some(voice)=message["voice"].as_str().and_then(|s|s.parse::<i64>().ok()).filter(|n|*n!=0){locator["voice"]=json!(voice.to_string());}
    if let Some(file)=message["file"].as_object() {
        let mut safe=json!({});
        if let Some(name)=file.get("name").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.chars().count()<=255&&!s.contains(['/', '\\', ':', '\0'])){safe["name"]=json!(name);}
        if let Some(md5)=file.get("md5").and_then(Value::as_str).filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())){safe["md5"]=json!(md5.to_ascii_lowercase());}
        if let Some(size)=file.get("size").and_then(Value::as_u64){safe["size"]=json!(size);}
        locator["file"]=safe;
    }
    locator
}

pub(crate) fn safe_message_url(value:&str)->Option<String> {
    if value.len()>8192{return None}
    let url=reqwest::Url::parse(value).ok()?;
    (matches!(url.scheme(),"http"|"https")&&url.username().is_empty()&&url.password().is_none()).then(||url.to_string())
}

fn identify_cached(data:&Path, chat:&mut Value)->Result<(),String> {
    let path=data.join(crate::store::DB_FILE);
    if !path.exists(){return Ok(())}
    let db=crate::store::open_reader(&path).map_err(|e|e.to_string())?;
    let username=chat["username"].as_str().unwrap_or("").to_string();
    if let Some(messages)=chat["messages"].as_array_mut() {
        let ids=message_ids(&db,&username,messages).map_err(|e|e.to_string())?;
        for (message,id) in messages.iter_mut().zip(ids){message["id"]=json!(id);}
    }
    Ok(())
}

/// 会话消息存进囤囤鼠：平台包 wechat-local 的会话卡 + 消息卡，搜索、关键词命中、洞察、每日整理都读这一份。
/// 优先原始svr强身份，沿用历史entity_id；无svr才回退旧规则。系统提示不存，返回这次交来的消息条数。
pub fn ingest_msgs(db: &Connection, username: &str, name: &str, msgs: &[Value]) -> rusqlite::Result<usize> {
    let id_of = |from: &str, ts: i64, text: &str| msg_id(username, from, ts, text);
    let mut truncated = vec![];
    let kept:Vec<Value>=msgs.iter().filter(|m|m["system"]!=true).cloned().collect();
    let ids=message_ids(db,username,&kept)?;
    let rows: Vec<Value> = kept
        .iter()
        .zip(ids)
        .map(|(m,id)| {
            let (ts, from, text) = (m["ts"].as_i64().unwrap_or(0), m["from"].as_str().unwrap_or(""), m["text"].as_str().unwrap_or(""));
            if text.chars().count() > OLD_TEXT_MAX {
                truncated.push(id_of(from, ts, &text.chars().take(OLD_TEXT_MAX).collect::<String>()));
            }
            // 合并转发：正文带上里面每条「发送人：内容」，整理事项、搜索、原话核对都看得到；id 仍按标题算
            let content = message_content(m);
            json!({ "id": id, "chat_id": username,
                    "nickname": from, "content": content, "create_time": ts, "type": m["type"], "self": m["self"],
                    "url": m["url"], "link_source": m["link_source"] })
        })
        .collect();
    if rows.is_empty() {
        return Ok(0);
    }
    let ts = crate::store::now();
    let tx = db.unchecked_transaction()?;
    for id in &truncated {
        tx.execute("DELETE FROM entities WHERE platform='wechat-local' AND kind='message' AND id=?1", [id])?;
    }
    // 前读入的链接消息没有 url：重读时先原地补上，走入库会因多了文字字段给每条存一个旧版本
    for r in rows.iter().filter(|r| r["url"].is_string()) {
        tx.execute(
            "UPDATE entities SET data=json_set(data,'$.url',?2,'$.link_source',?3) WHERE platform='wechat-local' AND kind='message' AND id=?1 AND json_extract(data,'$.url') IS NULL",
            rusqlite::params![r["id"].as_str(), r["url"].as_str(), r["link_source"].as_str()],
        )?;
    }
    crate::store::ingest_rows(&tx, &[json!({ "url": "https://wechat.local/nuttle/wechat-local/messages", "source": "wechat-local", "ts": ts, "body": json!({ "messages": rows }).to_string() })])?;
    for (row,message) in rows.iter().zip(&kept) {
        if username.ends_with("@chatroom") {
            if let Some(parts) = message["record"].as_array().filter(|v| !v.is_empty()) {
                tx.execute(
                    "INSERT INTO wechat_forward_records(chat_id,entity_id,title,items)
                     SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM entities
                     WHERE platform='wechat-local' AND kind='message' AND id=?2 AND json_extract(data,'$.chat_id')=?1)
                     ON CONFLICT(chat_id,entity_id) DO UPDATE SET title=excluded.title,items=excluded.items",
                    rusqlite::params![username,row["id"].as_str(),message["text"].as_str().unwrap_or(""),json!(parts).to_string()],
                )?;
            }
        }
        let locator=native_locator(message);
        tx.execute("INSERT INTO wechat_message_refs(chat_id,entity_id,server_id,ts,locator,provider_id,captured_at) VALUES (?1,?2,?3,?4,?5,?6,?7)
            ON CONFLICT(chat_id,entity_id) DO UPDATE SET server_id=COALESCE(excluded.server_id,wechat_message_refs.server_id),
            ts=excluded.ts,locator=json_patch(wechat_message_refs.locator,excluded.locator),provider_id=excluded.provider_id,
            captured_at=CASE WHEN wechat_message_refs.provider_id IS excluded.provider_id THEN COALESCE(wechat_message_refs.captured_at,excluded.captured_at) ELSE excluded.captured_at END
            WHERE excluded.provider_id IS NOT NULL OR wechat_message_refs.provider_id IS NULL",
            rusqlite::params![username,row["id"].as_str(),server_id(message),row["create_time"].as_i64(),locator.to_string(),message_provider(message),ts])?;
    }
    // 会话卡的消息数按库里存下的算（每次只交新来的几条）。最新时间取旧会话卡与这批的较大者：
    // 按库求 MAX 要解析这个会话全部正文，2.7 万条的群每次入库多占库锁 0.2 秒（慢库锁日志 follows.rs:470，2026-12-19 实测）；计数只走索引 0.01 秒
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM entities WHERE platform='wechat-local' AND kind='message' AND json_extract(data,'$.chat_id')=?1",
        [username],
        |r| r.get(0),
    )?;
    let prev: i64 = tx
        .query_row("SELECT COALESCE(CAST(json_extract(data,'$.last_time') AS INTEGER),0) FROM entities WHERE platform='wechat-local' AND kind='chat' AND id=?1", [username], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    let last = rows.iter().filter_map(|r| r["create_time"].as_i64()).fold(prev, i64::max);
    let chat = json!({ "id": username, "title": name, "is_group": username.ends_with("@chatroom"), "message_count": count, "last_time": last });
    crate::store::ingest_rows(&tx, &[json!({ "url": "https://wechat.local/nuttle/wechat-local/chats", "source": "wechat-local", "ts": ts, "body": json!({ "chats": [chat] }).to_string() })])?;
    tx.commit()?;
    Ok(rows.len())
}

/// 两个模块各有开关（以前共用 wechat_local_enabled，关「收藏」连聊天也停了）
const CHATS_KEY: &str = "wechat_local_enabled";
const FAV_KEY: &str = "wechat_fav_enabled";

/// 「聊天与群聊」开着：列会话、读关注的群、看聊天里的图和视频都看它
pub fn chats_on(db: &Connection) -> bool {
    crate::store::setting(db, CHATS_KEY, "0") == "1"
}

/// 关闭再开启也不能接收上次授权的缓存、旧登记窗或未结束的刷新。
const CHAT_GENERATION: &str = "wechat_chat_generation";
pub(crate) const CHAT_CHANGED: &str = "聊天来源已关闭或有变化，请重新打开会话";

pub(crate) fn chat_access(db: &Connection) -> Result<i64, String> {
    if !chats_on(db) {
        return Err(CHAT_CHANGED.into());
    }
    db.query_row("SELECT COALESCE((SELECT v FROM settings WHERE k=?1),'0')", [CHAT_GENERATION], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?.parse().map_err(|_| CHAT_CHANGED.to_string())
}

pub(crate) fn check_chat_access(db: &Connection, generation: i64) -> Result<(), String> {
    if chat_access(db)? != generation {
        return Err(CHAT_CHANGED.into());
    }
    Ok(())
}

pub(crate) fn chats_revoked(db: &Connection) -> bool {
    crate::store::setting(db, CHATS_KEY, "") == "0"
}

/// 老调用方没有代数。保留历史手工记录的写入方式，但关闭后不可借此提交旧聊天。
pub(crate) fn check_chat_reference(db: &Connection, body: &Value) -> Result<(), String> {
    match body.get("chat_generation") {
        Some(n) => check_chat_access(db, n.as_i64().ok_or(CHAT_CHANGED)?),
        None if chats_revoked(db) => Err(CHAT_CHANGED.into()),
        None => Ok(()),
    }
}

/// 没有关联编号的备注、验收与交付事件均为独立内容。计数和实际清理使用同一条件。
const CHAT_QUOTES: &str = "platform='wechat-local' AND COALESCE(ref_id,'')<>'' AND quote<>'' AND
    ((kind='note' AND by='human') OR (kind='message' AND by='ai'))";

pub(crate) fn linked_quotes(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(&format!("SELECT COUNT(*) FROM work_events WHERE {CHAT_QUOTES}"), [], |r| r.get(0))
}

/// 「收藏」开着：启动时与开启时读取
pub fn fav_on(db: &Connection) -> bool {
    crate::store::setting(db, FAV_KEY, "0") == "1"
}

/// 开关一个模块（scope：chats / favorites）。平台页、微信设置弹窗、卸载都走这里，关掉时清理一致：
/// 临时解密文件和会话缓存都删；关「聊天与群聊」还删读进囤囤鼠的会话与消息（聊天的明文副本）。收藏不动
pub fn set_enabled(db: &Connection, data: &Path, scope: &str, on: bool) -> rusqlite::Result<()> {
    let key = if scope == "favorites" { FAV_KEY } else { CHATS_KEY };
    if !on && key == CHATS_KEY {
        let tx = db.unchecked_transaction()?;
        crate::store::set_setting(&tx, key, "0")?;
        tx.execute("INSERT INTO settings(k,v) VALUES (?1,'1') ON CONFLICT(k) DO UPDATE SET v=CAST(v AS INTEGER)+1", [CHAT_GENERATION])?;
        purge_chats(&tx)?;
        tx.commit()?;
        crate::work::revoke_tracking(db, None);
    } else {
        crate::store::set_setting(db, key, if on { "1" } else { "0" })?;
    }
    if !on {
        // 调用方拿着全局库锁进来；读入聊天 / 同步收藏是先拿微信锁再等库锁——这里同步等微信锁会互相卡死（自检 High）。
        // 另起线程等微信锁再删：正在解密的那一轮做完就删
        let d = data.to_path_buf();
        std::thread::spawn(move || purge_plain(&d));
    }
    Ok(())
}

/// 读进囤囤鼠的会话、消息条数（关「聊天与群聊」前告诉人会删多少）
pub fn stored_chats(db: &Connection) -> Value {
    let n = |k: &str| crate::store::count(db, "SELECT COUNT(*) FROM entities WHERE platform='wechat-local' AND kind=?1", [k]).unwrap_or(0);
    json!({ "chats": n("chat"), "messages": n("message") })
}

/// 存进囤囤鼠的会话与消息一起删（它们是聊天的明文副本）
pub fn purge_chats(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM wechat_forward_records", [])?;
    db.execute("DELETE FROM bot_desk WHERE kind='local-forward-watch' AND json_extract(body,'$.platform')='wechat-local'", [])?;
    db.execute(&format!("UPDATE work_events SET quote='' WHERE {CHAT_QUOTES}"), [])?;
    db.execute("DELETE FROM settings WHERE k='wechat_chats_cache'", [])?;
    for t in ["entities", "entity_versions", "entity_tags"] {
        db.execute(&format!("DELETE FROM {t} WHERE platform='wechat-local' AND kind IN ('chat','message')"), [])?;
    }
    db.execute("DELETE FROM raw WHERE host='wechat.local' AND (path IN ('/nuttle/wechat-local/chats','/nuttle/wechat-local/messages') OR path LIKE '/nuttle/wechat-local/chat/%')", [])?;
    db.execute("DELETE FROM settings WHERE k LIKE 'wx_ingested_%'", [])?;
    Ok(())
}

/// 查看单个会话：读最近 limit 条消息、按时间正序（对话框从旧到新）返回，不入库。
/// 会话缓存的版本：解析出的内容变了就加一，旧缓存当没有、打开时重读一次
pub(crate) const CHAT_CACHE_V: i64 = 14;

/// 单个会话的消息，带缓存（`<数据目录>/wechat-chat-cache/<会话>_<条数>.json`）：打开对话框和关注预热共用。
/// 存着的比会话表旧就重读，返回的一定是最新的；界面要先看到东西用 chat_saved。
/// 原来有缓存就直接给、不看新旧，后台又只更新 500 条的那份：读 2000 条的「群的今天」、「@ 你」一直停在第一次读的时候（真实库：22:26 整理的那天漏了 13:23 以后的 119 条）。
/// 读消息共用一个临时解密文件，加锁串行——后台预热和用户点开撞在一起时不会互相覆盖
pub fn chat_cached(data: &Path, dir_override: Option<&str>, username: &str, limit: usize, refresh: bool) -> Result<Value, String> {
    let db = crate::store::open_reader(&data.join(crate::store::DB_FILE)).map_err(|e| e.to_string())?;
    let generation = chat_access(&db)?;
    let last = crate::follows::last_time(&db, username);
    if !refresh {
        if let Some(v) = saved(&db, data, username, limit, generation)?.filter(|v| read_up_to(v) >= last) {
            return Ok(v);
        }
    }
    let _busy = Reading::new(username, limit);
    // 关闭时的清理也取这把锁，写文件前不能提前释放。
    let _g = wx_lock();
    check_chat_access(&db, generation)?;
    let mut r = read_one_chat(dir_override, &data.join("wechat-tmp"), username, limit)?;
    identify_cached(data,&mut r)?;
    check_chat_access(&db, generation)?;
    r["chat_generation"] = json!(generation);
    // 会话表比消息晚一两秒更新，消息自己的时间也算上，免得同一条再读一遍
    let newest = r["messages"].as_array().into_iter().flatten().filter_map(|m| m["ts"].as_i64()).max().unwrap_or(0);
    r["last"] = json!(last.max(newest));
    let cache = chat_cache_path(data, username, limit);
    if let Some(p) = cache.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(&cache, r.to_string());
    Ok(r)
}

/// 存着的那份，不管新旧（不等锁，后台正在读新消息时也不挡人）。版本不对、换过微信账号的当没有
// v2：图片消息带 img；v3：视频消息带 video；v4：长消息不再截在 500 字；
// v8：合并转发每条带时间、头像、id、引用，嵌套的聊天记录分层，正文不截 300 字；老缓存当没有，重读一次
// v9：视频号消息带 finder（作者、描述、时长、封面、编号）
// v10：语音带 voice（server_id）与 secs，界面按它播放、转文字
// v11：每条带 svr（消息编号）、at_me（@ 了你）、quote（引用回复了谁的哪句）
// v13：原生账号指纹。旧缓存不能自动归为当前微信账号，须重读确认来源。
// v14：群公告、笔记、通话、位置、名片写出内容，不再只写类型
fn saved(db: &Connection, data: &Path, username: &str, limit: usize, generation: i64) -> Result<Option<Value>, String> {
    let v = std::fs::read_to_string(chat_cache_path(data, username, limit)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let Some(mut v) = v.filter(|v| v["v"] == CHAT_CACHE_V && v["username"] == username && cached_generation(v) == generation) else { return Ok(None) };
    v["chat_generation"] = json!(generation);
    v["updating"] = json!(updating().contains(&format!("{username}#{limit}")));
    identify_cached(data,&mut v)?;
    check_chat_access(db, generation)?;
    Ok(Some(v))
}

/// 存档读到了会话表的哪个时间。原来没记这一项，当没读过
fn read_up_to(v: &Value) -> i64 {
    v["last"].as_i64().unwrap_or(-1)
}

/// 界面用：存着的马上给，旧了就在后台重读并带上 updating，过一会儿再来取就是新的；刚才没读成的带 late（原因）。没存过返回 None
pub fn chat_saved(data: &Path, dir_override: Option<&str>, username: &str, limit: usize) -> Result<Option<Value>, String> {
    let db = crate::store::open_reader(&data.join(crate::store::DB_FILE)).map_err(|e| e.to_string())?;
    let Some(mut v) = saved(&db, data, username, limit, chat_access(&db)?)? else { return Ok(None) };
    if read_up_to(&v) < crate::follows::last_time(&db, username) {
        let late = read_later(data, dir_override, username, limit).err();
        v["updating"] = json!(late.is_none());
        v["late"] = json!(late);
    }
    Ok(Some(v))
}

/// 后台重读一个会话。正在读的不再起一次；没读成的 5 分钟内不再试（首页隔十来秒就问一次），返回上次的原因
pub fn read_later(data: &Path, dir_override: Option<&str>, username: &str, limit: usize) -> Result<(), String> {
    type Failed = std::collections::HashMap<String, (std::time::Instant, String)>;
    static FAILED: std::sync::LazyLock<std::sync::Mutex<Failed>> = std::sync::LazyLock::new(Default::default);
    let key = format!("{username}#{limit}");
    if updating().contains(&key) {
        return Ok(());
    }
    if let Some((_, e)) = FAILED.lock().unwrap_or_else(|p| p.into_inner()).get(&key).filter(|(t, _)| t.elapsed().as_secs() < 300) {
        return Err(e.clone());
    }
    let busy = Reading::new(username, limit);
    let (data, dir, username) = (data.to_path_buf(), dir_override.map(String::from), username.to_string());
    std::thread::spawn(move || {
        let _busy = busy;
        if let Err(e) = chat_cached(&data, dir.as_deref(), &username, limit, true) {
            crate::elog!("[nuttle] 后台读会话 {username} 的新消息失败：{e}");
            FAILED.lock().unwrap_or_else(|p| p.into_inner()).insert(key, (std::time::Instant::now(), e));
        }
    });
    Ok(())
}

/// 旧版 v13 缓存没有代数，只能用于第一次关闭之前。
pub(crate) fn cached_generation(v: &Value) -> i64 {
    v.get("chat_generation").map_or(0, |n| n.as_i64().unwrap_or(-1))
}

/// 把会话页看过时留下的那份（取条数最多的缓存）存进囤囤鼠，不解密、不碰微信。没有缓存返回 false
pub fn adopt_cached(app: &crate::store::Shared, username: &str) -> bool {
    let Ok(generation) = chat_access(&app.db()) else { return false };
    let Some(v) = [1_000_000, 2000, 500].iter().find_map(|l| {
        std::fs::read_to_string(chat_cache_path(&app.data, username, *l)).ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| v["v"] == CHAT_CACHE_V && v["username"] == username && cached_generation(v) == generation)
    }) else {
        return false;
    };
    let msgs = v["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let db = app.db();
    check_chat_access(&db, generation).is_ok()
        && ingest_msgs(&db, username, v["name"].as_str().unwrap_or(username), msgs).is_ok_and(|n| n > 0)
}

/// 在读期间把会话记进 updating；读完、出错、中途崩了都会划掉（谁记的谁划）。存档写好之后才划：先划的话，这时来取的人拿到旧的、又不知道要再来
struct Reading(Option<String>);
impl Reading {
    fn new(username: &str, limit: usize) -> Self {
        let key = format!("{username}#{limit}");
        Self(updating().insert(key.clone()).then_some(key))
    }
}
impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(key) = &self.0 {
            updating().remove(key);
        }
    }
}

/// 正在后台读新消息的会话（会话#条数）
fn updating() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static U: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    U.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

pub fn chat_cache_path(data: &Path, username: &str, limit: usize) -> PathBuf {
    let safe: String = username.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    data.join("wechat-chat-cache").join(format!("{safe}_{limit}.json"))
}

pub fn read_one_chat(dir_override: Option<&str>, tmp_dir: &Path, username: &str, limit: usize) -> Result<Value, String> {
    let dir = find_db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage）"))?;
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;
    std::fs::create_dir_all(tmp_dir).map_err(|e| e.to_string())?;
    let tmp = tmp_dir.join("wechat-view.tmp");
    let names = read_contact_names(&dir, &tmp, &keys)?;
    let by_user = read_chats_from_shards(&dir, &tmp, &keys, std::slice::from_ref(&username.to_string()), &names, limit)?;
    let mut msgs = by_user.into_values().next().unwrap_or_default();
    msgs.reverse(); // 对话框底部最新
    let name = chat_name(&names, username);
    Ok(json!({ "v": CHAT_CACHE_V, "name": name, "username": username, "count": msgs.len(), "messages": msgs }))
}

/// 存进囤囤鼠的一条图片消息 → 图片文件的 md5（MCP get_image 用）。入库时没存 md5：
/// 按会话 + 时间先在会话页留下的缓存里找，找不到再现场读最近 2000 条。同一秒几张图按消息编号挑
pub fn image_md5_of(data: &Path, dir_override: Option<&str>, username: &str, msg: &str, ts: i64) -> Result<String, String> {
    let pick = |v: &Value| -> Option<String> {
        let hits: Vec<&Value> = v["messages"].as_array()?.iter().filter(|m| m["ts"].as_i64() == Some(ts) && m["img"].is_string()).collect();
        let same = |m: &&&Value| m["id"].as_str()==Some(msg) || default_message_id(username,m)==msg || msg_id(username, m["from"].as_str().unwrap_or(""), ts, m["text"].as_str().unwrap_or("")) == msg;
        hits.iter().find(same).or(hits.first()).and_then(|m| m["img"].as_str().map(String::from))
    };
    let cached = [1_000_000, 2000, 500].iter().find_map(|l| std::fs::read_to_string(chat_cache_path(data, username, *l)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| pick(&v)));
    if let Some(h) = cached {
        return Ok(h);
    }
    pick(&chat_cached(data, dir_override, username, 2000, true)?).ok_or_else(|| "微信中已找不到该图片（消息过早或已删除），请在囤囤鼠中打开该会话并加载更早的消息后重试".into())
}

/// 聊天里的一条语音→ 16k WAV。微信 4.x 把语音存在 message/media_<n>.db 的 VoiceInfo（svr_id → voice_data，SILK），
/// 收到第一条语音才建这个库。和消息库同一把全局 key，解密副本同样留在 wechat-tmp/plain 增量更新
pub fn chat_voice(dir_override: Option<&str>, tmp_dir: &Path, svr_id: i64) -> Result<Vec<u8>, String> {
    let _g = wx_lock();
    let dir = find_db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage）"))?;
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;
    std::fs::create_dir_all(tmp_dir).map_err(|e| e.to_string())?;
    let tmp = tmp_dir.join("wechat-voice.tmp");
    let mut dbs: Vec<PathBuf> = std::fs::read_dir(dir.join("message"))
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("media_") && n.ends_with(".db")))
        .collect();
    if dbs.is_empty() {
        return Err("微信中尚无语音库（media_0.db）".into());
    }
    dbs.sort();
    for db in dbs {
        let c = open_db(&db, &tmp, &keys)?;
        let got: Option<Vec<u8>> = c.query_row("SELECT voice_data FROM VoiceInfo WHERE svr_id = ?1", [svr_id], |r| r.get(0)).optional().map_err(|e| format!("读语音库失败：{e}"))?;
        if let Some(b) = got {
            return Ok(crate::silk::wav(&crate::silk::decode(&b)?));
        }
    }
    Err("语音库中没有该语音（可能尚未下载到本机，请在微信中播放后重试）".into())
}

/// 已入库的收藏：id → 内容
fn stored_favorites(db: &Connection) -> rusqlite::Result<std::collections::HashMap<String, Value>> {
    let mut st = db.prepare("SELECT id, data FROM entities WHERE platform='wechat-local' AND kind='favorite'")?;
    let list = st.query_map([], |r| Ok((r.get(0)?, serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(Value::Null))))?.collect();
    list
}

/// 这条收藏要不要写：没入过库，或有哪一项和库里的不同（source_id 不入库，不比）
fn fav_changed(f: &Value, old: Option<&Value>) -> bool {
    old.is_none_or(|o| f.as_object().is_none_or(|m| m.iter().any(|(k, v)| k != "source_id" && *v != o[k.as_str()])))
}

/// 读微信本地库的收藏（favorite.db），走 ingest_batch 入库。聊天记录走 chats 列会话 + import_chats 按选读入。
/// 解密时不拿全局库锁，入库时才拿
pub fn sync(app: &crate::store::Shared, dir_override: Option<&str>, tmp_dir: &Path) -> Result<Value, String> {
    let _g = wx_lock();
    let dir = find_db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage），需确认微信 4.x 已登录"))?;
    let fav = dir.join("favorite").join("favorite.db");
    if !fav.is_file() {
        return Err(format!("{} 下未找到收藏库 favorite.db", dir.display()));
    }
    // 用已存好的全局 key（一把开所有库）；没有就让用户先粘贴
    let keys = load_keys().ok_or("尚无微信密钥，需先在微信页粘贴总密钥")?;

    std::fs::create_dir_all(tmp_dir).map_err(|e| e.to_string())?;
    let tmp = tmp_dir.join("wechat-decrypt.tmp");
    decrypt_db(&fav, &tmp, &keys)?;
    // 联系人库读不了（旧版微信表结构不同）就照旧显示 wxid
    let names = read_contact_names(&dir, &tmp_dir.join("wechat-contact.tmp"), &keys).unwrap_or_default();
    let fav_records = read_favorites(&tmp, &names, dir.parent());
    // 读失败也要删：整份解密后的收藏库原来会留在 wechat-tmp 里，关开关也不清
    let _ = std::fs::remove_file(&tmp);
    let fav_records = fav_records?;
    let total = fav_records.len();
    // 只写新的和有变化的：以前每次启动把全部收藏重写一遍、整份再存一次原始记录（自检 1006 条没一条变，占库锁 1.5~2.8 秒）
    let old = app.read(stored_favorites).map_err(|e| e.to_string())?;
    let fav_records: Vec<Value> = fav_records.into_iter().filter(|f| fav_changed(f, old.get(f["id"].as_str().unwrap_or("")))).collect();
    if fav_records.is_empty() {
        return Ok(json!({ "dir": dir.to_string_lossy(), "favorites": total, "ingested": 0 }));
    }

    // 聊天记录（message 分片共 ~2GB）并入「全部聊天记录」功能后续做：为读文件传输助手一张表而
    // 解密整库（每片几百 MB）不划算；全部聊天本来就要解整库，届时一起做、用流式解密避免吃内存。
    let now = crate::store::now();
    let batch = vec![json!({ "url": "https://wechat.local/nuttle/wechat-local/favorites", "source": "wechat-local", "ts": now, "body": json!({ "favorites": fav_records }).to_string() })];
    let db = app.db();
    // 来源（显示名）、封面与类型名是读的时候算出来的，先原地写进已入库的：走入库会因文字变了给每条存一个旧版本。
    // 标题对没有文字的收藏是类型名，随类型名一起改
    {
        let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
        for f in &fav_records {
            tx.execute(
                "UPDATE entities SET data=json_set(data,'$.source',?1,'$.cover',?2,'$.kind_label',?3,'$.title',?4) WHERE platform='wechat-local' AND kind='favorite' AND id=?5
                 AND (json_extract(data,'$.source') IS NOT ?1 OR json_extract(data,'$.cover') IS NOT ?2 OR json_extract(data,'$.kind_label') IS NOT ?3 OR json_extract(data,'$.title') IS NOT ?4)",
                rusqlite::params![f["source"].as_str(), f["cover"].as_str(), f["kind_label"].as_str(), f["title"].as_str(), f["id"].as_str()],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    let saved = crate::store::ingest_batch(&db, &batch).map_err(|e| e.to_string())?;

    Ok(json!({
        "dir": dir.to_string_lossy(),
        "favorites": total,
        "ingested": saved,
    }))
}

/// 本机读取的结果（失败可见）：失败按类别记进使用统计（只记类别，不带内容），并留下最近一次的原因给平台卡显示；
/// 成功就清掉。scope：chats 会话 / favorites 收藏
const LAST_ERR: &str = "wechat_local_last_error";
pub fn note<T>(db: &Connection, scope: &str, r: &Result<T, String>) {
    match r {
        Ok(_) => {
            if !crate::store::setting(db, LAST_ERR, "").is_empty() {
                crate::store::set_setting(db, LAST_ERR, "").ok();
            }
            // 读成功了却没有「已取到密钥」的标记：钥匙是在另一份数据目录里取的（如 Mac 开发版取、正式版用，截图），
            // 补记一条，界面就不再提示粘贴密钥。钥匙串里那条启动时已预读，这里不会弹框
            if !cfg!(test) && crate::store::setting(db, "wechat_local_key_saved", "").is_empty() && load_keys().is_some() {
                crate::store::set_setting(db, "wechat_local_key_saved", &json!({ "ts": crate::store::now(), "restored": true }).to_string()).ok();
            }
        }
        Err(e) => {
            crate::usage::hit(&format!("fail:wechat_{}", fail_kind(e)));
            crate::store::set_setting(db, LAST_ERR, &json!({ "ts": crate::store::now(), "scope": scope, "msg": e }).to_string()).ok();
        }
    }
}

/// 失败类别：按报错原文归类（报错都出自本文件，措辞稳定）
fn fail_kind(e: &str) -> &'static str {
    if e.contains("未找到微信数据目录") {
        "dir"
    } else if e.contains("尚无微信密钥") {
        "nokey"
    } else if e.contains("解密") || e.contains("库文件为空") {
        "decrypt"
    } else {
        "other"
    }
}

/// 首页「待处理」用：开着本机读取、却读不了时给一条，不再等 3 天没新内容才由「采集中断」提醒。
/// Mac 另查「完全磁盘访问」此刻是否真的有效：正式版没有 Developer ID，签名只认程序哈希，升级后系统可能不再认旧的授权，
/// 设置里开关看着还开着、实际读不了。没开本机读取或一切正常时返回 null
pub fn home_alert(db: &Connection) -> Value {
    if !(chats_on(db) || fav_on(db)) {
        return Value::Null;
    }
    #[cfg(target_os = "macos")]
    let fda_missing = !mac::fda_ok();
    #[cfg(not(target_os = "macos"))]
    let fda_missing = false;
    let err = last_error(db);
    if !fda_missing && err.is_null() {
        return Value::Null;
    }
    json!({ "fda_missing": fda_missing, "error": err })
}

/// 打开「完全磁盘访问权限」设置页（首页那一行的按钮）；非 Mac 什么也不做
pub fn open_fda_settings() {
    #[cfg(target_os = "macos")]
    mac::open_fda_settings();
}

/// FDA 失效（macOS：读不到微信容器）——平台卡据此在「读取失败」后给「去授权」；非 Mac 恒 false
pub fn fda_missing() -> bool {
    #[cfg(target_os = "macos")]
    {
        !mac::fda_ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn last_error(db: &Connection) -> Value {
    serde_json::from_str(&crate::store::setting(db, LAST_ERR, "")).unwrap_or(Value::Null)
}

/// 按设置里的数据目录读收藏并记下时间：启动时（开关开着）和接口共用
pub fn sync_saved(app: &crate::store::Shared) -> Result<Value, String> {
    let dir = crate::store::setting(&app.db(), "wechat_local_dir", "");
    let r = sync(app, (!dir.is_empty()).then_some(dir.as_str()), &app.data.join("wechat-tmp"));
    note(&app.db(), "favorites", &r);
    let r = r?;
    crate::store::set_setting(&app.db(), "wechat_local_last_sync", &crate::store::now().to_string()).map_err(|e| e.to_string())?;
    Ok(r)
}

/// 从系统凭据管理器读回已存的全局 key（任一库的值都是同一把全局 key）。没有返回 None。
/// 读回存着的解密密钥：总密钥=Passphrase，旧版外部 wxkey=PerDb(salt→enc_key)。兼容旧格式 {库名:hex}=Passphrase。
fn load_keys() -> Option<WxKeys> {
    #[cfg(test)]
    if let Some(keys) = acceptance::keys() { return Some(keys); }
    let json = keyring::Entry::new("dev.nuttle.desktop", "wechat_db_keys").ok()?.get_password().ok()?;
    let v: Value = serde_json::from_str(&json).ok()?;
    if let Some(perdb) = v.get("perdb").and_then(|m| m.as_object()) {
        let mut m = std::collections::HashMap::new();
        for (sh, kh) in perdb {
            if let (Some(s), Some(k)) = (hex16(sh), kh.as_str().and_then(hex32)) {
                m.insert(s, k);
            }
        }
        return (!m.is_empty()).then_some(WxKeys::PerDb(m));
    }
    // passphrase：新 tagged {"passphrase":..} 或旧 {库名:hex}（取任一值）
    let hex = v.get("passphrase").and_then(|x| x.as_str()).or_else(|| v.as_object().and_then(|o| o.values().find_map(|x| x.as_str())))?;
    hex32(hex).map(WxKeys::Passphrase)
}

/// 把取到的库 key 存进系统凭据管理器（Windows 凭据管理器 / macOS 钥匙串），值是 {库名: 64位hex} 的 JSON。
/// 和 llm.rs 同一个 service，账户名不同。db key 极敏感，不进库、不进日志、不回给界面。
fn store_keys(keys: &WxKeys) -> Result<(), String> {
    let v = match keys {
        WxKeys::Passphrase(p) => json!({ "v": 2, "passphrase": hexstr(p) }),
        WxKeys::PerDb(m) => {
            let o: serde_json::Map<String, Value> = m.iter().map(|(s, k)| (hexstr(s), json!(hexstr(k)))).collect();
            json!({ "v": 2, "perdb": o })
        }
    };
    keyring::Entry::new("dev.nuttle.desktop", "wechat_db_keys")
        .map_err(|e| e.to_string())?
        .set_password(&v.to_string())
        .map_err(|e| e.to_string())
}

/// 人工粘贴总密钥（master passphrase）：取钥在外部工具完成，宿主只收一把钥匙，验证能开库后保存。
/// 接受裸 64 位 hex，或整行 `WECHAT_MASTER_KEY=<hex>`。开不了的钥匙回滚、不冲掉原来能用的状态。
/// 校验候选总密钥能不能开库：不动全局存储，拿它在一次性临时目录里解 session.db 试开。
/// 错钥解出乱码 → plain_copy/open 失败 → Err；全程不写钥匙串、不碰真实读缓存、不撞并发读。
fn validate_keys_open(dir: &Path, keys: &WxKeys) -> Result<(), String> {
    let vtmp = std::env::temp_dir().join(format!("nuttle-wxvalidate-{}-{}", std::process::id(), crate::store::now()));
    std::fs::create_dir_all(&vtmp).map_err(|e| e.to_string())?;
    let r = (|| -> Result<(), String> {
        let session = dir.join("session").join("session.db");
        if !session.is_file() {
            return Err("未找到 session.db".into());
        }
        let plain = plain_copy(&session, &vtmp.join("s.tmp"), keys)?;
        let c = Connection::open_with_flags(&plain, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&vtmp);
    r
}

pub fn set_passphrase(app: &crate::store::Shared, hex: &str, dir_override: Option<&str>) -> Result<Value, String> {
    let hex = hex.trim();
    let hex = hex.strip_prefix("WECHAT_MASTER_KEY=").unwrap_or(hex).trim();
    let pass = hex32(hex).ok_or("密钥要 64 位十六进制（取钥器输出的那一整行里 WECHAT_MASTER_KEY= 后面那串）")?;
    let keys = WxKeys::Passphrase(pass);
    let dir = db_dir(dir_override).ok_or_else(|| no_dir("未找到微信数据目录（…/db_storage），需确认微信 4.x 已登录"))?;
    // 先验再存：错钥不写钥匙串、不污染状态、不撞并发读（这是上一版「先存后验」的坑）
    validate_keys_open(&dir, &keys).map_err(|_| "该密钥无法打开数据库，请确认整行复制完整，且属于当前登录账号".to_string())?;
    store_keys(&keys)?;
    purge_plain(&app.data); // 换新钥：旧钥解出的明文副本按源文件时间缓存、不看钥，必须清
    let wxid = dir.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned());
    {
        let db = app.db();
        crate::store::set_setting(&db, "wechat_local_key_saved", &json!({ "ts": crate::store::now(), "wxid": wxid.clone(), "manual": true }).to_string()).ok();
        crate::store::set_setting(&db, LAST_ERR, "").ok(); // 清「读取失败」标记
    }
    if let Ok(mut a) = KEY_ACCT.lock() {
        *a = wxid;
    }
    Ok(json!({ "ok": true }))
}

/// 清除已存的微信总密钥（换账号 / 重新粘贴前）：删钥匙串 + 清标记 + 清明文副本。
pub fn clear_keys(app: &crate::store::Shared) -> Result<Value, String> {
    if let Ok(en) = keyring::Entry::new("dev.nuttle.desktop", "wechat_db_keys") {
        let _ = en.delete_credential();
    }
    let db = app.db();
    crate::store::set_setting(&db, "wechat_local_key_saved", "").ok();
    crate::store::set_setting(&db, LAST_ERR, "").ok();
    purge_plain(&app.data);
    if let Ok(mut a) = KEY_ACCT.lock() {
        *a = None;
    }
    Ok(json!({ "ok": true }))
}

fn hex16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn hexstr(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

// ---- 聊天图片----
// 微信 4.x 把图片存成 msg/attach/<md5(会话)>/<年-月>/Img/<图片 md5>{_t 缩略图 | _h 高清 | 原图}.dat，V2 格式：
// 头 15 字节（07 08 'V2' 08 07 + AES 段明文长 u32 + XOR 段长 u32 + 1 字节），接 AES-128-ECB 段（PKCS7）、原样段、XOR 段。
// AES key = MD5(uin 十进制 + 清洗后的 wxid) 的 hex 前 16 个字符，XOR = uin 低 8 位。uin 本机没有现成的：
// 低 8 位由 JPEG 结尾 FF D9 反推，高 24 位穷举，用几张缩略图的首块（都得解出图片文件头）验。不读微信内存。

const DAT_V2: &[u8] = b"\x07\x08V2\x08\x07";

/// 解出来像不像图片开头。JPEG 还看第 4 字节是常见段标记，穷举时少误中
fn img_head(p: &[u8]) -> bool {
    matches!(p, [0xFF, 0xD8, 0xFF, 0xC0 | 0xC4 | 0xDB | 0xE0..=0xEF | 0xFE, ..])
        || p.starts_with(b"\x89PNG\r\n\x1a\n")
        || p.starts_with(b"GIF8")
        || p.starts_with(b"wxgf")
        || (p.len() >= 12 && &p[8..12] == b"WEBP")
}

fn aes128(key: &[u8; 16]) -> aes::Aes128 {
    use aes::cipher::{generic_array::GenericArray, KeyInit};
    aes::Aes128::new(GenericArray::from_slice(key))
}

/// 解 V2 .dat；不是 V2 返回 None
fn decrypt_dat(raw: &[u8], key: &[u8; 16], xor: u8) -> Option<Vec<u8>> {
    use aes::cipher::{generic_array::GenericArray, BlockDecrypt};
    if raw.len() < 15 || !raw.starts_with(DAT_V2) {
        return None;
    }
    let al = u32::from_le_bytes(raw[6..10].try_into().ok()?) as usize;
    let xl = u32::from_le_bytes(raw[10..14].try_into().ok()?) as usize;
    let d = &raw[15..];
    // PKCS7：明文正好整块时也补一整块
    let ac = ((al / 16 + 1) * 16).min(d.len() / 16 * 16);
    let xl = xl.min(d.len() - ac);
    let c = aes128(key);
    let mut out = d[..ac].to_vec();
    for b in out.chunks_exact_mut(16) {
        c.decrypt_block(GenericArray::from_mut_slice(b));
    }
    out.truncate(al.min(ac));
    out.extend_from_slice(&d[ac..d.len() - xl]);
    out.extend(d[d.len() - xl..].iter().map(|b| b ^ xor));
    Some(out)
}

/// MD5(uin + wxid) 的 hex 前 16 个字符，当 AES-128 key。s 是复用的缓冲，穷举时不反复分配
fn img_key_of(uin: u32, wxid: &str, s: &mut String) -> [u8; 16] {
    use md5::{Digest, Md5};
    use std::fmt::Write;
    s.clear();
    let _ = write!(s, "{uin}{wxid}");
    let d = Md5::digest(s.as_bytes());
    let mut k = [0u8; 16];
    for i in 0..8 {
        k[i * 2] = b"0123456789abcdef"[(d[i] >> 4) as usize];
        k[i * 2 + 1] = b"0123456789abcdef"[(d[i] & 15) as usize];
    }
    k
}

/// 从本机缩略图反推图片密钥 (AES key, XOR)。wx = xwechat_files/<wxid>
fn find_img_key(wx: &Path) -> Option<([u8; 16], u8)> {
    use aes::cipher::{generic_array::GenericArray, BlockDecrypt};
    use std::sync::atomic::{AtomicBool, Ordering};
    let wxid = clean_wxid(&wx.file_name()?.to_string_lossy());
    // 取几十张缩略图：XOR 取 JPEG 结尾反推出最多的那个值，首块取不同的 3 个
    let mut xors = std::collections::HashMap::<u8, usize>::new();
    let mut blocks: Vec<[u8; 16]> = vec![];
    let mut seen = 0;
    'walk: for talk in std::fs::read_dir(wx.join("msg").join("attach")).ok()?.flatten() {
        for month in std::fs::read_dir(talk.path()).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(month.path().join("Img")).into_iter().flatten().flatten() {
                if !f.file_name().to_string_lossy().ends_with("_t.dat") {
                    continue;
                }
                let Ok(raw) = std::fs::read(f.path()) else { continue };
                if raw.len() < 64 || !raw.starts_with(DAT_V2) {
                    continue;
                }
                let (a, b) = (raw[raw.len() - 2] ^ 0xFF, raw[raw.len() - 1] ^ 0xD9);
                if a == b {
                    *xors.entry(a).or_default() += 1;
                }
                let blk: [u8; 16] = raw[15..31].try_into().ok()?;
                if blocks.len() < 3 && !blocks.contains(&blk) {
                    blocks.push(blk);
                }
                seen += 1;
                if seen >= 40 {
                    break 'walk;
                }
            }
        }
    }
    let xor = xors.into_iter().max_by_key(|(_, n)| *n)?.0;
    if blocks.is_empty() {
        return None;
    }
    let stop = AtomicBool::new(false);
    let hit = std::sync::Mutex::new(None);
    let threads = std::thread::available_parallelism().map(|c| c.get().saturating_sub(1).clamp(1, 8)).unwrap_or(2) as u32;
    std::thread::scope(|sc| {
        for t in 0..threads {
            let (stop, hit, blocks, wxid) = (&stop, &hit, &blocks, &wxid);
            sc.spawn(move || {
                let mut s = String::new();
                let mut hi = t;
                while hi < 1 << 24 && !stop.load(Ordering::Relaxed) {
                    let key = img_key_of((hi << 8) | xor as u32, wxid, &mut s);
                    let c = aes128(&key);
                    let fits = blocks.iter().all(|b| {
                        let mut x = *b;
                        c.decrypt_block(GenericArray::from_mut_slice(&mut x));
                        img_head(&x)
                    });
                    if fits {
                        *hit.lock().unwrap_or_else(|p| p.into_inner()) = Some((key, xor));
                        stop.store(true, Ordering::Relaxed);
                    }
                    hi += threads;
                }
            });
        }
    });
    hit.into_inner().unwrap_or_else(|p| p.into_inner())
}

/// 图片密钥按微信账号算一次，存进系统凭据管理器（和库密钥一样不进库、不进日志），以后启动直接用。
/// ponytail: 算不出（还没有缩略图）也记在内存里，重启应用才重算——免得每张图都穷举一遍
fn img_key(wx: &Path) -> Option<([u8; 16], u8)> {
    #[cfg(test)]
    if let Some(key) = acceptance::image_key(wx) { return Some(key); }
    static K: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Option<([u8; 16], u8)>>>> = std::sync::OnceLock::new();
    let mut m = K.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    if let Some(k) = m.get(wx) {
        return *k;
    }
    // 存的值：16 个字符的 key + 两位 hex 的 XOR
    let entry = keyring::Entry::new("dev.nuttle.desktop", &format!("wechat_img_key_{}", clean_wxid(&wx.file_name()?.to_string_lossy()))).ok();
    let saved = entry.as_ref().and_then(|e| e.get_password().ok()).filter(|s| s.len() == 18 && s.is_ascii());
    let k = saved.and_then(|s| Some((s.as_bytes()[..16].try_into().ok()?, u8::from_str_radix(&s[16..], 16).ok()?))).or_else(|| {
        let k = find_img_key(wx)?;
        if let Some(e) = &entry {
            if let Err(e) = e.set_password(&format!("{}{:02x}", String::from_utf8_lossy(&k.0), k.1)) {
                crate::elog!("[nuttle] 微信图片密钥没存进凭据管理器（下次启动再算一遍）：{e}");
            }
        }
        Some(k)
    });
    m.insert(wx.to_path_buf(), k);
    k
}

/// packed_info_data（protobuf）里图片文件名用的 32 位 md5
fn packed_md5(b: &[u8]) -> Option<String> {
    b.windows(32).find(|w| w.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))).map(|w| String::from_utf8_lossy(w).into_owned())
}

/// 一条文本消息最多留多少字。前是 500，长消息被截成半截
const TEXT_MAX: usize = 20_000;
/// 以前截断的长度：重新读入同一条长消息时，把当时截断的那份删掉（实体 id 由发送人、时间、正文算出，截断的是另一条）
const OLD_TEXT_MAX: usize = 500;

/// 聊天里的一张图：默认缩略图，hd 先找高清、原图。微信自家的 wxgf 格式解成 PNG，解不了再换下一份。
/// 第三项：要原图却只能给缩略图时的原因——missing：微信里没点开过，微信没下载原图；wxgf：原图是 wxgf 里解不了的那种。给的就是要的那份时为空
pub fn chat_image(dir_override: Option<&str>, username: &str, md5: &str, hd: bool) -> Result<(Vec<u8>, &'static str, &'static str), String> {
    if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("图片标识无效".into());
    }
    let wx = find_db_dir(dir_override).and_then(|d| d.parent().map(Path::to_path_buf)).ok_or_else(|| no_dir("未找到微信数据目录"))?;
    let (key, xor) = img_key(&wx).ok_or("未能计算微信图片的密钥")?;
    let months: Vec<PathBuf> = std::fs::read_dir(wx.join("msg").join("attach").join(md5_hex(username)))
        .map_err(|_| "微信中没有该会话的图片")?
        .flatten()
        .map(|e| e.path().join("Img"))
        .collect();
    let mut wxgf = false;
    for sfx in if hd { ["_h", "", "_t"] } else { ["_t", "", "_h"] } {
        for m in &months {
            let Ok(raw) = std::fs::read(m.join(format!("{md5}{sfx}.dat"))) else { continue };
            let Some(p) = decrypt_dat(&raw, &key, xor) else { continue };
            if let Some(ct) = crate::imgcache::mime(&p) {
                let why = match (hd && sfx == "_t", wxgf) {
                    (false, _) => "",
                    (true, true) => "wxgf",
                    (true, false) => "missing",
                };
                return Ok((p, ct, why));
            }
            // 微信自家的 wxgf：解成 PNG 给浏览器；解不了（少见的扩展档次）再换下一份。
            // ponytail: 不缓存——解开的聊天图片不写盘，大图每次打开现解，正式版不到一秒
            if p.starts_with(b"wxgf") {
                if let Some(png) = crate::wxgf::to_png(&p) {
                    return Ok((png, "image/png", if hd && sfx == "_t" { "missing" } else { "" }));
                }
                wxgf = true;
            }
        }
    }
    Err("微信尚未下载该图片".into())
}

/// 聊天里的视频：`msg/video/<年-月>/<md5>.mp4` 和封面 `<md5>_thumb.jpg`，都是没加密的原文件，直接给路径
pub fn chat_video(dir_override: Option<&str>, md5: &str, thumb: bool) -> Result<PathBuf, String> {
    if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("视频标识无效".into());
    }
    let wx = find_db_dir(dir_override).and_then(|d| d.parent().map(Path::to_path_buf)).ok_or_else(|| no_dir("未找到微信数据目录"))?;
    let name = if thumb { format!("{md5}_thumb.jpg") } else { format!("{md5}.mp4") };
    std::fs::read_dir(wx.join("msg").join("video"))
        .map_err(|_| "微信中没有该视频")?
        .flatten()
        .map(|e| e.path().join(&name))
        .find(|p| p.is_file())
        .ok_or_else(|| "微信尚未下载该视频".into())
}

// Only owns one fresh extraction directory, never the source account or shared cache.
struct SharedVoiceTemp(PathBuf);
fn shared_temp_reparse(metadata:&std::fs::Metadata)->bool {
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt;metadata.file_attributes()&0x400!=0}
    #[cfg(not(windows))] {metadata.file_type().is_symlink()}
}
impl Drop for SharedVoiceTemp {
    fn drop(&mut self){
        let Ok(meta)=std::fs::symlink_metadata(&self.0) else{return};if shared_temp_reparse(&meta)||!meta.is_dir(){return}
        let Ok(root)=self.0.canonicalize() else{return};if root!=self.0{return}
        // plain_copy creates exactly one known child directory. Never recurse into
        // unexpected folders or follow reparse points placed inside the owned directory.
        for dir in [root.join("plain"),root.clone()] {
            let Ok(meta)=std::fs::symlink_metadata(&dir) else{continue};if shared_temp_reparse(&meta)||!meta.is_dir(){continue}
            let Ok(actual)=dir.canonicalize() else{continue};if !actual.starts_with(&root){continue}
            if let Ok(files)=std::fs::read_dir(&actual){for file in files.flatten(){
                let Ok(meta)=std::fs::symlink_metadata(file.path()) else{continue};
                if meta.is_file()&&!shared_temp_reparse(&meta){let _=std::fs::remove_file(file.path());}
            }}
            let _=std::fs::remove_dir(actual);
        }
    }
}
fn shared_read(root:&Path,path:&Path,limit:usize)->Result<Vec<u8>,String>{
    use std::io::Read;
        let actual=path.canonicalize().map_err(|_|"微信尚未下载此附件")?;
        if !actual.starts_with(root){return Err("附件超出已授权微信账号目录".into())}
        let file=std::fs::File::open(actual).map_err(|_|"附件暂时无法读取")?;
        if file.metadata().map_err(|_|"无法确认附件大小")?.len()>limit as u64{return Err("附件超过本机共享大小上限".into())}
        let mut bytes=Vec::new();file.take(limit as u64+1).read_to_end(&mut bytes).map_err(|_|"附件读取中断")?;
        if bytes.len()>limit{return Err("附件超过本机共享大小上限".into())}Ok(bytes)
    }

/// Explicitly pinned account only. Filenames alone never authorize a shared file read.
pub(crate) fn shared_asset(data:&Path,directory:&str,chat:&str,locator:&Value,kind:&str,limit:usize)->Result<(Vec<u8>,String,String),String> {
    let db=PathBuf::from(directory);
    let root=db.parent().ok_or("微信账号目录不正确")?.canonicalize().map_err(|_|"微信账号目录不可用")?;
    let (bytes,name,mime)=match kind {
        "images"=>{
            let hash=locator["img"].as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or("该图片尚无本机定位")?;
            let base=root.join("msg/attach").join(md5_hex(chat));
            if let Ok(months)=std::fs::read_dir(base){for month in months.take(2400).flatten(){for suffix in [".dat","_h.dat","_t.dat"]{
                let path=month.path().join("Img").join(format!("{hash}{suffix}"));
                if path.exists()&&!path.canonicalize().map_err(|_|"图片目录不可用")?.starts_with(&root){return Err("图片超出已授权微信账号目录".into())}
            }}}
            let (bytes,mime,_)=chat_image(Some(directory),chat,hash,true)?;
            let ext=match mime{"image/png"=>"png","image/jpeg"=>"jpg","image/gif"=>"gif","image/webp"=>"webp","image/avif"=>"avif",_=>"img"};
            (bytes,format!("image.{ext}"),mime.to_string())
        }
        "audio"=>{
            let voice=locator["voice"].as_str().and_then(|s|s.parse::<i64>().ok()).filter(|n|*n!=0).ok_or("该语音尚无本机定位")?;
            let base=data.join("team-media-tmp");std::fs::create_dir_all(&base).map_err(|_|"无法创建语音临时目录")?;
            let base=base.canonicalize().map_err(|_|"语音临时目录不可用")?;
            if !base.starts_with(data.canonicalize().map_err(|_|"本机数据目录不可用")?){return Err("语音临时目录超出本机数据目录".into())}
            let temp=base.join(hex::encode(crate::carry::random::<12>()));std::fs::create_dir(&temp).map_err(|_|"无法创建语音临时目录")?;
            let temp=temp.canonicalize().map_err(|_|"无法确认语音临时目录")?;
            if temp.parent()!=Some(base.as_path()){return Err("语音临时目录超出已确认范围".into())}
            let _cleanup=SharedVoiceTemp(temp.clone());
            (chat_voice(Some(directory),&temp,voice)?,"voice.wav".into(),"audio/wav".into())
        }
        "video"=>{
            let hash=locator["video"].as_str().ok_or("该视频尚无本机定位")?;
            let bytes=shared_read(&root,&chat_video(Some(directory),hash,false)?,limit)?;
            let (mut offset,mut ftyp,mut moov,mut mdat)=(0usize,false,false,false);
            while offset+8<=bytes.len(){
                let n=u32::from_be_bytes(bytes[offset..offset+4].try_into().map_err(|_|"视频尚未下载完整")?) as u64;
                let tag=&bytes[offset+4..offset+8];
                let size=if n==1 {if offset+16>bytes.len(){return Err("视频尚未下载完整".into())}u64::from_be_bytes(bytes[offset+8..offset+16].try_into().map_err(|_|"视频尚未下载完整")?)}else if n==0{(bytes.len()-offset) as u64}else{n};
                if size<if n==1{16}else{8}||size>(bytes.len()-offset) as u64{return Err("视频尚未下载完整".into())}
                ftyp|=tag==b"ftyp";moov|=tag==b"moov";mdat|=tag==b"mdat";offset+=size as usize;
            }
            if offset!=bytes.len()||!ftyp||!moov||!mdat{return Err("视频尚未下载完整或不是可播放MP4".into())}
            (bytes,"video.mp4".into(),"video/mp4".into())
        }
        "files"=>{
            let hash=locator["file"]["md5"].as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or("该文件尚无可验证的本机定位")?;
            let expected=locator["file"]["size"].as_u64();
            if expected.is_some_and(|n|n>limit as u64){return Err("附件超过本机共享大小上限".into())}
            let mut pending=vec![(root.join("msg/file"),0usize)];let mut visited=0;let mut found=None;let mut hashed=0u64;
            let original=locator["file"]["name"].as_str().unwrap_or("");
            while let Some((directory,depth))=pending.pop(){
                if depth>4{continue}
                let Ok(canonical)=directory.canonicalize() else {continue};
                if !canonical.starts_with(&root){return Err("文件目录超出已授权微信账号".into())}
                let Ok(entries)=std::fs::read_dir(canonical) else {continue};
                for entry in entries.flatten(){
                    visited+=1;if visited>20000{return Err("本机文件较多，尚未定位此附件".into())}
                    let path=entry.path();let Ok(metadata)=entry.metadata() else {continue};
                    if metadata.is_dir(){pending.push((path,depth+1));continue}
                    if !metadata.is_file()||metadata.len()>limit as u64||expected.is_some_and(|n|n!=metadata.len()){continue}
                    let filename=entry.file_name().to_string_lossy().to_string();
                    if expected.is_none()&&!filename.eq_ignore_ascii_case(original)&&!filename.to_ascii_lowercase().contains(&hash.to_ascii_lowercase()){continue}
                    hashed=hashed.saturating_add(metadata.len());if hashed>(limit as u64).saturating_mul(4){return Err("本机候选文件较多，尚未确认此附件".into())}
                    let bytes=shared_read(&root,&path,limit)?;
                    use md5::{Digest,Md5};
                    if hex::encode(Md5::digest(&bytes)).eq_ignore_ascii_case(hash){found=Some(bytes);break}
                }
                if found.is_some(){break}
            }
            let bytes=found.ok_or("微信尚未下载该文件，或本机文件与原消息不符")?;
            let name=locator["file"]["name"].as_str().filter(|s|!s.is_empty()&&*s!="."&&*s!=".."&&s.chars().count()<=255&&!s.contains(['/', '\\', ':', '\0'])).unwrap_or("attachment.bin").to_string();
            (bytes,name,"application/octet-stream".into())
        }
        _=>return Err("不支持的附件类型".into()),
    };
    if bytes.len()>limit{return Err("附件超过本机共享大小上限".into())}
    Ok((bytes,name,mime))
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_voice_guard_clears_only_its_owned_files_and_known_plain_directory(){
        let root=std::env::temp_dir().join(format!("nuttle-voice-guard-{}",hex::encode(crate::carry::random::<12>())));std::fs::create_dir(&root).unwrap();let cleanup=crate::store::TempDir(root.clone());
        let owned=root.join("owned");std::fs::create_dir_all(owned.join("plain")).unwrap();std::fs::write(root.join("keep.bin"),b"keep").unwrap();
        std::fs::write(owned.join("plain/voice.db"),b"temporary decrypted bytes").unwrap();std::fs::write(owned.join("plain/voice.db.pages"),b"pages").unwrap();std::fs::write(owned.join("voice.tmp"),b"temp").unwrap();
        drop(SharedVoiceTemp(owned.canonicalize().unwrap()));assert!(!owned.exists());assert_eq!(std::fs::read(root.join("keep.bin")).unwrap(),b"keep");drop(cleanup);
    }
    #[cfg(windows)]
    #[test]
    fn shared_voice_guard_does_not_follow_a_reparse_point(){
        let root=std::env::temp_dir().join(format!("nuttle-voice-reparse-{}",hex::encode(crate::carry::random::<12>())));std::fs::create_dir(&root).unwrap();let cleanup=crate::store::TempDir(root.clone());
        let owned=root.join("owned");let outside=root.join("outside");std::fs::create_dir(&owned).unwrap();std::fs::create_dir(&outside).unwrap();std::fs::write(outside.join("keep.bin"),b"outside").unwrap();
        let link=owned.join("plain");
        // A junction exercises the same production reparse guard without requiring
        // SeCreateSymbolicLinkPrivilege on the user's Windows development process.
        let confirmed=root.canonicalize().unwrap();assert!(owned.canonicalize().unwrap().starts_with(&confirmed));assert!(outside.canonicalize().unwrap().starts_with(&confirmed));
        let mut command=std::process::Command::new("cmd.exe");command.args(["/d","/c","mklink","/J"]).arg(&link).arg(&outside);
        use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);
        let output=command.output().unwrap();assert!(output.status.success(),"junction fixture creation failed: {}",String::from_utf8_lossy(&output.stderr));
        assert!(shared_temp_reparse(&std::fs::symlink_metadata(&link).unwrap()));drop(SharedVoiceTemp(owned.canonicalize().unwrap()));
        assert_eq!(std::fs::read(outside.join("keep.bin")).unwrap(),b"outside");assert!(std::fs::symlink_metadata(&link).is_ok());
        std::fs::remove_dir(&link).unwrap();std::fs::remove_dir(&owned).unwrap();drop(cleanup);
    }
    use std::path::{Path, PathBuf};

    #[test]
    fn shared_native_files_require_original_digest_and_stay_in_the_pinned_account() {
        use md5::{Digest,Md5};
        let dir=std::env::temp_dir().join(format!("nuttle-shared-assets-{}",hex::encode(crate::carry::random::<12>())));
        std::fs::create_dir(&dir).unwrap();let cleanup=crate::store::TempDir(dir.clone());
        let a=dir.join("wxid_fixturea_1111");let b=dir.join("wxid_fixtureb_2222");
        for root in [&a,&b]{std::fs::create_dir_all(root.join("db_storage/message")).unwrap();std::fs::create_dir_all(root.join("msg/file/2026-11")).unwrap();}
        let alias=a.join("db_storage/../db_storage");
        let (resolved,provider)=provider_directory(alias.to_str()).unwrap();
        assert_eq!(resolved,a.join("db_storage").canonicalize().unwrap());
        assert_eq!(provider,provider_key("wxid_fixturea_1111"));
        assert_ne!(provider,provider_directory(b.join("db_storage").to_str()).unwrap().1);
        let own=vec![1u8;37];let other=vec![2u8;37];
        let own_path=a.join("msg/file/2026-11/report.bin");let other_path=b.join("msg/file/2026-11/report.bin");
        std::fs::write(&own_path,&own).unwrap();std::fs::write(&other_path,&other).unwrap();
        let locator=|bytes:&[u8]|json!({"file":{"name":"report.bin","md5":hex::encode(Md5::digest(bytes)),"size":bytes.len()}});
        let (got,name,mime)=shared_asset(&dir,a.join("db_storage").to_str().unwrap(),"g",&locator(&own),"files",1024).unwrap();
        assert_eq!(got,own);assert_eq!(name,"report.bin");assert_eq!(mime,"application/octet-stream");
        assert!(shared_asset(&dir,a.join("db_storage").to_str().unwrap(),"g",&locator(&other),"files",1024).is_err());
        assert!(shared_asset(&dir,a.join("db_storage").to_str().unwrap(),"g",&locator(&own),"files",10).is_err());
        assert!(shared_read(&a.canonicalize().unwrap(),&other_path,1024).is_err());
        assert_eq!(std::fs::read(&own_path).unwrap(),own);assert_eq!(std::fs::read(&other_path).unwrap(),other);
        let video_dir=a.join("msg/video/2026-11");std::fs::create_dir_all(&video_dir).unwrap();let hash="a".repeat(32);let video_path=video_dir.join(format!("{hash}.mp4"));
        let mut video=Vec::new();for (tag,data) in [(b"ftyp",&b"isom0000"[..]),(b"moov",&b""[..]),(b"mdat",&b"opaque fixture payload"[..])]{video.extend(((data.len()+8) as u32).to_be_bytes());video.extend(tag);video.extend(data);}
        std::fs::write(&video_path,&video).unwrap();
        assert_eq!(shared_asset(&dir,a.join("db_storage").to_str().unwrap(),"g",&json!({"video":hash}),"video",1024).unwrap().0,video);
        std::fs::write(&video_path,&video[..video.len()-3]).unwrap();
        assert!(shared_asset(&dir,a.join("db_storage").to_str().unwrap(),"g",&json!({"video":hash}),"video",1024).is_err());
        drop(cleanup);assert!(!dir.exists());eprintln!("TM-SB3 shared assets removed: {}",dir.display());
    }

    #[test]
    fn chat_revocation_clears_only_linked_quotes_and_rejects_old_submissions() {
        let dir = std::env::temp_dir().join(format!("nuttle-revoke-{}", hex::encode(crate::carry::random::<12>())));
        std::fs::create_dir(&dir).unwrap();
        let _cleanup = crate::store::TempDir(dir.clone());
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        set_enabled(&db, &dir, "chats", true).unwrap();
        let generation = chat_access(&db).unwrap();
        let chat = "revoke@chatroom";
        let msg = json!({"ts":100,"from":"甲","text":"唯一原话","type":"文本"});
        ingest_msgs(&db, chat, "测试", std::slice::from_ref(&msg)).unwrap();
        crate::store::set_setting(&db, "wechat_chats_cache", "摘要").unwrap();
        let pid = crate::work::save_project(&db, &json!({"name":"验收"})).unwrap();
        let mut body = json!({"title":"保留标题","project_id":pid,"platform":"wechat-local","via":"群聊","chat_id":chat,
            "ref_id":default_message_id(chat,&msg),"quote":"唯一原话","msg_ts":100,"criteria":"保留标准","chat_generation":generation});
        let id = crate::work::register(&db, &body).unwrap();
        crate::work::edit_item(&db, &json!({"id":id,"note":"独立补充"})).unwrap();
        crate::work::edit_item(&db, &json!({"id":id,"platform":"nuttle-piece","ref_id":"piece:8","quote":"其他资料"})).unwrap();
        db.execute("INSERT INTO work_events(item_id,to_status,by,platform,kind,ref_id,quote,msg_ts,created)
            VALUES(?1,'raised','ai','wechat-local','message','another','第二条原话',101,101)", [id]).unwrap();
        assert_eq!(linked_quotes(&db).unwrap(), 2);
        set_enabled(&db, &dir, "favorites", false).unwrap();
        assert_eq!(linked_quotes(&db).unwrap(), 2);
        assert_eq!(chat_access(&db).unwrap(), generation);
        set_enabled(&db, &dir, "chats", false).unwrap();
        assert_eq!(linked_quotes(&db).unwrap(), 0);
        assert!(!chats_on(&db));
        assert_eq!(crate::store::setting(&db, "wechat_chats_cache", ""), "");
        assert_eq!(stored_chats(&db), json!({"chats":0,"messages":0}));
        let count = |sql: &str| db.query_row(sql, [id], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND quote='' AND ref_id<>'' AND platform='wechat-local'"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM work_events WHERE item_id=?1 AND quote IN ('独立补充','其他资料')"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM work_items WHERE id=?1 AND title='保留标题' AND criteria='保留标准' AND status='raised'"), 1);
        assert_eq!(crate::work::register(&db, &body).unwrap_err(), CHAT_CHANGED);
        body["id"] = json!(id);
        body["ref_id"] = json!("other-ref");
        assert_eq!(crate::work::edit_item(&db, &body).unwrap_err(), CHAT_CHANGED);
        set_enabled(&db, &dir, "chats", true).unwrap();
        assert_ne!(chat_access(&db).unwrap(), generation);
        assert_eq!(crate::work::register(&db, &body).unwrap_err(), CHAT_CHANGED);
        assert_eq!(crate::work::edit_item(&db, &body).unwrap_err(), CHAT_CHANGED);
        assert_eq!(linked_quotes(&db).unwrap(), 0);
        body["chat_generation"] = json!(chat_access(&db).unwrap());
        crate::work::edit_item(&db, &body).unwrap();
        assert_eq!(linked_quotes(&db).unwrap(), 1);
    }

    #[test]
    fn chat_revocation_rolls_back_on_failed_cleanup() {
        let dir = std::env::temp_dir().join(format!("nuttle-revoke-rollback-{}", hex::encode(crate::carry::random::<12>())));
        std::fs::create_dir(&dir).unwrap();
        let _cleanup = crate::store::TempDir(dir.clone());
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        set_enabled(&db, &dir, "chats", true).unwrap();
        let generation = chat_access(&db).unwrap();
        crate::store::set_setting(&db, "wechat_chats_cache", "original").unwrap();
        ingest_msgs(&db, "test", "test", &[json!({"ts":10,"from":"甲","text":"original","type":"文本"})]).unwrap();
        db.execute_batch("CREATE TRIGGER reject_cleanup BEFORE DELETE ON entities WHEN OLD.platform='wechat-local'
            BEGIN SELECT RAISE(ABORT, 'failed cleanup'); END;").unwrap();
        assert!(set_enabled(&db, &dir, "chats", false).is_err());
        assert_eq!(chat_access(&db).unwrap(), generation);
        assert_eq!(crate::store::setting(&db, "wechat_chats_cache", ""), "original");
        assert_eq!(stored_chats(&db), json!({"chats":1,"messages":1}));
        assert_eq!(cached_generation(&json!({"v":13})), 0);
        assert_ne!(cached_generation(&json!({"chat_generation":"0"})), 0);
    }

    #[test]
    fn native_message_identity_and_locators_keep_distinct_media_and_legacy_references() {
        let dir=std::env::temp_dir().join(format!("nuttle-native-refs-{}",hex::encode(crate::carry::random::<12>())));
        std::fs::create_dir(&dir).unwrap();
        let cleanup=crate::store::TempDir(dir.clone());
        let app=crate::store::open(dir.clone()).unwrap();
        let db=app.db();
        let chat="native-identity@chatroom";
        let image=|svr:&str,from:&str,hash:&str|json!({"svr":svr,"ts":100,"from":from,"text":"[图片]","type":"图片","img":hash,
            "credential":"never retain this","local_path":"C:/private/never-retain"});
        let a=image("101","旧昵称",&"a".repeat(32));
        let b=image("102","旧昵称",&"b".repeat(32));
        ingest_msgs(&db,chat,"群",&[a.clone(),b.clone()]).unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM wechat_message_refs",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(db.query_row("SELECT COUNT(*) FROM entities WHERE kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        let original=message_ids(&db,chat,&[a.clone(),b.clone()]).unwrap();
        let renamed=[image("101","新昵称",&"a".repeat(32)),image("102","新昵称",&"b".repeat(32))];
        ingest_msgs(&db,chat,"群",&renamed).unwrap();
        assert_eq!(message_ids(&db,chat,&renamed).unwrap(),original);
        assert_eq!(db.query_row("SELECT COUNT(*) FROM entities WHERE kind='message'",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        let locators:String=db.query_row("SELECT json_group_array(locator) FROM wechat_message_refs",[],|r|r.get(0)).unwrap();
        assert!(!locators.contains("never"));assert!(locators.contains(&"a".repeat(32)));assert!(locators.contains(&"b".repeat(32)));
        let mut cache=json!({"v":12,"username":chat,"name":"群","messages":renamed});
        // Cache identification uses a reader outside the global write lock, and API numbering
        // must preserve the resolved ID rather than replacing it with the old weak hash.
        drop(db);
        identify_cached(&app.data,&mut cache).unwrap();crate::api::msg_ids(&mut cache);
        assert_eq!(cache["messages"][0]["id"],original[0]);assert_eq!(cache["messages"][1]["id"],original[1]);
        let db=app.db();
        let old=json!({"ts":200,"from":"历史昵称","text":"历史原话","type":"文本"});
        ingest_msgs(&db,chat,"群",std::slice::from_ref(&old)).unwrap();
        let old_id=msg_id(chat,"历史昵称",200,"历史原话");
        let numbered=json!({"svr":"201","ts":200,"from":"改后的昵称","text":"历史原话","type":"文本"});
        ingest_msgs(&db,chat,"群",std::slice::from_ref(&numbered)).unwrap();
        assert_eq!(message_ids(&db,chat,&[numbered.clone()]).unwrap(),vec![old_id.clone()]);
        let twin=json!({"svr":"202","ts":200,"from":"改后的昵称","text":"历史原话","type":"文本"});
        ingest_msgs(&db,chat,"群",std::slice::from_ref(&twin)).unwrap();
        let ids=message_ids(&db,chat,&[numbered,twin]).unwrap();assert_eq!(ids[0],old_id);assert_ne!(ids[0],ids[1]);
        purge_chats(&db).unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM wechat_message_refs",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        drop(db);drop(app);drop(cleanup);assert!(!dir.exists());
        eprintln!("TM-SB3 native refs removed: {}",dir.display());
    }

    #[test]
    fn native_locator_only_keeps_typed_native_fields() {
        let locator=native_locator(&json!({"svr":"00042","voice":"42","img":"a".repeat(32),"video":"../bad",
            "file":{"name":"报告.pdf","md5":"B".repeat(32),"size":123,"path":"C:/private","token":"private"},
            "text":"文件","cookie":"private","url":"https://example.test/shared"}));
        assert_eq!(locator["svr"],"42");assert_eq!(locator["voice"],"42");assert!(locator["video"].is_null());
        assert_eq!(locator["file"],json!({"name":"报告.pdf","md5":"b".repeat(32),"size":123}));
        assert!(!locator.to_string().contains("private"));
        assert_eq!(locator["url"],"https://example.test/shared");
        assert!(safe_message_url("javascript:alert(1)").is_none());
        assert!(safe_message_url("https://user:password@example.test/shared").is_none());
        for name in ["C:/private/file.pdf","../file.pdf","folder\\file.pdf","bad\0name"] {
            assert!(native_locator(&json!({"file":{"name":name}}))["file"]["name"].is_null());
        }
        assert!(server_id(&json!({"svr":"+42"})).is_none());assert!(server_id(&json!({"svr":"0"})).is_none());
        assert_eq!(server_id(&json!({"svr":"-1"})),server_id(&json!({"svr":u64::MAX.to_string()})));
        assert_ne!(server_id(&json!({"svr":"-1"})),server_id(&json!({"svr":"-2"})));
        assert_eq!(native_locator(&json!({"svr":"-1","voice":"-1"}))["voice"],"-1");
    }

    #[test]
    fn native_provider_separates_same_filehelper_message_and_normalizes_device_suffix(){
        let db=Connection::open_in_memory().unwrap();crate::store::init_schema(&db).unwrap();
        let (a,b)=(provider_key("wxid_accounta_1111"),provider_key("wxid_accountb_2222"));
        assert_eq!(a,provider_key("wxid_accounta_3333"));assert_ne!(a,b);
        let ma=json!({"_provider":a,"svr":"42","ts":100,"from":"我","text":"[图片]","type":"图片"});
        let mb=json!({"_provider":b,"svr":"42","ts":100,"from":"我","text":"[图片]","type":"图片"});
        let id=default_message_id("filehelper",&ma);
        db.execute("INSERT INTO entities(platform,kind,id,source,data) VALUES ('wechat-local','message',?1,'test',?2)",
            rusqlite::params![id,json!({"chat_id":"filehelper","create_time":100,"content":"[图片]"}).to_string()]).unwrap();
        db.execute("INSERT INTO wechat_message_refs(chat_id,entity_id,server_id,provider_id,ts,locator) VALUES ('filehelper',?1,'42',?2,100,?3)",
            rusqlite::params![id,a,native_locator(&ma).to_string()]).unwrap();
        let ids=message_ids(&db,"filehelper",&[ma,mb]).unwrap();assert_eq!(ids[0],id);assert_ne!(ids[0],ids[1]);
    }

    /// WxKeys：Passphrase 按 salt 派生、PerDb 按 salt 查、查不到 None
    #[test]
    fn wxkeys_page_key_lookup() {
        let salt = [7u8; 16];
        let derived = super::WxKeys::Passphrase([3u8; 32]).page_key(&salt).unwrap();
        assert_eq!(derived, super::page_key_derive(&[3u8; 32], &salt));
        let mut m = std::collections::HashMap::new();
        m.insert(salt, [9u8; 32]);
        let per = super::WxKeys::PerDb(m);
        assert_eq!(per.page_key(&salt), Some([9u8; 32]));
        assert_eq!(per.page_key(&[1u8; 16]), None, "没有的 salt 返回 None（账号不符）");
    }

    /// 失败按类别归、留最近一次原因，成功一次就清掉
    #[test]
    fn note_keeps_last_error_until_a_success() {
        let dir = std::env::temp_dir().join(format!("nuttle-wx-note-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir).unwrap();
        let db = app.db();
        assert_eq!(super::fail_kind("未找到微信数据目录（…/db_storage）"), "dir");
        assert_eq!(super::fail_kind("尚无微信密钥，需先在微信页粘贴总密钥"), "nokey");
        assert_eq!(super::fail_kind("解密页失败"), "decrypt");
        super::note::<()>(&db, "favorites", &Err("解密页失败".into()));
        let e = super::last_error(&db);
        assert_eq!((e["scope"].as_str(), e["msg"].as_str()), (Some("favorites"), Some("解密页失败")));
        super::note(&db, "favorites", &Ok(()));
        assert!(super::last_error(&db).is_null());
    }

    /// 长消息以前截在 500 字。重新读入整条时，截断的那份删掉，库里不留两条
    #[test]
    fn long_message_replaces_its_truncated_twin() {
        let dir = std::env::temp_dir().join(format!("nuttle-wx-long-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir).unwrap();
        let db = app.db();
        let long = "长".repeat(600);
        let m = |t: String| serde_json::json!({ "ts": 100, "from": "张三", "text": t, "type": "文本", "self": false });
        super::ingest_msgs(&db, "g@chatroom", "群", &[m(long.chars().take(500).collect())]).unwrap();
        super::ingest_msgs(&db, "g@chatroom", "群", &[m(long)]).unwrap();
        let lens: Vec<i64> = db
            .prepare("SELECT length(json_extract(data,'$.content')) FROM entities WHERE platform='wechat-local' AND kind='message'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(lens, vec![600]);
    }

    /// 存档读到的时间比会话表旧就不算数：要最新的那条路去重读，界面那条路先给存着的、标上正在更新。
    /// 原来有存档就给、不看新旧，「群的今天」「@ 你」停在第一次读的时候（TC-WK-60）
    #[test]
    fn saved_chat_counts_until_something_newer() {
        let dir = std::env::temp_dir().join(format!("nuttle-wx-saved-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        let app = crate::store::open(dir.clone()).unwrap();
        set_enabled(&app.db(), &dir, "chats", true).unwrap();
        let generation = chat_access(&app.db()).unwrap();
        let (chat, nowhere) = ("saved@chatroom", dir.join("no-wechat").to_string_lossy().into_owned());
        let list = |t: i64| crate::store::set_setting(&app.db(), "wechat_chats_cache", &json!({ "chats": [{ "username": chat, "last_time": t }] }).to_string()).unwrap();
        let put = |last: Value, generation: i64| {
            let f = chat_cache_path(&dir, chat, 500);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, json!({ "v": CHAT_CACHE_V, "username": chat, "chat_generation": generation, "last": last, "messages": [{ "ts": 100, "from": "甲", "text": "早", "svr": "1" }] }).to_string()).unwrap();
        };
        let fresh = || chat_cached(&dir, Some(nowhere.as_str()), chat, 500, false);
        let quick = || chat_saved(&dir, Some(nowhere.as_str()), chat, 500).unwrap();
        list(100);
        assert!(quick().is_none(), "没存过");
        put(json!(100), generation);
        assert_eq!(fresh().unwrap()["messages"].as_array().unwrap().len(), 1, "没有更新的就用存着的");
        assert_eq!(quick().unwrap()["updating"], false);
        list(101);
        assert!(fresh().is_err(), "旧了要重读；这里没有微信，读不成就报错，不拿旧的充数");
        let v = quick().unwrap();
        assert_eq!((v["updating"].as_bool(), v["messages"].as_array().unwrap().len()), (Some(true), 1), "界面先看到存着的，知道还要再来取");
        for _ in 0..100 {
            if !updating().contains("saved@chatroom#500") { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let v = quick().unwrap();
        assert!(v["updating"] == false && v["late"].is_string(), "没读成就说原因，不让界面一直来取：{v}");
        put(Value::Null, generation);
        assert!(quick().unwrap()["late"].is_string(), "没记读到哪的旧存档当旧的");
        put(json!(101), generation + 1);
        assert!(quick().is_none(), "换过微信账号的不给看，要重读");
    }

    /// 造三张 V2 缩略图（uin 很小，穷举一下就到），从文件反推出密钥，再解一张
    /// MCP 看聊天图片：按会话 + 时间在缓存里找 md5，同一秒两张按消息编号挑
    #[test]
    fn image_md5_from_cache() {
        let d = std::env::temp_dir().join(format!("nuttle-imgmd5-{}", std::process::id()));
        let c = chat_cache_path(&d, "u", 500);
        std::fs::create_dir_all(c.parent().unwrap()).unwrap();
        let m = |from: &str, img: &str| json!({ "ts": 9, "from": from, "text": "[图片]", "img": img });
        std::fs::write(&c, json!({ "v": 11, "messages": [m("甲", "aaa"), m("乙", "bbb")] }).to_string()).unwrap();
        assert_eq!(image_md5_of(&d, None, "u", &msg_id("u", "乙", 9, "[图片]"), 9).unwrap(), "bbb");
        assert_eq!(image_md5_of(&d, None, "u", "u:旧编号", 9).unwrap(), "aaa", "编号对不上就取第一张");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn recovers_image_key_and_decrypts_v2_dat() {
        use aes::cipher::{generic_array::GenericArray, BlockEncrypt};
        let key = super::img_key_of((7 << 8) | 0x20, "wxid_test", &mut String::new());
        let enc = |plain: &[u8]| {
            let al = plain.len().min(1024);
            let mut a = plain[..al].to_vec();
            let pad = 16 - al % 16;
            a.extend(std::iter::repeat_n(pad as u8, pad));
            let c = super::aes128(&key);
            for b in a.chunks_exact_mut(16) {
                c.encrypt_block(GenericArray::from_mut_slice(b));
            }
            let mut out = super::DAT_V2.to_vec();
            out.extend((al as u32).to_le_bytes());
            out.extend(((plain.len() - al) as u32).to_le_bytes());
            out.push(1);
            out.extend(a);
            out.extend(plain[al..].iter().map(|b| b ^ 0x20));
            out
        };
        let jpg = |n: u8| {
            let mut p = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, n];
            p.resize(3000, n);
            p.extend([0xFF, 0xD9]);
            p
        };
        let root = std::env::temp_dir().join(format!("nuttle-wximg-{}", std::process::id()));
        let wx = root.join("wxid_test_ab12");
        let img = wx.join("msg").join("attach").join("x").join("2026-10").join("Img");
        std::fs::create_dir_all(&img).unwrap();
        for n in 0..3u8 {
            std::fs::write(img.join(format!("{n}_t.dat")), enc(&jpg(n))).unwrap();
        }
        let found = super::find_img_key(&wx);
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(found, Some((key, 0x20)));
        assert_eq!(super::decrypt_dat(&enc(&jpg(9)), &key, 0x20), Some(jpg(9)));
        assert_eq!(super::packed_md5(b"\x12\x22\x0a\x200123456789abcdef0123456789abcdef\x10"), Some("0123456789abcdef0123456789abcdef".into()));
    }

    /// 视频按 md5 跨月份目录找；不是 32 位十六进制的标识（如 ../）直接拒绝
    #[test]
    fn finds_chat_video_by_md5() {
        let root = std::env::temp_dir().join(format!("nuttle-wxvid-{}", std::process::id()));
        let (db, month) = (root.join("db_storage"), root.join("msg").join("video").join("2026-09"));
        std::fs::create_dir_all(db.join("message")).unwrap();
        std::fs::create_dir_all(root.join("msg").join("video").join("2026-10")).unwrap();
        std::fs::create_dir_all(&month).unwrap();
        let md5 = "0123456789abcdef0123456789abcdef";
        std::fs::write(month.join(format!("{md5}.mp4")), b"v").unwrap();
        let dir = db.to_str().map(str::to_string);
        let got = super::chat_video(dir.as_deref(), md5, false);
        let thumb = super::chat_video(dir.as_deref(), md5, true);
        let bad = super::chat_video(dir.as_deref(), "../../../../../../windows/win.ini", false);
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(got, Ok(month.join(format!("{md5}.mp4"))));
        assert_eq!(thumb, Err("微信尚未下载该视频".into()));
        assert_eq!(bad, Err("视频标识无效".into()));
    }

    /// 结构照真实未命名群的 ext_buffer：成员甲有群昵称，自己和成员乙没有；末尾两个 varint 字段跳过
    #[test]
    fn reads_room_members_from_ext_buffer() {
        fn ld(field: u8, v: &[u8]) -> Vec<u8> {
            let mut o = vec![(field << 3) | 2, v.len() as u8];
            o.extend_from_slice(v);
            o
        }
        let member = |u: &str, shown: Option<&str>| {
            let mut m = ld(1, u.as_bytes());
            if let Some(s) = shown {
                m.extend(ld(2, s.as_bytes()));
            }
            m.extend([3 << 3, 17]);
            ld(1, &m)
        };
        let mut buf = [member("u_a", Some("菜鸡程序员")), member("me", None), member("u_b", None)].concat();
        buf.extend([3 << 3, 0x92, 0x9a, 0xe4, 0xcd, 0x02]);
        assert_eq!(room_members(&buf), vec![("u_a".into(), "菜鸡程序员".into()), ("me".into(), String::new()), ("u_b".into(), String::new())]);
        assert!(room_members(&[0x0a, 0x7f, 0x01]).is_empty(), "长度越界不崩");
    }

    use super::*;

    /// 收藏 <favitem> 按类型取标题、正文、链接；没文字的用类型名
    #[test]
    fn favitem_fields_by_type() {
        let link = r#"<favitem type="5"><link>https://mp.weixin.qq.com/s?__biz=a&amp;mid=1</link><weburlitem><pagetitle>文章标题</pagetitle><pagedesc>摘要</pagedesc></weburlitem></favitem>"#;
        assert_eq!(fav_fields(link, 5), ("文章标题".into(), "摘要".into(), "https://mp.weixin.qq.com/s?__biz=a&mid=1".into()));
        let text = r#"<favitem type="1"><desc>第一行&#x0A;第二行</desc></favitem>"#;
        assert_eq!(fav_fields(text, 1), ("第一行".into(), "第一行
第二行".into(), String::new()), "没标题时取正文第一行，换行转义还原");
        let file = r#"<favitem type="8"><datalist><dataitem><datatitle>统计.xlsx</datatitle><datadesc>统计.xlsx</datadesc></dataitem></datalist></favitem>"#;
        assert_eq!(fav_fields(file, 8).0, "统计.xlsx");
        let img = r#"<favitem type="2"><datalist><dataitem><datatitle></datatitle><datadesc></datadesc></dataitem></datalist></favitem>"#;
        assert_eq!(fav_fields(img, 2), (fav_type(2).to_string(), String::new(), String::new()), "图片没文字：标题用类型名，正文不留 XML");
    }

    #[test]
    fn fixes_stored_favorites_once_without_versions() {
        let db = Connection::open_in_memory().unwrap();
        crate::store::init_schema(&db).unwrap();
        let xml = r#"<favitem type="1"><desc>收藏的文字</desc></favitem>"#;
        let fav = json!({ "id": "fav:1", "type_num": 1, "title": "", "content": xml, "url": "" });
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','favorite','fav:1','t',?1,1,1)", [fav.to_string()]).unwrap();
        db.execute("INSERT INTO raw (ts, source, host, path, url, body) VALUES (1,'wechat-local','wechat.local','/nuttle/wechat-local/favorites','u',?1)", [json!({ "favorites": [fav] }).to_string()]).unwrap();
        assert_eq!(fix_favorites(&db).unwrap(), 1);
        let d: Value = serde_json::from_str(&db.query_row("SELECT data FROM entities", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((d["title"].as_str(), d["content"].as_str()), (Some("收藏的文字"), Some("收藏的文字")));
        let raw: Value = serde_json::from_str(&db.query_row("SELECT body FROM raw", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!(raw["favorites"][0]["content"], "收藏的文字", "原始记录也改，重跑历史不会再变回 XML");
        assert_eq!(db.query_row("SELECT COUNT(*) FROM entity_versions", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "不留旧版本");
        assert_eq!(fix_favorites(&db).unwrap(), 0, "只做一次");
    }

    /// 启动时读收藏只写有变化的：真的入一遍库再比，没变 = 不写，改了来源名 / 新收藏 = 写
    #[test]
    fn favorites_unchanged_are_not_rewritten() {
        let dir = std::env::temp_dir().join(format!("nuttle-wl-fav-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        let mut f = json!({ "id": "fav:1", "type_num": 5, "kind_label": "链接", "title": "标题", "content": "", "url": "https://a.b/c", "source": "张三", "source_id": "wxid_1", "cover": "", "create_time": 100 });
        let batch = [json!({ "url": "https://wechat.local/nuttle/wechat-local/favorites", "source": "wechat-local", "ts": 100, "body": json!({ "favorites": [f] }).to_string() })];
        crate::store::ingest_batch(&db, &batch).unwrap();
        let old = stored_favorites(&db).unwrap();
        assert!(!fav_changed(&f, old.get("fav:1")), "没变的不写：{:?}", old.get("fav:1"));
        assert!(fav_changed(&f, None), "新收藏要写");
        f["source"] = json!("张三（改了备注）");
        assert!(fav_changed(&f, old.get("fav:1")), "来源名变了要写");
    }

    /// 会话消息经平台包入库，重复交不重复存，系统提示不存；关掉本机数据时会话与消息删掉、收藏不动
    #[test]
    fn ingests_chat_messages_and_purges() {
        let dir = std::env::temp_dir().join(format!("nuttle-wl-chat-{}", std::process::id()));
        let _rm = crate::store::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = crate::store::open(dir.clone()).unwrap();
        let db = app.db();
        let m = |ts: i64, from: &str, text: &str| json!({ "ts": ts, "from": from, "text": text, "type": "文本", "self": false, "system": false });
        let first = [m(100, "张三", "帐篷防雨吗"), m(160, "李四", "防雨"), json!({ "ts": 170, "text": "李四撤回了一条消息", "system": true })];
        assert_eq!(ingest_msgs(&db, "g1@chatroom", "露营群", &first).unwrap(), 2, "系统提示不存");
        // 合并转发：正文带上里面的话，id 仍按标题
        let mut rec = m(180, "王五", "[聊天记录] 群聊的聊天记录");
        rec["record"] = json!([{ "from": "赵六", "text": "营地要提前三天订" }]);
        ingest_msgs(&db, "g1@chatroom", "露营群", &[rec]).unwrap();
        let content: String = db.query_row("SELECT json_extract(data,'$.content') FROM entities WHERE kind='message' AND json_extract(data,'$.create_time')=180", [], |r| r.get(0)).unwrap();
        assert_eq!(content, "[聊天记录] 群聊的聊天记录\n赵六：营地要提前三天订");
        db.execute("DELETE FROM entities WHERE kind='message' AND json_extract(data,'$.create_time')=180", []).unwrap();
        assert_eq!(ingest_msgs(&db, "g1@chatroom", "露营群", &[m(160, "李四", "防雨"), m(200, "我", "好")]).unwrap(), 2);
        let n = |k: &str| db.query_row("SELECT COUNT(*) FROM entities WHERE platform='wechat-local' AND kind=?1", [k], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((n("message"), n("chat")), (3, 1), "同一条（发送者、时间、正文都一样）只存一次");
        let chat: Value = serde_json::from_str(&db.query_row("SELECT data FROM entities WHERE kind='chat'", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((chat["title"].as_str(), chat["message_count"].as_i64(), chat["last_time"].as_i64(), chat["is_group"].as_bool()), (Some("露营群"), Some(3), Some(200), Some(true)));
        let msg: Value = serde_json::from_str(&db.query_row("SELECT data FROM entities WHERE kind='message' ORDER BY CAST(json_extract(data,'$.create_time') AS INTEGER) LIMIT 1", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((msg["chat_id"].as_str(), msg["nickname"].as_str(), msg["content"].as_str()), (Some("g1@chatroom"), Some("张三"), Some("帐篷防雨吗")));
        // 改了备注再读：同一会话、同一秒、同样正文沿用已有 id，不重复入库（自检 High）
        ingest_msgs(&db, "g1@chatroom", "露营群", &[m(100, "张三（客户）", "帐篷防雨吗")]).unwrap();
        assert_eq!(n("message"), 3, "改备注后重读不重复");
        db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('wechat-local','favorite','fav:1','t','{}',1,1)", []).unwrap();
        purge_chats(&db).unwrap();
        assert_eq!((n("message"), n("chat"), n("favorite")), (0, 0, 1));
        assert_eq!(db.query_row("SELECT COUNT(*) FROM raw WHERE path LIKE '/nuttle/wechat-local/%'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }
    use aes::cipher::BlockEncryptMut;


    type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;

    // 按 SQLCipher 4 规则加密一页（仅测试用），再解密比对
    fn encrypt_page(key: &[u8; 32], plain: &[u8; PAGE_SZ], pgno: u32, salt: &[u8; 16], iv: &[u8; 16]) -> Vec<u8> {
        type Block = aes::cipher::Block<aes::Aes256>;
        let end = PAGE_SZ - RESERVE_SZ;
        let (src, out_prefix): (&[u8], usize) = if pgno == 1 { (&plain[16..end], SALT_SZ) } else { (&plain[..end], 0) };
        let mut blocks: Vec<Block> = src.chunks_exact(16).map(Block::clone_from_slice).collect();
        Aes256CbcEnc::new(key.into(), iv.into()).encrypt_blocks_mut(&mut blocks);
        let enc: Vec<u8> = blocks.iter().flat_map(|b| b.iter().copied()).collect();
        let mut page = vec![0u8; PAGE_SZ];
        if pgno == 1 {
            page[..SALT_SZ].copy_from_slice(salt);
        }
        page[out_prefix..out_prefix + enc.len()].copy_from_slice(&enc);
        page[end..end + 16].copy_from_slice(iv);
        page
    }

    #[test]
    fn roundtrip_page_decrypt() {
        let key = [7u8; 32];
        let salt = [0x5au8; 16];
        let iv = [0x11u8; 16];
        for pgno in [1u32, 2] {
            let mut plain = [0u8; PAGE_SZ];
            for (i, b) in plain.iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(13).wrapping_add(pgno as u8);
            }
            if pgno == 1 {
                plain[..16].copy_from_slice(SQLITE_HDR);
            }
            let enc = encrypt_page(&key, &plain, pgno, &salt, &iv);
            let dec = decrypt_page(&key, &enc, pgno).unwrap();
            // 正文区（去掉末尾 reserve）应一致
            assert_eq!(&dec[..PAGE_SZ - RESERVE_SZ], &plain[..PAGE_SZ - RESERVE_SZ], "pgno={pgno}");
            if pgno == 1 {
                assert_eq!(&dec[..16], SQLITE_HDR);
            }
        }
    }

    #[test]
    fn strips_sender_prefix() {
        assert_eq!(strip_sender("wxid_abc123:\nhello"), "hello");
        assert_eq!(strip_sender("<msg><appmsg>x"), "<msg><appmsg>x");
        assert_eq!(strip_sender("no prefix"), "no prefix");
    }

    #[test]
    fn parses_appmsg_link() {
        let xml = r#"<msg><appmsg><title>标题&amp;副标题</title><type>5</type><url>https://e.com/a?x=1&amp;y=2</url><sourcedisplayname>某公众号</sourcedisplayname></appmsg></msg>"#;
        let a = parse_appmsg(xml);
        assert_eq!(a.title.as_deref(), Some("标题&副标题"));
        assert_eq!(a.url.as_deref(), Some("https://e.com/a?x=1&y=2"));
        assert_eq!(a.source.as_deref(), Some("某公众号"));
        assert_eq!(a.sub, Some(5));
        assert_eq!(a.sub_label(), "链接");
    }

    /// 结构照真实消息：这几类没有标题，原来只显示「[分享]」「[其他]」
    #[test]
    fn messages_without_a_title_show_their_content() {
        let show = |ty: i64, body: &str| { let app = parse_appmsg(body); (msg_type(ty, &app), bare_text(ty, &app, body)) };
        let s = |k: &str, t: &str| (k.to_string(), Some(t.to_string()));
        assert_eq!(show(49, "<msg><appmsg appid=\"\"><type>87</type><announcement><![CDATA[<group_notice_item><datalist count=\"1\"><dataitem datatype=\"1\"><datadesc>开头</datadesc></dataitem></datalist></group_notice_item>]]></announcement><textannouncement><![CDATA[明晚 8 点开会\n请准时]]></textannouncement></appmsg></msg>"), s("群公告", "明晚 8 点开会\n请准时"));
        assert_eq!(show(49, "<msg><appmsg><title /><des>行程草稿</des><type>24</type></appmsg></msg>"), s("笔记", "行程草稿"));
        assert_eq!(show(49, "<msg><appmsg><title /><type>8</type></appmsg></msg>"), ("表情".into(), None));
        assert_eq!(show(50, "<voipmsg type=\"VoIPBubbleMsg\"><VoIPBubbleMsg><msg><![CDATA[通话时长 01:01]]></msg><room_type>1</room_type></VoIPBubbleMsg></voipmsg>"), s("通话", "通话时长 01:01"));
        assert_eq!(show(48, "<msg><location x=\"1\" y=\"2\" label=\"人民路 1 号\" poiname=\"图书馆 &amp; 咖啡\" /></msg>"), s("位置", "图书馆 & 咖啡 · 人民路 1 号"));
        assert_eq!(show(48, "<msg><location x=\"1\" y=\"2\" label=\"人民路 1 号\" poiname=\"[位置]\" /></msg>"), s("位置", "人民路 1 号"));
        assert_eq!(show(42, "<msg username=\"u\" nickname=\"小明\" />"), s("名片", "小明"));
        assert_eq!(show(3, "<msg><img /></msg>"), ("图片".into(), None));
        assert_eq!(show(49, "<msg><appmsg><title>微信转账</title><des>收到转账</des><type>2000</type><wcpayinfo><feedesc>￥12.00</feedesc></wcpayinfo></appmsg></msg>"), s("转账", "￥12.00"));
        assert_eq!(show(49, "<msg><appmsg><title>有标题</title><des>摘要</des><type>5</type></appmsg></msg>"), ("链接".into(), None), "有标题的照旧用标题");
        let live = "<msg><appmsg><title>当前微信版本不支持展示该内容，请升级至最新版本。</title><type>63</type><url>https://support.weixin.qq.com/security/readtemplate?t=x</url><finderLive><finderLiveID>7</finderLiveID><finderUsername>v2_x</finderUsername><finderObjectID>14</finderObjectID><nickname>某主播</nickname><desc>今晚开讲</desc><media><coverUrl>https://a.b/c.jpg</coverUrl></media></finderLive></appmsg></msg>";
        let app = parse_appmsg(live);
        assert_eq!((app.url.as_deref(), msg_type(49, &app).as_str()), (None, "视频号"), "占位页不当链接");
        let f = finder_of(live).unwrap();
        assert_eq!((f["live"].as_bool(), f["object_id"].as_str(), f["cover"].as_str()), (Some(true), Some("14"), Some("https://a.b/c.jpg")));
        assert_eq!(message_content(&json!({ "text": app.title, "finder": f })), "视频号直播 · 某主播：今晚开讲");
        assert_eq!(message_content(&json!({ "text": "占位", "finder": { "nickname": "某号", "desc": null } })), "视频号 · 某号");
    }

    #[test]
    fn md5_filehelper_table() {
        assert_eq!(md5_hex("filehelper"), "9e20f478899dc29eb19741386f9343c8");
    }

    /// 只重新解密密文变了的页；源文件没变就直接用副本
    /// 结构照真实的合并转发：recorditem 里转义过的 recordinfo，文字 / 链接 / 图片三种条目
    #[test]
    fn reads_forwarded_chat_record() {
        let inner = "<recordinfo><title>Deror的聊天记录</title><datalist count=\"3\">\
            <dataitem datatype=\"5\" dataid=\"a\"><datatitle>社保基金会：坚决拥护党中央决定</datatitle><sourcename>Deror</sourcename></dataitem>\
            <dataitem datatype=\"1\" dataid=\"b\"><datadesc>大家看看这个</datadesc><sourcename>Deror</sourcename><sourcetime>2026-7-7&amp;#x20;10:54</sourcetime><srcMsgCreateTime>1783392840</srcMsgCreateTime><sourceheadurl>https://wx.qlogo.cn/mmhead/ver_1/x/132</sourceheadurl></dataitem>\
            <dataitem datatype=\"2\" dataid=\"c\"><dataitemsource><hashusername>x</hashusername></dataitemsource><sourcename>小明</sourcename></dataitem></datalist></recordinfo>";
        let esc = inner.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let xml = format!("<msg><appmsg><title>Deror的聊天记录</title><type>19</type><recorditem>{esc}</recorditem></appmsg></msg>");
        let items = record_items(&xml);
        assert_eq!(items.len(), 3);
        assert_eq!((items[0]["from"].as_str(), items[0]["text"].as_str()), (Some("Deror"), Some("[链接] 社保基金会：坚决拥护党中央决定")));
        assert_eq!(items[1]["text"], "大家看看这个");
        assert_eq!((items[1]["time"].as_i64(), items[1]["avatar"].as_str()), (Some(1783392840), Some("https://wx.qlogo.cn/mmhead/ver_1/x/132")));
        assert!(items[0]["time"].is_null() && items[0]["avatar"].is_null(), "没有就不带");
        assert_eq!((items[2]["from"].as_str(), items[2]["text"].as_str()), (Some("小明"), Some("[图片]")));
        let cdata = format!("<msg><appmsg><type>19</type><recorditem><![CDATA[{inner}]]></recorditem></appmsg></msg>");
        assert_eq!(record_items(&cdata).len(), 3, "CDATA 包着也认");
        assert!(record_items("<msg><appmsg><type>5</type></appmsg></msg>").is_empty());
        // 嵌套（结构照真实数据）：自己的字段在 <recordxml> 前，里面的条目不能摊平到外层，也不能抢走外层的发送人
        let nested = "<recordinfo><datalist count=\"2\">\
            <dataitem datatype=\"17\" dataid=\"n\"><datatitle>群聊的聊天记录</datatitle><sourcename>坤</sourcename><srcMsgCreateTime>100</srcMsgCreateTime>\
              <recordxml><recordinfo><datalist count=\"2\">\
                <dataitem datatype=\"1\" dataid=\"n1\"><datadesc>里面第一句</datadesc><sourcename>乔</sourcename><dataitemsource><hashusername>q</hashusername></dataitemsource></dataitem>\
                <dataitem datatype=\"1\" dataid=\"n2\"><datadesc>里面第二句</datadesc><sourcename>乔</sourcename></dataitem>\
              </datalist></recordinfo></recordxml></dataitem>\
            <dataitem datatype=\"1\" dataid=\"o\"><datadesc>外面一句</datadesc><sourcename>汀</sourcename><fromnewmsgid>222</fromnewmsgid>\
              <refermsgitem><type>1</type><svrid>111</svrid><displayname>白先生</displayname><content>&lt;msg&gt;&lt;sourcename&gt;别抢&lt;/sourcename&gt;&lt;/msg&gt;</content><referdesc>白先生：培训没有复购</referdesc></refermsgitem></dataitem>\
            <dataitem datatype=\"1\" dataid=\"p\"><fromnewmsgid>333</fromnewmsgid><refermsgitem><content>&lt;msg&gt;&lt;appmsg&gt;&lt;title&gt;x&lt;/title&gt;&lt;/appmsg&gt;&lt;/msg&gt;</content><svrid>222</svrid><displayname>汀</displayname><referdesc>外面一句</referdesc></refermsgitem>\
              <datadesc>做成会员制就有复购了</datadesc><sourcename>东山</sourcename></dataitem></datalist></recordinfo>";
        let items = record_items(&format!("<msg><appmsg><type>19</type><recorditem><![CDATA[{nested}]]></recorditem></appmsg></msg>"));
        assert_eq!(items.len(), 3, "里面的两条不摊到外层；引用在前面的回复也不能丢");
        assert_eq!((items[2]["from"].as_str(), items[2]["text"].as_str()), (Some("东山"), Some("做成会员制就有复购了")), "真实顺序：引用在正文、发送人前面");
        assert_eq!(items[2]["quote"], json!({ "from": "汀", "text": "外面一句", "id": "222" }));
        assert_eq!((items[0]["from"].as_str(), items[0]["text"].as_str(), items[0]["time"].as_i64()), (Some("坤"), Some("[聊天记录] 群聊的聊天记录"), Some(100)));
        assert_eq!(items[0]["record"].as_array().map(|r| r.iter().map(|x| x["text"].as_str().unwrap_or("")).collect::<Vec<_>>()), Some(vec!["里面第一句", "里面第二句"]));
        assert_eq!((items[1]["from"].as_str(), items[1]["text"].as_str(), items[1]["id"].as_str()), (Some("汀"), Some("外面一句"), Some("222")));
        assert_eq!(items[1]["quote"], json!({ "from": "白先生", "text": "培训没有复购", "id": "111" }), "引用：被引用人、那句（去掉重复的「名字：」）、原消息 id");
        assert!(items[0]["record"][0]["quote"].is_null(), "没有引用就不带");
    }

    #[test]
    fn system_message_text() {
        assert_eq!(sys_text("<sysmsg type=\"revokemsg\"><revokemsg>&quot;小明&quot; 撤回了一条消息</revokemsg><announcement_id>0</announcement_id></sysmsg>"), "\"小明\" 撤回了一条消息", "别的标签里的数值不拼进来");
        assert_eq!(sys_text("\"林勇\" 邀请 \"Ao\" 加入了群聊"), "\"林勇\" 邀请 \"Ao\" 加入了群聊");
        assert_eq!(sys_text("<sysmsg type=\"x\"><a>1797929399</a><b>0</b></sysmsg>"), "", "只有时间戳的系统消息没有可显示的文字");
        assert_eq!(msg_type(10000, &AppMsg::default()), "系统");
    }

    #[test]
    fn contact_names_reused_until_files_change() {
        let _g = wx_lock(); // 别的测试里的 purge_plain 会清掉它
        let dir = std::env::temp_dir().join(format!("nuttle-wl-names-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("contact")).unwrap();
        let src = dir.join("contact").join("contact.db");
        std::fs::write(&src, b"x").unwrap();
        *CONTACTS.lock().unwrap() = Some((contact_sig(&src), Names::new(std::collections::HashMap::from([("wxid_a".to_string(), "老王".to_string())]))));
        let read = || read_contact_names(&dir, &dir.join("view.tmp"), &WxKeys::Passphrase([1; 32]));
        assert_eq!(read().unwrap()["wxid_a"], "老王", "文件没变就用上次读的");
        std::fs::write(&src, b"xx").unwrap();
        let plain = plain_path(&src, &dir.join("view.tmp"));
        std::fs::create_dir_all(plain.parent().unwrap()).unwrap();
        for (p, t) in [(plain.clone(), String::new()), (beside(&plain, ".pages"), String::new()), (beside(&plain, ".at"), format!("{}\n0 0 0 0 0 0", db_sig(&src)))] {
            std::fs::write(p, t).unwrap();
        }
        assert_eq!(read().unwrap()["wxid_a"], "老王", "原文件变了、没有新内容（微信存盘），还用上次读的");
        std::fs::write(dir.join("contact").join("contact.db-wal"), b"y").unwrap();
        assert!(read().is_err(), "-wal 变了要重读（这里不是真库，所以读不出来）");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn plain_copy_is_incremental() {
        let passphrase = [5u8; 32];
        let salt = [0x21u8; 16];
        let key = derive_key(&passphrase, &salt);
        let page = |pgno: u32, fill: u8| {
            let mut p = [fill; PAGE_SZ];
            if pgno == 1 {
                p[..16].copy_from_slice(SQLITE_HDR);
            }
            encrypt_page(&key, &p, pgno, &salt, &[pgno as u8; 16])
        };
        let dir = std::env::temp_dir().join(format!("nuttle-wl-inc-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("message")).unwrap();
        let src = dir.join("message").join("message_9.db");
        let tmp = dir.join("view.tmp");
        std::fs::write(&src, [page(1, 0), page(2, 0xa2), page(3, 0xa3)].concat()).unwrap();
        let plain = plain_copy(&src, &tmp, &WxKeys::Passphrase(passphrase)).unwrap();
        let p1 = std::fs::read(&plain).unwrap();
        assert_eq!((&p1[..16], p1[PAGE_SZ + 100], p1[2 * PAGE_SZ + 100]), (SQLITE_HDR as &[u8], 0xa2, 0xa3));
        // 把副本第 2 页改坏做记号；源文件只换第 3 页
        let mut marked = p1.clone();
        marked[PAGE_SZ + 100] = 0xee;
        std::fs::write(&plain, &marked).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&src, [page(1, 0), page(2, 0xa2), page(3, 0xb3)].concat()).unwrap();
        let p2 = std::fs::read(plain_copy(&src, &tmp, &WxKeys::Passphrase(passphrase)).unwrap()).unwrap();
        assert_eq!(p2[2 * PAGE_SZ + 100], 0xb3, "变了的页重新解密");
        assert_eq!(p2[PAGE_SZ + 100], 0xee, "没变的页不重解（记号还在）");
        // 源文件没再变：直接用副本（记号依然在）
        assert_eq!(std::fs::read(plain_copy(&src, &tmp, &WxKeys::Passphrase(passphrase)).unwrap()).unwrap()[PAGE_SZ + 100], 0xee);
        // 正在写的库变长了：旧页照样不重解，只解新增的页
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&src, [page(1, 0), page(2, 0xa2), page(3, 0xb3), page(4, 0xa4)].concat()).unwrap();
        let p3 = std::fs::read(plain_copy(&src, &tmp, &WxKeys::Passphrase(passphrase)).unwrap()).unwrap();
        assert_eq!((p3.len(), p3[PAGE_SZ + 100], p3[3 * PAGE_SZ + 100]), (4 * PAGE_SZ, 0xee, 0xa4), "变长时只解新增的页");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 微信日志：头 + 每帧（页号, 写完后总页数, 加密的页）。和 SQLite 一样从头写，old 里后面的旧帧留着
    fn wal_bytes(salt: [u32; 2], frames: &[Frame], old: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = [0x377f_0682, 3_007_000, PAGE_SZ as u32, 0, salt[0], salt[1]].iter().flat_map(|x: &u32| x.to_be_bytes()).collect();
        let mut ck = wal_cksum(0, 0, &out, false);
        out.extend([ck.0, ck.1].iter().flat_map(|x| x.to_be_bytes()));
        for (no, total, page) in frames {
            let head: Vec<u8> = [*no, *total].iter().flat_map(|x| x.to_be_bytes()).collect();
            ck = wal_cksum(ck.0, ck.1, &head, false);
            ck = wal_cksum(ck.0, ck.1, page, false);
            out.extend(head);
            out.extend([salt[0], salt[1], ck.0, ck.1].iter().flat_map(|x| x.to_be_bytes()));
            out.extend(page);
        }
        out.extend(old.iter().skip(out.len()));
        out
    }

    #[test]
    fn new_messages_follow_the_log_without_rereading_the_database() {
        let (passphrase, salt) = ([6u8; 32], [0x31u8; 16]);
        let key = derive_key(&passphrase, &salt);
        let keys = WxKeys::Passphrase(passphrase);
        let page = |pgno: u32, fill: u8| {
            let mut p = [fill; PAGE_SZ];
            if pgno == 1 {
                p[..16].copy_from_slice(SQLITE_HDR);
            }
            encrypt_page(&key, &p, pgno, &salt, &[pgno as u8; 16])
        };
        let dir = std::env::temp_dir().join(format!("nuttle-wl-log-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("message")).unwrap();
        let (src, tmp) = (dir.join("message").join("message_8.db"), dir.join("view.tmp"));
        // 写好主库与日志，读一次明文库：(每页的内容, 有没有新内容)
        let step = |main: &[Vec<u8>], log: Option<&[u8]>| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(&src, main.concat()).unwrap();
            match log {
                Some(b) => std::fs::write(beside(&src, "-wal"), b).unwrap(),
                None => std::fs::remove_file(beside(&src, "-wal")).unwrap(),
            }
            let (plain, news) = follow_db(&src, &tmp, &keys).unwrap();
            let b = std::fs::read(plain).unwrap();
            (b.chunks(PAGE_SZ).map(|p| p[100]).collect::<Vec<u8>>(), news)
        };
        // 主库第 3 页悄悄改成 0xc3：真实里不会有，这里用来看有没有整份重读
        let (p1, p3, peek) = (page(1, 0), page(3, 0xa3), page(3, 0xc3));
        let mut gen: Vec<Frame> = vec![(2, 3, page(2, 0xb2))];
        let log = wal_bytes([7, 1], &gen, &[]);
        assert_eq!(step(&[p1.clone(), page(2, 0xa2), p3], Some(&log)), (vec![0, 0xb2, 0xa3], true), "第一次：主库整份解开，叠上日志");
        gen.push((4, 4, page(4, 0xb4)));
        gen.push((3, 0, page(3, 0x99)));
        let main = [p1.clone(), page(2, 0xa2), peek.clone()];
        assert_eq!(step(&main, Some(&wal_bytes([7, 1], &gen, &[]))), (vec![0, 0xb2, 0xa3, 0xb4], true), "只并新增的帧：库变长、没提交的不算、主库不重读");
        gen[2] = (2, 4, page(2, 0xd2)); // 没提交的那帧被下一笔盖掉，写完就存盘换代；这一笔我们没看过
        let old = wal_bytes([7, 1], &gen, &[]);
        let main = [p1.clone(), page(2, 0xd2), peek.clone(), page(4, 0xb4)];
        assert_eq!(step(&main, Some(&wal_bytes([8, 5], &[(4, 4, page(4, 0xe4))], &old))), (vec![0, 0xd2, 0xa3, 0xe4], true), "换代：先补完上一代留下的，再接新的");
        let old = wal_bytes([8, 5], &[(4, 4, page(4, 0xe4))], &old);
        let main = [p1.clone(), page(2, 0xd2), peek.clone(), page(4, 0xe4)];
        assert_eq!(step(&main, Some(&wal_bytes([9, 5], &[], &old))), (vec![0, 0xd2, 0xa3, 0xe4], false), "只是存回主库：没有新内容");
        assert_eq!(step(&main, Some(&wal_bytes([11, 5], &[], &old))), (vec![0, 0xd2, 0xc3, 0xe4], true), "隔了不止一代：按主库整份核对");
        let main = [p1.clone(), page(2, 0xd2), page(3, 0xf3), page(4, 0xe4)];
        assert_eq!(step(&main, Some(&wal_bytes([12, 5], &[(2, 4, page(2, 0x12))], &old))), (vec![0, 0x12, 0xf3, 0xe4], true), "没看过的旧帧可能被盖掉了：整份核对");
        assert_eq!(step(&[p1, page(2, 0x22), peek], None), (vec![0, 0x22, 0xc3], true), "微信关了、日志没了：主库就是全部");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_real_log_reads_like_the_original_and_a_broken_copy_is_rebuilt() {
        let dir = std::env::temp_dir().join(format!("nuttle-wl-real-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("message")).unwrap();
        let (real, src, tmp) = (dir.join("real.db"), dir.join("message").join("message_7.db"), dir.join("view.tmp"));
        let (passphrase, salt) = ([8u8; 32], [0x44u8; 16]);
        let (key, keys) = (derive_key(&passphrase, &salt), WxKeys::Passphrase(passphrase));
        let enc = |pgno: u32, p: &[u8]| encrypt_page(&key, p.try_into().unwrap(), pgno, &salt, &[pgno as u8; 16]);
        let db = acceptance::plain(&real).unwrap();
        db.execute_batch("CREATE TABLE t(x TEXT); PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;").unwrap();
        let add = |n: usize| {
            for i in 0..n {
                db.execute("INSERT INTO t VALUES(?1)", ["x".repeat(300 + i * 97 % 900)]).unwrap();
            }
        };
        // SQLite 写的真库、真日志照微信的样子加密一份，用我们的读法读，结果要和原库一样
        let same = |when: &str| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let main = std::fs::read(&real).unwrap();
            std::fs::write(&src, main.chunks(PAGE_SZ).zip(1u32..).flat_map(|(p, n)| enc(n, p)).collect::<Vec<u8>>()).unwrap();
            let log = std::fs::read(beside(&real, "-wal")).unwrap();
            let gen = [be32(&log, 16), be32(&log, 20)];
            let frames: Vec<Frame> = log[32..].chunks_exact(FRAME_SZ).take_while(|f| [be32(f, 8), be32(f, 12)] == gen).map(|f| (be32(f, 0), be32(f, 4), enc(be32(f, 0), &f[24..]))).collect();
            let old = std::fs::read(beside(&src, "-wal")).unwrap_or_default();
            std::fs::write(beside(&src, "-wal"), wal_bytes(gen, &frames, &old)).unwrap();
            let sum = |c: &Connection| c.query_row("SELECT COUNT(*), COALESCE(SUM(LENGTH(x)), 0) FROM t", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).unwrap();
            assert_eq!(sum(&open_db(&src, &tmp, &keys).unwrap()), sum(&db), "{when}");
        };
        add(3);
        same("第一次读");
        add(60);
        same("新消息让库变长、还没存回主库");
        for _ in 0..3 {
            db.execute_batch("PRAGMA wal_checkpoint(RESTART);").unwrap();
            add(4);
            same("存回主库、日志换代");
            add(9);
            same("同一代里又来几条");
        }
        db.execute("DELETE FROM t WHERE rowid % 2 = 0", []).unwrap();
        same("删掉一半");
        let mut broken = std::fs::read(plain_path(&src, &tmp)).unwrap();
        broken[28..32].fill(0x7f); // 库头说的页数比文件长
        std::fs::write(plain_path(&src, &tmp), broken).unwrap();
        same("副本坏了自己重解");
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 分片按「从什么时候开始」从新到旧读，不看文件时间；同一秒发的几条按微信的序号排；没变过、又没有这个会话的片不再打开
    #[test]
    fn a_chat_is_read_in_order_across_shards() {
        let base = std::env::temp_dir().join(format!("nuttle-wl-shards-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let (dir, tmp) = (base.join("wxid_me_ab12").join("db_storage"), base.join("tmp").join("view.tmp"));
        std::fs::create_dir_all(dir.join("message")).unwrap();
        let (passphrase, salt) = ([8u8; 32], [0x45u8; 16]);
        let (key, keys) = (derive_key(&passphrase, &salt), WxKeys::Passphrase(passphrase));
        let put = |n: i64, start: i64, chat: &str, rows: &[(i64, i64, i64, &str)]| {
            let real = base.join(format!("{n}.db"));
            let db = acceptance::plain(&real).unwrap();
            let t = format!("Msg_{}", md5_hex(chat));
            db.execute_batch(&format!("CREATE TABLE Timestamp(timestamp INTEGER); INSERT INTO Timestamp VALUES({start});
                CREATE TABLE Name2Id(user_name TEXT); INSERT INTO Name2Id VALUES('wxid_a'),('wxid_me');
                CREATE TABLE [{t}](local_id INTEGER PRIMARY KEY, server_id INTEGER, local_type INTEGER, sort_seq INTEGER, real_sender_id INTEGER, create_time INTEGER, message_content TEXT, packed_info_data BLOB, WCDB_CT_message_content INTEGER);")).unwrap();
            for (ts, seq, who, text) in rows {
                db.execute(&format!("INSERT INTO [{t}](local_type, sort_seq, real_sender_id, create_time, message_content) VALUES(1, ?1, ?2, ?3, ?4)"), rusqlite::params![seq, who, ts, text]).unwrap();
            }
            drop(db);
            let page = |(p, n): (&[u8], u32)| encrypt_page(&key, p.try_into().unwrap(), n, &salt, &[n as u8; 16]);
            std::fs::write(dir.join("message").join(format!("message_{n}.db")), std::fs::read(&real).unwrap().chunks(PAGE_SZ).zip(1u32..).flat_map(page).collect::<Vec<u8>>()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
        };
        // 文件时间：1 最早、2 居中、5 最新；时间段：2 最早、1 居中、5 最新。最早那片还有另一个会话
        put(1, 200, "u", &[(200, 200_000, 1, "中一"), (210, 210_000, 1, "中二")]);
        put(2, 100, "u", &[(100, 100_000, 1, "早一"), (110, 110_000, 1, "早二"), (120, 120_000, 1, "早三")]);
        put(5, 300, "u", &[(300, 300_002, 2, "后发"), (300, 300_001, 1, "先发")]);
        let names = std::collections::HashMap::from([("wxid_a".to_string(), "老王".to_string())]);
        let read = |chat: &str, limit: usize| read_chats_from_shards(&dir, &tmp, &keys, &[chat.to_string()], &names, limit).unwrap().remove(chat).unwrap();
        let text = |v: Vec<Value>| v.iter().map(|m| format!("{}{}", m["from"].as_str().unwrap(), m["text"].as_str().unwrap())).collect::<Vec<_>>();
        assert_eq!(text(read("u", 4)), ["我后发", "老王先发", "老王中二", "老王中一"]);
        assert_eq!(text(read("u", 100)).len(), 7);
        let copy = plain_path(&dir.join("message").join("message_2.db"), &tmp);
        std::fs::remove_file(&copy).unwrap();
        assert!(read("没聊过的人", 4).is_empty() && !copy.exists(), "没有这个会话的片不再打开");
        assert_eq!(read("u", 100).len(), 7);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn derive_then_decrypt_roundtrip() {
        // 全链路：passphrase → 派生 → 加密第 1 页 → decrypt_db 用 passphrase 能解回
        let passphrase = [9u8; 32];
        let salt = [0x3cu8; 16];
        let iv = [0x77u8; 16];
        let enc = derive_key(&passphrase, &salt);
        let mut plain = [0u8; PAGE_SZ];
        plain[..16].copy_from_slice(SQLITE_HDR);
        let page = encrypt_page(&enc, &plain, 1, &salt, &iv);
        let dir = std::env::temp_dir();
        let src = dir.join("nuttle_wl_src.tmp");
        let out = dir.join("nuttle_wl_out.tmp");
        std::fs::write(&src, &page).unwrap();
        decrypt_db(&src, &out, &WxKeys::Passphrase(passphrase)).unwrap();
        let got = std::fs::read(&out).unwrap();
        assert_eq!(&got[..16], SQLITE_HDR);
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_file(&out);
    }
}
