use serde::{Deserialize, Serialize};
use serde_json::json;
use synaptixd::{Client, Message, Params};

use crate::ai::{RadioSession, RecognizedStyle, ReferenceMode, SongPlan};
use crate::settings::Settings;
use crate::state::CancelSlot;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DjIntent {
    pub action: String,
    #[serde(default)]
    pub style_request: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub continuous: bool,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub use_current_playing: bool,
    #[serde(default)]
    pub duration_sec: Option<u32>,
    #[serde(default)]
    pub reply: String,
}

pub fn refers_to_now_playing(text: &str) -> bool {
    let low = text.to_lowercase();
    [
        "сейчас играет",
        "играет сейчас",
        "текущ",
        "эта песня",
        "этот трек",
        "эту песню",
        "как играет",
        "что играет",
        "играющ",
        "current track",
        "playing now",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn is_stop_radio_cmd(low: &str) -> bool {
    low.contains("стоп радио")
        || low.contains("останови радио")
        || low.contains("выключи радио")
        || low.contains("хватит генер")
        || low.contains("перестань генер")
        || low.contains("не генери больше")
        || low.contains("останови автогенерац")
        || low.contains("stop radio")
}

fn is_pure_continue_cmd(low: &str) -> bool {
    let has_trigger = low.contains("продолж")
        || low.contains("генери дальше")
        || low.contains("генерируй дальше")
        || low.contains("возобнови радио")
        || low.contains("включи радио")
        || low.contains("давай ещё")
        || low.contains("давай еще")
        || low.contains("ещё трек")
        || low.contains("еще трек")
        || low.contains("ещё песн")
        || low.contains("еще песн")
        || low == "ещё"
        || low == "еще"
        || low == "дальше"
        || low == "continue"
        || low == "more";
    if !has_trigger {
        return false;
    }
    let filler = [
        "продолжи",
        "продолжай",
        "продолжить",
        "генерить",
        "генерировать",
        "генери",
        "генерируй",
        "генерацию",
        "дальше",
        "радио",
        "ещё",
        "еще",
        "трек",
        "треки",
        "треков",
        "песню",
        "песни",
        "песен",
        "музыку",
        "давай",
        "пожалуйста",
        "плиз",
        "возобнови",
        "включи",
        "обратно",
        "снова",
        "мне",
        "в",
        "том",
        "же",
        "стиле",
        "духе",
        "так",
        "continue",
        "more",
    ];
    let rest: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !filler.contains(w))
        .collect();
    rest.is_empty()
}

fn fast_route(
    text: &str,
    has_attachment: bool,
    has_playing: bool,
    has_radio_context: bool,
) -> Option<DjIntent> {
    let low = text.to_lowercase();
    if !has_attachment && is_stop_radio_cmd(&low) {
        return Some(DjIntent {
            action: "stop_radio".into(),
            style_request: String::new(),
            query: String::new(),
            continuous: false,
            instrumental: false,
            use_current_playing: false,
            duration_sec: None,
            reply: String::new(),
        });
    }
    if !has_attachment && has_radio_context && is_pure_continue_cmd(&low) {
        return Some(DjIntent {
            action: "continue_radio".into(),
            style_request: String::new(),
            query: String::new(),
            continuous: true,
            instrumental: false,
            use_current_playing: false,
            duration_sec: None,
            reply: String::new(),
        });
    }
    let instrumental = low.contains("инструментал")
        || low.contains("без слов")
        || low.contains("без вокала")
        || low.contains("минус");
    let wants_remix = low.contains("ремикс")
        || low.contains("remix")
        || low.contains("перепой")
        || low.contains("переделай песню")
        || low.contains("кавер")
        || low.contains("cover")
        || low.contains("с тем же текстом")
        || low.contains("сохрани слова");
    let wants_lyrics_inspired = low.contains("по мотивам текста")
        || low.contains("на основе текста")
        || low.contains("на основании текста")
        || low.contains("по тексту")
        || low.contains("по смыслу текста")
        || low.contains("по смыслу")
        || low.contains("продолжение песни")
        || low.contains("в духе текста");
    let use_cur = !has_attachment
        && has_playing
        && (refers_to_now_playing(text) || wants_remix || wants_lyrics_inspired);
    if has_attachment || use_cur {
        if wants_remix {
            return Some(DjIntent {
                action: "remix_track".into(),
                style_request: text.to_string(),
                query: String::new(),
                continuous: false,
                instrumental,
                use_current_playing: use_cur,
                duration_sec: None,
                reply: String::new(),
            });
        }
        if wants_lyrics_inspired {
            return Some(DjIntent {
                action: "generate_from_lyrics".into(),
                style_request: text.to_string(),
                query: String::new(),
                continuous: true,
                instrumental,
                use_current_playing: use_cur,
                duration_sec: None,
                reply: String::new(),
            });
        }
        let wants_gen = low.contains("генер")
            || low.contains("сочини")
            || low.contains("создай")
            || low.contains("похож")
            || low.contains("в том же стиле")
            || low.contains("в таком же стиле")
            || low.contains("как сейчас играет")
            || low.contains("сделай");
        let wants_rec = low.contains("жанр")
            || low.contains("голос")
            || low.contains("вокал")
            || low.contains("bpm")
            || low.contains("текст")
            || low.contains("слова")
            || low.contains("узнай")
            || low.contains("опиши")
            || low.contains("распознай")
            || low.contains("извлеки")
            || low.contains("что это")
            || low.contains("что играет")
            || low.contains("что за");
        if wants_gen {
            return Some(DjIntent {
                action: "generate_from_reference".into(),
                style_request: text.to_string(),
                query: String::new(),
                continuous: true,
                instrumental,
                use_current_playing: use_cur,
                duration_sec: None,
                reply: String::new(),
            });
        }
        if wants_rec || text.trim().is_empty() {
            return Some(DjIntent {
                action: "recognize_audio".into(),
                style_request: String::new(),
                query: String::new(),
                continuous: false,
                instrumental: false,
                use_current_playing: use_cur,
                duration_sec: None,
                reply: String::new(),
            });
        }
    }
    if low.starts_with("скачай ") || low.starts_with("скачать ") {
        let q = text
            .split_once(' ')
            .map(|(_, rest)| rest.trim())
            .unwrap_or("")
            .trim_start_matches("трек ")
            .trim_start_matches("песню ")
            .trim()
            .to_string();
        if !q.is_empty() {
            return Some(DjIntent {
                action: "download_track".into(),
                style_request: String::new(),
                query: q,
                continuous: false,
                instrumental: false,
                use_current_playing: false,
                duration_sec: None,
                reply: String::new(),
            });
        }
    }
    None
}

fn llm_params(settings: &Settings) -> Params {
    let mut p = Params::new().with("thinking", settings.llm_thinking);
    if settings.llm_thinking {
        let lvl = settings.llm_reasoning.trim();
        if !lvl.is_empty() {
            p = p.with("reasoning", lvl);
        }
    }
    p
}

pub fn parse_intent(
    user_text: &str,
    has_attachment: bool,
    currently_playing: Option<&str>,
    radio: &RadioSession,
    recent_chat: &[String],
    settings: &Settings,
    cancel: &CancelSlot,
) -> Result<DjIntent, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let trimmed = user_text.trim();
    if let Some(fast) = fast_route(
        trimmed,
        has_attachment,
        currently_playing.is_some(),
        radio.has_context(),
    ) {
        return Ok(fast);
    }

    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    cancel.set_canceller(client.canceller());

    let schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": [
                    "continue_radio",
                    "stop_radio",
                    "remix_track",
                    "generate_from_lyrics",
                    "generate_from_reference",
                    "generate_style",
                    "recognize_audio",
                    "download_track",
                    "play_local",
                    "chat"
                ]
            },
            "style_request": { "type": "string" },
            "query": { "type": "string" },
            "continuous": { "type": "boolean" },
            "instrumental": { "type": "boolean" },
            "use_current_playing": { "type": "boolean" },
            "duration_sec": { "type": ["integer", "null"] },
            "reply": { "type": "string" }
        },
        "required": ["action", "style_request", "query", "continuous", "instrumental", "use_current_playing", "reply"]
    });

    let skills = crate::settings::active_skills_prompt(settings);
    let now_info = currently_playing.unwrap_or("ничего не играет");
    let radio_info = radio.context_summary();
    let history_block = if recent_chat.is_empty() {
        String::new()
    } else {
        format!("\nПоследние сообщения диалога:\n{}\n", recent_chat.join("\n"))
    };
    let system = format!(
        concat!(
            "Ты маршрутизатор команд умного музыкального плеера «Музыка».\n",
            "Определи намерение пользователя с учётом контекста диалога и ИИ-радио, и верни JSON строго по схеме.\n",
            "Правила выбора action:\n",
            "- continue_radio: если уже есть контекст сессии ИИ-радио и пользователь просит продолжить генерацию («продолжи», «продолжай генерить», «ещё треков», «дальше», «возобнови радио») или продолжить с небольшим уточнением («продолжи, но быстрее», «добавь гитар», «теперь с вокалом» — в style_request укажи ТОЛЬКО уточнение, иначе оставь пустым). НЕ используй generate_from_reference для продолжения уже идущей/остановленной сессии!\n",
            "- stop_radio: если пользователь просит остановить фоновое радио или автогенерацию.\n",
            "- remix_track: если пользователь просит сделать ремикс, кавер или переаранжировку прикреплённого или текущего играющего трека с сохранением его текста/слов (например «сделай ремикс в стиле синтвейв», «сделай фонк-ремикс»). Если референс — текущий играющий трек, ставь use_current_playing: true.\n",
            "- generate_from_lyrics: если пользователь просит сочинить НОВУЮ песню на основе/по мотивам текста, смысла или сюжета прикреплённого или текущего трека («новая по тексту», «на основании этого текста», «продолжение песни»). Если референс — текущий играющий трек, ставь use_current_playing: true.\n",
            "- generate_from_reference: если прикреплён аудиофайл ИЛИ пользователь просит прослушать текущий играющий трек как новый референс и сгенерировать похожую музыку («как сейчас играет», «в стиле текущего трека»). Если референс — текущий играющий трек, ставь use_current_playing: true.\n",
            "- recognize_audio: если прикреплён аудиофайл ИЛИ пользователь спрашивает жанр, стиль, BPM, голос, инструменты или текст текущего играющего трека (ставь use_current_playing: true, если про текущий трек).\n",
            "- generate_style: если пользователь просит сгенерировать, сочинить или «играй музыку в стиле ...» в новом стиле без опоры на конкретный аудиофайл. Если просит «песни» во множественном числе или «играй музыку в стиле ...» — ставь continuous: true.\n",
            "- download_track: если пользователь просит скачать или найти онлайн конкретный трек/исполнителя (помести запрос поиска в query).\n",
            "- play_local: если пользователь просит включить уже имеющийся трек из локальной библиотеки (помести название/ключевые слова в query).\n",
            "- chat: обычный вопрос о музыке без запуска генерации/скачивания (помести краткий ответ на русском в reply).\n",
            "Если пользователь просит без слов / минус / инструментал — ставь instrumental: true.\n",
            "Если указана длительность (например 3 минуты = 180, 1 минута = 60) — заполни duration_sec, иначе null.\n",
            "Прикреплён аудиофайл: {}.\n",
            "Сейчас играет в плеере: {}.\n",
            "Контекст сессии ИИ-радио: {}.{}\n{}"
        ),
        if has_attachment { "да" } else { "нет" },
        now_info,
        radio_info,
        history_block,
        skills
    );

    let messages = vec![Message::system(system), Message::user(trimmed)];
    let params = llm_params(settings);

    let res = client.generate_json(&settings.llm_model, messages, &schema, &params, |_| {});
    cancel.set_canceller(None);

    match res {
        Ok((val, gen)) => {
            tracing::info!(
                "dj.parse_intent model={} tokens={} finish={} thinking_len={} text={}",
                settings.llm_model,
                gen.tokens,
                gen.finish_reason,
                gen.thinking.len(),
                gen.text.trim()
            );
            if !gen.thinking.trim().is_empty() {
                tracing::info!("dj.parse_intent thinking:\n{}", gen.thinking.trim());
            }
            serde_json::from_value::<DjIntent>(val)
                .map_err(|e| format!("Не удалось разобрать команду ИИ: {e}"))
        }
        Err(e) => {
            tracing::warn!("LLM intent fallback: {e}");
            Ok(heuristic_intent(trimmed, has_attachment, currently_playing.is_some()))
        }
    }
}

