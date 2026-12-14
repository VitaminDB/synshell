use std::path::Path;

use synaptix_asr_wav2vec2::Wav2Vec2Ctc;
use synaptix_core::dtype::DType;
use crate::{Alignment, CtcInfo, DeviceKind, EngineProfile, ModelKind, Params, PhoneSpan};

use crate::server::devices;

const SESSION_STEP: usize = 16384;
/// Сколько токенов эмбеддингов медиа держать в видеопамяти между запросами.
const MEDIA_BUDGET: usize = 131_072;
/// Кадров видео, когда модель видео не принимает (идут картинками).
const VIDEO_FRAMES: usize = 6;

pub struct LlmSlot {
    llm: synaptix::facade::llm::Llm,
    tok: synaptix::facade::llm::LlmTokenizer,
    window: usize,
    path: std::path::PathBuf,
    /// KV-сессии по ключу клиента (чат, субагент…): на устройстве — только
    /// последняя, остальные припаркованы в RAM; самые старые вытесняются.
    sessions: std::sync::Mutex<Vec<KvEntry>>,
    /// Последний снимок сессий для метрик: пока идёт ход, `sessions` занят.
    kv_seen: std::sync::Mutex<Vec<KvRow>>,
    /// Сессия идущего хода: на время генерации она вынута из `sessions`, а
    /// метрикам (виджет, детали чата) её всё равно надо видеть.
    kv_active: std::sync::Mutex<Option<KvRow>>,
    /// Эмбеддинги картинок и видео истории: ключ — файл, время изменения и
    /// вид; старые вытесняются по бюджету токенов.
    media: std::sync::Mutex<Vec<(String, synaptix::facade::llm::MediaEmbedding)>>,
}

/// Сессия для метрик: (ключ, программа, токенов, ёмкость, байт, припаркована).
pub type KvRow = (String, crate::AppInfo, u32, u32, u64, bool);

/// Сколько KV-сессий держать самое большее (на устройстве из них — одна).
/// Сверх этого и сверх [`PARK_RAM_BYTES`] вытесняются самые давние.
const SESSIONS: usize = 16;

/// Потолок RAM под припаркованные сессии одной модели (`kv_park_ram_mb`
/// конфига службы). Голова роли на 20–40 тыс. токенов — сотни МБ – единицы ГБ.
pub static PARK_RAM_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(8 << 30);
/// Сколько RAM оставлять системе (`min_available_mb`): парковка её не съедает —
/// при нехватке вытесняются самые давние сессии.
pub static PARK_MIN_AVAILABLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 30);

/// Ключ сессии головы промпта: хэш её токенов (FNV-1a, стабильный между
/// запусками). Тот же префикс у любого клиента — тот же кэш.
pub fn prefix_key(ids: &[u32]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for id in ids {
        for b in id.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("prefix:{h:016x}:{}", ids.len())
}

/// Каких сессий лишиться: `entries` — (припаркована, байт) от самой давней
/// к свежей; последняя (только что отработавшая) не трогается. Вытесняются
/// самые давние, пока сессий больше `max`, припаркованное больше `budget`
/// или до запаса свободной RAM не хватает `deficit` байт.
fn evict_plan(entries: &[(bool, u64)], max: usize, budget: u64, deficit: u64) -> Vec<usize> {
    let mut count = entries.len();
    let mut parked: u64 = entries.iter().filter(|e| e.0).map(|e| e.1).sum();
    let mut deficit = deficit;
    let mut out = Vec::new();
    for (i, &(is_parked, bytes)) in entries.iter().enumerate().take(entries.len().saturating_sub(1)) {
        if count <= max && parked <= budget && deficit == 0 {
            break;
        }
        out.push(i);
        count -= 1;
        if is_parked {
            parked -= bytes;
            deficit = deficit.saturating_sub(bytes);
        }
    }
    out
}

/// Ужать набор сессий по [`evict_plan`]: число, потолок RAM, запас RAM системы.
/// Вытесненная голова (сессия `prefix:`) уходит на диск — третий уровень
/// (см. [`crate::server::kvdisk`]); запись — в фоне, ход её не ждёт.
fn trim_sessions(all: &mut Vec<KvEntry>, model: &Path) {
    use std::sync::atomic::Ordering::Relaxed;
    let (_, avail) = crate::server::manager::meminfo();
    let deficit = PARK_MIN_AVAILABLE.load(Relaxed).saturating_sub(avail);
    let shape: Vec<(bool, u64)> = all.iter().map(|e| (e.parked, e.bytes())).collect();
    let plan = evict_plan(&shape, SESSIONS, PARK_RAM_BYTES.load(Relaxed), deficit);
    for i in plan.into_iter().rev() {
        let e = all.remove(i);
        tracing::info!("kv: сессия «{}» ({} токенов, {} МБ) вытеснена из RAM", e.key, e.kv.cached_tokens(), e.bytes() >> 20);
        if e.key.starts_with("prefix:") {
            spill_head(&e, model);
        }
    }
}

/// Голова сессии — на диск в фоне (ключ — хэш токенов её точки возврата).
fn spill_head(e: &KvEntry, model: &Path) {
    use std::sync::atomic::Ordering::Relaxed;
    if crate::server::kvdisk::DISK_BYTES.load(Relaxed) == 0 {
        return;
    }
    match e.kv.export_head() {
        Ok(Some(h)) => {
            let fp = crate::server::kvdisk::model_fingerprint(model);
            std::thread::spawn(move || {
                crate::server::kvdisk::save(&crate::server::kvdisk::root(), &fp, &prefix_key(h.tokens()), &h);
            });
        }
        Ok(None) => {}
        Err(err) => tracing::warn!("kv: голова «{}» не выгружена ({err})", e.key),
    }
}

/// Сбрасывает сессию хода в метриках, как бы ход ни кончился. Вернувшаяся
/// в `sessions` сессия видна там раньше, чем guard уйдёт, — `kv_usage`
/// убирает дубль по ключу.
struct ActiveKv<'a>(&'a std::sync::Mutex<Option<KvRow>>);

impl Drop for ActiveKv<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// KV-сессии выгруженной модели, припаркованные в RAM: служба держит их
/// заданное время и отдаёт модели при следующей загрузке, чтобы чат не
/// префиллил историю заново.
pub struct KeptKv {
    entries: Vec<KvEntry>,
    rows: Vec<KvRow>,
}

impl KeptKv {
    /// Сессии для метрик (все припаркованы).
    pub fn rows(&self) -> &[KvRow] {
        &self.rows
    }

    pub fn bytes(&self) -> u64 {
        self.rows.iter().map(|r| r.4).sum()
    }
}

struct KvEntry {
    key: String,
    kv: synaptix::facade::llm::LlmKvSession,
    parked: bool,
    /// Сколько кэш занимал на карте перед парковкой — столько же он держит
    /// в RAM (весь буфер ринга, а не только записанные токены).
    parked_bytes: u64,
    /// Программа, чей это контекст.
    app: crate::AppInfo,
}

impl KvEntry {
    /// Увести сессию в RAM.
    fn park(&mut self) -> Result<(), synaptix::facade::llm::LlmError> {
        let bytes = self.kv.device_bytes() as u64;
        self.kv.park_to_host()?;
        self.parked = true;
        self.parked_bytes = bytes;
        Ok(())
    }

    /// Память сессии: в RAM — припаркованная, иначе — на карте.
    fn bytes(&self) -> u64 {
        if self.parked { self.parked_bytes } else { self.kv.device_bytes() as u64 }
    }
}

/// Медиа сообщения для промпта: блок токенов (или строка-замена) по порядку.
enum MediaPart {
    Embed(String),
    Text(String),
}

/// Синтез речи нодой графа: параметры прежних нод Synthos. `voices` — образцы
/// (OmniVoice и VoxCPM2 берут первый, VibeVoice — до четырёх по говорящим).
#[derive(Default)]
pub struct TtsRequest {
    pub text: String,
    pub voices: Vec<std::path::PathBuf>,
    pub ref_text: Option<String>,
    pub prompt_audio: Option<std::path::PathBuf>,
    pub prompt_text: Option<String>,
    pub language: Option<String>,
    pub instruct: Option<String>,
    pub steps: Option<usize>,
    pub guidance: Option<f32>,
    pub t_shift: Option<f32>,
    pub speed: Option<f32>,
    pub max_len: Option<usize>,
    pub max_length_times: Option<f32>,
    pub seed: u64,
}

/// Движок синтеза речи — по архитектуре модели.
pub enum TtsEngine {
    Omni(synaptix_tts_omnivoice::OmniVoicePipeline),
    Vibe(synaptix_tts_vibevoice::VibeVoicePipeline),
    Vox(synaptix_tts_voxcpm::VoxCpmPipeline),
    Audio8(synaptix_tts_audio8::Audio8Pipeline),
    Drama3(Box<synaptix_tts_drama3::Drama3>),
    /// Seed-VC: не синтез, а переозвучка готовой записи голосом с образца.
    SeedVc(Box<synaptix_vc_seed::SeedVc>),
    SeedVcV1(Box<synaptix_vc_seed::SeedVcV1>),
    Supertonic(synaptix_tts_supertonic::SupertonicPipeline),
    Leokani(synaptix_tts_leokani::LeokaniPipeline),
    F5(synaptix_tts_f5::F5Pipeline),
    Silero(synaptix_tts_silero::SileroPipeline),
}

/// Голос, которым продолжать: у OmniVoice — референс в кодах кодека, у
/// остальных — уже сказанная речь (PCM), подаваемая как образец.
pub enum Voice {
    Omni(synaptix_tts_omnivoice::VoiceClonePrompt),
    Pcm { pcm: Vec<f32>, sr: u32 },
    /// Audio8: коды кодека образца и его текст.
    Audio8(synaptix_tts_audio8::VoicePrompt),
    /// Drama 3: образцы голосов (коды кодека и расшифровки), по говорящим.
    Drama3(Vec<synaptix_tts_drama3::Reference>),
    /// F5-TTS: образец 24 кГц и его текст.
    F5(synaptix_tts_f5::VoicePrompt),
}

/// Синтезатор речи и запомненные голоса: `voices` — голоса разговоров
/// (ключ: язык + описание голоса + закреплённое зерно), чтобы все фразы одной
/// озвучки и все ответы звучали одним голосом; `anchors` — опорные фразы по
/// зерну (см. [`anchor_text`]); `refs` — клоны с образцов пользователя (ключ:
/// путь + текст образца).
pub struct TtsState {
    engine: TtsEngine,
    voices: std::collections::HashMap<String, Voice>,
    anchors: std::collections::HashMap<String, Voice>,
    refs: std::collections::HashMap<String, Voice>,
}

/// Опорные фразы, задающие голос без образца пользователя. Голос модели без
/// образца выбирают зерно и сам текст: одно зерно на разных фразах — разные
/// голоса, и ответ ассистента звучал не тем голосом, что проверка в
/// Параметрах (там текст один и тот же). Поэтому голос ключа задаёт опорная
/// запись — эти две фразы, озвученные зерном (у закреплённого зерна она всегда
/// одна), а любой текст — и проверка, и ответы — продолжает её как образец.
/// Образец ответами не дорастает: иначе голос уплывал бы с каждой фразой.
/// Первая фраза — та же, что в проверке Параметров по умолчанию: закреплённое
/// по ней зерно даёт тот же голос.
pub(crate) fn anchor_text(language: Option<&str>) -> [&'static str; 2] {
    match language.map(|l| l.trim().to_ascii_lowercase()).as_deref() {
        // Нейтральные: восклицание («Hello!») поднимало тон опоры, а с ним —
        // всех фраз голоса (OmniVoice: женский голос на вопросах 249 → 213 Гц).
        Some("en") => ["This is a short sample of my voice, recorded in a quiet room.", "I will read any text in this voice."],
        Some("kk") => ["Бұл тыныш бөлмеде жазылған дауысымның қысқа үлгісі.", "Кез келген мәтінді осы дауыспен оқимын."],
        _ => ["Это короткий образец моего голоса, записанный в тихой комнате.", "Этим голосом я прочитаю любой текст."],
    }
}

fn anchor_key(key: &str, seed: u64) -> String {
    format!("{key}\x1f{seed}")
}

/// Запомнить опорную фразу зерна: проверка со случайным зерном и его
/// закрепление потом не озвучивают её заново. Старые — по 16 штук — забываются.
fn remember_anchor(anchors: &mut std::collections::HashMap<String, Voice>, key: String, voice: Voice) {
    if anchors.len() >= 16 {
        anchors.clear();
    }
    anchors.insert(key, voice);
}

/// Язык текста по письму: кириллица с казахскими буквами — kk, кириллица —
/// ru, иначе en.
pub(crate) fn text_language(text: &str) -> &'static str {
    if text.chars().any(|c| "әғқңөұүһіӘҒҚҢӨҰҮҺІ".contains(c)) {
        "kk"
    } else if text.chars().filter(|c| c.is_alphabetic()).filter(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')).count() * 2
        > text.chars().filter(|c| c.is_alphabetic()).count()
    {
        "ru"
    } else {
        "en"
    }
}

/// Ожидаемая высота голоса (медиана F0, Гц) по описанию OmniVoice: ребёнок,
/// женщина, мужчина; `None` — описание пол не задаёт.
fn expected_pitch(instruct: &str) -> Option<(f32, f32)> {
    let d = instruct.to_ascii_lowercase();
    let has = |w: &str| d.split(|c: char| !c.is_ascii_alphabetic()).any(|t| t == w);
    if has("child") || has("girl") || has("boy") {
        Some((220.0, 450.0))
    } else if has("female") || has("woman") {
        Some((145.0, 300.0))
    } else if has("male") || has("man") {
        Some((65.0, 165.0))
    } else {
        None
    }
}

/// Готовый голос Supertonic: заданный (`F1`…`M5`), иначе по персонажу (по
/// высоте голосов набора: см. SPEC крейта), иначе M1.
fn supertonic_voice(voice: Option<&str>, speaker: Option<&str>) -> anyhow::Result<String> {
    if let Some(v) = voice.map(str::trim).filter(|v| !v.is_empty()) {
        let up = v.to_ascii_uppercase();
        anyhow::ensure!(
            matches!(up.as_str(), "F1" | "F2" | "F3" | "F4" | "F5" | "M1" | "M2" | "M3" | "M4" | "M5"),
            "Supertonic: голос «{v}» — есть только готовые F1…F5 (женские) и M1…M5 (мужские)"
        );
        return Ok(up);
    }
    Ok(match speaker.unwrap_or("") {
        "female_young" => "F4",
        "female_adult" => "F1",
        "female_elderly" => "F3",
        "male_young" => "M1",
        "male_adult" => "M2",
        "male_elderly" => "M3",
        "girl" => "F2",
        "boy" => "M4",
        _ => "M1",
    }
    .to_string())
}

/// Голос Leokani: заданный (dala/pono), иначе по персонажу (женские и
/// детские — Dala, мужские — Pono), иначе Dala.
fn leokani_voice(voice: Option<&str>, speaker: Option<&str>) -> anyhow::Result<String> {
    if let Some(v) = voice.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()) {
        anyhow::ensure!(v == "dala" || v == "pono", "Leokani: голос «{v}» — есть dala (женский) и pono (мужской)");
        return Ok(v);
    }
    Ok(if speaker.is_some_and(|s| s.starts_with("male") || s == "boy") { "pono" } else { "dala" }.to_string())
}

/// Leokani говорит только по-английски.
fn leokani_check_lang(language: Option<&str>, text: &str) -> anyhow::Result<()> {
    let l = language.map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty() && l != "auto").unwrap_or_else(|| text_language(text).to_string());
    anyhow::ensure!(l == "en", "Leokani говорит только по-английски (язык текста — {l})");
    Ok(())
}

/// Язык Supertonic: заданный, иначе по письму текста (казахского у модели нет).
fn supertonic_lang(language: Option<&str>, text: &str) -> anyhow::Result<String> {
    let l = language.map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty() && l != "auto").unwrap_or_else(|| text_language(text).to_string());
    anyhow::ensure!(synaptix_tts_supertonic::text::LANGS.contains(&l.as_str()), "Supertonic не знает язык «{l}»; есть: {}", synaptix_tts_supertonic::text::LANGS.join(", "));
    Ok(l)
}

/// Предел длительности фразы Audio8 по тексту (норма ~0,08 с на символ).
fn audio8_limit(text: &str) -> f32 {
    text.chars().filter(|c| !c.is_whitespace()).count() as f32 * 0.13 + 1.5
}

/// Потолок кадров Audio8: предел длительности с запасом (21,5 кадра/с).
fn audio8_max_frames(text: &str) -> usize {
    (((audio8_limit(text) + 2.0) * 21.6) as usize).clamp(64, 2000)
}

/// Образец голоса Audio8: запись любого формата и её точный текст.
fn audio8_voice(p: &synaptix_tts_audio8::Audio8Pipeline, path: &Path, text: &str) -> anyhow::Result<synaptix_tts_audio8::VoicePrompt> {
    let text = text.trim();
    anyhow::ensure!(!text.is_empty(), "Audio8 клонирует голос только с текстом образца (ref_text) — слово в слово");
    let pcm = synaptix_flow::ops::media::decode_pcm(&path.to_string_lossy(), p.sample_rate()).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))?;
    p.voice_prompt(&pcm, p.sample_rate(), text).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))
}

/// Параметры переозвучки Seed-VC.
#[derive(Default)]
struct VcOpts {
    steps: Option<usize>,
    speed: Option<f32>,
    convert_style: bool,
    similarity: Option<f32>,
    intelligibility: Option<f32>,
    guidance: Option<f32>,
    seed: u64,
}

