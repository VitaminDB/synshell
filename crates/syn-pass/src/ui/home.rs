//! Главный экран: шапка с поиском, фильтры и группы, сетка карточек по ширине
//! окна. Запись и редактор открываются панелью справа (в узком окне — целиком).

use super::record::{detail, strength_dot, when_short};
use super::*;
use std::collections::HashMap;

/// Карточка не уже этого — от него считается число колонок.
const CARD_W: f32 = 310.0;
/// Сколько записей в «Часто используемых» над карточками.
const FREQUENT: usize = 8;

/// Что открыто в панели записи.
#[derive(Clone, PartialEq)]
enum Pane {
    None,
    Record(String),
    Editor(String),
}

pub(super) fn main_view(st: St) -> W {
    // Черновик меняется с каждой буквой — панель пересобирать только при смене записи.
    let pane = use_signal(Pane::None);
    create_effect(move || {
        let p = match (st.draft.get(), st.selected.get()) {
            (Some(d), _) => Pane::Editor(d.id),
            (None, Some(id)) => Pane::Record(id),
            _ => Pane::None,
        };
        if pane.get_untracked() != p {
            pane.set(p);
        }
    });
    let narrow = syngui::viewport::viewport_below(760.0);
    Box::new(Reactive::new(move || -> Vec<W> { vec![if narrow.get() { phone(st, pane) } else { desktop(st, pane) }] }))
}

fn pane_view(st: St, p: &Pane, phone: bool) -> W {
    match p {
        Pane::Editor(_) => editor(st),
        Pane::Record(id) => detail(st, id.clone(), phone),
        Pane::None => home(st, phone),
    }
}

fn phone(st: St, pane: RwSignal<Pane>) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let screen = match pane.get() {
            Pane::None => 1u64,
            Pane::Record(_) => 2,
            Pane::Editor(_) => 3,
        };
        vec![Box::new(
            AnimatedSwitcher::new(screen, move || pane_view(st, &pane.get_untracked(), true))
                .directional(true)
                .slide(48.0, 0.0)
                .duration_ms(220)
                .animate_size(false)
                .class("grow"),
        )]
    }))
}

fn desktop(st: St, pane: RwSignal<Pane>) -> W {
    let drawer = Reactive::new(move || -> Vec<W> {
        match pane.get() {
            Pane::None => vec![],
            p => vec![Box::new(DecoratedBox::new().class("drawer").child(pane_view(st, &p, false)))],
        }
    });
    Box::new(Row::new().cross_axis_alignment(CrossAxisAlignment::Stretch).child(DecoratedBox::new().child(home(st, false)).class("grow-min")).child(drawer).class("main"))
}

fn home(st: St, phone: bool) -> W {
    let mut col = Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch);
    // В широком окне шапка — заголовок окна (если своего заголовка нет — здесь).
    if phone {
        col = col.child(
            Column::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(
                    Row::new()
                        .gap(4.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Text::new(t!("Пароли")).max_lines(1).class("title grow"))
                        .child(sync_chip(st))
                        .child(icon_btn(ic::LOCK, "", move || lock(st)))
                        .child(icon_btn(ic::SETTINGS, "", move || st.settings.set(true))),
                )
                .child(search_field(st, false))
                .class("phone-head"),
        );
    } else if !synshell_common::window_controls(false) {
        col = col.child(DecoratedBox::new().class("titlebar wide").child(top_bar(st, false)));
    }
    let col = col.child(filters(st)).child(ScrollView::new().vertical().child(Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch).child(cards(st, phone)).class(if phone { "list list-phone" } else { "list" })).class("grow"));
    if !phone {
        return Box::new(col);
    }
    let fab = GestureDetector::new().on_click(move || start_new(st)).child(DecoratedBox::new().child(Icon::new(ic::ADD).class("fab-icon")).class("fab"));
    Box::new(Stack::new().fit(StackFit::Expand).child(col).child(Column::new().main_axis_alignment(MainAxisAlignment::End).cross_axis_alignment(CrossAxisAlignment::End).child(fab).class("fab-place")))
}

