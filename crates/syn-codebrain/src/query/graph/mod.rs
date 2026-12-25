mod name_graph;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::parse::ItemKind;
use crate::scip::is_type_symbol;
use crate::store::{Store, StoredItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrateSummary {
    pub name: String,
    pub rel_root: String,
    pub deps: Vec<String>,
    pub pub_traits: Vec<String>,
    pub pub_types: usize,
    pub pub_fns: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiEntry {
    pub file_path: String,
    pub line: usize,
    pub kind: String,
    pub qualified_name: String,
    pub signature: String,
    pub shadow_ru: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    pub crate_name: String,
    pub file_path: String,
    pub line: usize,
    pub kind: String,
    pub qualified_name: String,
    pub signature: String,
    pub via: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphResult {
    pub symbol: String,
    pub mode: String,
    pub resolution: &'static str,
    pub fuzzy_match: bool,
    pub definitions: Vec<GraphNode>,
    pub related: Vec<GraphNode>,
    pub related_total: usize,
    pub truncated: bool,
    pub impacted_crates: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn repo_map(store: &Store) -> Result<Vec<CrateSummary>> {
    let mut out = Vec::new();
    for c in store.load_crates()? {
        let items = store.items_by_crate(&c.name, true)?;
        let mut pub_traits: Vec<String> = items.iter().filter(|it| it.kind == ItemKind::Trait).map(|it| it.name.clone()).collect();
        pub_traits.sort();
        pub_traits.dedup();
        let pub_types = items.iter().filter(|it| matches!(it.kind, ItemKind::Struct | ItemKind::Enum | ItemKind::TypeAlias)).count();
        let pub_fns = items.iter().filter(|it| it.is_callable()).count();
        out.push(CrateSummary { name: c.name, rel_root: c.rel_root, deps: c.workspace_deps, pub_traits, pub_types, pub_fns });
    }
    Ok(out)
}

pub fn crate_api(store: &Store, crate_name: &str, include_private: bool) -> Result<Vec<ApiEntry>> {
    Ok(store
        .items_by_crate(crate_name, !include_private)?
        .into_iter()
        .filter(|it| !matches!(it.kind, ItemKind::Impl | ItemKind::Const | ItemKind::Static | ItemKind::Mod | ItemKind::Use))
        .map(|it| ApiEntry {
            file_path: it.file_path,
            line: it.start_line,
            kind: it.kind.as_str().to_string(),
            qualified_name: it.qualified_name,
            signature: it.signature,
            shadow_ru: it.shadow_ru,
        })
        .collect())
}

pub fn node(it: &StoredItem, via: &'static str) -> GraphNode {
    let sig = if it.signature.len() > 200 { format!("{}...", &it.signature[..it.signature.floor_char_boundary(200)]) } else { it.signature.clone() };
    GraphNode {
        crate_name: it.crate_name.clone(),
        file_path: it.file_path.clone(),
        line: it.start_line,
        kind: it.kind.as_str().to_string(),
        qualified_name: it.qualified_name.clone(),
        signature: sig.lines().next().unwrap_or("").to_string(),
        via,
    }
}

pub fn graph_query(store: &Store, symbol: &str, mode: &str, limit: usize) -> Result<GraphResult> {
    let found = store.find_items_by_symbol(symbol)?;
    let defs: Vec<StoredItem> = found.items.iter().filter(|d| d.kind != ItemKind::Impl).cloned().collect();
    let use_scip = store.has_scip();
    let stale = if use_scip { store.scip_stale_files()? } else { BTreeSet::new() };
    let mut warnings = Vec::new();
    if !use_scip {
        warnings.push("SCIP-индекс не построен: связи по именам (index_status scip=true даёт точный граф)".into());
    } else if !stale.is_empty() {
        warnings.push(format!("{} файл(ов) изменены после SCIP: для них связи по именам", stale.len()));
    }
    if found.fuzzy {
        warnings.push(format!("точного символа `{symbol}` нет, показаны похожие имена"));
    }
    let short = symbol.rsplit("::").next().unwrap_or(symbol);
    let mut related: Vec<GraphNode> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |it: &StoredItem, via: &'static str, out: &mut Vec<GraphNode>| {
        if seen.insert(it.id.clone()) {
            out.push(node(it, via));
        }
    };
    match mode {
        "impls" => {
            for d in defs.iter().filter(|d| d.kind == ItemKind::Trait) {
                let syms: Vec<String> = store.scip_symbols_of(&d.id)?.into_iter().filter(|s| is_type_symbol(s)).collect();
                for s in &syms {
                    for it in store.scip_impls_of(s)? {
                        push(&it, "scip", &mut related);
                    }
                }
                if syms.is_empty() || !stale.is_empty() {
                    for it in name_graph::impls_by_name(store, &d.name)? {
                        if syms.is_empty() || stale.contains(&it.file_path) {
                            push(&it, "name", &mut related);
                        }
                    }
                }
            }
            if defs.iter().all(|d| d.kind != ItemKind::Trait) {
                warnings.push("символ не трейт: режим impls применим к трейтам".into());
            }
        }
        "callers" | "refs" | "impact" => {
            let only_calls = mode == "callers";
            for d in &defs {
                let syms = if use_scip { store.scip_symbols_of(&d.id)? } else { Vec::new() };
                for s in &syms {
                    for site in store.scip_refs_to(s)? {
                        if let Some(from) = site.from.as_ref().filter(|f| f.id != d.id && (!only_calls || f.is_callable())) {
                            push(from, "scip", &mut related);
                        }
                    }
                }
                let by_name = name_graph::referrers_by_name(store, d, only_calls)?;
                for it in by_name {
                    if syms.is_empty() || stale.contains(&it.file_path) {
                        push(&it, "name", &mut related);
                    }
                }
            }
        }
        "callees" => {
            for d in &defs {
                let scip_ok = use_scip && !stale.contains(&d.file_path) && !store.scip_symbols_of(&d.id)?.is_empty();
                let items = if scip_ok { store.scip_callees_of(&d.id)? } else { name_graph::callees_by_name(store, d)? };
                for it in items {
                    push(&it, if scip_ok { "scip" } else { "name" }, &mut related);
                }
            }
        }
        "matches" => {
            for (it, _) in store.edges_to("matches", short)? {
                push(&it, "name", &mut related);
            }
        }
        other => warnings.push(format!("неизвестный режим `{other}`: callers|callees|impls|refs|matches|impact")),
    }
    let mut impacted: BTreeSet<String> = related.iter().map(|n| n.crate_name.clone()).collect();
    if mode == "impact" {
        let mut rev: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for c in store.load_crates()? {
            for dep in &c.workspace_deps {
                rev.entry(dep.clone()).or_default().push(c.name.clone());
            }
        }
        let mut queue: Vec<String> = defs.iter().map(|d| d.crate_name.clone()).collect();
        while let Some(cur) = queue.pop() {
            for p in rev.get(&cur).into_iter().flatten() {
                if impacted.insert(p.clone()) {
                    queue.push(p.clone());
                }
            }
        }
    }
    let related_total = related.len();
    let limit = if limit == 0 { usize::MAX } else { limit };
    related.truncate(limit);
    let resolution = match (use_scip, related.iter().any(|n| n.via == "name")) {
        (true, false) => "scip",
        (true, true) => "scip+name",
        _ => "name",
    };
    Ok(GraphResult {
        symbol: symbol.to_string(),
        mode: mode.to_string(),
        resolution,
        fuzzy_match: found.fuzzy,
        definitions: found.items.iter().take(10).map(|d| node(d, "def")).collect(),
        truncated: related_total > related.len(),
        related,
        related_total,
        impacted_crates: impacted.into_iter().collect(),
        warnings,
    })
}

pub fn name_graph_neighbors(store: &Store, item: &StoredItem) -> Result<Vec<StoredItem>> {
    if store.has_scip() && !store.scip_stale_files()?.contains(&item.file_path) {
        let refs = store.scip_referenced_items(&item.id)?;
        if !refs.is_empty() {
            return Ok(refs.into_iter().filter(|r| r.kind != ItemKind::Impl && !r.is_test).take(12).collect());
        }
    }
    let mut out = name_graph::callees_by_name(store, item)?;
    for t in store.edges_from(&item.id, "uses_type")?.into_iter().chain(item.impl_trait.clone()) {
        let defs: Vec<StoredItem> = store
            .find_items_by_symbol(&t)?
            .items
            .into_iter()
            .filter(|d| d.name == t && matches!(d.kind, ItemKind::Struct | ItemKind::Enum | ItemKind::Trait | ItemKind::TypeAlias) && !d.is_test)
            .collect();
        let local: Vec<&StoredItem> = defs.iter().filter(|d| d.crate_name == item.crate_name).collect();
        match (local.len(), defs.len()) {
            (1, _) => out.push(local[0].clone()),
            (0, 1) => out.push(defs[0].clone()),
            _ => {}
        }
    }
    out.truncate(12);
    Ok(out)
}
