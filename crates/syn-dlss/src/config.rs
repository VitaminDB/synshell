//! `config.ini` (общий с `dlssnr-helper`) и профили: ключи помощника (runner_type, runner_path, binaries,
//! shm, log, dxvk_*) и все настройки `set_*` в виде чисел, как у Qt-окна форка — файлы взаимозаменяемы.

use std::path::Path;

use crate::shm::{b2f, f2b, Field, PassField, ShmHeader, MAX_PASSES};

/// Ключи и значения в порядке файла; неизвестные ключи сохраняются.
#[derive(Debug, Clone, Default)]
pub struct Ini {
    pub entries: Vec<(String, String)>,
}

impl Ini {
    pub fn parse(text: &str) -> Self {
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let mut v = v.trim();
            if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                v = &v[1..v.len() - 1];
            }
            entries.push((k.trim().to_string(), v.to_string()));
        }
        Self { entries }
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::load_from(&crate::paths::config_file())
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.entries.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e.1 = value,
            None => self.entries.push((key.to_string(), value)),
        }
    }

    pub fn text(&self) -> String {
        self.entries.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
    }

    /// Атомарная запись (временный файл и переименование): помощник может читать файл в этот момент.
    pub fn save_to(&self, path: &Path, header: &str) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
        std::fs::write(&tmp, format!("{header}{}", self.text()))?;
        std::fs::rename(tmp, path)
    }
}

/// Настройка заголовка, хранимая в файле: ключ, поле, дробное ли, обратное ли (чекбокс «включено»
/// над полем «обход», как композиция над compositionBypass).
pub struct Setting {
    pub key: &'static str,
    pub field: Field,
    pub float: bool,
    pub invert: bool,
}

#[macro_export]
macro_rules! fld {
    ($n:ident) => {{
        fn g(h: &$crate::shm::ShmHeader) -> &std::sync::atomic::AtomicU32 {
            &h.$n
        }
        g as $crate::shm::Field
    }};
}

#[macro_export]
macro_rules! pfld {
    ($n:ident) => {{
        fn g(p: &$crate::shm::PassControl) -> &std::sync::atomic::AtomicU32 {
            &p.$n
        }
        g as $crate::shm::PassField
    }};
}

const fn s(key: &'static str, field: Field, float: bool) -> Setting {
    Setting { key, field, float, invert: false }
}

/// Все настройки, которые пользователь задаёт (без holdFrame/captureRequest — это живые инструменты),
/// с ключами Qt-окна.
pub fn settings() -> &'static [Setting] {
    static T: std::sync::OnceLock<Vec<Setting>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        vec![
            s("set_enabled", fld!(enabled), false),
            s("set_passes", fld!(passes), false),
            s("set_rebuild_settle_ms", fld!(rebuild_settle_ms), false),
            s("set_model_resolution", fld!(working_scale_bits), true),
            s("set_down_leg_filter", fld!(scaling_downscaler), false),
            s("set_detail_strength", fld!(transfer_strength_bits), true),
            s("set_colour_strength", fld!(colour_strength_bits), true),
            s("set_highlight_guard", fld!(max_ratio_bits), true),
            s("set_enlargement", fld!(transfer), false),
            Setting { key: "set_composition_enabled", field: fld!(composition_bypass), float: false, invert: true },
            s("set_preset", fld!(preset), false),
            s("set_style", fld!(style), false),
            s("set_intensity", fld!(intensity_bits), true),
            s("set_local_structure", fld!(local_structure_bits), true),
            s("set_local_tone", fld!(local_tone_bits), true),
            s("set_skin_structure", fld!(skin_structure_bits), true),
            s("set_auto_mask", fld!(auto_mask), false),
            s("set_global_tone", fld!(global_tone_bits), true),
            s("set_perf_mode", fld!(perf_mode_bits), false),
            s("set_mask_blend", fld!(mask_blend_bits), false),
            s("set_sharpness", fld!(sharpness_bits), true),
            s("set_motion_enabled", fld!(mvec_enabled), false),
            s("set_motion_quality", fld!(mvec_quality), false),
            s("set_motion_units", fld!(mvec_scale_mode), false),
            s("set_colour_mode", fld!(colour_mode), false),
            s("set_hdr_mode", fld!(hdr_mode), false),
            s("set_sdr_16bit_multipass", fld!(sdr16_multipass), false),
            s("set_pass_average", fld!(pass_average), false),
            s("set_sr_enabled", fld!(sr_enabled), false),
            s("set_sr_quality", fld!(sr_quality), false),
            s("set_sr_order", fld!(sr_order), false),
            s("set_sr_preset", fld!(sr_preset), false),
            s("set_sr_motion", fld!(sr_motion), false),
            s("set_white_point_source", fld!(white_point_source), false),
            s("set_paper_white", fld!(white_point_bits), true),
            s("set_white_point_scale", fld!(white_point_scale_bits), true),
            s("set_white_point_trim", fld!(white_point_trim_bits), true),
            s("set_apply_model", fld!(apply_model), false),
            s("set_proxy", fld!(reversible_mode), false),
            s("set_debug_view", fld!(debug_view), false),
            s("set_debug_scale", fld!(debug_scale_bits), true),
            s("set_compare", fld!(compare_mode), false),
            s("set_compare_split", fld!(compare_split_bits), true),
            s("set_compare_zoom", fld!(compare_zoom_bits), true),
            s("set_compare_swap", fld!(compare_swap), false),
            s("set_toggle_key", fld!(toggle_key), false),
            // Не было в таблице Qt-окна — в файле с нашими ключами, Qt их просто пропустит.
            s("set_motion_pixel_size", fld!(mvec_pixel_size), false),
            s("set_colour_bound", fld!(colour_trust_percent), false),
            s("set_ratio_smooth", fld!(ratio_smooth_percent), false),
        ]
    })
}

