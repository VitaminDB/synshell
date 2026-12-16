pub mod cargo;
pub mod generic;
pub mod rust;

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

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
            _ => Self::Mod,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Pub,
    PubCrate,
    Private,
}

impl Visibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pub => "pub",
            Self::PubCrate => "pub(crate)",
            Self::Private => "private",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "pub" => Self::Pub,
            "pub(crate)" => Self::PubCrate,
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
    pub edges: Vec<CodeEdge>,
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
    match ext.as_str() {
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
    }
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

pub fn normalize_code_tokens(code: &str) -> (String, String) {
    let keywords: BTreeSet<&'static str> = [
        "fn", "pub", "let", "mut", "if", "else", "match", "for", "while", "loop", "in", "return",
        "break", "continue", "struct", "enum", "trait", "impl", "where", "type", "const", "static",
        "async", "await", "move", "ref", "as", "unsafe", "use", "mod", "crate", "self", "Self",
        "super", "true", "false", "Some", "None", "Ok", "Err", "Vec", "Option", "Result", "String",
        "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64",
        "bool", "str", "char",
    ]
    .into_iter()
    .collect();

    let mut tokens = Vec::new();
    let mut bytes = code.as_bytes().iter().copied().peekable();
    while let Some(b) = bytes.next() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'"' {
            tokens.push("STR".to_string());
            while let Some(c) = bytes.next() {
                if c == b'\\' {
                    let _ = bytes.next();
                } else if c == b'"' {
                    break;
                }
            }
            continue;
        }
        if b.is_ascii_digit() {
            tokens.push("NUM".to_string());
            while bytes
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'.')
            {
                let _ = bytes.next();
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let mut ident = String::new();
            ident.push(b as char);
            while bytes
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
            {
                ident.push(bytes.next().unwrap() as char);
            }
            if keywords.contains(ident.as_str()) {
                tokens.push(ident);
            } else {
                tokens.push("ID".to_string());
            }
            continue;
        }
        if matches!(
            b,
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b';' | b',' | b':' | b'.' | b'?' | b'!'
                | b'=' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^'
        ) {
            tokens.push((b as char).to_string());
        }
    }
    let joined = tokens.join(" ");
    let hash = blake3::hash(joined.as_bytes()).to_hex().to_string();
    (hash, joined)
}

pub fn jaccard_shingles(a: &str, b: &str, k: usize) -> f32 {
    let sa = token_shingles(a, k);
    let sb = token_shingles(b, k);
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count();
    let union = sa.len() + sb.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f32 / union as f32
    }
}

pub fn token_shingles(norm: &str, k: usize) -> BTreeSet<u64> {
    let toks: Vec<&str> = norm.split_whitespace().collect();
    let mut set = BTreeSet::new();
    if toks.len() < k {
        if !toks.is_empty() {
            let h = blake3::hash(norm.as_bytes());
            set.insert(u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap()));
        }
        return set;
    }
    for win in toks.windows(k) {
        let mut hasher = blake3::Hasher::new();
        for t in win {
            hasher.update(t.as_bytes());
            hasher.update(b" ");
        }
        let h = hasher.finalize();
        set.insert(u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap()));
    }
    set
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
