use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChecksConfig {
    pub dup: Option<DupCheckCfg>,
    #[serde(default)]
    pub patterns: Vec<PatternCheckCfg>,
    pub global_state: Option<BaselineCfg>,
    pub size: Option<BaselineCfg>,
    pub layers: Option<FileBaselineCfg>,
    pub names: Option<FileBaselineCfg>,
    pub unused_deps: Option<BaselineCfg>,
    pub comments: Option<BaselineCfg>,
    pub empty_dirs: Option<EmptyDirsCfg>,
    pub passport: Option<PassportCfg>,
    pub api: Option<ApiCfg>,
    pub deps: Option<DepsCfg>,
    pub modularity: Option<ModularityCfg>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DupCheckCfg {
    pub baseline: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default = "default_min_lines")]
    pub min_lines: usize,
    #[serde(default = "default_min_tokens")]
    pub min_tokens: usize,
}

fn default_min_lines() -> usize {
    5
}
fn default_min_tokens() -> usize {
    50
}

#[derive(Debug, Clone, Deserialize)]
pub struct PatternCheckCfg {
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub baseline: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BaselineCfg {
    pub baseline: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileBaselineCfg {
    pub file: String,
    pub baseline: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmptyDirsCfg {
    pub baseline: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PassportCfg {
    pub baseline: String,
    #[serde(default = "default_api_dir")]
    pub api_dir: String,
    #[serde(default = "default_layers_file")]
    pub layers_file: String,
}

fn default_api_dir() -> String {
    "tests/api".to_string()
}
fn default_layers_file() -> String {
    "tests/layers.toml".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiCfg {
    #[serde(default = "default_api_dir")]
    pub dir: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DepsCfg {
    pub allow_file: String,
    #[serde(default = "default_true")]
    pub changed_only: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModularityCfg {
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default = "default_line_limit")]
    pub line_limit: usize,
    #[serde(default = "default_facade_limit")]
    pub facade_limit: usize,
}

fn default_line_limit() -> usize {
    700
}
fn default_facade_limit() -> usize {
    400
}
