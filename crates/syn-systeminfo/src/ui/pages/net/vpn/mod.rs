use syn_netd::{RouteRule, VpnMode};
use syn_system::vpn::proton::{self as pvpn, ConnectTarget};
use syngui::core::Color;
use syngui::prelude::*;
use syngui::GestureDetector;

use super::{netd_change, Cx};
use crate::netapps;
use crate::sampler::{NetD, Snap};
use crate::state::{icons, Page, St};
use crate::ui::parts::{self, boxed, W};

pub fn open_vpn_settings() {
    if let Err(e) = std::process::Command::new("synsettings").arg("vpn").spawn() {
        tracing::warn!("synsettings vpn: {e}");
    }
}

fn proton_toggle(st: St, connect: bool) {
    if st.vpn_busy.get_untracked() {
        return;
    }
    st.vpn_busy.set(true);
    std::thread::spawn(move || {
        let res = if connect {
            pvpn::connect(&ConnectTarget::Fastest)
        } else {
            pvpn::disconnect()
        };
        crate::sampler::refresh_netd();
        let err = match res {
            Ok(_) => String::new(),
            Err(e) => e,
        };
        run_on_main_thread(move || {
            st.vpn_busy.set(false);
            st.net_err.set(err);
        });
    });
}

pub fn vpn_card(cx: &Cx, s: &Snap) -> Option<W> {
    let st = cx.st;
    let pv = &s.netd.proton;
    let status = s.netd.status.as_ref().and_then(|r| r.as_ref().ok());
    let tun = status.and_then(|ns| ns.vpn.as_ref());
    let has_rules = status.is_some_and(|ns| !ns.config.vpn.apps.is_empty() || !ns.config.vpn.routes.is_empty());
    let any_vpn_if = s.net.iter().any(|i| i.info.up && i.info.kind == "vpn");
    if !pv.installed && tun.is_none() && !has_rules && !any_vpn_if {
        return None;
    }

    let connected = pv.connected || tun.is_some() || any_vpn_if;
    let badge_color = if connected { Color::from_hex("#2ec27e") } else { Page::Network.color() };
    let badge_ic = if connected { icons::VPN_LOCK } else { icons::VPN };

    let (title, subtitle) = if pv.connected {
        let loc = pv
            .location
            .clone()
            .or_else(|| pv.server.clone())
            .unwrap_or_else(|| t!("Подключён"));
        let mut details = Vec::new();
        if let Some(srv) = &pv.server {
            if pv.location.as_deref() != Some(srv.as_str()) {
                details.push(srv.clone());
            }
        }
        if let Some(ip) = &pv.exit_ip {
            details.push(format!("IP {ip}"));
        }
        if let Some(iface) = pv.iface.as_deref().or_else(|| tun.map(|t| t.iface.as_str())) {
            details.push(iface.to_string());
        }
        if let Some(load) = pv.load {
            details.push(t!("нагрузка {n}%", n = load));
        }
        (format!("Proton VPN · {loc}"), details.join(" · "))
    } else if let Some(v) = tun {
        let mut details = Vec::new();
        if let Some(ip) = &v.ipv4 {
            details.push(ip.clone());
        }
        details.push(format!("↓ {}  ↑ {}", parts::bytes(v.rx_bytes), parts::bytes(v.tx_bytes)));
        (format!("VPN · {}", v.iface), details.join(" · "))
    } else if pv.installed {
        let sub = if pv.signed_in {
            t!("Отключён · нажмите «Подключить» для быстрого сервера")
        } else {
            t!("Требуется вход в учётную запись Proton VPN")
        };
        ("Proton VPN".into(), sub)
    } else {
        (t!("Раздельное туннелирование VPN"), t!("Туннель сейчас не активен"))
    };

    let busy = st.vpn_busy.get();
    let mut actions = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if pv.installed && pv.signed_in {
        if busy {
            actions = actions.child(Text::new(t!("Выполняется…")).class("muted small"));
        } else if pv.connected {
            actions = actions.child(
                Button::new(t!("Отключить"))
                    .icon(icons::POWER)
                    .class("btn danger-soft")
                    .on_click(move || proton_toggle(st, false)),
            );
        } else {
            actions = actions.child(
                Button::new(t!("Подключить"))
                    .icon(icons::POWER)
                    .class("btn")
                    .on_click(move || proton_toggle(st, true)),
            );
        }
    }
    actions = actions.child(
        Button::new(if cx.narrow { String::new() } else { t!("Настройки VPN") })
            .icon(icons::SETTINGS)
            .class(if cx.narrow { "btn round" } else { "btn" })
            .on_click(open_vpn_settings),
    );

    let mut head = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(parts::badge_icon(badge_ic, badge_color, 30.0))
        .child(
            Column::new()
                .gap(1.0)
                .child(Text::new(title).max_lines(1).class("card-title"))
                .child(Text::new(subtitle).max_lines(1).class("muted small"))
                .class("grow"),
        );
    if !cx.narrow {
        head = head.child(actions);
    }

    let mut col = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(head);
    if cx.narrow {
        let actions_narrow = {
            let mut r = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center);
            if pv.installed && pv.signed_in {
                if busy {
                    r = r.child(Text::new(t!("Выполняется…")).class("muted small"));
                } else if pv.connected {
                    r = r.child(
                        Button::new(t!("Отключить"))
                            .icon(icons::POWER)
                            .class("btn danger-soft")
                            .on_click(move || proton_toggle(st, false)),
                    );
                } else {
                    r = r.child(
                        Button::new(t!("Подключить"))
                            .icon(icons::POWER)
                            .class("btn")
                            .on_click(move || proton_toggle(st, true)),
                    );
                }
            }
            r.child(Button::new(t!("Настройки VPN")).icon(icons::SETTINGS).class("btn").on_click(open_vpn_settings))
        };
        col = col.child(actions_narrow);
    }

    if let Some(ns) = status {
        let cur_mode = ns.config.vpn.mode;
        if ns.can_edit {
            let mut seg = Row::new().gap(2.0).class("seg");
            for (m, label) in [
                (VpnMode::All, t!("Весь трафик через VPN")),
                (VpnMode::Selected, t!("Только выбранные")),
            ] {
                let active = cur_mode == m;
                seg = seg.child(
                    GestureDetector::new()
                        .on_click(move || netd_change(st, move || syn_netd::set_vpn_mode(m)))
                        .child(
                            DecoratedBox::new()
                                .child(Text::new(label).class("seg-label"))
                                .class(if active { "seg-item active" } else { "seg-item" }),
                        ),
                );
            }
            let mut mode_row = Row::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Text::new(t!("Режим")).class("muted small"))
                .child(ScrollView::new().horizontal().child(seg));
            if !cx.narrow {
                let mut counts = Vec::new();
                if !ns.config.vpn.apps.is_empty() {
                    counts.push(t!("программ: {n}", n = ns.config.vpn.apps.len()));
                }
                if !ns.config.vpn.routes.is_empty() {
                    counts.push(t!("узлов: {n}", n = ns.config.vpn.routes.len()));
                }
                if ns.uplinks.len() > 1 {
                    let up = if ns.config.vpn.uplink.is_empty() {
                        t!("канал туннеля: основной")
                    } else {
                        t!("канал туннеля: {i}", i = ns.config.vpn.uplink)
                    };
                    counts.push(up);
                }
                if !counts.is_empty() {
                    mode_row = mode_row
                        .child(DecoratedBox::new().class("grow"))
                        .child(Text::new(counts.join(" · ")).max_lines(1).class("muted small"));
                }
            }
            col = col.child(mode_row);
        } else {
            let mode_txt = match cur_mode {
                VpnMode::All => t!("Режим: весь трафик через VPN (кроме исключений)"),
                VpnMode::Selected => t!("Режим: без VPN (в VPN только выбранные программы и узлы)"),
            };
            col = col.child(Text::new(mode_txt).max_lines(2).class("muted small"));
        }
    }

    let err = st.net_err.get();
    if !err.is_empty() && st.net_sel.get().is_none() {
        col = col.child(Text::new(err).max_lines(2).class("muted small conns-err"));
    }

    Some(boxed(parts::card(col)))
}

