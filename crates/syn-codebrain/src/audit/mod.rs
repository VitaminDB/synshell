use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::config::{GlobalConfig, RepoPolicy};
use crate::parse::cargo::{discover_crates, resolve_crate_for_file};
use crate::parse::{is_supported_code_file, module_path_from_rel, parse_source, ItemKind};
use crate::query::dup::{find_duplicates, DuplicateMatch};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyViolation {
    pub severity: String,
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffDupWarning {
    pub file: String,
    pub item: String,
    pub start_line: usize,
    pub end_line: usize,
    pub matches: Vec<DuplicateMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffAuditReport {
    pub files_checked: usize,
    pub violations: Vec<PolicyViolation>,
    pub duplicates: Vec<DiffDupWarning>,
    pub passed: bool,
}

pub fn audit_diff(
    repo_root: &Path,
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    cfg: &GlobalConfig,
    policy: &RepoPolicy,
    staged_only: bool,
    use_llm_judge: bool,
) -> Result<DiffAuditReport> {
    let changed = git_changed_files(repo_root, staged_only)?;
    let crates = discover_crates(repo_root);
    let mut violations = Vec::new();
    let mut duplicates = Vec::new();
    let mut files_checked = 0usize;

    if !policy.allowed_deps.is_empty() {
        for c in &crates {
            if let Some(allowed) = policy.allowed_deps.get(&c.name) {
                for dep in &c.workspace_deps {
                    if !allowed.iter().any(|a| a == dep) {
                        violations.push(PolicyViolation {
                            severity: "error".into(),
                            rule: "crate_dag".into(),
                            file: format!("{}/Cargo.toml", c.rel_root),
                            line: 1,
                            message: format!(
                                "crate `{}` depends on `{dep}` which is not in allowed_deps",
                                c.name
                            ),
                        });
                    }
                }
            }
        }
    }

    let compiled_patterns: Vec<_> = policy
        .forbidden_patterns
        .iter()
        .filter_map(|p| Regex::new(&p.regex).ok().map(|re| (p, re)))
        .collect();
    let env_re = Regex::new(r"\b(?:std::env::var|env::var_os|std::env::var_os|option_env!)\b").unwrap();
    let dup_thresh = policy
        .dup_similarity_threshold
        .unwrap_or(cfg.dup_similarity_threshold);

    for rel in changed {
        let abs = repo_root.join(&rel);
        if !abs.is_file() || !is_supported_code_file(&abs) {
            continue;
        }
        files_checked += 1;
        let Ok(src) = std::fs::read_to_string(&abs) else {
            continue;
        };
        let (crate_name, crate_root) = resolve_crate_for_file(&rel, &crates);
        let mod_path = module_path_from_rel(crate_name, crate_root, &rel);
        let pf = parse_source(&rel, crate_name, &mod_path, &src);

        if policy.max_file_lines > 0 && pf.line_count > policy.max_file_lines {
            violations.push(PolicyViolation {
                severity: "error".into(),
                rule: "max_file_lines".into(),
                file: rel.clone(),
                line: pf.line_count,
                message: format!(
                    "file has {} lines (limit {})",
                    pf.line_count, policy.max_file_lines
                ),
            });
        }

        if policy.enforce_folder_modules && rel.ends_with(".rs") {
            let fname = abs.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !matches!(fname, "mod.rs" | "lib.rs" | "main.rs" | "build.rs") {
                let stem = abs.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if let Some(parent) = abs.parent() {
                    if parent.join(stem).is_dir() {
                        violations.push(PolicyViolation {
                            severity: "error".into(),
                            rule: "folder_module".into(),
                            file: rel.clone(),
                            line: 1,
                            message: format!(
                                "flat module `{fname}` alongside directory `{stem}/`; use `{stem}/mod.rs`"
                            ),
                        });
                    }
                }
            }
        }

        if policy.forbid_comments && (rel.ends_with(".rs") || rel.ends_with(".cu")) {
            for (idx, line) in src.lines().enumerate() {
                if has_code_comment(line) {
                    violations.push(PolicyViolation {
                        severity: "warning".into(),
                        rule: "forbid_comments".into(),
                        file: rel.clone(),
                        line: idx + 1,
                        message: "comment found in code file".into(),
                    });
                    break;
                }
            }
        }

        if policy.forbid_env_vars && rel.ends_with(".rs") {
            for (idx, line) in src.lines().enumerate() {
                if env_re.is_match(line) {
                    violations.push(PolicyViolation {
                        severity: "error".into(),
                        rule: "forbid_env_vars".into(),
                        file: rel.clone(),
                        line: idx + 1,
                        message: "environment variable read is forbidden by policy".into(),
                    });
                }
            }
        }

        for (pat, re) in &compiled_patterns {
            if pat.allow_crates.iter().any(|c| c == crate_name)
                || pat.allow_paths.iter().any(|p| rel.starts_with(p))
            {
                continue;
            }
            for (idx, line) in src.lines().enumerate() {
                if re.is_match(line) {
                    violations.push(PolicyViolation {
                        severity: "error".into(),
                        rule: pat.name.clone(),
                        file: rel.clone(),
                        line: idx + 1,
                        message: if pat.message.is_empty() {
                            format!("matched forbidden pattern `{}`", pat.name)
                        } else {
                            pat.message.clone()
                        },
                    });
                }
            }
        }

        let changed_lines = git_changed_lines(repo_root, &rel, staged_only);
        for item in &pf.items {
            if !matches!(item.kind, ItemKind::Fn | ItemKind::Method) {
                continue;
            }
            let span_len = item.end_line.saturating_sub(item.start_line) + 1;
            if span_len < policy.dup_min_lines {
                continue;
            }
            if !changed_lines.is_empty()
                && !(item.start_line..=item.end_line).any(|l| changed_lines.contains(&l))
            {
                continue;
            }
            let hits = find_duplicates(
                store,
                vectors,
                ai,
                cfg,
                &item.body,
                Some(&rel),
                3,
                use_llm_judge,
            )?;
            let strong: Vec<DuplicateMatch> = hits
                .into_iter()
                .filter(|m| {
                    if let Some(v) = &m.verdict {
                        return v.is_duplicate && v.confidence >= 0.60;
                    }
                    m.ast_score >= 0.65
                        || m.vector_score >= dup_thresh
                        || m.rerank_score
                            .is_some_and(|r| r >= cfg.dup_rerank_threshold)
                })
                .collect();
            if !strong.is_empty() {
                duplicates.push(DiffDupWarning {
                    file: rel.clone(),
                    item: item.qualified_name.clone(),
                    start_line: item.start_line,
                    end_line: item.end_line,
                    matches: strong,
                });
            }
        }
    }

    let has_errors = violations.iter().any(|v| v.severity == "error") || !duplicates.is_empty();
    Ok(DiffAuditReport {
        files_checked,
        violations,
        duplicates,
        passed: !has_errors,
    })
}

fn git_changed_files(repo_root: &Path, staged_only: bool) -> Result<Vec<String>> {
    let mut set = BTreeSet::new();
    let args: &[&str] = if staged_only {
        &["diff", "--cached", "--name-only", "--diff-filter=ACMR"]
    } else {
        &["diff", "HEAD", "--name-only", "--diff-filter=ACMR"]
    };
    let out = Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()?;
    if out.status.success() {
        for l in String::from_utf8_lossy(&out.stdout).lines() {
            let t = l.trim();
            if !t.is_empty() {
                set.insert(t.to_string());
            }
        }
    }
    if !staged_only {
        let out2 = Command::new("git")
            .current_dir(repo_root)
            .args(["ls-files", "--others", "--exclude-standard"])
            .output()?;
        if out2.status.success() {
            for l in String::from_utf8_lossy(&out2.stdout).lines() {
                let t = l.trim();
                if !t.is_empty() {
                    set.insert(t.to_string());
                }
            }
        }
    }
    Ok(set.into_iter().collect())
}

fn git_changed_lines(repo_root: &Path, rel_path: &str, staged_only: bool) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root).arg("diff");
    if staged_only {
        cmd.arg("--cached");
    }
    cmd.args(["-U0", "--", rel_path]);
    let Ok(out) = cmd.output() else {
        return lines;
    };
    if !out.status.success() {
        return lines;
    }
    let hunk_re = Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@").unwrap();
    for l in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(cap) = hunk_re.captures(l) {
            let start: usize = cap[1].parse().unwrap_or(0);
            let count: usize = cap
                .get(2)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(1);
            for n in start..start.saturating_add(count.max(1)) {
                lines.insert(n);
            }
        }
    }
    lines
}

fn has_code_comment(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && in_str {
            i += 2;
            continue;
        }
        if b == b'"' {
            in_str = !in_str;
            i += 1;
            continue;
        }
        if !in_str && i + 1 < bytes.len() && b == b'/' && (bytes[i + 1] == b'/' || bytes[i + 1] == b'*') {
            return true;
        }
        i += 1;
    }
    false
}
