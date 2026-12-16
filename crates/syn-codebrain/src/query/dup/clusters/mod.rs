use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audit::rules::is_test_or_example_path;
use crate::parse::{jaccard_shingles, token_shingles};
use crate::store::vectors::{dot, VectorIndex};
use crate::store::{Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterMember {
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub qualified_name: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateCluster {
    pub cluster_type: String,
    pub member_count: usize,
    pub duplicated_lines: usize,
    pub max_ast_score: f32,
    pub max_vector_score: f32,
    pub cross_crate: bool,
    pub crates: Vec<String>,
    pub members: Vec<ClusterMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CratePairSummary {
    pub pair: String,
    pub clusters: usize,
    pub duplicated_lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateClustersReport {
    pub items_analyzed: usize,
    pub total_clusters: usize,
    pub total_duplicated_lines: usize,
    pub crate_pairs: Vec<CratePairSummary>,
    pub clusters: Vec<DuplicateCluster>,
}

pub struct ClusterOptions<'a> {
    pub crate_name: Option<&'a str>,
    pub cross_crate_only: bool,
    pub min_lines: usize,
    pub ast_threshold: f32,
    pub semantic_threshold: f32,
    pub top_k: usize,
    pub include_tests: bool,
}

pub fn find_duplicate_clusters(
    store: &Store,
    vectors: Option<&VectorIndex>,
    opts: &ClusterOptions<'_>,
) -> Result<DuplicateClustersReport> {
    let raw_items = store.all_fn_items(None, opts.min_lines.max(6))?;
    let items: Vec<StoredItem> = raw_items
        .into_iter()
        .filter(|it| opts.include_tests || !is_test_item(it))
        .collect();
    let n = items.len();
    if n < 2 {
        return Ok(DuplicateClustersReport {
            items_analyzed: n,
            total_clusters: 0,
            total_duplicated_lines: 0,
            crate_pairs: Vec::new(),
            clusters: Vec::new(),
        });
    }

    let in_scope: Vec<bool> = items
        .iter()
        .map(|it| opts.crate_name.is_none_or(|c| it.crate_name == c))
        .collect();

    let mut pairs: HashMap<(usize, usize), (f32, f32, &'static str)> = HashMap::new();

    let mut by_norm: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, it) in items.iter().enumerate() {
        if !it.norm_hash.is_empty() {
            by_norm.entry(it.norm_hash.as_str()).or_default().push(idx);
        }
    }
    for group in by_norm.values() {
        if group.len() < 2 {
            continue;
        }
        let anchor = group[0];
        for &other in &group[1..] {
            if !pair_allowed(anchor, other, &items, &in_scope, opts.cross_crate_only) {
                continue;
            }
            let key = ordered_pair(anchor, other);
            pairs.insert(key, (1.0, 1.0, "exact_ast"));
        }
    }

    let shingles: Vec<Vec<u64>> = items
        .par_iter()
        .map(|it| token_shingles(&it.norm_tokens, 5).into_iter().collect())
        .collect();
    let mut inv: HashMap<u64, Vec<usize>> = HashMap::new();
    for (idx, sh) in shingles.iter().enumerate() {
        for &h in sh {
            inv.entry(h).or_default().push(idx);
        }
    }
    inv.retain(|_, list| list.len() >= 2 && list.len() <= 50);

    let structural_pairs: Vec<(usize, usize, f32)> = (0..n)
        .into_par_iter()
        .filter(|&i| in_scope[i])
        .flat_map_iter(|i| {
            let mut counts: HashMap<usize, usize> = HashMap::new();
            for &h in &shingles[i] {
                if let Some(list) = inv.get(&h) {
                    for &j in list {
                        if j > i || !in_scope[j] {
                            *counts.entry(j).or_insert(0) += 1;
                        }
                    }
                }
            }
            let min_overlap = (shingles[i].len() / 3).max(3);
            let mut local = Vec::new();
            for (j, c) in counts {
                if j == i || c < min_overlap {
                    continue;
                }
                if !pair_allowed(i, j, &items, &in_scope, opts.cross_crate_only) {
                    continue;
                }
                let sim = jaccard_shingles(&items[i].norm_tokens, &items[j].norm_tokens, 5);
                if sim >= opts.ast_threshold {
                    local.push((i, j, sim));
                }
            }
            local
        })
        .collect();

    for (i, j, sim) in structural_pairs {
        let key = ordered_pair(i, j);
        pairs
            .entry(key)
            .and_modify(|e| {
                if sim > e.0 {
                    e.0 = sim;
                }
            })
            .or_insert((sim, 0.0, "structural_ast"));
    }

    if let Some(vecs) = vectors {
        if !vecs.is_empty() {
            let item_vecs: Vec<Option<&[f32]>> = items.iter().map(|it| vecs.get(&it.id)).collect();
            let query_indices: Vec<usize> = (0..n)
                .filter(|&i| in_scope[i] && item_vecs[i].is_some())
                .take(if opts.crate_name.is_some() { n } else { 2500 })
                .collect();
            let target_indices: Vec<usize> = (0..n)
                .filter(|&j| item_vecs[j].is_some())
                .collect();
            let thresh = opts.semantic_threshold;

            let sem_pairs: Vec<(usize, usize, f32, f32)> = query_indices
                .par_iter()
                .flat_map_iter(|&i| {
                    let va = item_vecs[i].unwrap();
                    let mut best: Vec<(usize, f32)> = Vec::new();
                    for &j in &target_indices {
                        if j == i {
                            continue;
                        }
                        if in_scope[j] && j < i {
                            continue;
                        }
                        if !pair_allowed(i, j, &items, &in_scope, opts.cross_crate_only) {
                            continue;
                        }
                        let vb = item_vecs[j].unwrap();
                        let s = dot(va, vb);
                        if s >= thresh {
                            best.push((j, s));
                        }
                    }
                    best.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
                    best.truncate(5);
                    let mut out = Vec::with_capacity(best.len());
                    for (j, s) in best {
                        let ast = jaccard_shingles(&items[i].norm_tokens, &items[j].norm_tokens, 5);
                        out.push((i, j, ast, s));
                    }
                    out
                })
                .collect();

            for (i, j, ast, vscore) in sem_pairs {
                let key = ordered_pair(i, j);
                pairs
                    .entry(key)
                    .and_modify(|e| {
                        if ast > e.0 {
                            e.0 = ast;
                        }
                        if vscore > e.1 {
                            e.1 = vscore;
                        }
                    })
                    .or_insert((ast, vscore, "semantic"));
            }
        }
    }

    let mut parent: Vec<usize> = (0..n).collect();
    for &(i, j) in pairs.keys() {
        uf_union(&mut parent, i, j);
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for &(i, j) in pairs.keys() {
        touched.insert(i);
        touched.insert(j);
    }
    for idx in touched {
        let r = uf_find(&mut parent, idx);
        groups.entry(r).or_default().push(idx);
    }

    let mut group_stats: HashMap<usize, (f32, f32, &'static str)> = HashMap::new();
    for (&(i, _), &(ast, vec_s, kind)) in &pairs {
        let r = uf_find(&mut parent, i);
        let entry = group_stats.entry(r).or_insert((0.0, 0.0, "semantic"));
        if ast > entry.0 {
            entry.0 = ast;
        }
        if vec_s > entry.1 {
            entry.1 = vec_s;
        }
        entry.2 = stronger_kind(entry.2, kind);
    }

    let mut clusters = Vec::new();
    let mut pair_totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();

    for (root, mut member_idxs) in groups {
        if member_idxs.len() < 2 {
            continue;
        }
        member_idxs.sort_by(|&a, &b| {
            items[a]
                .crate_name
                .cmp(&items[b].crate_name)
                .then(items[a].file_path.cmp(&items[b].file_path))
                .then(items[a].start_line.cmp(&items[b].start_line))
        });
        let mut crate_set = BTreeSet::new();
        let mut members = Vec::with_capacity(member_idxs.len());
        let mut line_spans = Vec::with_capacity(member_idxs.len());
        for idx in member_idxs {
            let it = &items[idx];
            let span = it.end_line.saturating_sub(it.start_line) + 1;
            crate_set.insert(it.crate_name.clone());
            line_spans.push(span);
            members.push(ClusterMember {
                crate_name: it.crate_name.clone(),
                file_path: it.file_path.clone(),
                start_line: it.start_line,
                end_line: it.end_line,
                lines: span,
                qualified_name: it.qualified_name.clone(),
                signature: it.signature.clone(),
            });
        }
        let max_span = line_spans.iter().copied().max().unwrap_or(0);
        let total_span: usize = line_spans.iter().sum();
        let dup_lines = total_span.saturating_sub(max_span);
        let crates: Vec<String> = crate_set.into_iter().collect();
        let cross_crate = crates.len() > 1;
        let (max_ast, max_vec, kind) = group_stats.get(&root).copied().unwrap_or((0.0, 0.0, "semantic"));

        if crates.len() == 1 {
            let key = format!("{} <-> {}", crates[0], crates[0]);
            let e = pair_totals.entry(key).or_insert((0, 0));
            e.0 += 1;
            e.1 += dup_lines;
        } else {
            for a in 0..crates.len() {
                for b in a + 1..crates.len() {
                    let key = format!("{} <-> {}", crates[a], crates[b]);
                    let e = pair_totals.entry(key).or_insert((0, 0));
                    e.0 += 1;
                    e.1 += dup_lines;
                }
            }
        }

        clusters.push(DuplicateCluster {
            cluster_type: kind.to_string(),
            member_count: members.len(),
            duplicated_lines: dup_lines,
            max_ast_score: max_ast,
            max_vector_score: max_vec,
            cross_crate,
            crates,
            members,
        });
    }

    clusters.sort_by(|a, b| {
        b.duplicated_lines
            .cmp(&a.duplicated_lines)
            .then(b.max_ast_score.total_cmp(&a.max_ast_score))
            .then(b.max_vector_score.total_cmp(&a.max_vector_score))
    });

    let total_clusters = clusters.len();
    let total_duplicated_lines: usize = clusters.iter().map(|c| c.duplicated_lines).sum();
    clusters.truncate(opts.top_k);

    let mut crate_pairs: Vec<CratePairSummary> = pair_totals
        .into_iter()
        .map(|(pair, (clusters, duplicated_lines))| CratePairSummary {
            pair,
            clusters,
            duplicated_lines,
        })
        .collect();
    crate_pairs.sort_by(|a, b| b.duplicated_lines.cmp(&a.duplicated_lines));
    crate_pairs.truncate(25);

    Ok(DuplicateClustersReport {
        items_analyzed: n,
        total_clusters,
        total_duplicated_lines,
        crate_pairs,
        clusters,
    })
}

fn is_test_item(it: &StoredItem) -> bool {
    is_test_or_example_path(&it.file_path)
        || it.file_path.ends_with("/tests.rs")
        || it.file_path.contains("/tests_")
        || it.signature.contains("#[test]")
        || it.qualified_name.contains("::tests::")
}

fn pair_allowed(
    i: usize,
    j: usize,
    items: &[StoredItem],
    in_scope: &[bool],
    cross_crate_only: bool,
) -> bool {
    if !in_scope[i] && !in_scope[j] {
        return false;
    }
    if cross_crate_only && items[i].crate_name == items[j].crate_name {
        return false;
    }
    true
}

fn ordered_pair(a: usize, b: usize) -> (usize, usize) {
    if a < b { (a, b) } else { (b, a) }
}

fn stronger_kind(a: &'static str, b: &'static str) -> &'static str {
    let rank = |s: &str| match s {
        "exact_ast" => 3,
        "structural_ast" => 2,
        _ => 1,
    };
    if rank(b) > rank(a) { b } else { a }
}

fn uf_find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn uf_union(parent: &mut [usize], a: usize, b: usize) {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra != rb {
        parent[rb] = ra;
    }
}
