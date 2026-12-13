pub mod ai_view;
pub mod icons;
pub mod library_view;
pub mod now_playing;
pub mod online_view;
pub mod player_bar;
pub mod playlist_view;
pub mod queue_view;
pub mod session_view;
pub mod settings_view;
pub mod sidebar;

use std::path::PathBuf;
use std::sync::Arc;

use syngui::prelude::*;
use syngui::widgets::*;

use crate::state::{Page, St};

pub type W = Box<dyn Widget>;

pub const DRAG_TRACK: &str = "sap_track";
pub const DRAG_PLAYLIST_ITEM: &str = "sap_playlist_item";
pub const DRAG_QUEUE_ITEM: &str = "sap_queue_item";

pub fn root(st: St) -> W {
    let body = Reactive::new(move || -> Vec<W> {
        let page = st.page.get();
        if page == Page::NowPlaying {
            return vec![now_playing::view(st)];
        }
        vec![desktop_shell(st, page)]
    });

    let picker_overlay = Reactive::new(move || -> Vec<W> {
        if let Some((label, paths)) = st.playlist_picker_batch.get() {
            return vec![playlist_picker_modal_batch(st, label, paths)];
        }
        let Some(track_path) = st.playlist_picker_track.get() else {
            return vec![];
        };
        let track_name = track_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        vec![playlist_picker_modal_batch(st, track_name, vec![track_path])]
    });

    let toast_overlay = Reactive::new(move || -> Vec<W> {
        let Some(msg) = st.toast.get() else {
            return vec![];
        };
        vec![Box::new(
            DecoratedBox::new().class("overlay-top").child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::End)
                    .cross_axis_alignment(CrossAxisAlignment::Start)
                    .class("overlay-row")
                    .child(
                        DecoratedBox::new().class("toast").child(
                            Row::new()
                                .gap(8.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .child(Icon::new(icons::AUTO_AWESOME).class("toast-icon"))
                                .child(Text::new(msg).class("toast-text")),
                        ),
                    ),
            ),
        )]
    });

    crate::chrome::frame(
        st,
        GestureDetector::new()
            .on_back(move || {
                if st.page.get_untracked() == Page::NowPlaying {
                    st.page.set(st.prev_page.get_untracked());
                    return true;
                }
                false
            })
            .child(
                Stack::new()
                    .fit(StackFit::Expand)
                    .child(DecoratedBox::new().class("root"))
                    .child(body)
                    .child(picker_overlay)
                    .child(toast_overlay),
            ),
    )
}

fn desktop_shell(st: St, page: Page) -> W {
    let main_content = match page {
        Page::Library => library_view::view(st),
        Page::Queue => queue_view::view(st),
        Page::Session(id) => session_view::view(st, id),
        Page::Playlist(id) => playlist_view::view(st, id),
        Page::Online => online_view::view(st),
        Page::AiStudio => ai_view::view(st),
        Page::Settings => settings_view::view(st),
        Page::NowPlaying => now_playing::view(st),
    };

    let err_banner = Reactive::new(move || -> Vec<W> {
        match st.error.get() {
            Some(e) => vec![Box::new(
                DecoratedBox::new().class("error-bar").child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            DecoratedBox::new()
                                .class("grow")
                                .child(Text::new(e).class("error-text")),
                        )
                        .child(icon_button_sm(icons::CLOSE, "Закрыть", move || st.error.set(None))),
                ),
            )],
            None => vec![],
        }
    });

    let workspace = Row::new()
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(sidebar::view(st))
        .child(
            DecoratedBox::new().class("grow main-pane").child(
                Column::new()
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(top_chrome_bar(st))
                    .child(err_banner)
                    .child(DecoratedBox::new().class("grow main-content").child(main_content)),
            ),
        );

    Box::new(
        Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(DecoratedBox::new().class("grow").child(workspace))
            .child(player_bar::view(st)),
    )
}

