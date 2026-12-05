//! Экран калькулятора: дисплей (выражение и результат крупно), память, история,
//! обычная и инженерная раскладки; ввод с физической клавиатуры.

use syngui::input::{Key, Modifiers};
use syngui::mss::StyleValue;
use syngui::prelude::*;
use syngui::widgets::buttons::Segment;
use syngui::widgets::{EventHook, GestureDetector, Grid, KeyReply, SegmentedButton};

use crate::engine::{self, Angle, CalcError};
use crate::history;

/// Кодовые точки Material Icons (тот же шрифт, что у других программ synshell).
pub mod icons {
    pub const CALC: &str = "\u{E8EF}";
    pub const HISTORY: &str = "\u{E8B5}";
    pub const BACKSPACE: &str = "\u{E14A}";
    pub const COPY: &str = "\u{E14D}";
    pub const TRASH: &str = "\u{E872}";
}

/// Режим раскладки кнопок.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Basic,
    Scientific,
}

#[derive(Clone, Copy)]
pub struct St {
    /// Состояние окна (развёрнуто, во весь экран, в фокусе) — для своей рамки.
    pub window: RwSignal<syngui::window::WindowState>,
    /// Выражение, набираемое пользователем.
    pub expr: RwSignal<String>,
    /// Результат последнего «=» (для `ans` и продолжения вычислений).
    pub ans: RwSignal<f64>,
    /// После «=» результат показан крупно; следующая цифра начинает новое.
    pub just_eq: RwSignal<bool>,
    /// Ошибка последнего «=» (сообщение для показа).
    pub error: RwSignal<Option<&'static str>>,
    pub mode: RwSignal<Mode>,
    pub angle: RwSignal<Angle>,
    pub memory: RwSignal<Option<f64>>,
    pub hist: RwSignal<Vec<history::Entry>>,
    pub hist_open: RwSignal<bool>,
}

impl St {
    pub fn new(hist: Vec<history::Entry>) -> Self {
        St {
            window: use_signal(syngui::window::WindowState::default()),
            expr: use_signal(String::new()),
            ans: use_signal(0.0),
            just_eq: use_signal(false),
            error: use_signal(None),
            mode: use_signal(Mode::Basic),
            angle: use_signal(Angle::Deg),
            memory: use_signal(None::<f64>),
            hist: use_signal(hist),
            hist_open: use_signal(false),
        }
    }
}

// ─── Действия ────────────────────────────────────────────────────────────────

/// Текущее значение выражения (для памяти и «=»).
fn current_value(st: &St) -> std::result::Result<f64, CalcError> {
    let e = st.expr.get_untracked();
    if e.trim().is_empty() {
        return Ok(st.ans.get_untracked());
    }
    engine::eval(&e, st.angle.get_untracked(), st.ans.get_untracked())
}

/// Ввести текст: после «=» цифра начинает заново, оператор — продолжает результат
/// через `ans`.
fn insert(st: &St, text: &str) {
    st.error.set(None);
    if st.just_eq.get_untracked() {
        let fresh = text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '(');
        let prefix = if fresh { "" } else { "ans" };
        st.expr.set(format!("{prefix}{text}"));
        st.just_eq.set(false);
        return;
    }
    let mut e = st.expr.get_untracked();
    e.push_str(text);
    st.expr.set(e);
}

fn press(st: &St, text: &str) {
    insert(st, text);
}

/// Стереть последний токен.
fn backspace(st: &St) {
    st.error.set(None);
    if st.just_eq.get_untracked() {
        st.expr.set(String::new());
        st.just_eq.set(false);
        return;
    }
    let e = st.expr.get_untracked();
    st.expr.set(engine::pop_token(&e));
}

/// Сбросить ввод («AC»): выражение и ошибка; память и история целы.
fn clear(st: &St) {
    st.expr.set(String::new());
    st.error.set(None);
    st.just_eq.set(false);
}

/// Сменить знак последнего числа.
fn sign(st: &St) {
    st.error.set(None);
    if st.just_eq.get_untracked() {
        st.expr.set(format!("−{}", engine::plain(st.ans.get_untracked())));
        st.just_eq.set(false);
        return;
    }
    let e = st.expr.get_untracked();
    st.expr.set(engine::toggle_sign(&e));
}

