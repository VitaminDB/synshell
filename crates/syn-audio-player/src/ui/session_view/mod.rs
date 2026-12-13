use std::path::PathBuf;

use syngui::prelude::*;

use crate::ai::{AiJobState, ReferenceMode};
use crate::library::{format_time, Track};
use crate::ratings::TrackRating;
use crate::sessions::AiSession;
use crate::state::{Page, St};
use crate::ui::{center, icon_button_sm, icons, like_button, stars_bar, DRAG_TRACK, W};

pub fn view(st: St, session_id: String) -> W {
    let sid = session_id.clone();
    Box::new(Reactive::new(move || -> Vec<W> {
        let sessions = st.sessions.get();
        let Some(sess) = sessions.iter().find(|s| s.id == sid).cloned() else {
            return vec![Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Text::new("ИИ-сессия не найдена").class("empty-text"),
                )),
            )];
        };

        let all_tracks = st.tracks.get();
        let ratings = st.ratings.get();
        let current = st.current.get();
        let radio = st.radio.get();
        let job = st.ai_job.get();
        let editing = st.editing_session_id.get().as_deref() == Some(sess.id.as_str());
        let is_live = radio.active && radio.session_id.as_deref() == Some(sess.id.as_str());

        let header = session_header(st, &sess, editing, is_live);

        let mut list_col = Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .class("track-list");

        if is_live {
            if let AiJobState::Working {
                stage, step, total, ..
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
                                    .class("grow-clip")
                                    .child(Text::new(stage).max_lines(1).class("progress-title")),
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
                list_col = list_col.child(DecoratedBox::new().class("queue-gen-card").child(gcol));
            }
        }

        let body: W = if sess.tracks.is_empty() && !is_live {
            Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Column::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::AUTO_AWESOME).class("empty-icon"))
                        .child(
                            Text::new("В этой сессии пока нет треков.\nНажмите «Продолжить сессию», чтобы сгенерировать ещё.")
                                .class("empty-text"),
                        ),
                )),
            )
        } else {
            let queue = sess.tracks.clone();
            for (idx, path) in sess.tracks.iter().enumerate() {
                let track = all_tracks
                    .iter()
                    .find(|t| &t.path == path)
                    .cloned()
                    .unwrap_or_else(|| Track::from_path(path.clone()));
                let active = current.as_ref() == Some(path);
                let rating = ratings.get(path);
                list_col = list_col.child(session_row(
                    st,
                    sess.id.clone(),
                    idx,
                    track,
                    rating,
                    active,
                    queue.clone(),
                ));
            }
            Box::new(ScrollView::new().vertical().child(list_col))
        };

        vec![Box::new(
            Column::new()
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(header)
                .child(DecoratedBox::new().class("grow").child(body)),
        )]
    }))
}

