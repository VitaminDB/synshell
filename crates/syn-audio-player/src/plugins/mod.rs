pub mod host;
pub mod music;

use std::path::{Path, PathBuf};

use rhai::{Dynamic, Engine, Scope};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const BUILTIN_MUSIC_RHAI: &str = include_str!("../../plugins/music.rhai");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: String,
    pub path: Option<PathBuf>,
    pub builtin: bool,
}

fn header(src: &str, key: &str) -> Option<String> {
    let prefix = format!("//! {key}:");
    src.lines()
        .take(24)
        .find_map(|l| l.trim().strip_prefix(&prefix).map(|v| v.trim().to_string()))
        .filter(|v| !v.is_empty())
}

fn parse_meta(id: String, src: &str, path: Option<PathBuf>, builtin: bool) -> Plugin {
    Plugin {
        name: header(src, "name").unwrap_or_else(|| id.clone()),
        kind: header(src, "kind").unwrap_or_else(|| "music".into()),
        description: header(src, "description").unwrap_or_default(),
        id,
        path,
        builtin,
    }
}

pub fn list() -> Vec<Plugin> {
    let mut out = Vec::new();
    let user_dir = crate::settings::plugins_dir();
    let mut has_custom_music = false;
    if let Ok(rd) = std::fs::read_dir(&user_dir) {
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "rhai"))
            .collect();
        files.sort();
        for p in files {
            let Ok(src) = std::fs::read_to_string(&p) else {
                continue;
            };
            let id = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if id == "music" {
                has_custom_music = true;
            }
            out.push(parse_meta(id, &src, Some(p), false));
        }
    }
    if !has_custom_music {
        out.insert(0, parse_meta("music".into(), BUILTIN_MUSIC_RHAI, None, true));
    }
    out
}

pub fn of_kind(kind: &str) -> Vec<Plugin> {
    list().into_iter().filter(|p| p.kind == kind).collect()
}

fn source_of(p: &Plugin) -> Result<String, String> {
    if let Some(path) = &p.path {
        std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
    } else if p.id == "music" {
        Ok(BUILTIN_MUSIC_RHAI.to_string())
    } else {
        Err(format!("Плагин «{}» не найден", p.name))
    }
}

pub fn call(p: &Plugin, func: &str, args: Vec<Dynamic>) -> Result<Value, String> {
    let src = source_of(p)?;
    let mut engine = Engine::new();
    engine.set_max_expr_depths(64, 64);
    engine.set_max_operations(500_000);
    host::register(&mut engine);
    let ast = engine.compile(&src).map_err(|e| format!("Rhai compile: {e}"))?;
    let mut scope = Scope::new();
    let dyn_val: Dynamic = engine
        .call_fn(&mut scope, &ast, func, args)
        .map_err(|e| format!("{}: {e}", p.name))?;
    rhai::serde::from_dynamic(&dyn_val).map_err(|e| format!("Rhai value: {e}"))
}

pub fn ensure_user_dir() -> PathBuf {
    let d = crate::settings::plugins_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn open_plugins_dir() {
    let d = ensure_user_dir();
    let _ = std::process::Command::new("xdg-open").arg(&d).spawn();
}

pub fn export_builtin_if_missing(target_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
    let p = target_dir.join("music.rhai");
    if !p.exists() {
        std::fs::write(&p, BUILTIN_MUSIC_RHAI).map_err(|e| e.to_string())?;
    }
    Ok(p)
}
