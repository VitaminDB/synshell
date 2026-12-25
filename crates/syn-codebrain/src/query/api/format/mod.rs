use std::collections::BTreeSet;

use quote::ToTokens;
use syn::spanned::Spanned;
use syn::{Fields, Item, ItemEnum, ItemStruct, Type, Visibility as SynVis};

use crate::parse::rust::util::{has_cfg_test, slice_span};
use crate::parse::{ItemKind, Visibility};

pub(crate) fn is_non_api_rs_path(rel: &str) -> bool {
    rel == "build.rs" || rel.ends_with("/build.rs") || rel.contains("/src/bin/") || rel.starts_with("src/bin/")
}

pub(crate) fn is_api_item(file_path: &str, kind: ItemKind, vis: Visibility, is_test: bool, impl_trait: Option<&str>) -> bool {
    vis == Visibility::Pub
        && !is_test
        && file_path.ends_with(".rs")
        && !is_non_api_rs_path(file_path)
        && kind != ItemKind::Impl
        && !(kind == ItemKind::Method && impl_trait.is_some())
}

pub(crate) fn emit_api_lines(
    qualified_name: &str,
    name: &str,
    kind: ItemKind,
    signature: &str,
    body: &str,
    out: &mut BTreeSet<String>,
) {
    match kind {
        ItemKind::Struct => emit_struct_lines(qualified_name, name, signature, body, out),
        ItemKind::Enum => emit_enum_lines(qualified_name, name, signature, body, out),
        _ => {
            out.insert(format_api_line(qualified_name, kind, signature));
        }
    }
}

pub(crate) fn format_api_line(qualified_name: &str, kind: ItemKind, signature: &str) -> String {
    let sig = if kind == ItemKind::Trait {
        let mut lines = signature.lines().map(str::trim).filter(|l| !l.is_empty());
        let header = lines.next().unwrap_or("");
        let members: Vec<&str> = lines.map(|l| l.trim_end_matches(';').trim_end()).collect();
        if members.is_empty() {
            collapse_ws(header)
        } else {
            format!("{} {{ {} }}", collapse_ws(header), members.iter().map(|m| collapse_ws(m)).collect::<Vec<_>>().join("; "))
        }
    } else {
        collapse_ws(signature).trim_end_matches(';').trim_end().to_string()
    };
    format!("{qualified_name} | {sig}")
}

fn emit_struct_lines(qualified_name: &str, name: &str, signature: &str, body: &str, out: &mut BTreeSet<String>) {
    let Some(st) = find_struct(body, name) else {
        out.insert(format_api_line(qualified_name, ItemKind::Struct, signature));
        return;
    };
    let header = match &st.fields {
        Fields::Unnamed(_) => tuple_struct_header(body, &st),
        _ => collapse_ws(signature).trim_end_matches(';').trim_end().to_string(),
    };
    out.insert(format!("{qualified_name} | {header}"));
    for (idx, field) in st.fields.iter().enumerate() {
        if !matches!(field.vis, SynVis::Public(_)) || has_cfg_test(&field.attrs) {
            continue;
        }
        let ty = slice_ty(body, &field.ty);
        match &field.ident {
            Some(id) => {
                out.insert(format!("{qualified_name}.{id} | pub {id}: {ty}"));
            }
            None => {
                out.insert(format!("{qualified_name}.{idx} | pub {idx}: {ty}"));
            }
        }
    }
}

fn tuple_struct_header(body: &str, st: &ItemStruct) -> String {
    let mut header = format!("pub struct {}", st.ident);
    if !st.generics.params.is_empty() {
        let g = slice_node(body, &st.generics);
        let g = g.split(" where ").next().unwrap_or(&g).trim();
        header.push_str(g);
    }
    if let Some(wc) = &st.generics.where_clause {
        header.push(' ');
        header.push_str(&slice_node(body, wc));
    }
    header
}

fn emit_enum_lines(qualified_name: &str, name: &str, signature: &str, body: &str, out: &mut BTreeSet<String>) {
    out.insert(format_api_line(qualified_name, ItemKind::Enum, signature));
    let Some(en) = find_enum(body, name) else {
        return;
    };
    for v in &en.variants {
        if has_cfg_test(&v.attrs) {
            continue;
        }
        let vname = &v.ident;
        let line = match &v.fields {
            Fields::Unit => format!("{qualified_name}::{vname} | variant {vname}"),
            Fields::Unnamed(u) => {
                let tys: Vec<String> = u.unnamed.iter().map(|f| slice_ty(body, &f.ty)).collect();
                format!("{qualified_name}::{vname} | variant {vname}({})", tys.join(", "))
            }
            Fields::Named(n) => {
                let fs: Vec<String> = n
                    .named
                    .iter()
                    .map(|f| {
                        let fname = f.ident.as_ref().map(|i| i.to_string()).unwrap_or_default();
                        format!("{fname}: {}", slice_ty(body, &f.ty))
                    })
                    .collect();
                format!("{qualified_name}::{vname} | variant {vname} {{ {} }}", fs.join(", "))
            }
        };
        out.insert(line);
    }
}

fn find_struct(body: &str, name: &str) -> Option<ItemStruct> {
    if let Ok(st) = syn::parse_str::<ItemStruct>(body) {
        return Some(st);
    }
    let file = syn::parse_file(body).ok()?;
    file.items.into_iter().find_map(|it| match it {
        Item::Struct(s) if s.ident == name => Some(s),
        _ => None,
    })
}

fn find_enum(body: &str, name: &str) -> Option<ItemEnum> {
    if let Ok(en) = syn::parse_str::<ItemEnum>(body) {
        return Some(en);
    }
    let file = syn::parse_file(body).ok()?;
    file.items.into_iter().find_map(|it| match it {
        Item::Enum(e) if e.ident == name => Some(e),
        _ => None,
    })
}

fn slice_ty(body: &str, ty: &Type) -> String {
    slice_node(body, ty)
}

fn slice_node<T: Spanned + ToTokens>(body: &str, node: &T) -> String {
    let sp = node.span();
    let raw = slice_span(body, sp.start(), sp.end());
    let flat = collapse_ws(&raw);
    if flat.is_empty() {
        collapse_ws(&node.to_token_stream().to_string())
    } else {
        flat
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
