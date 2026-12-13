use std::path::PathBuf;

use syngui::input::DragData;
use syngui::prelude::*;
use syngui::widgets::*;

use crate::ai::{AiJobState, ChatMessage, ChatRole, RecognizedStyle};
use crate::state::{Page, St};
use crate::ui::{center, icon_button_sm, icons, DRAG_TRACK, W};

pub fn view(st: St) -> W {
    let status_header = Reactive::new(move || -> Vec<W> {
        let s = st.settings.get();
        let radio = st.radio.get();
        let mut row = Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new().class("model-strip").child(
                    Row::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Text::new(format!("Музыка: {}", s.music_model)).class("model-chip"))
                        .child(
                            Text::new(if s.llm_thinking {
                                if s.llm_reasoning.trim().is_empty() {
                                    format!("LLM: {} · Thinking", s.llm_model)
                                } else {
                                    format!("LLM: {} · Thinking ({})", s.llm_model, s.llm_reasoning)
                                }
                            } else {
                                format!("LLM: {} · Instruct", s.llm_model)
                            })
                            .class("model-chip"),
                        )
                        .child(Text::new(format!("Слух: {}", s.recognition_model)).class("model-chip"))
                        .child(Text::new(format!("ASR: {}", s.asr_model)).class("model-chip")),
                ),
            )
            .child(DecoratedBox::new().class("grow"));

        if radio.active || radio.pregenerating {
            let buffer_ahead = s.max_auto_tracks.max(1) as usize;
            let sid_open = radio.session_id.clone();
            let pill_label = if radio.session_name.trim().is_empty() {
                format!(
                    "ИИ-радио · запас {}/{}",
                    radio.ready_queue.len(),
                    buffer_ahead
                )
            } else {
                format!(
                    "{} · запас {}/{}",
                    radio.session_name,
                    radio.ready_queue.len(),
                    buffer_ahead
                )
            };
            let title_node: W = if let Some(sid) = sid_open {
                Box::new(
                    GestureDetector::new()
                        .on_click(move || st.open_page(Page::Session(sid.clone())))
                        .child(Text::new(pill_label).class("radio-text")),
                )
            } else {
                Box::new(Text::new(pill_label).class("radio-text"))
            };
            row = row.child(
                DecoratedBox::new().class("radio-pill").child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::RADIO).class("radio-icon"))
                        .child(title_node)
                        .child(icon_button_sm(icons::STOP, "Остановить ИИ-радио", move || {
                            crate::ai::stop_radio(st);
                        })),
                ),
            );
        }

        row = row.child(icon_button_sm(icons::SETTINGS, "Настройки моделей и скиллов", move || {
            st.open_page(Page::Settings);
            if st.models.get_untracked().music.is_empty() && !st.models_loading.get_untracked() {
                crate::ai::refresh_models(st);
            }
        }));

        vec![Box::new(DecoratedBox::new().class("ai-header").child(row))]
    });

    let messages_view = Reactive::new(move || -> Vec<W> {
        let msgs = st.ai_messages.get();
        let mut col = Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .class("chat-list");
        for m in msgs {
            col = col.child(message_card(st, m));
        }
        vec![Box::new(ScrollView::new().vertical().child(col))]
    });

    let progress_card = Reactive::new(move || -> Vec<W> {
        let AiJobState::Working {
            stage,
            step,
            total,
            background,
        } = st.ai_job.get()
        else {
            return vec![];
        };
        let mut col = Column::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::AUTO_AWESOME).class("accent-icon"))
                    .child(
                        DecoratedBox::new().class("grow").child(
                            Text::new(stage).max_lines(2).class("progress-title"),
                        ),
                    )
                    .child(
                        Button::new(if background { "Стоп фон" } else { "Отмена" })
                            .icon(icons::STOP)
                            .class("btn-small btn-danger")
                            .on_click(move || {
                                if background {
                                    crate::ai::stop_radio(st);
                                } else {
                                    crate::ai::cancel_current_job(st);
                                }
                            }),
                    ),
            );
        if total > 0 {
            let ratio = (step as f32 / total as f32).clamp(0.0, 1.0);
            col = col.child(ProgressBar::new().value(ratio).class("ai-progress"));
        }
        vec![Box::new(
            Row::new()
                .main_axis_alignment(MainAxisAlignment::Start)
                .class("progress-row")
                .child(DecoratedBox::new().class("ai-progress-card").child(col)),
        )]
    });

    let attachment_bar = Reactive::new(move || -> Vec<W> {
        let Some(p) = st.ai_attachment.get() else {
            return vec![];
        };
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        vec![Box::new(
            DecoratedBox::new().class("attach-bar").child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::MUSIC_NOTE).class("accent-icon"))
                    .child(
                        DecoratedBox::new()
                            .class("grow-clip")
                            .child(Text::new(format!("Референс: {name}")).max_lines(1).class("attach-text")),
                    )
                    .child(
                        Button::new("Анализ + текст")
                            .class("btn-small")
                            .on_click(move || {
                                let att = st.ai_attachment.get_untracked();
                                crate::ai::generate::submit_user_prompt(
                                    st,
                                    "Узнай жанр, стиль, BPM, инструменты, подробно опиши голос/вокал и извлеки текст этого трека".into(),
                                    att,
                                );
                            }),
                    )
                    .child(
                        Button::new("По тексту")
                            .class("btn-small")
                            .on_click(move || {
                                let att = st.ai_attachment.get_untracked();
                                crate::ai::generate::submit_user_prompt(
                                    st,
                                    "Сочини новую песню по мотивам текста и стиля этого трека".into(),
                                    att,
                                );
                            }),
                    )
                    .child(
                        Button::new("Ремикс")
                            .class("btn-small")
                            .on_click(move || {
                                let att = st.ai_attachment.get_untracked();
                                crate::ai::generate::submit_user_prompt(
                                    st,
                                    "Сделай ремикс этого трека".into(),
                                    att,
                                );
                            }),
                    )
                    .child(
                        Button::new("В этом стиле")
                            .class("btn-small btn-primary")
                            .on_click(move || {
                                let att = st.ai_attachment.get_untracked();
                                crate::ai::generate::submit_user_prompt(
                                    st,
                                    "Генери мне песни в том же стиле".into(),
                                    att,
                                );
                            }),
                    )
                    .child(icon_button_sm(icons::CLOSE, "Открепить", move || {
                        st.ai_attachment.set(None);
                    })),
            ),
        )]
    });

    let quick_chips = Reactive::new(move || -> Vec<W> {
        let presets = st.settings.get().presets;
        let busy = st.ai_job.get().is_foreground_busy();
        let mut row = Row::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Center);
        for p in presets {
            let p_click = p.clone();
            let tip = p.prompt.clone();
            let chip = GestureDetector::new()
                .on_click(move || {
                    if !busy {
                        crate::ai::generate::launch_preset(st, p_click.clone());
                    }
                })
                .child(
                    DecoratedBox::new().class("preset-chip").child(
                        Row::new()
                            .gap(6.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(icons::FLASH_ON).class("preset-icon"))
                            .child(
                                Column::new()
                                    .gap(1.0)
                                    .child(Text::new(p.name).class("preset-name"))
                                    .child(Text::new(p.tag).class("preset-tag")),
                            ),
                    ),
                );
            row = row.child(Tooltip::new(chip, &tip));
        }
        vec![Box::new(
            DecoratedBox::new().class("quick-chips").child(
                Column::new()
                    .gap(5.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(6.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Text::new("БЫСТРЫЕ ПРЕСЕТЫ (КЛИК → СРАЗУ ГЕНЕРАЦИЯ)").class("section-title"))
                            .child(DecoratedBox::new().class("grow"))
                            .child(icon_button_sm(icons::EDIT, "Настроить пресеты", move || {
                                st.settings_section.set(crate::state::SettingsSection::Presets);
                                st.open_page(Page::Settings);
                            })),
                    )
                    .child(ScrollView::new().horizontal().child(row)),
            ),
        )]
    });

    let input_box = Reactive::new(move || -> Vec<W> {
        let busy = st.ai_job.get().is_foreground_busy();
        let text = st.ai_input.get_untracked();
        vec![Box::new(
            DecoratedBox::new().class("ai-composer").child(
                DecoratedBox::new().class("composer-pill").child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(icon_button_sm(
                            icons::ATTACH,
                            "Прикрепить аудиофайл для анализа или генерации в том же стиле",
                            move || pick_attachment(st),
                        ))
                        .child(
                            DecoratedBox::new().class("grow").child(
                                TextField::with_text(text)
                                    .placeholder("Напишите стиль, «как сейчас играет», «скачай ...» или перетащите трек...")
                                    .on_change(move |s| st.ai_input.set(s.to_string()))
                                    .on_submit(move |s| {
                                        let att = st.ai_attachment.get_untracked();
                                        crate::ai::generate::submit_user_prompt(st, s.to_string(), att);
                                    }),
                            ),
                        )
                        .child(
                            Button::new(if busy { "Занят" } else { "Отправить" })
                                .icon(icons::SEND)
                                .class("btn-primary")
                                .disabled(busy)
                                .on_click(move || {
                                    let prompt = st.ai_input.get_untracked();
                                    let att = st.ai_attachment.get_untracked();
                                    crate::ai::generate::submit_user_prompt(st, prompt, att);
                                }),
                        ),
                ),
            ),
        )]
    });

    let drop_banner = Reactive::new(move || -> Vec<W> {
        if !st.ai_drop_hover.get() {
            return vec![];
        }
        vec![Box::new(
            DecoratedBox::new().class("attach-bar").child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::ATTACH).class("accent-icon"))
                    .child(Text::new("Отпустите аудиофайл, чтобы прикрепить его как референс").class("attach-text")),
            ),
        )]
    });

    let inner = DecoratedBox::new().class("ai-shell").child(
        Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(status_header)
            .child(drop_banner)
            .child(DecoratedBox::new().class("grow chat-scroll-wrap").child(messages_view))
            .child(progress_card)
            .child(attachment_bar)
            .child(quick_chips)
            .child(input_box),
    );

    Box::new(
        DropArea::new()
            .accept_types(vec![DRAG_TRACK.into(), DragData::TYPE_FILE.into()])
            .on_drag_enter(move || st.ai_drop_hover.set(true))
            .on_drag_leave(move || st.ai_drop_hover.set(false))
            .on_drop(move |data| {
                st.ai_drop_hover.set(false);
                let path = PathBuf::from(data.payload.trim());
                if path.as_os_str().is_empty() {
                    return;
                }
                if data.drag_type == DragData::TYPE_FILE && !crate::library::is_audio(&path) {
                    st.notify("Прикрепить можно только аудиофайл");
                    return;
                }
                st.ai_attachment.set(Some(path));
                st.notify("Аудиофайл прикреплён — напишите команду или нажмите кнопку");
            })
            .child(inner),
    )
}

