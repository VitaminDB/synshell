use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;

use syngui::t;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str, Value};
use zbus::interface;

use crate::secrets::dbus::SecretState;

pub const ITEM_PATH: &str = "/StatusNotifierItem";
pub const MENU_PATH: &str = "/MenuBar";
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

fn open_window() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .arg("--window")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

pub struct TrayItemIface {
    pub state: Arc<SecretState>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl TrayItemIface {
    fn activate(&self, _x: i32, _y: i32) {
        open_window();
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        open_window();
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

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

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).unwrap()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        let count = self.state.store.lock().unwrap().item_count();
        let body = format!("Keyring: {count}");
        ("synpass".into(), Vec::new(), t!("Пароли").to_string(), body)
    }
}

pub struct TrayMenuIface {
    pub state: Arc<SecretState>,
}

type RawEntry = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn mk_entry(id: i32, props: Vec<(&str, OwnedValue)>, children: Vec<OwnedValue>) -> RawEntry {
    let mut map = HashMap::new();
    for (k, v) in props {
        map.insert(k.to_string(), v);
    }
    (id, map, children)
}

#[interface(name = "com.canonical.dbusmenu")]
impl TrayMenuIface {
    fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, RawEntry) {
        let count = self.state.store.lock().unwrap().item_count();
        let open_item = mk_entry(
            1,
            vec![
                ("label", OwnedValue::from(Str::from(t!("Открыть Пароли").to_string()))),
                ("enabled", OwnedValue::from(true)),
                ("visible", OwnedValue::from(true)),
            ],
            Vec::new(),
        );
        let info_item = mk_entry(
            2,
            vec![
                ("label", OwnedValue::from(Str::from(format!("Keyring: {count}")))),
                ("enabled", OwnedValue::from(false)),
                ("visible", OwnedValue::from(true)),
            ],
            Vec::new(),
        );
        let sep = mk_entry(
            3,
            vec![("type", OwnedValue::from(Str::from("separator")))],
            Vec::new(),
        );
        let quit_item = mk_entry(
            4,
            vec![
                ("label", OwnedValue::from(Str::from(t!("Выйти").to_string()))),
                ("enabled", OwnedValue::from(true)),
                ("visible", OwnedValue::from(true)),
            ],
            Vec::new(),
        );
        let kids = vec![
            OwnedValue::try_from(Value::from(open_item)).unwrap(),
            OwnedValue::try_from(Value::from(info_item)).unwrap(),
            OwnedValue::try_from(Value::from(sep)).unwrap(),
            OwnedValue::try_from(Value::from(quit_item)).unwrap(),
        ];
        let root = mk_entry(
            0,
            vec![("children-display", OwnedValue::from(Str::from("submenu")))],
            kids,
        );
        (1, root)
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        match id {
            1 => open_window(),
            4 => std::process::exit(0),
            _ => {}
        }
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".into()
    }
}

pub async fn register_sni(conn: &zbus::Connection, state: Arc<SecretState>) -> anyhow::Result<()> {
    let server = conn.object_server();
    server.at(ITEM_PATH, TrayItemIface { state: state.clone() }).await?;
    server.at(MENU_PATH, TrayMenuIface { state }).await?;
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
