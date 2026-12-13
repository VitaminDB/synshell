use std::path::PathBuf;

use syngui::input::DragData;
use syngui::prelude::*;

use crate::library::{format_time, Track};
use crate::ratings::TrackRating;
use crate::state::{Page, St};
use crate::ui::{center, icon_button_sm, icons, like_button, stars_bar, DRAG_PLAYLIST_ITEM, DRAG_TRACK, W};

pub fn view(st: St, playlist_id: String) -> W {
    let pid = playlist_id.clone();
    Box::new(Reactive::new(move || -> Vec<W> {
        let pls = st.playlists.get();
        let Some(pl) = pls.iter().find(|p| p.id == pid).cloned() else {
            return vec![Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Text::new("Плейлист не найден").class("empty-text"),
                )),
            )];
        };

        let all_tracks = st.tracks.get();
        let ratings = st.ratings.get();
        let current = st.current.get();
        let editing = st.editing_playlist_id.get().as_deref() == Some(pl.id.as_str());

        let header = playlist_header(st, &pl, editing);
        let id_drop_box = pl.id.clone();
        let name_drop_box = pl.name.clone();

        let body: W = if pl.tracks.is_empty() {
            Box::new(
                DecoratedBox::new().class("empty drop-zone").child(center(
                    Column::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::QUEUE_MUSIC).class("empty-icon"))
                        .child(
                            Text::new("Плейлист пуст.\nПеретащите сюда треки из библиотеки или аудиофайлы с диска.")
                                .class("empty-text"),
                        ),
                )),
            )
        } else {
            let queue = pl.tracks.clone();
            let mut col = Column::new()
                .gap(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .class("track-list");

            for (idx, path) in pl.tracks.iter().enumerate() {
                let track = all_tracks
                    .iter()
                    .find(|t| &t.path == path)
                    .cloned()
                    .unwrap_or_else(|| Track::from_path(path.clone()));
                let active = current.as_ref() == Some(path);
                let rating = ratings.get(path);
                col = col.child(playlist_row(st, pl.id.clone(), idx, track, rating, active, queue.clone()));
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
                let mut list = st.playlists.get_untracked();
                if crate::playlists::add_track(&mut list, &id_drop_box, path) {
                    st.playlists.set(list);
                    st.notify(format!("Добавлено в «{name_drop_box}»"));
                }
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

fn playlist_header(st: St, pl: &crate::playlists::Playlist, editing: bool) -> W {
    let play_tracks = pl.tracks.clone();
    let id_edit = pl.id.clone();
    let name_edit = pl.name.clone();
    let id_save = pl.id.clone();
    let id_del = pl.id.clone();

    let title_widget: W = if editing {
        let text = st.playlist_rename_text.get_untracked();
        let id_sub = pl.id.clone();
        Box::new(
            Row::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    TextField::with_text(text)
                        .width(240.0)
                        .autofocus(true)
                        .on_change(move |s| st.playlist_rename_text.set(s.to_string()))
                        .on_submit(move |s| finish_rename(st, &id_sub, s))
                        .on_escape(move || st.editing_playlist_id.set(None)),
                )
                .child(icon_button_sm(icons::CHECK, "Сохранить", move || {
                    let s = st.playlist_rename_text.get_untracked();
                    finish_rename(st, &id_save, &s);
                })),
        )
    } else {
        Box::new(
            Column::new()
                .gap(2.0)
                .child(Text::new(pl.name.clone()).class("pl-title"))
                .child(Text::new(format!("{} треков · перетаскивайте строки для смены порядка", pl.tracks.len())).class("row-sub")),
        )
    };

    Box::new(
        DecoratedBox::new().class("pl-header").child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("pl-hero-icon").child(
                        center(Icon::new(icons::QUEUE_MUSIC).class("pl-hero-glyph")),
                    ),
                )
                .child(DecoratedBox::new().class("grow").child(title_widget))
                .child(
                    Button::new("Играть")
                        .icon(icons::PLAY)
                        .class("btn-primary")
                        .disabled(play_tracks.is_empty())
                        .on_click(move || {
                            if let Some(first) = play_tracks.first().cloned() {
                                crate::player::play_with_queue(st, play_tracks.clone(), first);
                            }
                        }),
                )
                .child(icon_button_sm(icons::EDIT, "Переименовать", move || {
                    st.playlist_rename_text.set(name_edit.clone());
                    st.editing_playlist_id.set(Some(id_edit.clone()));
                }))
                .child(icon_button_sm(icons::DELETE, "Удалить плейлист", move || {
                    let mut list = st.playlists.get_untracked();
                    crate::playlists::delete(&mut list, &id_del);
                    st.playlists.set(list);
                    st.open_page(Page::Library);
                })),
        ),
    )
}

