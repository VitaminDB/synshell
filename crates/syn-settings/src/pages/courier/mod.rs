mod backends;
mod sections;

use std::cell::Cell;

use syn_courier::{AgentKind, ChannelState, Config, Request, Status};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;

use crate::state;
use crate::ui::*;

type R<T> = Option<std::result::Result<T, String>>;

#[derive(Clone, PartialEq, Default)]
pub struct LocalModels {
    pub default_title: String,
    pub list: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
pub struct Sigs {
    pub status: RwSignal<R<Status>>,
    pub cfg: RwSignal<Config>,
    pub local_models: RwSignal<Option<LocalModels>>,
    pub agy_models: RwSignal<Option<Vec<(String, String)>>>,
}

thread_local! {
    static SIGS: Cell<Option<Sigs>> = const { Cell::new(None) };
}

fn sigs() -> Sigs {
    SIGS.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = Sigs {
                status: use_signal(None),
                cfg: use_signal(Config::load()),
                local_models: use_signal(None),
                agy_models: use_signal(None),
            };
            c.set(Some(s));
            s
        }
    })
}

fn load_models(s: Sigs) {
    std::thread::spawn(move || {
        let local = synaptixd::Client::connect().ok().map(|mut c| {
            let default_title = c
                .resolve(synaptixd::ModelKind::Llm)
                .ok()
                .map(|m| m.title)
                .unwrap_or_default();
            let list = c
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m.kind == synaptixd::ModelKind::Llm)
                .map(|m| (m.id, m.title))
                .collect();
            LocalModels { default_title, list }
        });
        run_on_main_thread(move || {
            s.local_models
                .set(local.or_else(|| Some(LocalModels::default())))
        });
    });
    std::thread::spawn(move || {
        let agy = syn_courier::models(Some(AgentKind::Agy))
            .ok()
            .map(|v| v.into_iter().map(|m| (m.id, m.title)).collect::<Vec<_>>())
            .unwrap_or_default();
        run_on_main_thread(move || s.agy_models.set(Some(agy)));
    });
}

pub fn reload(s: Sigs) {
    std::thread::spawn(move || {
        let r = syn_courier::status();
        run_on_main_thread(move || s.status.set(Some(r)));
    });
}

pub fn req(s: Sigs, r: Request) {
    std::thread::spawn(move || {
        if let Err(e) = syn_courier::request(&r) {
            run_on_main_thread(move || state::toast(e));
        }
        let st = syn_courier::status();
        run_on_main_thread(move || s.status.set(Some(st)));
    });
}

pub fn change(s: Sigs, f: impl FnOnce(&mut Config)) {
    let mut c = s.cfg.get_untracked();
    f(&mut c);
    match c.save() {
        Ok(()) => {
            s.cfg.set(c);
            req(s, Request::Reload);
        }
        Err(e) => state::toast(t!("Не сохранилось: {e}", e = e)),
    }
}

pub fn courier() -> W {
    let s = sigs();
    reload(s);
    load_models(s);
    std::thread::spawn(move || {
        for _ in 0..600 {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let linking = matches!(
                syn_courier::status(),
                Ok(ref st) if st.channels.iter().any(|c| matches!(c.state, ChannelState::Linking | ChannelState::Connecting))
            );
            if linking {
                let st = syn_courier::status();
                run_on_main_thread(move || s.status.set(Some(st)));
            }
        }
    });

    page(
        t!("Курьер"),
        t!("Три равноправных агента (Local · AGY · Claude) с управлением из Telegram и мини-приложения «Пульт»."),
        vec![
            sections::channels_group(s),
            sections::panel_group(s),
            backends::claude_group(s),
            backends::agy_group(s),
            backends::local_group(s),
            sections::notify_group(s),
        ],
    )
}
