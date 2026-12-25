#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::audit::git_show_index;
use crate::parse::cargo::{discover_crates, discover_crates_staged, CrateInfo};

const MAX_CYCLES: usize = 64;

#[derive(Debug, Clone, Deserialize)]
pub struct LayersConfig {
    #[serde(default, rename = "layer")]
    pub layers: Vec<LayerDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayerDef {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub crates: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LayersCheckOptions {
    pub file: String,
    pub staged: bool,
}

impl Default for LayersCheckOptions {
    fn default() -> Self {
        Self { file: "tests/layers.toml".to_string(), staged: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LayerViolation {
    pub key: String,
    pub from: String,
    pub from_layer: String,
    pub from_rank: usize,
    pub to: String,
    pub to_layer: String,
    pub to_rank: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayersCheckReport {
    pub file: String,
    pub staged: bool,
    pub crates_total: usize,
    pub layers_count: usize,
    pub passed: bool,
    pub violations: Vec<LayerViolation>,
    pub cycles: Vec<Vec<String>>,
    pub unassigned: Vec<String>,
    pub unknown_crates: Vec<String>,
    pub duplicate_crates: Vec<String>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Default)]
pub struct LayersAnalysis {
    pub violations: Vec<LayerViolation>,
    pub cycles: Vec<Vec<String>>,
    pub unassigned: Vec<String>,
    pub unknown_crates: Vec<String>,
    pub duplicate_crates: Vec<String>,
}

pub fn layers_check(repo_root: &Path, opts: &LayersCheckOptions) -> Result<LayersCheckReport> {
    let started = Instant::now();
    let rel_file = normalize_file(&opts.file);
    let text = read_layers_file(repo_root, &rel_file, opts.staged)?;
    let cfg: LayersConfig = toml::from_str(&text)
        .with_context(|| format!("не удалось разобрать файл слоёв `{rel_file}`"))?;
    if cfg.layers.is_empty() {
        bail!("файл слоёв `{rel_file}` не содержит ни одного [[layer]]");
    }
    let crates = if opts.staged {
        discover_crates_staged(repo_root).unwrap_or_else(|| discover_crates(repo_root))
    } else {
        discover_crates(repo_root)
    };
    let analysis = analyze_layers(&crates, &cfg);
    let passed = analysis.violations.is_empty()
        && analysis.cycles.is_empty()
        && analysis.unassigned.is_empty()
        && analysis.unknown_crates.is_empty()
        && analysis.duplicate_crates.is_empty();
    Ok(LayersCheckReport {
        file: rel_file,
        staged: opts.staged,
        crates_total: crates.len(),
        layers_count: cfg.layers.len(),
        passed,
        violations: analysis.violations,
        cycles: analysis.cycles,
        unassigned: analysis.unassigned,
        unknown_crates: analysis.unknown_crates,
        duplicate_crates: analysis.duplicate_crates,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

pub fn analyze_layers(crates: &[CrateInfo], cfg: &LayersConfig) -> LayersAnalysis {
    let ws_names: BTreeSet<&str> = crates.iter().map(|c| c.name.as_str()).collect();
    let mut layer_of: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    let mut unknown = BTreeSet::new();

    for (rank, layer) in cfg.layers.iter().enumerate() {
        for cname in &layer.crates {
            if !ws_names.contains(cname.as_str()) {
                unknown.insert(cname.clone());
            }
            if layer_of.insert(cname.as_str(), (rank, layer.name.as_str())).is_some() {
                duplicates.insert(cname.clone());
            }
        }
    }

    let unassigned: Vec<String> = ws_names
        .iter()
        .filter(|n| !layer_of.contains_key(*n))
        .map(|s| (*s).to_string())
        .collect();

    let mut violations = Vec::new();
    for c in crates {
        let Some(&(from_rank, from_layer)) = layer_of.get(c.name.as_str()) else { continue };
        for dep in &c.workspace_deps {
            let Some(&(to_rank, to_layer)) = layer_of.get(dep.as_str()) else { continue };
            if to_rank > from_rank {
                violations.push(LayerViolation {
                    key: format!("{} -> {}", c.name, dep),
                    from: c.name.clone(),
                    from_layer: from_layer.to_string(),
                    from_rank,
                    to: dep.clone(),
                    to_layer: to_layer.to_string(),
                    to_rank,
                });
            }
        }
    }
    violations.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)));

    let cycles = find_cycles(crates);

    LayersAnalysis {
        violations,
        cycles,
        unassigned,
        unknown_crates: unknown.into_iter().collect(),
        duplicate_crates: duplicates.into_iter().collect(),
    }
}

fn find_cycles(crates: &[CrateInfo]) -> Vec<Vec<String>> {
    let adj: BTreeMap<&str, Vec<&str>> = crates
        .iter()
        .map(|c| {
            let mut deps: Vec<&str> = c.workspace_deps.iter().map(String::as_str).collect();
            deps.sort_unstable();
            deps.dedup();
            (c.name.as_str(), deps)
        })
        .collect();
    let nodes: Vec<&str> = adj.keys().copied().collect();
    let mut cycles: Vec<Vec<String>> = Vec::new();
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();

    for &start in &nodes {
        if cycles.len() >= MAX_CYCLES {
            break;
        }
        let mut path = vec![start];
        let mut on_path = BTreeSet::from([start]);
        dfs_cycles(start, start, &adj, &mut path, &mut on_path, &mut seen, &mut cycles);
    }
    cycles.sort();
    cycles
}

fn dfs_cycles<'a>(
    start: &'a str,
    curr: &'a str,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
    path: &mut Vec<&'a str>,
    on_path: &mut BTreeSet<&'a str>,
    seen: &mut BTreeSet<Vec<String>>,
    out: &mut Vec<Vec<String>>,
) {
    if out.len() >= MAX_CYCLES {
        return;
    }
    let Some(neighbors) = adj.get(curr) else { return };
    for &next in neighbors {
        if next < start {
            continue;
        }
        if next == start {
            let mut cyc: Vec<String> = path.iter().map(|s| (*s).to_string()).collect();
            cyc.push(start.to_string());
            if seen.insert(cyc.clone()) {
                out.push(cyc);
            }
            continue;
        }
        if on_path.contains(next) {
            continue;
        }
        on_path.insert(next);
        path.push(next);
        dfs_cycles(start, next, adj, path, on_path, seen, out);
        path.pop();
        on_path.remove(next);
        if out.len() >= MAX_CYCLES {
            return;
        }
    }
}

fn read_layers_file(repo_root: &Path, rel_file: &str, staged: bool) -> Result<String> {
    let p = Path::new(rel_file);
    if p.is_absolute() {
        return std::fs::read_to_string(p).with_context(|| format!("не прочитать `{rel_file}`"));
    }
    if staged {
        if let Some(text) = git_show_index(repo_root, rel_file) {
            return Ok(text);
        }
    }
    let abs: PathBuf = repo_root.join(rel_file);
    std::fs::read_to_string(&abs).with_context(|| format!("не прочитать `{}`", abs.display()))
}

fn normalize_file(file: &str) -> String {
    let f = file.trim().trim_start_matches("./");
    if f.is_empty() { "tests/layers.toml".to_string() } else { f.to_string() }
}
