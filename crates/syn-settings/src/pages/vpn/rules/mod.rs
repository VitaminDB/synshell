use std::collections::HashMap;

use syn_netd::{normalize_target, AppPolicy, Config, RouteRule, Uplink, VpnMode, VpnRule};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;
use synshell_common::xdg::{self, DesktopEntry};

use super::{reload_light, set_netd, Sigs};
use crate::state;
use crate::ui::*;

fn change_netd(s: Sigs, f: impl FnOnce(&mut Config) + Send + 'static) {
    let Some(Ok(st)) = s.netd.get_untracked() else { return };
    let mut c = st.config;
    f(&mut c);
    std::thread::spawn(move || {
        let r = syn_netd::set_config(c).map_err(|e| e.to_string());
        run_on_main_thread(move || match r {
            Ok(st) => set_netd(s, Ok(st)),
            Err(e) => {
                state::toast(t!("Настройки маршрутизации: {e}", e = e));
                reload_light(s);
            }
        });
    });
}

fn start_synnetd(s: Sigs) {
    state::toast(t!("Запуск synnetd…"));
    std::thread::spawn(move || {
        let r = syn_system::wifi::service_control("synnetd.service", true);
        std::thread::sleep(std::time::Duration::from_millis(800));
        run_on_main_thread(move || {
            if let Err(e) = r {
                state::toast(format!("synnetd: {e}"));
            }
            reload_light(s);
        });
    });
}

fn kind_name(kind: &str) -> String {
    match kind {
        "wifi" => "Wi-Fi".into(),
        "ethernet" => t!("Проводная сеть"),
        "usb" => t!("USB-модем"),
        "mobile" => t!("Мобильная сеть"),
        _ => t!("Сеть"),
    }
}

fn exe_of(e: &DesktopEntry) -> String {
    let w = e.exec.split_whitespace().find(|w| !w.contains('=') && *w != "env").unwrap_or("");
    w.rsplit('/').next().unwrap_or(w).to_string()
}

fn menu_apps() -> Vec<DesktopEntry> {
    let mut v: Vec<DesktopEntry> = xdg::apps()
        .iter()
        .filter(|e| !e.no_display && e.android.is_none() && !exe_of(e).is_empty() && !e.exec.contains("://"))
        .cloned()
        .collect();
    v.sort_by_key(|e| e.name.to_lowercase());
    let mut seen = std::collections::HashSet::new();
    v.retain(|e| seen.insert(exe_of(e)));
    v
}

fn app_for_exe(exe: &str) -> Option<DesktopEntry> {
    xdg::apps().iter().find(|e| exe_of(e) == exe && !e.exec.contains("://")).cloned()
}

fn app_icon(e: Option<&DesktopEntry>) -> W {
    match e.and_then(|e| xdg::lookup_icon(&e.icon)) {
        Some(p) => boxed(Image::new(p.to_string_lossy()).placeholder(false).class("da-app-icon")),
        None => boxed(Icon::new(icons::APPS).class("da-app-icon da-icon-fallback")),
    }
}

fn load_seen_apps(s: Sigs) {
    std::thread::spawn(move || {
        let Ok(t) = syn_netd::traffic() else { return };
        let mut v: Vec<String> = t.apps.iter().map(|a| a.app.clone()).filter(|a| !a.is_empty()).collect();
        v.sort();
        v.dedup();
        run_on_main_thread(move || s.seen_apps.set(v));
    });
}

