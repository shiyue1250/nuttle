//! 凭据按数据目录隔开。
//! 原因：所有密钥都存在系统凭据管理器 / 钥匙串的同一个服务名下，按机器共用。设了 `NUTTLE_DIR` 起的测试、演示实例
//! 会读到用户真实实例的登录令牌：演示实例拿着用户的账号登记成同步设备、发起配对（实测）；测试里登录又会覆盖用户的令牌。
//! 做法：设了 `NUTTLE_DIR` 时，服务名后面加数据目录的短哈希（`dev.nuttle.desktop@1a2b3c4d`）；没设（正式安装版、开发版默认目录）不变，
//! 原有凭据不用搬。各模块照常用 `keyring::Entry`：Windows 在这里替换默认后端；macOS 的两个后端（keycache、dev_secrets）建条目时调 `service`。
//! 代价：自己设了 `NUTTLE_DIR` 的用户升级后要重新登录、重填密钥一次。
//! Windows 的后端还多做一件事：刚写进去的读不到时用本进程记着的那份，见 `Fresh`。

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
    if std::env::var_os("NUTTLE_DIR").is_some() {
        let _ = SUFFIX.set(suffix(data));
    }
    #[cfg(windows)]
    keyring::set_default_credential_builder(Box::new(Scoped(keyring::windows::default_credential_builder())));
}

#[cfg(windows)]
struct Scoped(Box<keyring::credential::CredentialBuilder>);

#[cfg(windows)]
impl keyring::credential::CredentialBuilderApi for Scoped {
    fn build(&self, target: Option<&str>, service: &str, user: &str) -> keyring::Result<Box<keyring::credential::Credential>> {
        let service = crate::keyscope::service(service);
        Ok(Box::new(Fresh(self.0.build(target, &service, user)?, format!("{service}\n{user}"))))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// 好几个程序同一刻都在存凭据时，刚写进去的那条半秒内可能读不到，读到过一次也会再扑空（实测；放了一阵的不会）。
/// 读不到会被当成「还没有」：刚登录就说凭证缺失，或者重新生成一把钥匙盖上去。所以本进程写的记 10 秒，系统说没有时用它
#[cfg(windows)]
struct Fresh(Box<keyring::credential::Credential>, String);

#[cfg(windows)]
static WROTE: std::sync::Mutex<Vec<(String, String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

#[cfg(windows)]
impl Fresh {
    fn note(&self, v: Option<&str>) {
        let mut g = WROTE.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|x| x.0 != self.1 && x.2.elapsed().as_secs() < 10);
        g.extend(v.map(|v| (self.1.clone(), v.to_string(), std::time::Instant::now())));
    }
}

#[cfg(windows)]
impl keyring::credential::CredentialApi for Fresh {
    fn set_password(&self, p: &str) -> keyring::Result<()> {
        self.0.set_password(p)?;
        self.note(Some(p));
        Ok(())
    }
    fn set_secret(&self, s: &[u8]) -> keyring::Result<()> {
        self.note(None);
        self.0.set_secret(s)
    }
    fn get_password(&self) -> keyring::Result<String> {
        match self.0.get_password() {
            Err(keyring::Error::NoEntry) => {
                let g = WROTE.lock().unwrap_or_else(|e| e.into_inner());
                g.iter().find(|x| x.0 == self.1 && x.2.elapsed().as_secs() < 10).map(|x| x.1.clone()).ok_or(keyring::Error::NoEntry)
            }
            r => r,
        }
    }
    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        self.0.get_secret()
    }
    fn delete_credential(&self) -> keyring::Result<()> {
        self.note(None);
        self.0.delete_credential()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    /// 系统一直说「没有」：刚写的读得到，删了、换一条都读不到
    #[cfg(windows)]
    #[test]
    fn just_written_is_readable_even_when_the_store_misses_it() {
        use keyring::credential::CredentialApi;
        struct Blind;
        impl CredentialApi for Blind {
            fn set_secret(&self, _: &[u8]) -> keyring::Result<()> {
                Ok(())
            }
            fn get_secret(&self) -> keyring::Result<Vec<u8>> {
                Err(keyring::Error::NoEntry)
            }
            fn delete_credential(&self) -> keyring::Result<()> {
                Err(keyring::Error::NoEntry)
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }
        let c = |k: &str| super::Fresh(Box::new(Blind), k.into());
        assert!(c("a").get_password().is_err());
        c("a").set_password("1").unwrap();
        c("a").set_password("2").unwrap();
        assert_eq!(c("a").get_password().unwrap(), "2");
        assert!(c("b").get_password().is_err());
        let _ = c("a").delete_credential();
        assert!(c("a").get_password().is_err());
    }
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
