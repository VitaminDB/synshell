use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

pub const DEFAULT_MUSIC_MODEL: &str = "ace-music-v1-flash";
pub const DEFAULT_LLM_MODEL: &str = "qwen4-35b-a3b";
pub const DEFAULT_RECOGNITION_MODEL: &str = "moss-audio-8b-thinking";
pub const DEFAULT_ASR_MODEL: &str = "gigaam-v4-ctc";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub prompt: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromptPreset {
    pub id: String,
    pub name: String,
    pub tag: String,
    pub prompt: String,
    #[serde(default)]
    pub instrumental: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub music_model: String,
    pub llm_model: String,
    pub recognition_model: String,
    pub asr_model: String,
    pub output_dir: PathBuf,
    pub download_dir: PathBuf,
    pub save_metadata: bool,
    pub auto_generate_next: bool,
    pub max_auto_tracks: u32,
    pub auto_duration: bool,
    pub default_duration_sec: u32,
    pub llm_thinking: bool,
    pub llm_reasoning: String,
    pub single_instance: bool,
    pub fullscreen: bool,
    pub skills: Vec<Skill>,
    pub presets: Vec<PromptPreset>,
}

impl Default for Settings {
    fn default() -> Self {
        let music = music_base_dir();
        Self {
            music_model: DEFAULT_MUSIC_MODEL.to_string(),
            llm_model: DEFAULT_LLM_MODEL.to_string(),
            recognition_model: DEFAULT_RECOGNITION_MODEL.to_string(),
            asr_model: DEFAULT_ASR_MODEL.to_string(),
            output_dir: music.join("AI"),
            download_dir: music.join("Downloads"),
            save_metadata: true,
            auto_generate_next: true,
            max_auto_tracks: 5,
            auto_duration: true,
            default_duration_sec: 180,
            llm_thinking: true,
            llm_reasoning: String::new(),
            single_instance: true,
            fullscreen: false,
            skills: default_skills(),
            presets: default_presets(),
        }
    }
}

pub fn default_presets() -> Vec<PromptPreset> {
    vec![
        PromptPreset {
            id: "ru-pop".into(),
            name: "Русский поп".into(),
            tag: "Поп · 122 BPM".into(),
            prompt: "Играй современный русский танцевальный поп про ночной мегаполис: яркий запоминающийся припев, плотный бит 122 BPM, сочные синты и чистый выразительный вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-postpunk".into(),
            name: "Русский постпанк".into(),
            tag: "Постпанк · Холодная волна".into(),
            prompt: "Играй атмосферный русский постпанк и холодную волну про панельки и ночные огни: реверб-гитара, ведущий плотный бас, драм-машина, глубокий меланхоличный баритон".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-rap-trap".into(),
            name: "Русский трэп / рэп".into(),
            tag: "Трэп · 808".into(),
            prompt: "Играй жёсткий современный русский рэп и трэп про ночные улицы и кварталы: мощный глубокий 808-бас, быстрые хай-хэты, мрачные клавиши и уверенная хлёсткая читка".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-phonk".into(),
            name: "Русский фонк / дрифт".into(),
            tag: "Фонк · 135 BPM".into(),
            prompt: "Играй агрессивный русский дрифт-фонк 135 BPM: перегруженный 808-бас, фирменный ковбелл, ночной драйв, отсечка и дерзкий энергичный русский вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-indie".into(),
            name: "Русский инди".into(),
            tag: "Инди-поп / рок".into(),
            prompt: "Играй тёплый современный русский инди-рок про лето и свободу: живая звонкая электрогитара, мягкий аналоговый синт, искренний эмоциональный вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-deephouse".into(),
            name: "Русский дип-хаус".into(),
            tag: "Дип-хаус · 124 BPM".into(),
            prompt: "Играй клубный русский дип-хаус 124 BPM: качающий глубокий саб-бас, гипнотические пэды, ночной танцпол до рассвета и чувственный гипнотический вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-alt-rock".into(),
            name: "Русский альт-рок".into(),
            tag: "Альт-рок · Гитары".into(),
            prompt: "Играй мощный современный русский альтернативный рок: плотные перегруженные электрогитары, живые энергичные барабаны, сильный припев и эмоциональный надрывный вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "ru-rnb-soul".into(),
            name: "Русский R&B / соул".into(),
            tag: "R&B · Нео-соул".into(),
            prompt: "Играй чувственный вечерний русский R&B и нео-соул: мягкий качающий грув, тёплое электропиано, глубокий бас и бархатный проникновенный вокал".into(),
            instrumental: false,
        },
        PromptPreset {
            id: "cyberpunk-synthwave".into(),
            name: "Киберпанк синтвейв".into(),
            tag: "Инструментал · Без слов".into(),
            prompt: "Играй инструментальный киберпанк синтвейв и дарксинт без слов: мощные аналоговые арпеджио, ретро-бас, пробивные ударные 80-х и атмосфера неонового мегаполиса".into(),
            instrumental: true,
        },
        PromptPreset {
            id: "lofi-rain".into(),
            name: "Lo-Fi дождь".into(),
            tag: "Инструментал · Без слов".into(),
            prompt: "Играй уютный расслабляющий lo-fi хип-хоп инструментал без вокала: тёплое электропиано, мягкий виниловый треск, неспешный бит и атмосфера ночного дождя".into(),
            instrumental: true,
        },
    ]
}

