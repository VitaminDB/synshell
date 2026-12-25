#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use syn::{ImplItem, Item, TraitItem};

use crate::audit::{git_lines, git_show_index};
use crate::index::file_stamp;
use crate::parse::rust::util::{has_cfg_test, has_test_attr};
use crate::parse::ItemKind;
use crate::store::items::NamedItemRow;
use crate::store::Store;

#[derive(Debug, Clone, Deserialize)]
pub struct NamesConfig {
    #[serde(default = "default_true")]
    pub exclude_tests: bool,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default, rename = "rule")]
    pub rules: Vec<NameRule>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct NameRule {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tokens: Vec<String>,
    #[serde(default)]
    pub allow_paths: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NamesCheckOptions {
    pub file: String,
    pub staged: bool,
}

impl Default for NamesCheckOptions {
    fn default() -> Self {
        Self { file: "tests/names.toml".to_string(), staged: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NameViolation {
    pub key: String,
    pub rule: String,
    pub kind: String,
    pub file: String,
    pub line: usize,
    pub name: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamesCheckReport {
    pub file: String,
    pub staged: bool,
    pub files_scanned: usize,
    pub rules_count: usize,
    pub passed: bool,
    pub counts_by_rule: BTreeMap<String, usize>,
    pub violations: Vec<NameViolation>,
    pub elapsed_ms: u128,
}

struct CompiledRule {
    name: String,
    tokens: HashSet<String>,
    allow_paths: Vec<String>,
}

impl CompiledRule {
    fn from_rule(r: &NameRule) -> Self {
        let tokens = r.tokens.iter().map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect();
        let allow_paths = r.allow_paths.iter().map(|p| normalize_prefix(p)).filter(|p| !p.is_empty()).collect();
        Self { name: r.name.clone(), tokens, allow_paths }
    }

    fn is_allowed(&self, rel: &str) -> bool {
        self.allow_paths.iter().any(|p| {
            if p.ends_with('/') {
                rel.starts_with(p.as_str())
            } else {
                rel == p || rel.starts_with(&format!("{p}/"))
            }
        })
    }

    fn find_token(&self, ident: &str) -> Option<String> {
        for tok in ident_tokens(ident) {
            if self.tokens.contains(&tok) {
                return Some(tok);
            }
        }
        None
    }
}

pub fn names_check(repo_root: &Path, store: Option<&Store>, opts: &NamesCheckOptions) -> Result<NamesCheckReport> {
    let started = Instant::now();
    let rel_file = normalize_file(&opts.file);
    let text = read_config_file(repo_root, &rel_file, opts.staged)?;
    let cfg: NamesConfig = toml::from_str(&text)
        .with_context(|| format!("не удалось разобрать файл правил имён `{rel_file}`"))?;
    if cfg.rules.is_empty() {
        bail!("файл правил имён `{rel_file}` не содержит ни одного [[rule]]");
    }

    let scopes: Vec<String> = if cfg.scopes.is_empty() {
        vec!["crates".to_string(), "app".to_string()]
    } else {
        cfg.scopes.iter().map(|s| s.trim().trim_matches('/').to_string()).filter(|s| !s.is_empty()).collect()
    };

    let files = collect_rs_files(repo_root, &scopes, cfg.exclude_tests, opts.staged);
    let (stamps, mut by_file) = load_store_cache(store);
    let diverged: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
    } else {
        HashSet::new()
    };

    let compiled: Vec<CompiledRule> = cfg.rules.iter().map(CompiledRule::from_rule).collect();
    let mut violations_map: BTreeMap<String, NameViolation> = BTreeMap::new();

    for rel in &files {
        let active_rules: Vec<&CompiledRule> = compiled.iter().filter(|r| !r.is_allowed(rel)).collect();
        if active_rules.is_empty() {
            continue;
        }
        check_path_segments(rel, &active_rules, &mut violations_map);

        let needs_parse = rel.contains("/examples/")
            || !stamps.contains_key(rel)
            || (opts.staged && diverged.contains(rel))
            || stamps.get(rel).is_none_or(|st| file_stamp(&repo_root.join(rel)) != Some(*st));

        let items: Vec<NamedItemRow> = if needs_parse {
            let src = if opts.staged {
                git_show_index(repo_root, rel)
            } else {
                std::fs::read_to_string(repo_root.join(rel)).ok()
            };
            src.as_deref().map(|s| parse_named_items(rel, s)).unwrap_or_default()
        } else {
            by_file.remove(rel).unwrap_or_default()
        };

        for it in &items {
            if cfg.exclude_tests && it.is_test {
                continue;
            }
            for rule in &active_rules {
                if let Some(tok) = rule.find_token(&it.name) {
                    let kind = it.kind.as_str();
                    let key = format!("{}:{}:{}:{}", rule.name, kind, rel, it.name);
                    violations_map.entry(key.clone()).or_insert_with(|| NameViolation {
                        key,
                        rule: rule.name.clone(),
                        kind: kind.to_string(),
                        file: rel.clone(),
                        line: it.start_line,
                        name: it.name.clone(),
                        token: tok,
                    });
                }
            }
        }
    }

    let violations: Vec<NameViolation> = violations_map.into_values().collect();
    let mut counts_by_rule: BTreeMap<String, usize> = cfg.rules.iter().map(|r| (r.name.clone(), 0)).collect();
    for v in &violations {
        *counts_by_rule.entry(v.rule.clone()).or_insert(0) += 1;
    }
    let passed = violations.is_empty();
    Ok(NamesCheckReport {
        file: rel_file,
        staged: opts.staged,
        files_scanned: files.len(),
        rules_count: cfg.rules.len(),
        passed,
        counts_by_rule,
        violations,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

pub fn ident_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            continue;
        }
        let split = if cur.is_empty() {
            false
        } else {
            let prev = chars[idx - 1];
            let next_lower = chars.get(idx + 1).is_some_and(|n| n.is_lowercase());
            (ch.is_uppercase() && (prev.is_lowercase() || prev.is_ascii_digit()))
                || (ch.is_uppercase() && prev.is_uppercase() && next_lower)
        };
        if split {
            out.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        out.push(cur.to_ascii_lowercase());
    }
    out
}

pub fn is_names_test_path(rel: &str) -> bool {
    let p = format!("/{rel}");
    ["/tests/", "/benches/", "/tests_"].iter().any(|t| p.contains(t)) || p.ends_with("/tests.rs")
}

fn check_path_segments(rel: &str, rules: &[&CompiledRule], out: &mut BTreeMap<String, NameViolation>) {
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.is_empty() {
        return;
    }
    for i in 0..parts.len().saturating_sub(1) {
        let seg = parts[i];
        let dir_prefix = parts[..=i].join("/");
        for rule in rules {
            if let Some(tok) = rule.find_token(seg) {
                let key = format!("{}:dir:{}", rule.name, dir_prefix);
                out.entry(key.clone()).or_insert_with(|| NameViolation {
                    key,
                    rule: rule.name.clone(),
                    kind: "dir".to_string(),
                    file: dir_prefix.clone(),
                    line: 0,
                    name: seg.to_string(),
                    token: tok,
                });
            }
        }
    }
    let fname = parts[parts.len() - 1];
    if !matches!(fname, "mod.rs" | "lib.rs" | "main.rs" | "build.rs") {
        let stem = fname.strip_suffix(".rs").unwrap_or(fname);
        for rule in rules {
            if let Some(tok) = rule.find_token(stem) {
                let key = format!("{}:file:{}", rule.name, rel);
                out.entry(key.clone()).or_insert_with(|| NameViolation {
                    key,
                    rule: rule.name.clone(),
                    kind: "file".to_string(),
                    file: rel.to_string(),
                    line: 0,
                    name: stem.to_string(),
                    token: tok,
                });
            }
        }
    }
}

pub fn parse_named_items(rel_path: &str, src: &str) -> Vec<NamedItemRow> {
    let Ok(file) = syn::parse_file(src) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk_named_items(rel_path, &file.items, false, &mut out);
    out
}

fn walk_named_items(rel_path: &str, items: &[Item], in_test: bool, out: &mut Vec<NamedItemRow>) {
    for item in items {
        match item {
            Item::Fn(f) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: f.sig.ident.to_string(),
                kind: ItemKind::Fn,
                start_line: f.sig.ident.span().start().line,
                is_test: in_test || has_test_attr(&f.attrs),
            }),
            Item::Struct(s) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: s.ident.to_string(),
                kind: ItemKind::Struct,
                start_line: s.ident.span().start().line,
                is_test: in_test || has_cfg_test(&s.attrs),
            }),
            Item::Enum(e) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: e.ident.to_string(),
                kind: ItemKind::Enum,
                start_line: e.ident.span().start().line,
                is_test: in_test || has_cfg_test(&e.attrs),
            }),
            Item::Trait(t) => {
                let test = in_test || has_cfg_test(&t.attrs);
                out.push(NamedItemRow {
                    file_path: rel_path.to_string(),
                    name: t.ident.to_string(),
                    kind: ItemKind::Trait,
                    start_line: t.ident.span().start().line,
                    is_test: test,
                });
                for ti in &t.items {
                    if let TraitItem::Fn(m) = ti {
                        out.push(NamedItemRow {
                            file_path: rel_path.to_string(),
                            name: m.sig.ident.to_string(),
                            kind: ItemKind::Method,
                            start_line: m.sig.ident.span().start().line,
                            is_test: test || has_test_attr(&m.attrs),
                        });
                    }
                }
            }
            Item::Type(t) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: t.ident.to_string(),
                kind: ItemKind::TypeAlias,
                start_line: t.ident.span().start().line,
                is_test: in_test || has_cfg_test(&t.attrs),
            }),
            Item::Const(c) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: c.ident.to_string(),
                kind: ItemKind::Const,
                start_line: c.ident.span().start().line,
                is_test: in_test || has_cfg_test(&c.attrs),
            }),
            Item::Static(s) => out.push(NamedItemRow {
                file_path: rel_path.to_string(),
                name: s.ident.to_string(),
                kind: ItemKind::Static,
                start_line: s.ident.span().start().line,
                is_test: in_test || has_cfg_test(&s.attrs),
            }),
            Item::Macro(m) => {
                if let Some(ident) = &m.ident {
                    out.push(NamedItemRow {
                        file_path: rel_path.to_string(),
                        name: ident.to_string(),
                        kind: ItemKind::Macro,
                        start_line: ident.span().start().line,
                        is_test: in_test || has_cfg_test(&m.attrs),
                    });
                }
            }
            Item::Impl(imp) => {
                let test = in_test || has_cfg_test(&imp.attrs);
                for ii in &imp.items {
                    if let ImplItem::Fn(m) = ii {
                        out.push(NamedItemRow {
                            file_path: rel_path.to_string(),
                            name: m.sig.ident.to_string(),
                            kind: ItemKind::Method,
                            start_line: m.sig.ident.span().start().line,
                            is_test: test || has_test_attr(&m.attrs),
                        });
                    }
                }
            }
            Item::Mod(m) => {
                let test = in_test || has_cfg_test(&m.attrs) || m.ident == "tests";
                out.push(NamedItemRow {
                    file_path: rel_path.to_string(),
                    name: m.ident.to_string(),
                    kind: ItemKind::Mod,
                    start_line: m.ident.span().start().line,
                    is_test: test,
                });
                if let Some((_, sub_items)) = &m.content {
                    walk_named_items(rel_path, sub_items, test, out);
                }
            }
            _ => {}
        }
    }
}