pub struct PassSetting {
    pub suffix: &'static str,
    pub float: bool,
    pub field: PassField,
    /// Бит переопределения (`OV_*`); у самой маски — 0.
    pub bit: u32,
}

pub fn pass_settings() -> &'static [PassSetting] {
    static T: std::sync::OnceLock<Vec<PassSetting>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        use crate::shm::*;
        let p = |suffix, float, field, bit| PassSetting { suffix, float, field, bit };
        vec![
            p("override_mask", false, pfld!(override_mask), 0),
            p("intensity", true, pfld!(intensity_bits), OV_INTENSITY),
            p("local_structure", true, pfld!(local_structure_bits), OV_LOCAL_STRUCTURE),
            p("local_tone", true, pfld!(local_tone_bits), OV_LOCAL_TONE),
            p("skin_structure", true, pfld!(skin_structure_bits), OV_SKIN_STRUCTURE),
            p("sharpness", true, pfld!(sharpness_bits), OV_SHARPNESS),
            p("style", false, pfld!(style), OV_STYLE),
            p("preset", false, pfld!(preset), OV_PRESET),
            p("auto_mask", false, pfld!(auto_mask), OV_AUTO_MASK),
        ]
    })
}

fn num_text(raw: u32, float: bool) -> String {
    if float {
        let f = b2f(raw);
        // как QString::number(f, 'g', 9): без лишних нулей
        let s = format!("{f}");
        if s.contains('e') { format!("{f:e}") } else { s }
    } else {
        raw.to_string()
    }
}

fn parse_raw(v: &str, float: bool) -> Option<u32> {
    if float {
        v.trim().parse::<f32>().ok().map(f2b)
    } else {
        v.trim().parse::<u32>().ok().or_else(|| v.trim().parse::<f64>().ok().map(|f| f.max(0.0) as u32))
    }
}

/// Все настройки заголовка парами «ключ = значение» (порядок таблиц).
pub fn settings_pairs(h: &ShmHeader) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in settings() {
        let raw = h.get(e.field);
        let v = if e.invert { (if raw != 0 { 0 } else { 1 }).to_string() } else { num_text(raw, e.float) };
        out.push((e.key.to_string(), v));
    }
    for (i, pc) in h.pass.iter().enumerate() {
        for e in pass_settings() {
            out.push((format!("set_pass_{i}_{}", e.suffix), num_text((e.field)(pc).load(std::sync::atomic::Ordering::SeqCst), e.float)));
        }
    }
    out
}

/// Отпечаток настроек: изменился — кто-то (окно, dlssnr-shmctl, скрипт) поменял настройку.
pub fn settings_blob(h: &ShmHeader) -> String {
    settings_pairs(h).into_iter().map(|(k, v)| format!("{k}={v};")).collect()
}

/// Поля заголовка и значения для `set_*` из файла (неизвестные ключи и мусор пропускаются).
fn resolve<'a>(h: &'a ShmHeader, ini: &Ini) -> Vec<(&'a std::sync::atomic::AtomicU32, u32)> {
    let mut out = Vec::new();
    for (k, v) in &ini.entries {
        if let Some(e) = settings().iter().find(|e| e.key == k) {
            let raw = if e.invert {
                parse_raw(v, false).map(|x| if x != 0 { 0 } else { 1 })
            } else {
                parse_raw(v, e.float)
            };
            if let Some(raw) = raw {
                out.push(((e.field)(h), raw));
            }
        } else if let Some(rest) = k.strip_prefix("set_pass_") {
            let Some((idx, suffix)) = rest.split_once('_') else { continue };
            let Ok(i) = idx.parse::<usize>() else { continue };
            if i >= MAX_PASSES {
                continue;
            }
            if let Some(e) = pass_settings().iter().find(|e| e.suffix == suffix) {
                if let Some(raw) = parse_raw(v, e.float) {
                    out.push(((e.field)(&h.pass[i]), raw));
                }
            }
        }
    }
    out
}

