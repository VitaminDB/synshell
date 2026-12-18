use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use notify::event::{CreateKind, ModifyKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::ai::AiBridge;
use crate::config::{GlobalConfig, RepoPolicy};
use crate::index::{sync_repo, walk_dirs};
use crate::mcp::handoff::Binary;
use crate::parse::is_supported_code_file;
use crate::scip::build_and_import;
use crate::session::resolve_repo_root;
use crate::store::Store;

const QUIET: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(500);
const RETRY: Duration = Duration::from_secs(60);
const SCIP_CHECK: Duration = Duration::from_secs(60);
const SCIP_BACKOFF: Duration = Duration::from_secs(3600);

static SCIP_TURN: Mutex<()> = Mutex::new(());

pub fn run_watch_daemon(repos: &[PathBuf], cfg: &GlobalConfig, binary: &Binary) -> Result<()> {
    std::thread::scope(|s| {
        for repo in repos {
            s.spawn(move || {
                let root = resolve_repo_root(repo.to_str());
                if let Err(e) = watch_repo(&root, cfg, binary) {
                    tracing::error!("{}: {e:#}", root.display());
                }
            });
        }
    });
    Ok(())
}

fn watch_repo(root: &Path, cfg: &GlobalConfig, binary: &Binary) -> Result<()> {
    let mut store = Store::open(&cfg.db_path(root))?;
    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher = RecommendedWatcher::new(tx, notify::Config::default())?;
    let mut watched: HashSet<PathBuf> = HashSet::new();
    let mut ai: Option<AiBridge> = None;
    let mut due = Some(Instant::now());
    let mut last_change = Instant::now();
    let mut scip_at = Instant::now();
    loop {
        if due.is_some_and(|t| Instant::now() >= t) {
            due = None;
            if ai.is_none() {
                ai = AiBridge::connect(cfg).ok();
            }
            match sync_repo(root, &mut store, &mut None, &mut ai, true) {
                Ok(rep) => {
                    if rep.files_updated + rep.files_deleted + rep.items_embedded > 0 {
                        tracing::info!(
                            "{}: обновлено файлов {}, удалено {}, эмбеддингов {}",
                            root.display(),
                            rep.files_updated,
                            rep.files_deleted,
                            rep.items_embedded
                        );
                    }
                    if ai.is_none() {
                        due = Some(Instant::now() + RETRY);
                    }
                }
                Err(e) => {
                    tracing::warn!("{}: синхронизация не удалась: {e:#}", root.display());
                    ai = None;
                    due = Some(Instant::now() + RETRY);
                }
            }
            rewatch(&mut watcher, &mut watched, root);
        }
        match rx.recv_timeout(POLL) {
            Ok(Ok(ev)) => {
                if relevant(&ev) {
                    due = Some(Instant::now() + QUIET);
                    last_change = Instant::now();
                }
            }
            Ok(Err(e)) => tracing::warn!("{}: наблюдение: {e}", root.display()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if binary.replaced() {
                    return Ok(());
                }
                if cfg.scip_idle_secs > 0 && due.is_none() && last_change.elapsed() >= Duration::from_secs(cfg.scip_idle_secs) && Instant::now() >= scip_at {
                    scip_at = Instant::now()
                        + match refresh_scip(cfg, root, &mut store) {
                            Ok(()) => SCIP_CHECK,
                            Err(e) => {
                                tracing::warn!("{}: SCIP: {e:#}", root.display());
                                SCIP_BACKOFF
                            }
                        };
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn rewatch(watcher: &mut RecommendedWatcher, watched: &mut HashSet<PathBuf>, root: &Path) {
    let mut dirs: HashSet<PathBuf> = walk_dirs(root, &RepoPolicy::load(root)).into_iter().collect();
    dirs.insert(root.to_path_buf());
    for gone in watched.difference(&dirs).cloned().collect::<Vec<_>>() {
        let _ = watcher.unwatch(&gone);
        watched.remove(&gone);
    }
    for dir in dirs {
        if watched.contains(&dir) {
            continue;
        }
        match watcher.watch(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                watched.insert(dir);
            }
            Err(e) => tracing::warn!("{}: {e}", dir.display()),
        }
    }
}

fn relevant(ev: &Event) -> bool {
    if matches!(ev.kind, EventKind::Access(_)) {
        return false;
    }
    if matches!(ev.kind, EventKind::Create(CreateKind::Folder)) {
        return true;
    }
    let renames = !matches!(ev.kind, EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)));
    ev.paths.iter().any(|p| {
        is_supported_code_file(p)
            || p.file_name().and_then(|n| n.to_str()).is_some_and(|n| matches!(n, "Cargo.toml" | ".codebrain.toml" | ".gitignore"))
            || (renames && p.extension().is_none())
    })
}

fn refresh_scip(cfg: &GlobalConfig, root: &Path, store: &mut Store) -> Result<()> {
    if !root.join("Cargo.toml").is_file() {
        return Ok(());
    }
    if store.has_scip() && store.scip_stale_files()?.is_empty() {
        return Ok(());
    }
    let Ok(_turn) = SCIP_TURN.try_lock() else {
        return Ok(());
    };
    if machine_busy() {
        return Ok(());
    }
    if let Some(rep) = build_and_import(cfg, root, store)? {
        tracing::info!(
            "{}: SCIP перестроен за {:.0} с: символов {}, ссылок {}",
            root.display(),
            rep.build_secs,
            rep.symbols,
            rep.refs
        );
    }
    Ok(())
}

fn machine_busy() -> bool {
    let load = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f32>().ok()))
        .unwrap_or(0.0);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    load > cores / 2.0
}
