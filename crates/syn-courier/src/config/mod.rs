use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe_uid())));
    dir.join("syncourier.sock")
}

fn unsafe_uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap_or(1000)
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    let new = base.join("synshell");
    let old = base.join("syndesktop");
    if !new.join("config.toml").exists() && old.exists() {
        old
    } else {
        new
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("courier.toml")
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"));
    base.join("syncourier")
}

pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(p),
    }
}

pub fn short_path(p: &str) -> String {
    let h = home().to_string_lossy().to_string();
    match p.strip_prefix(&h) {
        Some(rest) if !h.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            if rest.is_empty() {
                "~".into()
            } else {
                format!("~{rest}")
            }
        }
        _ => p.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    #[default]
    Local,
    Agy,
    Claude,
}

impl AgentKind {
    pub const ALL: [AgentKind; 3] = [AgentKind::Claude, AgentKind::Agy, AgentKind::Local];

    pub fn id(self) -> &'static str {
        match self {
            AgentKind::Local => "local",
            AgentKind::Agy => "agy",
            AgentKind::Claude => "claude",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            AgentKind::Local => "Local",
            AgentKind::Agy => "AGY",
            AgentKind::Claude => "Claude",
        }
    }

    pub fn full_title(self) -> &'static str {
        match self {
            AgentKind::Local => "Локальный (synaptixd)",
            AgentKind::Agy => "Antigravity (agy)",
            AgentKind::Claude => "Claude Code",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            AgentKind::Local => "🟢",
            AgentKind::Agy => "🔵",
            AgentKind::Claude => "🟣",
        }
    }

    pub fn topic_color(self) -> u32 {
        match self {
            AgentKind::Local => 0x8EEE98,
            AgentKind::Agy => 0x6FB9F0,
            AgentKind::Claude => 0xCB86DB,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "local" | "synaptix" | "synaptixd" | "assist" => Some(AgentKind::Local),
            "agy" | "antigravity" | "gemini" => Some(AgentKind::Agy),
            "claude" | "cc" => Some(AgentKind::Claude),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyMode {
    #[default]
    Claude,
    Away,
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhatsappConfig {
    pub enabled: bool,
}

impl Default for WhatsappConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Last,
    Whatsapp,
    Telegram,
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub use_topics: bool,
    pub stream_drafts: bool,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            use_topics: true,
            stream_drafts: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalConfig {
    pub enabled: bool,
    pub model: String,
    pub cwd: String,
    pub permission_mode: String,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            model: String::new(),
            cwd: "~".into(),
            permission_mode: "bypassPermissions".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgyConfig {
    pub enabled: bool,
    pub program: String,
    pub model: String,
    pub effort: String,
    pub cwd: String,
    pub permission_mode: String,
    pub use_server: bool,
}

impl Default for AgyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            program: "agy".into(),
            model: String::new(),
            effort: String::new(),
            cwd: "~".into(),
            permission_mode: "bypassPermissions".into(),
            use_server: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClaudeConfig {
    pub enabled: bool,
    pub program: String,
    pub model: String,
    pub effort: String,
    pub cwd: String,
    pub permission_mode: String,
    pub config_dir: String,
    #[serde(default, skip_serializing)]
    pub local_model: String,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            program: "claude".into(),
            model: String::new(),
            effort: String::new(),
            cwd: "~".into(),
            permission_mode: "bypassPermissions".into(),
            config_dir: String::new(),
            local_model: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPreset {
    pub name: String,
    pub path: String,
}

pub fn default_projects() -> Vec<ProjectPreset> {
    let candidates = [
        ("~", "~"),
        ("synshell", "~/Storage/Проекты/2027/synshell"),
        ("hexspire", "~/Storage/Проекты/2027/hexspire"),
        ("synaptix", "~/Storage/Проекты/2027/synaptix"),
        ("syngui", "~/Storage/Проекты/2027/syngui"),
    ];
    let mut out = Vec::new();
    for (name, path) in candidates {
        if path == "~" || expand_home(path).is_dir() {
            out.push(ProjectPreset {
                name: name.into(),
                path: path.into(),
            });
        }
    }
    if out.is_empty() {
        out.push(ProjectPreset {
            name: "~".into(),
            path: "~".into(),
        });
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeEvents {
    #[default]
    Away,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyConfig {
    pub mode: NotifyMode,
    pub claude: ClaudeEvents,
    pub away_minutes: u32,
    pub exclude: Vec<String>,
    pub claude_sessions: Vec<String>,
}

pub fn session_allowed(name: &str, patterns: &[String]) -> bool {
    fn glob(p: &str, s: &str) -> bool {
        match p.split_once('*') {
            None => p.eq_ignore_ascii_case(s),
            Some((head, tail)) => {
                let s_low = s.to_lowercase();
                let head = head.to_lowercase();
                if !s_low.starts_with(&head) {
                    return false;
                }
                let rest = &s[head.len()..];
                (0..=rest.len())
                    .filter(|i| rest.is_char_boundary(*i))
                    .any(|i| glob(tail, &rest[i..]))
            }
        }
    }
    let list: Vec<&str> = patterns
        .iter()
        .flat_map(|p| p.split(','))
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    let mut allowed = list.first().is_none_or(|p| p.starts_with('!'));
    for p in list {
        match p.strip_prefix('!') {
            Some(neg) if glob(neg.trim(), name) => allowed = false,
            None if glob(p, name) => allowed = true,
            _ => {}
        }
    }
    allowed
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            mode: NotifyMode::Claude,
            claude: ClaudeEvents::Away,
            away_minutes: 5,
            exclude: Vec::new(),
            claude_sessions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelConfig {
    pub enabled: bool,
    pub tunnel: String,
    pub hostname: String,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            tunnel: String::new(),
            hostname: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub delivery: Delivery,
    pub whatsapp: WhatsappConfig,
    pub telegram: TelegramConfig,
    pub local: LocalConfig,
    pub agy: AgyConfig,
    pub claude: ClaudeConfig,
    pub projects: Vec<ProjectPreset>,
    pub notify: NotifyConfig,
    pub panel: PanelConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            delivery: Delivery::default(),
            whatsapp: WhatsappConfig::default(),
            telegram: TelegramConfig::default(),
            local: LocalConfig::default(),
            agy: AgyConfig::default(),
            claude: ClaudeConfig::default(),
            projects: default_projects(),
            notify: NotifyConfig::default(),
            panel: PanelConfig::default(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let mut cfg = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| toml::from_str::<Config>(&s).ok())
            .unwrap_or_default();
        if cfg.local.model.is_empty() && !cfg.claude.local_model.is_empty() {
            cfg.local.model = cfg.claude.local_model.clone();
        }
        if cfg.projects.is_empty() {
            cfg.projects = default_projects();
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let p = config_path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    pub fn engine_enabled(&self, engine: AgentKind) -> bool {
        match engine {
            AgentKind::Local => self.local.enabled,
            AgentKind::Agy => self.agy.enabled,
            AgentKind::Claude => self.claude.enabled,
        }
    }

    pub fn default_cwd(&self, engine: AgentKind) -> &str {
        match engine {
            AgentKind::Local => &self.local.cwd,
            AgentKind::Agy => &self.agy.cwd,
            AgentKind::Claude => &self.claude.cwd,
        }
    }

    pub fn default_model(&self, engine: AgentKind) -> &str {
        match engine {
            AgentKind::Local => &self.local.model,
            AgentKind::Agy => &self.agy.model,
            AgentKind::Claude => &self.claude.model,
        }
    }

    pub fn default_effort(&self, engine: AgentKind) -> &str {
        match engine {
            AgentKind::Local => "",
            AgentKind::Agy => &self.agy.effort,
            AgentKind::Claude => &self.claude.effort,
        }
    }
}
