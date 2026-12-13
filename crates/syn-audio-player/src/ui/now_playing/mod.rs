use syngui::prelude::*;
use syngui::widgets::*;

use crate::library::format_time;
use crate::state::{Repeat, St};
use crate::ui::{center, cover_box, icon_button, icons, like_button, stars_bar, W};

pub fn view(st: St) -> W {
    let header = DecoratedBox::new().class("topbar").child(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(icon_button(icons::BACK, "Назад", move || {
                st.page.set(st.prev_page.get_untracked());
            }))
            .child(crate::chrome::drag(
                center(Text::new("Сейчас играет").class("now-title")),
            ))
            .child(crate::chrome::fullscreen_button(st))
            .child(crate::chrome::controls(st)),
    );

    let body = Reactive::new(move || -> Vec<W> {
        let cur = st.current_track();
        let cover = st.cover.get();
        let pos = st.pos.get();
        let dur = st.dur.get();
        let paused = st.paused.get();
        let opening = st.opening.get();
        let rep = st.repeat.get();
        let shuf = st.shuffle.get();

        let (title, sub, meta, path) = match cur {
            Some(t) => (t.title.clone(), t.subtitle(), t.meta.clone(), Some(t.path.clone())),
            None => ("Ничего не играет".into(), String::new(), None, None),
        };

        let key = path
            .as_ref()
            .map(|p| format!("sap-np:{}", p.display()))
            .unwrap_or_default();
        let mut left = Column::new()
            .gap(16.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new()
                    .class("big-cover-box")
                    .child(cover_box(key, cover, "big-cover", "big-cover-icon", Some(1.0))),
            )
            .child(
                Column::new()
                    .gap(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(title).max_lines(2).class("big-title"))
                    .child(Text::new(sub).max_lines(1).class("big-sub")),
            )
            .child(
                DecoratedBox::new().class("np-seek").child(
                    Column::new()
                        .gap(4.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(
                            Slider::new()
                                .range(0.0, dur.max(1.0) as f32)
                                .value(pos.min(dur.max(1.0)) as f32)
                                .disabled(dur <= 0.0)
                                .on_change(move |v| crate::player::seek_drag(st, v as f64)),
                        )
                        .child(
                            Row::new()
                                .child(Text::new(format_time(pos)).class("time"))
                                .child(DecoratedBox::new().class("grow"))
                                .child(Text::new(format_time(dur)).class("time")),
                        ),
                ),
            )
            .child(
                Row::new()
                    .gap(14.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(ctl(icons::SHUFFLE, "Случайно", if shuf { "ctl-icon active" } else { "ctl-icon dim" }, move || {
                        st.shuffle.set(!st.shuffle.get_untracked());
                    }))
                    .child(ctl(icons::PREV, "Предыдущий", "ctl-icon", move || {
                        crate::player::step(st, -1, false);
                    }))
                    .child(
                        GestureDetector::new()
                            .on_click(move || crate::player::toggle_pause(st))
                            .child(
                                DecoratedBox::new().class("ctl-main").child(
                                    center(
                                        Icon::new(if paused || opening { icons::PLAY } else { icons::PAUSE })
                                            .class("ctl-main-icon"),
                                    ),
                                ),
                            ),
                    )
                    .child(ctl(icons::NEXT, "Следующий", "ctl-icon", move || {
                        crate::player::step(st, 1, false);
                    }))
                    .child(ctl(
                        if rep == Repeat::One { icons::REPEAT_ONE } else { icons::REPEAT },
                        "Повтор",
                        if rep == Repeat::Off { "ctl-icon dim" } else { "ctl-icon active" },
                        move || {
                            st.repeat.update(|r| {
                                *r = match *r {
                                    Repeat::Off => Repeat::All,
                                    Repeat::All => Repeat::One,
                                    Repeat::One => Repeat::Off,
                                }
                            });
                        },
                    )),
            );

        if let Some(p) = path.clone() {
            let r = st.rating_of(&p);
            let p_like = p.clone();
            let p_star = p.clone();
            let p_rec = p.clone();
            let p_sim = p.clone();
            let p_pl = p.clone();
            left = left
                .child(
                    Row::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(like_button(st, p_like, r.liked))
                        .child(stars_bar(st, p_star, r.stars)),
                )
                .child(
                    Flex::row()
                        .wrap()
                        .gap(8.0)
                        .row_gap(8.0)
                        .child(
                            Button::new("Жанр и голос")
                                .icon(icons::PSYCHOLOGY)
                                .class("btn-small")
                                .on_click(move || crate::ai::generate::quick_recognize_track(st, p_rec.clone())),
                        )
                        .child(
                            Button::new("Похожий (ИИ)")
                                .icon(icons::AUTO_AWESOME)
                                .class("btn-small btn-primary")
                                .on_click(move || crate::ai::generate::quick_similar_track(st, p_sim.clone())),
                        )
                        .child(
                            Button::new("В плейлист")
                                .icon(icons::PLAYLIST_ADD)
                                .class("btn-small")
                                .on_click(move || st.playlist_picker_track.set(Some(p_pl.clone()))),
                        ),
                );
        }

        let right_panel = meta_and_lyrics_panel(meta);

        vec![Box::new(
            Row::new()
                .gap(24.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .class("np-grid")
                .child(DecoratedBox::new().class("np-left").child(center(left)))
                .child(DecoratedBox::new().class("grow np-right").child(right_panel)),
        )]
    });

    Box::new(
        Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(header)
            .child(DecoratedBox::new().class("grow").child(body)),
    )
}

fn meta_and_lyrics_panel(meta: Option<crate::library::TrackMeta>) -> W {
    let Some(m) = meta else {
        return Box::new(
            DecoratedBox::new().class("np-card").child(center(
                Column::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::DESCRIPTION).class("empty-icon"))
                    .child(
                        Text::new("Для этого трека нет сохранённого текста или ИИ-метаданных.\nНажмите «Узнать жанр», чтобы проанализировать его с помощью нейросети.")
                            .class("empty-text"),
                    ),
            )),
        );
    };

    let mut pills = Flex::row().wrap().gap(6.0).row_gap(6.0);
    if !m.genre.is_empty() {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(format!("Жанр: {}", m.genre)).class("meta-pill-text")),
        );
    }
    if let Some(bpm) = m.bpm {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(format!("{bpm} BPM")).class("meta-pill-text")),
        );
    }
    if !m.key.is_empty() {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(format!("Тональность: {}", m.key)).class("meta-pill-text")),
        );
    }
    if !m.mood.is_empty() {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(m.mood.clone()).class("meta-pill-text")),
        );
    }
    if !m.vocals.is_empty() {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(format!("Вокал: {}", m.vocals)).class("meta-pill-text")),
        );
    }
    if !m.model.is_empty() {
        pills = pills.child(
            DecoratedBox::new()
                .class("meta-pill")
                .child(Text::new(format!("Модель: {}", m.model)).class("meta-pill-text")),
        );
    }

    let mut col = Column::new()
        .gap(12.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(Text::new("Метаданные, голос и текст песни").class("card-title"))
        .child(pills);

    if !m.voice_description.is_empty() {
        col = col.child(
            DecoratedBox::new().class("voice-box").child(
                Column::new()
                    .gap(4.0)
                    .child(
                        Row::new()
                            .gap(6.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(icons::MIC).class("voice-icon"))
                            .child(Text::new("ОПИСАНИЕ ГОЛОСА").class("section-title")),
                    )
                    .child(Text::new(m.voice_description).class("chat-text")),
            ),
        );
    }

    if !m.production.is_empty() {
        col = col.child(
            DecoratedBox::new().class("lyrics-snippet").child(
                Column::new()
                    .gap(4.0)
                    .child(Text::new("ПРОДАКШН И СВЕДЕНИЕ").class("section-title"))
                    .child(Text::new(m.production).class("note")),
            ),
        );
    }

    if !m.style.is_empty() {
        col = col.child(
            DecoratedBox::new().class("lyrics-snippet").child(
                Column::new()
                    .gap(4.0)
                    .child(Text::new("Теги стиля").class("section-title"))
                    .child(Text::new(m.style).class("note")),
            ),
        );
    }

    if !m.lyrics.trim().is_empty() {
        col = col.child(Text::new(m.lyrics).class("lyrics-full"));
    }

    Box::new(
        DecoratedBox::new()
            .class("np-card")
            .child(ScrollView::new().vertical().child(col)),
    )
}

fn ctl(glyph: &str, tip: &str, icon_class: &str, on_click: impl Fn() + Send + Sync + 'static) -> W {
    let btn = GestureDetector::new().on_click(on_click).child(
        DecoratedBox::new()
            .class("ctl")
            .child(center(Icon::new(glyph).class(icon_class))),
    );
    Box::new(Tooltip::new(btn, tip))
}
