use std::path::Path;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::ai::AiBridge;
use crate::audit::repo::{audit_repo, AuditOptions};
use crate::audit::{audit_diff, DiffRequest};
use crate::config::{GlobalConfig, RepoPolicy};
use crate::index::enrich::enrich_shadow_cards;
use crate::query::api::{api_check, api_snapshot, ApiCheckOptions, ApiSnapshotOptions};
use crate::query::check::{run_all_checks, UnifiedCheckOptions};
use crate::query::concern::concern_map;
use crate::query::deps::{deps_check, DepsCheckOptions};
use crate::query::dup::clusters::{find_duplicate_clusters, ClusterOptions};
use crate::query::dup::core::DupClass;
use crate::query::dup::types::find_type_duplicates;
use crate::query::dup::{find_duplicates, DupRequest};
use crate::query::dup_lines::{dup_lines_check, DupLinesCheckOptions};
use crate::query::empty_dirs::{empty_dirs_check, EmptyDirsCheckOptions};
use crate::query::graph::{crate_api, graph_query, repo_map};
use crate::query::layers::{layers_check, LayersCheckOptions};
use crate::query::modularity::{modularity_check, ModularityCheckOptions};
use crate::query::names::{names_check, NamesCheckOptions};
use crate::query::pack::build_context_pack;
use crate::query::passport::{passport_check, PassportCheckOptions};
use crate::query::patterns::{pattern_check, PatternCheckOptions};
use crate::query::text::{text_search, TextQuery};
use crate::query::unused_deps::{unused_deps_check, UnusedDepsCheckOptions};
use crate::query::{hybrid_search, SearchFilter};
use crate::session::RepoSession;
use crate::store::items::ItemFilter;
use crate::store::Store;

pub struct ToolDef {
    pub name: &'static str,
    pub primary: Option<&'static str>,
    pub description: &'static str,
    pub props: fn() -> Value,
    pub required: &'static [&'static str],
}

fn s(desc: &str) -> Value {
    json!({ "type": "string", "description": desc })
}
fn b(desc: &str) -> Value {
    json!({ "type": "boolean", "description": desc })
}
fn i(desc: &str) -> Value {
    json!({ "type": "integer", "description": desc })
}
fn n(desc: &str) -> Value {
    json!({ "type": "number", "description": desc })
}