/// Шапка широкого окна: название, поиск посередине, действия справа.
pub(super) fn top_bar(st: St, drag: bool) -> W {
    let space = |class: &str, child: W| -> W {
        if drag {
            drag_area(class, child)
        } else {
            Box::new(DecoratedBox::new().class(class).child(child))
        }
    };
    let title = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Icon::new(ic::KEY).class("tb-icon"))
        .child(Text::new(t!("Пароли")).max_lines(1).class("tb-title"));
    Box::new(
        Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(space("tb-side", Box::new(title)))
            .child(DecoratedBox::new().class("tb-search").child(search_field(st, true)))
            .child(space("tb-drag grow", Box::new(DecoratedBox::new())))
            .child(button(ic::ADD, &t!("Добавить"), "btn-primary btn-bar", move || start_new(st)))
            .child(sync_chip(st))
            .child(icon_btn(ic::LOCK, "ibtn-m", move || lock(st)))
            .child(icon_btn(ic::SETTINGS, "ibtn-m", move || st.settings.set(true))),
    )
}

/// Поиск по всем записям; Enter копирует пароль первой найденной.
fn search_field(st: St, autofocus: bool) -> W {
    // Непустой запрос — крестик «очистить»; поле пересобирается только при его появлении.
    let filled = use_signal(!st.query.get_untracked().is_empty());
    create_effect(move || {
        let f = !st.query.get().is_empty();
        if filled.get_untracked() != f {
            filled.set(f);
        }
    });
    Box::new(Reactive::new(move || -> Vec<W> {
        let token = st.search_focus.get();
        let mut f = TextField::with_text(st.query.get_untracked())
            .placeholder(t!("Поиск: название, логин, сайт, группа"))
            .prefix_icon(ic::SEARCH)
            .autofocus(autofocus)
            .focus_token(token)
            .on_change(move |t| {
                touch();
                st.query.set(t.to_string());
                // Ищем везде, а не только в открытой группе.
                if !t.is_empty() && st.filter.get_untracked() != Filter::All {
                    st.filter.set(Filter::All);
                }
            })
            .on_escape(move || {
                if st.query.get_untracked().is_empty() {
                    go_back(st);
                } else {
                    st.query.set(String::new());
                    st.search_focus.update(|n| *n += 1);
                }
            })
            .on_submit(move |q| {
                if q.trim().is_empty() {
                    return;
                }
                if let Some(e) = found(st.entries.get_untracked(), q).into_iter().next() {
                    copy(st, Some(&e.id), e.password.clone(), &t!("Пароль «{title}»", title = e.title), true);
                }
            });
        if filled.get() {
            f = f.suffix_icon(ic::CLOSE).on_suffix_click(move || {
                st.query.set(String::new());
                st.search_focus.update(|n| *n += 1);
            });
        }
        vec![Box::new(f.class("field search"))]
    }))
}

/// Найденное: сначала совпавшие по названию, среди равных — чаще используемые.
fn found(v: Vec<Entry>, q: &str) -> Vec<Entry> {
    let ql = q.trim().to_lowercase();
    let mut v: Vec<Entry> = v.into_iter().filter(|e| e.matches(q)).collect();
    v.sort_by_key(|e| {
        let t = e.title.to_lowercase();
        (if t.starts_with(&ql) { 0 } else if t.contains(&ql) { 1 } else { 2 }, std::cmp::Reverse(e.uses), t)
    });
    v
}

/// Часто используемые: по числу копирований, затем по свежести.
fn frequent(v: &[Entry]) -> Vec<Entry> {
    let mut f: Vec<Entry> = v.iter().filter(|e| e.use_count() > 0).cloned().collect();
    f.sort_by_key(|e| std::cmp::Reverse((e.use_count(), e.used)));
    f
}

