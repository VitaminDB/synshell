use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use syngui::t;

use crate::install::Progress;
use crate::pe::Arch;
use crate::unpack::{self, Flow};

const REPO_URLS: [&str; 2] = ["https://repo.msys2.org/mingw", "https://mirror.msys2.org/mingw"];
const INDEX_TTL: Duration = Duration::from_secs(24 * 3600);

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(90)))
        .user_agent("syn-wine-helper")
        .build()
        .into()
}

fn repo_name(arch: Arch) -> &'static str {
    match arch {
        Arch::X86 => "mingw32",
        Arch::X64 => "ucrt64",
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn ensure_index(repo: &str, report: &mut dyn FnMut(Progress)) -> Result<PathBuf> {
    let dir = crate::store::cache_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("msys2-{repo}.files"));
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 0 {
            if let Ok(mod_t) = meta.modified() {
                if SystemTime::now().duration_since(mod_t).unwrap_or(INDEX_TTL) < INDEX_TTL {
                    return Ok(path);
                }
            }
        }
    }
    let stage = t!("MSYS2 ({repo}): загрузка индекса", repo = repo);
    report(Progress { stage: stage.clone(), text: stage, frac: None });
    for base in REPO_URLS {
        let url = format!("{base}/{repo}/{repo}.files");
        let Ok(mut resp) = agent().get(&url).call() else { continue };
        let part = path.with_extension("part");
        let Ok(mut out) = std::fs::File::create(&part) else { continue };
        let mut reader = resp.body_mut().with_config().limit(64 * 1024 * 1024).reader();
        if std::io::copy(&mut reader, &mut out).is_ok() {
            drop(out);
            std::fs::rename(&part, &path)?;
            return Ok(path);
        }
        let _ = std::fs::remove_file(&part);
    }
    if path.is_file() {
        return Ok(path);
    }
    bail!("failed to download MSYS2 index for {repo}")
}

fn parse_octal(field: &[u8]) -> usize {
    let s = std::str::from_utf8(field).unwrap_or("").trim_matches(|c: char| c == '\0' || c == ' ');
    usize::from_str_radix(s, 8).unwrap_or(0)
}

fn parse_desc_field(desc: &str, key: &str) -> Option<String> {
    let mut lines = desc.lines();
    while let Some(l) = lines.next() {
        if l.trim() == key {
            return lines.next().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        }
    }
    None
}

struct PkgHit {
    filename: String,
    sha256: String,
}

