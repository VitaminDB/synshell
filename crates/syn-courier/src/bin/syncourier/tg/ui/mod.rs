use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use syn_courier::{AgentKind, SessionInfo, SessionKey, SessionState, UsageBucket, UsageReport};

use crate::agents::usage::format_reset_short;
use crate::hub::Hub;
use crate::tg::html::escape_html;

#[derive(Debug, Clone)]
pub enum CbAction {
    Dashboard,
    Sessions { filter: Option<AgentKind> },
    OpenSession(SessionKey),
    StopSession(SessionKey),
    DeleteAsk(SessionKey),
    DeleteConfirm(SessionKey),
    SessionModels { key: SessionKey, page: usize },
    ApplySessionModel { key: SessionKey, model: String },
    DefaultModelsMenu,
    DefaultModelsList { engine: AgentKind, page: usize },
    ApplyDefaultModel { engine: AgentKind, model: String },
    NewMenu,
    NewPickProject { engine: AgentKind },
    NewCreate { engine: AgentKind, cwd: String },
    Usage { force: bool },
    ForwardMenu(SessionKey),
    ForwardTo { from: SessionKey, to: SessionKey },
    Shot,
    CheckTopics,
    SyncLiveTopics,
}

pub struct CallbackReg {
    next: AtomicU64,
    map: Mutex<HashMap<u64, CbAction>>,
}

impl Default for CallbackReg {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(1),
            map: Mutex::new(HashMap::new()),
        }
    }
}

impl CallbackReg {
    pub fn put(&self, action: CbAction) -> String {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut m = self.map.lock().unwrap();
        if m.len() > 2500 {
            let cutoff = id.saturating_sub(1500);
            m.retain(|k, _| *k >= cutoff);
        }
        m.insert(id, action);
        format!("c:{id}")
    }

    pub fn get(&self, data: &str) -> Option<CbAction> {
        let id = data.strip_prefix("c:")?.parse::<u64>().ok()?;
        self.map.lock().unwrap().get(&id).cloned()
    }
}

fn btn(hub: &Arc<Hub>, text: impl Into<String>, action: CbAction) -> Value {
    let data = hub.tg.cb.put(action);
    json!({ "text": text.into(), "callback_data": data })
}

fn panel_web_app_btn() -> Option<Value> {
    let url = crate::panel::URL.lock().unwrap().clone()?;
    Some(json!({ "text": "🎛 Открыть Пульт", "web_app": { "url": url } }))
}

pub fn session_header_card(hub: &Arc<Hub>, s: &SessionInfo) -> (String, Value) {
    let key = SessionKey::new(s.engine, s.id.clone());
    let model = if s.model.is_empty() { "по умолчанию" } else { s.model.as_str() };
    let text = format!(
        "{} <b>{}</b>\nДвижок: {}\nМодель: <code>{}</code>\nПапка: <code>{}</code>",
        s.engine.badge(),
        escape_html(&s.title),
        s.engine.full_title(),
        escape_html(model),
        escape_html(&s.cwd),
    );
    let mut rows = vec![
        vec![
            btn(hub, "🤖 Модель", CbAction::SessionModels { key: key.clone(), page: 0 }),
            btn(hub, "🛑 Стоп", CbAction::StopSession(key.clone())),
        ],
        vec![
            btn(hub, "📊 Usage", CbAction::Usage { force: false }),
            btn(hub, "🗑 Закрыть", CbAction::DeleteAsk(key)),
        ],
    ];
    if let Some(b) = panel_web_app_btn() {
        rows.push(vec![b]);
    }
    let markup = json!({ "inline_keyboard": rows });
    (text, markup)
}

pub fn reply_actions_markup(hub: &Arc<Hub>, key: &SessionKey) -> Value {
    json!({
        "inline_keyboard": [[
            btn(hub, "🤖 Модель", CbAction::SessionModels { key: key.clone(), page: 0 }),
            btn(hub, "🔄 Другому", CbAction::ForwardMenu(key.clone())),
            btn(hub, "📊 Usage", CbAction::Usage { force: false }),
        ]]
    })
}

pub fn hook_notify_markup(hub: &Arc<Hub>, key: &SessionKey) -> Value {
    json!({
        "inline_keyboard": [[
            btn(hub, "💬 Открыть", CbAction::OpenSession(key.clone())),
            btn(hub, "🛑 Стоп", CbAction::StopSession(key.clone())),
        ]]
    })
}

