pub mod enrich;
pub mod watch;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use ignore::WalkBuilder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::parse::cargo::{discover_crates, resolve_crate_for_file, CrateInfo};
use crate::parse::{is_supported_code_file, module_path_from_rel, parse_source, CodeItem};
use crate::store::vectors::VectorIndex;
use crate::store::{format_item_for_embedding, Store};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub crates_discovered: usize,
    pub files_scanned: usize,
    pub files_updated: usize,
    pub files_deleted: usize,
    pub items_embedded: usize,
    pub embed_model: String,
    pub warnings: Vec<String>,
}

struct ParsedWork {
    rel_path: String,
    crate_name: String,
    module_path: String,
    language: &'static str,
    mtime_ns: i64,
    size_bytes: i64,
    hash: String,
    line_count: usize,
    items: Vec<CodeItem>,
}

struct Candidate {
    abs: PathBuf,
    rel: String,
    mtime_ns: i64,
    size: i64,
    prev_hash: Option<String>,
}

pub fn sync_repo(
    repo_root: &Path,
    store: &mut Store,
    vectors: &mut Option<VectorIndex>,
    ai: &mut Option<AiBridge>,
    embed: bool,
) -> Result<SyncReport> {
    let policy = RepoPolicy::load(repo_root);
    let crates = discover_crates(repo_root);
    store.replace_crates(&crates)?;
    let stamps = store.file_stamps()?;
    let files = walk_code_files(repo_root, &policy);
    let mut report = SyncReport {
        crates_discovered: crates.len(),
        files_scanned: files.len(),
        warnings: policy.load_error.iter().cloned().collect(),
        ..Default::default()
    };
    let mut live = HashSet::with_capacity(files.len());
    let mut dirty = Vec::new();
    for abs in files {
        let Ok(rel) = abs.strip_prefix(repo_root).map(|r| r.to_string_lossy().into_owned()) else {
            continue;
        };
        live.insert(rel.clone());
        let Some((mtime_ns, size)) = file_stamp(&abs) else { continue };
        let prev = stamps.get(&rel);
        if prev.is_some_and(|p| p.mtime_ns == mtime_ns && p.size_bytes == size) {
            continue;
        }
        dirty.push(Candidate { abs, rel, mtime_ns, size, prev_hash: prev.map(|p| p.blake3.clone()) });
    }
    for old in stamps.keys().filter(|p| !live.contains(*p)) {
        let removed = store.delete_file(old)?;
        if let Some(v) = vectors.as_mut() {
            removed.iter().for_each(|id| v.remove(id));
        }
        report.files_deleted += 1;
    }
    let parsed: Vec<Result<ParsedWork, (String, i64, i64)>> =
        dirty.par_iter().filter_map(|c| parse_candidate(c, &crates)).collect();
    let mut updated = Vec::new();
    for work in parsed {
        match work {
            Ok(work) => {
                apply_work(store, vectors, &work)?;
                updated.push(work.rel_path);
            }
            Err((rel, mtime, size)) => store.touch_file(&rel, mtime, size)?,
        }
    }
    report.files_updated = updated.len();
    if embed {
        match ai.as_mut() {
            Some(bridge) => {
                report.embed_model = bridge.models.embed.clone();
                report.items_embedded = embed_pending(store, vectors, bridge)?;
            }
            None => report.warnings.push("synaptixd недоступен: новые элементы без эмбеддингов, поиск только BM25".into()),
        }
    }
    if let Some(v) = vectors.as_mut() {
        let model = report.embed_model.clone();
        let model = if model.is_empty() { store.get_meta("embed_model")?.unwrap_or_default() } else { model };
        for rel in &updated {
            v.merge(&store.vectors_for_file(&model, rel)?);
        }
    }
    if report.files_updated + report.files_deleted > 0 {
        store.gc_vectors()?;
        store.optimize()?;
    }
    Ok(report)
}

fn file_stamp(abs: &Path) -> Option<(i64, i64)> {
    let meta = std::fs::metadata(abs).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Some((mtime_ns, meta.len() as i64))
}

