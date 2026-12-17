use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use serde::Serialize;

use crate::config::RepoPolicy;
use crate::parse::ItemKind;
use crate::query::graph::{node, GraphNode};
use crate::store::{Store, StoredItem};

#[derive(Debug, Clone, Serialize)]
pub struct TypeDupPair {
    pub a: GraphNode,
    pub b: GraphNode,
    pub same_name: bool,
    pub field_jaccard: f32,
    pub shared_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeDupReport {
    pub types_analyzed: usize,
    pub total_pairs: usize,
    pub truncated: bool,
    pub pairs: Vec<TypeDupPair>,
}

struct Shape {
    fields: BTreeSet<String>,
}

fn shape_of(it: &StoredItem) -> Option<Shape> {
    let parsed: syn::Item = syn::parse_str(&it.body).ok()?;
    let fields: BTreeSet<String> = match parsed {
        syn::Item::Struct(s) => s
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let ty = f.ty.clone();
                let ty = quote_type(&ty);
                match &f.ident {
                    Some(id) => format!("{id}: {ty}"),
                    None => format!("{i}: {ty}"),
                }
            })
            .collect(),
        syn::Item::Enum(e) => e.variants.iter().map(|v| v.ident.to_string()).collect(),
        _ => return None,
    };
    Some(Shape { fields })
}

fn quote_type(ty: &syn::Type) -> String {
    use quote::ToTokens;
    ty.to_token_stream().to_string().replace(' ', "")
}

pub fn find_type_duplicates(store: &Store, policy: &RepoPolicy, crate_filter: Option<&str>, top_k: usize) -> Result<TypeDupReport> {
    let types: Vec<StoredItem> = store.type_items(false)?;
    let shapes: Vec<Option<Shape>> = types.iter().map(shape_of).collect();
    let mut by_field: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (it, sh)) in types.iter().zip(&shapes).enumerate() {
        by_name.entry(it.name.as_str()).or_default().push(i);
        for f in sh.iter().flat_map(|s| s.fields.iter()) {
            by_field.entry(f.as_str()).or_default().push(i);
        }
    }
    by_field.retain(|_, v| v.len() <= 40);
    let in_scope = |i: usize| crate_filter.is_none_or(|c| types[i].crate_name == c);
    let mut pairs: HashMap<(usize, usize), ()> = HashMap::new();
    for list in by_name.values().chain(by_field.values()) {
        for (x, &i) in list.iter().enumerate() {
            for &j in &list[x + 1..] {
                if i != j && (in_scope(i) || in_scope(j)) && types[i].kind == types[j].kind {
                    pairs.insert((i.min(j), i.max(j)), ());
                }
            }
        }
    }
    let mut out: Vec<TypeDupPair> = pairs
        .into_keys()
        .filter_map(|(i, j)| {
            let (a, b) = (shapes[i].as_ref()?, shapes[j].as_ref()?);
            let shared: Vec<String> = a.fields.intersection(&b.fields).cloned().collect();
            let union = a.fields.union(&b.fields).count().max(1);
            let jac = shared.len() as f32 / union as f32;
            let same_name = types[i].name == types[j].name;
            let strong = shared.len() >= 3 && jac >= policy.type_dup_threshold;
            let named = same_name && shared.len() >= 2 && types[i].kind != ItemKind::Enum;
            (strong || named).then(|| TypeDupPair {
                a: node(&types[i], "type"),
                b: node(&types[j], "type"),
                same_name,
                field_jaccard: jac,
                shared_fields: shared,
            })
        })
        .collect();
    out.sort_by(|p, q| q.shared_fields.len().cmp(&p.shared_fields.len()).then(q.field_jaccard.total_cmp(&p.field_jaccard)));
    let total = out.len();
    out.truncate(top_k.max(1));
    Ok(TypeDupReport { types_analyzed: types.len(), total_pairs: total, truncated: total > out.len(), pairs: out })
}
