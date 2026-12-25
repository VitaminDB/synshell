use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalConfig {
    pub embed_model: String,
    pub rerank_model: String,
    pub llm_model: String,
    pub data_dir: Option<PathBuf>,
    pub default_repos: Vec<PathBuf>,
    pub enable_llm_judge: bool,
    pub scip_idle_secs: u64,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            embed_model: "qwen3-embedding-4b".into(),
            rerank_model: "qwen3-reranker-4b".into(),
            llm_model: "qwen4-35b-a3b".into(),
            data_dir: None,
            default_repos: Vec::new(),
            enable_llm_judge: true,
            scip_idle_secs: 600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepoPolicy {
    pub max_file_lines: usize,
    pub max_fn_lines: usize,
    pub enforce_folder_modules: bool,
    pub forbid_comments: bool,
    pub forbid_env_vars: bool,
    pub forbid_global_mutable_state: bool,
    pub forbid_mod_rs_logic: bool,
    pub core_crates: Vec<String>,
    pub allowed_deps: HashMap<String, Vec<String>>,
    pub forbidden_patterns: Vec<ForbiddenPattern>,
    pub exclude_dirs: Vec<String>,
    pub dup_min_lines: usize,
    pub dup_ast_threshold: f32,
    pub dup_vector_threshold: f32,
    pub dup_size_ratio: f32,
    pub type_dup_threshold: f32,
    pub arch_enum_keywords: Vec<String>,
    pub allowed_crates_file: Option<String>,
    #[serde(skip)]
    pub load_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForbiddenPattern {
    pub name: String,
    pub regex: String,
    #[serde(default)]
    pub allow_crates: Vec<String>,
    #[serde(default)]
    pub allow_paths: Vec<String>,
    #[serde(default)]
    pub message: String,
}

impl Default for RepoPolicy {
    fn default() -> Self {
        Self {
            max_file_lines: 1500,
            max_fn_lines: 0,
            enforce_folder_modules: true,
            forbid_comments: true,
            forbid_env_vars: true,
            forbid_global_mutable_state: false,
            forbid_mod_rs_logic: false,
            core_crates: Vec::new(),
            allowed_deps: HashMap::new(),
            forbidden_patterns: Vec::new(),
            exclude_dirs: vec!["target".into(), "node_modules".into(), ".git".into(), "test_re".into()],
            dup_min_lines: 8,
            dup_ast_threshold: 0.60,
            dup_vector_threshold: 0.93,
            dup_size_ratio: 2.5,
            type_dup_threshold: 0.70,
            arch_enum_keywords: Vec::new(),
            allowed_crates_file: None,
            load_error: None,
        }
    }
}

impl GlobalConfig {
    pub fn load() -> Self {
        let path = config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn data_dir(&self) -> PathBuf {
        if let Some(p) = &self.data_dir {
            return p.clone();
        }
        home_dir().join(".local/share/syn-codebrain")
    }

    fn repo_stem(&self, repo_root: &Path) -> String {
        let canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
        let hash = blake3::hash(canon.to_string_lossy().as_bytes()).to_hex();
        let slug = canon
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        format!("{slug}-{}", &hash[..12])
    }

    pub fn db_path(&self, repo_root: &Path) -> PathBuf {
        self.data_dir().join(crate::store::adopt::versioned_name(&self.repo_stem(repo_root)))
    }

    pub fn scip_path(&self, repo_root: &Path) -> PathBuf {
        self.data_dir().join(format!("{}.scip", self.repo_stem(repo_root)))
    }

    pub fn scip_target_dir(&self, repo_root: &Path) -> PathBuf {
        home_dir().join(".cache/syn-codebrain/scip-target").join(self.repo_stem(repo_root))
    }
}

impl RepoPolicy {
    pub fn load(repo_root: &Path) -> Self {
        let path = repo_root.join(".codebrain.toml");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match toml::from_str::<Self>(&text) {
            Ok(p) => p,
            Err(e) => Self {
                load_error: Some(format!(".codebrain.toml не разобран, действуют умолчания: {e}")),
                ..Self::default()
            },
        }
    }

    pub fn allowed_crates_path(&self, repo_root: &Path) -> Option<PathBuf> {
        self.allowed_crates_file.as_ref().map(|f| repo_root.join(f))
    }
}

pub fn home_dir() -> PathBuf {
    if let Some(p) = passwd_home() {
        return p;
    }
    PathBuf::from("/tmp")
}

fn passwd_home() -> Option<PathBuf> {
    unsafe {
        let uid = libc::getuid();
        let pw = libc::getpwuid(uid);
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr((*pw).pw_dir).to_string_lossy();
        if s.is_empty() {
            None
        } else {
            Some(PathBuf::from(s.into_owned()))
        }
    }
}

fn config_path() -> PathBuf {
    home_dir().join(".config/syn-codebrain/config.toml")
}
