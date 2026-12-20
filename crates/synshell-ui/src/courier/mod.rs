use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use syn_courier::{
    AgentKind, ChannelState, ChannelStatus, Request, SessionInfo, SessionKey, SessionState, Status,
};
use syngui::async_runtime::run_on_main_thread;
use syngui::input::MouseButton;
use syngui::prelude::*;

use crate::ctx::{PopupKind, ShellCtx};
use crate::ui::{icon, rx, InputArea};

mod gl {
    pub const CHAT: &str = "\u{E0B7}";
    pub const SMART_TOY: &str = "\u{F06C}";
    pub const SETTINGS: &str = "\u{E8B8}";
    pub const SEND: &str = "\u{E163}";
    pub const MEMORY: &str = "\u{E322}";
    pub const BOLT: &str = "\u{EA0B}";
}

thread_local! {
    static STATUS: RefCell<Option<RwSignal<Option<std::result::Result<Status, String>>>>> = const { RefCell::new(None) };
    static TARGET: RefCell<Option<RwSignal<Option<SessionKey>>>> = const { RefCell::new(None) };
}

fn status_sig() -> RwSignal<Option<std::result::Result<Status, String>>> {
    STATUS.with(|s| *s.borrow_mut().get_or_insert_with(|| use_signal(None)))
}

fn target_sig() -> RwSignal<Option<SessionKey>> {
    TARGET.with(|s| *s.borrow_mut().get_or_insert_with(|| use_signal(None)))
}

static STARTED: AtomicBool = AtomicBool::new(false);
static FAST_UNTIL: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn fast_for(ms: u64) {
    FAST_UNTIL.fetch_max(now_ms() + ms, Ordering::SeqCst);
}

pub fn start() {
    let _ = status_sig();
    let _ = target_sig();
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("shell-courier".into())
        .spawn(|| loop {
            let r = syn_courier::status();
            run_on_main_thread(move || {
                let sig = status_sig();
                if sig.get_untracked().as_ref() != Some(&r) {
                    if let Ok(ref s) = r {
                        if target_sig().get_untracked().is_none() {
                            if let Some(ak) = s.active_session.as_deref().and_then(SessionKey::parse) {
                                target_sig().set(Some(ak));
                            } else if let Some(first) = s.sessions.first() {
                                target_sig().set(Some(SessionKey::new(first.engine, first.id.clone())));
                            }
                        }
                    }
                    sig.set(Some(r));
                }
            });
            let fast = now_ms() < FAST_UNTIL.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(if fast { 700 } else { 4000 }));
        })
        .ok();
}

fn send(req: Request) {
    fast_for(20_000);
    std::thread::spawn(move || {
        if let Err(e) = syn_courier::request(&req) {
            log::warn!("Курьер: {e}");
        }
        if let Ok(s) = syn_courier::status() {
            run_on_main_thread(move || status_sig().set(Some(Ok(s))));
        }
    });
}

pub fn qr_rgba(data: &str, scale: u32) -> Option<(u32, u32, Vec<u8>)> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let w = code.width() as u32;
    let quiet = 4u32;
    let side = (w + quiet * 2) * scale;
    let mut px = vec![255u8; (side * side * 4) as usize];
    for y in 0..w {
        for x in 0..w {
            if code[(x as usize, y as usize)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let (px_x, px_y) = ((x + quiet) * scale + dx, (y + quiet) * scale + dy);
                        let o = ((px_y * side + px_x) * 4) as usize;
                        px[o..o + 3].copy_from_slice(&[0, 0, 0]);
                    }
                }
            }
        }
    }
    Some((side, side, px))
}

fn button(label: &str, primary: bool, f: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        DecoratedBox::new()
            .child(Text::new(label.to_string()).class("link-btn-text"))
            .class(if primary {
                "link-btn link-btn-primary"
            } else {
                "link-btn"
            }),
    )
    .pointer()
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            f();
        }
    })
}

fn icon_button(glyph: &'static str, f: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        DecoratedBox::new()
            .child(icon(glyph).class("link-icon-btn-icon"))
            .class("link-icon-btn"),
    )
    .pointer()
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            f();
        }
    })
}