fn load_store_cache(store: Option<&Store>) -> (HashMap<String, (i64, i64)>, HashMap<String, Vec<NamedItemRow>>) {
    let Some(st) = store else {
        return (HashMap::new(), HashMap::new());
    };
    let Ok(stamps) = st.all_rust_file_stamps() else {
        return (HashMap::new(), HashMap::new());
    };
    let Ok(rows) = st.all_named_items() else {
        return (HashMap::new(), HashMap::new());
    };
    let mut by_file: HashMap<String, Vec<NamedItemRow>> = HashMap::new();
    for r in rows {
        by_file.entry(r.file_path.clone()).or_default().push(r);
    }
    (stamps, by_file)
}

fn collect_rs_files(repo_root: &Path, scopes: &[String], exclude_tests: bool, staged: bool) -> Vec<String> {
    let mut set = BTreeSet::new();
    if staged {
        let mut args = vec!["ls-files", "--cached", "--"];
        let scope_refs: Vec<&str> = scopes.iter().map(String::as_str).collect();
        args.extend(scope_refs);
        for rel in git_lines(repo_root, &args) {
            if rel.ends_with(".rs") && !rel.contains("/target/") && (!exclude_tests || !is_names_test_path(&rel)) {
                set.insert(rel);
            }
        }
    } else {
        for sc in scopes {
            let dir = repo_root.join(sc);
            if dir.is_dir() {
                walk_rs(repo_root, &dir, exclude_tests, &mut set);
            }
        }
    }
    set.into_iter().collect()
}

