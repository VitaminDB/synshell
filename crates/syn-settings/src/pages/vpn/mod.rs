mod nm;
mod proton;
mod rules;

use std::cell::Cell;
use std::sync::Arc;

use syn_netd::Status as NetdStatus;
use syn_system::vpn::proton::{self as pvpn, ProtonCatalog, ProtonState};
use syn_system::vpn::Vpn;
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;

use crate::state;
use crate::ui::*;

const PAGE: &str = "vpn";

pub(super) type Res<T> = Option<std::result::Result<T, String>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CountryFilter {
    All,
    Favorites,
    P2p,
    SecureCore,
    Tor,
}

#[derive(Clone, Copy)]
pub(super) struct Sigs {
    pub proton: RwSignal<ProtonState>,
    pub catalog: RwSignal<Arc<ProtonCatalog>>,
    pub busy: RwSignal<Option<String>>,
    pub auth_err: RwSignal<Option<String>>,
    pub need_2fa: RwSignal<bool>,
    pub qr: RwSignal<proton::QrStage>,
    pub qr_transfer: RwSignal<bool>,
    pub loc_filter: RwSignal<CountryFilter>,
    pub loc_query: RwSignal<String>,
    pub expanded_country: RwSignal<Option<String>>,
    pub expanded_city: RwSignal<Option<String>>,
    pub show_all_countries: RwSignal<bool>,
    pub netd: RwSignal<Res<NetdStatus>>,
    pub seen_apps: RwSignal<Vec<String>>,
    pub show_app_picker: RwSignal<bool>,
    pub app_query: RwSignal<String>,
    pub route_input: RwSignal<String>,
    pub route_rule: RwSignal<String>,
    pub nm_list: RwSignal<Res<Vec<Vpn>>>,
    pub nm_adding: RwSignal<bool>,
    pub nm_delete: RwSignal<Option<String>>,
}

thread_local! {
    static SIGS: Cell<Option<Sigs>> = const { Cell::new(None) };
}

pub(super) fn sigs() -> Sigs {
    SIGS.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = Sigs {
                proton: use_signal(pvpn::read_fast()),
                catalog: use_signal(pvpn::catalog::load()),
                busy: use_signal(None),
                auth_err: use_signal(None),
                need_2fa: use_signal(false),
                qr: use_signal(proton::QrStage::Idle),
                qr_transfer: use_signal(false),
                loc_filter: use_signal(CountryFilter::All),
                loc_query: use_signal(String::new()),
                expanded_country: use_signal(None),
                expanded_city: use_signal(None),
                show_all_countries: use_signal(false),
                netd: use_signal(None),
                seen_apps: use_signal(Vec::new()),
                show_app_picker: use_signal(false),
                app_query: use_signal(String::new()),
                route_input: use_signal(String::new()),
                route_rule: use_signal("vpn".to_string()),
                nm_list: use_signal(None),
                nm_adding: use_signal(false),
                nm_delete: use_signal(None),
            };
            c.set(Some(s));
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(4));
                run_on_main_thread(move || {
                    if state::ctx().page.get_untracked() == PAGE && s.busy.get_untracked().is_none() {
                        reload_light(s);
                    }
                });
            });
            s
        }
    })
}

fn netd_err(e: std::io::Error) -> String {
    if !syn_netd::installed() {
        t!("Служба synnetd не установлена (пакет synshell-core).")
    } else if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) {
        t!("Служба synnetd не запущена.")
    } else {
        e.to_string()
    }
}

fn strip_netd(r: &Res<NetdStatus>) -> Res<NetdStatus> {
    r.clone().map(|res| {
        res.map(|mut st| {
            for u in &mut st.uplinks {
                u.rx_bytes = 0;
                u.tx_bytes = 0;
            }
            if let Some(v) = &mut st.vpn {
                v.rx_bytes = 0;
                v.tx_bytes = 0;
            }
            st
        })
    })
}

pub(super) fn set_netd(s: Sigs, r: std::result::Result<NetdStatus, String>) {
    let next = Some(r);
    if strip_netd(&s.netd.get_untracked()) != strip_netd(&next) {
        s.netd.set(next);
    }
}

pub(super) fn reload_light(s: Sigs) {
    std::thread::spawn(move || {
        let pst = pvpn::read_fast();
        let cat = pvpn::catalog::load();
        let nd = syn_netd::status().map_err(netd_err);
        let nm = syn_system::vpn::list();
        run_on_main_thread(move || {
            if s.busy.get_untracked().is_none() {
                s.proton.set(pst);
            }
            if !cat.countries.is_empty() && !Arc::ptr_eq(&s.catalog.get_untracked(), &cat) {
                s.catalog.set_always(cat);
            }
            set_netd(s, nd);
            s.nm_list.set(Some(nm));
        });
    });
}

pub(super) fn reload_full(s: Sigs) {
    reload_light(s);
    std::thread::spawn(move || {
        if pvpn::installed() {
            let full = pvpn::refresh();
            let cat = if full.signed_in { pvpn::catalog() } else { pvpn::catalog::load() };
            run_on_main_thread(move || {
                if s.busy.get_untracked().is_none() {
                    s.proton.set(full);
                }
                if !cat.countries.is_empty() && !Arc::ptr_eq(&s.catalog.get_untracked(), &cat) {
                    s.catalog.set_always(cat);
                }
            });
        }
    });
}

pub fn vpn_page() -> W {
    let s = sigs();
    reload_full(s);
    page(
        "VPN",
        &t!("Proton VPN, выбор стран и серверов, раздельное туннелирование для программ и сайтов (совместно с Multi-WAN), а также профили WireGuard и OpenVPN."),
        vec![proton::section(s), rules::section(s), nm::section(s)],
    )
}
