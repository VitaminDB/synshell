use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use synaptixd::{Client, Message, ModelKind, Params};

use crate::config::GlobalConfig;
use crate::store::{ShadowCard, StoredItem};

const NL2CODE_INSTRUCT: &str =
    "Given a technical code search query in Russian or English, retrieve relevant Rust, CUDA, C, or C++ source code items";
const CODE2CODE_INSTRUCT: &str =
    "Given a source code function or type, retrieve existing codebase items that implement equivalent or duplicated logic";
const RERANK_SEARCH_INSTRUCT: &str =
    "Given a technical code search query, judge whether the candidate source code item directly answers or implements the requested functionality";
const RERANK_DUP_INSTRUCT: &str =
    "Given a new or proposed code snippet, judge whether the existing codebase item already implements the same or substantially overlapping logic that should be reused instead of duplicated";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DupVerdict {
    pub is_duplicate: bool,
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedModels {
    pub embed: String,
    pub rerank: Option<String>,
    pub llm: Option<String>,
}

pub struct AiBridge {
    client: Client,
    pub models: ResolvedModels,
}

impl AiBridge {
    pub fn connect(cfg: &GlobalConfig) -> Result<Self> {
        let mut client = Client::connect().context("synaptixd connection failed")?;
        let _ = client.hello("syn-codebrain");
        let list = client.list().unwrap_or_default();

        let pick = |preferred: &str, kind: ModelKind, fallbacks: &[&str]| -> Option<String> {
            if list.iter().any(|m| m.id == preferred) {
                return Some(preferred.to_string());
            }
            for fb in fallbacks {
                if list.iter().any(|m| m.id == *fb) {
                    return Some((*fb).to_string());
                }
            }
            list.iter()
                .find(|m| m.kind == kind)
                .map(|m| m.id.clone())
        };

        let embed = pick(
            &cfg.embed_model,
            ModelKind::Embed,
            &["qwen3-embedding-4b", "qwen3-embedding-8b", "bge-m3", "qwen3-embedding-0.6b"],
        )
        .unwrap_or_else(|| cfg.embed_model.clone());
        let rerank = pick(
            &cfg.rerank_model,
            ModelKind::Rerank,
            &["qwen3-reranker-4b", "qwen3-reranker-8b", "bge-reranker-v2-m3"],
        );
        let llm = pick(
            &cfg.llm_model,
            ModelKind::Llm,
            &["qwen4-35b-a3b", "qwen3.8-27b", "qwen3-1.7b"],
        );

        Ok(Self {
            client,
            models: ResolvedModels { embed, rerank, llm },
        })
    }

    pub fn embed_documents(&mut self, docs: &[String]) -> Result<Vec<Vec<f32>>> {
        if docs.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(docs.len());
        for chunk in docs.chunks(32) {
            let res = self
                .client
                .embed(&self.models.embed, chunk)
                .map_err(|e| anyhow::anyhow!("embed failed ({}): {e}", self.models.embed))?;
            out.extend(res.vectors);
        }
        Ok(out)
    }

    pub fn embed_query_nl2code(&mut self, query: &str) -> Result<Vec<f32>> {
        let formatted = if self.models.embed.contains("qwen3") {
            format!("Instruct: {NL2CODE_INSTRUCT}\nQuery: {query}")
        } else {
            query.to_string()
        };
        let mut v = self.embed_documents(&[formatted])?;
        Ok(v.pop().unwrap_or_default())
    }

    pub fn embed_query_code2code(&mut self, code: &str) -> Result<Vec<f32>> {
        let formatted = if self.models.embed.contains("qwen3") {
            format!("Instruct: {CODE2CODE_INSTRUCT}\nQuery: {code}")
        } else {
            code.to_string()
        };
        let mut v = self.embed_documents(&[formatted])?;
        Ok(v.pop().unwrap_or_default())
    }

    pub fn rerank_search(&mut self, query: &str, docs: &[String]) -> Result<Vec<f32>> {
        let Some(model) = self.models.rerank.clone() else {
            return Ok(vec![0.5; docs.len()]);
        };
        let q = if model.contains("qwen3") {
            format!("<Instruct>: {RERANK_SEARCH_INSTRUCT}\n<Query>: {query}")
        } else {
            query.to_string()
        };
        let pairs: Vec<(String, String)> = docs.iter().map(|d| (q.clone(), d.clone())).collect();
        let res = self
            .client
            .rerank_pairs(&model, &pairs)
            .map_err(|e| anyhow::anyhow!("rerank failed ({model}): {e}"))?;
        Ok(res.scores)
    }

    pub fn rerank_duplicate(&mut self, snippet: &str, candidates: &[String]) -> Result<Vec<f32>> {
        let Some(model) = self.models.rerank.clone() else {
            return Ok(vec![0.5; candidates.len()]);
        };
        let cap = 2400;
        let snip = if snippet.len() > cap {
            &snippet[..snippet.floor_char_boundary(cap)]
        } else {
            snippet
        };
        let q = if model.contains("qwen3") {
            format!("<Instruct>: {RERANK_DUP_INSTRUCT}\n<Query>: {snip}")
        } else {
            snip.to_string()
        };
        let pairs: Vec<(String, String)> = candidates
            .iter()
            .map(|c| (q.clone(), c.clone()))
            .collect();
        let res = self
            .client
            .rerank_pairs(&model, &pairs)
            .map_err(|e| anyhow::anyhow!("rerank_dup failed ({model}): {e}"))?;
        Ok(res.scores)
    }

    pub fn generate_shadow_card(&mut self, item: &StoredItem) -> Result<ShadowCard> {
        let model = self
            .models
            .llm
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no LLM model available in synaptixd"))?;
        let schema = json!({
            "type": "object",
            "properties": {
                "summary_ru": { "type": "string" },
                "summary_en": { "type": "string" },
                "domain_tags": { "type": "string" },
                "reusable": { "type": "boolean" }
            },
            "required": ["summary_ru", "summary_en", "domain_tags", "reusable"]
        });
        let body = if item.body.len() > 3000 {
            &item.body[..item.body.floor_char_boundary(3000)]
        } else {
            &item.body
        };
        let prompt = format!(
            "Analyze this source code item and return concise JSON metadata for semantic code search.\n\
             Crate: {}\nPath: {}\nKind: {}\nVisibility: {}\nSignature: {}\n\n```\n{}\n```\n\
             summary_ru: 1 concise Russian sentence describing what it does and domain concepts.\n\
             summary_en: 1 concise English sentence.\n\
             domain_tags: 4-8 comma-separated technical terms (e.g. PE, COFF, RTTI, HIR, ELF, CUDA).\n\
             reusable: true if this is a reusable abstraction/helper.",
            item.crate_name,
            item.qualified_name,
            item.kind.as_str(),
            item.visibility.as_str(),
            item.signature,
            body
        );
        let msgs = vec![
            Message::system("You are a precise code indexer. Output compact JSON only."),
            Message::user(prompt),
        ];
        let params = Params::default()
            .with("max_tokens", 220_i64)
            .with("temperature", 0.0_f64);
        let (val, _) = self
            .client
            .generate_json(&model, msgs, &schema, &params, |_| {})
            .map_err(|e| anyhow::anyhow!("shadow card llm failed: {e}"))?;
        Ok(ShadowCard {
            body_hash: item.body_hash.clone(),
            summary_ru: val["summary_ru"].as_str().unwrap_or("").to_string(),
            summary_en: val["summary_en"].as_str().unwrap_or("").to_string(),
            domain_tags: val["domain_tags"].as_str().unwrap_or("").to_string(),
            reusable: val["reusable"].as_bool().unwrap_or(false),
            model,
        })
    }

    pub fn judge_duplicate(
        &mut self,
        new_code: &str,
        existing_qual: &str,
        existing_code: &str,
    ) -> Result<DupVerdict> {
        let model = self
            .models
            .llm
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no LLM model available in synaptixd"))?;
        let schema = json!({
            "type": "object",
            "properties": {
                "is_duplicate": { "type": "boolean" },
                "confidence": { "type": "number" },
                "reason": { "type": "string" }
            },
            "required": ["is_duplicate", "confidence", "reason"]
        });
        fn trim_code(s: &str) -> &str {
            if s.len() > 2200 {
                &s[..s.floor_char_boundary(2200)]
            } else {
                s
            }
        }
        let prompt = format!(
            "Compare NEW code with EXISTING item `{existing_qual}`.\n\
             Decide if NEW code duplicates logic that should instead reuse/extend EXISTING item.\n\n\
             NEW:\n```\n{}\n```\n\nEXISTING ({existing_qual}):\n```\n{}\n```\n\
             Return JSON: is_duplicate (bool), confidence (0..1), reason (1 short Russian sentence).",
            trim_code(new_code),
            trim_code(existing_code)
        );
        let msgs = vec![
            Message::system("You are a strict senior Rust architect auditing for code duplication."),
            Message::user(prompt),
        ];
        let params = Params::default()
            .with("max_tokens", 160_i64)
            .with("temperature", 0.0_f64);
        let (val, _) = self
            .client
            .generate_json(&model, msgs, &schema, &params, |_| {})
            .map_err(|e| anyhow::anyhow!("dup judge failed: {e}"))?;
        Ok(DupVerdict {
            is_duplicate: val["is_duplicate"].as_bool().unwrap_or(false),
            confidence: val["confidence"].as_f64().unwrap_or(0.0) as f32,
            reason: val["reason"].as_str().unwrap_or("").to_string(),
        })
    }
}
