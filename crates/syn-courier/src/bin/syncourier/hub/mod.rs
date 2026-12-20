use std::sync::{Arc, Mutex, RwLock};

use anyhow::Context;
use syn_courier::{
    AgentKind, ChannelState, ChannelStatus, Config, NotifyMode, Recent, Request, Response,
    SessionKey, Status,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;

use crate::{agents, notify, router, tg, wa};

const RECENT_MAX: usize = 30;
pub const CHUNK: usize = 3500;

#[derive(Debug, Clone)]
pub struct Incoming {
    pub channel: String,
    pub text: String,
    pub thread_id: Option<i64>,
}

pub struct Hub {
    pub cfg: RwLock<Config>,
    pub status: Mutex<Status>,
    pub wa: wa::WhatsApp,
    pub tg: tg::Telegram,
    pub agents: Arc<agents::Registry>,
    last_channel: Mutex<String>,
    incoming_tx: mpsc::UnboundedSender<Incoming>,
    incoming_rx: Mutex<Option<mpsc::UnboundedReceiver<Incoming>>>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Hub {
    pub fn new() -> anyhow::Result<Self> {
        let dir = syn_courier::data_dir();
        std::fs::create_dir_all(&dir).with_context(|| dir.display().to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        let cfg = Config::load();
        let (tx, rx) = mpsc::unbounded_channel();
        let status = Status {
            channels: vec![
                ChannelStatus {
                    id: "whatsapp".into(),
                    title: "WhatsApp".into(),
                    ..Default::default()
                },
                ChannelStatus {
                    id: "telegram".into(),
                    title: "Telegram".into(),
                    ..Default::default()
                },
            ],
            notify: cfg.notify.mode,
            ..Default::default()
        };
        Ok(Self {
            agents: Arc::new(agents::Registry::new()),
            cfg: RwLock::new(cfg),
            status: Mutex::new(status),
            wa: wa::WhatsApp::default(),
            tg: tg::Telegram::default(),
            last_channel: Mutex::new(
                std::fs::read_to_string(syn_courier::data_dir().join("last_channel"))
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
            ),
            incoming_tx: tx,
            incoming_rx: Mutex::new(Some(rx)),
        })
    }

    pub fn config(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    pub fn set_channel(&self, id: &str, f: impl FnOnce(&mut ChannelStatus)) {
        let mut st = self.status.lock().unwrap();
        if let Some(c) = st.channels.iter_mut().find(|c| c.id == id) {
            f(c);
        }
    }

    pub fn channel_state(&self, id: &str) -> ChannelState {
        self.status
            .lock()
            .unwrap()
            .channel(id)
            .map(|c| c.state)
            .unwrap_or_default()
    }

    pub fn remember_entry(&self, dir: &str, text: &str, session: &str, engine: Option<AgentKind>) {
        let mut st = self.status.lock().unwrap();
        st.recent.push(Recent {
            dir: dir.into(),
            text: text.chars().take(300).collect(),
            at: now_ms(),
            session: session.into(),
            engine,
        });
        let n = st.recent.len();
        if n > RECENT_MAX {
            st.recent.drain(..n - RECENT_MAX);
        }
    }

    pub fn remember_pub(&self, dir: &str, text: &str) {
        self.remember_entry(dir, text, "", None);
    }

    pub fn incoming(&self, channel: &str, text: String) {
        self.incoming_in(channel, text, None);
    }

    pub fn incoming_in(&self, channel: &str, text: String, thread_id: Option<i64>) {
        self.remember_entry("in", &text, "", None);
        if channel != "local" {
            self.set_last_channel(channel);
        }
        let _ = self.incoming_tx.send(Incoming {
            channel: channel.into(),
            text,
            thread_id,
        });
    }

    pub fn set_default_model(&self, engine: AgentKind, model: &str, effort: &str) -> Result<(), String> {
        let mut c = self.config();
        match engine {
            AgentKind::Local => c.local.model = model.trim().to_string(),
            AgentKind::Agy => {
                c.agy.model = model.trim().to_string();
                if !effort.trim().is_empty() {
                    c.agy.effort = effort.trim().to_string();
                }
            }
            AgentKind::Claude => {
                c.claude.model = model.trim().to_string();
                if !effort.trim().is_empty() {
                    c.claude.effort = effort.trim().to_string();
                }
            }
        }
        c.save()?;
        *self.cfg.write().unwrap() = c;
        Ok(())
    }

    pub async fn say(self: &Arc<Self>, text: &str) {
        self.say_in(None, text).await;
    }

    pub async fn say_in(self: &Arc<Self>, thread_id: Option<i64>, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.remember_entry("out", text, "", None);
        let targets = self.targets();
        if targets.is_empty() {
            tracing::info!(
                "ни один канал не подключён, сообщение не отправлено: {}",
                text.chars().take(80).collect::<String>()
            );
            return;
        }
        for ch in targets {
            for part in split_chunks(text, CHUNK) {
                let r = match ch.as_str() {
                    "telegram" => self.tg.send_text_in(thread_id, &part).await,
                    _ => self.wa.send_self(&part).await,
                };
                if let Err(e) = r {
                    tracing::warn!("{ch}: не отправлено: {e:#}");
                }
            }
        }
    }

    pub async fn dispatch_to_session(
        self: &Arc<Self>,
        channel: &str,
        key: &SessionKey,
        text: String,
        thread_hint: Option<i64>,
    ) {
        let cfg = self.config();
        self.agents.store.set_active_session(Some(key));
        let mut thread_id = thread_hint.or_else(|| self.agents.store.get(key).and_then(|m| m.thread_id));
        if thread_id.is_none() && self.tg.topics_enabled() && cfg.telegram.use_topics {
            if let Some(info) = self.agents.find_session(&cfg, key).await {
                thread_id = crate::tg::topics::ensure_session_topic(self, &info).await;
            }
        }
        self.remember_entry("in", &text, &key.encode(), Some(key.engine));
        let rx = match self.agents.start_turn(&cfg, key, text) {
            Ok(Some(rx)) => rx,
            Ok(None) => return,
            Err(e) => {
                self.say_in(thread_id, &format!("⚠️ {} : {e:#}", key.engine.title())).await;
                return;
            }
        };
        let hub = self.clone();
        let mut cur_key = key.clone();
        let chan = channel.to_string();
        tokio::spawn(async move {
            let mut rx = rx;
            let targets = hub.targets();
            let send_tg = chan == "telegram" || targets.iter().any(|t| t == "telegram");
            let send_wa = chan == "whatsapp" || targets.iter().any(|t| t == "whatsapp");
            let mut streamer = crate::tg::stream::DraftStreamer::new(hub.clone(), thread_id);
            while let Some(ev) = rx.recv().await {
                match ev {
                    agents::TurnEvent::Started { session_id } => {
                        if !session_id.is_empty() && session_id != cur_key.id {
                            hub.agents.store.rebind_id(cur_key.engine, &cur_key.id, &session_id);
                            cur_key = SessionKey::new(cur_key.engine, session_id);
                        }
                    }
                    agents::TurnEvent::Delta(chunk) => {
                        hub.agents.record_delta(&cur_key, &chunk);
                        if send_tg {
                            streamer.on_delta(&chunk).await;
                        }
                    }
                    agents::TurnEvent::ToolStep(step) => {
                        hub.agents.record_step(&cur_key, &step);
                        if send_tg {
                            streamer.on_step(&step).await;
                        }
                    }
                    agents::TurnEvent::Done {
                        session_id,
                        text,
                        voiced,
                        model,
                    } => {
                        let final_key = hub.agents.finish_turn(
                            &cur_key,
                            (!session_id.is_empty()).then_some(session_id.as_str()),
                            (!model.is_empty()).then_some(model.as_str()),
                        );
                        let trimmed = if voiced && agents::claude::redundant_after_voice(&text) {
                            String::new()
                        } else {
                            text
                        };
                        if !trimmed.trim().is_empty() {
                            hub.agents.set_last_answer(&final_key, &trimmed);
                            hub.remember_entry("out", &trimmed, &final_key.encode(), Some(final_key.engine));
                            if send_tg {
                                let body = if thread_id.is_none() {
                                    format!("{} {}\n\n{}", final_key.engine.badge(), final_key.engine.title(), trimmed)
                                } else {
                                    trimmed.clone()
                                };
                                streamer.send_final(&final_key, &body).await;
                            }
                            if send_wa {
                                let wa_body = format!("{} {}: {}", final_key.engine.badge(), final_key.engine.title(), trimmed);
                                for part in split_chunks(&wa_body, CHUNK) {
                                    let _ = hub.wa.send_self(&part).await;
                                }
                            }
                        }
                        break;
                    }
                    agents::TurnEvent::Cancelled => {
                        hub.agents.finish_turn(&cur_key, None, None);
                        if send_tg {
                            let _ = hub.tg.send_text_in(thread_id, "🛑 Ход остановлен.").await;
                        }
                        break;
                    }
                    agents::TurnEvent::Error(err) => {
                        hub.agents.finish_turn(&cur_key, None, None);
                        let msg = format!("⚠️ {}: {err}", cur_key.engine.title());
                        hub.remember_entry("out", &msg, &cur_key.encode(), Some(cur_key.engine));
                        if send_tg {
                            let _ = hub.tg.send_text_in(thread_id, &msg).await;
                        }
                        if send_wa {
                            let _ = hub.wa.send_self(&msg).await;
                        }
                        break;
                    }
                }
            }
        });
    }

    pub fn set_last_channel(&self, ch: &str) {
        let mut l = self.last_channel.lock().unwrap();
        if *l != ch {
            *l = ch.to_string();
            let _ = std::fs::write(syn_courier::data_dir().join("last_channel"), ch);
        }
    }

    pub fn targets(&self) -> Vec<String> {
        let last = self.last_channel.lock().unwrap().clone();
        let delivery = self.cfg.read().unwrap().delivery;
        let online: Vec<String> = {
            let st = self.status.lock().unwrap();
            st.channels
                .iter()
                .filter(|c| c.state == ChannelState::Online)
                .map(|c| c.id.clone())
                .collect()
        };
        pick_targets(delivery, &online, &last)
    }

    pub fn target(&self) -> Option<String> {
        self.targets().into_iter().next()
    }

    pub async fn send_file(
        self: &Arc<Self>,
        path: &std::path::Path,
        caption: &str,
        voice: bool,
        as_file: bool,
    ) -> anyhow::Result<()> {
        let as_file = as_file || (!voice && crate::media::needs_document(path));
        let targets = self.targets();
        anyhow::ensure!(!targets.is_empty(), "ни один канал не подключён");
        let mut last_err = None;
        let mut sent = 0;
        for ch in &targets {
            let r = match ch.as_str() {
                "telegram" => self.tg.send_file(path, caption, voice, as_file).await,
                _ => self.wa.send_file_self(path, caption, voice, as_file).await,
            };
            match r {
                Ok(()) => sent += 1,
                Err(e) => {
                    tracing::warn!("{ch}: файл не отправлен: {e:#}");
                    last_err = Some(e);
                }
            }
        }
        match (sent, last_err) {
            (0, Some(e)) => Err(e),
            _ => Ok(()),
        }
    }

    pub async fn notify(self: &Arc<Self>, title: &str, body: &str, source: &str, app: &str) {
        self.notify_with_session(title, body, source, app, None).await;
    }

    pub async fn notify_with_session(
        self: &Arc<Self>,
        title: &str,
        body: &str,
        source: &str,
        app: &str,
        session_key: Option<SessionKey>,
    ) {
        let cfg = self.config();
        let from_claude = source == "claude";
        if from_claude {
            match cfg.notify.claude {
                syn_courier::ClaudeEvents::Never => return,
                syn_courier::ClaudeEvents::Always => {}
                syn_courier::ClaudeEvents::Away => {
                    if !notify::away(cfg.notify.away_minutes) {
                        return;
                    }
                }
            }
        } else {
            if cfg.notify.exclude.iter().any(|x| x.eq_ignore_ascii_case(app)) {
                return;
            }
            match cfg.notify.mode {
                NotifyMode::Claude => return,
                NotifyMode::All => {}
                NotifyMode::Away => {
                    if !notify::away(cfg.notify.away_minutes) {
                        return;
                    }
                }
            }
        }
        let head = if from_claude { "🟣" } else { "🔔" };
        let mut text = String::new();
        match (title.trim(), app.trim()) {
            ("", "") => text.push_str(head),
            (t, "") => text.push_str(&format!("{head} *{t}*")),
            ("", a) => text.push_str(&format!("{head} *{a}*")),
            (t, a) if t.eq_ignore_ascii_case(a) => text.push_str(&format!("{head} *{t}*")),
            (t, a) => text.push_str(&format!("{head} *{t}* · {a}")),
        }
        if !body.trim().is_empty() {
            text.push('\n');
            text.push_str(body.trim());
        }
        self.remember_entry(
            "out",
            &text,
            &session_key.as_ref().map(SessionKey::encode).unwrap_or_default(),
            session_key.as_ref().map(|k| k.engine),
        );
        let targets = self.targets();
        for ch in targets {
            if ch == "telegram" {
                let tid = session_key
                    .as_ref()
                    .and_then(|k| self.agents.store.get(k).and_then(|m| m.thread_id))
                    .or_else(|| self.agents.store.control_thread_id());
                let markup = session_key
                    .as_ref()
                    .map(|k| crate::tg::ui::hook_notify_markup(self, k));
                let chunks = split_chunks(&text, CHUNK);
                let last = chunks.len().saturating_sub(1);
                for (i, part) in chunks.iter().enumerate() {
                    let m = if i == last { markup.clone() } else { None };
                    let _ = self.tg.send_markdown_markup(tid, part, m).await;
                }
            } else {
                for part in split_chunks(&text, CHUNK) {
                    let _ = self.wa.send_self(&part).await;
                }
            }
        }
    }

    pub fn snapshot(&self) -> Status {
        let mut st = self.status.lock().unwrap().clone();
        let cfg = self.cfg.read().unwrap();
        st.notify = cfg.notify.mode;
        drop(cfg);
        let t = self.targets();
        st.active = if t.len() > 1 {
            "all".into()
        } else {
            t.into_iter().next().unwrap_or_default()
        };
        st.sessions = self.agents.cached_sessions();
        st.active_session = self.agents.store.active_session().map(|k| k.encode());
        st.usage = self.agents.usage.cached();
        st.telegram_topics_enabled = self.tg.topics_enabled();
        st.telegram_bot_username = self.tg.bot_username();
        st.panel_url = crate::panel::URL.lock().unwrap().clone();
        st
    }

    pub async fn run(self: Arc<Self>) -> anyhow::Result<()> {
        let path = syn_courier::socket_path();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).with_context(|| path.display().to_string())?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let hub = self.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((conn, _)) => {
                        let hub = hub.clone();
                        tokio::spawn(async move {
                            if let Err(e) = serve(hub, conn).await {
                                tracing::debug!("клиент: {e:#}");
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!("сокет: {e}");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        });

        let bg_hub = self.clone();
        tokio::spawn(async move {
            let mut tick = 0u64;
            loop {
                let cfg = bg_hub.config();
                let _ = bg_hub.agents.list_sessions(&cfg).await;
                if tick % 12 == 0 {
                    let _ = bg_hub.agents.fetch_usage(&cfg, false).await;
                }
                tick += 1;
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            }
        });

        notify::start(self.clone());
        crate::panel::start(self.clone());

        if self.config().whatsapp.enabled {
            self.wa.start(self.clone(), false).await;
        } else {
            self.set_channel("whatsapp", |c| c.state = ChannelState::Off);
        }

        if self.config().telegram.enabled {
            self.tg.start(self.clone()).await;
        } else {
            self.set_channel("telegram", |c| c.state = ChannelState::Off);
        }

        tracing::info!("syncourier запущен (3 равноправных бэкенда: local, agy, claude)");
        let mut rx = self
            .incoming_rx
            .lock()
            .unwrap()
            .take()
            .context("разводка уже запущена")?;
        let hub = self.clone();
        let router_task = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                router::handle(&hub, m).await;
            }
        });

        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            _ = term.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
            _ = router_task => {}
        }
        tracing::info!("остановка");
        self.agents.stop_all();
        self.wa.shutdown().await;
        let _ = std::fs::remove_file(&path);
        Ok(())
    }
}

async fn serve(hub: Arc<Hub>, conn: tokio::net::UnixStream) -> anyhow::Result<()> {
    let (r, mut w) = conn.into_split();
    let mut line = String::new();
    BufReader::new(r).read_line(&mut line).await?;
    let resp = match serde_json::from_str::<Request>(&line) {
        Ok(Request::Status) => Response {
            ok: true,
            status: Some(hub.snapshot()),
            ..Default::default()
        },
        Ok(Request::Sessions) => {
            let cfg = hub.config();
            let list = hub.agents.list_sessions(&cfg).await;
            Response {
                ok: true,
                sessions: Some(list),
                ..Default::default()
            }
        }
        Ok(Request::Usage { force }) => {
            let cfg = hub.config();
            let u = hub.agents.fetch_usage(&cfg, force).await;
            Response {
                ok: true,
                usage: Some(u),
                ..Default::default()
            }
        }
        Ok(Request::Models { engine }) => {
            let cfg = hub.config();
            let m = hub.agents.list_models(&cfg, engine).await;
            Response {
                ok: true,
                models: Some(m),
                ..Default::default()
            }
        }
        Ok(Request::CreateSession {
            engine,
            cwd,
            model,
            effort,
            title,
        }) => {
            let cfg = hub.config();
            match hub.agents.create_session(&cfg, engine, &cwd, &model, &effort, &title) {
                Ok(mut s) => {
                    s.thread_id = crate::tg::topics::ensure_session_topic(&hub, &s).await;
                    Response {
                        ok: true,
                        session: Some(s),
                        ..Default::default()
                    }
                }
                Err(e) => Response {
                    ok: false,
                    error: Some(format!("{e:#}")),
                    ..Default::default()
                },
            }
        }
        Ok(Request::SendTo { engine, id, text }) => {
            let key = SessionKey::new(engine, id);
            hub.dispatch_to_session("local", &key, text, None).await;
            Response {
                ok: true,
                ..Default::default()
            }
        }
        Ok(Request::StopSession { engine, id }) => {
            let cfg = hub.config();
            let key = SessionKey::new(engine, id);
            let _ = hub.agents.stop_session(&cfg, &key).await;
            Response {
                ok: true,
                ..Default::default()
            }
        }
        Ok(Request::DeleteSession { engine, id }) => {
            let cfg = hub.config();
            let key = SessionKey::new(engine, id);
            let tid = hub.agents.delete_session(&cfg, &key).await;
            crate::tg::topics::delete_session_topic(&hub, tid).await;
            Response {
                ok: true,
                ..Default::default()
            }
        }
        Ok(Request::SetSessionModel {
            engine,
            id,
            model,
            effort,
        }) => {
            let key = SessionKey::new(engine, id);
            match hub.agents.set_session_model(&key, &model, &effort) {
                Ok(()) => Response { ok: true, ..Default::default() },
                Err(e) => Response {
                    ok: false,
                    error: Some(format!("{e:#}")),
                    ..Default::default()
                },
            }
        }
        Ok(Request::SetDefaultModel {
            engine,
            model,
            effort,
        }) => match hub.set_default_model(engine, &model, &effort) {
            Ok(()) => Response { ok: true, ..Default::default() },
            Err(e) => Response {
                ok: false,
                error: Some(e),
                ..Default::default()
            },
        },
        Ok(Request::SelectSession { engine, id }) => {
            let key = SessionKey::new(engine, id);
            hub.agents.store.set_active_session(Some(&key));
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Ok(Request::History { engine, id, limit }) => {
            let cfg = hub.config();
            let key = SessionKey::new(engine, id);
            let h = hub.agents.history(&cfg, &key, limit.clamp(1, 200));
            Response {
                ok: true,
                history: Some(h),
                ..Default::default()
            }
        }
        Ok(Request::Link { channel }) if channel == "whatsapp" => {
            if !hub.config().whatsapp.enabled {
                let mut c = hub.config();
                c.whatsapp.enabled = true;
                let _ = c.save();
                *hub.cfg.write().unwrap() = c;
            }
            hub.wa.start(hub.clone(), true).await;
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Ok(Request::Unlink { channel }) if channel == "whatsapp" => {
            hub.wa.unlink(&hub).await;
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Ok(Request::Link { channel }) if channel == "telegram" => {
            hub.tg.start(hub.clone()).await;
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Ok(Request::Unlink { channel }) if channel == "telegram" => {
            hub.tg.unlink(&hub).await;
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Ok(Request::SetToken { channel, token }) if channel == "telegram" => {
            match hub.tg.set_token(hub.clone(), &token).await {
                Ok(()) => Response {
                    ok: true,
                    status: Some(hub.snapshot()),
                    ..Default::default()
                },
                Err(e) => Response {
                    ok: false,
                    error: Some(format!("{e:#}")),
                    ..Default::default()
                },
            }
        }
        Ok(Request::SetToken { channel, .. }) => Response {
            ok: false,
            error: Some(format!("у канала «{channel}» нет токена")),
            ..Default::default()
        },
        Ok(Request::Link { channel } | Request::Unlink { channel }) => Response {
            ok: false,
            error: Some(format!("канал «{channel}» пока не поддерживается")),
            ..Default::default()
        },
        Ok(Request::Notify { title, body, source }) => {
            let hub2 = hub.clone();
            tokio::spawn(async move { hub2.notify(&title, &body, &source, "").await });
            Response { ok: true, ..Default::default() }
        }
        Ok(Request::Hook { event }) => {
            let hub2 = hub.clone();
            tokio::spawn(async move { crate::hook::handle(hub2, event).await });
            Response { ok: true, ..Default::default() }
        }
        Ok(Request::SendFile {
            path,
            caption,
            voice,
            file,
        }) => {
            let p = std::path::PathBuf::from(&path);
            if !p.is_file() {
                Response {
                    ok: false,
                    error: Some(format!("нет файла {path}")),
                    ..Default::default()
                }
            } else if hub.target().is_none() {
                Response {
                    ok: false,
                    error: Some("ни один канал не подключён".into()),
                    ..Default::default()
                }
            } else {
                hub.remember_pub(
                    "out",
                    &format!(
                        "📎 {}",
                        p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                    ),
                );
                match hub.send_file(&p, &caption, voice, file).await {
                    Ok(()) => Response { ok: true, ..Default::default() },
                    Err(e) => Response {
                        ok: false,
                        error: Some(format!("{e:#}")),
                        ..Default::default()
                    },
                }
            }
        }
        Ok(Request::Say { text }) => match crate::media::synthesize(&text).await {
            Ok((ogg, _)) => {
                hub.remember_pub("out", &format!("🔊 {text}"));
                let r = hub.send_file(&ogg, "", true, false).await;
                let _ = std::fs::remove_file(&ogg);
                match r {
                    Ok(()) => Response { ok: true, ..Default::default() },
                    Err(e) => Response {
                        ok: false,
                        error: Some(format!("{e:#}")),
                        ..Default::default()
                    },
                }
            }
            Err(e) => Response {
                ok: false,
                error: Some(format!("{e:#}")),
                ..Default::default()
            },
        },
        Ok(Request::Ask { text }) => {
            hub.incoming("local", text);
            Response { ok: true, ..Default::default() }
        }
        Ok(Request::Reload) => {
            let c = Config::load();
            let wa_on = c.whatsapp.enabled;
            let tg_on = c.telegram.enabled;
            *hub.cfg.write().unwrap() = c;
            if !wa_on {
                hub.wa.shutdown().await;
                hub.set_channel("whatsapp", |c| c.state = ChannelState::Off);
            } else if hub.channel_state("whatsapp") == ChannelState::Off {
                hub.wa.start(hub.clone(), false).await;
            }
            if !tg_on {
                hub.tg.stop();
                hub.set_channel("telegram", |c| c.state = ChannelState::Off);
            } else if hub.channel_state("telegram") == ChannelState::Off {
                hub.tg.start(hub.clone()).await;
            }
            Response {
                ok: true,
                status: Some(hub.snapshot()),
                ..Default::default()
            }
        }
        Err(e) => Response {
            ok: false,
            error: Some(format!("запрос: {e}")),
            ..Default::default()
        },
    };
    let mut out = serde_json::to_string(&resp)?;
    out.push('\n');
    w.write_all(out.as_bytes()).await?;
    Ok(())
}

pub fn pick_targets(delivery: syn_courier::Delivery, online: &[String], last: &str) -> Vec<String> {
    use syn_courier::Delivery;
    let has = |c: &str| online.iter().any(|o| o == c);
    let prefer = |c: &str| -> Vec<String> {
        if has(c) {
            vec![c.to_string()]
        } else {
            online.first().cloned().into_iter().collect()
        }
    };
    match delivery {
        Delivery::All => online.to_vec(),
        Delivery::Whatsapp => prefer("whatsapp"),
        Delivery::Telegram => prefer("telegram"),
        Delivery::Last => prefer(last),
    }
}

pub fn split_chunks(text: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for line in text.split_inclusive('\n') {
        let n = line.chars().count();
        if cur_len + n > max && !cur.is_empty() {
            out.push(std::mem::take(&mut cur).trim_end().to_string());
            cur_len = 0;
        }
        if n > max {
            let mut piece = String::new();
            let mut plen = 0;
            for word in line.split_inclusive(' ') {
                let wl = word.chars().count();
                if plen + wl > max && !piece.is_empty() {
                    out.push(std::mem::take(&mut piece).trim_end().to_string());
                    plen = 0;
                }
                if wl > max {
                    let chars: Vec<char> = word.chars().collect();
                    for c in chars.chunks(max) {
                        out.push(c.iter().collect());
                    }
                    continue;
                }
                piece.push_str(word);
                plen += wl;
            }
            cur = piece;
            cur_len = plen;
            continue;
        }
        cur.push_str(line);
        cur_len += n;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim_end().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery() {
        use syn_courier::Delivery;
        let both = vec!["whatsapp".to_string(), "telegram".to_string()];
        assert_eq!(pick_targets(Delivery::Last, &both, "telegram"), vec!["telegram"]);
        assert_eq!(pick_targets(Delivery::Whatsapp, &both, "telegram"), vec!["whatsapp"]);
        assert_eq!(pick_targets(Delivery::All, &both, ""), both);
        let wa = vec!["whatsapp".to_string()];
        assert_eq!(pick_targets(Delivery::Telegram, &wa, ""), vec!["whatsapp"]);
        assert!(pick_targets(Delivery::All, &[], "").is_empty());
    }

    #[test]
    fn chunks() {
        assert_eq!(split_chunks("abc", 10), vec!["abc"]);
        let t = "раз два\nтри четыре\nпять";
        let v = split_chunks(t, 12);
        assert!(v.iter().all(|p| p.chars().count() <= 12), "{v:?}");
        assert_eq!(v.join("\n"), t);
        let long = "x".repeat(25);
        let v = split_chunks(&long, 10);
        assert_eq!(v.len(), 3);
        assert_eq!(v.concat(), long);
    }
}
