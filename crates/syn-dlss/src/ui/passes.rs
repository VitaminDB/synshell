//! Проходы модели: цепочка карточек (добавить, дублировать, переставить, удалить) и редактор прохода.
//! Проход берёт из общих настроек всё, чего не переопределил; переопределённое поле помечено «своё»
//! и сбрасывается к общему одной кнопкой.

use std::sync::atomic::Ordering::SeqCst;

use syngui::prelude::*;
use syngui::GestureDetector;

use super::controls as c;
use super::{boxed, icon_button, W};
use crate::icons;
use crate::shm::{self, b2f, f2b, Field, PassField, ShmHeader};
use crate::state::{header, Dialog, St};
use syn_dlss::{fld, pfld};

/// Чем задаётся поле прохода.
#[derive(Clone, Copy)]
enum Kind {
    Float(f32, f32),
    Style,
    Int(u32, u32),
    Bool,
}

/// Поле прохода: подпись, бит переопределения, поле прохода и общее поле.
struct PassItem {
    label: fn() -> String,
    bit: u32,
    pass: PassField,
    global: Field,
    kind: Kind,
}

fn items() -> &'static [PassItem] {
    static T: std::sync::OnceLock<Vec<PassItem>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        vec![
            PassItem { label: || t!("Стиль"), bit: shm::OV_STYLE, pass: pfld!(style), global: fld!(style), kind: Kind::Style },
            PassItem { label: || t!("Сила эффекта"), bit: shm::OV_INTENSITY, pass: pfld!(intensity_bits), global: fld!(intensity_bits), kind: Kind::Float(0.0, 4.0) },
            PassItem { label: || t!("Локальная структура"), bit: shm::OV_LOCAL_STRUCTURE, pass: pfld!(local_structure_bits), global: fld!(local_structure_bits), kind: Kind::Float(0.0, 4.0) },
            PassItem { label: || t!("Локальный тон"), bit: shm::OV_LOCAL_TONE, pass: pfld!(local_tone_bits), global: fld!(local_tone_bits), kind: Kind::Float(0.0, 4.0) },
            PassItem { label: || t!("Структура кожи"), bit: shm::OV_SKIN_STRUCTURE, pass: pfld!(skin_structure_bits), global: fld!(skin_structure_bits), kind: Kind::Float(-1.0, 4.0) },
            PassItem { label: || t!("Резкость"), bit: shm::OV_SHARPNESS, pass: pfld!(sharpness_bits), global: fld!(sharpness_bits), kind: Kind::Float(0.0, 1.0) },
            PassItem { label: || t!("Вариант модели"), bit: shm::OV_PRESET, pass: pfld!(preset), global: fld!(preset), kind: Kind::Int(0, 2) },
            PassItem { label: || t!("Автомаска кожи"), bit: shm::OV_AUTO_MASK, pass: pfld!(auto_mask), global: fld!(auto_mask), kind: Kind::Bool },
        ]
    })
}

pub fn styles() -> Vec<String> {
    vec![t!("Обычный"), t!("Естественный"), t!("Кинематографичный")]
}

fn num(x: f32) -> String {
    synshell_common::decimal(x as f64, 2)
}

/// Значение поля прохода текстом.
fn value_text(kind: Kind, raw: u32) -> String {
    match kind {
        Kind::Float(..) => num(b2f(raw)),
        Kind::Style => styles().get(raw as usize).cloned().unwrap_or_else(|| raw.to_string()),
        Kind::Int(..) => raw.to_string(),
        Kind::Bool => if raw != 0 { t!("вкл") } else { t!("выкл") },
    }
}

/// Кратко, чем проход отличается от общих настроек.
fn summary(h: &ShmHeader, i: usize) -> String {
    let pc = &h.pass[i];
    let mask = pc.override_mask.load(SeqCst);
    let parts: Vec<String> = items().iter().filter(|it| mask & it.bit != 0).map(|it| format!("{}: {}", (it.label)(), value_text(it.kind, (it.pass)(pc).load(SeqCst)))).collect();
    if parts.is_empty() {
        t!("Как общие настройки")
    } else {
        parts.join(" · ")
    }
}

