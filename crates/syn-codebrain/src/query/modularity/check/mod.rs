use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::audit::rules::comments::count_rust_comments;
use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;

#[derive(Debug, Clone)]
pub struct ModularityCheckOptions {
    pub staged: bool,
    pub all: bool,
    pub scopes: Vec<String>,
    pub line_limit: usize,
    pub facade_limit: usize,
}

impl Default for ModularityCheckOptions {
    fn default() -> Self {
        Self {
            staged: true,
            all: false,
            scopes: vec!["app".to_string(), "crates".to_string()],
            line_limit: 700,
            facade_limit: 400,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StagedFileChange {
    pub status: String,
    pub old_path: String,
    pub new_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModularityViolation {
    pub kind: String,
    pub file: String,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModularityCheckReport {
    pub staged: bool,
    pub all: bool,
    pub files_checked: usize,
    pub bloated_facades: usize,
    pub passed: bool,
    pub violations: Vec<ModularityViolation>,
    pub elapsed_ms: u128,
}

pub fn modularity_check(repo_root: &Path, opts: &ModularityCheckOptions) -> Result<ModularityCheckReport> {
    let started = Instant::now();
    let scopes = normalize_scopes(&opts.scopes);

    if opts.all || !opts.staged {
        let all_rs = collect_all_rs(repo_root, &scopes, opts.staged);
        let diverged: HashSet<String> = if opts.staged {
            git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
        } else {
            HashSet::new()
        };
        let mut cache = HashMap::with_capacity(all_rs.len());
        for rel in &all_rs {
            if let Some(src) = read_repo_file(repo_root, rel, opts.staged, &diverged) {
                cache.insert(rel.clone(), Arc::new(src));
            }
        }
        let mut rep = modularity_check_with_cache(repo_root, opts, &all_rs, &[], &cache);
        rep.elapsed_ms = started.elapsed().as_millis();
        return Ok(rep);
    }

    let changes = collect_staged_rs_changes(repo_root, &scopes);
    if changes.is_empty() {
        return Ok(ModularityCheckReport {
            staged: true,
            all: false,
            files_checked: 0,
            bloated_facades: 0,
            passed: true,
            violations: Vec::new(),
            elapsed_ms: started.elapsed().as_millis(),
        });
    }
    let all_rs = collect_all_rs(repo_root, &scopes, true);
    let mut cache = HashMap::with_capacity(changes.len());
    for ch in &changes {
        if let Some(src) = git_show_index(repo_root, &ch.new_path) {
            cache.insert(ch.new_path.clone(), Arc::new(src));
        }
    }
    let mut rep = modularity_check_with_cache(repo_root, opts, &all_rs, &changes, &cache);
    rep.elapsed_ms = started.elapsed().as_millis();
    Ok(rep)
}

pub fn modularity_check_with_cache(
    repo_root: &Path,
    opts: &ModularityCheckOptions,
    all_rs_files: &[String],
    staged_changes: &[StagedFileChange],
    file_cache: &HashMap<String, Arc<String>>,
) -> ModularityCheckReport {
    let started = Instant::now();
    let scopes = normalize_scopes(&opts.scopes);
    let env_re = Regex::new(r#"(?:^|[^A-Za-z0-9_])env::var(?:_os)?\s*\(\s*"(?:HS|HEXSPIRE|SYN|SE)_"#).unwrap();

    let facade_dirs = build_facade_parent_dirs(all_rs_files);
    let mut violations = Vec::new();
    let mut files_checked = 0usize;
    let mut bloated_facades = 0usize;

    if opts.all || !opts.staged {
        for rel in all_rs_files {
            if !is_rust_target(rel, &scopes) {
                continue;
            }
            let Some(src) = file_cache.get(rel) else { continue };
            files_checked += 1;
            let lines = count_lines(src);
            check_common(rel, src, lines, opts.line_limit, &env_re, &mut violations);
            if lines > opts.facade_limit && is_facade_mod_rs(rel, &facade_dirs) {
                bloated_facades += 1;
            }
        }
    } else {
        for ch in staged_changes {
            let rel = &ch.new_path;
            if !is_rust_target(rel, &scopes) {
                continue;
            }
            let Some(src) = file_cache.get(rel) else { continue };
            files_checked += 1;
            let new_lines = count_lines(src);
            check_common(rel, src, new_lines, opts.line_limit, &env_re, &mut violations);

            if new_lines > opts.facade_limit && is_facade_mod_rs(rel, &facade_dirs) {
                bloated_facades += 1;
                let head_lines = if ch.status == "M" || ch.status.starts_with('R') {
                    git_show_head(repo_root, &ch.old_path).map(|h| count_lines(&h))
                } else {
                    None
                };
                match head_lines {
                    None => {
                        violations.push(ModularityViolation {
                            kind: "bloated_facade".to_string(),
                            file: rel.clone(),
                            line: 1,
                            message: format!(
                                "новый раздутый фасад mod.rs ({new_lines} строк > {} рядом с подмодулями)",
                                opts.facade_limit
                            ),
                        });
                    }
                    Some(hl) if hl <= opts.facade_limit => {
                        violations.push(ModularityViolation {
                            kind: "bloated_facade".to_string(),
                            file: rel.clone(),
                            line: 1,
                            message: format!(
                                "новый раздутый фасад mod.rs ({new_lines} строк > {} рядом с подмодулями)",
                                opts.facade_limit
                            ),
                        });
                    }
                    Some(hl) if new_lines > hl => {
                        violations.push(ModularityViolation {
                            kind: "bloated_facade".to_string(),
                            file: rel.clone(),
                            line: 1,
                            message: format!(
                                "раздутый фасад mod.rs вырос: {hl} -> {new_lines} (лимит {})",
                                opts.facade_limit
                            ),
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    let passed = violations.is_empty();
    ModularityCheckReport {
        staged: opts.staged,
        all: opts.all,
        files_checked,
        bloated_facades,
        passed,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

fn check_common(
    rel: &str,
    src: &str,
    lines: usize,
    limit: usize,
    env_re: &Regex,
    out: &mut Vec<ModularityViolation>,
) {
    if is_src_module(rel) {
        if !is_allowed_name(rel) {
            out.push(ModularityViolation {
                kind: "flat_module".to_string(),
                file: rel.to_string(),
                line: 1,
                message: "плоский модуль запрещён (только mod.rs/lib.rs/main.rs/build.rs)".to_string(),
            });
        }
    } else if !is_cargo_bin_entrypoint(rel) && !is_allowed_name(rel) {
        out.push(ModularityViolation {
            kind: "flat_module".to_string(),
            file: rel.to_string(),
            line: 1,
            message: "вложенный плоский модуль запрещён (только mod.rs/main.rs)".to_string(),
        });
    }

    if lines > limit {
        out.push(ModularityViolation {
            kind: "max_file_lines".to_string(),
            file: rel.to_string(),
            line: 1,
            message: format!("{lines} строк превышает лимит {limit}"),
        });
    }

    if let Some((first_line, count)) = count_rust_comments(src) {
        out.push(ModularityViolation {
            kind: "forbid_comments".to_string(),
            file: rel.to_string(),
            line: first_line,
            message: format!("обнаружены комментарии ({count} строк)"),
        });
    }

    for (idx, line) in src.lines().enumerate() {
        if env_re.is_match(line) {
            out.push(ModularityViolation {
                kind: "forbid_env".to_string(),
                file: rel.to_string(),
                line: idx + 1,
                message: "запрещённая env-переменная HS_*/HEXSPIRE_*/SYN_*/SE_*".to_string(),
            });
            break;
        }
    }
}

fn count_lines(src: &str) -> usize {
    if src.is_empty() {
        return 0;
    }
    let nl = src.as_bytes().iter().filter(|&&b| b == b'\n').count();
    if src.ends_with('\n') { nl } else { nl + 1 }
}

fn is_allowed_name(rel: &str) -> bool {
    let fname = rel.rsplit('/').next().unwrap_or(rel);
    matches!(fname, "mod.rs" | "lib.rs" | "main.rs" | "build.rs")
}

fn is_rust_target(rel: &str, scopes: &[String]) -> bool {
    if !rel.ends_with(".rs") || rel.contains("/target/") || rel.starts_with("target/") {
        return false;
    }
    if scopes.is_empty() {
        return true;
    }
    scopes.iter().any(|s| rel.starts_with(&format!("{s}/")))
}

fn is_src_module(rel: &str) -> bool {
    rel.starts_with("app/src/")
        || (rel.starts_with("crates/") && rel.contains("/src/"))
}

fn is_cargo_bin_entrypoint(rel: &str) -> bool {
    let segs: Vec<&str> = rel.split('/').collect();
    match segs.as_slice() {
        ["app", kind, _file] if matches!(*kind, "tests" | "examples" | "benches") => true,
        ["crates", _, kind, _file] if matches!(*kind, "tests" | "examples" | "benches") => true,
        ["crates", _, _, kind, _file] if matches!(*kind, "tests" | "examples" | "benches") => true,
        _ => false,
    }
}

fn build_facade_parent_dirs(all_rs: &[String]) -> HashSet<String> {
    let mut parents = HashSet::new();
    for rel in all_rs {
        if let Some(dir) = rel.strip_suffix("/mod.rs") {
            if let Some((parent, _)) = dir.rsplit_once('/') {
                parents.insert(parent.to_string());
            }
        }
    }
    parents
}

fn is_facade_mod_rs(rel: &str, facade_dirs: &HashSet<String>) -> bool {
    rel.strip_suffix("/mod.rs").is_some_and(|dir| facade_dirs.contains(dir))
}

fn normalize_scopes(scopes: &[String]) -> Vec<String> {
    if scopes.is_empty() {
        vec!["app".to_string(), "crates".to_string()]
    } else {
        scopes
            .iter()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn collect_all_rs(repo_root: &Path, scopes: &[String], staged: bool) -> Vec<String> {
    if staged {
        let mut files: Vec<String> = git_lines(repo_root, &["ls-files", "--cached", "--", "*.rs"])
            .into_iter()
            .filter(|r| is_rust_target(r, scopes))
            .collect();
        files.sort();
        files.dedup();
        return files;
    }
    let policy = RepoPolicy::load(repo_root);
    let mut files: Vec<String> = walk_kept(repo_root, &policy, |p| {
        p.is_file() && p.extension().is_some_and(|e| e == "rs")
    })
    .into_iter()
    .filter_map(|p| p.strip_prefix(repo_root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
    .filter(|r| is_rust_target(r, scopes))
    .collect();
    files.sort();
    files.dedup();
    files
}

pub fn collect_staged_rs_changes(repo_root: &Path, scopes: &[String]) -> Vec<StagedFileChange> {
    let lines = git_lines(
        repo_root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "--name-status",
            "--diff-filter=ACMR",
            "--",
            "*.rs",
        ],
    );
    let mut out = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let status = parts[0].to_string();
        let (old_path, new_path) = if (status.starts_with('R') || status.starts_with('C')) && parts.len() >= 3 {
            (parts[1].to_string(), parts[2].to_string())
        } else {
            (parts[1].to_string(), parts[1].to_string())
        };
        if is_rust_target(&new_path, scopes) {
            out.push(StagedFileChange { status, old_path, new_path });
        }
    }
    out
}

fn git_show_head(repo_root: &Path, rel: &str) -> Option<String> {
    let out = Command::new("git")
        .args(["show", &format!("HEAD:{rel}")])
        .current_dir(repo_root)
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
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
