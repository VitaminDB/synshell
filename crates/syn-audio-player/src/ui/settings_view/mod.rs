use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use syngui::prelude::*;
use syngui::widgets::*;

use crate::ai::ModelOption;
use crate::settings::{PromptPreset, Settings, Skill};
use crate::state::{SettingsSection, St};
use crate::ui::{icon_button_sm, icons, W};

fn apply_settings(st: St, f: impl FnOnce(&mut Settings)) {
    let next = crate::settings::update(f);
    st.settings.set(next);
}

pub fn view(st: St) -> W {
    let sections = Reactive::new(move || -> Vec<W> {
        let active = st.settings_section.get();
        let items = [
            (SettingsSection::Models, icons::AUTO_AWESOME, "Модели ИИ"),
            (SettingsSection::Generation, icons::TUNE, "Генерация и лимиты"),
            (SettingsSection::Storage, icons::FOLDER_OPEN, "Папки и метаданные"),
            (SettingsSection::Presets, icons::FLASH_ON, "Пресеты промптов"),
            (SettingsSection::Skills, icons::PSYCHOLOGY, "Скиллы ИИ"),
            (SettingsSection::Plugins, icons::EXTENSION, "Плагины Rhai"),
        ];
        let mut col = Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (sec, icon, label) in items {
            let on = active == sec;
            col = col.child(
                GestureDetector::new()
                    .on_click(move || st.settings_section.set(sec))
                    .child(
                        DecoratedBox::new()
                            .class(if on { "set-nav active" } else { "set-nav" })
                            .child(
                                Row::new()
                                    .gap(8.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(icon).class(if on {
                                        "nav-icon active"
                                    } else {
                                        "nav-icon"
                                    }))
                                    .child(Text::new(label).class(if on {
                                        "nav-label active"
                                    } else {
                                        "nav-label"
                                    })),
                            ),
                    ),
            );
        }
        vec![Box::new(col)]
    });

    let body = Reactive::new(move || -> Vec<W> {
        let s = st.settings.get();
        let sec = st.settings_section.get();
        let content = match sec {
            SettingsSection::Models => models_section(st, &s),
            SettingsSection::Generation => generation_section(st, &s),
            SettingsSection::Storage => storage_section(st, &s),
            SettingsSection::Presets => presets_section(st, &s),
            SettingsSection::Skills => skills_section(st, &s),
            SettingsSection::Plugins => plugins_section(st),
        };
        vec![Box::new(
            ScrollView::new().vertical().child(DecoratedBox::new().class("set-body").child(content)),
        )]
    });

    Box::new(
        Row::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(DecoratedBox::new().class("set-rail").child(sections))
            .child(DecoratedBox::new().class("grow").child(body)),
    )
}

fn card<M>(title: &str, hint: &str, body: impl IntoWidget<M>) -> W {
    Box::new(
        DecoratedBox::new().class("set-card").child(
            Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(Text::new(title).class("card-title"))
                .child(Text::new(hint).class("note"))
                .child(body),
        ),
    )
}

fn toggle_row(
    title: &str,
    hint: &str,
    on: bool,
    f: impl FnMut(bool) + Send + 'static,
) -> W {
    Box::new(
        Row::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new().class("grow").child(
                    Column::new()
                        .gap(2.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(Text::new(title).class("set-label"))
                        .child(Text::new(hint).class("row-sub")),
                ),
            )
            .child(Toggle::with_state(on).on_change(f)),
    )
}

fn dropdown_items(options: &[ModelOption], current: &str) -> Vec<DropdownItem> {
    let mut items: Vec<DropdownItem> = options
        .iter()
        .map(|m| {
            let suffix = if m.loaded { " · в памяти" } else { "" };
            DropdownItem::new(m.id.clone(), format!("{}{}", m.id, suffix))
        })
        .collect();
    if !current.is_empty() && !items.iter().any(|i| i.value == current) {
        items.insert(0, DropdownItem::new(current.to_string(), current.to_string()));
    }
    items
}