/// Фильтры и группы — одной лентой с переносом.
fn filters(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let cur = st.filter.get();
        let all = st.entries.get();
        if all.is_empty() {
            return vec![];
        }
        let favs = all.iter().filter(|e| e.favorite).count();
        let chip = |f: Filter, glyph: &str, label: String, n: Option<usize>| -> W {
            let on = cur == f;
            let mut row = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center);
            if !glyph.is_empty() {
                row = row.child(Icon::new(glyph).class("seg-icon"));
            }
            row = row.child(Text::new(label).max_lines(1).class("seg-text"));
            if let Some(n) = n {
                row = row.child(Text::new(n.to_string()).class("seg-count"));
            }
            Box::new(
                GestureDetector::new()
                    .on_click(move || {
                        touch();
                        st.group_edit.set(None);
                        // Повторный щелчок снимает фильтр.
                        let next = if st.filter.get_untracked() == f { Filter::All } else { f.clone() };
                        st.query.set(String::new());
                        st.search_focus.update(|n| *n += 1);
                        st.filter.set(next);
                    })
                    .child(DecoratedBox::new().child(row).class(if on { "segbtn segbtn-on" } else { "segbtn" })),
            )
        };
        let mut row = Flex::row()
            .gap(6.0)
            .wrap()
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(chip(Filter::All, "", t!("Все").into(), Some(all.len())))
            .child(chip(Filter::Favorites, ic::STAR, t!("Избранные").into(), Some(favs)))
            .child(chip(Filter::Frequent, ic::TREND, t!("Частые").into(), None))
            .child(chip(Filter::Recent, ic::HISTORY, t!("Недавние").into(), None));
        let gs = groups(&all);
        if !gs.is_empty() {
            row = row.child(DecoratedBox::new().class("seg-sep"));
        }
        for (g, n) in gs {
            row = row.child(chip(Filter::Group(g.clone()), ic::FOLDER, g, Some(n)));
        }
        vec![Box::new(DecoratedBox::new().class("filters").child(row))]
    }))
}

/// Частые и сетка карточек по фильтру или поиску.
pub(super) fn cards(st: St, phone: bool) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let q = st.query.get();
        let f = st.filter.get();
        let sel = st.selected.get();
        let all = st.entries.get();
        // Одинаковые пароли у разных записей — предупреждение на карточке.
        let mut same: HashMap<&str, usize> = HashMap::new();
        for e in all.iter().filter(|e| !e.password.is_empty()) {
            *same.entry(e.password.as_str()).or_default() += 1;
        }
        let grid = |v: &[Entry]| -> W {
            Box::new(
                Grid::new(1)
                    .min_column_width(CARD_W)
                    .gap(12.0)
                    .masonry(true)
                    .children(v.iter().map(|e| card(st, e, sel.as_deref() == Some(e.id.as_str()), same.get(e.password.as_str()).copied().unwrap_or(0) > 1))),
            )
        };
        let searching = !q.trim().is_empty();
        let v: Vec<Entry> = if searching {
            found(all.clone(), &q)
        } else {
            match &f {
                Filter::All => all.clone(),
                Filter::Favorites => all.iter().filter(|e| e.favorite).cloned().collect(),
                Filter::Frequent => frequent(&all).into_iter().take(24).collect(),
                Filter::Recent => {
                    let mut v: Vec<Entry> = all.iter().filter(|e| e.used > 0).cloned().collect();
                    v.sort_by_key(|e| std::cmp::Reverse(e.used));
                    v.truncate(24);
                    v
                }
                Filter::Group(g) => all.iter().filter(|e| &e.group == g).cloned().collect(),
            }
        };
        if v.is_empty() {
            return vec![empty(st, searching, &f)];
        }
        let mut col = Column::new().gap(20.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
        if searching {
            return vec![Box::new(col.child(section(&t!("Найдено"), ic::SEARCH, v.len(), grid(&v))))];
        }
        match &f {
            Filter::All => {
                let freq: Vec<Entry> = frequent(&all).into_iter().filter(|e| !e.password.is_empty()).take(if phone { FREQUENT / 2 } else { FREQUENT }).collect();
                if !freq.is_empty() {
                    let mut tiles = Flex::row().gap(8.0).wrap();
                    for e in &freq {
                        tiles = tiles.child(tile(st, e));
                    }
                    col = col.child(Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(section_head(&t!("Часто используемые — щелчок копирует пароль"), ic::TREND, None)).child(tiles));
                }
                // Одна сетка без разрывов: избранные, затем по группам, затем без группы.
                let mut v = v;
                v.sort_by_key(|e| (!e.favorite, e.group.is_empty(), e.group.to_lowercase(), e.title.to_lowercase()));
                col = col.child(grid(&v));
            }
            Filter::Group(g) => {
                col = col.child(group_head(st, g)).child(grid(&v));
            }
            _ => col = col.child(grid(&v)),
        }
        vec![Box::new(col)]
    }))
}

