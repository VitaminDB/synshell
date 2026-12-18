pub mod handoff;
pub mod tools;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::thread::JoinHandle;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::ai::AiBridge;
use crate::config::GlobalConfig;
use crate::scip::{build_scip_file, import::import_scip_file, scip_path};
use crate::session::{resolve_repo_root, RepoSession};

const INSTRUCTIONS: &str = "syn-codebrain: семантический и структурный движок кодовой базы (AST + SCIP-граф rust-analyzer + BM25/Qwen3-Embedding + Qwen3-Reranker + анти-дубликатор + аудит). \
Начало задачи: `concern_map` (где в проекте живёт тема, какие трейты расширять) и `context_pack`. Поиск по смыслу — `code_search`, точный текст/литералы/конфиги/документы — `text_search`, API крейта — `crate_api`, связи — `graph_query`. \
Перед новой функцией — `find_duplicates`, перед новым типом — `type_duplicates`; перед коммитом — `check_diff` (passed=false только при точных/структурных дублях или ошибках правил). \
Поле `warnings` в ответе означает неполный результат: читать его.";

struct Server {
    cfg: GlobalConfig,
    ai: Option<AiBridge>,
    repos: HashMap<PathBuf, RepoSession>,
    scip_jobs: HashMap<PathBuf, JoinHandle<Result<()>>>,
}

impl Server {
    fn new() -> Self {
        let cfg = GlobalConfig::load();
        let ai = AiBridge::connect(&cfg).ok();
        Self { cfg, ai, repos: HashMap::new(), scip_jobs: HashMap::new() }
    }

    fn ensure_repo(&mut self, repo_arg: Option<&str>, embed: bool) -> Result<(PathBuf, Vec<String>)> {
        if self.ai.is_none() {
            self.ai = AiBridge::connect(&self.cfg).ok();
        }
        let root = resolve_repo_root(repo_arg);
        if !self.repos.contains_key(&root) {
            let s = RepoSession::open(&self.cfg, &root, &self.ai)?;
            self.repos.insert(root.clone(), s);
        }
        let session = self.repos.get_mut(&root).unwrap_or_else(|| unreachable!());
        let mut warnings = session.sync(&mut self.ai, embed);
        warnings.extend(self.poll_scip(&root));
        Ok((root, warnings))
    }

    fn poll_scip(&mut self, root: &PathBuf) -> Vec<String> {
        let mut out = Vec::new();
        if self.scip_jobs.get(root).is_some_and(|j| j.is_finished()) {
            if let Some(Err(e)) = self.scip_jobs.remove(root).map(|j| j.join().unwrap_or_else(|_| bail_join())) {
                out.push(format!("построение SCIP не удалось: {e:#}"));
            }
        } else if self.scip_jobs.contains_key(root) {
            out.push("SCIP-индекс строится в фоне (около 2 минут)".into());
        }
        let file = scip_path(&self.cfg, root);
        let Some(session) = self.repos.get_mut(root) else { return out };
        let file_ns = std::fs::metadata(&file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64);
        let built_ns: Option<i64> = session.store.get_meta("scip_built_ns").ok().flatten().and_then(|s| s.parse().ok());
        if file_ns.is_some_and(|f| built_ns.is_none_or(|b| f > b)) {
            if let Err(e) = import_scip_file(&mut session.store, &file) {
                out.push(format!("импорт SCIP не удался: {e:#}"));
            }
        }
        out
    }

    fn start_scip(&mut self, root: &PathBuf) -> &'static str {
        if self.scip_jobs.contains_key(root) {
            return "already_running";
        }
        let out = scip_path(&self.cfg, root);
        let r = root.clone();
        let target = self.cfg.scip_target_dir(root);
        self.scip_jobs.insert(root.clone(), std::thread::spawn(move || build_scip_file(&r, &out, &target).map(|_| ())));
        "started"
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": { "listChanged": true } },
                "serverInfo": { "name": "syn-codebrain", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS
            })),
            "tools/list" => Ok(json!({ "tools": tools::tool_defs() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let args = &params["arguments"];
                Ok(match self.call_tool(name, args) {
                    Ok(v) => json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v)? }] }),
                    Err(e) => json!({ "isError": true, "content": [{ "type": "text", "text": format!("{e:#}") }] }),
                })
            }
            "ping" => Ok(json!({})),
            _ => bail!("unknown method: {method}"),
        }
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value> {
        let embed = tools::needs_embed(name, args);
        let (root, warnings) = self.ensure_repo(args["repo"].as_str(), embed)?;
        let mut value = if name == "index_status" && args["scip"].as_bool() == Some(true) {
            let started = self.start_scip(&root);
            let mut v = self.call_session(name, args, &root)?;
            v["scip_build"] = json!(started);
            v
        } else {
            self.call_session(name, args, &root)?
        };
        if !warnings.is_empty() {
            if let Some(obj) = value.as_object_mut() {
                obj.insert("sync_warnings".into(), json!(warnings));
            }
        }
        Ok(value)
    }

    fn call_session(&mut self, name: &str, args: &Value, root: &PathBuf) -> Result<Value> {
        let session = self.repos.get_mut(root).ok_or_else(|| anyhow::anyhow!("репозиторий не открыт"))?;
        tools::run_tool(&self.cfg, &mut self.ai, session, name, args)
    }
}

fn bail_join() -> Result<()> {
    bail!("поток построения SCIP упал")
}

fn answer(srv: &mut Server, out: &mut impl Write, line: &str) -> Result<()> {
    if line.trim().is_empty() {
        return Ok(());
    }
    let Ok(msg) = serde_json::from_str::<Value>(line) else { return Ok(()) };
    let Some(id) = msg.get("id").cloned() else { return Ok(()) };
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let reply = match srv.dispatch(method, &params) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": format!("{e:#}") } }),
    };
    writeln!(out, "{reply}")?;
    out.flush()?;
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    let binary = handoff::Binary::current();
    let resume = handoff::take_resume(args);
    let mut srv = Server::new();
    let mut out = std::io::stdout();
    let (pending, tail) = match resume {
        Some(r) => {
            writeln!(out, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }))?;
            out.flush()?;
            (r.lines, r.tail)
        }
        None => (Vec::new(), Vec::new()),
    };
    for line in &pending {
        answer(&mut srv, &mut out, line)?;
    }
    let stdin = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let mut reader = BufReader::new(std::io::Cursor::new(tail).chain(stdin));
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if srv.scip_jobs.is_empty() && binary.replaced() {
            let err = binary.restart(line.trim_end_matches('\n'), &reader, &srv.cfg.data_dir());
            tracing::warn!("перезапуск на новый бинарник не удался: {err}");
        }
        answer(&mut srv, &mut out, &line)?;
    }
    Ok(())
}
