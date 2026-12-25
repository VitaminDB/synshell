use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::{home_dir, RepoPolicy};
use crate::index::walk_kept;
use crate::parse::cargo::{discover_crates, discover_crates_staged, resolve_crate_for_file, CrateInfo};
use crate::query::unused_deps::scan::collect_used_crates;

#[derive(Debug, Clone, Default)]
pub struct UnusedDepsCheckOptions {
    pub staged: bool,
    pub crate_filter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnusedDepViolation {
    pub key: String,
    pub crate_name: String,
    pub manifest: String,
    pub section: String,
    pub dep: String,
    pub package: String,
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnusedDepsCheckReport {
    pub staged: bool,
    pub crates_total: usize,
    pub deps_checked: usize,
    pub passed: bool,
    pub violations: Vec<UnusedDepViolation>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone)]
pub(crate) struct DeclaredDep {
    pub section: &'static str,
    pub key: String,
    pub package: String,
    pub ident: String,
    pub optional: bool,
    pub forwarded_feature: bool,
    pub rel_path: Option<String>,
}

pub(crate) struct ParsedManifest {
    pub lib_name: Option<String>,
    pub build_script: Option<String>,
    pub deps: Vec<DeclaredDep>,
}

pub fn unused_deps_check(repo_root: &Path, opts: &UnusedDepsCheckOptions) -> Result<UnusedDepsCheckReport> {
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

    let mut manifests: HashMap<String, (String, ParsedManifest)> = HashMap::new();
    let mut pkg_to_lib: HashMap<String, String> = HashMap::new();

    for c in &crates {
        let rel_manifest = if c.rel_root.is_empty() {
            "Cargo.toml".to_string()
        } else {
            format!("{}/Cargo.toml", c.rel_root)
        };
        let Some(text) = read_repo_file(repo_root, &rel_manifest, opts.staged, &diverged) else {
            continue;
        };
        let Some(parsed) = parse_crate_manifest(&text) else {
            continue;
        };
        if let Some(lib) = &parsed.lib_name {
            pkg_to_lib.insert(c.name.clone(), lib.clone());
        }
        manifests.insert(c.name.clone(), (rel_manifest, parsed));
    }

    let rs_files = collect_rs_files(repo_root, opts.staged);
    let mut files_by_crate: HashMap<String, Vec<String>> = HashMap::new();
    for rel in rs_files {
        let (cname, _) = resolve_crate_for_file(&rel, &crates);
        files_by_crate.entry(cname.to_string()).or_default().push(rel);
    }

    let mut lock_versions: Option<HashMap<String, Vec<String>>> = None;
    let mut ext_lib_cache: HashMap<String, Option<String>> = HashMap::new();

    let mut deps_checked = 0usize;
    let mut violations = Vec::new();
    let mut sorted_crates: Vec<&CrateInfo> = crates.iter().collect();
    sorted_crates.sort_by(|a, b| a.name.cmp(&b.name));

    for c in sorted_crates {
        if let Some(filter) = opts.crate_filter.as_deref() {
            if c.name != filter {
                continue;
            }
        }
        let Some((manifest_rel, parsed)) = manifests.get(&c.name) else {
            continue;
        };
        if parsed.deps.is_empty() {
            continue;
        }
        let build_rel = parsed.build_script.as_deref().map(|b| {
            if c.rel_root.is_empty() {
                b.to_string()
            } else {
                format!("{}/{b}", c.rel_root)
            }
        });
        let crate_files = files_by_crate.get(&c.name).map(Vec::as_slice).unwrap_or(&[]);
        let mut code_used = HashSet::new();
        let mut build_used = HashSet::new();

        for rel in crate_files {
            let Some(src) = read_repo_file(repo_root, rel, opts.staged, &diverged) else {
                continue;
            };
            if build_rel.as_deref() == Some(rel.as_str()) {
                collect_used_crates(&src, &mut build_used);
            } else {
                collect_used_crates(&src, &mut code_used);
            }
        }

        let crate_dir = if c.rel_root.is_empty() {
            repo_root.to_path_buf()
        } else {
            repo_root.join(&c.rel_root)
        };

        for dep in &parsed.deps {
            deps_checked += 1;
            if dep.forwarded_feature {
                continue;
            }
            let used_set = if dep.section == "build-dependencies" {
                &build_used
            } else {
                &code_used
            };
            if used_set.contains(&dep.ident) {
                continue;
            }
            if dep.key == dep.package {
                if let Some(lib_name) = pkg_to_lib.get(&dep.package) {
                    if used_set.contains(&lib_name.replace('-', "_")) {
                        continue;
                    }
                }
                if let Some(rel_path) = &dep.rel_path {
                    if let Some(lib_ident) = read_lib_ident(&crate_dir.join(rel_path).join("Cargo.toml")) {
                        if used_set.contains(&lib_ident) {
                            continue;
                        }
                    }
                }
                if !manifests.contains_key(&dep.package) && dep.rel_path.is_none() {
                    let versions = lock_versions.get_or_insert_with(|| load_lock_versions(repo_root));
                    let resolved = ext_lib_cache
                        .entry(dep.package.clone())
                        .or_insert_with(|| resolve_external_lib_ident(&dep.package, versions));
                    if let Some(lib_ident) = resolved {
                        if used_set.contains(lib_ident) {
                            continue;
                        }
                    }
                }
            }
            violations.push(UnusedDepViolation {
                key: format!("{}:{}:{}", c.name, dep.section, dep.key),
                crate_name: c.name.clone(),
                manifest: manifest_rel.clone(),
                section: dep.section.to_string(),
                dep: dep.key.clone(),
                package: dep.package.clone(),
                optional: dep.optional,
            });
        }
    }

    violations.sort_by(|a, b| a.key.cmp(&b.key));
    let passed = violations.is_empty();
    Ok(UnusedDepsCheckReport {
        staged: opts.staged,
        crates_total: crates.len(),
        deps_checked,
        passed,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

pub(crate) fn parse_crate_manifest(text: &str) -> Option<ParsedManifest> {
    let doc = toml::from_str::<toml::Value>(text).ok()?;
    doc.get("package")?;
    let lib_name = doc
        .get("lib")
        .and_then(|l| l.get("name"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let build_script = match doc.get("package").and_then(|p| p.get("build")) {
        Some(toml::Value::Boolean(false)) => None,
        Some(toml::Value::String(s)) => Some(s.trim_start_matches("./").to_string()),
        _ => Some("build.rs".to_string()),
    };

    let forwarded = collect_forwarded_feature_deps(&doc);
    let mut by_key: BTreeMap<(&'static str, String), DeclaredDep> = BTreeMap::new();
    collect_section_deps(&doc, &forwarded, &mut by_key);
    if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
        for cfg_val in targets.values() {
            collect_section_deps(cfg_val, &forwarded, &mut by_key);
        }
    }
    Some(ParsedManifest {
        lib_name,
        build_script,
        deps: by_key.into_values().collect(),
    })
}

fn collect_forwarded_feature_deps(doc: &toml::Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(feats) = doc.get("features").and_then(|f| f.as_table()) else {
        return out;
    };
    for val in feats.values() {
        let Some(arr) = val.as_array() else { continue };
        for entry in arr.iter().filter_map(|v| v.as_str()) {
            if let Some((lhs, _)) = entry.split_once('/') {
                let dep = lhs.trim_start_matches("dep:").trim_end_matches('?').trim();
                if !dep.is_empty() {
                    out.insert(dep.to_string());
                }
            }
        }
    }
    out
}

fn collect_section_deps(
    doc: &toml::Value,
    forwarded: &BTreeSet<String>,
    out: &mut BTreeMap<(&'static str, String), DeclaredDep>,
) {
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(tbl) = doc.get(section).and_then(|d| d.as_table()) else {
            continue;
        };
        for (dep_key, dep_val) in tbl {
            let tbl_val = dep_val.as_table();
            let package = tbl_val
                .and_then(|t| t.get("package"))
                .and_then(|v| v.as_str())
                .unwrap_or(dep_key)
                .to_string();
            let optional = tbl_val
                .and_then(|t| t.get("optional"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rel_path = tbl_val
                .and_then(|t| t.get("path"))
                .and_then(|v| v.as_str())
                .map(String::from);
            let ident = dep_key.replace('-', "_");
            let forwarded_feature = forwarded.contains(dep_key);
            out.entry((section, dep_key.clone())).or_insert(DeclaredDep {
                section,
                key: dep_key.clone(),
                package,
                ident,
                optional,
                forwarded_feature,
                rel_path,
            });
        }
    }
}

fn load_lock_versions(repo_root: &Path) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(text) = std::fs::read_to_string(repo_root.join("Cargo.lock")) else {
        return out;
    };
    let mut cur_name: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t == "[[package]]" {
            cur_name = None;
        } else if let Some(rest) = t.strip_prefix("name = \"") {
            if let Some(name) = rest.strip_suffix('"') {
                cur_name = Some(name.to_string());
            }
        } else if let Some(rest) = t.strip_prefix("version = \"") {
            if let (Some(name), Some(ver)) = (cur_name.as_ref(), rest.strip_suffix('"')) {
                out.entry(name.clone()).or_default().push(ver.to_string());
            }
        }
    }
    out
}

fn resolve_external_lib_ident(
    pkg: &str,
    lock_versions: &HashMap<String, Vec<String>>,
) -> Option<String> {
    let cargo_dir = home_dir().join(".cargo");
    let reg_src = cargo_dir.join("registry/src");
    if let Ok(indices) = std::fs::read_dir(&reg_src) {
        let index_dirs: Vec<PathBuf> = indices.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        if let Some(versions) = lock_versions.get(pkg) {
            for ver in versions {
                let folder = format!("{pkg}-{ver}");
                for idx in &index_dirs {
                    let manifest = idx.join(&folder).join("Cargo.toml");
                    if manifest.is_file() {
                        if let Some(ident) = read_lib_ident(&manifest) {
                            return Some(ident);
                        }
                    }
                }
            }
        }
        let prefix = format!("{pkg}-");
        for idx in &index_dirs {
            let Ok(entries) = std::fs::read_dir(idx) else { continue };
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let s = fname.to_string_lossy();
                if let Some(rest) = s.strip_prefix(&prefix) {
                    if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                        let manifest = entry.path().join("Cargo.toml");
                        if let Some(ident) = read_lib_ident(&manifest) {
                            return Some(ident);
                        }
                    }
                }
            }
        }
    }
    None
}

fn read_lib_ident(manifest_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest_path).ok()?;
    let doc = toml::from_str::<toml::Value>(&text).ok()?;
    let name = doc.get("lib")?.get("name")?.as_str()?;
    Some(name.replace('-', "_"))
}

fn collect_rs_files(repo_root: &Path, staged: bool) -> Vec<String> {
    if staged {
        let mut files: Vec<String> = git_lines(repo_root, &["ls-files", "--cached", "--", "*.rs"])
            .into_iter()
            .filter(|r| !is_excluded_path(r))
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
    .collect();
    files.sort();
    files.dedup();
    files
}

fn is_excluded_path(rel: &str) -> bool {
    rel.split('/').any(|s| matches!(s, "target" | ".git" | "node_modules"))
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
