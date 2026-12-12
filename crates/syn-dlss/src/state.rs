//! Состояние окна DLSS 5: вкладка, снимок состояния помощника и слоя (опрос общей памяти раз в
//! полсекунды), диалоги, профили. Настройки живут в общей памяти — сигналы только перестраивают
//! страницы, когда настройку поменял кто-то другой (dlssnr-shmctl, профиль, сброс).

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use syngui::prelude::*;

use crate::config;
use crate::paths;
use crate::shm::{self, Field, ShmHeader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// Главное: включение, стиль, качество, сила, где работает, профиль игры — без технических полей.
    Simple,
    Rendering,
    Quality,
    Composition,
    Inspect,
    Helper,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Simple, Tab::Rendering, Tab::Quality, Tab::Composition, Tab::Inspect, Tab::Helper];

    pub fn label(self) -> String {
        match self {
            Tab::Simple => t!("Главное"),
            Tab::Rendering => t!("Рендеринг"),
            Tab::Quality => t!("Качество"),
            Tab::Composition => t!("Композиция"),
            Tab::Inspect => t!("Проверка"),
            Tab::Helper => t!("Помощник"),
        }
    }

    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s {
            "simple" => Tab::Simple,
            "rendering" => Tab::Rendering,
            "quality" => Tab::Quality,
            "composition" => Tab::Composition,
            "inspect" => Tab::Inspect,
            "helper" => Tab::Helper,
            _ => return None,
        })
    }
}

/// Слой в игре: кадры идут, слой подключён, но кадров нет (пауза, свёрнуто), или слоя нет.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layer {
    Active,
    Idle,
    #[default]
    None,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub attached: bool,
    /// Общая память другой версии: слой или помощник устарели.
    pub mismatch: Option<u32>,
    pub running: bool,
    pub helper_state: u32,
    pub reason: String,
    pub model_up: bool,
    pub layer: Layer,
    pub game: String,
    pub layer_size: (u32, u32),
    pub layer_reason: String,
    pub helper_frames: u64,
    pub eval_ms: f32,
    pub upload_ms: f32,
    pub readback_ms: f32,
    pub layer_ms: f32,
    pub vram_mb: u32,
    pub features: u32,
    pub dmabuf: bool,
    pub hdr: bool,
    pub model_missing: bool,
    /// Канал держит видеоплеер со своим видеопрофилем: правки идут в него, игры не трогаются.
    pub video: bool,
    /// Канал держит окно виртуальной машины (syn-vm) со своим профилем.
    pub vm: bool,
    /// Модель не поднялась, а видеокарту держат нейросети synaptixd: их id и байты.
    pub vram_hog: Option<(Vec<String>, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    None,
    /// Импорт DLL NGX: `false` — модель DLSS 5 (nvngx_dlssnr.dll и спутники), `true` — модель
    /// Super Resolution (nvngx_dlss.dll).
    Import(bool),
    /// Сохранить нынешние настройки новым пресетом.
    SavePreset,
    RenamePreset(String),
    DeletePreset(String),
    /// Список пресетов: применить, переименовать, удалить.
    Presets,
    /// Редактор прохода (номер с нуля).
    Pass(usize),
}

#[derive(Clone, Copy)]
pub struct St {
    pub tab: RwSignal<Tab>,
    pub status: RwSignal<Status>,
    /// Перестроить страницы настроек (настройку поменяли снаружи).
    pub rev: RwSignal<u64>,
    pub bypass: RwSignal<bool>,
    pub busy: RwSignal<Option<String>>,
    pub toast: RwSignal<Option<(u64, String)>>,
    pub dialog: RwSignal<Dialog>,
    pub reset_open: RwSignal<bool>,
    /// Свои пресеты (файлы в profiles/).
    pub profiles: RwSignal<Vec<String>>,
    /// Выбранный пресет.
    pub preset: RwSignal<config::Preset>,
    /// Настройки разошлись с выбранным пресетом.
    pub modified: RwSignal<bool>,
    /// Проходы поменялись (из окна): список и редактор проходов перестраивают подписи.
    pub pass_rev: RwSignal<u64>,
    /// Редактор прохода перечитывает значения (сброс поля, другой проход).
    pub pass_dlg_rev: RwSignal<u64>,
    pub runner: RwSignal<(String, String)>,
    pub binaries: RwSignal<String>,
    pub window: RwSignal<syngui::window::WindowState>,
    pub theme: RwSignal<String>,
    /// Показаны все вкладки (технические настройки); иначе — только «Главное».
    pub advanced: RwSignal<bool>,
    /// Карточка состояния развёрнута: кадры, время, видеопамять, слой.
    pub details: RwSignal<bool>,
    /// Применён профиль игры (профиль с её именем): правки сохраняются в него, а не в config.ini.
    pub game_profile: RwSignal<Option<String>>,
    /// Linux-игры (Vulkan), в которых слой включён списком.
    pub vulkan_games: RwSignal<Vec<String>>,
    /// Запущенные Vulkan-игры без слоя: путь, pid (опрос раз в 3 с).
    pub untracked_games: RwSignal<Vec<(String, u32)>>,
}

struct Poll {
    blob: String,
    dirty: bool,
    frames: u64,
    first: bool,
    toast_seq: u64,
}

static POLL: Mutex<Poll> = Mutex::new(Poll { blob: String::new(), dirty: false, frames: 0, first: true, toast_seq: 0 });

pub fn header() -> Option<&'static ShmHeader> {
    shm::header()
}

