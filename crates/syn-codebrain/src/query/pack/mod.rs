use std::collections::BTreeSet;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::parse::ItemKind;
use crate::query::graph::name_graph_neighbors;
use crate::query::{ranked_candidates, SearchFilter};
use crate::store::vectors::VectorIndex;
use crate::store::{Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackedItem {
    pub role: String,
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub qualified_name: String,
    pub shadow_ru: Option<String>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextPack {
    pub task: String,
    pub relevant_crates: Vec<String>,
    pub estimated_tokens: usize,
    pub items: Vec<PackedItem>,
    pub warnings: Vec<String>,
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
    let filter = SearchFilter { top_k: 12, ..Default::default() };
    let (candidates, _, warnings) = ranked_candidates(store, vectors, ai, policy, task, &filter)?;
    let mut used = 0usize;
    let mut seen = BTreeSet::new();
    let mut crates = BTreeSet::new();
    let mut packed = Vec::new();
    let mut primaries = Vec::new();
    for (it, _) in candidates.into_iter().take(filter.top_k) {
        let covered = it.parent_type.as_ref().is_some_and(|pt| {
            packed.iter().any(|p: &PackedItem| p.qualified_name == format!("{}::{pt}", it.module_path) && p.content.len() > it.body.len())
        });
        let cost = estimate_tokens(&it.body) + 40;
        if covered || (used + cost > budget * 65 / 100 && !packed.is_empty()) {
            continue;
        }
        used += cost;
        seen.insert(it.id.clone());
        crates.insert(it.crate_name.clone());
        packed.push(packed_item("primary", &it, it.body.clone()));
        primaries.push(it);
    }
    for p in &primaries {
        for d in name_graph_neighbors(store, p)? {
            if used >= budget {
                break;
            }
            if !seen.insert(d.id.clone()) {
                continue;
            }
            let content = if matches!(d.kind, ItemKind::Trait | ItemKind::Enum | ItemKind::Struct) && d.lines() <= 60 {
                d.body.clone()
            } else {
                d.signature.clone()
            };
            let cost = estimate_tokens(&content) + 25;
            if used + cost > budget {
                continue;
            }
            used += cost;
            crates.insert(d.crate_name.clone());
            packed.push(packed_item("graph_neighbor", &d, content));
        }
    }
    Ok(ContextPack {
        task: task.to_string(),
        relevant_crates: crates.into_iter().collect(),
        estimated_tokens: used,
        items: packed,
        warnings,
    })
}

fn packed_item(role: &str, it: &StoredItem, content: String) -> PackedItem {
    PackedItem {
        role: role.into(),
        crate_name: it.crate_name.clone(),
        file_path: it.file_path.clone(),
        start_line: it.start_line,
        end_line: it.end_line,
        qualified_name: it.qualified_name.clone(),
        shadow_ru: it.shadow_ru.clone(),
        content,
    }
}

fn estimate_tokens(text: &str) -> usize {
    (text.len() / 4).max(1)
}