fn empty(st: St, searching: bool, f: &Filter) -> W {
    let (glyph, text) = match f {
        _ if searching => (ic::SEARCH, t!("Ничего не найдено")),
        Filter::Favorites => (ic::STAR_OFF, t!("Отметьте записи звёздочкой")),
        Filter::Recent | Filter::Frequent => (ic::COPY, t!("Здесь появятся скопированные")),
        _ => (ic::KEY, t!("Пока ни одного пароля")),
    };
    let mut col = Column::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(glyph).class("empty-icon")).child(Text::new(text).class("empty-title"));
    if !searching && *f == Filter::All {
        col = col.child(Text::new(t!("Добавьте первый — пароль сгенерируется сам")).class("muted")).child(button(ic::ADD, &t!("Добавить пароль"), "btn-primary", move || start_new(st)));
    }
    Box::new(col.class("empty"))
}

fn section_head(title: &str, glyph: &str, n: Option<usize>) -> W {
    let mut row = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(glyph).class("sec-icon")).child(Text::new(title.to_string()).max_lines(1).elide(Elide::End).class("sec-title"));
    if let Some(n) = n {
        row = row.child(Text::new(n.to_string()).class("sec-count"));
    }
    Box::new(row)
}

fn section(title: &str, glyph: &str, n: usize, grid: W) -> W {
    Box::new(Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(section_head(title, glyph, Some(n))).child(grid))
}

/// Открытая группа: переименовать или распустить (записи остаются).
fn group_head(st: St, g: &str) -> W {
    if let Some(name) = st.group_edit.get() {
        let (from, from2) = (g.to_string(), g.to_string());
        let text = use_signal(name.clone());
        return Box::new(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("group-edit").child(
                        TextField::with_text(name)
                            .placeholder(t!("Название группы"))
                            .prefix_icon(ic::FOLDER)
                            .autofocus(true)
                            .on_change(move |t| {
                                touch();
                                text.set(t.to_string())
                            })
                            .on_submit(move |t| {
                                if !t.trim().is_empty() {
                                    rename_group(st, &from, t)
                                }
                            })
                            .class("field field-s"),
                    ),
                )
                .child(button(ic::CHECK, &t!("Сохранить"), "btn-primary btn-small", move || {
                    let t = text.get_untracked();
                    if !t.trim().is_empty() {
                        rename_group(st, &from2, &t)
                    }
                }))
                .child(button("", &t!("Отмена"), "btn-flat btn-small", move || st.group_edit.set(None))),
        );
    }
    let (g1, g2) = (g.to_string(), g.to_string());
    Box::new(
        Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(section_head(g, ic::FOLDER, None))
            .child(button(ic::EDIT, &t!("Переименовать"), "btn-flat btn-small", move || st.group_edit.set(Some(g1.clone()))))
            .child(button(ic::CLOSE, &t!("Распустить группу"), "btn-flat btn-small", move || rename_group(st, &g2, ""))),
    )
}

/// Плитка частого пароля: щелчок копирует пароль.
fn tile(st: St, e: &Entry) -> W {
    let (id, pass) = (e.id.clone(), e.password.clone());
    Box::new(
        GestureDetector::new().on_click(move || copy(st, Some(&id), pass.clone(), &t!("Пароль"), true)).child(
            DecoratedBox::new().class("tile").child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(avatar(&e.title, "s"))
                    .child(Text::new(e.title.clone()).max_lines(1).elide(Elide::End).class("tile-title"))
                    .child(Icon::new(ic::COPY).class("tile-icon")),
            ),
        ),
    )
}