pub const TOOLS: &[ToolDef] = &[
    ToolDef {
        name: "concern_map",
        primary: Some("concern"),
        description: "Карта ответственности: где в проекте живёт тема (модули, публичные входы), какие трейты её описывают и кто их реализует; советует, что расширять вместо новой реализации.",
        props: || json!({ "concern": s("Тема или задача словами (например «разбор OMF-объектов», «новый компилятор»)") }),
        required: &["concern"],
    },
    ToolDef {
        name: "context_pack",
        primary: Some("task"),
        description: "Пакет контекста под задачу: гибридный поиск + реранкер + точные соседи по графу (SCIP) в бюджете токенов. Тесты исключены.",
        props: || json!({ "task": s("Описание задачи"), "token_budget": i("Бюджет токенов (по умолчанию 10000)") }),
        required: &["task"],
    },
    ToolDef {
        name: "code_search",
        primary: Some("query"),
        description: "Гибридный поиск по смыслу и символам (BM25 + Qwen3-Embedding + реранкер). Фильтры применяются до ранжирования. Для точного текста — text_search.",
        props: || json!({
            "query": s("Запрос по смыслу или символу"),
            "crate": s("Только этот крейт"),
            "kind": { "type": "string", "enum": ["fn", "method", "trait", "struct", "enum", "type", "impl", "macro", "const", "static"] },
            "pub_only": b("Только pub"),
            "include_tests": b("Включить тесты (по умолчанию нет)"),
            "top_k": i("Сколько результатов (по умолчанию 8)"),
            "rerank": b("Реранкер (по умолчанию да)")
        }),
        required: &["query"],
    },
    ToolDef {
        name: "text_search",
        primary: Some("pattern"),
        description: "Точный текстовый поиск по всем файлам репозитория (код, .toml, .md, .rhai, скрипты): литералы, ключи конфигов, сообщения, документы.",
        props: || json!({
            "pattern": s("Строка или регулярное выражение"),
            "regex": b("Считать шаблон регулярным выражением"),
            "case_sensitive": b("С учётом регистра (по умолчанию нет)"),
            "path_contains": s("Подстрока пути файла"),
            "extensions": { "type": "array", "items": { "type": "string" }, "description": "Расширения, например [\"rs\",\"toml\"]" },
            "limit": i("Предел строк (по умолчанию 200)")
        }),
        required: &["pattern"],
    },
    ToolDef {
        name: "find_duplicates",
        primary: Some("code"),
        description: "Проверить код или описание новой функции на существующие реализации. dup_class: exact/structural/semantic; реранкер только упорядочивает. duplicates_found=true — есть точный или структурный дубль.",
        props: || json!({
            "code": s("Код или описание функции"),
            "exclude_path": s("Файл, который исключить"),
            "top_k": i("Сколько кандидатов (по умолчанию 5)"),
            "llm_judge": b("Подтвердить локальной LLM")
        }),
        required: &["code"],
    },
    ToolDef {
        name: "type_duplicates",
        primary: None,
        description: "Дубли типов: одноимённые структуры в разных местах и структуры/enum с почти одинаковыми полями.",
        props: || json!({ "crate": s("Ограничить крейтом"), "top_k": i("Сколько пар (по умолчанию 30)") }),
        required: &[],
    },
    ToolDef {
        name: "crate_api",
        primary: Some("crate"),
        description: "Публичные трейты, типы и функции крейта с сигнатурами.",
        props: || json!({ "crate": s("Имя крейта"), "include_private": b("С приватными") }),
        required: &["crate"],
    },
    ToolDef {
        name: "repo_map",
        primary: None,
        description: "Крейты, их зависимости и публичные трейты.",
        props: || json!({}),
        required: &[],
    },
    ToolDef {
        name: "graph_query",
        primary: Some("symbol"),
        description: "Связи символа: callers, callees, impls (реализации трейта), refs, matches, impact. При построенном SCIP связи точные (via=scip), иначе по именам (via=name).",
        props: || json!({
            "symbol": s("Имя или путь (лучше полный: crate::mod::Name)"),
            "mode": { "type": "string", "enum": ["callers", "callees", "impls", "refs", "matches", "impact"] },
            "limit": i("Предел связей (по умолчанию 60, 0 — все)")
        }),
        required: &["symbol"],
    },
    ToolDef {
        name: "check_diff",
        primary: None,
        description: "Проверка изменений git перед коммитом: правила .codebrain.toml и дубли изменённых функций. passed=false только при ошибках правил или точных/структурных дублях (семантические — предупреждения).",
        props: || json!({ "staged": b("Только staged"), "llm_judge": b("Подтверждать семантические дубли LLM") }),
        required: &[],
    },
    ToolDef {
        name: "audit_repo",
        primary: None,
        description: "Аудит репозитория или крейта по .codebrain.toml: размеры файлов и функций, модули, глобальное изменяемое состояние, комментарии, env, сторонние крейты, микро- и god-крейты, match по enum компиляторов.",
        props: || json!({
            "crate": s("Ограничить крейтом"),
            "include_tests": b("С тестами"),
            "max_per_rule": i("Предел на правило (50, 0 — все)"),
            "rules": { "type": "array", "items": { "type": "string" }, "description": "Запустить только указанные правила (например global_mutable_state, max_fn_lines, bloated_mod_rs, max_file_lines)" },
            "staged": b("Режим pre-commit: проверять состояние git-индекса")
        }),
        required: &[],
    },
    ToolDef {
        name: "duplicate_clusters",
        primary: None,
        description: "Кластеры дублей функций по репозиторию: exact, structural, semantic. Обёртки над вызываемой функцией и тесты не считаются.",
        props: || json!({
            "crate": s("Ограничить крейтом"),
            "cross_crate_only": b("Только между крейтами"),
            "min_lines": i("Минимум строк (10)"),
            "min_class": { "type": "string", "enum": ["exact", "structural", "semantic"] },
            "ast_threshold": n("Порог структурного сходства"),
            "semantic_threshold": n("Порог косинуса"),
            "top_k": i("Сколько кластеров (30)"),
            "include_tests": b("С тестами")
        }),
        required: &[],
    },
    ToolDef {
        name: "api_snapshot",
        primary: Some("dir"),
        description: "Записать снимки публичного API крейтов репозитория в каталог (по файлу <крейт>.txt, включая pub-поля структур, варианты enum с полями и реэкспорты pub use).",
        props: || json!({
            "dir": s("Каталог для снимков (по умолчанию tests/api)"),
            "crates": { "type": "array", "items": { "type": "string" }, "description": "Только перечисленные крейты" },
            "staged": b("Снять с учётом git-индекса (staged), не беря unstaged-правки")
        }),
        required: &[],
    },
    ToolDef {
        name: "api_check",
        primary: Some("dir"),
        description: "Сверить снимки публичного API в каталоге с текущим кодом (все крейты, либо только перечисленные крейты/файлы, либо staged для git-хука). passed=false при расхождении.",
        props: || json!({
            "dir": s("Каталог со снимками (по умолчанию tests/api)"),
            "crates": { "type": "array", "items": { "type": "string" }, "description": "Проверить только эти крейты" },
            "files": { "type": "array", "items": { "type": "string" }, "description": "Проверить крейты, затронутые этими файлами" },
            "staged": b("Режим pre-commit: проверять только крейты и снимки, затронутые git-индексом")
        }),
        required: &[],
    },
    ToolDef {
        name: "layers_check",
        primary: Some("file"),
        description: "Проверить граф зависимостей крейтов по файлу слоёв (tests/layers.toml): зависимости на слой выше, циклы, неучтённые или дублирующиеся крейты.",
        props: || json!({
            "file": s("Файл описания слоёв TOML (по умолчанию tests/layers.toml)"),
            "staged": b("Режим pre-commit: читать Cargo.toml и файл слоёв из git-индекса")
        }),
        required: &[],
    },
    ToolDef {
        name: "names_check",
        primary: Some("file"),
        description: "Проверить пути, имена модулей, файлов, типов и функций на запрещённые имена инструментов, форматов и программ вне разрешённых мест (tests/names.toml).",
        props: || json!({
            "file": s("Файл правил имён TOML (по умолчанию tests/names.toml)"),
            "staged": b("Режим pre-commit: проверять файлы по git-индексу")
        }),
        required: &[],
    },
    ToolDef {
        name: "unused_deps_check",
        primary: Some("crate"),
        description: "Проверить Cargo.toml крейтов на неиспользуемые зависимости (workspace и внешние) с учётом фич и build-скриптов.",
        props: || json!({
            "crate": s("Ограничить одним крейтом"),
            "staged": b("Режим pre-commit: проверять Cargo.toml и .rs по git-индексу")
        }),
        required: &[],
    },
    ToolDef {
        name: "empty_dirs_check",
        primary: None,
        description: "Найти пустые каталоги в заданных корнях репозитория (по умолчанию crates, app, tests).",
        props: || json!({
            "scopes": { "type": "array", "items": { "type": "string" }, "description": "Каталоги для обхода (по умолчанию [\"crates\",\"app\",\"tests\"])" },
            "staged": b("Совместимость с хуком pre-commit (проверяется рабочее дерево)")
        }),
        required: &[],
    },
    ToolDef {
        name: "passport_check",
        primary: Some("crate"),
        description: "Проверить свежесть паспортов CRATE.md: наличие файла, актуальность упомянутых в обратных кавычках типов/трейтов/функций/модулей и путей относительно API и кода, соответствие раздела зависимостей Cargo.toml и tests/layers.toml.",
        props: || json!({
            "crate": s("Ограничить одним крейтом"),
            "api_dir": s("Каталог снимков API (по умолчанию tests/api)"),
            "layers_file": s("Файл слоёв TOML (по умолчанию tests/layers.toml)"),
            "staged": b("Режим pre-commit: проверять по git-индексу")
        }),
        required: &[],
    },
    ToolDef {
        name: "pattern_check",
        primary: Some("file"),
        description: "Проверить исходники по TOML-правилам регулярных выражений (arch-check, core-lang-free и др.) с режимами matches/lines, исключениями путей и #[cfg(test)].",
        props: || json!({
            "file": s("Файл правил TOML (по умолчанию tests/arch.toml)"),
            "staged": b("Режим pre-commit: проверять файлы по git-индексу")
        }),
        required: &[],
    },
    ToolDef {
        name: "deps_check",
        primary: Some("allow_file"),
        description: "Проверить внешние зависимости в Cargo.toml против списка разрешённых крейтов (tests/allowed-crates.txt).",
        props: || json!({
            "allow_file": s("Список разрешённых крейтов (по умолчанию tests/allowed-crates.txt)"),
            "staged": b("Режим pre-commit: читать Cargo.toml по git-индексу"),
            "changed_only": b("Проверять только изменённые в индексе Cargo.toml"),
            "list": b("Только вывести все внешние зависимости репозитория")
        }),
        required: &[],
    },
    ToolDef {
        name: "modularity_check",
        primary: None,
        description: "Проверить модульность Rust-файлов: папочные модули, лимит строк (700), отсутствие комментариев и env-переменных, невозрастание раздутых фасадов mod.rs (>400).",
        props: || json!({
            "staged": b("Проверять staged-изменения (по умолчанию true)"),
            "all": b("Проверить все файлы в scopes"),
            "scopes": { "type": "array", "items": { "type": "string" }, "description": "Каталоги (по умолчанию [\"app\",\"crates\"])" },
            "line_limit": i("Лимит строк файла (по умолчанию 700)"),
            "facade_limit": i("Порог раздутого фасада mod.rs (по умолчанию 400)")
        }),
        required: &[],
    },
    ToolDef {
        name: "dup_check",
        primary: None,
        description: "Подсчёт токенных повторов кода и числа дублированных строк по файлам репозитория (замена внешнего jscpd, работает нативно и по git-индексу).",
        props: || json!({
            "scopes": { "type": "array", "items": { "type": "string" }, "description": "Каталоги (по умолчанию [\"crates\",\"app\"])" },
            "extensions": { "type": "array", "items": { "type": "string" }, "description": "Расширения (по умолчанию [\"rs\",\"c\",\"h\"])" },
            "ignore": { "type": "array", "items": { "type": "string" }, "description": "Исключаемые пути (по умолчанию [\"target\",\"tests/data\"])" },
            "min_lines": i("Минимум строк клона (по умолчанию 5)"),
            "min_tokens": i("Минимум токенов клона (по умолчанию 50)"),
            "staged": b("Режим pre-commit: читать файлы по git-индексу")
        }),
        required: &[],
    },
    ToolDef {
        name: "check",
        primary: Some("config"),
        description: "Единый однопроходный запуск всех проверок репозитория по файлу конфигурации (tests/checks.toml) с общим снимком файлов и одним открытием индекса.",
        props: || json!({
            "config": s("Файл конфигурации проверок TOML (по умолчанию tests/checks.toml)"),
            "staged": b("Режим pre-commit: проверять состояние git-индекса"),
            "only": { "type": "array", "items": { "type": "string" }, "description": "Запустить только указанные проверки" },
            "json": b("Вывести JSON вместо краткой сводки")
        }),
        required: &[],
    },
    ToolDef {
        name: "index_status",
        primary: None,
        description: "Статистика индекса и моделей; scip=true строит точный граф rust-analyzer в фоне (~2 мин), enrich=N — карточки смысла LLM.",
        props: || json!({ "sync_embed": b("Досчитать эмбеддинги"), "scip": b("Построить SCIP-граф"), "enrich": i("Сколько карточек смысла") }),
        required: &[],
    },
];