fn finish_rename(st: St, id: &str, name: &str) {
    let mut list = st.playlists.get_untracked();
    crate::playlists::rename(&mut list, id, name);
    st.playlists.set(list);
    st.editing_playlist_id.set(None);
}

fn playlist_row(
    st: St,
    playlist_id: String,
    index: usize,
    t: Track,
    rating: TrackRating,
    active: bool,
    queue: Vec<PathBuf>,
) -> W {
    let p_play = t.path.clone();
    let p_like = t.path.clone();
    let p_star = t.path.clone();
    let id_rm = playlist_id.clone();
    let id_drop = playlist_id.clone();
    let sub = t.subtitle();
    let dur = if t.duration > 0.0 {
        format_time(t.duration)
    } else {
        String::new()
    };

    let mut info = Column::new()
        .gap(2.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Text::new(t.title.clone())
                .max_lines(1)
                .class(if active { "row-title active" } else { "row-title" }),
        );
    if !sub.is_empty() {
        info = info.child(Text::new(sub).max_lines(1).class("row-sub"));
    }

    let drag_item = Draggable::new(DRAG_PLAYLIST_ITEM, index.to_string())
        .threshold(6.0)
        .label(t.display_label())
        .on_click(move || crate::player::play_with_queue(st, queue.clone(), p_play.clone()))
        .child(
            DecoratedBox::new().class("grow").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::DRAG_INDICATOR).class("drag-handle"))
                    .child(Text::new(format!("{}", index + 1)).class("pl-idx"))
                    .child(DecoratedBox::new().class("grow").child(info)),
            ),
        );

    let row = DecoratedBox::new()
        .class(if active { "track-row active" } else { "track-row" })
        .child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(DecoratedBox::new().class("grow").child(drag_item))
                .child(like_button(st, p_like, rating.liked))
                .child(stars_bar(st, p_star, rating.stars))
                .child(Text::new(dur).class("row-dur"))
                .child(icon_button_sm(icons::CLOSE, "Убрать из плейлиста", move || {
                    let mut list = st.playlists.get_untracked();
                    crate::playlists::remove_track(&mut list, &id_rm, index);
                    st.playlists.set(list);
                })),
        );

    Box::new(
        DropArea::new()
            .accept_types(vec![DRAG_PLAYLIST_ITEM.into(), DRAG_TRACK.into(), DragData::TYPE_FILE.into()])
            .on_drop(move |data| {
                if data.drag_type == DRAG_PLAYLIST_ITEM {
                    if let Ok(from) = data.payload.parse::<usize>() {
                        let mut list = st.playlists.get_untracked();
                        if crate::playlists::reorder_track(&mut list, &id_drop, from, index) {
                            st.playlists.set(list);
                        }
                    }
                } else {
                    let path = PathBuf::from(data.payload.trim());
                    if !path.as_os_str().is_empty() {
                        let mut list = st.playlists.get_untracked();
                        if crate::playlists::add_track(&mut list, &id_drop, path) {
                            st.playlists.set(list);
                        }
                    }
                }
            })
            .child(row),
    )
}
