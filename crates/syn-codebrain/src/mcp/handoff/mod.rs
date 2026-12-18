use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    ino: u64,
    size: u64,
    mtime_ns: i64,
}

pub struct Binary {
    path: Option<PathBuf>,
    stamp: Option<Stamp>,
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some(Stamp { ino: m.ino(), size: m.size(), mtime_ns: m.mtime() * 1_000_000_000 + m.mtime_nsec() })
}

impl Binary {
    pub fn current() -> Self {
        let path = std::env::current_exe().ok().filter(|p| !p.to_string_lossy().ends_with(" (deleted)"));
        let stamp = path.as_deref().and_then(stamp_of);
        Self { path, stamp }
    }

    pub fn replaced(&self) -> bool {
        match (&self.path, self.stamp) {
            (Some(p), Some(old)) => stamp_of(p).is_some_and(|new| new != old),
            _ => false,
        }
    }

    pub fn restart<R: Read>(&self, pending: &str, reader: &BufReader<R>, dir: &Path) -> std::io::Error {
        let Some(exe) = &self.path else {
            return std::io::Error::other("путь к бинарнику неизвестен");
        };
        let file = dir.join(format!("handoff-{}.jsonl", std::process::id()));
        let mut data = Vec::with_capacity(pending.len() + 1 + reader.buffer().len());
        data.extend_from_slice(pending.as_bytes());
        data.push(b'\n');
        data.extend_from_slice(reader.buffer());
        if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&file, &data)) {
            return e;
        }
        let err = Command::new(exe).arg("mcp").arg("--resume").arg(&file).exec();
        let _ = std::fs::remove_file(&file);
        err
    }
}

pub struct Resume {
    pub lines: Vec<String>,
    pub tail: Vec<u8>,
}

pub fn take_resume(args: &[String]) -> Option<Resume> {
    let i = args.iter().position(|a| a == "--resume")?;
    let file = PathBuf::from(args.get(i + 1)?);
    let data = std::fs::read(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    let cut = data.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
    let lines = data[..cut].lines().map_while(Result::ok).collect();
    Some(Resume { lines, tail: data[cut..].to_vec() })
}

pub fn exec_self(binary: &Binary, args: &[String]) -> std::io::Error {
    match &binary.path {
        Some(exe) => Command::new(exe).args(args).exec(),
        None => std::io::Error::other("путь к бинарнику неизвестен"),
    }
}
