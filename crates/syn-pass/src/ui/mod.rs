//! Интерфейс «Паролей»: состояние, создание хранилища, разблокировка, каркас
//! окна. Карточки — [`home`], запись — [`record`], редактор — [`editor`],
//! настройки — [`settings`].

mod editor;
mod home;
mod record;
mod settings;

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use synshell_common::link::{self, DeviceKind, Event};
use syngui::async_runtime::run_on_main_thread;
use syngui::overlay::{ControlsSide, SystemWindowControls, WindowDragRegion, WindowResizeRegion};
use syngui::prelude::*;
use syngui::widgets::{EventHook, KeyReply};
use syngui::{GestureDetector, MultilineTextEdit};

use crate::sync::{PeerState, PeerSync};
use crate::vault::{self, Entry, Envelope, Field, Session};
use editor::editor;
use home::main_view;
use settings::settings_view;
use crate::Prefs;

type W = Box<dyn Widget>;

mod ic {
    pub const LOCK: &str = "\u{E897}";
    pub const LOCK_OPEN: &str = "\u{E898}";
    pub const KEY: &str = "\u{E0DA}";
    pub const SHOW: &str = "\u{E8F4}";
    pub const HIDE: &str = "\u{E8F5}";
    pub const COPY: &str = "\u{E14D}";
    pub const PERSON: &str = "\u{E7FD}";
    pub const SEARCH: &str = "\u{E8B6}";
    pub const ADD: &str = "\u{E145}";
    pub const STAR: &str = "\u{E838}";
    pub const STAR_OFF: &str = "\u{E83A}";
    pub const EDIT: &str = "\u{E3C9}";
    pub const DELETE: &str = "\u{E872}";
    pub const BACK: &str = "\u{E5C4}";
    pub const CLOSE: &str = "\u{E5CD}";
    pub const SETTINGS: &str = "\u{E8B8}";
    pub const SYNC: &str = "\u{E627}";
    pub const SYNC_PROBLEM: &str = "\u{E629}";
    pub const PHONE: &str = "\u{E32C}";
    pub const LAPTOP: &str = "\u{E31E}";
    pub const COMPUTER: &str = "\u{E30A}";
    pub const TABLET: &str = "\u{E32F}";
    pub const OPEN: &str = "\u{E89E}";
    pub const ZOOM: &str = "\u{E56B}";
    pub const WEB: &str = "\u{E80B}";
    pub const NOTES: &str = "\u{E26C}";
    pub const REFRESH: &str = "\u{E5D5}";
    pub const REMOVE: &str = "\u{E15B}";
    pub const CHECK: &str = "\u{E5CA}";
    pub const SHIELD: &str = "\u{E32A}";
    pub const DEVICES: &str = "\u{E1B1}";
    pub const QUESTION: &str = "\u{E8FD}";
    pub const FOLDER: &str = "\u{E2C7}";
    pub const NEW_FOLDER: &str = "\u{E2CC}";
    pub const HISTORY: &str = "\u{E889}";
    pub const TREND: &str = "\u{E8E5}";
    pub const LABEL: &str = "\u{E892}";
    pub const TRANSLATE: &str = "\u{E8E2}";
}

/// Открытое хранилище (между потоками: синхронизация и наблюдение за файлом).
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// Последнее действие пользователя, мс (автоблокировка).
static LAST_ACTIVE: AtomicI64 = AtomicI64::new(0);
/// Очередное копирование — отложенная очистка буфера проверяет, что оно последнее.
static CLIP_GEN: AtomicU64 = AtomicU64::new(0);
/// Время изменения файла хранилища, которое мы уже знаем.
static KNOWN_MTIME: Mutex<Option<SystemTime>> = Mutex::new(None);
/// Хранилища на соединённых устройствах (экран создания: «взять оттуда»).
static REMOTE: Mutex<Vec<Envelope>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Setup,
    Locked,
    Open,
}

#[derive(Clone, PartialEq)]
enum Filter {
    All,
    Favorites,
    /// Часто используемые.
    Frequent,
    Recent,
    Group(String),
}

#[derive(Clone, Copy)]
pub struct St {
    phase: RwSignal<Phase>,
    entries: RwSignal<Vec<Entry>>,
    selected: RwSignal<Option<String>>,
    /// Черновик редактора (новая или изменяемая запись).
    draft: RwSignal<Option<Entry>>,
    /// Пересобрать поля редактора (генератор подставил пароль).
    draft_ver: RwSignal<u64>,
    query: RwSignal<String>,
    filter: RwSignal<Filter>,
    /// Раскрытые секреты: «id/pw» — пароль записи, «id/fN» — её поле N.
    shown: RwSignal<HashSet<String>>,
    /// Растёт — поле поиска берёт фокус (Ctrl+F).
    search_focus: RwSignal<u64>,
    /// Новое имя группы, открытой в фильтре (`None` — не переименовывается).
    group_edit: RwSignal<Option<String>>,
    /// Крупный просмотр пароля записи.
    big: RwSignal<Option<String>>,
    toast: RwSignal<String>,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    /// Растёт с каждой ошибкой — поле встряхивается заново.
    shake: RwSignal<u64>,
    pw: RwSignal<String>,
    pw2: RwSignal<String>,
    pw_show: RwSignal<bool>,
    peers: RwSignal<Vec<PeerSync>>,
    linked: RwSignal<Vec<(String, DeviceKind)>>,
    syncing: RwSignal<bool>,
    last_sync: RwSignal<Option<i64>>,
    /// Хранилища на устройствах (имя, вид) — индексы в `REMOTE`.
    remote: RwSignal<Vec<(String, DeviceKind)>>,
    /// Выбрано хранилище с устройства — разблокировка заберёт его.
    adopt: RwSignal<Option<usize>>,
    settings: RwSignal<bool>,
    confirm_delete: RwSignal<bool>,
    gen_open: RwSignal<bool>,
    prefs: RwSignal<Prefs>,
    /// Смена мастер-пароля в настройках.
    chg_open: RwSignal<bool>,
    chg_old: RwSignal<String>,
    chg_new: RwSignal<String>,
    chg_new2: RwSignal<String>,
    /// Секретный вопрос: выбранный из готовых (последний — свой), свой текст, ответ.
    q_pick: RwSignal<usize>,
    q_custom: RwSignal<String>,
    q_answer: RwSignal<String>,
    /// Задаётся вопрос в настройках.
    q_open: RwSignal<bool>,
    /// Вопрос хранилища — виден на экране входа без мастер-пароля.
    lock_question: RwSignal<Option<String>>,
    /// Вход по ответу на вопрос с новым мастер-паролем.
    recovering: RwSignal<bool>,
    /// `[link] clipboard` — общий буфер обмена.
    shared_clip: bool,
    /// Состояние окна (развёрнуто, во весь экран, в фокусе) — для своего заголовка.
    window: RwSignal<syngui::window::WindowState>,
}

fn touch() {
    LAST_ACTIVE.store(vault::now_ms(), Ordering::Relaxed);
}

/// Состояние программы и фоновые потоки — один раз на процесс: спрятанное окно
/// строится заново ([`root`]), а открытое хранилище остаётся.
pub fn setup(window: RwSignal<syngui::window::WindowState>) -> St {
    let (cfg, _) = synshell_common::Config::load();
    let has_vault = vault::vault_path().exists();
    let mut st = state(has_vault, cfg.link.enabled && cfg.link.clipboard);
    st.window = window;
    touch();
    watch_link(st);
    ticker(st);
    if !has_vault {
        find_remote(st);
    } else {
        load_question(st);
    }
    create_effect(move || {
        let t = st.toast.get();
        if !t.is_empty() {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(4500));
                run_on_main_thread(move || {
                    if st.toast.get_untracked() == t {
                        st.toast.set(String::new());
                    }
                });
            });
        }
    });
    // Закрытие прячет окно, только пока хранилище открыто: на экране входа
    // держать программу незачем.
    create_effect(move || {
        let hide = st.phase.get() == Phase::Open && st.prefs.get().keep_open;
        syngui::app::set_hide_on_close(hide);
    });
    st
}