pub fn default_skills() -> Vec<Skill> {
    vec![
        Skill {
            id: "ru-lyrics".into(),
            name: "Русская лирика и рифма".into(),
            description: "Живые современные тексты на русском языке с чётким ритмом и естественными рифмами".into(),
            prompt: "Пиши осмысленные, живые и современные тексты песен на русском языке (если пользователь не просил другой язык). Используй точные ритмические размеры, естественную разговорную подачу, яркие образы и запоминающийся припев. Не используй звёздочки и эвфемизмы.".into(),
            enabled: true,
        },
        Skill {
            id: "song-structure".into(),
            name: "Структура полноценного трека".into(),
            description: "Разметка [Intro], [Verse 1], [Pre-Chorus], [Chorus], [Verse 2], [Bridge], [Outro] для ACE Step".into(),
            prompt: "Всегда размечай текст секциями [Intro], [Verse 1], [Pre-Chorus], [Chorus], [Verse 2], [Chorus], [Bridge], [Final Chorus], [Outro]. Подгоняй объём текста под длительность трека (для 180-240 секунд — полноценные 2-3 куплета, 2-3 припева и бридж). Для инструментала ставь только [Instrumental].".into(),
            enabled: true,
        },
        Skill {
            id: "style-matching".into(),
            name: "Точный перенос стиля референса".into(),
            description: "Сохраняет темп (BPM), тембр, инструменты, продакшн и атмосферу референс-трека".into(),
            prompt: "При генерации по аудио-референсу точно передавай его жанр, субжанр, темп BPM, тональность, вокальную манеру, ведущие инструменты, бас, ударные и атмосферу в английском style_prompt для генератора музыки, но создавай полностью новую мелодическую идею и новый оригинальный текст.".into(),
            enabled: true,
        },
        Skill {
            id: "ace-tags".into(),
            name: "Теги продакшна ACE Flash".into(),
            description: "Формирует плотный английский style_prompt с BPM, инструментами, вокалом и сведением".into(),
            prompt: "Поле style_prompt для модели генерации музыки всегда пиши на английском языке через запятую: жанр, субжанр, темп (например 124 BPM), тип вокала, ключевые инструменты, характер продакшна и настроение, 15-30 точных музыкальных тегов без лишней воды.".into(),
            enabled: true,
        },
    ]
}

