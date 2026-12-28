use std::sync::{Arc, Mutex};

use syn_system::vpn::proton::qr::{signin_qr, QrCode, QrEvent, QrSignin};
use syn_system::vpn::proton::{self as pvpn, ConnectTarget, ProtonCountry, ProtonState, NEED_2FA};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;
use syngui::GestureDetector;

use super::{reload_full, reload_light, CountryFilter, Sigs};
use crate::state;
use crate::ui::*;

fn run_proton(
    s: Sigs,
    label: String,
    f: impl FnOnce() -> std::result::Result<ProtonState, String> + Send + 'static,
) {
    s.busy.set(Some(label.clone()));
    state::toast(format!("{label}…"));
    std::thread::spawn(move || {
        let r = f();
        let cat = pvpn::catalog::load();
        run_on_main_thread(move || {
            s.busy.set(None);
            match r {
                Ok(st) => {
                    s.proton.set(st);
                    if !cat.countries.is_empty() && !Arc::ptr_eq(&s.catalog.get_untracked(), &cat) {
                        s.catalog.set_always(cat);
                    }
                    state::toast(t!("{label}: готово", label = label));
                    reload_light(s);
                }
                Err(e) => {
                    state::toast(format!("{label}: {e}"));
                    reload_full(s);
                }
            }
        });
    });
}

fn tag(text: impl Into<String>, accent: bool) -> W {
    boxed(
        DecoratedBox::new()
            .class(if accent { "vpn-tag vpn-tag-accent" } else { "vpn-tag" })
            .child(Text::new(text.into()).class("vpn-tag-label")),
    )
}

fn chip(label: String, selected: bool, on_click: impl Fn() + Send + Sync + 'static) -> W {
    boxed(
        GestureDetector::new()
            .on_click(on_click)
            .child(
                DecoratedBox::new()
                    .class(if selected { "wall-ws-chip selected" } else { "wall-ws-chip" })
                    .child(Text::new(label).class("wall-ws-label")),
            ),
    )
}

