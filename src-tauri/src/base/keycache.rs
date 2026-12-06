//! macOS 正式版的钥匙串读缓存（Mac）。
//! 原因：没有 Apple 开发者团队 ID 的签名，钥匙串「始终允许」记的是二进制的 cdhash——每次更新（测试包是每次重打）后第一次读
//! 每条密钥都弹授权框，读的线程停在那里等人点。很多地方是拿着全局库锁读的（`llm::config(&db)` 等二十多处），
//! 一弹框整个应用就卡住、页面打不开（Mac 测试包实测：CPU 0、一个工作线程与 netguard 都在等锁）。
//! 做法：读过的（含「没有这条」）记在内存里，之后不再碰钥匙串；启动时在开 8787 服务、起后台任务之前，先把常用的几条读一遍
//! （`prefetch`）——要弹框也弹在这时，没人拿着库锁。写、删照常落到钥匙串并更新缓存。各模块照常用 `keyring::Entry`，这里替换默认后端

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};
use keyring::macos::MacCredential;
use keyring::{Error, Result};
use rusqlite::Connection;
use serde_json::Value;

const SERVICE: &str = "dev.nuttle.desktop";

/// (服务, 名字) → 内容；None = 钥匙串里没有这条
static CACHE: LazyLock<Mutex<HashMap<(String, String), Option<Vec<u8>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn cache() -> std::sync::MutexGuard<'static, HashMap<(String, String), Option<Vec<u8>>>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

struct Builder;

struct Cached {
    mac: MacCredential,
    key: (String, String),
}

pub fn install() {
    keyring::set_default_credential_builder(Box::new(Builder));
}

impl CredentialBuilderApi for Builder {
    fn build(&self, target: Option<&str>, service: &str, user: &str) -> Result<Box<Credential>> {
        Ok(Box::new(Cached { mac: MacCredential::new_with_target(target, &crate::keyscope::service(service), user)?, key: (service.into(), user.into()) }))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl CredentialApi for Cached {
    fn set_secret(&self, secret: &[u8]) -> Result<()> {
        self.mac.set_secret(secret)?;
        cache().insert(self.key.clone(), Some(secret.to_vec()));
        Ok(())
    }

    fn get_secret(&self) -> Result<Vec<u8>> {
        if let Some(v) = cache().get(&self.key) {
            return v.clone().ok_or(Error::NoEntry);
        }
        // 不在缓存锁里读钥匙串：读可能弹框等很久
        match self.mac.get_secret() {
            Ok(v) => {
                cache().insert(self.key.clone(), Some(v.clone()));
                Ok(v)
            }
            Err(Error::NoEntry) => {
                cache().insert(self.key.clone(), None);
                Err(Error::NoEntry)
            }
            // 拒绝授权等：不记，下次再试
            Err(e) => Err(e),
        }
    }

    fn delete_credential(&self) -> Result<()> {
        let r = self.mac.delete_credential();
        if matches!(r, Ok(()) | Err(Error::NoEntry)) {
            cache().insert(self.key.clone(), None);
        }
        r
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// 启动时先读一遍：固定的几条，加上设置里登记了的（更多对话模型、推送地址、邮箱账户、外部 MCP 服务）。
/// 只读设置时短暂拿库锁，读钥匙串时不拿
pub fn prefetch(db: &std::sync::Mutex<Connection>) {
    let mut users: Vec<String> = ["account_token", "llm_api_key", "asr_api_key", "img_key", "relay_key", "relay_ai_key", "gen:dashscope", "feishu_app_secret", "wechat_db_keys", "phone_keys"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    {
        let db = db.lock().unwrap_or_else(|e| e.into_inner());
        let json = |k: &str| serde_json::from_str::<Value>(&crate::store::setting(&db, k, "")).unwrap_or(Value::Null);
        users.extend(json("llm_more").as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).map(|id| format!("llm:{id}")));
        users.extend(json("mail_accounts").as_object().into_iter().flatten().map(|(u, _)| format!("mail:{u}")));
        users.extend(json("mcp_servers").as_object().into_iter().flatten().map(|(id, _)| format!("mcp:{id}")));
        // OAuth 的续期令牌（mcp_oauth.rs）：到期续的时候才读，没预读的话新包第一次续就弹框
        users.extend(json("mcp_servers").as_object().into_iter().flatten().filter(|(_, v)| v["oauth"].is_object()).map(|(id, _)| format!("mcp-oauth:{id}")));
        let push: Vec<i64> = db.prepare("SELECT id FROM push_targets").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).unwrap_or_default();
        users.extend(push.into_iter().map(|id| format!("push_secret_{id}")));
        // 多端同步与设备互访的钥匙（设备名册每轮要读本机的两把公钥，漏在这里时新包第一次读就弹框、拿着库锁等人点，整个应用卡死）；每个云端 AI 一把
        let install = crate::store::setting(&db, "install_id", "");
        if !install.is_empty() {
            users.extend(["device", "key", "chan"].iter().map(|w| format!("carry:{install}:{w}")));
        }
        users.extend(json("relay_clients").as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).map(|id| format!("relay_ai_key:{id}")));
    }
    let t = std::time::Instant::now();
    for u in &users {
        if let Ok(e) = keyring::Entry::new(SERVICE, u) {
            let _ = e.get_secret();
        }
    }
    crate::slog!("[nuttle] 钥匙串预读 {} 条，用时 {:.1} 秒", users.len(), t.elapsed().as_secs_f64());
}
