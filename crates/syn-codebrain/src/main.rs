use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use syn_codebrain::ai::AiBridge;
use syn_codebrain::config::{GlobalConfig, RepoPolicy};
use syn_codebrain::index::enrich::enrich_shadow_cards;
use syn_codebrain::index::watch::run_watch_daemon;
use syn_codebrain::mcp;
use syn_codebrain::mcp::handoff::{exec_self, Binary};
use syn_codebrain::mcp::tools::{
    needs_embed, needs_vectors, run_api_tool, run_audit_tool, run_deps_tool, run_dup_check_tool,
    run_empty_dirs_tool, run_layers_tool, run_modularity_tool, run_names_tool, run_passport_tool,
    run_pattern_tool, run_tool, run_unified_check_tool, run_unused_deps_tool, TOOLS,
};
use syn_codebrain::scip::build_and_import;
use syn_codebrain::session::{resolve_repo_root, RepoSession};
use syn_codebrain::store::Store;

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_target(false).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return Ok(());
    };
    let rest = &args[1..];
    let cfg = GlobalConfig::load();
    match cmd {
        "mcp" => mcp::run(rest),
        "daemon" => {
            let (_, opts) = split_args(rest, None).unwrap_or_default();
            let mut cfg = cfg;
            if let Some(secs) = opts.get("scip_idle").and_then(Value::as_u64) {
                cfg.scip_idle_secs = secs;
            }
            let named: Vec<PathBuf> = rest.iter().take_while(|a| !a.starts_with("--")).map(PathBuf::from).collect();
            let repos = if named.is_empty() { cfg.default_repos.clone() } else { named };
            if repos.is_empty() {
                eprintln!("укажите репозиторий аргументом или в default_repos файла ~/.config/syn-codebrain/config.toml");
                std::process::exit(2);
            }
            let binary = Binary::current();
            run_watch_daemon(&repos, &cfg, &binary)?;
            if binary.replaced() {
                return Err(exec_self(&binary, &args).into());
            }
            Ok(())
        }
        "index" => cmd_index(rest, &cfg),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        tool => cmd_tool(tool, rest, &cfg),
    }
}

