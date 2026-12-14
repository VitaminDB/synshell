use regex::Regex;

use crate::parse::{normalize_code_tokens, slice_lines, CodeItem, ItemKind, Visibility};

pub fn parse_generic(
    rel_path: &str,
    crate_name: &str,
    module_path: &str,
    src: &str,
    ext: &str,
) -> Vec<CodeItem> {
    let lines: Vec<&str> = src.lines().collect();
    if ext == "py" {
        return parse_python(rel_path, crate_name, module_path, src, &lines);
    }
    parse_brace_lang(rel_path, crate_name, module_path, src, &lines)
}

fn parse_python(
    rel_path: &str,
    crate_name: &str,
    module_path: &str,
    src: &str,
    lines: &[&str],
) -> Vec<CodeItem> {
    let re = Regex::new(r"^(\s*)(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap();
    let mut items = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(cap) = re.captures(lines[i]) {
            let indent = cap[1].len();
            let kw = &cap[2];
            let name = cap[3].to_string();
            let start = i + 1;
            let mut end = start;
            let mut j = i + 1;
            while j < lines.len() {
                let l = lines[j];
                if !l.trim().is_empty() {
                    let cur_indent = l.len() - l.trim_start().len();
                    if cur_indent <= indent {
                        break;
                    }
                    end = j + 1;
                }
                j += 1;
            }
            let kind = if kw == "class" {
                ItemKind::Struct
            } else {
                ItemKind::Fn
            };
            let body = slice_lines(src, start, end);
            let body_hash = blake3::hash(body.as_bytes()).to_hex().to_string();
            let (norm_hash, norm_tokens) = normalize_code_tokens(&body);
            let qualified = format!("{module_path}::{name}");
            items.push(CodeItem {
                id: format!("{rel_path}:{}:{qualified}:{start}", kind.as_str()),
                crate_name: crate_name.to_string(),
                file_path: rel_path.to_string(),
                module_path: module_path.to_string(),
                name,
                qualified_name: qualified,
                kind,
                visibility: Visibility::Pub,
                parent_type: None,
                impl_trait: None,
                start_line: start,
                end_line: end,
                signature: lines[i].trim().to_string(),
                body,
                body_hash,
                norm_hash,
                norm_tokens,
                edges: Vec::new(),
            });
            i = j;
            continue;
        }
        i += 1;
    }
    items
}

fn parse_brace_lang(
    rel_path: &str,
    crate_name: &str,
    module_path: &str,
    src: &str,
    lines: &[&str],
) -> Vec<CodeItem> {
    let re_fn = Regex::new(
        r"^(?:(?:__global__|__device__|__host__|static|inline|extern|pub|async|unsafe|fn|function|const|struct|enum|class)\s+)*([A-Za-z_][A-Za-z0-9_:<>]*)\s*\(",
    )
    .unwrap();
    let mut items = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            i += 1;
            continue;
        }
        if let Some(cap) = re_fn.captures(trimmed) {
            let name = cap[1]
                .rsplit("::")
                .next()
                .unwrap_or(&cap[1])
                .to_string();
            if matches!(
                name.as_str(),
                "if" | "for" | "while" | "switch" | "catch" | "match" | "return"
            ) {
                i += 1;
                continue;
            }
            let start = i + 1;
            let mut depth: i32 = 0;
            let mut saw_open = false;
            let mut end = start;
            let mut j = i;
            while j < lines.len() {
                for ch in lines[j].chars() {
                    if ch == '{' {
                        depth += 1;
                        saw_open = true;
                    } else if ch == '}' {
                        depth -= 1;
                    }
                }
                end = j + 1;
                if saw_open && depth <= 0 {
                    break;
                }
                if !saw_open && lines[j].contains(';') {
                    break;
                }
                j += 1;
            }
            if saw_open && end > start {
                let body = slice_lines(src, start, end);
                let body_hash = blake3::hash(body.as_bytes()).to_hex().to_string();
                let (norm_hash, norm_tokens) = normalize_code_tokens(&body);
                let qualified = format!("{module_path}::{name}");
                items.push(CodeItem {
                    id: format!("{rel_path}:fn:{qualified}:{start}"),
                    crate_name: crate_name.to_string(),
                    file_path: rel_path.to_string(),
                    module_path: module_path.to_string(),
                    name,
                    qualified_name: qualified,
                    kind: ItemKind::Fn,
                    visibility: Visibility::Pub,
                    parent_type: None,
                    impl_trait: None,
                    start_line: start,
                    end_line: end,
                    signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                    body,
                    body_hash,
                    norm_hash,
                    norm_tokens,
                    edges: Vec::new(),
                });
                i = end;
                continue;
            }
        }
        i += 1;
    }
    items
}
