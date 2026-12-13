use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use synaptixd::{Client, Media, MediaKind, Message, Params};

use crate::ai::RecognizedStyle;
use crate::state::CancelSlot;

const FALLBACK_RECOGNITION_MODEL: &str = "qwen3-omni-30b-a3b-captioner";

fn write_wav_mono(out: &Path, pcm: &[f32], rate: u32) -> Result<(), String> {
    let n = pcm.len() as u32;
    let mut w = Vec::with_capacity(44 + pcm.len() * 2);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + n * 2).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(n * 2).to_le_bytes());
    for x in pcm {
        let s = (x.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(out, w).map_err(|e| format!("{}: {e}", out.display()))
}

fn prepare_audio_input(src: &Path) -> Result<(PathBuf, bool), String> {
    let s = src.to_string_lossy();
    let dur = syngui::video::probe_audio(&s)
        .map(|m| m.duration_sec)
        .unwrap_or(0.0);
    if dur <= 600.0 {
        return Ok((src.to_path_buf(), false));
    }
    let pcm = syngui::video::decode_audio(&s, 0.0, Some(360.0), 16_000, 1)
        .map_err(|e| format!("Не удалось декодировать аудио: {e}"))?;
    if pcm.is_empty() {
        return Err("В файле нет звуковой дорожки".into());
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out = crate::settings::cache_dir()
        .join("recognize")
        .join(format!("clip-{ts}.wav"));
    write_wav_mono(&out, &pcm, 16_000)?;
    Ok((out, true))
}

fn pick_recognition_model(client: &mut Client, preferred: &str) -> Result<String, String> {
    let list = client.list().map_err(|e| e.to_string())?;
    if list.iter().any(|m| m.id == preferred) {
        return Ok(preferred.to_string());
    }
    if list.iter().any(|m| m.id == FALLBACK_RECOGNITION_MODEL) {
        return Ok(FALLBACK_RECOGNITION_MODEL.to_string());
    }
    if let Some(m) = list.iter().find(|m| {
        let id = m.id.to_ascii_lowercase();
        id.contains("audio") || id.contains("omni")
    }) {
        return Ok(m.id.clone());
    }
    Err(format!(
        "Модель распознавания «{preferred}» не найдена в synaptixd"
    ))
}

pub fn analyze_audio(
    audio_path: &Path,
    preferred_model: &str,
    fallback_llm: &str,
    thinking: bool,
    cancel: &CancelSlot,
) -> Result<RecognizedStyle, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let (input_path, cleanup_temp) = prepare_audio_input(audio_path)?;
    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    cancel.set_canceller(client.canceller());
    let model = pick_recognition_model(&mut client, preferred_model)?;

    let system = concat!(
        "Ты русскоязычный музыкальный аналитик. ",
        "Отвечай СТРОГО валидным JSON без markdown и пояснений. ",
        "Все текстовые поля JSON (genre, subgenre, mood, energy, vocals, vocal_gender, ",
        "vocal_timbre, vocal_technique, voice_description, production, instruments, language, summary) ",
        "пиши ИСКЛЮЧИТЕЛЬНО на грамотном русском языке кириллицей. ",
        "Поле key пиши строго в латинской нотации (например: C, Cm, Am, Dm, F#m, Bb) без слов и без иероглифов. ",
        "Поле style_tags пиши строго на английском. ",
        "Китайские иероглифы (CJK) КАТЕГОРИЧЕСКИ ЗАПРЕЩЕНЫ в любом поле."
    );

    let question = concat!(
        "Прослушай ВЕСЬ этот музыкальный трек целиком от начала до конца и проанализируй его максимально подробно. ",
        "Точно определи вокальный состав по всему треку: один сольный вокалист или несколько разных вокалистов (дуэт, фит, смена голосов), есть ли хор, хоровые вставки или бэк-вокал — указывай ТОЛЬКО то, что реально слышишь. ",
        "СТРОГОЕ ПРАВИЛО 1: НИКОГДА не цитируй и не упоминай конкретные слова, слоги, выкрики, припевы или фразы из текста песни (например «ай», «оу», «дон» и т.п.) — описывай ТОЛЬКО музыкальные характеристики, тембр, ритм, подачу, инструменты и продакшн. ",
        "СТРОГОЕ ПРАВИЛО 2: пиши ВСЕ значения (кроме key в латинской нотации и style_tags на английском) ИСКЛЮЧИТЕЛЬНО на русском языке кириллицей, без единого китайского иероглифа! ",
        "Верни ТОЛЬКО валидный JSON:\n",
        "{\n",
        "  \"genre\": \"основной жанр на русском\",\n",
        "  \"subgenre\": \"поджанр на русском\",\n",
        "  \"bpm\": 120,\n",
        "  \"key\": \"тональность в латинской нотации (C, Cm, Am, Dm, F#m — без слов и иероглифов)\",\n",
        "  \"mood\": \"настроение и атмосфера на русском\",\n",
        "  \"energy\": \"уровень энергии на русском (спокойный / средний / высокий / взрывной)\",\n",
        "  \"vocals\": \"кратко на русском реальный состав вокала (например: сольный мужской вокал, сольный женский вокал, несколько мужских вокалистов + хор в припеве, мужской и женский дуэт, или Инструментал без вокала)\",\n",
        "  \"vocal_gender\": \"на русском: соло мужской / соло женский / дуэт (М+Ж) / несколько вокалистов / мужской + хор / смешанный хор / инструментал\",\n",
        "  \"vocal_timbre\": \"тембр голоса/голосов на русском (например: чистый тенор, хриплый баритон + плотный хоровой припев)\",\n",
        "  \"vocal_technique\": \"манера и техника вокала на русском без цитирования слов (чистый вокал, рэп-читка, хоровое пение, бэк-вокал, дабл-трек, автотюн, реверб)\",\n",
        "  \"voice_description\": \"подробное описание вокала в 2-4 предложениях на русском без цитирования слов песни: сколько вокалистов, как они сменяют друг друга, есть ли хор/бэк-вокал, тембр, подача и обработка (если инструментал — напиши, что вокала нет)\",\n",
        "  \"production\": \"описание звучания и сведения на русском (плотность микса, бас, ударные, эффекты, акустика/электроника)\",\n",
        "  \"instruments\": [\"инструмент 1 на русском\", \"инструмент 2 на русском\"],\n",
        "  \"language\": \"язык вокала на русском (русский, английский, инструментал и т.д.)\",\n",
        "  \"style_tags\": \"dense English music production tags for ACE Step generator matching the actual vocal lineup (solo vs multiple vocalists, duet, choir, backing harmonies), vocal timbres, delivery, genre, subgenre, BPM, drums, bass, lead instruments, mix atmosphere — NEVER quote literal lyrics, vocal chants, syllables, or specific words from the song\",\n",
        "  \"summary\": \"общее музыкальное резюме трека в 2 предложениях на русском без цитирования слов песни\"\n",
        "}"
    );

    let mut msg = Message::user(format!("[file 1: audio]\n{}\n{question}", synaptixd::MEDIA_MARK));
    msg.media.push(Media {
        kind: MediaKind::Audio,
        path: input_path.display().to_string(),
    });

    let params = Params::new().with("thinking", thinking);
    let res = client.generate_with(
        &model,
        vec![Message::system(system), msg],
        &params,
        |_| {},
    );
    if cleanup_temp {
        let _ = std::fs::remove_file(&input_path);
    }

    let generated = match res {
        Ok(g) => g,
        Err(e) => {
            cancel.set_canceller(None);
            return Err(format!("Распознавание ({model}): {e}"));
        }
    };
    tracing::info!(
        "recognize model={} file={} prompt_tokens={} tokens={} finish={} thinking_len={} text_len={}",
        model,
        audio_path.display(),
        generated.prompt_tokens,
        generated.tokens,
        generated.finish_reason,
        generated.thinking.len(),
        generated.text.len()
    );
    if !generated.thinking.trim().is_empty() {
        tracing::info!("recognize thinking:\n{}", generated.thinking.trim());
    }
    tracing::info!("recognize raw_text:\n{}", generated.text.trim());
    let mut parsed = parse_recognized(&generated.text);
    normalize_key(&mut parsed.key);
    if recognized_has_cjk(&parsed) && !cancel.is_cancelled() {
        tracing::warn!(
            "recognize model={} emitted CJK characters, translating fields to clean Russian",
            model
        );
        if let Ok(cleaned) = rewrite_to_russian(&mut client, &model, &parsed, cancel) {
            if !recognized_has_cjk(&cleaned) {
                parsed = cleaned;
            } else if !fallback_llm.is_empty()
                && fallback_llm != model
                && !cancel.is_cancelled()
            {
                tracing::warn!(
                    "recognize self-rewrite still contained CJK, falling back to {}",
                    fallback_llm
                );
                if let Ok(llm_cleaned) =
                    rewrite_to_russian(&mut client, fallback_llm, &parsed, cancel)
                {
                    if !recognized_has_cjk(&llm_cleaned) {
                        parsed = llm_cleaned;
                    }
                }
            }
        } else if !fallback_llm.is_empty() && fallback_llm != model && !cancel.is_cancelled() {
            if let Ok(llm_cleaned) =
                rewrite_to_russian(&mut client, fallback_llm, &parsed, cancel)
            {
                if !recognized_has_cjk(&llm_cleaned) {
                    parsed = llm_cleaned;
                }
            }
        }
    }
    cancel.set_canceller(None);
    Ok(parsed)
}

pub fn analyze_full(
    audio_path: &Path,
    preferred_rec_model: &str,
    preferred_asr_model: &str,
    fallback_llm: &str,
    thinking: bool,
    cancel: &CancelSlot,
) -> Result<RecognizedStyle, String> {
    std::thread::scope(|s| {
        let asr_handle = s.spawn(|| {
            crate::ai::asr::transcribe_audio(audio_path, preferred_asr_model, cancel)
        });
        let mut rec = analyze_audio(
            audio_path,
            preferred_rec_model,
            fallback_llm,
            thinking,
            cancel,
        )?;
        match asr_handle.join() {
            Ok(Ok(text)) => {
                let trimmed = text.trim();
                let words = trimmed.split_whitespace().count();
                if words >= 4 {
                    rec.extracted_lyrics = trimmed.to_string();
                }
            }
            Ok(Err(e)) => {
                tracing::warn!("asr skipped: {e}");
            }
            Err(_) => {
                tracing::warn!("asr thread panicked");
            }
        }
        Ok(rec)
    })
}

fn rewrite_to_russian(
    client: &mut Client,
    model: &str,
    src: &RecognizedStyle,
    cancel: &CancelSlot,
) -> Result<RecognizedStyle, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let src_json = serde_json::to_string_pretty(src).map_err(|e| e.to_string())?;
    let sys = concat!(
        "Ты редактор музыкальных метаданных. ",
        "Переведи и перепиши переданный JSON анализа трека ИСКЛЮЧИТЕЛЬНО на грамотный русский язык кириллицей, ",
        "сохраняя все факты, числа и структуру JSON. ",
        "Поле key оставь в латинской нотации (C, Cm, Am, F#m и т.д.). ",
        "Поле style_tags оставь на английском. ",
        "Удали все китайские иероглифы (CJK) и смешанные слова. ",
        "Верни ТОЛЬКО валидный JSON без пояснений и markdown."
    );
    let user = format!(
        "Исправь этот JSON так, чтобы в нём не было ни одного китайского иероглифа (все описания строго на русском, key латиницей, style_tags на английском):\n{src_json}"
    );
    let params = Params::new().with("thinking", false);
    let generated = client
        .generate_with(
            model,
            vec![Message::system(sys), Message::user(user)],
            &params,
            |_| {},
        )
        .map_err(|e| format!("rewrite ({model}): {e}"))?;
    tracing::info!(
        "recognize rewrite model={} tokens={} raw_text:\n{}",
        model,
        generated.tokens,
        generated.text.trim()
    );
    let mut parsed = parse_recognized(&generated.text);
    normalize_key(&mut parsed.key);
    if parsed.bpm.is_none() {
        parsed.bpm = src.bpm;
    }
    if parsed.style_tags.trim().is_empty() {
        parsed.style_tags = src.style_tags.clone();
    }
    Ok(parsed)
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(is_cjk_char)
}

