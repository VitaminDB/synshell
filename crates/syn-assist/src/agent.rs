use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;
use synaptixd::{Event, Generated, Message, Params};

use crate::chat::{Chat, ChatMsg, Role};
use crate::compact::{self, Scope};
use crate::tools::{Danger, Tool};

pub trait Backend: Send + Sync {
    fn chat(&self, model: &str, messages: Vec<Message>, tools: Vec<Value>, params: &Params, on_event: &mut dyn FnMut(Event)) -> Result<Generated, String>;

    /// То же, но прерывается флагом `cancel` посреди генерации (кнопка «Стоп»).
    /// По умолчанию — без прерывания: флаг смотрят только между шагами.
    fn chat_cancellable(&self, model: &str, messages: Vec<Message>, tools: Vec<Value>, params: &Params, cancel: &AtomicBool, on_event: &mut dyn FnMut(Event)) -> Result<Generated, String> {
        let _ = cancel;
        self.chat(model, messages, tools, params, on_event)
    }
}

/// Ошибка генерации, оборванной «Стопом».
pub const CANCELLED: &str = "остановлено";

pub struct DaemonBackend;

impl Backend for DaemonBackend {
    fn chat(&self, model: &str, messages: Vec<Message>, tools: Vec<Value>, params: &Params, on_event: &mut dyn FnMut(Event)) -> Result<Generated, String> {
        let mut c = synaptixd::Client::connect().map_err(|e| e.to_string())?;
        c.chat(model, messages, tools, params, |ev| on_event(ev)).map_err(|e| e.to_string())
    }

    /// Сторож в соседнем потоке: «Стоп» закрывает соединение — служба видит
    /// обрыв и прерывает генерацию, запрос возвращает ошибку.
    fn chat_cancellable(&self, model: &str, messages: Vec<Message>, tools: Vec<Value>, params: &Params, cancel: &AtomicBool, on_event: &mut dyn FnMut(Event)) -> Result<Generated, String> {
        let mut c = synaptixd::Client::connect().map_err(|e| e.to_string())?;
        let Some(canceller) = c.canceller() else {
            return c.chat(model, messages, tools, params, |ev| on_event(ev)).map_err(|e| e.to_string());
        };
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        canceller.cancel();
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            });
            let r = c.chat(model, messages, tools, params, |ev| on_event(ev));
            done.store(true, Ordering::Relaxed);
            match r {
                Err(_) if cancel.load(Ordering::Relaxed) => Err(CANCELLED.to_string()),
                r => r.map_err(|e| e.to_string()),
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    Text(String),
    Thinking(String),
    ToolText(String),
    ToolStart { name: String, summary: String },
    /// Ход текущего инструмента: шаг из всего (0/0 — только этап) и подпись.
    ToolProgress { step: usize, total: usize, label: String },
    /// Живой вывод текущего инструмента (терминал bash): кусок текста и stderr ли.
    ToolOutput { text: String, err: bool },
    Message(ChatMsg),
    Compacted(Vec<ChatMsg>),
    /// Расход после вызова модели: занято контекста, окно, этот вызов, всего за чат.
    Usage { prompt_tokens: usize, context: usize, last: crate::chat::Usage, total: usize },
    Done,
}

pub trait Confirm: Send + Sync {
    fn confirm(&self, tool: &str, summary: &str) -> bool;
}

impl<F: Fn(&str, &str) -> bool + Send + Sync> Confirm for F {
    fn confirm(&self, tool: &str, summary: &str) -> bool {
        self(tool, summary)
    }
}

pub struct Agent {
    pub backend: Arc<dyn Backend>,
    pub tools: Vec<Arc<dyn Tool>>,
    pub max_steps: usize,
    /// Мягкий предел: `max_steps` — порция шагов, которая продлевается, пока
    /// агент движется вперёд (за порцию не меньше четверти шагов — новые
    /// успешные вызовы, без повторов), но не дальше этого жёсткого предела.
    /// `None` — предел `max_steps` жёсткий.
    pub max_steps_hard: Option<usize>,
    pub auto_approve: bool,
    pub compact_percent: u32,
    pub subagent: bool,
    pub subagent_steps: usize,
    pub system: Option<String>,
    /// Указания пользователя — в конец системного промпта.
    pub instructions: Option<String>,
    /// Каталог памяти (см. `memory`); `None` — без памяти.
    pub memory: Option<std::path::PathBuf>,
    /// Инструменты, которые выполняются без подтверждения.
    pub approved: Vec<String>,
    /// Навыки (описания — в промпте).
    pub skills: Vec<crate::skills::Skill>,
    /// Папки баз знаний.
    pub knowledge: Vec<std::path::PathBuf>,
    /// Каталог рецептов (инструмент pipeline).
    pub recipes: Option<std::path::PathBuf>,
    /// Очередь сообщений пользователя, написанных во время хода: опрашивается
    /// после каждого шага модели (ответ допечатан, инструменты выполнены) —
    /// новые сообщения сразу входят в разговор, не дожидаясь конца всего хода.
    pub inbox: Option<Inbox>,
    /// Параметры генерации каждого шага (`temperature`, `top_p`, `max_tokens`…) —
    /// поверх настроек модели в службе; пусто — как настроено в службе.
    pub params: Params,
    /// Навыки приложения ([`Agent::with_skill_dirs`]) — без системных `models`/`nodes`.
    pub app_skills: bool,
    /// Подсказка модели, когда повтор вызова пропущен: у каждой программы своя
    /// (реверс — про run_rhai и decompile, монтаж — про команды редактора);
    /// `None` — общая [`REPEAT_HINT`].
    pub repeat_hint: Option<String>,
}

/// Общая подсказка при пропущенном повторе вызова.
pub const REPEAT_HINT: &str = "Похожий вызов уже повторялся — пропущен. Не повторяй одно и то же: смени подход, объедини проверки в один вызов (сценарий с циклом), а если нужного не получается — переходи к следующему пункту запроса, сохрани уже полученное и честно скажи, что не вышло.";

/// Забирает накопившиеся сообщения пользователя (пусто — нет новых).
pub type Inbox = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Сколько символов результата инструмента видит модель: декомпиляция и дампы строк в реверсе — десятки
/// тысяч символов; 12 000 резали их втрое, и агент работал по обрезку.
const TOOL_RESULT_LIMIT: usize = 32_000;
const SUBAGENT: &str = "subagent";
const TRUNCATED_PROMPT: &str = "Предыдущий ход оборвался на пределе длины: размышления заняли его целиком, и ни ответа, ни вызова инструмента не было. Рассуждай коротко и сразу дай ответ или вызови нужный инструмент.";
const LOOP_DETECTED: &str = "\u{1}loop_detected";
const LOOP_PROMPT: &str = "Предыдущий ответ зациклился на повторах и был прерван. Не повторяй фразы, рассуждай кратко и сразу дай конкретный ответ или вызови нужный инструмент.";
const LIMIT_PROMPT: &str = "Лимит шагов исчерпан. Больше не вызывай инструменты. Подведи итог ПО КАЖДОМУ пункту запроса: что удалось и где результат (сохранённые файлы, найденные значения), что осталось нерешённым. Если что-то получил, но не сохранил — так и скажи. Без вступления.";
const SUBAGENT_PROMPT: &str = "Ты — субагент: выполняешь одну узкую подзадачу инструментами и возвращаешь только краткий итог в 1–3 абзаца, без вступления. Истории основного разговора у тебя нет — опирайся только на текст задачи.";

impl Agent {
    pub fn new(backend: Arc<dyn Backend>, tools: Vec<Arc<dyn Tool>>) -> Self {
        Self { backend, tools, max_steps: 24, max_steps_hard: None, auto_approve: false, compact_percent: 85, subagent: true, subagent_steps: 16, system: None, instructions: None, memory: None, approved: Vec::new(), skills: Vec::new(), knowledge: Vec::new(), recipes: None, inbox: None, params: Params::new(), app_skills: false, repeat_hint: None }
    }

