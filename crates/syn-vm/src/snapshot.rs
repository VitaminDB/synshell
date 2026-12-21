//! Снимки машины: список, создание, возврат, удаление — общее для CLI, MCP и окна.
//!
//! Запущенная машина — `savevm`/`loadvm`/`delvm` монитора QEMU (с памятью). Выключенная — по дискам:
//! qcow2 — внутренние снимки `qemu-img snapshot`; raw (`.img` машин DOS/Win9x и т. п.) — копии диска
//! рядом с ним в `<диск>.snapshots/<имя>.img` через reflink (`cp --reflink=auto`: на btrfs/XFS копия
//! мгновенная и места не занимает, пока диск не изменится). Переменные UEFI (qcow2) снимаются вместе с дисками.

use crate::model::Vm;
use crate::qmp::{self, Snapshot};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use syngui::t;

pub fn live_blocked(vm: &Vm) -> Option<String> {
    let l = crate::qemu::launched(vm).unwrap_or_else(|| vm.clone());
    if l.gpu_on() || l.has_syn_blk() {
        return Some(t!("выключите машину: снимок на ходу для устройств syn-gpu/syn-blk пока не поддерживается"));
    }
    None
}

pub fn list(vm: &Vm, on: bool) -> Vec<Snapshot> {
    if on {
        let l = crate::qemu::launched(vm).unwrap_or_else(|| vm.clone());
        if !l.has_syn_blk() {
            return qmp::hmp(vm, "info snapshots").map(|s| qmp::parse_snapshots(&s)).unwrap_or_default();
        }
    }
    let Some(d) = vm.disks.first() else { return Vec::new() };
    let disk = vm.disk_path(d);
    if is_qcow2(&disk) {
        let out = Command::new("qemu-img").args(["snapshot", "-l", "-U"]).arg(&disk).output();
        return out.map(|o| qmp::parse_snapshots(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
    }
    raw_list(&disk)
}

pub fn apply(vm: &Vm, on: bool, op: &str, name: &str) -> Result<Vec<String>> {
    let name = name.trim();
    if name.is_empty() {
        bail!("{}", t!("пустое имя снимка"));
    }
    if on {
        if let Some(msg) = live_blocked(vm) {
            bail!("{msg}");
        }
        let c = match op {
            "create" => "savevm",
            "restore" => "loadvm",
            "delete" => "delvm",
            o => bail!("{}", t!("неизвестное действие {o}", o = o)),
        };
        if let Some(raw) = vm.disks.iter().map(|d| vm.disk_path(d)).find(|p| !is_qcow2(p)) {
            bail!("{}", t!("снимок запущенной машины требует дисков qcow2, а {f} — raw: выключите машину (снимок raw-диска делается копией)", f = raw.display()));
        }
        qmp::hmp(vm, &format!("{c} \"{}\"", name.replace('"', "")))?;
        let mut re = Vec::new();
        if op == "restore" {
            // Гость помнит USB на момент снимка, а QEMU держит устройства — переподключить.
            re = crate::devices::replug_usb(vm);
            let _ = crate::qga::sync_time(vm);
        }
        return Ok(re);
    }
    let flag = match op {
        "create" => "-c",
        "restore" => "-a",
        "delete" => "-d",
        o => bail!("{}", t!("неизвестное действие {o}", o = o)),
    };
    let disks: Vec<PathBuf> = vm.disks.iter().map(|d| vm.disk_path(d)).collect();
    if disks.is_empty() {
        bail!("{}", t!("у машины нет дисков — снимать нечего"));
    }
    // Сначала проверить, что действие выполнимо для всех дисков, — чтобы не оставить машину наполовину.
    if op != "create" {
        for d in disks.iter().filter(|d| !is_qcow2(d)) {
            if !raw_file(d, name).exists() {
                bail!("{}", t!("у диска {f} нет снимка «{n}»", f = d.display(), n = name));
            }
        }
    }
    for d in &disks {
        if is_qcow2(d) {
            let o = Command::new("qemu-img").args(["snapshot", flag, name]).arg(d).output()?;
            if !o.status.success() {
                bail!("{}", String::from_utf8_lossy(&o.stderr).trim());
            }
        } else {
            raw_op(d, op, name)?;
        }
    }
    let vars = vm.vars_path();
    if vars.exists() {
        // У переменных UEFI снимка может не быть (сделан до них) — не ошибка.
        let _ = Command::new("qemu-img").args(["snapshot", flag, name]).arg(&vars).output();
    }
    Ok(Vec::new())
}

fn is_qcow2(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "qcow2")
}

/// Каталог снимков raw-диска: рядом с ним, на той же файловой системе (иначе reflink невозможен).
fn raw_dir(disk: &Path) -> PathBuf {
    let mut s = disk.as_os_str().to_owned();
    s.push(".snapshots");
    PathBuf::from(s)
}

fn raw_file(disk: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c == '/' || c == '\0' { '_' } else { c }).collect();
    raw_dir(disk).join(format!("{safe}.img"))
}

