use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{Media, MediaKind, Message, Params, ToolCall};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

pub struct TempFiles(Vec<PathBuf>);

impl TempFiles {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    fn save_image(&mut self, media_type: &str, b64: &str) -> Option<String> {
        let bytes = decode_base64(b64)?;
        let ext = match media_type {
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        };
        let n = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("synaptixd_anthropic_{}_{n}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).ok()?;
        let s = path.to_string_lossy().into_owned();
        self.0.push(path);
        Some(s)
    }
}

impl Drop for TempFiles {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[derive(Deserialize)]
pub struct MessagesRequest {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub messages: Vec<AnthropicMessage>,
    #[serde(default)]
    pub system: Option<Value>,
    #[serde(default)]
    pub max_tokens: Option<usize>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub top_k: Option<u32>,
    #[serde(default)]
    pub stop_sequences: Vec<String>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub tools: Vec<Value>,
    #[serde(default)]
    pub tool_choice: Option<Value>,
    #[serde(default)]
    pub thinking: Option<ThinkingConfig>,
    #[serde(default)]
    pub metadata: Option<Metadata>,
}

#[derive(Deserialize)]
pub struct ThinkingConfig {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub budget_tokens: Option<i64>,
}

#[derive(Deserialize)]
pub struct Metadata {
    #[serde(default)]
    pub user_id: Option<String>,
}

#[derive(Deserialize)]
pub struct AnthropicMessage {
    pub role: String,
    pub content: Value,
}

pub struct ConvertedRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<Value>,
    pub params: Params,
    pub _temps: TempFiles,
}

pub fn convert_request(req: &MessagesRequest, model_id: &str) -> ConvertedRequest {
    let mut temps = TempFiles::new();
    let mut messages = Vec::new();
    let mut tool_names: HashMap<String, String> = HashMap::new();

    let system_text = extract_system(req.system.as_ref());
    let has_system = !system_text.is_empty();
    if has_system {
        messages.push(Message::system(system_text.clone()));
    }

    for msg in &req.messages {
        match msg.role.as_str() {
            "assistant" => convert_assistant(&msg.content, &mut messages, &mut tool_names),
            "user" => convert_user(&msg.content, &mut messages, &tool_names, &mut temps),
            "system" => {
                let t = extract_plain_text(&msg.content);
                if !t.is_empty() {
                    messages.push(Message::system(t));
                }
            }
            _ => {
                let t = extract_plain_text(&msg.content);
                if !t.is_empty() {
                    messages.push(Message::user(t));
                }
            }
        }
    }

    let mut tools = convert_tools(&req.tools);
    if let Some(choice) = &req.tool_choice {
        match choice.get("type").and_then(Value::as_str) {
            Some("none") => tools.clear(),
            Some("tool") => {
                if let Some(wanted) = choice.get("name").and_then(Value::as_str) {
                    tools.retain(|t| t.pointer("/function/name").and_then(Value::as_str) == Some(wanted));
                }
            }
            _ => {}
        }
    }

    let mut params = Params::new();
    if let Some(mt) = req.max_tokens {
        if mt > 0 {
            params.set("max_tokens", Some((mt as i64).into()));
        }
    }
    if let Some(t) = req.temperature {
        params.set("temperature", Some(t.into()));
    }
    if let Some(p) = req.top_p {
        params.set("top_p", Some(p.into()));
    }
    if let Some(k) = req.top_k {
        params.set("top_k", Some((k as i64).into()));
    }
    if !req.stop_sequences.is_empty() {
        params.set("stop", Some(req.stop_sequences.join("\u{1f}").into()));
    }
    if let Some(th) = &req.thinking {
        match th.kind.as_str() {
            "disabled" => {
                params.set("thinking", Some(false.into()));
            }
            "enabled" | "adaptive" => {
                params.set("thinking", Some(true.into()));
                if let Some(b) = th.budget_tokens {
                    if b > 0 {
                        params.set("thinking_budget", Some(b.into()));
                    }
                }
            }
            _ => {}
        }
    }

    let session_key = compute_session_key(model_id, req.metadata.as_ref().and_then(|m| m.user_id.as_deref()), &system_text, &tools);
    params.set("session", Some(session_key.into()));
    if has_system {
        params.set("prefix_messages", Some(1i64.into()));
    }

    ConvertedRequest { messages, tools, params, _temps: temps }
}

pub fn extract_system(sys: Option<&Value>) -> String {
    let Some(v) = sys else { return String::new() };
    match v {
        Value::String(s) => s.clone(),
        Value::Array(arr) => {
            let mut parts = Vec::new();
            for item in arr {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    if !t.is_empty() {
                        parts.push(t);
                    }
                }
            }
            parts.join("\n\n")
        }
        _ => String::new(),
    }
}

fn extract_plain_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(arr) => {
            let mut out = Vec::new();
            for item in arr {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    out.push(t);
                }
            }
            out.join("\n")
        }
        _ => String::new(),
    }
}

