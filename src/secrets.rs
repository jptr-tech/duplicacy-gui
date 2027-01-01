//! Local credential storage for stores.
//!
//! Credentials are stored separately from the regular app configuration in a
//! JSON file that is only readable by the current user (0600 on Unix). The
//! Duplicacy CLI receives them through `DUPLICACY_*` environment variables so
//! they never have to be written into `.duplicacy/preferences`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub type StoreSecrets = BTreeMap<String, String>;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Secrets {
    #[serde(default)]
    pub stores: BTreeMap<String, StoreSecrets>,
}

pub fn secrets_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duplicacy-gui")
        .join("secrets.json")
}

pub fn secrets_path_display() -> String {
    secrets_path().display().to_string()
}

impl Secrets {
    pub fn load() -> Self {
        match std::fs::read_to_string(secrets_path()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = secrets_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(windows)]
        {
            if let Ok(user) = std::env::var("USERNAME") {
                if !user.trim().is_empty() {
                    let _ = std::process::Command::new("icacls")
                        .arg(&path)
                        .arg("/inheritance:r")
                        .arg("/grant:r")
                        .arg(format!("{user}:F"))
                        .output();
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, store_id: &str) -> StoreSecrets {
        self.stores.get(store_id).cloned().unwrap_or_default()
    }

    pub fn set(&mut self, store_id: &str, secrets: StoreSecrets) {
        self.stores.insert(store_id.to_string(), secrets);
    }

    pub fn remove(&mut self, store_id: &str) {
        self.stores.remove(store_id);
    }
}