fn reflink_copy(from: &Path, to: &Path) -> Result<()> {
    let o = Command::new("cp").arg("--reflink=auto").arg("--sparse=always").arg("--").arg(from).arg(to).output().context("cp")?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}

fn raw_op(disk: &Path, op: &str, name: &str) -> Result<()> {
    let f = raw_file(disk, name);
    match op {
        "create" => {
            if f.exists() {
                bail!("{}", t!("снимок «{n}» уже есть", n = name));
            }
            std::fs::create_dir_all(raw_dir(disk))?;
            let tmp = f.with_extension("img.part");
            reflink_copy(disk, &tmp)?;
            std::fs::rename(&tmp, &f)?;
        }
        "restore" => {
            let tmp = disk.with_extension("img.restore");
            reflink_copy(&f, &tmp)?;
            std::fs::rename(&tmp, disk)?;
        }
        _ => {
            std::fs::remove_file(&f)?;
            let _ = std::fs::remove_dir(raw_dir(disk));
        }
    }
    Ok(())
}

fn raw_list(disk: &Path) -> Vec<Snapshot> {
    let Ok(rd) = std::fs::read_dir(raw_dir(disk)) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, Snapshot)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "img" {
                return None;
            }
            let name = p.file_stem()?.to_string_lossy().into_owned();
            let t = e.metadata().ok()?.modified().ok()?;
            let date = local_date(t);
            Some((t, Snapshot { name, vm_size: "0 B".into(), date }))
        })
        .collect();
    v.sort_by_key(|(t, _)| *t);
    v.into_iter().map(|(_, s)| s).collect()
}

/// «ГГГГ-ММ-ДД ЧЧ:ММ:СС» по местному времени — как дата в `qemu-img snapshot -l`.
fn local_date(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_disk_snapshot_roundtrip() {
        let dir = std::env::temp_dir().join(format!("syn-vm-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("c.img");
        std::fs::write(&disk, b"clean").unwrap();
        raw_op(&disk, "create", "Чистая (тест)").unwrap();
        assert!(raw_op(&disk, "create", "Чистая (тест)").is_err(), "второй снимок с тем же именем");
        let l = raw_list(&disk);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].name, "Чистая (тест)");
        assert_eq!(l[0].date.len(), 19);
        std::fs::write(&disk, b"dirty").unwrap();
        raw_op(&disk, "restore", "Чистая (тест)").unwrap();
        assert_eq!(std::fs::read(&disk).unwrap(), b"clean");
        raw_op(&disk, "delete", "Чистая (тест)").unwrap();
        assert!(raw_list(&disk).is_empty());
        assert!(!raw_dir(&disk).exists(), "пустой каталог снимков убран");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn live_snapshot_blocked_for_syn_gpu_and_syn_blk() {
        let mut vm = crate::model::OsKind::Windows11.preset();
        vm.id = "snap-block-ut".into();
        vm.display = crate::model::DisplayModel::Virtio;
        vm.gpu3d = false;
        vm.disk_bus = crate::model::DiskBus::Sata;
        vm.disks = vec![crate::model::Disk { file: "disk0.qcow2".into(), bus: None }];
        assert!(live_blocked(&vm).is_none());

        vm.display = crate::model::DisplayModel::SynGpu;
        assert!(live_blocked(&vm).is_some());

        vm.display = crate::model::DisplayModel::Virtio;
        vm.disk_bus = crate::model::DiskBus::SynBlk;
        assert!(live_blocked(&vm).is_some());
    }
}
