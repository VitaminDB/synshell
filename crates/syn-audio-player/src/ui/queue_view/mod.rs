use std::path::PathBuf;

use syngui::input::DragData;
use syngui::prelude::*;

use crate::ai::AiJobState;
use crate::library::{format_time, Track};
use crate::ratings::TrackRating;
use crate::state::{Page, St};
use crate::ui::{center, icon_button_sm, icons, like_button, stars_bar, DRAG_QUEUE_ITEM, DRAG_TRACK, W};

pub fn view(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let queue = st.queue.get();
        let all_tracks = st.tracks.get();
        let ratings = st.ratings.get();
        let current = st.current.get();
        let job = st.ai_job.get();
        let radio = st.radio.get();

        let header = DecoratedBox::new().class("pl-header").child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("pl-hero-icon").child(
                        center(Icon::new(icons::QUEUE_MUSIC).class("pl-hero-glyph")),
                    ),
                )
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new("Очередь сессии").class("pl-title"))
                            .child(
                                Text::new(format!(
                                    "{} треков · перетаскивайте треки для изменения порядка",
                                    queue.len()
                                ))
                                .class("row-sub"),
                            ),
                    ),
                )
                .child(
                    Button::new("Сохранить как плейлист")
                        .icon(icons::PLAYLIST_ADD)
                        .class("btn-small btn-primary")
                        .disabled(queue.is_empty())
                        .on_click(move || save_queue_as_playlist(st)),
                )
                .child(
                    Button::new("Очистить")
                        .icon(icons::DELETE)
                        .class("btn-small")
                        .disabled(queue.is_empty())
                        .on_click(move || {
                            let cur = st.current.get_untracked();
                            st.queue.set(cur.into_iter().collect());
                            st.radio.update(|r| r.ready_queue.clear());
                            st.notify("Очередь очищена");
                        }),
                ),
        );

        let body: W = if queue.is_empty() {
            Box::new(
                DecoratedBox::new().class("empty drop-zone").child(center(
                    Column::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::QUEUE_MUSIC).class("empty-icon"))
                        .child(
                            Text::new("Очередь сессии пуста.\nВключите любой трек, перетащите сюда музыку или запустите ИИ-диджея.")
                                .class("empty-text"),
                        ),
                )),
            )
        } else {
            let mut col = Column::new()
                .gap(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .class("track-list");

            for (idx, path) in queue.iter().enumerate() {
                let track = all_tracks
                    .iter()
                    .find(|t| &t.path == path)
                    .cloned()
                    .unwrap_or_else(|| Track::from_path(path.clone()));
                let active = current.as_ref() == Some(path);
                let rating = ratings.get(path);
                col = col.child(queue_row(st, idx, track, rating, active));
            }

            if let AiJobState::Working {
                stage,
                step,
                total,
                background: true,
            } = job
            {
                let mut gcol = Column::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(icons::AUTO_AWESOME).class("accent-icon"))
                            .child(
                                DecoratedBox::new()
                                    .class("grow")
                                    .child(Text::new(stage).max_lines(1).class("progress-title")),
                            )
                            .child(
                                Text::new(format!(
                                    "запас {}/{}",
                                    radio.ready_queue.len(),
                                    st.settings.get().max_auto_tracks.max(1)
                                ))
                                .class("row-sub"),
                            )
                            .child(
                                Button::new("Стоп")
                                    .icon(icons::STOP)
                                    .class("btn-small btn-danger")
                                    .on_click(move || crate::ai::stop_radio(st)),
                            ),
                    );
                if total > 0 {
                    let ratio = (step as f32 / total as f32).clamp(0.0, 1.0);
                    gcol = gcol.child(ProgressBar::new().value(ratio).class("ai-progress"));
                }
                col = col.child(DecoratedBox::new().class("queue-gen-card").child(gcol));
            }

            Box::new(ScrollView::new().vertical().child(col))
        };

        let drop_zone = DropArea::new()
            .accept_types(vec![DRAG_TRACK.into(), DragData::TYPE_FILE.into()])
            .on_drop(move |data| {
                let path = PathBuf::from(data.payload.trim());
                if path.as_os_str().is_empty() {
                    return;
                }
                if data.drag_type == DragData::TYPE_FILE && !crate::library::is_audio(&path) {
                    st.notify("Можно перетаскивать только аудиофайлы");
                    return;
                }
                st.enqueue_track(path);
                st.notify("Добавлено в очередь сессии");
            })
            .child(DecoratedBox::new().class("grow").child(body));

        vec![Box::new(
            Column::new()
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(header)
                .child(DecoratedBox::new().class("grow").child(drop_zone)),
        )]
    }))
}

