use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::config::RepoPolicy;
use crate::parse::jaccard_sets;
use crate::query::dup::core::{calls_of, classify, DupClass, DupConfig, Probe, ShingleIndex};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterMember {
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub qualified_name: String,
    pub signature: String,
    pub ast_to_anchor: f32,
    pub vector_to_anchor: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateCluster {
    pub cluster_type: DupClass,
    pub member_count: usize,
    pub duplicated_lines: usize,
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
    pub clusters_by_type: BTreeMap<String, usize>,
    pub total_duplicated_lines: usize,
    pub truncated: bool,
    pub crate_pairs: Vec<CratePairSummary>,
    pub clusters: Vec<DuplicateCluster>,
    pub warnings: Vec<String>,
}

pub struct ClusterOptions<'a> {
    pub crate_name: Option<&'a str>,
    pub cross_crate_only: bool,
    pub min_lines: usize,
    pub ast_threshold: Option<f32>,
    pub semantic_threshold: Option<f32>,
    pub top_k: usize,
    pub include_tests: bool,
    pub min_class: DupClass,
}

struct Pair {
    i: usize,
    j: usize,
    class: DupClass,
    ast: f32,
    vec: f32,
}

pub fn find_duplicate_clusters(
    store: &Store,
    vectors: Option<&VectorIndex>,
    policy: &RepoPolicy,
    opts: &ClusterOptions<'_>,
) -> Result<DuplicateClustersReport> {
    let mut cfg = DupConfig::from_policy(policy);
    cfg.min_lines = opts.min_lines.max(3);
    if let Some(a) = opts.ast_threshold {
        cfg.ast = a;
    }
    if let Some(v) = opts.semantic_threshold {
        cfg.vector = v;
    }
    let index = ShingleIndex::build(store.all_fn_items(None, cfg.min_lines, opts.include_tests)?);
    let n = index.len();
    let in_scope: Vec<bool> = index.items.iter().map(|it| opts.crate_name.is_none_or(|c| it.crate_name == c)).collect();
    let calls: Vec<Vec<String>> = index.items.iter().map(|it| calls_of(store, &it.id)).collect();
    let mut warnings = Vec::new();
    let vecs = vectors.filter(|v| !v.is_empty());
    if vecs.is_none() && opts.min_class == DupClass::Semantic {
        warnings.push("эмбеддингов нет: семантические кластеры не искались".into());
    }
    let item_vecs: Vec<Option<&[f32]>> = index.items.iter().map(|it| vecs.and_then(|v| v.get(&it.id))).collect();

    let pairs: Vec<Pair> = (0..n)
        .into_par_iter()
        .filter(|&i| in_scope[i])
        .flat_map_iter(|i| {
            let it = &index.items[i];
            let probe = Probe::of_item(it, &calls[i]);
            let allowed = |j: usize| {
                j != i
                    && (j > i || !in_scope[j])
                    && (!opts.cross_crate_only || index.items[j].crate_name != it.crate_name)
            };
            let mut cands: HashMap<usize, (f32, f32)> = HashMap::new();
            for (j, ast) in index.structural_candidates(&index.shingles[i], cfg.ast.min(0.5), allowed) {
                cands.insert(j, (ast, 0.0));
            }
            if let Some(va) = item_vecs[i] {
                let mut near: Vec<(usize, f32)> = (0..n)
                    .filter(|&j| allowed(j))
                    .filter_map(|j| item_vecs[j].map(|vb| (j, crate::store::vectors::dot(va, vb))))
                    .filter(|&(_, s)| s >= cfg.vector)
                    .collect();
                near.sort_by(|a, b| b.1.total_cmp(&a.1));
                for (j, s) in near.into_iter().take(12) {
                    let e = cands.entry(j).or_insert_with(|| (jaccard_sets(&index.shingles[i], &index.shingles[j]), 0.0));
                    e.1 = s;
                }
            }
            let mut local = Vec::new();
            for (j, (ast, mut vec)) in cands {
                if vec == 0.0 {
                    if let (Some(a), Some(b)) = (item_vecs[i], item_vecs[j]) {
                        vec = crate::store::vectors::dot(a, b);
                    }
                }
                let v = item_vecs[i].and(item_vecs[j]).map(|_| vec);
                if let Some(class) = classify(&cfg, &probe, &index.items[j], &calls[j], ast, v).filter(|c| *c >= opts.min_class) {
                    local.push(Pair { i, j, class, ast, vec });
                }
            }
            local
        })
        .collect();

    let clusters = leader_clusters(&index, pairs, &cfg, &item_vecs);
    let mut pair_totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    for c in &clusters {
        *by_type.entry(format!("{:?}", c.cluster_type).to_lowercase()).or_insert(0) += 1;
        let crates = &c.crates;
        let keys: Vec<String> = if crates.len() == 1 {
            vec![format!("{0} <-> {0}", crates[0])]
        } else {
            (0..crates.len())
                .flat_map(|a| (a + 1..crates.len()).map(move |b| (a, b)))
                .map(|(a, b)| format!("{} <-> {}", crates[a], crates[b]))
                .collect()
        };
        for k in keys {
            let e = pair_totals.entry(k).or_insert((0, 0));
            e.0 += 1;
            e.1 += c.duplicated_lines;
        }
    }
    let total_clusters = clusters.len();
    let total_duplicated_lines = clusters.iter().map(|c| c.duplicated_lines).sum();
    let mut clusters = clusters;
    let truncated = clusters.len() > opts.top_k;
    clusters.truncate(opts.top_k);
    let mut crate_pairs: Vec<CratePairSummary> = pair_totals
        .into_iter()
        .map(|(pair, (clusters, duplicated_lines))| CratePairSummary { pair, clusters, duplicated_lines })
        .collect();
    crate_pairs.sort_by(|a, b| b.duplicated_lines.cmp(&a.duplicated_lines));
    crate_pairs.truncate(25);
    Ok(DuplicateClustersReport {
        items_analyzed: n,
        total_clusters,
        clusters_by_type: by_type,
        total_duplicated_lines,
        truncated,
        crate_pairs,
        clusters,
        warnings,
    })
}