/// Строка карточки: щелчок копирует значение, справа — свои кнопки.
fn line(st: St, id: &str, glyph: &str, shown: W, value: &str, what: &str, secret: bool, extra: Option<W>) -> W {
    let (id, value, what) = (id.to_string(), value.to_string(), what.to_string());
    let mut row = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(glyph).class("ln-icon")).child(DecoratedBox::new().class("grow-min").child(shown));
    if let Some(x) = extra {
        row = row.child(x);
    }
    row = row.child(Icon::new(ic::COPY).class(if secret { "ln-copy ln-copy-main" } else { "ln-copy" }));
    Box::new(GestureDetector::new().on_click(move || copy(st, Some(&id), value.clone(), &what, secret)).child(DecoratedBox::new().class("ln").child(row)))
}

/// Скрытое значение: точки, а раскрытое — текстом.
fn secret_text(st: St, key: String, value: String, class: &'static str) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let on = is_shown(st, &key);
        vec![Box::new(Text::new(if on { value.clone() } else { "•".repeat(10) }).max_lines(1).elide(Elide::End).class(if on { class } else { "ln-text ln-dots" }))]
    }))
}

fn eye(st: St, key: String) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let k = key.clone();
        vec![icon_btn(if is_shown(st, &key) { ic::HIDE } else { ic::SHOW }, "ibtn-s ibtn-soft", move || toggle_shown(st, &k))]
    }))
}

fn card(st: St, e: &Entry, on: bool, reused: bool) -> W {
    let id = e.id.clone();
    let plain = |s: &str| -> W { Box::new(Text::new(s.to_string()).max_lines(1).elide(Elide::End).class("ln-text")) };

    // Название, под ним — группа и сайт.
    let host = e.host();
    let mut head = Column::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(e.title.clone()).max_lines(1).elide(Elide::End).class("card-title"));
    if !e.group.is_empty() || !host.is_empty() {
        let mut sub = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center);
        if !e.group.is_empty() {
            sub = sub.child(DecoratedBox::new().class("tag").child(Text::new(e.group.clone()).max_lines(1).elide(Elide::End).class("tag-text")));
        }
        head = head.child(sub.child(DecoratedBox::new().class("grow-min").child(Text::new(host).max_lines(1).elide(Elide::End).class("card-sub"))));
    }
    let (id_f, id_e) = (id.clone(), id.clone());
    let top = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(avatar(&e.title, "c"))
        .child(DecoratedBox::new().class("grow-min").child(head))
        .child(icon_btn(if e.favorite { ic::STAR } else { ic::STAR_OFF }, if e.favorite { "ibtn-s ibtn-star" } else { "ibtn-s ibtn-soft" }, move || toggle_fav(st, id_f.clone())))
        .child(icon_btn(ic::EDIT, "ibtn-s ibtn-soft", move || start_edit(st, &id_e)));

    let mut lines = Column::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
    if !e.username.is_empty() {
        lines = lines.child(line(st, &id, ic::PERSON, plain(e.username.trim()), &e.username, &t!("Логин"), false, None));
    }
    if !e.password.is_empty() {
        let key = format!("{id}/pw");
        lines = lines.child(line(st, &id, ic::KEY, secret_text(st, key.clone(), e.password.clone(), "ln-text ln-pass"), &e.password, &t!("Пароль"), true, Some(eye(st, key))));
    }
    // Первые свои поля; остальные — в записи.
    const MAX_FIELDS: usize = 3;
    for (i, f) in e.fields.iter().enumerate().take(MAX_FIELDS) {
        let key = format!("{id}/f{i}");
        let name = Text::new(f.name.clone()).max_lines(1).elide(Elide::End).class("ln-name");
        let value = if f.secret { secret_text(st, key.clone(), f.value.clone(), "ln-text ln-pass") } else { plain(&f.value) };
        let shown = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(name).child(DecoratedBox::new().class("grow-min").child(value));
        lines = lines.child(line(st, &id, if f.secret { ic::LOCK } else { ic::LABEL }, Box::new(shown), &f.value, &f.name, f.secret, f.secret.then(|| eye(st, key))));
    }
    if e.fields.len() > MAX_FIELDS {
        lines = lines.child(Text::new(tn!(e.fields.len() - MAX_FIELDS, "ещё {n} поле", "ещё {n} поля", "ещё {n} полей")).class("ln-more"));
    }
    if !e.notes.trim().is_empty() {
        let first = e.notes.trim().lines().next().unwrap_or("").to_string();
        lines = lines.child(
            DecoratedBox::new().class("ln ln-still").child(
                Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(ic::NOTES).class("ln-icon")).child(DecoratedBox::new().class("grow-min").child(Text::new(first).max_lines(1).elide(Elide::End).class("ln-text ln-note"))),
            ),
        );
    }

    let mut foot = Row::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if !e.password.is_empty() {
        foot = foot.child(strength_dot(&e.password));
    }
    if reused {
        foot = foot.child(Text::new(t!("Повторяется")).max_lines(1).class("foot foot-warn"));
    }
    foot = foot.child(DecoratedBox::new().class("grow"));
    if e.use_count() > 0 {
        foot = foot.child(Row::new().gap(3.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(ic::COPY).class("foot-icon")).child(Text::new(e.use_count().to_string()).class("foot")));
    }
    foot = foot.child(Row::new().gap(3.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(ic::EDIT).class("foot-icon")).child(Text::new(when_short(e.modified)).max_lines(1).class("foot")));

    Box::new(
        GestureDetector::new()
            .on_click(move || {
                touch();
                st.confirm_delete.set(false);
                st.draft.set(None);
                // Повторный щелчок по открытой карточке закрывает запись.
                let open = st.selected.get_untracked().as_deref() == Some(id.as_str());
                st.selected.set(if open { None } else { Some(id.clone()) });
            })
            .child(
                DecoratedBox::new()
                    .child(Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(top).child(lines).child(foot))
                    .class(if on { "card card-on" } else { "card" }),
            ),
    )
}

