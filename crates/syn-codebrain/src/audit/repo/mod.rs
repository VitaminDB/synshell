use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audit::rules::{check_file_rules, crate_dag_violations, CompiledRules, FileCtx};
use crate::audit::PolicyViolation;
use crate::config::RepoPolicy;
use crate::index::walk_code_files;
use crate::parse::cargo::{discover_crates, discover_external_deps, resolve_crate_for_file};
use crate::parse::ItemKind;
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicroCrateInfo {
    pub name: String,
    pub rel_root: String,
    pub pub_traits: usize,
    pub pub_types: usize,
    pub pub_fns: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighDepCrateInfo {
    pub name: String,
    pub workspace_deps_count: usize,
    pub deps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedExternalDep {
    pub dep: String,
    pub crates_count: usize,
    pub crates: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumMatchSite {
    pub enum_target: String,
    pub crate_name: String,
    pub file_path: String,
    pub line: usize,
    pub qualified_name: String,
    pub in_trait_impl: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoAuditReport {
    pub files_scanned: usize,
    pub crates_count: usize,
    pub violation_counts: BTreeMap<String, usize>,
    pub violations: Vec<PolicyViolation>,
    pub unallowed_external_deps: Vec<SharedExternalDep>,
    pub shared_external_deps: Vec<SharedExternalDep>,
    pub micro_crates: Vec<MicroCrateInfo>,
    pub high_dep_crates: Vec<HighDepCrateInfo>,
    pub arch_enum_matches: Vec<EnumMatchSite>,
    pub arch_enum_matches_total: usize,
    pub violations_truncated: bool,
    pub warnings: Vec<String>,
}

pub fn audit_repo(
    repo_root: &Path,
    store: &Store,
    policy: &RepoPolicy,
    crate_filter: Option<&str>,
    include_tests: bool,
    max_per_rule: usize,
) -> Result<RepoAuditReport> {
    let crates = discover_crates(repo_root);
    let compiled = CompiledRules::compile(policy);
    let filtered: Vec<_> = walk_code_files(repo_root, policy)
        .into_iter()
        .filter_map(|abs| {
            let rel = abs.strip_prefix(repo_root).ok()?.to_string_lossy().into_owned();
            let (cname, _) = resolve_crate_for_file(&rel, &crates);
            crate_filter.is_none_or(|cf| cname == cf).then(|| (abs.clone(), rel, cname.to_string()))
        })
        .collect();
    let files_scanned = filtered.len();
    let file_items: Vec<Vec<crate::store::StoredItem>> =
        filtered.iter().map(|(_, rel, _)| store.items_by_file(rel).unwrap_or_default()).collect();
    let mut all_violations: Vec<PolicyViolation> = filtered
        .par_iter()
        .zip(file_items.par_iter())
        .flat_map(|((abs, rel, cname), items)| {
            let Ok(src) = std::fs::read_to_string(abs) else {
                return Vec::new();
            };
            let ctx = FileCtx { abs, rel, crate_name: cname, src: &src, line_count: src.lines().count(), items };
            check_file_rules(&ctx, policy, &compiled, include_tests)
        })
        .collect();
    all_violations.extend(crate_dag_violations(&crates, policy, crate_filter));

    let ext_deps = discover_external_deps(repo_root);
    let allowed_ext = policy.allowed_crates_path(repo_root).and_then(|p| load_allowed_external_crates(&p));
    let mut unallowed_external_deps = Vec::new();
    let mut shared_external_deps = Vec::new();
    for (dep, used_by) in ext_deps {
        if let Some(allow_set) = &allowed_ext {
            if !allow_set.contains(&dep) {
                unallowed_external_deps.push(SharedExternalDep {
                    dep: dep.clone(),
                    crates_count: used_by.len(),
                    crates: used_by.clone(),
                });
            }
        }
        if used_by.len() >= 3 {
            shared_external_deps.push(SharedExternalDep {
                dep,
                crates_count: used_by.len(),
                crates: used_by,
            });
        }
    }
    shared_external_deps.sort_by(|a, b| b.crates_count.cmp(&a.crates_count).then(a.dep.cmp(&b.dep)));

    let mut micro_crates = Vec::new();
    let mut high_dep_crates = Vec::new();
    for c in &crates {
        if let Some(cf) = crate_filter {
            if c.name != cf {
                continue;
            }
        }
        if c.workspace_deps.len() >= 14 {
            high_dep_crates.push(HighDepCrateInfo {
                name: c.name.clone(),
                workspace_deps_count: c.workspace_deps.len(),
                deps: c.workspace_deps.clone(),
            });
        }
        if let Ok(items) = store.items_by_crate(&c.name, true) {
            let mut traits = 0;
            let mut types = 0;
            let mut fns = 0;
            for it in items {
                match it.kind {
                    ItemKind::Trait => traits += 1,
                    ItemKind::Struct | ItemKind::Enum | ItemKind::TypeAlias => types += 1,
                    ItemKind::Fn | ItemKind::Method => fns += 1,
                    _ => {}
                }
            }
            if traits == 0 && types <= 5 && fns <= 15 && c.rel_root != "app" {
                micro_crates.push(MicroCrateInfo {
                    name: c.name.clone(),
                    rel_root: c.rel_root.clone(),
                    pub_traits: traits,
                    pub_types: types,
                    pub_fns: fns,
                });
            }
        }
    }
    high_dep_crates.sort_by(|a, b| b.workspace_deps_count.cmp(&a.workspace_deps_count));
    micro_crates.sort_by(|a, b| (a.pub_types + a.pub_fns).cmp(&(b.pub_types + b.pub_fns)));

    let mut arch_enum_matches = Vec::new();
    if let Ok(matches) = store.match_edges_for_arch_enums(&policy.arch_enum_keywords) {
        for (target, item) in matches {
            if let Some(cf) = crate_filter {
                if item.crate_name != cf {
                    continue;
                }
            }
            if !include_tests && item.is_test {
                continue;
            }
            arch_enum_matches.push(EnumMatchSite {
                enum_target: target,
                crate_name: item.crate_name,
                file_path: item.file_path,
                line: item.start_line,
                qualified_name: item.qualified_name,
                in_trait_impl: item.impl_trait.is_some(),
            });
        }
    }
    let arch_enum_matches_total = arch_enum_matches.len();
    arch_enum_matches.truncate(120);

    all_violations.sort_by(|a, b| a.rule.cmp(&b.rule).then(b.line.cmp(&a.line)).then(a.file.cmp(&b.file)));
    let mut violation_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut capped = Vec::new();
    for v in all_violations {
        let cnt = violation_counts.entry(v.rule.clone()).or_insert(0);
        *cnt += 1;
        if max_per_rule == 0 || *cnt <= max_per_rule {
            capped.push(v);
        }
    }

    Ok(RepoAuditReport {
        files_scanned,
        crates_count: crates.len(),
        violation_counts: violation_counts.clone(),
        violations: capped,
        unallowed_external_deps,
        shared_external_deps,
        micro_crates,
        high_dep_crates,
        arch_enum_matches,
        arch_enum_matches_total,
        violations_truncated: violation_counts.values().any(|&c| max_per_rule > 0 && c > max_per_rule),
        warnings: policy.load_error.iter().cloned().collect(),
    })
}

fn load_allowed_external_crates(path: &Path) -> Option<BTreeSet<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut set = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(tok) = trimmed.split_whitespace().next() {
            set.insert(tok.to_string());
        }
    }
    Some(set)
}
