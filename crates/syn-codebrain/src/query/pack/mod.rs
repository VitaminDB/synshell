use std::collections::BTreeSet;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::query::{hybrid_search, SearchFilter};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackedItem {
    pub role: String,
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub qualified_name: String,
    pub signature: String,
    pub shadow_ru: Option<String>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextPack {
    pub task: String,
    pub relevant_crates: Vec<String>,
    pub estimated_tokens: usize,
    pub items: Vec<PackedItem>,
}

pub fn build_context_pack(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    policy: &RepoPolicy,
    task: &str,
    token_budget: usize,
) -> Result<ContextPack> {
    let budget = token_budget.clamp(1500, 32000);
    let filter = SearchFilter {
        top_k: 10,
        use_rerank: true,
        ..Default::default()
    };
    let hits = hybrid_search(store, vectors, ai, policy, task, &filter)?;
    let ids: Vec<String> = hits.iter().map(|h| h.id.clone()).collect();
    let full_map = store.get_items_by_ids(&ids)?;

    let mut used_tokens = 0usize;
    let mut seen_ids = BTreeSet::new();
    let mut relevant_crates = BTreeSet::new();
    let mut packed = Vec::new();
    let mut expand_symbols = BTreeSet::new();

    for hit in &hits {
        let Some(it) = full_map.get(&hit.id) else {
            continue;
        };
        let content = it.body.clone();
        let cost = estimate_tokens(&content) + 40;
        if used_tokens + cost > (budget * 65 / 100) && !packed.is_empty() {
            continue;
        }
        used_tokens += cost;
        seen_ids.insert(it.id.clone());
        relevant_crates.insert(it.crate_name.clone());
        if let Some(tr) = &it.impl_trait {
            expand_symbols.insert(tr.clone());
        }
        for sym in store.edges_from(&it.id, "uses_type").unwrap_or_default() {
            expand_symbols.insert(sym);
        }
        for sym in store
            .edges_from(&it.id, "calls")
            .unwrap_or_default()
            .into_iter()
            .take(6)
        {
            expand_symbols.insert(sym);
        }
        packed.push(PackedItem {
            role: "primary".into(),
            crate_name: it.crate_name.clone(),
            file_path: it.file_path.clone(),
            start_line: it.start_line,
            end_line: it.end_line,
            qualified_name: it.qualified_name.clone(),
            signature: it.signature.clone(),
            shadow_ru: it.shadow_ru.clone(),
            content,
        });
    }

    for sym in expand_symbols {
        if used_tokens >= budget {
            break;
        }
        let defs = store.find_items_by_symbol(&sym).unwrap_or_default();
        for d in defs.into_iter().take(2) {
            if !seen_ids.insert(d.id.clone()) {
                continue;
            }
            let content = if d.kind.as_str() == "trait" || d.kind.as_str() == "enum" {
                d.body.clone()
            } else {
                d.signature.clone()
            };
            let cost = estimate_tokens(&content) + 25;
            if used_tokens + cost > budget {
                continue;
            }
            used_tokens += cost;
            relevant_crates.insert(d.crate_name.clone());
            packed.push(PackedItem {
                role: "graph_neighbor".into(),
                crate_name: d.crate_name,
                file_path: d.file_path,
                start_line: d.start_line,
                end_line: d.end_line,
                qualified_name: d.qualified_name,
                signature: d.signature,
                shadow_ru: d.shadow_ru,
                content,
            });
        }
    }

    Ok(ContextPack {
        task: task.to_string(),
        relevant_crates: relevant_crates.into_iter().collect(),
        estimated_tokens: used_tokens,
        items: packed,
    })
}

fn estimate_tokens(text: &str) -> usize {
    (text.len() / 4).max(1)
}
