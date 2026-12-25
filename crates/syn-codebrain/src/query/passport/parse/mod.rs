use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefKind {
    Symbol,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassportRef {
    pub line: usize,
    pub kind: RefKind,
    pub raw: String,
    pub target: String,
    pub target_crate_hint: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedPassport {
    pub has_deps_section: bool,
    pub has_depends_on_line: bool,
    pub depends_on: Vec<(usize, String)>,
    pub has_dependents_line: bool,
    pub dependents: Vec<(usize, String)>,
    pub refs: Vec<PassportRef>,
}

pub fn parse_passport(
    text: &str,
    known_crates: &HashSet<String>,
    skip_tokens: &HashSet<String>,
) -> ParsedPassport {
    let mut out = ParsedPassport::default();
    let mut section = String::new();
    let mut in_fence = false;

    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("## ") {
            section = h.trim().to_lowercase();
            if is_deps_section(&section) {
                out.has_deps_section = true;
            }
            continue;
        }

        if is_deps_section(&section) {
            parse_deps_line(line_no, trimmed, known_crates, &mut out);
            continue;
        }

        if is_skipped_section(&section) {
            continue;
        }

        if trimmed.starts_with("- Cargo-фичи") || trimmed.starts_with("Cargo-фичи") {
            continue;
        }

        let strict_unqualified = is_symbol_section(&section);
        let spans = extract_backticks_with_crate_hints(line, known_crates);
        for (span, crate_hint) in spans {
            classify_span(
                line_no,
                span,
                crate_hint,
                strict_unqualified,
                known_crates,
                skip_tokens,
                &mut out.refs,
            );
        }
    }
    out
}

fn is_deps_section(sec: &str) -> bool {
    sec.starts_with("зависимости") || sec.starts_with("dependencies")
}

fn is_symbol_section(sec: &str) -> bool {
    sec.starts_with("публичные входы")
        || sec.starts_with("трейты")
        || sec.starts_with("public")
        || sec.starts_with("traits")
}

fn is_skipped_section(sec: &str) -> bool {
    sec.is_empty()
        || sec.starts_with("запрещено")
        || sec.starts_with("сборка")
        || sec.starts_with("forbidden")
}

fn parse_deps_line(
    line_no: usize,
    trimmed: &str,
    known_crates: &HashSet<String>,
    out: &mut ParsedPassport,
) {
    let body = trimmed.trim_start_matches('-').trim_start_matches('*').trim();
    let lower = body.to_lowercase();
    if let Some(rest) = strip_prefix_ci(body, &lower, "зависит от:") {
        out.has_depends_on_line = true;
        for tok in extract_dep_crates(rest, known_crates) {
            out.depends_on.push((line_no, tok));
        }
    } else if let Some(rest) = strip_prefix_ci(body, &lower, "от него зависят:") {
        out.has_dependents_line = true;
        for tok in extract_dep_crates(rest, known_crates) {
            out.dependents.push((line_no, tok));
        }
    }
}

fn strip_prefix_ci<'a>(orig: &'a str, lower: &str, prefix: &str) -> Option<&'a str> {
    if lower.starts_with(prefix) {
        Some(&orig[prefix.len()..])
    } else {
        None
    }
}

fn extract_dep_crates(rest: &str, known_crates: &HashSet<String>) -> Vec<String> {
    let cleaned = strip_parentheticals(rest);
    let mut deps = Vec::new();
    for span in extract_backticks(&cleaned) {
        let s = span.trim();
        if s.is_empty() {
            continue;
        }
        if known_crates.contains(s) || looks_like_workspace_crate(s) {
            deps.push(s.to_string());
        }
    }
    deps
}

fn looks_like_workspace_crate(s: &str) -> bool {
    (s.starts_with("se-") || s == "hexspire")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn strip_parentheticals(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

pub fn extract_backticks(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'`' {
                end += 1;
            }
            if end < bytes.len() && end > start {
                out.push(&line[start..end]);
                i = end + 1;
                continue;
            }
            break;
        }
        i += 1;
    }
    out
}

