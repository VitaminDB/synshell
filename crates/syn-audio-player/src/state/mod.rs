use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use syngui::prelude::*;
use syngui::video::AudioFilePlayer;

use crate::ai::{AiJobState, ChatMessage, ModelsCatalog, RadioSession};
use crate::library::Track;
use crate::playlists::Playlist;
use crate::plugins::music::OnlineTrack;
use crate::plugins::Plugin;
use crate::ratings::{RatingsStore, TrackRating};
use crate::sessions::AiSession;
use crate::settings::Settings;

#[derive(Clone)]
pub struct Shared(pub Arc<syngui::core::sync::Mutex<AudioFilePlayer>>);

impl PartialEq for Shared {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Page {
    Library,
    Queue,
    Session(String),
    Playlist(String),
    Online,
    AiStudio,
    Settings,
    NowPlaying,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibraryFilter {
    All,
    Liked,
    TopRated,
    AiOnly,
    Downloaded,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsSection {
    Models,
    Generation,
    Storage,
    Presets,
    Skills,
    Plugins,
}

#[derive(Clone)]
pub struct CancelSlot {
    pub flag: Arc<AtomicBool>,
    pub canceller: Arc<Mutex<Option<synaptixd::Canceller>>>,
}

impl Default for CancelSlot {
    fn default() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            canceller: Arc::new(Mutex::new(None)),
        }
    }
}

impl PartialEq for CancelSlot {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.flag, &o.flag)
    }
}

impl CancelSlot {
    pub fn set_canceller(&self, c: Option<synaptixd::Canceller>) {
        *self.canceller.lock().unwrap_or_else(|e| e.into_inner()) = c;
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        if let Some(c) = self.canceller.lock().unwrap_or_else(|e| e.into_inner()).take() {
            c.cancel();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy)]
pub struct St {
    pub page: RwSignal<Page>,
    pub prev_page: RwSignal<Page>,
    pub tracks: RwSignal<Vec<Track>>,
    pub scanning: RwSignal<bool>,
    pub search_query: RwSignal<String>,
    pub lib_filter: RwSignal<LibraryFilter>,
    pub ratings: RwSignal<RatingsStore>,
    pub playlists: RwSignal<Vec<Playlist>>,
    pub sessions: RwSignal<Vec<AiSession>>,
    pub new_playlist_name: RwSignal<String>,
    pub adding_playlist: RwSignal<bool>,
    pub drag_over_playlist: RwSignal<Option<String>>,
    pub queue: RwSignal<Vec<PathBuf>>,
    pub current: RwSignal<Option<PathBuf>>,
    pub player: RwSignal<Option<Shared>>,
    pub cover: RwSignal<Option<Arc<Vec<u8>>>>,
    pub pos: RwSignal<f64>,
    pub dur: RwSignal<f64>,
    pub paused: RwSignal<bool>,
    pub opening: RwSignal<bool>,
    pub repeat: RwSignal<Repeat>,
    pub shuffle: RwSignal<bool>,
    pub error: RwSignal<Option<String>>,
    pub toast: RwSignal<Option<String>>,
    pub fs: RwSignal<bool>,
    pub window: RwSignal<syngui::window::WindowState>,
    pub settings: RwSignal<Settings>,
    pub settings_section: RwSignal<SettingsSection>,
    pub models: RwSignal<ModelsCatalog>,
    pub models_loading: RwSignal<bool>,
    pub plugins: RwSignal<Vec<Plugin>>,
    pub active_plugin: RwSignal<String>,
    pub online_categories: RwSignal<Vec<(String, String)>>,
    pub online_category: RwSignal<String>,
    pub online_query: RwSignal<String>,
    pub online_tracks: RwSignal<Vec<OnlineTrack>>,
    pub online_loading: RwSignal<bool>,
    pub online_busy_id: RwSignal<Option<String>>,
    pub ai_messages: RwSignal<Vec<ChatMessage>>,
    pub ai_input: RwSignal<String>,
    pub ai_attachment: RwSignal<Option<PathBuf>>,
    pub ai_job: RwSignal<AiJobState>,
    pub ai_cancel: RwSignal<CancelSlot>,
    pub radio: RwSignal<RadioSession>,
    pub ai_drop_hover: RwSignal<bool>,
    pub ai_expanded_lyrics: RwSignal<Vec<u64>>,
    pub new_skill_name: RwSignal<String>,
    pub new_skill_desc: RwSignal<String>,
    pub new_skill_prompt: RwSignal<String>,
    pub new_preset_name: RwSignal<String>,
    pub new_preset_tag: RwSignal<String>,
    pub new_preset_prompt: RwSignal<String>,
    pub new_preset_inst: RwSignal<bool>,
    pub playlist_rename_text: RwSignal<String>,
    pub editing_playlist_id: RwSignal<Option<String>>,
    pub session_rename_text: RwSignal<String>,
    pub editing_session_id: RwSignal<Option<String>>,
    pub playlist_picker_track: RwSignal<Option<PathBuf>>,
    pub playlist_picker_batch: RwSignal<Option<(String, Vec<PathBuf>)>>,
}

impl St {
    pub fn new(direct: bool, window: RwSignal<syngui::window::WindowState>) -> Self {
        let settings = crate::settings::get();
        let playlists = crate::playlists::load();
        let sessions = crate::sessions::load();
        let ratings = crate::ratings::load();
        let plugins = crate::plugins::music::plugins();
        let active_plugin = plugins.first().map(|p| p.id.clone()).unwrap_or_default();
        let start_page = if direct { Page::NowPlaying } else { Page::Library };
        Self {
            page: use_signal(start_page),
            prev_page: use_signal(Page::Library),
            tracks: use_signal(Vec::new()),
            scanning: use_signal(!direct),
            search_query: use_signal(String::new()),
            lib_filter: use_signal(LibraryFilter::All),
            ratings: use_signal(ratings),
            playlists: use_signal(playlists),
            sessions: use_signal(sessions),
            new_playlist_name: use_signal(String::new()),
            adding_playlist: use_signal(false),
            drag_over_playlist: use_signal(None),
            queue: use_signal(Vec::new()),
            current: use_signal(None),
            player: use_signal(None),
            cover: use_signal(None),
            pos: use_signal(0.0),
            dur: use_signal(0.0),
            paused: use_signal(true),
            opening: use_signal(false),
            repeat: use_signal(Repeat::Off),
            shuffle: use_signal(false),
            error: use_signal(None),
            toast: use_signal(None),
            fs: use_signal(crate::chrome::start_fullscreen()),
            window,
            settings: use_signal(settings),
            settings_section: use_signal(SettingsSection::Models),
            models: use_signal(ModelsCatalog::default()),
            models_loading: use_signal(false),
            plugins: use_signal(plugins),
            active_plugin: use_signal(active_plugin),
            online_categories: use_signal(Vec::new()),
            online_category: use_signal("top".into()),
            online_query: use_signal(String::new()),
            online_tracks: use_signal(Vec::new()),
            online_loading: use_signal(false),
            online_busy_id: use_signal(None),
            ai_messages: use_signal(vec![ChatMessage::welcome()]),
            ai_input: use_signal(String::new()),
            ai_attachment: use_signal(None),
            ai_job: use_signal(AiJobState::Idle),
            ai_cancel: use_signal(CancelSlot::default()),
            radio: use_signal(RadioSession::default()),
            ai_drop_hover: use_signal(false),
            ai_expanded_lyrics: use_signal(Vec::new()),
            new_skill_name: use_signal(String::new()),
            new_skill_desc: use_signal(String::new()),
            new_skill_prompt: use_signal(String::new()),
            new_preset_name: use_signal(String::new()),
            new_preset_tag: use_signal(String::new()),
            new_preset_prompt: use_signal(String::new()),
            new_preset_inst: use_signal(false),
            playlist_rename_text: use_signal(String::new()),
            editing_playlist_id: use_signal(None),
            session_rename_text: use_signal(String::new()),
            editing_session_id: use_signal(None),
            playlist_picker_track: use_signal(None),
            playlist_picker_batch: use_signal(None),
        }
    }

