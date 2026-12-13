use std::cell::Cell;
use std::rc::Rc;

use syngui::overlay::{ControlsSide, SystemWindowControls, WindowDragRegion, WindowResizeRegion};
use syngui::prelude::*;
use syngui::widgets::*;

use crate::state::{Page, St};
use crate::ui::{icon_button, icons};

type W = Box<dyn Widget>;

pub fn is_phone() -> bool {
    std::env::var("SYNSHELL_FORM_FACTOR").is_ok_and(|v| v == "phone")
}

pub fn start_fullscreen() -> bool {
    let s = crate::settings::get();
    s.fullscreen || is_phone()
}

pub fn set_fullscreen(st: St, on: bool) {
    if st.fs.get_untracked() != on {
        st.fs.set(on);
    }
    syngui::signal::set_fullscreen(on);
    let updated = crate::settings::update(|s| s.fullscreen = on);
    st.settings.set(updated);
}

pub fn toggle_fullscreen(st: St) {
    set_fullscreen(st, !st.fs.get_untracked());
}

pub fn follow_window(st: St) {
    let last: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    create_effect(move || {
        let v = st.window.get().fullscreen;
        let prev = last.replace(Some(v));
        if prev.is_none() || prev == Some(v) {
            return;
        }
        if st.fs.get_untracked() != v {
            st.fs.set(v);
        }
        let updated = crate::settings::update(|s| s.fullscreen = v);
        st.settings.set(updated);
    });
}

pub fn has_controls() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

pub fn controls(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        if !has_controls() || st.fs.get() {
            return vec![];
        }
        let w = st.window.get();
        vec![Box::new(
            DecoratedBox::new().class("window-controls").child(
                SystemWindowControls::new(ControlsSide::Right)
                    .maximized(w.maximized)
                    .active(w.focused),
            ),
        )]
    }))
}

pub fn drag<M>(child: impl IntoWidget<M>) -> W {
    if !has_controls() {
        return Box::new(DecoratedBox::new().class("grow drag").child(child));
    }
    Box::new(
        DecoratedBox::new().class("grow drag").child(
            WindowDragRegion::new().child(DecoratedBox::new().class("drag-space").child(child)),
        ),
    )
}

pub fn fullscreen_button(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let (icon, tip) = if st.fs.get() {
            (icons::FULLSCREEN_EXIT, t!("Выйти из полноэкранного режима (F11)"))
        } else {
            (icons::FULLSCREEN, t!("Во весь экран (F11)"))
        };
        vec![icon_button(icon, &tip, move || toggle_fullscreen(st))]
    }))
}

pub fn frame(st: St, inner: impl Widget + 'static) -> W {
    let phone = is_phone();
    let keys = EventHook::new()
        .on_key_down(move |k, m| {
            if m.ctrl || m.alt || m.meta {
                return KeyReply::Ignore;
            }
            match k {
                Key::Escape if st.fs.get_untracked() => {
                    set_fullscreen(st, false);
                    KeyReply::Handled
                }
                Key::Escape if st.page.get_untracked() == Page::NowPlaying => {
                    st.page.set(st.prev_page.get_untracked());
                    KeyReply::Handled
                }
                Key::Escape if st.playlist_picker_track.get_untracked().is_some() => {
                    st.playlist_picker_track.set(None);
                    KeyReply::Handled
                }
                _ => KeyReply::Ignore,
            }
        })
        .child(inner);
    let frame = DecoratedBox::new()
        .class(if phone { "window-frame flat" } else { "window-frame" })
        .clip(true)
        .child(keys);
    Box::new(
        WindowResizeRegion::new()
            .over_content(true)
            .inset(5.0)
            .enabled(!phone)
            .child(frame),
    )
}
