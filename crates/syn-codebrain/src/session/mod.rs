use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Result;

use crate::ai::AiBridge;
use crate::config::{GlobalConfig, RepoPolicy};
use crate::index::{sync_repo, SyncReport};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

pub struct RepoSession {
    pub root: PathBuf,
    pub store: Store,
    pub vectors: Option<VectorIndex>,
    pub policy: RepoPolicy,
    pub last_sync: SyncReport,
    model: String,
    seen_gen: i64,
}

impl RepoSession {
    pub fn open(cfg: &GlobalConfig, root: &Path, ai: &Option<AiBridge>) -> Result<Self> {
        let store = Store::open(&cfg.db_path(root))?;
        let model = embed_model(cfg, &store, ai);
        let seen_gen = store.index_gen();
        let vectors = store.load_vector_index(&model).ok();
        Ok(Self { root: root.to_path_buf(), store, vectors, policy: RepoPolicy::load(root), last_sync: SyncReport::default(), model, seen_gen })
    }

    pub fn open_light(cfg: &GlobalConfig, root: &Path) -> Result<Self> {
        let store = Store::open(&cfg.db_path(root))?;
        let seen_gen = store.index_gen();
        Ok(Self { root: root.to_path_buf(), store, vectors: None, policy: RepoPolicy::load(root), last_sync: SyncReport::default(), model: String::new(), seen_gen })
    }

    pub fn sync(&mut self, ai: &mut Option<AiBridge>, embed: bool) -> Vec<String> {
        self.policy = RepoPolicy::load(&self.root);
        let before = self.store.index_gen();
        let result = sync_repo(&self.root, &mut self.store, &mut self.vectors, ai, embed);
        let own = result.as_ref().is_ok_and(SyncReport::changed);
        let after = self.store.index_gen();
        if before != self.seen_gen || after != before + i64::from(own) {
            if let Some(a) = ai.as_ref() {
                self.model = a.models.embed.clone();
            }
            self.vectors = self.store.load_vector_index(&self.model).ok();
            tracing::info!("{}: индекс изменён другим процессом, векторы перечитаны (поколение {after})", self.root.display());
        }
        self.seen_gen = after;
        match result {
            Ok(rep) => {
                self.last_sync = rep;
                self.last_sync.warnings.clone()
            }
            Err(e) => vec![format!("синхронизация индекса не удалась: {e:#}")],
        }
    }
}

pub fn embed_model(cfg: &GlobalConfig, store: &Store, ai: &Option<AiBridge>) -> String {
    ai.as_ref()
        .map(|a| a.models.embed.clone())
        .or_else(|| store.get_meta("embed_model").ok().flatten())
        .unwrap_or_else(|| cfg.embed_model.clone())
}

pub fn resolve_repo_root(arg: Option<&str>) -> PathBuf {
    let start = match arg.filter(|a| !a.trim().is_empty()) {
        Some(a) => PathBuf::from(a),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    let start = std::fs::canonicalize(&start).unwrap_or(start);
    let git = Command::new("git")
        .current_dir(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    if let Some(g) = git.filter(|g| start.starts_with(g)) {
        return g;
    }
    let mut cur = start.clone();
    let mut best = None;
    loop {
        if cur.join("Cargo.toml").is_file() {
            best = Some(cur.clone());
        }
        if !cur.pop() {
            break;
        }
    }
    best.unwrap_or(start)
}