fn session_header(st: St, sess: &AiSession, editing: bool, is_live: bool) -> W {
    let play_tracks = sess.tracks.clone();
    let new_pl_tracks = sess.tracks.clone();
    let new_pl_name = sess.name.clone();
    let batch_tracks = sess.tracks.clone();
    let batch_label = format!("Сессия «{}» ({} трек.)", sess.name, sess.tracks.len());
    let sess_resume = sess.clone();
    let id_edit = sess.id.clone();
    let name_edit = sess.name.clone();
    let id_save = sess.id.clone();
    let id_del = sess.id.clone();

    let mut meta_parts = vec![format!("{} трек.", sess.tracks.len())];
    if !sess.genre.trim().is_empty() {
        meta_parts.push(sess.genre.trim().to_string());
    }
    meta_parts.push(if sess.instrumental {
        "инструментал".into()
    } else {
        "с вокалом".into()
    });
    match sess.ref_mode {
        ReferenceMode::StyleOnly => {}
        ReferenceMode::InspiredByLyrics => meta_parts.push("по мотивам текста".into()),
        ReferenceMode::Remix => meta_parts.push("ремикс".into()),
    }
    if is_live {
        meta_parts.push("ИИ-радио активно".into());
    }

    let title_widget: W = if editing {
        let text = st.session_rename_text.get_untracked();
        let id_sub = sess.id.clone();
        Box::new(
            Row::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    TextField::with_text(text)
                        .width(260.0)
                        .autofocus(true)
                        .on_change(move |s| st.session_rename_text.set(s.to_string()))
                        .on_submit(move |s| finish_rename(st, &id_sub, s))
                        .on_escape(move || st.editing_session_id.set(None)),
                )
                .child(icon_button_sm(icons::CHECK, "Сохранить", move || {
                    let s = st.session_rename_text.get_untracked();
                    finish_rename(st, &id_save, &s);
                })),
        )
    } else {
        let mut tcol = Column::new()
            .gap(2.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(sess.name.clone()).max_lines(1).class("pl-title"))
            .child(Text::new(meta_parts.join(" · ")).max_lines(1).class("row-sub"));
        if !sess.style_request.trim().is_empty() {
            tcol = tcol.child(
                Text::new(sess.style_request.trim().to_string())
                    .max_lines(2)
                    .class("row-sub"),
            );
        }
        Box::new(tcol)
    };

    let continue_btn = if is_live {
        Button::new("Стоп радио")
            .icon(icons::STOP)
            .class("btn-small btn-danger")
            .on_click(move || crate::ai::stop_radio(st))
    } else {
        Button::new("Продолжить сессию")
            .icon(icons::AUTO_AWESOME)
            .class("btn-small")
            .on_click(move || crate::ai::generate::resume_session(st, sess_resume.clone()))
    };

    let actions = Flex::row()
        .wrap()
        .gap(8.0)
        .row_gap(8.0)
        .child(
            Button::new("Слушать сессию")
                .icon(icons::PLAY)
                .class("btn-small btn-primary")
                .disabled(play_tracks.is_empty())
                .on_click(move || {
                    if let Some(first) = play_tracks.first().cloned() {
                        crate::player::play_with_queue(st, play_tracks.clone(), first);
                    }
                }),
        )
        .child(continue_btn)
        .child(
            Button::new("В новый плейлист")
                .icon(icons::ADD)
                .class("btn-small")
                .disabled(new_pl_tracks.is_empty())
                .on_click(move || {
                    let mut pls = st.playlists.get_untracked();
                    let pl = crate::playlists::create_with_tracks(
                        &mut pls,
                        &new_pl_name,
                        new_pl_tracks.clone(),
                    );
                    let count = pl.tracks.len();
                    let pname = pl.name.clone();
                    st.playlists.set(pls);
                    st.notify(format!("Создан плейлист «{pname}» ({count} трек.)"));
                }),
        )
        .child(
            Button::new("В плейлист…")
                .icon(icons::PLAYLIST_ADD)
                .class("btn-small")
                .disabled(batch_tracks.is_empty())
                .on_click(move || {
                    st.playlist_picker_track.set(None);
                    st.playlist_picker_batch
                        .set(Some((batch_label.clone(), batch_tracks.clone())));
                }),
        );

    Box::new(
        DecoratedBox::new().class("pl-header").child(
            Column::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(
                    Row::new()
                        .gap(12.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            DecoratedBox::new().class("pl-hero-icon").child(
                                center(Icon::new(icons::AUTO_AWESOME).class("pl-hero-glyph")),
                            ),
                        )
                        .child(DecoratedBox::new().class("grow-clip").child(title_widget))
                        .child(icon_button_sm(icons::EDIT, "Переименовать сессию", move || {
                            st.session_rename_text.set(name_edit.clone());
                            st.editing_session_id.set(Some(id_edit.clone()));
                        }))
                        .child(icon_button_sm(icons::DELETE, "Удалить запись сессии", move || {
                            if st.radio.get_untracked().session_id.as_deref() == Some(id_del.as_str()) {
                                crate::ai::stop_radio(st);
                            }
                            let mut list = st.sessions.get_untracked();
                            crate::sessions::delete(&mut list, &id_del);
                            st.sessions.set(list);
                            st.open_page(Page::Library);
                            st.notify("Запись сессии удалена (файлы на диске сохранены)");
                        })),
                )
                .child(actions),
        ),
    )
}

fn finish_rename(st: St, id: &str, name: &str) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        st.editing_session_id.set(None);
        return;
    }
    let mut list = st.sessions.get_untracked();
    if crate::sessions::rename(&mut list, id, trimmed) {
        st.sessions.set(list);
        st.radio.update(|r| {
            if r.session_id.as_deref() == Some(id) {
                r.session_name = trimmed.to_string();
            }
        });
    }
    st.editing_session_id.set(None);
}

fn session_row(
    st: St,
    session_id: String,
    index: usize,
    t: Track,
    rating: TrackRating,
    active: bool,
    queue: Vec<PathBuf>,
) -> W {
    let p_play = t.path.clone();
    let p_like = t.path.clone();
    let p_star = t.path.clone();
    let p_pl = t.path.clone();
    let p_drag = t.path.display().to_string();
    let id_rm = session_id;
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

    let drag_item = Draggable::new(DRAG_TRACK, p_drag)
        .threshold(6.0)
        .label(t.display_label())
        .on_click(move || crate::player::play_with_queue(st, queue.clone(), p_play.clone()))
        .child(
            DecoratedBox::new().class("grow-clip").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(format!("{}", index + 1)).class("pl-idx"))
                    .child(DecoratedBox::new().class("grow-clip").child(info)),
            ),
        );

    Box::new(
        DecoratedBox::new()
            .class(if active { "track-row active" } else { "track-row" })
            .child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("grow-clip").child(drag_item))
                    .child(like_button(st, p_like, rating.liked))
                    .child(stars_bar(st, p_star, rating.stars))
                    .child(Text::new(dur).class("row-dur"))
                    .child(icon_button_sm(icons::PLAYLIST_ADD, "В плейлист", move || {
                        st.playlist_picker_batch.set(None);
                        st.playlist_picker_track.set(Some(p_pl.clone()));
                    }))
                    .child(icon_button_sm(icons::CLOSE, "Убрать из сессии", move || {
                        let mut list = st.sessions.get_untracked();
                        crate::sessions::remove_track(&mut list, &id_rm, index);
                        st.sessions.set(list);
                    })),
            ),
    )
}
