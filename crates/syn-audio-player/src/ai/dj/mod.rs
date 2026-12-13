use serde::{Deserialize, Serialize};
use serde_json::json;
use synaptixd::{Client, Message, Params};

use crate::ai::{RecognizedStyle, SongPlan};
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

fn fast_route(text: &str, has_attachment: bool, has_playing: bool) -> Option<DjIntent> {
    let low = text.to_lowercase();
    let instrumental = low.contains("инструментал")
        || low.contains("без слов")
        || low.contains("без вокала")
        || low.contains("минус");
    let use_cur = !has_attachment && has_playing && refers_to_now_playing(text);
    if has_attachment || use_cur {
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
            || low.contains("узнай")
            || low.contains("опиши")
            || low.contains("распознай")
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

pub fn parse_intent(
    user_text: &str,
    has_attachment: bool,
    currently_playing: Option<&str>,
    settings: &Settings,
    cancel: &CancelSlot,
) -> Result<DjIntent, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let trimmed = user_text.trim();
    if let Some(fast) = fast_route(trimmed, has_attachment, currently_playing.is_some()) {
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
    let system = format!(
        concat!(
            "Ты маршрутизатор команд умного музыкального плеера «Музыка».\n",
            "Определи намерение пользователя и верни JSON строго по схеме.\n",
            "Правила выбора action:\n",
            "- generate_from_reference: если прикреплён аудиофайл ИЛИ пользователь просит сгенерировать похожую музыку на ту, что сейчас играет («как сейчас играет», «в стиле текущего трека», «похожую на этот трек»). Если референс — текущий играющий трек, ставь use_current_playing: true.\n",
            "- recognize_audio: если прикреплён аудиофайл ИЛИ пользователь спрашивает жанр, стиль, BPM, голос, инструменты текущего играющего трека (ставь use_current_playing: true, если про текущий трек).\n",
            "- generate_style: если пользователь просит сгенерировать, сочинить или «играй музыку в стиле ...» без опоры на конкретный аудиофайл. Если просит «песни» во множественном числе или «играй музыку в стиле ...» — ставь continuous: true.\n",
            "- download_track: если пользователь просит скачать или найти онлайн конкретный трек/исполнителя (помести запрос поиска в query).\n",
            "- play_local: если пользователь просит включить уже имеющийся трек из локальной библиотеки (помести название/ключевые слова в query).\n",
            "- chat: обычный вопрос о музыке без запуска генерации/скачивания (помести краткий ответ на русском в reply).\n",
            "Если пользователь просит без слов / минус / инструментал — ставь instrumental: true.\n",
            "Если указана длительность (например 3 минуты = 180, 1 минута = 60) — заполни duration_sec, иначе null.\n",
            "Прикреплён аудиофайл: {}.\n",
            "Сейчас играет в плеере: {}.\n{}"
        ),
        if has_attachment { "да" } else { "нет" },
        now_info,
        skills
    );

    let messages = vec![Message::system(system), Message::user(trimmed)];
    let params = Params::new()
        .with("max_tokens", 512i64)
        .with("temperature", 0.15f64)
        .with("thinking", false);

    let res = client.generate_json(&settings.llm_model, messages, &schema, &params, |_| {});
    cancel.set_canceller(None);

    match res {
        Ok((val, _)) => serde_json::from_value::<DjIntent>(val)
            .map_err(|e| format!("Не удалось разобрать команду ИИ: {e}")),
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
    duration_sec: u32,
    settings: &Settings,
    cancel: &CancelSlot,
) -> Result<SongPlan, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    cancel.set_canceller(client.canceller());

    let schema = json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "artist": { "type": "string" },
            "genre": { "type": "string" },
            "mood": { "type": "string" },
            "bpm": { "type": ["integer", "null"] },
            "style_prompt": { "type": "string" },
            "lyrics": { "type": "string" },
            "duration_sec": { "type": "integer" }
        },
        "required": ["title", "artist", "genre", "mood", "style_prompt", "lyrics", "duration_sec"]
    });

    let skills = crate::settings::active_skills_prompt(settings);
    let system = format!(
        concat!(
            "Ты профессиональный музыкальный продюсер и автор песен для генератора музыки ACE Step Flash.\n",
            "Твоя задача — сочинить полностью оригинальный трек и вернуть JSON строго по схеме:\n",
            "- title: яркое запоминающееся название песни (на языке песни, без номера трека).\n",
            "- artist: короткое имя ИИ-проекта/артиста под стиль (например «Synaptix Wave», «Ночной Код»).\n",
            "- genre: жанр на русском.\n",
            "- mood: настроение на русском.\n",
            "- bpm: число BPM (например 122).\n",
            "- style_prompt: подробное описание звучания НА АНГЛИЙСКОМ языке через запятую для ACE Step (жанр, поджанр, темп BPM, тональность, вокал, ведущие инструменты, бас, ударные, сведение, атмосфера).\n",
            "- lyrics: полноценный текст песни с тегами [Intro], [Verse 1], [Pre-Chorus], [Chorus], [Verse 2], [Chorus], [Bridge], [Outro]. Если нужен инструментал — просто «[Instrumental]».\n",
            "- duration_sec: длительность в секундах (близко к запрошенной).\n",
            "{}"
        ),
        skills
    );

    let mut prompt = format!(
        "Запрос пользователя: {}\nЖелаемая длительность: {} секунд.\nИнструментал (без вокала): {}.\n",
        if style_request.trim().is_empty() {
            "Создай выразительную песню в стиле референса"
        } else {
            style_request.trim()
        },
        duration_sec,
        if instrumental { "да" } else { "нет" }
    );

    if let Some(rec) = recognized {
        prompt.push_str(&format!(
            "\nАнализ аудио-референса (сохрани этот стиль, характер голоса, энергию и продакшн, но напиши новую оригинальную композицию):\n- Жанр: {} ({})\n- BPM: {:?}\n- Тональность: {}\n- Настроение / энергия: {} ({})\n- Вокал: {} | Пол: {} | Тембр: {} | Техника: {}\n- Подробное описание голоса: {}\n- Продакшн и сведение: {}\n- Инструменты: {}\n- Теги звучания: {}\n- Описание: {}\n",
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

    if !previous_titles.is_empty() {
        prompt.push_str(&format!(
            "\nУже сгенерированные в этой сессии песни (придумай СОВЕРШЕННО новую тему, новое название и свежие образы, не повторяйся): {}.\n",
            previous_titles.join(", ")
        ));
    }

    let messages = vec![Message::system(system), Message::user(prompt)];
    let params = Params::new()
        .with("max_tokens", 1800i64)
        .with("temperature", 0.82f64)
        .with("thinking", false);

    let res = client.generate_json(&settings.llm_model, messages, &schema, &params, |_| {});
    cancel.set_canceller(None);

    let (val, _) = res.map_err(|e| format!("LLM ({}): {e}", settings.llm_model))?;
    let mut plan: SongPlan = serde_json::from_value(val)
        .map_err(|e| format!("Не удалось разобрать план песни: {e}"))?;
    if plan.title.trim().is_empty() {
        plan.title = format!("AI Track {}", previous_titles.len() + 1);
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
    plan.duration_sec = Some(
        plan.duration_sec
            .unwrap_or(duration_sec)
            .clamp(25, 360),
    );
    Ok(plan)
}