pub fn root(st: St) -> W {
    touch();
    build_root(st)
}

/// Окно закрывают (или прячут): раскрытое на экране — скрыть.
pub fn closing(st: St) -> bool {
    hide_secrets(st);
    st.settings.set(false);
    true
}

fn hide_secrets(st: St) {
    st.shown.set(HashSet::new());
    st.big.set(None);
    st.pw_show.set(false);
}

fn is_shown(st: St, key: &str) -> bool {
    st.shown.get().contains(key)
}

fn toggle_shown(st: St, key: &str) {
    st.shown.update(|s| {
        if !s.remove(key) {
            s.insert(key.to_string());
        }
    });
}

fn state(has_vault: bool, shared_clip: bool) -> St {
    St {
        phase: use_signal(if has_vault { Phase::Locked } else { Phase::Setup }),
        entries: use_signal(Vec::new()),
        selected: use_signal(None),
        draft: use_signal(None),
        draft_ver: use_signal(0),
        query: use_signal(String::new()),
        filter: use_signal(Filter::All),
        shown: use_signal(HashSet::new()),
        search_focus: use_signal(0),
        group_edit: use_signal(None),
        big: use_signal(None),
        toast: use_signal(String::new()),
        busy: use_signal(false),
        error: use_signal(None),
        shake: use_signal(0),
        pw: use_signal(String::new()),
        pw2: use_signal(String::new()),
        pw_show: use_signal(false),
        peers: use_signal(Vec::new()),
        linked: use_signal(Vec::new()),
        syncing: use_signal(false),
        last_sync: use_signal(None),
        remote: use_signal(Vec::new()),
        adopt: use_signal(None),
        settings: use_signal(false),
        confirm_delete: use_signal(false),
        gen_open: use_signal(false),
        prefs: use_signal(Prefs::load()),
        chg_open: use_signal(false),
        chg_old: use_signal(String::new()),
        chg_new: use_signal(String::new()),
        chg_new2: use_signal(String::new()),
        q_pick: use_signal(0),
        q_custom: use_signal(String::new()),
        q_answer: use_signal(String::new()),
        q_open: use_signal(false),
        lock_question: use_signal(None),
        recovering: use_signal(false),
        shared_clip,
        window: use_signal(syngui::window::WindowState { focused: true, ..Default::default() }),
    }
}

// ─── Данные ─────────────────────────────────────────────────────────────────

fn sorted(s: &Session) -> Vec<Entry> {
    let mut v: Vec<Entry> = s.data.live().cloned().collect();
    v.sort_by_key(|e| e.title.to_lowercase());
    v
}

/// Список из открытого хранилища в интерфейс.
fn refresh(st: St) {
    let v = SESSION.lock().unwrap().as_ref().map(sorted).unwrap_or_default();
    if let Some(id) = st.selected.get_untracked() {
        if !v.iter().any(|e| e.id == id) {
            st.selected.set(None);
        }
    }
    // Группа, открытая в фильтре, опустела или переименована.
    if let Filter::Group(g) = st.filter.get_untracked() {
        if !v.iter().any(|e| e.group == g) {
            st.filter.set(Filter::All);
        }
    }
    st.entries.set(v);
}

/// Группы по алфавиту с числом записей.
fn groups(v: &[Entry]) -> Vec<(String, usize)> {
    let mut m = std::collections::BTreeMap::<(String, String), usize>::new();
    for e in v.iter().filter(|e| !e.group.is_empty()) {
        *m.entry((e.group.to_lowercase(), e.group.clone())).or_default() += 1;
    }
    m.into_iter().map(|((_, g), n)| (g, n)).collect()
}

/// Перенести запись в группу (пусто — убрать из группы).
fn set_group(st: St, id: &str, group: &str) {
    mutate(st, |s| {
        if let Some(e) = s.data.entries.iter_mut().find(|e| e.id == id && e.group != group) {
            e.group = group.to_string();
            e.stamp();
        }
    });
}

/// Переименовать группу во всех записях; пустое имя — распустить.
fn rename_group(st: St, from: &str, to: &str) {
    let to = to.trim();
    st.group_edit.set(None);
    if from == to {
        return;
    }
    mutate(st, |s| {
        for e in s.data.entries.iter_mut().filter(|e| !e.deleted && e.group == from) {
            e.group = to.to_string();
            e.stamp();
        }
    });
    st.filter.set(if to.is_empty() { Filter::All } else { Filter::Group(to.to_string()) });
}

/// Записать хранилище на диск.
fn persist(s: &Session) -> anyhow::Result<()> {
    let path = vault::vault_path();
    s.seal()?.write(&path)?;
    *KNOWN_MTIME.lock().unwrap() = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    Ok(())
}

/// Изменить записи, сохранить и разослать.
fn mutate(st: St, f: impl FnOnce(&mut Session)) {
    touch();
    let res = {
        let mut g = SESSION.lock().unwrap();
        let Some(s) = g.as_mut() else { return };
        f(s);
        persist(s)
    };
    if let Err(e) = res {
        st.toast.set(t!("Не сохранено: {e}", e = format!("{:#}", e)));
    }
    refresh(st);
    sync_now(st, false);
}

fn sync_now(st: St, manual: bool) {
    if st.syncing.get_untracked() || st.phase.get_untracked() != Phase::Open {
        return;
    }
    st.syncing.set(true);
    std::thread::spawn(move || {
        // Синхронизация ходит по сети — на копии, чтобы не держать хранилище.
        let copy = SESSION.lock().unwrap().clone();
        let Some(mut copy) = copy else {
            run_on_main_thread(move || st.syncing.set(false));
            return;
        };
        let (peers, changed) = crate::sync::sync_all(&mut copy);
        let mut err = None;
        {
            let mut g = SESSION.lock().unwrap();
            if let Some(s) = g.as_mut() {
                s.absorb_keys(&copy);
                if changed && s.merge(&copy.data) {
                    if let Err(e) = persist(s) {
                        err = Some(format!("{e:#}"));
                    }
                }
            }
        }
        run_on_main_thread(move || {
            st.syncing.set(false);
            st.linked.set(peers.iter().map(|p| (p.name.clone(), p.kind)).collect());
            if manual {
                let msg = if peers.is_empty() {
                    t!("Нет соединённых устройств").to_string()
                } else if let Some(p) = peers.iter().find(|p| p.state == PeerState::OtherPassword) {
                    t!("На «{name}» хранилище с другим мастер-паролем", name = p.name)
                } else {
                    t!("Синхронизировано: {v}", v = names(&peers.iter().map(|p| p.name.clone()).collect::<Vec<_>>()))
                };
                st.toast.set(msg);
            }
            if let Some(e) = err {
                st.toast.set(t!("Не сохранено: {e}", e = e));
            }
            st.peers.set(peers);
            st.last_sync.set(Some(vault::now_ms()));
            refresh(st);
        });
    });
}

/// Файл хранилища изменили снаружи (синхронизация с другого устройства) — влить.
fn reload_from_disk(st: St) {
    let path = vault::vault_path();
    let m = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if m.is_none() || *KNOWN_MTIME.lock().unwrap() == m {
        return;
    }
    *KNOWN_MTIME.lock().unwrap() = m;
    let Ok(Some(env)) = Envelope::read(&path) else { return };
    let mut changed = false;
    {
        let mut g = SESSION.lock().unwrap();
        if let Some(s) = g.as_mut() {
            if let Ok(Some(d)) = s.open_other(&env) {
                changed = s.merge(&d);
                // Файл записала старая программа — группы и поля вернуть.
                let restore = s.data.richer_than(&d);
                // Пришло с паролем, сменённым там, — у нас свой ключ: перешифровать.
                if changed || restore || !s.same_keys(&env) {
                    let _ = persist(s);
                }
            }
        }
    }
    if changed {
        run_on_main_thread(move || refresh(st));
    }
}

