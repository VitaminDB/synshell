use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::{Attribute, UseTree, Visibility as SynVis};

use crate::parse::Visibility;

pub(super) fn decl_start(vis: &SynVis, fallback: proc_macro2::Span) -> LineColumn {
    match vis {
        SynVis::Inherited => fallback.start(),
        v => v.span().start(),
    }
}

pub(crate) fn slice_span(src: &str, start: LineColumn, end: LineColumn) -> String {
    let mut out = String::new();
    for (idx, line) in src.lines().enumerate() {
        let ln = idx + 1;
        if ln < start.line || ln > end.line {
            continue;
        }
        let from = if ln == start.line { start.column } else { 0 };
        let to = if ln == end.line { end.column } else { usize::MAX };
        out.extend(line.chars().skip(from).take(to.saturating_sub(from)));
        if ln != end.line {
            out.push('\n');
        }
    }
    out
}

pub(super) fn has_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        let p = a.path();
        p.is_ident("test") || p.is_ident("bench") || p.segments.last().is_some_and(|s| s.ident == "test")
    })
}

pub(crate) fn has_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.meta.require_list().is_ok_and(|l| l.tokens.to_string().split(|c: char| !c.is_alphanumeric()).any(|t| t == "test"))
    })
}

pub(super) fn has_macro_export(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("macro_export"))
}

pub(super) fn vis_prefix(v: Visibility) -> &'static str {
    match v {
        Visibility::Pub => "pub ",
        Visibility::PubCrate => "pub(crate) ",
        Visibility::PubSuper => "pub(super) ",
        Visibility::Private => "",
    }
}

pub(super) fn map_vis(v: &SynVis) -> Visibility {
    match v {
        SynVis::Public(_) => Visibility::Pub,
        SynVis::Restricted(r) if r.path.is_ident("crate") => Visibility::PubCrate,
        SynVis::Restricted(_) => Visibility::PubSuper,
        SynVis::Inherited => Visibility::Private,
    }
}

pub(super) fn flatten_use_tree(tree: &UseTree, prefix: &str, out: &mut Vec<(String, String)>) {
    match tree {
        UseTree::Path(p) => {
            let next = join_use_prefix(prefix, &p.ident.to_string());
            flatten_use_tree(&p.tree, &next, out);
        }
        UseTree::Name(n) => {
            let ident = n.ident.to_string();
            if ident == "self" {
                let name = prefix.rsplit("::").next().filter(|s| !s.is_empty()).unwrap_or("self").to_string();
                let path = if prefix.is_empty() { "self".to_string() } else { prefix.to_string() };
                out.push((name, path));
            } else {
                let path = join_use_prefix(prefix, &ident);
                out.push((ident, path));
            }
        }
        UseTree::Rename(r) => {
            let ident = r.ident.to_string();
            let rename = r.rename.to_string();
            let target = if ident == "self" {
                if prefix.is_empty() { "self".to_string() } else { prefix.to_string() }
            } else {
                join_use_prefix(prefix, &ident)
            };
            out.push((rename.clone(), format!("{target} as {rename}")));
        }
        UseTree::Glob(_) => {
            let path = join_use_prefix(prefix, "*");
            out.push(("*".to_string(), path));
        }
        UseTree::Group(g) => {
            for item in &g.items {
                flatten_use_tree(item, prefix, out);
            }
        }
    }
}

fn join_use_prefix(prefix: &str, seg: &str) -> String {
    if prefix.is_empty() {
        seg.to_string()
    } else if prefix == "::" {
        format!("::{seg}")
    } else {
        format!("{prefix}::{seg}")
    }
}
