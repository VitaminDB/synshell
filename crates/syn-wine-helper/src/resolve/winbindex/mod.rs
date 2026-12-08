use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use anyhow::{bail, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use syngui::t;

use crate::install::Progress;
use crate::pe::Arch;

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "fileInfo")]
    file_info: Option<FileInfo>,
}

#[derive(Deserialize)]
struct FileInfo {
    sha256: Option<String>,
    size: Option<u64>,
    #[serde(rename = "machineType")]
    machine_type: Option<u16>,
    timestamp: Option<u64>,
    #[serde(rename = "virtualSize")]
    virtual_size: Option<u64>,
    #[serde(rename = "signingStatus")]
    signing_status: Option<String>,
}

struct Candidate {
    sha256: String,
    size: u64,
    timestamp: u64,
    virtual_size: u64,
    signed: bool,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .user_agent("syn-wine-helper")
        .build()
        .into()
}

fn machine_code(arch: Arch) -> u16 {
    match arch {
        Arch::X86 => 332,
        Arch::X64 => 34404,
    }
}

fn symbol_url(dll_lower: &str, c: &Candidate) -> String {
    format!(
        "https://msdl.microsoft.com/download/symbols/{dll_lower}/{:08X}{:X}/{dll_lower}",
        c.timestamp, c.virtual_size
    )
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn download_bytes(url: &str, expected_size: u64, expected_sha256: &str, dll: &str, report: &mut dyn FnMut(Progress)) -> Result<Vec<u8>> {
    let mut resp = agent().get(url).call()?;
    let mut reader = resp.body_mut().with_config().limit(expected_size + 1).reader();
    let mut out = Vec::with_capacity(expected_size.min(64 * 1024 * 1024) as usize);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32768];
    let mb = |b: u64| synshell_common::decimal(b as f64 / 1048576.0, 1);
    let stage = t!("{dll}: скачивание с Microsoft", dll = dll);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.extend_from_slice(&buf[..n]);
        let got = out.len() as u64;
        let frac = if expected_size > 0 { Some((got as f32 / expected_size as f32).clamp(0.0, 1.0)) } else { None };
        report(Progress {
            stage: stage.clone(),
            text: t!("{dll}: скачивание {got} из {total} МБ", dll = dll, got = mb(got), total = mb(expected_size)),
            frac,
        });
    }
    let sum = hex(&hasher.finalize());
    if out.len() as u64 != expected_size || !sum.eq_ignore_ascii_case(expected_sha256) {
        bail!("checksum mismatch for {dll}");
    }
    Ok(out)
}

pub fn fetch(dll: &str, arch: Arch, report: &mut dyn FnMut(Progress)) -> Result<Option<Vec<u8>>> {
    let dll_lower = dll.to_ascii_lowercase();
    let stage = t!("{dll}: поиск в WinBindex", dll = &dll_lower);
    report(Progress { stage: stage.clone(), text: stage, frac: None });
    let index_url = format!("https://winbindex.m417z.com/data/by_filename_compressed/{dll_lower}.json.gz");
    let mut resp = match agent().get(&index_url).call() {
        Ok(r) => r,
        Err(_) => return Ok(None),
    };
    let mut gz_bytes = Vec::new();
    resp.body_mut().with_config().limit(32 * 1024 * 1024).reader().read_to_end(&mut gz_bytes)?;
    let mut dec = GzDecoder::new(gz_bytes.as_slice());
    let mut json_str = String::new();
    dec.read_to_string(&mut json_str)?;
    let entries: HashMap<String, Entry> = serde_json::from_str(&json_str)?;
    let want_machine = machine_code(arch);
    let mut cands: Vec<Candidate> = entries
        .into_values()
        .filter_map(|e| e.file_info)
        .filter_map(|fi| {
            if fi.machine_type != Some(want_machine) {
                return None;
            }
            let sha256 = fi.sha256?;
            let size = fi.size?;
            let timestamp = fi.timestamp?;
            let virtual_size = fi.virtual_size?;
            if sha256.len() != 64 || size == 0 || timestamp == 0 || virtual_size == 0 {
                return None;
            }
            let signed = fi.signing_status.as_deref() == Some("Signed");
            Some(Candidate { sha256, size, timestamp, virtual_size, signed })
        })
        .collect();
    if cands.is_empty() {
        return Ok(None);
    }
    cands.sort_by(|a, b| b.signed.cmp(&a.signed).then(b.timestamp.cmp(&a.timestamp)));
    for c in cands.iter().take(4) {
        let url = symbol_url(&dll_lower, c);
        if let Ok(bytes) = download_bytes(&url, c.size, &c.sha256, &dll_lower, report) {
            if let Some(info) = crate::pe::parse(&bytes) {
                if info.is_dll && info.arch() == Some(arch) {
                    return Ok(Some(bytes));
                }
            }
        }
    }
    Ok(None)
}
