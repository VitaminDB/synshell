//! Редактор записи: основные поля, генератор, группа и свои поля.

use super::record::group_picker;
use super::*;

/// Готовые свои поля: название и секретное ли.
const PRESETS: &[(&str, bool)] = &[
    (n_!("PIN"), true),
    (n_!("Телефон"), false),
    (n_!("Эл. почта"), false),
    (n_!("Ключ API"), true),
    (n_!("Резервные коды"), true),
    (n_!("Номер счёта"), false),
];

/// Изменить черновик, не пересобирая поля (ввод с клавиатуры).
fn edit(st: St, f: impl FnOnce(&mut Entry)) {
    touch();
    st.draft.update(|d| {
        if let Some(d) = d {
            f(d)
        }
    });
}

/// Изменить черновик и пересобрать поля (добавили, убрали, сгенерировали).
fn edit_rebuild(st: St, f: impl FnOnce(&mut Entry)) {
    edit(st, f);
    st.draft_ver.update(|v| *v += 1);
}

fn edit_field(st: St, label: &'static str, glyph: &'static str, get: fn(&Entry) -> String, set: fn(&mut Entry, String), autofocus: bool) -> W {
    let f = Reactive::new(move || -> Vec<W> {
        st.draft_ver.get();
        let v = st.draft.get_untracked().map(|d| get(&d)).unwrap_or_default();
        vec![Box::new(
            TextField::with_text(v)
                .placeholder(syngui::i18n::t(label))
                .prefix_icon(glyph)
                .autofocus(autofocus)
                .on_change(move |t| {
                    touch();
                    let t = t.to_string();
                    st.draft.update(|d| {
                        if let Some(d) = d {
                            set(d, t)
                        }
                    });
                })
                .on_submit(move |_| save_draft(st))
                .class("field"),
        )]
    });
    Box::new(Column::new().gap(6.0).child(Text::new(syngui::i18n::t(label)).class("ed-label")).child(f))
}

fn generator(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        if !st.gen_open.get() {
            return vec![];
        }
        let o = st.prefs.get().generator;
        let regen = move || {
            let p = vault::generate(&st.prefs.get_untracked().generator);
            st.draft.update(|d| {
                if let Some(d) = d {
                    d.password = p
                }
            });
            st.draft_ver.update(|v| *v += 1);
        };
        let chip = move |label: &'static str, on: bool, f: fn(&mut vault::GenOpts)| -> W {
            Box::new(
                GestureDetector::new()
                    .on_click(move || {
                        set_prefs(st, |p| f(&mut p.generator));
                        regen();
                    })
                    .child(DecoratedBox::new().child(Text::new(syngui::i18n::t(label)).class("seg-text")).class(if on { "segbtn segbtn-on" } else { "segbtn" })),
            )
        };
        let len = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(t!("Длина")).class("ed-label grow"))
            .child(icon_btn(ic::REMOVE, "ibtn-soft", move || {
                set_prefs(st, |p| p.generator.length = p.generator.length.saturating_sub(2).max(8));
                regen();
            }))
            .child(Text::new(o.length.to_string()).class("gen-len"))
            .child(icon_btn(ic::ADD, "ibtn-soft", move || {
                set_prefs(st, |p| p.generator.length = (p.generator.length + 2).min(64));
                regen();
            }));
        let opts = Flex::row()
            .gap(6.0)
            .wrap()
            .child(chip("A–Z", o.upper, |g| g.upper = !g.upper))
            .child(chip("0–9", o.digits, |g| g.digits = !g.digits))
            .child(chip("!@#", o.symbols, |g| g.symbols = !g.symbols))
            .child(chip(n_!("Без похожих"), o.no_similar, |g| g.no_similar = !g.no_similar));
        vec![Box::new(
            DecoratedBox::new()
                .child(Column::new().gap(10.0).child(len).child(opts).child(button(ic::REFRESH, &t!("Ещё вариант"), "btn-tonal", regen)))
                .class("gen"),
        )]
    }))
}