/// Автоблокировка, файл хранилища, синхронизация раз в полминуты.
fn ticker(st: St) {
    std::thread::spawn(move || {
        let mut n = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            n += 1;
            let open = SESSION.lock().unwrap().is_some();
            if !open {
                continue;
            }
            reload_from_disk(st);
            run_on_main_thread(move || {
                let mins = st.prefs.get_untracked().autolock_min;
                let idle = vault::now_ms() - LAST_ACTIVE.load(Ordering::Relaxed);
                if mins > 0 && idle > mins as i64 * 60_000 && st.phase.get_untracked() == Phase::Open {
                    lock(st);
                    // Спрятанной программе с закрытым хранилищем делать нечего.
                    if !syngui::app::main_window_visible() {
                        std::process::exit(0);
                    }
                    st.toast.set(t!("Заблокировано: долго без действий").into());
                } else if n % 15 == 0 {
                    sync_now(st, false);
                }
            });
        }
    });
}

/// События synlink: устройство соединилось — синхронизироваться.
fn watch_link(st: St) {
    std::thread::spawn(move || loop {
        if let Ok(events) = link::Client::connect().and_then(|c| c.subscribe()) {
            for ev in events {
                match ev {
                    Ok(Event::Connected { .. }) | Ok(Event::Disconnected { .. }) => run_on_main_thread(move || {
                        let linked = crate::sync::connected().into_iter().map(|p| (p.name, p.kind)).collect();
                        st.linked.set(linked);
                        match st.phase.get_untracked() {
                            Phase::Open => sync_now(st, false),
                            Phase::Setup => find_remote(st),
                            Phase::Locked => {}
                        }
                    }),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    });
    std::thread::spawn(move || {
        let linked: Vec<(String, DeviceKind)> = crate::sync::connected().into_iter().map(|p| (p.name, p.kind)).collect();
        run_on_main_thread(move || st.linked.set(linked));
    });
}

/// Есть ли хранилища на соединённых устройствах (для первого запуска).
fn find_remote(st: St) {
    std::thread::spawn(move || {
        let mut found = Vec::new();
        let mut envs = Vec::new();
        for p in crate::sync::connected() {
            if let Some(env) = crate::sync::peer_envelope(&p) {
                found.push((p.name.clone(), p.kind));
                envs.push(env);
            }
        }
        *REMOTE.lock().unwrap() = envs;
        run_on_main_thread(move || st.remote.set(found));
    });
}

fn fail(st: St, msg: impl Into<String>) {
    st.error.set(Some(msg.into()));
    st.shake.update(|n| *n += 1);
}

fn unlock(st: St) {
    if st.busy.get_untracked() {
        return;
    }
    let pw = st.pw.get_untracked();
    if pw.is_empty() {
        return fail(st, t!("Введите мастер-пароль"));
    }
    let adopt = st.adopt.get_untracked();
    st.busy.set(true);
    st.error.set(None);
    std::thread::spawn(move || {
        let env = match adopt {
            Some(i) => REMOTE.lock().unwrap().get(i).cloned().map(Ok),
            None => Envelope::read(&vault::vault_path()).transpose(),
        };
        let res = match env {
            None => Err(t!("Хранилище не найдено").to_string()),
            Some(Err(e)) => Err(format!("{e:#}")),
            Some(Ok(env)) => match Session::unlock(&env, &pw) {
                Ok(Some(s)) => {
                    // Взятое с устройства — сохранить у себя.
                    let saved = if adopt.is_some() { persist(&s).map_err(|e| format!("{e:#}")) } else { Ok(()) };
                    if adopt.is_none() {
                        *KNOWN_MTIME.lock().unwrap() = std::fs::metadata(vault::vault_path()).and_then(|m| m.modified()).ok();
                    }
                    saved.map(|_| s)
                }
                Ok(None) => Err(t!("Неверный мастер-пароль").to_string()),
                Err(e) => Err(format!("{e:#}")),
            },
        };
        run_on_main_thread(move || {
            st.busy.set(false);
            match res {
                Ok(s) => {
                    *SESSION.lock().unwrap() = Some(s);
                    opened(st);
                }
                Err(e) => fail(st, e),
            }
        });
    });
}

fn create(st: St) {
    if st.busy.get_untracked() {
        return;
    }
    let (a, b) = (st.pw.get_untracked(), st.pw2.get_untracked());
    if a.chars().count() < 8 {
        return fail(st, t!("Не короче 8 символов"));
    }
    if a != b {
        return fail(st, t!("Пароли не совпадают"));
    }
    let q = match chosen_question(st) {
        Ok(q) => q,
        Err(e) => return fail(st, e),
    };
    st.busy.set(true);
    st.error.set(None);
    std::thread::spawn(move || {
        let res = Session::create(&a)
            .and_then(|mut s| {
                if let Some((q, ans)) = &q {
                    s.set_recovery(q, ans)?;
                }
                Ok(s)
            })
            .and_then(|s| persist(&s).map(|_| s));
        run_on_main_thread(move || {
            st.busy.set(false);
            match res {
                Ok(s) => {
                    *SESSION.lock().unwrap() = Some(s);
                    opened(st);
                    st.toast.set(t!("Хранилище создано").into());
                }
                Err(e) => fail(st, format!("{e:#}")),
            }
        });
    });
}

/// Выбранный секретный вопрос и ответ; `None` — не задавать (ответ пуст).
fn chosen_question(st: St) -> std::result::Result<Option<(String, String)>, String> {
    let ans = st.q_answer.get_untracked();
    if ans.trim().is_empty() {
        return Ok(None);
    }
    let pick = st.q_pick.get_untracked();
    let q = match QUESTIONS.get(pick) {
        Some(q) => q.to_string(),
        None => st.q_custom.get_untracked().trim().to_string(),
    };
    if q.is_empty() {
        return Err(t!("Напишите свой вопрос").into());
    }
    if vault::normalize_answer(&ans).chars().count() < 3 {
        return Err(t!("Ответ — не короче 3 букв").into());
    }
    Ok(Some((q, ans)))
}

fn clear_question_form(st: St) {
    st.q_pick.set(0);
    st.q_custom.set(String::new());
    st.q_answer.set(String::new());
}

/// Секретный вопрос из файла хранилища (для «Забыли мастер-пароль?»).
fn load_question(st: St) {
    std::thread::spawn(move || {
        let q = Envelope::read(&vault::vault_path()).ok().flatten().and_then(|e| e.question());
        run_on_main_thread(move || st.lock_question.set(q));
    });
}

/// Забыли мастер-пароль: открыть ответом и задать новый.
fn recover(st: St) {
    if st.busy.get_untracked() {
        return;
    }
    let (ans, a, b) = (st.q_answer.get_untracked(), st.pw.get_untracked(), st.pw2.get_untracked());
    if ans.trim().is_empty() {
        return fail(st, t!("Введите ответ на вопрос"));
    }
    if a.chars().count() < 8 {
        return fail(st, t!("Новый пароль — не короче 8 символов"));
    }
    if a != b {
        return fail(st, t!("Новые пароли не совпадают"));
    }
    st.busy.set(true);
    st.error.set(None);
    std::thread::spawn(move || {
        let res = match Envelope::read(&vault::vault_path()) {
            Ok(Some(env)) => match Session::recover(&env, &ans, &a) {
                Ok(Some(s)) => persist(&s).map(|_| s).map_err(|e| format!("{e:#}")),
                Ok(None) => Err(t!("Ответ не подходит").to_string()),
                Err(e) => Err(format!("{e:#}")),
            },
            Ok(None) => Err(t!("Хранилище не найдено").to_string()),
            Err(e) => Err(format!("{e:#}")),
        };
        run_on_main_thread(move || {
            st.busy.set(false);
            match res {
                Ok(s) => {
                    *SESSION.lock().unwrap() = Some(s);
                    opened(st);
                    st.toast.set(t!("Новый мастер-пароль задан — на устройствах он сменится при синхронизации").into());
                }
                Err(e) => fail(st, e),
            }
        });
    });
}

fn opened(st: St) {
    touch();
    st.pw.set(String::new());
    st.pw2.set(String::new());
    st.recovering.set(false);
    clear_question_form(st);
    st.pw_show.set(false);
    st.error.set(None);
    st.adopt.set(None);
    st.phase.set(Phase::Open);
    refresh(st);
    sync_now(st, false);
}

fn lock(st: St) {
    *SESSION.lock().unwrap() = None;
    st.entries.set(Vec::new());
    st.selected.set(None);
    st.draft.set(None);
    st.big.set(None);
    hide_secrets(st);
    st.query.set(String::new());
    st.filter.set(Filter::All);
    st.group_edit.set(None);
    st.settings.set(false);
    st.confirm_delete.set(false);
    st.chg_open.set(false);
    st.q_open.set(false);
    st.chg_old.set(String::new());
    clear_question_form(st);
    st.phase.set(Phase::Locked);
    load_question(st);
}

fn entry(st: St, id: &str) -> Option<Entry> {
    st.entries.get_untracked().into_iter().find(|e| e.id == id)
}

fn names(v: &[String]) -> String {
    v.iter().map(|n| format!("«{n}»")).collect::<Vec<_>>().join(", ")
}

/// Скопировать: пароль — с пометкой секрета и очисткой буфера через заданное время.
fn copy(st: St, id: Option<&str>, text: String, what: &str, secret: bool) {
    touch();
    if text.is_empty() {
        return;
    }
    if secret {
        syngui::clipboard::copy_rich(&text, &[("x-kde-passwordManagerHint", b"secret")]);
    } else {
        syngui::clipboard::copy(&text);
    }
    let seq = CLIP_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let clear = st.prefs.get_untracked().clear_secs;
    let mut msg = t!("{what} скопирован", what = what);
    let linked: Vec<String> = st.linked.get_untracked().into_iter().map(|(n, _)| n).collect();
    if st.shared_clip && !linked.is_empty() {
        msg.push_str(&t!(" — вставка и на {v}", v = names(&linked)));
    }
    if secret && clear > 0 {
        msg.push_str(&t!(" · очистка через {clear} с", clear = clear));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(clear as u64));
            if CLIP_GEN.load(Ordering::Relaxed) == seq && syngui::clipboard::paste().as_deref() == Some(text.as_str()) {
                use wl_clipboard_rs::copy::{clear, ClipboardType, Seat};
                let _ = clear(ClipboardType::Regular, Seat::All);
            }
        });
    }
    st.toast.set(msg);
    if let Some(id) = id {
        let id = id.to_string();
        // «Недавние»: время копирования, без отметки изменения записи.
        let mut g = SESSION.lock().unwrap();
        if let Some(s) = g.as_mut() {
            if let Some(e) = s.data.entries.iter_mut().find(|e| e.id == id) {
                e.uses = e.use_count().saturating_add(1);
                e.used = vault::now_ms();
            }
            let _ = persist(s);
        }
        drop(g);
        refresh(st);
    }
}

