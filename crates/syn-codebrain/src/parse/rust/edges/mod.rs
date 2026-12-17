use std::collections::BTreeSet;

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMatch, ExprMethodCall, Macro, Pat, Path, Token, Type, TypePath};

use crate::parse::{CodeEdge, EdgeKind};

#[derive(Default)]
pub struct BodyVisitor {
    pub edges: Vec<CodeEdge>,
}

pub fn edges_of(f: impl FnOnce(&mut BodyVisitor)) -> Vec<CodeEdge> {
    let mut v = BodyVisitor::default();
    f(&mut v);
    dedup_edges(&mut v.edges);
    v.edges
}

impl<'ast> Visit<'ast> for BodyVisitor {
    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if let Expr::Path(ep) = &*node.func {
            let target = path_full(&ep.path);
            if !target.is_empty() {
                self.edges.push(CodeEdge { kind: EdgeKind::Calls, target });
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.edges.push(CodeEdge {
            kind: EdgeKind::Calls,
            target: format!(".{}", node.method),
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
            self.edges.push(CodeEdge { kind: EdgeKind::UsesType, target: name });
        }
        visit::visit_type_path(self, node);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if let Ok(args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            for e in &args {
                self.visit_expr(e);
            }
        } else if let Ok(block) = mac.parse_body_with(syn::Block::parse_within) {
            for s in &block {
                self.visit_stmt(s);
            }
        }
        visit::visit_macro(self, mac);
    }
}

fn collect_pat_enum(pat: &Pat, edges: &mut Vec<CodeEdge>) {
    let path = match pat {
        Pat::TupleStruct(ts) => Some(&ts.path),
        Pat::Struct(st) => Some(&st.path),
        Pat::Path(pp) => Some(&pp.path),
        Pat::Or(or_pat) => {
            for c in &or_pat.cases {
                collect_pat_enum(c, edges);
            }
            None
        }
        _ => None,
    };
    if let Some(en) = path.and_then(enum_from_path) {
        edges.push(CodeEdge { kind: EdgeKind::Matches, target: en });
    }
}

fn enum_from_path(p: &Path) -> Option<String> {
    let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    if segs.len() < 2 {
        return None;
    }
    let ty = &segs[segs.len() - 2];
    (ty.chars().next().is_some_and(|c| c.is_uppercase()) && ty != "Self").then(|| ty.clone())
}

pub fn dedup_edges(edges: &mut Vec<CodeEdge>) {
    let mut seen = BTreeSet::new();
    edges.retain(|e| seen.insert((e.kind.as_str(), e.target.clone())));
}

pub fn path_last(p: &Path) -> String {
    p.segments.last().map(|s| s.ident.to_string()).unwrap_or_default()
}

fn path_full(p: &Path) -> String {
    p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::")
}

pub fn type_name(ty: &Type) -> String {
    match ty {
        Type::Path(tp) => path_last(&tp.path),
        Type::Reference(r) => type_name(&r.elem),
        Type::Slice(s) => format!("[{}]", type_name(&s.elem)),
        Type::TraitObject(t) => t
            .bounds
            .iter()
            .find_map(|b| match b {
                syn::TypeParamBound::Trait(tb) => Some(format!("dyn {}", path_last(&tb.path))),
                _ => None,
            })
            .unwrap_or_else(|| "dyn".into()),
        _ => "Unknown".into(),
    }
}

fn is_interesting_type(name: &str) -> bool {
    name.len() >= 2
        && name.chars().next().is_some_and(|c| c.is_uppercase())
        && !matches!(
            name,
            "Self" | "Option" | "Result" | "Vec" | "String" | "Box" | "Arc" | "Rc" | "HashMap"
                | "HashSet" | "BTreeMap" | "BTreeSet" | "Some" | "None" | "Ok" | "Err" | "Path"
                | "PathBuf" | "Cow" | "Mutex" | "RwLock" | "Cell" | "RefCell" | "Pin"
        )
}
