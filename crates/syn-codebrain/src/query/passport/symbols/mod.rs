use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::audit::git_show_index;
use crate::parse::is_test_path;

#[derive(Debug, Default)]
pub struct CrateSymbolIndex {
    pub api_paths: HashSet<String>,
    pub api_names: HashSet<String>,
    pub code_loaded: bool,
    pub code_paths: HashSet<String>,
    pub code_names: HashSet<String>,
    pub code_public: HashSet<String>,
    pub code_modules: HashSet<String>,
}

impl CrateSymbolIndex {
    pub fn from_api_snapshot(crate_ident: &str, text: &str) -> Self {
        let mut idx = Self::default();
        let prefix = format!("{crate_ident}::");
        for line in text.lines() {
            let Some((lhs, rhs)) = line.split_once(" | ") else { continue };
            let lhs = lhs.trim();
            let rel = lhs.strip_prefix(&prefix).unwrap_or(lhs);
            if rel.is_empty() {
                continue;
            }
            if let Some((ty_path, field)) = rel.split_once('.') {
                idx.insert_api_path(ty_path);
                idx.api_paths.insert(format!("{ty_path}::{field}"));
                idx.api_names.insert(field.to_string());
            } else {
                idx.insert_api_path(rel);
            }
            if let Some(target) = rhs.trim().strip_prefix("pub use ") {
                let target = target.trim();
                if !target.ends_with("::*") && target.contains("::") && !target.contains(' ') {
                    idx.insert_api_path(target);
                }
            }
        }
        idx
    }

    fn insert_api_path(&mut self, rel: &str) {
        self.api_paths.insert(rel.to_string());
        let segs: Vec<&str> = rel.split("::").collect();
        if let Some(last) = segs.last() {
            self.api_names.insert((*last).to_string());
        }
        for i in 1..segs.len() {
            self.api_paths.insert(segs[i..].join("::"));
        }
    }

    pub fn has_in_api(&self, target: &str) -> bool {
        if !target.contains("::") {
            return self.api_names.contains(target) || self.api_paths.contains(target);
        }
        if self.api_paths.contains(target) {
            return true;
        }
        has_descendant_path(&self.api_paths, target)
    }

    pub fn has_in_code(&self, target: &str) -> bool {
        if !target.contains("::") {
            return self.code_public.contains(target) || self.code_modules.contains(target);
        }
        if self.code_paths.contains(target) || self.code_modules.contains(target) {
            return true;
        }
        if has_descendant_path(&self.code_paths, target) || has_descendant_path(&self.code_modules, target) {
            return true;
        }
        let segs: Vec<&str> = target.split("::").collect();
        if segs.len() == 2 {
            let (first, second) = (segs[0], segs[1]);
            let first_is_type = first.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
            if first_is_type
                && (self.code_names.contains(first) || self.api_names.contains(first))
                && (self.code_names.contains(second) || self.api_names.contains(second))
            {
                return true;
            }
        }
        if let Some((head, tail)) = segs.split_last() {
            let prefix = tail.join("::");
            let last_prefix = tail.last().copied().unwrap_or("");
            if last_prefix.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
                return (self.code_paths.contains(&prefix)
                    || self.api_paths.contains(&prefix)
                    || has_descendant_path(&self.code_paths, &prefix)
                    || has_descendant_path(&self.api_paths, &prefix))
                    && (self.code_names.contains(*head) || self.api_names.contains(*head));
            }
        }
        false
    }

    pub fn load_code(
        &mut self,
        repo_root: &Path,
        crate_rel_root: &str,
        rs_files: &[String],
        staged: bool,
        diverged: &HashSet<String>,
    ) {
        if self.code_loaded {
            return;
        }
        self.code_loaded = true;
        for rel in rs_files.iter().filter(|rel| !is_test_path(rel)) {
            let mod_path = file_to_module_path(crate_rel_root, rel);
            if !mod_path.is_empty() {
                insert_module_prefixes(&mod_path, &mut self.code_modules, &mut self.code_names);
            }
            let Some(src) = read_file(repo_root, rel, staged, diverged) else {
                continue;
            };
            self.index_rust_decls(&src, &mod_path);
        }
    }
}

