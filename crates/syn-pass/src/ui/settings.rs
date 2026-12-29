//! Настройки: язык, автоблокировка, буфер обмена, синхронизация,
//! секретный вопрос и мастер-пароль.

use super::*;

/// «Язык» программы: «Как в системе» или свой — выбор сразу применяется.
fn language_row() -> W {
    let r = synshell_common::i18n::language_row();
    Box::new(
        DecoratedBox::new()
            .child(
                Column::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(ic::TRANSLATE).class("dev-icon"))
                            .child(Column::new().gap(2.0).child(Text::new(r.title).max_lines(1).class("dev-name")).child(Text::new(r.hint).max_lines(2).class("dev-sub")).class("grow")),
                    )
                    .child(synshell_common::i18n::language_dropdown()),
            )
            .class("dev-card"),
    )
}

/// Свой период автоблокировки, в минутах.
fn autolock_custom(st: St, cur: u32) -> W {
    Box::new(
        Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(t!("Свой период, минут")).class("set-sub"))
            .child(
                DecoratedBox::new().class("set-num").child(
                    TextField::with_text(if cur == 0 { String::new() } else { cur.to_string() })
                        .placeholder("0")
                        .input_filter(|c| c.is_ascii_digit())
                        .submit_on_focus_lost(true)
                        .on_submit(move |t| {
                            // Не больше 30 дней; пусто — без изменений.
                            if let Ok(n) = t.trim().parse::<u32>() {
                                let n = n.min(30 * 24 * 60);
                                if n != st.prefs.get_untracked().autolock_min {
                                    set_prefs(st, |p| p.autolock_min = n);
                                }
                            }
                        })
                        .class("field field-num"),
                ),
            ),
    )
}

