use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::ai::AiBridge;
use crate::audit::audit_diff;
use crate::audit::repo::audit_repo;
use crate::config::{GlobalConfig, RepoPolicy};
use crate::index::enrich::enrich_shadow_cards;
use crate::index::sync_repo;
use crate::lsp::RustAnalyzerBridge;
use crate::query::dup::clusters::{find_duplicate_clusters, ClusterOptions};
use crate::query::dup::find_duplicates;
use crate::query::graph::{crate_api, graph_query, repo_map};
use crate::query::pack::build_context_pack;
use crate::query::{hybrid_search, SearchFilter};
use crate::store::vectors::VectorIndex;
use crate::store::Store;

const INSTRUCTIONS: &str = "syn-codebrain: семантический и структурный движок для больших кодовых баз (AST + rust-analyzer LSP + Hybrid BM25/Qwen3-Embedding + Qwen3-Reranker + анти-дубликатор + repo-wide аудит). \
В начале задачи и для любого анализа кода используй `context_pack`, `repo_map`, `crate_api`, `code_search`, `graph_query` вместо rg/grep и вместо research-сабагентов. \
Для полного аудита правил и архитектуры вызывай `audit_repo`, для поиска всех кластеров AST/семантических дублей — `duplicate_clusters`. \
Перед созданием новой функции вызывай `find_duplicates`. Перед коммитом — `check_diff`.";

struct RepoState {
    root: PathBuf,
    store: Store,
    vectors: Option<VectorIndex>,
    policy: RepoPolicy,
    lsp: Option<RustAnalyzerBridge>,
}

struct Server {
    cfg: GlobalConfig,
    ai: Option<AiBridge>,
    repos: HashMap<PathBuf, RepoState>,
}

impl Server {
    fn new() -> Self {
        let cfg = GlobalConfig::load();
        let ai = AiBridge::connect(&cfg).ok();
        Self {
            cfg,
            ai,
            repos: HashMap::new(),
        }
    }

    fn ensure_ai(&mut self) {
        if self.ai.is_none() {
            self.ai = AiBridge::connect(&self.cfg).ok();
        }
    }