fn parse_candidate(c: &Candidate, crates: &[CrateInfo]) -> Option<Result<ParsedWork, (String, i64, i64)>> {
    let bytes = std::fs::read(&c.abs).ok()?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    if c.prev_hash.as_deref() == Some(hash.as_str()) {
        return Some(Err((c.rel.clone(), c.mtime_ns, c.size)));
    }
    let src = String::from_utf8_lossy(&bytes);
    let (crate_name, crate_root) = resolve_crate_for_file(&c.rel, crates);
    let module_path = module_path_from_rel(crate_name, crate_root, &c.rel);
    let pf = parse_source(&c.rel, crate_name, &module_path, &src);
    Some(Ok(ParsedWork {
        rel_path: c.rel.clone(),
        crate_name: crate_name.to_string(),
        module_path,
        language: pf.language,
        mtime_ns: c.mtime_ns,
        size_bytes: c.size,
        hash,
        line_count: pf.line_count,
        items: pf.items,
    }))
}

fn apply_work(store: &mut Store, vectors: &mut Option<VectorIndex>, w: &ParsedWork) -> Result<()> {
    let old_ids = store.upsert_file(
        &w.rel_path,
        &w.crate_name,
        &w.module_path,
        w.language,
        w.mtime_ns,
        w.size_bytes,
        &w.hash,
        w.line_count,
        &w.items,
    )?;
    if let Some(v) = vectors.as_mut() {
        old_ids.iter().for_each(|id| v.remove(id));
    }
    Ok(())
}

pub fn embed_pending(store: &mut Store, vectors: &mut Option<VectorIndex>, bridge: &mut AiBridge) -> Result<usize> {
    let model = bridge.models.embed.clone();
    let pending = store.items_needing_embedding(&model)?;
    let mut done = 0;
    for chunk in pending.chunks(64) {
        let texts: Vec<String> = chunk.iter().map(format_item_for_embedding).collect();
        let vecs = bridge.embed_documents(&texts)?;
        let hashes: Vec<String> = chunk.iter().map(|i| i.embed_hash.clone()).collect();
        let owners = store.item_ids_by_embed_hash(&hashes)?;
        for (item, vec) in chunk.iter().zip(vecs.iter()) {
            store.put_vector(&item.embed_hash, &model, vec)?;
            if let Some(v) = vectors.as_mut() {
                for id in owners.get(&item.embed_hash).into_iter().flatten() {
                    v.upsert(id.clone(), vec);
                }
            }
            done += 1;
        }
    }
    if done > 0 {
        store.set_meta("embed_model", &model)?;
    }
    Ok(done)
}

pub fn sync_single_file(
    repo_root: &Path,
    abs_path: &Path,
    crates: &[CrateInfo],
    store: &mut Store,
    vectors: &mut Option<VectorIndex>,
    ai: &mut Option<AiBridge>,
) -> Result<bool> {
    if !is_supported_code_file(abs_path) {
        return Ok(false);
    }
    let Ok(rel) = abs_path.strip_prefix(repo_root).map(|r| r.to_string_lossy().into_owned()) else {
        return Ok(false);
    };
    if !abs_path.is_file() {
        let old = store.delete_file(&rel)?;
        if let Some(v) = vectors.as_mut() {
            old.iter().for_each(|id| v.remove(id));
        }
        return Ok(!old.is_empty());
    }
    let Some((mtime_ns, size)) = file_stamp(abs_path) else { return Ok(false) };
    let cand = Candidate { abs: abs_path.to_path_buf(), rel, mtime_ns, size, prev_hash: None };
    let Some(Ok(work)) = parse_candidate(&cand, crates) else { return Ok(false) };
    apply_work(store, vectors, &work)?;
    if let Some(bridge) = ai.as_mut() {
        embed_pending(store, vectors, bridge)?;
    }
    Ok(true)
}

pub fn walk_code_files(repo_root: &Path, policy: &RepoPolicy) -> Vec<PathBuf> {
    let exclude: HashSet<&str> = policy.exclude_dirs.iter().map(String::as_str).collect();
    let walker = WalkBuilder::new(repo_root).hidden(true).git_ignore(true).git_global(true).git_exclude(true).build();
    let mut out: Vec<PathBuf> = walker
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.is_file() && is_supported_code_file(p))
        .filter(|p| {
            p.strip_prefix(repo_root)
                .map(|rel| !rel.components().any(|c| c.as_os_str().to_str().is_some_and(|s| exclude.contains(s))))
                .unwrap_or(true)
        })
        .collect();
    out.sort();
    out
}