pub async fn render_dashboard(hub: &Arc<Hub>) -> (String, Value) {
    let cfg = hub.config();
    let sessions = hub.agents.list_sessions(&cfg).await;
    let active = hub.agents.store.active_session();
    let topics_on = hub.tg.topics_enabled();
    let bot_name = hub.tg.bot_username();

    let mut lines = vec!["<b>🎛 Курьер — Центр управления</b>".to_string()];
    if let Some(ak) = &active {
        if let Some(s) = sessions.iter().find(|x| x.engine == ak.engine && x.id == ak.id) {
            let model = if s.model.is_empty() { "default" } else { s.model.as_str() };
            lines.push(format!(
                "Активный чат: {} <b>{}</b> · <code>{}</code>",
                s.engine.badge(),
                escape_html(&s.title),
                escape_html(model)
            ));
        }
    } else {
        lines.push("Активный чат не выбран — выберите сессию ниже или создайте новую.".into());
    }
    let busy_count = sessions.iter().filter(|s| s.state == SessionState::Busy).count();
    let live_count = sessions.iter().filter(|s| s.state == SessionState::LiveExternal).count();
    lines.push(format!(
        "Сессий: {} (занято: {busy_count}, в терминале: {live_count})",
        sessions.len()
    ));
    if !topics_on && cfg.telegram.use_topics {
        lines.push(format!(
            "<i>💡 Для отдельных веток под каждую сессию включите Threaded Mode / Topics у @BotFather для @{}.</i>",
            escape_html(&bot_name)
        ));
    }

    let mut rows: Vec<Vec<Value>> = Vec::new();
    if let Some(b) = panel_web_app_btn() {
        rows.push(vec![b]);
    }
    for s in sessions.iter().take(6) {
        let key = SessionKey::new(s.engine, s.id.clone());
        let st_icon = match s.state {
            SessionState::Busy => "⏳",
            SessionState::LiveExternal => "🖥",
            SessionState::Error => "⚠️",
            _ => "·",
        };
        let mark = if active.as_ref() == Some(&key) { "✓ " } else { "" };
        let title: String = s.title.chars().take(26).collect();
        let label = format!("{mark}{} {st_icon} {title}", s.engine.badge());
        let mut r = vec![btn(hub, label, CbAction::OpenSession(key.clone()))];
        if s.state == SessionState::Busy {
            r.push(btn(hub, "🛑", CbAction::StopSession(key)));
        }
        rows.push(r);
    }
    rows.push(vec![
        btn(hub, "➕ Новая", CbAction::NewMenu),
        btn(hub, "📋 Все сессии", CbAction::Sessions { filter: None }),
    ]);
    rows.push(vec![
        btn(hub, "📊 Usage", CbAction::Usage { force: false }),
        btn(hub, "🤖 Модели", CbAction::DefaultModelsMenu),
    ]);
    let mut bottom = vec![
        btn(hub, "📸 Снимок", CbAction::Shot),
        btn(hub, "🔄 Обновить", CbAction::Dashboard),
    ];
    if topics_on {
        bottom.push(btn(hub, "🧵 Ветки живых", CbAction::SyncLiveTopics));
    } else {
        bottom.push(btn(hub, "🧵 Топики?", CbAction::CheckTopics));
    }
    rows.push(bottom);
    (lines.join("\n"), json!({ "inline_keyboard": rows }))
}