    /// Очередь сообщений пользователя во время хода (см. [`Agent::inbox`]).
    pub fn with_inbox(mut self, inbox: Inbox) -> Self {
        self.inbox = Some(inbox);
        self
    }

    /// Сообщения из очереди — в чат как сообщения пользователя. `true` — что-то пришло.
    fn take_inbox(&self, chat: &mut Chat, on: &mut dyn FnMut(AgentEvent)) -> bool {
        let Some(inbox) = &self.inbox else { return false };
        let msgs: Vec<String> = inbox().into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        for text in &msgs {
            crate::tools::set_request(text);
            let user = ChatMsg::user(text.as_str());
            chat.messages.push(user.clone());
            on(AgentEvent::Message(user));
        }
        !msgs.is_empty()
    }

    pub fn configured(backend: Arc<dyn Backend>, disabled: &[String], auto_approve: bool, autocompact: bool) -> Self {
        let mut a = Self::new(backend, crate::builtin::enabled(disabled));
        a.auto_approve = auto_approve;
        a.subagent = !disabled.iter().any(|d| d == SUBAGENT);
        if !autocompact {
            a.compact_percent = 0;
        }
        a
    }

    /// Память в каталоге `dir`: раздел в системном промпте и инструмент `memory`.
    pub fn with_memory(mut self, dir: std::path::PathBuf) -> Self {
        self.tools.push(Arc::new(crate::memory::MemoryTool { dir: dir.clone() }));
        self.memory = Some(dir);
        self
    }

    /// Инструменты без подтверждения (режим «сразу» в Параметрах).
    pub fn approve(mut self, tools: &[String]) -> Self {
        self.approved = tools.to_vec();
        self
    }

    /// Навыки из каталога `dir`: описания в промпте и инструмент `skill`.
    pub fn with_skills(mut self, dir: std::path::PathBuf) -> Self {
        // Встроенные навыки (модели, ноды) есть всегда — инструмент тоже.
        self.skills = crate::skills::list(&dir);
        self.tools.push(Arc::new(crate::skills::SkillTool::new(dir)));
        self
    }

    /// Навыки из нескольких каталогов (поздний важнее), без отключённых и
    /// без системных навыков synshell (`models`, `nodes`) — для приложений.
    pub fn with_skill_dirs(mut self, dirs: Vec<std::path::PathBuf>, disabled: Vec<String>) -> Self {
        self.skills = crate::skills::list_all(&dirs, &disabled);
        self.app_skills = true;
        if !self.skills.is_empty() {
            self.tools.push(Arc::new(crate::skills::SkillTool { dirs, disabled, system: false }));
        }
        self
    }

    /// Свои указания пользователя (роль, характер, манера ответов).
    pub fn with_instructions(mut self, text: &str) -> Self {
        let t = text.trim();
        self.instructions = (!t.is_empty()).then(|| t.to_string());
        self
    }

    /// Базы знаний (папки): список в промпте и инструмент `knowledge`.
    pub fn with_knowledge(mut self, roots: Vec<std::path::PathBuf>) -> Self {
        let roots: Vec<_> = roots.into_iter().filter(|r| r.is_dir()).collect();
        if !roots.is_empty() {
            self.tools.push(Arc::new(crate::kb::KnowledgeTool { roots: roots.clone() }));
            self.knowledge = roots;
        }
        self
    }

    /// Сценарии и рецепты: инструмент `pipeline`, список рецептов в промпте.
    pub fn with_recipes(mut self, dir: std::path::PathBuf) -> Self {
        self.tools.push(Arc::new(crate::pipeline::PipelineTool { dir: dir.clone() }));
        self.recipes = Some(dir);
        self
    }

    fn approved(&self, tool: &str) -> bool {
        self.auto_approve || self.approved.iter().any(|t| t == tool)
    }

    /// Итоговый системный промпт (база, навыки, базы знаний, рецепты, память, указания).
    pub fn system_prompt(&self) -> String {
        let mut s = self.system.clone().unwrap_or_else(|| crate::prompt::build(&self.tools));
        // у приложений (with_skill_dirs) системных навыков models/nodes нет — не упоминать их
        s.push_str(&crate::skills::prompt_section_for(!self.app_skills));
        s.push_str(&crate::kb::prompt_section(&self.knowledge));
        if let Some(dir) = &self.recipes {
            s.push_str(&crate::pipeline::prompt_section(dir));
        }
        if let Some(dir) = &self.memory {
            s.push_str(&crate::memory::prompt_section(dir));
        }
        if let Some(t) = &self.instructions {
            s.push_str("\n\n# Указания пользователя\nРоль, характер и манеру ответов задаёт пользователь — следуй им всегда, не отказываясь от инструментов и правил выше:\n");
            s.push_str(t);
        }
        s
    }

    pub fn history(&self, chat: &Chat) -> Vec<Message> {
        let mut system = self.system_prompt();
        let summaries: Vec<&str> = chat.messages.iter().filter(|m| m.role == Role::Summary && !m.compacted).map(|m| m.text.trim()).collect();
        if !summaries.is_empty() {
            system.push_str("\n\nСводка более ранней части разговора (исходные сообщения скрыты):\n");
            system.push_str(&summaries.join("\n\n"));
        }
        let mut out = vec![Message::system(system)];
        // Размышления модели — только для ответов текущего хода (после последнего сообщения
        // пользователя): без них на следующем шаге она теряет план и повторяет те же вызовы, а
        // размышления прошлых ходов шаблон Qwen3 тоже оставил бы и раздул контекст.
        let last_user = chat.messages.iter().rposition(|m| m.role == Role::User && !m.compacted);
        for (i, m) in chat.messages.iter().enumerate().filter(|(_, m)| !m.compacted) {
            match m.role {
                Role::User => {
                    let (extra, media) = crate::attach::describe_for(&m.files, &chat.model);
                    let mut text = m.text.clone();
                    if !extra.is_empty() {
                        text.push_str("\n\n[Вложения пользователя]");
                        text.push_str(&extra);
                    }
                    let mut msg = Message::user(text);
                    msg.media = media;
                    out.push(msg);
                }
                Role::Assistant => {
                    let mut msg = Message::assistant(m.text.clone());
                    msg.tool_calls = m.tool_calls.clone();
                    if last_user.is_some_and(|u| i > u) && !m.thinking.trim().is_empty() {
                        msg.reasoning = Some(m.thinking.clone());
                    }
                    out.push(msg);
                }
                Role::Tool => {
                    let name = m.tool.as_ref().map(|t| t.name.as_str()).unwrap_or("tool");
                    let mut msg = Message::tool(name, crate::tools::truncate(&m.text, TOOL_RESULT_LIMIT));
                    // Картинки результата (снимок экрана, просмотр файла) модель видит;
                    // своё созданное (media) — нет: описание она и так знает, а
                    // картинка в ответе инструмента сбивает некоторые модели.
                    if name != "media" {
                        msg.media = crate::attach::media_of(&m.files);
                    }
                    out.push(msg);
                }
                Role::Summary => {}
            }
        }
        out
    }

    /// Схемы инструментов, которые уходят модели вместе с запросом (пул — одним autotools).
    /// Загруженные в разговоре инструменты пула объявляются полной схемой в
    /// конце списка, в порядке загрузки: модели вроде Mistral зовут только
    /// объявленное и без схемы подменяют вызов чужим инструментом (`bash true`
    /// вместо `media`). Голова списка при этом не меняется — сброс KV-кэша
    /// только от места новой схемы и только в момент загрузки.
    pub fn schemas(&self, chat: &Chat) -> Vec<Value> {
        let mut v: Vec<Value> = self.tools.iter().filter(|t| !t.pooled()).map(|t| crate::tools::schema(t.as_ref())).collect();
        let pool: Vec<&Arc<dyn Tool>> = self.tools.iter().filter(|t| t.pooled()).collect();
        if !pool.is_empty() {
            v.push(autotools_schema(&pool));
        }
        if self.subagent {
            v.push(subagent_schema());
        }
        v.extend(self.loaded_pool(chat).into_iter().map(|t| crate::tools::schema(t.as_ref())));
        v
    }