/// Seed-VC: запись `source` голосом образца `reference` (файлы любого формата).
fn seedvc_convert(engine: &TtsEngine, source: &str, reference: Option<&str>, o: &VcOpts, progress: &mut dyn FnMut(usize, usize)) -> anyhow::Result<(Vec<f32>, u32)> {
    let sr = synaptix_vc_seed::SAMPLE_RATE;
    let reference = reference.ok_or_else(|| anyhow::anyhow!("Seed-VC: нужен образец целевого голоса (ref_audio)"))?;
    let src = synaptix_flow::ops::media::decode_pcm(source, sr).map_err(|e| anyhow::anyhow!("исходная запись {source}: {e}"))?;
    let rf = synaptix_flow::ops::media::decode_pcm(reference, sr).map_err(|e| anyhow::anyhow!("образец голоса {reference}: {e}"))?;
    anyhow::ensure!(!src.is_empty() && !rf.is_empty(), "Seed-VC: пустая запись");
    let steps = o.steps.unwrap_or(30).clamp(2, 100);
    // Скорость речи → растяжение длины (обратная величина).
    let length_adjust = 1.0 / o.speed.unwrap_or(1.0).clamp(0.5, 2.0);
    let t0 = std::time::Instant::now();
    let mut pr = |_: &str, i: usize, n: usize| {
        progress(i, n);
        true
    };
    let out = match engine {
        TtsEngine::SeedVc(p) => {
            let req = synaptix_vc_seed::SeedVcRequest {
                source: src,
                source_rate: sr,
                reference: rf,
                reference_rate: sr,
                steps,
                length_adjust,
                convert_style: o.convert_style,
                similarity_cfg: o.similarity.unwrap_or(0.7).clamp(0.0, 1.0),
                intelligibility_cfg: o.intelligibility.unwrap_or(0.7).clamp(0.0, 1.0),
                seed: o.seed,
                ..Default::default()
            };
            p.convert(&req, &mut pr)
        }
        TtsEngine::SeedVcV1(p) => {
            let req = synaptix_vc_seed::SeedVcV1Request { source: src, source_rate: sr, reference: rf, reference_rate: sr, steps, length_adjust, cfg_rate: o.guidance.unwrap_or(0.7).clamp(0.0, 1.0), seed: o.seed };
            p.convert(&req, &mut pr)
        }
        _ => anyhow::bail!("не Seed-VC"),
    }
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    tracing::info!("seed-vc: звук {:.1} с за {:.1} с (содержание {:.1} с, манера {:.1} с, поток {:.1} с, вокодер {:.1} с)", out.pcm.len() as f64 / out.sample_rate as f64, t0.elapsed().as_secs_f64(), out.content_seconds, out.ar_seconds, out.cfm_seconds, out.vocoder_seconds);
    Ok((out.pcm, out.sample_rate))
}

/// Образцы голосов Drama 3: записи любого формата и их тексты (по строке на
/// образец); i-й образец — говорящий `<|speaker:i|>`. Запись длиннее 30 с
/// обрезается (промпт растёт на 21,5 строки за секунду).
fn drama3_voices(p: &synaptix_tts_drama3::Drama3, paths: &[&Path], ref_text: &str) -> anyhow::Result<Vec<synaptix_tts_drama3::Reference>> {
    let sr = synaptix_tts_drama3::SAMPLE_RATE;
    let texts: Vec<&str> = if paths.len() > 1 { ref_text.lines().map(str::trim).filter(|l| !l.is_empty()).collect() } else { vec![ref_text.trim()] };
    let mut out = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        let text = texts.get(i).copied().unwrap_or("").trim();
        anyhow::ensure!(!text.is_empty(), "Drama 3 клонирует голос с текстом образца (ref_text) — слово в слово; для образца {} его нет", i + 1);
        let mut pcm = synaptix_flow::ops::media::decode_pcm(&path.to_string_lossy(), sr).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))?;
        pcm.truncate(30 * sr as usize);
        let codes = p.encode_reference(&pcm).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))?;
        let transcript = if text.trim_start().starts_with("<|speaker:") { text.to_string() } else { format!("<|speaker:{i}|> {text}") };
        out.push(synaptix_tts_drama3::Reference { transcript, codes });
    }
    Ok(out)
}

/// Синтез Drama 3 с защитой от убегания: кусок без конца речи — заново
/// другим зерном (до трёх раз), иначе самый короткий результат.
fn drama3_say(p: &synaptix_tts_drama3::Drama3, text: &str, refs: &[synaptix_tts_drama3::Reference], temperature: Option<f32>, top_p: Option<f32>, seed: u64, progress: &mut dyn FnMut(usize, usize)) -> anyhow::Result<Vec<f32>> {
    let mut best: Option<Vec<f32>> = None;
    for attempt in 0..3u64 {
        let req = synaptix_tts_drama3::Drama3Request {
            text: text.to_string(),
            references: refs.to_vec(),
            temperature: temperature.unwrap_or(1.0).clamp(0.05, 2.0),
            top_p: top_p.unwrap_or(0.9).clamp(0.05, 1.0),
            max_frames: 1024,
            seed: seed.wrapping_add(attempt * 0x9E37_79B9),
            ..Default::default()
        };
        let out = p.generate(&req, &mut |_, _, i, n| {
            progress(i, n);
            true
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        let secs = out.pcm.len() as f64 / synaptix_tts_drama3::SAMPLE_RATE as f64;
        tracing::info!("drama3: {} кадров за {:.2} с ({:.1} кадр/с), звук {secs:.1} с, кусков {}, кодек {:.2} с", out.frames, out.ar_seconds, out.frames as f64 / out.ar_seconds.max(1e-9), out.chunks, out.codec_seconds);
        if out.finished {
            return Ok(out.pcm);
        }
        tracing::warn!("drama3: кусок без конца речи (предел кадров), попытка {}/3", attempt + 1);
        if best.as_ref().is_none_or(|b| out.pcm.len() < b.len()) {
            best = Some(out.pcm);
        }
    }
    Ok(best.expect("хотя бы одна попытка"))
}

/// Образец голоса F5-TTS: запись любого формата и её точный текст.
fn f5_voice(path: &Path, text: &str) -> anyhow::Result<synaptix_tts_f5::VoicePrompt> {
    let text = text.trim();
    anyhow::ensure!(!text.is_empty(), "F5-TTS клонирует голос только с текстом образца (ref_text) — слово в слово");
    let sr = synaptix_tts_f5::SAMPLE_RATE;
    let pcm = synaptix_flow::ops::media::decode_pcm(&path.to_string_lossy(), sr).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))?;
    synaptix_tts_f5::VoicePrompt::new(&pcm, sr, text).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))
}

/// Пол голоса Silero по имени (без префикса языка): true — женский.
fn silero_female(name: &str) -> Option<bool> {
    let n = name.rsplit('_').next().unwrap_or(name).trim_end_matches(|c: char| c.is_ascii_digit());
    const F: &[&str] = &[
        "baya", "kseniya", "xenia", "aigul", "albina", "alfia", "ekaterina", "vika", "karina", "kejilgan", "kermen", "larisa", "miyau", "nurgul", "oksana", "onaoy", "ramilia", "saida", "zara", "zhadyra", "zhazira", "zinaida",
        "aihwa", "alima", "delghir", "danara", "aisha", "aidana", "adiba", "alsou", "guzel", "rasima", "zifa", "zulfiya", "kateryna", "lada", "tetiana", "anora", "dilnavoz",
    ];
    const M: &[&str] = &[
        "aidar", "eugene", "alexandr", "anatoliy", "bogdan", "dmitriy", "gamat", "igor", "marat", "roman", "safarhuja", "sibday", "eduard", "erdni", "bakir", "abai", "timur", "zufar", "batir", "amir", "azat", "karim", "ildar", "damir", "bulat", "rustem", "ilgiz", "mansur", "murat", "mykyta", "oleksa",
    ];
    if F.contains(&n) {
        Some(true)
    } else if M.contains(&n) {
        Some(false)
    } else {
        None
    }
}

/// Префикс голосов Silero СНГ по коду языка (ISO 639-1 или -3).
fn silero_lang_prefix(lang: &str) -> &str {
    match lang {
        "kk" => "kaz",
        "uk" => "ukr",
        "tt" => "tat",
        "ba" => "bak",
        "be" => "bel",
        "uz" => "uzb",
        "ky" => "kir",
        "tg" => "tgk",
        "az" => "aze",
        "hy" => "hye",
        "ka" => "kat",
        "cv" => "chv",
        "ce" => "che",
        "os" => "oss",
        "tk" => "tuk",
        l => l,
    }
}

/// Голос Silero: заданное имя голоса пакета, иначе по полу (описание или персонаж) и языку
/// текста (у пакетов СНГ — префикс языка; ru_ — те же голоса по-русски).
fn silero_voice(p: &synaptix_tts_silero::SileroPipeline, voice: Option<&str>, speaker: Option<&str>, language: Option<&str>, text: &str) -> anyhow::Result<String> {
    let all = p.speakers();
    if let Some(v) = voice.map(str::trim).filter(|v| !v.is_empty()) {
        if all.iter().any(|s| s == v) {
            return Ok(v.to_string());
        }
    }
    let desc = voice.unwrap_or("");
    let female = match speaker {
        Some(s) => Some(s.starts_with("female") || s == "girl"),
        None => crate::server::voices::speaker_for_description(desc).map(|s| s.starts_with("female") || s == "girl"),
    };
    let lang = language.map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty()).unwrap_or_else(|| text_language(text).to_string());
    let prefixed = all.iter().any(|s| s.contains('_'));
    // Английский — любым голосом (с его акцентом): латиница читается по английскому произношению.
    let pool: Vec<&String> = if lang == "en" {
        all.iter().collect()
    } else if prefixed {
        let pre = format!("{}_", silero_lang_prefix(&lang));
        let v: Vec<&String> = all.iter().filter(|s| s.starts_with(&pre)).collect();
        anyhow::ensure!(!v.is_empty(), "у этой модели Silero нет голосов для языка «{lang}»; есть: {}", all.join(", "));
        v
    } else {
        anyhow::ensure!(lang == "ru", "эта модель Silero говорит по-русски и (с акцентом) по-английски (язык текста — {lang})");
        all.iter().collect()
    };
    let pick = match female {
        Some(f) => pool.iter().find(|s| silero_female(s) == Some(f)).or(pool.first()),
        None => pool.iter().find(|s| ["xenia", "ru_zhazira", "kaz_zhazira"].contains(&s.as_str())).or(pool.first()),
    };
    pick.map(|s| s.to_string()).ok_or_else(|| anyhow::anyhow!("у модели Silero нет голосов"))
}

/// Русские версии F5-TTS обучены на русской и английской речи.
fn f5_check_lang(language: Option<&str>, text: &str) -> anyhow::Result<()> {
    let l = language.map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty()).unwrap_or_else(|| text_language(text).to_string());
    anyhow::ensure!(l == "ru" || l == "en", "F5-TTS (русские версии) говорит по-русски и по-английски (язык текста — {l})");
    Ok(())
}

/// VibeVoice читает сценарий «Speaker N: …»; обычный текст — одним голосом.
fn vibe_script(text: &str) -> String {
    let has_speakers = text.lines().any(|l| l.trim_start().to_ascii_lowercase().starts_with("speaker"));
    if has_speakers {
        text.to_string()
    } else {
        format!("Speaker 0: {}", text.trim().replace('\n', " "))
    }
}

/// Голос PCM для продолжения (VibeVoice, VoxCPM): запомненный по ключу
/// (не при `fresh`), иначе опорная фраза зерна — из кэша или озвученная `synth`.
fn pcm_voice(
    voices: &std::collections::HashMap<String, Voice>,
    anchors: &mut std::collections::HashMap<String, Voice>,
    key: &str,
    akey: String,
    fresh: bool,
    synth: impl FnOnce() -> anyhow::Result<(Vec<f32>, u32)>,
) -> anyhow::Result<(Vec<f32>, u32)> {
    if let Some(Voice::Pcm { pcm, sr }) = voices.get(key).filter(|_| !fresh) {
        return Ok((pcm.clone(), *sr));
    }
    if let Some(Voice::Pcm { pcm, sr }) = anchors.get(&akey) {
        return Ok((pcm.clone(), *sr));
    }
    let (pcm, sr) = synth()?;
    remember_anchor(anchors, akey, Voice::Pcm { pcm: pcm.clone(), sr });
    Ok((pcm, sr))
}

pub enum Loaded {
    Ctc(Box<Wav2Vec2Ctc>),
    Mfa(Box<synaptix_align_mfa::MfaModel>),
    Asr(std::sync::Mutex<synaptix::facade::asr::Transcriber>),
    Llm(Box<LlmSlot>),
    Tts(std::sync::Mutex<TtsState>, DeviceKind),
    Embed(Box<dyn synaptix::facade::embedding::Embedder + Send + Sync>),
    Diarize(std::sync::Mutex<synaptix::facade::diarization::Diarizer>),
    Rerank(Box<dyn synaptix::facade::rerank::Reranker + Send + Sync>),
    /// Генеративная модель: веса грузит пайплайн на время запроса (по этапам,
    /// с выгрузкой лишнего), здесь — только путь и устройство.
    Image(std::path::PathBuf, DeviceKind, Option<String>),
    Music(MusicModel, DeviceKind, Option<String>),
    Video(VideoModel, DeviceKind, Option<String>),
}

pub enum VideoModel {
    H3 { model: std::path::PathBuf, encoder: Option<std::path::PathBuf> },
    Ltx(synaptix_gen::video::LtxPaths),
}

#[derive(Clone)]
pub enum MusicModel {
    /// Компоненты (LM — полная, если есть) и малая LM кодов.
    Ace(synaptix_gen::music::AcePaths, Option<std::path::PathBuf>),
    Yue { model: std::path::PathBuf, vae: std::path::PathBuf },
    /// MiniMax Music 3: один бандл со всеми частями.
    Minimax3 { model: std::path::PathBuf },
    AceMusicFlash(std::sync::Arc<synaptix_gen::music::AceMusicFlash>),
}

/// Файл по началу имени рядом в библиотеке (на уровень выше, с подкаталогами).
fn find_near(path: &Path, prefix: &str) -> Option<std::path::PathBuf> {
    let root = path.parent()?.parent()?;
    let mut stack = vec![root.to_path_buf()];
    let mut depth = 0;
    while depth < 3 && !stack.is_empty() {
        let mut next = Vec::new();
        for dir in stack {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let p = e.path();
                let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                if p.is_file() && name.starts_with(prefix) && name.ends_with(".syn") {
                    return Some(p);
                }
                if p.is_dir() {
                    next.push(p);
                }
            }
        }
        stack = next;
        depth += 1;
    }
    None
}

pub struct CtcResult {
    pub frames: usize,
    pub vocab: usize,
    pub frame_sec: f32,
    pub logprobs: Vec<f32>,
    pub hidden: Option<Vec<f32>>,
    pub hidden_dim: usize,
}

pub fn runnable(kind: ModelKind) -> bool {
    matches!(kind, ModelKind::Ctc | ModelKind::Mfa | ModelKind::Asr | ModelKind::Llm | ModelKind::Tts | ModelKind::Embed | ModelKind::Image | ModelKind::Music | ModelKind::Video | ModelKind::Diarize | ModelKind::Rerank)
}

fn llm_policy(path: &Path, dev: DeviceKind, quant: Option<&str>) -> synaptix::facade::llm::QuantPolicy {
    use synaptix::facade::llm::{optimal_profile_for, optimal_profile_for_device, QuantPolicy};
    let mut p = optimal_profile_for_device(path, devices::device(dev)).policy;
    match quant {
        Some("int8") => {
            let q8 = DType::Sq { bits: 8 };
            p.weights_storage = q8;
            p.attn_storage = None;
            p.lm_head_storage = q8;
        }
        Some("nvfp4") if dev == DeviceKind::Cuda => p = optimal_profile_for(path, None).policy,
        Some("mxfp8") if dev == DeviceKind::Cuda => {
            p = optimal_profile_for(path, None).policy;
            let fp8 = |d: DType| if d == DType::NVFP4 { DType::MXFP8 } else { d };
            p.weights_storage = fp8(p.weights_storage);
            p.attn_storage = p.attn_storage.map(fp8);
            p.lm_head_storage = fp8(p.lm_head_storage);
            p.embed_storage = fp8(p.embed_storage);
        }
        Some("bf16") if dev == DeviceKind::Cuda => p = QuantPolicy::quality(),
        _ => {}
    }
    p
}

