use syngui::prelude::*;
use syngui::GestureDetector;

use crate::state::St;
use crate::{boxed, ic, W};

pub fn view(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let state = st.state.get();
        let waiting = st.pending.get();
        let mut col = Column::new().gap(10.0);

        col = col.child(
            DecoratedBox::new().class("card head").child(
                Column::new()
                    .gap(2.0)
                    .child(Text::new("Компьютер и каналы").class("title"))
                    .child(Text::new("Управление уведомлениями и экраном").class("muted small")),
            ),
        );

        let shot_lbl = if waiting == Some("shot") {
            "Снимаю экран…"
        } else {
            "Снимок экрана в чат"
        };
        col = col.child(
            Button::new(shot_lbl)
                .icon(ic::DESKTOP)
                .class("btn primary")
                .on_click(move || {
                    st.act("shot", "shot", serde_json::json!({}), "Снимок отправлен в чат".into());
                }),
        );

        if let Some(s) = &state {
            let mut ch_col = Column::new().gap(6.0);
            ch_col = ch_col.child(Text::new("Каналы связи").class("section"));
            for c in &s.channels {
                let acc = c.account.as_deref().unwrap_or("");
                let sub = if c.online {
                    if acc.is_empty() { "подключён".into() } else { format!("подключён · {acc}") }
                } else {
                    "выключен / не подключён".into()
                };
                ch_col = ch_col.child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(DecoratedBox::new().class(if c.online { "dot ok" } else { "dot off" }))
                        .child(Text::new(c.title.clone()).class("s-name grow"))
                        .child(Text::new(sub).class("muted small")),
                );
            }
            col = col.child(DecoratedBox::new().class("card").child(ch_col));

            let mut topics_col = Column::new().gap(6.0);
            topics_col = topics_col.child(Text::new("Режим топиков Telegram").class("section"));
            if s.topics_enabled {
                topics_col = topics_col.child(
                    Text::new("✅ Включён — каждая сессия получает свою ветку-топик в личном чате бота.")
                        .class("small"),
                );
            } else {
                let bot = if s.bot_username.is_empty() {
                    "бота".to_string()
                } else {
                    format!("@{}", s.bot_username)
                };
                topics_col = topics_col
                    .child(
                        Text::new(format!(
                            "Выключен. Включите Threaded Mode / Topics у @BotFather для {bot}, чтобы каждая сессия имела свой топик."
                        ))
                        .class("muted small"),
                    )
                    .child(
                        Button::new("Проверить снова")
                            .icon(ic::REFRESH)
                            .class("btn")
                            .on_click(move || {
                                st.act(
                                    "topics",
                                    "topics/check",
                                    serde_json::json!({}),
                                    "Статус топиков проверен".into(),
                                );
                            }),
                    );
            }
            col = col.child(DecoratedBox::new().class("card").child(topics_col));

            let mut n_col = Column::new().gap(6.0);
            n_col = n_col.child(Text::new("Уведомления системы").class("section"));
            let mut n_row = Row::new().gap(6.0);
            for (id, lbl) in [
                ("claude", "Только ИИ"),
                ("away", "Когда меня нет"),
                ("all", "Все"),
            ] {
                let on = s.notify == id;
                let id_s = id.to_string();
                n_row = n_row.child(
                    GestureDetector::new()
                        .on_click(move || {
                            st.act(
                                "notify",
                                "notify",
                                serde_json::json!({ "mode": id_s }),
                                format!("Уведомления: {lbl}"),
                            );
                        })
                        .child(
                            DecoratedBox::new()
                                .class(if on { "chip on" } else { "chip" })
                                .child(Text::new(lbl).class("chip-t")),
                        ),
                );
            }
            n_col = n_col.child(n_row);
            col = col.child(DecoratedBox::new().class("card").child(n_col));
        }

        vec![boxed(col)]
    }))
}
