use syngui::prelude::*;
use syngui::GestureDetector;

use crate::state::{Session, St, Tab};
use crate::{boxed, ic, W};

pub fn view(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let state = st.state.get();
        let selected = st.selected.get();
        let history = st.history.get();
        let picker_open = st.model_picker_open.get();

        let Some((eng, id)) = selected else {
            return vec![boxed(
                DecoratedBox::new().class("card").child(
                    Column::new()
                        .gap(8.0)
                        .child(Text::new("Сессия не выбрана").class("title"))
                        .child(Text::new("Выберите сессию во вкладке «Сессии» или создайте новую.").class("muted small"))
                        .child(
                            Button::new("К сессиям")
                                .class("btn primary")
                                .on_click(move || st.tab.set(Tab::Sessions)),
                        ),
                ),
            )];
        };

        let sess: Option<Session> = state
            .as_ref()
            .and_then(|s| s.sessions.iter().find(|x| x.engine == eng && x.id == id).cloned());

        let mut col = Column::new().gap(10.0);
        col = col.child(chat_header(st, &eng, &id, sess.as_ref()));

        if picker_open {
            col = col.child(model_picker(st, &eng, &id, sess.as_ref().map(|s| s.model.as_str()).unwrap_or("")));
        }

        let mut msgs = Column::new().gap(8.0);
        match &history {
            None => {
                msgs = msgs.child(Text::new("Загружаю историю…").class("muted small pad"));
            }
            Some(h) => {
                if h.messages.is_empty() && !h.busy {
                    msgs = msgs.child(Text::new("Сообщений пока нет — напишите ниже.").class("muted small pad"));
                }
                for m in &h.messages {
                    let cls = if m.role == "user" { "msg in" } else { "msg out" };
                    let mut inner = Column::new().gap(3.0);
                    if let Some(model) = &m.model {
                        if !model.is_empty() {
                            inner = inner.child(Text::new(model.clone()).class("muted small"));
                        }
                    }
                    let txt: String = m.text.chars().take(1500).collect();
                    inner = inner.child(Text::new(txt).class("msg-t"));
                    msgs = msgs.child(DecoratedBox::new().class(cls).child(inner));
                }
                if h.busy {
                    let mut live = Column::new().gap(4.0);
                    let step_lbl = h
                        .active_step
                        .as_deref()
                        .map(|s| format!("⚙️ {s}"))
                        .unwrap_or_else(|| "⏳ Думает…".into());
                    live = live.child(Text::new(step_lbl).class("step-t"));
                    if !h.partial_text.trim().is_empty() {
                        let tail: String = h.partial_text.chars().take(1200).collect();
                        live = live.child(Text::new(tail).class("msg-t"));
                    }
                    msgs = msgs.child(DecoratedBox::new().class("msg out streaming").child(live));
                }
            }
        }
        col = col.child(DecoratedBox::new().class("card").child(msgs));
        vec![boxed(col)]
    }))
}

fn chat_header(st: St, eng: &str, id: &str, sess: Option<&Session>) -> W {
    let title = sess
        .map(|s| s.title.clone())
        .unwrap_or_else(|| id.chars().take(12).collect());
    let model = sess
        .map(|s| if s.model.is_empty() { "default" } else { s.model.as_str() })
        .unwrap_or("default")
        .to_string();
    let busy = sess.is_some_and(|s| s.state == "busy")
        || st.history.get_untracked().is_some_and(|h| h.busy);
    let eng_cls = match eng {
        "claude" => "eng-claude",
        "agy" => "eng-agy",
        _ => "eng-local",
    };
    let eng_lbl = match eng {
        "claude" => "Claude",
        "agy" => "AGY",
        _ => "Local",
    };

    let mut top = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            Button::new("")
                .icon(ic::BACK)
                .class("btn round flat")
                .on_click(move || st.tab.set(Tab::Sessions)),
        )
        .child(
            Column::new()
                .gap(2.0)
                .class("grow")
                .child(
                    Text::new(title)
                        .max_lines(1)
                        .elide(Elide::End)
                        .class("s-name"),
                )
                .child(
                    Row::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            DecoratedBox::new()
                                .class(&format!("badge {eng_cls}"))
                                .child(Text::new(eng_lbl).class("badge-t")),
                        )
                        .child(
                            GestureDetector::new()
                                .on_click(move || {
                                    let next = !st.model_picker_open.get_untracked();
                                    st.model_picker_open.set(next);
                                    if next && st.models.get_untracked().is_none() {
                                        st.refresh_models();
                                    }
                                })
                                .child(
                                    DecoratedBox::new()
                                        .class("model-btn")
                                        .child(Text::new(format!("🤖 {model}")).class("model-tag")),
                                ),
                        ),
                ),
        );

    if let Some(tid) = sess.and_then(|s| s.thread_id) {
        top = top.child(
            Button::new("")
                .icon(ic::OPEN)
                .class("btn round flat")
                .on_click(move || st.open_topic(tid)),
        );
    }
    if busy {
        let e = eng.to_string();
        let i = id.to_string();
        top = top.child(
            Button::new("")
                .icon(ic::STOP)
                .class("btn round danger")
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
    top = top.child(
        Button::new("")
            .icon(ic::REFRESH)
            .class("btn round flat")
            .on_click(move || st.refresh_history()),
    );
    boxed(DecoratedBox::new().class("card head").child(top))
}

fn model_picker(st: St, eng: &str, id: &str, current: &str) -> W {
    let catalog = st.models.get();
    let mut col = Column::new().gap(6.0);
    col = col.child(
        Row::new()
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new("Сменить модель сессии").class("section grow"))
            .child(
                Button::new("")
                    .icon(ic::CLOSE)
                    .class("btn round flat small-btn")
                    .on_click(move || st.model_picker_open.set(false)),
            ),
    );
    match catalog {
        None => {
            col = col.child(Text::new("Загружаю список моделей…").class("muted small"));
        }
        Some(cat) => {
            let list = cat.for_engine(eng);
            for m in list {
                let on = current == m.id;
                let e = eng.to_string();
                let sid = id.to_string();
                let mid = m.id.clone();
                let title = m.title.clone();
                col = col.child(
                    GestureDetector::new()
                        .on_click(move || {
                            st.model_picker_open.set(false);
                            st.act(
                                "model",
                                "session/model",
                                serde_json::json!({ "engine": e, "id": sid, "model": mid }),
                                format!("Модель: {title}"),
                            );
                        })
                        .child(
                            DecoratedBox::new()
                                .class(if on { "s-row on" } else { "s-row" })
                                .child(
                                    Row::new()
                                        .cross_axis_alignment(CrossAxisAlignment::Center)
                                        .child(Text::new(m.title.clone()).class("s-name grow"))
                                        .child(Text::new(m.id.clone()).class("muted small")),
                                ),
                        ),
                );
            }
        }
    }
    boxed(DecoratedBox::new().class("card sheet").child(col))
}

pub fn composer(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        if st.tab.get() != Tab::Chat {
            return vec![];
        }
        let _ = st.field_gen.get();
        let field = TextField::new()
            .text(st.draft.get_untracked())
            .placeholder("Написать в сессию…")
            .on_change(move |t| st.draft.set(t.to_string()))
            .on_submit(move |_| st.send_chat())
            .class("field grow");
        vec![boxed(
            DecoratedBox::new().class("composer").child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("grow").child(field))
                    .child(
                        Button::new("")
                            .icon(ic::SEND)
                            .class("btn round primary send")
                            .on_click(move || st.send_chat()),
                    ),
            ),
        )]
    }))
}