    pub fn notify(&self, msg: impl Into<String>) {
        let m = msg.into();
        self.toast.set(Some(m.clone()));
        let toast = self.toast;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            syngui::async_runtime::run_on_main_thread(move || {
                if toast.get_untracked().as_deref() == Some(m.as_str()) {
                    toast.set(None);
                }
            });
        });
    }

    pub fn open_page(&self, next: Page) {
        let cur = self.page.get_untracked();
        if cur != Page::NowPlaying && next == Page::NowPlaying {
            self.prev_page.set(cur);
        }
        self.page.set(next);
    }

    pub fn current_track(&self) -> Option<Track> {
        let cur = self.current.get()?;
        self.tracks
            .get()
            .into_iter()
            .find(|t| t.path == cur)
            .or_else(|| Some(Track::from_path(cur)))
    }

    pub fn rating_of(&self, path: &std::path::Path) -> TrackRating {
        self.ratings.get().get(path)
    }

    pub fn toggle_like(&self, path: &std::path::Path) {
        let mut store = self.ratings.get_untracked();
        let r = store.toggle_like(path);
        self.ratings.set(store);
        if r.liked {
            self.notify("Добавлено в любимые ♥");
        }
    }

    pub fn set_stars(&self, path: &std::path::Path, stars: u8) {
        let mut store = self.ratings.get_untracked();
        store.set_stars(path, stars);
        self.ratings.set(store);
    }

    pub fn is_playing(&self) -> bool {
        self.player.get_untracked().is_some() && !self.paused.get_untracked()
    }

    pub fn enqueue_track(&self, path: PathBuf) {
        let cur = self.current.get_untracked();
        self.queue.update(|q| {
            if q.is_empty() {
                if let Some(c) = cur {
                    if c != path {
                        q.push(c);
                    }
                }
            }
            if !q.contains(&path) {
                q.push(path);
            }
        });
    }
}
