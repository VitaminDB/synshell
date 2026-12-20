use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use syn_assist::agent::{Agent, AgentEvent, DaemonBackend, CANCELLED};
use syn_assist::chat::{Chat, Role, Store};
use syn_courier::{AgentKind, ChatEntry, LocalConfig, ModelOption, SessionInfo, SessionKey, SessionState};
use tokio::sync::mpsc;

use crate::agents::store::SessionStore;
use crate::agents::TurnEvent;

const COURIER_ROLE: &str = "Ты работаешь через «Курьера» synshell: пользователь пишет тебе с телефона \
(Telegram или WhatsApp), итоговый текст твоего ответа уходит ему в мессенджер. Пиши коротко и по делу. \
У тебя есть полный инструмент `synlink` (управление этим компьютером `local`, телефоном `phone` и песочницей `sandbox`: \
снимки экрана и окон, UI-дерево, клики/жесты/набор текста, окна, команды, журналы, файлы, запись экрана). \
Вложения пользователя приходят строкой «[Пользователь прислал фото/документ/…: ПУТЬ]» — файл уже на диске. \
Голосовые уже распознаны (службой synaptix) и приходят с пометкой «[голосовое]». \
Чтобы отправить пользователю файл (снимок экрана, картинку, документ) — выполни через bash `syncourier send ПУТЬ [подпись]`. \
Чтобы ответить голосом — выполни `syncourier say ТЕКСТ` (текст для слуха: без разметки, ссылок и путей). \
Если ответил голосом — не дублируй ответ текстом, оставь итоговый текст пустым, кроме кода, путей и ссылок. \
Снимок экрана: `synlink` (`op: \"screenshot\", device: \"local\"`) или `synshot --full /tmp/screen.png`, затем `syncourier send ПУТЬ`.";

pub fn list_sessions(cfg: &LocalConfig, store: &SessionStore) -> Vec<SessionInfo> {
    let chat_store = Store::open();
    let summaries = chat_store.list();
    let mut out = Vec::new();
    for s in summaries.into_iter().take(30) {
        let key = SessionKey::new(AgentKind::Local, s.id.clone());
        let meta = store.get(&key);
        let chat_model = chat_store
            .load(&s.id)
            .map(|c| c.model)
            .unwrap_or_default();
        let model = if !chat_model.is_empty() {
            chat_model
        } else {
            meta.as_ref()
                .map(|m| m.model.clone())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| cfg.model.clone())
        };
        let cwd = meta
            .as_ref()
            .map(|m| m.cwd.clone())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| cfg.cwd.clone());
        let title = meta
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or(s.title);
        out.push(SessionInfo {
            engine: AgentKind::Local,
            id: s.id,
            title,
            cwd: syn_courier::short_path(&syn_courier::expand_home(&cwd).to_string_lossy()),
            model,
            effort: String::new(),
            state: SessionState::Idle,
            updated_ms: s.updated.max(0) as u64,
            preview: s.preview,
            external_kind: None,
            pid: None,
            thread_id: meta.and_then(|m| m.thread_id),
            active_step: None,
            error: None,
        });
    }
    out
}

pub fn create_session(
    cfg: &LocalConfig,
    store: &SessionStore,
    title: &str,
    cwd: &str,
    model: &str,
) -> anyhow::Result<SessionInfo> {
    let mut chat = Chat::new();
    let title = if title.trim().is_empty() {
        "Локальный чат".to_string()
    } else {
        title.trim().to_string()
    };
    chat.title = title.clone();
    chat.model = if model.trim().is_empty() {
        cfg.model.clone()
    } else {
        model.trim().to_string()
    };
    Store::open().save(&chat)?;
    let cwd_val = if cwd.trim().is_empty() {
        cfg.cwd.clone()
    } else {
        cwd.trim().to_string()
    };
    let key = SessionKey::new(AgentKind::Local, chat.id.clone());
    store.upsert(&key, |m| {
        m.title = title.clone();
        m.cwd = cwd_val.clone();
        m.model = chat.model.clone();
        m.created_by_courier = true;
        m.last_used_ms = crate::hub::now_ms();
    });
    Ok(SessionInfo {
        engine: AgentKind::Local,
        id: chat.id,
        title,
        cwd: syn_courier::short_path(&syn_courier::expand_home(&cwd_val).to_string_lossy()),
        model: chat.model,
        effort: String::new(),
        state: SessionState::Idle,
        updated_ms: chat.updated.max(0) as u64,
        preview: String::new(),
        external_kind: None,
        pid: None,
        thread_id: None,
        active_step: None,
        error: None,
    })
}

pub fn read_history(id: &str, limit: usize) -> Vec<ChatEntry> {
    let Some(chat) = Store::open().load(id) else {
        return Vec::new();
    };
    let model = (!chat.model.is_empty()).then(|| chat.model.clone());
    let mut entries: Vec<ChatEntry> = chat
        .messages
        .into_iter()
        .filter(|m| !m.compacted && matches!(m.role, Role::User | Role::Assistant) && !m.text.trim().is_empty())
        .map(|m| ChatEntry {
            role: match m.role {
                Role::User => "user".into(),
                _ => "assistant".into(),
            },
            text: m.text,
            at: m.time.max(0) as u64,
            model: if m.role == Role::Assistant { model.clone() } else { None },
        })
        .collect();
    if entries.len() > limit {
        entries.drain(..entries.len() - limit);
    }
    entries
}

