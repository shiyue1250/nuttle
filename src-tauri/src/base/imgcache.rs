//! 平台图片本地缓存：小红书等平台的图片链接带时间戳签名，几天后就 403，
//! 不存到本地的话首页封面墙、详情封面过几天全裂。界面上的平台图片都经 `/api/img?u=` 取：
//! 本地有就直接给，没有就拉一次存进 `data/imgcache/`。插件上报资源时顺手预取封面，采完隔几天再看也在。
//! 只放行各平台的图片 CDN 域名——这个接口在 127.0.0.1 上，不能被别的网页借去访问任意地址。

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

static DIR: OnceLock<PathBuf> = OnceLock::new();
/// 本次运行里预取失败过的地址：同一条内容每被刷到一次就上报一次，失效的头像链接会反复去拉、反复刷日志
// ponytail: 只记在内存里，重启后再试一次（网络可能已经好了）
static FAILED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

const HOSTS: &[&str] = &[
    "xhscdn.com", "xiaohongshu.com", "qpic.cn", "qlogo.cn", "wx.qq.com", "weixin.qq.com", "twimg.com", "redd.it",
    "redditmedia.com", "redditstatic.com", "ytimg.com", "ggpht.com", "cdninstagram.com", "fbcdn.net", "douyinpic.com",
    "byteimg.com", "hdslb.com", "kwimgs.com", "yximgs.com", "media-amazon.com", "ssl-images-amazon.com",
    // 飞书文档图片：要登录态才拉得到，靠代理在浏览器显示时存下（put）；没存到的拉不到就算了
    "internal-api-drive-stream.feishu.cn",
    // 视频号直播间商品图、直播封面。wxapp.tc.qq.com 的 /nuttle/ 是插件上报用的假地址，在 allowed 里挡掉
    "wxapp.tc.qq.com", "finder.video.qq.com",
];
const MAX_BYTES: usize = 10 * 1024 * 1024;

pub fn init(data: &std::path::Path) {
    let d = data.join("imgcache");
    std::fs::create_dir_all(&d).ok();
    DIR.set(d).ok();
}

/// 允许缓存的平台图片：返回规范化（http 升 https）后的地址
pub fn allowed(url: &str) -> Option<String> {
    let mut u = reqwest::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    if !HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
        return None;
    }
    if u.path().starts_with("/nuttle/") {
        return None;
    }
    u.set_scheme("https").ok()?;
    Some(u.to_string())
}

/// FNV-1a：文件名要跨版本稳定（DefaultHasher 不保证）
fn key(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn path_of(url: &str) -> Option<PathBuf> {
    Some(DIR.get()?.join(key(url)))
}

/// 取图（地址须先过 `allowed`）：本地有就读本地，没有就拉一次并存下
pub async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let path = path_of(url).ok_or("图片缓存目录没初始化")?;
    if let Ok(b) = std::fs::read(&path) {
        if !b.is_empty() {
            return Ok(b);
        }
    }
    // 共用一个客户端（连接复用）；原来每张图新建一个，一批封面就是一批新连接
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let client = match CLIENT.get() {
        Some(c) => c,
        None => {
            let c = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
            CLIENT.get_or_init(|| c)
        }
    };
    let resp = client.get(url).header(reqwest::header::USER_AGENT, "Mozilla/5.0").send().await.map_err(why)?;
    let resp = resp.error_for_status().map_err(why)?;
    let b = resp.bytes().await.map_err(why)?;
    if b.is_empty() || b.len() > MAX_BYTES || mime(&b).is_none() {
        return Err("不是图片".into());
    }
    std::fs::write(&path, &b).map_err(|e| e.to_string())?;
    Ok(b.to_vec())
}

/// 本地已经存过这张图（地址须是 allowed 认的）
pub fn has(url: &str) -> bool {
    allowed(url).and_then(|u| path_of(&u)).is_some_and(|p| p.exists())
}

/// 代理在浏览器显示图片时顺手存下（飞书文档图片）：同一地址已有更大的就不覆盖（预览图、封面图尺寸不同）
pub fn put(url: &str, b: &[u8]) {
    let Some(path) = allowed(url).and_then(|u| path_of(&u)) else { return };
    if b.is_empty() || b.len() > MAX_BYTES || mime(b).is_none() || std::fs::metadata(&path).is_ok_and(|m| m.len() as usize >= b.len()) {
        return;
    }
    if let Err(e) = std::fs::write(&path, b) {
        crate::elog!("[nuttle] 存图失败 {url}: {e}");
    }
}

/// reqwest 的错误自带完整地址、却不带真正原因（超时 / 连不上）：去掉地址，补上原因
fn why(e: reqwest::Error) -> String {
    let e = e.without_url();
    match std::error::Error::source(&e) {
        Some(s) => format!("{e}: {s}"),
        None => e.to_string(),
    }
}

/// 采集时预取（不阻塞入库；不在异步运行时里就跳过，等界面显示时再取）。失败过的本次运行不再试
pub fn prefetch(url: &str) {
    let Some(u) = allowed(url) else { return };
    if path_of(&u).is_some_and(|p| p.exists()) || FAILED.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|s| s.contains(&u)) {
        return;
    }
    // 句柄紧张时先不预取，等界面显示时再取
    if crate::netguard::under_pressure() {
        return;
    }
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        // 同时最多取 4 张：一屏几十张封面一齐发，会占满句柄
        static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
        h.spawn(async move {
            let Ok(_slot) = SLOTS.acquire().await else { return };
            if let Err(e) = fetch(&u).await {
                crate::elog!("[nuttle] 预取封面失败 {u}: {e}");
                FAILED.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(Default::default).insert(u);
            }
        });
    }
}

/// 按文件头认图片格式
pub fn mime(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f', ..] => Some("image/avif"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_platform_image_hosts_and_upgrades_to_https() {
        assert_eq!(allowed("http://sns-webpic-qc.xhscdn.com/a/b!n").as_deref(), Some("https://sns-webpic-qc.xhscdn.com/a/b!n"));
        assert!(allowed("https://pbs.twimg.com/media/x.jpg").is_some());
        assert!(allowed("http://192.168.1.1/admin").is_none(), "局域网地址不放行");
        assert!(allowed("https://evil.com/xhscdn.com.jpg").is_none());
        assert!(allowed("https://xhscdn.com.evil.com/x").is_none());
        assert!(allowed("file:///c:/x").is_none());
        assert_eq!(key("https://a/b"), key("https://a/b"));
        assert_ne!(key("https://a/b"), key("https://a/c"));
        assert_eq!(mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(mime(b"<html>"), None);
    }
}