/// Состояние синхронизации.
fn sync_chip(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let peers = st.peers.get();
        let linked = st.linked.get();
        let syncing = st.syncing.get();
        let (glyph, text, cls) = if let Some(p) = peers.iter().find(|p| p.state == PeerState::OtherPassword) {
            (ic::SYNC_PROBLEM, t!("{name}: другой мастер-пароль", name = p.name), "chip chip-warn")
        } else if let Some(p) = peers.iter().find(|p| matches!(p.state, PeerState::Error(_))) {
            (ic::SYNC_PROBLEM, t!("{name}: нет доступа", name = p.name), "chip chip-warn")
        } else if !peers.is_empty() {
            let n: Vec<String> = peers.iter().map(|p| p.name.clone()).collect();
            (if syncing { ic::SYNC } else { kind_icon(peers[0].kind) }, n.join(", "), "chip chip-ok")
        } else if !linked.is_empty() {
            (kind_icon(linked[0].1), linked.iter().map(|l| l.0.clone()).collect::<Vec<_>>().join(", "), "chip")
        } else {
            // Синхронизироваться не с кем — место не занимать.
            return vec![];
        };
        vec![Box::new(
            GestureDetector::new()
                .on_click(move || {
                    touch();
                    sync_now(st, true)
                })
                .child(
                    DecoratedBox::new()
                        .child(Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(glyph).class("chip-icon")).child(Text::new(text).max_lines(1).elide(Elide::End).class("chip-text")))
                        .class(cls),
                ),
        )]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ranks_title_first_and_frequent_by_uses() {
        let mk = |t: &str, u: &str, n: u32| Entry { title: t.into(), username: u.into(), uses: n, ..Entry::new() };
        let v = vec![mk("Почта", "bank@x", 9), mk("My Bank", "", 0), mk("Bank", "", 0)];
        let t: Vec<_> = found(v.clone(), "bank").into_iter().map(|e| e.title).collect();
        assert_eq!(t, ["Bank", "My Bank", "Почта"]);
        assert_eq!(frequent(&v).len(), 1);
    }
}
