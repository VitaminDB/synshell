use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::index::embed_pending;
use crate::store::vectors::VectorIndex;
use crate::store::Store;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrichReport {
    pub cards_generated: usize,
    pub cards_failed: usize,
    pub items_reembedded: usize,
    pub llm_model: String,
}

pub fn enrich_shadow_cards(
    store: &mut Store,
    vectors: &mut Option<VectorIndex>,
    ai: &mut AiBridge,
    limit: usize,
) -> Result<EnrichReport> {
    let pending = store.items_needing_shadow(limit)?;
    let mut report = EnrichReport { llm_model: ai.models.llm.clone().unwrap_or_default(), ..Default::default() };
    for item in &pending {
        match ai.generate_shadow_card(item) {
            Ok(card) => {
                store.upsert_shadow_card(&card)?;
                report.cards_generated += 1;
            }
            Err(e) => {
                tracing::warn!("shadow card failed for {}: {e}", item.qualified_name);
                report.cards_failed += 1;
            }
        }
    }
    if report.cards_generated > 0 {
        report.items_reembedded = embed_pending(store, vectors, ai)?;
    }
    Ok(report)
}