pub fn set_model(id: &str, model: &str) -> anyhow::Result<()> {
    let store = Store::open();
    if let Some(mut chat) = store.load(id) {
        chat.model = model.trim().to_string();
        store.save(&chat)?;
    }
    Ok(())
}

pub fn delete_session(id: &str) -> anyhow::Result<()> {
    let _ = Store::open().delete(id);
    Ok(())
}

pub fn list_models(cfg: &LocalConfig) -> Vec<ModelOption> {
    let Ok(mut client) = synaptixd::Client::connect() else {
        return Vec::new();
    };
    let default_id = client
        .resolve(synaptixd::ModelKind::Llm)
        .ok()
        .map(|m| m.id)
        .unwrap_or_default();
    let mut out: Vec<ModelOption> = client
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.kind == synaptixd::ModelKind::Llm)
        .map(|m| {
            let active = if cfg.model.is_empty() {
                m.id == default_id
            } else {
                m.id == cfg.model
            };
            ModelOption {
                title: if m.title.is_empty() { m.id.clone() } else { m.title },
                id: m.id,
                engine: AgentKind::Local,
                active,
            }
        })
        .collect();
    out.sort_by(|a, b| a.title.cmp(&b.title));
    out
}

pub fn spawn_turn(
    cfg: LocalConfig,
    id: String,
    cwd: String,
    model_override: String,
    text: String,
    cancel: Arc<AtomicBool>,
    inbox: Arc<Mutex<Vec<String>>>,
    tx: mpsc::UnboundedSender<TurnEvent>,
) {
    tokio::task::spawn_blocking(move || {
        let store = Store::open();
        let mut chat = store.load(&id).unwrap_or_else(|| {
            let mut c = Chat::new();
            c.id = id.clone();
            c
        });
        let sys_cfg = synshell_common::config::Config::load().0.assistant;
        let auto_approve = cfg.permission_mode == "bypassPermissions" || sys_cfg.auto_approve;
        let mut agent = Agent::configured(
            Arc::new(DaemonBackend),
            &sys_cfg.disabled_tools,
            auto_approve,
            sys_cfg.autocompact,
        );
        agent = agent.approve(&sys_cfg.approved_tools);
        if sys_cfg.memory {
            agent = agent.with_memory(syn_assist::memory::resolve(&sys_cfg.memory_dir));
        }
        if sys_cfg.skills {
            agent = agent.with_skills(syn_assist::skills::resolve(&sys_cfg.skills_dir));
        }
        agent = agent.with_knowledge(
            sys_cfg
                .knowledge
                .iter()
                .map(|k| syn_assist::builtin::expand(k))
                .collect(),
        );
        agent = agent.with_recipes(syn_assist::pipeline::resolve(&sys_cfg.recipes_dir));

        let dir = syn_courier::expand_home(&cwd);
        let mut instructions = String::from(COURIER_ROLE);
        if dir.is_dir() {
            instructions.push_str(&format!("\nРабочая папка по умолчанию: {}.", dir.display()));
        }
        if !sys_cfg.instructions.trim().is_empty() {
            instructions.push_str("\n\n");
            instructions.push_str(sys_cfg.instructions.trim());
        }
        agent = agent.with_instructions(&instructions);
        let inbox_cb = inbox.clone();
        agent = agent.with_inbox(Arc::new(move || std::mem::take(&mut *inbox_cb.lock().unwrap())));

        if !model_override.trim().is_empty() {
            chat.model = model_override.trim().to_string();
        } else if chat.model.is_empty() && !cfg.model.trim().is_empty() {
            chat.model = cfg.model.trim().to_string();
        }
        let from = chat.messages.len();
        let mut voiced = false;
        let confirm = move |_tool: &str, _summary: &str| -> bool { auto_approve };
        let res = agent.run_turn(&mut chat, &text, &confirm, &cancel, &mut |ev| match &ev {
            AgentEvent::Text(chunk) => {
                if !chunk.is_empty() {
                    let _ = tx.send(TurnEvent::Delta(chunk.clone()));
                }
            }
            AgentEvent::ToolStart { name, summary } => {
                if name == "bash" && summary.contains("syncourier say") {
                    voiced = true;
                }
                let step = if summary.trim().is_empty() {
                    name.clone()
                } else {
                    format!("{name}: {}", summary.chars().take(60).collect::<String>())
                };
                let _ = tx.send(TurnEvent::ToolStep(step));
            }
            AgentEvent::Message(m) => {
                if m.tool_calls
                    .iter()
                    .any(|tc| tc.name == "bash" && tc.arguments.to_string().contains("syncourier say"))
                {
                    voiced = true;
                }
            }
            _ => {}
        });

        let answer = syn_assist::prompt::final_answer(&chat.messages[from.min(chat.messages.len())..]);
        let used_model = chat.model.clone();
        let _ = store.save(&chat);

        match res {
            Ok(()) => {
                let _ = tx.send(TurnEvent::Done {
                    session_id: chat.id,
                    text: answer,
                    voiced,
                    model: used_model,
                });
            }
            Err(e) if e == CANCELLED => {
                let _ = tx.send(TurnEvent::Cancelled);
            }
            Err(e) => {
                let _ = tx.send(TurnEvent::Error(e));
            }
        }
    });
}