/// Группа «Проходы»: цепочка проходов и кнопка «Добавить».
pub fn group(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        syngui::i18n::subscribe();
        let _ = st.pass_rev.get();
        let _ = st.rev.get();
        let Some(h) = header() else { return vec![] };
        let n = h.pass_count();
        let mut rows: Vec<W> = Vec::new();
        for i in 0..n {
            rows.push(pass_row(st, h, i, n));
        }
        let add = Button::new(t!("Добавить проход")).icon(icons::ADD).class("btn").disabled(n >= shm::MAX_PASSES).on_click(move || st.add_pass(None));
        let cost = if n == 1 { t!("Каждый проход — ещё один полный запуск модели") } else { t!("Время модели — примерно ×{n} к одному проходу", n = n) };
        rows.push(boxed(Row::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).class("setting-row").child(add).child(Text::new(cost).max_lines(2).class("row-hint grow"))));
        // делить силу между проходами — только когда их больше одного
        if n > 1 {
            let avg = h.pass_average.load(SeqCst) != 0;
            rows.push(c::row(
                t!("Делить силу между проходами"),
                t!("Каждый проход берёт свою долю силы (сила / число проходов), а не всю — цепочка мягче"),
                Toggle::with_state(avg).on_change(move |v| st.write(fld!(pass_average), u32::from(v), true)),
            ));
        }
        let any_own = (0..n).any(|i| h.pass[i].override_mask.load(SeqCst) & !shm::PASS_ENABLED != 0);
        let reset = (n > 1 || any_own).then(|| icon_button(icons::RESET, t!("Сбросить проходы: один, как общие настройки"), "tb-btn small", move || st.reset_passes()));
        vec![c::group_with(t!("Проходы модели"), reset, rows)]
    }))
}

fn pass_row(st: St, h: &ShmHeader, i: usize, n: usize) -> W {
    let own = h.pass[i].override_mask.load(SeqCst) & !shm::PASS_ENABLED != 0;
    let num = DecoratedBox::new().class(if own { "pass-num own" } else { "pass-num" }).child(Text::new((i + 1).to_string()).class("pass-num-text"));
    let text = Column::new()
        .gap(2.0)
        .child(Text::new(t!("Проход {n}", n = i + 1)).class("row-label"))
        .child(Text::new(summary(h, i)).max_lines(2).elide(Elide::End).class("row-hint"));
    let open = GestureDetector::new()
        .on_click(move || st.dialog.set(Dialog::Pass(i)))
        .cursor(syngui::CursorIcon::Pointer)
        .child(Row::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).child(num).child(text));
    let mut tools = Row::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center);
    tools = tools.child(icon_button(icons::EDIT, t!("Настроить проход"), "tb-btn", move || st.dialog.set(Dialog::Pass(i))));
    if n < shm::MAX_PASSES {
        tools = tools.child(icon_button(icons::COPY, t!("Дублировать проход"), "tb-btn", move || st.add_pass(Some(i))));
    }
    if n > 1 {
        // пустое место вместо недоступной стрелки — кнопки строк стоят ровными столбцами
        tools = tools.child(if i > 0 { icon_button(icons::UP, t!("Выше"), "tb-btn", move || st.move_pass(i, true)) } else { boxed(DecoratedBox::new().class("undo-gap")) });
        tools = tools.child(if i + 1 < n { icon_button(icons::DOWN, t!("Ниже"), "tb-btn", move || st.move_pass(i, false)) } else { boxed(DecoratedBox::new().class("undo-gap")) });
        tools = tools.child(icon_button(icons::DELETE, t!("Удалить проход"), "tb-btn", move || st.remove_pass(i)));
    }
    boxed(Row::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).class("setting-row").child(DecoratedBox::new().class("grow").child(open)).child(tools))
}

