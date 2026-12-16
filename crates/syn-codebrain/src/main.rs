use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use syn_codebrain::ai::AiBridge;
use syn_codebrain::audit::audit_diff;
use syn_codebrain::audit::repo::audit_repo;
use syn_codebrain::config::{GlobalConfig, RepoPolicy};
use syn_codebrain::index::enrich::enrich_shadow_cards;
use syn_codebrain::index::sync_repo;
use syn_codebrain::index::watch::run_watch_daemon;
use syn_codebrain::lsp::RustAnalyzerBridge;
use syn_codebrain::mcp;
use syn_codebrain::query::dup::clusters::{find_duplicate_clusters, ClusterOptions};
use syn_codebrain::query::dup::find_duplicates;
use syn_codebrain::query::graph::{crate_api, graph_query, repo_map};
use syn_codebrain::query::pack::build_context_pack;
use syn_codebrain::query::{hybrid_search, SearchFilter};
use syn_codebrain::store::Store;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return Ok(());
    };
    let rest = &args[1..];
    let cfg = GlobalConfig::load();

    match cmd {
        "mcp" => mcp::run(),
        "daemon" => {
            let repos: Vec<PathBuf> = if rest.is_empty() {
                cfg.default_repos.clone()
            } else {
                rest.iter().map(PathBuf::from).collect()
            };
            if repos.is_empty() {
                bail!("pass at least one repository path to daemon");
            }
            run_watch_daemon(&repos, &cfg)
        }
        "index" => cmd_index(rest, &cfg),
        "search" => cmd_search(rest, &cfg),
        "dup" => cmd_dup(rest, &cfg),
        "check-diff" => cmd_check_diff(rest, &cfg),
        "audit-repo" => cmd_audit_repo(rest, &cfg),
        "dup-clusters" => cmd_dup_clusters(rest, &cfg),
        "api" => cmd_api(rest, &cfg),
        "map" => cmd_map(rest, &cfg),
        "graph" => cmd_graph(rest, &cfg),
        "pack" => cmd_pack(rest, &cfg),
        "status" => cmd_status(rest, &cfg),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => bail!("unknown subcommand `{other}`"),
    }
}

fn cmd_index(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let no_embed = args.iter().any(|a| a == "--no-embed");
    let enrich_n: usize = flag_val(args, "--enrich")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut ai = if !no_embed || enrich_n > 0 {
        AiBridge::connect(cfg).ok()
    } else {
        None
    };
    let mut vectors = None;
    let rep = sync_repo(&repo, &mut store, &mut vectors, &mut ai, !no_embed)?;
    let mut out = serde_json::to_value(&rep)?;
    if enrich_n > 0 {
        if let Some(bridge) = ai.as_mut() {
            let er = enrich_shadow_cards(&mut store, &mut vectors, bridge, enrich_n)?;
            out["enriched"] = serde_json::to_value(er)?;
        }
    }
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn cmd_search(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let query = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("missing search query"))?;
    let filter = SearchFilter {
        crate_name: flag_val(args, "--crate").map(String::from),
        kind: flag_val(args, "--kind").map(String::from),
        pub_only: args.iter().any(|a| a == "--pub"),
        top_k: flag_val(args, "--top")
            .and_then(|s| s.parse().ok())
            .unwrap_or(8),
        use_rerank: !args.iter().any(|a| a == "--no-rerank"),
    };
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut ai = AiBridge::connect(cfg).ok();
    let model = ai
        .as_ref()
        .map(|a| a.models.embed.clone())
        .or_else(|| store.get_meta("embed_model").ok().flatten())
        .unwrap_or_else(|| cfg.embed_model.clone());
    let mut vectors = store.load_vector_index(&model).ok();
    let _ = sync_repo(&repo, &mut store, &mut vectors, &mut ai, true);
    let policy = RepoPolicy::load(&repo);
    let hits = hybrid_search(&store, vectors.as_ref(), &mut ai, &policy, query, &filter)?;
    println!("{}", serde_json::to_string_pretty(&hits)?);
    Ok(())
}

