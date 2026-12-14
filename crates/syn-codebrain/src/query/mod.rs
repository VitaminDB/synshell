pub mod dup;
pub mod graph;
pub mod pack;

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use synaptix_rag::retrieval::rag_fusion::RagFusion;

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::parse::Visibility;
use crate::store::vectors::VectorIndex;
use crate::store::{format_item_for_embedding, Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchFilter {
    pub crate_name: Option<String>,
    pub kind: Option<String>,
    pub pub_only: bool,
    pub top_k: usize,
    pub use_rerank: bool,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self {
            crate_name: None,
            kind: None,
            pub_only: false,
            top_k: 8,
            use_rerank: true,
        }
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
    pub shadow_en: Option<String>,
    pub domain_tags: Option<String>,
    pub callers: usize,
    pub score: f32,
    pub rerank_score: Option<f32>,
    pub snippet: String,
}

pub fn hybrid_search(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    policy: &RepoPolicy,
    query: &str,
    filter: &SearchFilter,
) -> Result<Vec<SearchHit>> {
    let pool_k = (filter.top_k * 8).clamp(40, 80);
    let sparse = store.fts_search(query, pool_k).unwrap_or_default();

    let dense = if let (Some(vecs), Some(bridge)) = (vectors, ai.as_mut()) {
        if !vecs.is_empty() {
            match bridge.embed_query_nl2code(query) {
                Ok(qvec) => vecs.search(&qvec, pool_k),
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let mut lists = Vec::new();
    if !dense.is_empty() {
        lists.push(dense);
    }
    if !sparse.is_empty() {
        lists.push(sparse);
    }
    if lists.is_empty() {
        return Ok(Vec::new());
    }

    let fused = RagFusion::default().reciprocal_rank_fusion(&lists, pool_k)?;
    let ids: Vec<String> = fused.iter().map(|(id, _)| id.clone()).collect();
    let item_map = store.get_items_by_ids(&ids)?;
    let core_set: HashSet<&str> = policy.core_crates.iter().map(String::as_str).collect();

    let mut candidates: Vec<(StoredItem, f32)> = Vec::new();
    for (id, base_score) in fused {
        let Some(item) = item_map.get(&id) else {
            continue;
        };
        if let Some(c) = &filter.crate_name {
            if item.crate_name != *c {
                continue;
            }
        }
        if let Some(k) = &filter.kind {
            if item.kind.as_str() != k.as_str() {
                continue;
            }
        }
        if filter.pub_only && item.visibility != Visibility::Pub {
            continue;
        }
        let mut boost = 1.0_f32;
        if item.visibility == Visibility::Pub {
            boost *= 1.12;
        }
        if core_set.contains(item.crate_name.as_str()) {
            boost *= 1.08;
        }
        if item.kind.as_str() == "trait" {
            boost *= 1.10;
        }
        candidates.push((item.clone(), base_score * boost));
    }
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));

    let rerank_pool = candidates.len().min(32);
    let mut rerank_scores: HashMap<String, f32> = HashMap::new();
    if filter.use_rerank && rerank_pool > 0 {
        if let Some(bridge) = ai.as_mut() {
            if bridge.models.rerank.is_some() {
                let docs: Vec<String> = candidates[..rerank_pool]
                    .iter()
                    .map(|(it, _)| format_item_for_embedding(it))
                    .collect();
                if let Ok(scores) = bridge.rerank_search(query, &docs) {
                    for ((it, _), sc) in candidates[..rerank_pool].iter().zip(scores.into_iter()) {
                        rerank_scores.insert(it.id.clone(), sc);
                    }
                }
            }
        }
    }

    if !rerank_scores.is_empty() {
        candidates.truncate(rerank_pool);
        candidates.sort_by(|a, b| {
            let ra = rerank_scores.get(&a.0.id).copied().unwrap_or(0.0);
            let rb = rerank_scores.get(&b.0.id).copied().unwrap_or(0.0);
            rb.total_cmp(&ra).then_with(|| b.1.total_cmp(&a.1))
        });
    }

    candidates.truncate(filter.top_k);
    let mut hits = Vec::with_capacity(candidates.len());
    for (it, score) in candidates {
        let callers = store.caller_count(&it.name).unwrap_or(0);
        let snippet = compact_snippet(&it.body, 28);
        let rerank_score = rerank_scores.get(&it.id).copied();
        hits.push(SearchHit {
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
            shadow_en: it.shadow_en,
            domain_tags: it.domain_tags,
            callers,
            score: rerank_score.unwrap_or(score),
            rerank_score,
            snippet,
        });
    }
    Ok(hits)
}

fn compact_snippet(body: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() <= max_lines {
        body.to_string()
    } else {
        format!(
            "{}\n... ({} more lines)",
            lines[..max_lines].join("\n"),
            lines.len() - max_lines
        )
    }
}