fn models_section(st: St, s: &Settings) -> W {
    let cat = st.models.get();
    let loading = st.models_loading.get();

    let status_text = if loading {
        "Опрашиваю службу synaptixd..."
    } else if cat.online {
        "Служба synaptixd подключена"
    } else {
        cat.error.as_deref().unwrap_or("Нажмите «Обновить список» для загрузки моделей из synaptixd")
    };

    let music_items = dropdown_items(&cat.music, &s.music_model);
    let llm_items = dropdown_items(&cat.llm, &s.llm_model);
    let rec_items = dropdown_items(&cat.recognition, &s.recognition_model);
    let asr_items = dropdown_items(&cat.asr, &s.asr_model);

    let top = Row::new()
        .gap(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(
            DecoratedBox::new()
                .class("grow")
                .child(Text::new(status_text).class(if cat.online { "status-ok" } else { "note" })),
        )
        .child(
            Button::new("Обновить модели")
                .icon(icons::REFRESH)
                .class("btn-small")
                .disabled(loading)
                .on_click(move || crate::ai::refresh_models(st)),
        );

    let music_card = card(
        "Генерация музыки (synaptixd)",
        "Модель по умолчанию для синтеза треков. Рекомендуется ace-music-v1-flash.",
        Dropdown::with_items(music_items)
            .selected(s.music_model.clone())
            .width(340.0)
            .on_change(move |v| {
                let val = v.to_string();
                apply_settings(st, |cfg| cfg.music_model = val);
            }),
    );

    let mode_items = vec![
        DropdownItem::new("thinking", "Thinking (размышления)"),
        DropdownItem::new("instruct", "Instruct (без размышлений)"),
    ];
    let mode_sel = if s.llm_thinking { "thinking" } else { "instruct" };

    let default_level_label = match cat.llm_reasoning_default.as_deref() {
        Some(d) if !d.is_empty() => format!("По умолчанию модели ({d})"),
        _ => "По умолчанию модели".into(),
    };
    let mut level_items = vec![DropdownItem::new("", default_level_label)];
    let levels: Vec<String> = if !cat.llm_reasoning_levels.is_empty() {
        cat.llm_reasoning_levels.clone()
    } else {
        vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]
    };
    for lvl in &levels {
        let label = match lvl.as_str() {
            "minimal" => "minimal — минимальный",
            "low" => "low — быстрый",
            "medium" => "medium — средний",
            "high" => "high — глубокий",
            "xhigh" => "xhigh — максимальный",
            other => other,
        };
        level_items.push(DropdownItem::new(lvl.clone(), label));
    }
    let level_sel = if level_items.iter().any(|i| i.value == s.llm_reasoning) {
        s.llm_reasoning.clone()
    } else {
        String::new()
    };

    let mut llm_col = Column::new()
        .gap(12.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Dropdown::with_items(llm_items)
                .selected(s.llm_model.clone())
                .width(340.0)
                .on_change(move |v| {
                    let val = v.to_string();
                    let val_info = val.clone();
                    apply_settings(st, |cfg| {
                        cfg.llm_model = val;
                        cfg.llm_reasoning.clear();
                    });
                    crate::ai::refresh_llm_info(st, val_info);
                }),
        )
        .child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new("Режим LLM (Thinking / Instruct)").class("set-label"))
                            .child(Text::new("Thinking включает цепочку рассуждений и родной thinking-профиль сэмплинга; Instruct — быстрый режим без размышлений").class("row-sub")),
                    ),
                )
                .child(
                    Dropdown::with_items(mode_items)
                        .selected(mode_sel)
                        .width(240.0)
                        .on_change(move |v| {
                            let think = v == "thinking";
                            apply_settings(st, |cfg| cfg.llm_thinking = think);
                        }),
                ),
        );

    if s.llm_thinking {
        llm_col = llm_col.child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new("Уровень размышлений (Thinking level)").class("set-label"))
                            .child(Text::new("Передаётся параметром reasoning в synaptixd; остальные параметры сэмплинга берутся из профиля модели").class("row-sub")),
                    ),
                )
                .child(
                    Dropdown::with_items(level_items)
                        .selected(level_sel)
                        .width(240.0)
                        .on_change(move |v| {
                            let val = v.to_string();
                            apply_settings(st, |cfg| cfg.llm_reasoning = val);
                        }),
                ),
        );
    }

    let llm_card = card(
        "LLM-композитор и ИИ-диджей",
        "Пишет тексты песен, формирует теги стиля и понимает команды чата. По умолчанию qwen4-35b-a3b.",
        llm_col,
    );

    let rec_card = card(
        "Распознавание музыки и жанра",
        "Слушает весь трек целиком и определяет жанр, BPM, тональность, всех вокалистов, хор и инструменты.",
        Dropdown::with_items(rec_items)
            .selected(s.recognition_model.clone())
            .width(340.0)
            .on_change(move |v| {
                let val = v.to_string();
                apply_settings(st, |cfg| cfg.recognition_model = val);
            }),
    );

    let asr_card = card(
        "Распознавание текста песен (ASR)",
        "Быстрая модель (работает на CPU параллельно с анализом музыки), автоматически извлекает текст песни для ремиксов и метаданных. По умолчанию gigaam-v4-ctc.",
        Dropdown::with_items(asr_items)
            .selected(s.asr_model.clone())
            .width(340.0)
            .on_change(move |v| {
                let val = v.to_string();
                apply_settings(st, |cfg| cfg.asr_model = val);
            }),
    );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(top)
            .child(music_card)
            .child(llm_card)
            .child(rec_card)
            .child(asr_card),
    )
}