fn cmd_dup(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let target = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("missing file path or snippet"))?;
    let judge = args.iter().any(|a| a == "--judge");
    let top_k: usize = flag_val(args, "--top")
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let (snippet, exclude) = if Path::new(target).is_file() {
        let s = std::fs::read_to_string(target)?;
        let rel = Path::new(target)
            .strip_prefix(&repo)
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        (s, rel)
    } else {
        (target.clone(), None)
    };
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut ai = AiBridge::connect(cfg).ok();
    let model = ai
        .as_ref()
        .map(|a| a.models.embed.clone())
        .or_else(|| store.get_meta("embed_model").ok().flatten())
        .unwrap_or_else(|| cfg.embed_model.clone());
    let mut vectors = store.load_vector_index(&model).ok();
    let _ = sync_repo(&repo, &mut store, &mut vectors, &mut ai, true);
    let hits = find_duplicates(
        &store,
        vectors.as_ref(),
        &mut ai,
        cfg,
        &snippet,
        exclude.as_deref(),
        top_k,
        judge,
    )?;
    println!("{}", serde_json::to_string_pretty(&hits)?);
    Ok(())
}

fn cmd_check_diff(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let staged = args.iter().any(|a| a == "--staged");
    let judge = args.iter().any(|a| a == "--judge");
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut ai = AiBridge::connect(cfg).ok();
    let model = ai
        .as_ref()
        .map(|a| a.models.embed.clone())
        .or_else(|| store.get_meta("embed_model").ok().flatten())
        .unwrap_or_else(|| cfg.embed_model.clone());
    let mut vectors = store.load_vector_index(&model).ok();
    let _ = sync_repo(&repo, &mut store, &mut vectors, &mut ai, false);
    let policy = RepoPolicy::load(&repo);
    let rep = audit_diff(
        &repo,
        &store,
        vectors.as_ref(),
        &mut ai,
        cfg,
        &policy,
        staged,
        judge,
    )?;
    println!("{}", serde_json::to_string_pretty(&rep)?);
    if !rep.passed {
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_api(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let crate_name = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("missing crate name"))?;
    let all = args.iter().any(|a| a == "--all");
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut none_vec = None;
    let mut none_ai = None;
    let _ = sync_repo(&repo, &mut store, &mut none_vec, &mut none_ai, false);
    let api = crate_api(&store, crate_name, all)?;
    println!("{}", serde_json::to_string_pretty(&api)?);
    Ok(())
}

fn cmd_map(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut none_vec = None;
    let mut none_ai = None;
    let _ = sync_repo(&repo, &mut store, &mut none_vec, &mut none_ai, false);
    let map = repo_map(&store)?;
    println!("{}", serde_json::to_string_pretty(&map)?);
    Ok(())
}

fn cmd_graph(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let symbol = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("missing symbol"))?;
    let mode = flag_val(args, "--mode").unwrap_or("refs");
    let use_lsp = args.iter().any(|a| a == "--lsp");
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut none_vec = None;
    let mut none_ai = None;
    let _ = sync_repo(&repo, &mut store, &mut none_vec, &mut none_ai, false);
    let mut lsp = if use_lsp {
        RustAnalyzerBridge::start(&repo).ok()
    } else {
        None
    };
    let res = graph_query(&store, &mut lsp, symbol, mode)?;
    println!("{}", serde_json::to_string_pretty(&res)?);
    Ok(())
}

fn cmd_pack(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let task = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("missing task description"))?;
    let budget: usize = flag_val(args, "--budget")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10000);
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut ai = AiBridge::connect(cfg).ok();
    let model = ai
        .as_ref()
        .map(|a| a.models.embed.clone())
        .or_else(|| store.get_meta("embed_model").ok().flatten())
        .unwrap_or_else(|| cfg.embed_model.clone());
    let mut vectors = store.load_vector_index(&model).ok();
    let _ = sync_repo(&repo, &mut store, &mut vectors, &mut ai, true);
    let policy = RepoPolicy::load(&repo);
    let pack = build_context_pack(&store, vectors.as_ref(), &mut ai, &policy, task, budget)?;
    println!("{}", serde_json::to_string_pretty(&pack)?);
    Ok(())
}