fn state_text(c: &ChannelStatus) -> String {
    match c.state {
        ChannelState::Online => match &c.account {
            Some(a) => t!("подключён · {a}", a = a),
            None => t!("подключён"),
        },
        ChannelState::Linking => t!("ждёт сканирования QR-кода"),
        ChannelState::Connecting => t!("подключается…"),
        ChannelState::Unlinked => t!("не подключён"),
        ChannelState::Off => t!("выключен"),
        ChannelState::Error => c.error.clone().unwrap_or_else(|| t!("ошибка")),
    }
}

fn channel_card(c: &ChannelStatus, active: bool) -> Box<dyn Widget> {
    let on = c.state == ChannelState::Online;
    let tg = c.id == "telegram";
    let id = c.id.clone();
    let (glyph, brand) = if tg {
        (gl::SEND, "courier-tg")
    } else {
        (gl::CHAT, "courier-wa")
    };
    let mut title = Row::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Text::new(c.title.clone()).class("link-name"));
    if active && on {
        title = title.child(
            DecoratedBox::new()
                .child(Text::new(t!("ответы сюда")).class("courier-chip-text"))
                .class("courier-chip"),
        );
    }
    let mut head = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            DecoratedBox::new()
                .child(icon(glyph).class("courier-avatar-icon"))
                .class(if on {
                    format!("courier-avatar {brand} courier-on")
                } else {
                    format!("courier-avatar {brand}")
                }),
        )
        .child(
            Column::new()
                .gap(2.0)
                .class("grow")
                .child(title)
                .child(
                    Text::new(state_text(c))
                        .max_lines(2)
                        .class(if on { "link-state link-state-on" } else { "link-state" }),
                ),
        );
    let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
    head = match c.state {
        ChannelState::Online => head.child(button(&t!("Отключить"), false, move || {
            send(Request::Unlink { channel: i1.clone() })
        })),
        ChannelState::Linking | ChannelState::Connecting => head,
        ChannelState::Unlinked | ChannelState::Error if tg => {
            head.child(button(&t!("Настроить"), true, || {
                ShellCtx::get().close_popup();
                crate::actions::spawn("synsettings courier");
            }))
        }
        _ => head.child(button(&t!("Подключить"), true, move || {
            send(Request::Link { channel: i2.clone() })
        })),
    };
    let mut col = Column::new().gap(10.0).child(head);
    if c.state == ChannelState::Linking {
        match c.qr.as_deref().and_then(|q| qr_rgba(q, 5).map(|r| (q.to_string(), r))) {
            Some((q, (w, h, px))) => {
                let key = format!("courier-qr-{:x}", fxhash(&q));
                let how = if tg {
                    t!("Отсканируйте камерой телефона — откроется ваш бот в Telegram; нажмите «Старт».")
                } else {
                    t!("На телефоне: WhatsApp → Настройки → Связанные устройства → Привязка устройства, и наведите камеру на код.")
                };
                col = col
                    .child(
                        Row::new().main_axis_alignment(MainAxisAlignment::Center).child(
                            DecoratedBox::new()
                                .child(
                                    Image::from_rgba(key, w, h, px)
                                        .fit(ImageFit::Contain)
                                        .class("courier-qr-image"),
                                )
                                .class("courier-qr"),
                        ),
                    )
                    .child(Text::new(how).max_lines(4).class("link-note link-center"))
                    .child(
                        Row::new()
                            .main_axis_alignment(MainAxisAlignment::Center)
                            .child(button(&t!("Отмена"), false, move || {
                                send(Request::Unlink { channel: i3.clone() })
                            })),
                    );
            }
            None => col = col.child(Text::new(t!("Получаю QR-код…")).class("link-note")),
        }
    }
    let card = match (on, tg) {
        (true, true) => "link-card courier-tg-card",
        (true, false) => "link-card courier-wa-card",
        _ => "link-card",
    };
    Box::new(DecoratedBox::new().child(col).class(card))
}

