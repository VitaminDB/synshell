use std::sync::Arc;
use synshell_common::ipc::{KeyboardLayouts, OutputInfo, WindowInfo, WorkspaceInfo};
use synshell_common::Config;
use syngui::prelude::*;

use crate::notifications::Notification;
use crate::system::{Battery, Network, Volume, VpnSummary};

#[derive(Debug, Clone, PartialEq)]
pub enum PopupKind {
    Launcher,
    Run,
    Assistant,
    Calendar,
    Volume,
    Network,
    WifiConnect { ssid: String },
    Battery,
    Power,
    Notifications,
    WindowMenu(u64),
    TrayMenu(String),
    TrayOverflow,
    TaskOverflow(Vec<u64>),
    GlobalMenu { output: String, id: i32 },
    Stack { panel: usize, index: usize, hover: bool },
    ItemMenu { panel: usize, index: usize },
    AppMenu { panel: usize, app: String },
    PanelMenu(usize),
    AddItem(usize),
    EditItem { panel: usize, index: usize },
    DesktopMenu,
    HomeAppMenu(String),
    Link,
    Courier,
    Record,
    Clipboard,
    LinkPair(String),
    LocationAsk(u64),
    AccessAsk(u64),
    ScreenAsk(u64),
    InputMode,
    DeskAdd(u32),
    DeskEdit(usize),
    DeskItem(usize),
    DeskFile(String),
}

impl PopupKind {
    pub fn is_context_menu(&self) -> bool {
        matches!(
            self,
            PopupKind::DesktopMenu
                | PopupKind::HomeAppMenu(_)
                | PopupKind::ItemMenu { .. }
                | PopupKind::AppMenu { .. }
                | PopupKind::PanelMenu(_)
                | PopupKind::WindowMenu(_)
                | PopupKind::TrayMenu(_)
                | PopupKind::DeskItem(_)
                | PopupKind::DeskFile(_)
        )
    }

