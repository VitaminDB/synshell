use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use synshell_tr::t;

use super::{refresh, run_cli, ProtonState};

const HELPER: &str = include_str!("signin.py");

/// Код входа: один и тот же для обоих видов QR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCode {
    pub code: String,
    pub client: String,
    pub lifetime: Duration,
}

impl QrCode {
    /// Ссылка для камеры телефона: открывает приложение Proton VPN или браузер.
    pub fn link(&self) -> String {
        format!("https://account.proton.me/vpn/tv/code/{}", self.code)
    }

    /// QR «Войти на другом устройстве» для сканера в приложениях Proton
    /// (версия:код:ключ:клиент; ключ пуст — пароль ящика VPN не нужен).
    pub fn transfer(&self) -> String {
        format!("0:{}::{}", self.code, self.client)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrEvent {
    Code(QrCode),
    Confirmed,
    Done(Box<ProtonState>),
    Expired,
    Failed(String),
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Line {
    Code { code: String, client: String, lifetime: u64 },
    Confirmed,
    Done,
    Expired,
    Error { message: String },
}

/// Идущий вход; отменяется явно или при уничтожении.
pub struct QrSignin {
    child: Arc<Mutex<Option<Child>>>,
}

impl QrSignin {
    pub fn cancel(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for QrSignin {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Начинает вход по QR. События приходят из фонового потока; после отмены их нет.
pub fn signin_qr(on_event: impl Fn(QrEvent) + Send + 'static) -> Result<QrSignin, String> {
    let parent = std::process::id();
    let mut cmd = Command::new("/usr/bin/python3");
    cmd.args(["-I", "-c", HELPER]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::other("parent exited"));
            }
            Ok(())
        });
    }
    let child = Arc::new(Mutex::new(None));
    let handle = QrSignin { child: child.clone() };
    let (tx, rx) = std::sync::mpsc::channel();
    // PDEATHSIG привязан к потоку-родителю, поэтому запускает тот же поток, что и читает.
    std::thread::spawn(move || {
        let (out, err) = {
            let mut slot = child.lock().unwrap();
            match cmd.spawn() {
                Ok(mut c) => {
                    let pipes = (c.stdout.take(), c.stderr.take());
                    *slot = Some(c);
                    let _ = tx.send(Ok(()));
                    pipes
                }
                Err(e) => {
                    let _ = tx.send(Err(format!("python3: {e}")));
                    return;
                }
            }
        };
        let errors = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut e) = err {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        let mut last = None;
        for line in BufReader::new(out.expect("stdout piped")).lines().map_while(Result::ok) {
            match serde_json::from_str::<Line>(&line) {
                Ok(Line::Code { code, client, lifetime }) => {
                    on_event(QrEvent::Code(QrCode { code, client, lifetime: Duration::from_secs(lifetime) }));
                }
                Ok(Line::Confirmed) => on_event(QrEvent::Confirmed),
                Ok(end) => last = Some(end),
                Err(_) => tracing::debug!("proton qr: {line}"),
            }
        }
        let stderr = errors.join().unwrap_or_default();
        // Пусто — вход отменён, сообщать некому.
        let Some(mut c) = child.lock().unwrap().take() else { return };
        let _ = c.wait();
        on_event(match last {
            Some(Line::Done) => {
                let _ = run_cli(&["countries", "list"]);
                QrEvent::Done(Box::new(refresh()))
            }
            Some(Line::Expired) => QrEvent::Expired,
            Some(Line::Error { message }) => QrEvent::Failed(message),
            _ => {
                tracing::warn!("proton qr: {stderr}");
                let line = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
                QrEvent::Failed(if line.is_empty() { t!("Вход по QR прервался") } else { line.to_string() })
            }
        });
    });
    rx.recv().map_err(|e| e.to_string())??;
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> QrCode {
        QrCode { code: "ABCD2345".into(), client: "linux-vpn-cli".into(), lifetime: Duration::from_secs(600) }
    }

    #[test]
    fn payload_formats() {
        assert_eq!(code().link(), "https://account.proton.me/vpn/tv/code/ABCD2345");
        assert_eq!(code().transfer(), "0:ABCD2345::linux-vpn-cli");
    }

    #[test]
    fn parses_helper_lines() {
        let l: Line = serde_json::from_str(r#"{"event":"code","code":"ABCD2345","client":"linux-vpn-cli","lifetime":600}"#).unwrap();
        assert_eq!(l, Line::Code { code: "ABCD2345".into(), client: "linux-vpn-cli".into(), lifetime: 600 });
        assert_eq!(serde_json::from_str::<Line>(r#"{"event":"done"}"#).unwrap(), Line::Done);
    }

    /// Живой запрос к Proton: код выдаётся, отмена завершает помощника без событий.
    #[test]
    #[ignore = "нужны сеть и proton-vpn-cli"]
    fn live_code_and_cancel() {
        let (tx, rx) = std::sync::mpsc::channel();
        let s = signin_qr(move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        match rx.recv_timeout(Duration::from_secs(40)).unwrap() {
            QrEvent::Code(c) => assert_eq!(c.code.len(), 8),
            e => panic!("{e:?}"),
        }
        // Дольше шага опроса: неподтверждённый код не считается ошибкой.
        assert!(rx.recv_timeout(Duration::from_secs(8)).is_err());
        s.cancel();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
    }
}