fn fxhash(s: &str) -> u64 {
    s.bytes()
        .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn usage_strip(st: &Status) -> Option<Box<dyn Widget>> {
    let u = st.usage.as_ref()?;
    let mut parts = Vec::new();
    if let Some(b) = u.agy.iter().find(|x| x.label.contains("5")) {
        parts.push(format!("AGY {:.0}%", b.remaining_pct));
    }
    if let Some(b) = u.claude.first() {
        parts.push(format!("Claude {:.0}%", b.remaining_pct));
    }
    if u.local.available {
        let gb = u.local.vram_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        parts.push(format!("VRAM {gb:.1} ГБ"));
    }
    if parts.is_empty() {
        return None;
    }
    Some(Box::new(
        DecoratedBox::new()
            .class("courier-usage-bar")
            .child(Text::new(parts.join("  ·  ")).class("link-note")),
    ))
}

fn engine_style(e: AgentKind) -> (&'static str, &'static str) {
    match e {
        AgentKind::Claude => (gl::SMART_TOY, "courier-claude"),
        AgentKind::Agy => (gl::BOLT, "courier-agy"),
        AgentKind::Local => (gl::MEMORY, "courier-local"),
    }
}

fn session_row(s: &SessionInfo, active: bool) -> Box<dyn Widget> {
    let (glyph, cls) = engine_style(s.engine);
    let busy = s.state == SessionState::Busy;
    let state_word = match s.state {
        SessionState::Busy => t!("думает…"),
        SessionState::LiveExternal => t!("терминал"),
        SessionState::Error => t!("ошибка"),
        _ => t!("свободен"),
    };
    let sub = if s.model.is_empty() {
        format!("{state_word} · {}", s.cwd)
    } else {
        format!("{state_word} · {} · {}", s.model, s.cwd)
    };
    let key = SessionKey::new(s.engine, s.id.clone());
    let key_click = key.clone();

    let mut row = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            DecoratedBox::new()
                .child(icon(glyph).class("courier-avatar-icon"))
                .class(if busy || active {
                    format!("courier-avatar {cls} courier-on")
                } else {
                    format!("courier-avatar {cls}")
                }),
        )
        .child(
            Column::new()
                .gap(1.0)
                .class("grow")
                .child(Text::new(s.title.clone()).max_lines(1).elide(Elide::End).class("link-name"))
                .child(Text::new(sub).max_lines(1).elide(Elide::End).class("link-state")),
        );
    if busy {
        let e = s.engine;
        let id = s.id.clone();
        row = row.child(
            InputArea::new(
                DecoratedBox::new()
                    .class("courier-stop-btn")
                    .child(Text::new(t!("Стоп")).class("courier-stop-text")),
            )
            .pointer()
            .on_click(move |b, _, _| {
                if b == MouseButton::Left {
                    send(Request::StopSession {
                        engine: e,
                        id: id.clone(),
                    });
                }
            }),
        );
    }

    Box::new(
        InputArea::new(
            DecoratedBox::new()
                .class(if active {
                    "courier-session-row courier-session-active"
                } else {
                    "courier-session-row"
                })
                .child(row),
        )
        .pointer()
        .on_click(move |b, _, _| {
            if b == MouseButton::Left {
                target_sig().set(Some(key_click.clone()));
                send(Request::SelectSession {
                    engine: key_click.engine,
                    id: key_click.id.clone(),
                });
            }
        }),
    )
}

fn sessions_block(st: &Status, active: Option<&SessionKey>) -> Box<dyn Widget> {
    let mut col = Column::new()
        .gap(6.0)
        .child(Text::new(t!("Сессии агентов")).class("link-section"));
    if st.sessions.is_empty() {
        col = col.child(Text::new(t!("Нет активных сессий")).class("link-note"));
    } else {
        for s in st.sessions.iter().take(6) {
            let is_act = active.is_some_and(|a| a.engine == s.engine && a.id == s.id);
            col = col.child(session_row(s, is_act));
        }
    }
    Box::new(col)
}

fn recent(st: &Status) -> Box<dyn Widget> {
    let mut col = Column::new()
        .gap(6.0)
        .child(Text::new(t!("Последние сообщения")).class("link-section"));
    for r in st.recent.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev() {
        let mine = r.dir == "in";
        let bubble = DecoratedBox::new()
            .child(Text::new(r.text.clone()).max_lines(3).class("courier-msg-text"))
            .class(if mine {
                "courier-msg courier-msg-in"
            } else {
                "courier-msg courier-msg-out"
            });
        col = col.child(
            Row::new()
                .main_axis_alignment(if mine {
                    MainAxisAlignment::End
                } else {
                    MainAxisAlignment::Start
                })
                .child(bubble),
        );
    }
    Box::new(col)
}

