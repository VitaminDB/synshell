use std::path::PathBuf;

use syngui::input::DragData;
use syngui::prelude::*;
use syngui::widgets::*;

use crate::state::{Page, St};
use crate::ui::{center, icon_button_sm, icons, DRAG_TRACK, W};

pub fn view(st: St) -> W {
    let nav = Reactive::new(move || -> Vec<W> {
        let cur = st.page.get();
        let track_count = st.tracks.get().len();
        let queue_count = st.queue.get().len();
        let radio_on = st.radio.get().active;
        vec![Box::new(
            Column::new()
                .gap(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(nav_item(
                    icons::LIBRARY_MUSIC,
                    "Библиотека",
                    Some(format!("{track_count}")),
                    cur == Page::Library,
                    move || st.open_page(Page::Library),
                ))
                .child(nav_item(
                    icons::QUEUE_MUSIC,
                    "Очередь сессии",
                    (queue_count > 0).then(|| format!("{queue_count}")),
                    cur == Page::Queue,
                    move || st.open_page(Page::Queue),
                ))
                .child(nav_item(
                    icons::PUBLIC,
                    "Онлайн · Rhai",
                    None,
                    cur == Page::Online,
                    move || {
                        st.open_page(Page::Online);
                        crate::ui::online_view::ensure_loaded(st);
                    },
                ))
                .child(nav_item(
                    icons::AUTO_AWESOME,
                    "ИИ-Диджей",
                    radio_on.then(|| "LIVE".into()),
                    cur == Page::AiStudio,
                    move || st.open_page(Page::AiStudio),
                ))
                .child(nav_item(
                    icons::SETTINGS,
                    "Настройки",
                    None,
                    cur == Page::Settings,
                    move || {
                        st.open_page(Page::Settings);
                        if st.models.get_untracked().music.is_empty() && !st.models_loading.get_untracked() {
                            crate::ai::refresh_models(st);
                        }
                    },
                )),
        )]
    });

    let lower_lists = Reactive::new(move || -> Vec<W> {
        let cur = st.page.get();
        let sessions = st.sessions.get();
        let radio = st.radio.get();
        let pls = st.playlists.get();
        let hover_id = st.drag_over_playlist.get();
        let mut root_col = Column::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);

        if !sessions.is_empty() {
            root_col = root_col.child(
                Row::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        DecoratedBox::new()
                            .class("grow")
                            .child(Text::new("ИИ-СЕССИИ").class("section-title")),
                    )
                    .child(Text::new(format!("{}", sessions.len())).class("nav-badge")),
            );
            let mut scol = Column::new()
                .gap(3.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch);
            for sess in sessions {
                let is_active = matches!(&cur, Page::Session(id) if id == &sess.id);
                let is_live = radio.active && radio.session_id.as_deref() == Some(sess.id.as_str());
                let sid_click = sess.id.clone();
                let count = sess.tracks.len();
                let badge = if is_live {
                    format!("LIVE · {count}")
                } else {
                    format!("{count}")
                };
                let cls = if is_active { "nav-item active" } else { "nav-item" };
                scol = scol.child(
                    GestureDetector::new()
                        .on_click(move || st.open_page(Page::Session(sid_click.clone())))
                        .child(
                            DecoratedBox::new().class(cls).child(
                                Row::new()
                                    .gap(10.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(icons::AUTO_AWESOME).class(if is_active || is_live {
                                        "nav-icon active"
                                    } else {
                                        "nav-icon"
                                    }))
                                    .child(
                                        DecoratedBox::new().class("grow-clip").child(
                                            Text::new(sess.name).max_lines(1).class(if is_active {
                                                "nav-label active"
                                            } else {
                                                "nav-label"
                                            }),
                                        ),
                                    )
                                    .child(Text::new(badge).class(if is_active || is_live {
                                        "nav-badge active"
                                    } else {
                                        "nav-badge"
                                    })),
                            ),
                        ),
                );
            }
            root_col = root_col
                .child(scol)
                .child(DecoratedBox::new().class("divider"));
        }

        root_col = root_col
            .child(
                Row::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        DecoratedBox::new()
                            .class("grow")
                            .child(Text::new("ПЛЕЙЛИСТЫ").class("section-title")),
                    )
                    .child(icon_button_sm(icons::ADD, "Новый плейлист", move || {
                        st.adding_playlist.set(!st.adding_playlist.get_untracked());
                        st.new_playlist_name.set(String::new());
                    })),
            )
            .child(Text::new("Перетащите треки сюда").class("dnd-hint"));

        if st.adding_playlist.get() {
            let val = st.new_playlist_name.get_untracked();
            root_col = root_col.child(
                DecoratedBox::new().class("pl-add-box").child(
                    Row::new()
                        .gap(4.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            DecoratedBox::new().class("grow").child(
                                TextField::with_text(val)
                                    .placeholder("Имя плейлиста...")
                                    .autofocus(true)
                                    .on_change(move |s| st.new_playlist_name.set(s.to_string()))
                                    .on_submit(move |s| create_playlist(st, s))
                                    .on_escape(move || {
                                        st.adding_playlist.set(false);
                                        st.new_playlist_name.set(String::new());
                                    }),
                            ),
                        )
                        .child(icon_button_sm(icons::CHECK, "Создать", move || {
                            let name = st.new_playlist_name.get_untracked();
                            create_playlist(st, &name);
                        })),
                ),
            );
        }

        let mut col = Column::new()
            .gap(3.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);

        for pl in pls {
            let is_active = matches!(&cur, Page::Playlist(id) if id == &pl.id);
            let is_drop = hover_id.as_deref() == Some(pl.id.as_str());
            let pid_click = pl.id.clone();
            let pid_drop = pl.id.clone();
            let pid_enter = pl.id.clone();
            let pid_leave = pl.id.clone();
            let pname_drop = pl.name.clone();
            let count = pl.tracks.len();

            let cls = if is_drop {
                "nav-item drop-hover"
            } else if is_active {
                "nav-item active"
            } else {
                "nav-item"
            };

            let item = GestureDetector::new()
                .on_click(move || st.open_page(Page::Playlist(pid_click.clone())))
                .child(
                    DecoratedBox::new().class(cls).child(
                        Row::new()
                            .gap(10.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(
                                Icon::new(icons::QUEUE_MUSIC).class(if is_active || is_drop {
                                    "nav-icon active"
                                } else {
                                    "nav-icon"
                                }),
                            )
                            .child(
                                DecoratedBox::new().class("grow-clip").child(
                                    Text::new(pl.name).max_lines(1).class(if is_active || is_drop {
                                        "nav-label active"
                                    } else {
                                        "nav-label"
                                    }),
                                ),
                            )
                            .child(Text::new(format!("{count}")).class("nav-badge")),
                    ),
                );

            let drop = DropArea::new()
                .accept_types(vec![DRAG_TRACK.into(), DragData::TYPE_FILE.into()])
                .on_drag_enter(move || {
                    st.drag_over_playlist.set(Some(pid_enter.clone()));
                })
                .on_drag_leave(move || {
                    if st.drag_over_playlist.get_untracked().as_deref() == Some(pid_leave.as_str()) {
                        st.drag_over_playlist.set(None);
                    }
                })
                .on_drop(move |data| {
                    st.drag_over_playlist.set(None);
                    let path = PathBuf::from(data.payload.trim());
                    if path.as_os_str().is_empty() {
                        return;
                    }
                    if data.drag_type == DragData::TYPE_FILE && !crate::library::is_audio(&path) {
                        st.notify("Можно перетаскивать только аудиофайлы");
                        return;
                    }
                    let mut list = st.playlists.get_untracked();
                    let added = crate::playlists::add_track(&mut list, &pid_drop, path.clone());
                    st.playlists.set(list);
                    if added {
                        st.notify(format!("Добавлено в «{pname_drop}»"));
                    } else {
                        st.notify(format!("Трек уже в «{pname_drop}»"));
                    }
                })
                .child(item);

            col = col.child(drop);
        }

        root_col = root_col.child(col);
        vec![Box::new(root_col)]
    });

    Box::new(
        DecoratedBox::new().class("sidebar").child(
            Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(
                    DecoratedBox::new().class("brand").child(
                        Row::new()
                            .gap(10.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(
                                DecoratedBox::new().class("brand-badge").child(
                                    center(Icon::new(icons::GRAPHIC_EQ).class("brand-icon")),
                                ),
                            )
                            .child(
                                Column::new()
                                    .gap(1.0)
                                    .child(Text::new("Музыка").class("brand-title"))
                                    .child(Text::new("AI Studio Player").class("brand-sub")),
                            ),
                    ),
                )
                .child(nav)
                .child(DecoratedBox::new().class("divider"))
                .child(
                    DecoratedBox::new()
                        .class("grow")
                        .child(ScrollView::new().vertical().child(lower_lists)),
                ),
        ),
    )
}

fn create_playlist(st: St, name: &str) {
    let mut list = st.playlists.get_untracked();
    let pl = crate::playlists::create(&mut list, name);
    st.playlists.set(list);
    st.adding_playlist.set(false);
    st.new_playlist_name.set(String::new());
    st.open_page(Page::Playlist(pl.id));
}

fn nav_item(
    glyph: &str,
    label: &str,
    badge: Option<String>,
    active: bool,
    on_click: impl Fn() + Send + Sync + 'static,
) -> W {
    let mut row = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Icon::new(glyph).class(if active { "nav-icon active" } else { "nav-icon" }))
        .child(
            DecoratedBox::new()
                .class("grow")
                .child(Text::new(label).max_lines(1).class(if active {
                    "nav-label active"
                } else {
                    "nav-label"
                })),
        );
    if let Some(b) = badge {
        row = row.child(Text::new(b).class(if active { "nav-badge active" } else { "nav-badge" }));
    }
    Box::new(
        GestureDetector::new().on_click(on_click).child(
            DecoratedBox::new()
                .class(if active { "nav-item active" } else { "nav-item" })
                .child(row),
        ),
    )
}
