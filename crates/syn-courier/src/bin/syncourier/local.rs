//! Телефонный сеанс локальной модели — полноценный чат `syn-assist`
//! (служба `synaptixd`, все инструменты, навыки, память, базы знаний, рецепты и
//! полный `synlink`). Чат хранится в общем хранилище `syn_assist::chat::Store`,
//! так что виден и в «Ассистенте», и переживает перезапуск службы. Новые
//! сообщения во время хода попадают в `Agent::with_inbox`, `/stop` прерывает
//! генерацию, `/new [папка]` начинает новый чат.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use syn_assist::agent::{Agent, AgentEvent, DaemonBackend, CANCELLED};
use syn_assist::chat::{Chat, Store};
use syn_courier::{AssistantBackend, ClaudeConfig, ClaudeStatus};
use tokio::sync::mpsc;

/// Дополнение к системному промпту для режима Курьера (WhatsApp / Telegram).
const COURIER_ROLE: &str = "Ты работаешь через «Курьера» synshell: пользователь пишет тебе с телефона \
(WhatsApp или Telegram), итоговый текст твоего ответа уходит ему в мессенджер. Пиши коротко и по делу, \
обычным текстом: без таблиц и заголовков Markdown, выделение — *звёздочками*, код — в ```. \
У тебя есть полный инструмент `synlink` (управление этим компьютером `local`, телефоном `phone` и песочницей `sandbox`: \
снимки экрана и окон, UI-дерево, клики/жесты/набор текста, окна, команды, журналы, файлы, запись экрана). \
Вложения пользователя приходят строкой «[Пользователь прислал фото/документ/…: ПУТЬ]» — файл уже на диске. \
Голосовые уже распознаны и приходят с пометкой «[голосовое]». \
Чтобы отправить пользователю файл (снимок экрана, картинку, документ) — выполни через bash `syncourier send ПУТЬ [подпись]`. \
Чтобы ответить голосом — выполни `syncourier say ТЕКСТ` (текст для слуха: без разметки, ссылок и путей). \
Если ответил голосом — не дублируй ответ текстом, оставь итоговый текст пустым, кроме кода, путей и ссылок. \
Снимок экрана: `synlink` (`op: \"screenshot\", device: \"local\"`) или `synshot --full /tmp/screen.png`, затем `syncourier send ПУТЬ`.";

struct State {
    cfg: ClaudeConfig,
    cwd_override: Option<String>,
    chat: Chat,
    busy: bool,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    inbox: Arc<Mutex<Vec<String>>>,
}

pub struct Session {
    st: Arc<Mutex<State>>,
    tx: mpsc::UnboundedSender<String>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<String>>>,
}

fn chat_id_file() -> PathBuf {
    syn_courier::data_dir().join("local_chat_id")
}

fn new_courier_chat() -> Chat {
    let mut chat = Chat::new();
    chat.title = "Курьер".into();
    chat
}

fn load_chat() -> Chat {
    let store = Store::open();
    if let Ok(id) = std::fs::read_to_string(chat_id_file()) {
        let id = id.trim();
        if !id.is_empty() {
            if let Some(chat) = store.load(id) {
                return chat;
            }
        }
    }
    let chat = new_courier_chat();
    let _ = std::fs::write(chat_id_file(), &chat.id);
    chat
}

fn save_chat(chat: &Chat) {
    let store = Store::open();
    let _ = store.save(chat);
    let _ = std::fs::write(chat_id_file(), &chat.id);
}

