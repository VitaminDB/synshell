pub mod asr;
pub mod dj;
pub mod generate;
pub mod recognize;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use synaptixd::{Client, LoadState, ModelKind};
use syngui::async_runtime::run_on_main_thread;

use crate::state::St;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelOption {
    pub id: String,
    pub title: String,
    pub loaded: bool,
    pub arch: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelsCatalog {
    pub music: Vec<ModelOption>,
    pub llm: Vec<ModelOption>,
    pub recognition: Vec<ModelOption>,
    pub asr: Vec<ModelOption>,
    pub llm_reasoning_levels: Vec<String>,
    pub llm_reasoning_default: Option<String>,
    pub online: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecognizedStyle {
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub subgenre: String,
    #[serde(default)]
    pub bpm: Option<u32>,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub mood: String,
    #[serde(default)]
    pub energy: String,
    #[serde(default)]
    pub vocals: String,
    #[serde(default)]
    pub vocal_gender: String,
    #[serde(default)]
    pub vocal_timbre: String,
    #[serde(default)]
    pub vocal_technique: String,
    #[serde(default)]
    pub voice_description: String,
    #[serde(default)]
    pub production: String,
    #[serde(default)]
    pub instruments: Vec<String>,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub style_tags: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub extracted_lyrics: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SongPlan {
    #[serde(default)]
    pub session_name: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub mood: String,
    #[serde(default)]
    pub bpm: Option<u32>,
    pub style_prompt: String,
    #[serde(default)]
    pub lyrics: String,
    #[serde(default)]
    pub duration_sec: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    pub id: u64,
    pub role: ChatRole,
    pub text: String,
    pub attachment: Option<PathBuf>,
    pub recognized: Option<RecognizedStyle>,
    pub track_path: Option<PathBuf>,
    pub track_title: Option<String>,
    pub track_genre: Option<String>,
    pub lyrics_preview: Option<String>,
}

static MSG_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl ChatMessage {
    fn next_id() -> u64 {
        MSG_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub fn welcome() -> Self {
        Self {
            id: Self::next_id(),
            role: ChatRole::Assistant,
            text: "Я встроенный ИИ-диджей плеера «Музыка». Прикрепи аудиофайл, чтобы узнать жанр или сгенерировать серию треков в том же стиле, либо напиши: «играй русский синтвейв», «сгенери грустный инди-рок» или «скачай такой-то трек».".into(),
            attachment: None,
            recognized: None,
            track_path: None,
            track_title: None,
            track_genre: None,
            lyrics_preview: None,
        }
    }

    pub fn user(text: impl Into<String>, attachment: Option<PathBuf>) -> Self {
        Self {
            id: Self::next_id(),
            role: ChatRole::User,
            text: text.into(),
            attachment,
            recognized: None,
            track_path: None,
            track_title: None,
            track_genre: None,
            lyrics_preview: None,
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            id: Self::next_id(),
            role: ChatRole::Assistant,
            text: text.into(),
            attachment: None,
            recognized: None,
            track_path: None,
            track_title: None,
            track_genre: None,
            lyrics_preview: None,
        }
    }

    pub fn with_recognition(text: impl Into<String>, path: PathBuf, rec: RecognizedStyle) -> Self {
        Self {
            id: Self::next_id(),
            role: ChatRole::Assistant,
            text: text.into(),
            attachment: Some(path),
            recognized: Some(rec),
            track_path: None,
            track_title: None,
            track_genre: None,
            lyrics_preview: None,
        }
    }

    pub fn with_track(
        text: impl Into<String>,
        path: PathBuf,
        title: String,
        genre: Option<String>,
        lyrics: Option<String>,
    ) -> Self {
        Self {
            id: Self::next_id(),
            role: ChatRole::Assistant,
            text: text.into(),
            attachment: None,
            recognized: None,
            track_path: Some(path),
            track_title: Some(title),
            track_genre: genre,
            lyrics_preview: lyrics,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AiJobState {
    Idle,
    Working {
        stage: String,
        step: usize,
        total: usize,
        background: bool,
    },
}

impl AiJobState {
    pub fn is_foreground_busy(&self) -> bool {
        matches!(self, AiJobState::Working { background: false, .. })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReferenceMode {
    #[default]
    StyleOnly,
    InspiredByLyrics,
    Remix,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadioSession {
    pub active: bool,
    pub session_id: Option<String>,
    pub session_name: String,
    pub style_request: String,
    pub reference_path: Option<PathBuf>,
    pub recognized: Option<RecognizedStyle>,
    pub generated_count: u32,
    pub previous_titles: Vec<String>,
    pub ready_queue: Vec<PathBuf>,
    pub pregenerating: bool,
    pub instrumental: bool,
    pub ref_mode: ReferenceMode,
    pub duration_override: Option<u32>,
}

impl RadioSession {
    pub fn has_context(&self) -> bool {
        !self.style_request.trim().is_empty() || self.recognized.is_some()
    }

    pub fn context_summary(&self) -> String {
        if !self.has_context() {
            return "нет".into();
        }
        let state = if self.active { "активно" } else { "на паузе" };
        let inst = if self.instrumental { "инструментал" } else { "с вокалом" };
        let mode = match self.ref_mode {
            ReferenceMode::StyleOnly => "по стилю",
            ReferenceMode::InspiredByLyrics => "по мотивам текста",
            ReferenceMode::Remix => "ремикс",
        };
        let recent: Vec<&str> = self
            .previous_titles
            .iter()
            .rev()
            .take(5)
            .rev()
            .map(String::as_str)
            .collect();
        let titles_part = if recent.is_empty() {
            String::new()
        } else {
            format!("; последние треки: {}", recent.join(", "))
        };
        format!(
            "статус={state}, запрос=«{}», {inst}, режим={mode}, сгенерировано={}{titles_part}",
            self.style_request.trim(),
            self.generated_count
        )
    }
}

pub fn refresh_models(st: St) {
    let llm_model = st.settings.get_untracked().llm_model;
    st.models_loading.set(true);
    std::thread::Builder::new()
        .name("sap-models".into())
        .spawn(move || {
            let catalog = fetch_catalog(&llm_model);
            run_on_main_thread(move || {
                st.models.set(catalog);
                st.models_loading.set(false);
            });
        })
        .ok();
}

pub fn refresh_llm_info(st: St, llm_model: String) {
    std::thread::Builder::new()
        .name("sap-llm-info".into())
        .spawn(move || {
            let info = Client::connect()
                .ok()
                .and_then(|mut c| c.llm_info(&llm_model).ok());
            run_on_main_thread(move || {
                st.models.update(|cat| {
                    if let Some(i) = info {
                        cat.llm_reasoning_levels = i.reasoning_levels;
                        cat.llm_reasoning_default = i.reasoning_default;
                    } else {
                        cat.llm_reasoning_levels.clear();
                        cat.llm_reasoning_default = None;
                    }
                });
            });
        })
        .ok();
}

pub fn fetch_catalog(llm_model: &str) -> ModelsCatalog {
    let mut client = match Client::connect() {
        Ok(c) => c,
        Err(e) => {
            return ModelsCatalog {
                online: false,
                error: Some(format!("synaptixd недоступен: {e}")),
                ..Default::default()
            };
        }
    };
    let entries = match client.list() {
        Ok(v) => v,
        Err(e) => {
            return ModelsCatalog {
                online: false,
                error: Some(format!("Ошибка списка моделей: {e}")),
                ..Default::default()
            };
        }
    };
    let mut music = Vec::new();
    let mut llm = Vec::new();
    let mut rec_audio = Vec::new();
    let mut rec_other = Vec::new();
    let mut asr = Vec::new();
    for e in entries {
        let opt = ModelOption {
            id: e.id.clone(),
            title: if e.title.is_empty() { e.id.clone() } else { e.title.clone() },
            loaded: matches!(e.state, LoadState::Loaded),
            arch: e.arch.clone(),
        };
        match e.kind {
            ModelKind::Music => music.push(opt),
            ModelKind::Asr => asr.push(opt),
            ModelKind::Llm => {
                let low_id = e.id.to_ascii_lowercase();
                let low_arch = e.arch.to_ascii_lowercase();
                if low_id.contains("audio") || low_id.contains("omni") || low_arch.contains("audio") || low_arch.contains("omni") {
                    rec_audio.push(opt.clone());
                } else {
                    rec_other.push(opt.clone());
                }
                llm.push(opt);
            }
            _ => {}
        }
    }
    rec_audio.extend(rec_other);
    let llm_info = if !llm_model.trim().is_empty() {
        client.llm_info(llm_model).ok()
    } else {
        None
    };
    let (llm_reasoning_levels, llm_reasoning_default) = match llm_info {
        Some(i) => (i.reasoning_levels, i.reasoning_default),
        None => (Vec::new(), None),
    };
    ModelsCatalog {
        music,
        llm,
        recognition: rec_audio,
        asr,
        llm_reasoning_levels,
        llm_reasoning_default,
        online: true,
        error: None,
    }
}

pub fn cancel_current_job(st: St) {
    st.ai_cancel.get_untracked().cancel();
    st.radio.update(|r| {
        r.active = false;
        r.pregenerating = false;
    });
    st.ai_job.set(AiJobState::Idle);
    st.notify("Операция ИИ остановлена");
}

pub fn stop_radio(st: St) {
    let pre = st.radio.get_untracked().pregenerating;
    st.radio.update(|r| {
        r.active = false;
        r.pregenerating = false;
    });
    if pre {
        st.ai_cancel.get_untracked().cancel();
        st.ai_job.set(AiJobState::Idle);
    }
    st.notify("Автогенерация ИИ-радио остановлена");
}