pub fn route_rule_label(r: &RouteRule, uplinks: &[syn_netd::Uplink]) -> String {
    match r {
        RouteRule::Vpn => t!("через VPN"),
        RouteRule::Direct => t!("без VPN"),
        RouteRule::Primary => t!("основной"),
        RouteRule::Both => t!("все сразу"),
        RouteRule::Iface(i) => t!("только {k}", k = netapps::iface_label(i, uplinks)),
        RouteRule::Block => t!("блок"),
    }
}

pub fn route_rule_options(uplinks: &[syn_netd::Uplink]) -> Vec<(RouteRule, String)> {
    let mut v = vec![
        (RouteRule::Vpn, t!("через VPN")),
        (RouteRule::Direct, t!("без VPN")),
        (RouteRule::Primary, t!("основной")),
        (RouteRule::Both, t!("все сразу")),
    ];
    for u in uplinks {
        v.push((
            RouteRule::Iface(u.iface.clone()),
            t!("только {k} · {i}", k = netapps::iface_label(&u.iface, uplinks), i = u.iface),
        ));
    }
    v.push((RouteRule::Block, t!("блок")));
    v
}

pub fn routes_card(cx: &Cx, d: &NetD) -> Option<W> {
    let st = cx.st;
    let ns = d.status.as_ref()?.as_ref().ok()?;
    if !ns.can_edit && ns.config.vpn.routes.is_empty() {
        return None;
    }
    let color = Page::Network.color();
    let uplinks = &ns.uplinks;
    let routes = &ns.config.vpn.routes;

    let sub = if routes.is_empty() {
        t!("Направьте отдельные сайты, IP или подсети через VPN, напрямую или в нужный канал")
    } else {
        t!("Правил: {n} · поддомены учитываются автоматически", n = routes.len())
    };

    let mut col = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(
        Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(parts::badge_icon(icons::PUBLIC, color, 30.0))
            .child(
                Column::new()
                    .gap(1.0)
                    .child(Text::new(t!("Маршруты для узлов и соединений")).max_lines(1).class("card-title"))
                    .child(Text::new(sub).max_lines(2).class("muted small"))
                    .class("grow"),
            ),
    );

    if ns.can_edit {
        let cur_rule = st.route_rule.get();
        let add_now = move || {
            let raw = st.route_target.get_untracked();
            let Some(norm) = syn_netd::normalize_target(&raw) else {
                st.net_err.set(t!("Укажите корректный домен, IP или подсеть CIDR"));
                return;
            };
            let rule = st.route_rule.get_untracked();
            st.route_target.set(String::new());
            netd_change(st, move || syn_netd::set_route_rule(&norm, Some(rule)));
        };
        let add_submit = add_now;
        let input = TextField::with_text(st.route_target.get_untracked())
            .placeholder(t!("Домен, IP или подсеть (например youtube.com, 1.1.1.1, 10.0.0.0/8)"))
            .prefix_icon(icons::PUBLIC)
            .on_change(move |v| st.route_target.set(v.to_string()))
            .on_submit(move |_| add_submit())
            .class("search grow");
        let add_row = Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(input)
            .child(Button::new(t!("Добавить")).icon(icons::ADD).class("btn").on_click(add_now));
        col = col.child(add_row);

        let mut opts_row = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(t!("Правило")).class("net-lim-label"));
        for (rule, label) in route_rule_options(uplinks) {
            let active = cur_rule == rule;
            opts_row = opts_row.child(
                GestureDetector::new()
                    .on_click(move || st.route_rule.set(rule.clone()))
                    .child(
                        DecoratedBox::new()
                            .child(Text::new(label).class("pill-label"))
                            .class(if active { "pill active" } else { "pill" }),
                    ),
            );
        }
        col = col.child(ScrollView::new().horizontal().child(opts_row));
    }

    for (target, rule) in routes {
        let mut r = Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(target.clone()).max_lines(1).class("row-title grow"));
        if ns.can_edit {
            let mut pills = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center);
            for (opt, label) in [
                (RouteRule::Vpn, t!("через VPN")),
                (RouteRule::Direct, t!("без VPN")),
                (RouteRule::Block, t!("блок")),
            ] {
                let active = *rule == opt;
                let tgt = target.clone();
                pills = pills.child(
                    GestureDetector::new()
                        .on_click(move || {
                            let (tgt, opt) = (tgt.clone(), opt.clone());
                            netd_change(st, move || syn_netd::set_route_rule(&tgt, Some(opt)));
                        })
                        .child(
                            DecoratedBox::new()
                                .child(Text::new(label).class("pill-label"))
                                .class(if active { "pill active" } else { "pill" }),
                        ),
                );
            }
            if !matches!(rule, RouteRule::Vpn | RouteRule::Direct | RouteRule::Block) {
                pills = pills.child(
                    DecoratedBox::new()
                        .child(Text::new(route_rule_label(rule, uplinks)).class("pill-label"))
                        .class("pill active"),
                );
            }
            let tgt_del = target.clone();
            r = r.child(ScrollView::new().horizontal().child(pills)).child(
                Button::new("")
                    .icon(icons::CLOSE)
                    .class("btn round")
                    .on_click(move || {
                        let tgt = tgt_del.clone();
                        netd_change(st, move || syn_netd::set_route_rule(&tgt, None));
                    }),
            );
        } else {
            r = r.child(Text::new(route_rule_label(rule, uplinks)).class("muted small"));
        }
        col = col.child(DecoratedBox::new().child(r).class("row-item"));
    }

    Some(boxed(parts::card(col)))
}
