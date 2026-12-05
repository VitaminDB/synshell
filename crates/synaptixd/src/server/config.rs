use std::path::PathBuf;

use serde::Deserialize;

pub const CONFIG: &str = "/etc/synaptix/synaptixd.toml";
pub const STATE: &str = "/var/lib/synaptix/state.toml";
pub const NPU_CACHE_RO: &str = "/usr/lib/synaptix/npu-cache";
/// Модели из пакетов (synaptix-model-*): встроенная библиотека только для
/// чтения, после библиотек пользователя (своя копия модели главнее).
/// SYNAPTIXD_SYSTEM_MODELS — другой каталог (проверка копией службы).
pub fn system_models() -> PathBuf {
    std::env::var_os("SYNAPTIXD_SYSTEM_MODELS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/usr/share/synaptix/models"))
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct Config {
    pub min_available_mb: u64,
    pub idle_unload_min: u32,
    /// Сколько минут держать в RAM KV-кэш чатов выгруженной модели (0 — нет:
    /// головы ролей уходят на диск, остальное сбрасывается; RAM без
    /// загруженных моделей служба не держит).
    pub kv_keep_min: u32,
    /// Потолок RAM (МБ) под припаркованные KV-сессии модели: головы ролей и
    /// чатов, ждущие своего хода. Сверх него вытесняются самые давние.
    pub kv_park_ram_mb: u64,
    /// Потолок диска (МБ) под головы, вытесненные из RAM, и общие головы
    /// проектов (`/var/cache/synaptix/kv`); 0 — без диска.
    pub kv_park_disk_mb: u64,
    pub max_loaded: usize,
    /// Программы (имя процесса), которым на время работы отдаётся вся
    /// видеокарта: модели уходят с неё, новые грузятся на CPU/NPU.
    pub yield_vram_to: Vec<String>,
    pub model_dirs: Vec<PathBuf>,
    pub state: PathBuf,
    pub socket: PathBuf,
    pub http_listen: String,
    pub federation: FedConfig,
}

/// `[federation]`: модели спаренных устройств через synlink.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct FedConfig {
    pub enabled: bool,
    pub prefer: Prefer,
    /// Только эти устройства (id или имя synlink); пусто — все спаренные.
    pub devices: Vec<String>,
    /// Сокет synlink (по умолчанию — первый `/run/user/<uid>/synlink.sock`).
    pub synlink_socket: Option<PathBuf>,
}

impl Default for FedConfig {
    fn default() -> Self {
        Self { enabled: true, prefer: Prefer::Auto, devices: Vec::new(), synlink_socket: None }
    }
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Prefer {
    Auto,
    Remote,
    Local,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            min_available_mb: 1024,
            idle_unload_min: 10,
            kv_keep_min: 0,
            kv_park_ram_mb: 8192,
            kv_park_disk_mb: 32768,
            max_loaded: 0,
            yield_vram_to: vec!["resolve".into()],
            model_dirs: Vec::new(),
            state: PathBuf::from(STATE),
            socket: crate::socket_path(),
            http_listen: "127.0.0.1:11435".into(),
            federation: FedConfig::default(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = std::env::var_os("SYNAPTIXD_CONFIG").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(CONFIG));
        let mut cfg: Config = match std::fs::read_to_string(&path) {
            Ok(t) => toml::from_str(&t).unwrap_or_else(|e| {
                tracing::warn!("{}: {e}", path.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        if let Some(p) = std::env::var_os("SYNAPTIX_MODEL_PATH") {
            let mut dirs: Vec<PathBuf> = std::env::split_paths(&p).collect();
            dirs.extend(cfg.model_dirs);
            cfg.model_dirs = dirs;
        }
        if let Some(p) = std::env::var_os("SYNAPTIXD_STATE") {
            cfg.state = PathBuf::from(p);
        }
        if std::env::var_os("SYNAPTIXD_SOCKET").is_some() {
            cfg.socket = crate::socket_path();
        }
        cfg
    }
}
