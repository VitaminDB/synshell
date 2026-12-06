use std::cell::Cell;
use std::sync::Arc;

use syn_netd::{Mode, Status as NetdStatus, VpnMode};
use syn_system::vpn::proton::{self, ConnectTarget, ProtonCatalog, ProtonState};
use syn_system::vpn::{self, Vpn};
use syngui::async_runtime::run_on_main_thread;
use syngui::input::MouseButton;
use syngui::prelude::*;

use crate::ctx::ShellCtx;
use crate::ui::{icon, mi, InputArea};

thread_local! {
    static PROTON: Cell<Option<RwSignal<ProtonState>>> = const { Cell::new(None) };
    static CATALOG: Cell<Option<RwSignal<Arc<ProtonCatalog>>>> = const { Cell::new(None) };
    static NM_VPNS: Cell<Option<RwSignal<Vec<Vpn>>>> = const { Cell::new(None) };
    static NETD: Cell<Option<RwSignal<Option<NetdStatus>>>> = const { Cell::new(None) };
    static BUSY: Cell<Option<RwSignal<Option<String>>>> = const { Cell::new(None) };
    static EXPANDED: Cell<Option<RwSignal<bool>>> = const { Cell::new(None) };
    static QUERY: Cell<Option<RwSignal<String>>> = const { Cell::new(None) };
}

fn sig<T: Clone + 'static>(cell: &'static std::thread::LocalKey<Cell<Option<RwSignal<T>>>>, init: impl FnOnce() -> T) -> RwSignal<T> {
    cell.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = use_signal(init());
            c.set(Some(s));
            s
        }
    })
}

fn proton_sig() -> RwSignal<ProtonState> {
    sig(&PROTON, proton::read_fast)
}
fn catalog_sig() -> RwSignal<Arc<ProtonCatalog>> {
    sig(&CATALOG, || Arc::new(ProtonCatalog::default()))
}
fn nm_sig() -> RwSignal<Vec<Vpn>> {
    sig(&NM_VPNS, Vec::new)
}
fn netd_sig() -> RwSignal<Option<NetdStatus>> {
    sig(&NETD, || None)
}
fn busy_sig() -> RwSignal<Option<String>> {
    sig(&BUSY, || None)
}
fn expanded_sig() -> RwSignal<bool> {
    sig(&EXPANDED, || false)
}
fn query_sig() -> RwSignal<String> {
    sig(&QUERY, String::new)
}

pub fn reset_ui() {
    query_sig().set(String::new());
    proton_sig().set(proton::read_fast());
}

pub fn refresh() {
    let ps = proton_sig();
    let cs = catalog_sig();
    let ns = nm_sig();
    let nd = netd_sig();
    std::thread::spawn(move || {
        let cat = proton::catalog::load();
        let fast = proton::read_fast();
        let nm = vpn::list().unwrap_or_default();
        let netd = syn_netd::status().ok();
        run_on_main_thread(move || {
            if busy_sig().get_untracked().is_none() {
                ps.set(fast);
            }
            if !cat.countries.is_empty() && !Arc::ptr_eq(&cs.get_untracked(), &cat) {
                cs.set_always(cat);
            }
            ns.set(nm);
            nd.set(netd);
            crate::system::refresh_vpn(ShellCtx::get());
        });
    });
}

pub fn connect_proton(target: ConnectTarget, label: String) {
    let busy = busy_sig();
    let ps = proton_sig();
    let nd = netd_sig();
    let toast = super::toast_sig();
    busy.set(Some(label.clone()));
    std::thread::spawn(move || {
        let r = proton::connect(&target);
        let netd = syn_netd::status().ok();
        run_on_main_thread(move || {
            busy.set(None);
            nd.set(netd);
            crate::system::refresh_vpn(ShellCtx::get());
            match r {
                Ok(st) => {
                    let msg = match (&st.server, &st.location) {
                        (Some(s), Some(l)) => t!("VPN подключён: {s} ({l})", s = s, l = l),
                        (Some(s), None) => t!("VPN подключён: {s}", s = s),
                        _ => t!("VPN подключён"),
                    };
                    ps.set(st);
                    toast.set(Some(msg));
                }
                Err(e) => {
                    toast.set(Some(format!("Proton VPN: {e}")));
                    refresh();
                }
            }
        });
    });
}

