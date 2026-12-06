use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use syn_netd::{AppPolicy, Config, Mode, Status, VpnMode, VpnRule};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;
use synshell_common::xdg::{self, DesktopEntry};

use crate::state;
use crate::ui::*;

const PAGE: &str = "uplinks";

type R = Option<std::result::Result<Status, String>>;

#[derive(Clone, Copy)]
struct Sigs {
    st: RwSignal<R>,
    rates: RwSignal<HashMap<String, (f64, f64)>>,
    show_all: RwSignal<bool>,
    filter: RwSignal<String>,
    clear: RwSignal<bool>,
    seen: RwSignal<Vec<String>>,
}

thread_local! {
    static SIGS: Cell<Option<Sigs>> = const { Cell::new(None) };
    static PREV: RefCell<HashMap<String, (u64, u64, Instant)>> = RefCell::new(HashMap::new());
}

fn sigs() -> Sigs {
    SIGS.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = Sigs {
                st: use_signal(None),
                rates: use_signal(HashMap::new()),
                show_all: use_signal(false),
                filter: use_signal(String::new()),
                clear: use_signal(false),
                seen: use_signal(Vec::new()),
            };
            c.set(Some(s));
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                run_on_main_thread(move || {
                    if state::ctx().page.get_untracked() == PAGE {
                        reload(s);
                    }
                });
            });
            s
        }
    })
}

fn err_text(e: std::io::Error) -> String {
    if !syn_netd::installed() {
        t!("Служба synnetd не установлена (пакет synshell-core).")
    } else if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) {
        t!("Служба synnetd не запущена.")
    } else {
        e.to_string()
    }
}

