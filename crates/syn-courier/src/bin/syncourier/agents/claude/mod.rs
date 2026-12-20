use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use syn_courier::{AgentKind, ChatEntry, ClaudeConfig, ModelOption, SessionInfo, SessionKey, SessionState};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::agents::store::SessionStore;
use crate::agents::TurnEvent;

const ROLE: &str = "Ты работаешь через «Курьера» synshell: пользователь пишет тебе из Telegram или WhatsApp, \
итоговый текст каждого твоего хода уходит ему в мессенджер. Пиши коротко и по делу. \
Вложения пользователя приходят строкой «[Пользователь прислал фото/документ/…: ПУТЬ]» — файл уже на диске, открой его. \
Голосовые уже распознаны (службой synaptix) и приходят с пометкой «[голосовое]». \
Чтобы отправить пользователю файл — выполни `syncourier send ПУТЬ [подпись]`. \
Чтобы ответить голосом — выполни `syncourier say ТЕКСТ` (текст для слуха: без разметки, ссылок и путей). \
Если ответил голосом — не дублируй его текстом, оставь итоговый текст хода пустым, кроме кода, путей и ссылок. \
Снимок всего экрана: `synshot --full /tmp/screen.png`, затем `syncourier send /tmp/screen.png`.";

#[derive(Debug, Clone, PartialEq)]
pub struct LiveAgent {
    pub pid: u32,
    pub cwd: String,
    pub kind: String,
    pub session_id: String,
    pub name: String,
    pub status: String,
}

pub fn config_dir(cfg: &ClaudeConfig) -> PathBuf {
    if cfg.config_dir.trim().is_empty() {
        syn_courier::expand_home("~/.claude")
    } else {
        syn_courier::expand_home(cfg.config_dir.trim())
    }
}

pub fn command(cfg: &ClaudeConfig) -> Command {
    let mut cmd = Command::new(crate::agents::resolve_program(
        &cfg.program,
        &["~/.local/bin", "~/.claude/local", "/usr/local/bin", "/usr/bin"],
    ));
    if !cfg.config_dir.trim().is_empty() {
        cmd.env("CLAUDE_CONFIG_DIR", syn_courier::expand_home(cfg.config_dir.trim()));
    }
    cmd
}

pub fn generate_uuid_v4() -> String {
    let mut b = [0u8; 16];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub fn parse_live_agents(json: &str) -> Vec<LiveAgent> {
    let Ok(v) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
        return Vec::new();
    };
    v.iter()
        .filter_map(|a| {
            let sid = a
                .get("sessionId")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if sid.is_empty() && name.is_empty() {
                return None;
            }
            Some(LiveAgent {
                pid: a.get("pid").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                cwd: a.get("cwd").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                kind: a.get("kind").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                session_id: if sid.is_empty() { name.clone() } else { sid },
                name,
                status: a.get("status").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            })
        })
        .collect()
}

pub async fn live_agents(cfg: &ClaudeConfig) -> Vec<LiveAgent> {
    let Ok(out) = command(cfg).args(["agents", "--json", "--all"]).output().await else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_live_agents(&String::from_utf8_lossy(&out.stdout))
}

#[derive(Default)]
struct JsonlMeta {
    title: String,
    cwd: String,
    model: String,
    preview: String,
}

fn read_head_tail(path: &Path, head_max: usize, tail_max: usize) -> (String, String) {
    let Ok(mut f) = std::fs::File::open(path) else {
        return (String::new(), String::new());
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head_buf = vec![0u8; (len as usize).min(head_max)];
    let _ = f.read_exact(&mut head_buf);
    let head = String::from_utf8_lossy(&head_buf).into_owned();
    let tail = if len as usize <= head_max {
        head.clone()
    } else {
        let start = len.saturating_sub(tail_max as u64);
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let mut tail_buf = Vec::new();
            let _ = f.read_to_end(&mut tail_buf);
            let s = String::from_utf8_lossy(&tail_buf).into_owned();
            if start > 0 {
                s.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or(s)
            } else {
                s
            }
        } else {
            String::new()
        }
    };
    (head, tail)
}

