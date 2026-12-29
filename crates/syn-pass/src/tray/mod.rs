//! Значок в системном лотке: любой щелчок показывает окно «Паролей».
//! Меню нет — всё нужное есть в самом окне.

use std::process::{Command, Stdio};
use std::sync::Arc;

use syngui::t;
use zbus::interface;
use zbus::zvariant::OwnedObjectPath;

use crate::secrets::dbus::SecretState;

pub const ITEM_PATH: &str = "/StatusNotifierItem";
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// Переменные графического сеанса, без которых окно не открыть.
fn is_session_var(k: &str) -> bool {
    matches!(k, "WAYLAND_DISPLAY" | "DISPLAY" | "XAUTHORITY" | "LANG" | "LC_ALL" | "LC_MESSAGES" | "LANGUAGE" | "PATH")
        || ["XDG_", "SYNSHELL_", "SYNGUI_", "QT_", "GTK_", "XCURSOR_"].iter().any(|p| k.starts_with(p))
}

fn session_vars(environ: &[u8]) -> Vec<(String, String)> {
    environ
        .split(|b| *b == 0)
        .filter_map(|kv| std::str::from_utf8(kv).ok()?.split_once('='))
        .filter(|(k, _)| is_session_var(k))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Окружение оболочки, которая рисует лоток. Службу мог запустить D-Bus до
/// входа в графический сеанс — своего `WAYLAND_DISPLAY` у неё тогда нет.
async fn shell_env(conn: &zbus::Connection) -> Vec<(String, String)> {
    let pid = async {
        let proxy = zbus::fdo::DBusProxy::new(conn).await.ok()?;
        proxy.get_connection_unix_process_id(WATCHER_NAME.try_into().ok()?).await.ok()
    };
    let Some(pid) = pid.await else { return Vec::new() };
    std::fs::read(format!("/proc/{pid}/environ")).map(|b| session_vars(&b)).unwrap_or_default()
}

/// Своя программа; после обновления пакета путь процесса — «… (deleted)».
fn own_exe() -> std::path::PathBuf {
    let p = std::env::current_exe().unwrap_or_else(|_| "synpass".into());
    match p.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => s.into(),
        None => p,
    }
}

/// Показать окно: уже запущенное поднимется само (единственный экземпляр).
async fn open_window(conn: &zbus::Connection) {
    let env = shell_env(conn).await;
    let child = Command::new(own_exe()).envs(env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    match child {
        // Дождаться завершения, чтобы не копились зомби.
        Ok(mut c) => {
            std::thread::spawn(move || c.wait());
        }
        Err(e) => eprintln!("synpass: окно не открылось: {e}"),
    }
}

pub struct TrayItemIface {
    pub state: Arc<SecretState>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl TrayItemIface {
    async fn activate(&self, #[zbus(connection)] conn: &zbus::Connection, _x: i32, _y: i32) {
        open_window(conn).await;
    }

    async fn secondary_activate(&self, #[zbus(connection)] conn: &zbus::Connection, _x: i32, _y: i32) {
        open_window(conn).await;
    }

    async fn context_menu(&self, #[zbus(connection)] conn: &zbus::Connection, _x: i32, _y: i32) {
        open_window(conn).await;
    }

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        "synpass".into()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        t!("Пароли").to_string()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        "synpass".into()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    /// Меню нет: «/» — хост лотка вместо него зовёт `ContextMenu`.
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/").unwrap()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        let count = self.state.store.lock().unwrap().item_count();
        ("synpass".into(), Vec::new(), t!("Пароли").to_string(), t!("Ключей программ: {n}", n = count))
    }
}

pub async fn register_sni(conn: &zbus::Connection, state: Arc<SecretState>) -> anyhow::Result<()> {
    conn.object_server().at(ITEM_PATH, TrayItemIface { state }).await?;
    let sni_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let _ = conn.request_name(sni_name.as_str()).await;
    try_register_with_watcher(conn, &sni_name).await;
    Ok(())
}

pub async fn try_register_with_watcher(conn: &zbus::Connection, sni_name: &str) {
    let _ = conn
        .call_method(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            Some(WATCHER_NAME),
            "RegisterStatusNotifierItem",
            &(sni_name,),
        )
        .await;
}

#[cfg(test)]
mod tests {
    #[test]
    fn session_env_is_filtered() {
        let v = super::session_vars(b"WAYLAND_DISPLAY=wayland-1\0HOME=/x\0SECRET_TOKEN=1\0SYNSHELL_FORM_FACTOR=desktop\0broken\0");
        let keys: Vec<_> = v.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["WAYLAND_DISPLAY", "SYNSHELL_FORM_FACTOR"]);
    }
}