fn extract_backticks_with_crate_hints<'a>(
    line: &'a str,
    known_crates: &HashSet<String>,
) -> Vec<(&'a str, Option<String>)> {
    let bytes = line.as_bytes();
    let mut raw_spans: Vec<(usize, usize, &'a str)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'`' {
                end += 1;
            }
            if end < bytes.len() && end > start {
                raw_spans.push((i, end + 1, &line[start..end]));
                i = end + 1;
                continue;
            }
            break;
        }
        i += 1;
    }

    let mut crate_at: Vec<Option<String>> = vec![None; raw_spans.len()];
    for idx in 0..raw_spans.len() {
        let (s_open, s_close, text) = raw_spans[idx];
        let trimmed = text.trim();
        let before = line[..s_open].trim_end();
        let after = line[s_close..].trim_start();
        if before.ends_with('(') && after.starts_with(')') && known_crates.contains(trimmed) {
            let mut k = idx;
            while k > 0 {
                k -= 1;
                let gap = &line[raw_spans[k].1..raw_spans[k + 1].0];
                if gap.contains('(') && k + 1 != idx {
                    break;
                }
                if gap.contains(';') || gap.contains('—') || gap.contains(':') {
                    if k + 1 == idx {
                        crate_at[k] = Some(trimmed.to_string());
                    }
                    break;
                }
                crate_at[k] = Some(trimmed.to_string());
                if !gap.contains(',') && k + 1 != idx {
                    break;
                }
            }
        }
    }

    raw_spans
        .into_iter()
        .enumerate()
        .map(|(idx, (_, _, text))| (text, crate_at[idx].clone()))
        .collect()
}

fn classify_span(
    line_no: usize,
    raw: &str,
    target_crate_hint: Option<String>,
    strict_unqualified: bool,
    known_crates: &HashSet<String>,
    skip_tokens: &HashSet<String>,
    out: &mut Vec<PassportRef>,
) {
    let s = raw.trim();
    if s.is_empty() || !s.is_ascii() {
        return;
    }
    if s.starts_with('-') || s.starts_with('.') || s.starts_with('~') || s.starts_with('#') {
        return;
    }
    if s.contains('*') || s.contains('=') || s.contains('"') || s.contains('\'') || s.contains('$') {
        return;
    }

    if is_repo_or_crate_path(s) {
        let trimmed = s.trim_end_matches('/');
        if trimmed != "src" && !trimmed.contains('{') && !trimmed.contains('<') && !trimmed.contains(' ') {
            out.push(PassportRef {
                line: line_no,
                kind: RefKind::Path,
                raw: raw.to_string(),
                target: trimmed.to_string(),
                target_crate_hint: None,
            });
        }
        return;
    }
    if s.contains('/') {
        return;
    }

    if let Some((prefix, group)) = split_brace_group(s) {
        let p = prefix.trim().trim_end_matches("::");
        if is_valid_rust_or_crate_path(p) {
            if !p.contains('-') {
                out.push(PassportRef {
                    line: line_no,
                    kind: RefKind::Symbol,
                    raw: raw.to_string(),
                    target: p.to_string(),
                    target_crate_hint: target_crate_hint.clone(),
                });
            }
            for item in split_top_level_commas(group) {
                let it = strip_call_and_generics(item.trim());
                if is_valid_rust_path(it) {
                    out.push(PassportRef {
                        line: line_no,
                        kind: RefKind::Symbol,
                        raw: raw.to_string(),
                        target: format!("{p}::{it}"),
                        target_crate_hint: target_crate_hint.clone(),
                    });
                }
            }
        }
        return;
    }

    let cleaned = strip_call_and_generics(s);
    if cleaned.is_empty() || cleaned.contains(' ') || cleaned.contains('.') {
        return;
    }

    if !is_valid_rust_or_crate_path(cleaned) {
        return;
    }

    if !cleaned.contains("::") {
        if !strict_unqualified
            || cleaned.contains('-')
            || known_crates.contains(cleaned)
            || skip_tokens.contains(cleaned)
            || is_rust_keyword_or_std(cleaned)
            || is_likely_acronym(cleaned)
        {
            return;
        }
    }

    out.push(PassportRef {
        line: line_no,
        kind: RefKind::Symbol,
        raw: raw.to_string(),
        target: cleaned.to_string(),
        target_crate_hint,
    });
}

fn is_repo_or_crate_path(s: &str) -> bool {
    s.starts_with("src/") || s.starts_with("crates/") || s.starts_with("app/")
}

fn split_brace_group(s: &str) -> Option<(&str, &str)> {
    let open = s.find("::{")?;
    let close = s.rfind('}')?;
    if close <= open + 3 {
        return None;
    }
    if !s[close + 1..].trim().is_empty() {
        return None;
    }
    Some((&s[..open], &s[open + 3..close]))
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '{' | '(' | '<' => depth += 1,
            '}' | ')' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn strip_call_and_generics(mut s: &str) -> &str {
    s = s.trim();
    for pref in ["pub ", "dyn ", "impl ", "&mut ", "&"] {
        if let Some(rest) = s.strip_prefix(pref) {
            s = rest.trim();
        }
    }
    if let Some(idx) = s.find('(') {
        if s.ends_with(')') {
            s = s[..idx].trim();
        }
    }
    if let Some(idx) = s.find('<') {
        if s.ends_with('>') {
            s = s[..idx].trim();
        }
    }
    s = s.trim_end_matches('!').trim_end_matches('?');
    s
}

fn is_valid_rust_path(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let parts: Vec<&str> = s.split("::").collect();
    if parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    parts.iter().all(|p| is_rust_ident(p))
}

fn is_valid_rust_or_crate_path(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let parts: Vec<&str> = s.split("::").collect();
    if parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let first_ok = parts[0]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && parts[0].as_bytes().first().is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
    first_ok && parts[1..].iter().all(|p| is_rust_ident(p))
}

fn is_rust_ident(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() {
        return false;
    }
    if !(b[0].is_ascii_alphabetic() || b[0] == b'_') {
        return false;
    }
    b[1..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

fn is_likely_acronym(s: &str) -> bool {
    s.len() >= 2
        && !s.contains('_')
        && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn is_rust_keyword_or_std(s: &str) -> bool {
    matches!(
        s,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "bool"
            | "char"
            | "str"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "String"
            | "Vec"
            | "Option"
            | "Result"
            | "Box"
            | "Rc"
            | "Arc"
            | "HashMap"
            | "HashSet"
            | "BTreeMap"
            | "BTreeSet"
            | "Path"
            | "PathBuf"
            | "Cow"
            | "Cell"
            | "RefCell"
            | "Mutex"
            | "RwLock"
            | "OnceLock"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
            | "Default"
            | "Clone"
            | "Copy"
            | "Debug"
            | "Display"
            | "Eq"
            | "PartialEq"
            | "Ord"
            | "PartialOrd"
            | "Hash"
            | "Send"
            | "Sync"
            | "Iterator"
            | "Into"
            | "From"
            | "AsRef"
            | "Deref"
            | "Drop"
            | "Error"
            | "Read"
            | "Write"
    )
}