/// «=»: посчитать, записать в историю, показать результат крупно.
fn equals(st: &St) {
    let e = st.expr.get_untracked().trim().to_string();
    if e.is_empty() {
        return;
    }
    match engine::eval(&e, st.angle.get_untracked(), st.ans.get_untracked()) {
        Ok(v) => {
            let shown = engine::format(v);
            st.ans.set(v);
            st.expr.set(e.clone());
            st.just_eq.set(true);
            st.error.set(None);
            let mut h = st.hist.get_untracked();
            h.push(history::Entry { expr: e, result: shown, value: v });
            st.hist.set(h);
            history::save(&st.hist.get_untracked());
        }
        Err(e) => st.error.set(Some(e.message())),
    }
}

fn memory_op(st: &St, op: char) {
    match op {
        'C' => st.memory.set(None),
        'R' => {
            if let Some(m) = st.memory.get_untracked() {
                st.error.set(None);
                st.just_eq.set(false);
                insert(st, &engine::plain(m));
            }
        }
        c => {
            if let Ok(v) = current_value(st) {
                let m = st.memory.get_untracked().unwrap_or(0.0);
                st.memory.set(Some(if c == '+' { m + v } else { m - v }));
            }
        }
    }
}

fn copy_display(st: &St) {
    let text = display_value(st);
    if !text.is_empty() {
        syngui::clipboard::copy(&text.replace('\u{00A0}', " "));
    }
}

/// Что показывать крупно: ошибка, результат «=», живой предварительный расчёт
/// выражения или само выражение (если ещё не считается).
fn display_value(st: &St) -> String {
    if let Some(m) = st.error.get_untracked() {
        return syngui::i18n::t(m).to_string();
    }
    if st.just_eq.get_untracked() {
        return engine::format(st.ans.get_untracked());
    }
    let e = st.expr.get_untracked();
    if e.trim().is_empty() {
        return "0".into();
    }
    match engine::eval(&e, st.angle.get_untracked(), st.ans.get_untracked()) {
        Ok(v) => engine::format(v),
        Err(_) => e.clone(),
    }
}

// ─── Корень ──────────────────────────────────────────────────────────────────

pub fn root(st: St) -> Box<dyn Widget> {
    use synshell_common::csd;
    let full = csd::fullscreen(st.window);
    let body = move || -> Box<dyn Widget> {
        syngui::i18n::subscribe();
        let top = if csd::show_controls(full.get()) { csd::TITLEBAR_H } else { 0.0 };
        let vp = viewport_size().get();
        let page = Column::new()
            .class("grow page")
            .child(top_controls(&st))
            .child(display(&st))
            .child(memory_row(&st))
            .child(if st.hist_open.get() { history_panel(&st) } else { keypads(&st) });
        let page = page.style("min-height", StyleValue::px((vp.height - top).max(240.0)));
        let scroll = ScrollView::new().vertical().class("grow").child(page);
        csd::frame(DecoratedBox::new().child(scroll).class("root"))
    };
    let main = Column::new()
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(csd::titlebar(st.window, || t!("Калькулятор").to_string(), Some(icons::CALC)))
        .child(DecoratedBox::new().child(Reactive::new(move || vec![body()])).class("grow"));
    // Клавиатура: цифры и знаки, Enter, Backspace, Escape, Ctrl+C/V.
    let hook = EventHook::new()
        .capture_keys(|k| matches!(k, Key::Enter | Key::Escape | Key::Delete | Key::Backspace))
        .capture_shortcuts(|_k, m| m.ctrl)
        .on_char(move |c| {
            if c.is_ascii_digit() || c == '.' || c == ',' {
                press(&st, ".");
                return true;
            }
            match c {
                '+' => press(&st, "+"),
                '-' | '−' => press(&st, "−"),
                '*' | '×' => press(&st, "×"),
                '/' | '÷' => press(&st, "÷"),
                '^' => press(&st, "^"),
                '%' => press(&st, "%"),
                '(' => press(&st, "("),
                ')' => press(&st, ")"),
                '!' => press(&st, "!"),
                '\u{8}' => backspace(&st),
                '\r' | '\n' => equals(&st),
                _ => return false,
            }
            true
        })
        .on_key_down(move |k, m: Modifiers| {
            if m.ctrl {
                match k {
                    Key::C => {
                        copy_display(&st);
                        return KeyReply::Handled;
                    }
                    Key::V => {
                        if let Some(t) = syngui::clipboard::paste() {
                            let clean: String = t
                                .chars()
                                .filter(|c| c.is_ascii_digit() || "+-*/^%().!×÷−".contains(*c))
                                .collect();
                            if !clean.is_empty() {
                                st.error.set(None);
                                st.just_eq.set(false);
                                st.expr.set(clean);
                            }
                        }
                        return KeyReply::Handled;
                    }
                    _ => return KeyReply::Ignore,
                }
            }
            match k {
                Key::Enter => {
                    equals(&st);
                    KeyReply::Handled
                }
                Key::Backspace => {
                    backspace(&st);
                    KeyReply::Handled
                }
                Key::Escape | Key::Delete => {
                    clear(&st);
                    KeyReply::Handled
                }
                _ => KeyReply::Ignore,
            }
        })
        .child(main);
    Box::new(hook)
}

