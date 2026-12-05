mod convert;
mod http;
mod sse;

use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::{AppInfo, ModelKind};

use super::activity;
use super::devices;
use super::hangup;
use super::lora;
use super::manager::Manager;

static NEXT_MSG: AtomicU64 = AtomicU64::new(1);

pub fn spawn(mgr: Arc<Manager>, listen: String) {
    if listen.trim().is_empty() {
        return;
    }
    let listener = match TcpListener::bind(&listen) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("anthropic http ({listen}): {e}");
            return;
        }
    };
    tracing::info!("anthropic http: слушаю http://{listen}");
    let _ = std::thread::Builder::new().name("anthropic-http".into()).spawn(move || {
        for incoming in listener.incoming() {
            let Ok(stream) = incoming else { continue };
            let m = mgr.clone();
            let _ = std::thread::Builder::new().name("anthropic-conn".into()).spawn(move || {
                handle_conn(m, stream);
            });
        }
    });
}

fn handle_conn(mgr: Arc<Manager>, mut stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let req = match http::read_request(&mut stream) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) => {
            let _ = http::write_error(&mut stream, 400, "invalid_request_error", &e.to_string());
            return;
        }
    };

    if req.method == "OPTIONS" {
        let _ = http::write_cors_preflight(&mut stream);
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") | ("GET", "/") => {
            let _ = http::write_json(&mut stream, 200, &json!({"status": "ok"}));
        }
        ("GET", "/v1/models") => handle_models(&mgr, &mut stream),
        ("GET", p) if p.starts_with("/v1/models/") => {
            let id = p.trim_start_matches("/v1/models/");
            handle_model_one(&mgr, id, &mut stream);
        }
        ("POST", "/v1/messages") => handle_messages(&mgr, &req, &mut stream),
        ("POST", "/v1/messages/count_tokens") => handle_count_tokens(&mgr, &req, &mut stream),
        ("POST", "/api/event_logging/batch") => {
            let _ = http::write_json(&mut stream, 200, &json!({}));
        }
        _ => {
            let _ = http::write_error(&mut stream, 404, "not_found_error", &format!("unknown endpoint: {} {}", req.method, req.path));
        }
    }
}

fn resolve_llm(mgr: &Manager, requested: &str) -> Result<String, crate::Error> {
    let trimmed = requested.trim();
    if !trimmed.is_empty() {
        if let Ok(id) = mgr.resolve_id(trimmed, ModelKind::Llm) {
            return Ok(id);
        }
    }
    mgr.resolve_id("", ModelKind::Llm)
}

fn handle_models(mgr: &Manager, stream: &mut TcpStream) {
    let models: Vec<Value> = mgr
        .list()
        .into_iter()
        .filter(|m| m.kind == ModelKind::Llm)
        .map(|m| {
            json!({
                "id": m.id,
                "type": "model",
                "display_name": m.title,
                "created_at": "2026-01-01T00:00:00Z"
            })
        })
        .collect();
    let first_id = models.first().and_then(|v| v.get("id")).cloned().unwrap_or(Value::Null);
    let last_id = models.last().and_then(|v| v.get("id")).cloned().unwrap_or(Value::Null);
    let _ = http::write_json(
        stream,
        200,
        &json!({
            "data": models,
            "has_more": false,
            "first_id": first_id,
            "last_id": last_id
        }),
    );
}

fn handle_model_one(mgr: &Manager, requested: &str, stream: &mut TcpStream) {
    match resolve_llm(mgr, requested) {
        Ok(id) => {
            let title = mgr.entry(&id).map(|e| e.title).unwrap_or_else(|_| id.clone());
            let _ = http::write_json(
                stream,
                200,
                &json!({
                    "id": id,
                    "type": "model",
                    "display_name": title,
                    "created_at": "2026-01-01T00:00:00Z"
                }),
            );
        }
        Err(e) => {
            let _ = http::write_error(stream, 404, "not_found_error", &e.message);
        }
    }
}

fn handle_count_tokens(mgr: &Arc<Manager>, req: &http::HttpRequest, stream: &mut TcpStream) {
    let parsed: convert::MessagesRequest = match serde_json::from_slice(&req.body) {
        Ok(r) => r,
        Err(e) => {
            let _ = http::write_error(stream, 400, "invalid_request_error", &e.to_string());
            return;
        }
    };
    let model_id = match resolve_llm(mgr, &parsed.model) {
        Ok(id) => id,
        Err(e) => {
            let _ = http::write_error(stream, 404, "not_found_error", &e.message);
            return;
        }
    };
    let conv = convert::convert_request(&parsed, &model_id);
    let mut flat = String::new();
    for m in &conv.messages {
        flat.push_str(&m.role);
        flat.push('\n');
        flat.push_str(&m.content);
        flat.push('\n');
        for tc in &m.tool_calls {
            flat.push_str(&tc.name);
            flat.push_str(&tc.arguments);
        }
    }
    if !conv.tools.is_empty() {
        flat.push_str(&serde_json::to_string(&conv.tools).unwrap_or_default());
    }

    let count = mgr
        .model_file(&model_id)
        .and_then(|f| synaptix::facade::llm::token_spans(&f.path, &flat).ok())
        .map(|s| s.len())
        .unwrap_or_else(|| (flat.chars().count() / 4).max(1));

    let _ = http::write_json(stream, 200, &json!({"input_tokens": count}));
}

