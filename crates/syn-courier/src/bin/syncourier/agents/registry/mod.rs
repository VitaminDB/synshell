use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use syn_courier::{
    AgentKind, ChatEntry, Config, ModelOption, SessionInfo, SessionKey, SessionState, UsageReport,
};
use tokio::sync::mpsc;

use crate::agents::{agy, claude, local};
use crate::agents::store::SessionStore;
use crate::agents::usage::UsageCache;

#[derive(Debug, Clone)]
pub enum TurnEvent {
    Started { session_id: String },
    Delta(String),
    ToolStep(String),
    Done {
        session_id: String,
        text: String,
        voiced: bool,
        model: String,
    },
    Cancelled,
    Error(String),
}

pub struct ActiveTurn {
    pub cancel: Arc<AtomicBool>,
    pub inbox: Option<Arc<Mutex<Vec<String>>>>,
    pub partial: String,
    pub active_step: Option<String>,
}

#[derive(Default)]
struct ModelCache {
    agy: Vec<ModelOption>,
    agy_fetched_ms: u64,
}

pub struct Registry {
    pub store: SessionStore,
    pub usage: UsageCache,
    inflight: Mutex<HashMap<String, ActiveTurn>>,
    cached_sessions: Mutex<Vec<SessionInfo>>,
    last_answers: Mutex<HashMap<String, String>>,
    models_cache: Mutex<ModelCache>,
}

impl Registry {
    pub fn new() -> Self {
        Self {
            store: SessionStore::open(),
            usage: UsageCache::default(),
            inflight: Mutex::new(HashMap::new()),
            cached_sessions: Mutex::new(Vec::new()),
            last_answers: Mutex::new(HashMap::new()),
            models_cache: Mutex::new(ModelCache::default()),
        }
    }

    pub fn cached_sessions(&self) -> Vec<SessionInfo> {
        let mut list = self.cached_sessions.lock().unwrap().clone();
        self.overlay_inflight(&mut list);
        list
    }

    pub fn is_own_turn(&self, session_id: &str) -> bool {
        let map = self.inflight.lock().unwrap();
        map.keys()
            .any(|k| k.ends_with(&format!(":{session_id}")))
    }

    pub fn inflight_state(&self, key: &SessionKey) -> (bool, Option<String>, String) {
        let map = self.inflight.lock().unwrap();
        match map.get(&key.encode()) {
            Some(t) => (true, t.active_step.clone(), t.partial.clone()),
            None => (false, None, String::new()),
        }
    }

    pub fn last_answer(&self, key: &SessionKey) -> Option<String> {
        self.last_answers.lock().unwrap().get(&key.encode()).cloned()
    }

    pub fn set_last_answer(&self, key: &SessionKey, text: &str) {
        self.last_answers
            .lock()
            .unwrap()
            .insert(key.encode(), text.to_string());
    }

    fn overlay_inflight(&self, list: &mut [SessionInfo]) {
        let map = self.inflight.lock().unwrap();
        for s in list.iter_mut() {
            if let Some(t) = map.get(&s.key()) {
                s.state = SessionState::Busy;
                s.active_step = t.active_step.clone();
                if !t.partial.is_empty() {
                    s.preview = t
                        .partial
                        .lines()
                        .last()
                        .unwrap_or("")
                        .chars()
                        .take(120)
                        .collect();
                }
            }
        }
    }

    pub async fn list_sessions(&self, cfg: &Config) -> Vec<SessionInfo> {
        let mut all = Vec::new();
        let (claude_res, agy_res, local_res) = tokio::join!(
            async {
                if cfg.claude.enabled {
                    claude::list_sessions(&cfg.claude, &self.store).await
                } else {
                    Vec::new()
                }
            },
            async {
                if cfg.agy.enabled {
                    agy::list_sessions(&cfg.agy, &self.store).await
                } else {
                    Vec::new()
                }
            },
            async {
                if cfg.local.enabled {
                    local::list_sessions(&cfg.local, &self.store)
                } else {
                    Vec::new()
                }
            }
        );
        all.extend(claude_res);
        all.extend(agy_res);
        all.extend(local_res);
        self.overlay_inflight(&mut all);
        all.sort_by(|a, b| {
            let rank = |st: SessionState| match st {
                SessionState::Busy => 0u8,
                SessionState::LiveExternal => 1,
                SessionState::Idle => 2,
                SessionState::Stopped => 3,
                SessionState::Error => 4,
            };
            rank(a.state)
                .cmp(&rank(b.state))
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
        });
        *self.cached_sessions.lock().unwrap() = all.clone();
        all
    }

