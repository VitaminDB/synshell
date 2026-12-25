use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use rayon::prelude::*;

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;
use crate::parse::cargo::{discover_crates, discover_crates_staged, CrateInfo};
use crate::query::modularity::{collect_staged_rs_changes, StagedFileChange};

pub struct RepoSnapshot {
    pub staged: bool,
    pub policy: RepoPolicy,
    pub crates: Vec<CrateInfo>,
    pub all_files: Vec<String>,
    pub rs_files: Vec<String>,
    pub source_files: Vec<String>,
    pub manifest_files: Vec<String>,
    pub changed_manifests: Vec<String>,
    pub staged_rs_changes: Vec<StagedFileChange>,
    pub diverged: HashSet<String>,
    pub files: HashMap<String, Arc<String>>,
}

impl RepoSnapshot {
    pub fn load(repo_root: &Path, staged: bool) -> Self {
        let policy = RepoPolicy::load(repo_root);
        let (diverged, all_files, staged_rs_changes, changed_manifests, crates) = if staged {
            let div: HashSet<String> = git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect();
            let cached = git_lines(repo_root, &["ls-files", "--cached"]);
            let rs_ch = collect_staged_rs_changes(repo_root, &[]);
            let man_ch = git_lines(
                repo_root,
                &[
                    "-c",
                    "core.quotePath=false",
                    "diff",
                    "--cached",
                    "--name-only",
                    "--diff-filter=ACMR",
                    "--",
                    "Cargo.toml",
                    "*Cargo.toml",
                ],
            );
            let crs = discover_crates_staged(repo_root).unwrap_or_else(|| discover_crates(repo_root));
            (div, cached, rs_ch, man_ch, crs)
        } else {
            let walked: Vec<String> = walk_kept(repo_root, &policy, |p| p.is_file())
                .into_iter()
                .filter_map(|p| {
                    p.strip_prefix(repo_root)
                        .ok()
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                })
                .collect();
            let crs = discover_crates(repo_root);
            (HashSet::new(), walked, Vec::new(), Vec::new(), crs)
        };

        let mut rs_files = Vec::new();
        let mut source_files = Vec::new();
        let mut manifest_files = Vec::new();
        let mut to_read = Vec::new();

        for rel in &all_files {
            if rel.contains("/target/") || rel.starts_with("target/") {
                continue;
            }
            if rel.ends_with(".rs") {
                rs_files.push(rel.clone());
                source_files.push(rel.clone());
                to_read.push(rel.clone());
            } else if rel.ends_with(".c") || rel.ends_with(".h") {
                source_files.push(rel.clone());
                to_read.push(rel.clone());
            } else if rel == "Cargo.toml" || rel.ends_with("/Cargo.toml") {
                manifest_files.push(rel.clone());
                to_read.push(rel.clone());
            }
        }
        rs_files.sort();
        source_files.sort();
        manifest_files.sort();

        let loaded: Vec<(String, Arc<String>)> = to_read
            .par_iter()
            .filter_map(|rel| {
                let txt = read_file_fast(repo_root, rel, staged, &diverged)?;
                Some((rel.clone(), Arc::new(txt)))
            })
            .collect();
        let files: HashMap<String, Arc<String>> = loaded.into_iter().collect();

        Self {
            staged,
            policy,
            crates,
            all_files,
            rs_files,
            source_files,
            manifest_files,
            changed_manifests,
            staged_rs_changes,
            diverged,
            files,
        }
    }

    pub fn read_text(&self, repo_root: &Path, rel: &str) -> Option<String> {
        let rel = rel.trim().trim_start_matches("./");
        if let Some(s) = self.files.get(rel) {
            return Some((**s).clone());
        }
        read_file_fast(repo_root, rel, self.staged, &self.diverged)
    }

    pub fn read_head_text(&self, repo_root: &Path, rel: &str) -> Option<String> {
        let rel = rel.trim().trim_start_matches("./");
        let out = Command::new("git")
            .args(["show", &format!("HEAD:{rel}")])
            .current_dir(repo_root)
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn read_file_fast(
    repo_root: &Path,
    rel: &str,
    staged: bool,
    diverged: &HashSet<String>,
) -> Option<String> {
    if staged && diverged.contains(rel) {
        return git_show_index(repo_root, rel);
    }
    std::fs::read_to_string(repo_root.join(rel)).ok().or_else(|| {
        if staged {
            git_show_index(repo_root, rel)
        } else {
            None
        }
    })
}