/// Применить `set_*` из файла к заголовку. Возвращает число применённых ключей.
pub fn apply_settings(h: &ShmHeader, ini: &Ini) -> usize {
    apply_pairs(h, ini, true)
}

/// Как [`apply_settings`]; `latch` — поднять `tuningSeq` (пересборка функции у помощника). Поля,
/// которые модель читает каждый кадр (разрешение модели, резкость), пересборки не требуют.
pub fn apply_pairs(h: &ShmHeader, ini: &Ini, latch: bool) -> usize {
    use std::sync::atomic::Ordering::SeqCst;
    let list = resolve(h, ini);
    for (a, raw) in &list {
        a.store(*raw, SeqCst);
    }
    if !list.is_empty() {
        h.control_seq.fetch_add(1, SeqCst);
        if latch {
            h.tuning_seq.fetch_add(1, SeqCst);
        }
    }
    list.len()
}

/// Применить, только если что-то в заголовке отличается: лишняя пересборка модели — пауза в кадрах.
pub fn apply_if_changed(h: &ShmHeader, ini: &Ini) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if resolve(h, ini).iter().all(|(a, raw)| a.load(SeqCst) == *raw) {
        return false;
    }
    apply_settings(h, ini);
    true
}

/// Сохранить config.ini: ключи помощника как есть, настройки — из заголовка.
pub fn save_config(h: Option<&ShmHeader>, extra: &[(&str, String)]) {
    let path = crate::paths::config_file();
    let mut ini = Ini::load_from(&path);
    for k in ["runner_type", "runner_path", "binaries", "shm", "log", "dxvk_vendor", "dxvk_device"] {
        if ini.get(k).is_none() {
            ini.set(k, "");
        }
    }
    for (k, v) in extra {
        ini.set(k, v.clone());
    }
    if let Some(h) = h {
        for (k, v) in settings_pairs(h) {
            ini.set(&k, v);
        }
    }
    if let Err(e) = ini.save_to(&path, "") {
        tracing::warn!("config.ini: {e}");
    }
}

/// Профили — `~/.config/dlssnr/profiles/*.ini`, имя файла без `.ini`.
pub fn profiles() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(crate::paths::profiles_dir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".ini").map(str::to_string)))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

pub fn profile_path(name: &str) -> std::path::PathBuf {
    let clean: String = name.trim().chars().map(|c| if c == '/' || c == '\0' { '_' } else { c }).collect();
    crate::paths::profiles_dir().join(format!("{clean}.ini"))
}

pub fn save_profile(h: &ShmHeader, name: &str) -> std::io::Result<()> {
    let ini = Ini { entries: settings_pairs(h) };
    ini.save_to(&profile_path(name), "# DLSS5VKLayer settings\n# Generated by syn-dlss\n\n")
}

pub fn load_profile(h: &ShmHeader, name: &str) -> usize {
    apply_settings(h, &Ini::load_from(&profile_path(name)))
}

/// Переименовать профиль (пресет). Имя занято — ошибка `AlreadyExists`.
pub fn rename_profile(old: &str, new: &str) -> std::io::Result<()> {
    let (from, to) = (profile_path(old), profile_path(new));
    if from == to {
        return Ok(());
    }
    if to.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, new.to_string()));
    }
    std::fs::rename(from, to)
}

// ─── пресеты ────────────────────────────────────────────────────────────────

/// Ключи, которые пресет не трогает: включение, клавиша, пауза пересборки и инструменты проверки —
/// это не «вид» картинки, а то, как пользователь работает с окном.
const SERVICE_KEYS: &[&str] = &[
    "set_enabled",
    "set_toggle_key",
    // Super Resolution — не внешний вид: пресеты её не включают и не выключают
    "set_sr_enabled",
    "set_sr_quality",
    "set_sr_order",
    "set_sr_preset",
    "set_sr_motion",
    "set_rebuild_settle_ms",
    "set_compare",
    "set_compare_split",
    "set_compare_zoom",
    "set_compare_swap",
    "set_debug_view",
    "set_debug_scale",
    "set_apply_model",
];

/// Входит ли ключ в пресет.
pub fn is_look_key(k: &str) -> bool {
    !SERVICE_KEYS.contains(&k)
}

/// Откуда встроенный пресет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Наши.
    Own,
    /// Профили игр форка van-thieu/DLSS5VKLayer (game_profiles/rtx5090), как опубликованы.
    VanThieu,
    /// Значения из обсуждений и руководств сообщества.
    Community,
}

/// Встроенный пресет: id, откуда он и отличия от значений по умолчанию (всё прочее «вида» — по
/// умолчанию).
pub struct Builtin {
    pub id: &'static str,
    pub group: Group,
    pub pairs: &'static [(&'static str, &'static str)],
}

