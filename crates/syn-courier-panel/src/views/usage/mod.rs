use syngui::prelude::*;
use syngui::GestureDetector;

use crate::state::{St, UsageBucket};
use crate::{boxed, ic, W};

pub fn view(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let usage = st.usage.get();
        let state = st.state.get();
        let models = st.models.get();
        let def_picker = st.default_picker.get();

        let mut col = Column::new().gap(10.0);
        col = col.child(
            DecoratedBox::new().class("card head").child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        Column::new()
                            .gap(2.0)
                            .class("grow")
                            .child(Text::new("Лимиты и модели").class("title"))
                            .child(Text::new("AGY · Claude Code · Synaptixd").class("muted small")),
                    )
                    .child(
                        Button::new("Обновить")
                            .icon(ic::REFRESH)
                            .class("btn primary small-pill")
                            .on_click(move || {
                                st.refresh_usage(true);
                                st.refresh_models();
                            }),
                    ),
            ),
        );

        let Some(u) = usage else {
            col = col.child(
                DecoratedBox::new()
                    .class("card")
                    .child(Text::new("Загружаю данные usage…").class("muted small pad")),
            );
            return vec![boxed(col)];
        };

        let def_agy = state
            .as_ref()
            .map(|s| s.defaults.agy.model.clone())
            .unwrap_or_default();
        let def_claude = state
            .as_ref()
            .map(|s| s.defaults.claude.model.clone())
            .unwrap_or_default();
        let def_local = state
            .as_ref()
            .map(|s| s.defaults.local.model.clone())
            .unwrap_or_default();

        col = col.child(provider_card(
            st,
            "agy",
            "Antigravity (AGY)",
            "eng-agy",
            &u.agy,
            u.agy_error.as_deref(),
            &def_agy,
            def_picker.as_deref() == Some("agy"),
            models.as_ref(),
        ));

        col = col.child(provider_card(
            st,
            "claude",
            "Claude Code",
            "eng-claude",
            &u.claude,
            u.claude_error.as_deref(),
            &def_claude,
            def_picker.as_deref() == Some("claude"),
            models.as_ref(),
        ));

        col = col.child(local_card(
            st,
            &u.local,
            &def_local,
            def_picker.as_deref() == Some("local"),
            models.as_ref(),
        ));

        vec![boxed(col)]
    }))
}

#[allow(clippy::too_many_arguments)]
fn provider_card(
    st: St,
    engine: &'static str,
    title: &'static str,
    eng_cls: &'static str,
    buckets: &[UsageBucket],
    err: Option<&str>,
    def_model: &str,
    picker_open: bool,
    models: Option<&crate::state::ModelCatalog>,
) -> W {
    let mut col = Column::new().gap(8.0);
    let model_lbl = if def_model.is_empty() {
        "по умолчанию"
    } else {
        def_model
    };
    col = col.child(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new()
                    .class(&format!("badge {eng_cls}"))
                    .child(Text::new(title).class("badge-t")),
            )
            .child(DecoratedBox::new().class("grow"))
            .child(
                GestureDetector::new()
                    .on_click(move || {
                        let cur = st.default_picker.get_untracked();
                        if cur.as_deref() == Some(engine) {
                            st.default_picker.set(None);
                        } else {
                            st.default_picker.set(Some(engine.into()));
                            if st.models.get_untracked().is_none() {
                                st.refresh_models();
                            }
                        }
                    })
                    .child(
                        DecoratedBox::new()
                            .class("model-btn")
                            .child(Text::new(format!("🤖 {model_lbl}")).class("model-tag")),
                    ),
            ),
    );

    if let Some(e) = err {
        col = col.child(Text::new(format!("⚠️ {e}")).class("err small"));
    } else if buckets.is_empty() {
        col = col.child(Text::new("Нет данных лимитов").class("muted small"));
    } else {
        let mut last_group = String::new();
        for b in buckets {
            if b.group != last_group && buckets.iter().any(|x| x.group != buckets[0].group) {
                last_group = b.group.clone();
                col = col.child(Text::new(b.group.clone()).class("muted small"));
            }
            col = col.child(bucket_row(b));
        }
    }

    if picker_open {
        col = col.child(default_model_list(st, engine, def_model, models));
    }

    boxed(DecoratedBox::new().class("card").child(col))
}

