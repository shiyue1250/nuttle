//! 插件商店：直接用 res-downloader 的扩展商店索引（GitHub Topic `res-downloader-ext`），
//! 下载对应 Tag 的插件包（优先 jsDelivr 加速包，再退回 GitHub Tag 源码包），校验后装进数据目录。
//! 只下载，不上传任何东西。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::store::now;

const INDEX_URLS: [&str; 2] = ["https://res.putyy.com/extensions/index.json", "https://putyy.github.io/res-downloader/extensions/index.json"];
const INDEX_MAX: usize = 4 * 1024 * 1024;
const ZIP_MAX: usize = 64 * 1024 * 1024;
const UNZIP_MAX: u64 = 128 * 1024 * 1024;
const FILE_MAX: u64 = 16 * 1024 * 1024;
/// 缓存这么久内不重新联网（点「刷新」除外）
const CACHE_TTL: i64 = 6 * 3600;

fn cache_path(data: &Path) -> PathBuf {
    data.join("plugin-store-cache.json")
}

async fn get(url: &str, max: usize, secs: u64) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(secs)).build().map_err(|e| e.to_string())?;
    let r = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("{url}: {e}"))?;
    // 按流读、超了就停：原来整块读进内存再比大小
    crate::connector::read_capped(r, max).await?.ok_or_else(|| format!("{url}: 超过 {} MiB", max >> 20))
}

/// 商店索引：缓存新鲜就用缓存；联网失败时退回旧缓存并带上原因
pub async fn index(data: &Path, refresh: bool) -> Value {
    let cached: Option<Value> = std::fs::read_to_string(cache_path(data)).ok().and_then(|t| serde_json::from_str(&t).ok());
    if let Some(c) = cached.as_ref().filter(|c| !refresh && now() - c["fetched_at"].as_i64().unwrap_or(0) < CACHE_TTL) {
        return c.clone();
    }
    let mut err = String::new();
    for u in INDEX_URLS {
        match get(u, INDEX_MAX, 20).await.and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())) {
            Ok(v) if v["schemaVersion"] == 1 && v["topic"] == "res-downloader-ext" && v["extensions"].is_array() => {
                let c = json!({ "fetched_at": now(), "source": u, "index": v });
                if let Err(e) = std::fs::write(cache_path(data), c.to_string()) {
                    crate::elog!("[nuttle] 商店索引缓存写入失败：{e}");
                }
                return c;
            }
            Ok(_) => err = format!("{u}: 索引格式不对"),
            Err(e) => err = e,
        }
    }
    let mut c = cached.unwrap_or_else(|| json!({ "fetched_at": 0, "index": { "extensions": [] } }));
    c["error"] = json!(err);
    c
}

/// 只读本地缓存，不联网：平台入口算状态时用，没缓存就是空
pub fn cached_entries(data: &Path) -> Vec<Value> {
    std::fs::read_to_string(cache_path(data)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|c| entries(&c)).unwrap_or_default()
}