fn start_new(st: St) {
    touch();
    let mut e = Entry::new();
    e.password = vault::generate(&st.prefs.get_untracked().generator);
    // Новая запись — сразу в открытую группу.
    if let Filter::Group(g) = st.filter.get_untracked() {
        e.group = g;
    }
    st.confirm_delete.set(false);
    st.gen_open.set(false);
    st.draft.set(Some(e));
    st.draft_ver.update(|v| *v += 1);
}

fn start_edit(st: St, id: &str) {
    touch();
    if let Some(e) = entry(st, id) {
        st.confirm_delete.set(false);
        st.gen_open.set(false);
        st.draft.set(Some(e));
        st.draft_ver.update(|v| *v += 1);
    }
}

fn save_draft(st: St) {
    let Some(mut d) = st.draft.get_untracked() else { return };
    d.title = d.title.trim().to_string();
    if d.title.is_empty() {
        d.title = if !d.url.trim().is_empty() {
            let h = d.host();
            if h.is_empty() { d.url.trim().to_string() } else { h }
        } else if !d.username.trim().is_empty() {
            d.username.trim().to_string()
        } else {
            st.toast.set(t!("Укажите название").into());
            return;
        };
    }
    let id = d.id.clone();
    let existed = entry(st, &id).is_some();
    d.group = d.group.trim().to_string();
    d.fields.retain(|f| !f.name.trim().is_empty() || !f.value.is_empty());
    for f in &mut d.fields {
        f.name = f.name.trim().to_string();
        if f.name.is_empty() {
            f.name = t!("Поле").to_string();
        }
    }
    mutate(st, move |s| match s.data.entries.iter_mut().find(|e| e.id == d.id) {
        Some(e) => {
            // Пока правили, запись могли копировать или изменить на устройстве.
            d.used = d.used.max(e.used);
            d.uses = d.uses.max(e.uses);
            d.modified = e.modified;
            d.schema = e.schema;
            if *e != d {
                d.stamp();
                *e = d;
            }
        }
        None => {
            d.stamp();
            s.data.entries.push(d);
        }
    });
    st.draft.set(None);
    st.selected.set(Some(id));
    hide_secrets(st);
    st.toast.set(if existed { t!("Сохранено").into() } else { t!("Запись добавлена").into() });
}

fn delete(st: St, id: String) {
    mutate(st, |s| {
        if let Some(e) = s.data.entries.iter_mut().find(|e| e.id == id) {
            e.tombstone();
        }
    });
    st.draft.set(None);
    st.selected.set(None);
    st.confirm_delete.set(false);
    st.toast.set(t!("Запись удалена").into());
}

fn toggle_fav(st: St, id: String) {
    mutate(st, |s| {
        if let Some(e) = s.data.entries.iter_mut().find(|e| e.id == id) {
            e.favorite = !e.favorite;
            e.stamp();
        }
    });
}

fn change_password(st: St) {
    if st.busy.get_untracked() {
        return;
    }
    let (old, a, b) = (st.chg_old.get_untracked(), st.chg_new.get_untracked(), st.chg_new2.get_untracked());
    if old.is_empty() {
        return fail(st, t!("Введите текущий мастер-пароль или ответ на вопрос"));
    }
    if a.chars().count() < 8 {
        return fail(st, t!("Новый — не короче 8 символов"));
    }
    if a != b {
        return fail(st, t!("Новые пароли не совпадают"));
    }
    st.busy.set(true);
    std::thread::spawn(move || {
        // Проверка ответа — Argon2: на копии, не держа хранилище.
        let copy = SESSION.lock().unwrap().clone();
        let res = if !copy.is_some_and(|s| s.check_secret(&old)) {
            Err(anyhow::anyhow!(t!("Не подходит ни мастер-пароль, ни ответ на вопрос")))
        } else {
            let mut g = SESSION.lock().unwrap();
            match g.as_mut() {
                Some(s) => s.change_password(&a).and_then(|_| persist(s)),
                None => Ok(()),
            }
        };
        run_on_main_thread(move || {
            st.busy.set(false);
            match res {
                Ok(()) => {
                    st.error.set(None);
                    st.chg_open.set(false);
                    st.chg_old.set(String::new());
                    st.chg_new.set(String::new());
                    st.chg_new2.set(String::new());
                    st.toast.set(t!("Мастер-пароль изменён — копии на устройствах обновятся при синхронизации").into());
                    sync_now(st, false);
                }
                Err(e) => fail(st, format!("{e:#}")),
            }
        });
    });
}