fn heuristic_intent(text: &str, has_attachment: bool, has_playing: bool) -> DjIntent {
    let low = text.to_lowercase();
    let instrumental = low.contains("инструментал") || low.contains("без слов") || low.contains("без вокала") || low.contains("минус");
    let use_cur = !has_attachment && has_playing && refers_to_now_playing(text);
    if low.contains("скачай") || low.contains("скачать") || low.contains("найди песню") || low.contains("найди трек") {
        let q = text
            .replace("скачай", "")
            .replace("Скачай", "")
            .replace("скачать", "")
            .replace("трек", "")
            .replace("песню", "")
            .trim()
            .to_string();
        return DjIntent {
            action: "download_track".into(),
            style_request: String::new(),
            query: if q.is_empty() { text.to_string() } else { q },
            continuous: false,
            instrumental: false,
            use_current_playing: false,
            duration_sec: None,
            reply: String::new(),
        };
    }
    if has_attachment || use_cur {
        if low.contains("генер") || low.contains("сочини") || low.contains("создай") || low.contains("похож") || low.contains("в том же стиле") || low.contains("в таком же стиле") || low.contains("как сейчас играет") {
            return DjIntent {
                action: "generate_from_reference".into(),
                style_request: text.to_string(),
                query: String::new(),
                continuous: true,
                instrumental,
                use_current_playing: use_cur,
                duration_sec: None,
                reply: String::new(),
            };
        }
        return DjIntent {
            action: "recognize_audio".into(),
            style_request: String::new(),
            query: String::new(),
            continuous: false,
            instrumental: false,
            use_current_playing: use_cur,
            duration_sec: None,
            reply: String::new(),
        };
    }
    DjIntent {
        action: "generate_style".into(),
        style_request: text.to_string(),
        query: String::new(),
        continuous: low.contains("песни") || low.contains("треки") || low.contains("играй") || low.contains("радио"),
        instrumental,
        use_current_playing: false,
        duration_sec: None,
        reply: String::new(),
    }
}