pub(super) fn settings_view(st: St) -> W {
    let choice = move |title: String, sub: String, opts: Vec<(u32, String)>, cur: u32, f: fn(&mut Prefs, u32)| -> W {
        let mut row = Flex::row().gap(6.0).wrap();
        for (v, label) in opts {
            row = row.child(
                GestureDetector::new()
                    .on_click(move || set_prefs(st, |p| f(p, v)))
                    .child(DecoratedBox::new().child(Text::new(label).class("seg-text")).class(if cur == v { "segbtn segbtn-on" } else { "segbtn" })),
            );
        }
        Box::new(Column::new().gap(8.0).child(Text::new(title).class("set-title")).child(Text::new(sub).max_lines(2).class("set-sub")).child(row))
    };
    let body = Reactive::new(move || -> Vec<W> {
        let p = st.prefs.get();
        let mut col = Column::new()
            .gap(20.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(language_row())
            .child(choice(
                t!("Автоблокировка"),
                t!("Через сколько времени без действий снова спросить мастер-пароль"),
                vec![(5, t!("5 мин")), (15, t!("15 мин")), (60, t!("1 ч")), (240, t!("4 ч")), (720, t!("12 ч")), (1440, t!("24 ч")), (0, t!("Никогда"))],
                p.autolock_min,
                |p, v| p.autolock_min = v,
            ))
            .child(autolock_custom(st, p.autolock_min))
            .child(choice(
                t!("Закрытие окна"),
                t!("Окно прячется, а хранилище остаётся открытым до автоблокировки — или закрывается сразу"),
                vec![(1, t!("Прятать в лоток")), (0, t!("Блокировать"))],
                p.keep_open as u32,
                |p, v| p.keep_open = v == 1,
            ))
            .child(choice(
                t!("Очистка буфера обмена"),
                t!("Скопированный пароль стирается — здесь и на связанных устройствах"),
                vec![(15, t!("15 с")), (30, t!("30 с")), (60, t!("1 мин")), (0, t!("Не очищать"))],
                p.clear_secs,
                |p, v| p.clear_secs = v,
            ));
        // Устройства.
        let peers = st.peers.get();
        let mut devs = Column::new().gap(8.0).child(Text::new(t!("Синхронизация через synlink")).class("set-title"));
        if peers.is_empty() {
            devs = devs.child(Text::new(t!("Нет соединённых устройств. Подключите телефон кабелем или спарьте по Wi-Fi — пароли синхронизируются сами, если там тот же мастер-пароль.")).max_lines(4).class("set-sub"));
        }
        for p in peers {
            let (state, cls) = match &p.state {
                PeerState::Synced => (t!("Синхронизировано").to_string(), "dev-sub"),
                PeerState::Copied => (t!("Хранилище скопировано туда").to_string(), "dev-sub"),
                PeerState::OtherPassword => (t!("Там хранилище с другим мастер-паролем").to_string(), "dev-sub dev-warn"),
                PeerState::Error(e) => (e.clone(), "dev-sub dev-warn"),
            };
            devs = devs.child(
                DecoratedBox::new()
                    .child(
                        Row::new()
                            .gap(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(kind_icon(p.kind)).class("dev-icon"))
                            .child(Column::new().gap(2.0).child(Text::new(p.name.clone()).max_lines(1).class("dev-name")).child(Text::new(state).max_lines(2).class(cls)).class("grow")),
                    )
                    .class("dev-card"),
            );
        }
        if !st.shared_clip {
            devs = devs.child(Text::new(t!("Общий буфер обмена выключен: Параметры → Связь с устройствами.")).max_lines(2).class("set-sub dev-warn"));
        }
        devs = devs.child(button(ic::SYNC, &t!("Синхронизировать сейчас"), "btn-tonal", move || sync_now(st, true)));
        col = col.child(devs);
        // Секретный вопрос.
        let question = SESSION.lock().unwrap().as_ref().and_then(|s| s.question());
        let mut qcol = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(t!("Секретный вопрос")).class("set-title"));
        if st.q_open.get() {
            let shake = st.shake.get();
            let err = st.error.get();
            let fields = Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(question_form(st, save_question))
                .child(pw_field(st, st.chg_old, n_!("Мастер-пароль для подтверждения"), false, save_question));
            let cls = if err.is_some() && shake % 2 == 1 { "fields shake-a" } else if err.is_some() { "fields shake-b" } else { "fields" };
            qcol = qcol.child(DecoratedBox::new().child(fields).class(cls));
            if let Some(e) = err {
                qcol = qcol.child(Text::new(e).max_lines(2).class("gate-error"));
            }
            qcol = qcol.child(
                Row::new()
                    .gap(8.0)
                    .child(DecoratedBox::new().child(button("", &t!("Отмена"), "btn-flat btn-wide", move || {
                        st.q_open.set(false);
                        st.error.set(None);
                        st.chg_old.set(String::new());
                        clear_question_form(st);
                    })).class("grow"))
                    .child(DecoratedBox::new().child(button(ic::CHECK, &if st.busy.get() { t!("Шифрование…") } else { t!("Сохранить") }, "btn-primary btn-wide", move || save_question(st))).class("grow")),
            );
        } else {
            qcol = qcol.child(
                Text::new(match &question {
                    Some(q) => t!("«{q}» — если забудете мастер-пароль, ответ позволит задать новый (экран входа → «Забыли мастер-пароль?»).", q = syngui::i18n::t(q)),
                    None => t!("Не задан. Без него забытый мастер-пароль не восстановить — записи будут потеряны.").to_string(),
                })
                .max_lines(4)
                .class(if question.is_some() { "set-sub" } else { "set-sub dev-warn" }),
            );
            let mut row = Row::new().gap(8.0).child(DecoratedBox::new().child(button(ic::QUESTION, &if question.is_some() { t!("Изменить вопрос") } else { t!("Задать вопрос") }, "btn-tonal btn-wide", move || {
                st.error.set(None);
                st.chg_open.set(false);
                st.chg_old.set(String::new());
                clear_question_form(st);
                st.q_open.set(true)
            })).class("grow"));
            if question.is_some() {
                row = row.child(DecoratedBox::new().child(button(ic::DELETE, &t!("Убрать"), "btn-flat btn-wide btn-danger-flat", move || remove_question(st))).class("grow"));
            }
            qcol = qcol.child(row);
        }
        col = col.child(qcol);
        // Мастер-пароль.
        if st.chg_open.get() {
            let shake = st.shake.get();
            let err = st.error.get();
            let fields = Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(pw_field(st, st.chg_old, n_!("Текущий мастер-пароль или ответ на вопрос"), true, change_password))
                .child(pw_field(st, st.chg_new, n_!("Новый мастер-пароль"), false, change_password))
                .child(Reactive::new(move || -> Vec<W> { vec![strength_bar(&st.chg_new.get())] }))
                .child(pw_field(st, st.chg_new2, n_!("Повторите новый"), false, change_password));
            let cls = if err.is_some() && shake % 2 == 1 { "fields shake-a" } else if err.is_some() { "fields shake-b" } else { "fields" };
            let mut c = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(t!("Смена мастер-пароля")).class("set-title")).child(DecoratedBox::new().child(fields).class(cls));
            if let Some(e) = err {
                c = c.child(Text::new(e).max_lines(2).class("gate-error"));
            }
            c = c.child(
                Row::new()
                    .gap(8.0)
                    .child(DecoratedBox::new().child(button("", &t!("Отмена"), "btn-flat btn-wide", move || {
                        st.chg_open.set(false);
                        st.error.set(None);
                    })).class("grow"))
                    .child(DecoratedBox::new().child(button(ic::CHECK, &if st.busy.get() { t!("Шифрование…") } else { t!("Сменить") }, "btn-primary btn-wide", move || change_password(st))).class("grow")),
            );
            col = col.child(c);
        } else {
            col = col.child(
                Row::new()
                    .gap(8.0)
                    .child(DecoratedBox::new().child(button(ic::KEY, &t!("Сменить мастер-пароль"), "btn-tonal btn-wide", move || {
                        st.error.set(None);
                        st.q_open.set(false);
                        st.chg_old.set(String::new());
                        st.chg_open.set(true)
                    })).class("grow"))
                    .child(DecoratedBox::new().child(button(ic::LOCK, &t!("Заблокировать"), "btn-tonal btn-wide", move || lock(st))).class("grow")),
            );
        }
        vec![Box::new(col)]
    });
    let card = Column::new()
        .gap(16.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Row::new()
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Text::new(t!("Настройки")).class("bar-title grow"))
                .child(icon_btn(ic::CLOSE, "", move || {
                    st.settings.set(false);
                    st.chg_open.set(false);
                    st.error.set(None);
                })),
        )
        .child(ScrollView::new().vertical().child(body).class("set-scroll"));
    overlay(st, Box::new(DecoratedBox::new().child(card).class("sheet")), move || {
        st.settings.set(false);
        st.chg_open.set(false);
    })
}