impl St {
    pub fn new() -> Self {
        let ini = config::Ini::load();
        let runner = (ini.get("runner_type").unwrap_or("").to_string(), ini.get("runner_path").unwrap_or("").to_string());
        let binaries = ini.get("binaries").filter(|b| !b.is_empty()).map(str::to_string).unwrap_or_else(|| paths::default_binaries().display().to_string());
        let st = Self {
            tab: use_signal(if ini.get("ui_advanced") == Some("1") { Tab::Rendering } else { Tab::Simple }),
            status: use_signal(Status::default()),
            rev: use_signal(0),
            bypass: use_signal(true),
            busy: use_signal(None),
            toast: use_signal(None),
            dialog: use_signal(Dialog::None),
            reset_open: use_signal(false),
            profiles: use_signal(config::profiles()),
            preset: use_signal(saved_preset(&ini)),
            modified: use_signal(false),
            pass_rev: use_signal(0),
            pass_dlg_rev: use_signal(0),
            runner: use_signal(runner),
            binaries: use_signal(binaries),
            window: use_signal(syngui::window::WindowState::default()),
            theme: use_signal(String::new()),
            advanced: use_signal(ini.get("ui_advanced") == Some("1")),
            details: use_signal(false),
            game_profile: use_signal(std::fs::read_to_string(paths::game_profile_mark()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
            vulkan_games: use_signal(config::vulkan_games()),
            untracked_games: use_signal(Vec::new()),
        };
        // Сохранённые настройки — в общую память до первой страницы: окно открывается на том, что
        // оставил прошлый сеанс (как restoreSettings Qt-окна).
        if let Some(h) = header() {
            // пока видеоплеер держит канал, в общей памяти его видеопрофиль — не перебивать играми
            if config::video_owner(h).is_none() {
                config::restore_after_video(h);
                // игра с профилем ещё идёт — оставить её профиль; ушла — общие настройки
                let live = paths::pid_alive(h.layer_pid.load(std::sync::atomic::Ordering::SeqCst)).then(|| h.game_name());
                match st.game_profile.get_untracked() {
                    Some(g) if live.as_deref() == Some(g.as_str()) => {
                        config::load_profile(h, &g);
                    }
                    _ => {
                        let _ = std::fs::remove_file(paths::game_profile_mark());
                        st.game_profile.set(None);
                        config::apply_settings(h, &ini);
                    }
                }
            }
            st.bypass.set(h.composition_bypass.load(std::sync::atomic::Ordering::SeqCst) != 0);
            POLL.lock().unwrap().blob = config::settings_blob(h);
        }
        st.poll();
        st.refresh_modified();
        st
    }

    /// Опрос раз в полсекунды (в окне; в снимке — один раз в `new`).
    pub fn start(self) {
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            run_on_main_thread(move || self.poll());
        });
    }

    pub fn poll(self) {
        self.poll_games();
        let Some(h) = header() else {
            self.status.set(Status { model_missing: self.model_missing(), ..Status::default() });
            return;
        };
        let mut p = POLL.lock().unwrap();
        let mismatch = (!h.valid()).then(|| h.version.load(std::sync::atomic::Ordering::SeqCst));
        let ld = |a: &std::sync::atomic::AtomicU32| a.load(std::sync::atomic::Ordering::SeqCst);
        let frames = ShmHeader::load64(&h.layer_frames_lo, &h.layer_frames_hi);
        let layer_alive = paths::pid_alive(ld(&h.layer_pid));
        let idle = layer_alive && ld(&h.layer_composition_up) != 0;
        let active = !p.first && idle && frames != p.frames;
        p.frames = frames;
        p.first = false;
        let st = Status {
            attached: true,
            mismatch,
            running: paths::helper_running(),
            helper_state: ld(&h.helper_state),
            reason: h.helper_reason(),
            model_up: ld(&h.model_up) != 0,
            layer: if active { Layer::Active } else if idle { Layer::Idle } else { Layer::None },
            game: if layer_alive { h.game_name() } else { String::new() },
            layer_size: (ld(&h.layer_width), ld(&h.layer_height)),
            layer_reason: if layer_alive { h.layer_reason() } else { String::new() },
            helper_frames: ShmHeader::load64(&h.helper_frames_lo, &h.helper_frames_hi),
            eval_ms: shm::b2f(ld(&h.helper_eval_ms_bits)),
            upload_ms: shm::b2f(ld(&h.helper_upload_ms_bits)),
            readback_ms: shm::b2f(ld(&h.helper_readback_ms_bits)),
            layer_ms: shm::b2f(ld(&h.layer_ms_bits)),
            vram_mb: ld(&h.helper_vram_mb),
            features: ld(&h.helper_features),
            dmabuf: ld(&h.layer_proxy_seq) != 0 && ld(&h.layer_proxy_seq) == ld(&h.proxy_export_seq),
            hdr: ld(&h.hdr_active) != 0,
            model_missing: self.model_missing(),
            video: config::video_owner(h).is_some(),
            vm: config::video_owner_profile(h).is_some_and(|(_, p)| p == config::Profile::Vm),
            vram_hog: None,
        };
        let mut st = st;
        if st.running && !st.model_up && st.helper_state == shm::HELPER_MODEL_FAILED {
            st.vram_hog = vram_hog_cached();
        }
        if self.status.get_untracked() != st {
            self.status.set(st);
        }
        if mismatch.is_some() {
            return; // в чужую раскладку ничего не сохраняем
        }
        if config::restore_after_video(h) {
            tracing::info!("видеоплеер закрылся, не вернув настройки игр — вернул из config.ini");
        }
        drop(p);
        self.follow_game(h);
        let mut p = POLL.lock().unwrap();
        let blob = config::settings_blob(h);
        if blob != p.blob {
            // настройку поменяли не из окна — страницы перечитывают значения
            p.blob = blob;
            p.dirty = true;
            self.bypass.set(ld(&h.composition_bypass) != 0);
            self.rev.update(|r| *r += 1);
            self.pass_rev.update(|r| *r += 1);
            drop(p);
            self.refresh_modified();
            p = POLL.lock().unwrap();
        }
        if p.dirty {
            p.dirty = false;
            drop(p);
            self.save();
        }
    }