pub const BUILTINS: &[Builtin] = &[
    Builtin { id: "standard", group: Group::Own, pairs: &[] },
    Builtin { id: "natural", group: Group::Own, pairs: &[("set_style", "1")] },
    Builtin { id: "cinematic", group: Group::Own, pairs: &[("set_style", "2")] },
    Builtin { id: "soft", group: Group::Own, pairs: &[("set_intensity", "0.6"), ("set_local_structure", "0.8")] },
    // второй проход доводит детали первого вполсилы
    Builtin { id: "two-pass", group: Group::Own, pairs: &[("set_passes", "2"), ("set_pass_1_override_mask", "1"), ("set_pass_1_intensity", "0.5")] },
    Builtin { id: "vt-natural", group: Group::VanThieu, pairs: &[("set_passes", "1"), ("set_model_resolution", "1"), ("set_down_leg_filter", "4"), ("set_detail_strength", "1"), ("set_colour_strength", "1.2"), ("set_highlight_guard", "2"), ("set_enlargement", "2"), ("set_composition_enabled", "1"), ("set_preset", "1"), ("set_style", "0"), ("set_intensity", "0.5"), ("set_local_structure", "1.4"), ("set_local_tone", "1.2"), ("set_skin_structure", "1"), ("set_auto_mask", "0"), ("set_sharpness", "0"), ("set_motion_enabled", "1"), ("set_motion_quality", "1"), ("set_motion_units", "1"), ("set_colour_mode", "0"), ("set_hdr_mode", "0"), ("set_sdr_16bit_multipass", "0"), ("set_pass_average", "0"), ("set_white_point_source", "0"), ("set_paper_white", "1"), ("set_white_point_scale", "1"), ("set_white_point_trim", "1"), ("set_proxy", "0")] },
    Builtin { id: "vt-marvel", group: Group::VanThieu, pairs: &[("set_passes", "3"), ("set_model_resolution", "1"), ("set_down_leg_filter", "4"), ("set_detail_strength", "1.00320005"), ("set_colour_strength", "1.30439997"), ("set_highlight_guard", "1.99759996"), ("set_enlargement", "2"), ("set_composition_enabled", "1"), ("set_preset", "0"), ("set_style", "2"), ("set_intensity", "0.40200001"), ("set_local_structure", "1.79879999"), ("set_local_tone", "1.19560003"), ("set_skin_structure", "0.799000025"), ("set_auto_mask", "1"), ("set_sharpness", "1"), ("set_motion_enabled", "1"), ("set_motion_quality", "2"), ("set_motion_units", "1"), ("set_colour_mode", "0"), ("set_hdr_mode", "0"), ("set_sdr_16bit_multipass", "1"), ("set_pass_average", "0"), ("set_white_point_source", "0"), ("set_paper_white", "1.00999498"), ("set_white_point_scale", "0.999900997"), ("set_white_point_trim", "0.999900997"), ("set_proxy", "3")] },
    Builtin { id: "vt-archeage", group: Group::VanThieu, pairs: &[("set_passes", "3"), ("set_model_resolution", "1.5"), ("set_down_leg_filter", "4"), ("set_detail_strength", "1.00320005"), ("set_colour_strength", "1.20120001"), ("set_highlight_guard", "1.99759996"), ("set_enlargement", "2"), ("set_composition_enabled", "1"), ("set_preset", "0"), ("set_style", "2"), ("set_intensity", "0.40200001"), ("set_local_structure", "1.79879999"), ("set_local_tone", "1.19560003"), ("set_skin_structure", "0.799000025"), ("set_auto_mask", "1"), ("set_sharpness", "1"), ("set_motion_enabled", "1"), ("set_motion_quality", "2"), ("set_motion_units", "1"), ("set_colour_mode", "0"), ("set_hdr_mode", "0"), ("set_sdr_16bit_multipass", "1"), ("set_pass_average", "0"), ("set_white_point_source", "0"), ("set_paper_white", "1.00999498"), ("set_white_point_scale", "0.999900997"), ("set_white_point_trim", "0.999900997"), ("set_proxy", "3")] },
    Builtin { id: "vt-aion", group: Group::VanThieu, pairs: &[("set_passes", "3"), ("set_model_resolution", "1.5"), ("set_down_leg_filter", "4"), ("set_detail_strength", "1.00320005"), ("set_colour_strength", "1.50479996"), ("set_highlight_guard", "1.99759996"), ("set_enlargement", "2"), ("set_composition_enabled", "1"), ("set_preset", "0"), ("set_style", "2"), ("set_intensity", "0.40200001"), ("set_local_structure", "1.79879999"), ("set_local_tone", "1.19560003"), ("set_skin_structure", "0.799000025"), ("set_auto_mask", "1"), ("set_sharpness", "1"), ("set_motion_enabled", "1"), ("set_motion_quality", "2"), ("set_motion_units", "1"), ("set_colour_mode", "0"), ("set_hdr_mode", "0"), ("set_sdr_16bit_multipass", "1"), ("set_pass_average", "0"), ("set_white_point_source", "0"), ("set_paper_white", "1.00999498"), ("set_white_point_scale", "0.999900997"), ("set_white_point_trim", "0.999900997"), ("set_proxy", "3")] },
    // «Кинематографичный», один проход, остальное по умолчанию (OptiScaler, Stellar Blade)
    Builtin { id: "c-cinema-1", group: Group::Community, pairs: &[("set_style", "2")] },
    // «Кинематографичный» в два прохода, сила, структура и тон по 0,6
    Builtin { id: "c-cinema-2", group: Group::Community, pairs: &[("set_style", "2"), ("set_passes", "2"), ("set_intensity", "0.6"), ("set_local_structure", "0.6"), ("set_local_tone", "0.6")] },
    // экспорт Visual Enhancer: сила 1,05, тон 0,85, структура 0,9, без автомаски
    Builtin { id: "c-enhancer", group: Group::Community, pairs: &[("set_intensity", "1.05"), ("set_local_tone", "0.85"), ("set_local_structure", "0.9"), ("set_auto_mask", "0")] },
    // руководство ReShade: «не перебарщивать» — сила 20–35%, структура 10–25%, тон низкий–средний
    Builtin { id: "c-restrained", group: Group::Community, pairs: &[("set_intensity", "0.3"), ("set_local_structure", "0.2"), ("set_local_tone", "0.5")] },
];