fn inspect_jsonl(path: &Path) -> JsonlMeta {
    let (head, tail) = read_head_tail(path, 8192, 65536);
    let mut meta = JsonlMeta::default();
    for line in head.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("custom-title") => {
                if let Some(t) = v.get("customTitle").and_then(|x| x.as_str()) {
                    if !t.trim().is_empty() {
                        meta.title = t.trim().to_string();
                    }
                }
            }
            Some("agent-name") if meta.title.is_empty() => {
                if let Some(t) = v.get("agentName").and_then(|x| x.as_str()) {
                    if !t.trim().is_empty() {
                        meta.title = t.trim().to_string();
                    }
                }
            }
            _ => {}
        }
    }
    for line in tail.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if meta.cwd.is_empty() {
            if let Some(c) = v.get("cwd").and_then(|x| x.as_str()) {
                if !c.is_empty() {
                    meta.cwd = c.to_string();
                }
            }
        }
        if meta.title.is_empty() {
            if v.get("type").and_then(|t| t.as_str()) == Some("custom-title") {
                if let Some(t) = v.get("customTitle").and_then(|x| x.as_str()) {
                    meta.title = t.trim().to_string();
                }
            }
        }
        if v.get("type").and_then(|t| t.as_str()) == Some("assistant") {
            if meta.model.is_empty() {
                if let Some(m) = v.pointer("/message/model").and_then(|x| x.as_str()) {
                    if !m.is_empty() {
                        meta.model = m.to_string();
                    }
                }
            }
            if meta.preview.is_empty() {
                if let Some(t) = extract_assistant_text(&v) {
                    meta.preview = t.lines().next().unwrap_or("").chars().take(120).collect();
                }
            }
        }
        if !meta.cwd.is_empty() && !meta.model.is_empty() && !meta.preview.is_empty() {
            break;
        }
    }
    meta
}