fn app_vpn_dropdown(s: Sigs, exe: String, cur_vpn: Option<VpnRule>, blocked: bool) -> W {
    let selected = if blocked {
        "block".to_string()
    } else {
        cur_vpn.map(|r| r.id().to_string()).unwrap_or_else(|| "system".into())
    };
    let dd = Dropdown::new()
        .width(230.0)
        .item(DropdownItem::new("system", t!("VPN: как в системе")))
        .item(DropdownItem::new("vpn", t!("Через VPN")))
        .item(DropdownItem::new("vpn_only", t!("Только через VPN (блок без VPN)")))
        .item(DropdownItem::new("bypass", t!("Без VPN (напрямую)")))
        .item(DropdownItem::new("block", t!("Без сети")))
        .selected(selected)
        .on_change(move |v: &str| {
            let exe = exe.clone();
            let val = v.to_string();
            change_netd(s, move |c| match val.as_str() {
                "block" => {
                    c.vpn.apps.remove(&exe);
                    c.apps.insert(exe, AppPolicy::Block);
                }
                "system" => {
                    if c.apps.get(&exe) == Some(&AppPolicy::Block) {
                        c.apps.remove(&exe);
                    }
                    c.vpn.apps.remove(&exe);
                }
                other => {
                    if c.apps.get(&exe) == Some(&AppPolicy::Block) {
                        c.apps.remove(&exe);
                    }
                    if let Some(r) = VpnRule::from_id(other) {
                        c.vpn.apps.insert(exe, r);
                    }
                }
            });
        });
    boxed(dd)
}

fn app_channel_dropdown(s: Sigs, exe: String, cur: Option<AppPolicy>, uplinks: &[Uplink]) -> W {
    let mut dd = Dropdown::new()
        .width(210.0)
        .item(DropdownItem::new("system", t!("Канал: как в системе")))
        .item(DropdownItem::new("primary", t!("Только основной")))
        .item(DropdownItem::new("both", t!("Все каналы сразу")));
    for u in uplinks {
        dd = dd.item(DropdownItem::new(format!("iface:{}", u.iface), t!("Только {k} · {i}", k = kind_name(&u.kind), i = u.iface)));
    }
    if let Some(AppPolicy::Iface(i)) = &cur {
        if !uplinks.iter().any(|u| u.iface == *i) {
            dd = dd.item(DropdownItem::new(format!("iface:{i}"), t!("Только {i} (отключён)", i = i)));
        }
    }
    let sel = match &cur {
        Some(AppPolicy::Block) | None => "system".into(),
        Some(p) => p.id(),
    };
    boxed(dd.selected(sel).on_change(move |v: &str| {
        let exe = exe.clone();
        let pol = AppPolicy::from_id(v);
        change_netd(s, move |c| match pol {
            Some(p) => {
                c.apps.insert(exe, p);
            }
            None => {
                if c.apps.get(&exe) != Some(&AppPolicy::Block) {
                    c.apps.remove(&exe);
                }
            }
        });
    }))
}

fn route_rule_dropdown(
    selected: String,
    uplinks: &[Uplink],
    width: f32,
    on_pick: impl Fn(String) + Send + Sync + 'static,
) -> W {
    let mut dd = Dropdown::new()
        .width(width)
        .item(DropdownItem::new("vpn", t!("Через VPN")))
        .item(DropdownItem::new("direct", t!("Без VPN (напрямую)")))
        .item(DropdownItem::new("primary", t!("Без VPN · основной канал")))
        .item(DropdownItem::new("both", t!("Без VPN · все каналы сразу")))
        .item(DropdownItem::new("block", t!("Заблокировать")));
    for u in uplinks {
        dd = dd.item(DropdownItem::new(format!("iface:{}", u.iface), t!("Только {k} · {i}", k = kind_name(&u.kind), i = u.iface)));
    }
    if let Some(iface) = selected.strip_prefix("iface:") {
        if !uplinks.iter().any(|u| u.iface == iface) {
            dd = dd.item(DropdownItem::new(selected.clone(), t!("Только {i} (отключён)", i = iface)));
        }
    }
    boxed(dd.selected(selected).on_change(move |v: &str| on_pick(v.to_string())))
}

