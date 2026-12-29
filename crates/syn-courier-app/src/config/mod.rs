use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use syn_courier::relay::{random_hex, DEFAULT_RELAY_PORT};

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn init_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = DATA_DIR.get() {
        return d.clone();
    }
    syn_courier::config_dir().join("courier-app")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.toml")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub server_addr: String,
    pub token: String,
    pub device_id: String,
    pub device_name: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_name = if cfg!(target_os = "android") {
            "Android".to_string()
        } else {
            "Desktop".to_string()
        };
        Self {
            server_addr: format!("volna.dynu.net:{DEFAULT_RELAY_PORT}"),
            token: String::new(),
            device_id: format!("app-{}", random_hex(4)),
            device_name: default_name,
        }
    }
}

impl AppSettings {
    pub fn load() -> Self {
        let path = settings_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = toml::from_str::<AppSettings>(&text) {
                if cfg.device_id.trim().is_empty() {
                    cfg.device_id = format!("app-{}", random_hex(4));
                }
                if cfg.server_addr.trim().is_empty() {
                    cfg.server_addr = format!("volna.dynu.net:{DEFAULT_RELAY_PORT}");
                }
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