fn walk_rs(repo_root: &Path, dir: &Path, exclude_tests: bool, out: &mut BTreeSet<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        let fname = entry.file_name();
        let fname_s = fname.to_str().unwrap_or("");
        if ft.is_dir() {
            if fname_s == "target" || fname_s.starts_with('.') {
                continue;
            }
            if exclude_tests && (fname_s == "tests" || fname_s == "benches" || fname_s.starts_with("tests_")) {
                continue;
            }
            walk_rs(repo_root, &path, exclude_tests, out);
        } else if ft.is_file() && fname_s.ends_with(".rs") {
            if let Ok(rel) = path.strip_prefix(repo_root) {
                let s = rel.to_string_lossy().into_owned();
                if !exclude_tests || !is_names_test_path(&s) {
                    out.insert(s);
                }
            }
        }
    }
}

fn read_config_file(repo_root: &Path, rel_file: &str, staged: bool) -> Result<String> {
    let p = Path::new(rel_file);
    if p.is_absolute() {
        return std::fs::read_to_string(p).with_context(|| format!("не прочитать `{rel_file}`"));
    }
    if staged {
        if let Some(text) = git_show_index(repo_root, rel_file) {
            return Ok(text);
        }
    }
    let abs: PathBuf = repo_root.join(rel_file);
    std::fs::read_to_string(&abs).with_context(|| format!("не прочитать `{}`", abs.display()))
}

fn normalize_file(file: &str) -> String {
    let f = file.trim().trim_start_matches("./");
    if f.is_empty() { "tests/names.toml".to_string() } else { f.to_string() }
}

fn normalize_prefix(p: &str) -> String {
    p.trim().trim_start_matches("./").to_string()
}
