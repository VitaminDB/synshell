use syngui::prelude::*;
use syngui::widgets::*;

use crate::library::format_time;
use crate::state::{Page, Repeat, St};
use crate::ui::{center, cover_box, icon_button_sm, icons, like_button, W};

pub fn view(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let cur = st.current_track();
        let cover = st.cover.get();
        let paused = st.paused.get();
        let opening = st.opening.get();
        let dur = st.dur.get();
        let pos = st.pos.get();
        let rep = st.repeat.get();
        let shuf = st.shuffle.get();

        let (title, sub, track_path, is_ai) = match &cur {
            Some(t) => (t.title.clone(), t.subtitle(), Some(t.path.clone()), t.ai_generated),
            None => ("Ничего не играет".into(), "Выберите трек или запустите ИИ-диджея".into(), None, false),
        };

        let key = track_path
            .as_ref()
            .map(|p| format!("sap:{}", p.display()))
            .unwrap_or_default();
        let left = GestureDetector::new()
            .on_click(move || {
                if st.current.get_untracked().is_some() {
                    st.open_page(Page::NowPlaying);
                }
            })
            .child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(cover_box(key, cover, "bar-cover", "bar-cover-icon", None))
                    .child(
                        DecoratedBox::new().class("grow-clip").child(
                            Column::new()
                                .gap(2.0)
                                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .child(
                                    Row::new()
                                        .gap(6.0)
                                        .cross_axis_alignment(CrossAxisAlignment::Center)
                                        .child(
                                            DecoratedBox::new().class("grow-clip").child(
                                                Text::new(title).max_lines(1).class("bar-title"),
                                            ),
                                        )
                                        .child(if is_ai {
                                            Box::new(
                                                DecoratedBox::new()
                                                    .class("pill-ai")
                                                    .child(Text::new("AI").class("pill-ai-text")),
                                            ) as W
                                        } else {
                                            Box::new(DecoratedBox::new()) as W
                                        }),
                                )
                                .child(Text::new(sub).max_lines(1).class("row-sub")),
                        ),
                    ),
            );

        let transport = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(toggle_ctl(icons::SHUFFLE, "Случайный порядок", shuf, move || {
                st.shuffle.set(!st.shuffle.get_untracked());
            }))
            .child(icon_button_sm(icons::PREV, "Предыдущий", move || {
                crate::player::step(st, -1, false);
            }))
            .child(
                GestureDetector::new()
                    .on_click(move || crate::player::toggle_pause(st))
                    .child(
                        DecoratedBox::new().class("bar-play").child(
                            center(
                                Icon::new(if paused || opening { icons::PLAY } else { icons::PAUSE })
                                    .class("bar-play-icon"),
                            ),
                        ),
                    ),
            )
            .child(icon_button_sm(icons::NEXT, "Следующий", move || {
                crate::player::step(st, 1, false);
            }))
            .child(toggle_ctl(
                if rep == Repeat::One { icons::REPEAT_ONE } else { icons::REPEAT },
                match rep {
                    Repeat::Off => "Повтор выключен",
                    Repeat::All => "Повтор очереди",
                    Repeat::One => "Повтор трека",
                },
                rep != Repeat::Off,
                move || {
                    st.repeat.update(|r| {
                        *r = match *r {
                            Repeat::Off => Repeat::All,
                            Repeat::All => Repeat::One,
                            Repeat::One => Repeat::Off,
                        }
                    });
                },
            ));

        let seek = Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(Text::new(format_time(pos)).class("time"))
            .child(
                DecoratedBox::new().class("grow").child(
                    Slider::new()
                        .range(0.0, dur.max(1.0) as f32)
                        .value(pos.min(dur.max(1.0)) as f32)
                        .disabled(dur <= 0.0)
                        .on_change(move |v| crate::player::seek_drag(st, v as f64)),
                ),
            )
            .child(Text::new(format_time(dur)).class("time"));

        let center = Column::new()
            .gap(2.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(transport)
            .child(DecoratedBox::new().class("bar-seek-wrap").child(seek));

        let mut right = Row::new()
            .gap(4.0)
            .main_axis_alignment(MainAxisAlignment::End)
            .cross_axis_alignment(CrossAxisAlignment::Center);
        if let Some(p) = track_path {
            let liked = st.rating_of(&p).liked;
            let p_like = p.clone();
            let p_sim = p.clone();
            let p_pl = p.clone();
            right = right
                .child(like_button(st, p_like, liked))
                .child(icon_button_sm(icons::QUEUE_MUSIC, "Очередь сессии", move || {
                    st.open_page(Page::Queue);
                }))
                .child(icon_button_sm(icons::AUTO_AWESOME, "Генерировать похожий трек (ИИ)", move || {
                    crate::ai::generate::quick_similar_track(st, p_sim.clone());
                }))
                .child(icon_button_sm(icons::PLAYLIST_ADD, "В плейлист", move || {
                    st.playlist_picker_track.set(Some(p_pl.clone()));
                }))
                .child(icon_button_sm(icons::EXPAND_LESS, "Развернуть плеер и текст песни", move || {
                    st.open_page(Page::NowPlaying);
                }));
        }

        vec![Box::new(
            DecoratedBox::new().class("player-bar").child(
                Row::new()
                    .gap(16.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("bar-left").child(left))
                    .child(DecoratedBox::new().class("grow").child(center))
                    .child(DecoratedBox::new().class("bar-right").child(right)),
            ),
        )]
    }))
}

fn toggle_ctl(
    glyph: &str,
    tip: &str,
    active: bool,
    on_click: impl Fn() + Send + Sync + 'static,
) -> W {
    let btn = GestureDetector::new().on_click(on_click).child(
        DecoratedBox::new().class("ib-sm").child(
            center(Icon::new(glyph).class(if active {
                "ib-sm-icon active"
            } else {
                "ib-sm-icon dim"
            })),
        ),
    );
    Box::new(Tooltip::new(btn, tip))
}