    /// Vulkan-игры без слоя — не чаще раза в 3 с (обход /proc).
    fn poll_games(self) {
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        {
            let mut l = LAST.lock().unwrap();
            if l.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                return;
            }
            *l = Some(std::time::Instant::now());
        }
        let found = config::vulkan_games_without_layer();
        if self.untracked_games.get_untracked() != found {
            self.untracked_games.set(found);
        }
    }

    /// Включить слой для Linux-игры (с её следующего запуска).
    pub fn add_vulkan_game(self, exe: &str) {
        let mut list = config::vulkan_games();
        if !list.iter().any(|g| g == exe) {
            list.push(exe.to_string());
        }
        match config::set_vulkan_games(&list) {
            Ok(()) => {
                self.vulkan_games.set(list);
                self.untracked_games.update(|v| v.retain(|(p, _)| p != exe));
                self.toast(t!("DLSS 5 включён для «{g}» — перезапустите игру", g = config::game_title(exe)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.toast(t!("Настройки загрузчика Vulkan заняты другой программой (vkconfig): {p}", p = e))
            }
            Err(e) => self.toast(t!("Не удалось включить: {e}", e = e)),
        }
    }

    pub fn remove_vulkan_game(self, exe: &str) {
        let mut list = config::vulkan_games();
        list.retain(|g| g != exe);
        match config::set_vulkan_games(&list) {
            Ok(()) => self.vulkan_games.set(list),
            Err(e) => self.toast(t!("Не удалось убрать: {e}", e = e)),
        }
    }

    /// Выбрать исполняемый файл Linux-игры.
    pub fn pick_vulkan_game(self) {
        let start = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Storage/Games");
        std::thread::spawn(move || {
            let r = syn_system::portal_files::pick(&t!("Исполняемый файл игры"), false, &start, &[]);
            run_on_main_thread(move || match r {
                Ok(Some(p)) => {
                    let p = p.canonicalize().unwrap_or(p);
                    self.add_vulkan_game(&p.display().to_string());
                }
                Ok(None) => {}
                Err(e) => self.toast(t!("Окно выбора файла недоступно: {e}", e = e)),
            });
        });
    }

    /// Запись настройки из окна: в общую память сразу, в config.ini — с ближайшим опросом.
    pub fn write(self, f: Field, raw: u32, latch: bool) {
        let Some(h) = header() else { return };
        if h.get(f) == raw {
            return;
        }
        h.set(f, raw, latch);
        self.touched(h);
    }

    /// После правки из окна: отпечаток, сохранение с опросом, признак «пресет изменён».
    fn touched(self, h: &ShmHeader) {
        {
            let mut p = POLL.lock().unwrap();
            p.blob = config::settings_blob(h);
            p.dirty = true;
        }
        self.refresh_modified();
    }

    /// Сравнить «вид» с выбранным пресетом (пресет считается один раз, до смены).
    pub fn refresh_modified(self) {
        static CACHE: Mutex<Option<(config::Preset, Option<Vec<(String, String)>>)>> = Mutex::new(None);
        let Some(h) = header() else { return };
        let preset = self.preset.get_untracked();
        let mut c = CACHE.lock().unwrap();
        if c.as_ref().map(|(p, _)| p) != Some(&preset) {
            *c = Some((preset.clone(), preset.ini().map(|i| config::preset_look(&i))));
        }
        let modified = match &c.as_ref().unwrap().1 {
            Some(look) => config::look_pairs(h) != *look,
            None => false,
        };
        if self.modified.get_untracked() != modified {
            self.modified.set(modified);
        }
    }

    /// Пресет на диске поменялся (сохранили поверх): пересчитать его «вид».
    fn preset_changed(self) {
        let p = self.preset.get_untracked();
        self.preset.set(config::Preset::None);
        self.refresh_modified();
        self.preset.set(p);
        self.refresh_modified();
    }

    /// Переопределения прохода: маска и значение, `tuningSeq` (модель читает их при создании функции).
    pub fn write_pass(self, pass: usize, bit: u32, on: bool, field: Option<(crate::shm::PassField, u32)>) {
        use std::sync::atomic::Ordering::SeqCst;
        let Some(h) = header() else { return };
        let pc = &h.pass[pass.min(shm::MAX_PASSES - 1)];
        if let Some((f, raw)) = field {
            f(pc).store(raw, SeqCst);
        }
        let mask = pc.override_mask.load(SeqCst);
        pc.override_mask.store(if on { mask | bit } else { mask & !bit }, SeqCst);
        h.bump_tuning();
        self.touched(h);
        self.pass_rev.update(|r| *r += 1);
    }

    /// Изменить список проходов (добавить, убрать, переставить) и перестроить страницы.
    fn passes_op(self, f: impl FnOnce(&ShmHeader)) {
        let Some(h) = header() else { return };
        f(h);
        self.touched(h);
        self.pass_rev.update(|r| *r += 1);
        self.rev.update(|r| *r += 1);
    }

    /// Новый проход в конце: копия `copy_of` (встаёт сразу за ним) или чистый.
    pub fn add_pass(self, copy_of: Option<usize>) {
        let mut ok = true;
        self.passes_op(|h| ok = h.pass_insert(copy_of.map(|c| c + 1).unwrap_or(shm::MAX_PASSES), copy_of));
        if !ok {
            self.toast(t!("Проходов уже {n} — это предел", n = shm::MAX_PASSES));
        }
    }

    pub fn remove_pass(self, i: usize) {
        self.passes_op(|h| h.pass_remove(i));
        if let Dialog::Pass(_) = self.dialog.get_untracked() {
            self.dialog.set(Dialog::None);
        }
    }

    pub fn move_pass(self, i: usize, up: bool) {
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        if let Some(j) = j {
            self.passes_op(|h| h.pass_swap(i, j));
        }
    }

    /// Проход `i` снова как общие настройки.
    pub fn clear_pass(self, i: usize) {
        self.passes_op(|h| {
            h.pass_clear(i);
            h.bump_tuning();
        });
        self.pass_dlg_rev.update(|r| *r += 1);
    }

    /// Один проход без своих значений.
    pub fn reset_passes(self) {
        self.passes_op(|h| {
            h.passes_reset();
            h.pass_average.store(0, std::sync::atomic::Ordering::SeqCst);
        });
        self.toast(t!("Проходы сброшены: один, как общие настройки"));
    }

    /// Сбросить группу настроек к значениям по умолчанию.
    pub fn reset_keys(self, keys: &[&str], what: &str) {
        let Some(h) = header() else { return };
        if config::reset_keys(h, keys) {
            self.reloaded();
            self.toast(t!("«{g}» — по умолчанию", g = what));
        } else {
            self.toast(t!("«{g}» и так по умолчанию", g = what));
        }
    }

    /// После массовой перемены (профиль, сброс): страницы перечитываются, файл сохраняется.
    pub fn reloaded(self) {
        if let Some(h) = header() {
            let mut p = POLL.lock().unwrap();
            p.blob = config::settings_blob(h);
            p.dirty = true;
            self.bypass.set(h.composition_bypass.load(std::sync::atomic::Ordering::SeqCst) != 0);
        }
        self.refresh_pages();
    }

    /// Страницы, проходы и признак «изменён» — заново (настройки сменились целиком).
    pub fn refresh_pages(self) {
        self.rev.update(|r| *r += 1);
        self.pass_rev.update(|r| *r += 1);
        self.pass_dlg_rev.update(|r| *r += 1);
        self.refresh_modified();
    }

    pub fn save(self) {
        let (rt, rp) = self.runner.get_untracked();
        // profile= — путь к своему пресету (как у Qt-окна), preset= — встроенный
        let (profile, builtin) = match self.preset.get_untracked() {
            config::Preset::User(n) => (config::profile_path(&n).display().to_string(), String::new()),
            config::Preset::Builtin(id) => (String::new(), id.to_string()),
            config::Preset::None => (String::new(), String::new()),
        };
        let h = header();
        // видеоплеер держит канал: в общей памяти видеопрофиль — он и сохраняется, config.ini игр не трогаем
        let video = h.filter(|h| config::video_owner(h).is_some());
        // у игры свой профиль — правки в него
        let game = if video.is_none() { self.game_profile.get_untracked() } else { None };
        let adv = if self.advanced.get_untracked() { "1" } else { "0" }.to_string();
        let own = video.is_some() || game.is_some();
        config::save_config(if own { None } else { h }, &[("runner_type", rt), ("runner_path", rp), ("profile", profile), ("preset", builtin), ("ui_advanced", adv)]);
        if let Some(h) = video {
            config::save_owner_profile(h);
        } else if let (Some(h), Some(g)) = (h, game) {
            if let Err(e) = config::save_profile(h, &g) {
                tracing::warn!("профиль игры «{g}»: {e}");
            }
        }
    }

    /// Профиль игры: появилась игра, у которой есть профиль с её именем, — применить; игра ушла —
    /// вернуть общие настройки (config.ini). Видеоплеер не трогается — у него свой профиль.
    fn follow_game(self, h: &ShmHeader) {
        let ld = |a: &std::sync::atomic::AtomicU32| a.load(std::sync::atomic::Ordering::SeqCst);
        let alive = paths::pid_alive(ld(&h.layer_pid));
        let game = if alive && config::video_owner(h).is_none() { h.game_name() } else { String::new() };
        let cur = self.game_profile.get_untracked();
        match cur {
            Some(g) if g != game => {
                self.game_profile.set(None);
                let _ = std::fs::remove_file(paths::game_profile_mark());
                // в config.ini — общие настройки, профиль игры уже сохранён
                config::apply_if_changed(h, &config::Ini::load());
                POLL.lock().unwrap().blob = config::settings_blob(h);
                self.refresh_pages();
                self.follow_game(h);
            }
            None if !game.is_empty() && config::profile_path(&game).is_file() => {
                // правки до этой минуты — общие
                self.save();
                config::load_profile(h, &game);
                POLL.lock().unwrap().blob = config::settings_blob(h);
                let _ = std::fs::write(paths::game_profile_mark(), &game);
                self.game_profile.set(Some(game.clone()));
                self.refresh_pages();
                self.toast(t!("Свои настройки игры «{g}»", g = game));
            }
            _ => {}
        }
    }

    /// Запомнить нынешние настройки для игры, что сейчас со слоем.
    pub fn save_game_profile(self) {
        let Some(h) = header() else { return };
        let game = self.status.get_untracked().game;
        if game.is_empty() {
            return;
        }
        match config::save_profile(h, &game) {
            Ok(()) => {
                let _ = std::fs::write(paths::game_profile_mark(), &game);
                self.game_profile.set(Some(game.clone()));
                self.profiles.set(config::profiles());
                self.toast(t!("Настройки сохранены для «{g}»", g = game));
            }
            Err(e) => self.toast(t!("Профиль не сохранён: {e}", e = e)),
        }
    }

    /// Убрать профиль игры: снова общие настройки.
    pub fn forget_game_profile(self) {
        let Some(g) = self.game_profile.get_untracked() else { return };
        let _ = std::fs::remove_file(config::profile_path(&g));
        let _ = std::fs::remove_file(paths::game_profile_mark());
        self.game_profile.set(None);
        self.profiles.set(config::profiles());
        if let Some(h) = header() {
            config::apply_if_changed(h, &config::Ini::load());
        }
        self.reloaded();
        self.toast(t!("Игра «{g}» снова на общих настройках", g = g));
    }

    pub fn toast(self, text: impl Into<String>) {
        let id = {
            let mut p = POLL.lock().unwrap();
            p.toast_seq += 1;
            p.toast_seq
        };
        self.toast.set(Some((id, text.into())));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(4500));
            run_on_main_thread(move || {
                if self.toast.get_untracked().map(|(i, _)| i) == Some(id) {
                    self.toast.set(None);
                }
            });
        });
    }

    pub fn binaries_dir(self) -> PathBuf {
        PathBuf::from(self.binaries.get_untracked())
    }

    /// Модель DLSS Super Resolution в каталоге моделей.
    pub fn sr_model(self) -> PathBuf {
        self.binaries_dir().join(SR_DLL)
    }

    /// Импорт модели SR рядом с моделью DLSS 5: nvngx_dlss.dll (видео и помощник) и
    /// libnvidia-ngx-dlss.so.* (игры — увеличивает сам слой). Можно указать файл или каталог, в том
    /// числе распакованный DLSS SDK: обе модели ищутся внутри.
    pub fn import_sr(self, src: &str) {
        let src = PathBuf::from(src.trim());
        let (dll, so) = locate_sr(&src);
        if dll.is_none() && so.is_none() {
            return self.toast(t!("Нет {f} и {l}* в {p}", f = SR_DLL, l = SR_LINUX_PREFIX, p = src.display()));
        }
        let dest = paths::default_binaries();
        if let Err(e) = std::fs::create_dir_all(&dest) {
            return self.toast(t!("Не создать {p}: {e}", p = dest.display(), e = e));
        }
        let copy = |from: &std::path::Path, name: &str| -> std::io::Result<()> {
            let tmp = dest.join(format!(".{name}.new"));
            std::fs::copy(from, &tmp)?;
            std::fs::rename(&tmp, dest.join(name))
        };
        let mut done = Vec::new();
        if let Some(d) = &dll {
            if let Err(e) = copy(d, SR_DLL) {
                return self.toast(t!("Не скопировать {f}: {e}", f = SR_DLL, e = e));
            }
            if let Some(dir) = d.parent() {
                let lic = dir.join("nvngx_dlss.license.txt");
                if lic.is_file() {
                    let _ = std::fs::copy(&lic, dest.join("nvngx_dlss.license.txt"));
                }
            }
            done.push(format!("{SR_DLL} {}", dll_version(&dest.join(SR_DLL)).unwrap_or_default()));
        }
        if let Some(f) = &so {
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // одна версия: NGX берёт любую подходящую, старая рядом только путает
            if let Ok(rd) = std::fs::read_dir(&dest) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if n.starts_with(SR_LINUX_PREFIX) && n != name {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            if let Err(e) = copy(f, &name) {
                return self.toast(t!("Не скопировать {f}: {e}", f = name, e = e));
            }
            done.push(name);
        }
        if self.binaries.get_untracked() != dest.display().to_string() {
            self.binaries.set(dest.display().to_string());
            let mut ini = config::Ini::load();
            ini.set("binaries", dest.display().to_string());
            let _ = ini.save_to(&paths::config_file(), "");
        }
        self.save();
        self.dialog.set(Dialog::None);
        let list = done.join(", ");
        // помощник грузит модель SR один раз — новую увидит после перезапуска; игры — со следующего запуска
        self.toast(if self.status.get_untracked().running {
            t!("Подключено: {l} — перезапустите помощник; игры увидят модель со следующего запуска", l = list)
        } else {
            t!("Подключено: {l}", l = list)
        });
        self.rev.update(|r| *r += 1);
    }

    /// Поиск nvngx_dlss.dll в играх и загрузках: самая новая версия — в поле импорта.
    pub fn search_sr_model(self, found: RwSignal<String>, typed: RwSignal<String>) {
        self.busy.set(Some(t!("Ищу nvngx_dlss.dll в играх и загрузках…")));
        std::thread::spawn(move || {
            let list = find_sr_models();
            run_on_main_thread(move || {
                self.busy.set(None);
                match list.first() {
                    Some((p, v)) => {
                        let s = p.display().to_string();
                        typed.set(s.clone());
                        found.set(s);
                        self.toast(t!("Найдено файлов: {n}; подставлен самый новый — {v}", n = list.len(), v = v));
                    }
                    None => self.toast(t!("nvngx_dlss.dll не нашлась — укажите файл вручную")),
                }
            });
        });
    }

    pub fn model_missing(self) -> bool {
        !self.binaries_dir().join("nvngx_dlssnr.dll").is_file()
    }

    /// `dlssnr-helper start|stop` в отдельном потоке: запуск поднимает префикс Wine и может идти минуту.
    pub fn helper(self, cmd: &'static str) {
        let Some(cli) = paths::helper_cli() else {
            self.toast(t!("Не найдена команда dlssnr-helper"));
            return;
        };
        if let Some(h) = header() {
            h.quit.store(if cmd == "stop" { 1 } else { 0 }, std::sync::atomic::Ordering::SeqCst);
        }
        self.save();
        self.busy.set(Some(if cmd == "stop" { t!("Остановка помощника…") } else { t!("Запуск помощника…") }));
        std::thread::spawn(move || {
            let out = std::process::Command::new(&cli).arg(cmd).output();
            run_on_main_thread(move || {
                self.busy.set(None);
                match out {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        let err = String::from_utf8_lossy(&o.stderr);
                        let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                        self.toast(t!("dlssnr-helper {c}: {e}", c = cmd, e = line));
                    }
                    Err(e) => self.toast(t!("dlssnr-helper {c}: {e}", c = cmd, e = e)),
                }
                self.poll();
            });
        });
    }

    pub fn restart_helper(self) {
        let Some(cli) = paths::helper_cli() else { return self.toast(t!("Не найдена команда dlssnr-helper")) };
        self.save();
        self.busy.set(Some(t!("Перезапуск помощника…")));
        std::thread::spawn(move || {
            let _ = std::process::Command::new(&cli).arg("stop").output();
            if let Some(h) = header() {
                h.quit.store(0, std::sync::atomic::Ordering::SeqCst);
            }
            let out = std::process::Command::new(&cli).arg("start").output();
            run_on_main_thread(move || {
                self.busy.set(None);
                if !matches!(out, Ok(ref o) if o.status.success()) {
                    self.toast(t!("Помощник не запустился — подробности в журнале"));
                }
                self.poll();
            });
        });
    }

    pub fn set_runner(self, kind: &str, path: &str) {
        self.runner.set((kind.to_string(), path.to_string()));
        self.save();
    }

    /// Копирование DLL NGX из каталога пользователя — как `dlssnr-helper import-binaries`. Можно
    /// указать и сам файл nvngx_dlssnr.dll — берётся его каталог.
    pub fn import(self, src: &str) {
        let mut src = PathBuf::from(src.trim());
        if src.is_file() {
            if let Some(d) = src.parent() {
                src = d.to_path_buf();
            }
        }
        let dest = paths::default_binaries();
        if !src.is_dir() {
            return self.toast(t!("Каталог не найден: {p}", p = src.display()));
        }
        if let Err(e) = std::fs::create_dir_all(&dest) {
            return self.toast(t!("Не создать {p}: {e}", p = dest.display(), e = e));
        }
        let mut copied = Vec::new();
        let mut failed = Vec::new();
        let mut names: Vec<String> = std::fs::read_dir(&src)
            .map(|rd| rd.flatten().filter(|e| e.path().is_file()).filter_map(|e| e.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort();
        for name in names {
            let l = name.to_lowercase();
            let wanted = l == "nvngx_dlssnr.dll"
                || l == "nvngx.dll"
                || l == "nvapi64.dll"
                || (l.starts_with("sl.") && l.ends_with(".dll"))
                || l.ends_with(".license.txt");
            if !wanted {
                continue;
            }
            let target = dest.join(&name);
            let tmp = dest.join(format!(".{name}.new"));
            match std::fs::copy(src.join(&name), &tmp).and_then(|_| std::fs::rename(&tmp, &target)) {
                Ok(()) => copied.push(name),
                Err(_) => failed.push(name),
            }
        }
        if copied.is_empty() {
            return self.toast(t!("В каталоге нет DLL NVIDIA NGX — нужен каталог с nvngx_dlssnr.dll"));
        }
        self.binaries.set(dest.display().to_string());
        let mut ini = config::Ini::load();
        ini.set("binaries", dest.display().to_string());
        let _ = ini.save_to(&paths::config_file(), "");
        self.save();
        self.dialog.set(Dialog::None);
        let has_model = dest.join("nvngx_dlssnr.dll").is_file();
        let msg = if !failed.is_empty() {
            t!("Скопировано: {ok}; не удалось: {bad}", ok = copied.join(", "), bad = failed.join(", "))
        } else if !has_model {
            t!("Скопировано: {ok}. nvngx_dlssnr.dll среди них нет — нейрорендеринг выключен", ok = copied.join(", "))
        } else if self.status.get_untracked().running {
            t!("Модель импортирована — перезапустите помощник")
        } else {
            t!("Модель импортирована — запустите помощник")
        };
        self.toast(msg);
        self.poll();
    }

    /// Поиск модели в играх Steam: найдена — в поле импорта.
    pub fn search_model(self, found: RwSignal<String>, typed: RwSignal<String>) {
        self.busy.set(Some(t!("Ищу nvngx_dlssnr.dll в играх Steam и загрузках…")));
        std::thread::spawn(move || {
            let list = find_models();
            run_on_main_thread(move || {
                self.busy.set(None);
                match list.first() {
                    Some(d) => {
                        let p = d.display().to_string();
                        typed.set(p.clone());
                        found.set(p);
                        if list.len() > 1 {
                            self.toast(t!("Найдено каталогов: {n}; подставлен первый", n = list.len()));
                        }
                    }
                    None => self.toast(t!("nvngx_dlssnr.dll не нашлась ни в играх Steam, ни в загрузках — укажите файл вручную")),
                }
            });
        });
    }

    /// Выгрузить модели synaptixd с видеокарты и перезапустить помощник.
    pub fn free_vram(self, models: Vec<String>) {
        self.busy.set(Some(t!("Освобождаю видеопамять…")));
        std::thread::spawn(move || {
            let r = (|| -> std::result::Result<(), String> {
                let mut c = synaptixd::Client::connect().map_err(|e| e.to_string())?;
                for id in &models {
                    c.unload(id).map_err(|e| format!("{id}: {e}"))?;
                }
                Ok(())
            })();
            run_on_main_thread(move || {
                self.busy.set(None);
                match r {
                    Ok(()) => self.restart_helper(),
                    Err(e) => self.toast(t!("synaptixd не выгрузил модели: {e}", e = e)),
                }
            });
        });
    }

    pub fn reset_all(self) {
        if let Some(h) = header() {
            h.reset_settings();
        }
        self.preset.set(config::Preset::Builtin("standard"));
        self.reloaded();
        self.save();
        self.toast(t!("Настройки сброшены"));
    }

    /// Применить пресет (служебные настройки — включение, клавиша, сравнение — не меняются).
    pub fn apply_preset(self, p: config::Preset) {
        let Some(h) = header() else { return };
        let Some(ini) = p.ini() else {
            self.profiles.set(config::profiles());
            return self.toast(t!("Пресет не найден"));
        };
        config::apply_preset(h, &ini);
        self.preset.set(p);
        self.reloaded();
        self.save();
    }

    /// Вернуть настройки выбранного пресета (отменить правки после него).
    pub fn revert_preset(self) {
        self.apply_preset(self.preset.get_untracked());
        self.toast(t!("Правки отменены — снова как в пресете"));
    }

    /// Сохранить нынешние настройки новым пресетом (или поверх своего с тем же именем).
    pub fn save_preset(self, name: &str) {
        let name = name.trim();
        let Some(h) = header() else { return };
        if name.is_empty() {
            return self.toast(t!("Введите название пресета"));
        }
        match config::save_profile(h, name) {
            Ok(()) => {
                self.profiles.set(config::profiles());
                self.preset.set(config::Preset::User(name.to_string()));
                self.preset_changed();
                self.save();
                self.dialog.set(Dialog::None);
                self.toast(t!("Пресет «{n}» сохранён", n = name));
            }
            Err(e) => self.toast(t!("Пресет не сохранён: {e}", e = e)),
        }
    }

    /// Записать правки в выбранный свой пресет.
    pub fn overwrite_preset(self) {
        if let config::Preset::User(n) = self.preset.get_untracked() {
            let Some(h) = header() else { return };
            match config::save_profile(h, &n) {
                Ok(()) => {
                    self.preset_changed();
                    self.toast(t!("Пресет «{n}» обновлён", n = n));
                }
                Err(e) => self.toast(t!("Пресет не сохранён: {e}", e = e)),
            }
        }
    }

    pub fn rename_preset(self, old: &str, new: &str) {
        let new = new.trim();
        if new.is_empty() {
            return self.toast(t!("Введите название пресета"));
        }
        match config::rename_profile(old, new) {
            Ok(()) => {
                self.profiles.set(config::profiles());
                if self.preset.get_untracked() == config::Preset::User(old.to_string()) {
                    self.preset.set(config::Preset::User(new.to_string()));
                    self.save();
                }
                self.dialog.set(Dialog::Presets);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => self.toast(t!("Пресет «{n}» уже есть", n = new)),
            Err(e) => self.toast(t!("Не переименовать: {e}", e = e)),
        }
    }

    pub fn delete_preset(self, name: &str) {
        let _ = std::fs::remove_file(config::profile_path(name));
        self.profiles.set(config::profiles());
        if self.preset.get_untracked() == config::Preset::User(name.to_string()) {
            self.preset.set(config::Preset::None);
            self.refresh_modified();
            self.save();
        }
        self.dialog.set(Dialog::Presets);
        self.toast(t!("Пресет «{n}» удалён", n = name));
    }
}

/// Пресет из config.ini: `preset=` — встроенный, иначе `profile=` — путь к своему.
fn saved_preset(ini: &config::Ini) -> config::Preset {
    if let Some(id) = ini.get("preset").filter(|s| !s.is_empty()) {
        return config::Preset::parse(&format!("b:{id}"));
    }
    match ini.get("profile").map(profile_name) {
        Some(n) if !n.is_empty() && config::profile_path(&n).is_file() => config::Preset::User(n),
        _ => config::Preset::None,
    }
}

/// Каталоги игр Steam: библиотеки из libraryfolders.vdf и стандартные места.
fn steam_libraries() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let roots = [home.join(".local/share/Steam"), home.join(".steam/root"), home.join(".steam/steam")];
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        let p = p.canonicalize().unwrap_or(p);
        if p.is_dir() && !out.contains(&p) {
            out.push(p);
        }
    };
    for r in &roots {
        push(r.join("steamapps/common"));
        if let Ok(vdf) = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")) {
            for line in vdf.lines() {
                let l = line.trim();
                if let Some(rest) = l.strip_prefix("\"path\"") {
                    let p = rest.trim().trim_matches('"').replace("\\\\", "/");
                    push(PathBuf::from(p).join("steamapps/common"));
                }
            }
        }
    }
    out
}