pub(super) fn section(s: Sigs) -> W {
    let main = Reactive::new(move || -> Vec<W> {
        let Some(res) = s.netd.get() else {
            return vec![group(t!("Раздельное туннелирование (synnetd)"), vec![note(t!("Чтение состояния службы…"))])];
        };
        let st = match res {
            Ok(st) => st,
            Err(e) => {
                let mut rows = vec![note(e)];
                if syn_netd::installed() {
                    rows.push(boxed(Row::new().class("setting-row").child(primary_button(t!("Запустить synnetd"), move || start_synnetd(s)))));
                }
                return vec![group(t!("Раздельное туннелирование (synnetd)"), rows)];
            }
        };

        let c = st.config.clone();
        let uplinks = st.uplinks.clone();

        let mode_dd = Dropdown::new()
            .width(300.0)
            .item(DropdownItem::new("all", t!("Весь трафик через VPN (кроме исключений)")))
            .item(DropdownItem::new("selected", t!("Только выбранные программы и адреса через VPN")))
            .selected(if c.vpn.mode == VpnMode::Selected { "selected" } else { "all" }.to_string())
            .on_change(move |v: &str| {
                let m = if v == "selected" { VpnMode::Selected } else { VpnMode::All };
                change_netd(s, move |cfg| cfg.vpn.mode = m);
            });

        let mut up_dd = Dropdown::new()
            .width(300.0)
            .item(DropdownItem::new("", t!("Автоматически (основной канал)")));
        for u in &uplinks {
            up_dd = up_dd.item(DropdownItem::new(u.iface.clone(), format!("{} · {}", kind_name(&u.kind), u.iface)));
        }
        if !c.vpn.uplink.is_empty() && !uplinks.iter().any(|u| u.iface == c.vpn.uplink) {
            up_dd = up_dd.item(DropdownItem::new(c.vpn.uplink.clone(), t!("{i} (не подключён)", i = c.vpn.uplink)));
        }
        let up_dd = up_dd.selected(c.vpn.uplink.clone()).on_change(move |v: &str| {
            let val = v.to_string();
            change_netd(s, move |cfg| cfg.vpn.uplink = val);
        });

        let mode_card = group(
            t!("Режим VPN и Multi-WAN"),
            vec![
                row(
                    t!("Поведение при включённом VPN"),
                    t!("«Весь трафик» — система идёт через VPN, выбранные ниже программы и сайты могут обходить VPN. «Только выбранные» — система работает без VPN, а через VPN идут только отмеченные программы и сайты."),
                    mode_dd,
                ),
                row(
                    t!("Физический канал для самого VPN"),
                    t!("Через какое подключение отправлять шифрованный туннель VPN при нескольких каналах (Wi-Fi, кабель, USB-модем)"),
                    up_dd,
                ),
            ],
        );

        let running: HashMap<String, u32> = st.running.iter().map(|r| (r.app.clone(), r.processes)).collect();
        let mut app_keys: Vec<String> = c.vpn.apps.keys().chain(c.apps.keys()).cloned().collect();
        app_keys.sort();
        app_keys.dedup();

        let mut app_rows: Vec<W> = Vec::new();
        if app_keys.is_empty() {
            app_rows.push(boxed(
                DecoratedBox::new()
                    .class("setting-row")
                    .child(Text::new(t!("Индивидуальных правил для программ нет — все следуют общему режиму VPN и канала.")).class("row-hint")),
            ));
        } else {
            for exe in &app_keys {
                let v_rule = c.vpn.apps.get(exe).copied();
                let w_pol = c.apps.get(exe).cloned();
                let blocked = w_pol == Some(AppPolicy::Block);
                let entry = app_for_exe(exe);
                let title = entry.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| exe.clone());
                let hint = match running.get(exe) {
                    Some(n) => t!("Запущена · процессов {n} ({p})", n = n, p = exe),
                    None => t!("Процесс {p}", p = exe),
                };
                let exe_del = exe.clone();
                let mut controls = Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(app_vpn_dropdown(s, exe.clone(), v_rule, blocked));
                if !blocked {
                    controls = controls.child(app_channel_dropdown(s, exe.clone(), w_pol, &uplinks));
                }
                controls = controls.child(danger_icon_button(icons::DELETE, move || {
                    let k = exe_del.clone();
                    change_netd(s, move |cfg| {
                        cfg.vpn.apps.remove(&k);
                        cfg.apps.remove(&k);
                    });
                }));
                app_rows.push(boxed(
                    DecoratedBox::new().class("da-item").child(
                        Row::new()
                            .gap(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(app_icon(entry.as_ref()))
                            .child(
                                Column::new()
                                    .gap(2.0)
                                    .class("grow")
                                    .child(Text::new(title).max_lines(1).class("da-title"))
                                    .child(Text::new(hint).max_lines(1).class("row-hint")),
                            )
                            .child(controls),
                    ),
                ));
            }
        }

        let apps_card = group(t!("Программы (VPN и каналы)"), app_rows);

        let mut route_rows: Vec<W> = Vec::new();
        let add_target = {
            let uplinks_for_dd = uplinks.clone();
            let cur_r = s.route_rule.get();
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .class("setting-row")
                .child(
                    TextField::with_text(s.route_input.get_untracked())
                        .placeholder(t!("Домен, IP или подсеть (youtube.com, 1.2.3.4, 10.0.0.0/8)"))
                        .on_change(move |v| s.route_input.set(v.to_string()))
                        .class("grow"),
                )
                .child(route_rule_dropdown(cur_r, &uplinks_for_dd, 230.0, move |v| s.route_rule.set(v)))
                .child(primary_button(t!("Добавить"), move || {
                    let raw = s.route_input.get_untracked();
                    let Some(key) = normalize_target(&raw) else {
                        state::toast(t!("Укажите корректный домен, IP-адрес или подсеть CIDR"));
                        return;
                    };
                    let Some(rule) = RouteRule::from_id(&s.route_rule.get_untracked()) else { return };
                    s.route_input.set(String::new());
                    change_netd(s, move |cfg| {
                        cfg.vpn.routes.insert(key, rule);
                    });
                }))
        };
        route_rows.push(boxed(add_target));

        if c.vpn.routes.is_empty() {
            route_rows.push(boxed(
                DecoratedBox::new()
                    .class("setting-row")
                    .child(Text::new(t!("Правил для отдельных сайтов и адресов пока нет. Можно также назначить правило любому соединению прямо из Системного монитора → «Сеть» → «Соединения».")).class("row-hint")),
            ));
        } else {
            for (target, rule) in &c.vpn.routes {
                let t1 = target.clone();
                let t2 = target.clone();
                let dd = route_rule_dropdown(rule.id(), &uplinks, 230.0, move |v| {
                    if let Some(r) = RouteRule::from_id(&v) {
                        let k = t1.clone();
                        change_netd(s, move |cfg| {
                            cfg.vpn.routes.insert(k, r);
                        });
                    }
                });
                route_rows.push(row_inline(
                    target,
                    if target.contains('/') {
                        t!("Подсеть")
                    } else if target.parse::<std::net::IpAddr>().is_ok() {
                        t!("IP-адрес")
                    } else {
                        t!("Домен и все поддомены")
                    },
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(dd)
                        .child(danger_icon_button(icons::DELETE, move || {
                            let k = t2.clone();
                            change_netd(s, move |cfg| {
                                cfg.vpn.routes.remove(&k);
                            });
                        })),
                ));
            }
        }

        let routes_card = group(t!("Сайты, домены и соединения"), route_rows);

        vec![mode_card, apps_card, app_picker_section(s), routes_card]
    });

    boxed(Column::new().gap(18.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(main))
}

fn app_picker_section(s: Sigs) -> W {
    let picker = Reactive::new(move || -> Vec<W> {
        if !s.show_app_picker.get() {
            return vec![boxed(
                Row::new().child(button(t!("Добавить программу в правила VPN…"), move || {
                    load_seen_apps(s);
                    s.show_app_picker.set(true);
                })),
            )];
        }

        let list = Reactive::new(move || -> Vec<W> {
            let Some(Ok(st)) = s.netd.get() else { return vec![] };
            let q = s.app_query.get().trim().to_lowercase();
            let menu = menu_apps();
            let mut rows: Vec<W> = Vec::new();

            for e in menu
                .iter()
                .filter(|e| !st.config.vpn.apps.contains_key(&exe_of(e)))
                .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q) || exe_of(e).to_lowercase().contains(&q))
                .take(40)
            {
                let exe = exe_of(e);
                rows.push(picker_row(s, Some(e), exe, e.comment.clone()));
            }

            let in_menu = |x: &str| menu.iter().any(|e| exe_of(e) == x);
            for x in s
                .seen_apps
                .get()
                .iter()
                .filter(|x| !in_menu(x) && !st.config.vpn.apps.contains_key(*x))
                .filter(|x| q.is_empty() || x.to_lowercase().contains(&q))
                .take(30)
            {
                rows.push(picker_row(s, None, x.clone(), t!("Процесс {p} · выходил в сеть", p = x)));
            }

            let typed = s.app_query.get().trim().to_string();
            if !typed.is_empty()
                && !typed.contains(char::is_whitespace)
                && !in_menu(&typed)
                && !st.config.vpn.apps.contains_key(&typed)
            {
                rows.push(picker_row(s, None, typed.clone(), t!("По имени процесса или пути: {p}", p = typed)));
            }

            if rows.is_empty() {
                vec![note(t!("Ничего не найдено"))]
            } else {
                vec![group("", rows)]
            }
        });

        vec![boxed(
            Column::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Text::new(t!("Выбор программы")).class("group-title grow"))
                        .child(button(t!("Свернуть"), move || s.show_app_picker.set(false))),
                )
                .child(
                    TextField::with_text(s.app_query.get_untracked())
                        .placeholder(t!("Найти программу или ввести имя процесса (chromium, steam, qbittorrent, curl…)"))
                        .on_change(move |v| s.app_query.set(v.to_string())),
                )
                .child(list),
        )]
    });
    boxed(picker)
}

