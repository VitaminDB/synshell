pub mod cargo;
pub mod generic;
pub mod norm;
pub mod rust;

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use norm::{jaccard_sets, jaccard_shingles, normalize_code_tokens, token_shingles};

pub const PARSE_VERSION: &str = "5";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Fn,
    Method,
    Trait,
    Struct,
    Enum,
    TypeAlias,
    Const,
    Static,
    Macro,
    Impl,
    Mod,
    Use,
}

impl ItemKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fn => "fn",
            Self::Method => "method",
            Self::Trait => "trait",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::TypeAlias => "type",
            Self::Const => "const",
            Self::Static => "static",
            Self::Macro => "macro",
            Self::Impl => "impl",
            Self::Mod => "mod",
            Self::Use => "use",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "fn" => Self::Fn,
            "method" => Self::Method,
            "trait" => Self::Trait,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "type" => Self::TypeAlias,
            "const" => Self::Const,
            "static" => Self::Static,
            "macro" => Self::Macro,
            "impl" => Self::Impl,
            "use" => Self::Use,
            _ => Self::Mod,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Pub,
    PubCrate,
    PubSuper,
    Private,
}

impl Visibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pub => "pub",
            Self::PubCrate => "pub(crate)",
            Self::PubSuper => "pub(super)",
            Self::Private => "private",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "pub" => Self::Pub,
            "pub(crate)" => Self::PubCrate,
            "pub(super)" => Self::PubSuper,
            _ => Self::Private,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Calls,
    Impls,
    UsesType,
    Matches,
}

impl EdgeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Impls => "impls",
            Self::UsesType => "uses_type",
            Self::Matches => "matches",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeEdge {
    pub kind: EdgeKind,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeItem {
    pub id: String,
    pub crate_name: String,
    pub file_path: String,
    pub module_path: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: ItemKind,
    pub visibility: Visibility,
    pub parent_type: Option<String>,
    pub impl_trait: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
    pub body: String,
    pub body_hash: String,
    pub norm_hash: String,
    pub norm_tokens: String,
    pub is_test: bool,
    pub edges: Vec<CodeEdge>,
}

pub struct ItemSpec<'a> {
    pub rel_path: &'a str,
    pub crate_name: &'a str,
    pub module_path: &'a str,
    pub name: &'a str,
    pub kind: ItemKind,
    pub visibility: Visibility,
    pub parent_type: Option<String>,
    pub impl_trait: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
    pub body: String,
    pub is_test: bool,
    pub edges: Vec<CodeEdge>,
}

impl ItemSpec<'_> {
    pub fn finish(self) -> CodeItem {
        let qualified_name = match &self.parent_type {
            Some(pt) if self.kind == ItemKind::Method => {
                format!("{}::{pt}::{}", self.module_path, self.name)
            }
            _ => format!("{}::{}", self.module_path, self.name),
        };
        let body_hash = blake3::hash(self.body.as_bytes()).to_hex().to_string();
        let (norm_hash, norm_tokens) = normalize_code_tokens(&self.body);
        CodeItem {
            id: format!("{}:{}:{qualified_name}", self.rel_path, self.kind.as_str()),
            crate_name: self.crate_name.to_string(),
            file_path: self.rel_path.to_string(),
            module_path: self.module_path.to_string(),
            name: self.name.to_string(),
            qualified_name,
            kind: self.kind,
            visibility: self.visibility,
            parent_type: self.parent_type,
            impl_trait: self.impl_trait,
            start_line: self.start_line,
            end_line: self.end_line,
            signature: self.signature,
            body: self.body,
            body_hash,
            norm_hash,
            norm_tokens,
            is_test: self.is_test || is_test_path(self.rel_path),
            edges: self.edges,
        }
    }
}

pub fn is_test_path(rel: &str) -> bool {
    let p = format!("/{rel}");
    ["/tests/", "/examples/", "/benches/", "/tests_"].iter().any(|t| p.contains(t)) || p.ends_with("/tests.rs")
}

fn assign_unique_ids(items: &mut [CodeItem]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for it in items.iter_mut() {
        let n = seen.entry(it.id.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            it.id = format!("{}#{}", it.id, n);
        }
    }
}

pub struct ParsedFile {
    pub items: Vec<CodeItem>,
    pub line_count: usize,
    pub language: &'static str,
}

pub fn parse_source(
    rel_path: &str,
    crate_name: &str,
    module_path: &str,
    src: &str,
) -> ParsedFile {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let line_count = src.lines().count();
    let mut pf = match ext.as_str() {
        "rs" => ParsedFile {
            items: rust::parse_rust(rel_path, crate_name, module_path, src),
            line_count,
            language: "rust",
        },
        "cu" | "cuh" | "c" | "h" | "cc" | "cpp" | "hpp" | "py" | "sh" | "rhai" => ParsedFile {
            items: generic::parse_generic(rel_path, crate_name, module_path, src, &ext),
            line_count,
            language: match ext.as_str() {
                "cu" | "cuh" => "cuda",
                "c" | "h" => "c",
                "cc" | "cpp" | "hpp" => "cpp",
                "py" => "python",
                "sh" => "shell",
                _ => "rhai",
            },
        },
        _ => ParsedFile {
            items: Vec::new(),
            line_count,
            language: "other",
        },
    };
    assign_unique_ids(&mut pf.items);
    pf
}

pub fn is_supported_code_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "rs" | "cu" | "cuh" | "c" | "h" | "cc" | "cpp" | "hpp" | "py" | "sh" | "rhai"
    )
}

pub fn split_identifier_tokens(text: &str) -> String {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase()
                && !cur.is_empty()
                && cur.chars().last().is_some_and(|p| p.is_lowercase())
            {
                out.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            cur.push(ch);
        } else if !cur.is_empty() {
            out.push(cur.to_ascii_lowercase());
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.to_ascii_lowercase());
    }
    out.join(" ")
}

pub fn slice_lines(src: &str, start_line: usize, end_line: usize) -> String {
    let lines: Vec<&str> = src.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let s = start_line.saturating_sub(1).min(lines.len().saturating_sub(1));
    let e = end_line.max(start_line).min(lines.len());
    lines[s..e].join("\n")
}

pub fn module_path_from_rel(crate_name: &str, crate_root: &str, rel_path: &str) -> String {
    let crate_ident = crate_name.replace('-', "_");
    let sub = if crate_root.is_empty() || crate_root == "." {
        rel_path
    } else {
        rel_path
            .strip_prefix(crate_root)
            .map(|s| s.trim_start_matches('/'))
            .unwrap_or(rel_path)
    };
    let sub = sub.strip_prefix("src/").unwrap_or(sub);
    let sub = sub.strip_suffix(".rs").unwrap_or(sub);
    let sub = sub
        .strip_suffix("/mod")
        .or_else(|| if sub == "lib" || sub == "main" { Some("") } else { None })
        .unwrap_or(sub);
    if sub.is_empty() {
        crate_ident
    } else {
        format!("{crate_ident}::{}", sub.replace('/', "::"))
    }
}
