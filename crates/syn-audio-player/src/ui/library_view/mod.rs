use std::path::PathBuf;

use syngui::prelude::*;
use syngui::widgets::*;

use crate::library::{format_time, Track};
use crate::ratings::TrackRating;
use crate::state::{LibraryFilter, St};
use crate::ui::{center, icon_button_sm, icons, like_button, stars_bar, DRAG_TRACK, W};

pub fn view(st: St) -> W {
    let query_init = st.search_query.get_untracked();
    let toolbar = DecoratedBox::new().class("toolbar").child(
        Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new().class("grow search-wrap").child(
                    TextField::with_text(query_init)
                        .placeholder("Поиск по названию, исполнителю, жанру...")
                        .prefix(Icon::new(icons::SEARCH).class("search-icon"))
                        .on_change(move |s| st.search_query.set(s.to_string())),
                ),
            )
            .child(filter_chips(st))
            .child(icon_button_sm(icons::FOLDER_OPEN, "Открыть файл...", move || {
                pick_audio_file(st);
            }))
            .child(icon_button_sm(icons::REFRESH, "Обновить библиотеку", move || {
                crate::player::rescan(st);
            })),
    );

    let list = Reactive::new(move || -> Vec<W> {
        let scanning = st.scanning.get();
        let all_tracks = st.tracks.get();
        let ratings = st.ratings.get();
        let filter = st.lib_filter.get();
        let q = st.search_query.get().trim().to_lowercase();
        let current = st.current.get();

        let mut filtered: Vec<(Track, TrackRating)> = all_tracks
            .into_iter()
            .map(|t| {
                let r = ratings.get(&t.path);
                (t, r)
            })
            .filter(|(t, r)| match filter {
                LibraryFilter::All => true,
                LibraryFilter::Liked => r.liked,
                LibraryFilter::TopRated => r.stars >= 4,
                LibraryFilter::AiOnly => t.ai_generated,
                LibraryFilter::Downloaded => t.downloaded,
            })
            .filter(|(t, _)| {
                if q.is_empty() {
                    return true;
                }
                t.title.to_lowercase().contains(&q)
                    || t.artist.as_deref().unwrap_or("").to_lowercase().contains(&q)
                    || t.meta.as_ref().is_some_and(|m| {
                        m.genre.to_lowercase().contains(&q)
                            || m.style.to_lowercase().contains(&q)
                            || m.voice_description.to_lowercase().contains(&q)
                    })
            })
            .collect();

        if filter == LibraryFilter::TopRated {
            filtered.sort_by(|a, b| b.1.stars.cmp(&a.1.stars));
        }

        if filtered.is_empty() {
            let msg = if scanning {
                "Сканирую музыку..."
            } else if !q.is_empty() {
                "По запросу треки не найдены"
            } else if filter == LibraryFilter::Liked {
                "Любимых треков пока нет. Нажмите ♥ на понравившейся песне."
            } else if filter == LibraryFilter::TopRated {
                "Нет треков с оценкой 4–5 ★. Поставьте звёзды понравившимся трекам."
            } else {
                "Треков пока нет. Сгенерируйте музыку в ИИ-Диджее, скачайте в «Онлайн» или добавьте файлы в ~/Музыка."
            };
            return vec![Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Column::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::MUSIC_NOTE).class("empty-icon"))
                        .child(Text::new(msg).class("empty-text")),
                )),
            )];
        }

        let queue_paths: Vec<PathBuf> = filtered.iter().map(|(t, _)| t.path.clone()).collect();
        let mut col = Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .class("track-list");

        for (t, r) in filtered {
            let active = current.as_ref() == Some(&t.path);
            col = col.child(track_row(st, t, r, active, queue_paths.clone()));
        }

        vec![Box::new(ScrollView::new().vertical().child(col))]
    });

    Box::new(
        Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(toolbar)
            .child(DecoratedBox::new().class("grow").child(list)),
    )
}

