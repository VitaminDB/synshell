use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;
use syngui::widgets::*;

use crate::library::{format_time, Track};
use crate::plugins::music::{self, OnlineTrack};
use crate::plugins::Plugin;
use crate::state::St;
use crate::ui::{center, icon_button_sm, icons, W};

fn current_plugin(st: St) -> Option<Plugin> {
    let active = st.active_plugin.get_untracked();
    let list = st.plugins.get_untracked();
    list.iter()
        .find(|p| p.id == active)
        .or_else(|| list.first())
        .cloned()
}

pub fn ensure_loaded(st: St) {
    if !st.online_categories.get_untracked().is_empty() || st.online_loading.get_untracked() {
        return;
    }
    let Some(plugin) = current_plugin(st) else {
        return;
    };
    st.online_loading.set(true);
    let cat_init = st.online_category.get_untracked();
    std::thread::Builder::new()
        .name("sap-plugin-init".into())
        .spawn(move || {
            let cats = music::categories(&plugin).unwrap_or_default();
            let cat = if cats.iter().any(|(id, _)| id == &cat_init) {
                cat_init
            } else {
                cats.first().map(|(id, _)| id.clone()).unwrap_or_else(|| "top".into())
            };
            let list = music::list(&plugin, &cat, 1);
            run_on_main_thread(move || {
                st.online_categories.set(cats);
                st.online_category.set(cat);
                match list {
                    Ok(v) => st.online_tracks.set(v),
                    Err(e) => st.error.set(Some(e)),
                }
                st.online_loading.set(false);
            });
        })
        .ok();
}

pub fn load_category(st: St, cat: String) {
    let Some(plugin) = current_plugin(st) else {
        return;
    };
    st.online_category.set(cat.clone());
    st.online_loading.set(true);
    std::thread::Builder::new()
        .name("sap-plugin-cat".into())
        .spawn(move || {
            let res = music::list(&plugin, &cat, 1);
            run_on_main_thread(move || {
                match res {
                    Ok(v) => st.online_tracks.set(v),
                    Err(e) => st.error.set(Some(e)),
                }
                st.online_loading.set(false);
            });
        })
        .ok();
}

pub fn run_search(st: St, query: String) {
    let q = query.trim().to_string();
    if q.is_empty() {
        let cat = st.online_category.get_untracked();
        load_category(st, cat);
        return;
    }
    let Some(plugin) = current_plugin(st) else {
        return;
    };
    st.online_loading.set(true);
    std::thread::Builder::new()
        .name("sap-plugin-search".into())
        .spawn(move || {
            let res = music::search(&plugin, &q, 1);
            run_on_main_thread(move || {
                match res {
                    Ok(v) => st.online_tracks.set(v),
                    Err(e) => st.error.set(Some(e)),
                }
                st.online_loading.set(false);
            });
        })
        .ok();
}

fn stream_track(st: St, track: OnlineTrack) {
    let Some(plugin) = current_plugin(st) else {
        return;
    };
    st.online_busy_id.set(Some(track.id.clone()));
    std::thread::Builder::new()
        .name("sap-plugin-play".into())
        .spawn(move || {
            let res = music::fetch(&plugin, &track);
            run_on_main_thread(move || {
                st.online_busy_id.set(None);
                match res {
                    Ok(path) => {
                        let mut tr = Track::from_path(path.clone());
                        if !track.title.is_empty() {
                            tr.title = track.title.clone();
                        }
                        if !track.artist.is_empty() {
                            tr.artist = Some(track.artist.clone());
                        }
                        tr.duration = track.duration;
                        st.tracks.update(|v| {
                            if !v.iter().any(|x| x.path == path) {
                                v.push(tr);
                            }
                        });
                        crate::player::play_path(st, path);
                    }
                    Err(e) => st.error.set(Some(e)),
                }
            });
        })
        .ok();
}

fn download_track(st: St, track: OnlineTrack) {
    let Some(plugin) = current_plugin(st) else {
        return;
    };
    st.online_busy_id.set(Some(track.id.clone()));
    let label = track.label();
    std::thread::Builder::new()
        .name("sap-plugin-dl".into())
        .spawn(move || {
            let res = music::download(&plugin, &track);
            run_on_main_thread(move || {
                st.online_busy_id.set(None);
                match res {
                    Ok(path) => {
                        let mut tr = Track::from_path(path.clone());
                        if !track.title.is_empty() {
                            tr.title = track.title.clone();
                        }
                        if !track.artist.is_empty() {
                            tr.artist = Some(track.artist.clone());
                        }
                        tr.duration = track.duration;
                        tr.downloaded = true;
                        st.tracks.update(|v| {
                            if let Some(ex) = v.iter_mut().find(|x| x.path == path) {
                                *ex = tr;
                            } else {
                                v.insert(0, tr);
                            }
                        });
                        st.notify(format!("Скачано: {label}"));
                    }
                    Err(e) => st.error.set(Some(e)),
                }
            });
        })
        .ok();
}

