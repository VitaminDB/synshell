#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::audit::git_lines;
use crate::index::file_stamp;
use crate::parse::cargo::{resolve_crate_for_file, CrateInfo};
use crate::parse::rust::parse_rust;
use crate::parse::{is_test_path, module_path_from_rel, ItemKind, Visibility};
use crate::store::Store;

#[derive(Debug, Clone, Default)]
pub struct ApiSnapshotOptions {
    pub dir: String,
    pub crates: Vec<String>,
    pub staged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrateSnapshotStat {
    #[serde(rename = "crate")]
    pub crate_name: String,
    pub items: usize,
    pub updated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiSnapshotReport {
    pub dir: String,
    pub crates_total: usize,
    pub updated: usize,
    pub removed: usize,
    pub items_total: usize,
    pub crates: Vec<CrateSnapshotStat>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Default)]
pub struct ApiCheckOptions {
    pub dir: String,
    pub crates: Vec<String>,
    pub files: Vec<String>,
    pub staged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrateApiDiff {
    #[serde(rename = "crate")]
    pub crate_name: String,
    pub missing_snapshot: bool,
    pub extra_snapshot: bool,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCheckReport {
    pub dir: String,
    pub staged: bool,
    pub crates_checked: usize,
    pub passed: bool,
    pub diffs: Vec<CrateApiDiff>,
    pub elapsed_ms: u128,
}

pub fn api_snapshot(repo_root: &Path, store: &Store, opts: &ApiSnapshotOptions) -> Result<ApiSnapshotReport> {
    let started = Instant::now();
    let rel_dir = normalize_dir(&opts.dir);
    let abs_dir = resolve_dir(repo_root, &rel_dir);
    let crates = load_workspace_crates(repo_root, store, opts.staged)?;
    let selected = select_crates(&crates, &opts.crates)?;
    std::fs::create_dir_all(&abs_dir)?;

    let mut stats = Vec::with_capacity(selected.len());
    let mut updated = 0;
    let mut items_total = 0;
    for c in &selected {
        let lines = collect_crate_api_lines(repo_root, store, c, opts.staged)?;
        let text = render_lines(&lines);
        let path = abs_dir.join(format!("{}.txt", c.name));
        let prev = std::fs::read_to_string(&path).ok();
        let changed = prev.as_deref() != Some(text.as_str());
        if changed {
            std::fs::write(&path, text)?;
            updated += 1;
        }
        items_total += lines.len();
        stats.push(CrateSnapshotStat { crate_name: c.name.clone(), items: lines.len(), updated: changed });
    }

    let mut removed = 0;
    if opts.crates.is_empty() {
        let known: HashSet<&str> = crates.iter().map(|c| c.name.as_str()).collect();
        if let Ok(rd) = std::fs::read_dir(&abs_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) != Some("txt") {
                    continue;
                }
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if !known.contains(stem) && std::fs::remove_file(&p).is_ok() {
                        removed += 1;
                    }
                }
            }
        }
    }