pub(super) fn section(s: Sigs) -> W {
    let user = use_signal(String::new());
    let pass = use_signal(String::new());
    let show_pass = use_signal(false);
    let totp = use_signal(String::new());
    let dns_text = use_signal(String::new());

    let main_cards = Reactive::new(move || -> Vec<W> {
        let pst = s.proton.get();
        let busy = s.busy.get();

        if !pst.installed {
            return vec![group(
                "Proton VPN",
                vec![note(t!("Клиент protonvpn (CLI) не найден. Установите пакет proton-vpn-cli, чтобы управлять подключением отсюда."))],
            )];
        }

        if !pst.signed_in {
            return vec![qr_card(s), signin_card(s, user, pass, show_pass, totp, busy)];
        }

        if dns_text.get_untracked().is_empty() && !pst.settings.custom_dns_ips.is_empty() {
            dns_text.set(pst.settings.custom_dns_ips.clone());
        }

        vec![
            hero_card(s, &pst, busy.as_deref()),
            browser_card(s),
            settings_card(s, &pst, dns_text, busy.is_some()),
        ]
    });

    boxed(Column::new().gap(18.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(main_cards))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum QrStage {
    Idle,
    Loading,
    Ready(QrCode),
    Confirmed,
    Expired,
    Failed(String),
}

/// Идущий вход и его номер: события прежних попыток отбрасываются.
static QR_SIGNIN: Mutex<(u64, Option<QrSignin>)> = Mutex::new((0, None));

fn qr_next(run: Option<QrSignin>) -> u64 {
    let mut g = QR_SIGNIN.lock().unwrap();
    g.0 += 1;
    g.1 = run;
    g.0
}

fn qr_cancel(s: Sigs) {
    qr_next(None);
    s.qr.set(QrStage::Idle);
}

fn qr_start(s: Sigs) {
    let id = qr_next(None);
    s.qr.set(QrStage::Loading);
    let started = signin_qr(move |ev| {
        run_on_main_thread(move || {
            if QR_SIGNIN.lock().unwrap().0 == id {
                qr_event(s, ev);
            }
        });
    });
    match started {
        Ok(run) => QR_SIGNIN.lock().unwrap().1 = Some(run),
        Err(e) => s.qr.set(QrStage::Failed(e)),
    }
}

fn qr_event(s: Sigs, ev: QrEvent) {
    match ev {
        QrEvent::Code(c) => s.qr.set(QrStage::Ready(c)),
        QrEvent::Confirmed => s.qr.set(QrStage::Confirmed),
        QrEvent::Expired => s.qr.set(QrStage::Expired),
        QrEvent::Failed(e) => s.qr.set(QrStage::Failed(e)),
        QrEvent::Done(st) => {
            qr_cancel(s);
            s.auth_err.set(None);
            s.need_2fa.set(false);
            s.proton.set(*st);
            let cat = pvpn::catalog::load();
            if !cat.countries.is_empty() {
                s.catalog.set_always(cat);
            }
            state::toast(t!("Вход в Proton VPN выполнен"));
        }
    }
}

fn qr_card(s: Sigs) -> W {
    let start = |label: String| primary_button(label, move || qr_start(s));
    let rows = match s.qr.get() {
        QrStage::Idle => vec![row_inline(
            t!("Войти с телефона"),
            t!("Пароль и код 2FA на этом компьютере вводить не нужно"),
            start(t!("Показать QR-код")),
        )],
        QrStage::Loading => vec![note(t!("Запрашиваю код у Proton…"))],
        QrStage::Confirmed => vec![note(t!("Подтверждено. Загружаю данные аккаунта…"))],
        QrStage::Expired => vec![row_inline(t!("Код устарел"), t!("Он действует 10 минут"), start(t!("Новый код")))],
        QrStage::Failed(e) => vec![row_inline(t!("Не удалось войти по QR"), e, start(t!("Повторить")))],
        QrStage::Ready(c) => {
            let transfer = s.qr_transfer.get();
            let (data, hint) = if transfer {
                (c.transfer(), t!("В приложении Proton Mail, Pass или Drive откройте настройки аккаунта → «Войти на другом устройстве» и наведите камеру."))
            } else {
                (c.link(), t!("Наведите камеру телефона и подтвердите вход в приложении Proton VPN или в браузере."))
            };
            vec![
                boxed(
                    Row::new()
                        .gap(8.0)
                        .class("setting-row")
                        .child(chip(t!("Камера телефона"), !transfer, move || s.qr_transfer.set(false)))
                        .child(chip(t!("Приложение Proton"), transfer, move || s.qr_transfer.set(true))),
                ),
                boxed(
                    Column::new()
                        .gap(12.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .class("setting-row")
                        .children(qr(&data))
                        .child(Text::new(c.code.clone()).class("hw-title"))
                        .child(Text::new(hint).max_lines(3).class("row-hint")),
                ),
                row_inline(
                    t!("Жду подтверждения…"),
                    t!("Код действует {n} минут. Подтверждайте только код с этого экрана.", n = c.lifetime.as_secs() / 60),
                    button(t!("Отмена"), move || qr_cancel(s)),
                ),
            ]
        }
    };
    group(t!("Proton VPN — вход по QR"), rows)
}

fn signin_card(
    s: Sigs,
    user: RwSignal<String>,
    pass: RwSignal<String>,
    show_pass: RwSignal<bool>,
    totp: RwSignal<String>,
    busy: Option<String>,
) -> W {
    let err = s.auth_err.get();
    let show_2fa = s.need_2fa.get();
    let is_busy = busy.is_some();

    let submit = move || {
        if s.busy.get_untracked().is_some() {
            return;
        }
        let u = user.get_untracked();
        let p = pass.get_untracked();
        let code = totp.get_untracked();
        let code_opt = (!code.trim().is_empty()).then(|| code.trim().to_string());
        qr_cancel(s);
        s.auth_err.set(None);
        s.busy.set(Some(t!("Вход в Proton VPN…")));
        std::thread::spawn(move || {
            let r = pvpn::signin(&u, &p, code_opt.as_deref());
            let cat = pvpn::catalog::load();
            run_on_main_thread(move || {
                s.busy.set(None);
                match r {
                    Ok(st) => {
                        pass.set(String::new());
                        totp.set(String::new());
                        s.need_2fa.set(false);
                        s.proton.set(st);
                        if !cat.countries.is_empty() {
                            s.catalog.set_always(cat);
                        }
                        state::toast(t!("Вход в Proton VPN выполнен"));
                    }
                    Err(e) if e == NEED_2FA => {
                        s.need_2fa.set(true);
                        s.auth_err.set(Some(t!("Аккаунт защищён 2FA — введите 6-значный код из приложения аутентификации")));
                    }
                    Err(e) => {
                        s.auth_err.set(Some(e));
                    }
                }
            });
        });
    };

    let mut rows = vec![
        row(
            t!("Аккаунт Proton"),
            t!("Имя пользователя или адрес электронной почты Proton"),
            TextField::with_text(user.get_untracked())
                .placeholder("user@proton.me")
                .disabled(is_busy)
                .on_change(move |v| user.set(v.to_string()))
                .class("grow"),
        ),
        row(
            t!("Пароль"),
            "",
            Row::new()
                .gap(6.0)
                .child(
                    TextField::with_text(pass.get_untracked())
                        .obscure(!show_pass.get())
                        .placeholder(t!("Пароль"))
                        .disabled(is_busy)
                        .on_change(move |v| pass.set(v.to_string()))
                        .class("grow"),
                )
                .child(button(if show_pass.get() { t!("Скрыть") } else { t!("Показать") }, move || {
                    show_pass.set(!show_pass.get_untracked());
                })),
        ),
    ];

    if show_2fa {
        rows.push(row(
            t!("Код 2FA (TOTP)"),
            t!("Одноразовый код из приложения-аутентификатора или резервный код"),
            TextField::with_text(totp.get_untracked())
                .placeholder("123456")
                .disabled(is_busy)
                .on_change(move |v| totp.set(v.to_string()))
                .class("grow"),
        ));
    }

    if let Some(e) = err {
        rows.push(boxed(DecoratedBox::new().class("setting-row").child(Text::new(e).max_lines(3).class("error-text"))));
    }

    rows.push(boxed(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("setting-row")
            .child(if !show_2fa {
                boxed(button(t!("У меня включена 2FA"), move || s.need_2fa.set(true)))
            } else {
                boxed(DecoratedBox::new())
            })
            .child(DecoratedBox::new().class("grow"))
            .child(if let Some(b) = busy {
                boxed(Text::new(b).class("row-hint"))
            } else {
                boxed(primary_button(t!("Войти"), submit))
            }),
    ));

    group(t!("Вход по паролю"), rows)
}

fn hero_card(s: Sigs, pst: &ProtonState, busy: Option<&str>) -> W {
    let status_title = if let Some(b) = busy {
        b.to_string()
    } else if pst.connected {
        match (&pst.server, &pst.location) {
            (Some(srv), Some(loc)) => format!("{srv} · {loc}"),
            (Some(srv), None) => srv.clone(),
            _ => t!("Подключено"),
        }
    } else {
        t!("Отключено")
    };

    let mut meta = Vec::new();
    if let Some(ip) = &pst.exit_ip {
        meta.push(format!("IP: {ip}"));
    }
    if let Some(proto) = &pst.protocol {
        meta.push(proto.to_uppercase());
    }
    if let Some(load) = pst.load {
        meta.push(t!("нагрузка {n}%", n = load));
    }
    let sub = if meta.is_empty() {
        if pst.connected { t!("Защищённый туннель активен") } else { t!("Выберите страну ниже или подключите самый быстрый сервер") }
    } else {
        meta.join(" · ")
    };

    let is_busy = busy.is_some();
    let main_btn: W = if is_busy {
        boxed(Button::new(t!("Выполняется…")).disabled(true).class("btn"))
    } else if pst.connected {
        boxed(Button::new(t!("Отключить")).class("btn danger").on_click(move || {
            run_proton(s, t!("Отключение VPN"), pvpn::disconnect);
        }))
    } else {
        boxed(primary_button(t!("Быстрое подключение"), move || {
            run_proton(s, t!("Подключение к быстрому серверу"), || pvpn::connect(&ConnectTarget::Fastest));
        }))
    };

    let status_row = boxed(
        Row::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("setting-row")
            .child(
                DecoratedBox::new()
                    .class(if pst.connected { "dev-badge dev-badge-on" } else { "dev-badge" })
                    .child(Icon::new("\u{E62F}").class("dev-icon")),
            )
            .child(
                Column::new()
                    .gap(2.0)
                    .class("row-text")
                    .child(Text::new(status_title).class("hw-title"))
                    .child(Text::new(sub).class("row-hint")),
            )
            .child(main_btn),
    );

    let profiles = boxed(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("setting-row")
            .child(Text::new(t!("Быстрые профили")).class("row-label grow"))
            .child(Button::new(t!("Самый быстрый")).disabled(is_busy).class("btn small").on_click(move || {
                run_proton(s, t!("Подключение к быстрому серверу"), || pvpn::connect(&ConnectTarget::Fastest));
            }))
            .child(Button::new("P2P").disabled(is_busy).class("btn small").on_click(move || {
                run_proton(s, t!("Подключение к P2P-серверу"), || pvpn::connect(&ConnectTarget::P2p));
            }))
            .child(Button::new("Secure Core").disabled(is_busy).class("btn small").on_click(move || {
                run_proton(s, t!("Подключение к Secure Core"), || pvpn::connect(&ConnectTarget::SecureCore));
            }))
            .child(Button::new("Tor").disabled(is_busy).class("btn small").on_click(move || {
                run_proton(s, t!("Подключение к Tor over VPN"), || pvpn::connect(&ConnectTarget::Tor));
            }))
            .child(Button::new(t!("Случайный")).disabled(is_busy).class("btn small").on_click(move || {
                run_proton(s, t!("Случайный сервер"), || pvpn::connect(&ConnectTarget::Random));
            })),
    );

    let acc_name = pst.account.clone().unwrap_or_else(|| t!("Авторизован"));
    let acc_row = row_inline(
        t!("Аккаунт Proton VPN"),
        acc_name,
        Button::new(t!("Выйти")).disabled(is_busy).class("btn small").on_click(move || {
            run_proton(s, t!("Выход из аккаунта Proton VPN"), pvpn::signout);
        }),
    );

    group("Proton VPN", vec![status_row, profiles, acc_row])
}

fn browser_card(s: Sigs) -> W {
    let filter_pills = Reactive::new(move || -> Vec<W> {
        let cur = s.loc_filter.get();
        let row = Row::new()
            .gap(6.0)
            .child(chip(t!("Все страны"), cur == CountryFilter::All, move || s.loc_filter.set(CountryFilter::All)))
            .child(chip(t!("Избранные"), cur == CountryFilter::Favorites, move || s.loc_filter.set(CountryFilter::Favorites)))
            .child(chip("P2P".into(), cur == CountryFilter::P2p, move || s.loc_filter.set(CountryFilter::P2p)))
            .child(chip("Secure Core".into(), cur == CountryFilter::SecureCore, move || s.loc_filter.set(CountryFilter::SecureCore)))
            .child(chip("Tor".into(), cur == CountryFilter::Tor, move || s.loc_filter.set(CountryFilter::Tor)));
        vec![boxed(ScrollView::new().horizontal().child(row))]
    });

    let search_bar = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .class("setting-row")
        .child(
            TextField::with_text(s.loc_query.get_untracked())
                .placeholder(t!("Поиск страны, города или сервера (Германия, DE, Frankfurt, US-MA#99…)"))
                .on_change(move |v| {
                    s.loc_query.set(v.to_string());
                    s.show_all_countries.set(false);
                })
                .class("grow"),
        )
        .child(icon_button(icons::REFRESH, move || {
            run_proton(s, t!("Обновление списка серверов"), || {
                let _ = pvpn::catalog();
                Ok(pvpn::refresh())
            });
        }));

    let list_view = Reactive::new(move || -> Vec<W> {
        let cat = s.catalog.get();
        let pst = s.proton.get();
        let flt = s.loc_filter.get();
        let q = s.loc_query.get().trim().to_lowercase();
        let exp_cc = s.expanded_country.get();
        let exp_city = s.expanded_city.get();
        let show_all = s.show_all_countries.get();
        let is_busy = s.busy.get().is_some();

        if cat.countries.is_empty() {
            return vec![boxed(DecoratedBox::new().class("setting-row").child(Text::new(t!("Загрузка списка серверов Proton VPN…")).class("row-hint")))];
        }

        let favs = &pst.prefs.favorites;
        let recents = &pst.prefs.recents;
        let active_cc = pst.country_code.as_deref().filter(|_| pst.connected);
        let mut filtered: Vec<&ProtonCountry> = cat
            .countries
            .iter()
            .filter(|c| match flt {
                CountryFilter::All => true,
                CountryFilter::Favorites => favs.iter().any(|f| f.eq_ignore_ascii_case(&c.code)),
                CountryFilter::P2p => c.p2p,
                CountryFilter::SecureCore => c.secure_core,
                CountryFilter::Tor => c.tor,
            })
            .filter(|c| {
                if q.is_empty() {
                    return true;
                }
                c.code.to_lowercase().contains(&q)
                    || c.name.to_lowercase().contains(&q)
                    || c.cities.iter().any(|ct| {
                        ct.name.to_lowercase().contains(&q)
                            || ct.display_name.to_lowercase().contains(&q)
                            || ct.servers.iter().any(|sr| sr.name.to_lowercase().contains(&q))
                    })
            })
            .collect();

        filtered.sort_by(|a, b| {
            let rank = |c: &ProtonCountry| -> u8 {
                if active_cc == Some(c.code.as_str()) {
                    0
                } else if favs.iter().any(|f| f.eq_ignore_ascii_case(&c.code)) {
                    1
                } else if recents.iter().any(|r| r.eq_ignore_ascii_case(&c.code)) {
                    2
                } else {
                    3
                }
            };
            rank(a).cmp(&rank(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        if filtered.is_empty() {
            return vec![boxed(DecoratedBox::new().class("setting-row").child(Text::new(t!("По запросу ничего не найдено.")).class("row-hint")))];
        }

        let limit = if show_all || !q.is_empty() || flt == CountryFilter::Favorites { usize::MAX } else { 8 };
        let total = filtered.len();
        let mut rows: Vec<W> = Vec::new();

        for (idx, c) in filtered.into_iter().take(limit).enumerate() {
            if idx > 0 {
                rows.push(boxed(DecoratedBox::new().class("row-sep")));
            }
            let is_fav = favs.iter().any(|f| f.eq_ignore_ascii_case(&c.code));
            let is_active_cc = pst.connected && pst.country_code.as_deref() == Some(c.code.as_str());
            let is_open = exp_cc.as_deref() == Some(c.code.as_str()) || (!q.is_empty() && total <= 3);

            rows.push(country_row(s, c, is_fav, is_active_cc, is_open, is_busy));

            if is_open {
                rows.push(cities_box(s, c, &pst, &q, exp_city.as_deref(), is_busy));
            }
        }

        if total > limit {
            rows.push(boxed(DecoratedBox::new().class("row-sep")));
            rows.push(boxed(
                Row::new()
                    .class("setting-row")
                    .child(button(t!("Показать все страны ({n})", n = total), move || s.show_all_countries.set(true))),
            ));
        } else if show_all && q.is_empty() && total > 8 {
            rows.push(boxed(DecoratedBox::new().class("row-sep")));
            rows.push(boxed(
                Row::new()
                    .class("setting-row")
                    .child(button(t!("Свернуть список"), move || s.show_all_countries.set(false))),
            ));
        }

        rows
    });

    let filter_row = boxed(DecoratedBox::new().class("setting-row").child(filter_pills));
    let mut inner = Column::new()
        .gap(0.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .class("group-card")
        .child(search_bar)
        .child(DecoratedBox::new().class("row-sep"))
        .child(filter_row)
        .child(DecoratedBox::new().class("row-sep"))
        .child(list_view);

    let _ = &mut inner;
    boxed(
        Column::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(t!("Страны и серверы")).class("group-title"))
            .child(inner),
    )
}

fn country_row(s: Sigs, c: &ProtonCountry, is_fav: bool, is_active: bool, is_open: bool, is_busy: bool) -> W {
    let code = c.code.clone();
    let cname = c.name.clone();
    let mut badges = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center);
    badges = badges.child(tag(format!("{}%", c.min_load), is_active));
    if c.p2p {
        badges = badges.child(tag("P2P", false));
    }
    if c.secure_core {
        badges = badges.child(tag("SC", false));
    }
    if c.tor {
        badges = badges.child(tag("Tor", false));
    }

    let c_fav = code.clone();
    let star_glyph = if is_fav { "\u{E838}" } else { "\u{E83A}" };
    let fav_btn = Button::new("")
        .icon(star_glyph)
        .class("icon-btn")
        .on_click(move || {
            let prefs = pvpn::toggle_favorite(&c_fav);
            let mut cur = s.proton.get_untracked();
            cur.prefs = prefs;
            s.proton.set(cur);
        });

    let c_exp = code.clone();
    let expand_btn = button(
        if is_open { t!("Скрыть города") } else { t!("Города ({n})", n = c.cities.len()) },
        move || {
            if s.expanded_country.get_untracked().as_deref() == Some(c_exp.as_str()) {
                s.expanded_country.set(None);
            } else {
                s.expanded_country.set(Some(c_exp.clone()));
            }
        },
    );

    let c_conn = code.clone();
    let n_conn = cname.clone();
    let conn_btn = if is_active {
        boxed(Button::new(t!("Переподключить")).disabled(is_busy).class("btn small").on_click(move || {
            let cc = c_conn.clone();
            let nm = n_conn.clone();
            run_proton(s, t!("Подключение к {c}", c = nm), move || {
                pvpn::connect(&ConnectTarget::Country { code: cc, p2p: false })
            });
        }))
    } else {
        boxed(Button::new(t!("Подключить")).disabled(is_busy).class("btn small primary").on_click(move || {
            let cc = c_conn.clone();
            let nm = n_conn.clone();
            run_proton(s, t!("Подключение к {c}", c = nm), move || {
                pvpn::connect(&ConnectTarget::Country { code: cc, p2p: false })
            });
        }))
    };

    boxed(
        Row::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("setting-row")
            .child(fav_btn)
            .child(tag(c.code.clone(), is_active))
            .child(
                Column::new()
                    .gap(2.0)
                    .class("row-text")
                    .child(Text::new(c.name.clone()).class("row-label"))
                    .child(Text::new(t!("Серверов: {n}", n = c.server_count)).class("row-hint")),
            )
            .child(badges)
            .child(expand_btn)
            .child(conn_btn),
    )
}

fn cities_box(s: Sigs, c: &ProtonCountry, pst: &ProtonState, q: &str, exp_city: Option<&str>, is_busy: bool) -> W {
    let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).class("vpn-subbox");
    for ct in &c.cities {
        if !q.is_empty()
            && !c.name.to_lowercase().contains(q)
            && !c.code.to_lowercase().contains(q)
            && !ct.name.to_lowercase().contains(q)
            && !ct.display_name.to_lowercase().contains(q)
            && !ct.servers.iter().any(|sr| sr.name.to_lowercase().contains(q))
        {
            continue;
        }
        let city_key = format!("{}:{}", c.code, ct.name);
        let open_servers = exp_city == Some(city_key.as_str()) || (!q.is_empty() && q.contains('#'));

        let ck = city_key.clone();
        let srv_toggle = Button::new(if open_servers {
            t!("Скрыть серверы")
        } else {
            t!("Серверы ({n})", n = ct.server_count)
        })
        .class("btn small")
        .on_click(move || {
            if s.expanded_city.get_untracked().as_deref() == Some(ck.as_str()) {
                s.expanded_city.set(None);
            } else {
                s.expanded_city.set(Some(ck.clone()));
            }
        });

        let cc = c.code.clone();
        let cen = ct.name.clone();
        let cdisp = ct.display_name.clone();
        let connect_city: W = if !ct.name.is_empty() {
            boxed(Button::new(t!("Подключить город")).disabled(is_busy).class("btn small").on_click(move || {
                let cc = cc.clone();
                let cen = cen.clone();
                let d = cdisp.clone();
                run_proton(s, t!("Подключение к {c}", c = d), move || {
                    pvpn::connect(&ConnectTarget::City { country: cc, city: cen, p2p: false })
                });
            }))
        } else {
            boxed(DecoratedBox::new())
        };

        col = col.child(
            Row::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    Column::new()
                        .gap(1.0)
                        .class("grow")
                        .child(Text::new(ct.display_name.clone()).class("row-label"))
                        .child(Text::new(t!("от {l}% нагрузки · серверов {n}", l = ct.min_load, n = ct.server_count)).class("row-hint")),
                )
                .child(srv_toggle)
                .child(connect_city),
        );

        if open_servers {
            let mut srv_chips = Row::new().gap(6.0);
            for sr in ct.servers.iter().take(24) {
                let active_sr = pst.connected && pst.server.as_deref() == Some(sr.name.as_str());
                let sname = sr.name.clone();
                let mut lbl = format!("{} · {}%", sr.name, sr.load);
                if sr.p2p {
                    lbl.push_str(" · P2P");
                }
                srv_chips = srv_chips.child(chip(lbl, active_sr, move || {
                    if is_busy {
                        return;
                    }
                    let sn = sname.clone();
                    run_proton(s, t!("Подключение к {s}", s = sn.clone()), move || {
                        pvpn::connect(&ConnectTarget::Server(sn))
                    });
                }));
            }
            col = col.child(ScrollView::new().horizontal().child(srv_chips));
        }
    }
    boxed(col)
}

fn settings_card(s: Sigs, pst: &ProtonState, dns_text: RwSignal<String>, is_busy: bool) -> W {
    let cfg = &pst.settings;

    let ns_dd = Dropdown::new()
        .width(290.0)
        .item(DropdownItem::new("off", t!("Выключен")))
        .item(DropdownItem::new("malware-only", t!("Только вредоносные сайты")))
        .item(DropdownItem::new("malware-ads-trackers", t!("Вредоносные сайты, реклама и трекеры")))
        .selected(cfg.netshield.clone())
        .on_change(move |v: &str| {
            let val = v.to_string();
            run_proton(s, "NetShield".into(), move || pvpn::set_config("netshield", &val, None));
        });

    let ks_on = cfg.kill_switch != "off";
    let ks_hint = if pst.connected {
        t!("Блокировать интернет при обрыве VPN (отключите VPN, чтобы переключить)")
    } else {
        t!("Блокировать весь интернет при неожиданном обрыве VPN-соединения")
    };

    let mut rows = vec![
        row(
            "NetShield",
            t!("DNS-фильтрация вредоносных доменов, рекламы и трекеров на стороне сервера Proton VPN"),
            ns_dd,
        ),
        row_inline(
            "VPN Accelerator",
            t!("Ускорение туннеля и снижение задержек на дальних маршрутах"),
            Toggle::with_state(cfg.vpn_accelerator).disabled(is_busy).on_change(move |on| {
                run_proton(s, "VPN Accelerator".into(), move || pvpn::set_config("vpn-accelerator", if on { "on" } else { "off" }, None));
            }),
        ),
        row_inline(
            t!("Проброс портов (Port Forwarding)"),
            t!("Открывать входящий порт на P2P-серверах для торрентов и прямых соединений"),
            Toggle::with_state(cfg.port_forwarding).disabled(is_busy).on_change(move |on| {
                run_proton(s, t!("Проброс портов"), move || pvpn::set_config("port-forwarding", if on { "on" } else { "off" }, None));
            }),
        ),
        row_inline(
            t!("Умеренный NAT (Moderate NAT)"),
            t!("Улучшает прямую связность в сетевых играх и P2P"),
            Toggle::with_state(cfg.moderate_nat).disabled(is_busy).on_change(move |on| {
                run_proton(s, "Moderate NAT".into(), move || pvpn::set_config("moderate-nat", if on { "on" } else { "off" }, None));
            }),
        ),
        row_inline(
            "Kill Switch",
            ks_hint,
            Toggle::with_state(ks_on).disabled(is_busy || pst.connected).on_change(move |on| {
                run_proton(s, "Kill Switch".into(), move || pvpn::set_config("kill-switch", if on { "standard" } else { "off" }, None));
            }),
        ),
        row_inline(
            t!("Поддержка IPv6"),
            t!("Маршрутизировать трафик IPv6 внутри VPN-туннеля"),
            Toggle::with_state(cfg.ipv6).disabled(is_busy).on_change(move |on| {
                run_proton(s, "IPv6".into(), move || pvpn::set_config("ipv6", if on { "on" } else { "off" }, None));
            }),
        ),
        row(
            t!("Собственные DNS-серверы"),
            t!("Через запятую (например 1.1.1.1, 9.9.9.9); пусто и выключено — DNS Proton VPN"),
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    TextField::with_text(dns_text.get_untracked())
                        .placeholder("1.1.1.1, 9.9.9.9")
                        .on_change(move |v| dns_text.set(v.to_string()))
                        .class("grow"),
                )
                .child(if cfg.custom_dns {
                    boxed(button(t!("Выключить"), move || {
                        run_proton(s, t!("Отключение своего DNS"), || pvpn::set_config("custom-dns", "off", None));
                    }))
                } else {
                    boxed(button(t!("Включить"), move || {
                        let ips = dns_text.get_untracked();
                        run_proton(s, t!("Свой DNS"), move || pvpn::set_config("custom-dns", "on", Some(&ips)));
                    }))
                }),
        ),
    ];

    if cfg.free_tier {
        rows.push(note(t!("Некоторые функции (NetShield, P2P, выбор страны) требуют подписки Proton VPN Plus.")));
    }

    group(t!("Параметры Proton VPN"), rows)
}
