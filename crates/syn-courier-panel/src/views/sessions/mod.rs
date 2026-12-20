use syngui::prelude::*;
use syngui::GestureDetector;

use crate::state::{EngineFilter, Session, St};
use crate::{boxed, ic, W};

pub fn view(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let state = st.state.get();
        let err = st.error.get();
        let filter = st.filter.get();
        let new_open = st.new_open.get();
        let confirm = st.confirm_delete.get();

        let mut col = Column::new().gap(10.0);
        col = col.child(header(st, state.as_ref(), err.as_deref()));

        if new_open {
            col = col.child(new_session_sheet(st, state.as_ref()));
        }

        if let Some(s) = &state {
            col = col.child(filter_bar(st, s, filter));
            let filtered: Vec<&Session> = s
                .sessions
                .iter()
                .filter(|x| filter.matches(&x.engine))
                .collect();
            let mut list_col = Column::new().gap(6.0);
            if filtered.is_empty() {
                list_col = list_col.child(
                    Text::new("Сессий нет — нажмите «+ Новая»")
                        .class("muted small pad"),
                );
            } else {
                let selected = st.selected.get();
                for sess in filtered.iter().take(40) {
                    let is_sel = selected
                        .as_ref()
                        .is_some_and(|(e, id)| e == &sess.engine && id == &sess.id);
                    let asking = confirm.as_deref() == Some(sess.key().as_str());
                    list_col = list_col.child(session_card(st, sess, is_sel, asking));
                }
            }
            col = col.child(DecoratedBox::new().class("card").child(list_col));
        }

        vec![boxed(col)]
    }))
}

fn header(st: St, state: Option<&crate::state::State>, err: Option<&str>) -> W {
    let busy = state
        .map(|s| s.sessions.iter().filter(|x| x.state == "busy").count())
        .unwrap_or(0);
    let total = state.map(|s| s.sessions.len()).unwrap_or(0);
    let subtitle = match (state, err) {
        (Some(_), _) => format!("Сессий: {total} · активных ходов: {busy}"),
        (None, Some(e)) => e.to_string(),
        (None, None) => "Связываюсь с компьютером…".into(),
    };
    let row = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            DecoratedBox::new()
                .class("brand")
                .child(Icon::new(ic::CHAT).class("brand-ic")),
        )
        .child(
            Column::new()
                .gap(2.0)
                .class("grow")
                .child(Text::new("Курьер").class("title"))
                .child(
                    Text::new(subtitle)
                        .max_lines(1)
                        .elide(Elide::End)
                        .class(if err.is_some() && state.is_none() { "err small" } else { "muted small" }),
                ),
        )
        .child(
            Button::new("Новая")
                .icon(ic::ADD)
                .class("btn primary small-pill")
                .on_click(move || {
                    let next = !st.new_open.get_untracked();
                    st.new_open.set(next);
                    if next && st.models.get_untracked().is_none() {
                        st.refresh_models();
                    }
                }),
        )
        .child(
            Button::new("")
                .icon(ic::REFRESH)
                .class("btn round flat")
                .on_click(move || st.refresh_state()),
        );
    boxed(DecoratedBox::new().class("card head").child(row))
}

fn filter_bar(st: St, s: &crate::state::State, active: EngineFilter) -> W {
    let n_all = s.sessions.len();
    let n_c = s.sessions.iter().filter(|x| x.engine == "claude").count();
    let n_a = s.sessions.iter().filter(|x| x.engine == "agy").count();
    let n_l = s.sessions.iter().filter(|x| x.engine == "local").count();
    let chip = |f: EngineFilter, label: String, extra: &'static str| -> W {
        let cls = if active == f {
            format!("chip on {extra}")
        } else {
            format!("chip {extra}")
        };
        boxed(
            GestureDetector::new()
                .on_click(move || st.filter.set(f))
                .child(DecoratedBox::new().class(&cls).child(Text::new(label).class("chip-t"))),
        )
    };
    boxed(
        Row::new()
            .gap(6.0)
            .child(chip(EngineFilter::All, format!("Все ({n_all})"), ""))
            .child(chip(EngineFilter::Claude, format!("Claude ({n_c})"), "c-claude"))
            .child(chip(EngineFilter::Agy, format!("AGY ({n_a})"), "c-agy"))
            .child(chip(EngineFilter::Local, format!("Local ({n_l})"), "c-local")),
    )
}

