pub mod client;
pub mod config;
pub mod protocol;
pub mod relay;

pub use client::{models, request, sessions, status, usage};
pub use config::{
    config_dir, config_path, data_dir, default_projects, expand_home, home, session_allowed,
    short_path, socket_path, AgentKind, AgyConfig, ClaudeConfig, ClaudeEvents, Config, Delivery,
    LocalConfig, NotifyConfig, NotifyMode, PanelConfig, ProjectPreset, TelegramConfig,
    WhatsappConfig,
};
pub use protocol::{
    ChannelState, ChannelStatus, ChatEntry, LocalResourceUsage, ModelOption, Recent, Request,
    Response, SessionInfo, SessionKey, SessionState, Status, UsageBucket, UsageReport,
};
pub use relay::{PeerInfo, PeerRole, RelayFrame, DEFAULT_RELAY_PORT, RELAY_PROTOCOL_VERSION};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_round_trip() {
        let r = Request::Notify {
            title: "Claude".into(),
            body: "готово".into(),
            source: "claude".into(),
        };
        let j = serde_json::to_string(&r).unwrap();
        assert!(j.contains("\"cmd\":\"notify\""));
        assert_eq!(serde_json::from_str::<Request>(&j).unwrap(), r);
        let j = r#"{"cmd":"notify","body":"x"}"#;
        assert_eq!(
            serde_json::from_str::<Request>(j).unwrap(),
            Request::Notify {
                title: String::new(),
                body: "x".into(),
                source: String::new(),
            }
        );
        let key = SessionKey::new(AgentKind::Agy, "abc-123");
        assert_eq!(key.encode(), "agy:abc-123");
        assert_eq!(SessionKey::parse("agy:abc-123"), Some(key));
    }

    #[test]
    fn session_masks() {
        let p = vec!["hexspire-b0".to_string(), "synshell-*".to_string()];
        assert!(session_allowed("hexspire-b0", &p));
        assert!(!session_allowed("hexspire-ed", &p));
        assert!(session_allowed("synshell-06", &p));
        assert!(session_allowed("любой", &[]));
        assert!(session_allowed("a-x-b", &["a-*-b".to_string()]));
        let q = vec!["!hexspire-*".to_string(), "hexspire-b0".to_string()];
        assert!(session_allowed("hexspire-b0", &q));
        assert!(!session_allowed("hexspire-ed", &q));
        assert!(session_allowed("synshell-06", &q));
        assert!(!session_allowed(
            "hexspire-8f",
            &["!hexspire-*, hexspire-b0".to_string()]
        ));
    }

    #[test]
    fn legacy_config_compat() {
        let old = r#"
delivery = "last"

[claude]
enabled = true
backend = "claude"
name = "courier"
cwd = "~"
model = "opus"
local_model = "qwen3-30b"
permission_mode = "bypassPermissions"
program = "claude"
config_dir = "~/.claude"

[notify]
mode = "away"
"#;
        let c: Config = toml::from_str(old).unwrap();
        assert_eq!(c.notify.mode, NotifyMode::Away);
        assert_eq!(c.claude.model, "opus");
        assert_eq!(c.claude.local_model, "qwen3-30b");
        assert!(c.local.enabled);
        assert!(c.agy.enabled);
        assert!(c.claude.enabled);
        assert!(c.telegram.use_topics);
        assert!(c.telegram.stream_drafts);
    }
}
