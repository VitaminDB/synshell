pub mod repo;
pub mod rules;

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::audit::rules::{check_file_rules, crate_dag_violations, is_library_crate, CompiledRules, FileCtx};
use crate::config::{GlobalConfig, RepoPolicy};
use crate::parse::cargo::{discover_crates, resolve_crate_for_file};
use crate::parse::{is_supported_code_file, jaccard_sets, token_shingles};
use crate::query::dup::core::{calls_of, classify, DupClass, DupConfig, Probe, ShingleIndex, SHINGLE_K};
use crate::query::dup::{to_match, DuplicateMatch};
use crate::store::vectors::VectorIndex;
use crate::store::{Store, StoredItem};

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
    pub blocking: bool,
    pub matches: Vec<DuplicateMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffAuditReport {
    pub files_checked: usize,
    pub items_checked: usize,
    pub violations: Vec<PolicyViolation>,
    pub duplicates: Vec<DiffDupWarning>,
    pub warnings: Vec<String>,
    pub passed: bool,
    pub elapsed_ms: u128,
}

pub struct DiffRequest {
    pub staged_only: bool,
    pub use_llm_judge: bool,
}

pub fn audit_diff(
    repo_root: &Path,
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    cfg: &GlobalConfig,
    policy: &RepoPolicy,
    req: &DiffRequest,
) -> Result<DiffAuditReport> {
    let started = Instant::now();
    let changed = git_changed_files(repo_root, req.staged_only)?;
    let crates = discover_crates(repo_root);
    let mut violations = crate_dag_violations(&crates, policy, None);
    let mut warnings: Vec<String> = policy.load_error.iter().cloned().collect();
    let vecs = vectors.filter(|v| !v.is_empty());
    if vecs.is_none() {
        warnings.push("эмбеддингов нет: проверены только точные и структурные дубли".into());
    }
    let compiled = CompiledRules::compile(policy);
    let dcfg = DupConfig::from_policy(policy);
    let index = ShingleIndex::build(store.all_fn_items(None, dcfg.min_lines, false)?);
    let mut duplicates = Vec::new();
    let (mut files_checked, mut items_checked) = (0, 0);

    for rel in changed {
        let abs = repo_root.join(&rel);
        if !abs.is_file() || !is_supported_code_file(&abs) {
            continue;
        }
        let Ok(src) = std::fs::read_to_string(&abs) else { continue };
        files_checked += 1;
        let (crate_name, _) = resolve_crate_for_file(&rel, &crates);
        let is_lib_crate = crates.iter().find(|c| c.name == crate_name).is_some_and(|c| is_library_crate(repo_root, c));
        let items = store.items_by_file(&rel)?;
        let ctx = FileCtx {
            abs: &abs,
            rel: &rel,
            crate_name,
            is_lib_crate,
            src: &src,
            line_count: src.lines().count(),
            items: &items,
            subdirs_override: None,
        };
        violations.extend(check_file_rules(&ctx, policy, &compiled, true, &[]));
        let changed_lines = git_changed_lines(repo_root, &rel, req.staged_only);
        for item in items.iter().filter(|it| it.is_callable() && !it.is_test && it.lines() >= dcfg.min_lines) {
            if !changed_lines.is_empty() && !(item.start_line..=item.end_line).any(|l| changed_lines.contains(&l)) {
                continue;
            }
            items_checked += 1;
            let matches = item_duplicates(store, vecs, &index, &dcfg, item);
            if matches.is_empty() {
                continue;
            }
            duplicates.push(judge_warning(store, ai, cfg, req, &rel, item, matches));
        }
    }
    let passed = !violations.iter().any(|v| v.severity == "error") && !duplicates.iter().any(|d| d.blocking);
    Ok(DiffAuditReport {
        files_checked,
        items_checked,
        violations,
        duplicates,
        warnings,
        passed,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn item_duplicates(store: &Store, vecs: Option<&VectorIndex>, index: &ShingleIndex, dcfg: &DupConfig, item: &StoredItem) -> Vec<DuplicateMatch> {
    let calls = calls_of(store, &item.id);
    let probe = Probe::of_item(item, &calls);
    let shingles = index.pos.get(&item.id).map(|&p| index.shingles[p].clone()).unwrap_or_else(|| token_shingles(&item.norm_tokens, SHINGLE_K));
    let mut cands: HashMap<usize, (f32, Option<f32>)> = HashMap::new();
    for (j, ast) in index.structural_candidates(&shingles, dcfg.ast, |j| index.items[j].id != item.id) {
        cands.insert(j, (ast, None));
    }
    if let Some((vs, va)) = vecs.and_then(|vs| vs.get(&item.id).map(|va| (vs, va))) {
        for (id, s) in vs.search_where(va, 12, |id| id != item.id && index.pos.contains_key(id)) {
            if s < dcfg.vector {
                break;
            }
            let j = index.pos[&id];
            let e = cands.entry(j).or_insert_with(|| (jaccard_sets(&shingles, &index.shingles[j]), None));
            e.1 = Some(s);
        }
    }
    let mut out: Vec<DuplicateMatch> = cands
        .into_iter()
        .filter_map(|(j, (ast, vec))| {
            let cand = &index.items[j];
            let vec = vec.or_else(|| vecs.and_then(|vs| vs.similarity(&item.id, &cand.id)));
            let class = classify(dcfg, &probe, cand, &calls_of(store, &cand.id), ast, vec)?;
            Some(to_match(cand.clone(), Some(class), vec.unwrap_or(0.0), ast, None))
        })
        .collect();
    out.sort_by(|a, b| b.dup_class.cmp(&a.dup_class).then(b.ast_score.max(b.vector_score).total_cmp(&a.ast_score.max(a.vector_score))));
    out.truncate(3);
    out
}

fn judge_warning(
    store: &Store,
    ai: &mut Option<AiBridge>,
    cfg: &GlobalConfig,
    req: &DiffRequest,
    rel: &str,
    item: &StoredItem,
    mut matches: Vec<DuplicateMatch>,
) -> DiffDupWarning {
    let mut blocking = matches.iter().any(|m| m.dup_class.is_some_and(DupClass::is_blocking));
    if req.use_llm_judge && cfg.enable_llm_judge {
        if let Some(bridge) = ai.as_mut() {
            for m in matches.iter_mut().filter(|m| m.dup_class == Some(DupClass::Semantic)) {
                let body = store.get_item(&m.id).ok().flatten().map(|c| c.body).unwrap_or_default();
                m.verdict = bridge.judge_duplicate(&item.body, &m.qualified_name, &body).ok();
                blocking |= m.verdict.as_ref().is_some_and(|v| v.is_duplicate && v.confidence >= 0.6);
            }
        }
    }
    DiffDupWarning {
        file: rel.to_string(),
        item: item.qualified_name.clone(),
        start_line: item.start_line,
        end_line: item.end_line,
        blocking,
        matches,
    }
}

pub(crate) fn git_lines(repo_root: &Path, args: &[&str]) -> Vec<String> {
    Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect())
        .unwrap_or_default()
}

pub(crate) fn git_show_index(repo_root: &Path, rel_path: &str) -> Option<String> {
    let out = Command::new("git")
        .current_dir(repo_root)
        .args(["show", &format!(":{rel_path}")])
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git_changed_files(repo_root: &Path, staged_only: bool) -> Result<Vec<String>> {
    let base: &[&str] = if staged_only {
        &["diff", "--cached", "--name-only", "--diff-filter=ACMR"]
    } else {
        &["diff", "HEAD", "--name-only", "--diff-filter=ACMR"]
    };
    let mut set: BTreeSet<String> = git_lines(repo_root, base).into_iter().filter(|l| !l.trim().is_empty()).collect();
    if !staged_only {
        set.extend(git_lines(repo_root, &["ls-files", "--others", "--exclude-standard"]));
    }
    Ok(set.into_iter().collect())
}

fn git_changed_lines(repo_root: &Path, rel_path: &str, staged_only: bool) -> BTreeSet<usize> {
    let base = if staged_only { "--cached" } else { "HEAD" };
    let hunk_re = Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@").unwrap();
    let mut lines = BTreeSet::new();
    for l in git_lines(repo_root, &["diff", base, "-U0", "--", rel_path]) {
        let Some(cap) = hunk_re.captures(&l) else { continue };
        let start: usize = cap[1].parse().unwrap_or(0);
        let count: usize = cap.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        lines.extend(start..start.saturating_add(count.max(1)));
    }
    lines
}
