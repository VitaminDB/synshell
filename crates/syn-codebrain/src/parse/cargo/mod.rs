use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrateInfo {
    pub name: String,
    pub rel_root: String,
    pub workspace_deps: Vec<String>,
}

pub fn discover_crates(repo_root: &Path) -> Vec<CrateInfo> {
    let mut manifests = Vec::new();
    let policy = RepoPolicy::load(repo_root);
    let workspaces = walk_kept(repo_root, &policy, |p| p.is_file() && p.file_name().is_some_and(|n| n == "Cargo.toml"));
    for ws_toml in workspaces {
        add_workspace(&ws_toml, &mut manifests);
    }
    manifests.sort();
    manifests.dedup();

    let mut raw: Vec<(String, String, Vec<String>)> = Vec::new();
    for mpath in &manifests {
        let Ok(text) = std::fs::read_to_string(mpath) else { continue };
        let dir = mpath.parent().unwrap_or(repo_root);
        let rel = dir
            .strip_prefix(repo_root)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(entry) = parse_manifest(&text, rel) {
            raw.push(entry);
        }
    }
    finalize_crates(raw)
}

pub fn discover_crates_staged(repo_root: &Path) -> Option<Vec<CrateInfo>> {
    let root_toml = git_show_index(repo_root, "Cargo.toml")?;
    let doc = toml::from_str::<toml::Value>(&root_toml).ok()?;
    let mut manifest_rels = BTreeSet::new();
    if let Some(members) = doc.get("workspace").and_then(|w| w.get("members")).and_then(|m| m.as_array()) {
        for pat in members.iter().filter_map(|v| v.as_str()) {
            if !pat.contains('*') {
                manifest_rels.insert(format!("{pat}/Cargo.toml"));
            } else {
                let prefix = pat.trim_end_matches("/*").trim_end_matches('*');
                let glob = format!("{prefix}/*/Cargo.toml");
                for rel in git_lines(repo_root, &["ls-files", "--cached", "--", &glob]) {
                    manifest_rels.insert(rel);
                }
            }
        }
    }
    if doc.get("package").is_some() {
        manifest_rels.insert("Cargo.toml".to_string());
    }
    if manifest_rels.is_empty() {
        return None;
    }
    let mut raw = Vec::new();
    for m_rel in manifest_rels {
        let Some(text) = git_show_index(repo_root, &m_rel) else { continue };
        let rel_root = m_rel.strip_suffix("/Cargo.toml").unwrap_or("").to_string();
        if let Some(entry) = parse_manifest(&text, rel_root) {
            raw.push(entry);
        }
    }
    Some(finalize_crates(raw))
}

fn parse_manifest(text: &str, rel_root: String) -> Option<(String, String, Vec<String>)> {
    let doc = toml::from_str::<toml::Value>(text).ok()?;
    let name = doc.get("package")?.get("name")?.as_str()?.to_string();
    let mut deps = Vec::new();
    collect_dep_sections(&doc, &mut deps);
    if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
        for cfg_val in targets.values() {
            collect_dep_sections(cfg_val, &mut deps);
        }
    }
    Some((name, rel_root, deps))
}