/// Выбранный пресет: встроенный, свой (файл в profiles/) или никакой.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Preset {
    #[default]
    None,
    Builtin(&'static str),
    User(String),
}

impl Preset {
    /// Значение для списка: `b:id`, `u:имя`, пусто.
    pub fn key(&self) -> String {
        match self {
            Preset::None => String::new(),
            Preset::Builtin(id) => format!("b:{id}"),
            Preset::User(n) => format!("u:{n}"),
        }
    }

    pub fn parse(s: &str) -> Self {
        if let Some(id) = s.strip_prefix("b:") {
            if let Some(b) = BUILTINS.iter().find(|b| b.id == id) {
                return Preset::Builtin(b.id);
            }
        }
        match s.strip_prefix("u:") {
            Some(n) if !n.is_empty() => Preset::User(n.to_string()),
            _ => Preset::None,
        }
    }

    /// Содержимое пресета (`None` — файла нет).
    pub fn ini(&self) -> Option<Ini> {
        match self {
            Preset::None => None,
            Preset::Builtin(id) => BUILTINS.iter().find(|b| b.id == *id).map(|b| Ini { entries: b.pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }),
            Preset::User(n) => {
                let p = profile_path(n);
                p.is_file().then(|| Ini::load_from(&p))
            }
        }
    }
}

/// Значения по умолчанию всех ключей «вида».
fn default_look() -> Ini {
    with_scratch(|h| Ini { entries: settings_pairs(h).into_iter().filter(|(k, _)| is_look_key(k)).collect() })
}

/// Применить пресет: всё «вида» — по умолчанию, поверх — пресет; служебные ключи не трогаются.
/// `true` — что-то изменилось.
pub fn apply_preset(h: &ShmHeader, preset: &Ini) -> bool {
    let mut ini = default_look();
    for (k, v) in &preset.entries {
        if is_look_key(k) {
            ini.set(k, v.clone());
        }
    }
    apply_if_changed(h, &ini)
}

/// «Вид» заголовка в сравнимой форме: без служебных ключей, только действующие проходы и только
/// переопределённые поля проходов (прочие значения прохода ничего не значат).
pub fn look_pairs(h: &ShmHeader) -> Vec<(String, String)> {
    use std::sync::atomic::Ordering::SeqCst;
    let mut out: Vec<(String, String)> = settings_pairs(h).into_iter().filter(|(k, _)| is_look_key(k) && !k.starts_with("set_pass_")).collect();
    for (i, pc) in h.pass.iter().enumerate().take(h.pass_count()) {
        let mask = pc.override_mask.load(SeqCst);
        for e in pass_settings() {
            if e.bit == 0 || mask & e.bit != 0 {
                out.push((format!("set_pass_{i}_{}", e.suffix), num_text((e.field)(pc).load(SeqCst), e.float)));
            }
        }
    }
    out
}

/// «Вид», который даёт пресет (для сравнения с тем, что сейчас в общей памяти).
pub fn preset_look(preset: &Ini) -> Vec<(String, String)> {
    with_scratch(|h| {
        apply_preset(h, preset);
        look_pairs(h)
    })
}

/// Сбросить к значениям по умолчанию только эти ключи. `true` — что-то изменилось.
pub fn reset_keys(h: &ShmHeader, keys: &[&str]) -> bool {
    let ini = with_scratch(|s| Ini { entries: settings_pairs(s).into_iter().filter(|(k, _)| keys.contains(&k.as_str())).collect() });
    apply_if_changed(h, &ini)
}