fn save_queue_as_playlist(st: St) {
    let items = st.queue.get_untracked();
    if items.is_empty() {
        return;
    }
    let mut list = st.playlists.get_untracked();
    let num = list.len() + 1;
    let pl = crate::playlists::create(&mut list, &format!("Сессия #{num}"));
    for p in items {
        crate::playlists::add_track(&mut list, &pl.id, p);
    }
    st.playlists.set(list);
    st.notify(format!("Сохранено как плейлист «{}»", pl.name));
    st.open_page(Page::Playlist(pl.id));
}

fn queue_row(st: St, index: usize, t: Track, rating: TrackRating, active: bool) -> W {
    let p_play = t.path.clone();
    let p_like = t.path.clone();
    let p_star = t.path.clone();
    let p_pl = t.path.clone();
    let sub = t.subtitle();
    let dur = if t.duration > 0.0 {
        format_time(t.duration)
    } else {
        String::new()
    };

    let mut title_row = Row::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            Text::new(t.title.clone())
                .max_lines(1)
                .class(if active { "row-title active" } else { "row-title" }),
        );
    if t.ai_generated {
        title_row = title_row.child(
            DecoratedBox::new()
                .class("pill-ai")
                .child(Text::new("AI").class("pill-ai-text")),
        );
    }

    let mut info = Column::new()
        .gap(2.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(title_row);
    if !sub.is_empty() {
        info = info.child(Text::new(sub).max_lines(1).class("row-sub"));
    }

    let drag_item = Draggable::new(DRAG_QUEUE_ITEM, index.to_string())
        .threshold(6.0)
        .label(t.display_label())
        .on_click(move || crate::player::play_path(st, p_play.clone()))
        .child(
            DecoratedBox::new().class("grow-clip").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::DRAG_INDICATOR).class("drag-handle"))
                    .child(if active {
                        Box::new(Icon::new(icons::GRAPHIC_EQ).class("row-icon active")) as W
                    } else {
                        Box::new(Text::new(format!("{}", index + 1)).class("pl-idx")) as W
                    })
                    .child(DecoratedBox::new().class("grow-clip").child(info)),
            ),
        );

    let row = DecoratedBox::new()
        .class(if active { "track-row active" } else { "track-row" })
        .child(
            Row::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(DecoratedBox::new().class("grow-clip").child(drag_item))
                .child(like_button(st, p_like, rating.liked))
                .child(stars_bar(st, p_star, rating.stars))
                .child(icon_button_sm(icons::PLAYLIST_ADD, "В плейлист", move || {
                    st.playlist_picker_track.set(Some(p_pl.clone()));
                }))
                .child(Text::new(dur).class("row-dur"))
                .child(icon_button_sm(icons::CLOSE, "Убрать из очереди", move || {
                    st.queue.update(|q| {
                        if index < q.len() {
                            let removed = q.remove(index);
                            st.radio.update(|r| r.ready_queue.retain(|p| p != &removed));
                        }
                    });
                })),
        );

    Box::new(
        DropArea::new()
            .accept_types(vec![DRAG_QUEUE_ITEM.into(), DRAG_TRACK.into(), DragData::TYPE_FILE.into()])
            .on_drop(move |data| {
                if data.drag_type == DRAG_QUEUE_ITEM {
                    if let Ok(from) = data.payload.parse::<usize>() {
                        st.queue.update(|q| {
                            if from < q.len() && index < q.len() && from != index {
                                let item = q.remove(from);
                                q.insert(index, item);
                            }
                        });
                    }
                } else {
                    let path = PathBuf::from(data.payload.trim());
                    if !path.as_os_str().is_empty() {
                        st.enqueue_track(path);
                    }
                }
            })
            .child(row),
    )
}