    /// Инструменты пула, загруженные через `autotools` в этом разговоре
    /// (не свёрнутые сжатием), — в порядке загрузки.
    fn loaded_pool(&self, chat: &Chat) -> Vec<&Arc<dyn Tool>> {
        let mut out: Vec<&Arc<dyn Tool>> = Vec::new();
        for m in chat.messages.iter().filter(|m| !m.compacted && m.tool.as_ref().is_some_and(|t| t.name == AUTOTOOLS && t.ok)) {
            let mut found: Vec<(usize, &Arc<dyn Tool>)> = self
                .tools
                .iter()
                .filter(|t| t.pooled() && !out.iter().any(|o| o.name() == t.name()))
                .filter_map(|t| m.text.find(&loaded_mark(t.name())).map(|at| (at, t)))
                .collect();
            found.sort_by_key(|(at, _)| *at);
            out.extend(found.into_iter().map(|(_, t)| t));
        }
        out
    }

    fn find(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.name() == name)
    }

    fn over_threshold(&self, chat: &Chat) -> bool {
        self.compact_percent > 0 && chat.context > 0 && chat.prompt_tokens * 100 >= chat.context * self.compact_percent as usize
    }

    pub fn run_turn(&self, chat: &mut Chat, user_text: &str, confirm: &dyn Confirm, cancel: &AtomicBool, on: &mut dyn FnMut(AgentEvent)) -> Result<(), String> {
        self.run_turn_files(chat, user_text, Vec::new(), confirm, cancel, on)
    }

    pub fn run_turn_files(
        &self,
        chat: &mut Chat,
        user_text: &str,
        files: Vec<PathBuf>,
        confirm: &dyn Confirm,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), String> {
        crate::tools::set_request(user_text);
        let mut user = ChatMsg::user(user_text);
        user.files = files;
        chat.messages.push(user.clone());
        on(AgentEvent::Message(user));
        if self.over_threshold(chat) && self.compact(chat, Scope::BetweenTurns)? {
            on(AgentEvent::Compacted(chat.messages.clone()));
        }
        self.continue_turn(chat, confirm, cancel, on)
    }

    fn generate(&self, chat: &mut Chat, history: Vec<Message>, tools: Vec<Value>, cancel: &AtomicBool, on: &mut dyn FnMut(AgentEvent)) -> Result<Generated, String> {
        let mut params = self.params.clone();
        if chat.thinking {
            params = params.with("thinking", true);
            if !chat.reasoning.is_empty() {
                params = params.with("reasoning", chat.reasoning.clone());
            }
        }
        if chat.uncensored {
            params = params.with("uncensored", true);
        }
        let abort = AtomicBool::new(cancel.load(Ordering::Relaxed));
        let looped = AtomicBool::new(false);
        let done = AtomicBool::new(false);
        let mut guard = crate::loop_guard::LoopGuard::default();
        let res = std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        abort.store(true, Ordering::Relaxed);
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            });
            let r = self.backend.chat_cancellable(&chat.model, history, tools, &params, &abort, &mut |ev| match ev {
                Event::Token { text } => {
                    if guard.push_text(&text) {
                        looped.store(true, Ordering::Relaxed);
                        abort.store(true, Ordering::Relaxed);
                    }
                    on(AgentEvent::Text(text));
                }
                Event::Thinking { text } => {
                    if guard.push_thinking(&text) {
                        looped.store(true, Ordering::Relaxed);
                        abort.store(true, Ordering::Relaxed);
                    }
                    on(AgentEvent::Thinking(text));
                }
                Event::ToolText { text } => {
                    if guard.push_tool_text(&text) {
                        looped.store(true, Ordering::Relaxed);
                        abort.store(true, Ordering::Relaxed);
                    }
                    on(AgentEvent::ToolText(text));
                }
                _ => {}
            });
            done.store(true, Ordering::Relaxed);
            r
        });
        if looped.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
            return Err(LOOP_DETECTED.to_string());
        }
        let out = res?;
        if out.context > 0 {
            chat.prompt_tokens = out.prompt_tokens + out.tokens;
            chat.context = out.context;
        }
        chat.last = crate::chat::Usage { prompt: out.prompt_tokens, tokens: out.tokens, cached: out.cached_tokens, prefill_ms: out.prefill_ms, decode_ms: out.decode_ms };
        chat.total_tokens += out.tokens;
        on(AgentEvent::Usage { prompt_tokens: chat.prompt_tokens, context: chat.context, last: chat.last, total: chat.total_tokens });
        Ok(out)
    }

    fn push_reply(&self, chat: &mut Chat, out: &Generated, on: &mut dyn FnMut(AgentEvent)) -> ChatMsg {
        let reply = ChatMsg::assistant(out.text.trim().to_string(), out.thinking.trim().to_string(), out.tool_calls.clone());
        chat.messages.push(reply.clone());
        chat.updated = crate::chat::now();
        on(AgentEvent::Message(reply.clone()));
        reply
    }

    pub fn continue_turn(&self, chat: &mut Chat, confirm: &dyn Confirm, cancel: &AtomicBool, on: &mut dyn FnMut(AgentEvent)) -> Result<(), String> {
        let mut pending_tools = false;
        // недавние вызовы инструментов (имя+аргументы) — защита от зацикливания:
        // один и тот же вызов снова и снова не выполняется, а разворачивается в
        // подсказку сменить подход
        let mut recent: Vec<(String, String)> = Vec::new();
        // «форма» вызова: числа (0x… и десятичные) свёрнуты в N — чтобы ловить
        // churn из почти одинаковых вызовов с разными адресами/диапазонами
        // (hexdump кусков, disasm соседних адресов): структурно это один и тот же приём
        let mut recent_shapes: Vec<String> = Vec::new();
        // пропущенные повторы подряд: модель не выходит из петли и после подсказки (hexspire:
        // 25 одинаковых string_refs до лимита шагов) — после трёх ход заканчивается итогом
        let mut skipped = 0u32;
        // для stateful-инструментов ловим только реальное зацикливание (тот же вызов подряд с тем же выводом)
        let mut last_stateful: Option<(String, String, String)> = None;
        let mut stateful_streak = 0u32;
        let mut retried = false;
        let mut loop_retries = 0u8;
        let mut nudge: Option<&str> = None;
        let mut budget = self.max_steps;
        let mut step = 0usize;
        let mut progress = 0usize;
        loop {
            if step >= budget {
                match self.max_steps_hard {
                    Some(cap) if budget < cap && skipped == 0 && progress * 4 >= self.max_steps.max(1) => {
                        budget = (budget + self.max_steps.max(1)).min(cap);
                        progress = 0;
                    }
                    _ => break,
                }
            }
            step += 1;
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let mut history = self.history(chat);
            if let Some(n) = nudge.take() {
                history.push(Message::user(n));
            }
            let schemas = self.schemas(chat);
            let out = match self.generate(chat, history, schemas, cancel, on) {
                Ok(out) => {
                    loop_retries = 0;
                    out
                }
                Err(_) if cancel.load(Ordering::Relaxed) => {
                    pending_tools = false;
                    break;
                }
                Err(e) if e == LOOP_DETECTED => {
                    loop_retries += 1;
                    if loop_retries <= 2 {
                        nudge = Some(LOOP_PROMPT);
                        continue;
                    }
                    let mut out = Generated::default();
                    out.text = "Ответ прерван: модель несколько раз подряд зациклилась на повторах.".into();
                    self.push_reply(chat, &out, on);
                    pending_tools = false;
                    break;
                }
                Err(e) => return Err(e),
            };
            // Оборван на пределе длины, а ответа и вызова нет: это не конец хода.
            // Первый раз — продолжить с просьбой короче, второй — сказать пользователю.
            if out.finish_reason == "length" && out.text.trim().is_empty() && out.tool_calls.is_empty() && !cancel.load(Ordering::Relaxed) {
                if !retried {
                    retried = true;
                    self.push_reply(chat, &out, on);
                    nudge = Some(TRUNCATED_PROMPT);
                    continue;
                }
                let mut out = out;
                out.text = if out.thinking_open {
                    synshell_tr::t!("Ответ оборван на пределе длины: модель не вышла из размышлений. Увеличьте длину ответа или задайте бюджет размышлений в настройках модели.")
                } else {
                    synshell_tr::t!("Ответ оборван на пределе длины. Увеличьте длину ответа в настройках модели.")
                };
                self.push_reply(chat, &out, on);
                pending_tools = false;
                break;
            }
            self.push_reply(chat, &out, on);
            pending_tools = !out.tool_calls.is_empty();
            if !pending_tools {
                // ответ готов, а пользователь уже написал ещё — ход продолжается с его сообщением
                if !cancel.load(Ordering::Relaxed) && self.take_inbox(chat, on) {
                    continue;
                }
                break;
            }
            for call in out.tool_calls {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let model = chat.model.clone();
                // нормализуем пробелы в аргументах: почти одинаковые команды (bash:
                // та же команда с другими отступами/переносами) считаются повтором
                let norm_args = call.arguments.split_whitespace().collect::<Vec<_>>().join(" ");
                let tool_ref = self.find(&call.name);
                let stateful = tool_ref.is_some_and(|t| t.stateful());
                let series = tool_ref.is_some_and(|t| {
                    let args = serde_json::from_str(&call.arguments).unwrap_or_default();
                    t.numbered_series_call(&args)
                });
                let repeats = if stateful {
                    let stuck = last_stateful
                        .as_ref()
                        .is_some_and(|(n, a, _)| *n == call.name && *a == norm_args)
                        && stateful_streak >= 3;
                    if stuck { 2 } else { 0 }
                } else {
                    let sig = (call.name.clone(), norm_args.clone());
                    let r = recent.iter().filter(|s| **s == sig).count();
                    recent.push(sig);
                    r
                };
                // форма: все числа → N (0x1F0 и 0x240 → одно и то же), ловит churn
                let shape = {
                    let mut s = String::with_capacity(norm_args.len());
                    let mut it = norm_args.chars().peekable();
                    while let Some(c) = it.next() {
                        if c == '0' && matches!(it.peek(), Some('x' | 'X')) {
                            it.next();
                            let mut h = String::new();
                            while let Some(d) = it.peek().copied().filter(|d| d.is_ascii_hexdigit()) {
                                h.push(d.to_ascii_lowercase());
                                it.next();
                            }
                            // адрес (≥5 цифр) — до страницы 4 КБ: hexdump/disasm соседних кусков
                            // по-прежнему один приём, а disasm РАЗНЫХ функций (0x140003670,
                            // 0x140004140, 0x140002eb0…) — нет (hexspire: пятый disasm пропускался
                            // «повтором» посреди обычного разбора)
                            if h.len() >= 5 {
                                s.push_str("0x");
                                s.push_str(&h[..h.len() - 3]);
                            }
                            s.push('N');
                        } else if c.is_ascii_digit() {
                            while it.peek().is_some_and(|d| d.is_ascii_digit()) {
                                it.next();
                            }
                            s.push('N');
                        } else {
                            s.push(c);
                        }
                    }
                    format!("{}\u{1}{s}", call.name)
                };
                let churn = if stateful || series {
                    0
                } else {
                    let c = recent_shapes.iter().filter(|s| **s == shape).count();
                    recent_shapes.push(shape);
                    c
                };
                // повтор того же вызова (≥2) ИЛИ пятый структурно-одинаковый приём с
                // другими числами (churn ≥4) — не выполнять, подсказать сменить подход
                let msg = if repeats >= 2 || churn >= 4 {
                    skipped += 1;
                    // один и тот же вызов уже делался дважды — не повторять,
                    // подсказать сменить подход (частая петля у малых моделей)
                    on(AgentEvent::ToolStart { name: call.name.clone(), summary: synshell_tr::t!("повтор") });
                    ChatMsg::tool(
                        &call.name,
                        synshell_tr::t!("повтор — пропущено"),
                        false,
                        self.repeat_hint.clone().unwrap_or_else(|| REPEAT_HINT.to_string()),
                        Vec::new(),
                    )
                } else {
                    skipped = 0;
                    let msg = match self.pool_gate(chat, &call.name) {
                        Some(msg) => msg,
                        None => self.execute(&model, &call.name, &call.arguments, confirm, cancel, on),
                    };
                    let ok = msg.tool.as_ref().is_some_and(|t| t.ok);
                    if ok && is_mutating_call(&call.name, &call.arguments) {
                        recent.clear();
                        recent_shapes.clear();
                    }
                    if stateful {
                        let same_out = last_stateful
                            .as_ref()
                            .is_some_and(|(n, a, out)| *n == call.name && *a == norm_args && *out == msg.text);
                        if same_out {
                            stateful_streak += 1;
                        } else {
                            last_stateful = Some((call.name.clone(), norm_args, msg.text.clone()));
                            stateful_streak = 1;
                            if ok {
                                progress += 1;
                            }
                        }
                    } else {
                        last_stateful = None;
                        stateful_streak = 0;
                        if repeats == 0 && ok {
                            progress += 1;
                        }
                    }
                    msg
                };
                chat.messages.push(msg.clone());
                on(AgentEvent::Message(msg));
            }
            // сообщение пользователя, пришедшее во время шага, — следом за результатами инструментов
            if !cancel.load(Ordering::Relaxed) && self.take_inbox(chat, on) {
                skipped = 0;
                recent.clear();
                recent_shapes.clear();
                last_stateful = None;
                stateful_streak = 0;
            }
            if skipped >= 3 {
                break;
            }
            if self.over_threshold(chat) && self.compact(chat, Scope::InTurn { keep_tail: 2 })? {
                on(AgentEvent::Compacted(chat.messages.clone()));
            }
        }
        if pending_tools && !cancel.load(Ordering::Relaxed) {
            let mut history = self.history(chat);
            history.push(Message::user(LIMIT_PROMPT));
            match self.generate(chat, history, Vec::new(), cancel, on) {
                Ok(out) => {
                    self.push_reply(chat, &out, on);
                }
                Err(_) if cancel.load(Ordering::Relaxed) => {}
                Err(e) => return Err(e),
            }
        }
        chat.updated = crate::chat::now();
        on(AgentEvent::Done);
        Ok(())
    }

    pub fn compact(&self, chat: &mut Chat, scope: Scope) -> Result<bool, String> {
        let Some(range) = compact::find_range(&chat.messages, scope) else { return Ok(false) };
        let text = compact::serialize(&chat.messages, range.clone());
        let msgs = vec![Message::system(compact::SUMMARY_PROMPT), Message::user(text)];
        let params = Params::new().with("thinking", false).with("max_tokens", 1024i64);
        let out = self.backend.chat(&chat.model, msgs, Vec::new(), &params, &mut |_| {})?;
        let summary = out.text.trim().to_string();
        if summary.is_empty() {
            return Ok(false);
        }
        compact::apply(&mut chat.messages, range, summary);
        chat.prompt_tokens = 0;
        chat.updated = crate::chat::now();
        Ok(true)
    }

    fn tool_names(&self) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = self.tools.iter().map(|t| t.name()).collect();
        v.push(AUTOTOOLS);
        if self.subagent {
            v.push(SUBAGENT);
        }
        v
    }

    /// Инструмент пула, который в этом разговоре ещё не загружали
    /// (`autotools`), — не вызывать, а вернуть подсказку загрузить: без его
    /// справки модель угадывает модели и поля.
    fn pool_gate(&self, chat: &Chat, raw_name: &str) -> Option<ChatMsg> {
        let names = self.tool_names();
        let name = crate::tools::args::canonical_name(raw_name, &names);
        let tool = self.find(name).filter(|t| t.pooled())?;
        let loaded = self.loaded_pool(chat).iter().any(|t| t.name() == tool.name());
        (!loaded).then(|| {
            ChatMsg::tool(
                name,
                name.to_string(),
                false,
                format!("Инструмент «{name}» не загружен. Сначала вызови autotools с id \"{name}\": получишь его параметры, установленные модели и правила — и потом вызывай {name} заново по ним."),
                Vec::new(),
            )
        })
    }

    /// `autotools`: описание, схема параметров и справка инструментов пула.
    fn load_pooled(&self, arguments: &str) -> ChatMsg {
        let args = crate::tools::args::parse(arguments, &Value::Null).unwrap_or_default();
        let mut ids: Vec<String> = args.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        if let Some(id) = args.get("id").and_then(Value::as_str) {
            ids.insert(0, id.to_string());
        }
        let pool: Vec<&Arc<dyn Tool>> = self.tools.iter().filter(|t| t.pooled()).collect();
        let summary = synshell_tr::t!("Загрузить инструмент: {ids}", ids = ids.join(", "));
        if ids.is_empty() {
            return ChatMsg::tool(AUTOTOOLS, summary, false, "нужен id инструмента из списка autotools".into(), Vec::new());
        }
        let mut out = String::new();
        for id in &ids {
            let Some(t) = pool.iter().find(|t| t.name() == id.as_str()) else {
                return ChatMsg::tool(AUTOTOOLS, summary, false, format!("в пуле нет «{id}»; есть: {}", pool.iter().map(|t| t.name()).collect::<Vec<_>>().join(", ")), Vec::new());
            };
            out.push_str(&format!(
                "{}\n\n{}\n\nПараметры (JSON-схема):\n{}\n",
                loaded_mark(t.name()),
                t.description(),
                serde_json::to_string(&t.parameters()).unwrap_or_default()
            ));
            let guide = t.guide();
            if !guide.is_empty() {
                out.push_str(&format!("\n{guide}\n"));
            }
            out.push_str("\n");
        }
        ChatMsg::tool(AUTOTOOLS, summary, true, out, Vec::new())
    }

    fn execute(&self, model: &str, raw_name: &str, arguments: &str, confirm: &dyn Confirm, cancel: &AtomicBool, on: &mut dyn FnMut(AgentEvent)) -> ChatMsg {
        let names = self.tool_names();
        // Прежнее имя навыков (до autoskill) — модели из старых разговоров.
        let raw_name = if raw_name == "skill" { "autoskill" } else { raw_name };
        let name = crate::tools::args::canonical_name(raw_name, &names);
        if name == AUTOTOOLS {
            on(AgentEvent::ToolStart { name: AUTOTOOLS.into(), summary: synshell_tr::t!("Загрузить инструмент") });
            return self.load_pooled(arguments);
        }
        if name == SUBAGENT && self.subagent {
            return self.execute_subagent(model, arguments, confirm, cancel, on);
        }
        let Some(tool) = self.find(name) else {
            return ChatMsg::tool(raw_name, raw_name.to_string(), false, format!("Нет инструмента «{raw_name}». Доступны: {}", names.join(", ")), Vec::new());
        };
        let args = match crate::tools::args::parse(arguments, &tool.parameters()) {
            Ok(v) => v,
            Err(e) => return ChatMsg::tool(name, name.to_string(), false, e, Vec::new()),
        };
        let summary = tool.summary(&args);
        on(AgentEvent::ToolStart { name: name.to_string(), summary: summary.clone() });
        if tool.danger(&args) == Danger::Confirm && !self.approved(name) && !confirm.confirm(name, &summary) {
            return ChatMsg::tool(name, summary, false, "Пользователь отклонил это действие. Не повторяй его без новой просьбы.".into(), Vec::new());
        }
        // Ход долгих инструментов (генерация) — событиями, через канал: колбэк
        // `on` не Send, а слушатель хода живёт в потоке инструмента.
        enum Live {
            Progress(usize, usize, String),
            Output(String, bool),
        }
        let (tx, rx) = std::sync::mpsc::channel::<Live>();
        let out_tx = std::sync::Mutex::new(tx.clone());
        let request = crate::tools::request();
        let result = std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let sink: crate::tools::OutputFn = Arc::new(move |text: &str, err: bool| {
                    let _ = out_tx.lock().unwrap().send(Live::Output(text.to_string(), err));
                });
                crate::tools::with_output(sink, || {
                    crate::tools::with_progress(
                        Box::new(move |s, t, l| {
                            let _ = tx.send(Live::Progress(s, t, l.to_string()));
                        }),
                        || {
                            crate::tools::set_request(&request);
                            tool.run_ctx(&args, cancel)
                        },
                    )
                })
            });
            let mut emit = |ev: Live| match ev {
                Live::Progress(step, total, label) => on(AgentEvent::ToolProgress { step, total, label }),
                Live::Output(text, err) => on(AgentEvent::ToolOutput { text, err }),
            };
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(ev) => emit(ev),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !worker.is_finished() => {}
                    Err(_) => {
                        while let Ok(ev) = rx.try_recv() {
                            emit(ev);
                        }
                        break;
                    }
                }
            }
            worker.join().unwrap_or_else(|_| Err("инструмент упал".into()))
        });
        match result {
            Ok(out) => ChatMsg::tool(name, summary, true, out.text, out.files),
            Err(e) => ChatMsg::tool(name, summary, false, format!("Ошибка: {e}"), Vec::new()),
        }
    }

    fn execute_subagent(&self, model: &str, arguments: &str, confirm: &dyn Confirm, cancel: &AtomicBool, on: &mut dyn FnMut(AgentEvent)) -> ChatMsg {
        let args = match crate::tools::args::parse(arguments, &subagent_schema()["function"]["parameters"]) {
            Ok(v) => v,
            Err(e) => return ChatMsg::tool(SUBAGENT, SUBAGENT.into(), false, e, Vec::new()),
        };
        let Some(task) = crate::tools::str_arg(&args, "task") else {
            return ChatMsg::tool(SUBAGENT, SUBAGENT.into(), false, "нужен параметр «task»".into(), Vec::new());
        };
        let summary = synshell_tr::t!("Субагент: {task}", task = crate::chat::title_from(task));
        on(AgentEvent::ToolStart { name: SUBAGENT.into(), summary: summary.clone() });
        if !self.approved(SUBAGENT) && !confirm.confirm(SUBAGENT, &synshell_tr::t!("Субагент выполнит задачу сам, без отдельных подтверждений:\n{task}", task = task)) {
            return ChatMsg::tool(SUBAGENT, summary, false, "Пользователь отклонил запуск субагента.".into(), Vec::new());
        }
        let allowed: Option<Vec<&str>> = args.get("tools").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect());
        let tools: Vec<Arc<dyn Tool>> = self.tools.iter().filter(|t| allowed.as_ref().is_none_or(|a| a.contains(&t.name()))).cloned().collect();
        let mut system = crate::prompt::build(&tools);
        system.push('\n');
        system.push_str(crate::tools::str_arg(&args, "system_prompt").unwrap_or(SUBAGENT_PROMPT));
        let child = Agent {
            backend: self.backend.clone(),
            tools,
            max_steps: self.subagent_steps,
            max_steps_hard: None,
            auto_approve: true,
            compact_percent: self.compact_percent,
            subagent: false,
            subagent_steps: 0,
            system: Some(system),
            instructions: None,
            memory: None,
            approved: Vec::new(),
            skills: Vec::new(),
            knowledge: Vec::new(),
            recipes: None,
            inbox: None,
            params: self.params.clone(),
            app_skills: self.app_skills,
            repeat_hint: self.repeat_hint.clone(),
        };
        let mut chat = Chat::new();
        chat.model = model.to_string();
        let r = child.run_turn(&mut chat, task, confirm, cancel, &mut |ev| {
            if let AgentEvent::ToolStart { summary: s, .. } = ev {
                on(AgentEvent::ToolStart { name: SUBAGENT.into(), summary: format!("↳ {s}") });
            }
        });
        let answer = chat.messages.iter().rev().find(|m| m.role == Role::Assistant && !m.text.trim().is_empty()).map(|m| m.text.clone());
        match (r, answer) {
            (Err(e), _) => ChatMsg::tool(SUBAGENT, summary, false, format!("Ошибка субагента: {e}"), Vec::new()),
            (Ok(()), Some(a)) => ChatMsg::tool(SUBAGENT, summary, true, a, Vec::new()),
            (Ok(()), None) => ChatMsg::tool(SUBAGENT, summary, false, "Субагент не вернул итог. Сформулируй задачу уже.".into(), Vec::new()),
        }
    }
}