/// Верхняя строка: переключатель раскладки и кнопка истории.
fn top_controls(st: &St) -> Box<dyn Widget> {
    let mode = st.mode.get();
    let seg = SegmentedButton::new(vec![
        Segment::new(t!("Обычный").to_string()),
        Segment::new(t!("Инженерный").to_string()),
    ])
    .selected(if mode == Mode::Basic { 0 } else { 1 })
    .on_change({
        let s = *st;
        move |i| s.mode.set(if i == 0 { Mode::Basic } else { Mode::Scientific })
    });
    let hist_on = st.hist_open.get();
    let hist_btn = Button::new(t!("История").to_string())
        .icon(icons::HISTORY)
        .class(if hist_on { "ghost active" } else { "ghost" })
        .on_click({
            let s = *st;
            move || s.hist_open.set(!s.hist_open.get_untracked())
        });
    Box::new(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(seg)
            .child(DecoratedBox::new().class("grow"))
            .child(hist_btn),
    )
}

/// Дисплей: метка памяти и копирование сверху, выражение, результат крупно.
fn display(st: &St) -> Box<dyn Widget> {
    let mem = st.memory.get();
    let mchip: Option<Box<dyn Widget>> = mem.map(|_| {
        Box::new(DecoratedBox::new().child(Text::new("M").class("mem-chip-text")).class("mem-chip")) as Box<dyn Widget>
    });
    let copy_btn = Button::new("").icon(icons::COPY).class("ghost").on_click({
        let s = *st;
        move || copy_display(&s)
    });
    let expr = st.expr.get();
    let expr_line = if st.just_eq.get() { format!("{expr} =") } else { expr.clone() };
    let expr_class = if expr_line.is_empty() { "expr hidden" } else { "expr" };
    let big = display_value(st);
    let err = st.error.get().is_some();
    let mut row = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if let Some(w) = mchip {
        row = row.child(w);
    }
    row = row.child(DecoratedBox::new().class("grow")).child(copy_btn);
    Box::new(
        // дисплей занимает свободное место по высоте и прижат к клавиатуре
        Column::new()
            .gap(2.0)
            .main_axis_alignment(MainAxisAlignment::End)
            .class("display grow")
            .child(row)
            .child(Text::new(expr_line).max_lines(1).class(expr_class))
            .child(Text::new(big).max_lines(1).class(if err { "result error" } else { "result" })),
    )
}

/// Строка памяти: значение и MC MR M+ M−.
fn memory_row(st: &St) -> Box<dyn Widget> {
    let mem = st.memory.get();
    let mut row = Row::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Center).class("mem-row");
    if let Some(m) = mem {
        row = row.child(Text::new(engine::format(m)).class("mem-value"));
    }
    let empty = mem.is_none();
    row = row
        .child(DecoratedBox::new().class("grow"))
        .child(mem_btn("MC", 'C', empty, st))
        .child(mem_btn("MR", 'R', empty, st))
        .child(mem_btn("M+", '+', false, st))
        .child(mem_btn("M−", '-', false, st));
    Box::new(row)
}

fn mem_btn(label: &str, op: char, disabled: bool, st: &St) -> Box<dyn Widget> {
    let s = *st;
    Box::new(
        Button::new(label)
            .class(if disabled { "mem disabled" } else { "mem" })
            .disabled(disabled)
            .on_click(move || memory_op(&s, op)),
    )
}

/// Инженерная панель: ряды функций над цифровой раскладкой.
fn sci_panel(st: &St) -> Box<dyn Widget> {
    let angle_label = if st.angle.get() == Angle::Deg { "DEG" } else { "RAD" };
    let angle_btn = {
        let s = *st;
        Button::new(angle_label)
            .class("fn angle")
            .on_click(move || s.angle.set(if s.angle.get_untracked() == Angle::Deg { Angle::Rad } else { Angle::Deg }))
    };
    let mut grid = Grid::new(5).gap(8.0);
    grid = grid.child(angle_btn);
    for (label, ins) in [
        ("(", "("),
        (")", ")"),
        ("π", "π"),
        ("e", "e"),
        ("sin", "sin("),
        ("cos", "cos("),
        ("tan", "tan("),
        ("log", "log("),
        ("ln", "ln("),
        ("√", "√("),
        ("x²", "^2"),
        ("xʸ", "^"),
        ("1/x", "1/"),
        ("n!", "!"),
    ] {
        grid = grid.child(fn_btn(label, ins, st));
    }
    Box::new(grid)
}

