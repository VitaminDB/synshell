use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const EXTENSIONS: &[&str] = &[
    "mp3", "flac", "ogg", "opus", "wav", "m4a", "aac", "wma", "aiff", "aif", "alac", "ape", "wv", "mpc", "mp2", "mka", "oga", "spx",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackMeta {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub mood: String,
    #[serde(default)]
    pub bpm: Option<u32>,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub vocals: String,
    #[serde(default)]
    pub voice_description: String,
    #[serde(default)]
    pub production: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub lyrics: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub ai_generated: bool,
    #[serde(default)]
    pub source_reference: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: f64,
    pub probed: bool,
    pub meta: Option<TrackMeta>,
    pub ai_generated: bool,
    pub downloaded: bool,
}

impl Track {
    pub fn from_path(path: PathBuf) -> Self {
        let meta = load_sidecar_meta(&path);
        let fallback_title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = meta
            .as_ref()
            .filter(|m| !m.title.trim().is_empty())
            .map(|m| m.title.clone())
            .unwrap_or(fallback_title);
        let artist = meta
            .as_ref()
            .filter(|m| !m.artist.trim().is_empty())
            .map(|m| m.artist.clone());
        let settings = crate::settings::get();
        let ai_generated = meta.as_ref().is_some_and(|m| m.ai_generated)
            || path.starts_with(&settings.output_dir);
        let downloaded = path.starts_with(&settings.download_dir);
        Self {
            path,
            title,
            artist,
            album: None,
            duration: 0.0,
            probed: false,
            meta,
            ai_generated,
            downloaded,
        }
    }

    pub fn subtitle(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(a) = self.artist.as_deref().filter(|s| !s.is_empty()) {
            parts.push(a.to_string());
        }
        if let Some(g) = self.meta.as_ref().map(|m| m.genre.trim()).filter(|s| !s.is_empty()) {
            parts.push(g.to_string());
        } else if let Some(al) = self.album.as_deref().filter(|s| !s.is_empty()) {
            parts.push(al.to_string());
        }
        if let Some(bpm) = self.meta.as_ref().and_then(|m| m.bpm) {
            parts.push(format!("{bpm} BPM"));
        }
        parts.join(" · ")
    }

    pub fn display_label(&self) -> String {
        match self.artist.as_deref().filter(|s| !s.is_empty()) {
            Some(a) => format!("{a} — {}", self.title),
            None => self.title.clone(),
        }
    }
}

pub fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn meta_path_for(audio_path: &Path) -> PathBuf {
    let mut os = audio_path.as_os_str().to_os_string();
    os.push(".meta.json");
    PathBuf::from(os)
}

pub fn lyrics_path_for(audio_path: &Path) -> PathBuf {
    audio_path.with_extension("txt")
}

pub fn load_sidecar_meta(audio_path: &Path) -> Option<TrackMeta> {
    let mp = meta_path_for(audio_path);
    if let Ok(raw) = std::fs::read_to_string(&mp) {
        if let Ok(mut meta) = serde_json::from_str::<TrackMeta>(&raw) {
            if meta.lyrics.trim().is_empty() {
                if let Ok(txt) = std::fs::read_to_string(lyrics_path_for(audio_path)) {
                    meta.lyrics = txt;
                }
            }
            return Some(meta);
        }
    }
    let lp = lyrics_path_for(audio_path);
    if let Ok(txt) = std::fs::read_to_string(&lp) {
        if !txt.trim().is_empty() {
            return Some(TrackMeta {
                lyrics: txt,
                ..Default::default()
            });
        }
    }
    let lrc = audio_path.with_extension("lrc");
    if let Ok(txt) = std::fs::read_to_string(&lrc) {
        if !txt.trim().is_empty() {
            return Some(TrackMeta {
                lyrics: txt,
                ..Default::default()
            });
        }
    }
    None
}

pub fn save_sidecar_meta(audio_path: &Path, meta: &TrackMeta, score: Option<&str>) -> Result<(), String> {
    let mp = meta_path_for(audio_path);
    let json = serde_json::to_string_pretty(meta).map_err(|e| e.to_string())?;
    std::fs::write(&mp, json).map_err(|e| format!("{}: {e}", mp.display()))?;
    if !meta.lyrics.trim().is_empty() {
        let lp = lyrics_path_for(audio_path);
        let mut content = String::new();
        if !meta.title.trim().is_empty() {
            content.push_str(&format!("Title: {}\n", meta.title.trim()));
        }
        if !meta.genre.trim().is_empty() {
            content.push_str(&format!("Genre: {}\n", meta.genre.trim()));
        }
        if !meta.style.trim().is_empty() {
            content.push_str(&format!("Style: {}\n", meta.style.trim()));
        }
        if !content.is_empty() {
            content.push('\n');
        }
        content.push_str(meta.lyrics.trim());
        content.push('\n');
        std::fs::write(&lp, content).map_err(|e| format!("{}: {e}", lp.display()))?;
    }
    if let Some(abc) = score.filter(|s| !s.trim().is_empty()) {
        let ap = audio_path.with_extension("abc");
        let _ = std::fs::write(&ap, abc);
    }
    Ok(())
}

pub fn scan_dirs() -> Vec<PathBuf> {
    let s = crate::settings::get();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|h| std::fs::canonicalize(&h).ok());
    let mut dirs = Vec::new();
    for d in [
        Some(s.output_dir),
        Some(s.download_dir),
        crate::settings::xdg_dir("XDG_MUSIC_DIR"),
        crate::settings::xdg_dir("XDG_DOWNLOAD_DIR"),
        Some(crate::settings::music_base_dir()),
    ]
    .into_iter()
    .flatten()
    {
        if !d.is_dir() {
            continue;
        }
        let canon = std::fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if home.as_ref().is_some_and(|h| h == &canon) || canon == Path::new("/") {
            continue;
        }
        if !dirs.iter().any(|existing: &PathBuf| {
            std::fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == canon
        }) {
            dirs.push(d);
        }
    }
    dirs
}

pub fn scan() -> Vec<Track> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for dir in scan_dirs() {
        walk(&dir, 0, &mut seen, &mut files);
    }
    files.sort_by(|a, b| {
        let ma = std::fs::metadata(a).and_then(|m| m.modified()).ok();
        let mb = std::fs::metadata(b).and_then(|m| m.modified()).ok();
        mb.cmp(&ma).then_with(|| a.file_name().cmp(&b.file_name()))
    });
    files.into_iter().map(Track::from_path).collect()
}

fn walk(dir: &Path, depth: usize, seen: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    if depth > 5 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            walk(&p, depth + 1, seen, out);
        } else if ft.is_file() && is_audio(&p) {
            let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                out.push(p);
            }
        }
    }
}

pub fn format_time(sec: f64) -> String {
    if !sec.is_finite() || sec < 0.0 {
        return "0:00".into();
    }
    let s = sec as u64;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let r = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m}:{r:02}")
    }
}