fn ask_field() -> Box<dyn Widget> {
    let text = use_signal(String::new());
    let field_rev = use_signal(0u64);
    let submit = move || {
        let t = text.get_untracked();
        if t.trim().is_empty() {
            return;
        }
        text.set(String::new());
        field_rev.update(|r| *r += 1);
        if let Some(k) = target_sig().get_untracked() {
            send(Request::SendTo {
                engine: k.engine,
                id: k.id,
                text: t,
            });
        } else {
            send(Request::Ask { text: t });
        }
    };
    Box::new(
        DecoratedBox::new()
            .child(
                Row::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("grow").child(rx(move || {
                        let _ = field_rev.get();
                        let ph = match target_sig().get() {
                            Some(k) => t!(
                                "Написать {e}…",
                                e = k.engine.title()
                            ),
                            None => t!("Написать агенту…"),
                        };
                        Box::new(
                            TextField::new()
                                .placeholder(ph)
                                .on_change(move |t: &str| text.set(t.to_string()))
                                .on_submit(move |_| submit())
                                .class("courier-ask courier-ask-field"),
                        ) as Box<dyn Widget>
                    })))
                    .child(
                        InputArea::new(
                            DecoratedBox::new()
                                .child(icon(gl::SEND).class("courier-send-icon"))
                                .class("courier-send"),
                        )
                        .pointer()
                        .on_click(move |b, _, _| {
                            if b == MouseButton::Left {
                                submit();
                            }
                        }),
                    ),
            )
            .class("courier-composer"),
    )
}

pub fn view(ctx: ShellCtx) -> impl Widget {
    let _ = ctx;
    start();
    fast_for(60_000);
    let sig = status_sig();
    Column::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    Column::new()
                        .gap(1.0)
                        .class("grow")
                        .child(Text::new(t!("Курьер")).class("popup-title"))
                        .child(Text::new("Local · AGY · Claude").class("link-note")),
                )
                .child(icon_button(gl::SETTINGS, || {
                    ShellCtx::get().close_popup();
                    crate::actions::spawn("synsettings courier");
                })),
        )
        .child(rx(move || {
            let st = match sig.get() {
                None => return Box::new(Text::new(t!("Связываюсь со службой…")).class("popup-text")) as Box<dyn Widget>,
                Some(Err(_)) => {
                    return Box::new(
                        Column::new()
                            .gap(6.0)
                            .child(Text::new(t!("Служба Курьера не запущена")).class("popup-text"))
                            .child(
                                Text::new(t!("Включите её: systemctl --user enable --now syncourier"))
                                    .max_lines(3)
                                    .class("link-note"),
                            )
                            .child(button(&t!("Запустить"), true, || {
                                crate::actions::spawn("systemctl --user enable --now syncourier");
                                fast_for(15_000);
                            })),
                    )
                }
                Some(Ok(s)) => s,
            };
            if st
                .channels
                .iter()
                .any(|c| matches!(c.state, ChannelState::Linking | ChannelState::Connecting))
            {
                fast_for(5_000);
            }
            let active = target_sig().get();
            let mut col = Column::new().gap(10.0);
            let both = st
                .channels
                .iter()
                .filter(|c| c.state == ChannelState::Online)
                .count()
                > 1;
            for c in &st.channels {
                col = col.child(channel_card(c, both && st.active == c.id));
            }
            if let Some(u) = usage_strip(&st) {
                col = col.child(u);
            }
            col = col.child(sessions_block(&st, active.as_ref()));
            if !st.recent.is_empty() {
                col = col.child(recent(&st));
            }
            Box::new(col)
        }))
        .child(ask_field())
}

