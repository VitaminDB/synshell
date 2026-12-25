mod staged;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audit::rules::{check_file_rules, crate_dag_violations, is_library_crate, rule_selected, CompiledRules, FileCtx};
use crate::audit::PolicyViolation;
use crate::config::RepoPolicy;
use crate::index::walk_code_files;
use crate::parse::cargo::{discover_crates, discover_external_deps, resolve_crate_for_file};
use crate::parse::ItemKind;
use crate::store::{Store, StoredItem};
use staged::{items_for_entry, load_staged_context, read_entry_src};

#[derive(Debug, Clone, Default)]
pub struct AuditOptions<'a> {
    pub crate_filter: Option<&'a str>,
    pub include_tests: bool,
    pub max_per_rule: usize,
    pub rules: Vec<String>,
    pub staged: bool,
}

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
    store: Option<&Store>,
    policy: &RepoPolicy,
    opts: &AuditOptions<'_>,
) -> Result<RepoAuditReport> {
    let compiled = CompiledRules::compile(policy);
    let need_items = opts.rules.is_empty()
        || opts.rules.iter().any(|r| matches!(r.as_str(), "max_fn_lines" | "bloated_mod_rs"));
    let rust_only = !opts.rules.is_empty()
        && opts.rules.iter().all(|r| {
            matches!(
                r.as_str(),
                "global_mutable_state" | "max_fn_lines" | "max_file_lines" | "bloated_mod_rs" | "folder_module" | "forbid_env_vars"
            )
        });

    let (crates, files_scanned, mut all_violations) = if opts.staged {
        let sc = load_staged_context(repo_root, store, policy, opts.crate_filter, opts.include_tests, rust_only);
        let file_items: Vec<Option<Vec<StoredItem>>> = if need_items {
            sc.files
                .iter()
                .map(|e| store.and_then(|s| s.items_by_file(&e.rel).ok()))
                .collect()
        } else {
            vec![None; sc.files.len()]
        };
        let violations: Vec<PolicyViolation> = sc
            .files
            .par_iter()
            .zip(file_items.par_iter())
            .flat_map(|(entry, cached)| {
                let Some(src) = read_entry_src(repo_root, entry) else {
                    return Vec::new();
                };
                let items = if need_items {
                    items_for_entry(entry, &src, cached.as_deref(), sc.stamps.get(&entry.rel).copied())
                } else {
                    Vec::new()
                };
                let ctx = FileCtx {
                    abs: &entry.abs,
                    rel: &entry.rel,
                    crate_name: &entry.crate_name,
                    is_lib_crate: entry.is_lib_crate,
                    src: &src,
                    line_count: src.lines().count(),
                    items: &items,
                    subdirs_override: entry.subdirs_override,
                };
                check_file_rules(&ctx, policy, &compiled, opts.include_tests, &opts.rules)
            })
            .collect();
        (sc.crates, sc.files.len(), violations)
    } else {
        let crates = discover_crates(repo_root);
        let lib_map: HashMap<&str, bool> = crates
            .iter()
            .map(|c| (c.name.as_str(), is_library_crate(repo_root, c)))
            .collect();
        let filtered: Vec<_> = walk_code_files(repo_root, policy)
            .into_iter()
            .filter_map(|abs| {
                let rel = abs.strip_prefix(repo_root).ok()?.to_string_lossy().into_owned();
                if rust_only && !rel.ends_with(".rs") {
                    return None;
                }
                let (cname, _) = resolve_crate_for_file(&rel, &crates);
                opts.crate_filter
                    .is_none_or(|cf| cname == cf)
                    .then(|| (abs.clone(), rel, cname.to_string(), lib_map.get(cname).copied().unwrap_or(false)))
            })
            .collect();
        let file_items: Vec<Vec<StoredItem>> = if need_items {
            filtered
                .iter()
                .map(|(_, rel, _, _)| store.and_then(|s| s.items_by_file(rel).ok()).unwrap_or_default())
                .collect()
        } else {
            vec![Vec::new(); filtered.len()]
        };
        let violations: Vec<PolicyViolation> = filtered
            .par_iter()
            .zip(file_items.par_iter())
            .flat_map(|((abs, rel, cname, is_lib), items)| {
                let Ok(src) = std::fs::read_to_string(abs) else {
                    return Vec::new();
                };
                let ctx = FileCtx {
                    abs,
                    rel,
                    crate_name: cname,
                    is_lib_crate: *is_lib,
                    src: &src,
                    line_count: src.lines().count(),
                    items,
                    subdirs_override: None,
                };
                check_file_rules(&ctx, policy, &compiled, opts.include_tests, &opts.rules)
            })
            .collect();
        (crates, filtered.len(), violations)
    };

    if rule_selected("crate_dag", &opts.rules) {
        all_violations.extend(crate_dag_violations(&crates, policy, opts.crate_filter));
    }

    let mut unallowed_external_deps = Vec::new();
    let mut shared_external_deps = Vec::new();
    let mut micro_crates = Vec::new();
    let mut high_dep_crates = Vec::new();
    let mut arch_enum_matches = Vec::new();
    let mut arch_enum_matches_total = 0;

    if opts.rules.is_empty() {
        let ext_deps = discover_external_deps(repo_root);
        let allowed_ext = policy.allowed_crates_path(repo_root).and_then(|p| load_allowed_external_crates(&p));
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

        for c in &crates {
            if let Some(cf) = opts.crate_filter {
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
            if let Some(Ok(items)) = store.map(|s| s.items_by_crate(&c.name, true)) {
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

        if let Some(Ok(matches)) = store.map(|s| s.match_edges_for_arch_enums(&policy.arch_enum_keywords)) {
            for (target, item) in matches {
                if let Some(cf) = opts.crate_filter {
                    if item.crate_name != cf {
                        continue;
                    }
                }
                if !opts.include_tests && item.is_test {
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
        arch_enum_matches_total = arch_enum_matches.len();
        arch_enum_matches.truncate(120);
    }

    all_violations.sort_by(|a, b| a.rule.cmp(&b.rule).then(b.line.cmp(&a.line)).then(a.file.cmp(&b.file)));
    let mut violation_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut capped = Vec::new();
    for v in all_violations {
        let cnt = violation_counts.entry(v.rule.clone()).or_insert(0);
        *cnt += 1;
        if opts.max_per_rule == 0 || *cnt <= opts.max_per_rule {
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
        violations_truncated: violation_counts.values().any(|&c| opts.max_per_rule > 0 && c > opts.max_per_rule),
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