fn is_mutating_call(name: &str, args: &str) -> bool {
    match name {
        "bash" => true,
        "files" => args.contains("\"write\"") || args.contains("\"append\"") || args.contains("\"move\"") || args.contains("\"delete\"") || args.contains("\"mkdir\""),
        "synlink" => {
            args.contains("\"tap\"")
                || args.contains("\"long_press\"")
                || args.contains("\"swipe\"")
                || args.contains("\"scroll\"")
                || args.contains("\"type_text\"")
                || args.contains("\"key\"")
                || args.contains("\"press\"")
                || args.contains("\"action\"")
                || args.contains("\"exec\"")
                || args.contains("\"sandbox\"")
                || args.contains("\"write_file\"")
        }
        "run_rhai" => {
            ["write_text(", "write_file(", "save_text(", "append_text(", "write_bytes(", "edit_file(", "patch_file(", "edit_lines(", "mkdir(", "rm(", "rmdir(", "copy_file(", "move_file(", "exec_bg(", "kill_pid(", "call_script(", "toolchain_exec("]
                .iter()
                .any(|k| args.contains(k))
        }
        _ => false,
    }
}

pub fn is_text_file(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        "txt" | "md" | "markdown" | "rs" | "py" | "js" | "ts" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "htm" | "css" | "c" | "h" | "cpp" | "hpp" | "sh" | "log" | "csv" | "ini" | "conf" | "cfg" | "sql" | "go" | "java" | "kt" | "lua" | "tex" | "svg" | "desktop" | "service"
    )
}

