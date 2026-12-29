use syn_courier::PeerRole;
use syngui::prelude::*;

use crate::state::{ConnState, LogKind, St};

type W = Box<dyn Widget>;

fn boxed(w: impl Widget + 'static) -> W {
    Box::new(w)
}

mod ic {
    pub const TERMINAL: &str = "\u{EB8E}";
    pub const SETTINGS: &str = "\u{E8B8}";
    pub const SEND: &str = "\u{E163}";
    pub const REFRESH: &str = "\u{E5D5}";
    pub const LINK: &str = "\u{E157}";
    pub const LINK_OFF: &str = "\u{E16F}";
    pub const COMPUTER: &str = "\u{E30A}";
}

pub fn root(st: St) -> W {
    boxed(
        DecoratedBox::new().class("root").child(
            Padding::safe_area().child(
                ScrollView::new().vertical().child(
                    Column::new()
                        .gap(12.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .class("page")
                        .child(header_card(st))
                        .child(settings_card(st))
                        .child(peers_card(st))
                        .child(test_card(st))
                        .child(log_card(st)),
                ),
            ),
        ),
    )
}

fn header_card(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let conn = st.conn.get();
        let status = st.status_text.get();
        let rtt = st.rtt_ms.get();
        let uptime = st.uptime_s.get();
        let peer_count = st.peers.get().len();
        let open = st.settings_open.get();

        let (pill_cls, dot_cls, badge_lbl) = match conn {
            ConnState::Connected => ("status-pill on", "dot ok", "Онлайн"),
            ConnState::Connecting => ("status-pill wait", "dot wait", "Подключение"),
            ConnState::Disconnected => ("status-pill off", "dot off", "Офлайн"),
        };

        let top = Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new()
                    .class("brand")
                    .child(Icon::new(ic::TERMINAL).class("brand-ic")),
            )
            .child(
                Column::new()
                    .gap(2.0)
                    .class("grow")
                    .child(Text::new("SynCourier").class("title"))
                    .child(
                        Text::new(status)
                            .max_lines(1)
                            .elide(Elide::End)
                            .class("muted small"),
                    ),
            )
            .child(
                DecoratedBox::new().class(pill_cls).child(
                    Row::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(DecoratedBox::new().class(dot_cls))
                        .child(Text::new(badge_lbl).class("status-t")),
                ),
            )
            .child(
                Button::new("")
                    .icon(ic::SETTINGS)
                    .class("btn flat")
                    .on_click(move || st.settings_open.set(!open)),
            );

        let rtt_str = rtt
            .map(|ms| format!("{ms} мс"))
            .unwrap_or_else(|| "—".into());
        let up_str = if conn == ConnState::Connected {
            format_uptime(uptime)
        } else {
            "—".into()
        };

        let metrics = Row::new()
            .gap(8.0)
            .child(metric_box("Задержка RTT", rtt_str))
            .child(metric_box("Uptime VPS", up_str))
            .child(metric_box("Узлы", peer_count.to_string()));

        vec![boxed(
            DecoratedBox::new().class("card").child(
                Column::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(top)
                    .child(metrics),
            ),
        )]
    }))
}

fn metric_box(label: &str, value: String) -> W {
    boxed(
        DecoratedBox::new().class("metric grow").child(
            Column::new()
                .gap(2.0)
                .child(Text::new(value).class("metric-val"))
                .child(Text::new(label).class("metric-lbl")),
        ),
    )
}

fn settings_card(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        if !st.settings_open.get() {
            return vec![];
        }
        let conn = st.conn.get();
        let addr_val = st.server_addr.get_untracked();
        let tok_val = st.token.get_untracked();
        let name_val = st.device_name.get_untracked();

        let actions = Row::new()
            .gap(8.0)
            .child(
                Button::new("Подключить")
                    .icon(ic::LINK)
                    .class("btn primary grow")
                    .on_click(move || st.connect()),
            )
            .child(
                Button::new(if conn == ConnState::Disconnected {
                    "Скрыть"
                } else {
                    "Отключить"
                })
                .icon(ic::LINK_OFF)
                .class("btn danger")
                .on_click(move || {
                    if conn == ConnState::Disconnected {
                        st.settings_open.set(false);
                    } else {
                        st.disconnect();
                    }
                }),
            );

        vec![boxed(
            DecoratedBox::new().class("card").child(
                Column::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(Text::new("ПОДКЛЮЧЕНИЕ К РЕЛЕ VPS").class("card-title"))
                    .child(Text::new("Адрес сервера").class("muted small"))
                    .child(
                        TextField::new()
                            .text(addr_val)
                            .placeholder("volna.dynu.net:51050")
                            .on_change(move |v| st.server_addr.set(v.to_string()))
                            .class("field"),
                    )
                    .child(Text::new("Секретный токен").class("muted small"))
                    .child(
                        TextField::new()
                            .text(tok_val)
                            .placeholder("hex-токен из relay.toml")
                            .on_change(move |v| st.token.set(v.to_string()))
                            .class("field"),
                    )
                    .child(Text::new("Имя устройства").class("muted small"))
                    .child(
                        TextField::new()
                            .text(name_val)
                            .placeholder("Android")
                            .on_change(move |v| st.device_name.set(v.to_string()))
                            .class("field"),
                    )
                    .child(actions),
            ),
        )]
    }))
}