fn convert_assistant(content: &Value, out: &mut Vec<Message>, tool_names: &mut HashMap<String, String>) {
    match content {
        Value::String(s) => out.push(Message::assistant(s.clone())),
        Value::Array(blocks) => {
            let mut text_parts = Vec::new();
            let mut thinking_parts = Vec::new();
            let mut calls = Vec::new();
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                text_parts.push(t);
                            }
                        }
                    }
                    Some("thinking") => {
                        if let Some(t) = b.get("thinking").and_then(Value::as_str) {
                            if !t.is_empty() {
                                thinking_parts.push(t);
                            }
                        }
                    }
                    Some("tool_use") => {
                        let name = b.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                        if let Some(id) = b.get("id").and_then(Value::as_str) {
                            tool_names.insert(id.to_string(), name.clone());
                        }
                        let input = b.get("input").cloned().unwrap_or_else(|| json!({}));
                        let arguments = serde_json::to_string(&input).unwrap_or_else(|_| "{}".to_string());
                        calls.push(ToolCall { name, arguments });
                    }
                    _ => {}
                }
            }
            let reasoning = if thinking_parts.is_empty() { None } else { Some(thinking_parts.join("\n")) };
            out.push(Message {
                role: "assistant".to_string(),
                content: text_parts.join("\n"),
                name: None,
                reasoning,
                tool_calls: calls,
                media: Vec::new(),
            });
        }
        _ => out.push(Message::assistant(String::new())),
    }
}

fn convert_user(content: &Value, out: &mut Vec<Message>, tool_names: &HashMap<String, String>, temps: &mut TempFiles) {
    match content {
        Value::String(s) => out.push(Message::user(s.clone())),
        Value::Array(blocks) => {
            let mut user_text = Vec::new();
            let mut user_media = Vec::new();

            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("tool_result") => {
                        let id = b.get("tool_use_id").and_then(Value::as_str).unwrap_or_default();
                        let name = tool_names.get(id).cloned().unwrap_or_else(|| "tool".to_string());
                        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        let (mut text, media) = extract_tool_result_content(b.get("content"), temps);
                        if is_error && !text.starts_with("[error]") {
                            text = format!("[error]\n{text}");
                        }
                        out.push(Message {
                            role: "tool".to_string(),
                            content: text,
                            name: Some(name),
                            reasoning: None,
                            tool_calls: Vec::new(),
                            media,
                        });
                    }
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                user_text.push(t.to_string());
                            }
                        }
                    }
                    Some("image") => {
                        if let Some(m) = extract_image(b, temps) {
                            user_media.push(m);
                        }
                    }
                    _ => {}
                }
            }

            if !user_text.is_empty() || !user_media.is_empty() {
                out.push(Message {
                    role: "user".to_string(),
                    content: user_text.join("\n"),
                    name: None,
                    reasoning: None,
                    tool_calls: Vec::new(),
                    media: user_media,
                });
            }
        }
        _ => out.push(Message::user(String::new())),
    }
}

fn extract_tool_result_content(content: Option<&Value>, temps: &mut TempFiles) -> (String, Vec<Media>) {
    let Some(c) = content else { return (String::new(), Vec::new()) };
    match c {
        Value::String(s) => (s.clone(), Vec::new()),
        Value::Array(arr) => {
            let mut texts = Vec::new();
            let mut media = Vec::new();
            for item in arr {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = item.get("text").and_then(Value::as_str) {
                            texts.push(t.to_string());
                        }
                    }
                    Some("image") => {
                        if let Some(m) = extract_image(item, temps) {
                            media.push(m);
                        }
                    }
                    _ => {}
                }
            }
            (texts.join("\n"), media)
        }
        other => (other.to_string(), Vec::new()),
    }
}

fn extract_image(block: &Value, temps: &mut TempFiles) -> Option<Media> {
    let source = block.get("source")?;
    if source.get("type").and_then(Value::as_str) != Some("base64") {
        return None;
    }
    let media_type = source.get("media_type").and_then(Value::as_str).unwrap_or("image/png");
    let data = source.get("data").and_then(Value::as_str)?;
    let path = temps.save_image(media_type, data)?;
    Some(Media { kind: MediaKind::Image, path })
}

fn convert_tools(tools: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for t in tools {
        let Some(name) = t.get("name").and_then(Value::as_str) else { continue };
        let Some(input_schema) = t.get("input_schema") else { continue };
        let description = t.get("description").and_then(Value::as_str).unwrap_or("");
        out.push(json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": input_schema,
            }
        }));
    }
    out
}

fn compute_session_key(model_id: &str, user_id: Option<&str>, system_text: &str, tools: &[Value]) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    model_id.hash(&mut h);
    user_id.unwrap_or("").hash(&mut h);
    system_text.hash(&mut h);
    tools.len().hash(&mut h);
    if let Some(first) = tools.first().and_then(|t| t.pointer("/function/name")).and_then(Value::as_str) {
        first.hash(&mut h);
    }
    format!("claude:{:016x}", h.finish())
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits) - 1;
        }
    }
    Some(out)
}
