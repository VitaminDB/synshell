use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audit::repo::{audit_repo, AuditOptions};
use crate::audit::rules::comments::count_rust_comments;
use crate::query::api::{api_check, ApiCheckOptions};
use crate::query::check::baselines::{check_kv_baseline, check_set_baseline, parse_dup_baseline};
use crate::query::check::config::ChecksConfig;
use crate::query::check::snapshot::RepoSnapshot;
use crate::query::deps::{deps_check_with_cache, DepsCheckOptions};
use crate::query::dup_lines::{dup_lines_check_with_cache, DupLinesCheckOptions};
use crate::query::empty_dirs::{empty_dirs_check, EmptyDirsCheckOptions};
use crate::query::layers::{layers_check, LayersCheckOptions};
use crate::query::modularity::{modularity_check_with_cache, ModularityCheckOptions};
use crate::query::names::{names_check, NamesCheckOptions};
use crate::query::passport::{passport_check, PassportCheckOptions};
use crate::query::patterns::{pattern_check_with_cache, PatternsConfig};
use crate::query::unused_deps::{unused_deps_check, UnusedDepsCheckOptions};
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct UnifiedCheckOptions {
    pub config_file: String,
    pub staged: bool,
    pub only: Vec<String>,
}

impl Default for UnifiedCheckOptions {
    fn default() -> Self {
        Self {
            config_file: "tests/checks.toml".to_string(),
            staged: true,
            only: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckItemReport {
    pub name: String,
    pub passed: bool,
    pub summary: String,
    pub details: Vec<String>,
    pub hint: Option<String>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedCheckReport {
    pub config_file: String,
    pub staged: bool,
    pub passed: bool,
    pub checks: Vec<CheckItemReport>,
    pub snapshot_ms: u128,
    pub elapsed_ms: u128,
}

pub fn run_all_checks(
    repo_root: &Path,
    store: Option<&Store>,
    opts: &UnifiedCheckOptions,
) -> Result<UnifiedCheckReport> {
    let started = Instant::now();
    let snap = RepoSnapshot::load(repo_root, opts.staged);
    let snap_ref = &snap;
    let snapshot_ms = started.elapsed().as_millis();

    let cfg_text = snap_ref
        .read_text(repo_root, &opts.config_file)
        .with_context(|| format!("не прочитать `{}`", opts.config_file))?;
    let cfg: ChecksConfig = toml::from_str(&cfg_text)
        .with_context(|| format!("не удалось разобрать `{}`", opts.config_file))?;

    let want = |name: &str| -> bool { opts.only.is_empty() || opts.only.iter().any(|o| o == name) };

    let mut tasks: Vec<Box<dyn FnOnce() -> CheckItemReport + Send + Sync + '_>> = Vec::new();

    if let Some(c) = cfg.dup.clone().filter(|_| want("dup")) {
        tasks.push(Box::new(move || run_dup(repo_root, snap_ref, &c)));
    }
    for p in cfg.patterns.clone() {
        if want(&p.name) {
            tasks.push(Box::new(move || run_pattern(repo_root, snap_ref, &p)));
        }
    }

    let need_gs = cfg.global_state.is_some() && want("global-state");
    let need_size = cfg.size.is_some() && want("size");
    let need_names = cfg.names.is_some() && want("names");
    let need_api = cfg.api.is_some() && want("api");
    let gs_cfg = cfg.global_state.clone();
    let size_cfg = cfg.size.clone();
    let names_cfg = cfg.names.clone();
    let api_cfg = cfg.api.clone();

    if let Some(c) = cfg.layers.clone().filter(|_| want("layers")) {
        tasks.push(Box::new(move || run_layers(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.unused_deps.clone().filter(|_| want("unused-deps")) {
        tasks.push(Box::new(move || run_unused_deps(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.comments.clone().filter(|_| want("comments")) {
        tasks.push(Box::new(move || run_comments(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.empty_dirs.clone().filter(|_| want("empty-dirs")) {
        tasks.push(Box::new(move || run_empty_dirs(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.passport.clone().filter(|_| want("crate-passport")) {
        tasks.push(Box::new(move || run_passport(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.deps.clone().filter(|_| want("deps")) {
        tasks.push(Box::new(move || run_deps(repo_root, snap_ref, &c)));
    }
    if let Some(c) = cfg.modularity.clone().filter(|_| want("modularity")) {
        tasks.push(Box::new(move || run_modularity(repo_root, snap_ref, &c)));
    }

    let mut results = std::thread::scope(|s| {
        let bg = s.spawn(|| tasks.into_par_iter().map(|f| f()).collect::<Vec<_>>());
        let mut store_items = Vec::new();
        if need_gs || need_size {
            store_items.extend(run_audit_pair(
                repo_root,
                store,
                snap_ref,
                gs_cfg.as_ref().filter(|_| need_gs),
                size_cfg.as_ref().filter(|_| need_size),
            ));
        }
        if let Some(c) = names_cfg.as_ref().filter(|_| need_names) {
            store_items.push(run_names(repo_root, store, snap_ref, c));
        }
        if let Some(c) = api_cfg.as_ref().filter(|_| need_api) {
            store_items.push(run_api(repo_root, store, snap_ref, c));
        }
        let mut out = bg.join().unwrap_or_default();
        out.extend(store_items);
        out
    });
    results.sort_by(|a, b| order_rank(&a.name).cmp(&order_rank(&b.name)).then(a.name.cmp(&b.name)));

    let passed = results.iter().all(|c| c.passed);
    Ok(UnifiedCheckReport {
        config_file: opts.config_file.clone(),
        staged: opts.staged,
        passed,
        checks: results,
        snapshot_ms,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn order_rank(name: &str) -> usize {
    match name {
        "dup" => 1,
        "arch-check" => 2,
        "global-state" => 3,
        "size" => 4,
        "layers" => 5,
        "names" => 6,
        "unused-deps" => 7,
        "comments" => 8,
        "empty-dirs" => 9,
        "crate-passport" => 10,
        "api" => 11,
        "deps" => 12,
        "core-lang-free" => 13,
        "modularity" => 14,
        _ => 20,
    }
}

fn run_dup(repo_root: &Path, snap: &RepoSnapshot, cfg: &crate::query::check::config::DupCheckCfg) -> CheckItemReport {
    let t = Instant::now();
    let def = DupLinesCheckOptions::default();
    let opts = DupLinesCheckOptions {
        scopes: if cfg.scopes.is_empty() { def.scopes } else { cfg.scopes.clone() },
        extensions: if cfg.extensions.is_empty() { def.extensions } else { cfg.extensions.clone() },
        ignore_paths: if cfg.ignore.is_empty() { def.ignore_paths } else { cfg.ignore.clone() },
        min_lines: cfg.min_lines,
        min_tokens: cfg.min_tokens,
        staged: snap.staged,
    };
    let rep = dup_lines_check_with_cache(&opts, &snap.source_files, &snap.files);
    let Some(base_txt) = snap.read_text(repo_root, &cfg.baseline) else {
        return fail_item("dup", format!("нет базы `{}`", cfg.baseline), vec![], t);
    };
    let Some((blines, bclones)) = parse_dup_baseline(&base_txt) else {
        return fail_item("dup", format!("испорчена база `{}`", cfg.baseline), vec![], t);
    };
    if let Some(head_txt) = snap.read_head_text(repo_root, &cfg.baseline) {
        if let Some((hlines, _)) = parse_dup_baseline(&head_txt) {
            if blines > hlines {
                return fail_item("dup", format!("базу `{}` повышать запрещено: {hlines} -> {blines}", cfg.baseline), vec![], t);
            }
        }
    }
    if rep.duplicated_lines > blines {
        let mut details: Vec<String> = rep
            .duplicates
            .iter()
            .take(20)
            .map(|d| {
                format!(
                    "{}:{}-{} = {}:{}-{} ({}L/{}T)",
                    d.first_file, d.first_start, d.first_end, d.second_file, d.second_start, d.second_end, d.lines, d.tokens
                )
            })
            .collect();
        if rep.duplicates.len() > 20 {
            details.push(format!("... ещё {}", rep.duplicates.len() - 20));
        }
        return fail_item(
            "dup",
            format!("повторов кода стало больше: строк {blines} -> {}, клонов {bclones} -> {}", rep.duplicated_lines, rep.clones),
            details,
            t,
        );
    }
    let hint = (rep.duplicated_lines < blines)
        .then(|| "стало меньше базы — зафиксировать: tests/dup-check.sh --update".to_string());
    CheckItemReport {
        name: "dup".to_string(),
        passed: true,
        summary: format!("строк повторов {}/{blines} (клонов {}, {}ms)", rep.duplicated_lines, rep.clones, t.elapsed().as_millis()),
        details: vec![],
        hint,
        elapsed_ms: t.elapsed().as_millis(),
    }
}

fn run_pattern(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::PatternCheckCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let Some(text) = snap.read_text(repo_root, &cfg.file) else {
        return fail_item(&cfg.name, format!("не прочитать `{}`", cfg.file), vec![], t);
    };
    let parsed: PatternsConfig = match toml::from_str(&text) {
        Ok(c) => c,
        Err(e) => return fail_item(&cfg.name, format!("ошибка разбора `{}`: {e}", cfg.file), vec![], t),
    };
    let rep = match pattern_check_with_cache(&cfg.file, snap.staged, &parsed, &snap.rs_files, &snap.files) {
        Ok(r) => r,
        Err(e) => return fail_item(&cfg.name, format!("ошибка `{}`: {e}", cfg.file), vec![], t),
    };

    let Some(base_file) = cfg.baseline.as_deref() else {
        if rep.total > 0 {
            let details: Vec<String> = rep
                .hits
                .iter()
                .take(30)
                .map(|h| format!("[{}] {}:{}  {}", h.rule, h.file, h.line, h.snippet))
                .collect();
            return fail_item(&cfg.name, format!("итого {} (ожидалось 0)", rep.total), details, t);
        }
        return CheckItemReport {
            name: cfg.name.clone(),
            passed: true,
            summary: format!("ok (0, {}ms)", t.elapsed().as_millis()),
            details: vec![],
            hint: None,
            elapsed_ms: t.elapsed().as_millis(),
        };
    };

    let diff = match check_kv_baseline(repo_root, snap, base_file, &rep.rule_order, &rep.counts) {
        Ok(d) => d,
        Err(e) => return fail_item(&cfg.name, e, vec![], t),
    };
    if !diff.raised.is_empty() {
        let details = diff.raised.iter().map(|(k, h, b)| format!("{k}: {h} -> {b}")).collect();
        return fail_item(&cfg.name, format!("базу `{base_file}` повышать запрещено"), details, t);
    }
    if !diff.increased.is_empty() {
        let mut details = Vec::new();
        for (k, b, n) in &diff.increased {
            details.push(format!("{k}: {b} -> {n}"));
            for h in rep.hits.iter().filter(|h| &h.rule == k).take(20) {
                details.push(format!("  {}:{}  {}", h.file, h.line, h.snippet));
            }
        }
        return fail_item(&cfg.name, "превышена база".to_string(), details, t);
    }
    let parts: Vec<String> = rep
        .rule_order
        .iter()
        .map(|k| format!("{k} {}", rep.counts.get(k).unwrap_or(&0)))
        .collect();
    let hint = (!diff.decreased.is_empty()).then(|| format!("стало меньше базы `{base_file}`"));
    CheckItemReport {
        name: cfg.name.clone(),
        passed: true,
        summary: format!("{} ({}ms)", parts.join(", "), t.elapsed().as_millis()),
        details: vec![],
        hint,
        elapsed_ms: t.elapsed().as_millis(),
    }
}

fn run_audit_pair(
    repo_root: &Path,
    store: Option<&Store>,
    snap: &RepoSnapshot,
    gs_cfg: Option<&crate::query::check::config::BaselineCfg>,
    size_cfg: Option<&crate::query::check::config::BaselineCfg>,
) -> Vec<CheckItemReport> {
    let t = Instant::now();
    let mut rules = Vec::new();
    if gs_cfg.is_some() {
        rules.push("global_mutable_state".to_string());
    }
    if size_cfg.is_some() {
        rules.push("max_file_lines".to_string());
        rules.push("max_fn_lines".to_string());
        rules.push("bloated_mod_rs".to_string());
    }
    let opts = AuditOptions {
        crate_filter: None,
        include_tests: false,
        max_per_rule: 0,
        rules,
        staged: snap.staged,
    };
    let rep = match audit_repo(repo_root, store, &snap.policy, &opts) {
        Ok(r) => r,
        Err(e) => {
            let mut out = Vec::new();
            if gs_cfg.is_some() {
                out.push(fail_item("global-state", format!("ошибка audit_repo: {e}"), vec![], t));
            }
            if size_cfg.is_some() {
                out.push(fail_item("size", format!("ошибка audit_repo: {e}"), vec![], t));
            }
            return out;
        }
    };
    let mut out = Vec::new();
    if let Some(cfg) = gs_cfg {
        let keys = vec!["global_mutable_state".to_string()];
        let mut counts = BTreeMap::new();
        let n = *rep.violation_counts.get("global_mutable_state").unwrap_or(&0);
        counts.insert("global_mutable_state".to_string(), n);
        match check_kv_baseline(repo_root, snap, &cfg.baseline, &keys, &counts) {
            Err(e) => out.push(fail_item("global-state", e, vec![], t)),
            Ok(d) if !d.raised.is_empty() => {
                out.push(fail_item("global-state", format!("базу `{}` повышать запрещено", cfg.baseline), vec![], t));
            }
            Ok(d) if !d.increased.is_empty() => {
                let details: Vec<String> = rep
                    .violations
                    .iter()
                    .filter(|v| v.rule == "global_mutable_state")
                    .take(25)
                    .map(|v| format!("{}:{}  {}", v.file, v.line, v.message))
                    .collect();
                let (_, b, c) = &d.increased[0];
                out.push(fail_item("global-state", format!("стало больше: {b} -> {c}"), details, t));
            }
            Ok(d) => {
                let b = d.base_map["global_mutable_state"];
                out.push(CheckItemReport {
                    name: "global-state".to_string(),
                    passed: true,
                    summary: format!("ok ({n}/{b}, {}ms)", t.elapsed().as_millis()),
                    details: vec![],
                    hint: (!d.decreased.is_empty()).then(|| "стало меньше базы: tests/global-state-check.sh --update".to_string()),
                    elapsed_ms: t.elapsed().as_millis(),
                });
            }
        }
    }
    if let Some(cfg) = size_cfg {
        let keys = vec![
            "max_file_lines".to_string(),
            "max_fn_lines".to_string(),
            "bloated_mod_rs".to_string(),
        ];
        let mut counts = BTreeMap::new();
        for k in &keys {
            counts.insert(k.clone(), *rep.violation_counts.get(k).unwrap_or(&0));
        }
        match check_kv_baseline(repo_root, snap, &cfg.baseline, &keys, &counts) {
            Err(e) => out.push(fail_item("size", e, vec![], t)),
            Ok(d) if !d.raised.is_empty() => {
                out.push(fail_item("size", format!("базу `{}` повышать запрещено", cfg.baseline), vec![], t));
            }
            Ok(d) if !d.increased.is_empty() => {
                let mut details = Vec::new();
                for (k, b, c) in &d.increased {
                    details.push(format!("{k}: {b} -> {c}"));
                    for v in rep.violations.iter().filter(|v| &v.rule == k).take(15) {
                        details.push(format!("  {}:{}  {}", v.file, v.line, v.message));
                    }
                }
                out.push(fail_item("size", "превышена база размеров".to_string(), details, t));
            }
            Ok(d) => {
                let parts: Vec<String> = keys
                    .iter()
                    .map(|k| format!("{k} {}/{}", counts[k], d.base_map[k]))
                    .collect();
                out.push(CheckItemReport {
                    name: "size".to_string(),
                    passed: true,
                    summary: format!("ok ({}, {}ms)", parts.join(", "), t.elapsed().as_millis()),
                    details: vec![],
                    hint: (!d.decreased.is_empty()).then(|| "стало меньше базы: tests/size-check.sh --update".to_string()),
                    elapsed_ms: t.elapsed().as_millis(),
                });
            }
        }
    }
    out
}

fn run_layers(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::FileBaselineCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let rep = match layers_check(repo_root, &LayersCheckOptions { file: cfg.file.clone(), staged: snap.staged }) {
        Ok(r) => r,
        Err(e) => return fail_item("layers", format!("{e}"), vec![], t),
    };
    if !rep.cycles.is_empty() || !rep.unassigned.is_empty() || !rep.unknown_crates.is_empty() || !rep.duplicate_crates.is_empty() {
        let mut details = Vec::new();
        for c in &rep.cycles {
            details.push(format!("цикл: {}", c.join(" -> ")));
        }
        if !rep.unassigned.is_empty() {
            details.push(format!("не распределены: {}", rep.unassigned.join(", ")));
        }
        if !rep.unknown_crates.is_empty() {
            details.push(format!("неизвестные: {}", rep.unknown_crates.join(", ")));
        }
        if !rep.duplicate_crates.is_empty() {
            details.push(format!("повторы: {}", rep.duplicate_crates.join(", ")));
        }
        return fail_item("layers", "нарушена структура слоёв".to_string(), details, t);
    }
    let cur: BTreeSet<String> = rep.violations.iter().map(|v| v.key.clone()).collect();
    match check_set_baseline(repo_root, snap, &cfg.baseline, &cur) {
        Err(e) => fail_item("layers", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("layers", format!("базу `{}` повышать запрещено", cfg.baseline), d.raised, t),
        Ok(d) if !d.added.is_empty() => fail_item("layers", "новые зависимости вверх по слоям".to_string(), d.added, t),
        Ok(d) => CheckItemReport {
            name: "layers".to_string(),
            passed: true,
            summary: format!("ok ({} крейт., {} слоёв, {}/{}, {}ms)", rep.crates_total, rep.layers_count, cur.len(), d.base_count, t.elapsed().as_millis()),
            details: vec![],
            hint: (!d.fixed.is_empty()).then(|| "стало меньше базы: tests/layers-check.sh --update".to_string()),
            elapsed_ms: t.elapsed().as_millis(),
        },
    }
}

fn run_names(
    repo_root: &Path,
    store: Option<&Store>,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::FileBaselineCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let rep = match names_check(repo_root, store, &NamesCheckOptions { file: cfg.file.clone(), staged: snap.staged }) {
        Ok(r) => r,
        Err(e) => return fail_item("names", format!("{e}"), vec![], t),
    };
    let cur: BTreeSet<String> = rep.violations.iter().map(|v| v.key.clone()).collect();
    match check_set_baseline(repo_root, snap, &cfg.baseline, &cur) {
        Err(e) => fail_item("names", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("names", format!("базу `{}` повышать запрещено", cfg.baseline), d.raised, t),
        Ok(d) if !d.added.is_empty() => fail_item("names", "новые запрещённые имена".to_string(), d.added, t),
        Ok(d) => {
            let parts: Vec<String> = rep.counts_by_rule.iter().map(|(k, v)| format!("{k}={v}")).collect();
            CheckItemReport {
                name: "names".to_string(),
                passed: true,
                summary: format!("ok ({}/{}; {}, {}ms)", cur.len(), d.base_count, parts.join(", "), t.elapsed().as_millis()),
                details: vec![],
                hint: (!d.fixed.is_empty()).then(|| "стало меньше базы: tests/names-check.sh --update".to_string()),
                elapsed_ms: t.elapsed().as_millis(),
            }
        }
    }
}

fn run_unused_deps(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::BaselineCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let rep = match unused_deps_check(repo_root, &UnusedDepsCheckOptions { staged: snap.staged, crate_filter: None }) {
        Ok(r) => r,
        Err(e) => return fail_item("unused-deps", format!("{e}"), vec![], t),
    };
    let cur: BTreeSet<String> = rep.violations.iter().map(|v| v.key.clone()).collect();
    match check_set_baseline(repo_root, snap, &cfg.baseline, &cur) {
        Err(e) => fail_item("unused-deps", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("unused-deps", format!("базу `{}` повышать запрещено", cfg.baseline), d.raised, t),
        Ok(d) if !d.added.is_empty() => fail_item("unused-deps", "новые неиспользуемые зависимости".to_string(), d.added, t),
        Ok(d) => CheckItemReport {
            name: "unused-deps".to_string(),
            passed: true,
            summary: format!("ok ({} крейт., {} завис., {}/{}, {}ms)", rep.crates_total, rep.deps_checked, cur.len(), d.base_count, t.elapsed().as_millis()),
            details: vec![],
            hint: (!d.fixed.is_empty()).then(|| "стало меньше базы: tests/unused-deps-check.sh --update".to_string()),
            elapsed_ms: t.elapsed().as_millis(),
        },
    }
}

fn run_comments(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::BaselineCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let hits: Vec<(String, usize, usize)> = snap
        .rs_files
        .par_iter()
        .filter_map(|rel| {
            let src = snap.files.get(rel)?;
            let (ln, cnt) = count_rust_comments(src)?;
            Some((rel.clone(), ln, cnt))
        })
        .collect();
    let count = hits.len();
    let keys = vec!["forbid_comments".to_string()];
    let mut counts = BTreeMap::new();
    counts.insert("forbid_comments".to_string(), count);
    match check_kv_baseline(repo_root, snap, &cfg.baseline, &keys, &counts) {
        Err(e) => fail_item("comments", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("comments", format!("базу `{}` повышать запрещено", cfg.baseline), vec![], t),
        Ok(d) if !d.increased.is_empty() => {
            let details: Vec<String> = hits
                .iter()
                .take(25)
                .map(|(f, ln, cnt)| format!("{f}:{ln} ({cnt} строк комментариев)"))
                .collect();
            let (_, b, c) = &d.increased[0];
            fail_item("comments", format!("обнаружены комментарии: {b} -> {c}"), details, t)
        }
        Ok(d) => CheckItemReport {
            name: "comments".to_string(),
            passed: true,
            summary: format!("ok ({}/{}, {} файлов, {}ms)", count, d.base_map["forbid_comments"], snap.rs_files.len(), t.elapsed().as_millis()),
            details: vec![],
            hint: (!d.decreased.is_empty()).then(|| "стало меньше базы: tests/comments-check.sh --update".to_string()),
            elapsed_ms: t.elapsed().as_millis(),
        },
    }
}

fn run_empty_dirs(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::EmptyDirsCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let rep = match empty_dirs_check(repo_root, &EmptyDirsCheckOptions { scopes: cfg.scopes.clone() }) {
        Ok(r) => r,
        Err(e) => return fail_item("empty-dirs", format!("{e}"), vec![], t),
    };
    let cur: BTreeSet<String> = rep.violations.iter().map(|v| v.key.clone()).collect();
    match check_set_baseline(repo_root, snap, &cfg.baseline, &cur) {
        Err(e) => fail_item("empty-dirs", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("empty-dirs", format!("базу `{}` повышать запрещено", cfg.baseline), d.raised, t),
        Ok(d) if !d.added.is_empty() => fail_item("empty-dirs", "обнаружены пустые каталоги".to_string(), d.added, t),
        Ok(d) => CheckItemReport {
            name: "empty-dirs".to_string(),
            passed: true,
            summary: format!("ok ({} катал., {}/{}, {}ms)", rep.dirs_scanned, cur.len(), d.base_count, t.elapsed().as_millis()),
            details: vec![],
            hint: (!d.fixed.is_empty()).then(|| "стало меньше базы: tests/empty-dirs-check.sh --update".to_string()),
            elapsed_ms: t.elapsed().as_millis(),
        },
    }
}

fn run_passport(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::PassportCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let rep = match passport_check(
        repo_root,
        &PassportCheckOptions {
            api_dir: cfg.api_dir.clone(),
            layers_file: cfg.layers_file.clone(),
            staged: snap.staged,
            crate_filter: None,
        },
    ) {
        Ok(r) => r,
        Err(e) => return fail_item("crate-passport", format!("{e}"), vec![], t),
    };
    let missing: Vec<String> = rep
        .violations
        .iter()
        .filter(|v| v.kind == "missing_passport")
        .map(|v| v.file.clone())
        .collect();
    if !missing.is_empty() {
        return fail_item("crate-passport", "отсутствуют или пусты CRATE.md".to_string(), missing, t);
    }
    let cur: BTreeSet<String> = rep.violations.iter().map(|v| v.key.clone()).collect();
    match check_set_baseline(repo_root, snap, &cfg.baseline, &cur) {
        Err(e) => fail_item("crate-passport", e, vec![], t),
        Ok(d) if !d.raised.is_empty() => fail_item("crate-passport", format!("базу `{}` повышать запрещено", cfg.baseline), d.raised, t),
        Ok(d) if !d.added.is_empty() => {
            let details: Vec<String> = d
                .added
                .iter()
                .filter_map(|k| rep.violations.iter().find(|v| &v.key == k))
                .map(|v| format!("[{}] {}:{}  {} — {}", v.kind, v.file, v.line, v.item, v.message))
                .collect();
            fail_item("crate-passport", "устаревшие упоминания или зависимости в CRATE.md".to_string(), details, t)
        }
        Ok(d) => CheckItemReport {
            name: "crate-passport".to_string(),
            passed: true,
            summary: format!("ok ({}/{} CRATE.md, {}/{}, {}ms)", rep.passports_checked, rep.crates_total, cur.len(), d.base_count, t.elapsed().as_millis()),
            details: vec![],
            hint: (!d.fixed.is_empty()).then(|| "стало меньше базы: tests/crate-passport-check.sh --update".to_string()),
            elapsed_ms: t.elapsed().as_millis(),
        },
    }
}

fn run_api(
    repo_root: &Path,
    store: Option<&Store>,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::ApiCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let Some(st) = store else {
        return CheckItemReport {
            name: "api".to_string(),
            passed: true,
            summary: format!("ok (индекс не открыт, {}ms)", t.elapsed().as_millis()),
            details: vec![],
            hint: None,
            elapsed_ms: t.elapsed().as_millis(),
        };
    };
    let rep = match api_check(
        repo_root,
        st,
        &ApiCheckOptions { dir: cfg.dir.clone(), crates: vec![], files: vec![], staged: snap.staged },
    ) {
        Ok(r) => r,
        Err(e) => return fail_item("api", format!("{e}"), vec![], t),
    };
    if !rep.passed {
        let mut details = Vec::new();
        for d in &rep.diffs {
            if d.missing_snapshot {
                details.push(format!("{}: нет снимка", d.crate_name));
            } else if d.extra_snapshot {
                details.push(format!("{}: лишний снимок", d.crate_name));
            } else {
                details.push(format!("{}: +{} / -{}", d.crate_name, d.added.len(), d.removed.len()));
            }
        }
        return fail_item("api", "расхождение снимков публичного API".to_string(), details, t);
    }
    let summary = if rep.crates_checked == 0 {
        format!("ok (нет затронутых крейтов, {}ms)", t.elapsed().as_millis())
    } else {
        format!("ok ({} крейт., {}ms)", rep.crates_checked, t.elapsed().as_millis())
    };
    CheckItemReport {
        name: "api".to_string(),
        passed: true,
        summary,
        details: vec![],
        hint: None,
        elapsed_ms: t.elapsed().as_millis(),
    }
}

fn run_deps(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::DepsCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let manifests = if snap.staged && cfg.changed_only {
        &snap.changed_manifests
    } else {
        &snap.manifest_files
    };
    if manifests.is_empty() {
        return CheckItemReport {
            name: "deps".to_string(),
            passed: true,
            summary: format!("ok (нет изменённых Cargo.toml, {}ms)", t.elapsed().as_millis()),
            details: vec![],
            hint: None,
            elapsed_ms: t.elapsed().as_millis(),
        };
    }
    let Some(allow_txt) = snap.read_text(repo_root, &cfg.allow_file) else {
        return fail_item("deps", format!("нет `{}`", cfg.allow_file), vec![], t);
    };
    let opts = DepsCheckOptions {
        allow_file: cfg.allow_file.clone(),
        staged: snap.staged,
        changed_only: cfg.changed_only,
        list_only: false,
    };
    let rep = deps_check_with_cache(&opts, &allow_txt, manifests, &snap.files);
    if !rep.passed {
        let details = rep
            .violations
            .iter()
            .map(|v| format!("{} — сторонний крейт `{}` не в `{}`", v.file, v.dep, cfg.allow_file))
            .collect();
        return fail_item("deps", "неразрешённые сторонние крейты".to_string(), details, t);
    }
    CheckItemReport {
        name: "deps".to_string(),
        passed: true,
        summary: format!("ok ({} манифестов, {}ms)", rep.manifests_checked, t.elapsed().as_millis()),
        details: vec![],
        hint: None,
        elapsed_ms: t.elapsed().as_millis(),
    }
}

fn run_modularity(
    repo_root: &Path,
    snap: &RepoSnapshot,
    cfg: &crate::query::check::config::ModularityCfg,
) -> CheckItemReport {
    let t = Instant::now();
    let opts = ModularityCheckOptions {
        staged: snap.staged,
        all: !snap.staged,
        scopes: cfg.scopes.clone(),
        line_limit: cfg.line_limit,
        facade_limit: cfg.facade_limit,
    };
    let rep = modularity_check_with_cache(
        repo_root,
        &opts,
        &snap.rs_files,
        &snap.staged_rs_changes,
        &snap.files,
    );
    if !rep.passed {
        let details = rep
            .violations
            .iter()
            .map(|v| format!("[{}] {}:{} — {}", v.kind, v.file, v.line, v.message))
            .collect();
        return fail_item("modularity", format!("нарушений модульности: {}", rep.violations.len()), details, t);
    }
    CheckItemReport {
        name: "modularity".to_string(),
        passed: true,
        summary: format!("ok ({} файлов, {}ms)", rep.files_checked, t.elapsed().as_millis()),
        details: vec![],
        hint: None,
        elapsed_ms: t.elapsed().as_millis(),
    }
}

fn fail_item(name: &str, summary: String, details: Vec<String>, t: Instant) -> CheckItemReport {
    CheckItemReport {
        name: name.to_string(),
        passed: false,
        summary,
        details,
        hint: None,
        elapsed_ms: t.elapsed().as_millis(),
    }
}
