use std::time::Duration;

use syn_assist_voice::Phase;
use syngui::prelude::*;
use syngui::widgets::input::MultilineTextEdit;
use syngui::widgets::visual::MarkdownView;

use crate::ui::{icon, rx};
use crate::ShellCtx;

use super::media::{attachments_row, results_view};
use super::voice::{speak, start_voice, toggle_dictation, voice_stage};
use super::{ask, close, open_window, panel, reply, stop, tip, Panel, ADD, ARROW_UP, ATTACH, CHECK, CLOSE, COPY, MIC, OPEN, SPARKLE, STOP, VOICE_CHAT, VOLUME_UP};

fn drop_zone() -> Box<dyn Widget> {
    Box::new(
        DecoratedBox::new().class("assist-drop").child(
            Column::new()
                .gap(6.0)
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(icon(ATTACH).class("assist-drop-ic"))
                .child(Text::new(t!("Отпустите, чтобы прикрепить")).class("assist-drop-title"))
                .child(Text::new(t!("Файлы, картинки, видео — вложениями, текст — в поле ввода")).class("assist-hint")),
        ),
    )
}

pub(super) fn confirm_card(p: Panel, summary: String) -> Column {
    Column::new()
        .gap(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .class("assist-confirm")
        .child(Text::new(t!("Разрешить действие?")).class("assist-confirm-title"))
        .child(Text::new(summary).max_lines(4).class("assist-confirm-sum"))
        .child(
            Row::new()
                .gap(8.0)
                .main_axis_alignment(MainAxisAlignment::End)
                .child(Button::new(t!("Отклонить")).class("btn").on_click(move || reply(p, false)))
                .child(Button::new(t!("Разрешить")).class("btn btn-primary").on_click(move || reply(p, true))),
        )
}

pub(super) fn progress_row(frac: Option<f32>, label: &str) -> Box<dyn Widget> {
    let bar = match frac {
        Some(f) => ProgressBar::new().value(f.clamp(0.0, 1.0)),
        None => ProgressBar::new().indeterminate(),
    }
    .class("assist-progress grow");
    let pct = frac.map(|f| format!("{:.0}%", f * 100.0)).unwrap_or_default();
    Box::new(
        Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .class("assist-progress-box")
            .child(Row::new().gap(8.0).child(Text::new(label.to_string()).max_lines(1).class("assist-hint grow")).child(Text::new(pct).class("assist-hint")))
            .child(bar),
    )
}

fn composer(p: Panel) -> Box<dyn Widget> {
    Box::new(rx(move || {
        let rev = p.input_rev.get();
        let q = p.query;
        let initial = q.get_untracked();
        let mic = rx(move || {
            let on = p.dictating.get();
            let phase = p.phase.get();
            let label = if on && phase == Phase::Transcribing {
                t!("Распознаю…")
            } else if on {
                t!("Говорите… нажмите ещё раз, чтобы закончить")
            } else {
                t!("Надиктовать")
            };
            tip(
                Button::new("")
                    .icon(if on { STOP } else { MIC })
                    .class(if on { "btn assist-mic rec on" } else { "btn assist-mic rec" })
                    .on_click(move || toggle_dictation(p)),
                label,
            )
        });
        let send = rx(move || {
            if p.busy.get() {
                tip(Button::new("").icon(STOP).class("btn assist-mic stop").on_click(move || stop(p)), t!("Остановить"))
            } else {
                // Пустой запрос — кнопка приглушена (вложения без текста — тоже запрос).
                let empty = p.query.get().trim().is_empty() && p.attachments.get().is_empty();
                tip(
                    Button::new("")
                        .icon(ARROW_UP)
                        .class(if empty { "btn assist-mic send empty" } else { "btn assist-mic send" })
                        .on_click(move || ask(p, p.query.get_untracked(), false)),
                    t!("Отправить (Enter)"),
                )
            }
        });
        let open_chat = rx(move || -> Box<dyn Widget> {
            if p.busy.get() {
                return Box::new(DecoratedBox::new());
            }
            tip(
                Button::new("").icon(OPEN).class("btn assist-mic open").on_click(move || open_window(p)),
                t!("Открыть чат в окне ассистента"),
            )
        });
        let top = Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .child(DecoratedBox::new().class("assist-brand").child(icon(SPARKLE).class("assist-brand-ic")))
            .child(
                MultilineTextEdit::new()
                    .text(initial)
                    .placeholder(t!("Спросите ассистента…"))
                    .rows(1)
                    .max_rows(6)
                    .auto_height(true)
                    .soft_wrap(true)
                    .submit_on_enter(true)
                    .autofocus(true)
                    .focus_token(rev)
                    .on_change(move |t| q.set(t.to_string()))
                    .on_submit(move |t| ask(p, t.to_string(), false))
                    .class("assist-input grow"),
            )
            .child(tip(Button::new("").icon(CLOSE).class("btn assist-mic close").on_click(close), t!("Закрыть (Esc)")));
        let bar = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("assist-bar")
            .child(tip(
                Button::new(t!("Голосом")).icon(VOICE_CHAT).class("btn assist-pill voice").on_click(move || start_voice(p)),
                t!("Голосовой разговор"),
            ))
            .child(open_chat)
            .child(DecoratedBox::new().class("grow"))
            .child(mic)
            .child(send);
        Box::new(
            Column::new()
                .gap(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(top)
                .child(attachments_row(p))
                .child(bar),
        )
    }))
}

fn col_is_empty(busy: bool, p: &Panel) -> bool {
    !busy
        && p.answer.get_untracked().is_empty()
        && p.last_query.get_untracked().is_empty()
        && p.confirm.get_untracked().is_none()
        && p.chat_id.get_untracked().is_none()
}

pub(super) fn view(_ctx: ShellCtx) -> impl Widget {
    let p = panel();
    let body = rx(move || {
        if p.voice_open.get() {
            return voice_stage(p);
        }
        if p.drag_over.get() {
            return drop_zone();
        }
        let last_query = p.last_query.get();
        let answer = p.answer.get();
        let busy = p.busy.get();
        let tool = p.tool.get();
        let confirm = p.confirm.get();
        let speaking = p.speaking.get();
        let copied = p.copied.get();
        let mut col = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
        if !last_query.is_empty() {
            col = col.child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::End)
                    .class("assist-user-row")
                    .child(DecoratedBox::new().class("assist-user-bubble").child(Text::new(last_query).max_lines(3).elide(Elide::End).class("assist-user-text"))),
            );
        }
        if let Some(s) = confirm {
            col = col.child(confirm_card(p, s));
        } else if let Some(t) = tool.filter(|_| busy && answer.is_empty()) {
            col = col.child(
                DecoratedBox::new().class("assist-tool-card").child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(icon("\u{E869}").class("assist-tool-icon"))
                        .child(Text::new(t).max_lines(1).elide(Elide::End).class("assist-tool grow"))
                        .child(CircularProgress::new().indeterminate().size(14.0).stroke_width(2.0).class("assist-spin")),
                ),
            );
            if let Some((frac, label)) = p.tool_progress.get() {
                col = col.child(progress_row(frac, &label));
            }
        } else if busy && answer.is_empty() {
            col = col.child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .class("assist-thinking")
                    .child(CircularProgress::new().indeterminate().size(16.0).stroke_width(2.0).class("assist-spin"))
                    .child(Text::new(t!("Думаю…")).class("assist-hint")),
            );
        }
        if !answer.is_empty() {
            col = col.child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Start)
                    .class("assist-msg")
                    .child(DecoratedBox::new().class("assist-avatar").child(icon(SPARKLE).class("assist-avatar-ic")))
                    .child(
                        DecoratedBox::new().class("assist-ai-bubble grow").child(
                            ScrollView::new()
                                .vertical()
                                .follow_end(true)
                                .class("assist-scroll")
                                .child(MarkdownView::new(answer.clone()).with_copy_code(true).selectable(true).class("assist-answer")),
                        ),
                    ),
            );
        }
        let results = p.results.get();
        if !results.is_empty() {
            col = col.child(results_view(results, true));
        }
        if !busy && p.chat_id.get().is_some() {
            let a1 = answer.clone();
            let a2 = answer.clone();
            let mut row = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center);
            if !answer.is_empty() {
                row = row.child(tip(
                    Button::new("")
                        .icon(if copied { CHECK } else { COPY })
                        .class(if copied { "btn assist-act small ok" } else { "btn assist-act small" })
                        .on_click(move || {
                            syngui::clipboard::copy(&a1);
                            p.copied.set(true);
                            syngui_layer::add_timer(Duration::from_millis(1600), move || {
                                p.copied.set(false);
                                None
                            });
                        }),
                    if copied { t!("Скопировано") } else { t!("Копировать") },
                ));
                if speaking {
                    row = row.child(tip(
                        Button::new("").icon(STOP).class("btn assist-act small").on_click(|| syn_assist_voice::stop_speaking()),
                        t!("Остановить озвучку"),
                    ));
                } else {
                    row = row.child(tip(
                        Button::new("")
                            .icon(VOLUME_UP)
                            .class("btn assist-act small")
                            .on_click(move || speak(p, syn_assist_voice::strip_markdown(&a2))),
                        t!("Прочитать вслух"),
                    ));
                }
            }
            row = row
                .child(DecoratedBox::new().class("grow"))
                .child(Button::new(t!("Новый вопрос")).icon(ADD).class("btn assist-ghost").on_click(move || {
                    p.chat_id.set(None);
                    p.last_query.set(String::new());
                    p.answer.set(String::new());
                    p.attachments.set(Vec::new());
                    p.results.set(Vec::new());
                    p.heard.set(String::new());
                    p.copied.set(false);
                    p.input_rev.set(p.input_rev.get_untracked() + 1);
                }))
                .child(Button::new(t!("Открыть чат")).icon(OPEN).class("btn btn-primary").on_click(move || open_window(p)));
            if !answer.is_empty() {
                col = col.child(DecoratedBox::new().class("assist-sep"));
            }
            col = col.child(row);
        }
        if col_is_empty(busy, &p) {
            let key = |k: &str, what: String| {
                Row::new()
                    .gap(5.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("assist-kbd").child(Text::new(k.to_string()).class("assist-kbd-text")))
                    .child(Text::new(what).class("assist-hint dim"))
            };
            return Box::new(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .class("assist-idle")
                    .child(icon(SPARKLE).class("assist-idle-ic"))
                    .child(Text::new(t!("Локальный ассистент: система, файлы, сеть, медиа")).max_lines(1).elide(Elide::End).class("assist-hint grow"))
                    .child(key("Shift+Enter", t!("перенос")))
                    .child(key("Esc", t!("закрыть"))),
            ) as Box<dyn Widget>;
        }
        Box::new(col)
    });
    Column::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(DecoratedBox::new().child(composer(p)).class("search-box assist-box"))
        .child(AnimatedSize::new(body).axis(AnimationAxis::Height).spring(420.0, 40.0).class("popup-morph"))
}
