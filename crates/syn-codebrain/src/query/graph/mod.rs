use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::lsp::RustAnalyzerBridge;
use crate::parse::ItemKind;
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub crate_name: String,
    pub file_path: String,
    pub line: usize,
    pub kind: String,
    pub qualified_name: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphResult {
    pub symbol: String,
    pub mode: String,
    pub definitions: Vec<GraphNode>,
    pub related: Vec<GraphNode>,
    pub lsp_locations: Vec<crate::lsp::LspLocation>,
    pub impacted_crates: Vec<String>,
}

pub fn repo_map(store: &Store) -> Result<Vec<CrateSummary>> {
    let crates = store.load_crates()?;
    let mut out = Vec::with_capacity(crates.len());
    for c in crates {
        let items = store.items_by_crate(&c.name, true)?;
        let mut pub_traits = Vec::new();
        let mut pub_types = 0;
        let mut pub_fns = 0;
        for it in items {
            match it.kind {
                ItemKind::Trait => pub_traits.push(it.name),
                ItemKind::Struct | ItemKind::Enum | ItemKind::TypeAlias => pub_types += 1,
                ItemKind::Fn | ItemKind::Method => pub_fns += 1,
                _ => {}
            }
        }
        pub_traits.sort();
        pub_traits.dedup();
        out.push(CrateSummary {
            name: c.name,
            rel_root: c.rel_root,
            deps: c.workspace_deps,
            pub_traits,
            pub_types,
            pub_fns,
        });
    }
    Ok(out)
}

pub fn crate_api(store: &Store, crate_name: &str, include_private: bool) -> Result<Vec<ApiEntry>> {
    let items = store.items_by_crate(crate_name, !include_private)?;
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        if matches!(
            it.kind,
            ItemKind::Trait
                | ItemKind::Struct
                | ItemKind::Enum
                | ItemKind::Fn
                | ItemKind::Method
                | ItemKind::TypeAlias
                | ItemKind::Macro
        ) {
            out.push(ApiEntry {
                file_path: it.file_path,
                line: it.start_line,
                kind: it.kind.as_str().to_string(),
                qualified_name: it.qualified_name,
                signature: it.signature,
                shadow_ru: it.shadow_ru,
            });
        }
    }
    Ok(out)
}

pub fn graph_query(
    store: &Store,
    lsp: &mut Option<RustAnalyzerBridge>,
    symbol: &str,
    mode: &str,
) -> Result<GraphResult> {
    let defs = store.find_items_by_symbol(symbol)?;
    let short_name = symbol.rsplit("::").next().unwrap_or(symbol);
    let mut related_items: Vec<StoredItem> = Vec::new();
    let mut lsp_locations = Vec::new();

    match mode {
        "impls" => {
            related_items = store.edges_to("impls", short_name)?;
            if let (Some(bridge), Some(first)) = (lsp.as_mut(), defs.first()) {
                let col = find_ident_col(&first.signature, short_name);
                if let Ok(locs) = bridge.implementations(&first.file_path, first.start_line, col) {
                    lsp_locations = locs;
                }
            }
        }
        "callers" => {
            related_items = store.edges_to("calls", short_name)?;
            if let (Some(bridge), Some(first)) = (lsp.as_mut(), defs.first()) {
                let col = find_ident_col(&first.signature, short_name);
                if let Ok(locs) = bridge.references(&first.file_path, first.start_line, col) {
                    lsp_locations = locs;
                }
            }
        }
        "callees" => {
            let mut targets = BTreeSet::new();
            for d in &defs {
                for t in store.edges_from(&d.id, "calls")? {
                    targets.insert(t);
                }
            }
            for t in targets {
                let found = store.find_items_by_symbol(&t)?;
                for f in found.into_iter().take(2) {
                    related_items.push(f);
                }
            }
        }
        "matches" => {
            related_items = store.edges_to("matches", short_name)?;
        }
        "impact" => {
            let mut seen = BTreeSet::new();
            for kind in ["calls", "impls", "uses_type", "matches"] {
                for it in store.edges_to(kind, short_name)? {
                    if seen.insert(it.id.clone()) {
                        related_items.push(it);
                    }
                }
            }
        }
        _ => {
            let mut seen = BTreeSet::new();
            for kind in ["calls", "uses_type", "impls", "matches"] {
                for it in store.edges_to(kind, short_name)? {
                    if seen.insert(it.id.clone()) {
                        related_items.push(it);
                    }
                }
            }
            if let (Some(bridge), Some(first)) = (lsp.as_mut(), defs.first()) {
                let col = find_ident_col(&first.signature, short_name);
                if let Ok(locs) = bridge.references(&first.file_path, first.start_line, col) {
                    lsp_locations = locs;
                }
            }
        }
    }

    let mut impacted: BTreeSet<String> = related_items
        .iter()
        .map(|i| i.crate_name.clone())
        .collect();
    if mode == "impact" {
        let crates = store.load_crates()?;
        let mut rev: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for c in &crates {
            for dep in &c.workspace_deps {
                rev.entry(dep.clone()).or_default().push(c.name.clone());
            }
        }
        let mut queue: Vec<String> = defs.iter().map(|d| d.crate_name.clone()).collect();
        while let Some(cur) = queue.pop() {
            if let Some(parents) = rev.get(&cur) {
                for p in parents {
                    if impacted.insert(p.clone()) {
                        queue.push(p.clone());
                    }
                }
            }
        }
    }

    Ok(GraphResult {
        symbol: symbol.to_string(),
        mode: mode.to_string(),
        definitions: defs.into_iter().map(to_node).collect(),
        related: related_items.into_iter().map(to_node).collect(),
        lsp_locations,
        impacted_crates: impacted.into_iter().collect(),
    })
}

fn to_node(it: StoredItem) -> GraphNode {
    GraphNode {
        crate_name: it.crate_name,
        file_path: it.file_path,
        line: it.start_line,
        kind: it.kind.as_str().to_string(),
        qualified_name: it.qualified_name,
        signature: it.signature,
    }
}

fn find_ident_col(line: &str, ident: &str) -> usize {
    line.find(ident).unwrap_or(0)
}