fn recognized_has_cjk(r: &RecognizedStyle) -> bool {
    has_cjk(&r.genre)
        || has_cjk(&r.subgenre)
        || has_cjk(&r.key)
        || has_cjk(&r.mood)
        || has_cjk(&r.energy)
        || has_cjk(&r.vocals)
        || has_cjk(&r.vocal_gender)
        || has_cjk(&r.vocal_timbre)
        || has_cjk(&r.vocal_technique)
        || has_cjk(&r.voice_description)
        || has_cjk(&r.production)
        || has_cjk(&r.language)
        || has_cjk(&r.style_tags)
        || has_cjk(&r.summary)
        || r.instruments.iter().any(|s| has_cjk(s))
}

fn normalize_key(key: &mut String) {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return;
    }
    let replaced = trimmed
        .replace("大调", "")
        .replace("小调", "m")
        .replace(" major", "")
        .replace(" Major", "")
        .replace(" minor", "m")
        .replace(" Minor", "m")
        .replace(" мажор", "")
        .replace(" минор", "m");
    let cleaned = replaced.trim().to_string();
    if cleaned != *key {
        *key = cleaned;
    }
}

fn parse_recognized(raw: &str) -> RecognizedStyle {
    let cleaned = raw.trim();
    if let Some(json_slice) = extract_json_object(cleaned) {
        if let Ok(mut parsed) = serde_json::from_str::<RecognizedStyle>(json_slice) {
            if parsed.summary.trim().is_empty() {
                parsed.summary = build_summary(&parsed);
            }
            if parsed.style_tags.trim().is_empty() {
                parsed.style_tags = build_fallback_tags(&parsed);
            }
            return parsed;
        }
    }
    if cleaned.contains("\"genre\"") {
        let mut parsed = RecognizedStyle {
            genre: json_str_field(cleaned, "genre"),
            subgenre: json_str_field(cleaned, "subgenre"),
            bpm: json_u32_field(cleaned, "bpm").or_else(|| infer_bpm(cleaned)),
            key: json_str_field(cleaned, "key"),
            mood: json_str_field(cleaned, "mood"),
            energy: json_str_field(cleaned, "energy"),
            vocals: json_str_field(cleaned, "vocals"),
            vocal_gender: json_str_field(cleaned, "vocal_gender"),
            vocal_timbre: json_str_field(cleaned, "vocal_timbre"),
            vocal_technique: json_str_field(cleaned, "vocal_technique"),
            voice_description: json_str_field(cleaned, "voice_description"),
            production: json_str_field(cleaned, "production"),
            instruments: json_array_field(cleaned, "instruments"),
            language: json_str_field(cleaned, "language"),
            style_tags: json_str_field(cleaned, "style_tags"),
            summary: json_str_field(cleaned, "summary"),
            extracted_lyrics: String::new(),
        };
        if parsed.summary.trim().is_empty() {
            parsed.summary = build_summary(&parsed);
        }
        if parsed.style_tags.trim().is_empty() {
            parsed.style_tags = build_fallback_tags(&parsed);
        }
        return parsed;
    }
    let summary = cleaned.chars().take(600).collect::<String>();
    RecognizedStyle {
        genre: infer_genre_hint(cleaned),
        subgenre: String::new(),
        bpm: infer_bpm(cleaned),
        key: String::new(),
        mood: String::new(),
        energy: String::new(),
        vocals: String::new(),
        vocal_gender: String::new(),
        vocal_timbre: String::new(),
        vocal_technique: String::new(),
        voice_description: String::new(),
        production: String::new(),
        instruments: Vec::new(),
        language: String::new(),
        style_tags: summary.clone(),
        summary,
        extracted_lyrics: String::new(),
    }
}