fn top_chrome_bar(st: St) -> W {
    let title = Reactive::new(move || -> Vec<W> {
        let label = match st.page.get() {
            Page::Library => "Библиотека".to_string(),
            Page::Queue => "Очередь сессии".to_string(),
            Page::Session(id) => st
                .sessions
                .get()
                .into_iter()
                .find(|s| s.id == id)
                .map(|s| format!("ИИ-сессия · {}", s.name))
                .unwrap_or_else(|| "ИИ-сессия".into()),
            Page::Playlist(id) => st
                .playlists
                .get()
                .into_iter()
                .find(|p| p.id == id)
                .map(|p| p.name)
                .unwrap_or_else(|| "Плейлист".into()),
            Page::Online => "Онлайн-музыка · Rhai".to_string(),
            Page::AiStudio => "ИИ-Диджей и студия".to_string(),
            Page::Settings => "Настройки".to_string(),
            Page::NowPlaying => "Сейчас играет".to_string(),
        };
        vec![Box::new(Text::new(label).class("top-title"))]
    });

    let job_badge = Reactive::new(move || -> Vec<W> {
        match st.ai_job.get() {
            crate::ai::AiJobState::Idle => vec![],
            crate::ai::AiJobState::Working { stage, .. } => {
                let short: String = if stage.chars().count() > 38 {
                    format!("{}…", stage.chars().take(37).collect::<String>())
                } else {
                    stage
                };
                vec![Box::new(
                    GestureDetector::new()
                        .on_click(move || st.open_page(Page::AiStudio))
                        .child(
                            DecoratedBox::new().class("job-pill").child(
                                Row::new()
                                    .gap(6.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(icons::AUTO_AWESOME).class("job-pill-icon"))
                                    .child(Text::new(short).max_lines(1).class("job-pill-text")),
                            ),
                        ),
                )]
            }
        }
    });

    Box::new(
        DecoratedBox::new().class("topbar").child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(crate::chrome::drag(title))
                .child(job_badge)
                .child(crate::chrome::fullscreen_button(st))
                .child(crate::chrome::controls(st)),
        ),
    )
}

fn playlist_picker_modal_batch(st: St, label: String, paths: Vec<PathBuf>) -> W {
    let playlists = st.playlists.get();
    let single = paths.len() == 1;

    let mut list_col = Column::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);

    for pl in playlists {
        let pid = pl.id.clone();
        let pname = pl.name.clone();
        let ppaths = paths.clone();
        let already = !paths.is_empty() && paths.iter().all(|p| pl.tracks.contains(p));
        list_col = list_col.child(
            GestureDetector::new()
                .on_click(move || {
                    let mut list = st.playlists.get_untracked();
                    let added = crate::playlists::add_tracks(&mut list, &pid, &ppaths);
                    st.playlists.set(list);
                    st.playlist_picker_track.set(None);
                    st.playlist_picker_batch.set(None);
                    if added > 0 {
                        if single {
                            st.notify(format!("Добавлено в плейлист «{pname}»"));
                        } else {
                            st.notify(format!("Добавлено {added} трек. в «{pname}»"));
                        }
                    } else {
                        st.notify(format!("Уже есть в «{pname}»"));
                    }
                })
                .child(
                    DecoratedBox::new().class("modal-row").child(
                        Row::new()
                            .gap(10.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(icons::QUEUE_MUSIC).class("nav-icon"))
                            .child(
                                DecoratedBox::new()
                                    .class("grow-clip")
                                    .child(Text::new(pl.name).max_lines(1).class("row-title")),
                            )
                            .child(Text::new(if already { "добавлен" } else { "+" }).class("row-sub")),
                    ),
                ),
        );
    }

    let card = GestureDetector::new()
        .on_click(|| {})
        .child(
            DecoratedBox::new().class("modal-card").child(
                Column::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(
                                DecoratedBox::new().class("grow-clip").child(
                                    Column::new()
                                        .gap(2.0)
                                        .child(Text::new("Добавить в плейлист").class("card-title"))
                                        .child(Text::new(label).max_lines(1).class("row-sub")),
                                ),
                            )
                            .child(icon_button_sm(icons::CLOSE, "Закрыть", move || {
                                st.playlist_picker_track.set(None);
                                st.playlist_picker_batch.set(None);
                            })),
                    )
                    .child(list_col),
            ),
        );

    Box::new(
        DecoratedBox::new().class("modal-scrim").child(
            GestureDetector::new()
                .on_click(move || {
                    st.playlist_picker_track.set(None);
                    st.playlist_picker_batch.set(None);
                })
                .child(
                    Row::new()
                        .main_axis_alignment(MainAxisAlignment::Center)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .class("modal-center")
                        .child(card),
                ),
        ),
    )
}

