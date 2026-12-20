use serde::{Deserialize, Serialize};

use crate::config::{AgentKind, NotifyMode};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionKey {
    pub engine: AgentKind,
    pub id: String,
}

impl SessionKey {
    pub fn new(engine: AgentKind, id: impl Into<String>) -> Self {
        Self {
            engine,
            id: id.into(),
        }
    }

    pub fn encode(&self) -> String {
        format!("{}:{}", self.engine.id(), self.id)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let (eng, id) = s.split_once(':')?;
        let engine = AgentKind::parse(eng)?;
        if id.trim().is_empty() {
            return None;
        }
        Some(Self {
            engine,
            id: id.trim().to_string(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    #[default]
    Idle,
    Busy,
    LiveExternal,
    Stopped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionInfo {
    pub engine: AgentKind,
    pub id: String,
    pub title: String,
    pub cwd: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub state: SessionState,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SessionInfo {
    pub fn key(&self) -> String {
        SessionKey::new(self.engine, self.id.clone()).encode()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChatEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub title: String,
    pub engine: AgentKind,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsageBucket {
    pub group: String,
    pub label: String,
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LocalResourceUsage {
    pub available: bool,
    #[serde(default)]
    pub loaded_models: Vec<String>,
    #[serde(default)]
    pub vram_used_bytes: u64,
    #[serde(default)]
    pub ram_used_bytes: u64,
    #[serde(default)]
    pub ram_total_bytes: u64,
    #[serde(default)]
    pub kv_sessions: u32,
    #[serde(default)]
    pub kv_tokens: u32,
    #[serde(default)]
    pub kv_capacity: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsageReport {
    pub fetched_ms: u64,
    #[serde(default)]
    pub agy: Vec<UsageBucket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy_error: Option<String>,
    #[serde(default)]
    pub claude: Vec<UsageBucket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_error: Option<String>,
    #[serde(default)]
    pub local: LocalResourceUsage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelState {
    #[default]
    Off,
    Unlinked,
    Linking,
    Connecting,
    Online,
    Error,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChannelStatus {
    pub id: String,
    pub title: String,
    pub state: ChannelState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Recent {
    pub dir: String,
    pub text: String,
    pub at: u64,
    #[serde(default)]
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<AgentKind>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Status {
    pub channels: Vec<ChannelStatus>,
    #[serde(default)]
    pub active: String,
    pub notify: NotifyMode,
    #[serde(default)]
    pub sessions: Vec<SessionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageReport>,
    #[serde(default)]
    pub telegram_topics_enabled: bool,
    #[serde(default)]
    pub telegram_bot_username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_url: Option<String>,
    #[serde(default)]
    pub recent: Vec<Recent>,
}

impl Status {
    pub fn channel(&self, id: &str) -> Option<&ChannelStatus> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn any_busy(&self) -> bool {
        self.sessions.iter().any(|s| s.state == SessionState::Busy)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    Sessions,
    Usage {
        #[serde(default)]
        force: bool,
    },
    Models {
        #[serde(default)]
        engine: Option<AgentKind>,
    },
    CreateSession {
        engine: AgentKind,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        model: String,
        #[serde(default)]
        effort: String,
        #[serde(default)]
        title: String,
    },
    SendTo {
        engine: AgentKind,
        id: String,
        text: String,
    },
    StopSession {
        engine: AgentKind,
        id: String,
    },
    DeleteSession {
        engine: AgentKind,
        id: String,
    },
    SetSessionModel {
        engine: AgentKind,
        id: String,
        model: String,
        #[serde(default)]
        effort: String,
    },
    SetDefaultModel {
        engine: AgentKind,
        model: String,
        #[serde(default)]
        effort: String,
    },
    SelectSession {
        engine: AgentKind,
        id: String,
    },
    History {
        engine: AgentKind,
        id: String,
        #[serde(default = "default_history_limit")]
        limit: usize,
    },
    Link {
        channel: String,
    },
    Unlink {
        channel: String,
    },
    Notify {
        #[serde(default)]
        title: String,
        body: String,
        #[serde(default)]
        source: String,
    },
    Hook {
        event: serde_json::Value,
    },
    SendFile {
        path: String,
        #[serde(default)]
        caption: String,
        #[serde(default)]
        voice: bool,
        #[serde(default)]
        file: bool,
    },
    Say {
        text: String,
    },
    Ask {
        text: String,
    },
    SetToken {
        channel: String,
        token: String,
    },
    Reload,
}

fn default_history_limit() -> usize {
    40
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<SessionInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ModelOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<ChatEntry>>,
}