pub fn disconnect_proton() {
    let busy = busy_sig();
    let ps = proton_sig();
    let nd = netd_sig();
    let toast = super::toast_sig();
    busy.set(Some(t!("Отключение VPN…")));
    std::thread::spawn(move || {
        let r = proton::disconnect();
        let netd = syn_netd::status().ok();
        run_on_main_thread(move || {
            busy.set(None);
            nd.set(netd);
            crate::system::refresh_vpn(ShellCtx::get());
            match r {
                Ok(st) => {
                    ps.set(st);
                    toast.set(Some(t!("VPN отключён")));
                }
                Err(e) => {
                    toast.set(Some(format!("Proton VPN: {e}")));
                    refresh();
                }
            }
        });
    });
}

pub fn toggle_proton(want_on: bool) {
    if want_on {
        let st = proton::read_fast();
        if !st.installed || !st.signed_in {
            ShellCtx::get().close_popup();
            crate::actions::spawn("synsettings vpn");
            return;
        }
        connect_proton(ConnectTarget::Fastest, t!("Подключение к быстрому серверу…"));
    } else {
        disconnect_proton();
    }
}

pub fn current_vpn_mode() -> Option<VpnMode> {
    netd_sig().get().map(|s| s.config.vpn.mode)
}

pub fn set_vpn_mode(mode: VpnMode) {
    let nd = netd_sig();
    let toast = super::toast_sig();
    std::thread::spawn(move || {
        let r = syn_netd::set_vpn_mode(mode);
        run_on_main_thread(move || match r {
            Ok(st) => nd.set(Some(st)),
            Err(e) => toast.set(Some(format!("VPN: {e}"))),
        });
    });
}

fn set_multiwan_mode(mode: Mode) {
    let nd = netd_sig();
    let toast = super::toast_sig();
    std::thread::spawn(move || {
        let r = syn_netd::status().and_then(|mut s| {
            s.config.mode = mode;
            syn_netd::set_config(s.config)
        });
        run_on_main_thread(move || match r {
            Ok(st) => nd.set(Some(st)),
            Err(e) => toast.set(Some(e.to_string())),
        });
    });
}

fn toggle_nm_vpn(uuid: String, name: String, on: bool) {
    let toast = super::toast_sig();
    let label = if on { t!("Подключение {n}…", n = name) } else { t!("Отключение {n}…", n = name) };
    toast.set(Some(label));
    std::thread::spawn(move || {
        let r = if on { vpn::up(&uuid) } else { vpn::down(&uuid) };
        run_on_main_thread(move || {
            if let Err(e) = r {
                toast.set(Some(e));
            } else {
                toast.set(None);
            }
            crate::system::refresh_vpn(ShellCtx::get());
            refresh();
        });
    });
}

fn seg_button(label: String, active: bool, on_click: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        DecoratedBox::new()
            .child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .child(Text::new(label).max_lines(1).class(if active { "net-seg-label-on" } else { "net-seg-label" })),
            )
            .class(if active { "net-seg-item net-seg-item-on" } else { "net-seg-item" }),
    )
    .pointer()
    .class("grow")
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            on_click();
        }
    })
}

fn chip_button(label: String, active: bool, on_click: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        DecoratedBox::new()
            .child(Text::new(label).max_lines(1).class(if active { "net-chip-label-on" } else { "net-chip-label" }))
            .class(if active { "net-chip net-chip-on" } else { "net-chip" }),
    )
    .pointer()
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            on_click();
        }
    })
}