fn leader_clusters(index: &ShingleIndex, mut pairs: Vec<Pair>, cfg: &DupConfig, vecs: &[Option<&[f32]>]) -> Vec<DuplicateCluster> {
    pairs.sort_by(|a, b| b.class.cmp(&a.class).then(b.ast.max(b.vec).total_cmp(&a.ast.max(a.vec))));
    let mut owner: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<(usize, DupClass, Vec<usize>)> = Vec::new();
    let near_anchor = |anchor: usize, x: usize| {
        let ast = jaccard_sets(&index.shingles[anchor], &index.shingles[x]);
        let vec = match (vecs[anchor], vecs[x]) {
            (Some(a), Some(b)) => crate::store::vectors::dot(a, b),
            _ => 0.0,
        };
        ast >= cfg.ast || vec >= cfg.vector
    };
    for p in &pairs {
        match (owner.get(&p.i).copied(), owner.get(&p.j).copied()) {
            (None, None) => {
                owner.insert(p.i, groups.len());
                owner.insert(p.j, groups.len());
                groups.push((p.i, p.class, vec![p.i, p.j]));
            }
            (Some(g), None) | (None, Some(g)) => {
                let x = if owner.contains_key(&p.i) { p.j } else { p.i };
                if near_anchor(groups[g].0, x) {
                    owner.insert(x, g);
                    groups[g].2.push(x);
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<DuplicateCluster> = groups
        .into_iter()
        .map(|(anchor, class, idxs)| {
            let a = &index.items[anchor];
            let mut members: Vec<_> = idxs
                .iter()
                .map(|&x| {
                    let it = &index.items[x];
                    let vec = match (vecs[anchor], vecs[x]) {
                        (Some(p), Some(q)) => crate::store::vectors::dot(p, q),
                        _ => 0.0,
                    };
                    ClusterMember {
                        crate_name: it.crate_name.clone(),
                        file_path: it.file_path.clone(),
                        start_line: it.start_line,
                        end_line: it.end_line,
                        lines: it.lines(),
                        qualified_name: it.qualified_name.clone(),
                        signature: it.signature.clone(),
                        ast_to_anchor: jaccard_sets(&index.shingles[anchor], &index.shingles[x]),
                        vector_to_anchor: vec,
                    }
                })
                .collect();
            members.sort_by(|p, q| (&p.crate_name, &p.file_path, p.start_line).cmp(&(&q.crate_name, &q.file_path, q.start_line)));
            let duplicated_lines = idxs.iter().filter(|&&x| x != anchor).map(|&x| index.items[x].lines().min(a.lines())).sum();
            let crates: Vec<String> = members.iter().map(|m| m.crate_name.clone()).collect::<BTreeSet<_>>().into_iter().collect();
            DuplicateCluster {
                cluster_type: class,
                member_count: members.len(),
                duplicated_lines,
                cross_crate: crates.len() > 1,
                crates,
                members,
            }
        })
        .collect();
    out.sort_by(|a, b| b.cluster_type.cmp(&a.cluster_type).then(b.duplicated_lines.cmp(&a.duplicated_lines)));
    out
}