pub fn applet(pc: &crate::panel::PanelCtx) -> Box<dyn Widget> {
    start();
    let pc = pc.clone();
    let sig = status_sig();
    Box::new(
        crate::applets::applet_button(
            "courier",
            Row::new().child(move || {
                let st = sig.get().and_then(|r| r.ok());
                let online = st
                    .as_ref()
                    .is_some_and(|s| s.channels.iter().any(|c| c.state == ChannelState::Online));
                let busy = st.as_ref().is_some_and(Status::any_busy);
                let mut row = Row::new()
                    .gap(3.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center);
                row = row.child(icon(gl::CHAT).class(if online {
                    "courier-applet-on"
                } else {
                    "muted"
                }));
                if busy {
                    row = row.child(DecoratedBox::new().class("courier-busy-dot"));
                }
                row
            }),
        )
        .on_click(move |b, _, r| {
            if b == MouseButton::Left {
                ShellCtx::get().open_popup(PopupKind::Courier, pc.anchor(r));
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn shot_courier() {
        use super::*;
        use syn_courier::{LocalResourceUsage, Recent, UsageBucket, UsageReport};
        let cfg = synshell_common::config::Config::default();
        let mss = crate::theme::build(&cfg);
        let out = "/tmp/courier-multi.png".to_string();
        syngui::shot::render_png(
            move || {
                STARTED.store(true, Ordering::SeqCst);
                let ctx = crate::ShellCtx::new(
                    synshell_common::config::Config::default(),
                    synshell_common::config::FormFactor::Desktop,
                );
                provide_context(ctx);
                let st = Status {
                    channels: vec![ChannelStatus {
                        id: "telegram".into(),
                        title: "Telegram".into(),
                        state: ChannelState::Online,
                        account: Some("@claude_vitaly_bot".into()),
                        qr: None,
                        error: None,
                    }],
                    active: "telegram".into(),
                    sessions: vec![
                        SessionInfo {
                            engine: AgentKind::Claude,
                            id: "c1".into(),
                            title: "hexspire-main".into(),
                            cwd: "~/Storage/Проекты/2027/hexspire".into(),
                            model: "opus".into(),
                            state: SessionState::Busy,
                            ..Default::default()
                        },
                        SessionInfo {
                            engine: AgentKind::Agy,
                            id: "a1".into(),
                            title: "synshell-courier".into(),
                            cwd: "~/Storage/Проекты/2027/synshell".into(),
                            model: "gemini-4-neon-xhigh".into(),
                            state: SessionState::Idle,
                            ..Default::default()
                        },
                        SessionInfo {
                            engine: AgentKind::Local,
                            id: "l1".into(),
                            title: "Быстрые заметки".into(),
                            cwd: "~".into(),
                            model: "qwen3-30b".into(),
                            state: SessionState::Idle,
                            ..Default::default()
                        },
                    ],
                    active_session: Some("agy:a1".into()),
                    usage: Some(UsageReport {
                        fetched_ms: 1,
                        agy: vec![UsageBucket {
                            group: "Gemini".into(),
                            label: "5 часов".into(),
                            used_pct: 7.0,
                            remaining_pct: 93.0,
                            ..Default::default()
                        }],
                        claude: vec![UsageBucket {
                            group: "Claude Code".into(),
                            label: "5 часов".into(),
                            used_pct: 20.0,
                            remaining_pct: 80.0,
                            ..Default::default()
                        }],
                        local: LocalResourceUsage {
                            available: true,
                            vram_used_bytes: 12 * 1024 * 1024 * 1024,
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                    recent: vec![
                        Recent {
                            dir: "in".into(),
                            text: "Проверь тесты в syn-courier".into(),
                            at: 0,
                            session: "agy:a1".into(),
                            engine: Some(AgentKind::Agy),
                        },
                        Recent {
                            dir: "out".into(),
                            text: "Все 14 тестов прошли без ошибок.".into(),
                            at: 0,
                            session: "agy:a1".into(),
                            engine: Some(AgentKind::Agy),
                        },
                    ],
                    ..Default::default()
                };
                target_sig().set(Some(SessionKey::new(AgentKind::Agy, "a1")));
                status_sig().set(Some(Ok(st)));
                Box::new(DecoratedBox::new().class("popup-card").child(view(ctx)))
            },
            &mss,
            (420, 820),
            1.0,
            &out,
        )
        .unwrap();
    }

    #[test]
    fn qr_image() {
        let (w, h, px) = super::qr_rgba("2@abc,def,ghi", 4).unwrap();
        assert_eq!(w, h);
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(&px[0..3], &[255, 255, 255]);
        assert!(px.chunks(4).any(|p| p[0] == 0));
    }
}