pub fn tool_defs() -> Value {
    let repo = s("Корень репозитория (по умолчанию корень git текущей папки)");
    Value::Array(
        TOOLS
            .iter()
            .map(|t| {
                let mut props = (t.props)();
                props["repo"] = repo.clone();
                json!({ "name": t.name, "description": t.description,
                        "inputSchema": { "type": "object", "properties": props, "required": t.required } })
            })
            .collect(),
    )
}

pub fn needs_embed(name: &str, args: &Value) -> bool {
    matches!(name, "context_pack" | "code_search" | "find_duplicates" | "check_diff" | "concern_map")
        || (name == "index_status" && args["sync_embed"].as_bool() == Some(true))
}

pub fn needs_vectors(name: &str, args: &Value) -> bool {
    needs_embed(name, args)
        || matches!(name, "duplicate_clusters")
        || (name == "index_status" && args["enrich"].as_u64().unwrap_or(0) > 0)
}

fn str_list(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
        Some(Value::String(s)) => s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect(),
        _ => Vec::new(),
    }
}

fn need_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| anyhow::anyhow!("нужен строковый аргумент `{key}`"))
}

fn usize_or(args: &Value, key: &str, d: usize) -> usize {
    args[key].as_u64().map(|v| v as usize).unwrap_or(d)
}