/// Текст реплики пользователя с описанием вложений (без медиа).
pub fn user_text(m: &ChatMsg) -> String {
    let (extra, _) = crate::attach::describe(&m.files);
    if extra.is_empty() {
        return m.text.clone();
    }
    format!("{}\n\n[Вложения пользователя]{extra}", m.text)
}

/// Инструмент пула по запросу (как в Synthos): его схема не объявляется,
/// модель загружает её с живой справкой.
pub const AUTOTOOLS: &str = "autotools";

/// Метка в ответе `autotools`: по ней видно, что инструмент загружен.
fn loaded_mark(name: &str) -> String {
    format!("## Инструмент «{name}» загружен")
}

fn autotools_schema(pool: &[&Arc<dyn Tool>]) -> Value {
    let mut description = String::from("Загрузить инструмент из пула: его описание, параметры и справку из системы (установленные модели, ноды). Инструменты пула не объявлены — перед первым вызовом любого из них загрузи его здесь, потом вызывай по имени. Пул (id — когда звать):\n");
    for t in pool {
        description.push_str(&format!("- {} — {}\n", t.name(), t.when()));
    }
    let ids: Vec<&str> = pool.iter().map(|t| t.name()).collect();
    serde_json::json!({
        "type": "function",
        "function": {
            "name": AUTOTOOLS,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "enum": ids, "description": "инструмент"},
                    "ids": {"type": "array", "items": {"type": "string", "enum": ids}, "description": "несколько инструментов сразу"}
                }
            }
        }
    })
}