fn json_str_field(src: &str, key: &str) -> String {
    let pat = format!("\"{key}\"");
    let Some(i) = src.find(&pat) else {
        return String::new();
    };
    let rest = &src[i + pat.len()..];
    let Some(colon) = rest.find(':') else {
        return String::new();
    };
    let after = rest[colon + 1..].trim_start();
    let Some(body) = after.strip_prefix('"') else {
        return String::new();
    };
    let mut out = String::new();
    let mut esc = false;
    for ch in body.chars() {
        if esc {
            match ch {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => out.push(other),
            }
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            break;
        } else {
            out.push(ch);
        }
    }
    out
}

fn json_u32_field(src: &str, key: &str) -> Option<u32> {
    let pat = format!("\"{key}\"");
    let i = src.find(&pat)?;
    let rest = &src[i + pat.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

fn json_array_field(src: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    let Some(i) = src.find(&pat) else {
        return Vec::new();
    };
    let rest = &src[i + pat.len()..];
    let Some(lb) = rest.find('[') else {
        return Vec::new();
    };
    let inside = &rest[lb + 1..];
    let slice = &inside[..inside.find(']').unwrap_or(inside.len())];
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for ch in slice.chars() {
        if !in_str {
            if ch == '"' {
                in_str = true;
                cur.clear();
            }
        } else if esc {
            cur.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            in_str = false;
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
        } else {
            cur.push(ch);
        }
    }
    out
}

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    (end > start).then_some(&s[start..=end])
}

fn infer_bpm(s: &str) -> Option<u32> {
    let low = s.to_ascii_lowercase();
    let idx = low.find("bpm")?;
    let prefix = &low[..idx];
    let digits: String = prefix
        .chars()
        .rev()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse::<u32>().ok().filter(|&v| (50..=220).contains(&v))
}

fn infer_genre_hint(s: &str) -> String {
    let low = s.to_lowercase();
    for (needle, label) in [
        ("synthwave", "Синтвейв"),
        ("синтвейв", "Синтвейв"),
        ("phonk", "Фонк"),
        ("фонк", "Фонк"),
        ("hip-hop", "Хип-хоп"),
        ("хип-хоп", "Хип-хоп"),
        ("rap", "Рэп"),
        ("рэп", "Рэп"),
        ("rock", "Рок"),
        ("рок", "Рок"),
        ("metal", "Метал"),
        ("метал", "Метал"),
        ("house", "Хаус"),
        ("хаус", "Хаус"),
        ("techno", "Техно"),
        ("техно", "Техно"),
        ("dnb", "Драм-н-бэйс"),
        ("drum and bass", "Драм-н-бэйс"),
        ("indie", "Инди"),
        ("инди", "Инди"),
        ("jazz", "Джаз"),
        ("джаз", "Джаз"),
        ("classical", "Классика"),
        ("классик", "Классика"),
        ("pop", "Поп"),
        ("поп", "Поп"),
        ("electronic", "Электроника"),
        ("электрон", "Электроника"),
    ] {
        if low.contains(needle) {
            return label.into();
        }
    }
    "Музыкальный трек".into()
}

fn build_summary(r: &RecognizedStyle) -> String {
    let mut parts = Vec::new();
    if !r.genre.is_empty() {
        parts.push(r.genre.clone());
    }
    if !r.subgenre.is_empty() {
        parts.push(r.subgenre.clone());
    }
    if let Some(bpm) = r.bpm {
        parts.push(format!("{bpm} BPM"));
    }
    if !r.mood.is_empty() {
        parts.push(r.mood.clone());
    }
    if !r.vocals.is_empty() {
        parts.push(r.vocals.clone());
    }
    parts.join(" · ")
}

fn build_fallback_tags(r: &RecognizedStyle) -> String {
    let mut parts = Vec::new();
    if !r.genre.is_empty() {
        parts.push(r.genre.clone());
    }
    if !r.subgenre.is_empty() {
        parts.push(r.subgenre.clone());
    }
    if let Some(bpm) = r.bpm {
        parts.push(format!("{bpm} BPM"));
    }
    if !r.mood.is_empty() {
        parts.push(r.mood.clone());
    }
    if !r.vocals.is_empty() {
        parts.push(r.vocals.clone());
    }
    parts.extend(r.instruments.iter().cloned());
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cjk_and_normalizes_key() {
        assert!(has_cjk("ясной咬ing"));
        assert!(has_cjk("C大调"));
        assert!(!has_cjk("Поп-рок, чистый мужской вокал, 120 BPM"));
        let mut k = "C大调".to_string();
        normalize_key(&mut k);
        assert_eq!(k, "C");
        let mut km = "A小调".to_string();
        normalize_key(&mut km);
        assert_eq!(km, "Am");
    }
}
