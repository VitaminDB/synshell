use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::ai::{RecognizedStyle, ReferenceMode};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AiSession {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub style_request: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub reference_path: Option<PathBuf>,
    #[serde(default)]
    pub recognized: Option<RecognizedStyle>,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub ref_mode: ReferenceMode,
    #[serde(default)]
    pub duration_override: Option<u32>,
    #[serde(default)]
    pub tracks: Vec<PathBuf>,
    #[serde(default)]
    pub track_titles: Vec<String>,
}

fn file_path() -> PathBuf {
    crate::settings::config_dir().join("sessions.json")
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn new_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("sess-{ms}")
}

pub fn load() -> Vec<AiSession> {
    let p = file_path();
    let Ok(raw) = std::fs::read_to_string(&p) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save(list: &[AiSession]) {
    let p = file_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(raw) = serde_json::to_string_pretty(list) {
        if let Err(e) = std::fs::write(&p, raw) {
            tracing::warn!("{}: {e}", p.display());
        }
    }
}

pub fn create(list: &mut Vec<AiSession>, session: AiSession) -> AiSession {
    list.insert(0, session.clone());
    save(list);
    session
}

pub fn append_track(list: &mut [AiSession], id: &str, path: PathBuf, title: String) -> bool {
    let Some(s) = list.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    if !s.tracks.contains(&path) {
        s.tracks.push(path);
    }
    if !title.trim().is_empty() && !s.track_titles.contains(&title) {
        s.track_titles.push(title);
    }
    s.updated_at = now_secs();
    save(list);
    true
}

pub fn update_style(
    list: &mut [AiSession],
    id: &str,
    style_request: String,
    instrumental: bool,
    duration_override: Option<u32>,
) -> bool {
    let Some(s) = list.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    s.style_request = style_request;
    s.instrumental = instrumental;
    s.duration_override = duration_override;
    s.updated_at = now_secs();
    save(list);
    true
}

pub fn rename(list: &mut [AiSession], id: &str, name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(s) = list.iter_mut().find(|s| s.id == id) {
        s.name = trimmed.to_string();
        s.updated_at = now_secs();
        save(list);
        return true;
    }
    false
}

pub fn remove_track(list: &mut [AiSession], id: &str, index: usize) -> bool {
    let Some(s) = list.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    if index < s.tracks.len() {
        s.tracks.remove(index);
        if index < s.track_titles.len() {
            s.track_titles.remove(index);
        }
        s.updated_at = now_secs();
        save(list);
        return true;
    }
    false
}

pub fn delete(list: &mut Vec<AiSession>, id: &str) -> bool {
    let before = list.len();
    list.retain(|s| s.id != id);
    if list.len() != before {
        save(list);
        return true;
    }
    false
}

pub fn fallback_name(session_name: &str, genre: &str, style_request: &str, title: &str) -> String {
    let s = session_name.trim().trim_matches(|c| c == '"' || c == '«' || c == '»');
    if !s.is_empty() {
        return s.chars().take(48).collect();
    }
    let g = genre.trim();
    if !g.is_empty() {
        return g.chars().take(48).collect();
    }
    let t = title.trim();
    if !t.is_empty() {
        return t.chars().take(48).collect();
    }
    let req: String = style_request
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    if !req.is_empty() {
        return req.chars().take(48).collect();
    }
    "ИИ-сессия".into()
}