fn read_file(
    repo_root: &Path,
    rel: &str,
    staged: bool,
    diverged: &HashSet<String>,
) -> Option<String> {
    if staged && diverged.contains(rel) {
        return git_show_index(repo_root, rel);
    }
    std::fs::read_to_string(repo_root.join(rel)).ok().or_else(|| {
        if staged {
            git_show_index(repo_root, rel)
        } else {
            None
        }
    })
}

fn file_to_module_path(crate_rel_root: &str, rel_file: &str) -> String {
    let inside = if crate_rel_root.is_empty() {
        rel_file
    } else {
        rel_file
            .strip_prefix(crate_rel_root)
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or(rel_file)
    };
    let Some(under_src) = inside.strip_prefix("src/") else {
        return String::new();
    };
    let trimmed = under_src
        .strip_suffix("/mod.rs")
        .or_else(|| under_src.strip_suffix(".rs"))
        .unwrap_or(under_src);
    if matches!(trimmed, "lib" | "main") {
        return String::new();
    }
    trimmed.replace('/', "::")
}

fn insert_module_prefixes(
    mod_path: &str,
    modules: &mut HashSet<String>,
    names: &mut HashSet<String>,
) {
    let segs: Vec<&str> = mod_path.split("::").collect();
    for start in 0..segs.len() {
        for end in (start + 1)..=segs.len() {
            modules.insert(segs[start..end].join("::"));
        }
        names.insert(segs[start].to_string());
    }
}

impl CrateSymbolIndex {
    fn declare(&mut self, mod_path: &str, name: &str, public: bool) {
        insert_symbol(mod_path, name, &mut self.code_paths, &mut self.code_names);
        if public {
            self.code_public.insert(name.to_string());
        }
    }