/// Задать (сменить) секретный вопрос — под мастер-паролем.
fn save_question(st: St) {
    if st.busy.get_untracked() {
        return;
    }
    let pw = st.chg_old.get_untracked();
    if pw.is_empty() {
        return fail(st, t!("Введите мастер-пароль"));
    }
    let q = match chosen_question(st) {
        Ok(Some(q)) => q,
        Ok(None) => return fail(st, t!("Введите ответ")),
        Err(e) => return fail(st, e),
    };
    st.busy.set(true);
    std::thread::spawn(move || {
        let copy = SESSION.lock().unwrap().clone();
        let res = if !copy.is_some_and(|s| s.check_secret(&pw)) {
            Err(t!("Мастер-пароль неверен").to_string())
        } else {
            let mut g = SESSION.lock().unwrap();
            match g.as_mut() {
                Some(s) => s.set_recovery(&q.0, &q.1).and_then(|_| persist(s)).map_err(|e| format!("{e:#}")),
                None => Ok(()),
            }
        };
        run_on_main_thread(move || {
            st.busy.set(false);
            match res {
                Ok(()) => {
                    st.error.set(None);
                    st.q_open.set(false);
                    st.chg_old.set(String::new());
                    clear_question_form(st);
                    st.toast.set(t!("Секретный вопрос сохранён").into());
                    sync_now(st, false);
                }
                Err(e) => fail(st, e),
            }
        });
    });
}

fn remove_question(st: St) {
    let res = {
        let mut g = SESSION.lock().unwrap();
        match g.as_mut() {
            Some(s) => {
                s.remove_recovery();
                persist(s)
            }
            None => Ok(()),
        }
    };
    match res {
        Ok(()) => {
            st.toast.set(t!("Секретный вопрос убран").into());
            sync_now(st, false);
        }
        Err(e) => st.toast.set(t!("Не сохранено: {e}", e = format!("{:#}", e))),
    }
    // Перерисовать настройки.
    st.prefs.update(|_| {});
}

fn set_prefs(st: St, f: impl FnOnce(&mut Prefs)) {
    touch();
    st.prefs.update(f);
    st.prefs.get_untracked().save();
}

fn go_back(st: St) -> bool {
    touch();
    if st.big.get_untracked().is_some() {
        st.big.set(None);
    } else if st.settings.get_untracked() {
        st.settings.set(false);
        st.chg_open.set(false);
        st.error.set(None);
    } else if st.confirm_delete.get_untracked() {
        st.confirm_delete.set(false);
    } else if st.draft.get_untracked().is_some() {
        st.draft.set(None);
    } else if st.selected.get_untracked().is_some() {
        st.selected.set(None);
        hide_secrets(st);
    } else if st.group_edit.get_untracked().is_some() {
        st.group_edit.set(None);
    } else if st.adopt.get_untracked().is_some() {
        st.adopt.set(None);
        st.error.set(None);
    } else if st.recovering.get_untracked() {
        st.recovering.set(false);
        st.error.set(None);
    } else if st.phase.get_untracked() == Phase::Open && st.filter.get_untracked() != Filter::All {
        st.filter.set(Filter::All);
    } else {
        return false;
    }
    true
}

const QUESTIONS: &[&str] = &[
    n_!("Девичья фамилия матери"),
    n_!("Кличка первого питомца"),
    n_!("Имя лучшего школьного друга"),
    n_!("Город, где познакомились родители"),
    n_!("Модель первого телефона"),
];

// ─── Каркас ─────────────────────────────────────────────────────────────────

fn build_root(st: St) -> W {
    let body = Reactive::new(move || -> Vec<W> {
        let phase = st.phase.get();
        vec![Box::new(
            AnimatedSwitcher::new(phase as u64, move || -> W {
                match st.phase.get_untracked() {
                    Phase::Setup | Phase::Locked => gate(st),
                    Phase::Open => main_view(st),
                }
            })
            .fade(true)
            .scale(0.98)
            .duration_ms(220)
            .animate_size(false)
            .class("grow"),
        )]
    });
    let toast = Column::new()
        .main_axis_alignment(MainAxisAlignment::End)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Reactive::new(move || -> Vec<W> {
            let t = st.toast.get();
            if t.is_empty() {
                return vec![];
            }
            vec![Box::new(
                DecoratedBox::new()
                    .child(Text::new(t).max_lines(3).class("toast-text"))
                    .class("toast"),
            )]
        }))
        .class("toast-place");
    let overlays = Reactive::new(move || -> Vec<W> {
        let mut v: Vec<W> = Vec::new();
        if let Some(id) = st.big.get() {
            if let Some(e) = entry(st, &id) {
                v.push(big_view(st, e));
            }
        }
        if st.settings.get() {
            v.push(settings_view(st));
        }
        v
    });
    Box::new(
        EventHook::new()
            .on_mouse_move(|_| touch())
            .capture_shortcuts(|k, m| m.ctrl && matches!(k, syngui::input::Key::N | syngui::input::Key::L | syngui::input::Key::F))
            .on_key_down(move |k, m| {
                touch();
                use syngui::input::Key;
                match k {
                    Key::Escape if go_back(st) => KeyReply::Handled,
                    Key::L if m.ctrl && st.phase.get_untracked() == Phase::Open => {
                        lock(st);
                        KeyReply::Handled
                    }
                    Key::F if m.ctrl && st.phase.get_untracked() == Phase::Open => {
                        st.search_focus.update(|n| *n += 1);
                        KeyReply::Handled
                    }
                    Key::N if m.ctrl && st.phase.get_untracked() == Phase::Open => {
                        start_new(st);
                        KeyReply::Handled
                    }
                    _ => KeyReply::Ignore,
                }
            })
            .child(
                GestureDetector::new().on_back(move || go_back(st)).child(window_frame(
                    st,
                    Stack::new()
                        .fit(StackFit::Expand)
                        .child(DecoratedBox::new().child(body).class("root"))
                        .child(overlays)
                        .child(toast),
                )),
            ),
    )
}

// ─── Своё окно (CSD) ────────────────────────────────────────────────────────

/// Телефон: окно на весь экран, без рамки и изменения размера (заголовок с кнопками окна есть).
fn is_phone() -> bool {
    std::env::var("SYNSHELL_FORM_FACTOR").is_ok_and(|v| v == "phone")
}

/// Широкое окно с открытым хранилищем: шапка списка — левая часть заголовка окна.
fn wide_open(st: St, narrow: RwSignal<bool>) -> bool {
    !narrow.get() && st.phase.get() == Phase::Open
}

/// Рамка, заголовок с кнопками окна из настроек рабочего стола, изменение размера за край.
/// На телефоне — без рамки и изменения размера.
fn window_frame(st: St, inner: impl Widget + 'static) -> W {
    if !synshell_common::window_controls(false) {
        return Box::new(inner);
    }
    let phone = is_phone();
    let narrow = syngui::viewport::viewport_below(760.0);
    let full = use_signal(false);
    create_effect(move || {
        let v = st.window.get().fullscreen;
        if full.get_untracked() != v {
            full.set(v);
        }
    });
    let bar = Reactive::new(move || -> Vec<W> {
        if full.get() {
            return vec![];
        }
        vec![titlebar(st, wide_open(st, narrow))]
    });
    let col = Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch).child(bar).child(DecoratedBox::new().class("grow").child(inner));
    let frame = DecoratedBox::new().class(if phone { "window-frame flat" } else { "window-frame" }).clip(true).child(col);
    Box::new(WindowResizeRegion::new().over_content(true).inset(5.0).enabled(!phone).child(frame))
}

/// Заголовок окна. Открытое хранилище в широком окне — шапка программы (поиск,
/// «Добавить», синхронизация, замок, настройки); иначе — тонкая полоса. За
/// пустое место окно перетаскивается.
fn titlebar(st: St, wide: bool) -> W {
    let controls = Reactive::new(move || -> Vec<W> {
        let w = st.window.get();
        vec![Box::new(SystemWindowControls::new(ControlsSide::Right).maximized(w.maximized).active(w.focused))]
    });
    let controls = DecoratedBox::new().class("window-controls").child(controls);
    let row = Row::new().cross_axis_alignment(CrossAxisAlignment::Center);
    let row = if wide {
        row.child(DecoratedBox::new().class("grow").child(home::top_bar(st, true))).child(controls)
    } else {
        row.child(drag_area("tb-drag grow", Box::new(DecoratedBox::new()))).child(controls)
    };
    Box::new(DecoratedBox::new().class(if wide { "titlebar wide" } else { "titlebar" }).child(row))
}

