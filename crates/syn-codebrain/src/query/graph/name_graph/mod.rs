use anyhow::Result;

use crate::parse::ItemKind;
use crate::store::{Store, StoredItem};

pub fn impls_by_name(store: &Store, trait_name: &str) -> Result<Vec<StoredItem>> {
    Ok(store
        .edges_to("impls", trait_name)?
        .into_iter()
        .map(|(it, _)| it)
        .filter(|it| it.kind == ItemKind::Impl)
        .collect())
}

fn target_fits(def: &StoredItem, target: &str) -> bool {
    let is_method_call = target.starts_with('.');
    match &def.parent_type {
        Some(pt) => is_method_call || target.contains(&format!("{pt}::")) || target.starts_with("Self::"),
        None => !is_method_call,
    }
}

pub fn referrers_by_name(store: &Store, def: &StoredItem, only_calls: bool) -> Result<Vec<StoredItem>> {
    let kinds: &[&str] = if only_calls { &["calls"] } else { &["calls", "uses_type", "impls", "matches"] };
    let mut out = Vec::new();
    for k in kinds {
        for (it, target) in store.edges_to(k, &def.name)? {
            if it.id != def.id && (*k != "calls" || target_fits(def, &target)) {
                out.push(it);
            }
        }
    }
    Ok(out)
}

pub fn callees_by_name(store: &Store, def: &StoredItem) -> Result<Vec<StoredItem>> {
    let mut out = Vec::new();
    for target in store.edges_from(&def.id, "calls")? {
        if target.starts_with('.') {
            continue;
        }
        let name = target.rsplit("::").next().unwrap_or(&target);
        let cands: Vec<StoredItem> = store
            .find_items_by_symbol(name)?
            .items
            .into_iter()
            .filter(|c| c.is_callable() && c.name == name && !c.is_test)
            .collect();
        let same_crate: Vec<&StoredItem> = cands.iter().filter(|c| c.crate_name == def.crate_name).collect();
        match (same_crate.len(), cands.len()) {
            (1, _) => out.push(same_crate[0].clone()),
            (0, 1) => out.push(cands[0].clone()),
            _ => {}
        }
    }
    Ok(out)
}
