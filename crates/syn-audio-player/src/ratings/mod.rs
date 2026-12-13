use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRating {
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub stars: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatingsStore {
    #[serde(default)]
    pub items: HashMap<String, TrackRating>,
}

fn file_path() -> PathBuf {
    crate::settings::config_dir().join("ratings.json")
}

fn key_of(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub fn load() -> RatingsStore {
    let p = file_path();
    let Ok(raw) = std::fs::read_to_string(&p) else {
        return RatingsStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save(store: &RatingsStore) {
    let p = file_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(raw) = serde_json::to_string_pretty(store) {
        if let Err(e) = std::fs::write(&p, raw) {
            tracing::warn!("{}: {e}", p.display());
        }
    }
}

impl RatingsStore {
    pub fn get(&self, path: &Path) -> TrackRating {
        self.items
            .get(&key_of(path))
            .or_else(|| self.items.get(&path.to_string_lossy().into_owned()))
            .copied()
            .unwrap_or_default()
    }

    pub fn toggle_like(&mut self, path: &Path) -> TrackRating {
        let k = key_of(path);
        let entry = self.items.entry(k).or_default();
        entry.liked = !entry.liked;
        let out = *entry;
        if !out.liked && out.stars == 0 {
            self.items.remove(&key_of(path));
        }
        save(self);
        out
    }

    pub fn set_stars(&mut self, path: &Path, stars: u8) -> TrackRating {
        let clamped = stars.min(5);
        let k = key_of(path);
        let entry = self.items.entry(k).or_default();
        entry.stars = if entry.stars == clamped { 0 } else { clamped };
        let out = *entry;
        if !out.liked && out.stars == 0 {
            self.items.remove(&key_of(path));
        }
        save(self);
        out
    }
}