pub async fn render_sessions_list(hub: &Arc<Hub>, filter: Option<AgentKind>) -> (String, Value) {
    let cfg = hub.config();
    let sessions = hub.agents.list_sessions(&cfg).await;
    let active = hub.agents.store.active_session();
    let filtered: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|s| filter.is_none_or(|f| s.engine == f))
        .collect();

    let head = match filter {
        None => "<b>📋 Все сессии (Claude · AGY · Local)</b>".to_string(),
        Some(e) => format!("<b>{} Сессии {}</b>", e.badge(), e.full_title()),
    };
    let mut lines = vec![head];
    if filtered.is_empty() {
        lines.push("Сессий пока нет.".into());
    } else {
        for s in filtered.iter().take(12) {
            let st = match s.state {
                SessionState::Busy => "⏳ думает",
                SessionState::LiveExternal => "🖥 терминал",
                SessionState::Stopped => "остановлен",
                SessionState::Error => "⚠️ ошибка",
                SessionState::Idle => "свободен",
            };
            let m = if s.model.is_empty() { "" } else { s.model.as_str() };
            let m_part = if m.is_empty() {
                String::new()
            } else {
                format!(" · <code>{}</code>", escape_html(m))
            };
            lines.push(format!(
                "{} <b>{}</b> — {st}{m_part} · <code>{}</code>",
                s.engine.badge(),
                escape_html(&s.title),
                escape_html(&s.cwd)
            ));
        }
    }

    let mut rows: Vec<Vec<Value>> = Vec::new();
    rows.push(vec![
        btn(hub, if filter.is_none() { "✓ Все" } else { "Все" }, CbAction::Sessions { filter: None }),
        btn(hub, if filter == Some(AgentKind::Claude) { "✓ 🟣" } else { "🟣" }, CbAction::Sessions { filter: Some(AgentKind::Claude) }),
        btn(hub, if filter == Some(AgentKind::Agy) { "✓ 🔵" } else { "🔵" }, CbAction::Sessions { filter: Some(AgentKind::Agy) }),
        btn(hub, if filter == Some(AgentKind::Local) { "✓ 🟢" } else { "🟢" }, CbAction::Sessions { filter: Some(AgentKind::Local) }),
    ]);
    for s in filtered.iter().take(8) {
        let key = SessionKey::new(s.engine, s.id.clone());
        let mark = if active.as_ref() == Some(&key) { "✓ " } else { "" };
        let title: String = s.title.chars().take(24).collect();
        let mut r = vec![btn(
            hub,
            format!("{mark}{} {title}", s.engine.badge()),
            CbAction::OpenSession(key.clone()),
        )];
        if s.state == SessionState::Busy {
            r.push(btn(hub, "🛑", CbAction::StopSession(key.clone())));
        }
        r.push(btn(hub, "🤖", CbAction::SessionModels { key: key.clone(), page: 0 }));
        r.push(btn(hub, "🗑", CbAction::DeleteAsk(key)));
        rows.push(r);
    }
    rows.push(vec![
        btn(hub, "➕ Новая", CbAction::NewMenu),
        btn(hub, "🎛 Пульт", CbAction::Dashboard),
    ]);
    (lines.join("\n"), json!({ "inline_keyboard": rows }))
}

fn bar(remaining_pct: f64) -> String {
    let filled = ((remaining_pct / 10.0).round() as usize).min(10);
    format!("{}{}", "▓".repeat(filled), "░".repeat(10 - filled))
}

