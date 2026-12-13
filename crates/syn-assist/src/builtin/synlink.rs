//! Полный инструмент `synlink`: мост к `synlink mcp` (stdio JSON-RPC 2.0).
//!
//! Даёт агенту все 21 действие `synlink` на компьютере (`local`), телефоне
//! (`phone`) и в песочнице (`sandbox`): снимки экрана и окон, UI-дерево и OCR,
//! клики/жесты/набор текста/горячие клавиши, действия композитора, ожидание
//! окон, запись экрана, выполнение команд, журналы, уведомления и файлы.
//!
//! Подпроцесс `synlink mcp` держится живым между вызовами, чтобы сохранялись
//! масштаб последнего снимка (для координат `tap`/`swipe`/`scroll`) и активные
//! записи экрана (`record`). При обрыве перезапускается автоматически.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use base64::Engine;
use serde_json::{json, Value};
use synshell_tr::t;

use crate::tools::{need_str, str_arg, Danger, Tool, ToolOutput, ToolResult};

const OPS: &[&str] = &[
    "help",
    "devices",
    "screenshot",
    "tap",
    "long_press",
    "swipe",
    "pinch",
    "scroll",
    "type_text",
    "key",
    "action",
    "windows",
    "sandbox",
    "ui",
    "press",
    "wait",
    "exec",
    "logs",
    "notifications",
    "read_file",
    "write_file",
    "record",
];

struct McpProc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Drop for McpProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl McpProc {
    fn spawn() -> Result<Self, String> {
        let bin = resolve_synlink();
        let mut child = Command::new(&bin)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        let stdin = child.stdin.take().ok_or("synlink mcp: нет stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("synlink mcp: нет stdout")?);
        let mut proc = Self { child, stdin, stdout, next_id: 1 };
        // MCP handshake (initialize).
        let _ = proc.rpc("initialize", json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "syn-assist", "version": env!("CARGO_PKG_VERSION") }
        }))?;
        Ok(proc)
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{line}").map_err(|e| format!("synlink mcp write: {e}"))?;
        self.stdin.flush().map_err(|e| format!("synlink mcp flush: {e}"))?;
        let mut resp = String::new();
        let n = self.stdout.read_line(&mut resp).map_err(|e| format!("synlink mcp read: {e}"))?;
        if n == 0 {
            return Err("synlink mcp завершился".into());
        }
        let v: Value = serde_json::from_str(&resp).map_err(|e| format!("synlink mcp json: {e}"))?;
        if let Some(err) = v.get("error") {
            let msg = err.get("message").and_then(Value::as_str).unwrap_or("ошибка synlink");
            return Err(msg.to_string());
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
}