fn filter_chips(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let cur = st.lib_filter.get();
        vec![Box::new(
            Row::new()
                .gap(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(chip("Все", cur == LibraryFilter::All, move || {
                    st.lib_filter.set(LibraryFilter::All);
                }))
                .child(chip("♥ Любимые", cur == LibraryFilter::Liked, move || {
                    st.lib_filter.set(LibraryFilter::Liked);
                }))
                .child(chip("★ 4–5", cur == LibraryFilter::TopRated, move || {
                    st.lib_filter.set(LibraryFilter::TopRated);
                }))
                .child(chip("ИИ", cur == LibraryFilter::AiOnly, move || {
                    st.lib_filter.set(LibraryFilter::AiOnly);
                }))
                .child(chip("Скачанные", cur == LibraryFilter::Downloaded, move || {
                    st.lib_filter.set(LibraryFilter::Downloaded);
                })),
        )]
    }))
}

fn chip(label: &str, active: bool, on_click: impl Fn() + Send + Sync + 'static) -> W {
    Box::new(
        GestureDetector::new().on_click(on_click).child(
            DecoratedBox::new()
                .class(if active { "chip active" } else { "chip" })
                .child(Text::new(label).class(if active {
                    "chip-text active"
                } else {
                    "chip-text"
                })),
        ),
    )
}

fn track_row(st: St, t: Track, rating: TrackRating, active: bool, queue: Vec<PathBuf>) -> W {
    let p_play = t.path.clone();
    let p_drag = t.path.to_string_lossy().into_owned();
    let p_like = t.path.clone();
    let p_star = t.path.clone();
    let p_pl = t.path.clone();
    let p_rec = t.path.clone();
    let p_sim = t.path.clone();
    let drag_label = t.display_label();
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
    if let Some(g) = t.meta.as_ref().map(|m| m.genre.trim()).filter(|s| !s.is_empty()) {
        title_row = title_row.child(
            DecoratedBox::new()
                .class("pill-genre")
                .child(Text::new(g).max_lines(1).class("pill-genre-text")),
        );
    }

    let mut info = Column::new()
        .gap(2.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(title_row);
    if !sub.is_empty() {
        info = info.child(Text::new(sub).max_lines(1).class("row-sub"));
    }

    let left_part = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Icon::new(icons::DRAG_INDICATOR).class("drag-handle"))
        .child(
            DecoratedBox::new().class(if active { "row-icon-box active" } else { "row-icon-box" }).child(
                center(
                    Icon::new(if active { icons::GRAPHIC_EQ } else { icons::MUSIC_NOTE }).class(
                        if active { "row-icon active" } else { "row-icon" },
                    ),
                ),
            ),
        )
        .child(DecoratedBox::new().class("grow-clip").child(info));

    let draggable = Draggable::new(DRAG_TRACK, p_drag)
        .threshold(6.0)
        .label(drag_label)
        .on_click(move || crate::player::play_with_queue(st, queue.clone(), p_play.clone()))
        .child(DecoratedBox::new().class("grow-clip").child(left_part));

    let actions = Row::new()
        .gap(3.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(like_button(st, p_like, rating.liked))
        .child(stars_bar(st, p_star, rating.stars))
        .child(icon_button_sm(icons::PSYCHOLOGY, "Узнать жанр и описание голоса (ИИ)", move || {
            crate::ai::generate::quick_recognize_track(st, p_rec.clone());
        }))
        .child(icon_button_sm(icons::AUTO_AWESOME, "Генерировать в том же стиле (ИИ)", move || {
            crate::ai::generate::quick_similar_track(st, p_sim.clone());
        }))
        .child(icon_button_sm(icons::PLAYLIST_ADD, "Добавить в плейлист", move || {
            st.playlist_picker_track.set(Some(p_pl.clone()));
        }))
        .child(Text::new(dur).class("row-dur"));

    Box::new(
        DecoratedBox::new()
            .class(if active { "track-row active" } else { "track-row" })
            .child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("grow-clip").child(draggable))
                    .child(actions),
            ),
    )
}

fn pick_audio_file(st: St) {
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .set_title("Открыть аудиофайл")
            .add_filter("Аудио", crate::library::EXTENSIONS)
            .pick_files();
        let Some(files) = picked else {
            return;
        };
        if files.is_empty() {
            return;
        }
        syngui::async_runtime::run_on_main_thread(move || {
            let first = files[0].clone();
            st.tracks.update(|v| {
                for f in &files {
                    if !v.iter().any(|t| &t.path == f) {
                        v.insert(0, Track::from_path(f.clone()));
                    }
                }
            });
            crate::player::probe_all(st, files);
            crate::player::play_path(st, first);
        });
    });
}