fn strip(r: &R) -> R {
    r.clone().map(|r| {
        r.map(|mut st| {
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

fn set_status(s: Sigs, r: std::result::Result<Status, String>) {
    if let Ok(st) = &r {
        let now = Instant::now();
        let mut rates = HashMap::new();
        PREV.with(|p| {
            let mut p = p.borrow_mut();
            for u in &st.uplinks {
                if let Some((rx, tx, t)) = p.get(&u.iface) {
                    let dt = now.duration_since(*t).as_secs_f64().max(0.1);
                    rates.insert(
                        u.iface.clone(),
                        (u.rx_bytes.saturating_sub(*rx) as f64 / dt, u.tx_bytes.saturating_sub(*tx) as f64 / dt),
                    );
                }
                p.insert(u.iface.clone(), (u.rx_bytes, u.tx_bytes, now));
            }
            if let Some(v) = &st.vpn {
                if let Some((rx, tx, t)) = p.get(&v.iface) {
                    let dt = now.duration_since(*t).as_secs_f64().max(0.1);
                    rates.insert(
                        v.iface.clone(),
                        (v.rx_bytes.saturating_sub(*rx) as f64 / dt, v.tx_bytes.saturating_sub(*tx) as f64 / dt),
                    );
                }
                p.insert(v.iface.clone(), (v.rx_bytes, v.tx_bytes, now));
            }
        });
        s.rates.set(rates);
    }
    let new = Some(r);
    if strip(&s.st.get_untracked()) != strip(&new) {
        s.st.set(new);
    }
}

fn reload(s: Sigs) {
    std::thread::spawn(move || {
        let r = syn_netd::status().map_err(err_text);
        run_on_main_thread(move || set_status(s, r));
    });
}

fn change(f: impl FnOnce(&mut Config) + Send + 'static) {
    let s = sigs();
    let Some(Ok(st)) = s.st.get_untracked() else { return };
    let mut c = st.config.clone();
    f(&mut c);
    std::thread::spawn(move || {
        let r = syn_netd::set_config(c).map_err(|e| e.to_string());
        run_on_main_thread(move || match r {
            Ok(st) => set_status(s, Ok(st)),
            Err(e) => {
                state::toast(t!("Настройки сети: {e}", e = e));
                reload(s);
            }
        });
    });
}

fn start_service() {
    let s = sigs();
    state::toast(t!("Запуск synnetd…"));
    std::thread::spawn(move || {
        let r = syn_system::wifi::service_control("synnetd.service", true);
        std::thread::sleep(std::time::Duration::from_millis(800));
        run_on_main_thread(move || {
            if let Err(e) = r {
                state::toast(t!("Запуск synnetd: {e}", e = e));
            }
            reload(s);
        });
    });
}

fn speed(b: f64) -> String {
    if b >= 1e6 {
        format!("{:.1} {}", b / 1e6, t!("МБ/с"))
    } else if b >= 1e3 {
        format!("{:.0} {}", b / 1e3, t!("КБ/с"))
    } else {
        format!("{:.0} {}", b, t!("Б/с"))
    }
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

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "wifi" => icons::WIFI,
        "ethernet" => "\u{E8BE}",
        "usb" => icons::USB,
        "mobile" => "\u{E1C8}",
        _ => "\u{E894}",
    }
}

fn note_text(note: &str) -> Option<String> {
    Some(match note {
        "single" => t!("Подключён один канал — работает как обычно. Подключите второй (Wi-Fi, кабель, телефон по USB), и его можно будет использовать вместе с первым."),
        "none" => t!("Нет подключения к интернету."),
        "bpf" => t!("Ядро не дало загрузить BPF-программу — выбор канала для отдельных программ недоступен."),
        _ => return None,
    })
}

const MULTI_FRIENDLY: &[&str] = &[
    "qbittorrent",
    "transmission-gtk",
    "transmission-qt",
    "deluge",
    "deluge-gtk",
    "ktorrent",
    "fragments",
    "tixati",
    "biglybt",
    "motrix",
    "aria2c",
    "jdownloader",
    "uget-gtk",
    "persepolis",
    "kget",
    "steam",
];

fn exe_of(e: &DesktopEntry) -> String {
    let w = e.exec.split_whitespace().find(|w| !w.contains('=') && *w != "env").unwrap_or("");
    w.rsplit('/').next().unwrap_or(w).to_string()
}

fn menu_apps() -> Vec<DesktopEntry> {
    let mut v: Vec<DesktopEntry> = xdg::apps()
        .iter()
        .filter(|e| !e.no_display && e.android.is_none() && !exe_of(e).is_empty())
        .filter(|e| !e.exec.contains("://"))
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

fn app_row(e: Option<&DesktopEntry>, exe: &str, hint: String, control: W) -> W {
    let name = e.map(|e| e.name.clone()).unwrap_or_else(|| exe.to_string());
    boxed(
        DecoratedBox::new().class("da-item").child(
            Row::new()
                .gap(14.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(app_icon(e))
                .child(
                    Column::new()
                        .gap(2.0)
                        .class("grow")
                        .child(Text::new(name).max_lines(1).class("da-title"))
                        .child(Text::new(hint).max_lines(1).class("row-hint")),
                )
                .child(control),
        ),
    )
}

fn card(items: Vec<W>) -> W {
    let mut card = Column::new().gap(0.0).cross_axis_alignment(CrossAxisAlignment::Stretch).class("group-card");
    for (n, w) in items.into_iter().enumerate() {
        if n > 0 {
            card = card.child(DecoratedBox::new().class("row-sep"));
        }
        card = card.child(w);
    }
    boxed(card)
}

fn titled(title: String, body: W) -> W {
    boxed(Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(title).class("group-title")).child(body))
}

fn policy_dropdown(exe: String, cur: Option<AppPolicy>, uplinks: &[syn_netd::Uplink]) -> W {
    let mut dd = Dropdown::new()
        .width(240.0)
        .item(DropdownItem::new("system", t!("Как в системе")))
        .item(DropdownItem::new("primary", t!("Только основной канал")))
        .item(DropdownItem::new("both", t!("Все каналы сразу")))
        .item(DropdownItem::new("block", t!("Без сети")));
    for u in uplinks {
        dd = dd.item(DropdownItem::new(format!("iface:{}", u.iface), t!("Только {k} · {i}", k = kind_name(&u.kind), i = u.iface)));
    }
    if let Some(AppPolicy::Iface(i)) = &cur {
        if !uplinks.iter().any(|u| u.iface == *i) {
            dd = dd.item(DropdownItem::new(format!("iface:{i}"), t!("Только {i} (не подключён)", i = i)));
        }
    }
    boxed(
        dd.selected(cur.map(|p| p.id()).unwrap_or_else(|| "system".into()))
            .on_change(move |v: &str| {
                let (exe, p) = (exe.clone(), AppPolicy::from_id(v));
                change(move |c| match p {
                    Some(p) => {
                        if p == AppPolicy::Block {
                            c.vpn.apps.remove(&exe);
                        }
                        c.apps.insert(exe, p);
                    }
                    None => {
                        c.apps.remove(&exe);
                    }
                });
            }),
    )
}

fn uplink_limit_controls(iface: String, cur: syn_netd::Limit) -> W {
    let dd = |down: bool| -> W {
        let now = if down { cur.down_kbps } else { cur.up_kbps };
        let arrow = if down { "↓" } else { "↑" };
        let label = |v: u32| {
            if v == 0 {
                format!("{arrow} {}", t!("без лимита"))
            } else if v % 1024 == 0 {
                format!("{arrow} {}", t!("до {n} МБ/с", n = v / 1024))
            } else {
                format!("{arrow} {}", t!("до {n} КБ/с", n = v))
            }
        };
        let mut presets = vec![0u32, 128, 256, 512, 1024, 2048, 5120, 10240];
        if !presets.contains(&now) {
            presets.push(now);
            presets.sort();
        }
        let mut d = Dropdown::new().width(180.0);
        for v in presets {
            d = d.item(DropdownItem::new(v.to_string(), label(v)));
        }
        let iface = iface.clone();
        boxed(d.selected(now.to_string()).on_change(move |v: &str| {
            let Ok(n) = v.parse::<u32>() else { return };
            let iface = iface.clone();
            change(move |c| {
                let mut l = c.uplink_limits.get(&iface).copied().unwrap_or_default();
                if down {
                    l.down_kbps = n;
                } else {
                    l.up_kbps = n;
                }
                if l.is_none() {
                    c.uplink_limits.remove(&iface);
                } else {
                    c.uplink_limits.insert(iface, l);
                }
            });
        }))
    };
    boxed(Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center).child(dd(true)).child(dd(false)))
}

fn limit_dropdown(exe: String, cur: syn_netd::Limit) -> W {
    let label = |v: u32| {
        if v == 0 {
            t!("Скорость: без ограничения")
        } else if v % 1024 == 0 {
            t!("Приём до {n} МБ/с", n = v / 1024)
        } else {
            t!("Приём до {n} КБ/с", n = v)
        }
    };
    let mut presets = vec![0u32, 128, 512, 1024, 5120, 10240];
    if !presets.contains(&cur.down_kbps) {
        presets.push(cur.down_kbps);
        presets.sort();
    }
    let mut dd = Dropdown::new().width(210.0);
    for v in presets {
        dd = dd.item(DropdownItem::new(v.to_string(), label(v)));
    }
    boxed(dd.selected(cur.down_kbps.to_string()).on_change(move |v: &str| {
        let Ok(n) = v.parse::<u32>() else { return };
        let exe = exe.clone();
        change(move |c| {
            let mut l = c.limits.get(&exe).copied().unwrap_or_default();
            l.down_kbps = n;
            if l.is_none() {
                c.limits.remove(&exe);
            } else {
                c.limits.insert(exe, l);
            }
        });
    }))
}

fn add_row(e: &DesktopEntry) -> W {
    let exe = exe_of(e);
    let hint = [&e.generic_name, &e.comment]
        .into_iter()
        .find(|h| !h.is_empty() && **h != e.name)
        .cloned()
        .unwrap_or_else(|| t!("Процесс {p}", p = exe));
    let x = exe.clone();
    app_row(
        Some(e),
        &exe,
        hint,
        boxed(button(t!("Все каналы"), move || {
            let x = x.clone();
            change(move |c| {
                c.apps.insert(x, AppPolicy::Both);
            });
        })),
    )
}

fn add_exe_row(exe: String, hint: String) -> W {
    let x = exe.clone();
    app_row(
        None,
        &exe,
        hint,
        boxed(button(t!("Все каналы"), move || {
            let x = x.clone();
            change(move |c| {
                c.apps.insert(x, AppPolicy::Both);
            });
        })),
    )
}

fn load_seen(s: Sigs) {
    std::thread::spawn(move || {
        let Ok(t) = syn_netd::traffic() else { return };
        let mut v: Vec<String> = t.apps.iter().map(|a| a.app.clone()).filter(|a| !a.is_empty()).collect();
        v.sort();
        v.dedup();
        run_on_main_thread(move || s.seen.set(v));
    });
}

fn traffic_card(s: Sigs, t: &syn_netd::TrafficConfig) -> W {
    let mb = |n: u32| DropdownItem::new(n.to_string(), t!("{n} МБ", n = n));
    let mut log = Dropdown::new().width(260.0);
    let mut sizes = vec![16u32, 32, 64, 128, 256, 512, 1024];
    if !sizes.contains(&t.log_mb) {
        sizes.push(t.log_mb);
        sizes.sort();
    }
    for n in sizes {
        log = log.item(mb(n));
    }
    let log = log.selected(t.log_mb.to_string()).on_change(|v: &str| {
        if let Ok(n) = v.parse::<u32>() {
            change(move |c| c.traffic.log_mb = n);
        }
    });
    let mut days = Dropdown::new().width(260.0);
    let mut opts = vec![(31u32, t!("Месяц")), (93, t!("3 месяца")), (186, t!("Полгода")), (400, t!("Год")), (1100, t!("3 года"))];
    if !opts.iter().any(|o| o.0 == t.days) {
        opts.push((t.days, t!("{n} дн.", n = t.days)));
    }
    for (n, l) in opts {
        days = days.item(DropdownItem::new(n.to_string(), l));
    }
    let days = days.selected(t.days.to_string()).on_change(|v: &str| {
        if let Ok(n) = v.parse::<u32>() {
            change(move |c| c.traffic.days = n);
        }
    });
    let confirm = s.clear.get();
    let actions: W = if confirm {
        boxed(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Text::new(t!("Удалить журнал соединений и весь архив расхода?")).max_lines(2).class("grow"))
                .child(button(t!("Удалить"), move || {
                    s.clear.set(false);
                    std::thread::spawn(|| {
                        let r = syn_netd::clear_traffic();
                        run_on_main_thread(move || {
                            state::toast(match r {
                                Ok(()) => t!("Журнал соединений и архив очищены"),
                                Err(e) => t!("Очистка: {e}", e = e),
                            })
                        });
                    });
                }))
                .child(button(t!("Отмена"), move || s.clear.set(false))),
        )
    } else {
        boxed(
            Row::new()
                .gap(8.0)
                .child(button(t!("Открыть в Мониторе ресурсов"), || {
                    let _ = std::process::Command::new("syn-systeminfo").arg("network").spawn();
                }))
                .child(button(t!("Очистить журнал и архив"), move || s.clear.set(true))),
        )
    };
    titled(
        t!("Учёт трафика"),
        card(vec![
            row_inline(
                t!("Считать трафик программ"),
                t!("Сколько принимает и передаёт каждая программа, по часам и дням, и журнал соединений: кто, куда и когда соединялся. Смотреть — в Мониторе ресурсов → «Сеть»."),
                Toggle::with_state(t.enabled).on_change(|on| change(move |c| c.traffic.enabled = on)),
            ),
            row(t!("Журнал соединений"), t!("Предел на диске: заполнился — самые старые записи удаляются."), boxed(log)),
            row(t!("Архив расхода"), t!("Сколько хранить расход программ по дням."), boxed(days)),
            row_inline(
                t!("Новые программы в сети"),
                t!("Уведомлять, когда программа впервые соединяется с интернетом: разрешить, запретить сеть или посмотреть соединения"),
                Toggle::with_state(t.notify_new).on_change(|on| change(move |c| c.traffic.notify_new = on)),
            ),
            row_inline(
                t!("Имена узлов"),
                t!("Записывать в журнал имя сайта из ответа DNS (systemd-resolved), а не только адрес"),
                Toggle::with_state(t.hostnames).on_change(|on| change(move |c| c.traffic.hostnames = on)),
            ),
            boxed(DecoratedBox::new().child(actions).class("setting-row")),
        ]),
    )
}

pub fn uplinks() -> W {
    let s = sigs();
    reload(s);
    let body = Reactive::new(move || -> Vec<W> {
        let Some(r) = s.st.get() else { return vec![note(t!("Чтение состояния…"))] };
        let st = match r {
            Ok(st) => st,
            Err(e) => {
                let mut rows = vec![note(e)];
                if syn_netd::installed() {
                    rows.push(boxed(Row::new().child(primary_button(t!("Запустить службу"), start_service))));
                }
                return vec![group(t!("Служба"), rows)];
            }
        };
        let c = st.config.clone();
        let mut out: Vec<W> = Vec::new();

        let mut rows: Vec<W> = st
            .uplinks
            .iter()
            .map(|u| {
                let mut hint = Vec::new();
                if u.primary {
                    hint.push(t!("основной"));
                }
                if let Some(a) = &u.ipv4 {
                    hint.push(a.clone());
                }
                if u.ipv6 {
                    hint.push("IPv6".into());
                }
                if u.dhcp_by_synnetd {
                    hint.push(t!("адрес получен службой"));
                }
                let iface = u.iface.clone();
                let rate = Reactive::new(move || -> Vec<W> {
                    let (rx, tx) = s.rates.get().get(&iface).copied().unwrap_or((0.0, 0.0));
                    vec![boxed(Text::new(format!("↓ {}  ↑ {}", speed(rx), speed(tx))).class("row-value"))]
                });
                boxed(
                    Row::new()
                        .gap(12.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .class("setting-row")
                        .child(Icon::new(kind_icon(&u.kind)).class("wifi-signal"))
                        .child(
                            Column::new()
                                .gap(2.0)
                                .class("row-text")
                                .child(Text::new(format!("{} · {}", kind_name(&u.kind), u.iface)).class("row-label"))
                                .child(Text::new(hint.join(" · ")).class("row-hint")),
                        )
                        .child(rate)
                        .child(uplink_limit_controls(u.iface.clone(), c.uplink_limits.get(&u.iface).copied().unwrap_or_default())),
                )
            })
            .collect();

        if let Some(v) = &st.vpn {
            let v_iface = v.iface.clone();
            let rate = Reactive::new(move || -> Vec<W> {
                let (rx, tx) = s.rates.get().get(&v_iface).copied().unwrap_or((0.0, 0.0));
                vec![boxed(Text::new(format!("↓ {}  ↑ {}", speed(rx), speed(tx))).class("row-value"))]
            });
            let mut vhint = vec![if c.vpn.mode == VpnMode::Selected {
                t!("только выбранные программы и сайты")
            } else {
                t!("весь трафик системы (кроме исключений)")
            }];
            if let Some(ip4) = &v.ipv4 {
                vhint.push(ip4.clone());
            }
            if v.ipv6 {
                vhint.push("IPv6".into());
            }
            rows.push(boxed(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .class("setting-row")
                    .child(Icon::new("\u{E62F}").class("wifi-signal"))
                    .child(
                        Column::new()
                            .gap(2.0)
                            .class("row-text")
                            .child(Text::new(format!("VPN · {}", v.iface)).class("row-label"))
                            .child(Text::new(vhint.join(" · ")).class("row-hint")),
                    )
                    .child(rate)
                    .child(button(t!("Настройки VPN…"), || state::open_page(state::ctx(), "vpn"))),
            ));
        }

        for (iface, l) in c.uplink_limits.iter().filter(|(i, l)| !l.is_none() && !st.uplinks.iter().any(|u| &u.iface == *i)) {
            rows.push(boxed(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .class("setting-row")
                    .child(Icon::new(kind_icon("usb")).class("wifi-signal"))
                    .child(
                        Column::new()
                            .gap(2.0)
                            .class("row-text")
                            .child(Text::new(iface.clone()).class("row-label"))
                            .child(Text::new(t!("не подключён · ограничение сработает при подключении")).class("row-hint")),
                    )
                    .child(uplink_limit_controls(iface.clone(), *l)),
            ));
        }
        if c.uplink_limits.values().any(|l| !l.is_none()) && !c.traffic.enabled {
            rows.push(boxed(
                DecoratedBox::new()
                    .class("setting-row")
                    .child(Text::new(t!("Ограничение скорости каналов работает при включённом «Считать трафик программ» (ниже).")).class("row-hint")),
            ));
        }
        let card_note = |t: String| -> W { boxed(DecoratedBox::new().class("setting-row").child(Text::new(t).class("row-hint"))) };
        if let Some(n) = st.note.as_deref().and_then(note_text) {
            rows.push(card_note(n));
        } else if st.active {
            rows.push(card_note(if c.mode == Mode::Both {
                t!("Все каналы работают одновременно: разные соединения расходятся по разным каналам.")
            } else {
                t!("Трафик идёт через основной канал, остальные — запасные. Программы с выбором «Все каналы сразу» используют все.")
            }));
        }
        out.push(group(t!("Каналы"), rows));

        let mode = Dropdown::new()
            .width(260.0)
            .item(DropdownItem::new("primary", t!("Только основной канал")))
            .item(DropdownItem::new("both", t!("Все каналы сразу")))
            .selected(if c.mode == Mode::Both { "both" } else { "primary" }.to_string())
            .on_change(|v: &str| {
                let m = if v == "both" { Mode::Both } else { Mode::Primary };
                change(move |c| c.mode = m);
            });
        let mut pri = Dropdown::new().width(260.0).item(DropdownItem::new("", t!("Автоматически")));
        let mut names: Vec<(String, String)> = st.uplinks.iter().map(|u| (u.iface.clone(), format!("{} · {}", kind_name(&u.kind), u.iface))).collect();
        if !c.primary.is_empty() && !names.iter().any(|(i, _)| *i == c.primary) {
            names.push((c.primary.clone(), t!("{i} (не подключён)", i = c.primary)));
        }
        for (i, l) in names {
            pri = pri.item(DropdownItem::new(i, l));
        }
        let pri = pri.selected(c.primary.clone()).on_change(|v: &str| {
            let v = v.to_string();
            change(move |c| c.primary = v);
        });
        out.push(group(
            t!("Как использовать"),
            vec![
                row(
                    t!("Режим"),
                    t!("Все каналы сразу — соединения распределяются между Wi-Fi, кабелем и модемом: быстрее загрузки из многих источников (торренты, обновления). Одно соединение всегда идёт через один канал."),
                    mode,
                ),
                row(t!("Основной канал"), t!("Автоматически — по метрике маршрута: кабель, затем Wi-Fi, затем USB-модем."), pri),
                row_inline(
                    t!("Поднимать USB-модемы"),
                    t!("Телефон в режиме USB-модема получает адрес сам, если его не настраивает NetworkManager или другая служба"),
                    Toggle::with_state(c.usb_dhcp).on_change(|on| change(move |c| c.usb_dhcp = on)),
                ),
                row_inline(
                    t!("Раздельное туннелирование VPN"),
                    t!("Выбор программ и сайтов, идущих через VPN или мимо VPN по каналам Multi-WAN"),
                    button(t!("Открыть раздел VPN…"), || state::open_page(state::ctx(), "vpn")),
                ),
            ],
        ));

        let mut phones: Vec<W> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let usb_row = |key: String, name: String, hint: String, cur: Option<syn_netd::UsbChoice>| -> W {
            let label = name.clone();
            let dd = Dropdown::new()
                .width(260.0)
                .item(DropdownItem::new("ask", t!("Спрашивать при подключении")))
                .item(DropdownItem::new("modem", t!("Модем — интернет через телефон")))
                .item(DropdownItem::new("no", t!("Только зарядка и файлы")))
                .selected(
                    match cur {
                        Some(syn_netd::UsbChoice::Modem) => "modem",
                        Some(syn_netd::UsbChoice::No) => "no",
                        None => "ask",
                    }
                    .to_string(),
                )
                .on_change(move |v: &str| {
                    let choice = match v {
                        "modem" => Some(syn_netd::UsbChoice::Modem),
                        "no" => Some(syn_netd::UsbChoice::No),
                        _ => None,
                    };
                    let (k, n) = (key.clone(), name.clone());
                    change(move |c| match choice {
                        Some(choice) => {
                            c.usb_devices.insert(k, syn_netd::UsbDecision { choice, name: n });
                        }
                        None => {
                            c.usb_devices.remove(&k);
                        }
                    });
                });
            row(label, hint, dd)
        };
        for m in &st.usb_modems {
            seen.insert(m.key.clone());
            let name = if m.name.is_empty() { m.iface.clone() } else { m.name.clone() };
            let hint = if m.managed_elsewhere {
                t!("Подключён · {i} · управляет NetworkManager", i = m.iface)
            } else if m.choice.is_none() {
                t!("Подключён · {i} · ждёт вашего выбора — интернет через него не идёт", i = m.iface)
            } else {
                t!("Подключён · {i}", i = m.iface)
            };
            phones.push(usb_row(m.key.clone(), name, hint, m.choice));
        }
        for (k, d) in &c.usb_devices {
            if seen.contains(k) {
                continue;
            }
            let name = if d.name.is_empty() { k.clone() } else { d.name.clone() };
            phones.push(usb_row(k.clone(), name, t!("Не подключён"), Some(d.choice)));
        }
        if !phones.is_empty() {
            out.push(group(t!("Телефоны по USB"), phones));
        }

        let running: HashMap<String, u32> = st.running.iter().map(|r| (r.app.clone(), r.processes)).collect();
        let mut keys: Vec<String> = c.apps.keys().chain(c.limits.keys()).chain(c.vpn.apps.keys()).cloned().collect();
        keys.sort();
        keys.dedup();
        let rows: Vec<W> = keys
            .iter()
            .map(|exe| {
                let p = c.apps.get(exe);
                let vr = c.vpn.apps.get(exe);
                let lim = c.limits.get(exe).copied().unwrap_or_default();
                let e = app_for_exe(exe);
                let mut hint = match running.get(exe) {
                    Some(n) => t!("Запущена · процессов {n}", n = n),
                    None => t!("Процесс {p}", p = exe),
                };
                match vr {
                    Some(VpnRule::Vpn) => hint = format!("{hint} · {}", t!("через VPN")),
                    Some(VpnRule::VpnOnly) => hint = format!("{hint} · {}", t!("только через VPN")),
                    Some(VpnRule::Bypass) => hint = format!("{hint} · {}", t!("без VPN")),
                    None => {}
                }
                if let Some(AppPolicy::Iface(i)) = p {
                    if !st.uplinks.iter().any(|u| u.iface == *i) {
                        hint = t!("{h} · канал {i} не подключён — через основной", h = hint, i = i);
                    }
                }
                if p == Some(&AppPolicy::Block) {
                    hint = t!("{h} · сеть запрещена", h = hint);
                }
                let controls = Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(limit_dropdown(exe.clone(), lim))
                    .child(policy_dropdown(exe.clone(), p.cloned(), &st.uplinks));
                app_row(e.as_ref(), exe, hint, boxed(controls))
            })
            .collect();
        out.push(titled(
            t!("Программы"),
            if rows.is_empty() {
                note(t!("Все программы идут как в системе. Добавьте программу ниже, чтобы выбрать для неё канал."))
            } else {
                card(rows)
            },
        ));
        let friendly: Vec<W> = menu_apps()
            .iter()
            .filter(|e| MULTI_FRIENDLY.contains(&exe_of(e).as_str()) && !c.apps.contains_key(&exe_of(e)))
            .map(add_row)
            .collect();
        if !friendly.is_empty() {
            out.push(titled(t!("Полезно все каналы сразу"), card(friendly)));
        }
        out.push(traffic_card(s, &c.traffic));
        vec![boxed(Column::new().gap(18.0).cross_axis_alignment(CrossAxisAlignment::Stretch).children(out))]
    });
    let more = Reactive::new(move || -> Vec<W> {
        if !matches!(s.st.get(), Some(Ok(_))) {
            return vec![];
        }
        if !s.show_all.get() {
            return vec![boxed(Row::new().child(button(t!("Добавить другую программу"), move || {
                load_seen(s);
                s.show_all.set(true);
            })))];
        }
        let list = Reactive::new(move || -> Vec<W> {
            let Some(Ok(st)) = s.st.get() else { return vec![] };
            let q = s.filter.get().to_lowercase();
            let menu = menu_apps();
            let mut rows: Vec<W> = menu
                .iter()
                .filter(|e| !st.config.apps.contains_key(&exe_of(e)))
                .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q) || exe_of(e).to_lowercase().contains(&q))
                .take(60)
                .map(add_row)
                .collect();
            let in_menu = |x: &str| menu.iter().any(|e| exe_of(e) == x);
            let seen = s.seen.get();
            for x in seen
                .iter()
                .filter(|x| !in_menu(x) && !st.config.apps.contains_key(*x))
                .filter(|x| q.is_empty() || x.to_lowercase().contains(&q))
                .take(40)
            {
                rows.push(add_exe_row(x.clone(), t!("Процесс {p} · ходил в сеть, ярлыка в меню нет", p = x)));
            }
            let typed = s.filter.get().trim().to_string();
            if !typed.is_empty()
                && !typed.contains(char::is_whitespace)
                && !in_menu(&typed)
                && !seen.contains(&typed)
                && !st.config.apps.contains_key(&typed)
            {
                rows.push(add_exe_row(typed.clone(), t!("Добавить по имени процесса или пути: {p}", p = typed)));
            }
            vec![if rows.is_empty() { note(t!("Ничего не найдено")) } else { card(rows) }]
        });
        vec![titled(
            t!("Все программы"),
            boxed(
                Column::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        TextField::new()
                            .text(s.filter.get_untracked())
                            .placeholder(t!("Найти программу или ввести имя процесса (hf, curl…)"))
                            .on_change(move |v| s.filter.set(v.to_string())),
                    )
                    .child(list),
            ),
        )]
    });
    page(
        t!("Подключения к интернету"),
        t!("Несколько подключений сразу: Wi-Fi, кабель, телефон по USB и VPN. Один канал основной или все вместе — для всей системы и для каждой программы."),
        vec![boxed(Column::new().gap(18.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(body).child(more))],
    )
}