/// Найти nvngx_dlssnr.dll в играх Steam и в загрузках (не глубже 6 уровней) — каталоги с моделью.
/// Модель DLSS Super Resolution.
pub const SR_DLL: &str = "nvngx_dlss.dll";
/// Модель DLSS Super Resolution для Linux (слой в играх): libnvidia-ngx-dlss.so.<версия>.
pub const SR_LINUX_PREFIX: &str = "libnvidia-ngx-dlss.so.";

/// Первый файл, имя которого подходит, в каталоге и его подкаталогах до глубины `depth`.
fn find_file(dir: &std::path::Path, depth: u32, want: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            dirs.push(e.path());
        } else if want(&e.file_name().to_string_lossy()) {
            return Some(e.path());
        }
    }
    if depth == 0 {
        return None;
    }
    dirs.sort();
    dirs.iter().find_map(|d| find_file(d, depth - 1, want))
}

/// Модели SR по указанному файлу или каталогу: (nvngx_dlss.dll, libnvidia-ngx-dlss.so.*). Каталог
/// ищется вглубь; Linux-модель — ещё и рядом (lib/Windows_x86_64/rel → lib/Linux_x86_64/rel в SDK).
pub fn locate_sr(src: &std::path::Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let root = if src.is_dir() { src.to_path_buf() } else { src.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let is_dll = |n: &str| n.eq_ignore_ascii_case(SR_DLL);
    let is_so = |n: &str| n.starts_with(SR_LINUX_PREFIX);
    // в самом каталоге, затем у родителя и деда (соседние ветки SDK)
    let near = |want: &dyn Fn(&str) -> bool| {
        find_file(&root, 4, want)
            .or_else(|| root.parent().and_then(|p| find_file(p, 4, want)))
            .or_else(|| root.parent().and_then(|p| p.parent()).and_then(|p| find_file(p, 4, want)))
    };
    let dll = if src.is_file() && is_dll(&name) { Some(src.to_path_buf()) } else { near(&is_dll) };
    let so = if src.is_file() && is_so(&name) { Some(src.to_path_buf()) } else { near(&is_so) };
    (dll, so)
}

/// Модель SR для Linux в каталоге моделей.
pub fn sr_linux_model(dir: &std::path::Path) -> Option<PathBuf> {
    find_file(dir, 0, &|n| n.starts_with(SR_LINUX_PREFIX))
}

/// Версия PE-файла из его ресурса (FileVersion), например «310.8.0.0».
pub fn dll_version(path: &std::path::Path) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    let key: Vec<u8> = "FileVersion".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let mut i = b.windows(key.len()).position(|w| w == key.as_slice())? + key.len();
    // после имени — нули выравнивания, затем значение UTF-16 до нуля
    while i + 1 < b.len() && b[i] == 0 && b[i + 1] == 0 {
        i += 2;
    }
    let mut v = String::new();
    while i + 1 < b.len() {
        let c = u16::from_le_bytes([b[i], b[i + 1]]);
        if c == 0 {
            break;
        }
        v.push(char::from_u32(c as u32)?);
        i += 2;
    }
    let v = v.trim().replace(',', ".").replace(' ', "");
    (!v.is_empty()).then_some(v)
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// nvngx_dlss.dll в играх (Steam, ~/Storage/Games) и загрузках — по убыванию версии.
pub fn find_sr_models() -> Vec<(PathBuf, String)> {
    fn walk(dir: &std::path::Path, depth: u32, out: &mut Vec<PathBuf>) {
        if depth > 8 || out.len() >= 200 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&e.path(), depth + 1, out);
            } else if e.file_name().to_string_lossy().eq_ignore_ascii_case(SR_DLL) {
                out.push(e.path());
            }
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut roots = steam_libraries();
    for d in ["Downloads", "Загрузки", "Storage/Games", "Games"] {
        roots.push(home.join(d));
    }
    let own = paths::default_binaries().join(SR_DLL);
    let mut files = Vec::new();
    for r in roots {
        walk(&r, 0, &mut files);
    }
    files.retain(|f| f != &own);
    files.sort();
    files.dedup();
    let mut out: Vec<(PathBuf, String)> = files.into_iter().map(|f| {
        let v = dll_version(&f).unwrap_or_default();
        (f, v)
    }).collect();
    out.sort_by(|a, b| version_key(&b.1).cmp(&version_key(&a.1)));
    out
}

