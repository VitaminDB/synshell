use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::config::RepoPolicy;

#[derive(Debug, Clone)]
pub struct EmptyDirsCheckOptions {
    pub scopes: Vec<String>,
}

impl Default for EmptyDirsCheckOptions {
    fn default() -> Self {
        Self {
            scopes: vec!["crates".to_string(), "app".to_string(), "tests".to_string()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmptyDirViolation {
    pub key: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmptyDirsCheckReport {
    pub scopes: Vec<String>,
    pub dirs_scanned: usize,
    pub passed: bool,
    pub violations: Vec<EmptyDirViolation>,
    pub elapsed_ms: u128,
}

pub fn empty_dirs_check(repo_root: &Path, opts: &EmptyDirsCheckOptions) -> Result<EmptyDirsCheckReport> {
    let started = Instant::now();
    let policy = RepoPolicy::load(repo_root);
    let mut excluded: HashSet<String> = policy.exclude_dirs.into_iter().collect();
    excluded.insert(".git".to_string());
    excluded.insert("target".to_string());

    let scopes: Vec<String> = if opts.scopes.is_empty() {
        EmptyDirsCheckOptions::default().scopes
    } else {
        opts.scopes
            .iter()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };

    let mut dirs_scanned = 0usize;
    let mut empty_paths = Vec::new();

    for scope in &scopes {
        let abs = repo_root.join(scope);
        let Ok(meta) = std::fs::symlink_metadata(&abs) else { continue };
        if !meta.is_dir() {
            continue;
        }
        let is_empty = scan_dir(repo_root, &abs, &excluded, &mut dirs_scanned, &mut empty_paths);
        if is_empty {
            empty_paths.push(scope.clone());
        }
    }

    empty_paths.sort();
    empty_paths.dedup();
    let violations: Vec<EmptyDirViolation> = empty_paths
        .into_iter()
        .map(|p| EmptyDirViolation { key: p.clone(), path: p })
        .collect();
    let passed = violations.is_empty();
    Ok(EmptyDirsCheckReport {
        scopes,
        dirs_scanned,
        passed,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn scan_dir(
    repo_root: &Path,
    dir: &Path,
    excluded: &HashSet<String>,
    dirs_scanned: &mut usize,
    out: &mut Vec<String>,
) -> bool {
    *dirs_scanned += 1;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut has_content = false;
    let mut empty_children = Vec::new();

    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if excluded.contains(name_str.as_ref()) {
            has_content = true;
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            has_content = true;
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            has_content = true;
            continue;
        }
        if scan_dir(repo_root, &path, excluded, dirs_scanned, out) {
            if let Ok(rel) = path.strip_prefix(repo_root) {
                empty_children.push(rel.to_string_lossy().replace('\\', "/"));
            }
        } else {
            has_content = true;
        }
    }

    if !has_content {
        return true;
    }
    out.extend(empty_children);
    false
}
