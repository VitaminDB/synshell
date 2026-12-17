pub mod clusters;
pub mod core;
pub mod types;

use std::collections::HashMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::ai::{AiBridge, DupVerdict};
use crate::config::{GlobalConfig, RepoPolicy};
use crate::parse::{normalize_code_tokens, token_shingles, ItemKind};
use crate::store::vectors::{dot, VectorIndex};
use crate::store::{format_item_for_embedding, Store, StoredItem};
use self::core::{calls_of, classify, DupClass, DupConfig, Probe, ShingleIndex, SHINGLE_K};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateMatch {
    pub id: String,
    pub crate_name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub qualified_name: String,
    pub signature: String,
    pub kind: String,
    pub dup_class: Option<DupClass>,
    pub vector_score: f32,
    pub ast_score: f32,
    pub rerank_score: Option<f32>,
    pub verdict: Option<DupVerdict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateReport {
    pub input: String,
    pub duplicates_found: bool,
    pub matches: Vec<DuplicateMatch>,
    pub warnings: Vec<String>,
}

pub struct DupRequest<'a> {
    pub snippet: &'a str,
    pub exclude_path: Option<&'a str>,
    pub top_k: usize,
    pub use_llm_judge: bool,
}

pub fn looks_like_code(s: &str) -> bool {
    s.contains('{') || s.contains(';') || s.contains("fn ") || s.contains("->")
}