impl Session {
    pub fn new(cfg: &ClaudeConfig) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let st = State {
            cfg: cfg.clone(),
            cwd_override: None,
            chat: load_chat(),
            busy: false,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            inbox: Arc::new(Mutex::new(Vec::new())),
        };
        Self { st: Arc::new(Mutex::new(st)), tx, rx: Mutex::new(Some(rx)) }
    }

    pub fn take_replies(&self) -> mpsc::UnboundedReceiver<String> {
        self.rx.lock().unwrap().take().expect("ответы локальной модели уже забраны")
    }

    pub fn reconfigure(&self, cfg: &ClaudeConfig) {
        self.st.lock().unwrap().cfg = cfg.clone();
    }

    pub fn status(&self) -> ClaudeStatus {
        let st = self.st.lock().unwrap();
        let model = st.cfg.local_model.trim();
        let name = if model.is_empty() { "synaptixd".to_string() } else { model.to_string() };
        ClaudeStatus {
            enabled: st.cfg.enabled,
            backend: AssistantBackend::Local,
            name,
            cwd: st.cwd_override.clone().unwrap_or_else(|| st.cfg.cwd.clone()),
            running: true,
            busy: st.busy,
            session_id: Some(st.chat.id.clone()),
            error: st.error.clone(),
        }
    }

    /// Отправить сообщение локальной модели. Если ход уже идёт — кладём в inbox агента.
    pub async fn send(&self, text: &str) -> anyhow::Result<()> {
        let (cfg, cwd, mut chat, cancel, inbox) = {
            let mut st = self.st.lock().unwrap();
            if st.busy {
                st.inbox.lock().unwrap().push(text.to_string());
                return Ok(());
            }
            st.busy = true;
            st.error = None;
            st.cancel.store(false, Ordering::Relaxed);
            st.inbox.lock().unwrap().clear();
            let cwd = st.cwd_override.clone().unwrap_or_else(|| st.cfg.cwd.clone());
            (st.cfg.clone(), cwd, st.chat.clone(), st.cancel.clone(), st.inbox.clone())
        };

        let st_ref = self.st.clone();
        let tx = self.tx.clone();
        let text = text.to_string();

        tokio::task::spawn_blocking(move || {
            let sys_cfg = synshell_common::config::Config::load().0.assistant;
            let auto_approve = cfg.permission_mode == "bypassPermissions" || sys_cfg.auto_approve;
            let mut agent = Agent::configured(Arc::new(DaemonBackend), &sys_cfg.disabled_tools, auto_approve, sys_cfg.autocompact);
            agent = agent.approve(&sys_cfg.approved_tools);
            if sys_cfg.memory {
                agent = agent.with_memory(syn_assist::memory::resolve(&sys_cfg.memory_dir));
            }
            if sys_cfg.skills {
                agent = agent.with_skills(syn_assist::skills::resolve(&sys_cfg.skills_dir));
            }
            agent = agent.with_knowledge(sys_cfg.knowledge.iter().map(|k| syn_assist::builtin::expand(k)).collect());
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

            chat.model = cfg.local_model.trim().to_string();
            let from = chat.messages.len();
            let mut voiced = false;

            let confirm = move |_tool: &str, _summary: &str| -> bool { auto_approve };
            let r = agent.run_turn(&mut chat, &text, &confirm, &cancel, &mut |ev| match &ev {
                AgentEvent::ToolStart { name, summary } if name == "bash" && summary.contains("syncourier say") => {
                    voiced = true;
                }
                AgentEvent::Message(m) => {
                    if m.tool_calls.iter().any(|tc| tc.name == "bash" && tc.arguments.to_string().contains("syncourier say")) {
                        voiced = true;
                    }
                }
                _ => {}
            });

            let answer = syn_assist::prompt::final_answer(&chat.messages[from.min(chat.messages.len())..]);
            save_chat(&chat);

            let err_msg = match &r {
                Ok(()) => None,
                Err(e) if e == CANCELLED => None,
                Err(e) => Some(e.clone()),
            };
            {
                let mut st = st_ref.lock().unwrap();
                // Если за время хода не сделали /new, сохраняем обновлённую историю.
                if st.chat.id == chat.id {
                    st.chat = chat;
                }
                st.busy = false;
                st.error = err_msg.clone();
            }

            if let Some(e) = err_msg {
                let _ = tx.send(format!("⚠️ Локальная модель: {e}"));
            } else if r.is_ok() {
                let text = if voiced && crate::claude::redundant_after_voice(&answer) { String::new() } else { answer };
                if !text.trim().is_empty() {
                    let _ = tx.send(text);
                }
            }
        });

        Ok(())
    }

    pub fn stop(&self) {
        let st = self.st.lock().unwrap();
        st.cancel.store(true, Ordering::Relaxed);
        st.inbox.lock().unwrap().clear();
    }

    pub fn reset(&self, cwd: Option<String>) {
        let mut st = self.st.lock().unwrap();
        st.cancel.store(true, Ordering::Relaxed);
        st.inbox.lock().unwrap().clear();
        st.chat = new_courier_chat();
        st.error = None;
        if cwd.is_some() {
            st.cwd_override = cwd;
        }
        save_chat(&st.chat);
    }
}