    fn ensure_repo(&mut self, repo_arg: &str, embed_dirty: bool) -> Result<PathBuf> {
        let p = PathBuf::from(repo_arg);
        let canon = std::fs::canonicalize(&p).unwrap_or(p);
        if !self.repos.contains_key(&canon) {
            let store = Store::open(&self.cfg.db_path(&canon))?;
            let policy = RepoPolicy::load(&canon);
            let embed_model = self
                .ai
                .as_ref()
                .map(|a| a.models.embed.clone())
                .or_else(|| store.get_meta("embed_model").ok().flatten())
                .unwrap_or_else(|| self.cfg.embed_model.clone());
            let vectors = store.load_vector_index(&embed_model).ok();
            self.repos.insert(
                canon.clone(),
                RepoState {
                    root: canon.clone(),
                    store,
                    vectors,
                    policy,
                    lsp: None,
                },
            );
        }
        let state = self.repos.get_mut(&canon).unwrap();
        state.policy = RepoPolicy::load(&canon);
        let _ = sync_repo(
            &state.root,
            &mut state.store,
            &mut state.vectors,
            &mut self.ai,
            embed_dirty,
        );
        Ok(canon)
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "syn-codebrain", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS
            })),
            "tools/list" => Ok(json!({ "tools": tool_defs() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let args = &params["arguments"];
                match self.call_tool(name, args) {
                    Ok(v) => Ok(json!({
                        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v)? }]
                    })),
                    Err(e) => Ok(json!({
                        "isError": true,
                        "content": [{ "type": "text", "text": format!("{e:#}") }]
                    })),
                }
            }
            "ping" => Ok(json!({})),
            _ => bail!("unknown method: {method}"),
        }
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value> {
        self.ensure_ai();
        let repo = resolve_repo_arg(args)?;
        match name {
            "context_pack" => {
                let task = need_str(args, "task")?;
                let budget = args["token_budget"].as_u64().unwrap_or(10000) as usize;
                let key = self.ensure_repo(&repo, true)?;
                let state = self.repos.get(&key).unwrap();
                let pack = build_context_pack(
                    &state.store,
                    state.vectors.as_ref(),
                    &mut self.ai,
                    &state.policy,
                    task,
                    budget,
                )?;
                Ok(serde_json::to_value(pack)?)
            }
            "code_search" => {
                let query = need_str(args, "query")?;
                let filter = SearchFilter {
                    crate_name: args["crate"].as_str().map(String::from),
                    kind: args["kind"].as_str().map(String::from),
                    pub_only: args["pub_only"].as_bool().unwrap_or(false),
                    top_k: args["top_k"].as_u64().unwrap_or(8) as usize,
                    use_rerank: args["rerank"].as_bool().unwrap_or(true),
                };
                let key = self.ensure_repo(&repo, true)?;
                let state = self.repos.get(&key).unwrap();
                let hits = hybrid_search(
                    &state.store,
                    state.vectors.as_ref(),
                    &mut self.ai,
                    &state.policy,
                    query,
                    &filter,
                )?;
                Ok(serde_json::to_value(hits)?)
            }
            "find_duplicates" => {
                let snippet = need_str(args, "code")?;
                let exclude = args["exclude_path"].as_str();
                let top_k = args["top_k"].as_u64().unwrap_or(5) as usize;
                let judge = args["llm_judge"].as_bool().unwrap_or(false);
                let cfg = self.cfg.clone();
                let key = self.ensure_repo(&repo, true)?;
                let state = self.repos.get(&key).unwrap();
                let hits = find_duplicates(
                    &state.store,
                    state.vectors.as_ref(),
                    &mut self.ai,
                    &cfg,
                    snippet,
                    exclude,
                    top_k,
                    judge,
                )?;
                Ok(serde_json::to_value(hits)?)
            }
            "crate_api" => {
                let crate_name = need_str(args, "crate")?;
                let include_private = args["include_private"].as_bool().unwrap_or(false);
                let key = self.ensure_repo(&repo, false)?;
                let state = self.repos.get(&key).unwrap();
                let api = crate_api(&state.store, crate_name, include_private)?;
                Ok(serde_json::to_value(api)?)
            }
            "repo_map" => {
                let key = self.ensure_repo(&repo, false)?;
                let state = self.repos.get(&key).unwrap();
                let map = repo_map(&state.store)?;
                Ok(serde_json::to_value(map)?)
            }
            "graph_query" => {
                let symbol = need_str(args, "symbol")?;
                let mode = args["mode"].as_str().unwrap_or("refs");
                let use_lsp = args["lsp"].as_bool().unwrap_or(false) && self.cfg.enable_lsp;
                let key = self.ensure_repo(&repo, false)?;
                let state = self.repos.get_mut(&key).unwrap();
                if use_lsp && state.lsp.is_none() {
                    state.lsp = RustAnalyzerBridge::start(&state.root).ok();
                }
                let res = graph_query(&state.store, &mut state.lsp, symbol, mode)?;
                Ok(serde_json::to_value(res)?)
            }
            "check_diff" => {
                let staged = args["staged"].as_bool().unwrap_or(false);
                let judge = args["llm_judge"].as_bool().unwrap_or(false);
                let cfg = self.cfg.clone();
                let key = self.ensure_repo(&repo, true)?;
                let state = self.repos.get(&key).unwrap();
                let rep = audit_diff(
                    &state.root,
                    &state.store,
                    state.vectors.as_ref(),
                    &mut self.ai,
                    &cfg,
                    &state.policy,
                    staged,
                    judge,
                )?;
                Ok(serde_json::to_value(rep)?)
            }
            "audit_repo" => {
                let crate_name = args["crate"].as_str();
                let include_tests = args["include_tests"].as_bool().unwrap_or(false);
                let max_per_rule = args["max_per_rule"].as_u64().unwrap_or(50) as usize;
                let key = self.ensure_repo(&repo, false)?;
                let state = self.repos.get(&key).unwrap();
                let rep = audit_repo(
                    &state.root,
                    &state.store,
                    &state.policy,
                    crate_name,
                    include_tests,
                    max_per_rule,
                )?;
                Ok(serde_json::to_value(rep)?)
            }
            "duplicate_clusters" => {
                let crate_name = args["crate"].as_str();
                let cross_crate_only = args["cross_crate_only"].as_bool().unwrap_or(false);
                let min_lines = args["min_lines"].as_u64().unwrap_or(10) as usize;
                let ast_threshold = args["ast_threshold"].as_f64().unwrap_or(0.70) as f32;
                let semantic_threshold = args["semantic_threshold"].as_f64().unwrap_or(0.88) as f32;
                let top_k = args["top_k"].as_u64().unwrap_or(30) as usize;
                let include_tests = args["include_tests"].as_bool().unwrap_or(false);
                let key = self.ensure_repo(&repo, false)?;
                let state = self.repos.get(&key).unwrap();
                let opts = ClusterOptions {
                    crate_name,
                    cross_crate_only,
                    min_lines,
                    ast_threshold,
                    semantic_threshold,
                    top_k,
                    include_tests,
                };
                let rep = find_duplicate_clusters(&state.store, state.vectors.as_ref(), &opts)?;
                Ok(serde_json::to_value(rep)?)
            }
            "index_status" => {
                let enrich_n = args["enrich"].as_u64().unwrap_or(0) as usize;
                let force_embed = args["sync_embed"].as_bool().unwrap_or(false);
                let key = self.ensure_repo(&repo, force_embed)?;
                let enrich_rep = if enrich_n > 0 {
                    let state = self.repos.get_mut(&key).unwrap();
                    if let Some(ai) = self.ai.as_mut() {
                        Some(enrich_shadow_cards(
                            &mut state.store,
                            &mut state.vectors,
                            ai,
                            enrich_n,
                        )?)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let state = self.repos.get(&key).unwrap();
                let stats = state.store.stats()?;
                let models = self.ai.as_ref().map(|a| {
                    json!({
                        "embed": a.models.embed,
                        "rerank": a.models.rerank,
                        "llm": a.models.llm
                    })
                });
                Ok(json!({
                    "repo": state.root,
                    "stats": stats,
                    "models": models,
                    "enriched": enrich_rep
                }))
            }
            other => bail!("unknown tool: {other}"),
        }
    }
}

pub fn run() -> Result<()> {
    let mut srv = Server::new();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = match srv.dispatch(method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32603, "message": format!("{e:#}") }
            }),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}

