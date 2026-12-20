use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::config::{socket_path, AgentKind};
use crate::protocol::{ModelOption, Request, Response, SessionInfo, Status, UsageReport};

pub fn request(req: &Request) -> Result<Response, String> {
    let s = UnixStream::connect(socket_path())
        .map_err(|e| format!("служба syncourier не запущена: {e}"))?;
    let timeout = match req {
        Request::SendFile { .. } => Duration::from_secs(600),
        Request::Usage { .. } | Request::Models { .. } | Request::Sessions => Duration::from_secs(25),
        _ => Duration::from_secs(10),
    };
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    (&s).write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    BufReader::new(&s)
        .read_line(&mut out)
        .map_err(|e| e.to_string())?;
    let r: Response = serde_json::from_str(&out).map_err(|e| format!("ответ службы: {e}"))?;
    match (&r.ok, &r.error) {
        (false, Some(e)) => Err(e.clone()),
        _ => Ok(r),
    }
}

pub fn status() -> Result<Status, String> {
    request(&Request::Status)?
        .status
        .ok_or_else(|| "нет состояния".into())
}

pub fn sessions() -> Result<Vec<SessionInfo>, String> {
    request(&Request::Sessions)?
        .sessions
        .ok_or_else(|| "нет списка сессий".into())
}

pub fn usage(force: bool) -> Result<UsageReport, String> {
    request(&Request::Usage { force })?
        .usage
        .ok_or_else(|| "нет данных usage".into())
}

pub fn models(engine: Option<AgentKind>) -> Result<Vec<ModelOption>, String> {
    request(&Request::Models { engine })?
        .models
        .ok_or_else(|| "нет списка моделей".into())
}
