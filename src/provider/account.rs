use std::{
    fs,
    io::{ErrorKind, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::Deserialize;
use serde_json::Value;

use super::{Provider, Storage, display, host, read_optional, write_json};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Account {
    pub id: String,
    pub name: String,
    pub page: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct LoginPrompt {
    pub qr: String,
    pub text: String,
}

#[derive(Clone)]
pub(crate) struct LoginInteraction {
    pub cancel: Arc<AtomicBool>,
    pub show: Arc<dyn Fn(LoginPrompt) + Send + Sync>,
}

impl LoginInteraction {
    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

impl Provider {
    pub(crate) fn set_platform(&mut self, platform: crate::platform::Platform) {
        self.platform = platform;
    }

    fn account_keys(&self) -> &'static [&'static str] {
        match self.id.as_str() {
            "jamendo" if self.is_jamendo() => &[super::jamendo::CLIENT_ID],
            "kugou-lite" => &["auth", "account", "std:auth", "std:account"],
            "netease" => &["session"],
            "qqmusic" => &["qqmusic.auth.v1", "qqmusic.profile.v1"],
            "migu" => &["token", "account", "renewedAt"],
            "bilibili" => &["cookie", "account", "refreshToken"],
            _ => &[],
        }
    }

    pub(crate) fn can_sign_in(&self) -> bool {
        cfg!(any(target_os = "windows", target_os = "android"))
            && !self.account_keys().is_empty()
            && self.can("signIn")
            && self.can("account")
            && self.can("signOut")
    }

    pub(crate) fn account(&self) -> Result<Option<Account>, String> {
        self.call_typed("account", Value::Null)
    }

    pub(crate) fn sign_in(&self, interaction: LoginInteraction) -> Result<Account, String> {
        if !self.can_sign_in() || interaction.cancelled() {
            return Err("无法开始扫码登录".into());
        }
        let mut session = self.session.lock().map_err(display)?;
        if session.is_none() {
            *session = Some(host::Session::start(self.clone())?);
        }
        match session
            .as_ref()
            .expect("started source session")
            .call("signIn", Value::Null, Some(interaction))
            .and_then(|answer| answer)
        {
            Ok(result) => {
                let account: Account =
                    serde_json::from_value(result).map_err(|_| "音源未返回账户信息")?;
                if account.id.is_empty() && account.name.is_empty() {
                    return Err("音源未确认登录状态".into());
                }
                Ok(account)
            }
            Err(error) => {
                *session = None;
                Err(error)
            }
        }
    }

    pub(crate) fn sign_out(&self) -> Result<(), String> {
        self.call("signOut", Value::Null)?;
        Ok(())
    }

    pub(super) fn encrypted_path(&self) -> std::path::PathBuf {
        self.data_dir.join("account.v1.enc")
    }

    pub(super) fn protected_key(&self, key: &str) -> bool {
        self.account_keys().contains(&key)
    }

    pub(super) fn read_storage(&self, authenticated: bool) -> Result<Storage, String> {
        let mut values: Storage = read_optional(&self.data_dir.join("storage.json"))?;
        let keys = self.account_keys();
        values.retain(|key, _| !keys.contains(&key.as_str()));
        if !authenticated || keys.is_empty() {
            return Ok(values);
        }
        let mut ciphertext = Vec::new();
        match fs::File::open(self.encrypted_path()) {
            Ok(file) => file
                .take(128 * 1024)
                .read_to_end(&mut ciphertext)
                .map_err(display)?,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(values),
            Err(error) => return Err(display(error)),
        };
        let bytes = self
            .platform
            .unprotect_source(&ciphertext)
            .map_err(|_| "无法解密音源会话")?;
        let secured: Storage = serde_json::from_slice(&bytes).map_err(|_| "音源会话记录损坏")?;
        values.extend(
            secured
                .into_iter()
                .filter(|(key, _)| keys.contains(&key.as_str())),
        );
        Ok(values)
    }

    pub(super) fn write_storage(&self, values: &Storage, changed_key: &str) -> Result<(), String> {
        let keys = self.account_keys();
        if keys.is_empty() {
            return write_json(&self.data_dir.join("storage.json"), values);
        }
        if self.protected_key(changed_key) {
            return self.write_account_storage(values);
        }
        let filtered: std::collections::BTreeMap<_, _> = values
            .iter()
            .filter(|(key, _)| !keys.contains(&key.as_str()))
            .collect();
        write_json(&self.data_dir.join("storage.json"), &filtered)
    }

    pub(super) fn write_account_storage(&self, values: &Storage) -> Result<(), String> {
        let filtered: std::collections::BTreeMap<_, _> = values
            .iter()
            .filter(|(key, _)| self.protected_key(key))
            .collect();
        let bytes = serde_json::to_vec(&filtered).map_err(display)?;
        let encrypted = self
            .platform
            .protect_source(&bytes)
            .map_err(|_| "无法加密音源会话")?;
        fs::create_dir_all(&self.data_dir).map_err(display)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.data_dir).map_err(display)?;
        file.write_all(&encrypted).map_err(display)?;
        file.as_file().sync_all().map_err(display)?;
        file.persist(self.encrypted_path()).map_err(display)?;
        Ok(())
    }
}