/// Место, за которое окно перетаскивается (двойной щелчок — развернуть).
fn drag_area(class: &str, child: W) -> W {
    Box::new(DecoratedBox::new().class(class).child(WindowDragRegion::new().child(DecoratedBox::new().class("tb-drag-space").child(child))))
}

fn icon_btn(glyph: &str, class: &str, f: impl Fn() + Send + Sync + 'static) -> W {
    Box::new(
        GestureDetector::new()
            .on_click(move || {
                touch();
                f()
            })
            .child(DecoratedBox::new().child(Icon::new(glyph).class("ibtn-icon")).class(&format!("ibtn {class}"))),
    )
}

fn button(glyph: &str, label: &str, class: &str, f: impl Fn() + Send + Sync + 'static) -> W {
    let mut row = Row::new().gap(8.0).main_axis_alignment(MainAxisAlignment::Center).cross_axis_alignment(CrossAxisAlignment::Center);
    if !glyph.is_empty() {
        row = row.child(Icon::new(glyph).class("btn-icon"));
    }
    Box::new(
        GestureDetector::new()
            .on_click(move || {
                touch();
                f()
            })
            .child(DecoratedBox::new().child(row.child(Text::new(label.to_string()).class("btn-label"))).class(&format!("btn {class}"))),
    )
}

fn kind_icon(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Phone => ic::PHONE,
        DeviceKind::Tablet => ic::TABLET,
        DeviceKind::Laptop => ic::LAPTOP,
        DeviceKind::Desktop => ic::COMPUTER,
    }
}

/// Цвет кружка записи — по названию.
fn avatar(title: &str, size: &str) -> W {
    let letter = title.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "•".into());
    let h = title.to_lowercase().bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32) % 8;
    Box::new(
        DecoratedBox::new()
            .child(
                Column::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(letter).class(&format!("av-text av-text-{size}")))
                    .class("grow"),
            )
            .class(&format!("av av-{size} av{h}")),
    )
}

/// Полоска силы пароля.
fn strength_bar(p: &str) -> W {
    let (lvl, label) = vault::strength(p);
    let mut row = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center);
    for i in 0..4u8 {
        let on = !p.is_empty() && i < lvl.max(1);
        let cls = if on { format!("seg seg-{lvl}") } else { "seg".to_string() };
        row = row.child(DecoratedBox::new().class(&cls));
    }
    Box::new(
        Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(row.class("grow"))
            .child(Text::new(syngui::i18n::t(label)).class(&format!("seg-label seg-label-{lvl}"))),
    )
}

// ─── Создание и разблокировка ───────────────────────────────────────────────

fn pw_field(st: St, sig: RwSignal<String>, placeholder: &'static str, autofocus: bool, submit: fn(St)) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let shown = st.pw_show.get();
        let busy = st.busy.get();
        let f = TextField::with_text(sig.get_untracked())
            .obscure(!shown)
            .autofocus(autofocus)
            .disabled(busy)
            .placeholder(syngui::i18n::t(placeholder))
            .prefix_icon(ic::KEY)
            .suffix_icon(if shown { ic::HIDE } else { ic::SHOW })
            .on_suffix_click(move || st.pw_show.set(!st.pw_show.get_untracked()))
            .on_change(move |t| {
                touch();
                sig.set(t.to_string());
                if st.error.get_untracked().is_some() {
                    st.error.set(None);
                }
            })
            .on_submit(move |_| submit(st))
            .class("field gate-field");
        vec![Box::new(f)]
    }))
}

/// Поле ответа на секретный вопрос (видимое: ответ важно написать точно).
fn answer_field(st: St, placeholder: &'static str, submit: fn(St)) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let busy = st.busy.get();
        vec![Box::new(
            TextField::with_text(st.q_answer.get_untracked())
                .placeholder(syngui::i18n::t(placeholder))
                .prefix_icon(ic::QUESTION)
                .disabled(busy)
                .on_change(move |t| {
                    touch();
                    st.q_answer.set(t.to_string());
                    if st.error.get_untracked().is_some() {
                        st.error.set(None);
                    }
                })
                .on_submit(move |_| submit(st))
                .class("field"),
        )]
    }))
}

/// Выбор секретного вопроса: готовые, свой; и ответ.
fn question_form(st: St, submit: fn(St)) -> W {
    let chips = Reactive::new(move || -> Vec<W> {
        let pick = st.q_pick.get();
        let mut row = Flex::row().gap(6.0).wrap();
        for (i, q) in QUESTIONS.iter().copied().chain(std::iter::once(n_!("Свой вопрос"))).enumerate() {
            row = row.child(
                GestureDetector::new()
                    .on_click(move || {
                        touch();
                        st.q_pick.set(i)
                    })
                    .child(DecoratedBox::new().child(Text::new(syngui::i18n::t(q)).class("seg-text")).class(if pick == i { "segbtn segbtn-on" } else { "segbtn" })),
            );
        }
        vec![Box::new(row)]
    });
    let custom = Reactive::new(move || -> Vec<W> {
        if st.q_pick.get() < QUESTIONS.len() {
            return vec![];
        }
        vec![Box::new(
            TextField::with_text(st.q_custom.get_untracked())
                .placeholder(t!("Ваш вопрос"))
                .prefix_icon(ic::EDIT)
                .on_change(move |t| {
                    touch();
                    st.q_custom.set(t.to_string())
                })
                .class("field"),
        )]
    });
    Box::new(
        Column::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(chips)
            .child(custom)
            .child(answer_field(st, n_!("Ответ"), submit))
            .child(Text::new(t!("Ответ откроет смену мастер-пароля, если вы его забудете. Регистр и «ё» не важны. Выберите то, чего не узнать из соцсетей.")).max_lines(4).class("set-sub")),
    )
}

