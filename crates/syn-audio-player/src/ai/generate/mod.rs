use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use synaptixd::{Client, Params};
use syngui::async_runtime::run_on_main_thread;

use crate::ai::{
    dj, recognize, AiJobState, ChatMessage, ChatRole, RadioSession, RecognizedStyle, ReferenceMode,
    SongPlan,
};
use crate::library::{self, Track, TrackMeta};
use crate::sessions::AiSession;
use crate::settings::{PromptPreset, Settings};
use crate::state::{CancelSlot, St};

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("ai-track-{ts}")
    } else {
        trimmed.chars().take(96).collect()
    }
}

fn unique_wav_path(dir: &Path, title: &str) -> PathBuf {
    let base = sanitize_filename(title);
    let first = dir.join(format!("{base}.wav"));
    if !first.exists() {
        return first;
    }
    for idx in 2..=999 {
        let candidate = dir.join(format!("{base} ({idx}).wav"));
        if !candidate.exists() {
            return candidate;
        }
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    dir.join(format!("{base}-{ts}.wav"))
}

fn model_has_native_auto_duration(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    id.contains("ace-music") || id.contains("ace_music") || id.contains("acestep") || id.contains("ace-step")
}

fn resolve_music_seconds(
    plan: &SongPlan,
    duration_override: Option<u32>,
    settings: &Settings,
) -> Option<u32> {
    if let Some(d) = duration_override {
        return Some(d.clamp(25, 360));
    }
    if settings.auto_duration {
        if model_has_native_auto_duration(&settings.music_model) {
            return Some(0);
        }
        return plan
            .duration_sec
            .map(|d| d.clamp(60, 360))
            .or_else(|| Some(settings.default_duration_sec.clamp(60, 360)));
    }
    Some(settings.default_duration_sec.clamp(25, 360))
}

fn synthesize_plan(
    plan: &SongPlan,
    reference_path: Option<&Path>,
    duration_override: Option<u32>,
    settings: &Settings,
    cancel: &CancelSlot,
    background: bool,
    st: St,
) -> Result<(PathBuf, Track), String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    cancel.set_canceller(client.canceller());

    let duration = resolve_music_seconds(plan, duration_override, settings);
    let params = Params::new();
    let title_for_ui = plan.title.clone();
    tracing::info!(
        "music.synthesize model={} title={} req_seconds={:?} lyrics_len={} style_len={}",
        settings.music_model,
        plan.title,
        duration,
        plan.lyrics.len(),
        plan.style_prompt.len()
    );

    let res = client.music_with(
        &settings.music_model,
        &plan.style_prompt,
        &plan.lyrics,
        duration,
        None,
        &params,
        |step, total| {
            let stage = if background {
                format!("Следующий трек «{title_for_ui}»: шаг {step}/{total}")
            } else {
                format!("Генерация «{title_for_ui}»: шаг {step}/{total}")
            };
            run_on_main_thread(move || {
                st.ai_job.set(AiJobState::Working {
                    stage,
                    step,
                    total,
                    background,
                });
            });
        },
    );
    cancel.set_canceller(None);

    let (reply, wav) = res.map_err(|e| format!("Генерация ({}): {e}", settings.music_model))?;
    tracing::info!(
        "music.done model={} title={} seconds={:.2} seed={} label={} wav_bytes={}",
        settings.music_model,
        plan.title,
        reply.seconds,
        reply.seed,
        reply.label,
        wav.len()
    );
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }

    std::fs::create_dir_all(&settings.output_dir)
        .map_err(|e| format!("{}: {e}", settings.output_dir.display()))?;
    let out_path = unique_wav_path(&settings.output_dir, &plan.title);
    std::fs::write(&out_path, &wav)
        .map_err(|e| format!("{}: {e}", out_path.display()))?;

    let meta = TrackMeta {
        title: plan.title.clone(),
        artist: if plan.artist.trim().is_empty() {
            "Synaptix AI".into()
        } else {
            plan.artist.clone()
        },
        genre: plan.genre.clone(),
        style: plan.style_prompt.clone(),
        mood: plan.mood.clone(),
        bpm: plan.bpm,
        key: String::new(),
        vocals: String::new(),
        voice_description: String::new(),
        production: String::new(),
        tags: plan
            .style_prompt
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .take(12)
            .collect(),
        lyrics: plan.lyrics.clone(),
        prompt: plan.style_prompt.clone(),
        model: settings.music_model.clone(),
        seed: Some(reply.seed),
        ai_generated: true,
        source_reference: reference_path.map(|p| p.display().to_string()),
    };

    if settings.save_metadata {
        let _ = library::save_sidecar_meta(&out_path, &meta, reply.score.as_deref());
    }

    let mut track = Track::from_path(out_path.clone());
    track.title = meta.title.clone();
    track.artist = Some(meta.artist.clone());
    track.duration = reply.seconds as f64;
    track.probed = true;
    track.ai_generated = true;
    track.meta = Some(meta);

    Ok((out_path, track))
}

fn push_msg(st: St, msg: ChatMessage) {
    run_on_main_thread(move || {
        st.ai_messages.update(|v| v.push(msg));
    });
}

fn set_stage(st: St, stage: impl Into<String>, background: bool) {
    let s = stage.into();
    run_on_main_thread(move || {
        st.ai_job.set(AiJobState::Working {
            stage: s,
            step: 0,
            total: 0,
            background,
        });
    });
}

