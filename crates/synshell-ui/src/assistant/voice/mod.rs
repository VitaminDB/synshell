use std::result::Result;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use syn_assist_voice::{Phase, VisHandle, VoiceConfig, VoiceEvent};
use syngui::prelude::*;
use syngui::widgets::visual::canvas::Canvas;
use syngui::widgets::visual::MarkdownView;
use syngui::widgets::Stack;

use crate::ui::{icon, rx};

use super::media::{autoplay, results_view};
use super::view::{confirm_card, progress_row};
use super::{ask, popup_open, shared, stop, tip, Panel, CALL_END, KEYBOARD, MIC, MIC_OFF, STOP};

fn listener(p: Panel) -> syn_assist_voice::Listener {
    Arc::new(move |ev: VoiceEvent| {
        run_on_main_thread(move || {
            if !popup_open() && syn_assist_voice::conversation_running() {
                syn_assist_voice::stop_conversation();
            }
            match ev {
                VoiceEvent::Phase(ph) => {
                    p.phase.set(ph);
                    if ph == Phase::Listening {
                        autoplay(p);
                    }
                }
                VoiceEvent::Vis(v) => p.vis.set(v),
                VoiceEvent::Heard(t) => p.heard.set(t),
                VoiceEvent::Speaking(on) => p.speaking.set(on),
                VoiceEvent::Error(e) => p.note.set(Some(e)),
                VoiceEvent::Stopped => {
                    if p.note.get_untracked().is_none() {
                        p.voice_open.set(false);
                    }
                }
            }
        });
    })
}

fn turn(p: Panel) -> syn_assist_voice::Turn {
    Arc::new(move |text: String| -> Result<String, String> {
        let (tx, rx) = channel::<Result<String, String>>();
        *shared().turn.lock().unwrap() = Some(tx);
        run_on_main_thread(move || ask(p, text, true));
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(String::new()),
            }
        }
    })
}

pub(super) fn start_voice(p: Panel) {
    p.voice_open.set(true);
    p.note.set(None);
    p.heard.set(String::new());
    p.muted.set(false);
    syn_assist_voice::set_muted(false);
    syn_assist_voice::start_conversation(VoiceConfig::load(), turn(p), listener(p));
}

pub(super) fn stop_voice(p: Panel) {
    syn_assist_voice::stop_conversation();
    if let Some(tx) = shared().turn.lock().unwrap().take() {
        let _ = tx.send(Err(String::new()));
    }
    p.voice_open.set(false);
    p.note.set(None);
}

pub(super) fn speak(p: Panel, text: String) {
    p.speaking.set(true);
    syn_assist_voice::speak(
        VoiceConfig::load(),
        text,
        Arc::new(move |_: Result<(), String>| run_on_main_thread(move || p.speaking.set(false))),
    );
}

pub(super) fn toggle_dictation(p: Panel) {
    if syn_assist_voice::dictating() {
        syn_assist_voice::toggle_dictation(VoiceConfig::load(), listener(p), Arc::new(|_| {}));
        return;
    }
    p.dictating.set(true);
    let started = syn_assist_voice::toggle_dictation(
        VoiceConfig::load(),
        listener(p),
        Arc::new(move |r: Result<String, String>| {
            run_on_main_thread(move || {
                p.dictating.set(false);
                match r {
                    Ok(t) if !t.is_empty() => {
                        let prev = p.query.get_untracked();
                        p.query.set(if prev.trim().is_empty() { t } else { format!("{} {t}", prev.trim_end()) });
                        p.input_rev.set(p.input_rev.get_untracked() + 1);
                    }
                    Ok(_) => {}
                    Err(e) => p.note.set(Some(e)),
                }
            });
        }),
    );
    if !started {
        p.dictating.set(false);
    }
}

fn aura(handle: Option<VisHandle>, phase: Phase) -> Box<dyn Widget> {
    let prev: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(vec![0.0; 24]));
    Box::new(
        Canvas::new(move |ctx, t| {
            let accent = ctx.mss_accent().unwrap_or_else(|| Color::from_hex("#3B82F6"));
            let (cx, cy) = (ctx.width() * 0.5, ctx.height() * 0.5);
            let inner = 30.0;
            let outer = ctx.width().min(ctx.height()) * 0.5 - 4.0;
            let target = match (&handle, phase) {
                (Some(h), Phase::Listening) => h.snapshot_bars(24),
                _ => vec![0.0; 24],
            };
            let mut bars = prev.lock().unwrap_or_else(|e| e.into_inner());
            for (i, v) in target.iter().enumerate() {
                bars[i] += (v - bars[i]) * 0.3;
            }
            match phase {
                Phase::Listening => {
                    let n = bars.len() as f32;
                    for (i, v) in bars.iter().enumerate() {
                        let a = (i as f32 / n) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                        let r0 = inner + 6.0;
                        let r1 = r0 + (outer - r0 - 2.0) * v.clamp(0.0, 1.0);
                        ctx.set_stroke_width(3.0);
                        ctx.set_color(accent.with_alpha(0.5 + v.clamp(0.0, 1.0) * 0.5));
                        ctx.draw_line(cx + a.cos() * r0, cy + a.sin() * r0, cx + a.cos() * r1, cy + a.sin() * r1);
                    }
                }
                Phase::Speaking => {
                    for i in 0..3 {
                        let p = ((t / 1.5) + i as f32 / 3.0).fract();
                        ctx.set_stroke_width(2.0 + (1.0 - p) * 3.0);
                        ctx.set_color(accent.with_alpha((1.0 - p) * 0.6));
                        ctx.stroke_circle(cx, cy, inner + (outer - inner) * p);
                    }
                }
                Phase::Off => {}
                _ => {
                    for i in 0..2 {
                        let start = t * 2.0 + i as f32 * 2.6;
                        ctx.set_stroke_width(3.0);
                        ctx.set_color(accent.with_alpha(0.75));
                        ctx.draw_arc(cx, cy, inner + 10.0 + i as f32 * 10.0, start, start + 1.4);
                    }
                }
            }
            ctx.set_color(accent.with_alpha(0.25));
            ctx.fill_circle(cx, cy, inner + 4.0);
            ctx.set_color(accent);
            ctx.fill_circle(cx, cy, inner - 2.0);
        })
        .size(140.0, 140.0)
        .animated(true)
        .class("assist-aura"),
    )
}