/// Профиль движка языковой модели: квант-политика (точность из настроек
/// модели, затем ручные правки), настройки генерации и всё это для показа.
pub fn llm_engine(
    path: &Path,
    dev: DeviceKind,
    quant: Option<&str>,
    prof: &EngineProfile,
) -> (synaptix::facade::llm::QuantPolicy, synaptix::facade::llm::RuntimeOptions, EngineProfile) {
    use synaptix::facade::llm::{optimal_profile_for_device, KvDtypePolicy, LayerSyncMode, RuntimeOptions};
    use synaptix_core::precision::{dtype_name, parse_dtype};
    let mut policy = llm_policy(path, dev, quant);
    let mut rt = RuntimeOptions::from_profile(&optimal_profile_for_device(path, devices::device(dev)));
    let p = prof.effective();
    let storage = |v: &Option<String>, d: DType| match v.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("fp8" | "fp8e4m3" | "mxfp8") => DType::MXFP8,
        Some(s) => parse_dtype(s).unwrap_or(d),
        None => d,
    };
    policy.weights_storage = storage(&p.weights, policy.weights_storage);
    policy.lm_head_storage = storage(&p.lm_head, policy.lm_head_storage);
    policy.embed_storage = storage(&p.embed, policy.embed_storage);
    if let Some(c) = p.compute.as_deref().and_then(parse_dtype).filter(|d| matches!(d, DType::F16 | DType::BF16 | DType::F32)) {
        policy.compute = c;
    }
    if let Some(kv) = p.kv_dtype.as_deref().and_then(KvDtypePolicy::from_name) {
        policy.kv_dtype = kv;
    }
    if let Some(t) = p.transcode {
        policy.transcode = t;
    }
    if p.graph_decode.is_some() {
        rt.graph_decode = p.graph_decode;
    }
    if p.speculation.is_some() {
        rt.speculation = p.speculation;
    }
    if let Some(m) = p.layer_sync.as_deref().and_then(|s| s.parse::<LayerSyncMode>().ok()) {
        rt.layer_sync = Some(m);
    }
    if p.custom {
        policy.preset_name = "custom".into();
    }
    let sync = match rt.layer_sync.unwrap_or_default() {
        LayerSyncMode::Auto => "auto",
        LayerSyncMode::Off => "off",
        LayerSyncMode::On => "on",
    };
    let shown = EngineProfile {
        custom: prof.custom,
        weights: Some(dtype_name(policy.weights_storage)),
        compute: Some(dtype_name(policy.compute)),
        kv_dtype: Some(policy.kv_dtype.name().to_string()),
        lm_head: Some(dtype_name(policy.lm_head_storage)),
        embed: Some(dtype_name(policy.embed_storage)),
        graph_decode: rt.graph_decode,
        speculation: rt.speculation,
        layer_sync: Some(sync.into()),
        transcode: Some(policy.transcode),
        source: synaptix::facade::arch::bundle_quant_formats(path).into_iter().map(|(f, _)| f).collect(),
    };
    (policy, rt, shown)
}

pub fn dtype_label(d: DType) -> String {
    match d {
        DType::Sq { bits } => format!("sq{bits}"),
        DType::NVFP4 => "nvfp4".into(),
        DType::MXFP8 => "mxfp8".into(),
        DType::BF16 => "bf16".into(),
        DType::F16 => "f16".into(),
        DType::F32 => "f32".into(),
        other => format!("{other:?}").to_lowercase(),
    }
}

/// Варианты точности аудио-моделей (ASR, TTS, CTC): квантование линейных
/// слоёв на лету при загрузке (int8, NVFP4, MXFP8) независимо от формата
/// весов, либо плотная точность счёта.
pub const AUDIO_PRECISIONS: [&str; 6] = ["int8", "nvfp4", "mxfp8", "f16", "bf16", "f32"];

/// (квант линейных слоёв, точность счёта) аудио-модели по выбору
/// пользователя; без выбора — плотные веса в `accel` на ускорителе и F32
/// на CPU. Квант-GEMM считает в F16 (на BF16-входе NVFP4 через QuantLinear
/// заметно теряет качество — VibeVoice), на CPU — F32.
fn audio_precision(dev: DeviceKind, quant: Option<&str>, accel: DType) -> (Option<DType>, DType) {
    let cpu = dev == DeviceKind::Cpu;
    match quant {
        // NPU исполняет сжатые веса только как int8 по строке (q8row): SQ-блоки,
        // MXFP8 и NVFP4 — тем же int8.
        Some("int8" | "mxfp8" | "nvfp4") if dev == DeviceKind::Npu => (Some(DType::Q8Row), DType::F16),
        Some("int8") => (Some(DType::Sq { bits: 8 }), if cpu { DType::F32 } else { DType::F16 }),
        Some("nvfp4") => (Some(DType::NVFP4), if cpu { DType::F32 } else { DType::F16 }),
        Some("mxfp8") => (Some(DType::MXFP8), if cpu { DType::F32 } else { DType::F16 }),
        Some("f16") => (None, DType::F16),
        Some("bf16") => (None, DType::BF16),
        Some("f32") => (None, DType::F32),
        _ => (None, if cpu { DType::F32 } else { accel }),
    }
}

/// Подпись точности: квант линейных слоёв, иначе точность счёта.
fn precision_tag(quant: Option<DType>, compute: DType) -> String {
    dtype_label(quant.unwrap_or(compute))
}