fn cmd_status(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let store = Store::open(&cfg.db_path(&repo))?;
    let stats = store.stats()?;
    println!("{}", serde_json::to_string_pretty(&stats)?);
    Ok(())
}

fn cmd_audit_repo(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let crate_name = flag_val(args, "--crate");
    let include_tests = args.iter().any(|a| a == "--include-tests");
    let max_per_rule: usize = flag_val(args, "--max-per-rule")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let mut none_vec = None;
    let mut none_ai = None;
    let _ = sync_repo(&repo, &mut store, &mut none_vec, &mut none_ai, false);
    let policy = RepoPolicy::load(&repo);
    let rep = audit_repo(&repo, &store, &policy, crate_name, include_tests, max_per_rule)?;
    println!("{}", serde_json::to_string_pretty(&rep)?);
    Ok(())
}

fn cmd_dup_clusters(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let repo = req_path(args, 0)?;
    let crate_name = flag_val(args, "--crate");
    let cross_crate_only = args.iter().any(|a| a == "--cross-crate");
    let include_tests = args.iter().any(|a| a == "--include-tests");
    let min_lines: usize = flag_val(args, "--min-lines")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let ast_threshold: f32 = flag_val(args, "--ast")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.70);
    let semantic_threshold: f32 = flag_val(args, "--semantic")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.88);
    let top_k: usize = flag_val(args, "--top")
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    let mut store = Store::open(&cfg.db_path(&repo))?;
    let model = store
        .get_meta("embed_model")
        .ok()
        .flatten()
        .unwrap_or_else(|| cfg.embed_model.clone());
    let mut vectors = store.load_vector_index(&model).ok();
    let mut none_ai = None;
    let _ = sync_repo(&repo, &mut store, &mut vectors, &mut none_ai, false);
    let opts = ClusterOptions {
        crate_name,
        cross_crate_only,
        min_lines,
        ast_threshold,
        semantic_threshold,
        top_k,
        include_tests,
    };
    let rep = find_duplicate_clusters(&store, vectors.as_ref(), &opts)?;
    println!("{}", serde_json::to_string_pretty(&rep)?);
    Ok(())
}

fn req_path(args: &[String], idx: usize) -> Result<PathBuf> {
    let raw = args
        .get(idx)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    Ok(std::fs::canonicalize(&raw).unwrap_or(raw))
}

fn flag_val<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn print_usage() {
    eprintln!(
        "syn-codebrain — semantic + structural code intelligence engine\n\
         Usage:\n\
           syn-codebrain mcp\n\
           syn-codebrain daemon <repo...>\n\
           syn-codebrain index <repo> [--no-embed] [--enrich N]\n\
           syn-codebrain search <repo> <query> [--crate C] [--kind K] [--pub] [--top N] [--no-rerank]\n\
           syn-codebrain dup <repo> <file|snippet> [--top N] [--judge]\n\
           syn-codebrain check-diff <repo> [--staged] [--judge]\n\
           syn-codebrain audit-repo <repo> [--crate C] [--include-tests] [--max-per-rule N]\n\
           syn-codebrain dup-clusters <repo> [--crate C] [--cross-crate] [--min-lines N] [--top N]\n\
           syn-codebrain api <repo> <crate> [--all]\n\
           syn-codebrain map <repo>\n\
           syn-codebrain graph <repo> <symbol> [--mode callers|callees|impls|refs|matches|impact] [--lsp]\n\
           syn-codebrain pack <repo> <task> [--budget N]\n\
           syn-codebrain status <repo>"
    );
}