/// 给控制台的条目：可安装的才列，带摘要（域名、能力、敏感能力）
pub fn entries(c: &Value) -> Vec<Value> {
    c["index"]["extensions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["status"] == "available" && e["id"].is_string() && version(e).is_some())
        .map(|e| {
            // 2026-10 起索引不再带 manifest（只剩名字、说明、能力）：拼一份同形状的给 summarize，域名装上后以插件自己的为准
            let m = if e["manifest"].is_object() {
                e["manifest"].clone()
            } else {
                json!({ "id": e["id"], "name": e["name"], "author": e["author"], "locales": e["locales"], "permissions": { "capabilities": e["capabilities"] } })
            };
            let mut v = crate::plugins::summarize(&m);
            v["store"] = json!(true);
            v["version"] = json!(version(e));
            v["repository"] = e["repository"].clone();
            v["official"] = json!(official(e));
            v
        })
        .collect()
}

/// 只有 putyy 账号下的仓库算官方（与 res-downloader 一致），才允许 official. 前缀（新索引把 owner 换成了 author）
fn official(e: &Value) -> bool {
    e["source"] == "official" && (e["owner"] == "putyy" || e["author"] == "putyy") && e["repository"].as_str().is_some_and(|r| r.starts_with("putyy/"))
}

/// 版本：旧索引写在 release.version；新索引只有 Tag（v1.0.4 → 1.0.4），装时还会和包里的 plugin.json 对一遍
fn version(e: &Value) -> Option<String> {
    let rel = &e["release"];
    rel["version"].as_str().map(str::to_string).or_else(|| rel["tag"].as_str().map(|t| t.trim_start_matches('v').to_string())).filter(|v| !v.is_empty())
}

/// 下载地址只用这个仓库这个 Tag 的两种固定地址（jsDelivr 加速包优先，再退回 GitHub 源码包），不用索引里写的任意地址。
/// 新索引不再给地址（只给 accelerated 标记），按仓库和 Tag 拼；仓库或 Tag 里有奇怪字符就不装
fn release_urls(e: &Value) -> Vec<String> {
    let (repo, tag) = (e["repository"].as_str().unwrap_or(""), e["release"]["tag"].as_str().unwrap_or(""));
    let ok = |s: &str| !s.is_empty() && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    if !ok(repo) || !ok(tag) || repo.matches('/').count() != 1 || tag.contains('/') {
        return vec![];
    }
    let rel = &e["release"];
    let jsd = format!("https://cdn.jsdelivr.net/gh/{repo}@{tag}/dist/plugin.zip");
    let accelerated = rel["accelerated"] == true || rel["acceleratedUrl"].as_str() == Some(jsd.as_str());
    accelerated.then_some(jsd).into_iter().chain([format!("https://github.com/{repo}/archive/refs/tags/{tag}.zip")]).collect()
}

/// 从商店安装：下载 → 解压到临时目录 → 校验 id 与版本和索引一致 → 交给 plugins::install_dir
pub async fn install(data: &Path, id: &str) -> Result<(PathBuf, bool, PathBuf), String> {
    let c = index(data, false).await;
    let e = c["index"]["extensions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["id"] == id && e["status"] == "available")
        .ok_or(format!("商店中没有可安装的 {id}"))?;
    let version = version(e).unwrap_or_default();
    let urls = release_urls(e);
    if urls.is_empty() {
        return Err(format!("{id} 的下载地址不可信"));
    }
    let tmp = crate::plugins::plugins_dir(data).join(format!(".dl-{}", id.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_")));
    let mut err = String::new();
    for u in urls {
        std::fs::remove_dir_all(&tmp).ok();
        let r = async {
            let bytes = get(&u, ZIP_MAX, 120).await?;
            unzip(&bytes, &tmp)?;
            let root = plugin_root(&tmp).ok_or("包中没有 plugin.json")?;
            let m: Value = serde_json::from_str(&std::fs::read_to_string(root.join("plugin.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            // 加速包可能没跟上 Tag（例如包里还是旧版本），对不上就换下一个地址
            if m["id"] != id || m["version"] != version {
                return Err(format!("{u}: 包里是 {} {}，索引是 {id} {version}", m["id"], m["version"]));
            }
            Ok::<PathBuf, String>(root)
        }
        .await;
        match r {
            Ok(root) => return Ok((root, official(e), tmp)),
            Err(x) => err = x,
        }
    }
    std::fs::remove_dir_all(&tmp).ok();
    Err(err)
}

/// 解压：拒绝符号链接与越界路径，单文件 ≤ 16 MiB、总共 ≤ 128 MiB
fn unzip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("不是有效的 ZIP：{e}"))?;
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        if f.is_symlink() {
            return Err(format!("不接受符号链接：{}", f.name()));
        }
        let rel = f.enclosed_name().ok_or(format!("路径越界：{}", f.name()))?;
        if rel.components().any(|c| c.as_os_str() == "__MACOSX") {
            continue;
        }
        let out = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if f.size() > FILE_MAX || total + f.size() > UNZIP_MAX {
            return Err(format!("包内文件过大：{}", f.name()));
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        // 按实际解出的字节计数：声明的 size 可以造假（写 0 绕过总量上限）
        let n = std::io::copy(&mut std::io::Read::take(&mut f, FILE_MAX + 1), &mut w).map_err(|e| e.to_string())?;
        total += n;
        if n > FILE_MAX || total > UNZIP_MAX {
            return Err(format!("包内文件过大：{}", f.name()));
        }
    }
    Ok(())
}

/// plugin.json 在包根目录，或在唯一的顶层文件夹里（GitHub Tag 源码包是 `<仓库>-<版本>/`）
fn plugin_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("plugin.json").is_file() {
        return Some(dir.to_path_buf());
    }
    let subs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    match subs.as_slice() {
        [one] if one.join("plugin.json").is_file() => Some(one.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(vec![]);
        let mut z = zip::ZipWriter::new(&mut buf);
        for (n, body) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn unzips_safely_and_finds_root() {
        let d = std::env::temp_dir().join(format!("nuttle-unzip-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        unzip(&zip_of(&[("repo-1.0.0/plugin.json", "{}"), ("repo-1.0.0/main.js", "x")]), &d).unwrap();
        assert_eq!(plugin_root(&d), Some(d.join("repo-1.0.0")));
        std::fs::remove_dir_all(&d).ok();
        assert!(unzip(&zip_of(&[("../evil.js", "x")]), &d).is_err(), "越界路径要拒绝");
        assert!(!d.parent().unwrap().join("evil.js").exists());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn only_putyy_repos_are_official() {
        assert!(official(&json!({ "source": "official", "owner": "putyy", "repository": "putyy/resd-plugin-x" })));
        assert!(!official(&json!({ "source": "official", "owner": "someone", "repository": "someone/x" })));
        assert!(!official(&json!({ "source": "community", "owner": "putyy", "repository": "putyy/x" })));
        assert!(official(&json!({ "source": "official", "author": "putyy", "repository": "putyy/x" })), "新索引用 author");
    }

    #[test]
    fn builds_release_urls_from_repo_and_tag() {
        // 2026-10 的新索引：没有地址、没有 version，只有 tag + accelerated
        let e = json!({ "repository": "putyy/resd-plugin-wechat", "release": { "tag": "v1.0.4", "accelerated": true } });
        assert_eq!(version(&e).as_deref(), Some("1.0.4"));
        assert_eq!(release_urls(&e), [
            "https://cdn.jsdelivr.net/gh/putyy/resd-plugin-wechat@v1.0.4/dist/plugin.zip",
            "https://github.com/putyy/resd-plugin-wechat/archive/refs/tags/v1.0.4.zip",
        ]);
        let e = json!({ "repository": "a/b", "release": { "tag": "1.0.0", "version": "1.0.0" } });
        assert_eq!(release_urls(&e).len(), 1, "没加速包只用源码包");
        assert!(release_urls(&json!({ "repository": "a/../b", "release": { "tag": "v1" } })).is_empty());
        assert!(release_urls(&json!({ "repository": "a/b", "release": { "tag": "v1/../../x" } })).is_empty());
    }
}
