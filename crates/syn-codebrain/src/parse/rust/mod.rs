mod edges;

use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::{Attribute, ImplItem, Item, TraitItem, Visibility as SynVis};

use crate::parse::{slice_lines, CodeEdge, CodeItem, EdgeKind, ItemKind, ItemSpec, Visibility};
use edges::{dedup_edges, edges_of, path_last, type_name};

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
    ctx.walk_items(&file.items, module_path, false);
    ctx.items
}

struct ExtractCtx<'a> {
    rel_path: &'a str,
    crate_name: &'a str,
    src: &'a str,
    items: Vec<CodeItem>,
}

struct Decl<'s> {
    name: String,
    kind: ItemKind,
    vis: Visibility,
    parent_type: Option<String>,
    impl_trait: Option<String>,
    span: proc_macro2::Span,
    signature: String,
    body: Option<String>,
    is_test: bool,
    edges: Vec<CodeEdge>,
    mod_path: &'s str,
}

impl<'a> ExtractCtx<'a> {
    fn walk_items(&mut self, items: &[Item], mod_path: &str, in_test: bool) {
        for item in items {
            match item {
                Item::Fn(f) => {
                    let start = decl_start(&f.vis, f.sig.span());
                    self.push(Decl {
                        name: f.sig.ident.to_string(),
                        kind: ItemKind::Fn,
                        vis: map_vis(&f.vis),
                        parent_type: None,
                        impl_trait: None,
                        span: f.span(),
                        signature: self.header(start, f.sig.span().end(), true),
                        body: None,
                        is_test: in_test || has_test_attr(&f.attrs),
                        edges: edges_of(|v| syn::visit::Visit::visit_item_fn(v, f)),
                        mod_path,
                    });
                }
                Item::Struct(s) => self.push(Decl {
                    name: s.ident.to_string(),
                    kind: ItemKind::Struct,
                    vis: map_vis(&s.vis),
                    parent_type: None,
                    impl_trait: None,
                    span: s.span(),
                    signature: self.header(decl_start(&s.vis, s.struct_token.span), s.span().end(), true),
                    body: None,
                    is_test: in_test,
                    edges: edges_of(|v| syn::visit::Visit::visit_item_struct(v, s)),
                    mod_path,
                }),
                Item::Enum(e) => self.push(Decl {
                    name: e.ident.to_string(),
                    kind: ItemKind::Enum,
                    vis: map_vis(&e.vis),
                    parent_type: None,
                    impl_trait: None,
                    span: e.span(),
                    signature: self.header(decl_start(&e.vis, e.enum_token.span), e.span().end(), true),
                    body: None,
                    is_test: in_test,
                    edges: edges_of(|v| syn::visit::Visit::visit_item_enum(v, e)),
                    mod_path,
                }),
                Item::Trait(t) => self.walk_trait(t, mod_path, in_test),
                Item::Type(t) => self.push_simple(&t.ident, ItemKind::TypeAlias, &t.vis, t.type_token.span, t.span(), in_test, mod_path),
                Item::Const(c) => self.push_simple(&c.ident, ItemKind::Const, &c.vis, c.const_token.span, c.span(), in_test, mod_path),
                Item::Static(s) => self.push_simple(&s.ident, ItemKind::Static, &s.vis, s.static_token.span, s.span(), in_test, mod_path),
                Item::Macro(m) => {
                    if let Some(ident) = &m.ident {
                        let name = ident.to_string();
                        self.push(Decl {
                            name: name.clone(),
                            kind: ItemKind::Macro,
                            vis: Visibility::Pub,
                            parent_type: None,
                            impl_trait: None,
                            span: m.span(),
                            signature: format!("macro_rules! {name}"),
                            body: None,
                            is_test: in_test,
                            edges: Vec::new(),
                            mod_path,
                        });
                    }
                }
                Item::Impl(imp) => self.walk_impl(imp, mod_path, in_test),
                Item::Mod(m) => {
                    if let Some((_, sub_items)) = &m.content {
                        let sub_mod = format!("{mod_path}::{}", m.ident);
                        let test = in_test || has_cfg_test(&m.attrs) || m.ident == "tests";
                        self.walk_items(sub_items, &sub_mod, test);
                    }
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_simple(
        &mut self,
        ident: &syn::Ident,
        kind: ItemKind,
        vis: &SynVis,
        kw: proc_macro2::Span,
        span: proc_macro2::Span,
        in_test: bool,
        mod_path: &str,
    ) {
        self.push(Decl {
            name: ident.to_string(),
            kind,
            vis: map_vis(vis),
            parent_type: None,
            impl_trait: None,
            span,
            signature: self.header(decl_start(vis, kw), span.end(), false),
            body: None,
            is_test: in_test,
            edges: Vec::new(),
            mod_path,
        });
    }

    fn walk_trait(&mut self, t: &syn::ItemTrait, mod_path: &str, in_test: bool) {
        let name = t.ident.to_string();
        let vis = map_vis(&t.vis);
        let mut sig_lines = vec![self.header(decl_start(&t.vis, t.trait_token.span), t.span().end(), true)];
        for ti in &t.items {
            let TraitItem::Fn(tf) = ti else { continue };
            let ms = tf.sig.span();
            let msig = self.header(ms.start(), ms.end(), true);
            sig_lines.push(format!("  {msig}"));
            if tf.default.is_some() {
                self.push(Decl {
                    name: tf.sig.ident.to_string(),
                    kind: ItemKind::Method,
                    vis,
                    parent_type: Some(name.clone()),
                    impl_trait: Some(name.clone()),
                    span: tf.span(),
                    signature: msig,
                    body: None,
                    is_test: in_test,
                    edges: edges_of(|v| syn::visit::Visit::visit_trait_item_fn(v, tf)),
                    mod_path,
                });
            }
        }
        self.push(Decl {
            name,
            kind: ItemKind::Trait,
            vis,
            parent_type: None,
            impl_trait: None,
            span: t.span(),
            signature: sig_lines.join("\n"),
            body: None,
            is_test: in_test,
            edges: Vec::new(),
            mod_path,
        });
    }

    fn walk_impl(&mut self, imp: &syn::ItemImpl, mod_path: &str, in_test: bool) {
        let self_ty = type_name(&imp.self_ty);
        let trait_name = imp.trait_.as_ref().map(|(_, p, _)| path_last(p));
        let mut method_sigs = Vec::new();
        for ii in &imp.items {
            let ImplItem::Fn(mf) = ii else { continue };
            let sig_span = mf.sig.span();
            let signature = self.header(decl_start(&mf.vis, sig_span), sig_span.end(), true);
            method_sigs.push(format!("  {signature}"));
            let mut edges = edges_of(|v| syn::visit::Visit::visit_impl_item_fn(v, mf));
            if let Some(tr) = &trait_name {
                edges.push(CodeEdge { kind: EdgeKind::Impls, target: tr.clone() });
                dedup_edges(&mut edges);
            }
            self.push(Decl {
                name: mf.sig.ident.to_string(),
                kind: ItemKind::Method,
                vis: if trait_name.is_some() { Visibility::Pub } else { map_vis(&mf.vis) },
                parent_type: Some(self_ty.clone()),
                impl_trait: trait_name.clone(),
                span: mf.span(),
                signature,
                body: None,
                is_test: in_test || has_test_attr(&mf.attrs),
                edges,
                mod_path,
            });
        }
        let Some(tr) = trait_name else { return };
        let header = format!("impl {tr} for {self_ty}");
        let body = std::iter::once(header.clone()).chain(method_sigs).collect::<Vec<_>>().join("\n");
        self.push(Decl {
            name: format!("{self_ty}::{tr}"),
            kind: ItemKind::Impl,
            vis: Visibility::Pub,
            parent_type: Some(self_ty.clone()),
            impl_trait: Some(tr.clone()),
            span: imp.span(),
            signature: header,
            body: Some(body),
            is_test: in_test,
            edges: vec![
                CodeEdge { kind: EdgeKind::Impls, target: tr },
                CodeEdge { kind: EdgeKind::UsesType, target: self_ty },
            ],
            mod_path,
        });
    }

    fn push(&mut self, d: Decl<'_>) {
        let start_line = d.span.start().line;
        let end_line = d.span.end().line;
        let body = d.body.unwrap_or_else(|| slice_lines(self.src, start_line, end_line));
        self.items.push(
            ItemSpec {
                rel_path: self.rel_path,
                crate_name: self.crate_name,
                module_path: d.mod_path,
                name: &d.name,
                kind: d.kind,
                visibility: d.vis,
                parent_type: d.parent_type,
                impl_trait: d.impl_trait,
                start_line,
                end_line,
                signature: d.signature,
                body,
                is_test: d.is_test,
                edges: d.edges,
            }
            .finish(),
        );
    }

    fn header(&self, start: LineColumn, end: LineColumn, cut_brace: bool) -> String {
        let raw = slice_span(self.src, start, end);
        let cut = if cut_brace { raw.split('{').next().unwrap_or(&raw) } else { raw.as_str() };
        let flat = cut.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
        if flat.len() > 280 {
            format!("{}...", &flat[..flat.floor_char_boundary(280)])
        } else {
            flat
        }
    }
}

fn decl_start(vis: &SynVis, fallback: proc_macro2::Span) -> LineColumn {
    match vis {
        SynVis::Inherited => fallback.start(),
        v => v.span().start(),
    }
}

fn slice_span(src: &str, start: LineColumn, end: LineColumn) -> String {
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

fn has_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        let p = a.path();
        p.is_ident("test") || p.is_ident("bench") || p.segments.last().is_some_and(|s| s.ident == "test")
    })
}

fn has_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.meta.require_list().is_ok_and(|l| l.tokens.to_string().split(|c: char| !c.is_alphanumeric()).any(|t| t == "test"))
    })
}

fn map_vis(v: &SynVis) -> Visibility {
    match v {
        SynVis::Public(_) => Visibility::Pub,
        SynVis::Restricted(r) if r.path.is_ident("crate") => Visibility::PubCrate,
        SynVis::Restricted(_) => Visibility::PubSuper,
        SynVis::Inherited => Visibility::Private,
    }
}