fn gate(st: St) -> W {
    let card = Reactive::new(move || -> Vec<W> {
        let phase = st.phase.get();
        let adopt = st.adopt.get();
        let recovering = st.recovering.get() && phase == Phase::Locked;
        let setup = phase == Phase::Setup && adopt.is_none();
        let remote = st.remote.get_untracked();
        let question = st.lock_question.get();
        let (title, sub) = match (phase, adopt) {
            _ if recovering => (t!("Забыли мастер-пароль?").to_string(), t!("Ответьте на секретный вопрос и задайте новый мастер-пароль — записи останутся на месте.").to_string()),
            (_, Some(i)) => (
                t!("Хранилище с устройства").to_string(),
                t!("Введите мастер-пароль хранилища с «{v}» — оно сохранится и здесь и будет синхронизироваться.", v = remote.get(i).map(|r| r.0.as_str()).unwrap_or("")),
            ),
            (Phase::Setup, None) => (t!("Новое хранилище").to_string(), t!("Придумайте мастер-пароль. Он открывает все пароли — запомните его.").to_string()),
            _ => (t!("Пароли").to_string(), t!("Введите мастер-пароль").to_string()),
        };
        let badge = if setup {
            ic::SHIELD
        } else if recovering {
            ic::QUESTION
        } else {
            ic::LOCK
        };
        let mut col = Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(
                DecoratedBox::new()
                    .child(Column::new().main_axis_alignment(MainAxisAlignment::Center).cross_axis_alignment(CrossAxisAlignment::Center).child(Icon::new(badge).class("badge-icon")).class("grow"))
                    .class("badge"),
            )
            .child(Text::new(title).class("gate-title"))
            .child(Text::new(sub).max_lines(4).class("gate-sub"));
        let shake = st.shake.get();
        let mut fields = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
        if recovering {
            fields = fields
                .child(
                    DecoratedBox::new()
                        .child(Column::new().gap(4.0).child(Text::new(t!("Секретный вопрос")).class("fc-label")).child(Text::new(syngui::i18n::t(&question.clone().unwrap_or_default())).max_lines(3).class("q-text")))
                        .class("q-box"),
                )
                .child(answer_field(st, n_!("Ответ"), recover))
                .child(pw_field(st, st.pw, n_!("Новый мастер-пароль"), false, recover))
                .child(Reactive::new(move || -> Vec<W> { vec![strength_bar(&st.pw.get())] }))
                .child(pw_field(st, st.pw2, n_!("Повторите новый"), false, recover));
        } else if setup {
            fields = fields
                .child(pw_field(st, st.pw, n_!("Мастер-пароль"), true, create))
                .child(Reactive::new(move || -> Vec<W> { vec![strength_bar(&st.pw.get())] }))
                .child(pw_field(st, st.pw2, n_!("Повторите мастер-пароль"), false, create))
                .child(Text::new(t!("Секретный вопрос — по желанию")).class("ed-label q-head"))
                .child(question_form(st, create));
        } else {
            fields = fields.child(pw_field(st, st.pw, n_!("Мастер-пароль"), true, unlock));
        }
        let err = st.error.get();
        let cls = if err.is_some() && shake % 2 == 1 { "fields shake-a" } else if err.is_some() { "fields shake-b" } else { "fields" };
        col = col.child(DecoratedBox::new().child(fields).class(cls));
        if let Some(e) = err {
            col = col.child(Text::new(e).max_lines(2).class("gate-error"));
        }
        let busy = st.busy.get();
        let label = match (busy, setup, recovering) {
            (true, _, _) => t!("Проверка…"),
            (false, _, true) => t!("Задать пароль и открыть"),
            (false, true, _) => t!("Создать хранилище"),
            _ => t!("Открыть"),
        };
        col = col.child(button(if setup || recovering { ic::CHECK } else { ic::LOCK_OPEN }, &label, if busy { "btn-primary btn-wide btn-busy" } else { "btn-primary btn-wide" }, move || {
            if recovering {
                recover(st)
            } else if setup {
                create(st)
            } else {
                unlock(st)
            }
        }));
        if adopt.is_some() || recovering {
            col = col.child(button("", &t!("Назад"), "btn-flat btn-wide", move || {
                go_back(st);
            }));
        } else if phase == Phase::Locked && question.is_some() {
            col = col.child(button("", &t!("Забыли мастер-пароль?"), "btn-flat btn-small", move || {
                st.error.set(None);
                st.pw.set(String::new());
                st.pw2.set(String::new());
                st.q_answer.set(String::new());
                st.recovering.set(true);
            }));
        }
        vec![Box::new(col)]
    });
    // Хранилища на соединённых устройствах — при первом запуске взять оттуда.
    let remote = Reactive::new(move || -> Vec<W> {
        let r = st.remote.get();
        if st.phase.get() != Phase::Setup || st.adopt.get().is_some() || r.is_empty() {
            return vec![];
        }
        let mut col = Column::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(Text::new(t!("или возьмите хранилище с устройства")).class("gate-or"));
        for (i, (name, kind)) in r.into_iter().enumerate() {
            col = col.child(
                GestureDetector::new()
                    .on_click(move || {
                        st.adopt.set(Some(i));
                        st.pw.set(String::new());
                        st.error.set(None);
                    })
                    .child(
                        DecoratedBox::new()
                            .child(
                                Row::new()
                                    .gap(12.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(kind_icon(kind)).class("dev-icon"))
                                    .child(
                                        Column::new()
                                            .gap(2.0)
                                            .child(Text::new(name).max_lines(1).class("dev-name"))
                                            .child(Text::new(t!("Есть хранилище паролей · через synlink")).class("dev-sub"))
                                            .class("grow"),
                                    )
                                    .child(Icon::new(ic::OPEN).class("dev-go")),
                            )
                            .class("dev-card"),
                    ),
            );
        }
        vec![Box::new(col)]
    });
    let linked = Reactive::new(move || -> Vec<W> {
        let l = st.linked.get();
        if l.is_empty() || st.phase.get() != Phase::Locked {
            return vec![];
        }
        vec![Box::new(
            Row::new()
                .gap(6.0)
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Icon::new(ic::DEVICES).class("gate-foot-icon"))
                .child(Text::new(t!("Синхронизация с {v}", v = names(&l.into_iter().map(|x| x.0).collect::<Vec<_>>()))).max_lines(1).class("gate-foot")),
        )]
    });
    Box::new(
        ScrollView::new().vertical().child(
            Column::new()
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(
                    DecoratedBox::new()
                        .child(Column::new().gap(18.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(card).child(remote).child(linked))
                        .class("gate-card"),
                )
                .class("gate"),
        ),
    )
}

/// «сегодня в 12:30», «3 окт. 2026».
fn when(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let secs = ms / 1000;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = secs as libc::time_t;
    unsafe { libc::localtime_r(&t, &mut tm) };
    let mut now: libc::tm = unsafe { std::mem::zeroed() };
    let n = (vault::now_ms() / 1000) as libc::time_t;
    unsafe { libc::localtime_r(&n, &mut now) };
    const MON: [&str; 12] = [n_!("янв."), n_!("февр."), n_!("мар."), n_!("апр."), n_!("мая"), n_!("июня"), n_!("июля"), n_!("авг."), n_!("сент."), n_!("окт."), n_!("нояб."), n_!("дек.")];
    if tm.tm_year == now.tm_year && tm.tm_yday == now.tm_yday {
        t!("сегодня в {tm_hour}:{tm_min}", tm_hour = format!("{:02}", tm.tm_hour), tm_min = format!("{:02}", tm.tm_min))
    } else {
        t!("{day} {month} {year}", day = tm.tm_mday, month = syngui::i18n::t(MON[tm.tm_mon.clamp(0, 11) as usize]), year = tm.tm_year + 1900)
    }
}

/// Крупный просмотр: каждый символ в своей клетке с номером, классы символов цветом.
fn big_view(st: St, e: Entry) -> W {
    let mut grid = Flex::row().gap(8.0).wrap().main_axis_alignment(MainAxisAlignment::Center);
    for (i, c) in e.password.chars().enumerate() {
        let cls = if c.is_ascii_digit() {
            "bc-char bc-digit"
        } else if c.is_alphabetic() {
            if c.is_uppercase() { "bc-char bc-upper" } else { "bc-char" }
        } else {
            "bc-char bc-sym"
        };
        let shown = if c == ' ' { "␣".to_string() } else { c.to_string() };
        grid = grid.child(
            DecoratedBox::new()
                .child(Column::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Text::new(shown).class(cls)).child(Text::new((i + 1).to_string()).class("bc-num")))
                .class(if (i / 4) % 2 == 0 { "bc" } else { "bc bc-alt" }),
        );
    }
    let legend = Row::new()
        .gap(14.0)
        .main_axis_alignment(MainAxisAlignment::Center)
        .child(Text::new(t!("abc строчные")).class("lg"))
        .child(Text::new(t!("ABC заглавные")).class("lg lg-upper"))
        .child(Text::new(t!("123 цифры")).class("lg lg-digit"))
        .child(Text::new(t!("#!? символы")).class("lg lg-sym"));
    let (id, pass) = (e.id.clone(), e.password.clone());
    let card = Column::new()
        .gap(18.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            Row::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(avatar(&e.title, "m"))
                .child(Column::new().gap(2.0).child(Text::new(e.title.clone()).max_lines(1).class("big-title")).child(Text::new(tn!(e.password.chars().count(), "{n} символ", "{n} символа", "{n} символов")).class("big-sub")).class("grow"))
                .child(icon_btn(ic::CLOSE, "", move || st.big.set(None))),
        )
        .child(ScrollView::new().vertical().child(grid.class("bc-grid")).class("bc-scroll"))
        .child(legend)
        .child(button(ic::COPY, &t!("Копировать пароль"), "btn-primary btn-big", move || copy(st, Some(&id), pass.clone(), &t!("Пароль"), true)));
    overlay(st, Box::new(DecoratedBox::new().child(card).class("sheet sheet-big")), move || st.big.set(None))
}

