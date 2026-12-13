use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub tracks: Vec<PathBuf>,
}

fn file_path() -> PathBuf {
    crate::settings::config_dir().join("playlists.json")
}

pub fn load() -> Vec<Playlist> {
    let p = file_path();
    let Ok(raw) = std::fs::read_to_string(&p) else {
        return vec![
            Playlist {
                id: "favorites".into(),
                name: "Избранное".into(),
                tracks: Vec::new(),
            },
            Playlist {
                id: "ai-mix".into(),
                name: "ИИ-подборка".into(),
                tracks: Vec::new(),
            },
        ];
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save(list: &[Playlist]) {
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

pub fn new_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("pl-{ms}")
}

pub fn create(list: &mut Vec<Playlist>, name: &str) -> Playlist {
    let trimmed = name.trim();
    let title = if trimmed.is_empty() {
        format!("Плейлист {}", list.len() + 1)
    } else {
        trimmed.to_string()
    };
    let pl = Playlist {
        id: new_id(),
        name: title,
        tracks: Vec::new(),
    };
    list.push(pl.clone());
    save(list);
    pl
}

pub fn rename(list: &mut [Playlist], id: &str, name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(pl) = list.iter_mut().find(|p| p.id == id) {
        pl.name = trimmed.to_string();
        save(list);
        return true;
    }
    false
}

pub fn delete(list: &mut Vec<Playlist>, id: &str) -> bool {
    let before = list.len();
    list.retain(|p| p.id != id);
    if list.len() != before {
        save(list);
        return true;
    }
    false
}

pub fn create_with_tracks(list: &mut Vec<Playlist>, name: &str, tracks: Vec<PathBuf>) -> Playlist {
    let trimmed = name.trim();
    let title = if trimmed.is_empty() {
        format!("Плейлист {}", list.len() + 1)
    } else {
        trimmed.to_string()
    };
    let mut unique = Vec::new();
    for p in tracks {
        if !unique.contains(&p) {
            unique.push(p);
        }
    }
    let pl = Playlist {
        id: new_id(),
        name: title,
        tracks: unique,
    };
    list.push(pl.clone());
    save(list);
    pl
}

pub fn add_tracks(list: &mut [Playlist], id: &str, paths: &[PathBuf]) -> usize {
    let Some(pl) = list.iter_mut().find(|p| p.id == id) else {
        return 0;
    };
    let mut added = 0;
    for p in paths {
        if !pl.tracks.contains(p) {
            pl.tracks.push(p.clone());
            added += 1;
        }
    }
    if added > 0 {
        save(list);
    }
    added
}

pub fn add_track(list: &mut [Playlist], id: &str, path: PathBuf) -> bool {
    let Some(pl) = list.iter_mut().find(|p| p.id == id) else {
        return false;
    };
    if !pl.tracks.contains(&path) {
        pl.tracks.push(path);
        save(list);
        return true;
    }
    false
}

pub fn remove_track(list: &mut [Playlist], id: &str, index: usize) -> bool {
    let Some(pl) = list.iter_mut().find(|p| p.id == id) else {
        return false;
    };
    if index < pl.tracks.len() {
        pl.tracks.remove(index);
        save(list);
        return true;
    }
    false
}

pub fn reorder_track(list: &mut [Playlist], id: &str, from: usize, to: usize) -> bool {
    let Some(pl) = list.iter_mut().find(|p| p.id == id) else {
        return false;
    };
    if from >= pl.tracks.len() || to >= pl.tracks.len() || from == to {
        return false;
    }
    let item = pl.tracks.remove(from);
    pl.tracks.insert(to, item);
    save(list);
    true
}