    pub async fn find_session(&self, cfg: &Config, key: &SessionKey) -> Option<SessionInfo> {
        let list = self.list_sessions(cfg).await;
        list.into_iter()
            .find(|s| s.engine == key.engine && s.id == key.id)
    }

    pub async fn resolve_query(&self, cfg: &Config, query: &str) -> Option<SessionInfo> {
        let q = query.trim();
        if let Some(k) = SessionKey::parse(q) {
            if let Some(s) = self.find_session(cfg, &k).await {
                return Some(s);
            }
        }
        let list = self.list_sessions(cfg).await;
        let low = q.to_lowercase();
        list.iter()
            .find(|s| s.id == q || s.title.eq_ignore_ascii_case(q))
            .or_else(|| {
                list.iter().find(|s| {
                    s.id.starts_with(q) || s.title.to_lowercase().contains(&low)
                })
            })
            .cloned()
    }

    pub fn create_session(
        &self,
        cfg: &Config,
        engine: AgentKind,
        cwd: &str,
        model: &str,
        effort: &str,
        title: &str,
    ) -> anyhow::Result<SessionInfo> {
        anyhow::ensure!(
            cfg.engine_enabled(engine),
            "{} выключен в настройках Курьера",
            engine.full_title()
        );
        let cwd = if cwd.trim().is_empty() {
            cfg.default_cwd(engine).to_string()
        } else {
            cwd.trim().to_string()
        };
        let model = if model.trim().is_empty() {
            cfg.default_model(engine).to_string()
        } else {
            model.trim().to_string()
        };
        let effort = if effort.trim().is_empty() {
            cfg.default_effort(engine).to_string()
        } else {
            effort.trim().to_string()
        };
        let info = match engine {
            AgentKind::Local => local::create_session(&cfg.local, &self.store, title, &cwd, &model)?,
            AgentKind::Agy => {
                let id = format!("new-{}", claude::generate_uuid_v4());
                let title = if title.trim().is_empty() {
                    format!("AGY · {}", dir_name(&cwd))
                } else {
                    title.trim().to_string()
                };
                let key = SessionKey::new(AgentKind::Agy, id.clone());
                self.store.upsert(&key, |m| {
                    m.title = title.clone();
                    m.cwd = cwd.clone();
                    m.model = model.clone();
                    m.effort = effort.clone();
                    m.created_by_courier = true;
                    m.last_used_ms = crate::hub::now_ms();
                });
                SessionInfo {
                    engine: AgentKind::Agy,
                    id,
                    title,
                    cwd: syn_courier::short_path(&syn_courier::expand_home(&cwd).to_string_lossy()),
                    model,
                    effort,
                    state: SessionState::Idle,
                    updated_ms: crate::hub::now_ms(),
                    preview: String::new(),
                    external_kind: None,
                    pid: None,
                    thread_id: None,
                    active_step: None,
                    error: None,
                }
            }
            AgentKind::Claude => {
                let id = claude::generate_uuid_v4();
                let title = if title.trim().is_empty() {
                    format!("Claude · {}", dir_name(&cwd))
                } else {
                    title.trim().to_string()
                };
                let key = SessionKey::new(AgentKind::Claude, id.clone());
                self.store.upsert(&key, |m| {
                    m.title = title.clone();
                    m.cwd = cwd.clone();
                    m.model = model.clone();
                    m.effort = effort.clone();
                    m.created_by_courier = true;
                    m.last_used_ms = crate::hub::now_ms();
                });
                SessionInfo {
                    engine: AgentKind::Claude,
                    id,
                    title,
                    cwd: syn_courier::short_path(&syn_courier::expand_home(&cwd).to_string_lossy()),
                    model,
                    effort,
                    state: SessionState::Idle,
                    updated_ms: crate::hub::now_ms(),
                    preview: String::new(),
                    external_kind: None,
                    pid: None,
                    thread_id: None,
                    active_step: None,
                    error: None,
                }
            }
        };
        let key = SessionKey::new(info.engine, info.id.clone());
        self.store.set_active_session(Some(&key));
        Ok(info)
    }