pub fn run_layers_tool(root: &Path, args: &Value) -> Result<Value> {
    let file = args["file"].as_str().unwrap_or("tests/layers.toml").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    Ok(json!(layers_check(root, &LayersCheckOptions { file, staged })?))
}

pub fn run_names_tool(root: &Path, store: Option<&Store>, args: &Value) -> Result<Value> {
    let file = args["file"].as_str().unwrap_or("tests/names.toml").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    Ok(json!(names_check(root, store, &NamesCheckOptions { file, staged })?))
}

pub fn run_unused_deps_tool(root: &Path, args: &Value) -> Result<Value> {
    let staged = args["staged"].as_bool().unwrap_or(false);
    let crate_filter = args["crate"].as_str().map(String::from);
    Ok(json!(unused_deps_check(root, &UnusedDepsCheckOptions { staged, crate_filter })?))
}

pub fn run_empty_dirs_tool(root: &Path, args: &Value) -> Result<Value> {
    let scopes = str_list(args, "scopes");
    Ok(json!(empty_dirs_check(root, &EmptyDirsCheckOptions { scopes })?))
}

pub fn run_passport_tool(root: &Path, args: &Value) -> Result<Value> {
    let api_dir = args["api_dir"].as_str().unwrap_or("tests/api").to_string();
    let layers_file = args["layers_file"].as_str().unwrap_or("tests/layers.toml").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    let crate_filter = args["crate"].as_str().map(String::from);
    Ok(json!(passport_check(
        root,
        &PassportCheckOptions { api_dir, layers_file, staged, crate_filter },
    )?))
}