fn message_card(st: St, m: ChatMessage) -> W {
    let is_user = m.role == ChatRole::User;
    let mut col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);

    if !is_user {
        col = col.child(Text::new("ИИ-Диджей").class("bubble-author"));
    }

    if let Some(ref att) = m.attachment {
        if is_user {
            let name = att
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            col = col.child(
                DecoratedBox::new().class("chat-attach-pill user").child(
                    Row::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Icon::new(icons::ATTACH).class("chat-attach-icon user"))
                        .child(
                            DecoratedBox::new().class("grow-clip").child(
                                Text::new(name).max_lines(2).class("chat-attach-text user"),
                            ),
                        ),
                ),
            );
        }
    }

    col = col.child(Text::new(m.text).class(if is_user {
        "chat-text user"
    } else {
        "chat-text"
    }));

    if let Some(rec) = m.recognized {
        col = col.child(recognized_card(st, m.id, rec, m.attachment.clone()));
    }

    if let Some(path) = m.track_path {
        let title = m.track_title.unwrap_or_else(|| "Сгенерированный трек".into());
        col = col.child(generated_track_card(
            st,
            m.id,
            path,
            title,
            m.track_genre,
            m.lyrics_preview,
        ));
    }

    if is_user {
        Box::new(
            Row::new()
                .main_axis_alignment(MainAxisAlignment::End)
                .class("chat-row")
                .child(DecoratedBox::new().class("chat-bubble user").child(col)),
        )
    } else {
        Box::new(
            Row::new()
                .gap(10.0)
                .main_axis_alignment(MainAxisAlignment::Start)
                .cross_axis_alignment(CrossAxisAlignment::Start)
                .class("chat-row")
                .child(
                    DecoratedBox::new().class("ai-avatar").child(center(
                        Icon::new(icons::AUTO_AWESOME).class("ai-avatar-icon"),
                    )),
                )
                .child(DecoratedBox::new().class("chat-bubble assistant").child(col)),
        )
    }
}

