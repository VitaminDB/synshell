use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspLocation {
    pub file: String,
    pub line: usize,
    pub col: usize,
}

pub struct RustAnalyzerBridge {
    repo_root: PathBuf,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
    opened: HashSet<PathBuf>,
}

impl RustAnalyzerBridge {
    pub fn start(repo_root: &Path) -> Result<Self> {
        let mut child = Command::new("rust-analyzer")
            .current_dir(repo_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn rust-analyzer failed")?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("missing stdin"))?;
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow::anyhow!("missing stdout"))?,
        );
        let mut bridge = Self {
            repo_root: std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf()),
            child,
            stdin,
            stdout,
            next_id: 1,
            opened: HashSet::new(),
        };
        let uri = path_to_uri(&bridge.repo_root);
        let _ = bridge.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": uri,
                "capabilities": {
                    "textDocument": {
                        "references": { "dynamicRegistration": false },
                        "implementation": { "dynamicRegistration": false },
                        "callHierarchy": { "dynamicRegistration": false }
                    },
                    "workspace": {
                        "symbol": { "dynamicRegistration": false }
                    }
                }
            }),
        )?;
        bridge.notify("initialized", json!({}))?;
        Ok(bridge)
    }

    pub fn ensure_open(&mut self, rel_path: &str) -> Result<String> {
        let abs = self.repo_root.join(rel_path);
        let uri = path_to_uri(&abs);
        if !self.opened.contains(&abs) {
            let text = std::fs::read_to_string(&abs).unwrap_or_default();
            self.notify(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "rust",
                        "version": 1,
                        "text": text
                    }
                }),
            )?;
            self.opened.insert(abs);
        }
        Ok(uri)
    }

    pub fn references(&mut self, rel_path: &str, line_1: usize, col_0: usize) -> Result<Vec<LspLocation>> {
        let uri = self.ensure_open(rel_path)?;
        let res = self.request(
            "textDocument/references",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line_1.saturating_sub(1), "character": col_0 },
                "context": { "includeDeclaration": false }
            }),
        )?;
        Ok(parse_locations(&self.repo_root, &res))
    }

    pub fn implementations(
        &mut self,
        rel_path: &str,
        line_1: usize,
        col_0: usize,
    ) -> Result<Vec<LspLocation>> {
        let uri = self.ensure_open(rel_path)?;
        let res = self.request(
            "textDocument/implementation",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line_1.saturating_sub(1), "character": col_0 }
            }),
        )?;
        Ok(parse_locations(&self.repo_root, &res))
    }

    pub fn workspace_symbols(&mut self, query: &str) -> Result<Vec<(String, LspLocation)>> {
        let res = self.request("workspace/symbol", json!({ "query": query }))?;
        let mut out = Vec::new();
        if let Some(arr) = res.as_array() {
            for item in arr {
                let name = item["name"].as_str().unwrap_or("").to_string();
                if let Some(loc) = parse_single_location(&self.repo_root, &item["location"]) {
                    out.push((name, loc));
                }
            }
        }
        Ok(out)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        write_lsp_msg(&mut self.stdin, &msg)?;
        loop {
            let reply = read_lsp_msg(&mut self.stdout)?;
            if reply.get("id").and_then(Value::as_i64) == Some(id) {
                if let Some(err) = reply.get("error") {
                    bail!("rust-analyzer error: {err}");
                }
                return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        write_lsp_msg(&mut self.stdin, &msg)
    }
}

impl Drop for RustAnalyzerBridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_lsp_msg(w: &mut ChildStdin, val: &Value) -> Result<()> {
    let body = serde_json::to_vec(val)?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()?;
    Ok(())
}

fn read_lsp_msg(r: &mut BufReader<ChildStdout>) -> Result<Value> {
    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        let n = r.read_line(&mut line)?;
        if n == 0 {
            bail!("rust-analyzer EOF");
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_len = rest.trim().parse().unwrap_or(0);
        }
    }
    let mut buf = vec![0u8; content_len];
    r.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

fn path_to_uri(p: &Path) -> String {
    format!("file://{}", p.to_string_lossy())
}

fn uri_to_rel(repo_root: &Path, uri: &str) -> String {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let p = Path::new(raw);
    p.strip_prefix(repo_root)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_else(|_| raw.to_string())
}

fn parse_single_location(repo_root: &Path, v: &Value) -> Option<LspLocation> {
    let uri = v.get("uri")?.as_str()?;
    let range = v.get("range")?;
    let start = range.get("start")?;
    let line = start.get("line")?.as_u64()? as usize + 1;
    let col = start.get("character")?.as_u64()? as usize;
    Some(LspLocation {
        file: uri_to_rel(repo_root, uri),
        line,
        col,
    })
}

fn parse_locations(repo_root: &Path, val: &Value) -> Vec<LspLocation> {
    let mut out = Vec::new();
    if let Some(arr) = val.as_array() {
        for v in arr {
            if let Some(loc) = parse_single_location(repo_root, v) {
                out.push(loc);
            } else if let Some(uri) = v.get("targetUri").and_then(Value::as_str) {
                if let Some(start) = v.get("targetSelectionRange").and_then(|r| r.get("start")) {
                    out.push(LspLocation {
                        file: uri_to_rel(repo_root, uri),
                        line: start["line"].as_u64().unwrap_or(0) as usize + 1,
                        col: start["character"].as_u64().unwrap_or(0) as usize,
                    });
                }
            }
        }
    } else if let Some(loc) = parse_single_location(repo_root, val) {
        out.push(loc);
    }
    out
}