pub fn center<M>(child: impl IntoWidget<M>) -> W {
    Box::new(
        Column::new()
            .main_axis_alignment(MainAxisAlignment::Center)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(child),
    )
}

pub fn icon_button(glyph: &str, tip: &str, on_click: impl Fn() + Send + Sync + 'static) -> W {
    let btn = GestureDetector::new().on_click(on_click).child(
        DecoratedBox::new()
            .class("ib")
            .child(center(Icon::new(glyph).class("ib-icon"))),
    );
    Box::new(Tooltip::new(btn, tip))
}

pub fn icon_button_sm(glyph: &str, tip: &str, on_click: impl Fn() + Send + Sync + 'static) -> W {
    let btn = GestureDetector::new().on_click(on_click).child(
        DecoratedBox::new()
            .class("ib-sm")
            .child(center(Icon::new(glyph).class("ib-sm-icon"))),
    );
    Box::new(Tooltip::new(btn, tip))
}

pub fn like_button(st: St, path: PathBuf, liked: bool) -> W {
    let tip = if liked {
        "Убрать из любимых"
    } else {
        "Добавить в любимые"
    };
    let btn = GestureDetector::new()
        .on_click(move || st.toggle_like(&path))
        .child(
            DecoratedBox::new().class("ib-sm").child(center(
                Icon::new(if liked {
                    icons::FAVORITE
                } else {
                    icons::FAVORITE_BORDER
                })
                .class(if liked { "like-icon active" } else { "like-icon" }),
            )),
        );
    Box::new(Tooltip::new(btn, tip))
}

pub fn stars_bar(st: St, path: PathBuf, stars: u8) -> W {
    let mut row = Row::new()
        .gap(1.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .class("stars-row");
    for n in 1..=5u8 {
        let p = path.clone();
        let active = n <= stars;
        let tip = format!("Оценка: {n} из 5");
        let btn = GestureDetector::new()
            .on_click(move || st.set_stars(&p, n))
            .child(
                DecoratedBox::new().class("star-btn").child(center(
                    Icon::new(if active {
                        icons::STAR
                    } else {
                        icons::STAR_BORDER
                    })
                    .class(if active { "star-icon active" } else { "star-icon" }),
                )),
            );
        row = row.child(Tooltip::new(btn, &tip));
    }
    Box::new(row)
}

pub fn cover_box(
    key: String,
    bytes: Option<Arc<Vec<u8>>>,
    box_class: &str,
    icon_class: &str,
    aspect: Option<f32>,
) -> W {
    let inner: W = match bytes {
        Some(b) => Box::new(
            Image::from_bytes(key, b.as_ref().clone())
                .fit(ImageFit::Cover)
                .class("cover-img"),
        ),
        None => Box::new(
            DecoratedBox::new()
                .class("cover-bg")
                .child(center(Icon::new(icons::MUSIC_NOTE).class(icon_class))),
        ),
    };
    let clipped: W = Box::new(DecoratedBox::new().class(box_class).clip(true).child(inner));
    match aspect {
        Some(r) => Box::new(AspectRatio::new(r).child(clipped)),
        None => clipped,
    }
}
