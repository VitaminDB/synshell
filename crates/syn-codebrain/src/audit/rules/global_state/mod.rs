use std::collections::{HashMap, HashSet};

use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprMethodCall, GenericArgument, Item, ItemFn, ItemImpl, ItemMacro, ItemMod, ItemStatic, PathArguments, StaticMutability, StmtMacro, Type, Visibility};

use crate::audit::PolicyViolation;
use crate::parse::rust::util::{has_cfg_test, has_test_attr};

pub fn check_global_mutable_state(rel: &str, src: &str, is_lib_crate: bool, include_tests: bool) -> Vec<PolicyViolation> {
    if !is_lib_crate || !rel.ends_with(".rs") || is_non_lib_rs_path(rel) || !may_have_static_or_tl(src) {
        return Vec::new();
    }
    let Ok(file) = syn::parse_file(src) else {
        return Vec::new();
    };
    let mut aliases = HashMap::new();
    collect_type_aliases(&file.items, &mut aliases);
    let mut set_targets = HashSet::new();
    let mut set_finder = SetCallFinder { targets: &mut set_targets };
    set_finder.visit_file(&file);

    let mut visitor = GlobalStateVisitor {
        rel,
        include_tests,
        aliases: &aliases,
        set_targets: &set_targets,
        out: Vec::new(),
    };
    visitor.visit_file(&file);
    visitor.out
}

fn is_non_lib_rs_path(rel: &str) -> bool {
    rel == "build.rs" || rel.ends_with("/build.rs") || rel.contains("/src/bin/") || rel.starts_with("src/bin/")
}

fn may_have_static_or_tl(src: &str) -> bool {
    if src.contains("thread_local!") || src.contains("thread_local !") {
        return true;
    }
    let bytes = src.as_bytes();
    let needle = b"static";
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let prev_ok = i == 0 || !matches!(bytes[i - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'\'');
            let next_ok = i + needle.len() == bytes.len()
                || !matches!(bytes[i + needle.len()], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_');
            if prev_ok && next_ok {
                return true;
            }
            i += needle.len();
        } else {
            i += 1;
        }
    }
    false
}

fn collect_type_aliases<'a>(items: &'a [Item], out: &mut HashMap<String, &'a Type>) {
    for item in items {
        match item {
            Item::Type(t) => {
                out.insert(t.ident.to_string(), &t.ty);
            }
            Item::Mod(m) => {
                if let Some((_, sub)) = &m.content {
                    collect_type_aliases(sub, out);
                }
            }
            _ => {}
        }
    }
}

struct SetCallFinder<'a> {
    targets: &'a mut HashSet<String>,
}

impl<'ast> Visit<'ast> for SetCallFinder<'_> {
    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        if node.method == "set" {
            if let Expr::Path(p) = &*node.receiver {
                if let Some(seg) = p.path.segments.last() {
                    self.targets.insert(seg.ident.to_string());
                }
            }
        }
        syn::visit::visit_expr_method_call(self, node);
    }
}

struct GlobalStateVisitor<'a> {
    rel: &'a str,
    include_tests: bool,
    aliases: &'a HashMap<String, &'a Type>,
    set_targets: &'a HashSet<String>,
    out: Vec<PolicyViolation>,
}

