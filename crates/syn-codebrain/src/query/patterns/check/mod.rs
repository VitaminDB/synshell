use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;
use crate::query::patterns::config::{strip_cfg_test_modules, CountMode, PatternRule, PatternsConfig};

#[derive(Debug, Clone)]
pub struct PatternCheckOptions {
    pub file: String,
    pub staged: bool,
}

impl Default for PatternCheckOptions {
    fn default() -> Self {
        Self { file: "tests/arch.toml".to_string(), staged: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatternMatchHit {
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternCheckReport {
    pub file: String,
    pub staged: bool,
    pub files_scanned: usize,
    pub rule_order: Vec<String>,
    pub titles: BTreeMap<String, String>,
    pub counts: BTreeMap<String, usize>,
    pub total: usize,
    pub passed: bool,
    pub hits: Vec<PatternMatchHit>,
    pub elapsed_ms: u128,
}

struct CompiledRule {
    name: String,
    title: String,
    patterns: Vec<Regex>,
    exclude_matches: Vec<Regex>,
    scopes: Vec<String>,
    exclude_paths: Vec<String>,
    forbid_paths: Vec<String>,
}

impl CompiledRule {
    fn compile(r: &PatternRule) -> Result<Self> {
        let mut patterns = Vec::with_capacity(r.patterns.len());
        for p in &r.patterns {
            patterns.push(
                Regex::new(p).with_context(|| format!("неверное регулярное выражение в `{}`: {p}", r.name))?,
            );
        }
        let mut exclude_matches = Vec::with_capacity(r.exclude_matches.len());
        for p in &r.exclude_matches {
            exclude_matches.push(
                Regex::new(p).with_context(|| format!("неверное exclude_matches в `{}`: {p}", r.name))?,
            );
        }
        let scopes = r
            .scopes
            .iter()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let exclude_paths = r
            .exclude_paths
            .iter()
            .map(|s| s.trim().trim_start_matches("./").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let forbid_paths = r
            .forbid_paths
            .iter()
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(Self {
            name: r.name.clone(),
            title: r.title.clone(),
            patterns,
            exclude_matches,
            scopes,
            exclude_paths,
            forbid_paths,
        })
    }

    fn matches_scope(&self, rel: &str, default_scopes: &[String]) -> bool {
        let active = if self.scopes.is_empty() { default_scopes } else { &self.scopes };
        if active.is_empty() {
            return true;
        }
        active.iter().any(|s| rel == s || rel.starts_with(&format!("{s}/")))
    }

    fn is_excluded(&self, rel: &str) -> bool {
        self.exclude_paths.iter().any(|p| {
            if p.ends_with('/') {
                rel.starts_with(p.as_str())
            } else {
                rel == p || rel.starts_with(&format!("{p}/"))
            }
        })
    }
}

pub fn pattern_check(repo_root: &Path, opts: &PatternCheckOptions) -> Result<PatternCheckReport> {
    let started = Instant::now();
    let rel_file = normalize_file(&opts.file);
    let text = read_config_file(repo_root, &rel_file, opts.staged)?;
    let cfg: PatternsConfig = toml::from_str(&text)
        .with_context(|| format!("не удалось разобрать файл правил `{rel_file}`"))?;
    let all_scopes = collect_all_scopes(&cfg);
    let files = collect_rs_files(repo_root, &all_scopes, opts.staged);
    let diverged: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
    } else {
        HashSet::new()
    };
    let mut cache: HashMap<String, Arc<String>> = HashMap::with_capacity(files.len());
    for rel in &files {
        if let Some(src) = read_repo_file(repo_root, rel, opts.staged, &diverged) {
            cache.insert(rel.clone(), Arc::new(src));
        }
    }
    let mut rep = pattern_check_with_cache(&rel_file, opts.staged, &cfg, &files, &cache)?;
    rep.elapsed_ms = started.elapsed().as_millis();
    Ok(rep)
}

pub fn pattern_check_with_cache(
    rel_file: &str,
    staged: bool,
    cfg: &PatternsConfig,
    all_rs_files: &[String],
    file_cache: &HashMap<String, Arc<String>>,
) -> Result<PatternCheckReport> {
    let started = Instant::now();
    if cfg.rules.is_empty() {
        bail!("файл правил `{rel_file}` не содержит ни одного [[rule]]");
    }
    let compiled: Vec<CompiledRule> = cfg
        .rules
        .iter()
        .map(CompiledRule::compile)
        .collect::<Result<Vec<_>>>()?;

    let default_scopes: Vec<String> = cfg
        .scopes
        .iter()
        .map(|s| s.trim().trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let all_scopes = collect_all_scopes(cfg);

    let rule_order: Vec<String> = compiled.iter().map(|r| r.name.clone()).collect();
    let titles: BTreeMap<String, String> = compiled
        .iter()
        .map(|r| (r.name.clone(), r.title.clone()))
        .collect();
    let mut counts: BTreeMap<String, usize> = compiled.iter().map(|r| (r.name.clone(), 0)).collect();
    let mut hits = Vec::new();
    let mut files_scanned = 0usize;

    for rel in all_rs_files {
        if !matches_any_scope(rel, &all_scopes) {
            continue;
        }
        let Some(raw) = file_cache.get(rel) else { continue };

        for r in &compiled {
            if !r.forbid_paths.is_empty()
                && r.forbid_paths
                    .iter()
                    .any(|p| rel == p || rel.starts_with(&format!("{p}/")))
            {
                let lines = raw.as_bytes().iter().filter(|&&b| b == b'\n').count()
                    + usize::from(!raw.is_empty() && !raw.ends_with('\n'));
                *counts.entry(r.name.clone()).or_insert(0) += lines;
                if lines > 0 {
                    hits.push(PatternMatchHit {
                        rule: r.name.clone(),
                        file: rel.clone(),
                        line: 1,
                        snippet: format!("{lines} строк в запрещённом модуле"),
                    });
                }
            }
        }

        if cfg.exclude_tests && is_excluded_test_path(rel) {
            continue;
        }
        files_scanned += 1;

        let owned_stripped;
        let text: &str = if cfg.strip_cfg_test && raw.contains("#[cfg(test)]") {
            owned_stripped = strip_cfg_test_modules(raw);
            &owned_stripped
        } else {
            raw.as_str()
        };

        for r in &compiled {
            if r.patterns.is_empty() || !r.matches_scope(rel, &default_scopes) || r.is_excluded(rel) {
                continue;
            }
            match cfg.count_mode {
                CountMode::Matches => {
                    let mut seen_ends = HashSet::new();
                    let lines_vec: Vec<&str> = text.split('\n').collect();
                    for re in &r.patterns {
                        for m in re.find_iter(text) {
                            let matched = m.as_str();
                            if r.exclude_matches.iter().any(|ex| ex.is_match(matched)) {
                                continue;
                            }
                            if !seen_ends.insert(m.end()) {
                                continue;
                            }
                            let line_no = 1 + text.as_bytes()[..m.end()].iter().filter(|&&b| b == b'\n').count();
                            let snippet = lines_vec
                                .get(line_no.saturating_sub(1))
                                .copied()
                                .unwrap_or("")
                                .trim_start()
                                .chars()
                                .take(140)
                                .collect();
                            *counts.entry(r.name.clone()).or_insert(0) += 1;
                            hits.push(PatternMatchHit {
                                rule: r.name.clone(),
                                file: rel.clone(),
                                line: line_no,
                                snippet,
                            });
                        }
                    }
                }
                CountMode::Lines => {
                    for (idx, line) in text.split('\n').enumerate() {
                        let matched = r.patterns.iter().any(|re| {
                            re.find_iter(line)
                                .any(|m| !r.exclude_matches.iter().any(|ex| ex.is_match(m.as_str())))
                        });
                        if matched {
                            *counts.entry(r.name.clone()).or_insert(0) += 1;
                            hits.push(PatternMatchHit {
                                rule: r.name.clone(),
                                file: rel.clone(),
                                line: idx + 1,
                                snippet: line.trim_start().chars().take(160).collect(),
                            });
                        }
                    }
                }
            }
        }
    }

    hits.sort_by(|a, b| a.rule.cmp(&b.rule).then(a.file.cmp(&b.file)).then(a.line.cmp(&b.line)));
    let total: usize = counts.values().sum();
    Ok(PatternCheckReport {
        file: rel_file.to_string(),
        staged,
        files_scanned,
        rule_order,
        titles,
        counts,
        total,
        passed: total == 0,
        hits,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn collect_all_scopes(cfg: &PatternsConfig) -> Vec<String> {
    let mut scopes = Vec::new();
    for s in &cfg.scopes {
        let t = s.trim().trim_matches('/').to_string();
        if !t.is_empty() && !scopes.contains(&t) {
            scopes.push(t);
        }
    }
    for r in &cfg.rules {
        for s in r.scopes.iter().chain(r.forbid_paths.iter()) {
            let t = s.trim().trim_matches('/').to_string();
            if !t.is_empty() && !scopes.contains(&t) {
                scopes.push(t);
            }
        }
    }
    scopes
}

fn matches_any_scope(rel: &str, scopes: &[String]) -> bool {
    if scopes.is_empty() {
        return true;
    }
    scopes.iter().any(|s| rel == s || rel.starts_with(&format!("{s}/")))
}

fn is_excluded_test_path(rel: &str) -> bool {
    if rel == "tests.rs" || rel.ends_with("/tests.rs") {
        return true;
    }
    rel.split('/').any(|s| matches!(s, "tests" | "target"))
}

fn collect_rs_files(repo_root: &Path, scopes: &[String], staged: bool) -> Vec<String> {
    if staged {
        let mut files: Vec<String> = git_lines(repo_root, &["ls-files", "--cached", "--", "*.rs"])
            .into_iter()
            .filter(|r| matches_any_scope(r, scopes))
            .collect();
        files.sort();
        files.dedup();
        return files;
    }
    let policy = RepoPolicy::load(repo_root);
    let mut files: Vec<String> = walk_kept(repo_root, &policy, |p| {
        p.is_file() && p.extension().is_some_and(|e| e == "rs")
    })
    .into_iter()
    .filter_map(|p| p.strip_prefix(repo_root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
    .filter(|r| matches_any_scope(r, scopes))
    .collect();
    files.sort();
    files.dedup();
    files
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

fn read_repo_file(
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

fn normalize_file(file: &str) -> String {
    let f = file.trim().trim_start_matches("./");
    if f.is_empty() { "tests/arch.toml".to_string() } else { f.to_string() }
}