pub fn section() -> Box<dyn Widget> {
    let pst = proton_sig().get();
    let nm = nm_sig().get();
    let netd = netd_sig().get();
    let busy = busy_sig().get();
    let exp = expanded_sig().get();

    let mut col = Column::new().gap(8.0);

    if pst.installed {
        let title = match (&pst.connected, &pst.server) {
            (true, Some(srv)) => format!("Proton VPN · {srv}"),
            _ => "Proton VPN".into(),
        };
        let sub = if let Some(b) = &busy {
            b.clone()
        } else if !pst.signed_in {
            t!("Войдите в аккаунт в параметрах VPN")
        } else if pst.connected {
            let mut parts = Vec::new();
            if let Some(loc) = &pst.location {
                parts.push(loc.clone());
            }
            if let Some(load) = pst.load {
                parts.push(t!("нагрузка {n}%", n = load));
            }
            if let Some(ip) = &pst.exit_ip {
                parts.push(ip.clone());
            }
            if parts.is_empty() { t!("Подключено") } else { parts.join(" · ") }
        } else {
            t!("Отключён · нажмите для выбора страны")
        };

        let lead: Box<dyn Widget> = if busy.is_some() {
            Box::new(CircularProgress::new().indeterminate().size(20.0).stroke_width(2.0).class("net-spinner"))
        } else {
            Box::new(icon(if pst.connected { mi::VPN_LOCK } else { mi::VPN_KEY }).class(if pst.connected { "net-icon net-icon-on" } else { "net-icon" }))
        };

        let head = Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(lead)
            .child(
                InputArea::new(
                    Row::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            Column::new()
                                .gap(1.0)
                                .child(Text::new(title).max_lines(1).class("net-ssid"))
                                .child(Text::new(sub).max_lines(1).class("net-hint"))
                                .class("grow"),
                        )
                        .child(icon(if exp { mi::EXPAND_LESS } else { mi::EXPAND_MORE }).class("net-refresh-icon")),
                )
                .pointer()
                .class("grow")
                .on_click(move |b, _, _| {
                    if b == MouseButton::Left {
                        if !pst.signed_in {
                            ShellCtx::get().close_popup();
                            crate::actions::spawn("synsettings vpn");
                        } else {
                            expanded_sig().set(!exp);
                        }
                    }
                }),
            )
            .child(Toggle::with_state(pst.connected).disabled(busy.is_some()).on_change(toggle_proton));

        let mut card_col = Column::new().gap(8.0).child(head);

        if let Some(st) = &netd {
            if st.can_edit && (pst.connected || exp || !st.config.vpn.apps.is_empty() || !st.config.vpn.routes.is_empty()) {
                let vmode = st.config.vpn.mode;
                let seg = Row::new()
                    .gap(2.0)
                    .child(seg_button(t!("Весь трафик"), vmode == VpnMode::All, || set_vpn_mode(VpnMode::All)))
                    .child(seg_button(t!("По выбору"), vmode == VpnMode::Selected, || set_vpn_mode(VpnMode::Selected)))
                    .class("net-seg");
                card_col = card_col.child(seg);

                let n_apps = st.config.vpn.apps.len();
                let n_routes = st.config.vpn.routes.len();
                if n_apps > 0 || n_routes > 0 || vmode == VpnMode::Selected {
                    let rule_summary = if n_apps == 0 && n_routes == 0 {
                        t!("Правил нет — выберите программы или сайты")
                    } else {
                        t!("Правил: программ {a}, адресов {r}", a = n_apps, r = n_routes)
                    };
                    card_col = card_col.child(
                        Row::new()
                            .gap(6.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Text::new(rule_summary).max_lines(1).class("net-hint grow"))
                            .child(chip_button(t!("Правила…"), false, || {
                                ShellCtx::get().close_popup();
                                crate::actions::spawn("synsettings vpn");
                            })),
                    );
                }
            }
        }

        if exp && pst.signed_in {
            card_col = card_col.child(DecoratedBox::new().class("net-divider"));
            card_col = card_col.child(quick_picker(&pst));
        }

        col = col.child(DecoratedBox::new().class("net-card").child(card_col));
    }

    for v in nm {
        let on = v.active;
        let uuid = v.uuid.clone();
        let name = v.name.clone();
        let kind = if v.kind == "wireguard" { "WireGuard" } else { "VPN" };
        col = col.child(
            DecoratedBox::new().class("net-card").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(icon(if on { mi::VPN_LOCK } else { mi::VPN_KEY }).class(if on { "net-icon net-icon-on" } else { "net-icon" }))
                    .child(
                        Column::new()
                            .gap(1.0)
                            .child(Text::new(v.name).max_lines(1).class("net-ssid"))
                            .child(Text::new(format!("{kind} · {}", if on { t!("Подключено") } else { t!("Отключено") })).max_lines(1).class("net-hint"))
                            .class("grow"),
                    )
                    .child(Toggle::with_state(on).on_change(move |want| toggle_nm_vpn(uuid.clone(), name.clone(), want))),
            ),
        );
    }

    if let Some(st) = &netd {
        if st.uplinks.len() >= 2 && st.can_edit {
            let names: Vec<String> = st.uplinks.iter().map(|u| u.iface.clone()).collect();
            let m = st.config.mode;
            let mw = Column::new()
                .gap(6.0)
                .child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(icon("\u{E9F4}").class("net-icon net-icon-on"))
                        .child(
                            Column::new()
                                .gap(1.0)
                                .child(Text::new(t!("Несколько каналов (Multi-WAN)")).max_lines(1).class("net-ssid"))
                                .child(Text::new(names.join(" + ")).max_lines(1).class("net-hint"))
                                .class("grow"),
                        ),
                )
                .child(
                    Row::new()
                        .gap(2.0)
                        .child(seg_button(t!("Основной"), m == Mode::Primary, || set_multiwan_mode(Mode::Primary)))
                        .child(seg_button(t!("Все каналы сразу"), m == Mode::Both, || set_multiwan_mode(Mode::Both)))
                        .class("net-seg"),
                );
            col = col.child(DecoratedBox::new().class("net-card").child(mw));
        }
    }

    Box::new(col)
}

