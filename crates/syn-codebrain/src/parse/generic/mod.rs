use regex::Regex;

use crate::parse::{slice_lines, CodeItem, ItemKind, ItemSpec, Visibility};

struct Ctx<'a> {
    rel_path: &'a str,
    crate_name: &'a str,
    module_path: &'a str,
    src: &'a str,
}

impl Ctx<'_> {
    fn item(&self, name: &str, kind: ItemKind, start: usize, end: usize, signature: &str) -> CodeItem {
        ItemSpec {
            rel_path: self.rel_path,
            crate_name: self.crate_name,
            module_path: self.module_path,
            name,
            kind,
            visibility: Visibility::Pub,
            parent_type: None,
            impl_trait: None,
            start_line: start,
            end_line: end,
            signature: signature.to_string(),
            body: slice_lines(self.src, start, end),
            is_test: false,
            edges: Vec::new(),
        }
        .finish()
    }
}

pub fn parse_generic(rel_path: &str, crate_name: &str, module_path: &str, src: &str, ext: &str) -> Vec<CodeItem> {
    let lines: Vec<&str> = src.lines().collect();
    let ctx = Ctx { rel_path, crate_name, module_path, src };
    if ext == "py" {
        parse_python(&ctx, &lines)
    } else {
        parse_brace_lang(&ctx, &lines)
    }
}

fn parse_python(ctx: &Ctx<'_>, lines: &[&str]) -> Vec<CodeItem> {
    let re = Regex::new(r"^(\s*)(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap();
    let mut items = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(cap) = re.captures(lines[i]) else {
            i += 1;
            continue;
        };
        let indent = cap[1].len();
        let start = i + 1;
        let mut end = start;
        let mut j = i + 1;
        while j < lines.len() {
            let l = lines[j];
            if !l.trim().is_empty() {
                if l.len() - l.trim_start().len() <= indent {
                    break;
                }
                end = j + 1;
            }
            j += 1;
        }
        let kind = if &cap[2] == "class" { ItemKind::Struct } else { ItemKind::Fn };
        items.push(ctx.item(&cap[3], kind, start, end, lines[i].trim()));
        i = j;
    }
    items
}

fn parse_brace_lang(ctx: &Ctx<'_>, lines: &[&str]) -> Vec<CodeItem> {
    let re_fn = Regex::new(
        r"^(?:(?:__global__|__device__|__host__|static|inline|extern|pub|async|unsafe|fn|function|const|struct|enum|class)\s+)*([A-Za-z_][A-Za-z0-9_:<>]*)\s*\(",
    )
    .unwrap();
    let mut items = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        let cap = if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            None
        } else {
            re_fn.captures(trimmed)
        };
        let Some(cap) = cap else {
            i += 1;
            continue;
        };
        let name = cap[1].rsplit("::").next().unwrap_or(&cap[1]).to_string();
        if matches!(name.as_str(), "if" | "for" | "while" | "switch" | "catch" | "match" | "return") {
            i += 1;
            continue;
        }
        let start = i + 1;
        let (end, saw_open) = brace_block_end(lines, i);
        if saw_open && end > start {
            let sig = trimmed.split('{').next().unwrap_or(trimmed).trim();
            items.push(ctx.item(&name, ItemKind::Fn, start, end, sig));
            i = end;
        } else {
            i += 1;
        }
    }
    items
}

fn brace_block_end(lines: &[&str], from: usize) -> (usize, bool) {
    let mut depth: i32 = 0;
    let mut saw_open = false;
    let mut end = from + 1;
    for (j, line) in lines.iter().enumerate().skip(from) {
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
                saw_open = true;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        end = j + 1;
        if (saw_open && depth <= 0) || (!saw_open && line.contains(';')) {
            break;
        }
    }
    (end, saw_open)
}