fn extract_assistant_text(v: &serde_json::Value) -> Option<String> {
    let parts = v.pointer("/message/content")?.as_array()?;
    let texts: Vec<&str> = parts
        .iter()
        .filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text"))
        .filter_map(|p| p.get("text")?.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

fn extract_user_text(v: &serde_json::Value) -> Option<String> {
    let c = v.pointer("/message/content")?;
    if let Some(s) = c.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    let arr = c.as_array()?;
    if arr.iter().any(|p| p.get("type").and_then(|t| t.as_str()) == Some("tool_result")) {
        return None;
    }
    let texts: Vec<&str> = arr
        .iter()
        .filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text"))
        .filter_map(|p| p.get("text")?.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

pub fn find_jsonl(cfg: &ClaudeConfig, session_id: &str) -> Option<PathBuf> {
    let root = config_dir(cfg).join("projects");
    let target = format!("{session_id}.jsonl");
    for proj in std::fs::read_dir(root).ok()?.flatten() {
        let candidate = proj.path().join(&target);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn recent_jsonl_files(cfg: &ClaudeConfig, limit: usize) -> Vec<(String, PathBuf, u64)> {
    let root = config_dir(cfg).join("projects");
    let mut files = Vec::new();
    let Ok(projs) = std::fs::read_dir(root) else {
        return files;
    };
    for proj in projs.flatten() {
        let Ok(entries) = std::fs::read_dir(proj.path()) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|x| x.to_str()) else {
                continue;
            };
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            files.push((stem.to_string(), p, mtime));
        }
    }
    files.sort_by(|a, b| b.2.cmp(&a.2));
    files.truncate(limit);
    files
}

pub async fn list_sessions(cfg: &ClaudeConfig, store: &SessionStore) -> Vec<SessionInfo> {
    let live = live_agents(cfg).await;
    let cfg_clone = cfg.clone();
    let files = tokio::task::spawn_blocking(move || {
        recent_jsonl_files(&cfg_clone, 25)
            .into_iter()
            .map(|(id, path, mtime)| {
                let meta = inspect_jsonl(&path);
                (id, mtime, meta)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();

    let mut map: HashMap<String, SessionInfo> = HashMap::new();
    for (id, mtime, jm) in files {
        let key = SessionKey::new(AgentKind::Claude, id.clone());
        let sm = store.get(&key);
        let cwd = if !jm.cwd.is_empty() {
            syn_courier::short_path(&jm.cwd)
        } else {
            sm.as_ref()
                .map(|m| syn_courier::short_path(&syn_courier::expand_home(&m.cwd).to_string_lossy()))
                .unwrap_or_else(|| "~".into())
        };
        let title = sm
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| (!jm.title.is_empty()).then_some(jm.title.clone()))
            .unwrap_or_else(|| {
                Path::new(&cwd)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty() && s != "~")
                    .unwrap_or_else(|| id.chars().take(8).collect())
            });
        let model = sm
            .as_ref()
            .map(|m| m.model.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or(jm.model);
        let effort = sm.as_ref().map(|m| m.effort.clone()).unwrap_or_default();
        map.insert(
            id.clone(),
            SessionInfo {
                engine: AgentKind::Claude,
                id,
                title,
                cwd,
                model,
                effort,
                state: SessionState::Idle,
                updated_ms: mtime,
                preview: jm.preview,
                external_kind: None,
                pid: None,
                thread_id: sm.and_then(|m| m.thread_id),
                active_step: None,
                error: None,
            },
        );
    }

    for a in live {
        let id = a.session_id.clone();
        let key = SessionKey::new(AgentKind::Claude, id.clone());
        let sm = store.get(&key);
        let entry = map.entry(id.clone()).or_insert_with(|| SessionInfo {
            engine: AgentKind::Claude,
            id: id.clone(),
            title: if a.name.is_empty() {
                id.chars().take(8).collect()
            } else {
                a.name.clone()
            },
            cwd: syn_courier::short_path(&a.cwd),
            model: sm.as_ref().map(|m| m.model.clone()).unwrap_or_default(),
            effort: sm.as_ref().map(|m| m.effort.clone()).unwrap_or_default(),
            state: SessionState::LiveExternal,
            updated_ms: crate::hub::now_ms(),
            preview: String::new(),
            external_kind: Some(a.kind.clone()),
            pid: (a.pid > 0).then_some(a.pid),
            thread_id: sm.and_then(|m| m.thread_id),
            active_step: None,
            error: None,
        });
        if !a.name.is_empty() {
            entry.title = a.name;
        }
        if !a.cwd.is_empty() {
            entry.cwd = syn_courier::short_path(&a.cwd);
        }
        entry.external_kind = Some(a.kind.clone());
        entry.pid = (a.pid > 0).then_some(a.pid);
        entry.state = match a.status.as_str() {
            "busy" => SessionState::Busy,
            "exited" | "stopped" => SessionState::Stopped,
            _ => SessionState::LiveExternal,
        };
    }

    for sm in store.all() {
        if sm.engine != AgentKind::Claude || map.contains_key(&sm.id) {
            continue;
        }
        map.insert(
            sm.id.clone(),
            SessionInfo {
                engine: AgentKind::Claude,
                id: sm.id,
                title: if sm.title.is_empty() { "Новый Claude".into() } else { sm.title },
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

pub fn read_history(cfg: &ClaudeConfig, session_id: &str, limit: usize) -> Vec<ChatEntry> {
    let Some(path) = find_jsonl(cfg, session_id) else {
        return Vec::new();
    };
    let (_, tail) = read_head_tail(&path, 0, 262_144);
    let mut out = Vec::new();
    for line in tail.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let t = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        if t == "user" {
            if let Some(text) = extract_user_text(&v) {
                out.push(ChatEntry {
                    role: "user".into(),
                    text,
                    at: 0,
                    model: None,
                });
            }
        } else if t == "assistant" {
            if let Some(text) = extract_assistant_text(&v) {
                let model = v
                    .pointer("/message/model")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                out.push(ChatEntry {
                    role: "assistant".into(),
                    text,
                    at: 0,
                    model,
                });
            }
        }
    }
    if out.len() > limit {
        out.drain(..out.len() - limit);
    }
    out
}

#[derive(Debug, PartialEq)]
pub enum StreamOut {
    Init { session_id: String, model: String },
    Delta(String),
    Tool { name: String, said_voice: bool },
    Result { text: String, error: bool },
    Other,
}

pub fn parse_stream_line(line: &str) -> StreamOut {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return StreamOut::Other;
    };
    let t = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    match t {
        "system" if v.get("subtype").and_then(|s| s.as_str()) == Some("init") => {
            let sid = v.get("session_id").and_then(|s| s.as_str()).unwrap_or("").to_string();
            let model = v.get("model").and_then(|s| s.as_str()).unwrap_or("").to_string();
            if sid.is_empty() {
                StreamOut::Other
            } else {
                StreamOut::Init { session_id: sid, model }
            }
        }
        "stream_event" => {
            if v.pointer("/event/delta/type").and_then(|x| x.as_str()) == Some("text_delta") {
                if let Some(chunk) = v.pointer("/event/delta/text").and_then(|x| x.as_str()) {
                    if !chunk.is_empty() {
                        return StreamOut::Delta(chunk.to_string());
                    }
                }
            }
            StreamOut::Other
        }
        "assistant" => {
            if let Some(parts) = v.pointer("/message/content").and_then(|c| c.as_array()) {
                let mut tool_name = String::new();
                let mut said = false;
                for p in parts {
                    if p.get("type").and_then(|x| x.as_str()) == Some("tool_use") {
                        if let Some(n) = p.get("name").and_then(|x| x.as_str()) {
                            tool_name = n.to_string();
                        }
                        if p.pointer("/input/command")
                            .and_then(|c| c.as_str())
                            .is_some_and(|c| c.contains("syncourier say"))
                        {
                            said = true;
                        }
                    }
                }
                if !tool_name.is_empty() || said {
                    return StreamOut::Tool {
                        name: tool_name,
                        said_voice: said,
                    };
                }
            }
            StreamOut::Other
        }
        "result" => StreamOut::Result {
            text: v.get("result").and_then(|r| r.as_str()).unwrap_or("").to_string(),
            error: v.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false),
        },
        _ => StreamOut::Other,
    }
}

pub fn redundant_after_voice(text: &str) -> bool {
    let t = text.trim();
    t.chars().count() <= 200
        && !t.contains("```")
        && !t.contains("http")
        && !t.contains('/')
        && !t.contains('~')
}

pub fn spawn_turn(
    cfg: ClaudeConfig,
    session_id: String,
    title: String,
    cwd: String,
    model: String,
    effort: String,
    text: String,
    cancel: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<TurnEvent>,
) {
    tokio::spawn(async move {
        let live = live_agents(&cfg).await;
        if let Some(a) = live.iter().find(|a| a.session_id == session_id && a.kind == "interactive") {
            let _ = tx.send(TurnEvent::Error(format!(
                "Сессия «{}» открыта интерактивно в терминале (PID {}). Закройте её в терминале или создайте новую сессию.",
                if a.name.is_empty() { &session_id } else { &a.name },
                a.pid
            )));
            return;
        }
        let exists = find_jsonl(&cfg, &session_id).is_some();
        let mut cmd = command(&cfg);
        cmd.args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ]);
        if exists {
            cmd.args(["--resume", &session_id]);
        } else {
            cmd.args(["--session-id", &session_id]);
            if !title.trim().is_empty() {
                cmd.args(["--name", title.trim()]);
            }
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
            "" => {}
            "bypassPermissions" => {
                cmd.arg("--dangerously-skip-permissions");
            }
            m => {
                cmd.args(["--permission-mode", m]);
            }
        }
        cmd.args(["--append-system-prompt", ROLE]);
        let dir = syn_courier::expand_home(&cwd);
        cmd.current_dir(if dir.is_dir() {
            dir
        } else {
            syn_courier::expand_home("~")
        });
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(TurnEvent::Error(format!("{}: {e}", cfg.program)));
                return;
            }
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
        let Some(stdout) = child.stdout.take() else {
            let _ = tx.send(TurnEvent::Error("нет stdout у claude".into()));
            return;
        };
        let stderr = child.stderr.take();
        let err_tail = Arc::new(std::sync::Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            let err_tail_c = err_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if !line.trim().is_empty() {
                        *err_tail_c.lock().unwrap() = line.chars().take(300).collect();
                    }
                }
            });
        }
        let mut lines = BufReader::new(stdout).lines();
        let mut real_sid = session_id.clone();
        let mut used_model = use_model.to_string();
        let mut voiced = false;
        let mut got_result = false;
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
                    StreamOut::Init { session_id: sid, model: m } => {
                        real_sid = sid.clone();
                        if !m.is_empty() {
                            used_model = m;
                        }
                        let _ = tx.send(TurnEvent::Started { session_id: sid });
                    }
                    StreamOut::Delta(chunk) => {
                        let _ = tx.send(TurnEvent::Delta(chunk));
                    }
                    StreamOut::Tool { name, said_voice } => {
                        if said_voice {
                            voiced = true;
                        }
                        if !name.is_empty() {
                            let _ = tx.send(TurnEvent::ToolStep(name));
                        }
                    }
                    StreamOut::Result { text: out, error } => {
                        got_result = true;
                        if error {
                            let _ = tx.send(TurnEvent::Error(out));
                        } else {
                            let _ = tx.send(TurnEvent::Done {
                                session_id: real_sid.clone(),
                                text: out,
                                voiced,
                                model: used_model.clone(),
                            });
                        }
                    }
                    StreamOut::Other => {}
                },
                Ok(None) => break,
                Err(e) => {
                    let _ = tx.send(TurnEvent::Error(format!("чтение вывода claude: {e}")));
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
                    format!("claude завершился ({status:?})")
                };
                let _ = tx.send(TurnEvent::Error(msg));
            }
        }
    });
}