fn resolve_synlink() -> PathBuf {
    let extra = [
        super::home().join(".local/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(extra)
        .map(|d| d.join("synlink"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("synlink"))
}

pub fn available() -> bool {
    resolve_synlink().is_file() || super::which("synlink")
}

/// Извлечь аргументы для `synlink mcp tools/call`: поддерживаем и вложенный
/// объект `args`, и плоские поля верхнего уровня (кроме `op`), чтобы локальные
/// модели не ошибались в уровне вложенности.
fn extract_arguments(input: &Value) -> Value {
    let mut map = serde_json::Map::new();
    if let Some(obj) = input.get("args").and_then(Value::as_object) {
        for (k, v) in obj {
            map.insert(k.clone(), v.clone());
        }
    }
    if let Some(obj) = input.as_object() {
        for (k, v) in obj {
            if k != "op" && k != "args" {
                map.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    Value::Object(map)
}

fn save_shot_png(b64: &str) -> Result<PathBuf, String> {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("base64 снимка: {e}"))?;
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("synlink-shot-{ts}-{n}.png"));
    std::fs::write(&path, &bytes).map_err(|e| format!("запись снимка: {e}"))?;
    Ok(path)
}

pub struct SynlinkTool {
    proc: Mutex<Option<McpProc>>,
}

impl Default for SynlinkTool {
    fn default() -> Self {
        Self { proc: Mutex::new(None) }
    }
}

impl SynlinkTool {
    fn list_tools(&self) -> Result<Value, String> {
        let mut guard = self.proc.lock().map_err(|_| "synlink: состояние повреждено".to_string())?;
        for attempt in 0..2 {
            if guard.is_none() {
                *guard = Some(McpProc::spawn()?);
            }
            let proc = guard.as_mut().unwrap();
            match proc.rpc("tools/list", json!({})) {
                Ok(v) => return Ok(v),
                Err(e) if attempt == 0 && e.contains("synlink mcp") => {
                    *guard = None;
                }
                Err(e) => return Err(e),
            }
        }
        Err("synlink mcp не отвечает".into())
    }

    fn call(&self, op: &str, arguments: Value) -> Result<Value, String> {
        let mut guard = self.proc.lock().map_err(|_| "synlink: состояние повреждено".to_string())?;
        for attempt in 0..2 {
            if guard.is_none() {
                *guard = Some(McpProc::spawn()?);
            }
            let proc = guard.as_mut().unwrap();
            match proc.rpc("tools/call", json!({ "name": op, "arguments": arguments })) {
                Ok(v) => return Ok(v),
                Err(e) if attempt == 0 && e.contains("synlink mcp") => {
                    *guard = None;
                }
                Err(e) => return Err(e),
            }
        }
        Err("synlink mcp не отвечает".into())
    }
}

impl Tool for SynlinkTool {
    fn name(&self) -> &'static str {
        "synlink"
    }

    fn group(&self) -> &'static str {
        "synlink"
    }

    fn stateful(&self) -> bool {
        true
    }

    fn description(&self) -> String {
        "Полное управление устройствами synshell (local — этот компьютер, phone — телефон, sandbox — изолированная песочница) через synlink. \
         Операции: sandbox ({action: 'start'|'stop'|'list'} — изолированная Wayland-сессия для проверки GUI без помех пользователю; внутри device='sandbox', GUI запускать через exec с setsid -f … >/dev/null 2>&1), \
         windows ({device, filter?}), wait ({device, window, gone?, timeout_s?} — ждать окно вместо sleep), \
         screenshot ({device, window?, offscreen?, max_size?} — снимок экрана или ОДНОГО окна; window = часть app_id/заголовка, 'id:N', 'pid:N' или число N; координаты жестов — в пикселях последнего снимка), \
         ui ({device, window, filter?, role?, ocr?} — элементы окна: syngui, Wine, AT-SPI или OCR), \
         press ({device, window, text|describe, action?, value?} — нажать элемент по тексту/описанию), \
         tap ({device, x, y, action?: 'click'|'double'|'right'|'hover', mods?} — клик по координатам последнего screenshot, без window), \
         long_press, swipe, pinch, scroll, type_text ({device, text}), key ({device, combo}), action, exec ({device, command, cwd?, timeout_s?}), \
         logs, notifications, read_file, write_file, record, devices, help ({op?} — точные параметры операций из MCP)."
            .into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "op": {
                    "type": "string",
                    "enum": OPS,
                    "description": "Операция synlink (help — подробная схема параметров)"
                },
                "args": {
                    "type": "object",
                    "description": "Параметры операции (device: 'local'|'sandbox'|'phone', window: 'app_id'|'id:N'|'pid:N'|N, x, y, text, combo, command, action и т.д.); можно передавать и на верхнем уровне."
                }
            },
            "required": ["op"]
        })
    }

    fn danger(&self, args: &Value) -> Danger {
        let op = str_arg(args, "op").unwrap_or("");
        match op {
            "help" | "devices" | "screenshot" | "windows" | "ui" | "wait" | "logs" | "notifications" | "read_file" => Danger::Safe,
            "sandbox" => {
                let p = extract_arguments(args);
                if p.get("action").and_then(Value::as_str) == Some("list") {
                    Danger::Safe
                } else {
                    Danger::Confirm
                }
            }
            _ => Danger::Confirm,
        }
    }

    fn summary(&self, args: &Value) -> String {
        let op = str_arg(args, "op").unwrap_or("?");
        let p = extract_arguments(args);
        let dev = p.get("device").and_then(Value::as_str).unwrap_or("");
        if dev.is_empty() {
            t!("synlink: {op}", op = op)
        } else {
            t!("synlink: {op} ({dev})", op = op, dev = dev)
        }
    }

    fn run(&self, args: &Value) -> ToolResult {
        let op = need_str(args, "op")?;
        if !OPS.contains(&op) {
            return Err(format!("неизвестная операция synlink «{op}» (доступны: {})", OPS.join(", ")));
        }
        let params = extract_arguments(args);
        if op == "help" {
            let filter = params.get("op").or_else(|| params.get("name")).and_then(Value::as_str).unwrap_or("").trim();
            let list = self.list_tools()?;
            let mut out = String::new();
            if let Some(tools) = list.get("tools").and_then(Value::as_array) {
                for t in tools {
                    let name = t.get("name").and_then(Value::as_str).unwrap_or("");
                    if !filter.is_empty() && name != filter {
                        continue;
                    }
                    let desc = t.get("description").and_then(Value::as_str).unwrap_or("");
                    let props = t.get("inputSchema").and_then(|s| s.get("properties")).and_then(Value::as_object);
                    let req: Vec<&str> = t.get("inputSchema").and_then(|s| s.get("required")).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                    let params_s = props
                        .map(|m| {
                            m.iter()
                                .map(|(k, v)| {
                                    let ty = v.get("type").and_then(Value::as_str).unwrap_or("any");
                                    let mark = if req.contains(&k.as_str()) { "*" } else { "" };
                                    let d = v.get("description").and_then(Value::as_str).unwrap_or("");
                                    if d.is_empty() { format!("{k}{mark}: {ty}") } else { format!("{k}{mark}: {ty} ({d})") }
                                })
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .unwrap_or_default();
                    out.push_str(&format!("- {name}: {desc}\n  args: {params_s}\n"));
                }
            }
            return Ok(ToolOutput::text(if out.is_empty() { format!("операция «{filter}» не найдена") } else { out }));
        }
        let result = self.call(op, params)?;
        let is_error = result.get("isError").and_then(Value::as_bool).unwrap_or(false);
        let mut texts: Vec<String> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        if let Some(items) = result.get("content").and_then(Value::as_array) {
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(s) = item.get("text").and_then(Value::as_str) {
                            if !s.trim().is_empty() {
                                texts.push(s.to_string());
                            }
                        }
                    }
                    Some("image") => {
                        if let Some(data) = item.get("data").and_then(Value::as_str) {
                            match save_shot_png(data) {
                                Ok(p) => {
                                    texts.push(format!("[снимок экрана: {}]", p.display()));
                                    files.push(p);
                                }
                                Err(e) => texts.push(format!("[ошибка сохранения снимка: {e}]")),
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let text = if texts.is_empty() { "ок".to_string() } else { texts.join("\n") };
        if is_error {
            Err(text)
        } else {
            Ok(ToolOutput { text, files })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_args_supports_nested_and_flat() {
        let nested = json!({ "op": "tap", "args": { "device": "local", "x": 10, "y": 20 } });
        assert_eq!(extract_arguments(&nested), json!({ "device": "local", "x": 10, "y": 20 }));

        let flat = json!({ "op": "tap", "device": "phone", "x": 5, "y": 6 });
        assert_eq!(extract_arguments(&flat), json!({ "device": "phone", "x": 5, "y": 6 }));
    }

    #[test]
    fn danger_classification() {
        let tool = SynlinkTool::default();
        assert_eq!(tool.danger(&json!({ "op": "devices" })), Danger::Safe);
        assert_eq!(tool.danger(&json!({ "op": "screenshot", "device": "local" })), Danger::Safe);
        assert_eq!(tool.danger(&json!({ "op": "sandbox", "action": "list" })), Danger::Safe);
        assert_eq!(tool.danger(&json!({ "op": "tap", "device": "local", "x": 1, "y": 1 })), Danger::Confirm);
        assert_eq!(tool.danger(&json!({ "op": "exec", "device": "phone", "command": "ls" })), Danger::Confirm);
    }
}
