//! Запись: все поля с копированием, группа, избранное.

use super::*;

/// Поле записи: подпись, значение, кнопки.
fn field_card(label: &str, glyph: &str, value: W, actions: Vec<W>) -> W {
    let mut right = Row::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center);
    for a in actions {
        right = right.child(a);
    }
    Box::new(
        DecoratedBox::new()
            .child(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(glyph).class("fc-icon"))
                    .child(DecoratedBox::new().class("grow-min").child(Column::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(label.to_string()).max_lines(1).elide(Elide::End).class("fc-label")).child(value)))
                    .child(right),
            )
            .class("fc"),
    )
}

fn masked(p: &str) -> String {
    "•".repeat(p.chars().count().clamp(8, 20))
}

/// Скрываемое значение и кнопка «показать» к нему.
fn secret(st: St, key: String, value: String) -> (W, W) {
    let k = key.clone();
    let text = Reactive::new(move || -> Vec<W> {
        let on = is_shown(st, &k);
        vec![Box::new(Text::new(if on { value.clone() } else { masked(&value) }).max_lines(6).class(if on { "fc-value fc-pass" } else { "fc-value fc-dots" }))]
    });
    let eye = Reactive::new(move || -> Vec<W> {
        let k = key.clone();
        vec![icon_btn(if is_shown(st, &key) { ic::HIDE } else { ic::SHOW }, "ibtn-m", move || toggle_shown(st, &k))]
    });
    (Box::new(text), Box::new(eye))
}

/// Цветная точка и подпись силы пароля (для карточки).
pub(super) fn strength_dot(p: &str) -> W {
    let (lvl, label) = vault::strength(p);
    Box::new(
        Row::new()
            .gap(5.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(DecoratedBox::new().class(&format!("dot seg-{lvl}")))
            .child(Text::new(syngui::i18n::t(label)).max_lines(1).class("foot")),
    )
}

pub(super) fn when_short(ms: i64) -> String {
    when(ms)
}

pub(super) fn detail(st: St, id: String, phone: bool) -> W {
    // Запись меняется и отсюда (звёздочка, группа), и синхронизацией.
    Box::new(Reactive::new(move || -> Vec<W> {
        let all = st.entries.get();
        match all.iter().find(|e| e.id == id) {
            Some(e) => vec![view(st, e, &all, phone)],
            None => vec![],
        }
    }))
}

fn view(st: St, e: &Entry, all: &[Entry], phone: bool) -> W {
    let id = e.id.clone();
    let close = move || {
        st.selected.set(None);
        hide_secrets(st);
    };
    let mut bar = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if phone {
        bar = bar.child(icon_btn(ic::BACK, "ibtn-m", close));
    }
    let host = e.host();
    let mut head = Column::new().gap(1.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(e.title.clone()).max_lines(2).class("hero-title"));
    if !host.is_empty() {
        head = head.child(Text::new(host).max_lines(1).elide(Elide::End).class("hero-sub"));
    }
    let (id_f, id_e) = (id.clone(), id.clone());
    bar = bar
        .child(DecoratedBox::new().class("hero-av").child(avatar(&e.title, "c")))
        .child(DecoratedBox::new().class("grow-min").child(head))
        .child(icon_btn(if e.favorite { ic::STAR } else { ic::STAR_OFF }, if e.favorite { "ibtn-m ibtn-star" } else { "ibtn-m" }, move || toggle_fav(st, id_f.clone())))
        .child(icon_btn(ic::EDIT, "ibtn-m", move || start_edit(st, &id_e)));
    if !phone {
        bar = bar.child(icon_btn(ic::CLOSE, "ibtn-m", close));
    }

    let copy_btn = |class: &str, value: &str, what: String, secret: bool| -> W {
        let (i, v) = (id.clone(), value.to_string());
        icon_btn(ic::COPY, class, move || copy(st, Some(&i), v.clone(), &what, secret))
    };
    let mut cards = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
    if !e.password.is_empty() {
        let (i, p) = (id.clone(), e.password.clone());
        cards = cards.child(button(ic::COPY, &t!("Копировать пароль"), "btn-primary btn-wide", move || copy(st, Some(&i), p.clone(), &t!("Пароль"), true)));
    }
    if !e.username.is_empty() {
        cards = cards.child(field_card(&t!("Логин"), ic::PERSON, Box::new(Text::new(e.username.clone()).max_lines(3).class("fc-value")), vec![copy_btn("ibtn-m", &e.username, t!("Логин").into(), false)]));
    }
    if !e.password.is_empty() {
        let (value, eye) = secret(st, format!("{id}/pw"), e.password.clone());
        let i_big = id.clone();
        cards = cards.child(field_card(
            &t!("Пароль"),
            ic::KEY,
            Box::new(Column::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(value).child(strength_bar(&e.password))),
            vec![eye, icon_btn(ic::ZOOM, "ibtn-m", move || st.big.set(Some(i_big.clone()))), copy_btn("ibtn-m ibtn-accent", &e.password, t!("Пароль").into(), true)],
        ));
    }
    if !e.url.trim().is_empty() {
        let url = e.url.trim().to_string();
        let open_url = if url.contains("://") { url.clone() } else { format!("https://{url}") };
        cards = cards.child(field_card(
            &t!("Сайт"),
            ic::WEB,
            Box::new(Text::new(url.clone()).max_lines(2).class("fc-value fc-link")),
            vec![
                icon_btn(ic::OPEN, "ibtn-m", move || {
                    if let Ok(mut c) = std::process::Command::new("xdg-open").arg(&open_url).spawn() {
                        std::thread::spawn(move || c.wait());
                    }
                }),
                copy_btn("ibtn-m", &url, t!("Адрес").into(), false),
            ],
        ));
    }
    for (i, f) in e.fields.iter().enumerate() {
        let (value, mut acts): (W, Vec<W>) = if f.secret {
            let (v, eye) = secret(st, format!("{id}/f{i}"), f.value.clone());
            (v, vec![eye])
        } else {
            (Box::new(Text::new(f.value.clone()).max_lines(4).class("fc-value")), vec![])
        };
        acts.push(copy_btn("ibtn-m", &f.value, f.name.clone(), f.secret));
        cards = cards.child(field_card(&f.name, if f.secret { ic::LOCK } else { ic::LABEL }, value, acts));
    }
    if !e.notes.trim().is_empty() {
        cards = cards.child(field_card(&t!("Заметки"), ic::NOTES, Box::new(Text::new(e.notes.clone()).class("fc-notes")), vec![copy_btn("ibtn-m", &e.notes, t!("Текст").into(), false)]));
    }

    let mut meta = t!("Изменено {v} · создано {v2}", v = when(e.modified), v2 = when(e.created));
    if e.used > 0 {
        meta.push_str(&t!(" · скопировано {v} (всего {n})", v = when(e.used), n = e.use_count()));
    }

    Box::new(
        Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch).child(bar.class("bar")).child(
            ScrollView::new()
                .vertical()
                .child(
                    Column::new()
                        .gap(16.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(cards)
                        .child(Column::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(t!("Группа")).class("ed-label")).child(group_picker(st, &groups(all), &e.group, {
                            let id = id.clone();
                            move |g| set_group(st, &id, g)
                        })))
                        .child(Text::new(meta).max_lines(3).class("meta"))
                        .class("detail"),
                )
                .class("grow"),
        ),
    )
}