fn insert_track_in_library(st: St, track: Track) {
    let path = track.path.clone();
    run_on_main_thread(move || {
        st.tracks.update(|v| {
            if let Some(existing) = v.iter_mut().find(|t| t.path == path) {
                *existing = track;
            } else {
                v.insert(0, track);
            }
        });
    });
}

fn fresh_cancel(st: St) -> CancelSlot {
    let cancel = CancelSlot::default();
    st.ai_cancel.set(cancel.clone());
    cancel
}

fn preempt_background_or_reject(st: St) -> bool {
    match st.ai_job.get_untracked() {
        AiJobState::Working { background: false, .. } => {
            st.notify("Дождитесь завершения текущей задачи ИИ или нажмите «Отмена»");
            false
        }
        AiJobState::Working { background: true, .. } => {
            st.ai_cancel.get_untracked().cancel();
            st.radio.update(|r| r.pregenerating = false);
            st.ai_job.set(AiJobState::Idle);
            true
        }
        AiJobState::Idle => true,
    }
}

pub fn submit_user_prompt(st: St, text: String, attachment: Option<PathBuf>) {
    if !preempt_background_or_reject(st) {
        return;
    }
    let clean = text.trim().to_string();
    if clean.is_empty() && attachment.is_none() {
        return;
    }

    let recent_chat: Vec<String> = st
        .ai_messages
        .get_untracked()
        .iter()
        .rev()
        .take(6)
        .rev()
        .map(|m| {
            let who = match m.role {
                ChatRole::User => "Пользователь",
                ChatRole::Assistant => "ИИ-Диджей",
            };
            let body: String = m.text.chars().take(180).collect();
            if let Some(ref title) = m.track_title {
                format!("{who}: {body} [трек: {title}]")
            } else {
                format!("{who}: {body}")
            }
        })
        .collect();
    let mut radio_snapshot = st.radio.get_untracked();
    if !radio_snapshot.has_context() {
        if let Some(last) = st.sessions.get_untracked().into_iter().next() {
            let titles: Vec<String> = last
                .track_titles
                .iter()
                .rev()
                .take(30)
                .rev()
                .cloned()
                .collect();
            radio_snapshot = RadioSession {
                active: false,
                session_id: Some(last.id),
                session_name: last.name,
                style_request: last.style_request,
                reference_path: last.reference_path,
                recognized: last.recognized,
                generated_count: last.tracks.len() as u32,
                previous_titles: titles,
                ready_queue: Vec::new(),
                pregenerating: false,
                instrumental: last.instrumental,
                ref_mode: last.ref_mode,
                duration_override: last.duration_override,
            };
        }
    }

    st.ai_messages.update(|v| {
        v.push(ChatMessage::user(
            if clean.is_empty() {
                "Определи жанр и стиль этого трека".into()
            } else {
                clean.clone()
            },
            attachment.clone(),
        ));
    });
    st.ai_input.set(String::new());
    st.ai_attachment.set(None);

    let cancel = fresh_cancel(st);
    let settings = st.settings.get_untracked();
    let currently_playing = st.current.get_untracked().map(|p| {
        let label = st
            .tracks
            .get_untracked()
            .into_iter()
            .find(|t| t.path == p)
            .map(|t| t.display_label())
            .unwrap_or_else(|| {
                p.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        (p, label)
    });
    st.ai_job.set(AiJobState::Working {
        stage: format!("{} анализирует запрос...", settings.llm_model),
        step: 0,
        total: 0,
        background: false,
    });

    std::thread::Builder::new()
        .name("sap-ai-dj".into())
        .spawn(move || {
            let result = run_dj_flow(
                st,
                clean,
                attachment,
                currently_playing,
                radio_snapshot,
                recent_chat,
                settings,
                cancel.clone(),
            );
            run_on_main_thread(move || {
                if cancel.is_cancelled() {
                    return;
                }
                if let Err(e) = result {
                    st.ai_messages
                        .update(|v| v.push(ChatMessage::assistant(format!("Ошибка: {e}"))));
                }
                if !st.radio.get_untracked().pregenerating {
                    st.ai_job.set(AiJobState::Idle);
                }
            });
        })
        .ok();
}

pub fn quick_recognize_track(st: St, path: PathBuf) {
    st.open_page(crate::state::Page::AiStudio);
    submit_user_prompt(
        st,
        "Узнай жанр, стиль, BPM, инструменты и подробно опиши голос/вокал этого трека".into(),
        Some(path),
    );
}

pub fn quick_similar_track(st: St, path: PathBuf) {
    st.open_page(crate::state::Page::AiStudio);
    submit_user_prompt(st, "Генери мне песни в том же стиле".into(), Some(path));
}

pub fn launch_preset(st: St, preset: PromptPreset) {
    if !preempt_background_or_reject(st) {
        return;
    }
    st.open_page(crate::state::Page::AiStudio);
    st.ai_messages.update(|v| {
        v.push(ChatMessage::user(
            format!("Пресет «{}»: {}", preset.name, preset.prompt),
            None,
        ));
    });
    let cancel = fresh_cancel(st);
    let settings = st.settings.get_untracked();
    let continuous = settings.auto_generate_next;
    st.ai_job.set(AiJobState::Working {
        stage: format!("{} сочиняет в стиле «{}»...", settings.llm_model, preset.name),
        step: 0,
        total: 0,
        background: false,
    });
    std::thread::Builder::new()
        .name("sap-ai-preset".into())
        .spawn(move || {
            let res = run_generation_session(
                st,
                preset.prompt,
                None,
                None,
                continuous,
                preset.instrumental,
                ReferenceMode::StyleOnly,
                None,
                settings,
                cancel.clone(),
            );
            run_on_main_thread(move || {
                if cancel.is_cancelled() {
                    return;
                }
                if let Err(e) = res {
                    st.ai_messages
                        .update(|v| v.push(ChatMessage::assistant(format!("Ошибка: {e}"))));
                }
                if !st.radio.get_untracked().pregenerating {
                    st.ai_job.set(AiJobState::Idle);
                }
            });
        })
        .ok();
}

pub fn generate_from_recognized(st: St, rec: RecognizedStyle, reference_path: Option<PathBuf>) {
    if !preempt_background_or_reject(st) {
        return;
    }
    let cancel = fresh_cancel(st);
    let settings = st.settings.get_untracked();
    st.ai_job.set(AiJobState::Working {
        stage: "Сочиняю песню в этом стиле...".into(),
        step: 0,
        total: 0,
        background: false,
    });
    std::thread::Builder::new()
        .name("sap-ai-rec-gen".into())
        .spawn(move || {
            let res = run_generation_session(
                st,
                format!("Песни в стиле: {}", rec.summary),
                reference_path,
                Some(rec),
                true,
                false,
                ReferenceMode::StyleOnly,
                None,
                settings,
                cancel.clone(),
            );
            run_on_main_thread(move || {
                if cancel.is_cancelled() {
                    return;
                }
                if let Err(e) = res {
                    st.ai_messages
                        .update(|v| v.push(ChatMessage::assistant(format!("Ошибка: {e}"))));
                }
                if !st.radio.get_untracked().pregenerating {
                    st.ai_job.set(AiJobState::Idle);
                }
            });
        })
        .ok();
}

pub fn generate_inspired_by_recognized(
    st: St,
    rec: RecognizedStyle,
    reference_path: Option<PathBuf>,
) {
    if !preempt_background_or_reject(st) {
        return;
    }
    let cancel = fresh_cancel(st);
    let settings = st.settings.get_untracked();
    st.ai_job.set(AiJobState::Working {
        stage: format!("{} сочиняет новую песню по мотивам текста...", settings.llm_model),
        step: 0,
        total: 0,
        background: false,
    });
    std::thread::Builder::new()
        .name("sap-ai-inspired".into())
        .spawn(move || {
            let res = run_generation_session(
                st,
                "Сочини новую оригинальную песню по мотивам смысла, атмосферы и ритмики текста референса в том же музыкальном стиле".into(),
                reference_path,
                Some(rec),
                true,
                false,
                ReferenceMode::InspiredByLyrics,
                None,
                settings,
                cancel.clone(),
            );
            run_on_main_thread(move || {
                if cancel.is_cancelled() {
                    return;
                }
                if let Err(e) = res {
                    st.ai_messages
                        .update(|v| v.push(ChatMessage::assistant(format!("Ошибка: {e}"))));
                }
                if !st.radio.get_untracked().pregenerating {
                    st.ai_job.set(AiJobState::Idle);
                }
            });
        })
        .ok();
}

pub fn resume_session(st: St, session: AiSession) {
    if !preempt_background_or_reject(st) {
        return;
    }
    let name = session.name.clone();
    let sid = session.id.clone();
    let count = session.tracks.len() as u32;
    let titles: Vec<String> = session
        .track_titles
        .iter()
        .rev()
        .take(30)
        .rev()
        .cloned()
        .collect();
    st.radio.set(RadioSession {
        active: true,
        session_id: Some(sid),
        session_name: name.clone(),
        style_request: session.style_request,
        reference_path: session.reference_path,
        recognized: session.recognized,
        generated_count: count,
        previous_titles: titles,
        ready_queue: Vec::new(),
        pregenerating: false,
        instrumental: session.instrumental,
        ref_mode: session.ref_mode,
        duration_override: session.duration_override,
    });
    st.ai_messages.update(|v| {
        v.push(ChatMessage::assistant(format!(
            "Продолжаю сессию «{name}» — готовлю следующий трек в том же стиле."
        )));
    });
    st.notify(format!("Продолжаю сессию «{name}»"));
    st.ai_job.set(AiJobState::Idle);
    maybe_pregenerate_next(st);
}

pub fn remix_from_recognized(st: St, rec: RecognizedStyle, reference_path: Option<PathBuf>) {
    if !preempt_background_or_reject(st) {
        return;
    }
    let cancel = fresh_cancel(st);
    let settings = st.settings.get_untracked();
    st.ai_job.set(AiJobState::Working {
        stage: format!("{} готовит ремикс...", settings.llm_model),
        step: 0,
        total: 0,
        background: false,
    });
    std::thread::Builder::new()
        .name("sap-ai-remix".into())
        .spawn(move || {
            let res = run_generation_session(
                st,
                "Сделай современный ремикс этой песни, сохранив её текст и расставив теги структуры".into(),
                reference_path,
                Some(rec),
                false,
                false,
                ReferenceMode::Remix,
                None,
                settings,
                cancel.clone(),
            );
            run_on_main_thread(move || {
                if cancel.is_cancelled() {
                    return;
                }
                if let Err(e) = res {
                    st.ai_messages
                        .update(|v| v.push(ChatMessage::assistant(format!("Ошибка: {e}"))));
                }
                if !st.radio.get_untracked().pregenerating {
                    st.ai_job.set(AiJobState::Idle);
                }
            });
        })
        .ok();
}

fn is_instrumental_recognition(rec: &RecognizedStyle) -> bool {
    let combined = format!(
        "{} {} {} {}",
        rec.vocals, rec.vocal_gender, rec.language, rec.voice_description
    )
    .to_lowercase();
    combined.contains("инструментал")
        || combined.contains("instrumental")
        || combined.contains("без вокала")
        || combined.contains("вокала нет")
        || combined.contains("no vocals")
}

fn run_dj_flow(
    st: St,
    text: String,
    attachment: Option<PathBuf>,
    currently_playing: Option<(PathBuf, String)>,
    radio_snapshot: RadioSession,
    recent_chat: Vec<String>,
    settings: Settings,
    cancel: CancelSlot,
) -> Result<(), String> {
    let playing_label = currently_playing.as_ref().map(|(_, l)| l.as_str());
    let intent = dj::parse_intent(
        &text,
        attachment.is_some(),
        playing_label,
        &radio_snapshot,
        &recent_chat,
        &settings,
        &cancel,
    )?;
    let use_playing = attachment.is_none()
        && currently_playing.is_some()
        && (intent.use_current_playing || dj::refers_to_now_playing(&text));
    let effective_ref = attachment.or_else(|| {
        use_playing
            .then(|| currently_playing.as_ref().map(|(p, _)| p.clone()))
            .flatten()
    });
    let action = if use_playing && intent.action == "generate_style" {
        "generate_from_reference"
    } else {
        intent.action.as_str()
    };

    match action {
        "stop_radio" => {
            run_on_main_thread(move || {
                crate::ai::stop_radio(st);
                st.ai_messages.update(|v| {
                    v.push(ChatMessage::assistant(
                        "ИИ-радио остановлено. Контекст сессии сохранён — напишите «продолжи», чтобы возобновить.",
                    ));
                });
            });
            Ok(())
        }
        "continue_radio" => {
            if !radio_snapshot.has_context() {
                push_msg(
                    st,
                    ChatMessage::assistant(
                        "Предыдущей сессии генерации ещё нет — напишите желаемый стиль или прикрепите трек.",
                    ),
                );
                return Ok(());
            }
            let tweak = intent.style_request.trim().to_string();
            let low_text = text.to_lowercase();
            let wants_vocals = low_text.contains("с вокалом") || low_text.contains("со словами");
            let wants_inst = intent.instrumental
                || low_text.contains("инструментал")
                || low_text.contains("без слов")
                || low_text.contains("без вокала");
            let dur_override = intent.duration_sec;
            let buffer_ahead = settings.max_auto_tracks.max(1) as usize;
            let snap_for_restore = radio_snapshot.clone();
            run_on_main_thread(move || {
                let mut queued_now = 0usize;
                let mut session_name_disp = String::new();
                let mut updated_sid: Option<(String, String, bool, Option<u32>)> = None;
                st.radio.update(|r| {
                    if !r.has_context() {
                        *r = snap_for_restore.clone();
                    }
                    r.active = true;
                    if !tweak.is_empty() && !r.style_request.to_lowercase().contains(&tweak.to_lowercase()) {
                        if r.style_request.trim().is_empty() {
                            r.style_request = tweak.clone();
                        } else {
                            r.style_request = format!("{}. Уточнение: {}", r.style_request.trim(), tweak);
                        }
                    }
                    if wants_vocals {
                        r.instrumental = false;
                    } else if wants_inst {
                        r.instrumental = true;
                    }
                    if dur_override.is_some() {
                        r.duration_override = dur_override;
                    }
                    queued_now = r.ready_queue.len();
                    session_name_disp = r.session_name.clone();
                    if let Some(ref sid) = r.session_id {
                        updated_sid = Some((
                            sid.clone(),
                            r.style_request.clone(),
                            r.instrumental,
                            r.duration_override,
                        ));
                    }
                });
                if let Some((sid, req, inst, dur)) = updated_sid {
                    let mut list = st.sessions.get_untracked();
                    if crate::sessions::update_style(&mut list, &sid, req, inst, dur) {
                        st.sessions.set(list);
                    }
                }
                let s_label = if session_name_disp.trim().is_empty() {
                    "ИИ-радио".to_string()
                } else {
                    format!("сессию «{session_name_disp}»")
                };
                let msg = if queued_now < buffer_ahead {
                    format!(
                        "Продолжаю {s_label} (в запасе {queued_now}/{buffer_ahead}) — готовлю следующий трек."
                    )
                } else {
                    format!(
                        "Возобновил {s_label}. В очереди уже {queued_now}/{buffer_ahead} готовых треков — следующий сгенерируется автоматически по мере прослушивания."
                    )
                };
                st.ai_messages.update(|v| v.push(ChatMessage::assistant(msg)));
                st.ai_job.set(AiJobState::Idle);
                maybe_pregenerate_next(st);
            });
            Ok(())
        }
        "recognize_audio" => {
            let Some(path) = effective_ref else {
                push_msg(
                    st,
                    ChatMessage::assistant("Прикрепите аудиофайл (кнопка скрепки или перетащите файл сюда) или включите трек, чтобы я распознал его жанр, голос и текст."),
                );
                return Ok(());
            };
            let ref_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            set_stage(
                st,
                format!(
                    "{} + {} анализируют «{ref_name}»...",
                    settings.recognition_model, settings.asr_model
                ),
                false,
            );
            let rec = recognize::analyze_full(
                &path,
                &settings.recognition_model,
                &settings.asr_model,
                &settings.llm_model,
                settings.llm_thinking,
                &cancel,
            )?;
            save_recognized_to_track(st, &path, &rec, settings.save_metadata);
            push_msg(
                st,
                ChatMessage::with_recognition(
                    format!("Анализ трека «{ref_name}» завершён:"),
                    path,
                    rec,
                ),
            );
            Ok(())
        }
        "remix_track" => {
            let Some(path) = effective_ref else {
                push_msg(
                    st,
                    ChatMessage::assistant("Прикрепите аудиофайл или включите трек, чтобы я извлёк его текст и сделал ремикс."),
                );
                return Ok(());
            };
            let ref_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            set_stage(
                st,
                format!(
                    "{} + {} разбирают «{ref_name}» для ремикса...",
                    settings.recognition_model, settings.asr_model
                ),
                false,
            );
            let mut rec = recognize::analyze_full(
                &path,
                &settings.recognition_model,
                &settings.asr_model,
                &settings.llm_model,
                settings.llm_thinking,
                &cancel,
            )?;
            if let Some(existing_lyrics) = library::load_sidecar_meta(&path)
                .map(|m| m.lyrics)
                .filter(|l| l.trim().lines().count() >= 6 && l.trim() != "[Instrumental]")
            {
                rec.extracted_lyrics = existing_lyrics;
            }
            save_recognized_to_track(st, &path, &rec, settings.save_metadata);
            push_msg(
                st,
                ChatMessage::with_recognition(
                    format!("Распознал «{ref_name}» и извлёк текст, готовлю ремикс:"),
                    path.clone(),
                    rec.clone(),
                ),
            );
            run_generation_session(
                st,
                if intent.style_request.trim().is_empty() {
                    text
                } else {
                    intent.style_request
                },
                Some(path),
                Some(rec),
                intent.continuous,
                intent.instrumental,
                ReferenceMode::Remix,
                intent.duration_sec,
                settings,
                cancel,
            )
        }
        "generate_from_lyrics" => {
            let Some(path) = effective_ref else {
                push_msg(
                    st,
                    ChatMessage::assistant("Прикрепите аудиофайл или включите трек, чтобы я извлёк текст и сочинил новую песню по его мотивам."),
                );
                return Ok(());
            };
            let ref_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            set_stage(
                st,
                format!(
                    "{} + {} изучают «{ref_name}»...",
                    settings.recognition_model, settings.asr_model
                ),
                false,
            );
            let mut rec = recognize::analyze_full(
                &path,
                &settings.recognition_model,
                &settings.asr_model,
                &settings.llm_model,
                settings.llm_thinking,
                &cancel,
            )?;
            if let Some(existing_lyrics) = library::load_sidecar_meta(&path)
                .map(|m| m.lyrics)
                .filter(|l| l.trim().lines().count() >= 6 && l.trim() != "[Instrumental]")
            {
                rec.extracted_lyrics = existing_lyrics;
            }
            save_recognized_to_track(st, &path, &rec, settings.save_metadata);
            push_msg(
                st,
                ChatMessage::with_recognition(
                    format!("Распознал «{ref_name}» и текст, сочиняю новую песню по его мотивам:"),
                    path.clone(),
                    rec.clone(),
                ),
            );
            let continuous = intent.continuous || settings.auto_generate_next;
            run_generation_session(
                st,
                if intent.style_request.trim().is_empty() {
                    text
                } else {
                    intent.style_request
                },
                Some(path),
                Some(rec),
                continuous,
                intent.instrumental,
                ReferenceMode::InspiredByLyrics,
                intent.duration_sec,
                settings,
                cancel,
            )
        }
        "generate_from_reference" => {
            let rec = if let Some(ref path) = effective_ref {
                let ref_name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                set_stage(
                    st,
                    format!(
                        "{} + {} слушают «{ref_name}»...",
                        settings.recognition_model, settings.asr_model
                    ),
                    false,
                );
                let r = recognize::analyze_full(
                    path,
                    &settings.recognition_model,
                    &settings.asr_model,
                    &settings.llm_model,
                    settings.llm_thinking,
                    &cancel,
                )?;
                save_recognized_to_track(st, path, &r, settings.save_metadata);
                push_msg(
                    st,
                    ChatMessage::with_recognition(
                        format!("Распознал «{ref_name}», сочиняю трек в том же стиле:"),
                        path.clone(),
                        r.clone(),
                    ),
                );
                Some(r)
            } else {
                None
            };
            let low_text = text.to_lowercase();
            let asked_vocals = low_text.contains("со словами") || low_text.contains("с вокалом") || low_text.contains("с текстом");
            let instrumental = intent.instrumental
                || (!asked_vocals && rec.as_ref().is_some_and(is_instrumental_recognition));
            let continuous = intent.continuous || settings.auto_generate_next;
            run_generation_session(
                st,
                if intent.style_request.trim().is_empty() {
                    text
                } else {
                    intent.style_request
                },
                effective_ref,
                rec,
                continuous,
                instrumental,
                ReferenceMode::StyleOnly,
                intent.duration_sec,
                settings,
                cancel,
            )
        }
        "generate_style" => {
            let continuous = intent.continuous || settings.auto_generate_next;
            run_generation_session(
                st,
                if intent.style_request.trim().is_empty() {
                    text
                } else {
                    intent.style_request
                },
                None,
                None,
                continuous,
                intent.instrumental,
                ReferenceMode::StyleOnly,
                intent.duration_sec,
                settings,
                cancel,
            )
        }
        "download_track" => {
            let query = if intent.query.trim().is_empty() {
                text
            } else {
                intent.query
            };
            run_download_command(st, &query)
        }
        "play_local" => {
            let query = if intent.query.trim().is_empty() {
                text
            } else {
                intent.query
            };
            run_play_local_command(st, &query)
        }
        _ => {
            let reply = if intent.reply.trim().is_empty() {
                "Напишите стиль музыки для генерации, прикрепите трек для анализа или укажите название трека для скачивания.".into()
            } else {
                intent.reply
            };
            push_msg(st, ChatMessage::assistant(reply));
            Ok(())
        }
    }
}

fn save_recognized_to_track(st: St, path: &Path, rec: &RecognizedStyle, save_disk: bool) {
    let p = path.to_path_buf();
    let rec_clone = rec.clone();
    run_on_main_thread(move || {
        st.tracks.update(|tracks| {
            if let Some(t) = tracks.iter_mut().find(|t| t.path == p) {
                let mut meta = t.meta.clone().unwrap_or_default();
                if meta.title.is_empty() {
                    meta.title = t.title.clone();
                }
                if !rec_clone.genre.is_empty() {
                    meta.genre = rec_clone.genre.clone();
                }
                if !rec_clone.mood.is_empty() {
                    meta.mood = rec_clone.mood.clone();
                }
                if !rec_clone.key.is_empty() {
                    meta.key = rec_clone.key.clone();
                }
                if !rec_clone.vocals.is_empty() {
                    meta.vocals = rec_clone.vocals.clone();
                }
                if !rec_clone.voice_description.is_empty() {
                    meta.voice_description = rec_clone.voice_description.clone();
                }
                if !rec_clone.production.is_empty() {
                    meta.production = rec_clone.production.clone();
                }
                if !rec_clone.style_tags.is_empty() {
                    meta.style = rec_clone.style_tags.clone();
                }
                if rec_clone.bpm.is_some() {
                    meta.bpm = rec_clone.bpm;
                }
                if meta.lyrics.trim().is_empty() && !rec_clone.extracted_lyrics.trim().is_empty() {
                    meta.lyrics = rec_clone.extracted_lyrics.clone();
                }
                if save_disk {
                    let _ = library::save_sidecar_meta(&p, &meta, None);
                }
                t.meta = Some(meta);
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn run_generation_session(
    st: St,
    style_request: String,
    reference_path: Option<PathBuf>,
    recognized: Option<RecognizedStyle>,
    continuous: bool,
    instrumental: bool,
    ref_mode: ReferenceMode,
    duration_override: Option<u32>,
    settings: Settings,
    cancel: CancelSlot,
) -> Result<(), String> {
    let duration_target = duration_override
        .or_else(|| (!settings.auto_duration).then_some(settings.default_duration_sec))
        .map(|d| d.clamp(25, 360));
    set_stage(
        st,
        match ref_mode {
            ReferenceMode::Remix => format!("{} готовит текст и стиль ремикса...", settings.llm_model),
            ReferenceMode::InspiredByLyrics => format!("{} сочиняет песню по мотивам текста...", settings.llm_model),
            ReferenceMode::StyleOnly => format!("{} сочиняет песню...", settings.llm_model),
        },
        false,
    );
    let plan = dj::compose_song_plan(
        &style_request,
        recognized.as_ref(),
        &[],
        instrumental,
        ref_mode,
        duration_target,
        &settings,
        &cancel,
    )?;

    set_stage(st, format!("{} генерирует «{}»...", settings.music_model, plan.title), false);
    let (out_path, track) = synthesize_plan(
        &plan,
        reference_path.as_deref(),
        duration_override,
        &settings,
        &cancel,
        false,
        st,
    )?;

    insert_track_in_library(st, track.clone());

    let lyrics_preview = if plan.lyrics.trim().is_empty() || plan.lyrics.trim() == "[Instrumental]" {
        None
    } else {
        Some(plan.lyrics.clone())
    };
    let buffer_ahead = settings.max_auto_tracks.max(1) as usize;
    let should_continue = continuous && settings.auto_generate_next;
    let title_for_radio = plan.title.clone();
    let genre_for_sess = plan.genre.clone();
    let sess_name = crate::sessions::fallback_name(
        &plan.session_name,
        &plan.genre,
        &style_request,
        &plan.title,
    );
    let style_for_radio = style_request.clone();
    let ref_for_radio = reference_path.clone();
    let rec_for_radio = recognized.clone();
    let genre_opt = (!plan.genre.is_empty()).then(|| plan.genre.clone());
    let out_dir_disp = settings.output_dir.display().to_string();

    run_on_main_thread(move || {
        let now = crate::sessions::now_secs();
        let new_session = AiSession {
            id: crate::sessions::new_id(),
            name: sess_name.clone(),
            created_at: now,
            updated_at: now,
            style_request: style_for_radio.clone(),
            genre: genre_for_sess,
            reference_path: ref_for_radio.clone(),
            recognized: rec_for_radio.clone(),
            instrumental,
            ref_mode,
            duration_override,
            tracks: vec![out_path.clone()],
            track_titles: vec![title_for_radio.clone()],
        };
        let mut sess_list = st.sessions.get_untracked();
        let saved_sess = crate::sessions::create(&mut sess_list, new_session);
        st.sessions.set(sess_list);

        let already_playing = st.is_playing();
        let info_line = match (already_playing, should_continue) {
            (true, true) => format!(
                "Сессия «{sess_name}» · трек #1 готов и добавлен в очередь — включится после текущего. Держу в запасе до {buffer_ahead} треков вперёд."
            ),
            (true, false) => format!(
                "Сессия «{sess_name}» · трек готов, сохранён в {out_dir_disp} и добавлен в очередь."
            ),
            (false, true) => format!(
                "Сессия «{sess_name}» · трек #1 готов и запущен! Держу в запасе до {buffer_ahead} треков вперёд."
            ),
            (false, false) => format!(
                "Сессия «{sess_name}» · трек готов и сохранён в {out_dir_disp}. Включаю!"
            ),
        };

        st.ai_messages.update(|v| {
            v.push(ChatMessage::with_track(
                info_line,
                out_path.clone(),
                title_for_radio.clone(),
                genre_opt,
                lyrics_preview,
            ));
        });

        if already_playing {
            st.enqueue_track(out_path.clone());
        } else {
            st.queue.set(vec![out_path.clone()]);
        }
        let mut ready_queue = Vec::new();
        if already_playing {
            ready_queue.push(out_path.clone());
        }
        st.radio.set(RadioSession {
            active: should_continue,
            session_id: Some(saved_sess.id),
            session_name: saved_sess.name,
            style_request: style_for_radio,
            reference_path: ref_for_radio,
            recognized: rec_for_radio,
            generated_count: 1,
            previous_titles: vec![title_for_radio],
            ready_queue,
            pregenerating: false,
            instrumental,
            ref_mode,
            duration_override,
        });
        if !already_playing {
            crate::player::play_path(st, out_path);
        }
        st.ai_job.set(AiJobState::Idle);
        if should_continue {
            maybe_pregenerate_next(st);
        }
    });

    Ok(())
}

pub fn maybe_pregenerate_next(st: St) {
    if st.ai_job.get_untracked().is_foreground_busy() {
        return;
    }
    let radio = st.radio.get_untracked();
    let settings = st.settings.get_untracked();
    let buffer_ahead = settings.max_auto_tracks.max(1) as usize;
    if !radio.active || !settings.auto_generate_next {
        return;
    }
    if radio.pregenerating || radio.ready_queue.len() >= buffer_ahead {
        return;
    }

    st.radio.update(|r| r.pregenerating = true);
    let cancel = fresh_cancel(st);
    let next_num = radio.generated_count + 1;
    let target_slot = radio.ready_queue.len() + 1;
    st.ai_job.set(AiJobState::Working {
        stage: format!(
            "Радио #{next_num} (запас {target_slot}/{buffer_ahead}, {})...",
            settings.llm_model
        ),
        step: 0,
        total: 0,
        background: true,
    });

    std::thread::Builder::new()
        .name("sap-ai-radio".into())
        .spawn(move || {
            let duration_target = radio
                .duration_override
                .or_else(|| (!settings.auto_duration).then_some(settings.default_duration_sec))
                .map(|d| d.clamp(25, 360));
            let plan_res = dj::compose_song_plan(
                &radio.style_request,
                radio.recognized.as_ref(),
                &radio.previous_titles,
                radio.instrumental,
                radio.ref_mode,
                duration_target,
                &settings,
                &cancel,
            );
            let plan = match plan_res {
                Ok(p) => p,
                Err(e) => {
                    run_on_main_thread(move || {
                        if cancel.is_cancelled() {
                            return;
                        }
                        st.radio.update(|r| {
                            r.pregenerating = false;
                            r.active = false;
                        });
                        st.ai_job.set(AiJobState::Idle);
                        st.ai_messages.update(|v| {
                            v.push(ChatMessage::assistant(format!(
                                "Автогенерация остановлена: {e}"
                            )));
                        });
                    });
                    return;
                }
            };

            set_stage(
                st,
                format!("Радио #{next_num} (запас {target_slot}/{buffer_ahead}): «{}»...", plan.title),
                true,
            );

            match synthesize_plan(
                &plan,
                radio.reference_path.as_deref(),
                radio.duration_override,
                &settings,
                &cancel,
                true,
                st,
            ) {
                Ok((out_path, track)) => {
                    insert_track_in_library(st, track);
                    let lyrics_preview =
                        if plan.lyrics.trim().is_empty() || plan.lyrics.trim() == "[Instrumental]" {
                            None
                        } else {
                            Some(plan.lyrics.clone())
                        };
                    let title = plan.title.clone();
                    let genre = (!plan.genre.is_empty()).then(|| plan.genre.clone());
                    let path_for_msg = out_path.clone();
                    run_on_main_thread(move || {
                        if cancel.is_cancelled() {
                            return;
                        }
                        st.enqueue_track(out_path.clone());
                        let mut queued_after = 0usize;
                        let mut still_active = false;
                        let mut active_sid: Option<String> = None;
                        let mut active_sname = String::new();
                        st.radio.update(|r| {
                            r.pregenerating = false;
                            r.generated_count += 1;
                            r.previous_titles.push(title.clone());
                            if r.previous_titles.len() > 30 {
                                r.previous_titles.remove(0);
                            }
                            r.ready_queue.push(out_path.clone());
                            queued_after = r.ready_queue.len();
                            still_active = r.active;
                            active_sid = r.session_id.clone();
                            active_sname = r.session_name.clone();
                        });
                        if let Some(sid) = active_sid {
                            let mut sess_list = st.sessions.get_untracked();
                            if crate::sessions::append_track(
                                &mut sess_list,
                                &sid,
                                out_path.clone(),
                                title.clone(),
                            ) {
                                st.sessions.set(sess_list);
                            }
                        }
                        let buf = st.settings.get_untracked().max_auto_tracks.max(1) as usize;
                        st.ai_job.set(AiJobState::Idle);
                        let prefix = if active_sname.trim().is_empty() {
                            format!("Радио · трек #{next_num}")
                        } else {
                            format!("Сессия «{active_sname}» · трек #{next_num}")
                        };
                        st.ai_messages.update(|v| {
                            v.push(ChatMessage::with_track(
                                format!(
                                    "{prefix} добавлен в очередь (в запасе {queued_after}/{buf})."
                                ),
                                path_for_msg,
                                title,
                                genre,
                                lyrics_preview,
                            ));
                        });
                        if still_active && queued_after < buf {
                            maybe_pregenerate_next(st);
                        }
                    });
                }
                Err(e) => {
                    run_on_main_thread(move || {
                        if cancel.is_cancelled() {
                            return;
                        }
                        st.radio.update(|r| {
                            r.pregenerating = false;
                            r.active = false;
                        });
                        st.ai_job.set(AiJobState::Idle);
                        st.ai_messages.update(|v| {
                            v.push(ChatMessage::assistant(format!(
                                "Фоновая генерация остановлена: {e}"
                            )));
                        });
                    });
                }
            }
        })
        .ok();
}

fn run_download_command(st: St, query: &str) -> Result<(), String> {
    let plugins = crate::plugins::music::plugins();
    let Some(plugin) = plugins.first() else {
        return Err("Музыкальный Rhai-плагин не найден".into());
    };
    set_stage(st, format!("Ищу «{query}» через плагин «{}»...", plugin.name), false);
    let results = crate::plugins::music::search(plugin, query, 1)?;
    let Some(first) = results.first() else {
        push_msg(st, ChatMessage::assistant(format!("По запросу «{query}» ничего не найдено.")));
        return Ok(());
    };
    set_stage(st, format!("Скачиваю «{}»...", first.label()), false);
    let saved = crate::plugins::music::download(plugin, first)?;
    let mut track = Track::from_path(saved.clone());
    if !first.title.is_empty() {
        track.title = first.title.clone();
    }
    if !first.artist.is_empty() {
        track.artist = Some(first.artist.clone());
    }
    track.duration = first.duration;
    track.downloaded = true;
    insert_track_in_library(st, track);
    let label = first.label();
    let play_p = saved.clone();
    push_msg(
        st,
        ChatMessage::with_track(
            format!("Трек скачан в {} и добавлен в библиотеку.", crate::plugins::music::download_dir().display()),
            saved,
            label,
            Some("Скачано через Rhai".into()),
            None,
        ),
    );
    run_on_main_thread(move || {
        crate::player::play_path(st, play_p);
    });
    Ok(())
}

fn run_play_local_command(st: St, query: &str) -> Result<(), String> {
    let q = query.to_lowercase();
    let tracks = st.tracks.get_untracked();
    let found = tracks.into_iter().find(|t| {
        t.title.to_lowercase().contains(&q)
            || t.artist.as_deref().unwrap_or("").to_lowercase().contains(&q)
            || t.meta
                .as_ref()
                .is_some_and(|m| m.genre.to_lowercase().contains(&q) || m.style.to_lowercase().contains(&q))
    });
    if let Some(t) = found {
        let p = t.path.clone();
        let label = t.display_label();
        push_msg(
            st,
            ChatMessage::with_track("Включаю из вашей библиотеки:", p.clone(), label, None, None),
        );
        run_on_main_thread(move || {
            crate::player::play_path(st, p);
        });
    } else {
        push_msg(
            st,
            ChatMessage::assistant(format!(
                "В библиотеке не нашлось трека по запросу «{query}». Могу скачать его онлайн или сгенерировать в похожем стиле!"
            )),
        );
    }
    Ok(())
}
