use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::ai::AiBridge;
use crate::config::GlobalConfig;
use crate::index::{sync_repo, sync_single_file};
use crate::parse::cargo::discover_crates;
use crate::parse::is_supported_code_file;
use crate::store::Store;

pub fn run_watch_daemon(repos: &[PathBuf], cfg: &GlobalConfig) -> Result<()> {
    let mut ai = AiBridge::connect(cfg).ok();
    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher = RecommendedWatcher::new(tx, notify::Config::default())?;
    let mut states = Vec::new();
    for repo in repos {
        let canon = std::fs::canonicalize(repo).unwrap_or_else(|_| repo.clone());
        let mut store = Store::open(&cfg.db_path(&canon))?;
        let mut vectors = None;
        let rep = sync_repo(&canon, &mut store, &mut vectors, &mut ai, true)?;
        tracing::info!(
            "initial sync {}: {} files, {} embedded",
            canon.display(),
            rep.files_scanned,
            rep.items_embedded
        );
        watcher.watch(&canon, RecursiveMode::Recursive)?;
        let crates = discover_crates(&canon);
        states.push((canon, crates, store));
    }

    let mut pending: HashSet<PathBuf> = HashSet::new();
    let mut last_event = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Ok(ev)) => {
                for p in ev.paths {
                    if is_supported_code_file(&p) || p.file_name().is_some_and(|n| n == "Cargo.toml") {
                        pending.insert(p);
                        last_event = Instant::now();
                    }
                }
            }
            Ok(Err(e)) => tracing::warn!("watch error: {e}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !pending.is_empty() && last_event.elapsed() >= Duration::from_millis(250) {
            let batch: Vec<PathBuf> = pending.drain().collect();
            for p in batch {
                for (root, crates, store) in &mut states {
                    if p.starts_with(root.as_path()) {
                        if p.file_name().is_some_and(|n| n == "Cargo.toml") {
                            *crates = discover_crates(root.as_path());
                            let _ = store.replace_crates(crates);
                        } else {
                            let mut none_vec = None;
                            if let Err(e) = sync_single_file(
                                root.as_path(),
                                &p,
                                crates,
                                store,
                                &mut none_vec,
                                &mut ai,
                            ) {
                                tracing::warn!("sync {}: {e}", p.display());
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn watch_repo_once(repo: &Path, cfg: &GlobalConfig) -> Result<()> {
    run_watch_daemon(&[repo.to_path_buf()], cfg)
}
