use serde::Deserialize;
use syngui::prelude::*;

use crate::api;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Sessions,
    Chat,
    Usage,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineFilter {
    All,
    Claude,
    Agy,
    Local,
}

impl EngineFilter {
    pub fn matches(self, engine: &str) -> bool {
        match self {
            EngineFilter::All => true,
            EngineFilter::Claude => engine == "claude",
            EngineFilter::Agy => engine == "agy",
            EngineFilter::Local => engine == "local",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Channel {
    pub id: String,
    pub title: String,
    pub online: bool,
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ProjectPreset {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct EngineDefault {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Defaults {
    #[serde(default)]
    pub claude: EngineDefault,
    #[serde(default)]
    pub agy: EngineDefault,
    #[serde(default)]
    pub local: EngineDefault,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Session {
    pub engine: String,
    pub id: String,
    pub title: String,
    pub cwd: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub external_kind: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub thread_id: Option<i64>,
    #[serde(default)]
    pub active_step: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Session {
    pub fn key(&self) -> String {
        format!("{}:{}", self.engine, self.id)
    }

    pub fn engine_label(&self) -> &'static str {
        match self.engine.as_str() {
            "claude" => "Claude",
            "agy" => "AGY",
            _ => "Local",
        }
    }

    pub fn engine_class(&self) -> &'static str {
        match self.engine.as_str() {
            "claude" => "eng-claude",
            "agy" => "eng-agy",
            _ => "eng-local",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct State {
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub active_session: Option<String>,
    #[serde(default)]
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub bot_username: String,
    #[serde(default)]
    pub topics_enabled: bool,
    #[serde(default)]
    pub notify: String,
    #[serde(default)]
    pub projects: Vec<ProjectPreset>,
    #[serde(default)]
    pub defaults: Defaults,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ChatEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct HistoryResp {
    #[serde(default)]
    pub messages: Vec<ChatEntry>,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub active_step: Option<String>,
    #[serde(default)]
    pub partial_text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub title: String,
    pub engine: String,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ModelCatalog {
    #[serde(default)]
    pub local: Vec<ModelOption>,
    #[serde(default)]
    pub agy: Vec<ModelOption>,
    #[serde(default)]
    pub claude: Vec<ModelOption>,
}

impl ModelCatalog {
    pub fn for_engine(&self, engine: &str) -> &[ModelOption] {
        match engine {
            "claude" => &self.claude,
            "agy" => &self.agy,
            _ => &self.local,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct UsageBucket {
    pub group: String,
    pub label: String,
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LocalResourceUsage {
    #[serde(default)]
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

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct UsageReport {
    #[serde(default)]
    pub fetched_ms: u64,
    #[serde(default)]
    pub agy: Vec<UsageBucket>,
    #[serde(default)]
    pub agy_error: Option<String>,
    #[serde(default)]
    pub claude: Vec<UsageBucket>,
    #[serde(default)]
    pub claude_error: Option<String>,
    #[serde(default)]
    pub local: LocalResourceUsage,
}

#[derive(Clone, Copy)]
pub struct St {
    pub state: RwSignal<Option<State>>,
    pub usage: RwSignal<Option<UsageReport>>,
    pub models: RwSignal<Option<ModelCatalog>>,
    pub error: RwSignal<Option<String>>,
    pub tab: RwSignal<Tab>,
    pub filter: RwSignal<EngineFilter>,
    pub selected: RwSignal<Option<(String, String)>>,
    pub history: RwSignal<Option<HistoryResp>>,
    pub new_open: RwSignal<bool>,
    pub new_engine: RwSignal<String>,
    pub new_cwd: RwSignal<String>,
    pub new_model: RwSignal<String>,
    pub new_title: RwSignal<String>,
    pub model_picker_open: RwSignal<bool>,
    pub default_picker: RwSignal<Option<String>>,
    pub confirm_delete: RwSignal<Option<String>>,
    pub draft: RwSignal<String>,
    pub field_gen: RwSignal<u64>,
    pub toast: RwSignal<String>,
    pub pending: RwSignal<Option<&'static str>>,
}

impl St {
    pub fn new() -> Self {
        Self {
            state: use_signal(None),
            usage: use_signal(None),
            models: use_signal(None),
            error: use_signal(None),
            tab: use_signal(Tab::Sessions),
            filter: use_signal(EngineFilter::All),
            selected: use_signal(None),
            history: use_signal(None),
            new_open: use_signal(false),
            new_engine: use_signal("claude".into()),
            new_cwd: use_signal("~".into()),
            new_model: use_signal(String::new()),
            new_title: use_signal(String::new()),
            model_picker_open: use_signal(false),
            default_picker: use_signal(None),
            confirm_delete: use_signal(None),
            draft: use_signal(String::new()),
            field_gen: use_signal(0),
            toast: use_signal(String::new()),
            pending: use_signal(None),
        }
    }

    pub fn refresh_state(self) {
        api::get_state(move |r| match r {
            Ok(s) => {
                self.error.set(None);
                if self.selected.get_untracked().is_none() {
                    if let Some(ak) = &s.active_session {
                        if let Some((e, id)) = ak.split_once(':') {
                            self.selected.set(Some((e.to_string(), id.to_string())));
                        }
                    } else if let Some(first) = s.sessions.first() {
                        self.selected.set(Some((first.engine.clone(), first.id.clone())));
                    }
                }
                if self.state.get_untracked().as_ref() != Some(&s) {
                    self.state.set(Some(s));
                }
            }
            Err(e) => self.error.set(Some(e)),
        });
    }

    pub fn refresh_history(self) {
        let Some((engine, id)) = self.selected.get_untracked() else {
            return;
        };
        api::get_history(&engine, &id, move |r| {
            if let Ok(h) = r {
                if self.history.get_untracked().as_ref() != Some(&h) {
                    self.history.set(Some(h));
                }
            }
        });
    }

    pub fn refresh_usage(self, force: bool) {
        api::get_usage(force, move |r| match r {
            Ok(u) => {
                self.usage.set(Some(u));
                if force {
                    api::haptic_ok();
                    self.flash("Лимиты обновлены");
                }
            }
            Err(e) => {
                if force {
                    api::haptic_err();
                    self.flash(&format!("Ошибка: {e}"));
                }
            }
        });
    }

    pub fn refresh_models(self) {
        api::get_models(move |r| {
            if let Ok(m) = r {
                self.models.set(Some(m));
            }
        });
    }

    pub fn open_chat(self, engine: String, id: String) {
        api::haptic_select();
        self.selected.set(Some((engine, id)));
        self.history.set(None);
        self.model_picker_open.set(false);
        self.tab.set(Tab::Chat);
        self.refresh_history();
    }

    pub fn open_topic(self, thread_id: i64) {
        let Some(s) = self.state.get_untracked() else {
            return;
        };
        let bot = s.bot_username.trim().trim_start_matches('@');
        if bot.is_empty() || thread_id <= 0 {
            return;
        }
        api::haptic_tap();
        api::open_telegram_link(&format!("https://t.me/{bot}/{thread_id}"));
    }

    pub fn act(self, key: &'static str, path: &'static str, body: serde_json::Value, done: String) {
        if self.pending.get_untracked().is_some() {
            return;
        }
        self.pending.set(Some(key));
        api::haptic_tap();
        api::post(path, body, move |r| {
            self.pending.set(None);
            match r {
                Ok(()) => {
                    api::haptic_ok();
                    self.flash(&done);
                }
                Err(e) => {
                    api::haptic_err();
                    self.flash(&format!("Ошибка: {e}"));
                }
            }
            self.refresh_state();
            if self.tab.get_untracked() == Tab::Chat {
                self.refresh_history();
            }
        });
    }

    pub fn create_session(self) {
        if self.pending.get_untracked().is_some() {
            return;
        }
        let engine = self.new_engine.get_untracked();
        let cwd = self.new_cwd.get_untracked();
        let model = self.new_model.get_untracked();
        let title = self.new_title.get_untracked();
        self.pending.set(Some("create"));
        api::haptic_tap();
        api::post_json::<Session>(
            "session/create",
            serde_json::json!({
                "engine": engine,
                "cwd": cwd,
                "model": model,
                "title": title,
            }),
            move |r| {
                self.pending.set(None);
                match r {
                    Ok(s) => {
                        api::haptic_ok();
                        self.new_open.set(false);
                        self.new_title.set(String::new());
                        self.new_model.set(String::new());
                        self.flash(&format!("Создана: {}", s.title));
                        self.refresh_state();
                        self.open_chat(s.engine, s.id);
                    }
                    Err(e) => {
                        api::haptic_err();
                        self.flash(&format!("Ошибка: {e}"));
                    }
                }
            },
        );
    }

    pub fn send_chat(self) {
        let text = self.draft.get_untracked().trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some((engine, id)) = self.selected.get_untracked() else {
            self.flash("Сначала выберите сессию");
            return;
        };
        self.draft.set(String::new());
        self.field_gen.update(|g| *g += 1);
        self.act(
            "send",
            "session/send",
            serde_json::json!({ "engine": engine, "id": id, "text": text }),
            "Отправлено".into(),
        );
    }

    pub fn flash(self, text: &str) {
        self.toast.set(text.to_string());
        let t = text.to_string();
        api::after_ms(2600, move || {
            if self.toast.get_untracked() == t {
                self.toast.set(String::new());
            }
        });
    }
}