pub fn config_dir() -> PathBuf {
    synshell_common::paths::config_dir().join("syn-audio-player")
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

pub fn plugins_dir() -> PathBuf {
    config_dir().join("plugins")
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("syn-audio-player")
}

pub fn music_base_dir() -> PathBuf {
    if let Some(p) = xdg_dir("XDG_MUSIC_DIR") {
        return p;
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let ru = home.join("Музыка");
        if ru.is_dir() {
            return ru;
        }
        let en = home.join("Music");
        if en.is_dir() {
            return en;
        }
        return ru;
    }
    PathBuf::from(".")
}

pub fn xdg_dir(key: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let home_canon = std::fs::canonicalize(&home).unwrap_or_else(|_| home.clone());
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("user-dirs.dirs");
    let raw = std::fs::read_to_string(cfg).ok()?;
    for line in raw.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(key).and_then(|s| s.strip_prefix('=')) else {
            continue;
        };
        let v = rest.trim().trim_matches('"').trim_end_matches('/');
        if v.is_empty() || v == "$HOME" {
            return None;
        }
        let p = match v.strip_prefix("$HOME/") {
            Some(sub) if !sub.is_empty() => home.join(sub),
            Some(_) => return None,
            None => PathBuf::from(v),
        };
        if !p.is_dir() {
            return None;
        }
        let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if canon == home_canon || canon == std::path::Path::new("/") {
            return None;
        }
        return Some(p);
    }
    None
}

fn store() -> &'static Mutex<Settings> {
    static S: OnceLock<Mutex<Settings>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(load_from_disk()))
}

fn load_from_disk() -> Settings {
    let p = settings_path();
    let Ok(text) = std::fs::read_to_string(&p) else {
        let mut s = Settings::default();
        if let Some(fs) = legacy_fullscreen() {
            s.fullscreen = fs;
        }
        return s;
    };
    let mut s: Settings = toml::from_str(&text).unwrap_or_default();
    if s.music_model.trim().is_empty() {
        s.music_model = DEFAULT_MUSIC_MODEL.into();
    }
    if s.llm_model.trim().is_empty() {
        s.llm_model = DEFAULT_LLM_MODEL.into();
    }
    if s.recognition_model.trim().is_empty() {
        s.recognition_model = DEFAULT_RECOGNITION_MODEL.into();
    }
    if s.asr_model.trim().is_empty() {
        s.asr_model = DEFAULT_ASR_MODEL.into();
    }
    if s.max_auto_tracks == 0 {
        s.max_auto_tracks = 1;
    }
    if s.default_duration_sec < 20 {
        s.default_duration_sec = 30;
    }
    if s.presets.is_empty() {
        s.presets = default_presets();
    }
    s
}

fn legacy_fullscreen() -> Option<bool> {
    let p = synshell_common::paths::config_dir().join("audio-player.toml");
    let s = std::fs::read_to_string(p).ok()?;
    s.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "fullscreen").then(|| v.trim() == "true")
    })
}

pub fn get() -> Settings {
    store().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn update(f: impl FnOnce(&mut Settings)) -> Settings {
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard);
    let snapshot = guard.clone();
    drop(guard);
    save_to_disk(&snapshot);
    snapshot
}

pub fn save_to_disk(s: &Settings) {
    let p = settings_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = toml::to_string_pretty(s) {
        if let Err(e) = std::fs::write(&p, text) {
            tracing::warn!("{}: {e}", p.display());
        }
    }
}

pub fn active_skills_prompt(s: &Settings) -> String {
    let active: Vec<String> = s
        .skills
        .iter()
        .filter(|sk| sk.enabled && !sk.prompt.trim().is_empty())
        .map(|sk| format!("- {}: {}", sk.name.trim(), sk.prompt.trim()))
        .collect();
    if active.is_empty() {
        String::new()
    } else {
        format!("Активные навыки и правила:\n{}", active.join("\n"))
    }
}
