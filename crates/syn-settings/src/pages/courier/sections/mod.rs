use syn_courier::{
    ChannelState, ClaudeEvents, Config, NotifyMode, ProjectPreset, Request, Status,
};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;

use crate::pages::courier::{change, reload, req, Sigs};
use crate::state;
use crate::ui::*;

fn qr(data: &str) -> Option<W> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let (w, quiet, scale) = (code.width() as u32, 4u32, 5u32);
    let side = (w + quiet * 2) * scale;
    let mut px = vec![255u8; (side * side * 4) as usize];
    for y in 0..w {
        for x in 0..w {
            if code[(x as usize, y as usize)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let o = ((((y + quiet) * scale + dy) * side + (x + quiet) * scale + dx)
                            * 4) as usize;
                        px[o..o + 3].copy_from_slice(&[0, 0, 0]);
                    }
                }
            }
        }
    }
    let key = format!(
        "courier-qr-{}",
        data.len() as u64 * 31 + data.bytes().map(|b| b as u64).sum::<u64>()
    );
    Some(boxed(
        DecoratedBox::new().class("courier-qr").child(
            Image::from_rgba(key, side, side, px)
                .fit(ImageFit::Contain)
                .class("courier-qr-image"),
        ),
    ))
}

fn hint(text: impl AsRef<str>) -> W {
    boxed(Text::new(tl(text)).class("row-hint pad"))
}

pub fn channels_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let mut rows: Vec<W> = Vec::new();
        match s.status.get() {
            None => rows.push(hint(t!("Связываюсь со службой…"))),
            Some(Err(e)) => {
                rows.push(hint(t!("Служба Курьера не запущена: {e}", e = e)));
                rows.push(row_inline(
                    t!("Запустить службу"),
                    "systemctl --user enable --now syncourier",
                    primary_button(&t!("Запустить"), move || {
                        std::thread::spawn(move || {
                            let _ = std::process::Command::new("systemctl")
                                .args(["--user", "enable", "--now", "syncourier"])
                                .status();
                            std::thread::sleep(std::time::Duration::from_millis(800));
                            let st = syn_courier::status();
                            run_on_main_thread(move || s.status.set(Some(st)));
                        });
                    }),
                ));
            }
            Some(Ok(st)) => {
                for c in &st.channels {
                    if c.id == "telegram" {
                        rows.extend(telegram_rows(s, c, &st));
                        continue;
                    }
                    let (hint_text, control): (String, W) = match c.state {
                        ChannelState::Online => (
                            t!("Подключён · {a}", a = c.account.clone().unwrap_or_default()),
                            boxed(button(&t!("Отключить"), move || {
                                req(s, Request::Unlink { channel: "whatsapp".into() })
                            })),
                        ),
                        ChannelState::Linking => (
                            t!("Отсканируйте QR-код телефоном"),
                            boxed(button(&t!("Отмена"), move || {
                                req(s, Request::Unlink { channel: "whatsapp".into() })
                            })),
                        ),
                        ChannelState::Connecting => (t!("Подключается…"), boxed(Text::new(""))),
                        ChannelState::Error => (
                            c.error.clone().unwrap_or_default(),
                            boxed(primary_button(&t!("Подключить"), move || {
                                req(s, Request::Link { channel: "whatsapp".into() })
                            })),
                        ),
                        ChannelState::Off | ChannelState::Unlinked => (
                            t!("Не подключён — привязка как связанное устройство по QR-коду"),
                            boxed(primary_button(&t!("Подключить"), move || {
                                req(s, Request::Link { channel: "whatsapp".into() })
                            })),
                        ),
                    };
                    rows.push(row_inline(&c.title, hint_text, control));
                    if c.state == ChannelState::Linking {
                        if let Some(q) = c.qr.as_deref().and_then(qr) {
                            rows.push(boxed(
                                Row::new()
                                    .main_axis_alignment(MainAxisAlignment::Center)
                                    .class("setting-row")
                                    .child(q),
                            ));
                            rows.push(hint(t!("На телефоне: WhatsApp → Настройки → Связанные устройства → Привязка устройства.")));
                        }
                    }
                }
                let d = s.cfg.get().delivery;
                let sel = match d {
                    syn_courier::Delivery::Last => 0,
                    syn_courier::Delivery::Whatsapp => 1,
                    syn_courier::Delivery::Telegram => 2,
                    syn_courier::Delivery::All => 3,
                };
                rows.push(row(
                    t!("Куда отправлять"),
                    t!("Когда подключены оба мессенджера: ответы и уведомления"),
                    SegmentedButton::new(vec![
                        t!("Откуда писал"),
                        "WhatsApp".to_string(),
                        "Telegram".to_string(),
                        t!("В оба"),
                    ])
                    .selected(sel)
                    .on_change(move |i| {
                        use syn_courier::Delivery;
                        change(s, |c| {
                            c.delivery = [
                                Delivery::Last,
                                Delivery::Whatsapp,
                                Delivery::Telegram,
                                Delivery::All,
                            ][i.min(3)]
                        })
                    }),
                ));
            }
        }
        vec![group(&t!("Каналы"), rows)]
    }))
}

