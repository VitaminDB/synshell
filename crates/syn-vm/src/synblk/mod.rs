pub mod migrate;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use syngui::t;

use crate::model::{DiskBus, Vm};
use crate::qemu;

pub fn pollers(vcpus: u32) -> usize {
    (vcpus as usize).clamp(1, 4)
}

pub fn bin() -> Option<PathBuf> {
    let ok = |p: &Path| p.is_file() || p.is_symlink();
    let mut c = vec![
        PathBuf::from("/usr/bin/syn-blk"),
        PathBuf::from("/usr/lib/syn-blk/syn-blk"),
        PathBuf::from("/usr/lib/syn-gpu/syn-blk"),
    ];
    if let Some(home) = qemu::user_home_dir() {
        c.push(home.join(".local/bin/syn-blk"));
    }
    if let Some(gpu) = qemu::syn_gpu_bin().and_then(|b| std::fs::canonicalize(b).ok()) {
        if let Some(dir) = gpu.parent() {
            c.push(dir.join("syn-blk"));
        }
    }
    c.into_iter().find(|p| ok(p))
}

pub fn has_bios_rom() -> bool {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(b) = bin() {
        if let Some(d) = b.parent() {
            paths.push(d.join("syn-blk-bios.bin"));
        }
        if let Ok(real) = std::fs::canonicalize(&b) {
            if let Some(d) = real.parent() {
                paths.push(d.join("syn-blk-bios.bin"));
            }
        }
    }
    paths.push(PathBuf::from("/usr/lib/syn-blk/syn-blk-bios.bin"));
    paths.push(PathBuf::from("/usr/lib/syn-gpu/syn-blk-bios.bin"));
    paths.into_iter().any(|p| p.is_file())
}

pub fn sock_path(vm: &Vm, idx: usize) -> PathBuf {
    vm.run_dir().join(format!("syn-blk-{idx}.sock"))
}

pub fn pid_path(vm: &Vm, idx: usize) -> PathBuf {
    vm.run_dir().join(format!("syn-blk-{idx}.pid"))
}

pub fn log_path(vm: &Vm, idx: usize) -> PathBuf {
    vm.dir().join(format!("syn-blk-{idx}.log"))
}

pub fn error_path(vm: &Vm) -> PathBuf {
    vm.run_dir().join("syn-blk.error")
}

pub fn take_error(vm: &Vm) -> Option<String> {
    let p = error_path(vm);
    let s = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn pid_alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

fn read_pid(p: &Path) -> Option<i32> {
    std::fs::read_to_string(p).ok()?.trim().parse::<i32>().ok()
}

fn stop_pid(pid: i32) {
    if !pid_alive(pid) {
        return;
    }
    unsafe { libc::kill(pid, libc::SIGTERM) };
    for _ in 0..100 {
        if !pid_alive(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if pid_alive(pid) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
        for _ in 0..20 {
            if !pid_alive(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

pub fn stop_all(vm: &Vm) {
    let run = vm.run_dir();
    let Ok(rd) = std::fs::read_dir(&run) else { return };
    let mut pids = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("syn-blk-") && name.ends_with(".pid") {
            let p = e.path();
            if let Some(pid) = read_pid(&p) {
                pids.push(pid);
            }
            let _ = std::fs::remove_file(&p);
        } else if name.starts_with("syn-blk-") && name.ends_with(".sock") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    for &pid in &pids {
        if pid_alive(pid) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
    for _ in 0..100 {
        if pids.iter().all(|&p| !pid_alive(p)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for &pid in &pids {
        if pid_alive(pid) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    for _ in 0..20 {
        if pids.iter().all(|&p| !pid_alive(p)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub fn start_all(vm: &Vm) -> Result<()> {
    let indices: Vec<usize> = (0..vm.disks.len())
        .filter(|&i| vm.effective_disk_bus(i) == DiskBus::SynBlk)
        .collect();
    if indices.is_empty() {
        return Ok(());
    }
    let bin = bin().context(t!("Нет сервера диска syn-blk (/usr/bin/syn-blk, /usr/lib/syn-blk или ~/.local/bin/syn-blk)"))?;
    let run = vm.run_dir();
    std::fs::create_dir_all(&run)?;
    stop_all(vm);
    let _ = std::fs::remove_file(error_path(vm));
    let n_pollers = pollers(vm.cpus);
    let cache = vm.syn_blk_cache.as_arg();

    for i in indices {
        let img = vm.disk_path(&vm.disks[i]);
        if !img.exists() {
            stop_all(vm);
            bail!("{}", t!("Нет файла диска: {p}", p = img.display()));
        }
        let sock = sock_path(vm, i);
        let pidf = pid_path(vm, i);
        let log = log_path(vm, i);
        let _ = std::fs::remove_file(&sock);
        if let Some(old) = read_pid(&pidf) {
            stop_pid(old);
        }
        let mut c = Command::new(&bin);
        c.arg("--socket")
            .arg(&sock)
            .arg("--image")
            .arg(&img)
            .arg("--cache")
            .arg(cache)
            .arg("--pollers")
            .arg(n_pollers.to_string())
            .arg("--log")
            .arg(&log)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt;
            unsafe {
                c.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }
        let mut child = match c.spawn().with_context(|| bin.display().to_string()) {
            Ok(ch) => ch,
            Err(e) => {
                stop_all(vm);
                return Err(e);
            }
        };
        let _ = std::fs::write(&pidf, child.id().to_string());
        let mut ready = false;
        for _ in 0..100 {
            if sock.exists() {
                ready = true;
                break;
            }
            if let Some(st) = child.try_wait()? {
                let tail = read_log_tail(&log, 6);
                stop_all(vm);
                bail!("{}", t!("Сервер syn-blk (диск {i}) завершился ({st}): {tail}", i = i, st = st, tail = tail));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !ready {
            stop_all(vm);
            bail!("{}", t!("Сервер syn-blk (диск {i}) не открыл сокет за 5 с — журнал: {p}", i = i, p = log.display()));
        }
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

fn read_log_tail(log: &Path, lines: usize) -> String {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .rev()
        .take(lines)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn watch(vm: &Vm) {
    let watched: Vec<(usize, i32)> = (0..vm.disks.len())
        .filter(|&i| vm.effective_disk_bus(i) == DiskBus::SynBlk)
        .filter_map(|i| read_pid(&pid_path(vm, i)).map(|p| (i, p)))
        .collect();
    if watched.is_empty() {
        return;
    }
    let mut reported: Vec<usize> = Vec::new();
    while qemu::pid(vm).is_some() {
        for &(idx, pid) in &watched {
            if !reported.contains(&idx) && !pid_alive(pid) {
                reported.push(idx);
                let tail = read_log_tail(&log_path(vm, idx), 6);
                let msg = if tail.is_empty() {
                    t!("Сервер диска syn-blk (диск {i}, pid {pid}) аварийно завершился при работающей машине", i = idx, pid = pid)
                } else {
                    t!("Сервер диска syn-blk (диск {i}) аварийно завершился: {tail}", i = idx, tail = tail)
                };
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(vm.dir().join("qemu.log")) {
                    let _ = writeln!(f, "syn-blk[{idx}]: {msg}");
                }
                let _ = std::fs::write(error_path(vm), &msg);
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    for (idx, pid) in watched {
        stop_pid(pid);
        let pidf = pid_path(vm, idx);
        if read_pid(&pidf) == Some(pid) {
            let _ = std::fs::remove_file(&pidf);
            let _ = std::fs::remove_file(sock_path(vm, idx));
        }
    }
}
