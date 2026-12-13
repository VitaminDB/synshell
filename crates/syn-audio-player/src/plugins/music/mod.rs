use std::path::PathBuf;

use rhai::Dynamic;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Plugin;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OnlineTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub art: String,
}

impl OnlineTrack {
    pub fn label(&self) -> String {
        match (self.artist.trim(), self.title.trim()) {
            ("", t) => t.to_string(),
            (a, "") => a.to_string(),
            (a, t) => format!("{a} — {t}"),
        }
    }
}

pub fn plugins() -> Vec<Plugin> {
    super::of_kind("music")
}

fn tracks(v: Value) -> Vec<OnlineTrack> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| serde_json::from_value::<OnlineTrack>(t.clone()).ok())
                .filter(|t| !t.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn categories(p: &Plugin) -> Result<Vec<(String, String)>, String> {
    let v = super::call(p, "categories", vec![])?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some((
                        c.get("id")?.as_str()?.to_string(),
                        c.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default())
}

pub fn list(p: &Plugin, category: &str, page: u32) -> Result<Vec<OnlineTrack>, String> {
    super::call(
        p,
        "list",
        vec![Dynamic::from(category.to_string()), Dynamic::from(page.max(1) as i64)],
    )
    .map(tracks)
}

pub fn search(p: &Plugin, query: &str, page: u32) -> Result<Vec<OnlineTrack>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    super::call(
        p,
        "search",
        vec![Dynamic::from(q.to_string()), Dynamic::from(page.max(1) as i64)],
    )
    .map(tracks)
}

pub fn download_dir() -> PathBuf {
    crate::settings::get().download_dir
}

fn file_name(t: &OnlineTrack) -> String {
    let s: String = t
        .label()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    let s = if s.is_empty() {
        format!("track {}", t.id)
    } else {
        s
    };
    format!("{}.mp3", s.chars().take(120).collect::<String>())
}

pub fn downloaded(t: &OnlineTrack) -> Option<PathBuf> {
    let f = download_dir().join(file_name(t));
    f.is_file().then_some(f)
}

fn cache_dir(p: &Plugin) -> PathBuf {
    crate::settings::cache_dir().join("plugins").join(&p.id)
}

pub fn fetch(p: &Plugin, t: &OnlineTrack) -> Result<PathBuf, String> {
    if let Some(f) = downloaded(t) {
        return Ok(f);
    }
    let f = cache_dir(p).join(file_name(t));
    if f.is_file() {
        return Ok(f);
    }
    let url = super::call(p, "resolve", vec![Dynamic::from(t.id.clone())])?;
    let url = url
        .as_str()
        .filter(|u| u.starts_with("http"))
        .ok_or_else(|| format!("«{}»: нет ссылки на файл", t.label()))?
        .to_string();
    let resp = super::host::client()
        .get(&url)
        .send()
        .map_err(|e| format!("скачивание: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("скачивание: HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp.bytes().map_err(|e| format!("скачивание: {e}"))?;
    if bytes.len() < 10_000 {
        return Err(format!("«{}»: вместо файла пришло {} байт", t.label(), bytes.len()));
    }
    let d = cache_dir(p);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let tmp = f.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &f).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(f)
}

pub fn download(p: &Plugin, t: &OnlineTrack) -> Result<PathBuf, String> {
    if let Some(f) = downloaded(t) {
        return Ok(f);
    }
    let src = fetch(p, t)?;
    let d = download_dir();
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let f = d.join(file_name(t));
    if std::fs::rename(&src, &f).is_err() {
        std::fs::copy(&src, &f).map_err(|e| format!("{}: {e}", f.display()))?;
        let _ = std::fs::remove_file(&src);
    }
    Ok(f)
}
