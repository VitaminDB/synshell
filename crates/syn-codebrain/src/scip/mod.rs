pub mod import;
pub mod wire;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::GlobalConfig;
use crate::store::Store;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipReport {
    pub documents: usize,
    pub symbols: usize,
    pub refs: usize,
    pub impls: usize,
    pub build_secs: f32,
    pub import_secs: f32,
}

pub fn scip_path(cfg: &GlobalConfig, repo_root: &Path) -> PathBuf {
    cfg.db_path(repo_root).with_extension("scip")
}

pub fn build_scip_file(repo_root: &Path, out: &Path) -> Result<()> {
    let tmp = out.with_extension("scip.part");
    let status = Command::new("nice")
        .args(["-n", "19", "rust-analyzer", "scip"])
        .arg(repo_root)
        .arg("--output")
        .arg(&tmp)
        .arg("--exclude-vendored-libraries")
        .current_dir(repo_root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("rust-analyzer не запустился")?;
    if !status.success() {
        bail!("rust-analyzer scip завершился с ошибкой: {status}");
    }
    std::fs::rename(&tmp, out)?;
    Ok(())
}

pub fn build_and_import(cfg: &GlobalConfig, repo_root: &Path, store: &mut Store) -> Result<ScipReport> {
    let out = scip_path(cfg, repo_root);
    let t = Instant::now();
    build_scip_file(repo_root, &out)?;
    let build_secs = t.elapsed().as_secs_f32();
    let mut rep = import::import_scip_file(store, &out)?;
    rep.build_secs = build_secs;
    Ok(rep)
}

pub fn symbol_crate(symbol: &str) -> Option<&str> {
    symbol.split(' ').nth(2)
}

pub fn symbol_name(symbol: &str) -> &str {
    let desc = symbol.splitn(5, ' ').nth(4).unwrap_or(symbol);
    let mut s = desc.trim_end_matches(['.', '#', '/', '!']);
    if s.ends_with(')') {
        if let Some(open) = s.rfind('(') {
            s = &s[..open];
        }
    }
    let cut = s.rfind(['/', '#', '.', ']']).map(|i| i + 1).unwrap_or(0);
    &s[cut..]
}

pub fn is_type_symbol(symbol: &str) -> bool {
    symbol.ends_with('#')
}

#[cfg(test)]
mod tests;