pub fn run_pattern_tool(root: &Path, args: &Value) -> Result<Value> {
    let file = args["file"].as_str().unwrap_or("tests/arch.toml").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    Ok(json!(pattern_check(root, &PatternCheckOptions { file, staged })?))
}

pub fn run_deps_tool(root: &Path, args: &Value) -> Result<Value> {
    let allow_file = args["allow_file"].as_str().unwrap_or("tests/allowed-crates.txt").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    let changed_only = args["changed_only"].as_bool().unwrap_or(false);
    let list_only = args["list"].as_bool().unwrap_or(false);
    Ok(json!(deps_check(
        root,
        &DepsCheckOptions { allow_file, staged, changed_only, list_only },
    )?))
}

pub fn run_modularity_tool(root: &Path, args: &Value) -> Result<Value> {
    let all = args["all"].as_bool().unwrap_or(false);
    let staged = args["staged"].as_bool().unwrap_or(!all);
    let scopes = str_list(args, "scopes");
    let line_limit = usize_or(args, "line_limit", 700);
    let facade_limit = usize_or(args, "facade_limit", 400);
    Ok(json!(modularity_check(
        root,
        &ModularityCheckOptions { staged, all, scopes, line_limit, facade_limit },
    )?))
}

pub fn run_dup_check_tool(root: &Path, args: &Value) -> Result<Value> {
    let def = DupLinesCheckOptions::default();
    let scopes = str_list(args, "scopes");
    let extensions = str_list(args, "extensions");
    let ignore_paths = str_list(args, "ignore");
    let opts = DupLinesCheckOptions {
        scopes: if scopes.is_empty() { def.scopes } else { scopes },
        extensions: if extensions.is_empty() { def.extensions } else { extensions },
        ignore_paths: if ignore_paths.is_empty() { def.ignore_paths } else { ignore_paths },
        min_lines: usize_or(args, "min_lines", def.min_lines),
        min_tokens: usize_or(args, "min_tokens", def.min_tokens),
        staged: args["staged"].as_bool().unwrap_or(false),
    };
    Ok(json!(dup_lines_check(root, &opts)?))
}