pub fn compose_song_plan(
    style_request: &str,
    recognized: Option<&RecognizedStyle>,
    previous_titles: &[String],
    instrumental: bool,
    ref_mode: ReferenceMode,
    duration_target: Option<u32>,
    settings: &Settings,
    cancel: &CancelSlot,
) -> Result<SongPlan, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    cancel.set_canceller(client.canceller());

    let lyrics_schema = if instrumental {
        json!({ "type": "string" })
    } else {
        json!({ "type": "string", "minLength": 1 })
    };
    let schema = json!({
        "type": "object",
        "properties": {
            "session_name": { "type": "string", "minLength": 1 },
            "title": { "type": "string", "minLength": 1 },
            "artist": { "type": "string", "minLength": 1 },
            "genre": { "type": "string" },
            "mood": { "type": "string" },
            "bpm": { "type": ["integer", "null"] },
            "style_prompt": { "type": "string", "minLength": 1 },
            "lyrics": lyrics_schema,
            "duration_sec": { "type": "integer" }
        },
        "required": ["session_name", "title", "artist", "genre", "mood", "style_prompt", "lyrics", "duration_sec"]
    });

    let skills = crate::settings::active_skills_prompt(settings);
    let system = format!(
        concat!(
            "Ты профессиональный музыкальный продюсер и автор песен для генератора музыки ACE Step Flash.\n",
            "Твоя задача — сочинить полностью оригинальный трек и вернуть JSON строго по схеме:\n",
            "- session_name: короткое выразительное название всей музыкальной сессии/подборки (2–4 слова на русском, например «Неоновый Киберпанк», «Ночной Дрифт», «Холодный Постпанк»).\n",
            "- title: яркое запоминающееся название песни (на языке песни, без номера трека).\n",
            "- artist: короткое имя ИИ-проекта/артиста под стиль (например «Synaptix Wave», «Ночной Код»).\n",
            "- genre: жанр на русском.\n",
            "- mood: настроение на русском.\n",
            "- bpm: число BPM (например 122).\n",
            "- style_prompt: подробное описание звучания НА АНГЛИЙСКОМ языке через запятую для ACE Step (жанр, поджанр, темп BPM, тональность, вокал, ведущие инструменты, бас, ударные, сведение, атмосфера).\n",
            "- lyrics: ОБЯЗАТЕЛЬНО полноценный текст песни (24–42 строки) с тегами [Intro], [Verse 1], [Pre-Chorus], [Chorus], [Verse 2], [Chorus], [Bridge], [Outro], без зацикленных повторов. Если в стиле несколько вокалистов или хор, отмечай смены в секциях (например [Verse 1], [Chorus - Choir]). НИКОГДА не оставляй поле lyrics пустым для вокальной песни; только если Инструментал = да — напиши «[Instrumental]».\n",
            "- duration_sec: естественный прогноз длительности трека в секундах под его темп BPM, структуру и объём текста (обычно 150–260 сек для полноценной песни и 150–240 сек для полноценного инструментального трека; если задана конкретная длительность — ориентируйся на неё).\n",
            "{}"
        ),
        skills
    );

    let duration_line = match duration_target {
        Some(sec) => format!("Желаемая длительность: {sec} секунд."),
        None => "Длительность: авто — сам оцени естественную длительность трека в поле duration_sec (в секундах под темп BPM, жанр и длину текста).".into(),
    };
    let mut prompt = format!(
        "Запрос пользователя: {}\n{}\nИнструментал (без вокала): {}.\n",
        if style_request.trim().is_empty() {
            "Создай выразительную песню в стиле референса"
        } else {
            style_request.trim()
        },
        duration_line,
        if instrumental { "да" } else { "нет" }
    );

    if let Some(rec) = recognized {
        match ref_mode {
            ReferenceMode::Remix => {
                prompt.push_str(&format!(
                    "\nРЕЖИМ РЕМИКСА / ПЕРЕАРАНЖИРОВКИ. Дан полный анализ исходного трека и текст песни, извлечённый ASR.\nТвоя задача:\n1) Опирайся на извлечённый текст оригинала: аккуратно исправь возможные опечатки/ослышки ASR, сохрани реальные слова, смысл и припев песни, разбей строки по ритму и ОБЯЗАТЕЛЬНО расставь структурные теги ACE Step Flash: [Intro], [Verse 1], [Pre-Chorus], [Chorus], [Verse 2], [Pre-Chorus], [Chorus], [Bridge], [Final Chorus], [Outro] (и при наличии нескольких вокалистов/хора — укажи их в тегах).\n2) В поле style_prompt создай подробное английское описание звучания РЕМИКСА по запросу пользователя (если пользователь указал новый жанр/стиль — перенеси песню в этот стиль; если нет — сделай современную выразительную ремикс-аранжировку на основе оригинала).\n3) В title укажи название ремикса.\n\nАнализ исходного трека:\n- Жанр: {} ({})\n- BPM: {:?}\n- Тональность: {}\n- Настроение / энергия: {} ({})\n- Вокал: {} | Состав: {} | Тембр: {} | Техника: {}\n- Подробное описание голоса: {}\n- Продакшн и сведение: {}\n- Инструменты: {}\n- Теги звучания: {}\n- Описание: {}\n",
                    rec.genre,
                    rec.subgenre,
                    rec.bpm,
                    rec.key,
                    rec.mood,
                    rec.energy,
                    rec.vocals,
                    rec.vocal_gender,
                    rec.vocal_timbre,
                    rec.vocal_technique,
                    rec.voice_description,
                    rec.production,
                    rec.instruments.join(", "),
                    rec.style_tags,
                    rec.summary
                ));
                if !rec.extracted_lyrics.trim().is_empty() {
                    prompt.push_str(&format!(
                        "\nИзвлечённый текст оригинала (ASR — исправь опечатки распознавания и разметкой [Intro]/[Verse]/[Pre-Chorus]/[Chorus]/[Bridge]/[Outro] оформи для ACE Flash):\n{}\n",
                        rec.extracted_lyrics.trim()
                    ));
                }
            }
            ReferenceMode::InspiredByLyrics => {
                prompt.push_str(&format!(
                    "\nРЕЖИМ «НОВАЯ ПЕСНЯ ПО МОТИВАМ ТЕКСТА И СТИЛЯ». Дан полный музыкальный анализ референса и его распознанный текст.\nТвоя задача:\n1) Внимательно прочти распознанный текст оригинала — пойми его тему, настроение, образы, стиль речи, ритмический размер, структуру куплетов/припева и энергетику.\n2) На основании этого текста и смысла сочини ПОЛНОСТЬЮ НОВУЮ оригинальную песню (свежие рифмы, новые строки, новый цепляющий припев в том же духе/тематике/подаче — не копируй дословно строки и выкрики оригинала).\n3) В поле style_prompt сохрани музыкальный стиль, тембр и состав голосов, темп, продакшн и атмосферу референса (без упоминания конкретных слов песни).\n\nАнализ аудио-референса:\n- Жанр: {} ({})\n- BPM: {:?}\n- Тональность: {}\n- Настроение / энергия: {} ({})\n- Вокал: {} | Состав: {} | Тембр: {} | Техника: {}\n- Подробное описание голоса: {}\n- Продакшн и сведение: {}\n- Инструменты: {}\n- Теги звучания: {}\n- Описание: {}\n",
                    rec.genre,
                    rec.subgenre,
                    rec.bpm,
                    rec.key,
                    rec.mood,
                    rec.energy,
                    rec.vocals,
                    rec.vocal_gender,
                    rec.vocal_timbre,
                    rec.vocal_technique,
                    rec.voice_description,
                    rec.production,
                    rec.instruments.join(", "),
                    rec.style_tags,
                    rec.summary
                ));
                if !rec.extracted_lyrics.trim().is_empty() {
                    prompt.push_str(&format!(
                        "\nРаспознанный текст оригинала (ASR — используй его как творческую основу по смыслу, настроению, ритмике и стилю речи, чтобы сочинить новую оригинальную песню):\n{}\n",
                        rec.extracted_lyrics.trim()
                    ));
                }
            }
            ReferenceMode::StyleOnly => {
                prompt.push_str(&format!(
                    "\nАнализ аудио-референса (сохрани этот музыкальный стиль, тембр и состав голосов, энергию и продакшн, но напиши ПОЛНОСТЬЮ НОВУЮ оригинальную композицию на свежую тему; СТРОГО НЕ копируй и НЕ вставляй в style_prompt и lyrics никакие конкретные слова, слоги, выкрики или фразы из оригинала):\n- Жанр: {} ({})\n- BPM: {:?}\n- Тональность: {}\n- Настроение / энергия: {} ({})\n- Вокал: {} | Состав: {} | Тембр: {} | Техника: {}\n- Подробное описание голоса: {}\n- Продакшн и сведение: {}\n- Инструменты: {}\n- Теги звучания: {}\n- Описание: {}\n",
                    rec.genre,
                    rec.subgenre,
                    rec.bpm,
                    rec.key,
                    rec.mood,
                    rec.energy,
                    rec.vocals,
                    rec.vocal_gender,
                    rec.vocal_timbre,
                    rec.vocal_technique,
                    rec.voice_description,
                    rec.production,
                    rec.instruments.join(", "),
                    rec.style_tags,
                    rec.summary
                ));
            }
        }
    }

    if !previous_titles.is_empty() {
        prompt.push_str(&format!(
            "\nУже сгенерированные в этой сессии песни (придумай СОВЕРШЕННО новую тему, новое название и свежие образы, не повторяйся): {}.\n",
            previous_titles.join(", ")
        ));
    }

    let schema_str = schema.to_string();
    let attempts: &[Option<&str>] = &[
        None,
        Some("\nВАЖНО: обязательно заполни поле lyrics полным текстом песни (24–36 строк с [Intro], [Verse 1], [Chorus], [Verse 2], [Bridge], [Outro]) — не оставляй lyrics пустым!"),
    ];

    let mut last_err = String::new();
    let mut best_recovered: Option<SongPlan> = None;

    for (attempt_idx, extra_hint) in attempts.iter().enumerate() {
        if cancel.is_cancelled() {
            cancel.set_canceller(None);
            return Err("Отменено".into());
        }
        let mut user_prompt = prompt.clone();
        if let Some(hint) = extra_hint {
            user_prompt.push_str(hint);
        }
        let messages = vec![Message::system(system.clone()), Message::user(user_prompt)];
        let params = llm_params(settings).with("json_schema", schema_str.clone());

        let gen = match client.generate_with(&settings.llm_model, messages, &params, |_| {}) {
            Ok(g) => g,
            Err(e) => {
                tracing::warn!(
                    "dj.compose_song_plan attempt={} model={} error={e}",
                    attempt_idx + 1,
                    settings.llm_model
                );
                last_err = format!("LLM ({}): {e}", settings.llm_model);
                if cancel.is_cancelled() {
                    cancel.set_canceller(None);
                    return Err("Отменено".into());
                }
                continue;
            }
        };

        tracing::info!(
            "dj.compose_song_plan attempt={} model={} prompt_tokens={} tokens={} finish={} thinking_open={} thinking_forced={} thinking_len={} text_len={}",
            attempt_idx + 1,
            settings.llm_model,
            gen.prompt_tokens,
            gen.tokens,
            gen.finish_reason,
            gen.thinking_open,
            gen.thinking_forced,
            gen.thinking.len(),
            gen.text.len()
        );
        if !gen.thinking.trim().is_empty() {
            tracing::info!(
                "dj.compose_song_plan attempt={} thinking:\n{}",
                attempt_idx + 1,
                gen.thinking.trim()
            );
        }
        tracing::info!(
            "dj.compose_song_plan attempt={} raw_text:\n{}",
            attempt_idx + 1,
            gen.text.trim()
        );

        let raw = gen.text.trim();
        match parse_song_plan_strict(raw) {
            Ok(plan) => {
                let finalized = finalize_song_plan(
                    plan,
                    recognized,
                    previous_titles,
                    instrumental,
                    duration_target,
                );
                if instrumental || lyrics_have_words(&finalized.lyrics) {
                    cancel.set_canceller(None);
                    return Ok(finalized);
                }
                tracing::warn!(
                    "compose_song_plan attempt {} returned empty lyrics for vocal song, retrying",
                    attempt_idx + 1
                );
                last_err = format!(
                    "LLM ({}) вернула пустой текст песни (lyrics)",
                    settings.llm_model
                );
            }
            Err(e) => {
                tracing::warn!(
                    "compose_song_plan attempt {} JSON parse failed ({e}), attempting recovery",
                    attempt_idx + 1
                );
                if let Some(rec_plan) = recover_truncated_song_plan(raw) {
                    let has_core = !rec_plan.style_prompt.trim().is_empty()
                        && (instrumental || lyrics_have_words(&rec_plan.lyrics));
                    if has_core {
                        cancel.set_canceller(None);
                        return Ok(finalize_song_plan(
                            rec_plan,
                            recognized,
                            previous_titles,
                            instrumental,
                            duration_target,
                        ));
                    }
                    if best_recovered.is_none()
                        && (instrumental || lyrics_have_words(&rec_plan.lyrics))
                    {
                        best_recovered = Some(rec_plan);
                    }
                }
                last_err = format!("LLM ({}): ответ не JSON: {e}", settings.llm_model);
            }
        }
    }

    cancel.set_canceller(None);
    if let Some(plan) = best_recovered {
        return Ok(finalize_song_plan(
            plan,
            recognized,
            previous_titles,
            instrumental,
            duration_target,
        ));
    }
    Err(last_err)
}