impl<'ast> Visit<'ast> for GlobalStateVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !self.include_tests && (has_cfg_test(&node.attrs) || node.ident == "tests") {
            return;
        }
        syn::visit::visit_item_mod(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if !self.include_tests && (has_cfg_test(&node.attrs) || has_test_attr(&node.attrs)) {
            return;
        }
        syn::visit::visit_item_fn(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if !self.include_tests && has_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_impl(self, node);
    }

    fn visit_item_static(&mut self, node: &'ast ItemStatic) {
        if !self.include_tests && has_cfg_test(&node.attrs) {
            return;
        }
        self.inspect_static(node, false);
        syn::visit::visit_item_static(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast ItemMacro) {
        if !self.include_tests && has_cfg_test(&node.attrs) {
            return;
        }
        if is_thread_local_macro(&node.mac.path) {
            self.inspect_thread_local(&node.mac.tokens, node.span().start().line);
        }
        syn::visit::visit_item_macro(self, node);
    }

    fn visit_stmt_macro(&mut self, node: &'ast StmtMacro) {
        if !self.include_tests && has_cfg_test(&node.attrs) {
            return;
        }
        if is_thread_local_macro(&node.mac.path) {
            self.inspect_thread_local(&node.mac.tokens, node.span().start().line);
        }
        syn::visit::visit_stmt_macro(self, node);
    }
}

impl GlobalStateVisitor<'_> {
    fn inspect_static(&mut self, st: &ItemStatic, in_thread_local: bool) {
        let name = st.ident.to_string();
        let is_mut = matches!(st.mutability, StaticMutability::Mut(_));
        let is_pub = matches!(st.vis, Visibility::Public(_));
        let reason = if is_mut {
            Some("static mut")
        } else if in_thread_local {
            Some("thread_local")
        } else {
            match classify_type(&st.ty, self.aliases, 0) {
                TyMut::Interior(kind) => Some(kind),
                TyMut::OnceLock if is_pub || self.set_targets.contains(&name) => Some("OnceLock"),
                TyMut::OnceLock | TyMut::Immutable => None,
            }
        };
        let Some(kind) = reason else { return };
        let vis_str = match &st.vis {
            Visibility::Public(_) => "pub ",
            Visibility::Restricted(_) => "pub(...) ",
            Visibility::Inherited => "",
        };
        let prefix = if in_thread_local { "thread_local " } else { "" };
        let mut_kw = if is_mut { "mut " } else { "" };
        let ty_str = compact_ty(&st.ty);
        self.out.push(PolicyViolation {
            severity: "warning".into(),
            rule: "global_mutable_state".into(),
            file: self.rel.to_string(),
            line: st.span().start().line,
            message: format!("{prefix}{vis_str}static {mut_kw}{name}: {ty_str} [{kind}]"),
        });
    }

    fn inspect_thread_local(&mut self, tokens: &proc_macro2::TokenStream, fallback_line: usize) {
        let parsed = syn::parse::Parser::parse2(parse_tl_statics, tokens.clone());
        match parsed {
            Ok(statics) if !statics.is_empty() => {
                for st in &statics {
                    if !self.include_tests && has_cfg_test(&st.attrs) {
                        continue;
                    }
                    self.inspect_static(st, true);
                }
            }
            _ => {
                self.out.push(PolicyViolation {
                    severity: "warning".into(),
                    rule: "global_mutable_state".into(),
                    file: self.rel.to_string(),
                    line: fallback_line,
                    message: "thread_local! [thread_local]".into(),
                });
            }
        }
    }
}

fn parse_tl_statics(input: syn::parse::ParseStream<'_>) -> syn::Result<Vec<ItemStatic>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let attrs = input.call(syn::Attribute::parse_outer)?;
        let vis: Visibility = input.parse()?;
        let static_token: syn::Token![static] = input.parse()?;
        let ident: syn::Ident = input.parse()?;
        let colon_token: syn::Token![:] = input.parse()?;
        let ty: Type = input.parse()?;
        let eq_token: syn::Token![=] = input.parse()?;
        let expr: Expr = input.parse()?;
        let semi_token = if input.peek(syn::Token![;]) {
            input.parse()?
        } else {
            syn::Token![;](ident.span())
        };
        out.push(ItemStatic {
            attrs,
            vis,
            static_token,
            mutability: StaticMutability::None,
            ident,
            colon_token,
            ty: Box::new(ty),
            eq_token,
            expr: Box::new(expr),
            semi_token,
        });
    }
    Ok(out)
}