fn overlay(_st: St, content: W, close: impl Fn() + Send + Sync + 'static) -> W {
    Box::new(
        Stack::new()
            .fit(StackFit::Expand)
            .child(GestureDetector::new().on_click(move || close()).child(DecoratedBox::new().class("scrim")))
            .child(
                Column::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(GestureDetector::new().on_click(touch).child(content))
                    .class("overlay-place"),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use syngui::testing::TestHarness;

    fn mk(t: &str, u: &str) -> Entry {
        Entry { title: t.into(), username: u.into(), password: "x".into(), ..Entry::new() }
    }

    fn lay(st: St, w: f32) -> Vec<Rect> {
        let mut h = TestHarness::new(home::cards(st, false));
        h.apply_mss(include_str!("../../styles/synpass.mss"));
        for _ in 0..2 {
            h.rebuild();
            h.layout(w, 900.0);
        }
        h.find_by_class("card").iter().map(|&id| h.element_bounds(id)).collect()
    }

    /// Карточки не накладываются, помещаются по ширине; узкое окно — одна
    /// колонка, широкое — несколько.
    #[test]
    fn cards_fit_and_do_not_overlap() {
        syngui::signal::allow_signal_reads_on_this_thread();
        let st = state(true, false);
        st.entries.set(vec![mk("Очень длинное название записи, которое не помещается", "very.long.address@some.example.com"), mk("Yandex", "y@x"), mk("Банк", "b")]);
        st.phase.set(Phase::Open);
        for (w, cols) in [(400.0, 1), (1300.0, 3)] {
            let c = lay(st, w);
            assert_eq!(c.len(), 3, "{w}");
            for (i, a) in c.iter().enumerate() {
                assert!(a.origin.x >= 0.0 && a.origin.x + a.size.width <= w + 0.5, "вылезла за край: {a:?}");
                for b in &c[i + 1..] {
                    let apart = a.origin.x + a.size.width <= b.origin.x || b.origin.x + b.size.width <= a.origin.x || a.origin.y + a.size.height <= b.origin.y || b.origin.y + b.size.height <= a.origin.y;
                    assert!(apart, "наложены: {a:?} {b:?}");
                }
            }
            assert_eq!(c.iter().filter(|r| (r.origin.y - c[0].origin.y).abs() < 1.0).count(), cols, "колонок при {w}: {c:?}");
        }
    }

    #[test]
    fn groups_are_counted_and_sorted() {
        let g = |t: &str, g: &str| Entry { group: g.into(), ..mk(t, "") };
        let v = [g("1", "Работа"), g("2", "банки"), g("3", "Работа"), g("4", "")];
        assert_eq!(groups(&v), [("банки".to_string(), 1), ("Работа".to_string(), 2)]);
    }
}

#[cfg(test)]
mod make_vault {
    /// `SYNPASS_VAULT=… cargo test -p syn-pass make_test_vault -- --ignored`
    #[test]
    #[ignore]
    fn make_test_vault() {
        let mut s = crate::vault::Session::create("1").unwrap();
        for (t, u) in [("Gmail account", "vitamindbnfkz@gmail.com"), ("Yandex account", "yandex@gsdf")] {
            s.data.entries.push(crate::vault::Entry { title: t.into(), username: u.into(), password: "x1".into(), ..crate::vault::Entry::new() });
        }
        s.seal().unwrap().write(&crate::vault::vault_path()).unwrap();
    }
}

// ─── Снимок без окна ────────────────────────────────────────────────────────

/// Вид для `synpass --screenshot`: демо-хранилище с придуманными записями
/// только в памяти — файл хранилища не читается и не пишется, синхронизации,
/// наблюдения за synlink и автоблокировки нет.
/// `view`: `locked` (вход), `list` (карточки), `detail` (карточки и запись),
/// `edit` (редактор с генератором), `big` (крупный пароль), `settings`.
pub fn shot_root(view: &str) -> W {
    let st = state(view == "locked", false);
    if view == "locked" {
        return build_root(st);
    }
    let mut s = Session::create("demo-master-password").expect("демо-хранилище");
    let day = 86_400_000i64;
    let now = vault::now_ms();
    let ru = syngui::i18n::language().tag().starts_with("ru");
    let demo: [(&str, &str, &str, &str, &str, &str, bool, i64); 8] = [
        ("Mail", "Почта", "alex@example.com", "https://mail.example.com", "Vt7#qLm2!xR9wKp4sZ8e", "", true, 2),
        ("Bank", "Банк", "alex.morgan", "https://bank.example.org", "h4F!t9Qz@Lr2mW8c", "", true, 1),
        ("Cloud storage", "Облако", "alex@example.com", "https://cloud.example.net", "Ry6&Kd3p#Wq8Tz2v", "", false, 9),
        ("Home Wi-Fi", "Домашний Wi-Fi", "", "", "sunny-river-4821", "", false, 40),
        ("Online shop", "Интернет-магазин", "alex.m", "https://shop.example.com", "Pc9$Mn4x!Bv7Lq3t", "", false, 15),
        ("Forum", "Форум", "night_owl", "https://forum.example.org", "Jw5^Hs8k@Ft2Gd6y", "", false, 60),
        ("Router", "Роутер", "admin", "http://192.168.1.1", "Qx3!Ze7r#Nm9Kp2w", "", false, 120),
        ("Work VPN", "Рабочий VPN", "a.morgan", "https://vpn.example.com", "Ub8@Ty4n!Ws6Lc1z", "", true, 3),
    ];
    for (i, (en, rus, user, url, pw, notes, fav, age)) in demo.iter().enumerate() {
        let mut e = Entry::new();
        e.title = if ru { rus } else { en }.to_string();
        e.username = user.to_string();
        e.url = url.to_string();
        e.password = pw.to_string();
        e.notes = notes.to_string();
        e.favorite = *fav;
        let (ru_g, en_g) = [("Личное", "Personal"), ("Финансы", "Finance"), ("Личное", "Personal"), ("Дом", "Home"), ("Личное", "Personal"), ("", ""), ("Дом", "Home"), ("Работа", "Work")][i];
        e.group = if ru { ru_g } else { en_g }.to_string();
        e.uses = [14, 9, 4, 0, 2, 0, 1, 6][i];
        e.created = now - age * day - 400 * day;
        e.modified = now - age * day;
        e.used = if e.uses > 0 { now - (i as i64 + 1) * 3_600_000 } else { 0 };
        if i == 1 {
            e.fields = vec![
                Field { name: "PIN".into(), value: "4821".into(), secret: true },
                Field { name: if ru { "Телефон банка" } else { "Bank phone" }.into(), value: "+1 555 010 0199".into(), secret: false },
            ];
        }
        s.data.entries.push(e);
    }
    if let Some(e) = s.data.entries.first_mut() {
        e.notes = if ru { "Резервные коды — в сейфе.".into() } else { "Backup codes are in the safe.".into() };
    }
    let first = s.data.entries.get(1).map(|e| e.id.clone());
    *SESSION.lock().unwrap() = Some(s);
    st.phase.set(Phase::Open);
    refresh(st);
    if view != "list" {
        st.selected.set(first.clone());
    }
    match view {
        "edit" => {
            if let Some(id) = &first {
                start_edit(st, id);
                st.gen_open.set(true);
            }
        }
        "big" => st.big.set(first),
        "settings" => st.settings.set(true),
        _ => {}
    }
    build_root(st)
}