fn collect_dep_sections(doc: &toml::Value, deps: &mut Vec<String>) {
    for section in ["dependencies", "build-dependencies"] {
        if let Some(tbl) = doc.get(section).and_then(|d| d.as_table()) {
            for (dep_key, dep_val) in tbl {
                let pkg = dep_val
                    .as_table()
                    .and_then(|t| t.get("package"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(dep_key);
                deps.push(pkg.to_string());
            }
        }
    }
}

fn finalize_crates(raw: Vec<(String, String, Vec<String>)>) -> Vec<CrateInfo> {
    let known_names: BTreeSet<String> = raw.iter().map(|(n, _, _)| n.clone()).collect();
    let mut out = Vec::with_capacity(raw.len());
    for (name, rel_root, deps) in raw {
        let mut ws_deps: Vec<String> = deps
            .into_iter()
            .filter(|d| known_names.contains(d) && d != &name)
            .collect();
        ws_deps.sort();
        ws_deps.dedup();
        out.push(CrateInfo { name, rel_root, workspace_deps: ws_deps });
    }
    out.sort_by(|a, b| b.rel_root.len().cmp(&a.rel_root.len()).then(a.name.cmp(&b.name)));
    out
}

pub fn resolve_crate_for_file<'a>(rel_path: &str, crates: &'a [CrateInfo]) -> (&'a str, &'a str) {
    for c in crates {
        if c.rel_root.is_empty() {
            continue;
        }
        if rel_path == c.rel_root || rel_path.starts_with(&format!("{}/", c.rel_root)) {
            return (&c.name, &c.rel_root);
        }
    }
    if let Some(root) = crates.iter().find(|c| c.rel_root.is_empty()) {
        return (&root.name, "");
    }
    ("root", "")
}

pub fn crate_dep_map(crates: &[CrateInfo]) -> BTreeMap<String, Vec<String>> {
    crates
        .iter()
        .map(|c| (c.name.clone(), c.workspace_deps.clone()))
        .collect()
}

pub fn discover_external_deps(repo_root: &Path) -> BTreeMap<String, Vec<String>> {
    let crates = discover_crates(repo_root);
    let known: BTreeSet<String> = crates.iter().map(|c| c.name.clone()).collect();
    let empty = toml::map::Map::new();
    let mut by_ext: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in &crates {
        let mpath = if c.rel_root.is_empty() {
            repo_root.join("Cargo.toml")
        } else {
            repo_root.join(&c.rel_root).join("Cargo.toml")
        };
        let Ok(text) = std::fs::read_to_string(&mpath) else { continue };
        let Ok(doc) = toml::from_str::<toml::Value>(&text) else { continue };
        let ws_root = nearest_workspace(repo_root, &mpath);
        let ws_deps = ws_root
            .get("workspace")
            .and_then(|w| w.get("dependencies"))
            .and_then(|d| d.as_table())
            .unwrap_or(&empty);
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            let Some(tbl) = doc.get(section).and_then(|d| d.as_table()) else {
                continue;
            };
            for (dep_key, dep_val) in tbl {
                let inherited = dep_val.as_table().and_then(|t| t.get("workspace")).and_then(|v| v.as_bool()) == Some(true);
                let resolved = if inherited { ws_deps.get(dep_key).unwrap_or(dep_val) } else { dep_val };
                let is_path = resolved.as_table().is_some_and(|t| t.contains_key("path"));
                if is_path {
                    continue;
                }
                let pkg = dep_val
                    .as_table()
                    .and_then(|t| t.get("package"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(dep_key);
                if known.contains(pkg) {
                    continue;
                }
                by_ext.entry(pkg.to_string()).or_default().insert(c.name.clone());
            }
        }
    }
    by_ext
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect()
}

fn nearest_workspace(repo_root: &Path, manifest: &Path) -> toml::Value {
    let mut dir = manifest.parent();
    while let Some(d) = dir {
        let doc = std::fs::read_to_string(d.join("Cargo.toml")).ok().and_then(|t| toml::from_str::<toml::Value>(&t).ok());
        if let Some(doc) = doc.filter(|v| v.get("workspace").is_some()) {
            return doc;
        }
        if d == repo_root {
            break;
        }
        dir = d.parent();
    }
    toml::Value::Table(Default::default())
}

fn add_workspace(toml_path: &Path, manifests: &mut Vec<PathBuf>) {
    let Some(dir) = toml_path.parent() else { return };
    let Ok(text) = std::fs::read_to_string(toml_path) else { return };
    let Ok(doc) = toml::from_str::<toml::Value>(&text) else { return };
    let Some(ws) = doc.get("workspace") else { return };
    if let Some(members) = ws.get("members").and_then(|m| m.as_array()) {
        for s in members.iter().filter_map(|m| m.as_str()) {
            expand_member(dir, s, manifests);
        }
    }
    if doc.get("package").is_some() {
        manifests.push(toml_path.to_path_buf());
    }
}

fn expand_member(repo_root: &Path, pattern: &str, out: &mut Vec<PathBuf>) {
    if !pattern.contains('*') {
        let p = repo_root.join(pattern).join("Cargo.toml");
        if p.is_file() {
            out.push(p);
        }
        return;
    }
    let prefix = pattern.trim_end_matches("/*").trim_end_matches('*');
    let dir = repo_root.join(prefix);
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path().join("Cargo.toml");
        if p.is_file() {
            out.push(p);
        }
    }
}
