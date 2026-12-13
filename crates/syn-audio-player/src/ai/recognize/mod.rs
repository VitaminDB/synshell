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

    let question = concat!(
        "Прослушай ВЕСЬ этот музыкальный трек целиком от начала до конца и проанализируй его максимально подробно. Особое внимание обрати на ВСЕ голоса на протяжении всей песни: один вокалист или несколько разных вокалистов (дуэт, фит, смена голосов в куплетах/припевах), есть ли хор, хоровые вставки, групповые подпевки, бэк-вокал или многоголосие. СТРОГОЕ ПРАВИЛО: НИКОГДА не цитируй и не упоминай конкретные слова, слоги, выкрики, припевы или фразы из текста песни (например «ай», «оу», «дон» и т.п.) — описывай ТОЛЬКО музыкальные характеристики, тембр, ритм, подачу, инструменты и продакшн (текст извлекается отдельно). Верни ТОЛЬКО валидный JSON без пояснений и markdown-блоков:\n",
        "{\n",
        "  \"genre\": \"основной жанр на русском\",\n",
        "  \"subgenre\": \"поджанр или направление\",\n",
        "  \"bpm\": 120,\n",
        "  \"key\": \"тональность (например Am)\",\n",
        "  \"mood\": \"настроение и атмосфера на русском\",\n",
        "  \"energy\": \"уровень энергии (спокойный / средний / высокий / взрывной)\",\n",
        "  \"vocals\": \"кратко: состав вокала по всему треку (например: несколько мужских вокалистов + хор в припеве, мужской и женский дуэт + бэк-вокал, сольный женский вокал, или Инструментал без вокала)\",\n",
        "  \"vocal_gender\": \"соло мужской / соло женский / несколько вокалистов / дуэт (М+Ж) / мужской + хор / смешанный хор / инструментал\",\n",
        "  \"vocal_timbre\": \"тембр каждого заметного голоса и хора (например: хриплый баритон + высокий тенор + плотный хоровой припев)\",\n",
        "  \"vocal_technique\": \"манера и техника всех вокальных партий без цитирования слов (чистый вокал, рэп-читка, хоровое пение, групповые подпевки, бэк-вокал, дабл-трек, автотюн, перекличка голосов, реверб)\",\n",
        "  \"voice_description\": \"подробное описание ВСЕХ голосов и вокальной аранжировки в 2-4 предложениях на русском без цитирования слов песни: сколько вокалистов, как они сменяют друг друга, где вступает хор/бэк-вокал, тембр, подача и обработка (если инструментал — напиши, что вокала нет)\",\n",
        "  \"production\": \"описание звучания и сведения (плотность микса, бас, ударные, эффекты, акустика/электроника)\",\n",
        "  \"instruments\": [\"инструмент 1\", \"инструмент 2\"],\n",
        "  \"language\": \"язык вокала или instrumental\",\n",
        "  \"style_tags\": \"dense English music production tags for ACE Step generator including exact vocal lineup (solo vs multiple vocalists, duet, choir, backing harmonies), vocal timbres, delivery, genre, subgenre, BPM, drums, bass, lead instruments, mix atmosphere — NEVER quote literal lyrics, vocal chants, syllables, or specific words from the song\",\n",
        "  \"summary\": \"общее музыкальное резюме трека в 2 предложениях на русском без цитирования слов песни\"\n",
        "}"
    );

    let mut msg = Message::user(format!("[file 1: audio]\n{}\n{question}", synaptixd::MEDIA_MARK));
    msg.media.push(Media {
        kind: MediaKind::Audio,
        path: input_path.display().to_string(),
    });

    let params = Params::new().with("thinking", thinking);
    let res = client.generate_with(&model, vec![msg], &params, |_| {});
    if cleanup_temp {
        let _ = std::fs::remove_file(&input_path);
    }
    cancel.set_canceller(None);

    let generated = res.map_err(|e| format!("Распознавание ({model}): {e}"))?;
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
    Ok(parse_recognized(&generated.text))
}

pub fn analyze_full(
    audio_path: &Path,
    preferred_rec_model: &str,
    preferred_asr_model: &str,
    thinking: bool,
    cancel: &CancelSlot,
) -> Result<RecognizedStyle, String> {
    std::thread::scope(|s| {
        let asr_handle = s.spawn(|| {
            crate::ai::asr::transcribe_audio(audio_path, preferred_asr_model, cancel)
        });
        let mut rec = analyze_audio(audio_path, preferred_rec_model, thinking, cancel)?;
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