fn quick_picker(pst: &ProtonState) -> Box<dyn Widget> {
    let cat = catalog_sig().get();
    let q_sig = query_sig();
    let q = q_sig.get();

    let profiles = ScrollView::new().horizontal().child(
        Row::new()
            .gap(6.0)
            .child(chip_button(t!("Быстрый"), false, || {
                connect_proton(ConnectTarget::Fastest, t!("Подключение к быстрому серверу…"))
            }))
            .child(chip_button("P2P".into(), false, || {
                connect_proton(ConnectTarget::P2p, t!("Подключение к P2P…"))
            }))
            .child(chip_button("Secure Core".into(), false, || {
                connect_proton(ConnectTarget::SecureCore, t!("Подключение к Secure Core…"))
            }))
            .child(chip_button(t!("Случайный"), false, || {
                connect_proton(ConnectTarget::Random, t!("Случайный сервер…"))
            })),
    );

    let mut codes: Vec<String> = Vec::new();
    for c in pst.prefs.recents.iter().chain(pst.prefs.favorites.iter()) {
        if !codes.iter().any(|x| x == c) {
            codes.push(c.clone());
        }
    }
    let mut fav_row = Row::new().gap(6.0);
    for code in codes.iter().take(6) {
        let active = pst.connected && pst.country_code.as_deref() == Some(code.as_str());
        let cname = proton::catalog::country_name(code);
        let c2 = code.clone();
        let lbl = format!("{code} · {cname}");
        fav_row = fav_row.child(chip_button(lbl, active, move || {
            let c = c2.clone();
            connect_proton(
                ConnectTarget::Country { code: c.clone(), p2p: false },
                t!("Подключение к {c}…", c = proton::catalog::country_name(&c)),
            );
        }));
    }

    let search = TextField::new()
        .text(q.clone())
        .placeholder(t!("Страна, город или сервер (DE, Токио, US#1)"))
        .on_change(move |s| q_sig.set(s.to_string()))
        .class("search-field net-pass");

    let mut col = Column::new()
        .gap(6.0)
        .child(profiles)
        .child(ScrollView::new().horizontal().child(fav_row))
        .child(search);

    let ql = q.trim().to_lowercase();
    if !ql.is_empty() {
        let mut results = Column::new().gap(2.0);
        let mut count = 0usize;
        for country in &cat.countries {
            if count >= 5 {
                break;
            }
            if country.code.to_lowercase() == ql || country.name.to_lowercase().contains(&ql) {
                let code = country.code.clone();
                let cname = country.name.clone();
                let load = country.min_load;
                let n_srv = country.server_count;
                results = results.child(location_row(
                    format!("{} · {}", country.code, country.name),
                    t!("серверов {n} · от {l}%", n = n_srv, l = load),
                    move || {
                        connect_proton(
                            ConnectTarget::Country { code: code.clone(), p2p: false },
                            t!("Подключение к {c}…", c = cname.clone()),
                        );
                    },
                ));
                count += 1;
                continue;
            }
            for city in &country.cities {
                if count >= 5 {
                    break;
                }
                if !city.name.is_empty()
                    && (city.name.to_lowercase().contains(&ql) || city.display_name.to_lowercase().contains(&ql))
                {
                    let cc = country.code.clone();
                    let cen = city.name.clone();
                    let disp = format!("{}, {}", city.display_name, country.name);
                    let sub = t!("серверов {n} · от {l}%", n = city.server_count, l = city.min_load);
                    let d2 = disp.clone();
                    results = results.child(location_row(disp, sub, move || {
                        connect_proton(
                            ConnectTarget::City { country: cc.clone(), city: cen.clone(), p2p: false },
                            t!("Подключение к {c}…", c = d2.clone()),
                        );
                    }));
                    count += 1;
                }
            }
        }
        if count < 5 && ql.contains('#') {
            for srv in cat.by_server.values().filter(|s| s.name.to_lowercase().contains(&ql)).take(5 - count) {
                let sname = srv.name.clone();
                let cname = proton::catalog::country_name(&srv.exit_country);
                let sub = if srv.city.is_empty() {
                    format!("{cname} · {}%", srv.load)
                } else {
                    format!("{}, {cname} · {}%", srv.city, srv.load)
                };
                let s2 = sname.clone();
                results = results.child(location_row(sname, sub, move || {
                    connect_proton(ConnectTarget::Server(s2.clone()), t!("Подключение к {s}…", s = s2.clone()));
                }));
                count += 1;
            }
        }
        if count == 0 && ql.chars().all(|c| c.is_ascii_alphanumeric() || c == '#' || c == '-') && ql.len() >= 2 {
            let raw = q.trim().to_ascii_uppercase();
            let r2 = raw.clone();
            results = results.child(location_row(
                t!("Подключить «{v}»", v = raw),
                "Proton VPN CLI".into(),
                move || {
                    let target = if r2.len() == 2 {
                        ConnectTarget::Country { code: r2.clone(), p2p: false }
                    } else {
                        ConnectTarget::Server(r2.clone())
                    };
                    connect_proton(target, t!("Подключение к {s}…", s = r2.clone()));
                },
            ));
        }
        col = col.child(results);
    }

    Box::new(col)
}

fn location_row(title: String, sub: String, on_click: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(icon(mi::PUBLIC).class("net-icon"))
            .child(
                Column::new()
                    .gap(0.0)
                    .child(Text::new(title).max_lines(1).class("net-ssid"))
                    .child(Text::new(sub).max_lines(1).class("net-hint"))
                    .class("grow"),
            )
            .class("net-row"),
    )
    .pointer()
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            on_click();
        }
    })
}