// ─── видеопрофиль ───────────────────────────────────────────────────────────

/// Стиль видео по умолчанию — «Естественный»: «Обычный» дорисовывает лица под игровую картинку.
pub const VIDEO_DEFAULT_STYLE: u32 = 1;

/// Заголовок в куче со значениями по умолчанию — посчитать настройки, не трогая общую память.
fn with_scratch<R>(f: impl FnOnce(&ShmHeader) -> R) -> R {
    let layout = std::alloc::Layout::new::<ShmHeader>();
    // SAFETY: размер заголовка не нулевой; нули допустимы для всех его полей (атомики), память
    // освобождается тем же layout.
    unsafe {
        let p = std::alloc::alloc_zeroed(layout);
        if p.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        let h = &*(p as *const ShmHeader);
        h.init_defaults();
        let r = f(h);
        std::alloc::dealloc(p, layout);
        r
    }
}

/// Чей профиль держит канал без слоя: видеоплеер (video.ini) или окно виртуальной машины (vm.ini) —
/// у каждого свои настройки модели, отдельно от игр (config.ini).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    #[default]
    Video,
    Vm,
}

impl Profile {
    pub fn key(self) -> &'static str {
        match self {
            Profile::Video => "video",
            Profile::Vm => "vm",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "vm" { Profile::Vm } else { Profile::Video }
    }

    /// Файл профиля в каталоге настроек DLSS 5.
    pub fn path(self) -> std::path::PathBuf {
        match self {
            Profile::Video => crate::paths::video_profile(),
            Profile::Vm => crate::paths::config_dir().join("vm.ini"),
        }
    }

    fn header(self) -> &'static str {
        match self {
            Profile::Video => "# DLSS 5: видеопрофиль syn-video-player\n\n",
            Profile::Vm => "# DLSS 5: профиль виртуальных машин syn-vm\n\n",
        }
    }
}

/// Метка канала (`video.pid`): «pid профиль».
fn read_lock() -> Option<(u32, Profile)> {
    let text = std::fs::read_to_string(crate::paths::video_lock()).ok()?;
    let mut it = text.split_whitespace();
    let pid = it.next()?.parse().ok()?;
    Some((pid, it.next().map(Profile::parse).unwrap_or_default()))
}

/// Записать метку канала: программа `pid` держит его со своим профилем.
pub fn write_lock(pid: u32, p: Profile) -> std::io::Result<()> {
    std::fs::write(crate::paths::video_lock(), format!("{pid} {}", p.key()))
}

/// Pid программы без слоя (видеоплеер, syn-vm), которая сейчас держит канал со своим профилем.
pub fn video_owner(h: &ShmHeader) -> Option<u32> {
    video_owner_profile(h).map(|(pid, _)| pid)
}

/// Программа без слоя, которая держит канал, и её профиль.
pub fn video_owner_profile(h: &ShmHeader) -> Option<(u32, Profile)> {
    let (pid, p) = read_lock()?;
    (crate::paths::pid_alive(pid) && h.layer_pid.load(std::sync::atomic::Ordering::SeqCst) == pid).then_some((pid, p))
}

/// Pid в метке канала (жив он или нет).
pub fn lock_pid() -> Option<u32> {
    read_lock().map(|(pid, _)| pid)
}

/// Плеер закрылся аварийно, не вернув настройки игр: метка осталась, процесса нет. Вернуть config.ini
/// в общую память и снять метку. `true` — вернули.
pub fn restore_after_video(h: &ShmHeader) -> bool {
    let Some(pid) = lock_pid() else { return false };
    if crate::paths::pid_alive(pid) {
        return false;
    }
    let _ = std::fs::remove_file(crate::paths::video_lock());
    apply_if_changed(h, &Ini::load());
    true
}

/// Профиль игры остался в общей памяти, а игры со слоем уже нет (окно DLSS 5 закрыли раньше неё) —
/// вернуть общие настройки и снять метку. `true` — вернули.
pub fn restore_after_game(h: &ShmHeader) -> bool {
    let mark = crate::paths::game_profile_mark();
    if !mark.exists() || crate::paths::pid_alive(h.layer_pid.load(std::sync::atomic::Ordering::SeqCst)) {
        return false;
    }
    let _ = std::fs::remove_file(mark);
    apply_if_changed(h, &Ini::load());
    true
}