fn recognized_card(st: St, msg_id: u64, rec: RecognizedStyle, ref_path: Option<PathBuf>) -> W {
    let mut badges = Flex::row().wrap().gap(6.0).row_gap(6.0);
    if !rec.genre.is_empty() {
        badges = badges.child(meta_pill("Жанр", &rec.genre));
    }
    if !rec.subgenre.is_empty() {
        badges = badges.child(meta_pill("Стиль", &rec.subgenre));
    }
    if let Some(bpm) = rec.bpm {
        badges = badges.child(meta_pill("BPM", &bpm.to_string()));
    }
    if !rec.key.is_empty() {
        badges = badges.child(meta_pill("Тональность", &rec.key));
    }
    if !rec.mood.is_empty() {
        badges = badges.child(meta_pill("Настроение", &rec.mood));
    }
    if !rec.energy.is_empty() {
        badges = badges.child(meta_pill("Энергия", &rec.energy));
    }
    if !rec.language.is_empty() {
        badges = badges.child(meta_pill("Язык", &rec.language));
    }

    let rec_gen = rec.clone();
    let rec_inspired = rec.clone();
    let rec_remix = rec.clone();
    let ref_gen = ref_path.clone();
    let ref_inspired = ref_path.clone();
    let ref_remix = ref_path.clone();
    let has_extracted_lyrics = !rec.extracted_lyrics.trim().is_empty();
    let mut col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(badges);

    let has_voice = !rec.voice_description.is_empty()
        || !rec.vocals.is_empty()
        || !rec.vocal_timbre.is_empty()
        || !rec.vocal_technique.is_empty();
    if has_voice {
        let mut v_pills = Flex::row().wrap().gap(6.0).row_gap(6.0);
        if !rec.vocals.is_empty() {
            v_pills = v_pills.child(meta_pill("Вокал", &rec.vocals));
        }
        if !rec.vocal_gender.is_empty()
            && rec.vocal_gender.to_lowercase() != rec.vocals.to_lowercase()
        {
            v_pills = v_pills.child(meta_pill("Состав", &rec.vocal_gender));
        }
        if !rec.vocal_timbre.is_empty() {
            v_pills = v_pills.child(meta_pill("Тембр", &rec.vocal_timbre));
        }
        if !rec.vocal_technique.is_empty() {
            v_pills = v_pills.child(meta_pill("Техника", &rec.vocal_technique));
        }
        let mut v_col = Column::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(
                Row::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::MIC).class("voice-icon"))
                    .child(Text::new("ГОЛОС И ВОКАЛ").class("section-title")),
            )
            .child(v_pills);
        if !rec.voice_description.is_empty() {
            v_col = v_col.child(Text::new(rec.voice_description.clone()).class("chat-text"));
        }
        col = col.child(DecoratedBox::new().class("voice-box").child(v_col));
    }

    if !rec.instruments.is_empty() {
        col = col.child(
            Text::new(format!("Инструменты: {}", rec.instruments.join(", "))).class("row-sub"),
        );
    }
    if !rec.production.is_empty() {
        col = col.child(Text::new(format!("Продакшн: {}", rec.production)).class("row-sub"));
    }
    if !rec.summary.is_empty() {
        col = col.child(Text::new(rec.summary.clone()).class("note"));
    }

    if !rec.extracted_lyrics.trim().is_empty() {
        col = col.child(collapsible_lyrics_box(
            st,
            msg_id,
            Some("ИЗВЛЕЧЁННЫЙ ТЕКСТ (ASR)"),
            rec.extracted_lyrics.trim().to_string(),
            4,
            260,
        ));
    }

    let mut actions = Flex::row().wrap().gap(8.0).row_gap(8.0).child(
        Button::new("В этом стиле")
            .icon(icons::AUTO_AWESOME)
            .class("btn-small btn-primary")
            .on_click(move || {
                crate::ai::generate::generate_from_recognized(st, rec_gen.clone(), ref_gen.clone());
            }),
    );
    if has_extracted_lyrics {
        actions = actions.child(
            Button::new("Новая по тексту")
                .icon(icons::DESCRIPTION)
                .class("btn-small")
                .on_click(move || {
                    crate::ai::generate::generate_inspired_by_recognized(
                        st,
                        rec_inspired.clone(),
                        ref_inspired.clone(),
                    );
                }),
        );
    }
    actions = actions.child(
        Button::new("Сделать ремикс")
            .icon(icons::GRAPHIC_EQ)
            .class("btn-small")
            .on_click(move || {
                crate::ai::generate::remix_from_recognized(st, rec_remix.clone(), ref_remix.clone());
            }),
    );
    col = col.child(actions);

    Box::new(DecoratedBox::new().class("sub-card").child(col))
}

