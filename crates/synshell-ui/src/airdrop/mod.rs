use std::cell::Cell;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use syn_netd::{AirDropDirection, AirDropIncoming, AirDropTransfer, AirDropTransferState, airdrop as net_airdrop};
use syngui::prelude::*;
use syngui::t;

use crate::ctx::ShellCtx;
use crate::notifications;

thread_local! {
    static STATE: Cell<Option<RwSignal<(bool, bool)>>> = const { Cell::new(None) };
}

pub fn state() -> RwSignal<(bool, bool)> {
    STATE.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = use_signal((false, false));
            c.set(Some(s));
            s
        }
    })
}

pub fn set_discoverable(on: bool) {
    std::thread::spawn(move || {
        match net_airdrop::set_discoverable(on) {
            Ok(st) => {
                let v = (st.config.enabled, st.config.discoverable && st.radio_up);
                syngui::async_runtime::run_on_main_thread(move || state().set(v));
            }
            Err(e) => {
                log::warn!("airdrop: set_discoverable({on}): {e}");
            }
        }
    });
}

pub fn start(_ctx: ShellCtx) {
    let _ = state();
    let _ = std::thread::Builder::new().name("shell-airdrop".into()).spawn(|| {
        let mut asked: HashSet<u64> = HashSet::new();
        let mut notified_done: HashSet<u64> = HashSet::new();
        loop {
            let enabled = state().get_untracked().0;
            std::thread::sleep(if enabled { Duration::from_millis(1200) } else { Duration::from_secs(4) });
            if !Path::new(syn_netd::SOCKET).exists() {
                continue;
            }
            let Ok(st) = net_airdrop::status() else { continue };
            let cur = (st.config.enabled, st.config.discoverable && st.radio_up);
            syngui::async_runtime::run_on_main_thread(move || {
                if state().get_untracked() != cur {
                    state().set(cur);
                }
            });

            let pending_ids: HashSet<u64> = st.pending.iter().map(|p| p.id).collect();
            asked.retain(|id| pending_ids.contains(id));

            for p in st.pending {
                if asked.insert(p.id) {
                    syngui::async_runtime::run_on_main_thread(move || ask_incoming(ShellCtx::get(), p));
                }
            }

            for tr in st.transfers {
                if tr.direction == AirDropDirection::Incoming
                    && tr.state == AirDropTransferState::Done
                    && notified_done.insert(tr.id)
                {
                    syngui::async_runtime::run_on_main_thread(move || notify_received(ShellCtx::get(), tr));
                }
            }
        }
    });
}

fn format_bytes(b: u64) -> String {
    if b >= 1024 * 1024 * 1024 {
        format!("{:.1} ГБ", b as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024 * 1024 {
        format!("{:.1} МБ", b as f64 / (1024.0 * 1024.0))
    } else if b >= 1024 {
        format!("{:.0} КБ", b as f64 / 1024.0)
    } else {
        format!("{b} Б")
    }
}

fn ask_incoming(ctx: ShellCtx, p: AirDropIncoming) {
    let summary = t!("AirDrop: {name}", name = p.sender);
    let files = if p.files.is_empty() { t!("Файлы") } else { p.files.join(", ") };
    let body = if p.total_bytes > 0 {
        t!("Хочет отправить: {files} ({size})", files = files, size = format_bytes(p.total_bytes))
    } else {
        t!("Хочет отправить: {files}", files = files)
    };
    let actions = [("accept", t!("Принять")), ("decline", t!("Отклонить")), ("default", t!("Параметры"))];
    let acts: Vec<(&str, &str)> = actions.iter().map(|(a, l)| (*a, l.as_str())).collect();
    let id = p.id;
    notifications::local_actions(ctx, &format!("airdrop-in:{id}"), &summary, &body, "folder-download", &acts, move |action| {
        match action {
            "accept" => {
                std::thread::spawn(move || {
                    if let Err(e) = net_airdrop::respond(id, true, None) {
                        log::warn!("airdrop accept: {e}");
                    }
                });
            }
            "decline" => {
                std::thread::spawn(move || {
                    if let Err(e) = net_airdrop::respond(id, false, None) {
                        log::warn!("airdrop decline: {e}");
                    }
                });
            }
            _ => crate::actions::spawn("synsettings airdrop"),
        }
    });
}

fn notify_received(ctx: ShellCtx, tr: AirDropTransfer) {
    let summary = t!("AirDrop: получено от {name}", name = tr.peer);
    let body = if tr.files.is_empty() { t!("Файлы сохранены") } else { tr.files.join(", ") };
    let dir = tr
        .saved_paths
        .first()
        .and_then(|p| Path::new(p).parent().map(|d| d.to_string_lossy().into_owned()))
        .unwrap_or_else(net_airdrop::default_save_dir);
    let actions = [("open", t!("Открыть папку"))];
    let acts: Vec<(&str, &str)> = actions.iter().map(|(a, l)| (*a, l.as_str())).collect();
    notifications::local_actions(ctx, &format!("airdrop-done:{}", tr.id), &summary, &body, "folder-download", &acts, move |_| {
        crate::actions::spawn(&format!("synfiles \"{}\"", dir.replace('"', "\\\"")));
    });
}