fn picker_row(s: Sigs, entry: Option<&DesktopEntry>, exe: String, hint: String) -> W {
    let title = entry.map(|e| e.name.clone()).unwrap_or_else(|| exe.clone());
    let hint = if hint.is_empty() { t!("Процесс {p}", p = exe) } else { hint };
    let e1 = exe.clone();
    let e2 = exe.clone();
    boxed(
        DecoratedBox::new().class("da-item").child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(app_icon(entry))
                .child(
                    Column::new()
                        .gap(2.0)
                        .class("grow")
                        .child(Text::new(title).max_lines(1).class("da-title"))
                        .child(Text::new(hint).max_lines(1).class("row-hint")),
                )
                .child(
                    Row::new()
                        .gap(6.0)
                        .child(Button::new(t!("Через VPN")).class("btn small primary").on_click(move || {
                            let k = e1.clone();
                            change_netd(s, move |cfg| {
                                if cfg.apps.get(&k) == Some(&AppPolicy::Block) {
                                    cfg.apps.remove(&k);
                                }
                                cfg.vpn.apps.insert(k, VpnRule::Vpn);
                            });
                        }))
                        .child(Button::new(t!("Без VPN")).class("btn small").on_click(move || {
                            let k = e2.clone();
                            change_netd(s, move |cfg| {
                                if cfg.apps.get(&k) == Some(&AppPolicy::Block) {
                                    cfg.apps.remove(&k);
                                }
                                cfg.vpn.apps.insert(k, VpnRule::Bypass);
                            });
                        })),
                ),
        ),
    )
}