pub fn run_unified_check_tool(root: &Path, store: Option<&Store>, args: &Value) -> Result<Value> {
    let config_file = args["config"].as_str().unwrap_or("tests/checks.toml").to_string();
    let staged = args["staged"].as_bool().unwrap_or(false);
    let only = str_list(args, "only");
    Ok(json!(run_all_checks(
        root,
        store,
        &UnifiedCheckOptions { config_file, staged, only },
    )?))
}

pub fn run_audit_tool(root: &Path, store: Option<&Store>, policy: &RepoPolicy, args: &Value) -> Result<Value> {
    let opts = AuditOptions {
        crate_filter: args["crate"].as_str(),
        include_tests: args["include_tests"].as_bool().unwrap_or(false),
        max_per_rule: usize_or(args, "max_per_rule", 50),
        rules: str_list(args, "rules"),
        staged: args["staged"].as_bool().unwrap_or(false),
    };
    Ok(json!(audit_repo(root, store, policy, &opts)?))
}

pub fn run_api_tool(root: &Path, store: &Store, name: &str, args: &Value) -> Result<Value> {
    let dir = args["dir"].as_str().unwrap_or("tests/api").to_string();
    let crates = str_list(args, "crates");
    let staged = args["staged"].as_bool().unwrap_or(false);
    if name == "api_snapshot" {
        Ok(json!(api_snapshot(root, store, &ApiSnapshotOptions { dir, crates, staged })?))
    } else {
        let files = str_list(args, "files");
        Ok(json!(api_check(root, store, &ApiCheckOptions { dir, crates, files, staged })?))
    }
}

