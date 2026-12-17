use std::path::Path;

use anyhow::{Context, Result};
use ignore::WalkBuilder;
use rayon::prelude::*;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

use crate::config::RepoPolicy;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextHit {
    pub file: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextReport {
    pub pattern: String,
    pub files_scanned: usize,
    pub total_hits: usize,
    pub truncated: bool,
    pub hits: Vec<TextHit>,
}

pub struct TextQuery<'a> {
    pub pattern: &'a str,
    pub regex: bool,
    pub case_sensitive: bool,
    pub path_contains: Option<&'a str>,
    pub extensions: Vec<String>,
    pub limit: usize,
}

pub fn text_search(repo_root: &Path, policy: &RepoPolicy, q: &TextQuery<'_>) -> Result<TextReport> {
    let pat = if q.regex { q.pattern.to_string() } else { regex::escape(q.pattern) };
    let re = RegexBuilder::new(&pat).case_insensitive(!q.case_sensitive).build().context("неверное регулярное выражение")?;
    let files: Vec<_> = WalkBuilder::new(repo_root)
        .hidden(true)
        .git_ignore(true)
        .build()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.is_file())
        .filter_map(|p| {
            let rel = p.strip_prefix(repo_root).ok()?.to_string_lossy().into_owned();
            let excluded = rel.split('/').any(|c| policy.exclude_dirs.iter().any(|x| x == c));
            let ext_ok = q.extensions.is_empty()
                || p.extension().and_then(|e| e.to_str()).is_some_and(|e| q.extensions.iter().any(|x| x.trim_start_matches('.') == e));
            let path_ok = q.path_contains.is_none_or(|s| rel.contains(s));
            (!excluded && ext_ok && path_ok).then_some((p, rel))
        })
        .collect();
    let mut hits: Vec<TextHit> = files
        .par_iter()
        .flat_map_iter(|(abs, rel)| {
            let text = std::fs::read(abs).ok().filter(|b| b.len() < 4 << 20 && !b.contains(&0)).map(|b| String::from_utf8_lossy(&b).into_owned());
            text.map(|t| {
                t.lines()
                    .enumerate()
                    .filter(|(_, l)| re.is_match(l))
                    .map(|(i, l)| TextHit { file: rel.clone(), line: i + 1, text: l.trim().chars().take(240).collect() })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .collect();
    hits.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    let total = hits.len();
    let limit = if q.limit == 0 { 200 } else { q.limit };
    hits.truncate(limit);
    Ok(TextReport { pattern: q.pattern.to_string(), files_scanned: files.len(), total_hits: total, truncated: total > hits.len(), hits })
}
