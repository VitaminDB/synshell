use std::sync::Arc;

use syn_courier::{AgentKind, ChannelState, NotifyMode, SessionKey, SessionState};

use crate::hub::{Hub, Incoming};

const HELP: &str = "*Курьер* — управление 3 равноправными агентами (🟣 Claude · 🔵 AGY · 🟢 Local).\n\
/panel — интерактивный Центр управления\n\
/sessions — все сессии всех 3 движков\n\
/new [claude|agy|local] [папка] — создать сессию\n\
/use ИМЯ_ИЛИ_ID — переключить активную сессию\n\
/usage — лимиты AGY, Claude Code и VRAM synaptixd\n\
/models — переключить модели\n\
/model ИМЯ — сменить модель текущей сессии\n\
/stop — остановить текущий ход\n\
/delete — закрыть/удалить текущую сессию\n\
/status — состояние каналов и систем\n\
/notify claude|away|all — режим уведомлений\n\
/route last|whatsapp|telegram|all — куда отправлять ответы\n\
/help — эта справка";

fn session_for_context(hub: &Arc<Hub>, thread_id: Option<i64>) -> Option<SessionKey> {
    if let Some(tid) = thread_id {
        if let Some(meta) = hub.agents.store.find_by_thread(tid) {
            return Some(SessionKey::new(meta.engine, meta.id));
        }
    }
    hub.agents.store.active_session()
}