fn new_session_sheet(st: St, state: Option<&crate::state::State>) -> W {
    let cur_eng = st.new_engine.get();
    let cur_cwd = st.new_cwd.get();
    let cur_model = st.new_model.get();
    let models = st.models.get();

    let mut col = Column::new().gap(8.0);
    col = col.child(
        Row::new()
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new("Новая сессия").class("section grow"))
            .child(
                Button::new("")
                    .icon(ic::CLOSE)
                    .class("btn round flat small-btn")
                    .on_click(move || st.new_open.set(false)),
            ),
    );

    let mut eng_row = Row::new().gap(6.0);
    for (id, label, cls) in [
        ("claude", "Claude", "c-claude"),
        ("agy", "AGY", "c-agy"),
        ("local", "Local", "c-local"),
    ] {
        let on = cur_eng == id;
        let id_s = id.to_string();
        eng_row = eng_row.child(
            GestureDetector::new()
                .on_click(move || {
                    st.new_engine.set(id_s.clone());
                    st.new_model.set(String::new());
                })
                .child(
                    DecoratedBox::new()
                        .class(if on { format!("chip on {cls}") } else { format!("chip {cls}") })
                        .child(Text::new(label).class("chip-t")),
                ),
        );
    }
    col = col.child(eng_row);

    if let Some(s) = state {
        if !s.projects.is_empty() {
            let mut proj_row = Row::new().gap(6.0);
            for p in s.projects.iter().take(5) {
                let on = cur_cwd == p.path;
                let path = p.path.clone();
                proj_row = proj_row.child(
                    GestureDetector::new()
                        .on_click(move || st.new_cwd.set(path.clone()))
                        .child(
                            DecoratedBox::new()
                                .class(if on { "chip on" } else { "chip" })
                                .child(Text::new(p.name.clone()).class("chip-t")),
                        ),
                );
            }
            col = col.child(proj_row);
        }
    }

    col = col.child(
        TextField::new()
            .text(cur_cwd)
            .placeholder("Рабочая папка (~ или путь)")
            .on_change(move |t| st.new_cwd.set(t.to_string()))
            .class("field"),
    );

    if let Some(cat) = &models {
        let list = cat.for_engine(&cur_eng);
        if !list.is_empty() {
            let mut mcol = Column::new().gap(4.0);
            mcol = mcol.child(Text::new("Модель (опционально)").class("muted small"));
            let mut mrow = Row::new().gap(6.0);
            let def_on = cur_model.is_empty();
            mrow = mrow.child(
                GestureDetector::new()
                    .on_click(move || st.new_model.set(String::new()))
                    .child(
                        DecoratedBox::new()
                            .class(if def_on { "chip on" } else { "chip" })
                            .child(Text::new("По умолчанию").class("chip-t")),
                    ),
            );
            for m in list.iter().take(4) {
                let on = cur_model == m.id;
                let mid = m.id.clone();
                mrow = mrow.child(
                    GestureDetector::new()
                        .on_click(move || st.new_model.set(mid.clone()))
                        .child(
                            DecoratedBox::new()
                                .class(if on { "chip on" } else { "chip" })
                                .child(Text::new(m.title.chars().take(18).collect::<String>()).class("chip-t")),
                        ),
                );
            }
            mcol = mcol.child(mrow);
            col = col.child(mcol);
        }
    }

    col = col.child(
        TextField::new()
            .text(st.new_title.get())
            .placeholder("Название сессии (необязательно)")
            .on_change(move |t| st.new_title.set(t.to_string()))
            .class("field"),
    );

    let busy_create = st.pending.get() == Some("create");
    col = col.child(
        Button::new(if busy_create { "Создаю…" } else { "Создать сессию" })
            .icon(ic::ADD)
            .class("btn primary")
            .on_click(move || st.create_session()),
    );
    boxed(DecoratedBox::new().class("card sheet").child(col))
}