fn generation_section(st: St, s: &Settings) -> W {
    let radio_card = card(
        "Непрерывное ИИ-радио и лимиты",
        "После старта первого сгенерированного трека плеер может автоматически готовить следующий, пока играет текущий.",
        Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(toggle_row(
                "Автогенерация следующего трека",
                "Запускать генерацию следующего трека в фоне во время воспроизведения текущего",
                s.auto_generate_next,
                move |v| apply_settings(st, |cfg| cfg.auto_generate_next = v),
            ))
            .child(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        DecoratedBox::new().class("grow").child(
                            Column::new()
                                .gap(2.0)
                                .child(Text::new("Запас треков вперёд (буфер радио)").class("set-label"))
                                .child(Text::new("Сколько готовых треков держать в очереди впереди текущего; радио играет непрерывно и догенерирует следующий по мере прослушивания").class("row-sub")),
                        ),
                    )
                    .child(
                        SpinBox::new()
                            .value(s.max_auto_tracks as f64)
                            .range(1.0, 20.0)
                            .step(1.0)
                            .width(120.0)
                            .on_change(move |v| {
                                apply_settings(st, |cfg| cfg.max_auto_tracks = v.round().clamp(1.0, 20.0) as u32);
                                crate::ai::generate::maybe_pregenerate_next(st);
                            }),
                    ),
            ),
    );

    let mut synth_col = Column::new()
        .gap(12.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(toggle_row(
            "Автотайминг трека",
            "ACE Flash и ACE-Step сами подбирают естественную длительность под текст и стиль; для моделей без родного автотайминга длительность прогнозирует LLM",
            s.auto_duration,
            move |v| apply_settings(st, |cfg| cfg.auto_duration = v),
        ));

    if !s.auto_duration {
        synth_col = synth_col.child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new("Фиксированная длительность трека (сек)").class("set-label"))
                            .child(Text::new("180–240 сек — полноценная песня 3–4 минуты").class("row-sub")),
                    ),
                )
                .child(
                    SpinBox::new()
                        .value(s.default_duration_sec as f64)
                        .range(30.0, 360.0)
                        .step(15.0)
                        .width(120.0)
                        .on_change(move |v| {
                            apply_settings(st, |cfg| cfg.default_duration_sec = v.round().clamp(30.0, 360.0) as u32);
                        }),
                ),
        );
    }

    let synth_card = card(
        "Параметры ИИ и генерации музыки",
        "Управление режимом размышления и длительностью; остальные параметры сэмплинга и шагов используются по умолчанию из synaptixd.",
        synth_col,
    );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(radio_card)
            .child(synth_card),
    )
}

