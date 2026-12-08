mod msys2;
mod winbindex;

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;

use crate::db::Db;
use crate::install::Progress;
use crate::pe::Arch;

pub fn fetch_dll_bytes(dll: &str, arch: Arch, report: &mut dyn FnMut(Progress)) -> Result<Option<Vec<u8>>> {
    if let Ok(Some(bytes)) = winbindex::fetch(dll, arch, report) {
        return Ok(Some(bytes));
    }
    if let Ok(Some(bytes)) = msys2::fetch(dll, arch, report) {
        return Ok(Some(bytes));
    }
    Ok(None)
}

fn is_system_or_present(wine_dirs: &[PathBuf], arch: Arch, dll: &str) -> bool {
    let lower = dll.to_ascii_lowercase();
    lower.starts_with("api-ms-win-")
        || lower.starts_with("ext-ms-win-")
        || crate::store::find_dll(arch, &lower).is_some()
        || crate::store::wine_has(wine_dirs, arch, &lower)
}

pub fn install_dll_recursive(
    db: &Db,
    dll: &str,
    arch: Arch,
    report: &mut dyn FnMut(Progress),
) -> Result<Vec<PathBuf>> {
    let wine_dirs = crate::store::wine_dirs();
    let mut written = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: Vec<(String, u8)> = vec![(dll.to_ascii_lowercase(), 0)];

    while let Some((cur, depth)) = queue.pop() {
        if !visited.insert(cur.clone()) || depth > 4 {
            continue;
        }
        if crate::store::find_dll(arch, &cur).is_some() {
            continue;
        }
        if let Some(pkg) = db.for_dll(&cur, arch) {
            if let Ok(files) = crate::install::install(db, &[(pkg.id.clone(), arch)], report) {
                written.extend(files);
                continue;
            }
        }
        let Some(bytes) = fetch_dll_bytes(&cur, arch, report)? else {
            if depth == 0 {
                return Ok(Vec::new());
            }
            continue;
        };
        let imports = crate::pe::parse(&bytes).map(|i| i.imports).unwrap_or_default();
        let path = crate::install::put(arch, &cur, &bytes)?;
        written.push(path);
        for imp in imports {
            if !is_system_or_present(&wine_dirs, arch, &imp) {
                queue.push((imp, depth + 1));
            }
        }
    }
    Ok(written)
}