    pub fn start_turn(
        &self,
        cfg: &Config,
        key: &SessionKey,
        text: String,
    ) -> anyhow::Result<Option<mpsc::UnboundedReceiver<TurnEvent>>> {
        anyhow::ensure!(
            cfg.engine_enabled(key.engine),
            "{} выключен в настройках Курьера",
            key.engine.full_title()
        );
        let encoded = key.encode();
        {
            let map = self.inflight.lock().unwrap();
            if let Some(active) = map.get(&encoded) {
                if let Some(inbox) = &active.inbox {
                    inbox.lock().unwrap().push(text);
                    return Ok(None);
                }
                anyhow::bail!("сессия сейчас занята — дождитесь ответа или нажмите «Стоп»");
            }
        }
        let meta = self.store.get(key);
        let cwd = meta
            .as_ref()
            .map(|m| m.cwd.clone())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| cfg.default_cwd(key.engine).to_string());
        let model = meta
            .as_ref()
            .map(|m| m.model.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| cfg.default_model(key.engine).to_string());
        let effort = meta
            .as_ref()
            .map(|m| m.effort.clone())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| cfg.default_effort(key.engine).to_string());
        let title = meta.as_ref().map(|m| m.title.clone()).unwrap_or_default();

        self.store.upsert(key, |m| {
            m.last_used_ms = crate::hub::now_ms();
        });

        let cancel = Arc::new(AtomicBool::new(false));
        let inbox = (key.engine == AgentKind::Local).then(|| Arc::new(Mutex::new(Vec::new())));
        let (tx, rx) = mpsc::unbounded_channel();
        self.inflight.lock().unwrap().insert(
            encoded,
            ActiveTurn {
                cancel: cancel.clone(),
                inbox: inbox.clone(),
                partial: String::new(),
                active_step: None,
            },
        );

        match key.engine {
            AgentKind::Local => local::spawn_turn(
                cfg.local.clone(),
                key.id.clone(),
                cwd,
                model,
                text,
                cancel,
                inbox.unwrap(),
                tx,
            ),
            AgentKind::Agy => agy::spawn_turn(
                cfg.agy.clone(),
                key.id.clone(),
                cwd,
                model,
                effort,
                text,
                cancel,
                tx,
            ),
            AgentKind::Claude => claude::spawn_turn(
                cfg.claude.clone(),
                key.id.clone(),
                title,
                cwd,
                model,
                effort,
                text,
                cancel,
                tx,
            ),
        }
        Ok(Some(rx))
    }

    pub fn record_delta(&self, key: &SessionKey, chunk: &str) {
        if let Some(t) = self.inflight.lock().unwrap().get_mut(&key.encode()) {
            t.partial.push_str(chunk);
        }
    }

    pub fn record_step(&self, key: &SessionKey, step: &str) {
        if let Some(t) = self.inflight.lock().unwrap().get_mut(&key.encode()) {
            t.active_step = Some(step.to_string());
        }
    }

    pub fn finish_turn(&self, key: &SessionKey, new_id: Option<&str>, model: Option<&str>) -> SessionKey {
        self.inflight.lock().unwrap().remove(&key.encode());
        let final_key = if let Some(nid) = new_id.filter(|s| !s.is_empty() && *s != key.id) {
            self.store.rebind_id(key.engine, &key.id, nid);
            SessionKey::new(key.engine, nid.to_string())
        } else {
            key.clone()
        };
        if let Some(m) = model.filter(|s| !s.is_empty()) {
            self.store.upsert(&final_key, |meta| {
                if meta.model.is_empty() {
                    meta.model = m.to_string();
                }
                meta.last_used_ms = crate::hub::now_ms();
            });
        }
        final_key
    }

    pub async fn stop_session(&self, cfg: &Config, key: &SessionKey) -> bool {
        let local_active = {
            let map = self.inflight.lock().unwrap();
            if let Some(t) = map.get(&key.encode()) {
                t.cancel.store(true, Ordering::Relaxed);
                if let Some(inbox) = &t.inbox {
                    inbox.lock().unwrap().clear();
                }
                true
            } else {
                false
            }
        };
        if local_active {
            return true;
        }
        if key.engine == AgentKind::Claude {
            return claude::stop_external(&cfg.claude, &key.id).await.is_ok();
        }
        false
    }

    pub fn stop_all(&self) {
        for t in self.inflight.lock().unwrap().values() {
            t.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub async fn delete_session(&self, cfg: &Config, key: &SessionKey) -> Option<i64> {
        let _ = self.stop_session(cfg, key).await;
        match key.engine {
            AgentKind::Local => {
                let _ = local::delete_session(&key.id);
            }
            AgentKind::Agy => {
                agy::delete_session(&cfg.agy, &key.id).await;
            }
            AgentKind::Claude => {
                claude::remove_external(&cfg.claude, &key.id).await;
            }
        }
        self.store.remove(key).and_then(|m| m.thread_id)
    }

    pub fn set_session_model(
        &self,
        key: &SessionKey,
        model: &str,
        effort: &str,
    ) -> anyhow::Result<()> {
        if key.engine == AgentKind::Local {
            local::set_model(&key.id, model)?;
        }
        self.store.upsert(key, |m| {
            m.model = model.trim().to_string();
            if !effort.trim().is_empty() {
                m.effort = effort.trim().to_string();
            }
        });
        Ok(())
    }

    pub fn history(&self, cfg: &Config, key: &SessionKey, limit: usize) -> Vec<ChatEntry> {
        match key.engine {
            AgentKind::Local => local::read_history(&key.id, limit),
            AgentKind::Agy => agy::read_history(&key.id, limit),
            AgentKind::Claude => claude::read_history(&cfg.claude, &key.id, limit),
        }
    }

    pub async fn list_models(&self, cfg: &Config, engine: Option<AgentKind>) -> Vec<ModelOption> {
        let mut out = Vec::new();
        if engine.is_none() || engine == Some(AgentKind::Local) {
            let local_cfg = cfg.local.clone();
            if let Ok(v) = tokio::task::spawn_blocking(move || local::list_models(&local_cfg)).await {
                out.extend(v);
            }
        }
        if engine.is_none() || engine == Some(AgentKind::Agy) {
            let now = crate::hub::now_ms();
            let cached = {
                let c = self.models_cache.lock().unwrap();
                (!c.agy.is_empty() && now.saturating_sub(c.agy_fetched_ms) < 600_000)
                    .then(|| c.agy.clone())
            };
            let mut agy_list = match cached {
                Some(v) => v,
                None => {
                    let v = agy::list_models(&cfg.agy).await;
                    if !v.is_empty() {
                        let mut c = self.models_cache.lock().unwrap();
                        c.agy = v.clone();
                        c.agy_fetched_ms = now;
                    }
                    v
                }
            };
            for m in &mut agy_list {
                m.active = !cfg.agy.model.is_empty()
                    && (cfg.agy.model == m.id || cfg.agy.model == m.title);
            }
            out.extend(agy_list);
        }
        if engine.is_none() || engine == Some(AgentKind::Claude) {
            let seen: Vec<String> = self
                .cached_sessions
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.engine == AgentKind::Claude && !s.model.is_empty())
                .map(|s| s.model.clone())
                .collect();
            out.extend(claude::list_models(&cfg.claude, &seen));
        }
        out
    }

    pub async fn fetch_usage(&self, cfg: &Config, force: bool) -> UsageReport {
        self.usage.fetch(&cfg.agy, &cfg.claude, force).await
    }
}

fn dir_name(cwd: &str) -> String {
    let p = syn_courier::expand_home(cwd);
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "~".into())
}