fn storage_section(st: St, s: &Settings) -> W {
    let out_dir = s.output_dir.clone();
    let dl_dir = s.download_dir.clone();
    let out_open = out_dir.clone();
    let dl_open = dl_dir.clone();

    let folders_card = card(
        "Папки сохранения",
        "Куда сохранять сгенерированные ИИ-треки и скачанную через плагины музыку.",
        Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(folder_row(
                "Сгенерированная ИИ-музыка",
                &out_dir,
                move || pick_folder(st, true),
                move || open_dir(&out_open),
            ))
            .child(folder_row(
                "Скачанные треки (плагины Rhai)",
                &dl_dir,
                move || pick_folder(st, false),
                move || open_dir(&dl_open),
            )),
    );

    let app_card = card(
        "Поведение приложения",
        "Управление запуском нескольких окон плеера.",
        toggle_row(
            "Только одна копия приложения",
            "При повторном запуске или открытии аудиофайла трек передаётся в уже открытое окно плеера",
            s.single_instance,
            move |v| apply_settings(st, |cfg| cfg.single_instance = v),
        ),
    );

    let meta_card = card(
        "Метаданные и тексты песен",
        "Сохранять рядом с каждым сгенерированным WAV файл .meta.json (жанр, теги, стиль, BPM, промпт, seed) и файл .txt с текстом песни.",
        toggle_row(
            "Сохранять метаданные (текст, теги, стиль)",
            "Позволяет читать текст песни и стиль прямо в экране «Сейчас играет» и искать по жанру",
            s.save_metadata,
            move |v| apply_settings(st, |cfg| cfg.save_metadata = v),
        ),
    );

    let log_card = card(
        "Диагностика и логи плеера",
        "В файл записываются ходы ИИ, размышления (thinking), сырые ответы LLM, распознавание треков и параметры генерации музыки.",
        DecoratedBox::new().class("dir-row").child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("grow-clip").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new("Файл лога плеера").class("set-label"))
                            .child(
                                Text::new(crate::logs::log_path().display().to_string())
                                    .max_lines(1)
                                    .class("mono-path"),
                            ),
                    ),
                )
                .child(
                    Button::new("Открыть лог")
                        .class("btn-small")
                        .on_click(crate::logs::open_log_file),
                ),
        ),
    );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(app_card)
            .child(folders_card)
            .child(meta_card)
            .child(log_card),
    )
}

fn folder_row(
    label: &str,
    path: &PathBuf,
    on_pick: impl Fn() + Send + Sync + 'static,
    on_open: impl Fn() + Send + Sync + 'static,
) -> W {
    Box::new(
        DecoratedBox::new().class("dir-row").child(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new().class("grow").child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new(label).class("set-label"))
                            .child(Text::new(path.display().to_string()).max_lines(1).class("mono-path")),
                    ),
                )
                .child(Button::new("Выбрать...").class("btn-small").on_click(on_pick))
                .child(icon_button_sm(icons::FOLDER_OPEN, "Открыть папку", on_open)),
        ),
    )
}

fn presets_section(st: St, s: &Settings) -> W {
    let mut list_col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);

    for pr in &s.presets {
        let p_run = pr.clone();
        let id_del = pr.id.clone();
        list_col = list_col.child(
            DecoratedBox::new().class("skill-item").child(
                Column::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Icon::new(icons::FLASH_ON).class("preset-icon"))
                            .child(
                                DecoratedBox::new().class("grow").child(
                                    Column::new()
                                        .gap(1.0)
                                        .child(Text::new(pr.name.clone()).class("set-label"))
                                        .child(Text::new(pr.tag.clone()).class("row-sub")),
                                ),
                            )
                            .child(
                                Button::new("Запустить")
                                    .icon(icons::PLAY)
                                    .class("btn-small btn-primary")
                                    .on_click(move || crate::ai::generate::launch_preset(st, p_run.clone())),
                            )
                            .child(icon_button_sm(icons::DELETE, "Удалить пресет", move || {
                                let id = id_del.clone();
                                apply_settings(st, |cfg| cfg.presets.retain(|x| x.id != id));
                            })),
                    )
                    .child(Text::new(pr.prompt.clone()).class("skill-prompt")),
            ),
        );
    }

    let name_val = st.new_preset_name.get_untracked();
    let tag_val = st.new_preset_tag.get_untracked();
    let prompt_val = st.new_preset_prompt.get_untracked();
    let inst_val = st.new_preset_inst.get();

    let add_form = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Row::new()
                .gap(8.0)
                .child(
                    DecoratedBox::new().class("grow").child(
                        TextField::with_text(name_val)
                            .placeholder("Название (например: «Русский драм-н-бэйс»)")
                            .on_change(move |v| st.new_preset_name.set(v.to_string())),
                    ),
                )
                .child(
                    TextField::with_text(tag_val)
                        .width(200.0)
                        .placeholder("Метка (например: «DnB · 174 BPM»)")
                        .on_change(move |v| st.new_preset_tag.set(v.to_string())),
                ),
        )
        .child(
            DecoratedBox::new().class("skill-editor-wrap").child(
                MultilineTextEdit::new()
                    .text(prompt_val)
                    .placeholder("Промпт стиля для ИИ-диджея...")
                    .rows(3)
                    .on_change(move |v| st.new_preset_prompt.set(v.to_string())),
            ),
        )
        .child(toggle_row(
            "Инструментал (без вокала)",
            "Создавать трек без текста и голоса",
            inst_val,
            move |v| st.new_preset_inst.set(v),
        ))
        .child(
            Row::new()
                .gap(8.0)
                .child(
                    Button::new("Добавить пресет")
                        .icon(icons::ADD)
                        .class("btn-small btn-primary")
                        .on_click(move || {
                            let name = st.new_preset_name.get_untracked().trim().to_string();
                            let tag = st.new_preset_tag.get_untracked().trim().to_string();
                            let prompt = st.new_preset_prompt.get_untracked().trim().to_string();
                            let instrumental = st.new_preset_inst.get_untracked();
                            if name.is_empty() || prompt.is_empty() {
                                st.notify("Укажите название и промпт пресета");
                                return;
                            }
                            let ts = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0);
                            apply_settings(st, |cfg| {
                                cfg.presets.push(PromptPreset {
                                    id: format!("preset-{ts}"),
                                    name,
                                    tag: if tag.is_empty() { "Свой стиль".into() } else { tag },
                                    prompt,
                                    instrumental,
                                });
                            });
                            st.new_preset_name.set(String::new());
                            st.new_preset_tag.set(String::new());
                            st.new_preset_prompt.set(String::new());
                            st.new_preset_inst.set(false);
                            st.notify("Пресет добавлен");
                        }),
                )
                .child(
                    Button::new("Сбросить стандартные (10 стилей)")
                        .class("btn-small")
                        .on_click(move || {
                            apply_settings(st, |cfg| cfg.presets = crate::settings::default_presets());
                            st.notify("Стандартные пресеты восстановлены");
                        }),
                ),
        );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(card(
                "Быстрые пресеты промптов",
                "Появляются в «ИИ-Диджее» над строкой ввода: один клик — и LLM сразу сочиняет и запускает генерацию трека.",
                list_col,
            ))
            .child(card(
                "Добавить свой пресет",
                "Сохраните любимый стиль или настроение для быстрого запуска в один клик.",
                add_form,
            )),
    )
}