fn is_thread_local_macro(path: &syn::Path) -> bool {
    path.segments.last().is_some_and(|s| s.ident == "thread_local")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TyMut {
    Interior(&'static str),
    OnceLock,
    Immutable,
}

fn classify_type(ty: &Type, aliases: &HashMap<String, &Type>, depth: usize) -> TyMut {
    if depth > 8 {
        return TyMut::Immutable;
    }
    match ty {
        Type::Path(tp) => {
            let mut has_once = false;
            if let Some(seg) = tp.path.segments.last() {
                let id = seg.ident.to_string();
                if let Some(k) = interior_mut_kind(&id) {
                    return TyMut::Interior(k);
                }
                if id == "OnceLock" || id == "OnceCell" {
                    has_once = true;
                }
                if let Some(aliased) = aliases.get(&id) {
                    let sub = classify_type(aliased, aliases, depth + 1);
                    if sub != TyMut::Immutable {
                        return sub;
                    }
                }
                if let PathArguments::AngleBracketed(ab) = &seg.arguments {
                    for arg in &ab.args {
                        if let GenericArgument::Type(inner) = arg {
                            match classify_type(inner, aliases, depth + 1) {
                                TyMut::Interior(k) => return TyMut::Interior(k),
                                TyMut::OnceLock => has_once = true,
                                TyMut::Immutable => {}
                            }
                        }
                    }
                }
            }
            if has_once { TyMut::OnceLock } else { TyMut::Immutable }
        }
        Type::Array(a) => classify_type(&a.elem, aliases, depth + 1),
        Type::Slice(s) => classify_type(&s.elem, aliases, depth + 1),
        Type::Reference(r) => classify_type(&r.elem, aliases, depth + 1),
        Type::Tuple(t) => {
            let mut has_once = false;
            for el in &t.elems {
                match classify_type(el, aliases, depth + 1) {
                    TyMut::Interior(k) => return TyMut::Interior(k),
                    TyMut::OnceLock => has_once = true,
                    TyMut::Immutable => {}
                }
            }
            if has_once { TyMut::OnceLock } else { TyMut::Immutable }
        }
        Type::Paren(p) => classify_type(&p.elem, aliases, depth + 1),
        Type::Group(g) => classify_type(&g.elem, aliases, depth + 1),
        _ => TyMut::Immutable,
    }
}

fn interior_mut_kind(ident: &str) -> Option<&'static str> {
    if ident.starts_with("Atomic")
        && matches!(
            ident,
            "AtomicBool"
                | "AtomicI8"
                | "AtomicI16"
                | "AtomicI32"
                | "AtomicI64"
                | "AtomicIsize"
                | "AtomicU8"
                | "AtomicU16"
                | "AtomicU32"
                | "AtomicU64"
                | "AtomicUsize"
                | "AtomicPtr"
        )
    {
        return Some("Atomic");
    }
    match ident {
        "Mutex" => Some("Mutex"),
        "RwLock" => Some("RwLock"),
        "RefCell" => Some("RefCell"),
        "Cell" => Some("Cell"),
        "UnsafeCell" => Some("UnsafeCell"),
        _ => None,
    }
}

fn compact_ty(ty: &Type) -> String {
    let raw = ty.to_token_stream().to_string();
    let flat: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() > 96 {
        format!("{}...", &flat[..flat.floor_char_boundary(96)])
    } else {
        flat
    }
}

#[cfg(test)]
mod tests {
    use super::check_global_mutable_state;

    #[test]
    fn detects_mutable_globals_and_ignores_immutable_tables_and_regex() {
        let src = r#"
use std::sync::{Mutex, RwLock, OnceLock};
use std::sync::atomic::AtomicBool;
use std::cell::{Cell, RefCell};

pub static TABLE: &[&str] = &["a", "b"];
static RE: OnceLock<String> = OnceLock::new();
fn use_re() -> &'static str { RE.get_or_init(|| "ok".into()) }

pub static mut RAW: u32 = 0;
pub static FLAG: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<u32>> = Mutex::new(None);
static MAP: OnceLock<RwLock<Vec<u32>>> = OnceLock::new();
pub static HOOK: OnceLock<fn() -> bool> = OnceLock::new();
static PROVIDER: OnceLock<fn()> = OnceLock::new();
pub fn set_provider(f: fn()) { let _ = PROVIDER.set(f); }

type Cache = Mutex<Vec<u8>>;
fn cached() {
    static C: OnceLock<Cache> = OnceLock::new();
    let _ = &C;
}

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);
}
"#;
        let v = check_global_mutable_state("crates/demo/src/lib.rs", src, true, false);
        let msgs: Vec<&str> = v.iter().map(|x| x.message.as_str()).collect();
        assert_eq!(msgs.len(), 9, "got: {msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("RAW") && m.contains("[static mut]")));
        assert!(msgs.iter().any(|m| m.contains("FLAG") && m.contains("[Atomic]")));
        assert!(msgs.iter().any(|m| m.contains("STATE") && m.contains("[Mutex]")));
        assert!(msgs.iter().any(|m| m.contains("MAP") && m.contains("[RwLock]")));
        assert!(msgs.iter().any(|m| m.contains("HOOK") && m.contains("[OnceLock]")));
        assert!(msgs.iter().any(|m| m.contains("PROVIDER") && m.contains("[OnceLock]")));
        assert!(msgs.iter().any(|m| m.contains("static C:") && m.contains("[Mutex]")));
        assert!(msgs.iter().any(|m| m.contains("DEPTH") && m.contains("[thread_local]")));
        assert!(msgs.iter().any(|m| m.contains("BUF") && m.contains("[thread_local]")));

        let bin_v = check_global_mutable_state("app/src/main.rs", src, false, false);
        assert!(bin_v.is_empty());
    }
}