    pub fn survives_reload(&self) -> bool {
        matches!(self, PopupKind::AddItem(_) | PopupKind::Launcher | PopupKind::DeskAdd(_) | PopupKind::DeskEdit(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PopupAnchor {
    pub output: Option<String>,
    pub rect: Option<[f32; 4]>,
    pub edge: synshell_common::config::Edge,
    pub attached: bool,
    pub panel_opacity: Option<f32>,
    pub on_panel: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Popup {
    pub kind: PopupKind,
    pub anchor: PopupAnchor,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Osd {
    pub icon: &'static str,
    pub value: Option<u32>,
    pub label: String,
    pub serial: u64,
    pub busy: bool,
}

#[derive(Clone, Copy)]
pub struct ShellCtx {
    pub config: RwSignal<Arc<Config>>,
    pub form_factor: synshell_common::config::FormFactor,
    pub connected: RwSignal<bool>,
    pub windows: RwSignal<Vec<WindowInfo>>,
    pub workspaces: RwSignal<Vec<WorkspaceInfo>>,
    pub mobile: RwSignal<Option<synshell_common::ipc::MobileInfo>>,
    pub comp_outputs: RwSignal<Vec<OutputInfo>>,
    pub keyboard: RwSignal<KeyboardLayouts>,
    pub focused: RwSignal<Option<u64>>,
    pub popup: RwSignal<Option<Popup>>,
    pub popup_xy: RwSignal<syngui::core::Point>,
    pub popup_xy_set: RwSignal<bool>,
    pub osd: RwSignal<Option<Osd>>,
    pub notifications: RwSignal<Vec<Notification>>,
    pub history: RwSignal<Vec<Notification>>,
    pub dnd: RwSignal<bool>,
    pub volume: RwSignal<Option<Volume>>,
    pub brightness: RwSignal<Option<f32>>,
    pub screen_on: RwSignal<bool>,
    pub agent: RwSignal<synshell_common::ipc::AgentInfo>,
    pub battery: RwSignal<Option<Battery>>,
    pub external_power: RwSignal<Option<bool>>,
    pub network: RwSignal<Network>,
    pub vpn: RwSignal<VpnSummary>,
    pub modem: RwSignal<Option<syn_modem::api::Status>>,
    pub camera: RwSignal<Option<u32>>,
    pub torch: RwSignal<Option<syn_system::torch::State>>,
    pub cpu: RwSignal<f32>,
    pub memory: RwSignal<f32>,
    pub now: RwSignal<i64>,
    pub generation: RwSignal<u64>,
    pub apps_rev: RwSignal<u64>,
    pub pins_rev: RwSignal<u64>,
    pub shown_desktop: RwSignal<Vec<u64>>,
    pub switcher: RwSignal<Option<(u64, Vec<u64>)>>,
    pub editing: RwSignal<Option<usize>>,
    pub launching: RwSignal<Vec<(String, u64)>>,
    pub bursts: RwSignal<std::collections::HashMap<String, u32>>,
    pub link: RwSignal<Option<synshell_common::link::Status>>,
}

impl ShellCtx {
    pub fn new(config: Config, form_factor: synshell_common::config::FormFactor) -> Self {
        Self {
            form_factor,
            mobile: use_signal(None),
            config: use_signal(Arc::new(config.clone())),
            connected: use_signal(false),
            windows: use_signal(Vec::new()),
            workspaces: use_signal(Vec::new()),
            comp_outputs: use_signal(Vec::new()),
            keyboard: use_signal(KeyboardLayouts::default()),
            focused: use_signal(None),
            popup: use_signal(None),
            popup_xy: use_signal(syngui::core::Point::new(0.0, 0.0)),
            popup_xy_set: use_signal(false),
            osd: use_signal(None),
            notifications: use_signal(Vec::new()),
            history: use_signal(Vec::new()),
            dnd: use_signal(config.notifications.do_not_disturb),
            volume: use_signal(None),
            brightness: use_signal(None),
            screen_on: use_signal(true),
            agent: use_signal(Default::default()),
            battery: use_signal(None),
            external_power: use_signal(None),
            network: use_signal(Network::default()),
            vpn: use_signal(VpnSummary::default()),
            modem: use_signal(None),
            camera: use_signal(None),
            torch: use_signal(None),
            cpu: use_signal(0.0),
            memory: use_signal(0.0),
            now: use_signal(crate::clock::unix_now()),
            generation: use_signal(0),
            apps_rev: use_signal(0),
            pins_rev: use_signal(0),
            shown_desktop: use_signal(Vec::new()),
            switcher: use_signal(None),
            editing: use_signal(None),
            launching: use_signal(Vec::new()),
            bursts: use_signal(std::collections::HashMap::new()),
            link: use_signal(None),
        }
    }

    pub fn mobile_mode(&self) -> synshell_common::action::MobileMode {
        self.mobile.get().map(|m| m.mode).unwrap_or_else(|| self.cfg().mobile.mode)
    }

    pub fn is_phone(&self) -> bool {
        self.form_factor == synshell_common::config::FormFactor::Phone
    }

    pub fn get() -> Self {
        use_context::<ShellCtx>()
    }

    pub fn cfg(&self) -> Arc<Config> {
        self.config.get_untracked()
    }

    pub fn active_workspace(&self) -> Option<u32> {
        self.workspaces.get().iter().find(|w| w.active).map(|w| w.index)
    }

    pub fn open_popup(&self, kind: PopupKind, anchor: PopupAnchor) {
        let cur = self.popup.get_untracked();
        if cur.as_ref().is_some_and(|p| p.kind == kind) {
            self.popup.set(None);
        } else {
            self.popup.set(Some(Popup { kind, anchor }));
        }
    }

    pub fn close_popup(&self) {
        self.popup.set(None);
    }

    pub fn burst(&self, key: &str) {
        let mut m = self.bursts.get_untracked();
        *m.entry(key.to_string()).or_insert(0) += 1;
        self.bursts.set(m);
    }
}
