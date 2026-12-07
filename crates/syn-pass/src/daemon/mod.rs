use std::time::Duration;

use anyhow::Result;

use crate::secrets::dbus::{register_all, SecretState};
use crate::secrets::store::SecretStore;
use crate::tray::{register_sni, try_register_with_watcher};

pub fn run() -> Result<()> {
    zbus::block_on(async_run())
}

async fn async_run() -> Result<()> {
    let store = SecretStore::open_default()?;
    let state = SecretState::new(store);
    let conn = zbus::Connection::session().await?;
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
