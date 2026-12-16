pub mod clusters;

use std::collections::HashMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::{AiBridge, DupVerdict};
use crate::config::GlobalConfig;
use crate::parse::{jaccard_shingles, normalize_code_tokens};
use crate::store::vectors::VectorIndex;
use crate::store::{format_item_for_embedding, Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateMatch {
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub qualified_name: String,
    pub signature: String,
    pub kind: String,
    pub match_type: String,
    pub vector_score: f32,
    pub ast_score: f32,
    pub rerank_score: Option<f32>,
    pub verdict: Option<DupVerdict>,
}

pub fn find_duplicates(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    cfg: &GlobalConfig,
    snippet: &str,
    exclude_path: Option<&str>,
    top_k: usize,
    use_llm_judge: bool,
) -> Result<Vec<DuplicateMatch>> {
    let (norm_hash, norm_tokens) = normalize_code_tokens(snippet);
    let mut candidate_map: HashMap<String, (StoredItem, f32, f32, String)> = HashMap::new();

    for it in store.items_by_norm_hash(&norm_hash)? {
        if is_excluded(&it, exclude_path) {
            continue;
        }
        candidate_map.insert(
            it.id.clone(),
            (it, 1.0, 1.0, "exact_ast_clone".to_string()),
        );
    }

    if let (Some(vecs), Some(bridge)) = (vectors, ai.as_mut()) {
        if !vecs.is_empty() {
            if let Ok(qvec) = bridge.embed_query_code2code(snippet) {
                let hits = vecs.search(&qvec, 40);
                let ids: Vec<String> = hits.iter().map(|(id, _)| id.clone()).collect();
                let items = store.get_items_by_ids(&ids)?;
                for (id, vscore) in hits {
                    let Some(it) = items.get(&id) else {
                        continue;
                    };
                    if is_excluded(it, exclude_path) {
                        continue;
                    }
                    let ast_sim = jaccard_shingles(&norm_tokens, &it.norm_tokens, 5);
                    let mtype = if ast_sim >= 0.70 {
                        "structural_clone"
                    } else {
                        "semantic_clone"
                    };
                    candidate_map
                        .entry(it.id.clone())
                        .and_modify(|e| {
                            if vscore > e.1 {
                                e.1 = vscore;
                            }
                            if ast_sim > e.2 {
                                e.2 = ast_sim;
                            }
                        })
                        .or_insert_with(|| (it.clone(), vscore, ast_sim, mtype.to_string()));
                }
            }
        }
    }

    for (id, _) in store.fts_search(snippet, 25).unwrap_or_default() {
        if candidate_map.contains_key(&id) {
            continue;
        }
        if let Ok(mut items) = store.get_items_by_ids(&[id.clone()]) {
            if let Some(it) = items.remove(&id) {
                if is_excluded(&it, exclude_path) {
                    continue;
                }
                let ast_sim = jaccard_shingles(&norm_tokens, &it.norm_tokens, 5);
                if ast_sim >= 0.35 {
                    candidate_map.insert(
                        it.id.clone(),
                        (it, 0.0, ast_sim, "structural_clone".to_string()),
                    );
                }
            }
        }
    }

    let mut ranked: Vec<(StoredItem, f32, f32, String)> = candidate_map.into_values().collect();
    ranked.sort_by(|a, b| {
        let sa = a.1.max(a.2);
        let sb = b.1.max(b.2);
        sb.total_cmp(&sa)
    });
    ranked.truncate(16);

    let mut rerank_map: HashMap<String, f32> = HashMap::new();
    if !ranked.is_empty() {
        if let Some(bridge) = ai.as_mut() {
            if bridge.models.rerank.is_some() {
                let docs: Vec<String> = ranked
                    .iter()
                    .map(|(it, _, _, _)| format_item_for_embedding(it))
                    .collect();
                if let Ok(scores) = bridge.rerank_duplicate(snippet, &docs) {
                    for ((it, _, _, _), sc) in ranked.iter().zip(scores.into_iter()) {
                        rerank_map.insert(it.id.clone(), sc);
                    }
                }
            }
        }
    }

    ranked.sort_by(|a, b| {
        let ra = rerank_map.get(&a.0.id).copied().unwrap_or(a.1.max(a.2));
        let rb = rerank_map.get(&b.0.id).copied().unwrap_or(b.1.max(b.2));
        rb.total_cmp(&ra)
    });
    ranked.truncate(top_k);

    let mut out = Vec::with_capacity(ranked.len());
    for (idx, (it, vscore, ast_score, mtype)) in ranked.into_iter().enumerate() {
        let rscore = rerank_map.get(&it.id).copied();
        let should_judge = use_llm_judge
            && cfg.enable_llm_judge
            && idx < 3
            && (ast_score >= 0.60
                || vscore >= cfg.dup_similarity_threshold
                || rscore.is_some_and(|r| r >= cfg.dup_rerank_threshold));
        let verdict = if should_judge {
            if let Some(bridge) = ai.as_mut() {
                bridge
                    .judge_duplicate(snippet, &it.qualified_name, &it.body)
                    .ok()
            } else {
                None
            }
        } else {
            None
        };
        out.push(DuplicateMatch {
            crate_name: it.crate_name,
            file_path: it.file_path,
            start_line: it.start_line,
            end_line: it.end_line,
            qualified_name: it.qualified_name,
            signature: it.signature,
            kind: it.kind.as_str().to_string(),
            match_type: mtype,
            vector_score: vscore,
            ast_score,
            rerank_score: rscore,
            verdict,
        });
    }
    Ok(out)
}

fn is_excluded(item: &StoredItem, exclude_path: Option<&str>) -> bool {
    exclude_path.is_some_and(|p| item.file_path == p)
}
