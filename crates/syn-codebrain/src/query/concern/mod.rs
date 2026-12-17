use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::config::RepoPolicy;
use crate::parse::ItemKind;
use crate::query::graph::graph_query;
use crate::query::{ranked_candidates, SearchFilter};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcernModule {
    pub crate_name: String,
    pub module_path: String,
    pub score: f32,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcernTrait {
    pub qualified_name: String,
    pub file_path: String,
    pub line: usize,
    pub implementors: Vec<String>,
    pub implementors_total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcernMap {
    pub concern: String,
    pub modules: Vec<ConcernModule>,
    pub traits: Vec<ConcernTrait>,
    pub entry_points: Vec<String>,
    pub advice: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn concern_map(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    policy: &RepoPolicy,
    concern: &str,
) -> Result<ConcernMap> {
    let filter = SearchFilter { top_k: 30, ..Default::default() };
    let (cands, rerank, mut warnings) = ranked_candidates(store, vectors, ai, policy, concern, &filter)?;
    let top: Vec<_> = cands.into_iter().take(30).collect();
    let mut modules: BTreeMap<(String, String), (f32, Vec<String>)> = BTreeMap::new();
    let mut trait_names: BTreeSet<String> = BTreeSet::new();
    let mut entry_points = Vec::new();
    for (rank, (it, base)) in top.iter().enumerate() {
        let score = rerank.get(&it.id).copied().unwrap_or(*base) / (1.0 + rank as f32 * 0.05);
        let e = modules.entry((it.crate_name.clone(), it.module_path.clone())).or_default();
        e.0 += score;
        if e.1.len() < 6 {
            e.1.push(format!("{} {}", it.kind.as_str(), it.name));
        }
        match it.kind {
            ItemKind::Trait => {
                trait_names.insert(it.qualified_name.clone());
            }
            ItemKind::Impl | ItemKind::Method => {
                if let Some(tr) = &it.impl_trait {
                    if let Some(def) = store.find_items_by_symbol(tr)?.items.into_iter().find(|d| d.kind == ItemKind::Trait && d.name == *tr) {
                        trait_names.insert(def.qualified_name);
                    }
                }
            }
            ItemKind::Fn if it.visibility == crate::parse::Visibility::Pub && entry_points.len() < 8 => {
                entry_points.push(format!("{} ({}:{})", it.qualified_name, it.file_path, it.start_line));
            }
            _ => {}
        }
    }
    let mut mods: Vec<ConcernModule> = modules
        .into_iter()
        .map(|((crate_name, module_path), (score, items))| ConcernModule { crate_name, module_path, score, items })
        .collect();
    mods.sort_by(|a, b| b.score.total_cmp(&a.score));
    mods.truncate(8);
    let mut traits = Vec::new();
    for t in trait_names.iter().take(6) {
        let g = graph_query(store, t, "impls", 40)?;
        let Some(def) = g.definitions.first() else { continue };
        traits.push(ConcernTrait {
            qualified_name: def.qualified_name.clone(),
            file_path: def.file_path.clone(),
            line: def.line,
            implementors: g.related.iter().map(|n| format!("{} ({})", n.qualified_name, n.crate_name)).collect(),
            implementors_total: g.related_total,
        });
        warnings.extend(g.warnings.into_iter().filter(|w| !warnings.contains(w)).collect::<Vec<_>>());
    }
    let mut advice = Vec::new();
    for t in traits.iter().filter(|t| t.implementors_total > 0) {
        advice.push(format!("новый вариант добавлять реализацией трейта `{}` ({}:{}), не отдельной функцией", t.qualified_name, t.file_path, t.line));
    }
    if let Some(m) = mods.first() {
        advice.push(format!("основной модуль по теме: {} (крейт {})", m.module_path, m.crate_name));
    }
    Ok(ConcernMap { concern: concern.to_string(), modules: mods, traits, entry_points, advice, warnings })
}