/// Профиль целиком: файл поверх значений по умолчанию; файла нет — настройки игр (config.ini), один
/// проход (второй вдвое дороже — 4K и игры не успевают), разрешение модели 100% (на скорость не влияет);
/// видео — ещё и стиль «Естественный».
pub fn profile_ini(p: Profile) -> Ini {
    let path = p.path();
    with_scratch(|h| {
        if path.is_file() {
            apply_settings(h, &Ini::load_from(&path));
        } else {
            apply_settings(h, &Ini::load());
            if p == Profile::Video {
                h.style.store(VIDEO_DEFAULT_STYLE, std::sync::atomic::Ordering::SeqCst);
            }
            h.passes.store(1, std::sync::atomic::Ordering::SeqCst);
            h.working_scale_bits.store(crate::shm::f2b(1.0), std::sync::atomic::Ordering::SeqCst);
        }
        Ini { entries: settings_pairs(h) }
    })
}

/// Одно значение профиля (`None` — нет такого ключа).
pub fn profile_value(p: Profile, key: &str) -> Option<String> {
    profile_ini(p).get(key).map(str::to_string)
}

/// Поменять значения профиля в файле.
pub fn set_profile_values(p: Profile, pairs: &[(&str, String)]) {
    let mut ini = profile_ini(p);
    for (k, v) in pairs {
        ini.set(k, v.clone());
    }
    write_profile(p, &ini);
}

/// Сохранить профиль программы, которая держит канал, из заголовка (настройки могли меняться в окне
/// DLSS 5).
pub fn save_owner_profile(h: &ShmHeader) {
    let p = read_lock().map(|(_, p)| p).unwrap_or_default();
    save_profile_from(h, p);
}

/// Сохранить профиль `p` из заголовка.
pub fn save_profile_from(h: &ShmHeader, p: Profile) {
    write_profile(p, &Ini { entries: settings_pairs(h) });
}

fn write_profile(p: Profile, ini: &Ini) {
    if let Err(e) = ini.save_to(&p.path(), p.header()) {
        tracing::warn!("{}: {e}", p.path().display());
    }
}

/// Видеопрофиль целиком (см. [`profile_ini`]).
pub fn video_profile() -> Ini {
    profile_ini(Profile::Video)
}

/// Одно значение видеопрофиля.
pub fn video_value(key: &str) -> Option<String> {
    profile_value(Profile::Video, key)
}