pub fn panel_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let cfg = s.cfg.get();
        let st = s.status.get().and_then(|r| r.ok());
        let tunnel_sig = use_signal(cfg.panel.tunnel.clone());
        let host_sig = use_signal(cfg.panel.hostname.clone());
        let url_hint = st
            .as_ref()
            .and_then(|x| x.panel_url.clone())
            .unwrap_or_else(|| t!("адрес появится после запуска туннеля"));
        let projects_text = cfg
            .projects
            .iter()
            .map(|p| format!("{} = {}", p.name, p.path))
            .collect::<Vec<_>>()
            .join(", ");
        let proj_sig = use_signal(projects_text.clone());

        let rows: Vec<W> = vec![
            row_inline(
                t!("Режим топиков Telegram"),
                t!("Отдельная ветка-топик на каждую сессию (включается в @BotFather → Threaded Mode)"),
                Toggle::with_state(cfg.telegram.use_topics)
                    .on_change(move |v| change(s, |c| c.telegram.use_topics = v)),
            ),
            row_inline(
                t!("Стриминг ответов в Telegram"),
                t!("Живой вывод ответа и шагов инструментов через sendMessageDraft"),
                Toggle::with_state(cfg.telegram.stream_drafts)
                    .on_change(move |v| change(s, |c| c.telegram.stream_drafts = v)),
            ),
            row_inline(
                t!("Мини-приложение «Пульт»"),
                url_hint,
                Toggle::with_state(cfg.panel.enabled)
                    .on_change(move |v| change(s, |c| c.panel.enabled = v)),
            ),
            row(
                t!("Туннель Cloudflare"),
                t!("Имя и домен именованного туннеля; пусто — временный quick tunnel"),
                Row::new()
                    .gap(6.0)
                    .child(
                        TextField::new()
                            .text(cfg.panel.tunnel.clone())
                            .placeholder("syncourier")
                            .on_change(move |t| tunnel_sig.set(t.trim().to_string()))
                            .class("grow"),
                    )
                    .child(
                        TextField::new()
                            .text(cfg.panel.hostname.clone())
                            .placeholder("courier.example.com")
                            .on_change(move |t| host_sig.set(t.trim().to_string()))
                            .class("grow"),
                    )
                    .child(button(&t!("Сохранить"), move || {
                        let (tn, hn) = (tunnel_sig.get_untracked(), host_sig.get_untracked());
                        change(s, |c| {
                            c.panel.tunnel = tn;
                            c.panel.hostname = hn;
                        });
                    })),
            ),
            row(
                t!("Пресеты проектов"),
                t!("Быстрые кнопки папок при создании сессии с телефона: имя = путь через запятую"),
                Row::new()
                    .gap(6.0)
                    .child(
                        TextField::new()
                            .text(projects_text)
                            .placeholder("synshell = ~/Storage/Проекты/2027/synshell, ~ = ~")
                            .on_change(move |t| proj_sig.set(t.to_string()))
                            .class("grow"),
                    )
                    .child(button(&t!("Сохранить"), move || {
                        let parsed: Vec<ProjectPreset> = proj_sig
                            .get_untracked()
                            .split(',')
                            .filter_map(|item| {
                                let item = item.trim();
                                if item.is_empty() {
                                    return None;
                                }
                                let (name, path) = match item.split_once('=') {
                                    Some((n, p)) => (n.trim().to_string(), p.trim().to_string()),
                                    None => (item.to_string(), item.to_string()),
                                };
                                (!name.is_empty() && !path.is_empty())
                                    .then_some(ProjectPreset { name, path })
                            })
                            .collect();
                        change(s, |c| {
                            if !parsed.is_empty() {
                                c.projects = parsed;
                            }
                        });
                    })),
            ),
        ];
        vec![group(&t!("Telegram и Пульт"), rows)]
    }))
}