fn need_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `{key}`"))
}

fn resolve_repo_arg(args: &Value) -> Result<String> {
    if let Some(r) = args.get("repo").and_then(Value::as_str) {
        if !r.trim().is_empty() {
            return Ok(r.to_string());
        }
    }
    let cwd = std::env::current_dir()?;
    Ok(find_repo_root(&cwd).to_string_lossy().into_owned())
}

fn find_repo_root(start: &Path) -> PathBuf {
    let mut cur = start.to_path_buf();
    loop {
        if cur.join(".git").exists() || cur.join("Cargo.toml").exists() {
            return cur;
        }
        if !cur.pop() {
            return start.to_path_buf();
        }
    }
}

fn schema(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required })
}

fn tool_defs() -> Value {
    let repo = json!({ "type": "string", "description": "Абсолютный путь к корню репозитория (по умолчанию текущая папка)" });
    json!([
        {
            "name": "context_pack",
            "description": "Собрать оптимальный пакет контекста под задачу: гибридный поиск + Qwen3-Reranker + расширение по графу трейтов и вызовов в рамках бюджета токенов.",
            "inputSchema": schema(json!({
                "repo": repo,
                "task": { "type": "string", "description": "Описание задачи на русском или английском" },
                "token_budget": { "type": "integer", "description": "Бюджет токенов (по умолчанию 10000)" }
            }), &["task"])
        },
        {
            "name": "code_search",
            "description": "Семантический + лексический гибридный поиск по кодовой базе (FTS5 BM25 + Qwen3-Embedding + Qwen3-Reranker).",
            "inputSchema": schema(json!({
                "repo": repo,
                "query": { "type": "string", "description": "Запрос по смыслу или символу" },
                "crate": { "type": "string", "description": "Ограничить конкретным крейтом" },
                "kind": { "type": "string", "enum": ["fn", "method", "trait", "struct", "enum", "type", "impl", "macro"], "description": "Фильтр по виду элемента" },
                "pub_only": { "type": "boolean", "description": "Только публичный API" },
                "top_k": { "type": "integer", "description": "Количество результатов (по умолчанию 8)" },
                "rerank": { "type": "boolean", "description": "Переранжировать кросс-энкодером (по умолчанию true)" }
            }), &["query"])
        },
        {
            "name": "find_duplicates",
            "description": "Проверить фрагмент кода или планируемую функцию на дублирование по всей кодовой базе (AST-отпечатки + Code2Code Qwen3-Embedding + Qwen3-Reranker + опциональный LLM-судья).",
            "inputSchema": schema(json!({
                "repo": repo,
                "code": { "type": "string", "description": "Код или описание/сигнатура новой функции" },
                "exclude_path": { "type": "string", "description": "Относительный путь файла, который исключить из совпадений" },
                "top_k": { "type": "integer", "description": "Число ближайших кандидатов (по умолчанию 5)" },
                "llm_judge": { "type": "boolean", "description": "Подключить локальную LLM для вердикта по топ-кандидатам" }
            }), &["code"])
        },
        {
            "name": "crate_api",
            "description": "Мгновенная карта публичных трейтов, типов и функций крейта (сигнатуры и пути без чтения файлов).",
            "inputSchema": schema(json!({
                "repo": repo,
                "crate": { "type": "string", "description": "Имя крейта (например se-abi, se-object)" },
                "include_private": { "type": "boolean", "description": "Включить приватные элементы (по умолчанию false)" }
            }), &["crate"])
        },
        {
            "name": "repo_map",
            "description": "Обзор всех крейтов репозитория, их зависимостей (DAG) и публичных трейтов.",
            "inputSchema": schema(json!({ "repo": repo }), &[])
        },
        {
            "name": "graph_query",
            "description": "Точный графовый запрос по символу: callers, callees, impls (реализации трейта), refs, matches (точки match по enum), impact (радиус поражения).",
            "inputSchema": schema(json!({
                "repo": repo,
                "symbol": { "type": "string", "description": "Имя или путь символа (например CppLiftAbi)" },
                "mode": { "type": "string", "enum": ["callers", "callees", "impls", "refs", "matches", "impact"] },
                "lsp": { "type": "boolean", "description": "Дополнительно опросить rust-analyzer LSP" }
            }), &["symbol"])
        },
        {
            "name": "check_diff",
            "description": "Автоаудит текущих изменений git diff: поиск семантических/AST-дублей и проверка архитектурных правил (.codebrain.toml).",
            "inputSchema": schema(json!({
                "repo": repo,
                "staged": { "type": "boolean", "description": "Проверять только staged-изменения (по умолчанию весь diff)" },
                "llm_judge": { "type": "boolean", "description": "Подключить LLM-судью для вердикта по дублям" }
            }), &[])
        },
        {
            "name": "audit_repo",
            "description": "Полный аудит всего репозитория или одного крейта по .codebrain.toml и архитектурным сигналам (файлы > лимита, раздутые mod.rs, плоские модули, комментарии, кастомные env-переменные, сторонние крейты, микрокрейты, god-крейты, match по компиляторным/форматным enum).",
            "inputSchema": schema(json!({
                "repo": repo,
                "crate": { "type": "string", "description": "Ограничить конкретным крейтом" },
                "include_tests": { "type": "boolean", "description": "Включить tests/ и examples/ (по умолчанию false)" },
                "max_per_rule": { "type": "integer", "description": "Лимит нарушений на правило (по умолчанию 50, 0 = без лимита)" }
            }), &[])
        },
        {
            "name": "duplicate_clusters",
            "description": "Глобальный поиск кластеров AST, структурных и семантических (Qwen3-Embedding) дублей функций по всему репозиторию или крейту + сводка дублей по парам крейтов.",
            "inputSchema": schema(json!({
                "repo": repo,
                "crate": { "type": "string", "description": "Ограничить конкретным крейтом (ищет дубли внутри и с остальными крейтами)" },
                "cross_crate_only": { "type": "boolean", "description": "Только межкрейтовые дубли (по умолчанию false)" },
                "min_lines": { "type": "integer", "description": "Минимальный размер функции в строках (по умолчанию 10)" },
                "ast_threshold": { "type": "number", "description": "Порог Jaccard AST-сходства (по умолчанию 0.70)" },
                "semantic_threshold": { "type": "number", "description": "Порог косинусного сходства эмбеддингов (по умолчанию 0.88)" },
                "top_k": { "type": "integer", "description": "Количество топ-кластеров (по умолчанию 30)" },
                "include_tests": { "type": "boolean", "description": "Включить тесты и примеры (по умолчанию false)" }
            }), &[])
        },
        {
            "name": "index_status",
            "description": "Статистика индекса репозитория, активные модели synaptixd и запуск доиндексации/теневых карточек.",
            "inputSchema": schema(json!({
                "repo": repo,
                "sync_embed": { "type": "boolean", "description": "Досчитать недостающие эмбеддинги" },
                "enrich": { "type": "integer", "description": "Сгенерировать N теневых карточек смысла через локальную LLM" }
            }), &[])
        }
    ])
}
