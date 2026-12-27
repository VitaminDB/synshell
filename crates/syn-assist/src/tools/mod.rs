pub mod args;
pub mod bash;
pub mod web;

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Danger {
    Safe,
    Confirm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub files: Vec<std::path::PathBuf>,
}

impl ToolOutput {
    pub fn text(s: impl Into<String>) -> Self {
        Self { text: s.into(), files: Vec::new() }
    }
}

pub type ToolResult = Result<ToolOutput, String>;

pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn group(&self) -> &'static str;
    fn description(&self) -> String;
    fn parameters(&self) -> Value;
    fn danger(&self, args: &Value) -> Danger;
    fn summary(&self, args: &Value) -> String;
    fn run(&self, args: &Value) -> ToolResult;
    fn run_ctx(&self, args: &Value, _cancel: &std::sync::atomic::AtomicBool) -> ToolResult {
        self.run(args)
    }
    /// Инструмент пула `autotools`: схема модели заранее не объявляется,
    /// модель загружает её (с [`Tool::guide`]) перед первым вызовом.
    fn pooled(&self) -> bool {
        false
    }
    /// Серия вызовов, отличающихся только числами (сцена 3, сцена 4, …; файл
    /// -01, -02), — законная работа, а не петля: такие инструменты проверяются
    /// только на точный повтор вызова с теми же аргументами.
    fn numbered_series(&self) -> bool {
        false
    }
    /// То же для одного вызова: инструмент-«комбайн» (один вход на всё
    /// приложение) отличает чтение файла по частям от перебора чисел.
    fn numbered_series_call(&self, _args: &Value) -> bool {
        self.numbered_series()
    }
    /// Инструмент двигает внешнее состояние или читает меняющееся состояние
    /// (`crew_run`, `crew_status`, `crew_notes`, `crew_review`…): одинаковые
    /// аргументы между шагами законны; петлей считается только серия подряд
    /// идущих вызовов с тем же результатом.
    fn stateful(&self) -> bool {
        false
    }
    /// Когда звать — строка каталога `autotools`.
    fn when(&self) -> String {
        String::new()
    }
    /// Справка из живой системы, которую модель получает при загрузке
    /// из пула: модели, их параметры, ноды.
    fn guide(&self) -> String {
        String::new()
    }
}

pub fn schema(t: &dyn Tool) -> Value {
    serde_json::json!({
        "type": "function",
        "function": { "name": t.name(), "description": t.description(), "parameters": t.parameters() }
    })
}

pub fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

pub fn need_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    str_arg(args, key).ok_or_else(|| format!("нужен параметр «{key}»"))
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}\n… [вывод усечён: показано {max} из {} символов — остальное запроси частями, если инструмент это умеет (part/offset)]", s.chars().count())
}

/// Ход выполнения инструмента (долгая генерация): `(шаг, всего, подпись)`.
/// Слушатель ставит агент на время вызова; инструменты зовут [`progress`].
type ProgressFn = Box<dyn FnMut(usize, usize, &str) + Send>;

thread_local! {
    static PROGRESS: std::cell::RefCell<Option<ProgressFn>> = const { std::cell::RefCell::new(None) };
}

/// Сообщить ход: `step` из `total` (0 из 0 — только подпись этапа).
pub fn progress(step: usize, total: usize, label: &str) {
    PROGRESS.with(|p| {
        if let Some(f) = p.borrow_mut().as_mut() {
            f(step, total, label);
        }
    });
}

/// Живой вывод инструмента (терминал): `(текст, stderr ли)`. Слушатель ставит
/// агент на время вызова; инструмент берёт его через [`output_sink`] и может
/// звать из любых потоков. Только для показа — результат не меняется.
pub type OutputFn = std::sync::Arc<dyn Fn(&str, bool) + Send + Sync>;

thread_local! {
    static OUTPUT: std::cell::RefCell<Option<OutputFn>> = const { std::cell::RefCell::new(None) };
}

/// Слушатель живого вывода текущего вызова (если интерфейс его показывает).
pub fn output_sink() -> Option<OutputFn> {
    OUTPUT.with(|o| o.borrow().clone())
}

/// Выполнить `f` со слушателем живого вывода (в том же потоке).
pub fn with_output<R>(listener: OutputFn, f: impl FnOnce() -> R) -> R {
    let prev = OUTPUT.with(|o| o.replace(Some(listener)));
    let r = f();
    OUTPUT.with(|o| *o.borrow_mut() = prev);
    r
}

thread_local! {
    static REQUEST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Просьба пользователя, ради которой идёт ход: инструменты сверяют с ней
/// параметры, которые модель любит выдумывать (длительность песни).
pub fn request() -> String {
    REQUEST.with(|r| r.borrow().clone())
}

/// Выполнить `f`, а если за это время поднимут `cancel` — вызвать
/// `on_cancel` (оборвать запрос к службе: генерация в ней прервётся).
pub fn watch_cancel<R>(cancel: &std::sync::atomic::AtomicBool, on_cancel: impl FnOnce() + Send, f: impl FnOnce() -> R) -> R {
    use std::sync::atomic::{AtomicBool, Ordering};
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Acquire) {
                if cancel.load(Ordering::Relaxed) {
                    on_cancel();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let r = f();
        done.store(true, Ordering::Release);
        r
    })
}

/// Назвал ли пользователь длительность («на 2 минуты», «30 секунд»).
pub fn asked_duration() -> bool {
    let r = request().to_lowercase();
    ["сек", "мин", "sec", "min"].iter().any(|w| r.contains(w))
}

pub fn set_request(text: &str) {
    REQUEST.with(|r| *r.borrow_mut() = text.to_string());
}

/// Выполнить `f` со слушателем хода (в том же потоке).
pub fn with_progress<R>(listener: ProgressFn, f: impl FnOnce() -> R) -> R {
    let prev = PROGRESS.with(|p| p.replace(Some(listener)));
    let r = f();
    PROGRESS.with(|p| *p.borrow_mut() = prev);
    r
}

/// Обёртка: любой инструмент — в пул `autotools` (схема модели заранее не
/// объявляется, она загружает её по запросу; экономит контекст).
pub struct Pooled(pub std::sync::Arc<dyn Tool>);

impl Tool for Pooled {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn group(&self) -> &'static str {
        self.0.group()
    }
    fn description(&self) -> String {
        self.0.description()
    }
    fn parameters(&self) -> Value {
        self.0.parameters()
    }
    fn danger(&self, args: &Value) -> Danger {
        self.0.danger(args)
    }
    fn summary(&self, args: &Value) -> String {
        self.0.summary(args)
    }
    fn run(&self, args: &Value) -> ToolResult {
        self.0.run(args)
    }
    fn run_ctx(&self, args: &Value, cancel: &std::sync::atomic::AtomicBool) -> ToolResult {
        self.0.run_ctx(args, cancel)
    }
    fn numbered_series(&self) -> bool {
        self.0.numbered_series()
    }
    fn numbered_series_call(&self, args: &Value) -> bool {
        self.0.numbered_series_call(args)
    }
    fn stateful(&self) -> bool {
        self.0.stateful()
    }
    fn pooled(&self) -> bool {
        true
    }
    fn when(&self) -> String {
        let w = self.0.when();
        if !w.is_empty() {
            return w;
        }
        // первая фраза описания
        let d = self.0.description();
        d.split_inclusive(['.', '\n']).next().unwrap_or(&d).trim().trim_end_matches('.').to_string()
    }
    fn guide(&self) -> String {
        self.0.guide()
    }
}