fn parse_song_plan_strict(raw: &str) -> Result<SongPlan, String> {
    if let Ok(plan) = serde_json::from_str::<SongPlan>(raw) {
        return Ok(plan);
    }
    if let (Some(start), Some(end)) = (raw.find('{'), raw.rfind('}')) {
        if end > start {
            if let Ok(plan) = serde_json::from_str::<SongPlan>(&raw[start..=end]) {
                return Ok(plan);
            }
        }
    }
    serde_json::from_str::<SongPlan>(raw).map_err(|e| e.to_string())
}

fn sanitize_short_field(raw: &str, max_chars: usize) -> String {
    let cut = raw
        .split("\",\"")
        .next()
        .unwrap_or(raw)
        .split("\\n")
        .next()
        .unwrap_or(raw);
    let line = cut
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .trim_matches(|c| matches!(c, '"' | '\'' | '«' | '»' | ',' | ':'))
        .trim();
    line.chars().take(max_chars).collect()
}

fn finalize_song_plan(
    mut plan: SongPlan,
    recognized: Option<&RecognizedStyle>,
    previous_titles: &[String],
    instrumental: bool,
    duration_target: Option<u32>,
) -> SongPlan {
    plan.session_name = sanitize_short_field(&plan.session_name, 48);
    plan.title = sanitize_short_field(&plan.title, 100);
    plan.artist = sanitize_short_field(&plan.artist, 64);
    plan.genre = sanitize_short_field(&plan.genre, 120);
    plan.mood = sanitize_short_field(&plan.mood, 120);
    plan.lyrics = sanitize_lyrics(&plan.lyrics);
    if plan.title.trim().is_empty() {
        plan.title = format!("AI Track {}", previous_titles.len() + 1);
    }
    if plan.genre.trim().is_empty() {
        if let Some(r) = recognized {
            if !r.genre.trim().is_empty() {
                plan.genre = r.genre.clone();
            }
        }
    }
    if plan.mood.trim().is_empty() {
        if let Some(r) = recognized {
            if !r.mood.trim().is_empty() {
                plan.mood = r.mood.clone();
            }
        }
    }
    if plan.bpm.is_none() {
        plan.bpm = recognized.and_then(|r| r.bpm);
    }
    if plan.style_prompt.trim().is_empty() {
        plan.style_prompt = recognized
            .map(|r| r.style_tags.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "modern russian pop synthwave, 120 BPM, punchy drums, rich synths, studio mix".into());
    }
    if instrumental {
        plan.lyrics = "[Instrumental]".into();
        if !plan.style_prompt.to_ascii_lowercase().contains("instrumental") {
            plan.style_prompt.push_str(", instrumental, no vocals");
        }
    }
    plan.duration_sec = match duration_target {
        Some(target) => Some(target.clamp(25, 360)),
        None => plan.duration_sec.map(|d| d.clamp(30, 360)),
    };
    plan
}