/// Поменять значения видеопрофиля в файле.
pub fn set_video_values(pairs: &[(&str, String)]) {
    set_profile_values(Profile::Video, pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> (Vec<u32>, &'static ShmHeader) {
        let mut buf = vec![0u32; std::mem::size_of::<ShmHeader>() / 4 + 2];
        let h = unsafe { &*(buf.as_mut_ptr() as *const ShmHeader) };
        h.init_defaults();
        (buf, h)
    }

    #[test]
    fn roundtrip() {
        let (_b1, a) = header();
        a.set(fld!(intensity_bits), f2b(1.75), true);
        a.set(fld!(composition_bypass), 0, false);
        a.pass[3].override_mask.store(5, std::sync::atomic::Ordering::SeqCst);
        let ini = Ini::parse(&Ini { entries: settings_pairs(a) }.text());
        assert_eq!(ini.get("set_composition_enabled"), Some("1"));
        assert_eq!(ini.get("set_intensity"), Some("1.75"));
        let (_b2, b) = header();
        assert!(apply_settings(b, &ini) > 0);
        assert_eq!(settings_blob(a), settings_blob(b));
    }

    #[test]
    fn presets() {
        let (_b, h) = header();
        h.set(fld!(intensity_bits), f2b(1.75), true);
        h.set(fld!(toggle_key), 88, false);
        let two = Preset::Builtin("two-pass").ini().unwrap();
        assert!(apply_preset(h, &two));
        assert_eq!(h.pass_count(), 2);
        assert_eq!(b2f(h.intensity_bits.load(std::sync::atomic::Ordering::SeqCst)), 1.0);
        // клавиша — не «вид», пресет её не трогает
        assert_eq!(h.toggle_key.load(std::sync::atomic::Ordering::SeqCst), 88);
        assert_eq!(look_pairs(h), preset_look(&two));
        // неактивные значения прохода не делают пресет «изменённым»
        h.pass[1].sharpness_bits.store(f2b(0.9), std::sync::atomic::Ordering::SeqCst);
        h.pass[7].override_mask.store(3, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(look_pairs(h), preset_look(&two));
        h.set(fld!(style), 2, true);
        assert_ne!(look_pairs(h), preset_look(&two));
        assert!(reset_keys(h, &["set_style"]));
        assert_eq!(look_pairs(h), preset_look(&two));
        assert_eq!(Preset::parse("b:natural"), Preset::Builtin("natural"));
        assert_eq!(Preset::parse("u:Моё"), Preset::User("Моё".into()));
        assert_eq!(Preset::parse("b:нет"), Preset::None);
    }

    /// Каждый встроенный пресет: все ключи известны окну, после применения он не «изменён», а
    /// повторное применение ничего не меняет.
    #[test]
    fn vulkan_games_settings() {
        let j = loader_settings_json(&["/g/Fable \"2\".x86_64".into(), "/g/b".into()]);
        assert!(j.contains(r#""app_keys": ["/g/Fable \"2\".x86_64", "/g/b"]"#), "{j}");
        assert!(j.contains("VK_LAYER_NV_dlssnr_32") && j.contains("unordered_layer_location"));
        assert_eq!(game_title("/x/Fable Return to Albion.x86_64"), "Fable Return to Albion");
    }

    #[test]
    fn builtins_apply_clean() {
        for b in BUILTINS {
            let (_buf, h) = header();
            let ini = Preset::Builtin(b.id).ini().unwrap();
            for (k, _) in &ini.entries {
                let known = settings().iter().any(|e| e.key == k) || k.starts_with("set_pass_");
                assert!(known, "{}: неизвестный ключ {k}", b.id);
            }
            apply_preset(h, &ini);
            assert_eq!(look_pairs(h), preset_look(&ini), "{}", b.id);
            assert!(!apply_preset(h, &ini), "{}: повтор что-то поменял", b.id);
        }
    }
}

// ─── Linux-игры (Vulkan) ────────────────────────────────────────────────────

/// Linux-игры из списка: пути к исполняемым файлам.
pub fn vulkan_games() -> Vec<String> {
    std::fs::read_to_string(crate::paths::vulkan_games_file())
        .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Настройки загрузчика Vulkan: для каждой игры списка слой включён (64 и 32 бит), остальные
/// слои — как обычно. Программы не из списка файл не затрагивает.
pub fn loader_settings_json(games: &[String]) -> String {
    let keys: Vec<String> = games.iter().map(|g| json_str(g)).collect();
    format!(
        r#"{{
  "file_format_version": "1.0.0",
  "settings_array": [
    {{
      "app_keys": [{keys}],
      "stderr_log": [],
      "log_locations": [],
      "layers": [
        {{ "control": "on", "name": "VK_LAYER_NV_dlssnr", "path": "/usr/share/vulkan/implicit_layer.d/VK_LAYER_NV_dlssnr.x86_64.json", "treat_as_implicit_manifest": true }},
        {{ "control": "on", "name": "VK_LAYER_NV_dlssnr_32", "path": "/usr/share/vulkan/implicit_layer.d/VK_LAYER_NV_dlssnr.i686.json", "treat_as_implicit_manifest": true }},
        {{ "control": "unordered_layer_location" }}
      ]
    }}
  ]
}}
"#,
        keys = keys.join(", ")
    )
}

/// Записать список Linux-игр и настройки загрузчика Vulkan. Чужой файл настроек загрузчика
/// (vkconfig) не перезаписывается — ошибка.
pub fn set_vulkan_games(games: &[String]) -> std::io::Result<()> {
    let list = crate::paths::vulkan_games_file();
    let settings = crate::paths::loader_settings_file();
    if let Ok(old) = std::fs::read_to_string(&settings) {
        if !old.contains("VK_LAYER_NV_dlssnr") {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, settings.display().to_string()));
        }
    }
    if let Some(d) = list.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&list, games.iter().map(|g| format!("{g}\n")).collect::<String>())?;
    if games.is_empty() {
        let _ = std::fs::remove_file(&settings);
        return Ok(());
    }
    if let Some(d) = settings.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = settings.with_extension("json.tmp");
    std::fs::write(&tmp, loader_settings_json(games))?;
    std::fs::rename(tmp, settings)
}

pub fn vulkan_games_without_layer() -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    let listed = vulkan_games();
    let self_pid = std::process::id();
    let Ok(rd) = std::fs::read_dir("/proc") else { return out };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if pid == self_pid {
            continue;
        }
        let Ok(raw_exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { continue };
        let raw_s = raw_exe.to_string_lossy();
        let exe = raw_s.strip_suffix(" (deleted)").unwrap_or(&raw_s).to_string();
        if exe.starts_with("/usr/")
            || exe.starts_with("/opt/")
            || exe.contains("/wine")
            || exe.ends_with("-preloader")
            || exe.contains("/synshell/target/")
            || exe.contains("/syngui/target/")
            || exe.contains("/synaptix/target/")
        {
            continue;
        }
        if listed.contains(&exe) || out.iter().any(|(p, _)| *p == exe) {
            continue;
        }
        let Ok(maps) = std::fs::read_to_string(format!("/proc/{pid}/maps")) else { continue };
        if maps.contains("libvulkan.so") && !maps.contains("libVkLayer_NV_dlssnr") {
            out.push((exe, pid));
        }
    }
    out
}

/// Имя игры для окна: файл без пути и расширения (`Fable Return to Albion.x86_64` → `Fable Return to Albion`).
pub fn game_title(exe: &str) -> String {
    let base = std::path::Path::new(exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| exe.to_string());
    for ext in [".x86_64", ".x86", ".bin", ".sh", ".AppImage"] {
        if let Some(b) = base.strip_suffix(ext) {
            return b.to_string();
        }
    }
    base
}
