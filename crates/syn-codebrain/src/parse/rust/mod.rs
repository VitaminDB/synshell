use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    ExprCall, ExprMatch, ExprMethodCall, ImplItem, Item, Pat, Path, TraitItem, Type, TypePath,
    Visibility as SynVis,
};

use crate::parse::{
    normalize_code_tokens, slice_lines, CodeEdge, CodeItem, EdgeKind, ItemKind, Visibility,
};

pub fn parse_rust(rel_path: &str, crate_name: &str, module_path: &str, src: &str) -> Vec<CodeItem> {
    let Ok(file) = syn::parse_file(src) else {
        return crate::parse::generic::parse_generic(rel_path, crate_name, module_path, src, "rs");
    };
    let mut ctx = ExtractCtx {
        rel_path,
        crate_name,
        src,
        items: Vec::new(),
    };
    ctx.walk_items(&file.items, module_path);
    ctx.items
}

struct ExtractCtx<'a> {
    rel_path: &'a str,
    crate_name: &'a str,
    src: &'a str,
    items: Vec<CodeItem>,
}

impl<'a> ExtractCtx<'a> {
    fn walk_items(&mut self, items: &[Item], mod_path: &str) {
        for item in items {
            match item {
                Item::Fn(f) => {
                    let name = f.sig.ident.to_string();
                    let span = f.span();
                    let sig_span = f.sig.span();
                    let mut edges = collect_edges_fn(f);
                    dedup_edges(&mut edges);
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Fn,
                        map_vis(&f.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        slice_signature(self.src, span.start().line, sig_span.end().line),
                        edges,
                    );
                }
                Item::Struct(s) => {
                    let name = s.ident.to_string();
                    let span = s.span();
                    let mut edges = Vec::new();
                    collect_type_edges_struct(s, &mut edges);
                    dedup_edges(&mut edges);
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Struct,
                        map_vis(&s.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        first_header_line(self.src, span.start().line, span.end().line),
                        edges,
                    );
                }
                Item::Enum(e) => {
                    let name = e.ident.to_string();
                    let span = e.span();
                    let mut edges = Vec::new();
                    collect_type_edges_enum(e, &mut edges);
                    dedup_edges(&mut edges);
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Enum,
                        map_vis(&e.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        first_header_line(self.src, span.start().line, span.end().line),
                        edges,
                    );
                }
                Item::Trait(t) => {
                    let name = t.ident.to_string();
                    let span = t.span();
                    let vis = map_vis(&t.vis);
                    let mut sig_lines = vec![first_header_line(
                        self.src,
                        span.start().line,
                        span.end().line,
                    )];
                    for ti in &t.items {
                        if let TraitItem::Fn(tf) = ti {
                            let ms = tf.sig.span();
                            sig_lines.push(format!(
                                "  {}",
                                slice_signature(self.src, ms.start().line, ms.end().line)
                            ));
                            if tf.default.is_some() {
                                let mname = tf.sig.ident.to_string();
                                let full_span = tf.span();
                                let mut edges = collect_edges_trait_fn(tf);
                                dedup_edges(&mut edges);
                                self.push_item(
                                    mod_path,
                                    &mname,
                                    ItemKind::Method,
                                    vis,
                                    Some(name.clone()),
                                    Some(name.clone()),
                                    full_span.start().line,
                                    full_span.end().line,
                                    slice_signature(self.src, ms.start().line, ms.end().line),
                                    edges,
                                );
                            }
                        }
                    }
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Trait,
                        vis,
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        sig_lines.join("\n"),
                        Vec::new(),
                    );
                }
                Item::Type(t) => {
                    let name = t.ident.to_string();
                    let span = t.span();
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::TypeAlias,
                        map_vis(&t.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        slice_lines(self.src, span.start().line, span.end().line),
                        Vec::new(),
                    );
                }
                Item::Const(c) => {
                    let name = c.ident.to_string();
                    let span = c.span();
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Const,
                        map_vis(&c.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        first_header_line(self.src, span.start().line, span.end().line),
                        Vec::new(),
                    );
                }
                Item::Static(s) => {
                    let name = s.ident.to_string();
                    let span = s.span();
                    self.push_item(
                        mod_path,
                        &name,
                        ItemKind::Static,
                        map_vis(&s.vis),
                        None,
                        None,
                        span.start().line,
                        span.end().line,
                        first_header_line(self.src, span.start().line, span.end().line),
                        Vec::new(),
                    );
                }
                Item::Macro(m) => {
                    if let Some(ident) = &m.ident {
                        let name = ident.to_string();
                        let span = m.span();
                        self.push_item(
                            mod_path,
                            &name,
                            ItemKind::Macro,
                            Visibility::Pub,
                            None,
                            None,
                            span.start().line,
                            span.end().line,
                            format!("macro_rules! {name}"),
                            Vec::new(),
                        );
                    }
                }
                Item::Impl(imp) => {
                    let self_ty = type_name(&imp.self_ty);
                    let trait_name = imp.trait_.as_ref().map(|(_, p, _)| path_last(p));
                    if let Some(tr) = &trait_name {
                        let span = imp.span();
                        let impl_name = format!("{self_ty}::{tr}");
                        let edges = vec![
                            CodeEdge {
                                kind: EdgeKind::Impls,
                                target: tr.clone(),
                            },
                            CodeEdge {
                                kind: EdgeKind::UsesType,
                                target: self_ty.clone(),
                            },
                        ];
                        self.push_item(
                            mod_path,
                            &impl_name,
                            ItemKind::Impl,
                            Visibility::Pub,
                            Some(self_ty.clone()),
                            Some(tr.clone()),
                            span.start().line,
                            span.end().line,
                            format!("impl {tr} for {self_ty}"),
                            edges,
                        );
                    }
                    for ii in &imp.items {
                        if let ImplItem::Fn(mf) = ii {
                            let mname = mf.sig.ident.to_string();
                            let span = mf.span();
                            let sig_span = mf.sig.span();
                            let vis = if trait_name.is_some() {
                                Visibility::Pub
                            } else {
                                map_vis(&mf.vis)
                            };
                            let mut edges = collect_edges_impl_fn(mf);
                            if let Some(tr) = &trait_name {
                                edges.push(CodeEdge {
                                    kind: EdgeKind::Impls,
                                    target: tr.clone(),
                                });
                            }
                            dedup_edges(&mut edges);
                            self.push_item(
                                mod_path,
                                &mname,
                                ItemKind::Method,
                                vis,
                                Some(self_ty.clone()),
                                trait_name.clone(),
                                span.start().line,
                                span.end().line,
                                slice_signature(self.src, span.start().line, sig_span.end().line),
                                edges,
                            );
                        }
                    }
                }
                Item::Mod(m) => {
                    if let Some((_, sub_items)) = &m.content {
                        let sub_mod = format!("{mod_path}::{}", m.ident);
                        self.walk_items(sub_items, &sub_mod);
                    }
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_item(
        &mut self,
        mod_path: &str,
        name: &str,
        kind: ItemKind,
        visibility: Visibility,
        parent_type: Option<String>,
        impl_trait: Option<String>,
        start_line: usize,
        end_line: usize,
        signature: String,
        edges: Vec<CodeEdge>,
    ) {
        let qualified_name = match &parent_type {
            Some(pt) if kind == ItemKind::Method => format!("{mod_path}::{pt}::{name}"),
            _ => format!("{mod_path}::{name}"),
        };
        let body = slice_lines(self.src, start_line, end_line);
        let body_hash = blake3::hash(body.as_bytes()).to_hex().to_string();
        let (norm_hash, norm_tokens) = normalize_code_tokens(&body);
        let id = format!(
            "{}:{}:{}:{}",
            self.rel_path,
            kind.as_str(),
            qualified_name,
            start_line
        );
        self.items.push(CodeItem {
            id,
            crate_name: self.crate_name.to_string(),
            file_path: self.rel_path.to_string(),
            module_path: mod_path.to_string(),
            name: name.to_string(),
            qualified_name,
            kind,
            visibility,
            parent_type,
            impl_trait,
            start_line,
            end_line,
            signature,
            body,
            body_hash,
            norm_hash,
            norm_tokens,
            edges,
        });
    }
}

struct BodyVisitor {
    edges: Vec<CodeEdge>,
}

impl<'ast> Visit<'ast> for BodyVisitor {
    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if let syn::Expr::Path(ep) = &*node.func {
            let target = path_compact(&ep.path);
            if !target.is_empty() {
                self.edges.push(CodeEdge {
                    kind: EdgeKind::Calls,
                    target,
                });
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.edges.push(CodeEdge {
            kind: EdgeKind::Calls,
            target: node.method.to_string(),
        });
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
        for arm in &node.arms {
            collect_pat_enum(&arm.pat, &mut self.edges);
        }
        visit::visit_expr_match(self, node);
    }

    fn visit_type_path(&mut self, node: &'ast TypePath) {
        let name = path_last(&node.path);
        if is_interesting_type(&name) {
            self.edges.push(CodeEdge {
                kind: EdgeKind::UsesType,
                target: name,
            });
        }
        visit::visit_type_path(self, node);
    }
}

fn collect_pat_enum(pat: &Pat, edges: &mut Vec<CodeEdge>) {
    match pat {
        Pat::TupleStruct(ts) => {
            if let Some(en) = enum_from_path(&ts.path) {
                edges.push(CodeEdge {
                    kind: EdgeKind::Matches,
                    target: en,
                });
            }
        }
        Pat::Struct(st) => {
            if let Some(en) = enum_from_path(&st.path) {
                edges.push(CodeEdge {
                    kind: EdgeKind::Matches,
                    target: en,
                });
            }
        }
        Pat::Path(pp) => {
            if let Some(en) = enum_from_path(&pp.path) {
                edges.push(CodeEdge {
                    kind: EdgeKind::Matches,
                    target: en,
                });
            }
        }
        Pat::Or(or_pat) => {
            for c in &or_pat.cases {
                collect_pat_enum(c, edges);
            }
        }
        _ => {}
    }
}

fn enum_from_path(p: &Path) -> Option<String> {
    let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    if segs.len() >= 2 {
        let ty = &segs[segs.len() - 2];
        if ty.chars().next().is_some_and(|c| c.is_uppercase()) && ty != "Self" {
            return Some(ty.clone());
        }
    }
    None
}

fn collect_edges_fn(f: &syn::ItemFn) -> Vec<CodeEdge> {
    let mut v = BodyVisitor { edges: Vec::new() };
    v.visit_item_fn(f);
    v.edges
}

fn collect_edges_impl_fn(f: &syn::ImplItemFn) -> Vec<CodeEdge> {
    let mut v = BodyVisitor { edges: Vec::new() };
    v.visit_impl_item_fn(f);
    v.edges
}

fn collect_edges_trait_fn(f: &syn::TraitItemFn) -> Vec<CodeEdge> {
    let mut v = BodyVisitor { edges: Vec::new() };
    v.visit_trait_item_fn(f);
    v.edges
}

fn collect_type_edges_struct(s: &syn::ItemStruct, edges: &mut Vec<CodeEdge>) {
    let mut v = BodyVisitor { edges: Vec::new() };
    v.visit_item_struct(s);
    edges.extend(v.edges);
}

fn collect_type_edges_enum(e: &syn::ItemEnum, edges: &mut Vec<CodeEdge>) {
    let mut v = BodyVisitor { edges: Vec::new() };
    v.visit_item_enum(e);
    edges.extend(v.edges);
}

fn dedup_edges(edges: &mut Vec<CodeEdge>) {
    let mut seen = BTreeSet::new();
    edges.retain(|e| seen.insert((e.kind.as_str(), e.target.clone())));
}

fn map_vis(v: &SynVis) -> Visibility {
    match v {
        SynVis::Public(_) => Visibility::Pub,
        SynVis::Restricted(_) => Visibility::PubCrate,
        SynVis::Inherited => Visibility::Private,
    }
}

fn path_last(p: &Path) -> String {
    p.segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default()
}

fn path_compact(p: &Path) -> String {
    let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    if segs.len() <= 2 {
        segs.join("::")
    } else {
        segs[segs.len() - 2..].join("::")
    }
}

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Path(tp) => path_last(&tp.path),
        Type::Reference(r) => type_name(&r.elem),
        Type::Slice(s) => format!("[{}]", type_name(&s.elem)),
        _ => "Unknown".into(),
    }
}

fn is_interesting_type(name: &str) -> bool {
    if name.len() < 2 {
        return false;
    }
    if !name.chars().next().is_some_and(|c| c.is_uppercase()) {
        return false;
    }
    !matches!(
        name,
        "Self"
            | "Option"
            | "Result"
            | "Vec"
            | "String"
            | "Box"
            | "Arc"
            | "Rc"
            | "HashMap"
            | "HashSet"
            | "BTreeMap"
            | "BTreeSet"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
            | "Path"
            | "PathBuf"
            | "Cow"
            | "Mutex"
            | "RwLock"
            | "Cell"
            | "RefCell"
            | "Pin"
    )
}

fn slice_signature(src: &str, start_line: usize, sig_end_line: usize) -> String {
    let raw = slice_lines(src, start_line, sig_end_line);
    let trimmed = raw
        .split('{')
        .next()
        .unwrap_or(&raw)
        .trim()
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    if trimmed.len() > 280 {
        format!("{}...", &trimmed[..trimmed.floor_char_boundary(280)])
    } else {
        trimmed
    }
}

fn first_header_line(src: &str, start_line: usize, end_line: usize) -> String {
    let end = end_line.min(start_line + 3);
    slice_signature(src, start_line, end)
}
