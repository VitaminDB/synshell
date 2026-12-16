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
use crate::parse::{
    is_supported_code_file, module_path_from_rel, parse_source, CodeItem,
};
use crate::store::vectors::VectorIndex;
use crate::store::{embedding_content_hash, format_item_for_embedding, Store};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub crates_discovered: usize,
    pub files_scanned: usize,
    pub files_updated: usize,
    pub files_deleted: usize,
    pub items_embedded: usize,
    pub embed_model: String,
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
    let candidates = walk_code_files(repo_root, &policy);
    let mut live_set = HashSet::with_capacity(candidates.len());
    let mut dirty: Vec<(PathBuf, String, i64, i64, Option<String>)> = Vec::new();

    for abs in &candidates {
        let Ok(rel) = abs.strip_prefix(repo_root) else {
            continue;
        };
        let rel_s = rel.to_string_lossy().into_owned();
        live_set.insert(rel_s.clone());
        let Ok(meta) = std::fs::metadata(abs) else {
            continue;
        };
        let size = meta.len() as i64;
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        if let Some(prev) = stamps.get(&rel_s) {
            if prev.mtime_ns == mtime_ns && prev.size_bytes == size {
                continue;
            }
            dirty.push((abs.clone(), rel_s, mtime_ns, size, Some(prev.blake3.clone())));
        } else {
            dirty.push((abs.clone(), rel_s, mtime_ns, size, None));
        }
    }

    let mut report = SyncReport {
        crates_discovered: crates.len(),
        files_scanned: candidates.len(),
        ..Default::default()
    };

    for old_path in stamps.keys() {
        if !live_set.contains(old_path) {
            let removed = store.delete_file(old_path)?;
            if let Some(v) = vectors.as_mut() {
                for id in &removed {
                    v.remove(id);
                }
            }
            report.files_deleted += 1;
        }
    }

    let parsed: Vec<ParsedWork> = dirty
        .par_iter()
        .filter_map(|(abs, rel_s, mtime_ns, size, prev_hash)| {
            let bytes = std::fs::read(abs).ok()?;
            let hash = blake3::hash(&bytes).to_hex().to_string();
            if prev_hash.as_deref() == Some(hash.as_str()) {
                return None;
            }
            let src = String::from_utf8_lossy(&bytes);
            let (crate_name, crate_root) = resolve_crate_for_file(rel_s, &crates);
            let mod_path = module_path_from_rel(crate_name, crate_root, rel_s);
            let pf = parse_source(rel_s, crate_name, &mod_path, &src);
            Some(ParsedWork {
                rel_path: rel_s.clone(),
                crate_name: crate_name.to_string(),
                module_path: mod_path,
                language: pf.language,
                mtime_ns: *mtime_ns,
                size_bytes: *size,
                hash,
                line_count: pf.line_count,
                items: pf.items,
            })
        })
        .collect();

    for work in parsed {
        let old_ids = store.upsert_file(
            &work.rel_path,
            &work.crate_name,
            &work.module_path,
            work.language,
            work.mtime_ns,
            work.size_bytes,
            &work.hash,
            work.line_count,
            &work.items,
        )?;
        if let Some(v) = vectors.as_mut() {
            for id in &old_ids {
                v.remove(id);
            }
        }
        report.files_updated += 1;
    }

    if embed {
        if let Some(bridge) = ai.as_mut() {
            let model = bridge.models.embed.clone();
            report.embed_model = model.clone();
            let pending = store.items_needing_embedding(&model)?;
            if !pending.is_empty() {
                let batch_size = 32;
                for chunk in pending.chunks(batch_size) {
                    let texts: Vec<String> = chunk.iter().map(format_item_for_embedding).collect();
                    let vecs = bridge.embed_documents(&texts)?;
                    for (item, vec) in chunk.iter().zip(vecs.iter()) {
                        let chash = embedding_content_hash(item);
                        store.upsert_embedding(&item.id, &model, &chash, vec)?;
                        if let Some(v) = vectors.as_mut() {
                            v.upsert(item.id.clone(), vec);
                        }
                        report.items_embedded += 1;
                    }
                }
                store.set_meta("embed_model", &model)?;
            }
        }
    }

    Ok(report)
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
    let Ok(rel) = abs_path.strip_prefix(repo_root) else {
        return Ok(false);
    };
    let rel_s = rel.to_string_lossy().into_owned();
    if !abs_path.is_file() {
        let old = store.delete_file(&rel_s)?;
        if let Some(v) = vectors.as_mut() {
            for id in &old {
                v.remove(id);
            }
        }
        return Ok(!old.is_empty());
    }
    let meta = std::fs::metadata(abs_path)?;
    let bytes = std::fs::read(abs_path)?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let src = String::from_utf8_lossy(&bytes);
    let (crate_name, crate_root) = resolve_crate_for_file(&rel_s, crates);
    let mod_path = module_path_from_rel(crate_name, crate_root, &rel_s);
    let pf = parse_source(&rel_s, crate_name, &mod_path, &src);
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let old = store.upsert_file(
        &rel_s,
        crate_name,
        &mod_path,
        pf.language,
        mtime_ns,
        meta.len() as i64,
        &hash,
        pf.line_count,
        &pf.items,
    )?;
    if let Some(v) = vectors.as_mut() {
        for id in &old {
            v.remove(id);
        }
    }
    if let Some(bridge) = ai.as_mut() {
        let model = bridge.models.embed.clone();
        let pending = store.items_needing_embedding(&model)?;
        if !pending.is_empty() {
            for chunk in pending.chunks(32) {
                let texts: Vec<String> = chunk.iter().map(format_item_for_embedding).collect();
                let vecs = bridge.embed_documents(&texts)?;
                for (item, vec) in chunk.iter().zip(vecs.iter()) {
                    let chash = embedding_content_hash(item);
                    store.upsert_embedding(&item.id, &model, &chash, vec)?;
                    if let Some(v) = vectors.as_mut() {
                        v.upsert(item.id.clone(), vec);
                    }
                }
            }
            store.set_meta("embed_model", &model)?;
        }
    }
    Ok(true)
}

pub fn walk_code_files(repo_root: &Path, policy: &RepoPolicy) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let exclude: HashSet<&str> = policy.exclude_dirs.iter().map(String::as_str).collect();
    let walker = WalkBuilder::new(repo_root)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .build();
    for entry in walker.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Ok(rel) = path.strip_prefix(repo_root) {
            let skip = rel.components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|s| exclude.contains(s))
            });
            if skip {
                continue;
            }
        }
        if is_supported_code_file(path) {
            out.push(path.to_path_buf());
        }
    }
    out.sort();
    out
}