pub(super) fn editor(st: St) -> W {
    let Some(d) = st.draft.get_untracked() else { return Box::new(DecoratedBox::new()) };
    let is_new = entry(st, &d.id).is_none();
    let bar = Row::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(icon_btn(ic::CLOSE, "ibtn-m", move || st.draft.set(None)))
        .child(Text::new(if is_new { t!("Новая запись") } else { t!("Изменить") }).class("bar-title grow"))
        .child(button(ic::CHECK, &t!("Сохранить"), "btn-primary btn-bar", move || save_draft(st)))
        .class("bar");

    let pass = Reactive::new(move || -> Vec<W> {
        st.draft_ver.get();
        let shown = st.pw_show.get();
        let v = st.draft.get_untracked().map(|d| d.password).unwrap_or_default();
        vec![Box::new(
            TextField::with_text(v)
                .placeholder(t!("Пароль"))
                .prefix_icon(ic::KEY)
                .obscure(!shown)
                .suffix_icon(if shown { ic::HIDE } else { ic::SHOW })
                .on_suffix_click(move || st.pw_show.set(!st.pw_show.get_untracked()))
                .on_change(move |t| {
                    touch();
                    let t = t.to_string();
                    st.draft.update(|d| {
                        if let Some(d) = d {
                            d.password = t
                        }
                    });
                })
                .class("field field-pass"),
        )]
    });
    let pass_block = Column::new()
        .gap(8.0)
        .child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Text::new(t!("Пароль")).class("ed-label grow"))
                .child(Reactive::new(move || -> Vec<W> {
                    let open = st.gen_open.get();
                    vec![button(ic::REFRESH, &if open { t!("Скрыть генератор") } else { t!("Генератор") }, "btn-flat btn-small", move || st.gen_open.set(!st.gen_open.get_untracked()))]
                })),
        )
        .child(pass)
        .child(Reactive::new(move || -> Vec<W> { vec![strength_bar(&st.draft.get().map(|d| d.password).unwrap_or_default())] }))
        .child(generator(st));

    let notes = Reactive::new(move || -> Vec<W> {
        st.draft_ver.get();
        let v = st.draft.get_untracked().map(|d| d.notes).unwrap_or_default();
        vec![Box::new(
            MultilineTextEdit::new()
                .text(v)
                .placeholder(t!("Ответы на секретные вопросы, PIN, коды…"))
                .rows(4)
                .on_change(move |t| {
                    touch();
                    let t = t.to_string();
                    st.draft.update(|d| {
                        if let Some(d) = d {
                            d.notes = t
                        }
                    });
                })
                .class("notes"),
        )]
    });

    let id = d.id.clone();
    let danger = Reactive::new(move || -> Vec<W> {
        if is_new {
            return vec![];
        }
        let id = id.clone();
        if st.confirm_delete.get() {
            return vec![Box::new(
                DecoratedBox::new()
                    .child(
                        Column::new()
                            .gap(10.0)
                            .child(Text::new(t!("Удалить запись? Она исчезнет и на связанных устройствах.")).max_lines(3).class("danger-text"))
                            .child(
                                Row::new()
                                    .gap(8.0)
                                    .child(DecoratedBox::new().child(button("", &t!("Отмена"), "btn-flat btn-wide", move || st.confirm_delete.set(false))).class("grow"))
                                    .child(DecoratedBox::new().child(button(ic::DELETE, &t!("Удалить"), "btn-danger btn-wide", move || delete(st, id.clone()))).class("grow")),
                            ),
                    )
                    .class("danger-box"),
            )];
        }
        vec![button(ic::DELETE, &t!("Удалить запись"), "btn-flat btn-danger-flat", move || st.confirm_delete.set(true))]
    });

    Box::new(
        Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch).child(bar).child(
            ScrollView::new()
                .vertical()
                .child(
                    Column::new()
                        .gap(14.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(edit_field(st, n_!("Название"), ic::KEY, |d| d.title.clone(), |d, v| d.title = v, is_new))
                        .child(edit_field(st, n_!("Логин"), ic::PERSON, |d| d.username.clone(), |d, v| d.username = v, false))
                        .child(pass_block)
                        .child(edit_field(st, n_!("Сайт"), ic::WEB, |d| d.url.clone(), |d, v| d.url = v, false))
                        .child(Column::new().gap(6.0).child(Text::new(t!("Заметки")).class("ed-label")).child(notes))
                        .child(custom_fields(st))
                        .child(group_field(st))
                        .child(danger)
                        .class("editor"),
                )
                .class("grow"),
        ),
    )
}