    Ok(ApiSnapshotReport {
        dir: rel_dir,
        crates_total: selected.len(),
        updated,
        removed,
        items_total,
        crates: stats,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

pub fn api_check(repo_root: &Path, store: &Store, opts: &ApiCheckOptions) -> Result<ApiCheckReport> {
    let started = Instant::now();
    let rel_dir = normalize_dir(&opts.dir);
    let abs_dir = resolve_dir(repo_root, &rel_dir);
    let crates = load_workspace_crates(repo_root, store, opts.staged)?;
    let by_name: BTreeMap<&str, &CrateInfo> = crates.iter().map(|c| (c.name.as_str(), c)).collect();

    let mut diffs = Vec::new();
    let selected: Vec<&CrateInfo> = if !opts.crates.is_empty() {
        select_crates(&crates, &opts.crates)?
    } else if !opts.files.is_empty() || opts.staged {
        let files = if !opts.files.is_empty() {
            opts.files.clone()
        } else {
            git_lines(repo_root, &["diff", "--cached", "--name-only"])
        };
        let (touched, extra) = crates_touched_by_files(repo_root, &crates, &by_name, &files, &rel_dir, opts.staged);
        for name in extra {
            diffs.push(CrateApiDiff {
                crate_name: name,
                missing_snapshot: false,
                extra_snapshot: true,
                added: Vec::new(),
                removed: Vec::new(),
            });
        }
        touched.into_iter().filter_map(|n| by_name.get(n.as_str()).copied()).collect()
    } else {
        crates.iter().collect()
    };

    for c in &selected {
        let actual = collect_crate_api_lines(repo_root, store, c, opts.staged)?;
        let expected_text = read_snapshot(repo_root, &abs_dir, &rel_dir, &c.name, opts.staged);
        let Some(text) = expected_text else {
            diffs.push(CrateApiDiff {
                crate_name: c.name.clone(),
                missing_snapshot: true,
                extra_snapshot: false,
                added: actual.into_iter().collect(),
                removed: Vec::new(),
            });
            continue;
        };
        let expected: BTreeSet<String> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(String::from).collect();
        let added: Vec<String> = actual.difference(&expected).cloned().collect();
        let removed: Vec<String> = expected.difference(&actual).cloned().collect();
        if !added.is_empty() || !removed.is_empty() {
            diffs.push(CrateApiDiff {
                crate_name: c.name.clone(),
                missing_snapshot: false,
                extra_snapshot: false,
                added,
                removed,
            });
        }
    }

    diffs.sort_by(|a, b| a.crate_name.cmp(&b.crate_name));
    let passed = diffs.is_empty();
    Ok(ApiCheckReport {
        dir: rel_dir,
        staged: opts.staged,
        crates_checked: selected.len(),
        passed,
        diffs,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn select_crates<'a>(crates: &'a [CrateInfo], filter: &[String]) -> Result<Vec<&'a CrateInfo>> {
    if filter.is_empty() {
        return Ok(crates.iter().collect());
    }
    let by_name: BTreeMap<&str, &CrateInfo> = crates.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut out = Vec::with_capacity(filter.len());
    for name in filter {
        let Some(&c) = by_name.get(name.as_str()) else {
            bail!("неизвестный крейт `{name}`");
        };
        out.push(c);
    }
    Ok(out)
}

fn crates_touched_by_files(
    repo_root: &Path,
    crates: &[CrateInfo],
    by_name: &BTreeMap<&str, &CrateInfo>,
    files: &[String],
    rel_dir: &str,
    staged: bool,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut touched = BTreeSet::new();
    let mut extra = BTreeSet::new();
    let mut check_manifest_sync = false;
    let snap_prefix = format!("{rel_dir}/");
    let mut ordered: Vec<CrateInfo> = crates.to_vec();
    ordered.sort_by(|a, b| b.rel_root.len().cmp(&a.rel_root.len()).then(a.name.cmp(&b.name)));

    for f in files {
        let rel = f.trim().trim_start_matches("./");
        if rel.is_empty() {
            continue;
        }
        if rel == "Cargo.toml" {
            check_manifest_sync = true;
            continue;
        }
        if let Some(rest) = rel.strip_prefix(&snap_prefix) {
            if let Some(stem) = rest.strip_suffix(".txt") {
                if !stem.contains('/') {
                    if by_name.contains_key(stem) {
                        touched.insert(stem.to_string());
                    } else if snapshot_exists(repo_root, rel_dir, stem, staged) {
                        extra.insert(stem.to_string());
                    }
                    continue;
                }
            }
        }
        let is_crate_toml = rel.ends_with("/Cargo.toml");
        let is_rs = rel.ends_with(".rs") && !is_test_path(rel) && !is_non_api_rs_path(rel);
        if is_rs || is_crate_toml {
            let (crate_name, _) = resolve_crate_for_file(rel, &ordered);
            if by_name.contains_key(crate_name) {
                touched.insert(crate_name.to_string());
            }
        }
    }

    if check_manifest_sync {
        for c in crates {
            if !snapshot_exists(repo_root, rel_dir, &c.name, staged) {
                touched.insert(c.name.clone());
            }
        }
        for stem in list_snapshots(repo_root, rel_dir, staged) {
            if !by_name.contains_key(stem.as_str()) {
                extra.insert(stem);
            }
        }
    }
    (touched, extra)
}

fn collect_crate_api_lines(repo_root: &Path, store: &Store, c: &CrateInfo, staged: bool) -> Result<BTreeSet<String>> {
    let stamps = store.file_stamps_for_crate(&c.name)?;
    let (skip_store, overrides) = crate_file_overrides(repo_root, c, &stamps, staged);
    let mut lines = BTreeSet::new();
    for it in store.items_by_crate(&c.name, true)? {
        if skip_store.contains(&it.file_path) || overrides.contains(&it.file_path) {
            continue;
        }
        if is_api_item(&it.file_path, it.kind, it.visibility, it.is_test, it.impl_trait.as_deref()) {
            lines.insert(format_api_line(&it.qualified_name, it.kind, &it.signature));
        }
    }
    for rel in &overrides {
        let src = if staged {
            git_show_index(repo_root, rel)
        } else {
            std::fs::read_to_string(repo_root.join(rel)).ok()
        };
        let Some(src) = src else { continue };
        let mod_path = module_path_from_rel(&c.name, &c.rel_root, rel);
        for it in parse_rust(rel, &c.name, &mod_path, &src) {
            if is_api_item(&it.file_path, it.kind, it.visibility, it.is_test, it.impl_trait.as_deref()) {
                lines.insert(format_api_line(&it.qualified_name, it.kind, &it.signature));
            }
        }
    }
    Ok(lines)
}

fn crate_file_overrides(
    repo_root: &Path,
    c: &CrateInfo,
    stamps: &std::collections::HashMap<String, (i64, i64)>,
    staged: bool,
) -> (HashSet<String>, HashSet<String>) {
    let src_scope = if c.rel_root.is_empty() { "src".to_string() } else { format!("{}/src", c.rel_root) };
    let mut skip_store = HashSet::new();
    let mut overrides = HashSet::new();
    if staged {
        let indexed: HashSet<String> = git_lines(repo_root, &["ls-files", "--cached", "--", &src_scope])
            .into_iter()
            .filter(|rel| rel.ends_with(".rs") && !is_test_path(rel) && !is_non_api_rs_path(rel))
            .collect();
        let diverged: HashSet<String> = git_lines(repo_root, &["diff", "--name-only", "--", &src_scope]).into_iter().collect();
        for old in stamps.keys() {
            if !indexed.contains(old) {
                skip_store.insert(old.clone());
            }
        }
        for rel in &indexed {
            let fresh = !diverged.contains(rel)
                && stamps.get(rel).is_some_and(|st| file_stamp(&repo_root.join(rel)) == Some(*st));
            if !fresh {
                overrides.insert(rel.clone());
            }
        }
    } else {
        let mut live = HashSet::new();
        walk_rs_files(repo_root, &repo_root.join(&src_scope), &mut live);
        for old in stamps.keys() {
            if !live.contains(old) {
                skip_store.insert(old.clone());
            }
        }
        for rel in &live {
            let fresh = stamps.get(rel).is_some_and(|st| file_stamp(&repo_root.join(rel)) == Some(*st));
            if !fresh {
                overrides.insert(rel.clone());
            }
        }
    }
    (skip_store, overrides)
}

fn walk_rs_files(repo_root: &Path, dir: &Path, out: &mut HashSet<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if entry.file_name().to_str() == Some("tests") {
                continue;
            }
            walk_rs_files(repo_root, &path, out);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
            if let Ok(rel) = path.strip_prefix(repo_root) {
                let s = rel.to_string_lossy().into_owned();
                if !is_test_path(&s) && !is_non_api_rs_path(&s) {
                    out.insert(s);
                }
            }
        }
    }
}

fn load_workspace_crates(repo_root: &Path, store: &Store, staged: bool) -> Result<Vec<CrateInfo>> {
    if staged {
        let staged_tomls = git_lines(repo_root, &["diff", "--cached", "--name-only", "--", "Cargo.toml", "*Cargo.toml"]);
        if !staged_tomls.is_empty() {
            if let Some(from_idx) = crates_from_git_index(repo_root) {
                return Ok(from_idx);
            }
        }
    }
    store.load_crates()
}

fn crates_from_git_index(repo_root: &Path) -> Option<Vec<CrateInfo>> {
    let root_toml = git_show_index(repo_root, "Cargo.toml")?;
    let doc = toml::from_str::<toml::Value>(&root_toml).ok()?;
    let members = doc.get("workspace").and_then(|w| w.get("members")).and_then(|m| m.as_array())?;
    let mut out = Vec::new();
    for m in members.iter().filter_map(|v| v.as_str()) {
        if m.contains('*') {
            return None;
        }
        let m_toml = format!("{m}/Cargo.toml");
        let text = git_show_index(repo_root, &m_toml)?;
        let mdoc = toml::from_str::<toml::Value>(&text).ok()?;
        let name = mdoc.get("package")?.get("name")?.as_str()?.to_string();
        out.push(CrateInfo { name, rel_root: m.to_string(), workspace_deps: Vec::new() });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Some(out)
}

fn read_snapshot(repo_root: &Path, abs_dir: &Path, rel_dir: &str, crate_name: &str, staged: bool) -> Option<String> {
    if staged {
        git_show_index(repo_root, &format!("{rel_dir}/{crate_name}.txt"))
    } else {
        std::fs::read_to_string(abs_dir.join(format!("{crate_name}.txt"))).ok()
    }
}

fn snapshot_exists(repo_root: &Path, rel_dir: &str, crate_name: &str, staged: bool) -> bool {
    if staged {
        Command::new("git")
            .current_dir(repo_root)
            .args(["cat-file", "-e", &format!(":{rel_dir}/{crate_name}.txt")])
            .output()
            .is_ok_and(|o| o.status.success())
    } else {
        resolve_dir(repo_root, rel_dir).join(format!("{crate_name}.txt")).is_file()
    }
}

fn list_snapshots(repo_root: &Path, rel_dir: &str, staged: bool) -> Vec<String> {
    if staged {
        let prefix = format!("{rel_dir}/");
        git_lines(repo_root, &["ls-files", "--cached", "--", &format!("{rel_dir}/*.txt")])
            .into_iter()
            .filter_map(|p| p.strip_prefix(&prefix)?.strip_suffix(".txt").filter(|s| !s.contains('/')).map(String::from))
            .collect()
    } else {
        let Ok(rd) = std::fs::read_dir(resolve_dir(repo_root, rel_dir)) else { return Vec::new() };
        rd.flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension().and_then(|x| x.to_str()) == Some("txt"))
                    .then(|| p.file_stem().and_then(|s| s.to_str()).map(String::from))
                    .flatten()
            })
            .collect()
    }
}

