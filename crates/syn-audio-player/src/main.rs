mod ai;
mod chrome;
mod instance;
mod library;
mod player;
mod playlists;
mod plugins;
mod ratings;
mod settings;
mod state;
mod ui;

use std::path::PathBuf;

use syngui::prelude::*;
use synshell_common::Config;

use crate::state::{Page, St};

fn input_of(arg: &str) -> PathBuf {
    match arg.strip_prefix("file://") {
        Some(p) => PathBuf::from(percent_decode(p)),
        None => PathBuf::from(arg),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "syn_audio_player=info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    synshell_common::i18n::init(&synshell_common::catalogs!("../i18n"));
    synaptixd::set_label(Some("Музыка · ИИ-плеер"));

    let mut files: Vec<PathBuf> = Vec::new();
    let mut shot: Option<String> = None;
    let mut size = (1180u32, 760u32);
    let mut scale = 1.0f64;
    let mut page = String::from("library");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{}", t!("syn-audio-player [ФАЙЛ|URI …]"));
                return;
            }
            "--screenshot" => shot = args.next(),
            "--size" => {
                if let Some((w, h)) = args.next().as_deref().and_then(|s| s.split_once('x')) {
                    size = (w.parse().unwrap_or(size.0), h.parse().unwrap_or(size.1));
                }
            }
            "--scale" => scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(scale),
            "--page" => page = args.next().unwrap_or(page),
            _ => files.push(input_of(&a)),
        }
    }

    let (cfg, _) = Config::load();
    let mss = theme(&cfg);
    if let Some(out) = shot {
        std::process::exit(screenshot(&out, &mss, size, scale, &page));
    }

    let single_instance = settings::get().single_instance;
    let instance_lock = if single_instance {
        match instance::acquire(&files) {
            instance::Acquire::Forwarded => return,
            instance::Acquire::Primary(lock) => Some(std::sync::Mutex::new(lock)),
        }
    } else {
        None
    };

    let win = use_signal(syngui::window::WindowState::default());
    let init_size = if chrome::is_phone() { (420u32, 740u32) } else { (1180u32, 760u32) };
    App::new()
        .title(t!("Музыка"))
        .app_id("syn-audio-player")
        .size(init_size.0, init_size.1)
        .min_size(640, 480)
        .frameless()
        .transparent(true)
        .background(Color::from_srgb(0, 0, 0, 0.0))
        .fullscreen(chrome::start_fullscreen())
        .with_window_state(win)
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .with_live_styles(synshell_common::live::styles(mss.clone(), theme))
        .run(move |_| {
            let st = St::new(!files.is_empty(), win);
            if let Some(lock_cell) = &instance_lock {
                if let Ok(mut lock) = lock_cell.lock() {
                    instance::start_listener(&mut lock, st);
                }
            }
            chrome::follow_window(st);
            player::start_ticker(st);
            ai::refresh_models(st);
            if files.is_empty() {
                player::rescan(st);
            } else {
                st.tracks
                    .set(files.iter().cloned().map(library::Track::from_path).collect());
                st.queue.set(files.clone());
                player::play_path(st, files[0].clone());
                player::probe_all(st, files.clone());
            }
            ui::root(st)
        });
}

fn screenshot(out: &str, mss: &str, size: (u32, u32), scale: f64, page: &str) -> i32 {
    use std::cell::Cell;
    let target_page = match page {
        "player" | "now" => Page::NowPlaying,
        "ai" => Page::AiStudio,
        "online" => Page::Online,
        "settings" => Page::Settings,
        _ => Page::Library,
    };
    let st_cell: std::rc::Rc<Cell<Option<St>>> = Default::default();
    let st_out = st_cell.clone();
    let done = Cell::new(false);
    let opts = syngui::shot::ShotOptions {
        ready: Some(Box::new(move || {
            let Some(st) = st_cell.get() else {
                return false;
            };
            if done.get() {
                return true;
            }
            let tracks = st.tracks.get_untracked();
            if st.scanning.get_untracked() {
                return false;
            }
            if let Some(t) = tracks.first() {
                let cover = syngui::video::probe_audio(&t.path.to_string_lossy())
                    .ok()
                    .and_then(|m| m.cover);
                st.current.set(Some(t.path.clone()));
                st.cover.set(cover.map(std::sync::Arc::new));
                st.dur.set(t.duration.max(180.0));
                st.pos.set(t.duration.max(180.0) * 0.35);
            }
            st.page.set(target_page.clone());
            done.set(true);
            true
        })),
        settle: std::time::Duration::from_millis(600),
        timeout: std::time::Duration::from_secs(20),
        ..Default::default()
    };
    let r = syngui::shot::render_png_with(
        move || {
            let st = St::new(
                false,
                use_signal(syngui::window::WindowState {
                    focused: true,
                    ..Default::default()
                }),
            );
            st_out.set(Some(st));
            player::rescan(st);
            ui::root(st)
        },
        mss,
        size,
        scale,
        out,
        opts,
    );
    match r {
        Ok((w, h)) => {
            println!("{out}: {w}x{h}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn theme(cfg: &Config) -> String {
    let radius = synshell_common::style::px(cfg.decorations.corner_radius.max(0.0));
    synshell_common::style::AppStyle::new(cfg, "syn-audio-player")
        .vars(&[
            ("window-radius", radius),
            ("accent-soft", "rgba(99, 102, 241, 0.16)".into()),
            ("ok", "#2ECC71".into()),
            ("ok-soft", "rgba(46, 204, 113, 0.16)".into()),
            ("scrim", "rgba(0, 0, 0, 0.56)".into()),
        ])
        .font_selector("Text, Button, TextField, MultilineEdit")
        .base(include_str!("../styles/syn-audio-player.mss"))
        .build()
}