pub fn find_models() -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, depth: u32, out: &mut Vec<PathBuf>) {
        if depth > 6 || out.len() >= 20 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&e.path(), depth + 1, out);
            } else if e.file_name().to_string_lossy().eq_ignore_ascii_case("nvngx_dlssnr.dll") {
                out.push(dir.to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut roots = steam_libraries();
    // SDK Streamline и архивы обычно распаковывают в загрузки
    for d in ["Downloads", "Загрузки"] {
        roots.push(home.join(d));
    }
    let own = paths::default_binaries();
    for r in roots {
        walk(&r, 0, &mut out);
    }
    // свой каталог импорта — не находка
    out.retain(|d| d != &own);
    out
}

/// [`synaptixd_vram`] не чаще раза в 5 с (опрос окна — дважды в секунду); меньше 2 ГБ — не мешает.
fn vram_hog_cached() -> Option<(Vec<String>, u64)> {
    static CACHE: Mutex<Option<(std::time::Instant, Option<(Vec<String>, u64)>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(5) {
            return v.clone();
        }
    }
    let v = synaptixd_vram().filter(|(_, b)| *b >= 2 << 30);
    *c = Some((std::time::Instant::now(), v.clone()));
    v
}

/// Модели synaptixd на видеокарте: id и сколько держат (байты).
pub fn synaptixd_vram() -> Option<(Vec<String>, u64)> {
    let mut c = synaptixd::Client::connect().ok()?;
    let list = c.list().ok()?;
    let models: Vec<_> = list
        .into_iter()
        .filter(|m| m.state == synaptixd::LoadState::Loaded && m.device == Some(synaptixd::DeviceKind::Cuda) && m.vram_bytes > 0)
        .collect();
    let bytes = models.iter().map(|m| m.vram_bytes).sum();
    Some((models.into_iter().map(|m| m.id).collect(), bytes))
}

/// `profile=` в config.ini хранит путь к файлу профиля (как Qt-окно) — показывается имя.
fn profile_name(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Открыть каталог или файл в программе по умолчанию.
pub fn open_path(p: &std::path::Path) {
    if p.extension().is_none() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Err(e) = std::process::Command::new("xdg-open").arg(p).spawn() {
        tracing::warn!("xdg-open {}: {e}", p.display());
    }
}

/// Выбор каталога: портал (в synshell — окно Проводника), без него — kdialog или zenity. Блокирующий.
pub fn pick_dir(start: &std::path::Path) -> Option<String> {
    match syn_system::portal_files::pick(&t!("Каталог с DLL NVIDIA NGX"), true, start, &[]) {
        Ok(p) => return p.map(|p| p.display().to_string()),
        Err(e) => tracing::info!("портал выбора файлов: {e} — kdialog/zenity"),
    }
    let start = start.display().to_string();
    let out = if paths::which("kdialog").is_some() {
        std::process::Command::new("kdialog").args(["--getexistingdirectory", &start]).output().ok()?
    } else if paths::which("zenity").is_some() {
        std::process::Command::new("zenity").args(["--file-selection", "--directory", &format!("--filename={start}/")]).output().ok()?
    } else {
        return None;
    };
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    #[test]
    fn locate_sr_in_sdk() {
        let t = std::env::temp_dir().join(format!("sr-sdk-{}", std::process::id()));
        let win = t.join("lib/Windows_x86_64/rel");
        let lin = t.join("lib/Linux_x86_64/rel");
        std::fs::create_dir_all(&win).unwrap();
        std::fs::create_dir_all(&lin).unwrap();
        std::fs::write(win.join("nvngx_dlss.dll"), b"x").unwrap();
        std::fs::write(lin.join("libnvidia-ngx-dlss.so.310.9.16"), b"x").unwrap();
        // каталог SDK — обе
        let (d, s) = super::locate_sr(&t);
        assert_eq!(d.unwrap(), win.join("nvngx_dlss.dll"));
        assert_eq!(s.unwrap(), lin.join("libnvidia-ngx-dlss.so.310.9.16"));
        // сам файл dll — Linux-модель находится рядом
        let (d, s) = super::locate_sr(&win.join("nvngx_dlss.dll"));
        assert!(d.is_some() && s.is_some());
        // сама .so
        let (d, s) = super::locate_sr(&lin.join("libnvidia-ngx-dlss.so.310.9.16"));
        assert!(s.is_some());
        assert!(d.is_some());
        std::fs::remove_dir_all(&t).unwrap();
    }

    /// Живой поиск по библиотекам Steam этой машины: `cargo test -p syn-dlss -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn find_models_live() {
        let found = super::find_models();
        println!("{found:?}");
    }
}