fn git_show_index(repo_root: &Path, rel_path: &str) -> Option<String> {
    let out = Command::new("git").current_dir(repo_root).args(["show", &format!(":{rel_path}")]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn is_non_api_rs_path(rel: &str) -> bool {
    rel == "build.rs" || rel.ends_with("/build.rs") || rel.contains("/src/bin/") || rel.starts_with("src/bin/")
}

pub(crate) fn is_api_item(file_path: &str, kind: ItemKind, vis: Visibility, is_test: bool, impl_trait: Option<&str>) -> bool {
    vis == Visibility::Pub
        && !is_test
        && file_path.ends_with(".rs")
        && !is_non_api_rs_path(file_path)
        && kind != ItemKind::Impl
        && !(kind == ItemKind::Method && impl_trait.is_some())
}

pub(crate) fn format_api_line(qualified_name: &str, kind: ItemKind, signature: &str) -> String {
    let sig = if kind == ItemKind::Trait {
        let mut lines = signature.lines().map(str::trim).filter(|l| !l.is_empty());
        let header = lines.next().unwrap_or("");
        let members: Vec<&str> = lines.map(|l| l.trim_end_matches(';').trim_end()).collect();
        if members.is_empty() {
            collapse_ws(header)
        } else {
            format!("{} {{ {} }}", collapse_ws(header), members.iter().map(|m| collapse_ws(m)).collect::<Vec<_>>().join("; "))
        }
    } else {
        collapse_ws(signature).trim_end_matches(';').trim_end().to_string()
    };
    format!("{qualified_name} | {sig}")
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_lines(lines: &BTreeSet<String>) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out
}

fn normalize_dir(dir: &str) -> String {
    let d = dir.trim().trim_start_matches("./").trim_end_matches('/');
    if d.is_empty() { "tests/api".to_string() } else { d.to_string() }
}

fn resolve_dir(repo_root: &Path, rel_dir: &str) -> PathBuf {
    let p = Path::new(rel_dir);
    if p.is_absolute() { p.to_path_buf() } else { repo_root.join(p) }
}
