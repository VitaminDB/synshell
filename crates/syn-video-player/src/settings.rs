//! Настройки «Видео» (`~/.config/synshell/video-player.toml`) и места остановки роликов
//! (`$XDG_STATE_HOME/syn-video-player/positions.json`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Аппаратное декодирование, где есть чем (иначе — только программно).
    pub hardware: bool,
    /// Кадр заполняет окно (края обрезаются); иначе вписан целиком.
    pub fill: bool,
    /// Шаг перемотки кнопками и двойным тапом по краю, с.
    pub seek_step: u32,
    /// Ролик дошёл до конца — начать сначала.
    pub repeat: bool,
    /// Ролик дошёл до конца — открыть следующий из того же каталога (повтор важнее).
    pub autoplay_next: bool,
    /// Открывать ролик с места, где остановились.
    pub resume: bool,
    /// Чип «как идёт воспроизведение» в шапке плеера.
    pub show_info: bool,
    /// Кадры через DLSS 5 (нейрорендеринг NVIDIA, помощник syn-dlss).
    pub dlss: bool,
    /// Доля правки DLSS 5, %: 100 — ответ модели как есть.
    pub dlss_strength: u32,
    /// Сравнение «до/после»: слева от черты — исходный кадр, справа — со всеми включёнными фильтрами.
    #[serde(alias = "dlss_compare")]
    pub compare: bool,
    /// Где черта сравнения: доля ширины кадра.
    #[serde(alias = "dlss_split")]
    pub split: f32,
    /// Увеличение разрешения нейросетью (synaptix-vfx).
    pub sr: bool,
    /// Модель увеличения (id бандла); пусто — «Авто».
    pub sr_model: String,
    /// «Авто» подбирает модели для аниме.
    pub sr_anime: bool,
    /// Промежуточные кадры RIFE.
    pub rife: bool,
    /// Модель RIFE (id); пусто — основная.
    pub rife_model: String,
    /// Частота: "x2" — вдвое, "60" — 60 кадров в секунду.
    pub rife_mode: String,
    /// Во весь экран (F11, кнопки в шапке и в плеере); `None` — на телефоне да, иначе нет.
    pub fullscreen: Option<bool>,
    /// «Плавность» без нейросетей: промежуточные кадры по оценке движения (как SVP).
    pub smooth: bool,
    /// Частота: "x2" — вдвое, "60", "120" — кадров в секунду.
    pub smooth_mode: String,
}

impl Settings {
    /// Включён хоть один фильтр картинки — есть что сравнивать.
    pub fn any_filter(&self) -> bool {
        self.dlss || self.sr || self.rife || self.smooth
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { hardware: true, fill: false, seek_step: 10, repeat: false, autoplay_next: false, resume: true, show_info: true, dlss: false, dlss_strength: 100, compare: false, split: 0.5, sr: false, sr_model: String::new(), sr_anime: false, rife: false, rife_model: String::new(), rife_mode: "x2".into(), fullscreen: None, smooth: false, smooth_mode: "60".into() }
    }
}

/// Шаги перемотки на выбор.
pub const SEEK_STEPS: [u32; 4] = [5, 10, 15, 30];

fn settings_file() -> PathBuf {
    synshell_common::paths::config_dir().join("video-player.toml")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(settings_file()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let f = settings_file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match toml::to_string_pretty(self) {
            Ok(s) => {
                if let Err(e) = std::fs::write(&f, s) {
                    tracing::warn!("{}: {e}", f.display());
                }
            }
            Err(e) => tracing::warn!("настройки: {e}"),
        }
    }
}

// ─── места остановки ────────────────────────────────────────────────────────

/// Сколько роликов помнить.
const POSITIONS_MAX: usize = 300;
/// Ближе к началу или к концу — не запоминать (смотреть сначала).
const RESUME_MARGIN: f64 = 5.0;

fn positions_file() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| synshell_common::paths::home().join(".local/state"));
    state.join("syn-video-player/positions.json")
}

#[derive(Default, Serialize, Deserialize)]
struct Positions {
    /// путь → (секунда, когда записано — unix-время)
    items: HashMap<String, (f64, u64)>,
}

fn load_positions() -> Positions {
    std::fs::read(positions_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Где остановились в этом ролике (`None` — смотреть сначала).
pub fn saved_position(path: &Path) -> Option<f64> {
    load_positions().items.get(&path.to_string_lossy().into_owned()).map(|(s, _)| *s)
}

/// Запомнить место остановки; у начала и конца ролика — забыть.
pub fn save_position(path: &Path, sec: f64, duration: f64) {
    let mut p = load_positions();
    let key = path.to_string_lossy().into_owned();
    if sec < RESUME_MARGIN || (duration > 0.0 && sec > duration - RESUME_MARGIN) {
        if p.items.remove(&key).is_none() {
            return;
        }
    } else {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        p.items.insert(key, (sec, now));
        if p.items.len() > POSITIONS_MAX {
            let mut v: Vec<(String, u64)> = p.items.iter().map(|(k, (_, t))| (k.clone(), *t)).collect();
            v.sort_by_key(|(_, t)| *t);
            for (k, _) in v.into_iter().take(p.items.len() - POSITIONS_MAX) {
                p.items.remove(&k);
            }
        }
    }
    let f = positions_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec(&p) {
        let _ = std::fs::write(&f, b);
    }
}