fn meta_pill(k: &str, v: &str) -> W {
    Box::new(
        DecoratedBox::new()
            .class("meta-pill")
            .child(Text::new(format!("{k}: {v}")).class("meta-pill-text")),
    )
}

fn generated_track_card(
    st: St,
    msg_id: u64,
    path: PathBuf,
    title: String,
    genre: Option<String>,
    lyrics: Option<String>,
) -> W {
    let p_play = path.clone();
    let p_pl = path.clone();
    let mut col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Row::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("row-icon-box active").child(
                        center(Icon::new(icons::MUSIC_NOTE).class("row-icon active")),
                    ),
                )
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new(title).max_lines(1).class("card-title"))
                            .child(
                                Text::new(genre.unwrap_or_else(|| "AI Music".into()))
                                    .max_lines(1)
                                    .class("row-sub"),
                            ),
                    ),
                )
                .child(
                    Button::new("Играть")
                        .icon(icons::PLAY)
                        .class("btn-small btn-primary")
                        .on_click(move || crate::player::play_path(st, p_play.clone())),
                )
                .child(icon_button_sm(icons::PLAYLIST_ADD, "В плейлист", move || {
                    st.playlist_picker_track.set(Some(p_pl.clone()));
                })),
        );

    if let Some(lyr) = lyrics {
        let trimmed = lyr.trim().to_string();
        if !trimmed.is_empty() {
            col = col.child(collapsible_lyrics_box(st, msg_id, None, trimmed, 6, 320));
        }
    }

    Box::new(DecoratedBox::new().class("sub-card").child(col))
}

