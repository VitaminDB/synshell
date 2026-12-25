use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;

#[derive(Debug, Clone)]
pub struct DepsCheckOptions {
    pub allow_file: String,
    pub staged: bool,
    pub changed_only: bool,
    pub list_only: bool,
}

impl Default for DepsCheckOptions {
    fn default() -> Self {
        Self {
            allow_file: "tests/allowed-crates.txt".to_string(),
            staged: false,
            changed_only: false,
            list_only: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DepsViolation {
    pub key: String,
    pub file: String,
    pub dep: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepsCheckReport {
    pub allow_file: String,
    pub staged: bool,
    pub manifests_checked: usize,
    pub external_deps: Vec<String>,
    pub passed: bool,
    pub violations: Vec<DepsViolation>,
    pub elapsed_ms: u128,
}

pub fn deps_check(repo_root: &Path, opts: &DepsCheckOptions) -> Result<DepsCheckReport> {
    let started = Instant::now();
    let manifests = collect_manifests(repo_root, opts.staged, opts.changed_only);
    let diverged: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
    } else {
        HashSet::new()
    };
    let mut cache: HashMap<String, Arc<String>> = HashMap::with_capacity(manifests.len());
    for rel in &manifests {
        if let Some(txt) = read_repo_file(repo_root, rel, opts.staged, &diverged) {
            cache.insert(rel.clone(), Arc::new(txt));
        }
    }
    let allow_text = if opts.list_only {
        String::new()
    } else {
        read_allow_file(repo_root, &opts.allow_file, opts.staged)?
    };
    let mut rep = deps_check_with_cache(opts, &allow_text, &manifests, &cache);
    rep.elapsed_ms = started.elapsed().as_millis();
    Ok(rep)
}

pub fn deps_check_with_cache(
    opts: &DepsCheckOptions,
    allow_text: &str,
    manifests: &[String],
    file_cache: &HashMap<String, Arc<String>>,
) -> DepsCheckReport {
    let started = Instant::now();
    let allowed = parse_allow_list(allow_text);
    let mut all_ext: BTreeSet<String> = BTreeSet::new();
    let mut viol_map: BTreeMap<String, DepsViolation> = BTreeMap::new();
    let mut manifests_checked = 0usize;

    for rel in manifests {
        let Some(text) = file_cache.get(rel) else { continue };
        manifests_checked += 1;
        for dep in extract_external_deps(text) {
            all_ext.insert(dep.clone());
            if !opts.list_only && !allowed.contains(&dep) {
                let key = format!("{rel}:{dep}");
                viol_map.entry(key.clone()).or_insert(DepsViolation {
                    key,
                    file: rel.clone(),
                    dep,
                });
            }
        }
    }

    let violations: Vec<DepsViolation> = viol_map.into_values().collect();
    let passed = opts.list_only || violations.is_empty();
    DepsCheckReport {
        allow_file: opts.allow_file.clone(),
        staged: opts.staged,
        manifests_checked,
        external_deps: all_ext.into_iter().collect(),
        passed,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

pub fn extract_external_deps(toml_text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(doc) = toml::from_str::<toml::Value>(toml_text) else {
        return out;
    };
    collect_sections(&doc, &mut out);
    if let Some(ws) = doc.get("workspace") {
        collect_sections(ws, &mut out);
    }
    if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
        for cfg_val in targets.values() {
            collect_sections(cfg_val, &mut out);
        }
    }
    out
}

fn collect_sections(doc: &toml::Value, out: &mut BTreeSet<String>) {
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(tbl) = doc.get(section).and_then(|d| d.as_table()) else {
            continue;
        };
        for (dep_key, dep_val) in tbl {
            if let Some(t) = dep_val.as_table() {
                if t.contains_key("path") {
                    continue;
                }
                if t.get("workspace").and_then(|v| v.as_bool()) == Some(true) {
                    continue;
                }
            }
            out.insert(dep_key.clone());
        }
    }
}

fn parse_allow_list(text: &str) -> HashSet<String> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .map(String::from)
        .collect()
}

fn collect_manifests(repo_root: &Path, staged: bool, changed_only: bool) -> Vec<String> {
    if staged && changed_only {
        let mut files: Vec<String> = git_lines(
            repo_root,
            &["diff", "--cached", "--name-only", "--diff-filter=ACMR", "--", "Cargo.toml", "*Cargo.toml"],
        );
        files.sort();
        files.dedup();
        return files;
    }
    if staged {
        let mut files: Vec<String> = git_lines(
            repo_root,
            &["ls-files", "--cached", "--", "Cargo.toml", "*Cargo.toml"],
        );
        files.sort();
        files.dedup();
        return files;
    }
    let policy = RepoPolicy::load(repo_root);
    let mut files: Vec<String> = walk_kept(repo_root, &policy, |p| {
        p.is_file() && p.file_name().is_some_and(|n| n == "Cargo.toml")
    })
    .into_iter()
    .filter_map(|p| p.strip_prefix(repo_root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
    .collect();
    files.sort();
    files.dedup();
    files
}

fn read_allow_file(repo_root: &Path, rel_file: &str, staged: bool) -> Result<String> {
    let rel = rel_file.trim().trim_start_matches("./");
    let p = Path::new(rel);
    if p.is_absolute() {
        return std::fs::read_to_string(p).with_context(|| format!("не прочитать `{rel}`"));
    }
    if staged {
        if let Some(txt) = git_show_index(repo_root, rel) {
            return Ok(txt);
        }
    }
    let abs: PathBuf = repo_root.join(rel);
    std::fs::read_to_string(&abs).with_context(|| format!("не прочитать `{}`", abs.display()))
}

fn read_repo_file(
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
