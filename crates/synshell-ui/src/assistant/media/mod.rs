use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use syngui::prelude::*;
use syngui::widgets::containers::Positioned;
use syngui::widgets::{Chip, Stack};

use crate::ui::{icon, rx};

use super::{panel, tip, Panel, ATTACH, AUDIO, CLOSE, PDF, PLAY};

const THUMB: f32 = 72.0;

static AUTOPLAY: AtomicBool = AtomicBool::new(false);

thread_local! {
    static AUDIO_PLAYER: std::cell::RefCell<Option<(std::path::PathBuf, syngui::audio::AudioPlayer)>> = const { std::cell::RefCell::new(None) };
    static VIDEO_PLAYER: std::cell::RefCell<Option<(std::path::PathBuf, Arc<Mutex<syngui::video::VideoPlayer>>)>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn set_autoplay(v: bool) {
    AUTOPLAY.store(v, Ordering::Release);
}

pub(super) fn is_video(path: &std::path::Path) -> bool {
    syn_assist::attach::kind(path) == syn_assist::attach::Kind::Video
}

fn is_image(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic")
}

fn video_poster(path: &std::path::Path) -> Option<std::path::PathBuf> {
    thread_local! {
        static REV: std::cell::Cell<Option<RwSignal<u64>>> = const { std::cell::Cell::new(None) };
    }
    let rev = REV.with(|r| match r.get() {
        Some(v) => v,
        None => {
            let v = use_signal(0u64);
            r.set(Some(v));
            synshell_common::thumbs::set_notify(move || run_on_main_thread(move || v.set(v.get_untracked() + 1)));
            v
        }
    });
    rev.get();
    let mtime = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    synshell_common::thumbs::get(path, "video/mp4", mtime, 256)
}

fn media_rev() -> RwSignal<u64> {
    thread_local! {
        static REV: std::cell::Cell<Option<RwSignal<u64>>> = const { std::cell::Cell::new(None) };
    }
    REV.with(|r| match r.get() {
        Some(v) => v,
        None => {
            let v = use_signal(0u64);
            r.set(Some(v));
            v
        }
    })
}

fn bump_media() {
    let r = media_rev();
    r.set(r.get_untracked() + 1);
}

pub(super) fn stop_media() {
    if let Some((_, p)) = AUDIO_PLAYER.with(|a| a.borrow_mut().take()) {
        p.stop();
    }
    VIDEO_PLAYER.with(|v| v.borrow_mut().take());
    set_held(false);
}

fn set_held(held: bool) {
    syn_assist_voice::set_held(held);
    let p = panel();
    if p.held.get_untracked() != held {
        p.held.set(held);
    }
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn play_audio(path: &std::path::Path) {
    stop_media();
    if let Some(pcm) = decode_stereo(path) {
        if let Ok(pl) = syngui::audio::AudioPlayer::start_stereo(pcm, 48_000) {
            AUDIO_PLAYER.with(|a| *a.borrow_mut() = Some((path.to_path_buf(), pl)));
            syngui_layer::add_timer(Duration::from_millis(250), move || {
                bump_media();
                let playing = AUDIO_PLAYER.with(|a| a.borrow().as_ref().is_some_and(|(_, pl)| !pl.is_done()));
                playing.then_some(Duration::from_millis(250))
            });
        }
    }
    hold_mic_while_playing();
    bump_media();
}

fn play_video(path: &std::path::Path) {
    stop_media();
    match syngui::video::VideoPlayer::open_with_hwaccel(&path.to_string_lossy(), syngui::video::HwAccel::platform_default()) {
        Ok(pl) => VIDEO_PLAYER.with(|v| *v.borrow_mut() = Some((path.to_path_buf(), Arc::new(Mutex::new(pl))))),
        Err(_) => {
            let _ = std::process::Command::new("xdg-open").arg(path).spawn();
        }
    }
    hold_mic_while_playing();
    bump_media();
}

fn media_playing() -> bool {
    let audio = AUDIO_PLAYER.with(|a| a.borrow().as_ref().is_some_and(|(_, pl)| !pl.is_paused() && !pl.is_done()));
    let video = VIDEO_PLAYER.with(|v| v.borrow().as_ref().is_some_and(|(_, pl)| pl.lock().is_ok_and(|pl| !pl.is_paused() && !pl.is_ended())));
    audio || video
}

fn hold_mic_while_playing() {
    thread_local! {
        static WATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    set_held(media_playing());
    if WATCHING.with(|w| w.replace(true)) {
        return;
    }
    syngui_layer::add_timer(Duration::from_millis(250), || {
        let playing = media_playing();
        set_held(playing);
        if !playing {
            WATCHING.with(|w| w.set(false));
        }
        playing.then_some(Duration::from_millis(250))
    });
}

pub(super) fn autoplay(p: Panel) {
    if !AUTOPLAY.swap(false, Ordering::AcqRel) {
        return;
    }
    let results = p.results.get_untracked();
    if let Some(f) = results.iter().find(|f| is_video(f)) {
        play_video(f);
    } else if let Some(f) = results.iter().find(|f| syn_assist::attach::kind(f) == syn_assist::attach::Kind::Audio) {
        play_audio(f);
    }
}

fn decode_stereo(path: &std::path::Path) -> Option<Arc<[f32]>> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    Some(
        out.stdout
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect::<Vec<_>>()
            .into(),
    )
}

fn audio_row(path: std::path::PathBuf) -> Box<dyn Widget> {
    let rev = media_rev();
    Box::new(rx(move || {
        rev.get();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let state = AUDIO_PLAYER.with(|a| {
            a.borrow()
                .as_ref()
                .filter(|(p, _)| *p == path)
                .map(|(_, pl)| (pl.position_seconds(), pl.duration_seconds(), pl.is_paused() || pl.is_done()))
        });
        let (pos, dur, paused) = state.unwrap_or((0.0, 0.0, true));
        let p1 = path.clone();
        let toggle = Button::new("").icon(if paused { PLAY } else { "\u{E034}" }).class("btn assist-mic send").on_click(move || {
            let mine = AUDIO_PLAYER.with(|a| a.borrow().as_ref().is_some_and(|(p, _)| *p == p1));
            if mine {
                AUDIO_PLAYER.with(|a| {
                    if let Some((_, pl)) = a.borrow().as_ref() {
                        if pl.is_done() {
                            let _ = pl.seek_seconds(0.0);
                            pl.resume();
                        } else if pl.is_paused() {
                            pl.resume();
                        } else {
                            pl.pause();
                        }
                    }
                });
            } else {
                play_audio(&p1);
            }
            hold_mic_while_playing();
            bump_media();
        });
        let p2 = path.clone();
        let slider = Slider::new().range(0.0, dur.max(0.01) as f32).value(pos as f32).on_change(move |v| {
            AUDIO_PLAYER.with(|a| {
                if let Some((p, pl)) = a.borrow().as_ref() {
                    if *p == p2 {
                        let _ = pl.seek_seconds(v as f64);
                    }
                }
            });
        });
        Box::new(
            DecoratedBox::new().class("assist-audio").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(toggle)
                    .child(
                        Column::new()
                            .gap(2.0)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .class("grow")
                            .child(Text::new(name).max_lines(1).class("assist-audio-name"))
                            .child(slider),
                    )
                    .child(Text::new(if dur > 0.0 { format!("{} / {}", fmt_time(pos), fmt_time(dur)) } else { String::new() }).class("assist-hint")),
            ),
        ) as Box<dyn Widget>
    }))
}

fn video_tile(path: std::path::PathBuf) -> Box<dyn Widget> {
    let rev = media_rev();
    Box::new(rx(move || {
        rev.get();
        let playing = VIDEO_PLAYER.with(|v| v.borrow().as_ref().filter(|(p, _)| *p == path).map(|(_, pl)| pl.clone()));
        if let Some(pl) = playing {
            return Box::new(DecoratedBox::new().class("assist-video").child(syngui::widgets::visual::video_view::VideoPlayerView::file(pl).compact(true).build())) as Box<dyn Widget>;
        }
        let poster: Box<dyn Widget> = match video_poster(&path) {
            Some(p) => Box::new(Image::new(p.to_string_lossy()).fit(ImageFit::Cover).class("assist-video")),
            None => Box::new(DecoratedBox::new().class("assist-video assist-thumb-empty")),
        };
        let play = Column::new()
            .main_axis_alignment(MainAxisAlignment::Center)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("assist-video")
            .child(DecoratedBox::new().class("assist-play big").child(icon(PLAY).class("assist-play-ic")));
        let p = path.clone();
        Box::new(
            crate::ui::InputArea::new(DecoratedBox::new().child(Stack::new().child(poster).child(play)).class("assist-video-box").clip(true))
                .pointer()
                .on_click(move |b, _, _| {
                    if b != syngui::input::MouseButton::Left {
                        return;
                    }
                    play_video(&p);
                }),
        ) as Box<dyn Widget>
    }))
}

pub(super) fn attachments_row(p: Panel) -> Box<dyn Widget> {
    Box::new(rx(move || {
        let files = p.attachments.get();
        if files.is_empty() {
            return Box::new(Row::new()) as Box<dyn Widget>;
        }
        let remove = move |i: usize| {
            let mut v = p.attachments.get_untracked();
            if i < v.len() {
                v.remove(i);
            }
            p.attachments.set(v);
        };
        let mut row = Flex::new().direction(FlexDirection::Row).wrap().gap(8.0);
        for (i, f) in files.iter().enumerate().filter(|(_, f)| is_image(f)) {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let thumb = Stack::new()
                .child(Image::new(f.to_string_lossy()).fit(ImageFit::Cover).class("assist-thumb"))
                .child(Positioned::new(Button::new("").icon(CLOSE).class("btn assist-thumb-x").on_click(move || remove(i))).at(THUMB - 26.0, 4.0));
            row = row.child(tip(DecoratedBox::new().child(thumb).class("assist-thumb-box").clip(true), name));
        }
        for (i, f) in files.iter().enumerate().filter(|(_, f)| is_video(f)) {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let poster: Box<dyn Widget> = match video_poster(f) {
                Some(p) => Box::new(Image::new(p.to_string_lossy()).fit(ImageFit::Cover).class("assist-thumb")),
                None => Box::new(DecoratedBox::new().class("assist-thumb assist-thumb-empty")),
            };
            let play = Column::new()
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .class("assist-thumb")
                .child(DecoratedBox::new().class("assist-play").child(icon(PLAY).class("assist-play-ic")));
            let thumb = Stack::new()
                .child(poster)
                .child(play)
                .child(Positioned::new(Button::new("").icon(CLOSE).class("btn assist-thumb-x").on_click(move || remove(i))).at(THUMB - 26.0, 4.0));
            row = row.child(tip(DecoratedBox::new().child(thumb).class("assist-thumb-box").clip(true), name));
        }
        for (i, f) in files.iter().enumerate().filter(|(_, f)| !is_image(f) && !is_video(f)) {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.to_string_lossy().into_owned());
            let glyph = match syn_assist::attach::kind(f) {
                syn_assist::attach::Kind::Audio => AUDIO,
                syn_assist::attach::Kind::Pdf => PDF,
                _ => ATTACH,
            };
            row = row.child(Chip::new(name).icon(glyph).deletable().on_delete(move || remove(i)).class("assist-att"));
        }
        Box::new(DecoratedBox::new().child(row).class("assist-atts"))
    }))
}

