use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::file_stamp;
use crate::parse::cargo::{discover_crates, discover_crates_staged, resolve_crate_for_file, CrateInfo};
use crate::parse::rust::parse_rust;
use crate::parse::{is_supported_code_file, is_test_path, module_path_from_rel, ItemKind, Visibility};
use crate::store::{Store, StoredItem};

pub(super) struct AuditFileEntry {
    pub abs: PathBuf,
    pub rel: String,
    pub crate_name: String,
    pub crate_root: String,
    pub is_lib_crate: bool,
    pub read_from_index: bool,
    pub subdirs_override: Option<usize>,
}

pub(super) struct StagedContext {
    pub crates: Vec<CrateInfo>,
    pub files: Vec<AuditFileEntry>,
    pub stamps: HashMap<String, (i64, i64)>,
}

pub(super) fn load_staged_context(
    repo_root: &Path,
    store: Option<&Store>,
    policy: &RepoPolicy,
    crate_filter: Option<&str>,
    include_tests: bool,
    rust_only: bool,
) -> StagedContext {
    let crates = discover_crates_staged(repo_root).unwrap_or_else(|| discover_crates(repo_root));
    let indexed = git_lines(repo_root, &["ls-files", "--cached"]);
    let indexed_set: HashSet<&str> = indexed.iter().map(String::as_str).collect();
    let diverged: HashSet<String> = git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect();
    let exclude: HashSet<&str> = policy.exclude_dirs.iter().map(String::as_str).collect();

    let mut lib_crates: HashSet<String> = HashSet::new();
    for c in &crates {
        let lib_rel = if c.rel_root.is_empty() { "src/lib.rs".to_string() } else { format!("{}/src/lib.rs", c.rel_root) };
        if indexed_set.contains(lib_rel.as_str()) {
            lib_crates.insert(c.name.clone());
            continue;
        }
        let toml_rel = if c.rel_root.is_empty() { "Cargo.toml".to_string() } else { format!("{}/Cargo.toml", c.rel_root) };
        if let Some(text) = git_show_index(repo_root, &toml_rel) {
            if toml::from_str::<toml::Value>(&text).ok().is_some_and(|v| v.get("lib").is_some()) {
                lib_crates.insert(c.name.clone());
            }
        }
    }

    let subdirs_map = build_indexed_subdirs_map(&indexed, &exclude);

    let mut files = Vec::new();
    for rel in &indexed {
        if rel.split('/').any(|seg| exclude.contains(seg)) {
            continue;
        }
        let abs = repo_root.join(rel);
        if rust_only {
            if !rel.ends_with(".rs") {
                continue;
            }
        } else if !is_supported_code_file(&abs) {
            continue;
        }
        if !include_tests && is_test_path(rel) {
            continue;
        }
        let (cname, croot) = resolve_crate_for_file(rel, &crates);
        if crate_filter.is_some_and(|cf| cf != cname) {
            continue;
        }
        let subdirs_override = if rel.ends_with("/mod.rs") || rel == "mod.rs" {
            let parent = Path::new(rel).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            Some(subdirs_map.get(&parent).map(HashSet::len).unwrap_or(0))
        } else {
            None
        };
        files.push(AuditFileEntry {
            abs,
            rel: rel.clone(),
            crate_name: cname.to_string(),
            crate_root: croot.to_string(),
            is_lib_crate: lib_crates.contains(cname),
            read_from_index: diverged.contains(rel),
            subdirs_override,
        });
    }

    let stamps = store
        .and_then(|s| s.file_stamps().ok())
        .map(|m| m.into_iter().map(|(k, v)| (k, (v.mtime_ns, v.size_bytes))).collect())
        .unwrap_or_default();

    StagedContext { crates, files, stamps }
}

pub(super) fn load_bulk_size_items(store: &Store) -> HashMap<String, Vec<StoredItem>> {
    let mut out: HashMap<String, Vec<StoredItem>> = HashMap::new();
    let Ok(mut st) = store.conn.prepare(
        "SELECT file_path, crate_name, kind, qualified_name, start_line, end_line, is_test
         FROM items WHERE kind IN ('fn', 'method', 'mod')",
    ) else {
        return out;
    };
    let Ok(rows) = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)? as usize,
            r.get::<_, i64>(5)? as usize,
            r.get::<_, i64>(6)? != 0,
        ))
    }) else {
        return out;
    };
    for row in rows.flatten() {
        let (file_path, crate_name, kind_s, qualified_name, start_line, end_line, is_test) = row;
        out.entry(file_path.clone()).or_default().push(StoredItem {
            id: String::new(),
            crate_name,
            file_path,
            module_path: String::new(),
            name: String::new(),
            qualified_name,
            kind: ItemKind::from_str(&kind_s),
            visibility: Visibility::Private,
            parent_type: None,
            impl_trait: None,
            start_line,
            end_line,
            signature: String::new(),
            body: String::new(),
            body_hash: String::new(),
            norm_hash: String::new(),
            norm_tokens: String::new(),
            is_test,
            embed_hash: String::new(),
            shadow_ru: None,
            shadow_en: None,
            domain_tags: None,
        });
    }
    out
}

pub(super) fn read_entry_src(repo_root: &Path, entry: &AuditFileEntry) -> Option<String> {
    if entry.read_from_index {
        git_show_index(repo_root, &entry.rel)
    } else {
        std::fs::read_to_string(&entry.abs).ok()
    }
}

pub(super) fn items_for_entry(
    entry: &AuditFileEntry,
    src: &str,
    cached_items: Option<&[StoredItem]>,
    stamp: Option<(i64, i64)>,
) -> Vec<StoredItem> {
    if !entry.read_from_index {
        if let (Some(items), Some(st)) = (cached_items, stamp) {
            if file_stamp(&entry.abs) == Some(st) {
                return items.to_vec();
            }
        }
    }
    if !entry.rel.ends_with(".rs") {
        return Vec::new();
    }
    let mod_path = module_path_from_rel(&entry.crate_name, &entry.crate_root, &entry.rel);
    parse_rust(&entry.rel, &entry.crate_name, &mod_path, src)
        .into_iter()
        .map(|it| StoredItem {
            id: it.id,
            crate_name: it.crate_name,
            file_path: it.file_path,
            module_path: it.module_path,
            name: it.name,
            qualified_name: it.qualified_name,
            kind: it.kind,
            visibility: it.visibility,
            parent_type: it.parent_type,
            impl_trait: it.impl_trait,
            start_line: it.start_line,
            end_line: it.end_line,
            signature: it.signature,
            body: it.body,
            body_hash: it.body_hash,
            norm_hash: it.norm_hash,
            norm_tokens: it.norm_tokens,
            is_test: it.is_test,
            embed_hash: String::new(),
            shadow_ru: None,
            shadow_en: None,
            domain_tags: None,
        })
        .collect()
}

fn build_indexed_subdirs_map(indexed: &[String], exclude: &HashSet<&str>) -> HashMap<String, HashSet<String>> {
    let mut map: HashMap<String, HashSet<String>> = HashMap::new();
    for rel in indexed {
        if rel.split('/').any(|seg| exclude.contains(seg)) {
            continue;
        }
        let mut cur = Path::new(rel).parent();
        while let Some(dir) = cur {
            let Some(parent) = dir.parent() else { break };
            if let Some(child_name) = dir.file_name().and_then(|s| s.to_str()) {
                if child_name != "tests" && !child_name.starts_with('.') {
                    map.entry(parent.to_string_lossy().into_owned())
                        .or_default()
                        .insert(child_name.to_string());
                }
            }
            cur = Some(parent);
        }
    }
    map
}