fn format_bytes_gb(bytes: u64) -> String {
    format!("{:.1} ГБ", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

pub fn format_usage_html(u: &UsageReport) -> String {
    let mut lines = vec!["<b>📊 Лимиты и ресурсы</b>".to_string()];

    lines.push("\n<b>🔵 Antigravity (AGY)</b>".into());
    if let Some(err) = &u.agy_error {
        lines.push(format!("⚠️ {}", escape_html(err)));
    } else if u.agy.is_empty() {
        lines.push("Нет данных.".into());
    } else {
        let mut cur_group = String::new();
        for b in &u.agy {
            if b.group != cur_group {
                cur_group = b.group.clone();
                lines.push(format!("<i>{}</i>", escape_html(&cur_group)));
            }
            lines.push(format_bucket_line(b));
        }
    }

    lines.push("\n<b>🟣 Claude Code</b>".into());
    if let Some(err) = &u.claude_error {
        lines.push(format!("⚠️ {}", escape_html(err)));
    } else if u.claude.is_empty() {
        lines.push("Нет данных.".into());
    } else {
        for b in &u.claude {
            lines.push(format_bucket_line(b));
        }
    }

    lines.push("\n<b>🟢 Локальный (synaptixd)</b>".into());
    if !u.local.available {
        lines.push("Служба synaptixd недоступна.".into());
    } else {
        let models = if u.local.loaded_models.is_empty() {
            "нет загруженных".to_string()
        } else {
            u.local.loaded_models.join(", ")
        };
        lines.push(format!("Модели: <code>{}</code>", escape_html(&models)));
        lines.push(format!(
            "VRAM: <code>{}</code> · RAM: <code>{} / {}</code>",
            format_bytes_gb(u.local.vram_used_bytes),
            format_bytes_gb(u.local.ram_used_bytes),
            format_bytes_gb(u.local.ram_total_bytes),
        ));
        if u.local.kv_sessions > 0 {
            lines.push(format!(
                "KV-кэш: {} сессий · {} / {} токенов",
                u.local.kv_sessions, u.local.kv_tokens, u.local.kv_capacity
            ));
        }
    }
    lines.join("\n")
}

fn format_bucket_line(b: &UsageBucket) -> String {
    let reset = format_reset_short(b.resets_at.as_deref());
    let reset_part = if reset.is_empty() {
        String::new()
    } else {
        format!(" · сброс {reset}")
    };
    format!(
        "<code>{}</code> <b>{:.0}%</b> ост. ({:.0}% исп.) — {}{reset_part}",
        bar(b.remaining_pct),
        b.remaining_pct,
        b.used_pct,
        escape_html(&b.label),
    )
}

pub async fn render_usage_card(hub: &Arc<Hub>, force: bool) -> (String, Value) {
    let cfg = hub.config();
    let report = hub.agents.fetch_usage(&cfg, force).await;
    let text = format_usage_html(&report);
    let markup = json!({
        "inline_keyboard": [[
            btn(hub, "🔄 Обновить", CbAction::Usage { force: true }),
            btn(hub, "🤖 Модели", CbAction::DefaultModelsMenu),
            btn(hub, "🎛 Пульт", CbAction::Dashboard),
        ]]
    });
    (text, markup)
}

pub async fn render_models_picker(
    hub: &Arc<Hub>,
    engine: AgentKind,
    target_session: Option<SessionKey>,
    page: usize,
) -> (String, Value) {
    let cfg = hub.config();
    let list = hub.agents.list_models(&cfg, Some(engine)).await;
    let per_page = 8usize;
    let total_pages = (list.len().max(1) + per_page - 1) / per_page;
    let page = page.min(total_pages.saturating_sub(1));
    let slice = list.iter().skip(page * per_page).take(per_page);

    let title = match &target_session {
        Some(k) => format!(
            "<b>🤖 Модель для сессии</b> ({} <code>{}</code>)",
            k.engine.badge(),
            escape_html(&k.id.chars().take(12).collect::<String>())
        ),
        None => format!("<b>🤖 Модель по умолчанию: {}</b>", engine.full_title()),
    };
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for m in slice {
        let mark = if m.active && target_session.is_none() { "✓ " } else { "" };
        let label = format!("{mark}{}", m.title);
        let action = match &target_session {
            Some(k) => CbAction::ApplySessionModel {
                key: k.clone(),
                model: m.id.clone(),
            },
            None => CbAction::ApplyDefaultModel {
                engine,
                model: m.id.clone(),
            },
        };
        rows.push(vec![btn(hub, label, action)]);
    }
    if total_pages > 1 {
        let mut nav = Vec::new();
        if page > 0 {
            let prev = match &target_session {
                Some(k) => CbAction::SessionModels { key: k.clone(), page: page - 1 },
                None => CbAction::DefaultModelsList { engine, page: page - 1 },
            };
            nav.push(btn(hub, "◀️ Назад", prev));
        }
        if page + 1 < total_pages {
            let next = match &target_session {
                Some(k) => CbAction::SessionModels { key: k.clone(), page: page + 1 },
                None => CbAction::DefaultModelsList { engine, page: page + 1 },
            };
            nav.push(btn(hub, "Вперёд ▶️", next));
        }
        if !nav.is_empty() {
            rows.push(nav);
        }
    }
    rows.push(vec![btn(hub, "🎛 Пульт", CbAction::Dashboard)]);
    (title, json!({ "inline_keyboard": rows }))
}

pub fn render_default_models_menu(hub: &Arc<Hub>) -> (String, Value) {
    let cfg = hub.config();
    let show = |s: &str| -> String {
        if s.is_empty() {
            "по умолчанию".to_string()
        } else {
            s.to_string()
        }
    };
    let text = format!(
        "<b>🤖 Модели по умолчанию</b>\n\
        🟣 Claude Code: <code>{}</code>\n\
        🔵 Antigravity: <code>{}</code>\n\
        🟢 Local (synaptixd): <code>{}</code>\n\n\
        Выберите движок для смены модели:",
        escape_html(&show(&cfg.claude.model)),
        escape_html(&show(&cfg.agy.model)),
        escape_html(&show(&cfg.local.model)),
    );
    let markup = json!({
        "inline_keyboard": [
            [
                btn(hub, "🟣 Claude", CbAction::DefaultModelsList { engine: AgentKind::Claude, page: 0 }),
                btn(hub, "🔵 AGY", CbAction::DefaultModelsList { engine: AgentKind::Agy, page: 0 }),
                btn(hub, "🟢 Local", CbAction::DefaultModelsList { engine: AgentKind::Local, page: 0 }),
            ],
            [btn(hub, "🎛 Пульт", CbAction::Dashboard)]
        ]
    });
    (text, markup)
}

pub fn render_new_engine_menu(hub: &Arc<Hub>) -> (String, Value) {
    let text = "<b>➕ Новая сессия</b>\nВыберите агента:".to_string();
    let markup = json!({
        "inline_keyboard": [
            [
                btn(hub, "🟣 Claude Code", CbAction::NewPickProject { engine: AgentKind::Claude }),
                btn(hub, "🔵 Antigravity", CbAction::NewPickProject { engine: AgentKind::Agy }),
            ],
            [
                btn(hub, "🟢 Локальный (synaptixd)", CbAction::NewPickProject { engine: AgentKind::Local }),
            ],
            [btn(hub, "🎛 Пульт", CbAction::Dashboard)]
        ]
    });
    (text, markup)
}

pub fn render_new_project_menu(hub: &Arc<Hub>, engine: AgentKind) -> (String, Value) {
    let cfg = hub.config();
    let text = format!(
        "<b>➕ Новая сессия {}</b>\nВыберите рабочую папку:",
        engine.full_title()
    );
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for pair in cfg.projects.chunks(2) {
        let mut r = Vec::new();
        for p in pair {
            r.push(btn(
                hub,
                format!("📁 {}", p.name),
                CbAction::NewCreate {
                    engine,
                    cwd: p.path.clone(),
                },
            ));
        }
        rows.push(r);
    }
    rows.push(vec![
        btn(hub, "◀️ Агенты", CbAction::NewMenu),
        btn(hub, "🎛 Пульт", CbAction::Dashboard),
    ]);
    (text, json!({ "inline_keyboard": rows }))
}

pub async fn handle_callback(
    hub: &Arc<Hub>,
    cb_id: &str,
    msg_id: Option<i64>,
    thread_id: Option<i64>,
    data: &str,
) {
    let Some(action) = hub.tg.cb.get(data) else {
        let _ = hub.tg.answer_callback(cb_id, "Кнопка устарела — обновите /panel").await;
        return;
    };
    let _ = hub.tg.answer_callback(cb_id, "").await;
    match action {
        CbAction::Dashboard => {
            let (text, markup) = render_dashboard(hub).await;
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::Sessions { filter } => {
            let (text, markup) = render_sessions_list(hub, filter).await;
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::OpenSession(key) => {
            hub.agents.store.set_active_session(Some(&key));
            let cfg = hub.config();
            if let Some(info) = hub.agents.find_session(&cfg, &key).await {
                if let Some(tid) = crate::tg::topics::ensure_session_topic(hub, &info).await {
                    let link = crate::tg::topics::topic_url(&hub.tg.bot_username(), tid)
                        .map(|u| format!("\n<a href=\"{u}\">Перейти в ветку сессии</a>"))
                        .unwrap_or_default();
                    let _ = hub
                        .tg
                        .send_html_markup(
                            thread_id,
                            &format!("✅ Открыта сессия {} <b>{}</b>{link}", info.engine.badge(), escape_html(&info.title)),
                            None,
                        )
                        .await;
                } else {
                    let (head, markup) = session_header_card(hub, &info);
                    show_or_edit(
                        hub,
                        msg_id,
                        thread_id,
                        &format!("✅ Активный чат переключён:\n\n{head}"),
                        markup,
                    )
                    .await;
                }
            }
        }
        CbAction::StopSession(key) => {
            let cfg = hub.config();
            let stopped = hub.agents.stop_session(&cfg, &key).await;
            let msg = if stopped {
                "🛑 Сессия остановлена."
            } else {
                "Сейчас в этой сессии ничего не выполняется."
            };
            let _ = hub.tg.send_html_markup(thread_id, msg, None).await;
        }
        CbAction::DeleteAsk(key) => {
            let text = format!(
                "🗑 Удалить / закрыть сессию {} <code>{}</code>?",
                key.engine.badge(),
                escape_html(&key.id.chars().take(16).collect::<String>())
            );
            let markup = json!({
                "inline_keyboard": [[
                    btn(hub, "✅ Да, удалить", CbAction::DeleteConfirm(key)),
                    btn(hub, "Отмена", CbAction::Dashboard),
                ]]
            });
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::DeleteConfirm(key) => {
            let cfg = hub.config();
            let tid = hub.agents.delete_session(&cfg, &key).await;
            crate::tg::topics::delete_session_topic(hub, tid).await;
            let (text, markup) = render_dashboard(hub).await;
            show_or_edit(hub, msg_id, None, &format!("🗑 Сессия удалена.\n\n{text}"), markup).await;
        }
        CbAction::SessionModels { key, page } => {
            let (text, markup) = render_models_picker(hub, key.engine, Some(key), page).await;
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::ApplySessionModel { key, model } => {
            let res = hub.agents.set_session_model(&key, &model, "");
            let msg = match res {
                Ok(()) => format!("✅ Модель сессии: <code>{}</code>", escape_html(&model)),
                Err(e) => format!("⚠️ Не удалось сменить модель: {}", escape_html(&e.to_string())),
            };
            let _ = hub.tg.send_html_markup(thread_id, &msg, None).await;
        }
        CbAction::DefaultModelsMenu => {
            let (text, markup) = render_default_models_menu(hub);
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::DefaultModelsList { engine, page } => {
            let (text, markup) = render_models_picker(hub, engine, None, page).await;
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::ApplyDefaultModel { engine, model } => {
            let r = hub.set_default_model(engine, &model, "");
            let msg = match r {
                Ok(()) => format!(
                    "✅ Модель по умолчанию для {}: <code>{}</code>",
                    engine.full_title(),
                    escape_html(&model)
                ),
                Err(e) => format!("⚠️ {e}"),
            };
            let (menu, markup) = render_default_models_menu(hub);
            show_or_edit(hub, msg_id, thread_id, &format!("{msg}\n\n{menu}"), markup).await;
        }
        CbAction::NewMenu => {
            let (text, markup) = render_new_engine_menu(hub);
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::NewPickProject { engine } => {
            let (text, markup) = render_new_project_menu(hub, engine);
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::NewCreate { engine, cwd } => {
            let cfg = hub.config();
            match hub.agents.create_session(&cfg, engine, &cwd, "", "", "") {
                Ok(info) => {
                    if let Some(tid) = crate::tg::topics::ensure_session_topic(hub, &info).await {
                        let link = crate::tg::topics::topic_url(&hub.tg.bot_username(), tid)
                            .map(|u| format!("\n<a href=\"{u}\">Открыть ветку сессии</a>"))
                            .unwrap_or_default();
                        let _ = hub
                            .tg
                            .send_html_markup(
                                thread_id,
                                &format!(
                                    "✅ Создана сессия {} <b>{}</b> · <code>{}</code>{link}",
                                    info.engine.badge(),
                                    escape_html(&info.title),
                                    escape_html(&info.cwd)
                                ),
                                None,
                            )
                            .await;
                    } else {
                        let (head, markup) = session_header_card(hub, &info);
                        show_or_edit(hub, msg_id, thread_id, &format!("✅ Создана сессия:\n\n{head}"), markup).await;
                    }
                }
                Err(e) => {
                    let _ = hub
                        .tg
                        .send_html_markup(thread_id, &format!("⚠️ {}", escape_html(&e.to_string())), None)
                        .await;
                }
            }
        }
        CbAction::Usage { force } => {
            let (text, markup) = render_usage_card(hub, force).await;
            show_or_edit(hub, msg_id, thread_id, &text, markup).await;
        }
        CbAction::ForwardMenu(from) => {
            let cfg = hub.config();
            let sessions = hub.agents.list_sessions(&cfg).await;
            let mut rows = Vec::new();
            for s in sessions
                .into_iter()
                .filter(|s| !(s.engine == from.engine && s.id == from.id))
                .take(8)
            {
                let to = SessionKey::new(s.engine, s.id.clone());
                let title: String = s.title.chars().take(26).collect();
                rows.push(vec![btn(
                    hub,
                    format!("{} {title}", s.engine.badge()),
                    CbAction::ForwardTo {
                        from: from.clone(),
                        to,
                    },
                )]);
            }
            rows.push(vec![btn(hub, "Отмена", CbAction::Dashboard)]);
            let _ = hub
                .tg
                .send_html_markup(
                    thread_id,
                    "<b>🔄 Переслать последний ответ другому агенту:</b>",
                    Some(json!({ "inline_keyboard": rows })),
                )
                .await;
        }
        CbAction::ForwardTo { from, to } => {
            let Some(last) = hub.agents.last_answer(&from) else {
                let _ = hub
                    .tg
                    .send_html_markup(thread_id, "Нет последнего ответа для пересылки.", None)
                    .await;
                return;
            };
            let prompt = format!(
                "Контекст из сессии {} ({}):\n\n{}\n\nПрокомментируй или продолжи работу по этому результату.",
                from.engine.title(),
                from.id.chars().take(8).collect::<String>(),
                last
            );
            hub.dispatch_to_session("telegram", &to, prompt, None).await;
        }
        CbAction::Shot => {
            let path = syn_courier::data_dir().join("tg-shot.png");
            let ok = tokio::process::Command::new("synshot")
                .arg("--full")
                .arg(&path)
                .status()
                .await
                .is_ok_and(|s| s.success() && path.exists());
            if ok {
                let _ = hub.send_file(&path, "Экран компьютера", false, false).await;
                let _ = std::fs::remove_file(&path);
            } else {
                let _ = hub.tg.send_html_markup(thread_id, "⚠️ synshot не снял экран", None).await;
            }
        }
        CbAction::CheckTopics => {
            let on = hub.tg.refresh_bot_info().await;
            if on {
                let _ = crate::tg::topics::ensure_control_topic(hub).await;
                let _ = hub
                    .tg
                    .send_html_markup(thread_id, "✅ Режим топиков активен! Теперь каждая сессия получает свою ветку.", None)
                    .await;
            } else {
                let bot = hub.tg.bot_username();
                let _ = hub
                    .tg
                    .send_html_markup(
                        thread_id,
                        &format!(
                            "Топики ещё выключены у @{}. Откройте @BotFather → My Bots → @{} → Bot Settings → Threaded Mode / Topics и включите его, затем нажмите «Топики?» снова.",
                            escape_html(&bot),
                            escape_html(&bot)
                        ),
                        None,
                    )
                    .await;
            }
        }
        CbAction::SyncLiveTopics => {
            let cfg = hub.config();
            let sessions = hub.agents.list_sessions(&cfg).await;
            let mut ready = 0usize;
            for s in sessions
                .iter()
                .filter(|s| matches!(s.state, SessionState::Busy | SessionState::LiveExternal))
                .take(6)
            {
                if crate::tg::topics::ensure_session_topic(hub, s).await.is_some() {
                    ready += 1;
                }
            }
            let msg = if ready == 0 {
                "Сейчас нет запущенных сессий. Откройте любую из списка ниже или создайте новую.".to_string()
            } else {
                format!("🧵 Готово веток для живых сессий: {ready}")
            };
            let _ = hub.tg.send_html_markup(thread_id, &msg, None).await;
        }
    }
}

async fn show_or_edit(
    hub: &Arc<Hub>,
    msg_id: Option<i64>,
    thread_id: Option<i64>,
    html: &str,
    markup: Value,
) {
    if let Some(mid) = msg_id {
        if hub.tg.edit_html_markup(mid, html, Some(markup.clone())).await.is_ok() {
            return;
        }
    }
    let _ = hub.tg.send_html_markup(thread_id, html, Some(markup)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_data_fits_telegram_limit() {
        let reg = CallbackReg::default();
        let data = reg.put(CbAction::ApplySessionModel {
            key: SessionKey::new(AgentKind::Agy, "e50ce1f4-08c6-4675-864f-bb882b23f7ea"),
            model: "gemini-pro-orchestrator-neon-super-long-name".into(),
        });
        assert!(data.len() <= 64);
        assert!(reg.get(&data).is_some());
    }
}
