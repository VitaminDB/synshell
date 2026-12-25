use std::collections::HashMap;

use anyhow::Result;
use rusqlite::params;

use crate::store::vectors::{blob_to_vec, vec_to_blob, VectorIndex};
use crate::store::{insert_fts, item_row, ShadowCard, Store, StoredItem, ITEM_SELECT};

pub fn format_item_for_embedding(item: &StoredItem) -> String {
    let mut parts = vec![format!("[{} | {}]", item.crate_name, item.kind.as_str())];
    parts.push(format!("path: {}", item.qualified_name));
    if let Some(tr) = &item.impl_trait {
        parts.push(format!("impl_trait: {tr}"));
    }
    parts.push(format!("signature: {}", item.signature));
    if let Some(ru) = &item.shadow_ru {
        parts.push(format!("summary_ru: {ru}"));
    }
    if let Some(en) = &item.shadow_en {
        parts.push(format!("summary_en: {en}"));
    }
    if let Some(tags) = item.domain_tags.as_ref().filter(|t| !t.is_empty()) {
        parts.push(format!("tags: {tags}"));
    }
    parts.push(item.body[..item.body.floor_char_boundary(3200)].to_string());
    parts.join("\n")
}

pub fn embed_text_hash(item: &StoredItem) -> String {
    blake3::hash(format_item_for_embedding(item).as_bytes()).to_hex().to_string()
}

impl Store {
    pub fn items_needing_embedding(&self, model: &str) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "{ITEM_SELECT} LEFT JOIN vectors v ON v.content_hash = i.embed_hash AND v.model = ?1
             WHERE v.content_hash IS NULL AND i.kind != 'use'"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([model], item_row)?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for it in rows {
            let it = it?;
            if seen.insert(it.embed_hash.clone()) {
                out.push(it);
            }
        }
        Ok(out)
    }

    pub fn put_vector(&self, content_hash: &str, model: &str, vec: &[f32]) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vectors(content_hash, model, dim, vec) VALUES (?1, ?2, ?3, ?4)",
            params![content_hash, model, vec.len() as i64, vec_to_blob(vec)],
        )?;
        Ok(())
    }

    pub fn item_ids_by_embed_hash(&self, hashes: &[String]) -> Result<HashMap<String, Vec<String>>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        let mut st = self.conn.prepare("SELECT id FROM items WHERE embed_hash = ?1")?;
        for h in hashes {
            let ids = st.query_map([h], |r| r.get::<_, String>(0))?;
            out.insert(h.clone(), ids.collect::<std::result::Result<Vec<_>, _>>()?);
        }
        Ok(out)
    }

    pub fn load_vector_index(&self, model: &str) -> Result<VectorIndex> {
        self.vectors_where(model, "1 = 1", &[])
    }

    pub fn vectors_for_file(&self, model: &str, rel_path: &str) -> Result<VectorIndex> {
        self.vectors_where(model, "i.file_path = ?2", &[rel_path])
    }

    fn vectors_where(&self, model: &str, cond: &str, extra: &[&str]) -> Result<VectorIndex> {
        let sql = format!(
            "SELECT i.id, v.dim, v.vec FROM items i JOIN vectors v ON v.content_hash = i.embed_hash
             WHERE v.model = ?1 AND {cond}"
        );
        let mut st = self.conn.prepare(&sql)?;
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&model];
        for e in extra {
            args.push(e);
        }
        let mut idx = VectorIndex::new(0);
        let rows = st.query_map(args.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize, r.get::<_, Vec<u8>>(2)?))
        })?;
        for row in rows {
            let (id, dim, blob) = row?;
            let v = blob_to_vec(&blob);
            if v.len() == dim {
                idx.upsert(id, &v);
            }
        }
        Ok(idx)
    }

    pub fn optimize(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA optimize;")?;
        Ok(())
    }

    pub fn gc_vectors(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM vectors WHERE content_hash NOT IN (SELECT embed_hash FROM items)",
            [],
        )?)
    }

    pub fn upsert_shadow_card(&mut self, card: &ShadowCard) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO shadow_cards(body_hash, summary_ru, summary_en, domain_tags, reusable, model)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![card.body_hash, card.summary_ru, card.summary_en, card.domain_tags, card.reusable as i64, card.model],
        )?;
        let affected: Vec<StoredItem> = {
            let mut st = tx.prepare(&format!("{ITEM_SELECT} WHERE i.body_hash = ?1"))?;
            let rows = st.query_map([&card.body_hash], item_row)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for it in affected {
            tx.execute("UPDATE items SET embed_hash = ?2 WHERE id = ?1", params![it.id, embed_text_hash(&it)])?;
            tx.execute("DELETE FROM fts_items WHERE item_id = ?1", [&it.id])?;
            insert_fts(&tx, &it)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn items_needing_shadow(&self, limit: usize) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "{ITEM_SELECT} WHERE s.body_hash IS NULL AND i.is_test = 0
               AND i.kind IN ('fn', 'method', 'trait', 'struct', 'enum')
             GROUP BY i.body_hash
             ORDER BY CASE i.visibility WHEN 'pub' THEN 0 WHEN 'pub(crate)' THEN 1 ELSE 2 END,
                      (i.end_line - i.start_line) DESC
             LIMIT ?1"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([limit as i64], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}
