use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use syn_courier::{AgentKind, AgyConfig, ChatEntry, ModelOption, SessionInfo, SessionKey, SessionState};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::agents::store::SessionStore;
use crate::agents::TurnEvent;

pub fn command(cfg: &AgyConfig) -> Command {
    Command::new(crate::agents::resolve_program(
        &cfg.program,
        &["~/.local/bin", "~/.gemini/antigravity-cli/bin", "/usr/local/bin", "/usr/bin"],
    ))
}

fn agy_data_dir() -> PathBuf {
    syn_courier::expand_home("~/.gemini/antigravity-cli")
}

pub fn conversation_exists(id: &str) -> bool {
    let conv_dir = agy_data_dir().join("conversations");
    let Ok(rd) = std::fs::read_dir(conv_dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        e.file_name()
            .to_str()
            .is_some_and(|n| n == id || n.starts_with(&format!("{id}.")))
    })
}

pub fn strip_spinner(raw: &str) -> String {
    let mut out = Vec::new();
    for line in raw.lines() {
        let last = line.rsplit('\r').next().unwrap_or(line);
        let cleaned = strip_ansi(last);
        if !cleaned.trim().is_empty() {
            out.push(cleaned);
        }
    }
    out.join("\n")
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgyConvRow {
    pub id: String,
    pub modified: String,
    pub status: String,
    pub title: String,
}

pub fn parse_conversations_list(raw: &str) -> Vec<AgyConvRow> {
    let cleaned = strip_spinner(raw);
    let mut rows = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Saved conversations")
            || trimmed.starts_with("ID ")
            || trimmed.starts_with("Showing ")
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(id) = parts.next() else { continue };
        if id.len() < 32 || !id.contains('-') {
            continue;
        }
        let _size_num = parts.next();
        let _size_unit = parts.next();
        let Some(date) = parts.next() else { continue };
        let Some(time) = parts.next() else { continue };
        let Some(status) = parts.next() else { continue };
        let title_pos = trimmed
            .find(status)
            .map(|i| i + status.len())
            .unwrap_or(trimmed.len());
        let title = trimmed[title_pos..].trim().to_string();
        rows.push(AgyConvRow {
            id: id.to_string(),
            modified: format!("{date} {time}"),
            status: status.to_string(),
            title,
        });
    }
    rows.reverse();
    rows
}

pub fn parse_models_output(raw: &str, active_model: &str) -> Vec<ModelOption> {
    let cleaned = strip_spinner(raw);
    let mut out = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Fetching") {
            continue;
        }
        let mut it = trimmed.splitn(2, char::is_whitespace);
        let id = it.next().unwrap_or("").trim();
        let title = it.next().unwrap_or("").trim();
        if id.is_empty() || title.is_empty() || id.contains(':') {
            continue;
        }
        let active = !active_model.is_empty() && (active_model == id || active_model == title);
        out.push(ModelOption {
            id: id.to_string(),
            title: title.to_string(),
            engine: AgentKind::Agy,
            active,
        });
    }
    out
}

fn annotation_title(id: &str) -> Option<String> {
    let path = agy_data_dir().join("annotations").join(format!("{id}.pbtxt"));
    let text = std::fs::read_to_string(path).ok()?;
    let start = text.find("title:\"")? + 7;
    let rest = &text[start..];
    let mut out = String::new();
    let mut esc = false;
    for c in rest.chars() {
        if esc {
            out.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

fn read_tail(path: &Path, max_bytes: usize) -> String {
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(max_bytes as u64);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let s = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        s.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or(s)
    } else {
        s
    }
}

fn transcript_path(id: &str) -> PathBuf {
    agy_data_dir()
        .join("brain")
        .join(id)
        .join(".system_generated/logs/transcript.jsonl")
}

fn strip_user_request_tags(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(a) = s.find("<USER_REQUEST>") {
        let after = &s[a + "<USER_REQUEST>".len()..];
        if let Some(b) = after.find("</USER_REQUEST>") {
            s = after[..b].trim();
        }
    }
    s.to_string()
}

fn inspect_transcript(id: &str) -> (String, String) {
    let tail = read_tail(&transcript_path(id), 65536);
    let mut model = String::new();
    let mut preview = String::new();
    for line in tail.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) == Some("PLANNER_RESPONSE") {
            if model.is_empty() {
                if let Some(m) = v.get("model").and_then(|x| x.as_str()) {
                    model = m.to_string();
                }
            }
            if preview.is_empty() {
                if let Some(c) = v.get("content").and_then(|x| x.as_str()) {
                    let t = c.trim();
                    if !t.is_empty() {
                        preview = t.lines().next().unwrap_or("").chars().take(120).collect();
                    }
                }
            }
        }
        if !model.is_empty() && !preview.is_empty() {
            break;
        }
    }
    (model, preview)
}