pub async fn stop_external(cfg: &ClaudeConfig, id: &str) -> anyhow::Result<()> {
    let out = command(cfg).args(["stop", id]).output().await?;
    if !out.status.success() {
        anyhow::bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub async fn remove_external(cfg: &ClaudeConfig, id: &str) {
    let _ = command(cfg).args(["rm", id]).output().await;
}

pub fn list_models(cfg: &ClaudeConfig, seen: &[String]) -> Vec<ModelOption> {
    let active_model = cfg.model.trim();
    let mut items = vec![
        ("opus".to_string(), "Claude Opus".to_string()),
        ("sonnet".to_string(), "Claude Sonnet".to_string()),
        ("haiku".to_string(), "Claude Haiku".to_string()),
    ];
    for m in seen {
        if !m.is_empty() && !items.iter().any(|(id, _)| id == m) {
            items.push((m.clone(), m.clone()));
        }
    }
    if !active_model.is_empty() && !items.iter().any(|(id, _)| id == active_model) {
        items.push((active_model.to_string(), active_model.to_string()));
    }
    items
        .into_iter()
        .map(|(id, title)| ModelOption {
            active: (!active_model.is_empty() && active_model == id)
                || (active_model.is_empty() && id == "opus"),
            id,
            title,
            engine: AgentKind::Claude,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_parsing() {
        assert_eq!(
            parse_stream_line(r#"{"type":"system","subtype":"init","session_id":"abc","model":"opus"}"#),
            StreamOut::Init {
                session_id: "abc".into(),
                model: "opus".into()
            }
        );
        assert_eq!(
            parse_stream_line(r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"привет"}}}"#),
            StreamOut::Delta("привет".into())
        );
        assert_eq!(
            parse_stream_line(r#"{"type":"result","result":"Готов.","is_error":false}"#),
            StreamOut::Result {
                text: "Готов.".into(),
                error: false
            }
        );
        assert_eq!(
            parse_stream_line(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"syncourier say 'Привет'"}}]}}"#
            ),
            StreamOut::Tool {
                name: "Bash".into(),
                said_voice: true
            }
        );
        assert!(redundant_after_voice("Ответил голосом."));
        assert!(!redundant_after_voice("Файл: ~/Загрузки/отчёт.pdf"));
    }

    #[test]
    fn live_agents_parsing() {
        let j = r#"[{"pid":4889,"cwd":"/home/u/p","kind":"interactive","sessionId":"sid-1","name":"hexspire-main","status":"idle"}]"#;
        let a = parse_live_agents(j);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].session_id, "sid-1");
        assert_eq!(a[0].name, "hexspire-main");
    }
}
