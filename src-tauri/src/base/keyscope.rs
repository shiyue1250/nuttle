//! 凭据按数据目录隔开。
//! 原因：所有密钥都存在系统凭据管理器 / 钥匙串的同一个服务名下，按机器共用。设了 `NUTTLE_DIR` 起的测试、演示实例
//! 会读到用户真实实例的登录令牌：演示实例拿着用户的账号登记成同步设备、发起配对（实测）；测试里登录又会覆盖用户的令牌。
//! 做法：设了 `NUTTLE_DIR` 时，服务名后面加数据目录的短哈希（`dev.nuttle.desktop@1a2b3c4d`）；没设（正式安装版、开发版默认目录）不变，
//! 原有凭据不用搬。各模块照常用 `keyring::Entry`：Windows 在这里替换默认后端；macOS 的两个后端（keycache、dev_secrets）建条目时调 `service`。
//! 代价：自己设了 `NUTTLE_DIR` 的用户升级后要重新登录、重填密钥一次。

use std::path::Path;
use std::sync::OnceLock;

static SUFFIX: OnceLock<String> = OnceLock::new();

/// 实际存到凭据管理器里的服务名
pub fn service(s: &str) -> String {
    match SUFFIX.get() {
        Some(x) => format!("{s}@{x}"),
        None => s.to_string(),
    }
}

fn suffix(dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let p = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()).to_string_lossy().to_string();
    // Windows 路径不分大小写：F:\x 与 f:\X 是同一个目录
    let p = if cfg!(windows) { p.to_lowercase() } else { p };
    hex::encode(&Sha256::digest(p.trim_end_matches(['\\', '/']).as_bytes())[..4])
}

/// 启动时、任何读写凭据之前调一次
pub fn install(data: &Path) {
    if std::env::var_os("NUTTLE_DIR").is_none() {
        return;
    }
    let _ = SUFFIX.set(suffix(data));
    #[cfg(windows)]
    keyring::set_default_credential_builder(Box::new(Scoped(keyring::windows::default_credential_builder())));
}

#[cfg(windows)]
struct Scoped(Box<keyring::credential::CredentialBuilder>);

#[cfg(windows)]
impl keyring::credential::CredentialBuilderApi for Scoped {
    fn build(&self, target: Option<&str>, service: &str, user: &str) -> keyring::Result<Box<keyring::credential::Credential>> {
        self.0.build(target, &crate::keyscope::service(service), user)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn suffix_is_per_dir_and_case_insensitive_on_windows() {
        let a = super::suffix(Path::new(r"E:\nuttle-walk2"));
        assert_eq!(a.len(), 8);
        assert_ne!(a, super::suffix(Path::new(r"E:\nuttle-walk3")));
        assert_eq!(a, super::suffix(Path::new(r"E:\nuttle-walk2\")));
        if cfg!(windows) {
            assert_eq!(a, super::suffix(Path::new(r"e:\NUTTLE-walk2")));
        }
    }
    use std::path::Path;
}