fn find_in_index(index_path: &PathBuf, repo: &str, dll_lower: &str) -> Result<Option<PkgHit>> {
    let f = std::fs::File::open(index_path)?;
    let mut dec = zstd::stream::read::Decoder::new(f)?;
    let needle = format!("{repo}/bin/{dll_lower}");
    let mut matched_pkg: Option<String> = None;
    let mut descs: HashMap<String, String> = HashMap::new();
    let mut hdr = [0u8; 512];
    loop {
        if dec.read_exact(&mut hdr).is_err() {
            break;
        }
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        let name_end = hdr[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = String::from_utf8_lossy(&hdr[..name_end]).into_owned();
        let size = parse_octal(&hdr[124..136]);
        let pad = (512 - (size % 512)) % 512;
        let is_files = name.ends_with("/files");
        let is_desc = name.ends_with("/desc");
        if (is_files || is_desc) && size <= 8 * 1024 * 1024 {
            let mut body = vec![0u8; size];
            dec.read_exact(&mut body)?;
            if pad > 0 {
                let mut skip = [0u8; 512];
                dec.read_exact(&mut skip[..pad])?;
            }
            let text = String::from_utf8_lossy(&body);
            if let Some((pkg_dir, _)) = name.rsplit_once('/') {
                if is_files && matched_pkg.is_none() {
                    if text.lines().any(|l| l.trim().eq_ignore_ascii_case(&needle)) {
                        matched_pkg = Some(pkg_dir.to_string());
                        if let Some(d) = descs.get(pkg_dir) {
                            if let (Some(filename), Some(sha256)) = (parse_desc_field(d, "%FILENAME%"), parse_desc_field(d, "%SHA256SUM%")) {
                                return Ok(Some(PkgHit { filename, sha256 }));
                            }
                        }
                    }
                } else if is_desc {
                    if matched_pkg.as_deref() == Some(pkg_dir) {
                        if let (Some(filename), Some(sha256)) = (parse_desc_field(&text, "%FILENAME%"), parse_desc_field(&text, "%SHA256SUM%")) {
                            return Ok(Some(PkgHit { filename, sha256 }));
                        }
                    } else if matched_pkg.is_none() {
                        descs.insert(pkg_dir.to_string(), text.into_owned());
                    }
                }
            }
        } else {
            let mut rem = size + pad;
            let mut sink = [0u8; 4096];
            while rem > 0 {
                let take = rem.min(sink.len());
                dec.read_exact(&mut sink[..take])?;
                rem -= take;
            }
        }
    }
    Ok(None)
}

fn download_pkg(repo: &str, hit: &PkgHit, dll: &str, report: &mut dyn FnMut(Progress)) -> Result<Vec<u8>> {
    let cache = crate::store::cache_dir().join(format!("msys2-{}-{}", &hit.sha256[..12.min(hit.sha256.len())], hit.filename));
    if cache.is_file() {
        if let Ok(bytes) = std::fs::read(&cache) {
            let sum = hex(&Sha256::digest(&bytes));
            if sum.eq_ignore_ascii_case(&hit.sha256) {
                return Ok(bytes);
            }
        }
    }
    let stage = t!("{dll}: скачивание {file}", dll = dll, file = &hit.filename);
    report(Progress { stage: stage.clone(), text: stage, frac: None });
    for base in REPO_URLS {
        let url = format!("{base}/{repo}/{}", hit.filename);
        let Ok(mut resp) = agent().get(&url).call() else { continue };
        let mut out = Vec::new();
        let mut reader = resp.body_mut().with_config().limit(128 * 1024 * 1024).reader();
        if reader.read_to_end(&mut out).is_ok() {
            let sum = hex(&Sha256::digest(&out));
            if sum.eq_ignore_ascii_case(&hit.sha256) {
                let part = cache.with_extension("part");
                if let Ok(mut f) = std::fs::File::create(&part) {
                    if f.write_all(&out).is_ok() {
                        let _ = std::fs::rename(&part, &cache);
                    }
                }
                return Ok(out);
            }
        }
    }
    bail!("failed to download MSYS2 package {}", hit.filename)
}

pub fn fetch(dll: &str, arch: Arch, report: &mut dyn FnMut(Progress)) -> Result<Option<Vec<u8>>> {
    let dll_lower = dll.to_ascii_lowercase();
    let repo = repo_name(arch);
    let index = ensure_index(repo, report)?;
    let stage = t!("{dll}: поиск в MSYS2 ({repo})", dll = &dll_lower, repo = repo);
    report(Progress { stage: stage.clone(), text: stage, frac: None });
    let Some(hit) = find_in_index(&index, repo, &dll_lower)? else {
        return Ok(None);
    };
    let pkg_bytes = download_pkg(repo, &hit, &dll_lower, report)?;
    let stage = t!("{dll}: распаковка", dll = &dll_lower);
    report(Progress { stage: stage.clone(), text: stage, frac: None });
    let mut found: Option<Vec<u8>> = None;
    unpack::walk(&hit.filename, &pkg_bytes, &mut |path, blob| {
        let member = path.rsplit('!').next().unwrap_or(path);
        let fname = member.rsplit('/').next().unwrap_or(member);
        if fname.eq_ignore_ascii_case(&dll_lower) {
            if let Some(info) = crate::pe::parse(blob) {
                if info.is_dll && info.arch() == Some(arch) {
                    found = Some(blob.to_vec());
                    return Flow::Stop;
                }
            }
        }
        Flow::Continue
    });
    Ok(found)
}