pub fn find_duplicates(
    store: &Store,
    vectors: Option<&VectorIndex>,
    ai: &mut Option<AiBridge>,
    cfg: &GlobalConfig,
    policy: &RepoPolicy,
    req: &DupRequest<'_>,
) -> Result<DuplicateReport> {
    let is_code = looks_like_code(req.snippet);
    let wants_fn = is_code && req.snippet.contains("fn ");
    let dcfg = DupConfig::from_policy(policy);
    let (norm_hash, norm_tokens) = normalize_code_tokens(req.snippet);
    let probe_shingles = token_shingles(&norm_tokens, SHINGLE_K);
    let body_hash = blake3::hash(req.snippet.trim_end().as_bytes()).to_hex().to_string();
    let probe = Probe {
        id: None,
        name: "",
        norm_hash: &norm_hash,
        norm_tokens: &norm_tokens,
        body_hash: &body_hash,
        lines: req.snippet.lines().count(),
        is_test: false,
        calls: &[],
    };
    let mut warnings = Vec::new();
    let keep = |it: &StoredItem| {
        !it.is_test && req.exclude_path != Some(it.file_path.as_str()) && (!wants_fn || it.is_callable())
    };
    let mut cand: HashMap<String, (StoredItem, f32, f32)> = HashMap::new();

    if is_code {
        for it in store.items_by_norm_hash(&norm_hash)?.into_iter().filter(|it| keep(it)) {
            cand.insert(it.id.clone(), (it, 0.0, 1.0));
        }
        let index = ShingleIndex::build(store.all_fn_items(None, dcfg.min_lines, false)?);
        for (j, sim) in index.structural_candidates(&probe_shingles, 0.30, |j| keep(&index.items[j])).into_iter().take(20) {
            let it = index.items[j].clone();
            cand.entry(it.id.clone()).or_insert((it, 0.0, sim));
        }
    }

    let mut doc_vec: Option<Vec<f32>> = None;
    match (vectors.filter(|v| !v.is_empty()), ai.as_mut()) {
        (Some(vecs), Some(bridge)) => {
            let retrieval = if is_code { bridge.embed_query_code2code(req.snippet) } else { bridge.embed_query_nl2code(req.snippet) };
            match retrieval {
                Ok(qvec) => {
                    let hits = vecs.search(&qvec, 60);
                    let items = store.get_items_by_ids(&hits.iter().map(|h| h.0.clone()).collect::<Vec<_>>())?;
                    for (id, _) in hits {
                        let Some(it) = items.get(&id).filter(|it| keep(it)) else { continue };
                        let ast = if is_code { crate::parse::jaccard_sets(&probe_shingles, &token_shingles(&it.norm_tokens, SHINGLE_K)) } else { 0.0 };
                        cand.entry(id).or_insert((it.clone(), 0.0, ast));
                    }
                }
                Err(e) => warnings.push(format!("эмбеддинг запроса не получен: {e}")),
            }
            if is_code {
                doc_vec = bridge.embed_documents(&[req.snippet.to_string()]).ok().and_then(|mut v| v.pop());
            }
        }
        _ => warnings.push("векторный поиск недоступен (synaptixd или индекс эмбеддингов): только AST/BM25".into()),
    }
    if let Some(dv) = &doc_vec {
        let norm = dv.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        for (id, entry) in cand.iter_mut() {
            if let Some(v) = vectors.and_then(|vs| vs.get(id)) {
                entry.1 = dot(dv, v) / norm;
            }
        }
    }

    let mut ranked: Vec<(StoredItem, f32, f32)> = cand.into_values().collect();
    ranked.sort_by(|a, b| b.2.max(b.1).total_cmp(&a.2.max(a.1)));
    ranked.truncate(20);

    let mut rerank: HashMap<String, f32> = HashMap::new();
    if let Some(bridge) = ai.as_mut().filter(|b| b.models.rerank.is_some() && !ranked.is_empty()) {
        let docs: Vec<String> = ranked.iter().map(|(it, _, _)| format_item_for_embedding(it)).collect();
        let scores = if is_code { bridge.rerank_duplicate(req.snippet, &docs) } else { bridge.rerank_search(req.snippet, &docs) };
        match scores {
            Ok(sc) => rerank = ranked.iter().zip(sc).map(|((it, _, _), s)| (it.id.clone(), s)).collect(),
            Err(e) => warnings.push(format!("реранкер недоступен: {e}")),
        }
    }

    let mut matches: Vec<DuplicateMatch> = ranked
        .into_iter()
        .map(|(it, vscore, ast)| {
            let class = if is_code {
                classify(&dcfg, &probe, &it, &calls_of(store, &it.id), ast, doc_vec.as_ref().map(|_| vscore))
            } else {
                None
            };
            let rr = rerank.get(&it.id).copied();
            to_match(it, class, vscore, ast, rr)
        })
        .collect();
    matches.sort_by(|a, b| {
        b.dup_class
            .cmp(&a.dup_class)
            .then(b.rerank_score.unwrap_or(0.0).total_cmp(&a.rerank_score.unwrap_or(0.0)))
            .then(b.ast_score.max(b.vector_score).total_cmp(&a.ast_score.max(a.vector_score)))
    });
    matches.truncate(req.top_k.max(1));

    if req.use_llm_judge && cfg.enable_llm_judge {
        if let Some(bridge) = ai.as_mut() {
            for m in matches.iter_mut().filter(|m| m.dup_class.is_some()).take(3) {
                if let Some(it) = store.get_item(&m.id)? {
                    m.verdict = bridge.judge_duplicate(req.snippet, &it.qualified_name, &it.body).ok();
                }
            }
        }
    }
    Ok(DuplicateReport {
        input: if is_code { "code".into() } else { "description".into() },
        duplicates_found: matches.iter().any(|m| m.dup_class.is_some_and(DupClass::is_blocking)),
        matches,
        warnings,
    })
}

pub fn to_match(it: StoredItem, class: Option<DupClass>, vscore: f32, ast: f32, rerank: Option<f32>) -> DuplicateMatch {
    DuplicateMatch {
        id: it.id,
        crate_name: it.crate_name,
        file_path: it.file_path,
        start_line: it.start_line,
        end_line: it.end_line,
        qualified_name: it.qualified_name,
        signature: it.signature,
        kind: if it.kind == ItemKind::Method { "method".into() } else { it.kind.as_str().into() },
        dup_class: class,
        vector_score: vscore,
        ast_score: ast,
        rerank_score: rerank,
        verdict: None,
    }
}
