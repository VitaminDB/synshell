pub mod api;
pub mod check;
pub mod concern;
pub mod deps;
pub mod dup;
pub mod dup_lines;
pub mod empty_dirs;
pub mod graph;
pub mod layers;
pub mod modularity;
pub mod names;
pub mod passport;
pub mod patterns;
pub mod text;
pub mod unused_deps;
pub mod pack;

use std::collections::HashMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use synaptix_rag::retrieval::rag_fusion::RagFusion;

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::parse::Visibility;
use crate::store::items::ItemFilter;
use crate::store::vectors::VectorIndex;
use crate::store::{format_item_for_embedding, Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchFilter {
    pub items: ItemFilter,
    pub top_k: usize,
    pub use_rerank: bool,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self { items: ItemFilter::default(), top_k: 8, use_rerank: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub id: String,
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub kind: String,
    pub visibility: String,
    pub qualified_name: String,
    pub signature: String,
    pub shadow_ru: Option<String>,
    pub callers: usize,
    pub score: f32,
    pub rerank_score: Option<f32>,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchReport {
    pub hits: Vec<SearchHit>,
    pub warnings: Vec<String>,
}

pub fn hybrid_search(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    policy: &RepoPolicy,
    query: &str,
    filter: &SearchFilter,
) -> Result<SearchReport> {
    let (candidates, rerank, warnings) = ranked_candidates(store, vectors, ai, policy, query, filter)?;
    let hits = candidates
        .into_iter()
        .take(filter.top_k)
        .map(|(it, score)| {
            let rr = rerank.get(&it.id).copied();
            SearchHit {
                callers: store.caller_count(&it.name).unwrap_or(0),
                snippet: compact_snippet(&it.body, 28),
                id: it.id,
                crate_name: it.crate_name,
                file_path: it.file_path,
                start_line: it.start_line,
                end_line: it.end_line,
                kind: it.kind.as_str().to_string(),
                visibility: it.visibility.as_str().to_string(),
                qualified_name: it.qualified_name,
                signature: it.signature,
                shadow_ru: it.shadow_ru,
                score: rr.unwrap_or(score),
                rerank_score: rr,
            }
        })
        .collect();
    Ok(SearchReport { hits, warnings })
}

type Ranked = (Vec<(StoredItem, f32)>, HashMap<String, f32>, Vec<String>);

pub fn ranked_candidates(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    policy: &RepoPolicy,
    query: &str,
    filter: &SearchFilter,
) -> Result<Ranked> {
    let mut warnings = Vec::new();
    let pool_k = (filter.top_k * 8).clamp(40, 120);
    let sparse = store.fts_search(query, pool_k, &filter.items)?;
    let mut dense = Vec::new();
    match (vectors.filter(|v| !v.is_empty()), ai.as_mut()) {
        (Some(vecs), Some(bridge)) => match bridge.embed_query_nl2code(query) {
            Ok(qvec) => {
                dense = if filter.items.is_trivial() {
                    vecs.search(&qvec, pool_k)
                } else {
                    let allowed = store.ids_matching(&filter.items)?;
                    vecs.search_where(&qvec, pool_k, |id| allowed.contains(id))
                };
            }
            Err(e) => warnings.push(format!("эмбеддинг запроса не получен, только BM25: {e}")),
        },
        (None, _) => warnings.push("индекс эмбеддингов пуст: только BM25".into()),
        (_, None) => warnings.push("synaptixd недоступен: только BM25 без реранкера".into()),
    }
    let lists: Vec<Vec<(String, f32)>> = [dense, sparse].into_iter().filter(|l| !l.is_empty()).collect();
    if lists.is_empty() {
        return Ok((Vec::new(), HashMap::new(), warnings));
    }
    let fused = RagFusion::default().reciprocal_rank_fusion(&lists, pool_k)?;
    let ids: Vec<String> = fused.iter().map(|(id, _)| id.clone()).collect();
    let item_map = store.get_items_by_ids(&ids)?;
    let mut candidates: Vec<(StoredItem, f32)> = fused
        .into_iter()
        .filter_map(|(id, base)| {
            let it = item_map.get(&id)?;
            let mut boost = 1.0_f32;
            if it.visibility == Visibility::Pub {
                boost *= 1.12;
            }
            if policy.core_crates.contains(&it.crate_name) {
                boost *= 1.08;
            }
            if it.kind.as_str() == "trait" {
                boost *= 1.10;
            }
            Some((it.clone(), base * boost))
        })
        .collect();
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut rerank = HashMap::new();
    let pool = candidates.len().min(32);
    if filter.use_rerank && pool > 0 {
        if let Some(bridge) = ai.as_mut().filter(|b| b.models.rerank.is_some()) {
            let docs: Vec<String> = candidates[..pool].iter().map(|(it, _)| format_item_for_embedding(it)).collect();
            match bridge.rerank_search(query, &docs) {
                Ok(scores) => {
                    rerank = candidates[..pool].iter().zip(scores).map(|((it, _), s)| (it.id.clone(), s)).collect();
                    candidates.truncate(pool);
                    candidates.sort_by(|a, b| {
                        let ra = rerank.get(&a.0.id).copied().unwrap_or(0.0);
                        let rb = rerank.get(&b.0.id).copied().unwrap_or(0.0);
                        rb.total_cmp(&ra).then_with(|| b.1.total_cmp(&a.1))
                    });
                }
                Err(e) => warnings.push(format!("реранкер недоступен: {e}")),
            }
        }
    }
    Ok((candidates, rerank, warnings))
}

pub fn compact_snippet(body: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() <= max_lines {
        body.to_string()
    } else {
        format!("{}\n... ({} more lines)", lines[..max_lines].join("\n"), lines.len() - max_lines)
    }
}
