use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use syngui::async_runtime::run_on_main_thread;

use crate::library::Track;
use crate::state::St;

pub struct InstanceLock {
    path: PathBuf,
    listener: Option<UnixListener>,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    base.join("syn-audio-player.sock")
}

pub enum Acquire {
    Primary(InstanceLock),
    Forwarded,
}

pub fn acquire(files: &[PathBuf]) -> Acquire {
    let path = socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let payload = serde_json::to_string(files).unwrap_or_else(|_| "[]".into());
        if writeln!(stream, "{payload}").is_ok() {
            let _ = stream.flush();
            let mut ack = String::new();
            let mut reader = BufReader::new(stream);
            if reader.read_line(&mut ack).is_ok() && ack.trim() == "ok" {
                return Acquire::Forwarded;
            }
        }
    }

    let _ = std::fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(listener) => Acquire::Primary(InstanceLock {
            path,
            listener: Some(listener),
        }),
        Err(e) => {
            tracing::warn!("single instance bind {}: {e}", path.display());
            Acquire::Primary(InstanceLock {
                path,
                listener: None,
            })
        }
    }
}

pub fn start_listener(lock: &mut InstanceLock, st: St) {
    let Some(listener) = lock.listener.take() else {
        return;
    };
    std::thread::Builder::new()
        .name("sap-instance".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                handle_client(conn, st);
            }
        })
        .ok();
}

fn handle_client(mut stream: UnixStream, st: St) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut line = String::new();
    let files: Vec<PathBuf> = {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut line).is_err() {
            return;
        }
        serde_json::from_str(line.trim()).unwrap_or_default()
    };
    let _ = writeln!(stream, "ok");
    let _ = stream.flush();

    run_on_main_thread(move || {
        if files.is_empty() {
            st.notify("Плеер уже запущен");
            return;
        }
        let first = files[0].clone();
        st.tracks.update(|v| {
            for f in &files {
                if !v.iter().any(|t| &t.path == f) {
                    v.insert(0, Track::from_path(f.clone()));
                }
            }
        });
        st.queue.set(files.clone());
        crate::player::probe_all(st, files);
        crate::player::play_path(st, first);
    });
}