fn collapsible_lyrics_box(
    st: St,
    msg_id: u64,
    heading: Option<&'static str>,
    full: String,
    max_lines: usize,
    max_chars: usize,
) -> W {
    let (preview, truncated) = clip_lyrics_preview(&full, max_lines, max_chars);
    let words = full.split_whitespace().count();
    Box::new(Reactive::new(move || -> Vec<W> {
        let expanded = st.ai_expanded_lyrics.get().contains(&msg_id);
        let body = if expanded || !truncated {
            full.clone()
        } else {
            preview.clone()
        };
        let mut inner = Column::new()
            .gap(6.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
        if let Some(h) = heading {
            inner = inner.child(Text::new(h).class("section-title"));
        }
        inner = inner.child(Text::new(body).class("lyrics-snippet-text"));
        if truncated {
            let label = if expanded {
                "Свернуть текст".to_string()
            } else {
                format!("Показать весь текст ({words} сл.)")
            };
            inner = inner.child(
                Row::new().child(
                    Button::new(label).class("btn-small").on_click(move || {
                        st.ai_expanded_lyrics.update(|list| {
                            if let Some(pos) = list.iter().position(|&id| id == msg_id) {
                                list.remove(pos);
                            } else {
                                list.push(msg_id);
                            }
                        });
                    }),
                ),
            );
        }
        vec![Box::new(
            DecoratedBox::new().class("lyrics-snippet").child(inner),
        )]
    }))
}

fn clip_lyrics_preview(full: &str, max_lines: usize, max_chars: usize) -> (String, bool) {
    let total_lines = full.lines().count();
    let lines_joined: String = full.lines().take(max_lines).collect::<Vec<_>>().join("\n");
    let clipped_by_lines = total_lines > max_lines;
    let char_count = lines_joined.chars().count();
    if char_count <= max_chars && !clipped_by_lines {
        return (full.to_string(), false);
    }
    let candidate = if char_count > max_chars {
        let mut cut_byte = lines_joined.len();
        for (idx, (b, _)) in lines_joined.char_indices().enumerate() {
            if idx == max_chars {
                cut_byte = b;
                break;
            }
        }
        let slice = &lines_joined[..cut_byte];
        if let Some(ws) = slice.rfind(|c: char| c.is_whitespace()) {
            if ws > cut_byte / 2 {
                &slice[..ws]
            } else {
                slice
            }
        } else {
            slice
        }
    } else {
        lines_joined.as_str()
    };
    let clean = candidate.trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';');
    (format!("{clean}…"), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_lyrics_at_word_boundary() {
        let text = "Давай ловить момент, пока он не растаял. Давай до пола газ, пока нас не догнали.";
        let (preview, truncated) = clip_lyrics_preview(text, 4, 52);
        assert!(truncated);
        assert!(preview.ends_with('…'));
        assert!(!preview.contains("пол…"));
        let (same, not_trunc) = clip_lyrics_preview("Короткий текст", 4, 200);
        assert!(!not_trunc);
        assert_eq!(same, "Короткий текст");
    }
}

fn pick_attachment(st: St) {
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .set_title("Выберите аудиофайл для ИИ-диджея")
            .add_filter("Аудио", crate::library::EXTENSIONS)
            .pick_file();
        if let Some(file) = picked {
            syngui::async_runtime::run_on_main_thread(move || {
                st.ai_attachment.set(Some(file));
            });
        }
    });
}