/// Свои поля: название, значение, скрывать ли, убрать; и «добавить».
fn custom_fields(st: St) -> W {
    // Поле, добавленное последним, берёт фокус.
    let added = use_signal(None::<usize>);
    Box::new(Reactive::new(move || -> Vec<W> {
        st.draft_ver.get();
        let shown = st.pw_show.get();
        let fields = st.draft.get_untracked().map(|d| d.fields).unwrap_or_default();
        let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(t!("Дополнительные поля")).class("ed-label"));
        for (i, f) in fields.iter().enumerate() {
            let focus = added.get_untracked() == Some(i);
            let name = TextField::with_text(f.name.clone())
                .placeholder(t!("Название поля"))
                .autofocus(focus && f.name.is_empty())
                .on_change(move |t| {
                    let t = t.to_string();
                    edit(st, |d| {
                        if let Some(f) = d.fields.get_mut(i) {
                            f.name = t
                        }
                    })
                })
                .on_submit(move |_| save_draft(st))
                .class("field field-s");
            let mut value = TextField::with_text(f.value.clone())
                .placeholder(t!("Значение"))
                .autofocus(focus && !f.name.is_empty())
                .obscure(f.secret && !shown)
                .on_change(move |t| {
                    let t = t.to_string();
                    edit(st, |d| {
                        if let Some(f) = d.fields.get_mut(i) {
                            f.value = t
                        }
                    })
                })
                .on_submit(move |_| save_draft(st));
            if f.secret {
                value = value.suffix_icon(if shown { ic::HIDE } else { ic::SHOW }).on_suffix_click(move || st.pw_show.set(!st.pw_show.get_untracked()));
            }
            let secret = f.secret;
            col = col.child(
                DecoratedBox::new().class("cf").child(
                    Column::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(
                            Row::new()
                                .gap(4.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .child(DecoratedBox::new().class("grow-min").child(name))
                                .child(button(if secret { ic::LOCK } else { ic::LOCK_OPEN }, &if secret { t!("Скрытое") } else { t!("Открытое") }, if secret { "btn-tonal btn-small" } else { "btn-small" }, move || {
                                    edit_rebuild(st, |d| {
                                        if let Some(f) = d.fields.get_mut(i) {
                                            f.secret = !f.secret
                                        }
                                    })
                                }))
                                .child(icon_btn(ic::DELETE, "ibtn-m ibtn-soft", move || {
                                    added.set(None);
                                    edit_rebuild(st, |d| {
                                        if i < d.fields.len() {
                                            d.fields.remove(i);
                                        }
                                    })
                                })),
                        )
                        .child(value.class("field field-s")),
                ),
            );
        }
        let add = move |name: String, secret: bool| {
            added.set(Some(st.draft.get_untracked().map(|d| d.fields.len()).unwrap_or(0)));
            edit_rebuild(st, |d| d.fields.push(Field { name, value: String::new(), secret }));
        };
        let mut presets = Flex::row().gap(6.0).wrap().child(button(ic::ADD, &t!("Добавить поле"), "btn-tonal btn-small", move || add(String::new(), false)));
        for &(name, secret) in PRESETS {
            let label = syngui::i18n::t(name).to_string();
            if fields.iter().any(|f| f.name == label) {
                continue;
            }
            let l = label.clone();
            presets = presets.child(GestureDetector::new().on_click(move || add(l.clone(), secret)).child(DecoratedBox::new().child(Text::new(label).max_lines(1).class("seg-text")).class("segbtn")));
        }
        vec![Box::new(col.child(presets))]
    }))
}

/// Группа записи в редакторе.
fn group_field(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        st.draft_ver.get();
        let cur = st.draft.get_untracked().map(|d| d.group).unwrap_or_default();
        vec![Box::new(
            Column::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(Text::new(t!("Группа")).class("ed-label"))
                .child(group_picker(st, &groups(&st.entries.get_untracked()), &cur, move |g| {
                    let g = g.to_string();
                    edit_rebuild(st, |d| d.group = g)
                })),
        )]
    }))
}
