use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;
use crate::parse::cargo::{discover_crates, discover_crates_staged, resolve_crate_for_file, CrateInfo};
use crate::query::layers::LayersConfig;
use crate::query::passport::parse::{parse_passport, RefKind};
use crate::query::passport::symbols::{build_ident_to_crate, load_crate_skip_tokens, CrateSymbolIndex};

#[derive(Debug, Clone)]
pub struct PassportCheckOptions {
    pub api_dir: String,
    pub layers_file: String,
    pub staged: bool,
    pub crate_filter: Option<String>,
}

impl Default for PassportCheckOptions {
    fn default() -> Self {
        Self {
            api_dir: "tests/api".to_string(),
            layers_file: "tests/layers.toml".to_string(),
            staged: false,
            crate_filter: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PassportViolation {
    pub key: String,
    pub crate_name: String,
    pub file: String,
    pub line: usize,
    pub kind: String,
    pub item: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassportCheckReport {
    pub staged: bool,
    pub crates_total: usize,
    pub passports_checked: usize,
    pub symbols_checked: usize,
    pub passed: bool,
    pub counts_by_kind: BTreeMap<String, usize>,
    pub violations: Vec<PassportViolation>,
    pub elapsed_ms: u128,
}

pub fn passport_check(repo_root: &Path, opts: &PassportCheckOptions) -> Result<PassportCheckReport> {
    let started = Instant::now();
    let crates = if opts.staged {
        discover_crates_staged(repo_root).unwrap_or_else(|| discover_crates(repo_root))
    } else {
        discover_crates(repo_root)
    };
    let diverged: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
    } else {
        HashSet::new()
    };
    let cached_files: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["ls-files", "--cached"]).into_iter().collect()
    } else {
        HashSet::new()
    };

    let mut known_crates: HashSet<String> = crates.iter().map(|c| c.name.clone()).collect();
    for c in &crates {
        if !c.rel_root.is_empty() && !c.rel_root.contains('/') {
            known_crates.insert(c.rel_root.clone());
        }
    }
    let crate_pairs: Vec<(String, String)> = crates.iter().map(|c| (c.name.clone(), c.rel_root.clone())).collect();
    let ident_to_crate = build_ident_to_crate(&crate_pairs);
    let crate_by_name: HashMap<&str, &CrateInfo> = crates.iter().map(|c| (c.name.as_str(), c)).collect();

    let mut actual_rev: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for c in &crates {
        for dep in &c.workspace_deps {
            actual_rev.entry(dep.as_str()).or_default().insert(c.name.clone());
        }
    }

    let layer_ranks = load_layer_ranks(repo_root, &opts.layers_file, opts.staged, &diverged);

    let rs_files = collect_rs_files(repo_root, opts.staged, &cached_files);
    let mut files_by_crate: HashMap<String, Vec<String>> = HashMap::new();
    for rel in rs_files {
        let (cname, _) = resolve_crate_for_file(&rel, &crates);
        files_by_crate.entry(cname.to_string()).or_default().push(rel);
    }

    let api_dir = opts.api_dir.trim().trim_matches('/');
    let mut sym_indices: HashMap<String, CrateSymbolIndex> = HashMap::new();
    for c in &crates {
        let snap_rel = format!("{api_dir}/{}.txt", c.name);
        let idx = read_repo_file(repo_root, &snap_rel, opts.staged, &diverged)
            .map(|txt| CrateSymbolIndex::from_api_snapshot(&c.name.replace('-', "_"), &txt))
            .unwrap_or_default();
        sym_indices.insert(c.name.clone(), idx);
    }

    let mut sorted_crates: Vec<&CrateInfo> = crates.iter().collect();
    sorted_crates.sort_by(|a, b| a.name.cmp(&b.name));

    let mut passports_checked = 0usize;
    let mut symbols_checked = 0usize;
    let mut viol_map: BTreeMap<String, PassportViolation> = BTreeMap::new();

    for c in sorted_crates {
        if let Some(filter) = opts.crate_filter.as_deref() {
            if c.name != filter {
                continue;
            }
        }
        let passport_rel = if c.rel_root.is_empty() {
            "CRATE.md".to_string()
        } else {
            format!("{}/CRATE.md", c.rel_root)
        };
        let Some(text) = read_repo_file(repo_root, &passport_rel, opts.staged, &diverged)
            .filter(|t| !t.trim().is_empty())
        else {
            insert_viol(
                &mut viol_map,
                PassportViolation {
                    key: format!("{}:missing_passport", c.name),
                    crate_name: c.name.clone(),
                    file: passport_rel,
                    line: 0,
                    kind: "missing_passport".to_string(),
                    item: "CRATE.md".to_string(),
                    message: "отсутствует или пуст CRATE.md".to_string(),
                },
            );
            continue;
        };
        passports_checked += 1;

        let manifest_rel = if c.rel_root.is_empty() {
            "Cargo.toml".to_string()
        } else {
            format!("{}/Cargo.toml", c.rel_root)
        };
        let skip_tokens = read_repo_file(repo_root, &manifest_rel, opts.staged, &diverged)
            .map(|m| load_crate_skip_tokens(&m))
            .unwrap_or_default();

        let parsed = parse_passport(&text, &known_crates, &skip_tokens);

        check_dependencies(
            c,
            &passport_rel,
            &parsed,
            &actual_rev,
            &layer_ranks,
            &mut viol_map,
        );

        for r in &parsed.refs {
            symbols_checked += 1;
            match r.kind {
                RefKind::Path => {
                    let full_rel = if r.target.starts_with("src/") && !c.rel_root.is_empty() {
                        format!("{}/{}", c.rel_root, r.target)
                    } else {
                        r.target.clone()
                    };
                    if !repo_path_exists(repo_root, &full_rel, opts.staged, &cached_files) {
                        insert_viol(
                            &mut viol_map,
                            PassportViolation {
                                key: format!("{}:stale_path:{}", c.name, r.target),
                                crate_name: c.name.clone(),
                                file: passport_rel.clone(),
                                line: r.line,
                                kind: "stale_path".to_string(),
                                item: r.target.clone(),
                                message: format!("путь `{}` не найден в крейте", r.target),
                            },
                        );
                    }
                }
                RefKind::Symbol => {
                    let (target_crate, rel_sym) = resolve_symbol_target(
                        &c.name,
                        &r.target,
                        r.target_crate_hint.as_deref(),
                        &ident_to_crate,
                    );
                    if !symbol_exists(
                        repo_root,
                        &target_crate,
                        &rel_sym,
                        &crate_by_name,
                        &files_by_crate,
                        &mut sym_indices,
                        opts.staged,
                        &diverged,
                    ) {
                        insert_viol(
                            &mut viol_map,
                            PassportViolation {
                                key: format!("{}:stale_symbol:{}", c.name, r.target),
                                crate_name: c.name.clone(),
                                file: passport_rel.clone(),
                                line: r.line,
                                kind: "stale_symbol".to_string(),
                                item: r.target.clone(),
                                message: format!(
                                    "символ `{}` не найден ни в API, ни в коде `{target_crate}`",
                                    r.target
                                ),
                            },
                        );
                    }
                }
            }
        }
    }

    let violations: Vec<PassportViolation> = viol_map.into_values().collect();
    let mut counts_by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for v in &violations {
        *counts_by_kind.entry(v.kind.clone()).or_insert(0) += 1;
    }
    let passed = violations.is_empty();
    Ok(PassportCheckReport {
        staged: opts.staged,
        crates_total: crates.len(),
        passports_checked,
        symbols_checked,
        passed,
        counts_by_kind,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn check_dependencies(
    c: &CrateInfo,
    passport_rel: &str,
    parsed: &crate::query::passport::parse::ParsedPassport,
    actual_rev: &HashMap<&str, BTreeSet<String>>,
    layer_ranks: &HashMap<String, (usize, String)>,
    viol_map: &mut BTreeMap<String, PassportViolation>,
) {
    let actual_deps: BTreeSet<&str> = c.workspace_deps.iter().map(String::as_str).collect();
    let doc_deps: BTreeMap<&str, usize> = parsed
        .depends_on
        .iter()
        .map(|(ln, d)| (d.as_str(), *ln))
        .collect();

    if !parsed.has_depends_on_line {
        insert_viol(
            viol_map,
            PassportViolation {
                key: format!("{}:missing_deps_section", c.name),
                crate_name: c.name.clone(),
                file: passport_rel.to_string(),
                line: 0,
                kind: "missing_deps_section".to_string(),
                item: "Зависит от".to_string(),
                message: "в CRATE.md нет строки `Зависит от:` в разделе зависимостей".to_string(),
            },
        );
    } else {
        for dep in &actual_deps {
            if !doc_deps.contains_key(dep) {
                insert_viol(
                    viol_map,
                    PassportViolation {
                        key: format!("{}:dep_missing:{dep}", c.name),
                        crate_name: c.name.clone(),
                        file: passport_rel.to_string(),
                        line: 0,
                        kind: "dep_missing".to_string(),
                        item: (*dep).to_string(),
                        message: format!("зависимость `{dep}` есть в Cargo.toml, но отсутствует в CRATE.md"),
                    },
                );
            }
        }
        for (dep, line) in &doc_deps {
            if !actual_deps.contains(dep) {
                insert_viol(
                    viol_map,
                    PassportViolation {
                        key: format!("{}:dep_extra:{dep}", c.name),
                        crate_name: c.name.clone(),
                        file: passport_rel.to_string(),
                        line: *line,
                        kind: "dep_extra".to_string(),
                        item: (*dep).to_string(),
                        message: format!("зависимость `{dep}` указана в CRATE.md, но её нет в Cargo.toml"),
                    },
                );
            } else if let (Some((from_r, from_l)), Some((to_r, to_l))) =
                (layer_ranks.get(&c.name), layer_ranks.get(*dep))
            {
                if to_r > from_r {
                    insert_viol(
                        viol_map,
                        PassportViolation {
                            key: format!("{}:dep_layer_up:{dep}", c.name),
                            crate_name: c.name.clone(),
                            file: passport_rel.to_string(),
                            line: *line,
                            kind: "dep_layer_up".to_string(),
                            item: (*dep).to_string(),
                            message: format!(
                                "зависимость `{dep}` [{to_r}:{to_l}] выше слоя `{}` [{from_r}:{from_l}] в layers.toml",
                                c.name
                            ),
                        },
                    );
                }
            }
        }
    }

    if parsed.has_dependents_line {
        let empty = BTreeSet::new();
        let rev_actual = actual_rev.get(c.name.as_str()).unwrap_or(&empty);
        let doc_rev: BTreeMap<&str, usize> = parsed
            .dependents
            .iter()
            .map(|(ln, d)| (d.as_str(), *ln))
            .collect();
        for dep in rev_actual {
            if !doc_rev.contains_key(dep.as_str()) {
                insert_viol(
                    viol_map,
                    PassportViolation {
                        key: format!("{}:rev_dep_missing:{dep}", c.name),
                        crate_name: c.name.clone(),
                        file: passport_rel.to_string(),
                        line: 0,
                        kind: "rev_dep_missing".to_string(),
                        item: dep.clone(),
                        message: format!("крейт `{dep}` зависит от `{}`, но отсутствует в `От него зависят:`", c.name),
                    },
                );
            }
        }
        for (dep, line) in &doc_rev {
            if !rev_actual.contains(*dep) {
                insert_viol(
                    viol_map,
                    PassportViolation {
                        key: format!("{}:rev_dep_extra:{dep}", c.name),
                        crate_name: c.name.clone(),
                        file: passport_rel.to_string(),
                        line: *line,
                        kind: "rev_dep_extra".to_string(),
                        item: (*dep).to_string(),
                        message: format!("крейт `{dep}` больше не зависит от `{}`, но указан в `От него зависят:`", c.name),
                    },
                );
            }
        }
    }
}

fn resolve_symbol_target(
    cur_crate: &str,
    target: &str,
    crate_hint: Option<&str>,
    ident_to_crate: &HashMap<String, String>,
) -> (String, String) {
    if let Some((first, rest)) = target.split_once("::") {
        if let Some(other) = ident_to_crate.get(first) {
            return (other.clone(), rest.to_string());
        }
    }
    if let Some(hint) = crate_hint {
        if let Some(other) = ident_to_crate.get(hint) {
            return (other.clone(), target.to_string());
        }
    }
    (cur_crate.to_string(), target.to_string())
}

#[allow(clippy::too_many_arguments)]
fn symbol_exists(
    repo_root: &Path,
    target_crate: &str,
    rel_sym: &str,
    crate_by_name: &HashMap<&str, &CrateInfo>,
    files_by_crate: &HashMap<String, Vec<String>>,
    sym_indices: &mut HashMap<String, CrateSymbolIndex>,
    staged: bool,
    diverged: &HashSet<String>,
) -> bool {
    let Some(idx) = sym_indices.get_mut(target_crate) else {
        return false;
    };
    if idx.has_in_api(rel_sym) {
        return true;
    }
    if !idx.code_loaded {
        let rel_root = crate_by_name.get(target_crate).map(|c| c.rel_root.as_str()).unwrap_or("");
        let files = files_by_crate.get(target_crate).map(Vec::as_slice).unwrap_or(&[]);
        idx.load_code(repo_root, rel_root, files, staged, diverged);
    }
    idx.has_in_code(rel_sym)
}

fn load_layer_ranks(
    repo_root: &Path,
    layers_file: &str,
    staged: bool,
    diverged: &HashSet<String>,
) -> HashMap<String, (usize, String)> {
    let mut out = HashMap::new();
    let rel = layers_file.trim().trim_start_matches("./");
    if rel.is_empty() {
        return out;
    }
    let Some(text) = read_repo_file(repo_root, rel, staged, diverged) else {
        return out;
    };
    let Ok(cfg) = toml::from_str::<LayersConfig>(&text) else {
        return out;
    };
    for (rank, layer) in cfg.layers.iter().enumerate() {
        for c in &layer.crates {
            out.insert(c.clone(), (rank, layer.name.clone()));
        }
    }
    out
}

fn collect_rs_files(
    repo_root: &Path,
    staged: bool,
    cached_files: &HashSet<String>,
) -> Vec<String> {
    if staged {
        let mut files: Vec<String> = cached_files
            .iter()
            .filter(|r| r.ends_with(".rs") && !r.split('/').any(|s| matches!(s, "target" | ".git" | "node_modules")))
            .cloned()
            .collect();
        files.sort();
        return files;
    }
    let policy = RepoPolicy::load(repo_root);
    let mut files: Vec<String> = walk_kept(repo_root, &policy, |p| {
        p.is_file() && p.extension().is_some_and(|e| e == "rs")
    })
    .into_iter()
    .filter_map(|p| p.strip_prefix(repo_root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
    .collect();
    files.sort();
    files.dedup();
    files
}

fn repo_path_exists(
    repo_root: &Path,
    rel: &str,
    staged: bool,
    cached_files: &HashSet<String>,
) -> bool {
    if staged {
        if cached_files.contains(rel) {
            return true;
        }
        let dir_prefix = format!("{rel}/");
        return cached_files.iter().any(|f| f.starts_with(&dir_prefix));
    }
    repo_root.join(rel).exists()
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

fn insert_viol(map: &mut BTreeMap<String, PassportViolation>, v: PassportViolation) {
    map.entry(v.key.clone()).or_insert(v);
}