fn skills_section(st: St, s: &Settings) -> W {
    let mut list_col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);

    for sk in &s.skills {
        let id_toggle = sk.id.clone();
        let id_del = sk.id.clone();
        list_col = list_col.child(
            DecoratedBox::new().class("skill-item").child(
                Column::new()
                    .gap(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(
                        Row::new()
                            .gap(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(
                                DecoratedBox::new().class("grow").child(
                                    Column::new()
                                        .gap(2.0)
                                        .child(Text::new(sk.name.clone()).class("set-label"))
                                        .child(Text::new(sk.description.clone()).class("row-sub")),
                                ),
                            )
                            .child(Toggle::with_state(sk.enabled).on_change(move |on| {
                                let id = id_toggle.clone();
                                apply_settings(st, |cfg| {
                                    if let Some(item) = cfg.skills.iter_mut().find(|x| x.id == id) {
                                        item.enabled = on;
                                    }
                                });
                            }))
                            .child(icon_button_sm(icons::DELETE, "Удалить скилл", move || {
                                let id = id_del.clone();
                                apply_settings(st, |cfg| cfg.skills.retain(|x| x.id != id));
                            })),
                    )
                    .child(Text::new(sk.prompt.clone()).class("skill-prompt")),
            ),
        );
    }

    let name_val = st.new_skill_name.get_untracked();
    let desc_val = st.new_skill_desc.get_untracked();
    let prompt_val = st.new_skill_prompt.get_untracked();

    let add_form = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            TextField::with_text(name_val)
                .placeholder("Название скилла (например: «Рок 90-х»)")
                .on_change(move |v| st.new_skill_name.set(v.to_string())),
        )
        .child(
            TextField::with_text(desc_val)
                .placeholder("Краткое описание")
                .on_change(move |v| st.new_skill_desc.set(v.to_string())),
        )
        .child(
            DecoratedBox::new().class("skill-editor-wrap").child(
                MultilineTextEdit::new()
                    .text(prompt_val)
                    .placeholder("Инструкция для ИИ-композитора и диджея...")
                    .rows(3)
                    .on_change(move |v| st.new_skill_prompt.set(v.to_string())),
            ),
        )
        .child(
            Row::new()
                .gap(8.0)
                .child(
                    Button::new("Добавить скилл")
                        .icon(icons::ADD)
                        .class("btn-small btn-primary")
                        .on_click(move || {
                            let name = st.new_skill_name.get_untracked().trim().to_string();
                            let desc = st.new_skill_desc.get_untracked().trim().to_string();
                            let prompt = st.new_skill_prompt.get_untracked().trim().to_string();
                            if name.is_empty() || prompt.is_empty() {
                                st.notify("Укажите название и инструкцию скилла");
                                return;
                            }
                            let ts = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0);
                            apply_settings(st, |cfg| {
                                cfg.skills.push(Skill {
                                    id: format!("custom-{ts}"),
                                    name,
                                    description: desc,
                                    prompt,
                                    enabled: true,
                                });
                            });
                            st.new_skill_name.set(String::new());
                            st.new_skill_desc.set(String::new());
                            st.new_skill_prompt.set(String::new());
                            st.notify("Скилл добавлен");
                        }),
                )
                .child(
                    Button::new("Сбросить стандартные")
                        .class("btn-small")
                        .on_click(move || {
                            apply_settings(st, |cfg| cfg.skills = crate::settings::default_skills());
                            st.notify("Стандартные скиллы восстановлены");
                        }),
                ),
        );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(card(
                "Скиллы ИИ-композитора",
                "Включённые скиллы автоматически передаются в системный промпт LLM при написании текстов и подборе тегов стиля.",
                list_col,
            ))
            .child(card(
                "Новый скилл",
                "Создайте собственное правило для любимого жанра, подачи текста или аранжировки.",
                add_form,
            )),
    )
}