pub fn read_history(id: &str, limit: usize) -> Vec<ChatEntry> {
    let tail = read_tail(&transcript_path(id), 262_144);
    let mut out = Vec::new();
    for line in tail.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("USER_INPUT") => {
                if let Some(c) = v.get("content").and_then(|x| x.as_str()) {
                    let text = strip_user_request_tags(c);
                    if !text.is_empty() {
                        out.push(ChatEntry {
                            role: "user".into(),
                            text,
                            at: 0,
                            model: None,
                        });
                    }
                }
            }
            Some("PLANNER_RESPONSE") => {
                if let Some(c) = v.get("content").and_then(|x| x.as_str()) {
                    let text = c.trim().to_string();
                    if !text.is_empty() {
                        let model = v.get("model").and_then(|x| x.as_str()).map(str::to_string);
                        out.push(ChatEntry {
                            role: "assistant".into(),
                            text,
                            at: 0,
                            model,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    if out.len() > limit {
        out.drain(..out.len() - limit);
    }
    out
}

fn parse_modified_ms(s: &str) -> u64 {
    let iso = format!("{}:00Z", s.replace(' ', "T"));
    crate::agents::usage::parse_iso_unix(&iso).unwrap_or(0) * 1000
}

pub async fn list_sessions(cfg: &AgyConfig, store: &SessionStore) -> Vec<SessionInfo> {
    let rows = match command(cfg)
        .args(["conversations", "list", "--sort", "age", "--limit", "0"])
        .output()
        .await
    {
        Ok(o) if o.status.success() => parse_conversations_list(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    };
    let top_rows: Vec<AgyConvRow> = rows.into_iter().take(30).collect();
    let enriched = tokio::task::spawn_blocking(move || {
        top_rows
            .into_iter()
            .map(|r| {
                let ann = annotation_title(&r.id);
                let (model, preview) = inspect_transcript(&r.id);
                (r, ann, model, preview)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();

    let mut map: HashMap<String, SessionInfo> = HashMap::new();
    for (r, ann, tr_model, preview) in enriched {
        let key = SessionKey::new(AgentKind::Agy, r.id.clone());
        let sm = store.get(&key);
        let title = sm
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .or(ann)
            .or_else(|| (!r.title.is_empty() && r.title != "(untitled)").then_some(r.title.clone()))
            .unwrap_or_else(|| r.id.chars().take(8).collect());
        let cwd = sm
            .as_ref()
            .map(|m| syn_courier::short_path(&syn_courier::expand_home(&m.cwd).to_string_lossy()))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| syn_courier::short_path(&syn_courier::expand_home(&cfg.cwd).to_string_lossy()));
        let model = sm
            .as_ref()
            .map(|m| m.model.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or(tr_model);
        let effort = sm.as_ref().map(|m| m.effort.clone()).unwrap_or_default();
        let state = if r.status == "active" {
            SessionState::LiveExternal
        } else {
            SessionState::Idle
        };
        map.insert(
            r.id.clone(),
            SessionInfo {
                engine: AgentKind::Agy,
                id: r.id,
                title,
                cwd,
                model,
                effort,
                state,
                updated_ms: parse_modified_ms(&r.modified),
                preview,
                external_kind: (r.status == "active").then(|| "agy".into()),
                pid: None,
                thread_id: sm.and_then(|m| m.thread_id),
                active_step: None,
                error: None,
            },
        );
    }

    for sm in store.all() {
        if sm.engine != AgentKind::Agy || map.contains_key(&sm.id) {
            continue;
        }
        map.insert(
            sm.id.clone(),
            SessionInfo {
                engine: AgentKind::Agy,
                id: sm.id,
                title: if sm.title.is_empty() { "Новый AGY".into() } else { sm.title },
                cwd: syn_courier::short_path(&syn_courier::expand_home(&sm.cwd).to_string_lossy()),
                model: sm.model,
                effort: sm.effort,
                state: SessionState::Idle,
                updated_ms: sm.last_used_ms,
                preview: String::new(),
                external_kind: None,
                pid: None,
                thread_id: sm.thread_id,
                active_step: None,
                error: None,
            },
        );
    }

    map.into_values().collect()
}

pub async fn list_models(cfg: &AgyConfig) -> Vec<ModelOption> {
    let Ok(out) = command(cfg).arg("models").output().await else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_models_output(&stdout, cfg.model.trim())
}

pub async fn delete_session(cfg: &AgyConfig, id: &str) {
    if conversation_exists(id) {
        let _ = command(cfg)
            .args(["conversations", "clean", "-y", id])
            .output()
            .await;
    }
}

#[derive(Debug, PartialEq)]
pub enum AgyStreamOut {
    Started(String),
    Delta(String),
    Tool(String),
    Result {
        conversation_id: String,
        response: String,
        error: Option<String>,
    },
    Other,
}

pub fn parse_stream_line(line: &str) -> AgyStreamOut {
    let slice = crate::agents::usage::strip_to_json(line);
    let Ok(v) = serde_json::from_str::<serde_json::Value>(slice) else {
        return AgyStreamOut::Other;
    };
    let ev = v
        .get("event")
        .or_else(|| v.get("type"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    match ev {
        "result" => {
            let r = v.get("result").unwrap_or(&v);
            let cid = r
                .get("conversation_id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let resp = r
                .get("response")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let status = r.get("status").and_then(|x| x.as_str()).unwrap_or("SUCCESS");
            let err = if status != "SUCCESS" {
                Some(
                    r.get("error")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("AGY статус: {status}")),
                )
            } else {
                None
            };
            AgyStreamOut::Result {
                conversation_id: cid,
                response: resp,
                error: err,
            }
        }
        "init" | "started" | "conversation" => {
            if let Some(cid) = v
                .get("conversation_id")
                .or_else(|| v.pointer("/conversation/id"))
                .and_then(|x| x.as_str())
            {
                if !cid.is_empty() {
                    return AgyStreamOut::Started(cid.to_string());
                }
            }
            AgyStreamOut::Other
        }
        "delta" | "text_delta" | "chunk" | "assistant_delta" | "message_delta" => {
            if let Some(t) = v
                .get("text")
                .or_else(|| v.get("delta"))
                .or_else(|| v.get("content"))
                .and_then(|x| x.as_str())
            {
                if !t.is_empty() {
                    return AgyStreamOut::Delta(t.to_string());
                }
            }
            AgyStreamOut::Other
        }
        "tool_call" | "tool_use" | "tool_start" => {
            let name = v
                .get("name")
                .or_else(|| v.pointer("/tool/name"))
                .and_then(|x| x.as_str())
                .unwrap_or("tool");
            AgyStreamOut::Tool(name.to_string())
        }
        _ => {
            if let Some(t) = v.get("delta").and_then(|x| x.as_str()) {
                if !t.is_empty() {
                    return AgyStreamOut::Delta(t.to_string());
                }
            }
            AgyStreamOut::Other
        }
    }
}

pub fn spawn_turn(
    cfg: AgyConfig,
    session_id: String,
    cwd: String,
    model: String,
    effort: String,
    text: String,
    cancel: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<TurnEvent>,
) {
    tokio::spawn(async move {
        let exists = conversation_exists(&session_id);
        let mut cmd = command(&cfg);
        cmd.args(["-p", "--output-format", "stream-json"]);
        if exists {
            cmd.args(["--conversation", &session_id]);
        }
        let use_model = if !model.trim().is_empty() {
            model.trim()
        } else {
            cfg.model.trim()
        };
        if !use_model.is_empty() {
            cmd.args(["--model", use_model]);
        }
        let use_effort = if !effort.trim().is_empty() {
            effort.trim()
        } else {
            cfg.effort.trim()
        };
        if !use_effort.is_empty() {
            cmd.args(["--effort", use_effort]);
        }
        match cfg.permission_mode.as_str() {
            "bypassPermissions" => {
                cmd.arg("--dangerously-skip-permissions");
            }
            "accept-edits" | "auto" | "plan" => {
                cmd.args(["--mode", &cfg.permission_mode]);
            }
            _ => {}
        }
        let dir = syn_courier::expand_home(&cwd);
        cmd.current_dir(if dir.is_dir() {
            dir
        } else {
            syn_courier::expand_home("~")
        });
        let use_stdin = text.len() > 60_000;
        if use_stdin {
            cmd.args(["--input-format", "text"]).stdin(Stdio::piped());
        } else {
            cmd.arg(&text).stdin(Stdio::null());
        }
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(TurnEvent::Error(format!("{}: {e}", cfg.program)));
                return;
            }
        };
        if use_stdin {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes()).await;
                let _ = stdin.shutdown().await;
            }
        }
        let Some(stdout) = child.stdout.take() else {
            let _ = tx.send(TurnEvent::Error("нет stdout у agy".into()));
            return;
        };
        let stderr = child.stderr.take();
        let err_tail = Arc::new(std::sync::Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            let err_tail_c = err_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let clean = strip_spinner(&line);
                    if !clean.trim().is_empty() {
                        *err_tail_c.lock().unwrap() = clean.chars().take(300).collect();
                    }
                }
            });
        }

        let mut lines = BufReader::new(stdout).lines();
        let mut real_cid = session_id.clone();
        let mut got_result = false;
        let mut accumulated = String::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                let _ = tx.send(TurnEvent::Cancelled);
                return;
            }
            let next = tokio::select! {
                l = lines.next_line() => l,
                _ = tokio::time::sleep(std::time::Duration::from_millis(150)) => {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = child.kill().await;
                        let _ = tx.send(TurnEvent::Cancelled);
                        return;
                    }
                    continue;
                }
            };
            match next {
                Ok(Some(line)) => match parse_stream_line(&line) {
                    AgyStreamOut::Started(cid) => {
                        real_cid = cid.clone();
                        let _ = tx.send(TurnEvent::Started { session_id: cid });
                    }
                    AgyStreamOut::Delta(chunk) => {
                        accumulated.push_str(&chunk);
                        let _ = tx.send(TurnEvent::Delta(chunk));
                    }
                    AgyStreamOut::Tool(name) => {
                        let _ = tx.send(TurnEvent::ToolStep(name));
                    }
                    AgyStreamOut::Result {
                        conversation_id,
                        response,
                        error,
                    } => {
                        got_result = true;
                        if !conversation_id.is_empty() {
                            real_cid = conversation_id;
                        }
                        if let Some(err) = error {
                            let _ = tx.send(TurnEvent::Error(err));
                        } else {
                            let final_text = if !response.trim().is_empty() {
                                response
                            } else {
                                accumulated.clone()
                            };
                            let _ = tx.send(TurnEvent::Done {
                                session_id: real_cid.clone(),
                                text: final_text,
                                voiced: false,
                                model: use_model.to_string(),
                            });
                        }
                    }
                    AgyStreamOut::Other => {}
                },
                Ok(None) => break,
                Err(e) => {
                    let _ = tx.send(TurnEvent::Error(format!("чтение вывода agy: {e}")));
                    got_result = true;
                    break;
                }
            }
        }
        let status = child.wait().await.ok();
        if !got_result {
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(TurnEvent::Cancelled);
            } else {
                let err = err_tail.lock().unwrap().clone();
                let msg = if !err.is_empty() {
                    err
                } else {
                    format!("agy завершился ({status:?})")
                };
                let _ = tx.send(TurnEvent::Error(msg));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_models_with_spinner() {
        let sample = "\r⠋ Fetching available models...\rgemini-4-neon-high            Gemini Neon (High)\ngemini-4-neon-xhigh           Gemini Neon (XHigh)\nclaude-opus-5-5-high          Claude Opus 5.5 (High)\n";
        let m = parse_models_output(sample, "gemini-4-neon-xhigh");
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].id, "gemini-4-neon-high");
        assert_eq!(m[0].title, "Gemini Neon (High)");
        assert!(!m[0].active);
        assert!(m[1].active);
    }

    #[test]
    fn parse_conversations_reversed() {
        let sample = "Saved conversations: 2 (total 10 MB)\n\nID                                    SIZE      MODIFIED          STATUS  TITLE\n8c97031c-fe1e-45c0-a269-f85d6a34918e  7.3 MB    2026-11-24 20:00  idle    Old Chat\ne50ce1f4-08c6-4675-864f-bb882b23f7ea  7.8 MB    2026-12-19 22:43  active  New Chat\n\nShowing 2 of 2 conversations.\n";
        let rows = parse_conversations_list(sample);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "e50ce1f4-08c6-4675-864f-bb882b23f7ea");
        assert_eq!(rows[0].status, "active");
        assert_eq!(rows[0].title, "New Chat");
        assert_eq!(rows[1].title, "Old Chat");
    }

    #[test]
    fn parse_agy_stream_result() {
        let line = r#"{"event":"result","result":{"conversation_id":"cid-1","status":"SUCCESS","response":"Готово"}}"#;
        assert_eq!(
            parse_stream_line(line),
            AgyStreamOut::Result {
                conversation_id: "cid-1".into(),
                response: "Готово".into(),
                error: None
            }
        );
    }

    #[test]
    fn strip_tags() {
        assert_eq!(
            strip_user_request_tags("<USER_REQUEST>\nПривет\n</USER_REQUEST>"),
            "Привет"
        );
    }
}
