use std::time::Duration;

use anyhow::Result;

use crate::secrets::dbus::{register_all, SecretState};
use crate::secrets::store::SecretStore;
use crate::tray::{register_sni, try_register_with_watcher};

pub fn run() -> Result<()> {
    zbus::block_on(async_run())
}

/// Имя службы на шине — признак, что она уже работает.
const DAEMON_NAME: &str = "dev.alexeyev.synpass.Daemon";

async fn async_run() -> Result<()> {
    let conn = zbus::Connection::session().await?;
    // Службу запускают и D-Bus (по обращению за ключами), и автозапуск сеанса.
    // Двух быть не должно: два значка в лотке и два хозяина у `secrets.enc`.
    let _ = conn.object_server();
    match conn.request_name_with_flags(DAEMON_NAME, zbus::fdo::RequestNameFlags::DoNotQueue.into()).await {
        Ok(_) => {}
        Err(zbus::Error::NameTaken) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let store = SecretStore::open_default()?;
    let state = SecretState::new(store);
    register_all(&conn, state.clone()).await?;
    register_sni(&conn, state).await?;

    let sni_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let conn_bg = conn.clone();
    std::thread::spawn(move || {
        let mut last_owner = String::new();
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let res: Result<String, _> = zbus::block_on(async {
                let proxy = zbus::fdo::DBusProxy::new(&conn_bg).await?;
                let owner = proxy.get_name_owner("org.kde.StatusNotifierWatcher".try_into().unwrap()).await?;
                Ok::<String, zbus::Error>(owner.to_string())
            });
            match res {
                Ok(owner) if owner != last_owner => {
                    zbus::block_on(try_register_with_watcher(&conn_bg, &sni_name));
                    last_owner = owner;
                }
                Ok(_) => {}
                Err(_) => last_owner.clear(),
            }
        }
    });

    std::future::pending::<()>().await;
    Ok(())
}