pub fn load(kind: ModelKind, arch: &str, path: &Path, components: &std::collections::BTreeMap<String, std::path::PathBuf>, dev: DeviceKind, quant: Option<&str>, engine: &EngineProfile) -> anyhow::Result<(Loaded, Option<String>)> {
    let plain = |l: Loaded| Ok((l, None));
    match kind {
        ModelKind::Ctc => {
            let device = devices::device(dev);
            let (q, dtype) = audio_precision(dev, quant, DType::F16);
            let m = Wav2Vec2Ctc::load_quant(path, &device, dtype, q).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok((Loaded::Ctc(Box::new(m)), Some(precision_tag(q, dtype))))
        }
        ModelKind::Mfa => {
            let m = synaptix_align_mfa::MfaModel::load(path).map_err(|e| anyhow::anyhow!("{e}"))?;
            plain(Loaded::Mfa(Box::new(m)))
        }
        ModelKind::Asr => {
            use synaptix::facade::asr::{AsrConfig, AsrModelKind, ComputeDType, Transcriber};
            let device = devices::device(dev);
            let (q, dtype) = audio_precision(dev, quant, DType::F16);
            let compute = match dtype {
                DType::F32 => ComputeDType::F32,
                DType::BF16 => ComputeDType::BF16,
                _ => ComputeDType::F16,
            };
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            let kind = if arch.to_lowercase().contains("gigaam") || stem.contains("gigaam") { AsrModelKind::GigaAm } else { AsrModelKind::Whisper };
            let t = Transcriber::load(AsrConfig {
                kind,
                model_path: path.to_path_buf(),
                language: None,
                device,
                storage_dtype: q.unwrap_or_else(|| compute.to_dtype()),
                compute_dtype: compute,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok((Loaded::Asr(std::sync::Mutex::new(t)), Some(precision_tag(q, dtype))))
        }
        ModelKind::Rerank => {
            use synaptix::facade::rerank::{load_reranker, DType as RDType, RerankerConfig};
            let is_qwen3 = arch.contains("qwen3");
            let (dtype, label_dt, max_tok) = if dev == DeviceKind::Cpu {
                (RDType::F32, DType::F32, if is_qwen3 { 4096 } else { 512 })
            } else if is_qwen3 {
                (RDType::BF16, DType::BF16, 4096)
            } else {
                (RDType::F16, DType::F16, 512)
            };
            let mut cfg = RerankerConfig::new(path.to_path_buf())
                .with_device(devices::device(dev))
                .with_dtype(dtype)
                .with_max_tokens(max_tok);
            cfg.batch_size = 8;
            let r = load_reranker(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok((Loaded::Rerank(r), Some(dtype_label(label_dt))))
        }
        ModelKind::Diarize => {
            use synaptix::facade::diarization::{DiarizationConfig, Diarizer};
            let (q, dtype) = audio_precision(dev, quant, DType::BF16);
            let compute = if dtype == DType::F32 { synaptix::facade::asr::ComputeDType::F32 } else { synaptix::facade::asr::ComputeDType::BF16 };
            let d = Diarizer::load(DiarizationConfig {
                model_path: path.to_path_buf(),
                device: devices::device(dev),
                storage_dtype: q.unwrap_or(dtype),
                compute_dtype: compute,
                threshold: 0.5,
                allow_overlap: true,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok((Loaded::Diarize(std::sync::Mutex::new(d)), Some(precision_tag(q, dtype))))
        }
        ModelKind::Llm => {
            let device = devices::device(dev);
            let (policy, runtime, shown) = llm_engine(path, dev, quant, engine);
            // Квантованный источник без перекодировки остаётся как в файле.
            let label = match shown.source.first() {
                Some(f) if !policy.transcode => f.clone(),
                _ => dtype_label(policy.weights_storage),
            };
            let max_seq = if dev == DeviceKind::Npu {
                Some(2048)
            } else {
                // На процессоре машины с малой памятью (телефон) — не больше 32k: таблицы RoPE
                // на заявленные 256k (LFM3) — это ~270 МБ ОЗУ, а такой контекст на CPU
                // всё равно не прочитать за разумное время.
                let cap = if dev == DeviceKind::Cpu && crate::server::manager::meminfo().0 < (16u64 << 30) { 32768 } else { usize::MAX };
                synaptix::facade::arch::config_max_seq(path).map(|m| m.min(cap))
            };
            let (llm, tok) = synaptix::facade::llm::load_llm_full(path, policy, &device, max_seq, runtime).map_err(|e| anyhow::anyhow!("{e}"))?;
            let window = llm.config().max_seq_len.max(2048);
            Ok((Loaded::Llm(Box::new(LlmSlot { llm, tok, window, path: path.to_path_buf(), sessions: std::sync::Mutex::new(Vec::new()), kv_seen: std::sync::Mutex::new(Vec::new()), kv_active: std::sync::Mutex::new(None), media: std::sync::Mutex::new(Vec::new()) })), Some(label)))
        }
        ModelKind::Tts => {
            let device = devices::device(dev);
            let a = arch.to_ascii_lowercase();
            // OmniVoice — F16, как upstream (BF16 слишком груб для её CFG и
            // выбора токенов); остальные — BF16.
            let omni = !a.contains("vibevoice") && !a.starts_with("voxcpm") && a != "audio8" && a != "arktts" && a != "drama3" && !a.starts_with("seedvc") && a != "supertonic" && a != "leokani" && a != "f5" && a != "silero";
            let (q, dtype) = audio_precision(dev, quant, if dev == DeviceKind::Npu || omni { DType::F16 } else { DType::BF16 });
            let engine = if a == "leokani" {
                // 7M параметров: F32, на процессоре быстрее реального времени в сотни раз.
                TtsEngine::Leokani(synaptix_tts_leokani::LeokaniPipeline::from_syn(path, device).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a == "silero" {
                anyhow::ensure!(dev != DeviceKind::Npu, "Silero на NPU не исполняется (на процессоре и так в сотню раз быстрее реального времени)");
                // ~23M параметров: F32, как оригинал
                TtsEngine::Silero(synaptix_tts_silero::SileroPipeline::from_syn(path, device).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a == "f5" {
                anyhow::ensure!(dev != DeviceKind::Npu, "F5-TTS на NPU не исполняется");
                // Как upstream на видеокарте — F16 (BF16 грубее для потока с CFG); на CPU — F32.
                let dtype = if dev == DeviceKind::Cpu { DType::F32 } else if dtype == DType::BF16 { DType::F16 } else { dtype };
                TtsEngine::F5(synaptix_tts_f5::F5Pipeline::from_syn(path, device, Some(dtype), q).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a == "supertonic" {
                anyhow::ensure!(dev != DeviceKind::Npu, "Supertonic на NPU не исполняется");
                // ~100M параметров: счёт F32, как оригинал в onnxruntime; квант не нужен.
                TtsEngine::Supertonic(synaptix_tts_supertonic::SupertonicPipeline::from_syn(path, device).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a == "seedvc" || a == "seedvc_v1" {
                anyhow::ensure!(dev != DeviceKind::Npu, "Seed-VC на NPU не исполняется");
                // ~0,5 млрд параметров в F32, как оригинал.
                if a == "seedvc" {
                    TtsEngine::SeedVc(Box::new(synaptix_vc_seed::SeedVc::load(path, device).map_err(|e| anyhow::anyhow!("{e}"))?))
                } else {
                    TtsEngine::SeedVcV1(Box::new(synaptix_vc_seed::SeedVcV1::load(path, device).map_err(|e| anyhow::anyhow!("{e}"))?))
                }
            } else if a == "drama3" {
                anyhow::ensure!(dev == DeviceKind::Cuda, "Drama 3 исполняется только на видеокарте");
                // Основа — MoE 35B: блоки и кэш экспертов на карте, эксперты в RAM.
                TtsEngine::Drama3(Box::new(synaptix_tts_drama3::Drama3::load(path, device).map_err(|e| anyhow::anyhow!("{e}"))?))
            } else if a == "audio8" || a == "arktts" {
                anyhow::ensure!(dev != DeviceKind::Npu, "Audio8 на NPU не исполняется");
                // LM обучен в BF16; F16 (выбор кванта) на нём не проверен.
                let dtype = if dtype == DType::F16 { DType::BF16 } else { dtype };
                TtsEngine::Audio8(synaptix_tts_audio8::Audio8Pipeline::from_syn_quant(path, device, dtype, q).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a.contains("vibevoice") {
                TtsEngine::Vibe(synaptix_tts_vibevoice::VibeVoicePipeline::from_syn_quant(path, device, dtype, q).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else if a.starts_with("voxcpm") {
                TtsEngine::Vox(synaptix_tts_voxcpm::VoxCpmPipeline::from_bundle_quant(path, device, dtype, q).map_err(|e| anyhow::anyhow!("{e}"))?)
            } else {
                TtsEngine::Omni(synaptix_tts_omnivoice::OmniVoicePipeline::from_syn_quant(path, device, dtype, q).map_err(|e| anyhow::anyhow!("{e}"))?)
            };
            let st = TtsState { engine, voices: Default::default(), anchors: Default::default(), refs: Default::default() };
            let tag = if matches!(st.engine, TtsEngine::Supertonic(_) | TtsEngine::Leokani(_) | TtsEngine::Silero(_)) { "F32".to_string() } else { precision_tag(q, dtype) };
            Ok((Loaded::Tts(std::sync::Mutex::new(st), dev), Some(tag)))
        }
        ModelKind::Video => {
            if dev != DeviceKind::Cuda {
                anyhow::bail!("видео генерируется только на видеокарте");
            }
            let a = arch.to_ascii_lowercase();
            let m = if a.contains("h3") {
                VideoModel::H3 { model: path.to_path_buf(), encoder: components.get("encoder").cloned() }
            } else if a.contains("ltx") {
                let gemma = components.get("text_encoder").cloned().ok_or_else(|| anyhow::anyhow!("у LTX нет текстового энкодера (Gemma-3 LTX)"))?;
                VideoModel::Ltx(synaptix_gen::video::LtxPaths {
                    model: path.to_path_buf(),
                    gemma,
                    distilled_lora: components.get("distilled_lora").cloned(),
                    upscaler: components.get("upscaler").cloned(),
                    ic_union: components.get("ic_lora_union").or(components.get("ic_lora")).cloned(),
                    ic_motion: components.get("ic_lora_motion").cloned(),
                    ic_lipdub: components.get("ic_lora_lipdub").cloned(),
                    ic_ingredients: components.get("ic_lora_ingredients").cloned(),
                    duration_head: components.get("duration_head").cloned(),
                    temporal_upscaler: components.get("temporal_upscaler").cloned(),
                    detail_lora: components.get("detail_lora").cloned(),
                    diff_vae: components.get("diff_vae").cloned(),
                })
            } else {
                anyhow::bail!("видео {arch} служба пока не исполняет");
            };
            plain(Loaded::Video(m, dev, quant.map(String::from)))
        }
        ModelKind::Music => {
            let a = arch.to_ascii_lowercase();
            let need = |role: &str| components.get(role).cloned().ok_or_else(|| anyhow::anyhow!("у модели нет компонента «{role}»"));
            let m = if a.contains("minimax") {
                MusicModel::Minimax3 { model: path.to_path_buf() }
            } else if a.contains("ace_music_flash") {
                let device = devices::device(dev);
                let pipe = synaptix_gen::music::ace_music_flash_open(path, device)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                MusicModel::AceMusicFlash(std::sync::Arc::new(pipe))
            } else if a.contains("yue") {
                MusicModel::Yue { model: path.to_path_buf(), vae: need("vae")? }
            } else {
                let lm = components.get("lm").or(components.get("lm_small")).cloned().ok_or_else(|| anyhow::anyhow!("нет LM кодов ACE-Step"))?;
                let text_encoder = components
                    .get("text_encoder")
                    .cloned()
                    .or_else(|| find_near(path, "qwen3-embedding-0.6b"))
                    .ok_or_else(|| anyhow::anyhow!("нет текстового энкодера ACE-Step (qwen3-embedding-0.6b.syn)"))?;
                MusicModel::Ace(synaptix_gen::music::AcePaths { dit: path.to_path_buf(), lm, text_encoder, vae: need("vae")? }, components.get("lm_small").cloned())
            };
            plain(Loaded::Music(m, dev, quant.map(String::from)))
        }
        ModelKind::Image => {
            synaptix_gen::image::detect(path).map_err(|e| anyhow::anyhow!("{e}"))?;
            plain(Loaded::Image(path.to_path_buf(), dev, quant.map(String::from)))
        }
        ModelKind::Embed => {
            use synaptix::facade::embedding::{load_embedder, DType as EDType, EmbedderConfig};
            let is_qwen3 = arch.contains("qwen3");
            let (dtype, label_dt) = if dev == DeviceKind::Cpu {
                (EDType::F32, DType::F32)
            } else if is_qwen3 {
                (EDType::BF16, DType::BF16)
            } else {
                (EDType::F16, DType::F16)
            };
            let mut cfg = EmbedderConfig::new(path.to_path_buf())
                .with_device(devices::device(dev))
                .with_dtype(dtype);
            if is_qwen3 {
                cfg = cfg.with_max_tokens(4096);
            }
            let e = load_embedder(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok((Loaded::Embed(e), Some(dtype_label(label_dt))))
        }
        other => anyhow::bail!("модели {other:?} ({arch}) служба пока не исполняет"),
    }
}

impl Loaded {
    /// KV-сессии языковой модели. Не ждёт: пока идёт ход (сессии заняты),
    /// отдаёт прошлый снимок.
    pub fn kv_usage(&self) -> Vec<KvRow> {
        let Loaded::Llm(b) = self else { return Vec::new() };
        let Ok(all) = b.sessions.try_lock() else {
            return b.kv_seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        };
        let rows: Vec<KvRow> = all
            .iter()
            .map(|e| (e.key.clone(), e.app.clone(), e.kv.cached_tokens() as u32, e.kv.ctx_tokens() as u32, e.bytes(), e.parked))
            .collect();
        drop(all);
        let mut rows = rows;
        if let Some(active) = b.kv_active.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            rows.retain(|r| r.0 != active.0);
            rows.push(active);
        }
        *b.kv_seen.lock().unwrap_or_else(|e| e.into_inner()) = rows.clone();
        rows
    }

    /// Увести KV-сессии в RAM перед выгрузкой модели (см. [`KeptKv`]).
    /// Сессию, что не уехала, просто теряем: полный префилл всегда возможен.
    pub fn park_sessions(&self) -> Option<KeptKv> {
        let Loaded::Llm(b) = self else { return None };
        let mut all = b.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let mut entries = Vec::new();
        for mut e in all.drain(..) {
            if e.kv.cached_tokens() == 0 {
                continue;
            }
            // Голова роли переживёт и выгрузку модели, и перезапуск службы.
            if e.key.starts_with("prefix:") {
                spill_head(&e, &b.path);
            }
            if !e.parked {
                match e.park() {
                    Ok(()) => {}
                    Err(err) => {
                        tracing::warn!("сессия «{}» не уехала в RAM ({err})", e.key);
                        continue;
                    }
                }
            }
            entries.push(e);
        }
        if entries.is_empty() {
            return None;
        }
        let rows = entries
            .iter()
            .map(|e| {
                let tokens = e.kv.cached_tokens() as u32;
                (e.key.clone(), e.app.clone(), tokens, e.kv.ctx_tokens() as u32, e.bytes(), true)
            })
            .collect();
        Some(KeptKv { entries, rows })
    }

    /// Принять сессии, удержанные с прошлой загрузки этой же модели: они
    /// остаются в RAM и возвращаются на карту ходом своего ключа.
    pub fn adopt_sessions(&self, kept: KeptKv) {
        let Loaded::Llm(b) = self else { return };
        let mut all = b.sessions.lock().unwrap_or_else(|e| e.into_inner());
        for e in kept.entries {
            if !all.iter().any(|x| x.key == e.key) {
                all.push(e);
            }
        }
        trim_sessions(&mut all, &b.path);
    }

    /// Настройки генерации языковой модели (на лету, без перезагрузки).
    pub fn set_runtime(&self, rt: synaptix::facade::llm::RuntimeOptions) {
        if let Loaded::Llm(b) = self {
            b.llm.set_runtime(rt);
        }
    }

    pub fn ctc_info(&self) -> Option<CtcInfo> {
        match self {
            Loaded::Ctc(m) => Some(CtcInfo {
                vocab: m.vocab().tokens().to_vec(),
                blank_id: m.blank_id(),
                hidden_size: m.config().hidden_size,
                frame_sec: m.config().hop_samples() as f32 / 16000.0,
                sample_rate: 16000,
                length_buckets: if m.length_buckets_active() { Wav2Vec2Ctc::length_buckets().to_vec() } else { Vec::new() },
            }),
            _ => None,
        }
    }

    pub fn ctc(&self, pcm: &[f32], sample_rate: u32, hidden: bool) -> anyhow::Result<CtcResult> {
        let Loaded::Ctc(m) = self else { anyhow::bail!("модель не CTC") };
        if hidden {
            let (lp, h, hd) = m.log_probs_hidden(pcm, sample_rate).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(CtcResult { frames: lp.frames, vocab: lp.vocab, frame_sec: lp.frame_sec, logprobs: lp.data, hidden: Some(h), hidden_dim: hd })
        } else {
            let lp = m.log_probs(pcm, sample_rate).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(CtcResult { frames: lp.frames, vocab: lp.vocab, frame_sec: lp.frame_sec, logprobs: lp.data, hidden: None, hidden_dim: 0 })
        }
    }

    pub fn mfa_align(
        &self,
        pcm16k: &[f32],
        words: &[crate::AlignWordAlts],
        options: Option<&crate::AlignOptions>,
    ) -> anyhow::Result<Alignment> {
        use synaptix_align_mfa as mfa;
        let Loaded::Mfa(m) = self else { anyhow::bail!("модель не MFA") };
        let words: Vec<mfa::AlignWordAlts> = words
            .iter()
            .map(|w| mfa::AlignWordAlts {
                alts: w
                    .alts
                    .iter()
                    .map(|(a, p)| {
                        (
                            mfa::AlignWord {
                                phones: a.phones.clone(),
                                silence_after: a.silence_after,
                                silence_before_correction: a.silence_before_correction,
                                non_silence_before_correction: a.non_silence_before_correction,
                            },
                            *p,
                        )
                    })
                    .collect(),
            })
            .collect();
        let opts = options
            .map(|o| mfa::AlignOptions {
                acoustic_scale: o.acoustic_scale,
                transition_scale: o.transition_scale,
                self_loop_scale: o.self_loop_scale,
                beam: o.beam,
                retry_beam: o.retry_beam,
            })
            .unwrap_or_default();
        let feats = m.features(pcm16k);
        let al = mfa::align_alts(m, &feats, &words, &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Alignment {
            phones: al
                .phones
                .into_iter()
                .map(|p| PhoneSpan { phone: p.phone, word: p.word, alt: p.alt, start: p.start, end: p.end, loglike: p.loglike })
                .collect(),
            frame_shift: al.frame_shift,
            score: al.score,
        })
    }

    /// Повторять ли на CPU после ошибки на ускорителе: генерацию — нет (на
    /// CPU это часы; ошибка — обычно отмена или нехватка памяти).
    /// Ход упёрся в видеопамять: языковая модель отдаёт хосту часть блоков
    /// (дальше они стримятся), чтобы повторить ход на карте. `false` — нечего.
    pub fn shed_vram(&self) -> bool {
        match self {
            Loaded::Llm(b) => b.llm.shed_blocks(),
            _ => false,
        }
    }

    pub fn abliterate(&self, pairs: &[(String, String)]) -> anyhow::Result<()> {
        let Loaded::Llm(b) = self else { anyhow::bail!("модель не языковая") };
        let custom = if pairs.is_empty() { None } else { Some(pairs) };
        b.llm.abliterate(&b.tok, custom).map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn cpu_fallback(&self) -> bool {
        !matches!(self, Loaded::Image(..) | Loaded::Music(..) | Loaded::Video(..))
    }

    /// Модель картинок для стадий графа: путь, устройство, квант из Параметров.
    pub fn image_source(&self) -> anyhow::Result<(std::path::PathBuf, DeviceKind, Option<String>)> {
        let Loaded::Image(path, dev, quant) = self else { anyhow::bail!("модель не рисует картинки") };
        Ok((path.clone(), *dev, quant.clone()))
    }

    /// LTX-2.3 для стадий графа: компоненты, устройство, квант.
    pub fn ltx_source(&self) -> anyhow::Result<(synaptix_gen::video::LtxPaths, DeviceKind, Option<String>)> {
        match self {
            Loaded::Video(VideoModel::Ltx(p), dev, quant) => Ok((p.clone(), *dev, quant.clone())),
            _ => anyhow::bail!("это не LTX-2.3"),
        }
    }

    /// Синтез речи с явными параметрами (ноды графа): без запоминания голосов
    /// разговоров. Голоса — пути к образцам. `progress(шаг, всего)`.
    pub fn tts(&self, r: &TtsRequest, progress: &mut dyn FnMut(usize, usize)) -> anyhow::Result<(Vec<f32>, u32)> {
        let Loaded::Tts(p, _) = self else { anyhow::bail!("модель не синтезирует речь") };
        let guard = p.lock().unwrap_or_else(|e| e.into_inner());
        let text = r.text.trim();
        anyhow::ensure!(!text.is_empty(), "нет текста");
        match &guard.engine {
            TtsEngine::Omni(p) => {
                let gen = synaptix_tts_omnivoice::OmniVoiceGenerationConfig {
                    num_step: r.steps.unwrap_or(32).clamp(1, 128),
                    guidance_scale: r.guidance.unwrap_or(2.0),
                    t_shift: r.t_shift.unwrap_or(0.1),
                    seed: Some(r.seed),
                    ..Default::default()
                };
                let language = r.language.as_deref().filter(|l| !l.trim().is_empty());
                let wav = match r.voices.first() {
                    // Образец — клон голоса; описание голоса при этом не действует.
                    Some(path) => {
                        let pr = p.create_voice_clone_prompt(path, r.ref_text.as_deref().unwrap_or("").trim()).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", path.display()))?;
                        p.synthesize(text, Some(&pr), language, None, r.speed.unwrap_or(1.0) as f64, None, &gen)
                    }
                    None => p.synthesize(text, None, language, r.instruct.as_deref().filter(|i| !i.trim().is_empty()), r.speed.unwrap_or(1.0) as f64, None, &gen),
                }
                .map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((wav, p.output_sample_rate() as u32))
            }
            TtsEngine::Vox(p) => {
                let opts = synaptix_tts_voxcpm::GenerateOptions {
                    cfg_value: r.guidance.unwrap_or(2.0),
                    n_timesteps: r.steps.unwrap_or(10).clamp(1, 200),
                    seed: r.seed,
                    max_len: r.max_len.unwrap_or(2000).max(16),
                    ..Default::default()
                };
                let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
                let prompt_text = r.prompt_text.as_deref().map(str::trim).filter(|t| !t.is_empty());
                let out = match (r.voices.first(), r.prompt_audio.as_ref(), prompt_text) {
                    (Some(rf), Some(pw), Some(pt)) => p.synthesize_combined(text, pt, &s(pw), &s(rf), &opts),
                    (Some(rf), _, _) => p.synthesize_with_reference(text, &s(rf), &opts),
                    (None, Some(pw), Some(pt)) => p.synthesize_continuation(text, pt, &s(pw), &opts),
                    (None, Some(_), None) => anyhow::bail!("для продолжения записи нужен её текст"),
                    _ => p.synthesize(text, &opts),
                }
                .map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((out.pcm, out.sample_rate as u32))
            }
            TtsEngine::Silero(p) => {
                anyhow::ensure!(r.voices.is_empty(), "Silero не клонирует голос по записи — выберите готовый голос модели");
                let v = silero_voice(p, r.instruct.as_deref(), None, r.language.as_deref(), text)?;
                let o = synaptix_tts_silero::Options { speaker: v, rate: r.speed.unwrap_or(1.0).clamp(0.3, 3.0), ..Default::default() };
                let pcm = p.synthesize(text, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((pcm, o.sample_rate))
            }
            TtsEngine::F5(p) => {
                let path = r.voices.first().ok_or_else(|| anyhow::anyhow!("F5-TTS говорит голосом образца: нужна запись голоса и её текст"))?;
                f5_check_lang(r.language.as_deref(), text)?;
                let voice = f5_voice(path, r.ref_text.as_deref().unwrap_or(""))?;
                let o = synaptix_tts_f5::Options {
                    nfe: r.steps.unwrap_or(32).clamp(2, 128),
                    cfg: r.guidance.unwrap_or(2.0),
                    speed: r.speed.unwrap_or(1.0).clamp(0.3, 3.0),
                    seed: r.seed,
                    ..Default::default()
                };
                let pcm = p.synthesize(&voice, text, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((pcm, p.sample_rate()))
            }
            TtsEngine::Leokani(p) => {
                anyhow::ensure!(r.voices.is_empty(), "Leokani не клонирует голос по записи — есть голоса dala и pono");
                leokani_check_lang(r.language.as_deref(), text)?;
                let v = leokani_voice(r.instruct.as_deref(), None)?;
                let pcm = p.synthesize(text, &v, r.speed.unwrap_or(1.0).clamp(0.25, 4.0)).map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((pcm, p.sample_rate()))
            }
            TtsEngine::Supertonic(p) => {
                anyhow::ensure!(r.voices.is_empty(), "Supertonic не клонирует голос по записи — выберите готовый голос F1…M5");
                let name = supertonic_voice(r.instruct.as_deref(), None)?;
                let voice = p.voice(&name).ok_or_else(|| anyhow::anyhow!("нет голоса {name}"))?.clone();
                let lang = supertonic_lang(r.language.as_deref(), text)?;
                let o = synaptix_tts_supertonic::Options { steps: r.steps.unwrap_or(8).clamp(1, 64), speed: 1.05 * r.speed.unwrap_or(1.0).clamp(0.25, 4.0), seed: r.seed, ..Default::default() };
                let pcm = p.synthesize(text, &lang, &voice, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((pcm, p.sample_rate()))
            }
            TtsEngine::SeedVc(_) | TtsEngine::SeedVcV1(_) => {
                // Исходная запись — prompt_audio, иначе текст запроса как путь.
                let source = r.prompt_audio.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| text.trim().to_string());
                let reference = r.voices.first().map(|p| p.to_string_lossy().to_string());
                let o = VcOpts { steps: r.steps, speed: r.speed, guidance: r.guidance, seed: r.seed, ..Default::default() };
                seedvc_convert(&guard.engine, &source, reference.as_deref(), &o, progress)
            }
            TtsEngine::Drama3(p) => {
                let paths: Vec<&Path> = r.voices.iter().map(|v| v.as_path()).collect();
                let refs = if paths.is_empty() { Vec::new() } else { drama3_voices(p, &paths, r.ref_text.as_deref().unwrap_or(""))? };
                let mut pcm = drama3_say(p, text, &refs, None, None, r.seed, progress)?;
                if let Some(s) = r.speed.filter(|s| (s - 1.0).abs() > 1e-3) {
                    pcm = synaptix::facade::tts::time_stretch(&pcm, synaptix_tts_drama3::SAMPLE_RATE, s);
                }
                Ok((pcm, synaptix_tts_drama3::SAMPLE_RATE))
            }
            TtsEngine::Audio8(p) => {
                let opts = synaptix_tts_audio8::GenerateOptions { seed: r.seed, max_frames: audio8_max_frames(text), ..p.default_options() };
                let voice = match r.voices.first() {
                    Some(path) => Some(audio8_voice(p, path, r.ref_text.as_deref().unwrap_or(""))?),
                    None => None,
                };
                let mut pcm = p.synthesize(text, voice.as_ref(), &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
                if let Some(s) = r.speed.filter(|s| (s - 1.0).abs() > 1e-3) {
                    pcm = synaptix::facade::tts::time_stretch(&pcm, p.sample_rate(), s);
                }
                Ok((pcm, p.sample_rate()))
            }
            TtsEngine::Vibe(p) => {
                use synaptix_tts_vibevoice::pipeline::VoiceSample;
                let cfg = synaptix_tts_vibevoice::GenerationConfig {
                    cfg_scale: r.guidance.unwrap_or(1.3),
                    ddpm_inference_steps: r.steps.unwrap_or(synaptix_tts_vibevoice::GenerationConfig::default().ddpm_inference_steps).clamp(1, 200),
                    max_length_times: r.max_length_times.unwrap_or(2.0),
                    seed: r.seed,
                    ..Default::default()
                };
                let script = synaptix_tts_vibevoice::processor::plain_text_to_script(text);
                let voices: Vec<VoiceSample> = r
                    .voices
                    .iter()
                    .map(|v| VoiceSample::from_path(v).map_err(|e| anyhow::anyhow!("образец голоса {}: {e}", v.display())))
                    .collect::<anyhow::Result<_>>()?;
                let out = p.synthesize_with(&script, &voices, &cfg, None, Some(progress)).map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok((out.audio, p.sample_rate()))
            }
        }
    }

    /// Число токенов каждого текста по токенизатору модели.
    pub fn tokenize(&self, texts: &[String]) -> anyhow::Result<Vec<usize>> {
        let Loaded::Llm(b) = self else { anyhow::bail!("модель не языковая") };
        texts.iter().map(|t| b.tok.encode(t).map(|ids| ids.len()).map_err(|e| anyhow::anyhow!("{e}"))).collect()
    }

    /// Раскладка экспертов и спекуляция загруженной языковой модели (без
    /// замка пайплайна — годится и во время генерации).
    pub fn llm_runtime(&self) -> Option<crate::LlmRuntime> {
        let Loaded::Llm(b) = self else { return None };
        let r = b.llm.runtime_info();
        Some(crate::LlmRuntime {
            speculation: r.speculation.map(str::to_string),
            speculation_greedy_only: r.speculation_greedy_only,
            drafted: r.drafted,
            accepted: r.accepted,
            experts: r.experts.map(|e| crate::ExpertPlacement {
                layers: e.layers,
                experts_per_layer: e.experts_per_layer,
                total: e.total,
                total_bytes: e.total_bytes,
                vram: e.vram,
                vram_bytes: e.vram_bytes,
                vram_capacity: e.vram_capacity,
                ram: e.ram,
                ram_bytes: e.ram_bytes,
                ram_target_bytes: e.ram_target_bytes,
                disk: e.disk,
                disk_bytes: e.disk_bytes,
                hits: e.hits,
                misses: e.misses,
            }),
            layers: r.layers.map(|(total, vram)| crate::LayerPlacement { total, vram, ram: total.saturating_sub(vram) }),
        })
    }

    /// Окно, зрение, пресеты сэмплинга и глубины размышлений.
    pub fn llm_info(&self) -> anyhow::Result<crate::LlmInfo> {
        let Loaded::Llm(b) = self else { anyhow::bail!("модель не языковая") };
        Ok(llm_info_at(&b.path, b.window, b.llm.supports_media()))
    }

    /// Диаризация: (сводка по говорящим, JSON отрезков).
    pub fn diarize(&self, pcm: &[f32], sr: u32, threshold: f32, overlap: bool) -> anyhow::Result<(String, String)> {
        let Loaded::Diarize(d) = self else { anyhow::bail!("модель не размечает говорящих") };
        let mut d = d.lock().unwrap_or_else(|e| e.into_inner());
        d.set_threshold(threshold);
        d.set_allow_overlap(overlap);
        let r = d.diarize_pcm(pcm, sr).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok((r.to_pretty(), r.to_json()))
    }

    /// Музыкальная модель для стадий графа: компоненты, устройство, квант.
    pub fn music_source(&self) -> anyhow::Result<(&MusicModel, DeviceKind, Option<String>)> {
        match self {
            Loaded::Music(m, dev, quant) => Ok((m, *dev, quant.clone())),
            _ => anyhow::bail!("это не музыкальная модель"),
        }
    }

    /// MiniMax-H3 для стадий графа: модель, энкодер, устройство, квант.
    pub fn h3_source(&self) -> anyhow::Result<(std::path::PathBuf, Option<std::path::PathBuf>, DeviceKind, Option<String>)> {
        match self {
            Loaded::Video(VideoModel::H3 { model, encoder }, dev, quant) => Ok((model.clone(), encoder.clone(), *dev, quant.clone())),
            _ => anyhow::bail!("это не MiniMax-H3"),
        }
    }

    /// Картинка: PNG-байты, ответ; `progress(шаг, всего) -> продолжать`.
    pub fn image(&self, req: &synaptix_gen::image::ImageRequest, progress: &mut dyn FnMut(usize, usize) -> bool) -> anyhow::Result<(Vec<u8>, synaptix_gen::image::ImageOutput)> {
        let Loaded::Image(path, dev, quant) = self else { anyhow::bail!("модель не рисует картинки") };
        let mut req = req.clone();
        if req.quant.is_none() {
            req.quant = quant.clone();
        }
        let req = &req;
        let out = synaptix_gen::image::generate(path, devices::device(*dev), req, progress).map_err(|e| anyhow::anyhow!("{e}"))?;
        let tmp = std::env::temp_dir().join(format!("synaptixd-image-{}-{}.png", std::process::id(), md5_like(&req.prompt)));
        synaptix_gen::image::save_png(&out.image, &tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
        let png = std::fs::read(&tmp)?;
        let _ = std::fs::remove_file(&tmp);
        Ok((png, out))
    }

    /// Видео: mp4-байты и описание.
    pub fn video(&self, req: &synaptix_gen::video::VideoRequest, cancel: &std::sync::atomic::AtomicBool, progress: &(dyn Fn(usize, usize) + Sync)) -> anyhow::Result<(Vec<u8>, synaptix_gen::video::VideoOutput)> {
        let Loaded::Video(m, dev, quant) = self else { anyhow::bail!("модель не создаёт видео") };
        let mut req = req.clone();
        if req.quant.is_none() {
            req.quant = quant.clone();
        }
        let req = &req;
        let tmp = std::env::temp_dir().join(format!("synaptixd-video-{}-{}.mp4", std::process::id(), md5_like(&req.prompt)));
        let out = match m {
            VideoModel::H3 { model, encoder } => synaptix_gen::video::h3(model, encoder.as_deref(), devices::device(*dev), req, &tmp, cancel, progress),
            VideoModel::Ltx(p) => synaptix_gen::video::ltx(p, devices::device(*dev), req, &tmp, cancel, progress),
        }
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mp4 = std::fs::read(&tmp)?;
        let _ = std::fs::remove_file(&tmp);
        Ok((mp4, out))
    }

    pub fn music(&self, req: &synaptix_gen::music::MusicRequest, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, progress: &mut dyn FnMut(usize, usize)) -> anyhow::Result<(Vec<u8>, synaptix_gen::music::MusicOutput)> {
        let Loaded::Music(m, dev, quant) = self else { anyhow::bail!("модель не создаёт музыку") };
        let mut req = req.clone();
        if req.quant.is_none() {
            req.quant = quant.clone();
        }
        if req.seconds == 0 && !req.lyrics.trim().is_empty() && matches!(m, MusicModel::Yue { .. } | MusicModel::Minimax3 { .. }) {
            req.seconds = 180;
        }
        let req = &req;
        let device = devices::device(*dev);
        let out = match m {
            MusicModel::Ace(p, _) => synaptix_gen::music::acestep(p, device, req, cancel),
            MusicModel::Yue { model, vae } => synaptix_gen::music::yue2(model, vae, device, req, cancel, progress),
            MusicModel::Minimax3 { model } => synaptix_gen::music::minimax3(model, device, req, cancel, progress),
            MusicModel::AceMusicFlash(pipe) => synaptix_gen::music::ace_music_flash_run(pipe, req, cancel, progress),
        }
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        let wav = synaptix_gen::music::wav_bytes(&out.samples, out.sample_rate, out.channels);
        Ok((wav, out))
    }

    /// Векторы текстов (нормированные, косинус = скалярное произведение).
    pub fn embed(&self, texts: &[String]) -> anyhow::Result<crate::Embeddings> {
        let Loaded::Embed(e) = self else { anyhow::bail!("модель не строит эмбеддинги") };
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let vectors = e.encode(&refs).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(crate::Embeddings { dim: e.dim(), vectors, max_tokens: e.max_tokens() })
    }

    /// Оценки пар (запрос, документ).
    pub fn rerank(&self, pairs: &[(String, String)]) -> anyhow::Result<crate::RerankScores> {
        let Loaded::Rerank(r) = self else { anyhow::bail!("модель не переранжирует") };
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(q, d)| (q.as_str(), d.as_str())).collect();
        let scores = r.score_pairs(&refs).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(crate::RerankScores { scores, max_tokens: r.max_tokens() })
    }

    /// `words` — слова с таймкодами: (verbatim, своя подсказка).
    pub fn transcribe(&self, pcm: &[f32], sample_rate: u32, language: Option<&str>, words: Option<(bool, Option<String>)>) -> anyhow::Result<crate::Transcript> {
        let Loaded::Asr(t) = self else { anyhow::bail!("модель не распознаёт речь") };
        let mut t = t.lock().unwrap_or_else(|e| e.into_inner());
        let Some((verbatim, prompt)) = words else {
            let text = t.transcribe_pcm_text(pcm, sample_rate, language).map_err(|e| anyhow::anyhow!("{e}"))?;
            return Ok(crate::Transcript { text: text.trim().to_string(), ..Default::default() });
        };
        let opts = synaptix::facade::asr::AsrWordsOptions { verbatim, initial_prompt: prompt.filter(|p| !p.trim().is_empty()), ..Default::default() };
        let r = t.transcribe_pcm_words(pcm, sample_rate, language, &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(crate::Transcript {
            text: r.text.trim().to_string(),
            segments: Vec::new(),
            words: r.words.into_iter().map(|w| crate::Word { text: w.text, start: w.start, end: w.end, conf: w.prob }).collect(),
            language: Some(r.language).filter(|l| !l.is_empty()),
        })
    }

    /// Привести адаптеры LoRA языковой модели к набору `want`: недостающие
    /// загрузить, силу выставить, остальные выключить. Ничего не меняется —
    /// модель не трогается (смена набора сбрасывает KV-кэш чатов).
    pub fn apply_loras(&self, want: &crate::server::lora::Resolved) -> anyhow::Result<()> {
        let Loaded::Llm(b) = self else {
            if want.is_empty() {
                return Ok(());
            }
            anyhow::bail!("адаптеры LoRA — только у языковых моделей");
        };
        let llm = &b.llm;
        let have = llm.loras();
        for (u, dir) in want {
            match have.iter().find(|l| l.name == u.name) {
                Some(l) if l.path == *dir => {}
                _ => {
                    llm.load_lora(&u.name, dir).map_err(|e| anyhow::anyhow!("LoRA «{}»: {e}", u.name))?;
                }
            }
            llm.set_lora_strength(&u.name, u.strength).map_err(|e| anyhow::anyhow!("{e}"))?;
            llm.set_lora_enabled(&u.name, true).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        let keep: Vec<&str> = want.iter().map(|(u, _)| u.name.as_str()).collect();
        let idle: Vec<_> = llm.loras().into_iter().filter(|l| !keep.contains(&l.name.as_str())).collect();
        for l in &idle {
            if l.enabled {
                llm.set_lora_enabled(&l.name, false).map_err(|e| anyhow::anyhow!("{e}"))?;
            }
        }
        // Выключенные держатся на карте для быстрого переключения, но не больше восьми.
        for l in idle.iter().skip(8) {
            let _ = llm.unload_lora(&l.name);
        }
        Ok(())
    }


    pub fn generate(&self, messages: &[crate::Message], params: &Params, tools: &[serde_json::Value], on_event: &dyn Fn(crate::Event), cancel: &std::sync::atomic::AtomicBool) -> anyhow::Result<crate::Generated> {
        use synaptix::facade::chat::{history_tokens, prompt_for_model, StreamParser};
        use synaptix::facade::llm::{GenerationOptions, LlmGeneration, Message};
        let Loaded::Llm(b) = self else { anyhow::bail!("модель не языковая") };
        let (llm, tok) = (&b.llm, &b.tok);
        let max_tokens = if params.bool("park").unwrap_or(false) { 1 } else { params.u32("max_tokens").unwrap_or(16384).max(1) as usize };
        // Без своей системной реплики — та, с которой модель обучена (WeMM-Video).
        // Пустой стартовый промпт — без системной реплики (Qwen3-Omni).
        let system = params
            .text("system_prompt")
            .map(str::to_string)
            .or_else(|| llm.default_system_prompt().map(str::to_string))
            .filter(|s| !s.trim().is_empty());
        let lead = system.filter(|_| !messages.iter().any(|m| m.role == "system")).map(Message::system);
        // Сообщений перед сообщениями клиента (своя системная реплика,
        // подсказка схемы JSON) — для границы головы `prefix_messages`.
        let mut lead_n = usize::from(lead.is_some());
        // Картинки и видео: эмбеддинги (из кэша или башней зрения), блоки — перед текстом.
        let mut cache = b.media.lock().unwrap_or_else(|e| e.into_inner());
        let parts: Vec<Vec<MediaPart>> = encode_media(b, &mut cache, messages, params);
        let mut order: Vec<String> = Vec::new();
        let with_media = |m: &crate::Message, parts: &[MediaPart], order: &mut Vec<String>| -> String {
            if parts.is_empty() {
                return m.content.clone();
            }
            // Клиент разметил места вложений (подписи у каждого файла): блок —
            // на место своего маркера, по порядку.
            if m.content.matches(crate::MEDIA_MARK).count() == parts.len() {
                let mut s = String::new();
                let mut block_nl = false;
                for (piece, p) in m.content.split(crate::MEDIA_MARK).zip(parts.iter().map(Some).chain(std::iter::once(None))) {
                    // Блок с переводом строки внутри (WeMM-Video) + `\n` клиента после маркера — один.
                    let piece = if block_nl { piece.strip_prefix('\n').unwrap_or(piece) } else { piece };
                    block_nl = false;
                    s.push_str(piece);
                    match p {
                        Some(MediaPart::Embed(key)) => {
                            let e = &cache.iter().find(|(k, _)| k == key).expect("эмбеддинг в кэше").1;
                            s.push_str(&e.prompt_block);
                            block_nl = e.prompt_block.ends_with('\n');
                            order.push(key.clone());
                        }
                        Some(MediaPart::Text(t)) => s.push_str(t),
                        None => {}
                    }
                }
                return s;
            }
            let mut s = String::new();
            for p in parts {
                match p {
                    MediaPart::Embed(key) => {
                        let e = &cache.iter().find(|(k, _)| k == key).expect("эмбеддинг в кэше").1;
                        s.push_str(&e.prompt_block);
                        // У WeMM-Video перевод строки уже в блоке, у AF-Next
                        // блок идёт вплотную к тексту.
                        if !e.prompt_block.ends_with('\n') && !llm.media_joins_text() {
                            s.push('\n');
                        }
                        order.push(key.clone());
                    }
                    MediaPart::Text(t) => {
                        s.push_str(t);
                        s.push('\n');
                    }
                }
            }
            // Модель только для звука (Qwen3-Omni Captioner): текст не идёт.
            if !(llm.audio_only_prompt() && parts.iter().any(|p| matches!(p, MediaPart::Embed(_)))) {
                s.push_str(&m.content);
            }
            s
        };
        let msgs: Vec<Message> = lead
            .into_iter()
            .chain(messages.iter().zip(parts.iter())
            .map(|(m, parts)| match m.role.as_str() {
                "system" => Message::system(m.content.clone()),
                "assistant" => Message::assistant_turn(
                    m.content.clone(),
                    m.reasoning.clone().filter(|r| !r.is_empty()),
                    m.tool_calls.iter().map(|c| (c.name.clone(), c.arguments.clone())).collect(),
                ),
                "tool" => match &m.name {
                    Some(n) => Message::tool_named(n.clone(), with_media(m, parts, &mut order)),
                    None => Message::tool(with_media(m, parts, &mut order)),
                },
                _ => Message::user(with_media(m, parts, &mut order)),
            }))
            .collect();
        let refs: Vec<&synaptix::facade::llm::MediaEmbedding> =
            order.iter().filter_map(|k| cache.iter().find(|(c, _)| c == k).map(|(_, e)| e)).collect();
        // Вывод по JSON-схеме (`json_schema`: схема строкой; "json" или "{}" —
        // любой JSON): маска токенов по грамматике, инструменты выключены,
        // схема — в системный промпт, чтобы модель знала, что писать.
        let schema = match params.text("json_schema") {
            None => None,
            Some("json") => Some(serde_json::Value::Null),
            Some(s) => Some(serde_json::from_str::<serde_json::Value>(s).map_err(|e| anyhow::anyhow!("json_schema: не JSON ({e})"))?),
        };
        let mut msgs = msgs;
        let tools: &[serde_json::Value] = if schema.is_some() { &[] } else { tools };
        if let Some(sch) = &schema {
            let hint = if sch.is_null() || sch.as_object().is_some_and(|o| o.is_empty()) {
                "Respond with a single valid JSON value only — no code fences, no text before or after it.".to_string()
            } else {
                format!("Respond with a single JSON value that conforms to this JSON Schema — no code fences, no text before or after it.\nJSON Schema:\n{sch}")
            };
            match msgs.iter_mut().find(|m| m.role == "system") {
                Some(m) => {
                    m.content.push_str("\n\n");
                    m.content.push_str(&hint);
                }
                None => {
                    msgs.insert(0, Message::system(hint));
                    lead_n += 1;
                }
            }
        }
        let thinking = params.bool("thinking").unwrap_or(false);
        let tools_opt = (!tools.is_empty()).then_some(tools);
        let prompt = tok.apply_chat_template_reasoning(&msgs, true, thinking, params.text("reasoning"), tools_opt).map_err(|e| anyhow::anyhow!("{e}"))?;
        let prompt = llm.finalize_prompt(prompt_for_model(tok, thinking, prompt));
        let parser = std::cell::RefCell::new(StreamParser::for_model(tok, thinking, &prompt));
        let reasoning = std::cell::RefCell::new(String::new());
        let ids = tok.encode(&prompt).map_err(|e| anyhow::anyhow!("{e}"))?;
        // Конец истории перед приглашением к ответу: точка возврата гибрида и
        // Qwen4Exp ставится сюда, а не на конец промпта — иначе ход, после
        // которого прерванный ответ в историю не попал, префиллит её всю.
        let history = history_tokens(tok, &msgs, thinking, params.text("reasoning"), tools_opt, &prompt, &ids);
        // Голова промпта (`prefix_messages`: первые N сообщений клиента —
        // системная подсказка роли, выжимка проекта): её KV паркуется под
        // ключом-хэшем токенов, точка возврата ставится на её конец, и
        // следующий ход с той же головой считает только свой хвост.
        let head = params.i64("prefix_messages").filter(|n| *n > 0).and_then(|n| {
            synaptix::facade::chat::head_tokens(tok, &msgs, lead_n + n as usize, thinking, params.text("reasoning"), tools_opt, &prompt, &ids)
        });
        // Общая голова проекта (`project_messages`: первые M < N сообщений —
        // то, что одинаково у всех ролей): с неё начинается сессия роли, чьей
        // головы ещё нет ни в RAM, ни на диске.
        let project = head.and_then(|h| {
            let m = params.i64("project_messages").filter(|m| *m > 0)?;
            synaptix::facade::chat::head_tokens(tok, &msgs, lead_n + m as usize, thinking, params.text("reasoning"), tools_opt, &prompt, &ids).filter(|p| *p < h)
        });
        if params.i64("prefix_messages").is_some_and(|n| n > 0) && head.is_none() {
            tracing::warn!("generate: голова prefix_messages={} не легла на токены промпта — ход без парковки головы", params.i64("prefix_messages").unwrap_or(0));
        }
        // «Только припарковать» (`park`): посчитать голову и ничего не
        // генерировать — ход на один токен, событий нет.
        let park_only = params.bool("park").unwrap_or(false);
        let quiet = |_: crate::Event| {};
        let on_event: &dyn Fn(crate::Event) = if park_only { &quiet } else { on_event };
        let window = params.u32("context").map(|v| v as usize).filter(|v| *v > 0).unwrap_or(b.window).clamp(2048, b.window);
        let room = window.saturating_sub(ids.len() + 16);
        if room < 64 {
            anyhow::bail!("промпт ({} токенов) не помещается в контекст {window} токенов — увеличьте размер контекста модели или сократите историю", ids.len());
        }
        let max_tokens = max_tokens.min(room);
        // Умолчания сэмплинга — из профиля самой модели (под режим thinking/instruct),
        // без жёсткого переопределения на 0.7/0.95/20.
        let profile = synaptix::facade::sampling::sampling_profile(&b.path);
        let preset = profile
            .presets
            .iter()
            .find(|p| p.thinking == Some(thinking))
            .or_else(|| profile.presets.first());
        let opts = GenerationOptions {
            max_new_tokens: max_tokens,
            max_seq_len: ids.len() + max_tokens + 16,
            temperature: params.f32("temperature").unwrap_or_else(|| preset.map_or(0.7, |p| p.temperature)),
            top_k: params.u32("top_k").map(|v| v as usize).unwrap_or_else(|| preset.map_or(20, |p| p.top_k)),
            top_p: params.f32("top_p").unwrap_or_else(|| preset.map_or(0.95, |p| p.top_p)),
            min_p: params.f32("min_p").unwrap_or_else(|| preset.map_or(0.0, |p| p.min_p)),
            seed: match params.i64("seed") {
                Some(s) if s >= 0 => s as u64,
                _ => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1,
            },
            repeat_penalty: params.f32("repeat_penalty").unwrap_or_else(|| preset.map_or(1.0, |p| p.repetition_penalty)),
            repeat_last_n: params.u32("repeat_last_n").map(|v| v as usize).unwrap_or(64),
            presence_penalty: params.f32("presence_penalty").unwrap_or_else(|| preset.map_or(0.0, |p| p.presence_penalty)),
            frequency_penalty: params.f32("frequency_penalty").unwrap_or(0.0),
        };
        let prof = std::env::var_os("SYNAPTIX_LLM_PROF").is_some();
        synaptix_llm_common::model::set_prefill_prof(prof);
        // Глубина черновиков MTP (0 — умолчание модели); у моделей без MTP
        // вызов ничего не делает.
        llm.set_mtp_depth(params.u32("mtp_depth").map(|v| v as usize).unwrap_or(0));
        let mut gen = LlmGeneration::new(llm, opts);
        gen.set_stop_tokens(tok.eos_ids().to_vec());
        let uncensored = params.f32("uncensored").unwrap_or_else(|| if params.bool("uncensored").unwrap_or(false) { 1.0 } else { 0.0 });
        if uncensored > 0.0 {
            gen.set_uncensored(uncensored);
        }
        // Бюджет размышлений: не закрытые к нему размышления фасад закрывает
        // сам, остаток предела достаётся ответу (иначе думающая модель
        // тратила на них весь ход и не доходила ни до ответа, ни до вызова).
        if thinking {
            let explicit = params.i64("thinking_budget").unwrap_or(0);
            let reasoning = params.text("reasoning").or_else(|| profile.reasoning.as_ref().map(|r| r.default.as_str()));
            gen.set_thinking(synaptix::facade::params::thinking_budget(explicit, reasoning, max_tokens));
        }
        if let Some(sch) = &schema {
            let t0 = std::time::Instant::now();
            let trigger = parser.borrow().grammar_trigger(thinking);
            gen.set_constraint(tok.json_constraint(sch, trigger).map_err(|e| anyhow::anyhow!("{e}"))?);
            tracing::info!("generate: вывод по JSON-схеме (грамматика за {:.0} мс)", t0.elapsed().as_secs_f64() * 1e3);
        }
        // Стоп-строки клиента: через U+001F.
        for stop in params.text("stop").unwrap_or("").split('\u{1f}') {
            gen.add_stop_sequence(stop);
        }
        let stopped = || cancel.load(std::sync::atomic::Ordering::SeqCst);
        gen.set_interrupt(stopped);
        let first = std::cell::Cell::new(None::<std::time::Instant>);
        let mut text = String::new();
        let mut tokens = 0usize;
        let on_piece = |id: u32, piece: &str| {
            tokens += 1;
            if first.get().is_none() {
                first.set(Some(std::time::Instant::now()));
            }
            let (body, think, tool) = parser.borrow_mut().feed(id, piece);
            if !body.is_empty() {
                text.push_str(&body);
                on_event(crate::Event::Token { text: body });
            }
            if !think.is_empty() {
                reasoning.borrow_mut().push_str(&think);
                on_event(crate::Event::Thinking { text: think });
            }
            if !tool.is_empty() {
                on_event(crate::Event::ToolText { text: tool });
            }
            // Между токенами — пропустить вперёд ждущие карту ASR/TTS
            // (а фоновой генерации — и обычные запросы).
            crate::server::devices::yield_point();
            !parser.borrow().tool_call_ready() && !stopped()
        };
        let need = ids.len() + max_tokens + 16;
        let key = match head {
            Some(h) => prefix_key(&ids[..h]),
            None => params.text("session").unwrap_or("").to_string(),
        };
        // Сессия ключа: остальные — в RAM (на устройстве одна), своя —
        // обратно на устройство; короткая — заново.
        let mut entry = {
            let mut all = b.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let mine = all.iter().position(|e| e.key == key).map(|i| all.remove(i));
            let mut parked_any = false;
            for e in all.iter_mut().filter(|e| !e.parked) {
                match e.park() {
                    Ok(()) => parked_any = true,
                    Err(err) => tracing::warn!("generate: сессия «{}» не уехала в RAM ({err})", e.key),
                }
            }
            all.retain(|e| e.parked);
            if parked_any {
                crate::server::manager::release_vram(None);
            }
            mine
        };
        // Головы нет в RAM — с диска: сперва голова роли, иначе голова проекта.
        // Нет и её — ход считает всё, а точку возврата ставит на конец головы
        // проекта, чтобы после хода отдать её другим ролям.
        let mut export_project = false;
        if let (None, Some(h)) = (entry.as_ref(), head) {
            let fp = crate::server::kvdisk::model_fingerprint(&b.path);
            let root = crate::server::kvdisk::root();
            let want = need.div_ceil(SESSION_STEP).saturating_mul(SESSION_STEP).clamp(need, window);
            let found = std::iter::once(h).chain(project).find_map(|at| {
                let k = prefix_key(&ids[..at]);
                let t0 = std::time::Instant::now();
                let head = crate::server::kvdisk::load(&root, &fp, &k, &ids[..at])?;
                match llm.import_kv_head(&head, want) {
                    Ok(Some(kv)) => {
                        tracing::info!("generate: голова «{k}» ({at} токенов) поднята с диска за {:.2} с", t0.elapsed().as_secs_f32());
                        Some(kv)
                    }
                    Ok(None) => None,
                    Err(err) => {
                        tracing::warn!("generate: голова «{k}» с диска не легла в модель ({err}) — удалена");
                        crate::server::kvdisk::forget(&root, &fp, &k);
                        None
                    }
                }
            });
            match found {
                Some(kv) => {
                    let app = crate::server::activity::current().map(|l| l.app().clone()).unwrap_or_default();
                    entry = Some(KvEntry { key: key.clone(), kv, parked: false, parked_bytes: 0, app });
                }
                None => export_project = project.is_some(),
            }
        }
        if let Some(e) = entry.as_mut().filter(|e| e.parked) {
            match e.kv.unpark_to(llm.device().clone()) {
                Ok(_) => e.parked = false,
                Err(err) => {
                    tracing::warn!("generate: сессия «{key}» не вернулась на устройство ({err}) — заново");
                    entry = None;
                }
            }
        }
        // Сессия намного больше хода, а из её кэша почти ничего не годится
        // (другой разговор под тем же ключом): держать её буфер — значит
        // гнать веса на хост ради пустого места (после хода на 128К короткий
        // ход шёл 3.5 ток/с вместо 31). Пересоздаём по размеру хода.
        if let Some(e) = entry.as_ref() {
            let want = need.div_ceil(SESSION_STEP).saturating_mul(SESSION_STEP).clamp(need, window);
            if e.kv.ctx_tokens() > want && e.kv.reusable(&ids) * 2 < ids.len() {
                tracing::info!("generate: кэш «{key}» на {} токенов почти не подходит к ходу — заново на {want}", e.kv.ctx_tokens());
                entry = None;
                crate::server::manager::release_vram(None);
            }
        }
        // Ход длиннее, чем рассчитана сессия, — доращиваем её, посчитанный
        // префикс остаётся; не вышло — заводим новую.
        if let Some(e) = entry.as_mut().filter(|e| e.kv.ctx_tokens() < need) {
            let want = need.div_ceil(SESSION_STEP).saturating_mul(SESSION_STEP).clamp(need, window);
            match llm.grow_kv_session(&mut e.kv, want, max_tokens) {
                Ok(()) => tracing::info!("generate: кэш контекста «{key}» дорос до {want} токенов (предел {window})"),
                Err(err) => {
                    tracing::warn!("generate: кэш «{key}» не дорос до {want} токенов ({err}) — заново");
                    entry = None;
                    crate::server::manager::release_vram(None);
                }
            }
        }
        if entry.as_ref().is_none_or(|e| e.kv.ctx_tokens() < need) {
            entry = None;
            let want = need.div_ceil(SESSION_STEP).saturating_mul(SESSION_STEP).clamp(need, window);
            match llm.new_kv_session(want, max_tokens) {
                Ok(Some(kv)) => {
                    tracing::info!("generate: кэш контекста «{key}» на {want} токенов (предел {window})");
                    let app = crate::server::activity::current().map(|l| l.app().clone()).unwrap_or_default();
                    entry = Some(KvEntry { key: key.clone(), kv, parked: false, parked_bytes: 0, app });
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("generate: кэш на {want} токенов не создан ({e}) — без кэша"),
            }
        }
        // Метрикам — сессия хода, пока она вне `sessions`: ёмкость и память
        // известны сразу, токены — по промпту.
        *b.kv_active.lock().unwrap_or_else(|e| e.into_inner()) = entry.as_ref().map(|e| {
            (e.key.clone(), e.app.clone(), ids.len() as u32, e.kv.ctx_tokens() as u32, e.kv.device_bytes() as u64, false)
        });
        // Снимается и при ошибке хода.
        let _active = ActiveKv(&b.kv_active);
        let t0 = std::time::Instant::now();
        if let Some(e) = entry.as_mut() {
            e.kv.set_resume_at(if export_project { project } else { head.or(history) });
        }
        let reused = match entry.as_mut().map(|e| &mut e.kv) {
            Some(s) if refs.is_empty() => gen.generate_streaming_cached(s, &ids, tok, on_piece).map_err(|e| anyhow::anyhow!("{e}"))?,
            Some(s) if llm.kv_session_media_ok() => gen.generate_streaming_cached_media(s, &ids, tok, &refs, on_piece).map_err(|e| anyhow::anyhow!("{e}"))?,
            _ if !refs.is_empty() => {
                gen.generate_streaming_media(&ids, tok, &refs, on_piece).map_err(|e| anyhow::anyhow!("{e}"))?;
                0
            }
            _ => {
                gen.generate_streaming(&ids, tok, on_piece).map_err(|e| anyhow::anyhow!("{e}"))?;
                0
            }
        };
        if let Some(e) = entry {
            // Голова проекта посчитана этим ходом — копию на диск для других ролей.
            if export_project {
                spill_head(&e, &b.path);
            }
            let mut all = b.sessions.lock().unwrap_or_else(|e| e.into_inner());
            all.push(e);
            trim_sessions(&mut all, &b.path);
        }
        let done = std::time::Instant::now();
        let prefill_ms = first.get().unwrap_or(done).duration_since(t0).as_millis() as u64;
        let decode_ms = done.duration_since(first.get().unwrap_or(done)).as_millis() as u64;
        tracing::info!("generate: промпт {} токенов (из кэша {reused}), ответ {tokens} за {:.1} с", ids.len(), t0.elapsed().as_secs_f32());
        if prof {
            eprintln!("{}", synaptix_llm_common::model::prefill_prof_report_and_clear());
        }
        let mut parser = parser.into_inner();
        let tail = parser.take_tail();
        if !tail.is_empty() {
            text.push_str(&tail);
            on_event(crate::Event::Token { text: tail });
        }
        let tool_calls: Vec<crate::ToolCall> =
            parser.finish().into_iter().map(|c| crate::ToolCall { name: c.name, arguments: c.arguments_json }).collect();
        let fin = gen.finish();
        // Остановил сам ход (on_piece вернул false): на готовом вызове
        // инструмента или по отмене.
        let finish_reason = match fin.reason {
            _ if park_only => "parked",
            synaptix::facade::llm::FinishReason::Callback if !tool_calls.is_empty() => "tool_call",
            synaptix::facade::llm::FinishReason::Callback if stopped() => "cancel",
            r => r.as_str(),
        };
        if fin.reason == synaptix::facade::llm::FinishReason::Length {
            tracing::warn!(
                "generate: ход оборван на пределе ({} токенов, размышлений {}{})",
                fin.tokens,
                fin.thinking_tokens,
                if fin.thinking_open { ", модель не вышла из размышлений" } else { "" }
            );
        }
        if park_only {
            text.clear();
        }
        Ok(crate::Generated {
            text,
            tokens,
            thinking: reasoning.into_inner(),
            tool_calls,
            prompt_tokens: ids.len(),
            context: window,
            cached_tokens: reused,
            prefill_ms,
            decode_ms,
            finish_reason: finish_reason.to_string(),
            thinking_open: fin.thinking_open,
            thinking_forced: fin.thinking_forced,
        })
    }

    /// `fresh` — проверка настроек: голос прошлых озвучек не берётся и не
    /// запоминается. Возвращает и зерно (у движков, которые его используют).
    pub fn speak(&self, text: &str, params: &Params, fresh: bool) -> anyhow::Result<(Vec<f32>, u32, Option<u64>)> {
        let language = params.text("language");
        let Loaded::Tts(p, dev) = self else { anyhow::bail!("модель не синтезирует речь") };
        // Персонаж: описание голоса под движок и закреплённое зерно (своё
        // описание и зерно запроса главнее).
        let preset = params.text("speaker").and_then(synaptix::facade::tts::speaker);
        if params.text("speaker").is_some() && preset.is_none() {
            anyhow::bail!("неизвестный голос «{}»; есть: {}", params.text("speaker").unwrap_or(""), crate::SPEAKERS.join(", "));
        }
        let is_vox = matches!(&p.lock().unwrap_or_else(|e| e.into_inner()).engine, TtsEngine::Vox(_));
        let preset_voice = preset.map(|(omni, vox, _)| if is_vox { vox } else { omni });
        let is_st = matches!(&p.lock().unwrap_or_else(|e| e.into_inner()).engine, TtsEngine::Supertonic(_));
        let is_st = is_st || matches!(&p.lock().unwrap_or_else(|e| e.into_inner()).engine, TtsEngine::Leokani(_) | TtsEngine::Silero(_));
        let instruct = if is_st { params.text("voice") } else { params.text("voice").or(preset_voice) };
        let (speed, steps) = (params.f32("speed"), params.u32("steps").map(|s| s as usize));
        let stretch = speed.filter(|s| (s - 1.0).abs() > 1e-3);
        let mut guard = p.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        let speed = speed.unwrap_or(1.0) as f64;
        let guidance = params.f32("guidance");
        // Зерно: заданное — повторяемый результат; иначе случайное (с одним и
        // тем же зерном отдельные сочетания текста и образца дают брак).
        // Случайное — в пределах поля «Зерно», чтобы его можно было закрепить.
        let pinned = params.i64("seed").filter(|s| *s >= 0).map(|s| s as u64).or(preset.map(|p| p.2));
        let seed = pinned.unwrap_or_else(|| {
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1);
            ((n ^ (n >> 32)) as u32 | 1) as u64
        });
        // Повтор фразы (проверка службы забраковала прошлую): другое зерно
        // только у самой фразы — опорный голос тот же.
        let phrase_seed = seed.wrapping_add(params.i64("retry").unwrap_or(0).max(0) as u64 * 7919);
        let ref_audio = params.text("ref_audio").map(str::trim).filter(|s| !s.is_empty());
        let ref_text = params.text("ref_text").unwrap_or("").trim().to_string();
        // Голос для продолжения: фразы одной озвучки и все ответы — одним
        // голосом. Его выбирает опорная фраза ([`anchor_text`]) по описанию и
        // зерну, дальше он держится по уже сказанному: у OmniVoice — референс
        // в кодах, у VibeVoice и VoxCPM — PCM как образец. Другое закреплённое
        // зерно — другой голос, поэтому оно тоже в ключе.
        let key = format!("{}\x1f{}\x1f{}", language.unwrap_or(""), instruct.unwrap_or(""), pinned.map(|s| s.to_string()).unwrap_or_default());
        let akey = anchor_key(&key, seed);
        // Язык опоры — заданный, иначе по письму текста: английский текст,
        // клонированный с русской опоры, сдвигал голос и выговор.
        let anchor = anchor_text(language.or_else(|| Some(text_language(text))));
        match &st.engine {
            TtsEngine::Omni(p) => {
                let default_steps = if *dev == DeviceKind::Npu { 16 } else { 32 };
                let gen = synaptix_tts_omnivoice::OmniVoiceGenerationConfig {
                    num_step: steps.unwrap_or(default_steps).clamp(4, 64),
                    guidance_scale: guidance.unwrap_or(2.0),
                    position_temperature: params.f32("position_temperature").unwrap_or(5.0),
                    class_temperature: params.f32("class_temperature").unwrap_or(0.0),
                    seed: Some(seed),
                    ..Default::default()
                };
                let wav = if let Some(path) = ref_audio {
                    // Образец пользователя: клон голоса с записи.
                    let rkey = format!("{path}\x1f{ref_text}");
                    if !st.refs.contains_key(&rkey) {
                        let pr = p.create_voice_clone_prompt(path, &ref_text).map_err(|e| anyhow::anyhow!("образец голоса {path}: {e}"))?;
                        st.refs.insert(rkey.clone(), Voice::Omni(pr));
                    }
                    let prompt = match st.refs.get(&rkey) {
                        Some(Voice::Omni(pr)) => Some(pr),
                        _ => None,
                    };
                    p.synthesize(text, prompt, language, None, speed, None, &gen).map_err(|e| anyhow::anyhow!("{e}"))?
                } else {
                    let mut voice = match st.voices.remove(&key) {
                        Some(Voice::Omni(v)) if !fresh => Some(v),
                        Some(v) => {
                            st.voices.insert(key.clone(), v);
                            None
                        }
                        None => None,
                    };
                    if voice.is_none() {
                        // Голос выбирает опорная запись зерном (скорость — обычная,
                        // чтобы голос не зависел от неё), текст продолжает её.
                        voice = Some(match st.anchors.get(&akey) {
                            Some(Voice::Omni(a)) => a.clone(),
                            _ => {
                                // Одна неудачная опора портит все фразы голоса:
                                // её высота должна совпасть с описанием (пол,
                                // возраст), иначе — другое зерно (до 4 раз,
                                // берётся ближайшая).
                                let range = instruct.and_then(expected_pitch);
                                let mut best: Option<(f32, synaptix_tts_omnivoice::VoiceClonePrompt)> = None;
                                for attempt in 0..4u64 {
                                    let gen = synaptix_tts_omnivoice::OmniVoiceGenerationConfig { seed: Some(seed.wrapping_add(attempt * 7919)), ..gen.clone() };
                                    let mut a = None;
                                    let mut pcm = Vec::new();
                                    for s in anchor {
                                        pcm.extend(p.synthesize_continuing(s, &mut a, language, instruct, 1.0, &gen, f32::MAX).map_err(|e| anyhow::anyhow!("{e}"))?);
                                    }
                                    let a = a.ok_or_else(|| anyhow::anyhow!("опорная фраза не озвучена"))?;
                                    let miss = match range {
                                        Some((lo, hi)) => {
                                            let f0 = crate::server::voices::median_f0(&pcm, p.output_sample_rate() as u32);
                                            if f0 < lo { lo - f0 } else if f0 > hi { f0 - hi } else { 0.0 }
                                        }
                                        None => 0.0,
                                    };
                                    if miss > 0.0 {
                                        tracing::warn!("omnivoice: опора не по описанию «{}» ({miss:.0} Гц мимо), попытка {}/4", instruct.unwrap_or(""), attempt + 1);
                                    }
                                    if best.as_ref().is_none_or(|b| miss < b.0) {
                                        best = Some((miss, a));
                                    }
                                    if miss == 0.0 {
                                        break;
                                    }
                                }
                                let a = best.expect("хотя бы одна попытка").1;
                                remember_anchor(&mut st.anchors, akey, Voice::Omni(a.clone()));
                                a
                            }
                        });
                    }
                    // Образец — только опорная запись (0 с дорастания).
                    let gen = synaptix_tts_omnivoice::OmniVoiceGenerationConfig { seed: Some(phrase_seed), ..gen.clone() };
                    let r = p.synthesize_continuing(text, &mut voice, language, instruct, speed, &gen, 0.0);
                    if let Some(v) = voice.filter(|_| !fresh) {
                        st.voices.insert(key, Voice::Omni(v));
                    }
                    r.map_err(|e| anyhow::anyhow!("{e}"))?
                };
                Ok((wav, p.output_sample_rate() as u32, Some(seed)))
            }
            TtsEngine::Silero(p) => {
                // Готовые голоса, детерминированно; темп — родной (длительности делятся на него).
                anyhow::ensure!(ref_audio.is_none(), "Silero не клонирует голос по записи — выберите готовый голос модели");
                let v = silero_voice(p, params.text("voice"), params.text("speaker"), language, text)?;
                let o = synaptix_tts_silero::Options {
                    speaker: v.clone(),
                    rate: (speed as f32).clamp(0.3, 3.0),
                    pitch: params.f32("pitch").unwrap_or(1.0).clamp(0.0, 2.0),
                    accents: params.bool("accents").unwrap_or(true),
                    english: params.bool("english"),
                    ..Default::default()
                };
                let pcm = p.synthesize(text, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                let t = p.last_timings();
                tracing::info!("silero: голос {v}, звук {:.1} с за {:.3} с (фронтенд {:.3} с, кусков {})", t.audio_s, t.frontend_s + t.net_s, t.frontend_s, t.chunks);
                Ok((pcm, o.sample_rate, None))
            }
            TtsEngine::F5(p) => {
                // Голос — всегда клон: образец пользователя или опорный клип
                // персонажа (служба подставляет его вместе с текстом).
                let path = ref_audio.ok_or_else(|| anyhow::anyhow!("F5-TTS говорит голосом образца: нужны ref_audio и ref_text (или персонаж speaker)"))?;
                f5_check_lang(language, text)?;
                let rkey = format!("{path}\x1f{ref_text}");
                if !st.refs.contains_key(&rkey) {
                    let v = f5_voice(Path::new(path), &ref_text)?;
                    st.refs.insert(rkey.clone(), Voice::F5(v));
                }
                let Some(Voice::F5(voice)) = st.refs.get(&rkey) else { anyhow::bail!("образец голоса не подготовлен") };
                let o = synaptix_tts_f5::Options {
                    nfe: steps.unwrap_or(32).clamp(2, 128),
                    cfg: guidance.unwrap_or(2.0),
                    speed: (speed as f32).clamp(0.3, 3.0),
                    seed: phrase_seed,
                    ..Default::default()
                };
                let pcm = p.synthesize(voice, text, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                let t = p.last_timings();
                tracing::info!("f5: звук {:.1} с за {:.2} с (DiT {:.2} с, вокодер {:.2} с, кусков {})", t.audio_s, t.dit_s + t.vocoder_s, t.dit_s, t.vocoder_s, t.chunks);
                Ok((pcm, p.sample_rate(), Some(seed)))
            }
            TtsEngine::Leokani(p) => {
                // Два готовых голоса, детерминированно (зерно не нужно); темп — родной.
                anyhow::ensure!(ref_audio.is_none(), "Leokani не клонирует голос по записи — есть голоса dala и pono");
                leokani_check_lang(language, text)?;
                let v = leokani_voice(params.text("voice"), params.text("speaker"))?;
                let pcm = p.synthesize(text, &v, speed as f32).map_err(|e| anyhow::anyhow!("{e}"))?;
                let t = p.last_timings();
                tracing::info!("leokani: голос {v}, звук {:.1} с за {:.3} с (G2P {:.3} с, кусков {})", t.audio_s, t.g2p_s + t.model_s, t.g2p_s, t.chunks);
                Ok((pcm, p.sample_rate(), None))
            }
            TtsEngine::Supertonic(p) => {
                // Готовые голоса: тембр задаёт стиль, зерно — только шум потока;
                // темп — родной (длительность делится на него), без растяжения.
                anyhow::ensure!(ref_audio.is_none(), "Supertonic не клонирует голос по записи — выберите готовый голос F1…M5");
                let name = supertonic_voice(params.text("voice"), params.text("speaker"))?;
                let voice = p.voice(&name).ok_or_else(|| anyhow::anyhow!("нет голоса {name}"))?.clone();
                let lang = supertonic_lang(language, text)?;
                let o = synaptix_tts_supertonic::Options { steps: steps.unwrap_or(8).clamp(1, 64), speed: 1.05 * speed as f32, seed: phrase_seed, ..Default::default() };
                let pcm = p.synthesize(text, &lang, &voice, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                let t = p.last_timings();
                tracing::info!("supertonic: голос {name}, {lang}, звук {:.1} с за {:.2} с (поток {:.2} с, кусков {})", t.audio_s, t.dp_te_s + t.flow_s + t.vocoder_s, t.flow_s, t.chunks);
                Ok((pcm, p.sample_rate(), Some(seed)))
            }
            TtsEngine::SeedVc(_) | TtsEngine::SeedVcV1(_) => {
                // Вход — запись: параметр source_audio, иначе текст запроса как путь.
                let source = params.text("source_audio").map(str::trim).filter(|s| !s.is_empty()).unwrap_or_else(|| text.trim()).to_string();
                anyhow::ensure!(Path::new(&source).is_file(), "Seed-VC переозвучивает готовую запись: укажите её путь в source_audio (текст он не читает)");
                let o = VcOpts {
                    steps,
                    speed: stretch,
                    convert_style: params.bool("convert_style").unwrap_or(false),
                    similarity: params.f32("similarity"),
                    intelligibility: params.f32("intelligibility"),
                    guidance,
                    seed: phrase_seed,
                };
                let (pcm, sr) = seedvc_convert(&st.engine, &source, ref_audio, &o, &mut |_, _| {})?;
                Ok((pcm, sr, Some(seed)))
            }
            TtsEngine::Drama3(p) => {
                let sr = synaptix_tts_drama3::SAMPLE_RATE;
                // Образцы: несколько путей — по строке (говорящие 0, 1, …).
                let mut remember = None;
                let refs: Vec<synaptix_tts_drama3::Reference> = match ref_audio {
                    Some(paths) => {
                        let rkey = format!("{paths}\x1f{ref_text}");
                        if !st.refs.contains_key(&rkey) {
                            let list: Vec<&Path> = paths.lines().map(str::trim).filter(|l| !l.is_empty()).map(Path::new).collect();
                            let v = drama3_voices(p, &list, &ref_text)?;
                            st.refs.insert(rkey.clone(), Voice::Drama3(v));
                        }
                        match st.refs.get(&rkey) {
                            Some(Voice::Drama3(v)) => v.clone(),
                            _ => anyhow::bail!("образец голоса не подготовлен"),
                        }
                    }
                    // Без образца: голос разговора — первая сказанная фраза.
                    None => match st.voices.get(&key).filter(|_| !fresh) {
                        Some(Voice::Drama3(v)) => v.clone(),
                        _ => {
                            remember = Some(());
                            Vec::new()
                        }
                    },
                };
                let pcm = drama3_say(p, text, &refs, params.f32("temperature"), params.f32("top_p"), phrase_seed, &mut |_, _| {})?;
                if remember.is_some() && !fresh && pcm.len() <= 20 * sr as usize && !text.contains("<|speaker:") {
                    if let Ok(codes) = p.encode_reference(&pcm) {
                        st.voices.insert(key, Voice::Drama3(vec![synaptix_tts_drama3::Reference { transcript: text.to_string(), codes }]));
                    }
                }
                let pcm = match stretch {
                    Some(r) => synaptix::facade::tts::time_stretch(&pcm, sr, r),
                    None => pcm,
                };
                Ok((pcm, sr, Some(seed)))
            }
            TtsEngine::Audio8(p) => {
                let sr = p.sample_rate();
                let mut opts = p.default_options();
                if let Some(t) = params.f32("temperature") {
                    opts.temperature = t.clamp(0.05, 2.0);
                }
                if let Some(t) = params.f32("top_p") {
                    opts.top_p = t.clamp(0.05, 1.0);
                }
                if let Some(k) = params.i64("top_k") {
                    opts.top_k = k.clamp(1, 4096) as usize;
                }
                // Голос: образец пользователя (нужен его текст) — клон; иначе
                // запомненный голос ключа, иначе опорная фраза зерна (её коды —
                // образец для всех фраз голоса).
                let mut remember = None;
                let voice = if let Some(path) = ref_audio {
                    let rkey = format!("{path}\x1f{ref_text}");
                    if !st.refs.contains_key(&rkey) {
                        let v = audio8_voice(p, Path::new(path), &ref_text)?;
                        st.refs.insert(rkey.clone(), Voice::Audio8(v));
                    }
                    match st.refs.get(&rkey) {
                        Some(Voice::Audio8(v)) => v.clone(),
                        _ => anyhow::bail!("образец голоса не закодирован"),
                    }
                } else {
                    let known = match st.voices.get(&key).filter(|_| !fresh) {
                        Some(Voice::Audio8(v)) => Some(v.clone()),
                        _ => None,
                    };
                    let v = match known {
                        Some(v) => v,
                        None => match st.anchors.get(&akey) {
                            Some(Voice::Audio8(a)) => a.clone(),
                            _ => {
                                // Опора задаёт голос всем фразам: без обрыва по EOS
                                // или с убеганием по длине — другое зерно (до 4 раз).
                                let atext = anchor.join(" ");
                                let limit = audio8_limit(&atext);
                                let mut best: Option<(f32, synaptix_tts_audio8::VoicePrompt)> = None;
                                for attempt in 0..4u64 {
                                    let o = synaptix_tts_audio8::GenerateOptions { seed: seed.wrapping_add(attempt * 7919), max_frames: audio8_max_frames(&atext), ..opts.clone() };
                                    let codes = p.generate_codes(&atext, None, &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                                    let t = p.last_timings();
                                    let dur = t.frames as f32 * synaptix_tts_audio8::FRAME_SAMPLES as f32 / sr as f32;
                                    let miss = if t.finished && dur <= limit { 0.0 } else { dur + 100.0 * (!t.finished) as u8 as f32 };
                                    if miss > 0.0 {
                                        tracing::warn!("audio8: опора — брак ({dur:.1} с при пределе {limit:.1} с), попытка {}/4", attempt + 1);
                                    }
                                    if best.as_ref().is_none_or(|b| miss < b.0) {
                                        best = Some((miss, synaptix_tts_audio8::VoicePrompt { codes, text: atext.clone() }));
                                    }
                                    if miss == 0.0 {
                                        break;
                                    }
                                }
                                let a = best.expect("хотя бы одна попытка").1;
                                remember_anchor(&mut st.anchors, akey, Voice::Audio8(a.clone()));
                                a
                            }
                        },
                    };
                    remember = Some(v.clone());
                    v
                };
                // Защита от убегания: длиннее нормы по тексту или без EOS —
                // заново другим зерном, до трёх раз, иначе самый короткий.
                let limit = audio8_limit(text);
                let mut out: Option<Vec<f32>> = None;
                for attempt in 0..3u64 {
                    let o = synaptix_tts_audio8::GenerateOptions { seed: phrase_seed.wrapping_add(attempt * 0x9E37_79B9), max_frames: audio8_max_frames(text), ..opts.clone() };
                    let pcm = p.synthesize(text, Some(&voice), &o).map_err(|e| anyhow::anyhow!("{e}"))?;
                    let t = p.last_timings();
                    let dur = pcm.len() as f32 / sr as f32;
                    let ok = t.finished && dur <= limit;
                    tracing::info!("audio8: {} кадров за {:.2} с ({:.0} кадр/с), звук {dur:.1} с, кодек {:.2} с", t.frames, t.decode_s, t.frames as f64 / t.decode_s.max(1e-9), t.codec_s);
                    if !ok {
                        tracing::warn!("audio8: брак ({dur:.1} с при пределе {limit:.1} с, EOS {}), попытка {}/3", t.finished, attempt + 1);
                    }
                    let better = out.as_ref().is_none_or(|b| pcm.len() < b.len());
                    if ok {
                        out = Some(pcm);
                        break;
                    }
                    if better {
                        out = Some(pcm);
                    }
                }
                let pcm = out.expect("хотя бы одна попытка");
                if let Some(v) = remember.filter(|_| !fresh) {
                    st.voices.insert(key, Voice::Audio8(v));
                }
                let pcm = match stretch {
                    Some(r) => synaptix::facade::tts::time_stretch(&pcm, sr, r),
                    None => pcm,
                };
                Ok((pcm, sr, Some(seed)))
            }
            TtsEngine::Vibe(p) => {
                use synaptix_tts_vibevoice::pipeline::VoiceSample;
                let cfg = synaptix_tts_vibevoice::GenerationConfig {
                    cfg_scale: guidance.unwrap_or(1.3),
                    ddpm_inference_steps: steps.unwrap_or(synaptix_tts_vibevoice::GenerationConfig::default().ddpm_inference_steps).clamp(1, 200),
                    seed,
                    ..Default::default()
                };
                let sr = p.sample_rate();
                let script = vibe_script(text);
                // Голос без образца пользователя: запомненный по ключу, иначе
                // опорная фраза зерна (она же — начало запоминаемого голоса).
                let mut voice = None;
                // Несколько образцов (многоголосие: Speaker 1, 2, … по порядку) — строками.
                let samples: Vec<VoiceSample> = if let Some(paths) = ref_audio {
                    paths
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(|path| VoiceSample::from_path(path).map_err(|e| anyhow::anyhow!("образец голоса {path}: {e}")))
                        .collect::<anyhow::Result<_>>()?
                } else {
                    let (pcm, vsr) = pcm_voice(&st.voices, &mut st.anchors, &key, akey, fresh, || {
                        let a = p.synthesize(&vibe_script(&anchor.join(" ")), &[], &cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
                        Ok((a.audio, sr))
                    })?;
                    voice = Some(Voice::Pcm { pcm: pcm.clone(), sr: vsr });
                    vec![VoiceSample::new(pcm, vsr)]
                };
                let voices = samples;
                // Защита от «убегания» (бормотание посреди или после фразы):
                // звук длиннее нормы по тексту — заново другим зерном, до трёх
                // раз, иначе самый короткий вариант.
                let chars: usize = synaptix_tts_vibevoice::processor::parse_script(&script)
                    .map(|l| l.iter().map(|x| x.text.trim().chars().count()).sum())
                    .unwrap_or_else(|_| text.chars().count());
                // Норма речи ~0,063 с/символ (99-й процентиль 0,104): предел
                // ловит и выдуманное начало фразы при нормальной длине.
                // + паузы между репликами сценария.
                let turns = script.lines().filter(|l| !l.trim().is_empty()).count().max(1);
                let limit = chars as f32 * 0.095 + 1.0 + 0.6 * (turns - 1) as f32;
                let mut out = None;
                for attempt in 0..4u64 {
                    let cfg = synaptix_tts_vibevoice::GenerationConfig { seed: phrase_seed.wrapping_add(attempt * 0x9E37_79B9), ..cfg.clone() };
                    let o = p.synthesize(&script, &voices, &cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
                    let dur = o.audio.len() as f32 / sr as f32;
                    let ok = dur <= limit && !o.reached_max;
                    if !ok {
                        tracing::warn!("vibevoice: брак ({dur:.1} с при пределе {limit:.1} с), попытка {}/4", attempt + 1);
                    }
                    let better = out.as_ref().is_none_or(|b: &synaptix_tts_vibevoice::GenerationOutput| o.audio.len() < b.audio.len());
                    if ok {
                        out = Some(o);
                        break;
                    }
                    if better {
                        out = Some(o);
                    }
                }
                let out = out.expect("хотя бы одна попытка");
                tracing::info!(
                    "vibevoice: образцов {}, токенов {}, звука {:.1} с{}",
                    voices.len(),
                    out.tokens.len(),
                    out.audio.len() as f32 / sr as f32,
                    if out.reached_max { ", обрыв по пределу длины" } else { "" }
                );
                if let Some(v) = voice.filter(|_| !fresh) {
                    st.voices.insert(key, v);
                }
                let audio = match stretch {
                    Some(r) => synaptix::facade::tts::time_stretch(&out.audio, sr, r),
                    None => out.audio,
                };
                Ok((audio, sr, Some(seed)))
            }
            TtsEngine::Vox(p) => {
                let opts = synaptix_tts_voxcpm::GenerateOptions {
                    n_timesteps: steps.unwrap_or(10).clamp(1, 200),
                    cfg_value: guidance.unwrap_or(2.0),
                    seed,
                    ..Default::default()
                };
                // Описание голоса VoxCPM2 берёт скобками перед текстом: без
                // образца — голос по описанию (voice design), с образцом —
                // манера поверх его тембра. С текстом образца не сочетается.
                let design = instruct.map(str::trim).filter(|d| !d.is_empty());
                let styled = design.map(|d| format!("({d}){text}")).unwrap_or_else(|| text.to_string());
                let mut voice = None;
                let out = if let Some(path) = ref_audio {
                    if ref_text.is_empty() {
                        p.synthesize_with_reference(&styled, path, &opts)
                    } else {
                        // Полный клон: та же запись и образцом тембра, и
                        // началом, которое модель продолжает.
                        p.synthesize_combined(text, &ref_text, path, path, &opts)
                    }
                } else {
                    // Голос без образца пользователя: запомненный по ключу, иначе
                    // опорная фраза зерна (по описанию), и текст — с ней как с образцом.
                    let (pcm, vsr) = pcm_voice(&st.voices, &mut st.anchors, &key, akey, fresh, || {
                        let anchor = anchor.join(" ");
                        let styled_anchor = design.map(|d| format!("({d}){anchor}")).unwrap_or(anchor);
                        // Опорная фраза задаёт голос всем следующим: бормотание
                        // в ней перешло бы в каждую фразу — предел строже.
                        // Высота опоры должна совпасть с описанием (пол, возраст):
                        // иначе — другое зерно, до 4 раз, берётся ближайшая.
                        let range = design.and_then(expected_pitch);
                        let mut best: Option<(f32, Vec<f32>, u32)> = None;
                        for attempt in 0..4u64 {
                            let strict = synaptix_tts_voxcpm::GenerateOptions { max_sec_per_char: 0.12, extra_sec: 1.0, seed: seed.wrapping_add(attempt * 7919), ..opts.clone() };
                            let a = p.synthesize(&styled_anchor, &strict).map_err(|e| anyhow::anyhow!("{e}"))?;
                            let sr = a.sample_rate as u32;
                            let miss = match range {
                                Some((lo, hi)) => {
                                    let f0 = crate::server::voices::median_f0(&a.pcm, sr);
                                    if f0 < lo { lo - f0 } else if f0 > hi { f0 - hi } else { 0.0 }
                                }
                                None => 0.0,
                            };
                            if miss > 0.0 {
                                tracing::warn!("voxcpm: опора не по описанию ({miss:.0} Гц мимо), попытка {}/4", attempt + 1);
                            }
                            if best.as_ref().is_none_or(|b| miss < b.0) {
                                best = Some((miss, a.pcm, sr));
                            }
                            if miss == 0.0 {
                                break;
                            }
                        }
                        let (_, pcm, sr) = best.expect("хотя бы одна попытка");
                        Ok((pcm, sr))
                    })?;
                    // Предел длительности — по темпу этого голоса (его опорной
                    // записи): так ловится и хвост бормотания после фразы.
                    let rate = pcm.len() as f32 / vsr as f32 / synaptix_tts_voxcpm::spoken_chars(&anchor.join(" ")).max(1) as f32;
                    let opts = synaptix_tts_voxcpm::GenerateOptions { max_sec_per_char: (rate * 1.5).clamp(0.08, 0.2), extra_sec: 1.0, seed: phrase_seed, ..opts.clone() };
                    let r = p.synthesize_with_reference_pcm(&styled, &pcm, vsr, &opts);
                    voice = Some(Voice::Pcm { pcm, sr: vsr });
                    r
                }
                .map_err(|e| anyhow::anyhow!("{e}"))?;
                let sr = out.sample_rate as u32;
                if let Some(v) = voice.filter(|_| !fresh) {
                    st.voices.insert(key, v);
                }
                let pcm = match stretch {
                    Some(r) => synaptix::facade::tts::time_stretch(&out.pcm, sr, r),
                    None => out.pcm,
                };
                Ok((pcm, sr, Some(seed)))
            }
        }
    }

    /// Отдать видеопамять кэшей модели (KV-сессия, резидентные эксперты MoE)
    /// до `Drop`: он может задержаться, пока жива хоть одна ссылка.
    /// Выгрузка без удержания KV в RAM: головы ролей (`prefix:`) — на диск
    /// (поднимутся за секунду и после перезапуска службы), прочие сессии
    /// теряются — полный префилл всегда возможен.
    pub fn spill_heads(&self) {
        let Loaded::Llm(b) = self else { return };
        let all = b.sessions.lock().unwrap_or_else(|e| e.into_inner());
        for e in all.iter().filter(|e| e.key.starts_with("prefix:") && e.kv.cached_tokens() > 0) {
            spill_head(e, &b.path);
        }
    }

    pub fn release_device_caches(&self) {
        if let Loaded::Llm(b) = self {
            if let Ok(mut s) = b.sessions.lock() {
                s.clear();
            }
            if let Ok(mut m) = b.media.lock() {
                m.clear();
            }
            b.llm.release_device_caches();
        }
    }

    pub fn warmup(&self) -> anyhow::Result<()> {
        if let Loaded::Ctc(m) = self {
            if m.length_buckets_active() {
                for &n in Wav2Vec2Ctc::length_buckets() {
                    let pcm = noise(n.saturating_sub(1));
                    m.log_probs(&pcm, 16000).map_err(|e| anyhow::anyhow!("{e}"))?;
                }
            }
        }
        Ok(())
    }
}

fn noise(n: usize) -> Vec<f32> {
    let mut x = 12345u32;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02
        })
        .collect()
}

/// Ключ эмбеддинга: файл, время его изменения и вид.
fn media_key(path: &Path, kind: &str) -> String {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
    format!("{}:{mtime}:{kind}", path.display())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Кадры видео равномерно по длительности (ffmpeg) — для модели без видеовхода.
fn video_frames(path: &Path, n: usize) -> anyhow::Result<Vec<(f64, std::path::PathBuf)>> {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .output()?;
    let dur: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0.0);
    let dir = std::env::temp_dir().join(format!("synaptixd-frames-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let stem = format!("{:x}", md5_like(&media_key(path, "video")));
    let mut frames = Vec::new();
    for i in 0..n {
        let t = if dur > 0.0 { dur * (i as f64 + 0.5) / n as f64 } else { 0.0 };
        let png = dir.join(format!("{stem}-{i}.png"));
        if !png.exists() {
            let ok = std::process::Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-ss", &format!("{t:.2}")])
                .arg("-i")
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale='min(896,iw)':-2"])
                .arg(&png)
                .status()?
                .success();
            if !ok || !png.exists() {
                continue;
            }
        }
        frames.push((t, png));
        if dur <= 0.0 {
            break;
        }
    }
    if frames.is_empty() {
        anyhow::bail!("не удалось извлечь кадры (нужен ffmpeg)");
    }
    Ok(frames)
}

/// Хэш строки для имён временных кадров (FNV-1a).
fn md5_like(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// Эмбеддинги медиа всех сообщений: из кэша, иначе башней зрения (она
/// поднимается один раз и отпускается после — эмбеддинги остаются).
/// Неудача — строкой с причиной, чтобы модель знала о вложении.
fn encode_media(
    b: &LlmSlot,
    cache: &mut Vec<(String, synaptix::facade::llm::MediaEmbedding)>,
    messages: &[crate::Message],
    params: &Params,
) -> Vec<Vec<MediaPart>> {
    use crate::MediaKind;
    let llm = &b.llm;
    let max_tokens = match params.u32("max_image_tokens") {
        Some(0) => None,
        Some(v) => Some(v as usize),
        None => Some(1024),
    };
    let video_opts = synaptix::facade::llm::VideoEncodeOptions {
        target_fps: params.f32("video_fps").filter(|v| *v > 0.0),
        max_frames: params.u32("video_max_frames").filter(|v| *v > 0).map(|v| v as usize),
        max_total_tokens: params.u32("video_max_tokens").filter(|v| *v > 0).map(|v| v as usize),
        with_audio: true,
    };
    let img_tag = format!("image:{}", max_tokens.unwrap_or(0));
    let vid_tag = format!(
        "video:{:.2}:{}:{}",
        video_opts.target_fps.unwrap_or(0.0),
        video_opts.max_frames.unwrap_or(0),
        video_opts.max_total_tokens.unwrap_or(0)
    );
    let mut tower: Option<Result<(), String>> = None;
    let mut ensure = |tower: &mut Option<Result<(), String>>| -> Result<(), String> {
        tower
            .get_or_insert_with(|| {
                if !llm.supports_media() {
                    return Err("модель без зрения".into());
                }
                match llm.ensure_media_tower() {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("в модели нет башни зрения".into()),
                    Err(e) => Err(format!("башня зрения не загрузилась: {e}")),
                }
            })
            .clone()
    };
    let mut embed = |key: String, cache: &mut Vec<(String, synaptix::facade::llm::MediaEmbedding)>, tower: &mut Option<Result<(), String>>, f: &dyn Fn() -> Result<synaptix::facade::llm::MediaEmbedding, String>| -> Result<String, String> {
        if cache.iter().any(|(k, _)| *k == key) {
            return Ok(key);
        }
        ensure(tower)?;
        let e = f()?;
        cache.push((key.clone(), e));
        Ok(key)
    };
    let mut out = Vec::with_capacity(messages.len());
    let mut used: Vec<String> = Vec::new();
    for m in messages {
        let mut parts = Vec::new();
        for item in &m.media {
            let path = Path::new(&item.path);
            let name = file_name(path);
            if !path.is_file() {
                parts.push(MediaPart::Text(format!("[вложение «{name}» недоступно: файла нет]")));
                continue;
            }
            match item.kind {
                // Звук — своей башней (WeMM-Video), без башни зрения.
                MediaKind::Audio => {
                    let key = media_key(path, "audio");
                    let res = if cache.iter().any(|(k, _)| *k == key) {
                        Ok(())
                    } else if !llm.supports_audio() {
                        Err("модель не принимает звук".to_string())
                    } else {
                        llm.encode_audio(path).map(|e| cache.push((key.clone(), e))).map_err(|e| e.to_string())
                    };
                    match res {
                        Ok(()) => {
                            used.push(key.clone());
                            parts.push(MediaPart::Embed(key));
                        }
                        Err(e) => parts.push(MediaPart::Text(format!("[звук «{name}» — не удалось передать модели: {e}]"))),
                    }
                }
                MediaKind::Image => {
                    let key = media_key(path, &img_tag);
                    match embed(key, cache, &mut tower, &|| llm.encode_image(path, max_tokens).map_err(|e| e.to_string())) {
                        Ok(k) => {
                            used.push(k.clone());
                            parts.push(MediaPart::Embed(k));
                        }
                        Err(e) => parts.push(MediaPart::Text(format!("[изображение «{name}» — не удалось передать модели: {e}]"))),
                    }
                }
                MediaKind::Video => {
                    let key = media_key(path, &vid_tag);
                    match embed(key, cache, &mut tower, &|| llm.encode_video_with(path, video_opts).map_err(|e| e.to_string())) {
                        Ok(k) => {
                            used.push(k.clone());
                            parts.push(MediaPart::Embed(k));
                        }
                        Err(video_err) => match video_frames(path, video_opts.max_frames.unwrap_or(VIDEO_FRAMES).clamp(1, 32)) {
                            Ok(frames) => {
                                parts.push(MediaPart::Text(format!("[видео «{name}»: {} кадров по всей длительности]", frames.len())));
                                for (t, png) in frames {
                                    let key = media_key(&png, "image");
                                    match embed(key, cache, &mut tower, &|| llm.encode_image(&png, Some(256)).map_err(|e| e.to_string())) {
                                        Ok(k) => {
                                            parts.push(MediaPart::Text(format!("Кадр {t:.1} с:")));
                                            used.push(k.clone());
                                            parts.push(MediaPart::Embed(k));
                                        }
                                        Err(e) => {
                                            parts.push(MediaPart::Text(format!("[кадры видео «{name}» не переданы модели: {e}]")));
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => parts.push(MediaPart::Text(format!("[видео «{name}» — не удалось передать модели: {video_err}; {e}]"))),
                        },
                    }
                }
            }
        }
        out.push(parts);
    }
    if matches!(tower, Some(Ok(()))) {
        llm.release_media_tower();
    }
    // Бюджет: вытеснять старые, кроме нужных этому запросу.
    let mut total: usize = cache.iter().map(|(_, e)| e.tokens).sum();
    let mut i = 0;
    while total > MEDIA_BUDGET && i < cache.len() {
        if used.contains(&cache[i].0) {
            i += 1;
            continue;
        }
        total -= cache[i].1.tokens;
        cache.remove(i);
    }
    out
}

/// Сведения о языковой модели по её файлу: пресеты и глубины размышлений —
/// из профиля сэмплинга, окно и зрение — переданные.
pub fn llm_info_at(path: &std::path::Path, window: usize, media: bool) -> crate::LlmInfo {
    let profile = synaptix::facade::sampling::sampling_profile(path);
    crate::LlmInfo {
        window,
        media,
        presets: profile
            .presets
            .iter()
            .map(|p| crate::SamplingPreset {
                id: p.id.to_string(),
                thinking: p.thinking,
                temperature: p.temperature,
                top_p: p.top_p,
                top_k: p.top_k,
                min_p: p.min_p,
                presence_penalty: p.presence_penalty,
                repetition_penalty: p.repetition_penalty,
            })
            .collect(),
        reasoning_levels: profile.reasoning.as_ref().map(|r| r.levels.clone()).unwrap_or_default(),
        reasoning_default: profile.reasoning.as_ref().map(|r| r.default.clone()),
    }
}

#[cfg(test)]
mod park_tests {
    use super::{evict_plan, prefix_key};

    #[test]
    fn prefix_key_stable_and_distinct() {
        assert_eq!(prefix_key(&[1, 2, 3]), prefix_key(&[1, 2, 3]));
        assert_ne!(prefix_key(&[1, 2, 3]), prefix_key(&[1, 2, 4]));
        assert_ne!(prefix_key(&[1, 2]), prefix_key(&[1, 2, 0]));
        // Стабилен между запусками (FNV-1a, без случайного зерна).
        assert_eq!(prefix_key(&[]), "prefix:cbf29ce484222325:0");
    }

    #[test]
    fn evict_by_count_budget_and_ram() {
        let g = 1u64 << 30;
        // В пределах — никого.
        assert!(evict_plan(&[(true, g), (false, g)], 16, 8 * g, 0).is_empty());
        // Сверх числа — самые давние.
        let many: Vec<(bool, u64)> = (0..5).map(|_| (true, 1)).collect();
        assert_eq!(evict_plan(&many, 3, u64::MAX, 0), vec![0, 1]);
        // Сверх потолка RAM: 3+3+3 ГБ при потолке 5 — уходят две давние.
        assert_eq!(evict_plan(&[(true, 3 * g), (true, 3 * g), (true, 3 * g)], 16, 5 * g, 0), vec![0, 1]);
        assert_eq!(evict_plan(&[(true, 3 * g), (true, 3 * g), (true, 3 * g), (false, g)], 16, 5 * g, 0), vec![0, 1]);
        // Нехватка свободной RAM системы: вытесняется, пока не покрыта.
        assert_eq!(evict_plan(&[(true, g), (true, g), (true, g), (false, g)], 16, 8 * g, g + 1), vec![0, 1]);
        // Сессия на карте RAM не освобождает, но число уменьшает.
        assert_eq!(evict_plan(&[(false, g), (true, g), (false, g)], 16, 8 * g, g), vec![0, 1]);
        // Последняя (свежая) не вытесняется никогда.
        assert!(evict_plan(&[(true, 9 * g)], 0, 0, u64::MAX).is_empty());
    }
}