pub fn run_tool(cfg: &GlobalConfig, ai: &mut Option<AiBridge>, ss: &mut RepoSession, name: &str, args: &Value) -> Result<Value> {
    let vecs = ss.vectors.as_ref();
    Ok(match name {
        "concern_map" => json!(concern_map(&ss.store, vecs, ai, &ss.policy, need_str(args, "concern")?)?),
        "context_pack" => json!(build_context_pack(&ss.store, vecs, ai, &ss.policy, need_str(args, "task")?, usize_or(args, "token_budget", 10000))?),
        "code_search" => {
            let filter = SearchFilter {
                items: ItemFilter {
                    crate_name: args["crate"].as_str().map(String::from),
                    kind: args["kind"].as_str().map(String::from),
                    pub_only: args["pub_only"].as_bool().unwrap_or(false),
                    include_tests: args["include_tests"].as_bool().unwrap_or(false),
                },
                top_k: usize_or(args, "top_k", 8),
                use_rerank: args["rerank"].as_bool().unwrap_or(true),
            };
            json!(hybrid_search(&ss.store, vecs, ai, &ss.policy, need_str(args, "query")?, &filter)?)
        }
        "text_search" => {
            let q = TextQuery {
                pattern: need_str(args, "pattern")?,
                regex: args["regex"].as_bool().unwrap_or(false),
                case_sensitive: args["case_sensitive"].as_bool().unwrap_or(false),
                path_contains: args["path_contains"].as_str(),
                extensions: args["extensions"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default(),
                limit: usize_or(args, "limit", 200),
            };
            json!(text_search(&ss.root, &ss.policy, &q)?)
        }
        "find_duplicates" => {
            let req = DupRequest {
                snippet: need_str(args, "code")?,
                exclude_path: args["exclude_path"].as_str(),
                top_k: usize_or(args, "top_k", 5),
                use_llm_judge: args["llm_judge"].as_bool().unwrap_or(false),
            };
            json!(find_duplicates(&ss.store, vecs, ai, cfg, &ss.policy, &req)?)
        }
        "type_duplicates" => json!(find_type_duplicates(&ss.store, &ss.policy, args["crate"].as_str(), usize_or(args, "top_k", 30))?),
        "crate_api" => json!(crate_api(&ss.store, need_str(args, "crate")?, args["include_private"].as_bool().unwrap_or(false))?),
        "repo_map" => json!(repo_map(&ss.store)?),
        "graph_query" => json!(graph_query(&ss.store, need_str(args, "symbol")?, args["mode"].as_str().unwrap_or("refs"), usize_or(args, "limit", 60))?),
        "check_diff" => {
            let req = DiffRequest {
                staged_only: args["staged"].as_bool().unwrap_or(false),
                use_llm_judge: args["llm_judge"].as_bool().unwrap_or(false),
            };
            json!(audit_diff(&ss.root, &ss.store, vecs, ai, cfg, &ss.policy, &req)?)
        }
        "audit_repo" => run_audit_tool(&ss.root, Some(&ss.store), &ss.policy, args)?,
        "duplicate_clusters" => {
            let min_class = match args["min_class"].as_str() {
                Some("exact") => DupClass::Exact,
                Some("structural") => DupClass::Structural,
                _ => DupClass::Semantic,
            };
            let opts = ClusterOptions {
                crate_name: args["crate"].as_str(),
                cross_crate_only: args["cross_crate_only"].as_bool().unwrap_or(false),
                min_lines: usize_or(args, "min_lines", 10),
                ast_threshold: args["ast_threshold"].as_f64().map(|v| v as f32),
                semantic_threshold: args["semantic_threshold"].as_f64().map(|v| v as f32),
                top_k: usize_or(args, "top_k", 30),
                include_tests: args["include_tests"].as_bool().unwrap_or(false),
                min_class,
            };
            json!(find_duplicate_clusters(&ss.store, vecs, &ss.policy, &opts)?)
        }
        "api_snapshot" | "api_check" => run_api_tool(&ss.root, &ss.store, name, args)?,
        "layers_check" => run_layers_tool(&ss.root, args)?,
        "names_check" => run_names_tool(&ss.root, Some(&ss.store), args)?,
        "unused_deps_check" => run_unused_deps_tool(&ss.root, args)?,
        "empty_dirs_check" => run_empty_dirs_tool(&ss.root, args)?,
        "passport_check" => run_passport_tool(&ss.root, args)?,
        "pattern_check" => run_pattern_tool(&ss.root, args)?,
        "deps_check" => run_deps_tool(&ss.root, args)?,
        "modularity_check" => run_modularity_tool(&ss.root, args)?,
        "dup_check" => run_dup_check_tool(&ss.root, args)?,
        "check" => run_unified_check_tool(&ss.root, Some(&ss.store), args)?,
        "index_status" => {
            let enrich_n = usize_or(args, "enrich", 0);
            let enriched = match (enrich_n, ai.as_mut()) {
                (0, _) | (_, None) => None,
                (n, Some(bridge)) => Some(enrich_shadow_cards(&mut ss.store, &mut ss.vectors, bridge, n)?),
            };
            json!({
                "repo": ss.root,
                "stats": ss.store.stats()?,
                "last_sync": ss.last_sync,
                "models": ai.as_ref().map(|a| json!({ "embed": a.models.embed, "rerank": a.models.rerank, "llm": a.models.llm })),
                "enriched": enriched
            })
        }
        other => bail!("неизвестный инструмент `{other}`"),
    })
}