/// Окно прохода `i`: каждое поле — общее или своё.
pub fn editor(st: St, i: usize) -> W {
    let Some(h) = header() else { return boxed(Text::new(t!("Общая память недоступна"))) };
    let n = h.pass_count();
    let i = i.min(n - 1);
    let mut nav = Row::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center);
    if n > 1 {
        nav = nav
            .child(Button::new("").icon(icons::PREV).class("btn round flat tb-btn").disabled(i == 0).on_click(move || st.dialog.set(Dialog::Pass(i.saturating_sub(1)))))
            .child(Button::new("").icon(icons::NEXT).class("btn round flat tb-btn").disabled(i + 1 >= n).on_click(move || st.dialog.set(Dialog::Pass(i + 1))));
    }
    let head = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Text::new(t!("Проход {i} из {n}", i = i + 1, n = n)).class("card-title grow"))
        .child(nav);
    let body = Reactive::new(move || -> Vec<W> {
        syngui::i18n::subscribe();
        let _ = st.pass_dlg_rev.get();
        let Some(h) = header() else { return vec![] };
        let mut col = Column::new().cross_axis_alignment(CrossAxisAlignment::Stretch).class("group-card");
        let list = items();
        for (k, it) in list.iter().enumerate() {
            col = col.child(field_row(st, h, i, it));
            if k + 1 < list.len() {
                col = col.child(DecoratedBox::new().class("row-sep"));
            }
        }
        vec![boxed(col)]
    });
    let mut foot = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center);
    foot = foot.child(Button::new(t!("Как общие")).icon(icons::RESET).class("btn flat").on_click(move || st.clear_pass(i)));
    if n > 1 {
        foot = foot.child(Button::new(t!("Удалить")).icon(icons::DELETE).class("btn flat").on_click(move || st.remove_pass(i)));
    }
    foot = foot.child(DecoratedBox::new().class("grow")).child(Button::new(t!("Готово")).class("btn primary").on_click(move || st.dialog.set(Dialog::None)));
    boxed(
        Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(head)
            .child(Text::new(t!("Поле без своего значения берётся из общих настроек. Тронули значение — оно становится своим для прохода; ↺ возвращает общее.")).max_lines(3).class("hint"))
            .child(boxed(body))
            .child(foot),
    )
}

/// Строка поля: подпись с меткой «своё/общее», элемент со значением, что действует, и ↺.
fn field_row(st: St, h: &ShmHeader, i: usize, it: &'static PassItem) -> W {
    let pc = &h.pass[i];
    let own = pc.override_mask.load(SeqCst) & it.bit != 0;
    let raw = if own { (it.pass)(pc).load(SeqCst) } else { h.get(it.global) };
    let (bit, pf) = (it.bit, it.pass);
    let set = move |v: u32| st.write_pass(i, bit, true, Some((pf, v)));
    let control: W = match it.kind {
        Kind::Float(min, max) => boxed(
            Slider::new()
                .range(min, max)
                .step(0.05)
                .value(b2f(raw).clamp(min, max))
                .show_value(2)
                .width(220.0)
                .on_change(move |x| set(f2b((x * 100.0).round() / 100.0))),
        ),
        Kind::Style => {
            let mut dd = Dropdown::new().width(220.0).max_height(300.0);
            for (k, s) in styles().into_iter().enumerate() {
                dd = dd.item(DropdownItem::new(k.to_string(), s));
            }
            boxed(dd.selected(raw.min(2).to_string()).on_change(move |v: &str| {
                if let Ok(x) = v.parse::<u32>() {
                    set(x)
                }
            }))
        }
        Kind::Int(min, max) => boxed(SpinBox::new().range(min as f64, max as f64).step(1.0).value(raw.clamp(min, max) as f64).width(140.0).on_change(move |v| set(v.round().max(0.0) as u32))),
        Kind::Bool => boxed(Toggle::with_state(raw != 0).on_change(move |v| set(u32::from(v)))),
    };
    // метка и ↺ перестраиваются от каждой правки, сам элемент — нет (не рвать перетаскивание)
    let label = it.label;
    let mark = Reactive::new(move || -> Vec<W> {
        let _ = st.pass_rev.get();
        let own = header().is_some_and(|h| h.pass[i].override_mask.load(SeqCst) & bit != 0);
        let chip = DecoratedBox::new().class(if own { "chip own" } else { "chip" }).child(Text::new(if own { t!("своё") } else { t!("общее") }).class("chip-text"));
        vec![boxed(Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Text::new(label()).class("row-label")).child(chip))]
    });
    let undo = Reactive::new(move || -> Vec<W> {
        let _ = st.pass_rev.get();
        let own = header().is_some_and(|h| h.pass[i].override_mask.load(SeqCst) & bit != 0);
        if !own {
            return vec![boxed(DecoratedBox::new().class("undo-gap"))];
        }
        vec![icon_button(icons::UNDO, t!("Как в общих настройках"), "tb-btn", move || {
            st.write_pass(i, bit, false, None);
            st.pass_dlg_rev.update(|r| *r += 1);
        })]
    });
    boxed(
        Row::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .class("setting-row")
            .child(DecoratedBox::new().class("grow").child(mark))
            .child(control)
            .child(undo),
    )
}