pub fn notify_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let n = s.cfg.get().notify;
        let mode = match n.mode {
            NotifyMode::Claude => 0,
            NotifyMode::Away => 1,
            NotifyMode::All => 2,
        };
        let ev = match n.claude {
            ClaudeEvents::Away => 0,
            ClaudeEvents::Always => 1,
            ClaudeEvents::Never => 2,
        };
        let exclude = use_signal(n.exclude.join(", "));
        vec![group(
            &t!("Уведомления"),
            vec![
                row(
                    t!("Уведомления системы"),
                    t!("Что пересылать из уведомлений программ"),
                    SegmentedButton::new(vec![
                        t!("Не пересылать"),
                        t!("Когда меня нет"),
                        t!("Все"),
                    ])
                    .selected(mode)
                    .on_change(move |i| {
                        change(s, |c: &mut Config| {
                            c.notify.mode =
                                [NotifyMode::Claude, NotifyMode::Away, NotifyMode::All][i.min(2)]
                        })
                    }),
                ),
                row(
                    t!("События Claude Code"),
                    t!("Ход закончен, нужен ответ или разрешение"),
                    SegmentedButton::new(vec![
                        t!("Когда меня нет"),
                        t!("Всегда"),
                        t!("Никогда"),
                    ])
                    .selected(ev)
                    .on_change(move |i| {
                        change(s, |c| {
                            c.notify.claude = [
                                ClaudeEvents::Away,
                                ClaudeEvents::Always,
                                ClaudeEvents::Never,
                            ][i.min(2)]
                        })
                    }),
                ),
                row(
                    t!("«Меня нет»"),
                    t!("Экран заблокирован или столько минут без клавиатуры и мыши"),
                    SpinBox::new()
                        .range(1.0, 120.0)
                        .step(1.0)
                        .width(120.0)
                        .value(n.away_minutes as f64)
                        .on_change(move |v| {
                            change(s, |c| c.notify.away_minutes = v.round().max(1.0) as u32)
                        }),
                ),
                {
                    let sessions = use_signal(n.claude_sessions.join(", "));
                    row(
                        t!("События Claude — от сеансов"),
                        t!("Маски через запятую, * — любые символы, ! — исключить. Пусто — от всех"),
                        Row::new()
                            .gap(6.0)
                            .child(
                                TextField::new()
                                    .text(n.claude_sessions.join(", "))
                                    .placeholder("!hexspire-*, hexspire-b0")
                                    .on_change(move |t| sessions.set(t.to_string()))
                                    .class("grow"),
                            )
                            .child(button(&t!("Сохранить"), move || {
                                let list: Vec<String> = sessions
                                    .get_untracked()
                                    .split(',')
                                    .map(|x| x.trim().to_string())
                                    .filter(|x| !x.is_empty())
                                    .collect();
                                change(s, |c| c.notify.claude_sessions = list);
                            })),
                    )
                },
                row(
                    t!("Не пересылать от программ"),
                    t!("Имена программ через запятую"),
                    Row::new()
                        .gap(6.0)
                        .child(
                            TextField::new()
                                .text(n.exclude.join(", "))
                                .placeholder("Firefox, Telegram")
                                .on_change(move |t| exclude.set(t.to_string()))
                                .class("grow"),
                        )
                        .child(button(&t!("Сохранить"), move || {
                            let list: Vec<String> = exclude
                                .get_untracked()
                                .split(',')
                                .map(|x| x.trim().to_string())
                                .filter(|x| !x.is_empty())
                                .collect();
                            change(s, |c| c.notify.exclude = list);
                        })),
                ),
            ],
        )]
    }))
}

fn telegram_rows(s: Sigs, c: &syn_courier::ChannelStatus, st: &Status) -> Vec<W> {
    let mut rows: Vec<W> = Vec::new();
    let token = use_signal(String::new());
    let save_token = move || {
        let t = token.get_untracked();
        if t.trim().is_empty() {
            return;
        }
        state::toast(t!("Проверяю токен…"));
        std::thread::spawn(move || {
            let r = syn_courier::request(&Request::SetToken {
                channel: "telegram".into(),
                token: t,
            });
            run_on_main_thread(move || {
                match r {
                    Ok(_) => state::toast(t!("Бот принят — отсканируйте QR-код")),
                    Err(e) => state::toast(e),
                }
                reload(s);
            });
        });
    };
    match c.state {
        ChannelState::Online => {
            let topics_str = if st.telegram_topics_enabled {
                t!("топики включены")
            } else {
                t!("топики выключены (включите Threaded Mode в @BotFather)")
            };
            rows.push(row_inline(
                "Telegram",
                t!(
                    "Подключён · {a} · {t}",
                    a = c.account.clone().unwrap_or_default(),
                    t = topics_str
                ),
                button(&t!("Отключить"), move || {
                    req(s, Request::Unlink { channel: "telegram".into() })
                }),
            ));
        }
        ChannelState::Linking => {
            rows.push(row_inline(
                "Telegram",
                t!(
                    "Бот {a}: отсканируйте QR-код камерой телефона и нажмите «Старт»",
                    a = c.account.clone().unwrap_or_default()
                ),
                button(&t!("Сменить бота"), move || {
                    req(s, Request::Unlink { channel: "telegram".into() })
                }),
            ));
            if let Some(q) = c.qr.as_deref().and_then(qr) {
                rows.push(boxed(
                    Row::new()
                        .main_axis_alignment(MainAxisAlignment::Center)
                        .class("setting-row")
                        .child(q),
                ));
            }
            if let Some(link) = &c.qr {
                rows.push(hint(t!("Или откройте ссылку на телефоне: {l}", l = link)));
            }
        }
        _ => {
            let hint_text = c.error.clone().unwrap_or_else(|| {
                t!("Личный бот: в Telegram откройте @BotFather → /newbot, вставьте токен сюда")
            });
            rows.push(row(
                "Telegram",
                hint_text,
                Row::new()
                    .gap(6.0)
                    .child(
                        TextField::new()
                            .placeholder("123456789:AA…")
                            .obscure(true)
                            .on_change(move |t| token.set(t.trim().to_string()))
                            .on_submit(move |_| save_token())
                            .class("grow"),
                    )
                    .child(primary_button(&t!("Подключить"), save_token)),
            ));
        }
    }
    rows
}