pub(super) fn results_view(results: Vec<std::path::PathBuf>, indent: bool) -> Box<dyn Widget> {
    let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut row = Flex::new().direction(FlexDirection::Row).wrap().gap(8.0);
    let mut tiles = false;
    for f in results {
        let open = f.clone();
        if is_video(&f) {
            col = col.child(video_tile(f.clone()));
            continue;
        }
        if syn_assist::attach::kind(&f) == syn_assist::attach::Kind::Audio {
            col = col.child(audio_row(f.clone()));
            continue;
        }
        tiles = true;
        let tile: Box<dyn Widget> = if is_image(&f) {
            Box::new(DecoratedBox::new().child(Image::new(f.to_string_lossy()).fit(ImageFit::Cover).class("assist-result-img")).class("assist-result").clip(true))
        } else {
            let glyph = if syn_assist::attach::kind(&f) == syn_assist::attach::Kind::Audio { AUDIO } else { ATTACH };
            Box::new(Chip::new(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).icon(glyph).class("assist-att"))
        };
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        row = row.child(tip(
            crate::ui::InputArea::new(tile).pointer().on_click(move |b, _, _| {
                if b == syngui::input::MouseButton::Left {
                    let _ = std::process::Command::new("xdg-open").arg(&open).spawn();
                }
            }),
            name,
        ));
    }
    if tiles {
        col = col.child(row);
    }
    Box::new(DecoratedBox::new().child(col).class(if indent { "assist-results" } else { "assist-results flat" }))
}