fn lyrics_have_words(lyrics: &str) -> bool {
    let mut lines_with_words = 0usize;
    for line in lyrics.lines() {
        let t = line.trim();
        if t.is_empty() || (t.starts_with('[') && t.ends_with(']')) {
            continue;
        }
        if t.chars().any(|c| c.is_alphabetic()) {
            lines_with_words += 1;
        }
    }
    lines_with_words >= 4
}

fn sanitize_lyrics(raw: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut repeat_run = 0usize;
    let mut prev_norm = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if out.last().is_some_and(|l| !l.is_empty()) {
                out.push("");
            }
            continue;
        }
        let norm = trimmed.to_lowercase();
        if norm == prev_norm {
            repeat_run += 1;
            if repeat_run >= 3 {
                continue;
            }
        } else {
            repeat_run = 0;
            prev_norm = norm;
        }
        out.push(trimmed);
    }
    out.join("\n").trim().to_string()
}

fn recover_truncated_song_plan(raw: &str) -> Option<SongPlan> {
    if !raw.contains('{') {
        return None;
    }
    let (session_name, _) = extract_json_str(raw, "session_name");
    let (title, _) = extract_json_str(raw, "title");
    let (artist, _) = extract_json_str(raw, "artist");
    let (genre, _) = extract_json_str(raw, "genre");
    let (mood, _) = extract_json_str(raw, "mood");
    let (style_prompt, _) = extract_json_str(raw, "style_prompt");
    let (mut lyrics, lyrics_closed) = extract_json_str(raw, "lyrics");
    if !lyrics_closed && !lyrics.is_empty() {
        if let Some(pos) = lyrics.rfind('\n') {
            lyrics.truncate(pos);
        }
    }
    let bpm = extract_json_u32(raw, "bpm");
    let duration_sec = extract_json_u32(raw, "duration_sec");
    if title.is_empty() && style_prompt.is_empty() && lyrics.is_empty() && genre.is_empty() {
        return None;
    }
    Some(SongPlan {
        session_name,
        title,
        artist,
        genre,
        mood,
        bpm,
        style_prompt,
        lyrics,
        duration_sec,
    })
}

