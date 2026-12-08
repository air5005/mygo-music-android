use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    authorization::{ORIGIN, Session},
    platform::Platform,
};

const MAX_ENCRYPTED_FILE: u64 = 128 * 1024;

#[derive(Clone)]
pub(crate) struct Vault {
    platform: Platform,
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    origin: String,
    token: String,
    expires: u64,
    team: Option<String>,
}

pub(crate) struct StoredSession {
    pub session: Session,
    pub team: Option<String>,
}

impl Vault {
    pub(crate) fn new(platform: Platform, data_dir: PathBuf) -> Self {
        Self {
            platform,
            path: data_dir.join("licenses").join("session.v1.enc"),
        }
    }

    pub(crate) fn load(&self) -> Result<Option<StoredSession>> {
        let size = match fs::metadata(&self.path) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("无法读取授权会话"),
        };
        ensure!((1..=MAX_ENCRYPTED_FILE).contains(&size), "授权会话文件无效");
        let mut ciphertext = Vec::new();
        fs::File::open(&self.path)?
            .take(MAX_ENCRYPTED_FILE + 1)
            .read_to_end(&mut ciphertext)
            .context("无法读取授权会话")?;
        ensure!(ciphertext.len() as u64 == size, "授权会话文件发生变化");
        let data = unprotect(&self.platform, &ciphertext).context("无法解密授权会话")?;
        let envelope = serde_json::from_slice::<Envelope>(&data)
            .map_err(|_| anyhow::anyhow!("授权会话格式无效"))?;
        if envelope.origin != ORIGIN {
            return Ok(None);
        }
        let session = Session::from_parts(envelope.token, envelope.expires)
            .map_err(|_| anyhow::anyhow!("授权会话格式无效"))?;
        if session.is_expired() {
            self.clear()?;
            return Ok(None);
        }
        Ok(Some(StoredSession {
            session,
            team: envelope.team,
        }))
    }

    pub(crate) fn save(&self, session: &Session, team: Option<&str>) -> Result<()> {
        let data = serde_json::to_vec(&Envelope {
            origin: ORIGIN.to_owned(),
            token: session.token().to_owned(),
            expires: session.expires_at(),
            team: team.map(str::to_owned),
        })
        .context("无法编码授权会话")?;
        let ciphertext = protect(&self.platform, &data).context("无法加密授权会话")?;
        let directory = self.path.parent().context("缺少授权会话目录")?;
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        temporary.write_all(&ciphertext)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }

    pub(crate) fn clear(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("无法清除本机授权会话"),
        }?;
        #[cfg(target_os = "android")]
        let _ = self.platform.forget_license_key();
        Ok(())
    }
}

fn protect(platform: &Platform, data: &[u8]) -> Result<Vec<u8>> {
    #[cfg(any(target_os = "windows", target_os = "android"))]
    return platform.protect_license(data);
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    {
        let _ = (platform, data);
        anyhow::bail!("此平台未提供授权会话密钥库")
    }
}

fn unprotect(platform: &Platform, data: &[u8]) -> Result<Vec<u8>> {
    #[cfg(any(target_os = "windows", target_os = "android"))]
    return platform.unprotect_license(data);
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    {
        let _ = (platform, data);
        anyhow::bail!("此平台未提供授权会话密钥库")
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn persists_a_session_encrypted_and_removes_it_on_logout() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let vault = Vault::new(Platform::default(), temp.path().to_owned());
        let test_token = "abcdef0123456789".repeat(4);
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
            + 60;
        let session = Session::from_parts(test_token.clone(), expires)?;
        vault.save(&session, Some("demo-team"))?;
        let bytes = fs::read(&vault.path)?;
        assert!(
            !bytes
                .windows(test_token.len())
                .any(|bytes| bytes == test_token.as_bytes())
        );
        let saved = vault.load()?.context("expected stored session")?;
        assert!(saved.session.token() == test_token);
        assert_eq!(saved.session.expires_at(), expires);
        assert_eq!(saved.team.as_deref(), Some("demo-team"));
        vault.clear()?;
        assert!(vault.load()?.is_none());
        Ok(())
    }
}
