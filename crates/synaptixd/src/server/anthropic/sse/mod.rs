use std::net::TcpStream;

use serde_json::{json, Value};

use crate::{Event, Generated};

use super::http;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveBlock {
    None,
    Thinking,
    Text,
}

pub struct SseWriter<'a> {
    stream: &'a mut TcpStream,
    msg_id: String,
    model: String,
    block_index: usize,
    active: ActiveBlock,
    failed: bool,
}

impl<'a> SseWriter<'a> {
    pub fn start(stream: &'a mut TcpStream, msg_id: String, model: String) -> std::io::Result<Self> {
        http::write_sse_headers(stream)?;
        http::write_sse_event(
            stream,
            "message_start",
            &json!({
                "type": "message_start",
                "message": {
                    "id": msg_id,
                    "type": "message",
                    "role": "assistant",
                    "content": [],
                    "model": model,
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": {
                        "input_tokens": 0,
                        "output_tokens": 0,
                        "cache_creation_input_tokens": 0,
                        "cache_read_input_tokens": 0
                    }
                }
            }),
        )?;
        Ok(Self { stream, msg_id, model, block_index: 0, active: ActiveBlock::None, failed: false })
    }

    pub fn on_event(&mut self, ev: Event) -> bool {
        if self.failed {
            return false;
        }
        let res = match ev {
            Event::Thinking { text } if !text.is_empty() => self.emit_thinking(&text),
            Event::Token { text } if !text.is_empty() => self.emit_text(&text),
            _ => Ok(()),
        };
        if res.is_err() {
            self.failed = true;
            return false;
        }
        true
    }

    fn emit_thinking(&mut self, delta: &str) -> std::io::Result<()> {
        if self.active != ActiveBlock::Thinking {
            self.close_active()?;
            http::write_sse_event(
                self.stream,
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": self.block_index,
                    "content_block": {
                        "type": "thinking",
                        "thinking": ""
                    }
                }),
            )?;
            self.active = ActiveBlock::Thinking;
        }
        http::write_sse_event(
            self.stream,
            "content_block_delta",
            &json!({
                "type": "content_block_delta",
                "index": self.block_index,
                "delta": {
                    "type": "thinking_delta",
                    "thinking": delta
                }
            }),
        )
    }

    fn emit_text(&mut self, delta: &str) -> std::io::Result<()> {
        if self.active != ActiveBlock::Text {
            self.close_active()?;
            http::write_sse_event(
                self.stream,
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": self.block_index,
                    "content_block": {
                        "type": "text",
                        "text": ""
                    }
                }),
            )?;
            self.active = ActiveBlock::Text;
        }
        http::write_sse_event(
            self.stream,
            "content_block_delta",
            &json!({
                "type": "content_block_delta",
                "index": self.block_index,
                "delta": {
                    "type": "text_delta",
                    "text": delta
                }
            }),
        )
    }

    fn close_active(&mut self) -> std::io::Result<()> {
        if self.active != ActiveBlock::None {
            http::write_sse_event(
                self.stream,
                "content_block_stop",
                &json!({
                    "type": "content_block_stop",
                    "index": self.block_index
                }),
            )?;
            self.block_index += 1;
            self.active = ActiveBlock::None;
        }
        Ok(())
    }

    pub fn finish(mut self, g: &Generated) -> std::io::Result<()> {
        if self.failed {
            return Ok(());
        }
        self.close_active()?;
        for (i, tc) in g.tool_calls.iter().enumerate() {
            let id = format!("toolu_{}_{i}", self.msg_id.trim_start_matches("msg_"));
            let args = normalize_tool_json(&tc.arguments);
            http::write_sse_event(
                self.stream,
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": self.block_index,
                    "content_block": {
                        "type": "tool_use",
                        "id": id,
                        "name": tc.name,
                        "input": {}
                    }
                }),
            )?;
            http::write_sse_event(
                self.stream,
                "content_block_delta",
                &json!({
                    "type": "content_block_delta",
                    "index": self.block_index,
                    "delta": {
                        "type": "input_json_delta",
                        "partial_json": args
                    }
                }),
            )?;
            http::write_sse_event(
                self.stream,
                "content_block_stop",
                &json!({
                    "type": "content_block_stop",
                    "index": self.block_index
                }),
            )?;
            self.block_index += 1;
        }
        let stop_reason = map_stop_reason(g);
        let _ = &self.model;
        http::write_sse_event(
            self.stream,
            "message_delta",
            &json!({
                "type": "message_delta",
                "delta": {
                    "stop_reason": stop_reason,
                    "stop_sequence": null
                },
                "usage": {
                    "input_tokens": g.prompt_tokens,
                    "output_tokens": g.tokens,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": g.cached_tokens
                }
            }),
        )?;
        http::write_sse_event(self.stream, "message_stop", &json!({"type": "message_stop"}))
    }

    pub fn finish_error(mut self, msg: &str) {
        if self.failed {
            return;
        }
        let _ = self.close_active();
        let _ = http::write_sse_event(
            self.stream,
            "error",
            &json!({
                "type": "error",
                "error": {
                    "type": "api_error",
                    "message": msg
                }
            }),
        );
    }
}

pub fn build_json_response(msg_id: &str, model: &str, g: &Generated) -> Value {
    let mut content = Vec::new();
    if !g.thinking.is_empty() {
        content.push(json!({
            "type": "thinking",
            "thinking": g.thinking
        }));
    }
    if !g.text.is_empty() || (g.tool_calls.is_empty() && g.thinking.is_empty()) {
        content.push(json!({
            "type": "text",
            "text": g.text
        }));
    }
    for (i, tc) in g.tool_calls.iter().enumerate() {
        let id = format!("toolu_{}_{i}", msg_id.trim_start_matches("msg_"));
        let input: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
        content.push(json!({
            "type": "tool_use",
            "id": id,
            "name": tc.name,
            "input": input
        }));
    }
    json!({
        "id": msg_id,
        "type": "message",
        "role": "assistant",
        "content": content,
        "model": model,
        "stop_reason": map_stop_reason(g),
        "stop_sequence": null,
        "usage": {
            "input_tokens": g.prompt_tokens,
            "output_tokens": g.tokens,
            "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": g.cached_tokens
        }
    })
}

fn map_stop_reason(g: &Generated) -> &'static str {
    if !g.tool_calls.is_empty() {
        "tool_use"
    } else if g.finish_reason == "length" {
        "max_tokens"
    } else if g.finish_reason == "stop" {
        "stop_sequence"
    } else {
        "end_turn"
    }
}

fn normalize_tool_json(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string()),
        Err(_) => "{}".to_string(),
    }
}