pub fn subagent_schema() -> Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": SUBAGENT,
            "description": "Поручить узкую подзадачу вложенному агенту, чтобы не раздувать свой контекст. Субагент сам вызывает инструменты и возвращает только краткий итог. Вызывай, когда нужно прочитать длинную страницу или несколько страниц ради 1–3 фактов, обойти файлы серией команд или когда подзадача требует 2+ вызовов инструментов. В task — только узкая самодостаточная подзадача (у субагента нет твоей истории), заканчивай просьбой вернуть итог в 1–3 абзацах. Внутри субагента инструменты выполняются без подтверждений — пользователь подтверждает только сам запуск.",
            "parameters": {
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "Узкая самодостаточная подзадача."},
                    "tools": {"type": "array", "items": {"type": "string"}, "description": "Необязательно: имена разрешённых инструментов, например [\"bash\", \"web\"]. По умолчанию — все, кроме subagent."},
                    "system_prompt": {"type": "string", "description": "Необязательная особая инструкция субагенту."}
                },
                "required": ["task"]
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{ToolOutput, ToolResult};
    use std::sync::Mutex;

    #[test]
    fn history_keeps_reasoning_of_current_turn_only() {
        let agent = Agent::new(Arc::new(Script::new(vec![])), vec![]);
        let mut chat = Chat::new();
        chat.messages.push(ChatMsg::user("первый"));
        chat.messages.push(ChatMsg::assistant("ответ 1", "думал раньше".into(), vec![]));
        chat.messages.push(ChatMsg::user("второй"));
        chat.messages.push(ChatMsg::assistant("шаг", "план хода".into(), vec![]));
        let h = agent.history(&chat);
        let assist: Vec<&Message> = h.iter().filter(|m| m.role == "assistant").collect();
        assert_eq!(assist[0].reasoning, None, "размышления прошлого хода не переносятся");
        assert_eq!(assist[1].reasoning.as_deref(), Some("план хода"));
    }

    struct Echo;
    impl Tool for Echo {
        fn name(&self) -> &'static str {
            "echo"
        }
        fn group(&self) -> &'static str {
            "test"
        }
        fn description(&self) -> String {
            "echo".into()
        }
        fn parameters(&self) -> Value {
            serde_json::json!({"type":"object","properties":{"text":{"type":"string"}}})
        }
        fn danger(&self, _: &Value) -> Danger {
            Danger::Confirm
        }
        fn summary(&self, args: &Value) -> String {
            format!("echo {}", args["text"])
        }
        fn run(&self, args: &Value) -> ToolResult {
            Ok(ToolOutput::text(args["text"].as_str().unwrap_or("").to_uppercase()))
        }
    }

    /// Echo, у которого серии с разными номерами — законная работа.
    struct SeriesEcho;
    impl Tool for SeriesEcho {
        fn name(&self) -> &'static str {
            "secho"
        }
        fn group(&self) -> &'static str {
            "test"
        }
        fn description(&self) -> String {
            "secho".into()
        }
        fn parameters(&self) -> Value {
            serde_json::json!({"type":"object","properties":{"text":{"type":"string"}}})
        }
        fn danger(&self, _: &Value) -> Danger {
            Danger::Safe
        }
        fn summary(&self, args: &Value) -> String {
            format!("secho {}", args["text"])
        }
        fn run(&self, args: &Value) -> ToolResult {
            Ok(ToolOutput::text(args["text"].as_str().unwrap_or("").to_uppercase()))
        }
        fn numbered_series(&self) -> bool {
            true
        }
    }

    /// Комбайн: чтение по частям — серия, прочее — перебор.
    struct PartsEcho;
    impl Tool for PartsEcho {
        fn name(&self) -> &'static str {
            "pecho"
        }
        fn group(&self) -> &'static str {
            "test"
        }
        fn description(&self) -> String {
            "pecho".into()
        }
        fn parameters(&self) -> Value {
            Echo.parameters()
        }
        fn danger(&self, _: &Value) -> Danger {
            Danger::Safe
        }
        fn summary(&self, args: &Value) -> String {
            Echo.summary(args)
        }
        fn run(&self, args: &Value) -> ToolResult {
            Echo.run(args)
        }
        fn numbered_series_call(&self, args: &Value) -> bool {
            args["text"].as_str().is_some_and(|t| t.starts_with("часть"))
        }
    }

    /// Шесть вызовов «сцена 1…6»: обычный инструмент на пятом останавливается
    /// как петля, инструмент серий выполняет все; точный повтор ловится у обоих.
    #[test]
    fn numbered_series_is_not_churn() {
        let run = |tool: Arc<dyn Tool>, name: &str| -> Vec<String> {
            let mut v: Vec<Generated> = (1..=6).map(|i| calls(name, &format!(r#"{{"text":"сцена-{i}"}}"#))).collect();
            v.push(calls(name, r#"{"text":"сцена-6"}"#));
            v.push(calls(name, r#"{"text":"сцена-6"}"#));
            v.push(text("ok"));
            let agent = Agent::new(Arc::new(Script::new(v)), vec![tool]);
            let mut chat = Chat::new();
            let yes = |_: &str, _: &str| true;
            agent.run_turn(&mut chat, "go", &yes, &AtomicBool::new(false), &mut |_| {}).unwrap();
            chat.messages.iter().filter(|m| m.role == Role::Tool).map(|m| m.text.clone()).collect()
        };
        let plain = run(Arc::new(Echo), "echo");
        assert!(plain[4].contains("повтор") || plain[4] == super::REPEAT_HINT, "{plain:?}");
        let parts = run(Arc::new(PartsEcho), "pecho");
        assert_eq!(parts[4], super::REPEAT_HINT, "{parts:?}");
        let series = run(Arc::new(SeriesEcho), "secho");
        assert_eq!(&series[..6], &["СЦЕНА-1", "СЦЕНА-2", "СЦЕНА-3", "СЦЕНА-4", "СЦЕНА-5", "СЦЕНА-6"]);
        assert!(series[7] == super::REPEAT_HINT || series[7].contains("повтор"), "{series:?}");
    }

    #[test]
    fn one_call_may_be_a_series_while_the_tool_is_not() {
        let mut v: Vec<Generated> = (1..=6).map(|i| calls("pecho", &format!(r#"{{"text":"часть-{i}"}}"#))).collect();
        v.push(text("ok"));
        let agent = Agent::new(Arc::new(Script::new(v)), vec![Arc::new(crate::tools::Pooled(Arc::new(PartsEcho)))]);
        assert!(agent.tools[0].numbered_series_call(&serde_json::json!({"text": "часть-1"})));
        assert!(!agent.tools[0].numbered_series_call(&serde_json::json!({"text": "сцена-1"})));
        let agent = Agent::new(agent.backend.clone(), vec![Arc::new(PartsEcho)]);
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "go", &|_: &str, _: &str| true, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let out: Vec<String> = chat.messages.iter().filter(|m| m.role == Role::Tool).map(|m| m.text.clone()).collect();
        assert!(out.len() == 6 && out.iter().all(|t| t.starts_with("ЧАСТЬ")), "{out:?}");
    }

    struct StatefulStep(std::sync::atomic::AtomicUsize, usize);
    impl Tool for StatefulStep {
        fn name(&self) -> &'static str {
            "step"
        }
        fn group(&self) -> &'static str {
            "test"
        }
        fn description(&self) -> String {
            "step".into()
        }
        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }
        fn danger(&self, _: &Value) -> Danger {
            Danger::Safe
        }
        fn summary(&self, _: &Value) -> String {
            "step".into()
        }
        fn stateful(&self) -> bool {
            true
        }
        fn run(&self, _: &Value) -> ToolResult {
            let n = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let capped = n.min(self.1);
            Ok(ToolOutput::text(format!("этап {capped}")))
        }
    }

    /// Stateful-инструмент с одинаковыми аргументами выполняется сколько угодно,
    /// пока ответ меняется (этап 1..5), но ловит реальную петлю (3+ одинаковых ответа подряд).
    #[test]
    fn stateful_tool_allows_progress_but_catches_stuck_loop() {
        let mut v: Vec<Generated> = (0..9).map(|_| calls("step", r#"{"scene":1}"#)).collect();
        v.push(text("ok"));
        let agent = Agent::new(
            Arc::new(Script::new(v)),
            vec![Arc::new(StatefulStep(std::sync::atomic::AtomicUsize::new(0), 5))],
        );
        let mut chat = Chat::new();
        let yes = |_: &str, _: &str| true;
        agent.run_turn(&mut chat, "go", &yes, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let outs: Vec<String> = chat.messages.iter().filter(|m| m.role == Role::Tool).map(|m| m.text.clone()).collect();
        assert_eq!(&outs[..5], &["этап 1", "этап 2", "этап 3", "этап 4", "этап 5"]);
        assert_eq!(&outs[5..7], &["этап 5", "этап 5"]);
        assert!(outs[7] == super::REPEAT_HINT || outs[7].contains("повтор"), "{outs:?}");
    }

    struct Script(Mutex<Vec<Generated>>, Mutex<Vec<(usize, Vec<Message>)>>);
    impl Script {
        fn new(v: Vec<Generated>) -> Self {
            Self(Mutex::new(v), Mutex::new(Vec::new()))
        }
    }
    impl Backend for Script {
        fn chat(&self, _: &str, messages: Vec<Message>, tools: Vec<Value>, _: &Params, on: &mut dyn FnMut(Event)) -> Result<Generated, String> {
            assert_eq!(messages[0].role, "system");
            self.1.lock().unwrap().push((tools.len(), messages));
            let g = self.0.lock().unwrap().remove(0);
            on(Event::Token { text: g.text.clone() });
            Ok(g)
        }
    }

    fn text(t: &str) -> Generated {
        Generated { text: t.into(), tokens: 1, ..Default::default() }
    }

    fn calls(name: &str, args: &str) -> Generated {
        Generated { tool_calls: vec![synaptixd::ToolCall { name: name.into(), arguments: args.into() }], tokens: 1, ..Default::default() }
    }

    #[test]
    fn loop_runs_tool_and_answers() {
        let script = Arc::new(Script::new(vec![calls("functions.echo", r#"{"text":" hi "}"#), text("Готово: HI")]));
        let agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        let mut events = Vec::new();
        let yes = |_: &str, _: &str| true;
        agent.run_turn(&mut chat, "скажи hi", &yes, &AtomicBool::new(false), &mut |e| events.push(e)).unwrap();
        let roles: Vec<Role> = chat.messages.iter().map(|m| m.role).collect();
        assert_eq!(roles, [Role::User, Role::Assistant, Role::Tool, Role::Assistant]);
        assert_eq!(chat.messages[2].text, "HI");
        assert_eq!(chat.messages[3].text, "Готово: HI");
        assert!(events.contains(&AgentEvent::Done));
        assert_eq!(script.1.lock().unwrap()[0].0, 2);
    }

    /// Сообщение, написанное во время хода, входит в разговор после ближайшего шага
    /// (за результатом инструмента), а пришедшее к концу ответа — продолжает ход.
    #[test]
    fn inbox_messages_join_after_nearest_step() {
        let script = Arc::new(Script::new(vec![calls("echo", r#"{"text":"a"}"#), text("Ответ 1"), text("Ответ 2")]));
        let queue: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(vec![vec!["ещё вопрос".into()], vec!["и третий".into()]]));
        let q = queue.clone();
        let agent = Agent::new(script.clone(), vec![Arc::new(Echo)]).with_inbox(Arc::new(move || {
            let mut q = q.lock().unwrap();
            if q.is_empty() { Vec::new() } else { q.remove(0) }
        }));
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| true, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let seq: Vec<(Role, &str)> = chat.messages.iter().map(|m| (m.role, m.text.as_str())).collect();
        assert_eq!(seq, [(Role::User, "x"), (Role::Assistant, ""), (Role::Tool, "A"), (Role::User, "ещё вопрос"), (Role::Assistant, "Ответ 1"), (Role::User, "и третий"), (Role::Assistant, "Ответ 2")]);
        // модель на втором шаге видит вопрос из очереди последним
        assert_eq!(script.1.lock().unwrap()[1].1.last().unwrap().content, "ещё вопрос");
    }

    /// Ход, съевший предел на размышлениях, продолжается один раз с просьбой
    /// короче; повторный обрыв — сообщение пользователю, а не молчаливый конец.
    #[test]
    fn length_without_answer_is_retried_then_reported() {
        let cut = || Generated { thinking: "думаю…".into(), tokens: 100, finish_reason: "length".into(), thinking_open: true, ..Default::default() };
        let script = Arc::new(Script::new(vec![cut(), text("Ответ")]));
        let agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| true, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(chat.messages.last().unwrap().text, "Ответ");
        assert_eq!(script.1.lock().unwrap()[1].1.last().unwrap().content, TRUNCATED_PROMPT);

        let agent = Agent::new(Arc::new(Script::new(vec![cut(), cut()])), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| true, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(chat.messages.last().unwrap().text.contains("не вышла из размышлений"));
    }

    /// Загруженный через autotools инструмент пула со следующего шага
    /// объявляется модели полной схемой (Mistral зовёт только объявленное).
    #[test]
    fn loaded_pool_tool_is_declared() {
        let script = Arc::new(Script::new(vec![calls("autotools", r#"{"id":"echo"}"#), calls("echo", r#"{"text":"hi"}"#), text("Готово")]));
        let mut agent = Agent::new(script.clone(), vec![Arc::new(crate::tools::Pooled(Arc::new(Echo)))]);
        agent.auto_approve = true;
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| true, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let log = script.1.lock().unwrap();
        assert_eq!(log[1].0, log[0].0 + 1, "после загрузки объявлен ещё и echo");
        assert_eq!(chat.messages[4].text, "HI");
        let names: Vec<String> = agent.schemas(&chat).iter().map(|v| v["function"]["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names.last().map(String::as_str), Some("echo"), "схема загруженного — в конце списка");
        assert!(!Agent::new(script.clone(), vec![Arc::new(crate::tools::Pooled(Arc::new(Echo)))]).schemas(&Chat::new()).iter().any(|v| v["function"]["name"] == "echo"), "до загрузки не объявлен");
    }

    #[test]
    fn declined_tool_is_reported() {
        let agent = Agent::new(Arc::new(Script::new(vec![calls("echo", "{}"), text("Хорошо")])), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        let no = |_: &str, _: &str| false;
        agent.run_turn(&mut chat, "x", &no, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(!chat.messages[2].tool.as_ref().unwrap().ok);
    }

    #[test]
    fn step_limit_ends_with_summary_turn() {
        let script = Arc::new(Script::new(vec![calls("echo", r#"{"text":"a"}"#), calls("echo", r#"{"text":"b"}"#), text("Итог")]));
        let mut agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        agent.max_steps = 2;
        agent.auto_approve = true;
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| false, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(chat.messages.last().unwrap().text, "Итог");
        let log = script.1.lock().unwrap();
        assert_eq!(log[2].0, 0);
        assert_eq!(log[2].1.last().unwrap().content, LIMIT_PROMPT);
    }

    #[test]
    fn soft_limit_extends_while_progressing() {
        // 5 разных успешных вызовов при порции 2 и потолке 10 — ход доходит до итога
        let mut steps: Vec<_> = (0..5).map(|i| calls("echo", &format!(r#"{{"text":"{i}"}}"#))).collect();
        steps.push(text("Готово"));
        let script = Arc::new(Script::new(steps));
        let mut agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        agent.max_steps = 2;
        agent.max_steps_hard = Some(10);
        agent.auto_approve = true;
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| false, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(chat.messages.last().unwrap().text, "Готово");
        assert!(script.1.lock().unwrap().iter().all(|(_, h)| h.last().unwrap().content != LIMIT_PROMPT));
    }

    #[test]
    fn soft_limit_stops_at_hard_cap() {
        let mut steps: Vec<_> = (0..8).map(|i| calls("echo", &format!(r#"{{"text":"{i}"}}"#))).collect();
        steps.push(text("Итог"));
        let script = Arc::new(Script::new(steps));
        let mut agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        agent.max_steps = 2;
        agent.max_steps_hard = Some(4);
        agent.auto_approve = true;
        let mut chat = Chat::new();
        agent.run_turn(&mut chat, "x", &|_: &str, _: &str| false, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let log = script.1.lock().unwrap();
        assert_eq!(log.len(), 5, "4 шага и итог");
        assert_eq!(log[4].1.last().unwrap().content, LIMIT_PROMPT);
    }

    #[test]
    fn subagent_runs_child_loop_and_returns_summary() {
        let script = Arc::new(Script::new(vec![
            calls("subagent", r#"{"task":"узнай HI","tools":["echo"]}"#),
            calls("echo", r#"{"text":"hi"}"#),
            text("Нашёл: HI"),
            text("Субагент сказал HI"),
        ]));
        let agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        let asked = Mutex::new(Vec::new());
        let confirm = |t: &str, _: &str| {
            asked.lock().unwrap().push(t.to_string());
            true
        };
        agent.run_turn(&mut chat, "x", &confirm, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["subagent"]);
        let tool = &chat.messages[2];
        assert_eq!(tool.tool.as_ref().unwrap().name, "subagent");
        assert_eq!(tool.text, "Нашёл: HI");
        assert_eq!(chat.messages[3].text, "Субагент сказал HI");
        let log = script.1.lock().unwrap();
        assert_eq!(log[1].0, 1, "у субагента нет вложенного subagent");
        assert!(log[1].1[0].content.contains("субагент"));
    }

    #[test]
    fn compaction_folds_old_turns_into_system_prompt() {
        let full = |t: &str| Generated { text: t.into(), tokens: 10, prompt_tokens: 950, context: 1000, ..Default::default() };
        let script = Arc::new(Script::new(vec![text("a1"), full("a2"), text("СВОДКА"), text("a3")]));
        let agent = Agent::new(script.clone(), vec![Arc::new(Echo)]);
        let mut chat = Chat::new();
        let yes = |_: &str, _: &str| true;
        let cancel = AtomicBool::new(false);
        agent.run_turn(&mut chat, "q1", &yes, &cancel, &mut |_| {}).unwrap();
        agent.run_turn(&mut chat, "q2", &yes, &cancel, &mut |_| {}).unwrap();
        let mut compacted = false;
        agent.run_turn(&mut chat, "q3", &yes, &cancel, &mut |e| compacted |= matches!(e, AgentEvent::Compacted(_))).unwrap();
        assert!(compacted);
        let log = script.1.lock().unwrap();
        assert!(log[2].1[1].content.contains("User: q1") && log[2].1[1].content.contains("Assistant: a2"));
        let last = &log[3].1;
        assert!(last[0].content.contains("СВОДКА"));
        assert_eq!(last.iter().filter(|m| m.role == "user").map(|m| m.content.as_str()).collect::<Vec<_>>(), ["q3"]);
        assert_eq!(chat.messages.iter().filter(|m| m.compacted).count(), 4);
    }
}
