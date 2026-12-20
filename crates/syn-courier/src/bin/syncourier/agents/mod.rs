pub mod agy;
pub mod claude;
pub mod local;
pub mod registry;
pub mod store;
pub mod usage;

use std::path::PathBuf;

pub use registry::{Registry, TurnEvent};

pub fn resolve_program(name: &str, extra_dirs: &[&str]) -> PathBuf {
    if name.contains('/') {
        return syn_courier::expand_home(name);
    }
    let path = std::env::var("PATH").unwrap_or_default();
    let extra = extra_dirs.iter().map(|d| syn_courier::expand_home(d));
    std::env::split_paths(&path)
        .chain(extra)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| name.into())
}
