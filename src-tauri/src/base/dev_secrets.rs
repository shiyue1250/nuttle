//! macOS 开发版的密钥存储：不走钥匙串，存在数据目录 `.dev-secrets/` 下（目录 700、文件 600）。
//! 原因：没有 Apple 开发者团队 ID 的签名，钥匙串「始终允许」记的是二进制的 cdhash，每次重编都失效、每次启动都弹窗。
//! debug + macOS 用；本机打的测试包（打包时带 `NUTTLE_FILE_SECRETS=1`）也用；正式版照旧用钥匙串。各模块照常用 `keyring::Entry`，这里在启动时替换默认后端。
//! 文件里还没有的条目第一次读取时从钥匙串取一次搬过来（会再弹最后一次），之后不再碰钥匙串。

use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};
use keyring::{Error, Result};
use std::any::Any;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

struct FileCred {
    path: PathBuf,
    service: String,
    user: String,
}

struct Builder(PathBuf);

pub fn install(data: &std::path::Path) {
    let dir = data.join(".dev-secrets");
    if std::fs::create_dir_all(&dir).is_err() || std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).is_err() {
        crate::elog!("[nuttle] 开发版密钥目录建不了，仍用钥匙串：{}", dir.display());
        return;
    }
    keyring::set_default_credential_builder(Box::new(Builder(dir)));
}

/// 正式版（Developer ID 签名）第一次启动：把测试包存在 `.dev-secrets/` 的密钥搬进钥匙串。
/// 测试包把手机配对钥匙、模型密钥等只存在文件里；正式版只读钥匙串，不搬就「没有这部手机的钥匙」。
/// 文件比钥匙串新（测试包期间只写文件），同名的以文件为准覆盖。由正式版自己写入，条目只认团队签名，以后重打不弹。
/// 全部搬成功才把目录改名成 `.dev-secrets.imported`（只搬一次）；有失败的留着下次再搬，不删任何东西。
pub fn import_to_keychain(data: &std::path::Path) {
    let dir = data.join(".dev-secrets");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let (mut ok, mut bad) = (0, 0);
    for f in rd.flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let Some((s, u)) = name.split_once('.') else { continue };
        let (Some(service), Some(user)) = (unhex(s), unhex(u)) else { continue };
        let Ok(secret) = std::fs::read(f.path()) else { bad += 1; continue };
        match keyring::macos::MacCredential::new_with_target(None, &crate::keyscope::service(&service), &user).and_then(|c| c.set_secret(&secret)) {
            Ok(()) => ok += 1,
            Err(e) => {
                bad += 1;
                crate::elog!("[nuttle] 密钥搬进钥匙串失败（{user}）：{e}");
            }
        }
    }
    crate::slog!("[nuttle] 测试包的密钥搬进钥匙串：{ok} 条成功，{bad} 条失败");
    if bad == 0 && ok > 0 {
        let _ = std::fs::rename(&dir, data.join(".dev-secrets.imported"));
    }
}

fn unhex(s: &str) -> Option<String> {
    if s.len() % 2 != 0 {
        return None;
    }
    let b: Option<Vec<u8>> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect();
    String::from_utf8(b?).ok()
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

impl CredentialBuilderApi for Builder {
    fn build(&self, _target: Option<&str>, service: &str, user: &str) -> Result<Box<Credential>> {
        let path = self.0.join(format!("{}.{}", hex(service), hex(user)));
        // 文件本来就在数据目录里；回退读、删的钥匙串条目要按数据目录隔开（keyscope）
        Ok(Box::new(FileCred { path, service: crate::keyscope::service(service), user: user.into() }))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn io(e: std::io::Error) -> Error {
    Error::PlatformFailure(Box::new(e))
}

impl CredentialApi for FileCred {
    fn set_secret(&self, secret: &[u8]) -> Result<()> {
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, secret).map_err(io)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
        std::fs::rename(&tmp, &self.path).map_err(io)
    }

    fn get_secret(&self) -> Result<Vec<u8>> {
        match std::fs::read(&self.path) {
            Ok(b) => Ok(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // 一次性迁移：钥匙串里有就搬过来
                let old = keyring::macos::MacCredential::new_with_target(None, &self.service, &self.user)?.get_secret()?;
                self.set_secret(&old)?;
                Ok(old)
            }
            Err(e) => Err(io(e)),
        }
    }

    fn delete_credential(&self) -> Result<()> {
        // 钥匙串里的旧条目一并删：否则下次读不到文件又会被搬回来
        let old = keyring::macos::MacCredential::new_with_target(None, &self.service, &self.user).and_then(|c| c.delete_credential());
        match (std::fs::remove_file(&self.path), old) {
            (Ok(()), _) | (_, Ok(())) => Ok(()),
            (Err(e), Err(Error::NoEntry)) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::NoEntry),
            (Err(e), _) => Err(io(e)),
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    /// 文件名是 hex(服务).hex(账户)，搬进钥匙串前要解得回来（含中文、冒号）
    #[test]
    fn file_names_round_trip() {
        for s in ["dev.nuttle.desktop", "carry:8df1:chan", "微信"] {
            assert_eq!(super::unhex(&super::hex(s)).as_deref(), Some(s));
        }
        assert_eq!(super::unhex("abc"), None);
        assert_eq!(super::unhex("zz"), None);
    }
}