    pub fn index_rust_decls(&mut self, src: &str, mod_path: &str) {
        let tokens = scan_decl_tokens(src);
        let n = tokens.len();
        let mut i = 0;
        let mut depth = 0usize;
        let mut open_enum: Option<(usize, String, bool)> = None;
        let mut open_trait: Option<usize> = None;
        let mut expect_variant = false;

        while i < n {
            let t = tokens[i];
            if let Some((end, test_only)) = attribute(&tokens, i) {
                i = if test_only { item_end(&tokens, end) } else { end };
                continue;
            }
            if t == "{" {
                depth += 1;
                expect_variant = open_enum.as_ref().is_some_and(|(d, _, _)| *d == depth);
                i += 1;
                continue;
            }
            if t == "}" {
                if open_enum.as_ref().is_some_and(|(d, _, _)| *d == depth) {
                    open_enum = None;
                    expect_variant = false;
                }
                if open_trait == Some(depth) {
                    open_trait = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
                continue;
            }

            if let Some((_, enum_name, public)) = open_enum.as_ref().filter(|(d, _, _)| *d == depth) {
                let (enum_name, public) = (enum_name.clone(), *public);
                if t == "(" {
                    i = group_end(&tokens, i);
                    continue;
                }
                if t == "," {
                    expect_variant = true;
                    i += 1;
                    continue;
                }
                if expect_variant && is_ident(t) {
                    self.declare(mod_path, t, public);
                    self.declare(mod_path, &format!("{enum_name}::{t}"), public);
                    expect_variant = false;
                    i += 1;
                    continue;
                }
            }

            let next = tokens.get(i + 1).copied().filter(|name| is_ident(name));
            match (t, next) {
                ("struct" | "trait" | "type" | "fn" | "const" | "static" | "union", Some(name)) if !matches!(name, "fn" | "mut" | "unsafe" | "extern" | "async") => {
                    let public = is_public(&tokens, i) || open_trait == Some(depth);
                    self.declare(mod_path, name, public);
                    if t == "trait" && public {
                        open_trait = Some(depth + 1);
                    }
                    i += 2;
                }
                ("enum", Some(name)) => {
                    let public = is_public(&tokens, i);
                    self.declare(mod_path, name, public);
                    open_enum = Some((depth + 1, name.to_string(), public));
                    i += 2;
                }
                ("mod", Some(name)) => {
                    let full = if mod_path.is_empty() { name.to_string() } else { format!("{mod_path}::{name}") };
                    insert_module_prefixes(&full, &mut self.code_modules, &mut self.code_names);
                    self.declare(mod_path, name, is_public(&tokens, i));
                    i += 2;
                }
                ("macro_rules", None) if i + 2 < n && tokens[i + 1] == "!" && is_ident(tokens[i + 2]) => {
                    self.declare(mod_path, tokens[i + 2], true);
                    i += 3;
                }
                ("use", _) => {
                    let mut names = HashSet::new();
                    let end = collect_use_exports(&tokens, i + 1, mod_path, &mut self.code_paths, &mut names);
                    if is_public(&tokens, i) {
                        self.code_public.extend(names.iter().cloned());
                    }
                    self.code_names.extend(names);
                    i = end;
                }
                _ => i += 1,
            }
        }
    }
}

fn attribute(tokens: &[&str], at: usize) -> Option<(usize, bool)> {
    if tokens[at] != "#" {
        return None;
    }
    let open = if tokens.get(at + 1) == Some(&"!") { at + 2 } else { at + 1 };
    if tokens.get(open) != Some(&"[") {
        return Some((at + 1, false));
    }
    let end = group_end(tokens, open);
    let inner = &tokens[open + 1..end.saturating_sub(1).max(open + 1)];
    Some((end, matches!(inner, ["test"] | ["cfg", "(", "test", ")"])))
}

fn group_end(tokens: &[&str], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        match *t {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

fn item_end(tokens: &[&str], mut i: usize) -> usize {
    while let Some((end, _)) = (i < tokens.len()).then(|| attribute(tokens, i)).flatten() {
        i = end;
    }
    if tokens.get(i) == Some(&"pub") {
        i += 1;
        if tokens.get(i) == Some(&"(") {
            i = group_end(tokens, i);
        }
    }
    let first = tokens.get(i).copied().unwrap_or_default();
    let item = matches!(first, "fn" | "struct" | "enum" | "union" | "trait" | "type" | "const" | "static" | "mod" | "use" | "impl" | "unsafe" | "async" | "extern" | "macro_rules");
    while i < tokens.len() {
        match tokens[i] {
            ";" => return i + 1,
            "," if !item => return i + 1,
            "}" => return i,
            "{" if first != "use" => return group_end(tokens, i),
            "(" | "[" | "{" => i = group_end(tokens, i),
            _ => i += 1,
        }
    }
    i
}

fn is_public(tokens: &[&str], at: usize) -> bool {
    let before = tokens[..at].iter().rev().find(|t| !matches!(**t, "const" | "unsafe" | "async" | "extern"));
    before == Some(&"pub")
}

fn collect_use_exports(
    tokens: &[&str],
    mut i: usize,
    mod_path: &str,
    paths: &mut HashSet<String>,
    names: &mut HashSet<String>,
) -> usize {
    let mut prev = "";
    while i < tokens.len() && tokens[i] != ";" {
        let t = tokens[i];
        if t == "as" && i + 1 < tokens.len() && is_ident(tokens[i + 1]) {
            let alias = tokens[i + 1];
            if alias != "_" {
                insert_symbol(mod_path, alias, paths, names);
            }
            prev = "";
            i += 2;
            continue;
        }
        if matches!(t, "," | "}") && !prev.is_empty() && is_ident(prev) && prev != "self" {
            insert_symbol(mod_path, prev, paths, names);
            prev = "";
            i += 1;
            continue;
        }
        if is_ident(t) {
            prev = t;
        } else if t != "::" {
            prev = "";
        }
        i += 1;
    }
    if !prev.is_empty() && is_ident(prev) && prev != "self" {
        insert_symbol(mod_path, prev, paths, names);
    }
    i
}

fn insert_symbol(
    mod_path: &str,
    name: &str,
    paths: &mut HashSet<String>,
    names: &mut HashSet<String>,
) {
    names.insert(name.to_string());
    if mod_path.is_empty() {
        paths.insert(name.to_string());
        return;
    }
    let full = format!("{mod_path}::{name}");
    paths.insert(full.clone());
    let segs: Vec<&str> = full.split("::").collect();
    for i in 1..segs.len() {
        paths.insert(segs[i..].join("::"));
    }
}

fn scan_decl_tokens(src: &str) -> Vec<&str> {
    let b = src.as_bytes();
    let n = b.len();
    let mut out = Vec::with_capacity(n / 8);
    let mut i = 0;

    while i < n {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if i + 1 < n && c == b'/' && b[i + 1] == b'/' {
            i += 2;
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < n && c == b'/' && b[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < n && b[i] == b'*' && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == b'"' {
            i += 1;
            while i < n {
                if b[i] == b'\\' {
                    i += 2;
                } else if b[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if matches!(c, b'r' | b'b' | b'c') {
            if let Some(next) = skip_prefixed_str(b, i) {
                i = next;
                continue;
            }
        }
        if c == b'\'' {
            if i + 2 < n && b[i + 1] != b'\'' && b[i + 1] != b'\\' && b[i + 2] == b'\'' {
                i += 3;
                continue;
            }
            if i + 3 < n && b[i + 1] == b'\\' {
                let mut k = i + 2;
                while k < n && b[k] != b'\'' && k < i + 12 {
                    k += 1;
                }
                if k < n && b[k] == b'\'' {
                    i = k + 1;
                    continue;
                }
            }
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            continue;
        }
        if c == b'r' && i + 2 < n && b[i + 1] == b'#' && (b[i + 2].is_ascii_alphabetic() || b[i + 2] == b'_') {
            let start = i + 2;
            let mut end = start + 1;
            while end < n && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                end += 1;
            }
            out.push(&src[start..end]);
            i = end;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(&src[start..i]);
            continue;
        }
        if i + 1 < n && c == b':' && b[i + 1] == b':' {
            out.push("::");
            i += 2;
            continue;
        }
        match c {
            b'{' => out.push("{"),
            b'}' => out.push("}"),
            b';' => out.push(";"),
            b',' => out.push(","),
            b'!' => out.push("!"),
            b'#' => out.push("#"),
            b'(' => out.push("("),
            b')' => out.push(")"),
            b'[' => out.push("["),
            b']' => out.push("]"),
            _ => {}
        }
        i += 1;
    }
    out
}

fn skip_prefixed_str(b: &[u8], i: usize) -> Option<usize> {
    let n = b.len();
    let c = b[i];
    if matches!(c, b'b' | b'c') && i + 1 < n && b[i + 1] == b'"' {
        let mut k = i + 2;
        while k < n {
            if b[k] == b'\\' {
                k += 2;
            } else if b[k] == b'"' {
                return Some(k + 1);
            } else {
                k += 1;
            }
        }
        return Some(n);
    }
    let j = if c == b'r' {
        i + 1
    } else if i + 1 < n && b[i + 1] == b'r' {
        i + 2
    } else {
        return None;
    };
    let mut h = 0usize;
    while j + h < n && b[j + h] == b'#' {
        h += 1;
    }
    if j + h >= n || b[j + h] != b'"' {
        return None;
    }
    let mut k = j + h + 1;
    while k < n {
        if b[k] == b'"' && k + h < n && b[k + 1..=k + h].iter().all(|&x| x == b'#') {
            return Some(k + 1 + h);
        }
        k += 1;
    }
    Some(n)
}

fn is_ident(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && (b[0].is_ascii_alphabetic() || b[0] == b'_') && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

pub fn load_crate_skip_tokens(manifest_text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(doc) = toml::from_str::<toml::Value>(manifest_text) else {
        return out;
    };
    if let Some(feats) = doc.get("features").and_then(|f| f.as_table()) {
        for k in feats.keys() {
            out.insert(k.clone());
            out.insert(k.replace('-', "_"));
        }
    }
    for sec in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(tbl) = doc.get(sec).and_then(|d| d.as_table()) {
            for (k, v) in tbl {
                out.insert(k.clone());
                out.insert(k.replace('-', "_"));
                if let Some(pkg) = v.as_table().and_then(|t| t.get("package")).and_then(|p| p.as_str()) {
                    out.insert(pkg.to_string());
                    out.insert(pkg.replace('-', "_"));
                }
            }
        }
    }
    out
}

pub fn build_ident_to_crate(crates: &[(String, String)]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (name, rel_root) in crates {
        map.insert(name.clone(), name.clone());
        map.insert(name.replace('-', "_"), name.clone());
        if !rel_root.is_empty() && !rel_root.contains('/') {
            map.entry(rel_root.clone()).or_insert_with(|| name.clone());
        }
    }
    map
}

fn has_descendant_path(paths: &HashSet<String>, target: &str) -> bool {
    let Some((prefix, leaf)) = target.rsplit_once("::") else {
        return false;
    };
    let head = format!("{prefix}::");
    let tail = format!("::{leaf}");
    paths.iter().any(|p| p.starts_with(&head) && p.ends_with(&tail))
}