fn plugins_section(st: St) -> W {
    let plugs = st.plugins.get();
    let mut list_col = Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);

    for p in plugs {
        let loc = p
            .path
            .as_ref()
            .map(|x| x.display().to_string())
            .unwrap_or_else(|| "Встроенный плагин (zaycev.net + sefon.pro)".into());
        list_col = list_col.child(
            DecoratedBox::new().class("dir-row").child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(icons::EXTENSION).class("accent-icon"))
                    .child(
                        DecoratedBox::new().class("grow").child(
                            Column::new()
                                .gap(2.0)
                                .child(Text::new(p.name).class("set-label"))
                                .child(Text::new(p.description).class("row-sub"))
                                .child(Text::new(loc).max_lines(1).class("mono-path")),
                        ),
                    ),
            ),
        );
    }

    let actions = Row::new()
        .gap(8.0)
        .child(
            Button::new("Открыть папку плагинов")
                .icon(icons::FOLDER_OPEN)
                .class("btn-small")
                .on_click(move || {
                    let dir = crate::plugins::ensure_user_dir();
                    let _ = crate::plugins::export_builtin_if_missing(&dir);
                    crate::plugins::open_plugins_dir();
                }),
        )
        .child(
            Button::new("Перезагрузить")
                .icon(icons::REFRESH)
                .class("btn-small")
                .on_click(move || {
                    let loaded = crate::plugins::music::plugins();
                    if let Some(first) = loaded.first() {
                        st.active_plugin.set(first.id.clone());
                    }
                    st.plugins.set(loaded);
                    st.online_categories.set(Vec::new());
                    st.notify("Список Rhai-плагинов обновлён");
                }),
        );

    Box::new(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(card(
                "Плагины музыки (Rhai)",
                "Скрипты поиска и скачивания музыки (перенесены из Vexforge). Пользовательские .rhai-файлы загружаются из ~/.config/syn-audio-player/plugins/.",
                Column::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(list_col)
                    .child(actions),
            )),
    )
}

fn pick_folder(st: St, is_output: bool) {
    std::thread::spawn(move || {
        let title = if is_output {
            "Папка для сгенерированных ИИ-треков"
        } else {
            "Папка для скачанных треков"
        };
        let Some(dir) = rfd::FileDialog::new().set_title(title).pick_folder() else {
            return;
        };
        syngui::async_runtime::run_on_main_thread(move || {
            apply_settings(st, |cfg| {
                if is_output {
                    cfg.output_dir = dir;
                } else {
                    cfg.download_dir = dir;
                }
            });
            crate::player::rescan(st);
        });
    });
}

fn open_dir(path: &PathBuf) {
    let _ = std::fs::create_dir_all(path);
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}