/// Выбор группы: готовые, «Без группы» и новая (Enter — создать).
pub(super) fn group_picker(_st: St, gs: &[(String, usize)], cur: &str, pick: impl Fn(&str) + Clone + Send + Sync + 'static) -> W {
    let chip = |label: String, value: String, on: bool| -> W {
        let pick = pick.clone();
        Box::new(
            GestureDetector::new()
                .on_click(move || {
                    touch();
                    pick(&value)
                })
                .child(DecoratedBox::new().child(Text::new(label).max_lines(1).class("seg-text")).class(if on { "segbtn segbtn-on" } else { "segbtn" })),
        )
    };
    let mut row = Flex::row().gap(6.0).wrap().child(chip(t!("Без группы").into(), String::new(), cur.is_empty()));
    for (g, _) in gs {
        row = row.child(chip(g.clone(), g.clone(), g == cur));
    }
    if !cur.is_empty() && !gs.iter().any(|(g, _)| g == cur) {
        row = row.child(chip(cur.to_string(), cur.to_string(), true));
    }
    let pick = pick.clone();
    Box::new(
        Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(row).child(
            TextField::new()
                .placeholder(t!("Новая группа — введите название и Enter"))
                .prefix_icon(ic::NEW_FOLDER)
                .submit_on_focus_lost(true)
                .on_submit(move |t| {
                    let t = t.trim();
                    if !t.is_empty() {
                        pick(t)
                    }
                })
                .class("field field-s"),
        ),
    )
}