fn find_json_value_start<'a>(src: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let mut offset = 0usize;
    while let Some(rel) = src[offset..].find(&pat) {
        let idx = offset + rel;
        let after_key = &src[idx + pat.len()..];
        let trimmed = after_key.trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            return Some(after_colon.trim_start());
        }
        offset = idx + pat.len();
    }
    None
}

fn extract_json_str(src: &str, key: &str) -> (String, bool) {
    let Some(after) = find_json_value_start(src, key) else {
        return (String::new(), false);
    };
    let Some(body) = after.strip_prefix('"') else {
        return (String::new(), false);
    };
    let mut out = String::new();
    let mut chars = body.chars();
    let mut closed = false;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => {}
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                        }
                    }
                }
                Some(other) => out.push(other),
                None => break,
            }
        } else if ch == '"' {
            closed = true;
            break;
        } else {
            out.push(ch);
        }
    }
    (out, closed)
}

fn extract_json_u32(src: &str, key: &str) -> Option<u32> {
    let after = find_json_value_start(src, key)?;
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_truncated_json_and_strips_repeat_loop() {
        let truncated = r#"{"artist":"Velvet Tone","bpm":120,"duration_sec":180,"genre":"Рэп / Хип-хоп","lyrics":"[Intro]\nНочной проспект горит огнём\n[Verse 1]\nСтрока один\nСтрока два\nПовтор\nПовтор\nПовтор\nПовтор\nПовтор\nПовтор\nОбрезанная"#;
        let plan = recover_truncated_song_plan(truncated).expect("must recover");
        assert_eq!(plan.artist, "Velvet Tone");
        assert_eq!(plan.bpm, Some(120));
        assert_eq!(plan.duration_sec, Some(180));
        let clean = sanitize_lyrics(&plan.lyrics);
        assert!(!clean.contains("Обрезанная"));
        assert_eq!(clean.lines().filter(|l| *l == "Повтор").count(), 3);
    }

    #[test]
    fn routes_continue_and_stop_radio() {
        let cont = fast_route("продолжи генерить", false, true, true).unwrap();
        assert_eq!(cont.action, "continue_radio");
        assert!(!cont.use_current_playing);
        let cont_with_tweak = fast_route("продолжи генерить, но с женским вокалом", false, true, true);
        assert!(cont_with_tweak.is_none());
        let stop = fast_route("стоп радио", false, true, true).unwrap();
        assert_eq!(stop.action, "stop_radio");
    }
}