fn cmd_index(args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let (repo, opts) = split_args(args, None)?;
    let root = resolve_repo_root(repo.as_deref());
    let embed = opts.get("no-embed").is_none();
    let mut ai = AiBridge::connect(cfg).ok();
    let mut ss = RepoSession::open(cfg, &root, &ai)?;
    let warnings = ss.sync(&mut ai, embed);
    let mut out = json!({ "sync": ss.last_sync, "warnings": warnings });
    if opts.get("scip").is_some() {
        out["scip"] = match build_and_import(cfg, &root, &mut ss.store)? {
            Some(rep) => json!(rep),
            None => json!("уже строится другим процессом"),
        };
    }
    if let (Some(n), Some(bridge)) = (opts.get("enrich").and_then(Value::as_u64), ai.as_mut()) {
        out["enriched"] = json!(enrich_shadow_cards(&mut ss.store, &mut ss.vectors, bridge, n as usize)?);
    }
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn cmd_tool(tool: &str, args: &[String], cfg: &GlobalConfig) -> Result<()> {
    let def = TOOLS.iter().find(|t| t.name == tool || t.name.replace('_', "-") == tool);
    let Some(def) = def else {
        print_usage();
        bail!("неизвестная команда `{tool}`");
    };
    let (repo, mut opts) = split_args(args, def.primary)?;
    let root = resolve_repo_root(repo.as_deref());
    opts.insert("repo".into(), json!(root));
    let args = Value::Object(opts);
    if def.name == "layers_check" {
        let value = run_layers_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "names_check" {
        let store = Store::open_readonly(&cfg.db_path(&root))?;
        let value = run_names_tool(&root, store.as_ref(), &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "unused_deps_check" {
        let value = run_unused_deps_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "empty_dirs_check" {
        let value = run_empty_dirs_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "passport_check" {
        let value = run_passport_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "pattern_check" {
        let value = run_pattern_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "deps_check" {
        let value = run_deps_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "modularity_check" {
        let value = run_modularity_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "dup_check" {
        let value = run_dup_check_tool(&root, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if def.name == "check" {
        let store = Store::open_readonly(&cfg.db_path(&root))?;
        let value = run_unified_check_tool(&root, store.as_ref(), &args)?;
        if args["json"] == json!(true) {
            println!("{}", serde_json::to_string_pretty(&value)?);
        } else {
            print_unified_check(&value);
        }
        if value["passed"] == json!(false) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if def.name == "audit_repo" && (args["staged"] == json!(true) || args.get("rules").is_some()) {
        let store = Store::open_readonly(&cfg.db_path(&root))?;
        let policy = RepoPolicy::load(&root);
        let value = run_audit_tool(&root, store.as_ref(), &policy, &args)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if matches!(def.name, "api_snapshot" | "api_check") {
        if let Some(store) = Store::open_readonly(&cfg.db_path(&root))? {
            let value = run_api_tool(&root, &store, def.name, &args)?;
            println!("{}", serde_json::to_string_pretty(&value)?);
            if def.name == "api_check" && value["passed"] == json!(false) {
                std::process::exit(1);
            }
            return Ok(());
        }
    }
    let use_vecs = needs_vectors(def.name, &args);
    let mut ai = if use_vecs { AiBridge::connect(cfg).ok() } else { None };
    let mut ss = if use_vecs { RepoSession::open(cfg, &root, &ai)? } else { RepoSession::open_light(cfg, &root)? };
    let warnings = ss.sync(&mut ai, needs_embed(def.name, &args));
    let mut value = run_tool(cfg, &mut ai, &mut ss, def.name, &args)?;
    if let (false, Some(obj)) = (warnings.is_empty(), value.as_object_mut()) {
        obj.insert("sync_warnings".into(), json!(warnings));
    }
    println!("{}", serde_json::to_string_pretty(&value)?);
    if matches!(
        def.name,
        "check_diff"
            | "api_check"
            | "layers_check"
            | "names_check"
            | "unused_deps_check"
            | "empty_dirs_check"
            | "passport_check"
    ) && value["passed"] == json!(false)
    {
        std::process::exit(1);
    }
    Ok(())
}

fn split_args(args: &[String], primary: Option<&str>) -> Result<(Option<String>, Map<String, Value>)> {
    let mut repo = None;
    let mut opts = Map::new();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(key) = a.strip_prefix("--") {
            let key = key.replace('-', "_");
            match args.get(i + 1).filter(|v| !v.starts_with("--")) {
                Some(v) => {
                    opts.insert(key, serde_json::from_str(v).unwrap_or_else(|_| json!(v)));
                    i += 2;
                }
                None => {
                    opts.insert(key, json!(true));
                    i += 1;
                }
            }
        } else {
            positional.push(a.clone());
            i += 1;
        }
    }
    let mut pos = positional.into_iter().peekable();
    if pos.peek().is_some_and(|p| Path::new(p).is_dir()) {
        repo = pos.next();
    }
    let rest: Vec<String> = pos.collect();
    if !rest.is_empty() {
        let Some(key) = primary else { bail!("лишние аргументы: {}", rest.join(" ")) };
        opts.insert(key.into(), json!(rest.join(" ")));
    }
    if let Some(r) = opts.remove("repo").and_then(|v| v.as_str().map(String::from)) {
        repo = Some(r);
    }
    Ok((repo, opts))
}

fn print_unified_check(value: &Value) {
    if let Some(checks) = value["checks"].as_array() {
        for c in checks {
            let name = c["name"].as_str().unwrap_or("");
            let summary = c["summary"].as_str().unwrap_or("");
            let passed = c["passed"].as_bool().unwrap_or(false);
            if passed {
                println!("{name}: {summary}");
                if let Some(hint) = c["hint"].as_str() {
                    println!("{name}: {hint}");
                }
            } else {
                eprintln!("{name}: FAIL — {summary}");
                if let Some(details) = c["details"].as_array() {
                    for d in details {
                        if let Some(s) = d.as_str() {
                            eprintln!("  {s}");
                        }
                    }
                }
            }
        }
    }
    let ms = value["elapsed_ms"].as_u64().unwrap_or(0);
    let snap_ms = value["snapshot_ms"].as_u64().unwrap_or(0);
    if value["passed"].as_bool() == Some(true) {
        println!("syn-codebrain check: ok ({ms}ms, snapshot {snap_ms}ms)");
    } else {
        eprintln!("syn-codebrain check: коммит запрещён ({ms}ms)");
    }
}

fn print_usage() {
    let tools: Vec<String> = TOOLS
        .iter()
        .map(|t| format!("  syn-codebrain {} [repo]{} [--ключ значение ...]", t.name, t.primary.map(|p| format!(" <{p}>")).unwrap_or_default()))
        .collect();
    eprintln!(
        "syn-codebrain — семантический и структурный движок кодовой базы\n\
         Служебные:\n  syn-codebrain mcp\n  syn-codebrain daemon [repo...] [--scip-idle СЕКУНД]\n  syn-codebrain index [repo] [--no-embed] [--scip] [--enrich N]\n\
         Инструменты (те же, что в MCP; ключи — поля их схемы):\n{}",
        tools.join("\n")
    );
}