fn bucket_row(b: &UsageBucket) -> W {
    let rem = b.remaining_pct.clamp(0.0, 100.0);
    let pct_str = format!("{:.0}% ост. ({:.0}% исп.)", rem, b.used_pct);
    let bar_cls = if rem <= 15.0 {
        "bar-fill crit"
    } else if rem <= 35.0 {
        "bar-fill warn"
    } else {
        "bar-fill"
    };
    let filled = ((rem / 10.0).round() as usize).min(10);
    let mut segments = Row::new().gap(2.0);
    for i in 0..10 {
        segments = segments.child(
            DecoratedBox::new().class(if i < filled {
                format!("bar-seg grow {bar_cls}")
            } else {
                "bar-seg grow bar-empty".into()
            }),
        );
    }
    let mut head = Row::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Text::new(b.label.clone()).class("s-name grow"))
        .child(Text::new(pct_str).class("muted small"));
    if let Some(res) = &b.resets_at {
        let short: String = res.chars().take(16).collect();
        head = head.child(Text::new(short.replace('T', " ")).class("muted small"));
    }
    boxed(Column::new().gap(4.0).child(head).child(segments))
}

fn local_card(
    st: St,
    local: &crate::state::LocalResourceUsage,
    def_model: &str,
    picker_open: bool,
    models: Option<&crate::state::ModelCatalog>,
) -> W {
    let mut col = Column::new().gap(8.0);
    let model_lbl = if def_model.is_empty() {
        "по умолчанию"
    } else {
        def_model
    };
    col = col.child(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new()
                    .class("badge eng-local")
                    .child(Text::new("Локальный (synaptixd)").class("badge-t")),
            )
            .child(DecoratedBox::new().class("grow"))
            .child(
                GestureDetector::new()
                    .on_click(move || {
                        let cur = st.default_picker.get_untracked();
                        if cur.as_deref() == Some("local") {
                            st.default_picker.set(None);
                        } else {
                            st.default_picker.set(Some("local".into()));
                            if st.models.get_untracked().is_none() {
                                st.refresh_models();
                            }
                        }
                    })
                    .child(
                        DecoratedBox::new()
                            .class("model-btn")
                            .child(Text::new(format!("🤖 {model_lbl}")).class("model-tag")),
                    ),
            ),
    );
    if !local.available {
        col = col.child(Text::new("Служба synaptixd не запущена").class("muted small"));
    } else {
        let loaded = if local.loaded_models.is_empty() {
            "нет загруженных".into()
        } else {
            local.loaded_models.join(", ")
        };
        let gb = |b: u64| format!("{:.1} ГБ", b as f64 / (1024.0 * 1024.0 * 1024.0));
        col = col
            .child(Text::new(format!("Загружены: {loaded}")).class("small"))
            .child(
                Text::new(format!(
                    "VRAM: {} · RAM моделей: {} из {}",
                    gb(local.vram_used_bytes),
                    gb(local.ram_used_bytes),
                    gb(local.ram_total_bytes),
                ))
                .class("muted small"),
            );
        if local.kv_sessions > 0 {
            col = col.child(
                Text::new(format!(
                    "KV-кэш: {} сессий · {} / {} токенов",
                    local.kv_sessions, local.kv_tokens, local.kv_capacity
                ))
                .class("muted small"),
            );
        }
    }
    if picker_open {
        col = col.child(default_model_list(st, "local", def_model, models));
    }
    boxed(DecoratedBox::new().class("card").child(col))
}

fn default_model_list(
    st: St,
    engine: &'static str,
    current: &str,
    models: Option<&crate::state::ModelCatalog>,
) -> W {
    let mut col = Column::new().gap(4.0);
    col = col.child(Text::new("Выберите модель по умолчанию:").class("section"));
    match models {
        None => col = col.child(Text::new("Загружаю…").class("muted small")),
        Some(cat) => {
            for m in cat.for_engine(engine) {
                let on = current == m.id;
                let mid = m.id.clone();
                let title = m.title.clone();
                col = col.child(
                    GestureDetector::new()
                        .on_click(move || {
                            st.default_picker.set(None);
                            st.act(
                                "def-model",
                                "defaults/model",
                                serde_json::json!({ "engine": engine, "model": mid }),
                                format!("По умолчанию: {title}"),
                            );
                        })
                        .child(
                            DecoratedBox::new()
                                .class(if on { "s-row on" } else { "s-row" })
                                .child(Text::new(m.title.clone()).class("small")),
                        ),
                );
            }
        }
    }
    boxed(col)
}