fn handle_messages(mgr: &Arc<Manager>, req: &http::HttpRequest, stream: &mut TcpStream) {
    let parsed: convert::MessagesRequest = match serde_json::from_slice(&req.body) {
        Ok(r) => r,
        Err(e) => {
            let _ = http::write_error(stream, 400, "invalid_request_error", &e.to_string());
            return;
        }
    };
    let model_id = match resolve_llm(mgr, &parsed.model) {
        Ok(id) => id,
        Err(e) => {
            let _ = http::write_error(stream, 404, "not_found_error", &e.message);
            return;
        }
    };

    let conv = convert::convert_request(&parsed, &model_id);
    let mut params = mgr.params(&model_id, &conv.params);
    for k in ["session", "stop", "prefix_messages", "thinking", "thinking_budget", "max_tokens", "temperature", "top_p", "top_k"] {
        if let Some(v) = conv.params.get(k).cloned() {
            params.set(k, Some(v));
        }
    }

    let loras = match lora::resolve(&mgr.library_paths(), &mgr.model_loras(&model_id)) {
        Ok(l) => l,
        Err(e) => {
            let _ = http::write_error(stream, 500, "api_error", &e);
            return;
        }
    };

    let app = AppInfo {
        id: "claude-code".to_string(),
        name: "Claude Code".to_string(),
        label: "anthropic-http".to_string(),
        ..Default::default()
    };
    devices::set_priority(devices::Prio::Normal);
    activity::set_requester(&app, "generate");
    let work = activity::begin(&app, "generate");

    let cancel = Arc::new(AtomicBool::new(false));
    let _watch = {
        let c = cancel.clone();
        hangup::watch(stream.as_raw_fd(), move || c.store(true, Ordering::SeqCst))
    };
    if let Some(l) = activity::current() {
        l.cancel_flag(cancel.clone());
    }

    let n = NEXT_MSG.fetch_add(1, Ordering::Relaxed);
    let msg_id = format!("msg_syn_{:012x}_{n}", activity::now_ms() as u64);
    let reply_model = if parsed.model.trim().is_empty() { model_id.clone() } else { parsed.model.clone() };

    if parsed.stream {
        let writer = match sse::SseWriter::start(stream, msg_id, reply_model) {
            Ok(w) => w,
            Err(_) => return,
        };
        let writer_cell = std::cell::RefCell::new(writer);
        let live = activity::current();
        let on_event = |ev: crate::Event| {
            if let (Some(l), crate::Event::Token { .. } | crate::Event::Thinking { .. } | crate::Event::ToolText { .. }) = (&live, &ev) {
                l.token();
            }
            if !writer_cell.borrow_mut().on_event(ev) {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let res = mgr.run(&model_id, |m| {
            m.apply_loras(&loras)?;
            m.generate(&conv.messages, &params, &conv.tools, &on_event, &cancel)
        });
        let writer = writer_cell.into_inner();
        match res {
            Ok(g) => {
                if let Some(l) = &live {
                    l.generated(&g);
                }
                let _ = writer.finish(&g);
            }
            Err(e) => {
                work.fail(&e.message);
                writer.finish_error(&e.message);
            }
        }
    } else {
        let live = activity::current();
        let on_event = |ev: crate::Event| {
            if let (Some(l), crate::Event::Token { .. } | crate::Event::Thinking { .. } | crate::Event::ToolText { .. }) = (&live, &ev) {
                l.token();
            }
        };
        let res = mgr.run(&model_id, |m| {
            m.apply_loras(&loras)?;
            m.generate(&conv.messages, &params, &conv.tools, &on_event, &cancel)
        });
        match res {
            Ok(g) => {
                if let Some(l) = &live {
                    l.generated(&g);
                }
                let body = sse::build_json_response(&msg_id, &reply_model, &g);
                let _ = http::write_json(stream, 200, &body);
            }
            Err(e) => {
                work.fail(&e.message);
                let _ = http::write_error(stream, 500, "api_error", &e.message);
            }
        }
    }
}
