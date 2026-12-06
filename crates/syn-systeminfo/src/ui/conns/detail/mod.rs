use syn_netd::{Conn, RouteRule, VpnRule};
use syngui::prelude::*;
use syngui::GestureDetector;

use super::{addr, duration_ms, key, service, Data};
use crate::netapps;
use crate::state::icons;
use crate::ui::parts::{self, boxed, W};

fn apply_change(
    data: RwSignal<Data>,
    err_sig: RwSignal<String>,
    f: impl FnOnce() -> std::io::Result<syn_netd::Status> + Send + 'static,
) {
    std::thread::spawn(move || {
        let r = f();
        crate::sampler::refresh_netd();
        run_on_main_thread(move || match r {
            Ok(st) => {
                err_sig.set(String::new());
                data.update(|d| d.status = Some(st));
            }
            Err(e) => err_sig.set(t!("Настройки сети: {e}", e = e)),
        });
    });
}

fn conn_target(c: &Conn, cfg: &syn_netd::Config) -> Option<(String, bool)> {
    if let Some(h) = c.host.as_deref() {
        if let Some(exact) = syn_netd::normalize_target(h) {
            if cfg.vpn.routes.contains_key(&exact) {
                return Some((exact, true));
            }
            let root = syn_netd::root_domain(&exact);
            if cfg.vpn.routes.contains_key(&root) {
                return Some((root, true));
            }
            if let Some((k, _)) = cfg.vpn.routes.iter().find(|(k, _)| syn_netd::domain_matches(k, &exact)) {
                return Some((k.clone(), true));
            }
            return Some((root, true));
        }
    }
    syn_netd::normalize_target(&c.remote).map(|ip| (ip, false))
}

fn routing_controls(
    c: &Conn,
    st: &syn_netd::Status,
    data: RwSignal<Data>,
    err_sig: RwSignal<String>,
) -> Option<W> {
    if !st.can_edit {
        return None;
    }
    let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut any = false;

    if let Some((target, is_domain)) = conn_target(c, &st.config) {
        any = true;
        let cur_rule = st.config.vpn.routes.get(&target).cloned();
        let mut opts: Vec<(Option<RouteRule>, String)> = vec![
            (None, t!("как в системе")),
            (Some(RouteRule::Vpn), t!("через VPN")),
            (Some(RouteRule::Direct), t!("без VPN")),
            (Some(RouteRule::Primary), t!("основной")),
            (Some(RouteRule::Both), t!("все сразу")),
        ];
        for u in &st.uplinks {
            opts.push((
                Some(RouteRule::Iface(u.iface.clone())),
                t!("только {k} · {i}", k = netapps::iface_label(&u.iface, &st.uplinks), i = u.iface),
            ));
        }
        opts.push((Some(RouteRule::Block), t!("блок")));

        let label = if is_domain {
            format!("{} ({target})", t!("Узел"))
        } else {
            format!("{} ({target})", t!("Адрес"))
        };
        let mut row = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(label).max_lines(1).class("muted small"));
        for (rule, pill_txt) in opts {
            let active = rule == cur_rule;
            let tgt = target.clone();
            row = row.child(
                GestureDetector::new()
                    .on_click(move || {
                        let (tgt, rule) = (tgt.clone(), rule.clone());
                        apply_change(data, err_sig, move || syn_netd::set_route_rule(&tgt, rule));
                    })
                    .child(
                        DecoratedBox::new()
                            .child(Text::new(pill_txt).class("pill-label"))
                            .class(if active { "pill active" } else { "pill" }),
                    ),
            );
        }
        col = col.child(ScrollView::new().horizontal().child(row));
    }

    if !c.app.is_empty() {
        any = true;
        let app = c.app.clone();
        let app_name = netapps::info(&app).name;
        let cur_vpn = st.config.vpn.apps.get(&app).copied();
        let vpn_opts: [(Option<VpnRule>, String); 4] = [
            (None, t!("как в системе")),
            (Some(VpnRule::Vpn), t!("через VPN")),
            (Some(VpnRule::VpnOnly), t!("только VPN")),
            (Some(VpnRule::Bypass), t!("без VPN")),
        ];
        let mut row = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(format!("{} ({app_name})", t!("Программа"))).max_lines(1).class("muted small"));
        for (vr, pill_txt) in vpn_opts {
            let active = vr == cur_vpn;
            let a = app.clone();
            row = row.child(
                GestureDetector::new()
                    .on_click(move || {
                        let a = a.clone();
                        apply_change(data, err_sig, move || syn_netd::set_app_vpn(&a, vr));
                    })
                    .child(
                        DecoratedBox::new()
                            .child(Text::new(pill_txt).class("pill-label"))
                            .class(if active { "pill active" } else { "pill" }),
                    ),
            );
        }
        col = col.child(ScrollView::new().horizontal().child(row));
    }

    let err = err_sig.get();
    if !err.is_empty() {
        col = col.child(Text::new(err).max_lines(2).class("muted small conns-err"));
    }

    any.then(|| boxed(DecoratedBox::new().child(col).class("net-actions")))
}

