use std::{
    fmt,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::platform::Platform;

use super::{APP_ID, AuthError, AuthorizationClient, ORIGIN, Target, valid_secret};

pub(super) const INSTALLATION_PATH: &str = "/api/apps/mygo-music-rust/installation";
pub(super) const INSTALLATION_UPDATES: &str = "/api/apps/mygo-music-rust/installation/updates";
pub(super) const INSTALLATION_DOWNLOADS: &str = "/api/apps/mygo-music-rust/installation/downloads/";
const MAX_RECORD_SIZE: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum InstallationStatus {
    Unregistered,
    Pending,
    Approved,
    Revoked,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
struct Grant {
    id: String,
    status: InstallationStatus,
}

impl Grant {
    fn is_valid(&self) -> bool {
        self.status != InstallationStatus::Unregistered
            && self.id.len() == 24
            && self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Installation {
    credential: String,
    grant: Option<Grant>,
    #[serde(skip)]
    dirty: bool,
}

impl fmt::Debug for Installation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Installation")
            .field("id", &self.id())
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Installation {
    pub(crate) fn status(&self) -> InstallationStatus {
        self.grant
            .as_ref()
            .map_or(InstallationStatus::Unregistered, |grant| grant.status)
    }

    pub(crate) fn id(&self) -> Option<&str> {
        self.grant.as_ref().map(|grant| grant.id.as_str())
    }

    pub(super) fn credential(&self) -> &str {
        &self.credential
    }

    pub(super) fn approved_credential(&self) -> Result<&str, AuthError> {
        match self.status() {
            InstallationStatus::Approved => Ok(self.credential()),
            InstallationStatus::Unregistered | InstallationStatus::Pending => {
                Err(AuthError::NotAuthorized("installation_pending".into()))
            }
            InstallationStatus::Revoked => {
                Err(AuthError::NotAuthorized("installation_revoked".into()))
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct InstallationVault {
    platform: Platform,
    path: PathBuf,
}

#[derive(Serialize)]
struct StoreRecord<'a> {
    origin: &'a str,
    app_id: &'a str,
    installation: &'a Installation,
}

#[derive(Deserialize)]
struct ReadRecord {
    origin: String,
    app_id: String,
    installation: Installation,
}

impl InstallationVault {
    pub(crate) fn new(platform: Platform, data_dir: PathBuf) -> Self {
        Self {
            platform,
            path: data_dir.join("licenses").join("installation.v1.enc"),
        }
    }

    pub(crate) fn load_or_create(&self) -> Result<Installation> {
        if let Some(installation) = self.load()? {
            return Ok(installation);
        }
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("无法生成安装凭据"))?;
        let credential = random.iter().map(|value| format!("{value:02x}")).collect();
        let installation = Installation {
            credential,
            grant: None,
            dirty: false,
        };
        // Persist the generated identity before its first request. Concurrent starts use the
        // same record, and a timeout after registration cannot leave an orphan identity.
        match self.stage(&installation)?.persist_noclobber(&self.path) {
            Ok(_) => Ok(installation),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                self.load()?.context("安装凭据初始化后不可读")
            }
            Err(error) => Err(error.error).context("无法保存安装凭据"),
        }
    }

    pub(crate) fn refresh(
        &self,
        client: &AuthorizationClient,
        installation: &mut Installation,
        device_name: &str,
        device_type: &str,
        build: u64,
    ) -> Result<InstallationStatus> {
        let name = device_name.trim();
        ensure!(
            (1..=64).contains(&name.chars().count())
                && !device_name.chars().any(char::is_control)
                && matches!(
                    (client.target, device_type),
                    (Target::Windows, "desktop") | (Target::Android, "phone" | "tv")
                )
                && build > 0
                && i64::try_from(build).is_ok(),
            "安装设备信息无效"
        );
        let grant: Grant = client.exchange_with_bearer(
            INSTALLATION_PATH,
            Some(installation.credential()),
            Some(json!({"device_name":name,"device_type":device_type,"build":build})),
        )?;
        ensure!(grant.is_valid(), "授权平台返回的设备审批记录无效");

        let invalidates_cached_approval = installation.status() == InstallationStatus::Approved
            && grant.status != InstallationStatus::Approved;
        if installation.grant.as_ref() != Some(&grant) {
            installation.dirty = true;
            installation.grant = Some(grant);
        }
        if installation.dirty {
            let save = self.stage(installation).and_then(|file| {
                file.persist(&self.path)
                    .map(|_| ())
                    .map_err(|error| error.error.into())
            });
            if let Err(error) = save {
                if invalidates_cached_approval {
                    // Do not allow a prior approved snapshot to survive a storage error if
                    // we can remove it. The live installation has already moved to the gate.
                    let _ = fs::remove_file(&self.path);
                }
                return Err(error).context("无法保存设备审批状态");
            }
            installation.dirty = false;
        }
        Ok(installation.status())
    }

    fn load(&self) -> Result<Option<Installation>> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("无法读取安装凭据"),
        };
        let length = file.metadata()?.len();
        ensure!(
            (1..=MAX_RECORD_SIZE).contains(&length),
            "安装凭据文件大小无效"
        );
        let mut ciphertext = Vec::new();
        file.take(MAX_RECORD_SIZE + 1)
            .read_to_end(&mut ciphertext)?;
        ensure!(ciphertext.len() as u64 == length, "安装凭据文件发生变化");
        let plaintext = self.unprotect(&ciphertext).context("无法解密安装凭据")?;
        let record: ReadRecord = serde_json::from_slice(&plaintext)
            .map_err(|_| anyhow::anyhow!("安装凭据文件格式无效"))?;
        ensure!(
            record.origin == ORIGIN
                && record.app_id == APP_ID
                && valid_secret(record.installation.credential())
                && record
                    .installation
                    .grant
                    .as_ref()
                    .is_none_or(Grant::is_valid),
            "安装凭据文件与当前应用或授权平台不匹配"
        );
        Ok(Some(record.installation))
    }

    fn stage(&self, installation: &Installation) -> Result<tempfile::NamedTempFile> {
        let data = serde_json::to_vec(&StoreRecord {
            origin: ORIGIN,
            app_id: APP_ID,
            installation,
        })?;
        let ciphertext = self.protect(&data).context("无法加密安装凭据")?;
        ensure!(
            (1..=MAX_RECORD_SIZE).contains(&(ciphertext.len() as u64)),
            "安装凭据密文大小无效"
        );
        let directory = self.path.parent().context("缺少安装凭据目录")?;
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&ciphertext)?;
        file.as_file().sync_all()?;
        Ok(file)
    }

    fn protect(&self, data: &[u8]) -> Result<Vec<u8>> {
        #[cfg(any(target_os = "windows", target_os = "android"))]
        return self.platform.protect_installation(data);
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let _ = (&self.platform, data);
            anyhow::bail!("当前系统没有设备审批密钥库")
        }
    }

    fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>> {
        #[cfg(any(target_os = "windows", target_os = "android"))]
        return self.platform.unprotect_installation(data);
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let _ = (&self.platform, data);
            anyhow::bail!("当前系统没有设备审批密钥库")
        }
    }
}