pub async fn handle(hub: &Arc<Hub>, m: Incoming) {
    let text = m.text.trim();
    let (cmd, rest) = match text.strip_prefix('/') {
        Some(t) => {
            let mut it = t.splitn(2, char::is_whitespace);
            (
                it.next().unwrap_or("").to_lowercase(),
                it.next().unwrap_or("").trim().to_string(),
            )
        }
        None => (String::new(), String::new()),
    };
    let is_tg = m.channel == "telegram";
    let tid = m.thread_id;

    match cmd.as_str() {
        "" => {
            if let Some(key) = session_for_context(hub, tid) {
                hub.dispatch_to_session(&m.channel, &key, text.to_string(), tid)
                    .await;
            } else if is_tg {
                let (dash, markup) = crate::tg::ui::render_dashboard(hub).await;
                let _ = hub
                    .tg
                    .send_html_markup(
                        tid,
                        &format!("Выберите сессию или создайте новую:\n\n{dash}"),
                        Some(markup),
                    )
                    .await;
            } else {
                hub.say("Активная сессия не выбрана. Используйте /sessions, /use ИМЯ или /new claude|agy|local.")
                    .await;
            }
        }
        "help" | "start" | "помощь" => {
            if is_tg && cmd == "start" {
                let (dash, markup) = crate::tg::ui::render_dashboard(hub).await;
                let _ = hub.tg.send_html_markup(tid, &dash, Some(markup)).await;
            } else {
                hub.say_in(tid, HELP).await;
            }
        }
        "panel" => {
            if is_tg {
                let (dash, markup) = crate::tg::ui::render_dashboard(hub).await;
                let _ = hub.tg.send_html_markup(tid, &dash, Some(markup)).await;
            } else {
                hub.say(HELP).await;
            }
        }
        "sessions" | "agents" => {
            if is_tg {
                let filter = AgentKind::parse(&rest);
                let (html, markup) = crate::tg::ui::render_sessions_list(hub, filter).await;
                let _ = hub.tg.send_html_markup(tid, &html, Some(markup)).await;
            } else {
                let cfg = hub.config();
                let list = hub.agents.list_sessions(&cfg).await;
                if list.is_empty() {
                    hub.say("Сессий нет. Создайте новую: /new claude|agy|local").await;
                } else {
                    let mut lines = vec!["*Все сессии*".to_string()];
                    for s in list.iter().take(15) {
                        let st = match s.state {
                            SessionState::Busy => "занят",
                            SessionState::LiveExternal => "терминал",
                            SessionState::Stopped => "остановлен",
                            SessionState::Error => "ошибка",
                            SessionState::Idle => "свободен",
                        };
                        lines.push(format!(
                            "{} {} ({}) — {st} · {}",
                            s.engine.badge(),
                            s.title,
                            s.id.chars().take(8).collect::<String>(),
                            s.cwd
                        ));
                    }
                    lines.push("Выбрать: /use ИМЯ".into());
                    hub.say(&lines.join("\n")).await;
                }
            }
        }
        "use" => {
            if rest.is_empty() {
                hub.say_in(tid, "Формат: /use ИМЯ_ИЛИ_ID (список: /sessions)").await;
                return;
            }
            let cfg = hub.config();
            match hub.agents.resolve_query(&cfg, &rest).await {
                Some(info) => {
                    let key = SessionKey::new(info.engine, info.id.clone());
                    hub.agents.store.set_active_session(Some(&key));
                    if is_tg {
                        let _ = crate::tg::topics::ensure_session_topic(hub, &info).await;
                        let (card, markup) = crate::tg::ui::session_header_card(hub, &info);
                        let _ = hub
                            .tg
                            .send_html_markup(tid, &format!("✅ Активная сессия:\n\n{card}"), Some(markup))
                            .await;
                    } else {
                        hub.say(&format!(
                            "✅ Активная сессия: {} {} ({})",
                            info.engine.badge(),
                            info.title,
                            info.cwd
                        ))
                        .await;
                    }
                }
                None => {
                    hub.say_in(tid, &format!("Сессия «{rest}» не найдена. Список: /sessions"))
                        .await;
                }
            }
        }
        "new" => {
            if rest.is_empty() && is_tg {
                let (html, markup) = crate::tg::ui::render_new_engine_menu(hub);
                let _ = hub.tg.send_html_markup(tid, &html, Some(markup)).await;
                return;
            }
            let mut it = rest.splitn(2, char::is_whitespace);
            let first = it.next().unwrap_or("");
            let second = it.next().unwrap_or("").trim();
            let Some(engine) = AgentKind::parse(first) else {
                hub.say_in(tid, "Укажите движок: /new claude|agy|local [папка]")
                    .await;
                return;
            };
            if !second.is_empty() && !syn_courier::expand_home(second).is_dir() {
                hub.say_in(tid, &format!("Нет такой папки: {second}")).await;
                return;
            }
            let cfg = hub.config();
            match hub.agents.create_session(&cfg, engine, second, "", "", "") {
                Ok(info) => {
                    if is_tg {
                        let _ = crate::tg::topics::ensure_session_topic(hub, &info).await;
                        let (card, markup) = crate::tg::ui::session_header_card(hub, &info);
                        let _ = hub
                            .tg
                            .send_html_markup(tid, &format!("✅ Создана сессия:\n\n{card}"), Some(markup))
                            .await;
                    } else {
                        hub.say(&format!(
                            "✅ Создана сессия: {} {} · {}",
                            info.engine.badge(),
                            info.title,
                            info.cwd
                        ))
                        .await;
                    }
                }
                Err(e) => hub.say_in(tid, &format!("⚠️ {e:#}")).await,
            }
        }
        "usage" => {
            let force = rest == "force" || rest == "refresh";
            if is_tg {
                let (html, markup) = crate::tg::ui::render_usage_card(hub, force).await;
                let _ = hub.tg.send_html_markup(tid, &html, Some(markup)).await;
            } else {
                let cfg = hub.config();
                let u = hub.agents.fetch_usage(&cfg, force).await;
                let mut lines = vec!["*Лимиты*".to_string()];
                for b in &u.agy {
                    lines.push(format!("🔵 {} ({}): {:.0}% ост.", b.group, b.label, b.remaining_pct));
                }
                for b in &u.claude {
                    lines.push(format!("🟣 Claude ({}): {:.0}% ост.", b.label, b.remaining_pct));
                }
                if u.local.available {
                    lines.push(format!(
                        "🟢 Local: VRAM {:.1} ГБ",
                        u.local.vram_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
                    ));
                }
                hub.say(&lines.join("\n")).await;
            }
        }
        "models" => {
            if is_tg {
                let (html, markup) = crate::tg::ui::render_default_models_menu(hub);
                let _ = hub.tg.send_html_markup(tid, &html, Some(markup)).await;
            } else {
                let cfg = hub.config();
                let list = hub.agents.list_models(&cfg, AgentKind::parse(&rest)).await;
                let mut lines = vec!["*Модели*".to_string()];
                for m in list.iter().take(25) {
                    let mark = if m.active { "✓ " } else { "" };
                    lines.push(format!("{mark}{} {} — {}", m.engine.badge(), m.id, m.title));
                }
                hub.say(&lines.join("\n")).await;
            }
        }
        "model" => {
            let Some(key) = session_for_context(hub, tid) else {
                hub.say_in(tid, "Сначала выберите сессию (/sessions).").await;
                return;
            };
            if rest.is_empty() {
                if is_tg {
                    let (html, markup) =
                        crate::tg::ui::render_models_picker(hub, key.engine, Some(key), 0).await;
                    let _ = hub.tg.send_html_markup(tid, &html, Some(markup)).await;
                } else {
                    hub.say("Формат: /model ИМЯ_МОДЕЛИ (список: /models)").await;
                }
                return;
            }
            match hub.agents.set_session_model(&key, &rest, "") {
                Ok(()) => hub.say_in(tid, &format!("✅ Модель сессии: {rest}")).await,
                Err(e) => hub.say_in(tid, &format!("⚠️ {e:#}")).await,
            }
        }
        "stop" => {
            let Some(key) = session_for_context(hub, tid) else {
                hub.say_in(tid, "Нет активной сессии.").await;
                return;
            };
            let cfg = hub.config();
            let was = hub.agents.stop_session(&cfg, &key).await;
            hub.say_in(
                tid,
                if was {
                    "🛑 Остановлено."
                } else {
                    "Сейчас ничего не выполняется."
                },
            )
            .await;
        }
        "delete" => {
            let Some(key) = session_for_context(hub, tid) else {
                hub.say_in(tid, "Нет активной сессии.").await;
                return;
            };
            let cfg = hub.config();
            let closed_tid = hub.agents.delete_session(&cfg, &key).await;
            crate::tg::topics::delete_session_topic(hub, closed_tid).await;
            hub.say_in(None, "🗑 Сессия удалена.").await;
        }
        "status" => {
            let s = hub.snapshot();
            let mut lines = vec!["*Курьер*".to_string()];
            for c in &s.channels {
                let st = match c.state {
                    ChannelState::Online => "подключён",
                    ChannelState::Linking => "ждёт QR",
                    ChannelState::Connecting => "подключается",
                    ChannelState::Unlinked => "не привязан",
                    ChannelState::Off => "выключен",
                    ChannelState::Error => "ошибка",
                };
                lines.push(format!(
                    "{}: {st}{}",
                    c.title,
                    c.account.as_ref().map(|a| format!(" · {a}")).unwrap_or_default()
                ));
            }
            lines.push(format!(
                "Топики Telegram: {}",
                if s.telegram_topics_enabled {
                    "включены"
                } else {
                    "выключены (включите Threaded Mode у @BotFather)"
                }
            ));
            let busy = s.sessions.iter().filter(|x| x.state == SessionState::Busy).count();
            lines.push(format!("Сессий: {} (активных ходов: {busy})", s.sessions.len()));
            lines.push(format!(
                "Уведомления: {}",
                match s.notify {
                    NotifyMode::Claude => "только Claude",
                    NotifyMode::Away => "все, когда меня нет",
                    NotifyMode::All => "все",
                }
            ));
            hub.say_in(tid, &lines.join("\n")).await;
        }
        "route" => {
            use syn_courier::Delivery;
            let d = match rest.as_str() {
                "last" => Some(Delivery::Last),
                "whatsapp" | "wa" => Some(Delivery::Whatsapp),
                "telegram" | "tg" => Some(Delivery::Telegram),
                "all" | "both" => Some(Delivery::All),
                _ => None,
            };
            match d {
                Some(d) => {
                    let mut c = hub.config();
                    c.delivery = d;
                    let r = c.save();
                    *hub.cfg.write().unwrap() = c;
                    hub.say_in(
                        tid,
                        match (r, d) {
                            (Err(e), _) => format!("Не сохранилось: {e}"),
                            (_, Delivery::Last) => "Отвечаю туда, откуда вы написали.".into(),
                            (_, Delivery::Whatsapp) => "Основной — WhatsApp.".into(),
                            (_, Delivery::Telegram) => "Основной — Telegram.".into(),
                            (_, Delivery::All) => "Отправляю в оба мессенджера.".into(),
                        }
                        .as_str(),
                    )
                    .await;
                }
                None => hub.say_in(tid, "Формат: /route last | whatsapp | telegram | all").await,
            }
        }
        "notify" => {
            let mode = match rest.as_str() {
                "claude" => Some(NotifyMode::Claude),
                "away" => Some(NotifyMode::Away),
                "all" => Some(NotifyMode::All),
                _ => None,
            };
            match mode {
                Some(mode) => {
                    let mut c = hub.config();
                    c.notify.mode = mode;
                    let r = c.save();
                    *hub.cfg.write().unwrap() = c;
                    hub.say_in(
                        tid,
                        match (r, mode) {
                            (Err(e), _) => format!("Не сохранилось: {e}"),
                            (_, NotifyMode::Claude) => "Буду присылать только события Claude.".into(),
                            (_, NotifyMode::Away) => "Буду присылать все уведомления, когда вас нет за компьютером.".into(),
                            (_, NotifyMode::All) => "Буду присылать все уведомления.".into(),
                        }
                        .as_str(),
                    )
                    .await;
                }
                None => hub.say_in(tid, "Формат: /notify claude | away | all").await,
            }
        }
        _ => hub.say_in(tid, &format!("Не знаю команды /{cmd}. /help — список.")).await,
    }
}
