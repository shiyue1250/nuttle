//! Nuttle 补丁：原样透传（不解密）的 CONNECT 隧道登记在这里，宿主可以按域名关掉。
//! 用途：某个网站开着时才开启采集，浏览器会一直复用开启前建好的透传连接（刷新也不换），永远采不到；
//! 开启后把这些连接关掉，浏览器自动重连，新连接就会走解密。见 Nuttle。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

/// 透传隧道空闲多久（两个方向都没数据）就关掉（Nuttle）：浏览器会自动重连；
/// WebSocket、直播流都有几十秒一次的心跳，不受影响。防止没人用的连接越积越多占着句柄
const IDLE: Duration = Duration::from_secs(600);

/// 代理同时最多服务多少条连接（Nuttle）：每条连接占两个句柄（进 + 出），3000 条约 6000 个，
/// 给库、日志、预取留足余量（Mac 启动时上限提到 10240）。满了新连接在系统队列里等，不去抢句柄
pub const MAX_CONNS: usize = 3000;

fn conns() -> &'static Arc<Semaphore> {
    static S: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();
    S.get_or_init(|| Arc::new(Semaphore::new(MAX_CONNS)))
}

/// 接一条新连接前先拿一个名额，连接结束时放回
pub async fn conn_permit() -> OwnedSemaphorePermit {
    conns().clone().acquire_owned().await.expect("连接名额的信号量不会关闭")
}

/// 正在服务的连接数（反馈诊断用）
pub fn active_conns() -> usize {
    MAX_CONNS - conns().available_permits()
}

static NEXT: AtomicU64 = AtomicU64::new(0);
static OPEN: Mutex<Option<HashMap<u64, (String, Arc<Notify>)>>> = Mutex::new(None);

fn open() -> std::sync::MutexGuard<'static, Option<HashMap<u64, (String, Arc<Notify>)>>> {
    OPEN.lock().unwrap_or_else(|p| p.into_inner())
}

/// 关掉域名满足条件的透传隧道，返回关掉的条数
pub fn close_where(f: impl Fn(&str) -> bool) -> usize {
    let mut n = 0;
    for (host, stop) in open().iter().flat_map(|m| m.values()) {
        if f(host) {
            stop.notify_one();
            n += 1;
        }
    }
    n
}

struct Entry(u64);
impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(m) = open().as_mut() {
            m.remove(&self.0);
        }
    }
}

/// 从隧道开始算的秒数（用 tokio 的时钟，测试里能快进）
fn secs(base: tokio::time::Instant) -> u64 {
    base.elapsed().as_secs()
}

/// 单向搬运，每搬一次记下时间；读到结尾就关写端（半关闭照常传给另一端）
async fn pump<R, W>(r: &mut R, w: &mut W, last: &AtomicU64, base: tokio::time::Instant) -> std::io::Result<()>
where
    R: AsyncRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin + ?Sized,
{
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = r.read(&mut buf).await?;
        if n == 0 {
            w.shutdown().await.ok();
            return Ok(());
        }
        w.write_all(&buf[..n]).await?;
        last.store(secs(base), Ordering::Relaxed);
    }
}

/// 双向转发到两端都结束、空闲超过 IDLE，或被 `close_where` 关掉
pub async fn copy<A, B>(host: &str, a: &mut A, b: &mut B) -> std::io::Result<()>
where
    A: AsyncRead + AsyncWrite + Unpin + ?Sized,
    B: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stop = Arc::new(Notify::new());
    open().get_or_insert_with(HashMap::new).insert(id, (host.to_string(), stop.clone()));
    let _entry = Entry(id);
    let base = tokio::time::Instant::now();
    let last = AtomicU64::new(0);
    let (mut ar, mut aw) = tokio::io::split(a);
    let (mut br, mut bw) = tokio::io::split(b);
    let both = async {
        // 一端出错就整条结束（同 copy_bidirectional）；正常读完的一端等另一端
        tokio::try_join!(pump(&mut ar, &mut bw, &last, base), pump(&mut br, &mut aw, &last, base)).map(|_| ())
    };
    let idle = async {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if secs(base).saturating_sub(last.load(Ordering::Relaxed)) >= IDLE.as_secs() {
                return;
            }
        }
    };
    tokio::select! {
        r = both => r,
        _ = idle => Ok(()),
        _ = stop.notified() => Ok(()),
    }
}
