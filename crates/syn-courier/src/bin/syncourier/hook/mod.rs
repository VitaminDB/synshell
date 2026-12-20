use std::sync::Arc;

use syn_courier::{AgentKind, SessionKey};

use crate::hub::Hub;

pub async fn handle(hub: Arc<Hub>, ev: serde_json::Value) {
    let get = |k: &str| ev.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let session = get("session_id");
    if !session.is_empty() && hub.agents.is_own_turn(&session) {
        return;
    }
    let event = get("hook_event_name");
    if event == "Stop" && turn_used_courier(&get("transcript_path")) {
        return;
    }
    let body = match event.as_str() {
        "Stop" => {
            let last = if ev.get("last_assistant_message").and_then(|v| v.as_str()).is_some() {
                get("last_assistant_message")
            } else {
                last_assistant_text(&get("transcript_path"))
            };
            let t = if last.trim().is_empty() {
                "Готово.".to_string()
            } else {
                last
            };
            format!("✅ {}", t.trim())
        }
        "Notification" => {
            let m = get("message");
            if m.trim().is_empty() || m.contains("waiting for your input") {
                return;
            }
            format!("❓ {m}")
        }
        _ => return,
    };
    let claude_cfg = hub.config().claude;
    let name = session_name(&claude_cfg, &session).await.unwrap_or_else(|| {
        std::path::Path::new(&get("cwd"))
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Claude".into())
    });
    if !syn_courier::session_allowed(&name, &hub.config().notify.claude_sessions) {
        return;
    }
    let key = (!session.is_empty()).then(|| SessionKey::new(AgentKind::Claude, session));
    hub.notify_with_session(&name, &body, "claude", "", key).await;
}

pub fn turn_used_courier(path: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("assistant") => {
                let used = v.pointer("/message/content").and_then(|c| c.as_array()).is_some_and(|parts| {
                    parts.iter().any(|p| {
                        p.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                            && p.pointer("/input/command").and_then(|c| c.as_str()).is_some_and(|c| {
                                ["syncourier notify", "syncourier send", "syncourier say"]
                                    .iter()
                                    .any(|k| c.contains(k))
                            })
                    })
                });
                if used {
                    return true;
                }
            }
            Some("user") => {
                let content = v.pointer("/message/content");
                let is_tool_result = content
                    .and_then(|c| c.as_array())
                    .is_some_and(|a| a.iter().any(|p| p.get("type").and_then(|t| t.as_str()) == Some("tool_result")));
                if !is_tool_result {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

async fn session_name(cfg: &syn_courier::ClaudeConfig, id: &str) -> Option<String> {
    let live = crate::agents::claude::live_agents(cfg).await;
    live.into_iter()
        .find(|a| a.session_id == id)
        .map(|a| a.name)
        .filter(|n| !n.is_empty())
}

pub fn last_assistant_text(path: &str) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
            continue;
        }
        let Some(parts) = v.pointer("/message/content").and_then(|c| c.as_array()) else {
            continue;
        };
        let t: Vec<&str> = parts
            .iter()
            .filter(|p| p.get("type").and_then(|x| x.as_str()) == Some("text"))
            .filter_map(|p| p.get("text")?.as_str())
            .collect();
        if !t.is_empty() {
            return t.join("\n");
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn turn_dedup() {
        let p = std::env::temp_dir().join(format!("courier-turn-{}.jsonl", std::process::id()));
        let notify = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"syncourier notify --title x 'готово'"}}]}}"#;
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"rc=0"}]}}"#;
        let prompt = r#"{"type":"user","message":{"content":"сделай"}}"#;
        let text = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Сделано."}]}}"#;
        std::fs::write(&p, [prompt, notify, result, text].join("\n")).unwrap();
        assert!(super::turn_used_courier(p.to_str().unwrap()));
        std::fs::write(&p, [notify, result, prompt, text].join("\n")).unwrap();
        assert!(!super::turn_used_courier(p.to_str().unwrap()));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn transcript_tail() {
        let p = std::env::temp_dir().join(format!("courier-tr-{}.jsonl", std::process::id()));
        std::fs::write(
            &p,
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"раньше\"}]}}\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\"}]}}\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"итог\"}]}}\n{\"type\":\"user\"}\n",
        )
        .unwrap();
        assert_eq!(super::last_assistant_text(p.to_str().unwrap()), "итог");
        let _ = std::fs::remove_file(p);
    }
}