fn session_card(st: St, s: &Session, selected: bool, asking_delete: bool) -> W {
    let (word, dot) = match s.state.as_str() {
        "busy" => ("думает", "dot busy"),
        "live_external" => ("терминал", "dot ext"),
        "error" => ("ошибка", "dot err-dot"),
        _ => ("свободен", "dot ok"),
    };
    let eng_open = s.engine.clone();
    let id_open = s.id.clone();

    let mut meta_row = Row::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            DecoratedBox::new()
                .class(&format!("badge {}", s.engine_class()))
                .child(Text::new(s.engine_label()).class("badge-t")),
        )
        .child(
            Text::new(s.cwd.clone())
                .max_lines(1)
                .elide(Elide::End)
                .class("muted small grow"),
        );
    if !s.model.is_empty() {
        meta_row = meta_row.child(
            Text::new(s.model.chars().take(20).collect::<String>())
                .max_lines(1)
                .class("model-tag"),
        );
    }

    let mut info = Column::new()
        .gap(3.0)
        .class("grow")
        .child(
            Row::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(DecoratedBox::new().class(dot))
                .child(
                    Text::new(s.title.clone())
                        .max_lines(1)
                        .elide(Elide::End)
                        .class("s-name grow"),
                )
                .child(Text::new(word).class("muted small")),
        )
        .child(meta_row);

    if let Some(step) = &s.active_step {
        info = info.child(
            Text::new(format!("⚙️ {step}"))
                .max_lines(1)
                .elide(Elide::End)
                .class("step-t"),
        );
    } else if !s.preview.is_empty() {
        info = info.child(
            Text::new(s.preview.clone())
                .max_lines(1)
                .elide(Elide::End)
                .class("muted small"),
        );
    }

    let mut actions = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if let Some(tid) = s.thread_id {
        actions = actions.child(
            Button::new("")
                .icon(ic::OPEN)
                .class("btn round flat small-btn")
                .on_click(move || st.open_topic(tid)),
        );
    }
    if s.state == "busy" {
        let e = s.engine.clone();
        let i = s.id.clone();
        actions = actions.child(
            Button::new("")
                .icon(ic::STOP)
                .class("btn round danger small-btn")
                .on_click(move || {
                    st.act(
                        "stop",
                        "session/stop",
                        serde_json::json!({ "engine": e, "id": i }),
                        "Остановлено".into(),
                    );
                }),
        );
    }
    if asking_delete {
        let e = s.engine.clone();
        let i = s.id.clone();
        actions = actions.child(
            Button::new("Удалить")
                .class("btn danger small-pill")
                .on_click(move || {
                    st.confirm_delete.set(None);
                    st.act(
                        "del",
                        "session/delete",
                        serde_json::json!({ "engine": e, "id": i }),
                        "Сессия удалена".into(),
                    );
                }),
        );
    } else {
        let k = s.key();
        actions = actions.child(
            Button::new("")
                .icon(ic::DELETE)
                .class("btn round flat small-btn")
                .on_click(move || st.confirm_delete.set(Some(k.clone()))),
        );
    }

    let row = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            GestureDetector::new()
                .on_click(move || st.open_chat(eng_open.clone(), id_open.clone()))
                .child(DecoratedBox::new().class("grow").child(info)),
        )
        .child(actions);

    boxed(
        DecoratedBox::new()
            .class(if selected { "s-row on" } else { "s-row" })
            .child(row),
    )
}
