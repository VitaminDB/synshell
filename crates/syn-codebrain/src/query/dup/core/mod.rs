use std::collections::{BTreeSet, HashMap};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::config::RepoPolicy;
use crate::parse::{jaccard_sets, token_shingles};
use crate::store::{edge_tail, Store, StoredItem};

pub const SHINGLE_K: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DupClass {
    Semantic,
    Structural,
    Exact,
}

impl DupClass {
    pub fn is_blocking(self) -> bool {
        self >= DupClass::Structural
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DupConfig {
    pub ast: f32,
    pub vector: f32,
    pub size_ratio: f32,
    pub min_lines: usize,
}

impl DupConfig {
    pub fn from_policy(p: &RepoPolicy) -> Self {
        Self {
            ast: p.dup_ast_threshold,
            vector: p.dup_vector_threshold,
            size_ratio: p.dup_size_ratio.max(1.0),
            min_lines: p.dup_min_lines.max(3),
        }
    }
}

pub struct Probe<'a> {
    pub id: Option<&'a str>,
    pub name: &'a str,
    pub norm_hash: &'a str,
    pub norm_tokens: &'a str,
    pub body_hash: &'a str,
    pub lines: usize,
    pub is_test: bool,
    pub calls: &'a [String],
}

impl<'a> Probe<'a> {
    pub fn of_item(it: &'a StoredItem, calls: &'a [String]) -> Self {
        Self {
            id: Some(&it.id),
            name: &it.name,
            norm_hash: &it.norm_hash,
            norm_tokens: &it.norm_tokens,
            body_hash: &it.body_hash,
            lines: it.lines(),
            is_test: it.is_test,
            calls,
        }
    }
}

pub fn classify(cfg: &DupConfig, probe: &Probe<'_>, cand: &StoredItem, cand_calls: &[String], ast: f32, vector: Option<f32>) -> Option<DupClass> {
    if probe.id == Some(cand.id.as_str()) || probe.is_test || cand.is_test {
        return None;
    }
    let (a, b) = (probe.lines, cand.lines());
    if a < cfg.min_lines || b < cfg.min_lines {
        return None;
    }
    if (a.max(b) as f32) > (a.min(b) as f32) * cfg.size_ratio {
        return None;
    }
    if call_linked(probe.name, probe.calls, &cand.name, cand_calls) {
        return None;
    }
    if is_lookup_table(probe.norm_tokens) && is_lookup_table(&cand.norm_tokens) {
        return (probe.body_hash == cand.body_hash).then_some(DupClass::Exact);
    }
    if probe.norm_hash == cand.norm_hash {
        return Some(DupClass::Exact);
    }
    if ast >= cfg.ast {
        return Some(DupClass::Structural);
    }
    vector.filter(|v| *v >= cfg.vector).map(|_| DupClass::Semantic)
}

fn call_linked(a_name: &str, a_calls: &[String], b_name: &str, b_calls: &[String]) -> bool {
    a_calls.iter().any(|t| edge_tail(t) == b_name) || b_calls.iter().any(|t| edge_tail(t) == a_name)
}

pub fn calls_of(store: &Store, id: &str) -> Vec<String> {
    store.edges_from(id, "calls").unwrap_or_default()
}

pub struct ShingleIndex {
    pub items: Vec<StoredItem>,
    pub shingles: Vec<BTreeSet<u64>>,
    inv: HashMap<u64, Vec<usize>>,
    pub pos: HashMap<String, usize>,
}

impl ShingleIndex {
    pub fn build(items: Vec<StoredItem>) -> Self {
        let shingles: Vec<BTreeSet<u64>> = items.par_iter().map(|it| token_shingles(&it.norm_tokens, SHINGLE_K)).collect();
        let mut inv: HashMap<u64, Vec<usize>> = HashMap::new();
        for (idx, sh) in shingles.iter().enumerate() {
            for &h in sh {
                inv.entry(h).or_default().push(idx);
            }
        }
        inv.retain(|_, list| list.len() >= 2 && list.len() <= 64);
        let pos = items.iter().enumerate().map(|(i, it)| (it.id.clone(), i)).collect();
        Self { items, shingles, inv, pos }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn structural_candidates(&self, probe: &BTreeSet<u64>, min_sim: f32, keep: impl Fn(usize) -> bool) -> Vec<(usize, f32)> {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for h in probe {
            for &j in self.inv.get(h).into_iter().flatten() {
                *counts.entry(j).or_insert(0) += 1;
            }
        }
        let min_overlap = (probe.len() / 3).max(3);
        let mut out: Vec<(usize, f32)> = counts
            .into_iter()
            .filter(|&(j, c)| c >= min_overlap && keep(j))
            .map(|(j, _)| (j, jaccard_sets(probe, &self.shingles[j])))
            .filter(|&(_, s)| s >= min_sim)
            .collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out
    }
}

pub fn is_lookup_table(norm: &str) -> bool {
    let tokens = norm.split_whitespace().count();
    let arms = norm.matches("= >").count() + norm.matches("=>").count();
    arms >= 3 && tokens <= arms * 10 + 24
}