pub fn detail(data: RwSignal<Data>, sel: RwSignal<Option<u64>>) -> W {
    let err_sig: RwSignal<String> = use_signal(String::new());
    boxed(Reactive::new(move || -> Vec<W> {
        let Some(k) = sel.get() else { return vec![] };
        let d = data.get();
        let Some(c) = d.list.iter().find(|c| key(c) == k) else { return vec![] };
        let mut rows = vec![(t!("Начало"), netapps::when_full(c.start))];
        match c.end {
            Some(e) => rows.push((t!("Конец"), format!("{} · {}", netapps::when_full(e), duration_ms(c)))),
            None => rows.push((t!("Состояние"), t!("открыто, {d}", d = duration_ms(c)))),
        }
        let info = netapps::info(&c.app);
        rows.push((
            t!("Программа"),
            if c.app.is_empty() || info.name == c.app {
                info.name
            } else {
                format!("{} ({})", info.name, c.app)
            },
        ));
        if c.pid > 0 {
            rows.push((t!("Процесс"), format!("{} · PID {} · {}", c.comm, c.pid, netapps::user(c.uid))));
        }
        rows.push((
            t!("Куда"),
            format!(
                "{} · {}{}",
                addr(c),
                c.proto.to_uppercase(),
                service(c.port, &c.proto).map(|s| format!(" ({s})")).unwrap_or_default()
            ),
        ));
        if let Some(h) = &c.host {
            rows.push((t!("Узел"), h.clone()));
        }
        rows.push((
            t!("Направление"),
            if c.incoming {
                t!("входящее — к службе на этом компьютере")
            } else {
                t!("исходящее")
            },
        ));
        if !c.iface.is_empty() {
            let uplinks = d.status.as_ref().map(|s| s.uplinks.as_slice()).unwrap_or(&[]);
            let lbl = netapps::iface_label(&c.iface, uplinks);
            rows.push((
                t!("Канал"),
                if lbl == c.iface { c.iface.clone() } else { format!("{lbl} · {}", c.iface) },
            ));
        }
        rows.push((t!("Принято / передано"), format!("{} / {}", parts::bytes(c.rx), parts::bytes(c.tx))));
        if !c.also.is_empty() {
            let mut s = c.also.join("\n");
            if c.more > 0 {
                s.push_str(&format!("\n{}", t!("…и ещё {n}", n = c.more)));
            }
            rows.push((t!("Другие адреса"), s));
        }
        let text: String = rows.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n");
        let head = Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(c.host.clone().unwrap_or_else(|| addr(c))).max_lines(1).selectable(true).class("card-title grow"))
            .child(Button::new(t!("Копировать")).icon(icons::COPY).class("btn").on_click(move || syngui::clipboard::copy(&text)))
            .child(Button::new("").icon(icons::CLOSE).class("btn round").on_click(move || sel.set(None)));
        let kv: W = if viewport_size().get().width >= 900.0 {
            let half = rows.len().div_ceil(2);
            let right = rows.split_off(half);
            boxed(Grid::new(2).gap(16.0).child(parts::kv_list(rows)).child(parts::kv_list(right)))
        } else {
            parts::kv_list(rows)
        };
        let mut card = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(head).child(kv);
        if let Some(st) = d.status.as_ref() {
            if let Some(ctrl) = routing_controls(c, st, data, err_sig) {
                card = card.child(ctrl);
            }
        }
        vec![boxed(DecoratedBox::new().child(card).class("card conns-detail"))]
    }))
}