fn fn_btn(label: &str, ins: &'static str, st: &St) -> Box<dyn Widget> {
    let s = *st;
    Box::new(Button::new(label).class("fn").on_click(move || press(&s, ins)))
}

/// Цифровая раскладка 4×5: AC ⌫ % ÷ / 7 8 9 × / 4 5 6 − / 1 2 3 + / ± 0 . =.
/// В инженерном режиме клавиши покороче — панель функций занимает место.
fn basic_keypad(st: &St) -> Box<dyn Widget> {
    let sci = st.mode.get() == Mode::Scientific;
    let k = |cls: &str| -> String { if sci { format!("{cls} small") } else { cls.to_string() } };
    let mut g = Grid::new(4).gap(8.0);
    g = g
        .child(Button::new("AC".to_string()).class(&k("key ac")).on_click({
            let s = *st;
            move || clear(&s)
        }))
        .child(
            Button::new("")
                .icon(icons::BACKSPACE)
                .class(&k("key alt"))
                .on_click({
                    let s = *st;
                    move || backspace(&s)
                }),
        )
        .child(key_btn("%", "%", &k("key alt"), st))
        .child(key_btn("÷", "÷", &k("key op"), st));
    for row in [[("7", "7"), ("8", "8"), ("9", "9"), ("÷", "÷")], [("4", "4"), ("5", "5"), ("6", "6"), ("×", "×")], [("1", "1"), ("2", "2"), ("3", "3"), ("−", "−")]] {
        for (label, ins) in row {
            let cls = if ins == "÷" || ins == "×" || ins == "−" { k("key op") } else { k("key") };
            g = g.child(key_btn(label, ins, &cls, st));
        }
    }
    g = g
        .child(key_btn("±", "", &k("key alt"), st))
        .child(key_btn("0", "0", &k("key"), st))
        .child(key_btn(".", ".", &k("key"), st))
        .child(
            Button::new("=".to_string())
                .class(&k("key eq"))
                .on_click({
                    let s = *st;
                    move || equals(&s)
                }),
        );
    Box::new(g)
}

fn key_btn(label: &str, ins: &str, cls: &str, st: &St) -> Box<dyn Widget> {
    let s = *st;
    let ins = ins.to_string();
    Box::new(
        Button::new(label.to_string())
            .class(cls)
            .on_click(move || {
                if ins.is_empty() {
                    sign(&s);
                } else {
                    press(&s, &ins);
                }
            }),
    )
}

/// История: список, клик — подставить результат; внизу «Очистить».
fn history_panel(st: &St) -> Box<dyn Widget> {
    let entries = st.hist.get();
    let mut col = Column::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Stretch).class("hist");
    if entries.is_empty() {
        col = col.child(Text::new(t!("Пока пусто").to_string()).class("muted center"));
    }
    for e in entries.iter().rev() {
        let s = *st;
        let entry = e.clone();
        col = col.child(
            GestureDetector::new()
                .on_click(move || {
                    insert(&s, &engine::plain(entry.value));
                    s.hist_open.set(false);
                })
                .child(DecoratedBox::new().class("hist-item").clip(true).child(
                    Column::new()
                        .gap(2.0)
                        .child(Text::new(entry.expr.clone()).max_lines(1).class("hist-expr"))
                        .child(Text::new(entry.result.clone()).max_lines(1).class("hist-res")),
                )),
        );
    }
    let clear_btn = Button::new(t!("Очистить").to_string())
        .icon(icons::TRASH)
        .class("ghost")
        .on_click({
            let s = *st;
            move || {
                s.hist.set(Vec::new());
                history::save(&[]);
            }
        });
    col = col.child(Row::new().cross_axis_alignment(CrossAxisAlignment::Center).child(DecoratedBox::new().class("grow")).child(clear_btn));
    Box::new(ScrollView::new().vertical().class("grow").child(col))
}

/// Панель кнопок: инженерная (если включена) плюс цифровая.
fn keypads(st: &St) -> Box<dyn Widget> {
    let mut col = Column::new().gap(8.0).class("keypad-host");
    if st.mode.get() == Mode::Scientific {
        col = col.child(sci_panel(st));
    }
    col = col.child(basic_keypad(st));
    Box::new(col)
}