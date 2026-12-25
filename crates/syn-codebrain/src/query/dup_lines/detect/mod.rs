use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audit::{git_lines, git_show_index};
use crate::config::RepoPolicy;
use crate::index::walk_kept;
use crate::query::dup_lines::lex::{tokenize, Token};

const HASH_BASE: u64 = 0x9E37_79B9_7F4A_7C15;
const MAX_BUCKET_SCAN: usize = 32;

#[derive(Debug, Clone)]
pub struct DupLinesCheckOptions {
    pub scopes: Vec<String>,
    pub extensions: Vec<String>,
    pub ignore_paths: Vec<String>,
    pub min_lines: usize,
    pub min_tokens: usize,
    pub staged: bool,
}

impl Default for DupLinesCheckOptions {
    fn default() -> Self {
        Self {
            scopes: vec!["crates".to_string(), "app".to_string()],
            extensions: vec!["rs".to_string(), "c".to_string(), "h".to_string()],
            ignore_paths: vec!["target".to_string(), "tests/data".to_string()],
            min_lines: 5,
            min_tokens: 50,
            staged: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloneMatch {
    pub format: String,
    pub first_file: String,
    pub first_start: u32,
    pub first_end: u32,
    pub second_file: String,
    pub second_start: u32,
    pub second_end: u32,
    pub lines: u32,
    pub tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DupLinesCheckReport {
    pub staged: bool,
    pub files_scanned: usize,
    pub clones: usize,
    pub duplicated_lines: usize,
    pub duplicates: Vec<CloneMatch>,
    pub elapsed_ms: u128,
}

pub fn dup_lines_check(repo_root: &Path, opts: &DupLinesCheckOptions) -> Result<DupLinesCheckReport> {
    let started = Instant::now();
    let files = collect_source_files(repo_root, opts);
    let diverged: HashSet<String> = if opts.staged {
        git_lines(repo_root, &["diff", "--name-only"]).into_iter().collect()
    } else {
        HashSet::new()
    };
    let loaded: Vec<(String, Arc<String>)> = files
        .par_iter()
        .filter_map(|rel| {
            let src = read_repo_file(repo_root, rel, opts.staged, &diverged)?;
            Some((rel.clone(), Arc::new(src)))
        })
        .collect();
    let cache: HashMap<String, Arc<String>> = loaded.into_iter().collect();
    let mut rep = dup_lines_check_with_cache(opts, &files, &cache);
    rep.elapsed_ms = started.elapsed().as_millis();
    Ok(rep)
}

pub fn dup_lines_check_with_cache(
    opts: &DupLinesCheckOptions,
    all_files: &[String],
    file_cache: &HashMap<String, Arc<String>>,
) -> DupLinesCheckReport {
    let started = Instant::now();
    let mut rust_files = Vec::new();
    let mut c_files = Vec::new();
    for rel in all_files {
        if !matches_opts(rel, opts) || !file_cache.contains_key(rel) {
            continue;
        }
        if rel.ends_with(".rs") {
            rust_files.push(rel.clone());
        } else {
            c_files.push(rel.clone());
        }
    }
    rust_files.sort();
    c_files.sort();

    let files_scanned = rust_files.len() + c_files.len();
    let mut duplicates = Vec::new();
    duplicates.extend(detect_group("rust", true, &rust_files, file_cache, opts.min_lines, opts.min_tokens));
    duplicates.extend(detect_group("c", false, &c_files, file_cache, opts.min_lines, opts.min_tokens));

    duplicates.sort_by(|a, b| {
        a.second_file
            .cmp(&b.second_file)
            .then(a.second_start.cmp(&b.second_start))
            .then(a.first_file.cmp(&b.first_file))
            .then(a.first_start.cmp(&b.first_start))
    });

    let clones = duplicates.len();
    let duplicated_lines: usize = duplicates.iter().map(|c| c.lines as usize).sum();
    DupLinesCheckReport {
        staged: opts.staged,
        files_scanned,
        clones,
        duplicated_lines,
        duplicates,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

fn detect_group(
    format: &str,
    is_rust: bool,
    files: &[String],
    file_cache: &HashMap<String, Arc<String>>,
    min_lines: usize,
    min_tokens: usize,
) -> Vec<CloneMatch> {
    if files.is_empty() || min_tokens == 0 {
        return Vec::new();
    }
    let tokenized: Vec<Vec<Token>> = files
        .par_iter()
        .map(|rel| {
            file_cache
                .get(rel)
                .map(|s| tokenize(s, is_rust))
                .unwrap_or_default()
        })
        .collect();

    let pow_w = pow_u64(HASH_BASE, min_tokens);
    let total_windows: usize = tokenized
        .iter()
        .map(|t| t.len().saturating_sub(min_tokens).saturating_add(usize::from(t.len() >= min_tokens)))
        .sum();
    if total_windows == 0 {
        return Vec::new();
    }
    let table_cap = (total_windows.saturating_mul(2)).next_power_of_two().max(1024);
    let mask = table_cap - 1;
    const EMPTY: u32 = u32::MAX;
    let mut head = vec![EMPTY; table_cap];
    let mut next_node: Vec<u32> = Vec::with_capacity(total_windows);
    let mut node_hash: Vec<u64> = Vec::with_capacity(total_windows);
    let mut node_file: Vec<u32> = Vec::with_capacity(total_windows);
    let mut node_pos: Vec<u32> = Vec::with_capacity(total_windows);
    let mut out = Vec::new();

    for (f2, toks2) in tokenized.iter().enumerate() {
        let n2 = toks2.len();
        if n2 < min_tokens {
            continue;
        }
        let mut h = 0u64;
        for t in &toks2[..min_tokens] {
            h = h.wrapping_mul(HASH_BASE).wrapping_add(t.hash);
        }

        let mut skip_until = 0usize;
        let max_p = n2 - min_tokens;

        for p2 in 0..=max_p {
            let slot = (mix64(h) as usize) & mask;
            if p2 >= skip_until {
                let mut cur = head[slot];
                let mut scanned = 0usize;
                let mut best: Option<(usize, usize, usize)> = None;
                while cur != EMPTY && scanned < MAX_BUCKET_SCAN {
                    let idx = cur as usize;
                    cur = next_node[idx];
                    if node_hash[idx] != h {
                        continue;
                    }
                    scanned += 1;
                    let f1 = node_file[idx] as usize;
                    let p1 = node_pos[idx] as usize;
                    if f1 == f2 && p2 < p1 + min_tokens {
                        continue;
                    }
                    let toks1 = &tokenized[f1];
                    if !window_eq(toks1, p1, toks2, p2, min_tokens) {
                        continue;
                    }
                    let max_ext = if f1 == f2 {
                        (p2 - p1).min(n2 - p2)
                    } else {
                        (toks1.len() - p1).min(n2 - p2)
                    };
                    let mut len = min_tokens;
                    while len < max_ext && toks1[p1 + len].hash == toks2[p2 + len].hash {
                        len += 1;
                    }
                    if best.is_none_or(|(_, _, bl)| len > bl) {
                        best = Some((f1, p1, len));
                    }
                }

                if let Some((f1, p1, len)) = best {
                    let toks1 = &tokenized[f1];
                    let s1 = toks1[p1].line;
                    let e1 = toks1[p1 + len - 1].line;
                    let s2 = toks2[p2].line;
                    let e2 = toks2[p2 + len - 1].line;
                    let span1 = e1.saturating_sub(s1) + 1;
                    let span2 = e2.saturating_sub(s2) + 1;
                    if (span1 as usize) >= min_lines || (span2 as usize) >= min_lines {
                        out.push(CloneMatch {
                            format: format.to_string(),
                            first_file: files[f1].clone(),
                            first_start: s1,
                            first_end: e1,
                            second_file: files[f2].clone(),
                            second_start: s2,
                            second_end: e2,
                            lines: span1.max(span2),
                            tokens: len,
                        });
                        skip_until = p2 + len;
                    }
                }
            }

            let id = next_node.len() as u32;
            next_node.push(head[slot]);
            node_hash.push(h);
            node_file.push(f2 as u32);
            node_pos.push(p2 as u32);
            head[slot] = id;

            if p2 < max_p {
                let outgoing = toks2[p2].hash.wrapping_mul(pow_w);
                h = h
                    .wrapping_mul(HASH_BASE)
                    .wrapping_sub(outgoing)
                    .wrapping_add(toks2[p2 + min_tokens].hash);
            }
        }
    }
    out
}

fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn window_eq(t1: &[Token], p1: usize, t2: &[Token], p2: usize, len: usize) -> bool {
    for k in 0..len {
        if t1[p1 + k].hash != t2[p2 + k].hash {
            return false;
        }
    }
    true
}

fn pow_u64(mut base: u64, mut exp: usize) -> u64 {
    let mut acc = 1u64;
    while exp > 0 {
        if exp & 1 == 1 {
            acc = acc.wrapping_mul(base);
        }
        base = base.wrapping_mul(base);
        exp >>= 1;
    }
    acc
}

fn matches_opts(rel: &str, opts: &DupLinesCheckOptions) -> bool {
    let ext_ok = opts
        .extensions
        .iter()
        .any(|e| rel.ends_with(&format!(".{e}")));
    if !ext_ok {
        return false;
    }
    if !opts.scopes.is_empty()
        && !opts
            .scopes
            .iter()
            .any(|s| rel.starts_with(&format!("{}/", s.trim_matches('/'))))
    {
        return false;
    }
    for ig in &opts.ignore_paths {
        let pat = ig.trim_matches('/');
        if pat.is_empty() {
            continue;
        }
        if rel == pat
            || rel.starts_with(&format!("{pat}/"))
            || rel.contains(&format!("/{pat}/"))
            || rel.ends_with(&format!("/{pat}"))
        {
            return false;
        }
    }
    true
}

fn collect_source_files(repo_root: &Path, opts: &DupLinesCheckOptions) -> Vec<String> {
    if opts.staged {
        let mut files: Vec<String> = git_lines(repo_root, &["ls-files", "--cached"])
            .into_iter()
            .filter(|r| matches_opts(r, opts))
            .collect();
        files.sort();
        files.dedup();
        return files;
    }
    let policy = RepoPolicy::load(repo_root);
    let mut files: Vec<String> = walk_kept(repo_root, &policy, |p| p.is_file())
        .into_iter()
        .filter_map(|p| p.strip_prefix(repo_root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
        .filter(|r| matches_opts(r, opts))
        .collect();
    files.sort();
    files.dedup();
    files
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
