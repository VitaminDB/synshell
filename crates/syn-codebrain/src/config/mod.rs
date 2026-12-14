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
    pub dup_similarity_threshold: f32,
    pub dup_rerank_threshold: f32,
    pub enable_llm_judge: bool,
    pub enable_lsp: bool,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            embed_model: "qwen3-embedding-4b".into(),
            rerank_model: "qwen3-reranker-4b".into(),
            llm_model: "qwen4-35b-a3b".into(),
            data_dir: None,
            default_repos: Vec::new(),
            dup_similarity_threshold: 0.80,
            dup_rerank_threshold: 0.65,
            enable_llm_judge: true,
            enable_lsp: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoPolicy {
    pub max_file_lines: usize,
    pub enforce_folder_modules: bool,
    pub forbid_comments: bool,
    pub forbid_env_vars: bool,
    pub core_crates: Vec<String>,
    pub allowed_deps: HashMap<String, Vec<String>>,
    pub forbidden_patterns: Vec<ForbiddenPattern>,
    pub exclude_dirs: Vec<String>,
    pub dup_min_lines: usize,
    pub dup_similarity_threshold: Option<f32>,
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
            enforce_folder_modules: true,
            forbid_comments: true,
            forbid_env_vars: true,
            core_crates: Vec::new(),
            allowed_deps: HashMap::new(),
            forbidden_patterns: Vec::new(),
            exclude_dirs: vec![
                "target".into(),
                "node_modules".into(),
                ".git".into(),
                "test_re".into(),
            ],
            dup_min_lines: 8,
            dup_similarity_threshold: None,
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

    pub fn db_path(&self, repo_root: &Path) -> PathBuf {
        let canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
        let hash = blake3::hash(canon.to_string_lossy().as_bytes()).to_hex();
        let slug = canon
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        self.data_dir().join(format!("{slug}-{}.db", &hash[..12]))
    }
}

impl RepoPolicy {
    pub fn load(repo_root: &Path) -> Self {
        let path = repo_root.join(".codebrain.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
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