fn peers_card(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let peers = st.peers.get();
        let my_id = st.device_id.get_untracked();

        let mut col = Column::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new("УЗЛЫ В СЕТИ").class("card-title"));

        if peers.is_empty() {
            col = col.child(Text::new("Нет активных узлов").class("muted small"));
        } else {
            for p in peers {
                let (role_cls, role_lbl) = match p.role {
                    PeerRole::Host => ("role-badge role-host", "ПК / HOST"),
                    PeerRole::Client => ("role-badge role-client", "КЛИЕНТ"),
                };
                let title = if p.id == my_id {
                    format!("{} (этот телефон)", p.name)
                } else {
                    p.name.clone()
                };
                col = col.child(
                    DecoratedBox::new().class("peer-row").child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(DecoratedBox::new().class("dot ok"))
                            .child(
                                Column::new()
                                    .gap(2.0)
                                    .class("grow")
                                    .child(Text::new(title))
                                    .child(Text::new(p.id).class("muted small")),
                            )
                            .child(
                                DecoratedBox::new()
                                    .class(role_cls)
                                    .child(Text::new(role_lbl).class("role-t")),
                            ),
                    ),
                );
            }
        }

        vec![boxed(DecoratedBox::new().class("card").child(col))]
    }))
}

fn test_card(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let _ = st.draft_gen.get();
        let draft = st.draft.get_untracked();

        let buttons = Row::new()
            .gap(8.0)
            .child(
                Button::new("Ping")
                    .icon(ic::REFRESH)
                    .class("btn grow")
                    .on_click(move || st.ping()),
            )
            .child(
                Button::new("Эхо VPS")
                    .icon(ic::SEND)
                    .class("btn primary grow")
                    .on_click(move || st.send_echo()),
            )
            .child(
                Button::new("На ПК")
                    .icon(ic::COMPUTER)
                    .class("btn success grow")
                    .on_click(move || st.send_to_host()),
            );

        vec![boxed(
            DecoratedBox::new().class("card").child(
                Column::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(Text::new("ПРОВЕРКА СВЯЗКИ").class("card-title"))
                    .child(
                        TextField::new()
                            .text(draft)
                            .placeholder("Тестовое сообщение…")
                            .on_change(move |v| st.draft.set(v.to_string()))
                            .on_submit(move |_| st.send_echo())
                            .class("field"),
                    )
                    .child(buttons),
            ),
        )]
    }))
}

fn log_card(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let logs = st.logs.get();

        let mut col = Column::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new("ЖУРНАЛ СВЯЗИ").class("card-title"));

        if logs.is_empty() {
            col = col.child(Text::new("Событий пока нет").class("muted small"));
        } else {
            for entry in logs.iter().rev() {
                let tag_cls = match entry.kind {
                    LogKind::Info => "log-dir",
                    LogKind::Ok => "log-dir ok",
                    LogKind::Err => "log-dir err",
                };
                col = col.child(
                    DecoratedBox::new().class("log-row").child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Start)
                            .child(Text::new(entry.tag.clone()).class(tag_cls))
                            .child(Text::new(entry.text.clone()).class("log-t grow")),
                    ),
                );
            }
        }

        vec![boxed(DecoratedBox::new().class("card").child(col))]
    }))
}

fn format_uptime(s: u64) -> String {
    if s < 60 {
        format!("{s}с")
    } else if s < 3600 {
        format!("{}м {}с", s / 60, s % 60)
    } else {
        format!("{}ч {}м", s / 3600, (s % 3600) / 60)
    }
}