pub(super) fn voice_stage(p: Panel) -> Box<dyn Widget> {
    let stage = rx(move || {
        let handle = p.vis.get().filter(|_| !p.held.get());
        let phase = p.phase.get();
        let muted = p.muted.get();
        let (glyph, label) = match phase {
            Phase::Speaking => (STOP, t!("Остановить озвучку")),
            Phase::Listening if muted => (MIC_OFF, t!("Включить микрофон")),
            Phase::Listening => (MIC, t!("Выключить микрофон")),
            Phase::Thinking => (STOP, t!("Прервать ответ")),
            _ => (MIC, t!("Подождите…")),
        };
        let btn = Button::new("").icon(glyph).class("btn assist-center").on_click(move || match phase {
            Phase::Speaking => syn_assist_voice::stop_speaking(),
            Phase::Listening => {
                syn_assist_voice::set_muted(!muted);
                p.muted.set(!muted);
            }
            Phase::Thinking => stop(p),
            _ => {}
        });
        Box::new(
            DecoratedBox::new().class("assist-aura-wrap").child(
                Stack::new().clip(false).child(aura(handle, phase)).child(
                    Column::new()
                        .main_axis_alignment(MainAxisAlignment::Center)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .class("assist-aura-wrap")
                        .child(tip(btn, label)),
                ),
            ),
        )
    });
    let status = rx(move || {
        let phase = p.phase.get();
        let muted = p.muted.get();
        let text = if let Some(n) = p.note.get() {
            n
        } else if p.held.get() && phase == Phase::Listening {
            t!("Играет — микрофон на паузе").to_string()
        } else {
            match phase {
                Phase::Off => t!("Голосовой режим выключен").to_string(),
                Phase::Starting => t!("Включаю микрофон…").to_string(),
                Phase::Listening if muted => t!("Микрофон выключен").to_string(),
                Phase::Listening => t!("Слушаю…").to_string(),
                Phase::Transcribing => t!("Распознаю…").to_string(),
                Phase::Thinking => t!("Думаю…").to_string(),
                Phase::Speaking => t!("Говорю…").to_string(),
            }
        };
        Box::new(Text::new(text).max_lines(2).class("assist-voice-status"))
    });
    let transcript = rx(move || {
        let heard = p.heard.get();
        let answer = p.answer.get();
        let tool = p.tool.get();
        let confirm = p.confirm.get();
        let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
        if !heard.is_empty() {
            col = col.child(Row::new().main_axis_alignment(MainAxisAlignment::End).child(DecoratedBox::new().class("assist-heard").child(Text::new(heard).class("assist-heard-text"))));
        }
        if let Some(s) = confirm {
            col = col.child(confirm_card(p, s));
        } else if let Some(t) = tool.filter(|_| p.busy.get() && answer.is_empty()) {
            col = col.child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(icon("\u{E869}").class("assist-tool-icon"))
                    .child(Text::new(t).max_lines(1).class("assist-tool grow")),
            );
            if let Some((frac, label)) = p.tool_progress.get() {
                col = col.child(progress_row(frac, &label));
            }
        }
        if !answer.is_empty() {
            col = col.child(
                ScrollView::new()
                    .vertical()
                    .follow_end(true)
                    .class("assist-voice-scroll")
                    .child(MarkdownView::new(answer).selectable(true).class("assist-answer")),
            );
        }
        let results = p.results.get();
        if !results.is_empty() {
            col = col.child(results_view(results, false));
        }
        Box::new(col)
    });
    let actions = rx(move || {
        let muted = p.muted.get();
        let speaking = p.speaking.get();
        let mut row = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).main_axis_alignment(MainAxisAlignment::Center);
        row = row.child(tip(
            Button::new("")
                .icon(if muted { MIC_OFF } else { MIC })
                .class(if muted { "btn assist-act off" } else { "btn assist-act" })
                .on_click(move || {
                    syn_assist_voice::set_muted(!muted);
                    p.muted.set(!muted);
                }),
            if muted { t!("Включить микрофон") } else { t!("Выключить микрофон") },
        ));
        if speaking {
            row = row.child(tip(Button::new("").icon(STOP).class("btn assist-act").on_click(|| syn_assist_voice::stop_speaking()), t!("Замолчать")));
        }
        row = row.child(tip(Button::new("").icon(KEYBOARD).class("btn assist-act").on_click(move || stop_voice(p)), t!("Вернуться к тексту")));
        row = row.child(tip(Button::new("").icon(CALL_END).class("btn assist-act end").on_click(move || stop_voice(p)), t!("Завершить")));
        Box::new(row)
    });
    Box::new(
        Column::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("assist-voice")
            .child(stage)
            .child(status)
            .child(DecoratedBox::new().class("assist-voice-body").child(transcript))
            .child(actions),
    )
}