pub fn view(st: St) -> W {
    let q_init = st.online_query.get_untracked();
    let search_bar = DecoratedBox::new().class("toolbar").child(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new().class("grow search-wrap").child(
                    TextField::with_text(q_init)
                        .placeholder("Поиск треков и исполнителей (zaycev.net + sefon.pro)...")
                        .prefix(Icon::new(icons::SEARCH).class("search-icon"))
                        .on_change(move |s| st.online_query.set(s.to_string()))
                        .on_submit(move |s| run_search(st, s.to_string())),
                ),
            )
            .child(
                Button::new("Найти")
                    .icon(icons::SEARCH)
                    .class("btn-primary")
                    .on_click(move || {
                        let q = st.online_query.get_untracked();
                        run_search(st, q);
                    }),
            )
            .child(icon_button_sm(icons::REFRESH, "Обновить", move || {
                let q = st.online_query.get_untracked();
                run_search(st, q);
            })),
    );

    let cats_bar = Reactive::new(move || -> Vec<W> {
        let cats = st.online_categories.get();
        let active = st.online_category.get();
        if cats.is_empty() {
            return vec![];
        }
        let mut row = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center);
        for (id, name) in cats {
            let is_on = id == active;
            let id_click = id.clone();
            row = row.child(
                GestureDetector::new()
                    .on_click(move || {
                        st.online_query.set(String::new());
                        load_category(st, id_click.clone());
                    })
                    .child(
                        DecoratedBox::new()
                            .class(if is_on { "chip active" } else { "chip" })
                            .child(Text::new(name).class(if is_on {
                                "chip-text active"
                            } else {
                                "chip-text"
                            })),
                    ),
            );
        }
        vec![Box::new(
            DecoratedBox::new()
                .class("cats-bar")
                .child(ScrollView::new().horizontal().child(row)),
        )]
    });

    let results = Reactive::new(move || -> Vec<W> {
        let loading = st.online_loading.get();
        let items = st.online_tracks.get();
        let busy_id = st.online_busy_id.get();

        if loading && items.is_empty() {
            return vec![Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Text::new("Загружаю треки из Rhai-плагина...").class("empty-text"),
                )),
            )];
        }

        if items.is_empty() {
            return vec![Box::new(
                DecoratedBox::new().class("empty").child(center(
                    Column::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::PUBLIC).class("empty-icon"))
                        .child(Text::new("Введите название трека или выберите жанр выше").class("empty-text")),
                )),
            )];
        }

        let mut col = Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .class("track-list");

        for t in items {
            let is_busy = busy_id.as_deref() == Some(t.id.as_str());
            let dl_path = music::downloaded(&t);
            let t_play = t.clone();
            let t_dl = t.clone();
            let dur = if t.duration > 0.0 {
                format_time(t.duration)
            } else {
                String::new()
            };

            let mut right = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center);
            if let Some(p) = dl_path.clone() {
                right = right
                    .child(
                        DecoratedBox::new()
                            .class("pill-ok")
                            .child(Text::new("Скачан").class("pill-ok-text")),
                    )
                    .child(icon_button_sm(icons::PLAYLIST_ADD, "В плейлист", move || {
                        st.playlist_picker_track.set(Some(p.clone()));
                    }));
            } else {
                right = right.child(icon_button_sm(icons::DOWNLOAD, "Скачать в библиотеку", move || {
                    download_track(st, t_dl.clone());
                }));
            }
            right = right.child(Text::new(if is_busy { "..." } else { &dur }).class("row-dur"));

            let row = DecoratedBox::new().class("track-row").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        GestureDetector::new()
                            .on_click(move || stream_track(st, t_play.clone()))
                            .child(
                                DecoratedBox::new().class("row-icon-box").child(
                                    center(Icon::new(icons::PLAY).class("row-icon")),
                                ),
                            ),
                    )
                    .child(
                        DecoratedBox::new().class("grow").child(
                            Column::new()
                                .gap(2.0)
                                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .child(Text::new(t.title).max_lines(1).class("row-title"))
                                .child(Text::new(t.artist).max_lines(1).class("row-sub")),
                        ),
                    )
                    .child(right),
            );
            col = col.child(row);
        }

        vec![Box::new(ScrollView::new().vertical().child(col))]
    });

    Box::new(
        Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(search_bar)
            .child(cats_bar)
            .child(DecoratedBox::new().class("grow").child(results)),
    )
}
