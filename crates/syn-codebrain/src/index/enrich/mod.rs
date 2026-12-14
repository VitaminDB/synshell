use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::AiBridge;
use crate::store::vectors::VectorIndex;
use crate::store::{embedding_content_hash, format_item_for_embedding, Store};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrichReport {
    pub cards_generated: usize,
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
    let mut report = EnrichReport {
        llm_model: ai.models.llm.clone().unwrap_or_default(),
        ..Default::default()
    };
    for item in &pending {
        match ai.generate_shadow_card(item) {
            Ok(card) => {
                store.upsert_shadow_card(&card)?;
                report.cards_generated += 1;
            }
            Err(e) => {
                tracing::warn!("shadow card failed for {}: {e}", item.qualified_name);
            }
        }
    }
    if report.cards_generated > 0 {
        let model = ai.models.embed.clone();
        let need_embed = store.items_needing_embedding(&model)?;
        for chunk in need_embed.chunks(32) {
            let texts: Vec<String> = chunk.iter().map(format_item_for_embedding).collect();
            let vecs = ai.embed_documents(&texts)?;
            for (item, vec) in chunk.iter().zip(vecs.iter()) {
                let chash = embedding_content_hash(item);
                store.upsert_embedding(&item.id, &model, &chash, vec)?;
                if let Some(v) = vectors.as_mut() {
                    v.upsert(item.id.clone(), vec);
                }
                report.items_reembedded += 1;
            }
        }
    }
    Ok(report)
}
