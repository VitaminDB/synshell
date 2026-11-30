//! Всплывающие окна апплетов. Каждое — прозрачная overlay-поверхность на
//! весь вывод: карточка прижата к кнопке апплета, клик мимо карточки или
//! Esc закрывают окно (layer-shell не сообщает клиенту о кликах мимо его
//! поверхностей, поэтому «мимо» — это та же поверхность).

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use synshell_common::action::WorkspaceTarget;
use synshell_common::config::Edge;
use synshell_common::ipc::WindowOp;
use synshell_common::Action;
use syngui::input::{Key, MouseButton};
use syngui::mss::StyleValue;
use syngui::prelude::*;
use syngui_layer::{Anchor, KeyInfo, KeyboardInteractivity, Layer, SurfaceHooks, SurfaceId, SurfaceSpec};

use crate::ctx::{Popup, PopupKind, ShellCtx};
use crate::ui::{boxed, icon, mi, InputArea};

const GAP: f32 = 8.0;
/// Телефон горизонтально: наибольшая ширина нижнего листа.
const SHEET_WIDE_MAX: f32 = 560.0;

thread_local! {
    static SURFACE: Cell<Option<SurfaceId>> = const { Cell::new(None) };
    /// Видимость карточки текущего окна: `false` запускает анимацию ухода,
    /// по её концу поверхность закрывается.
    static OPEN: Cell<Option<RwSignal<bool>>> = const { Cell::new(None) };
    static CURRENT: RefCell<Option<Popup>> = const { RefCell::new(None) };
    /// Перехватчик клавиш содержимого (меню запуска: стрелки, Enter).
    static KEY_HANDLER: RefCell<Option<Box<dyn FnMut(&KeyInfo) -> bool>>> = RefCell::new(None);
    /// Вывод открытого окна и его размер, по которому окно разложено (ширина листа, места).
    static BUILT_FOR: RefCell<Option<(Option<String>, (f32, f32))>> = const { RefCell::new(None) };
}

/// Задать перехватчик клавиш текущего окна.
pub fn set_key_handler(f: impl FnMut(&KeyInfo) -> bool + 'static) {
    KEY_HANDLER.with(|k| *k.borrow_mut() = Some(Box::new(f)));
}

thread_local! {
    /// Содержимое окна вызвало экранную клавиатуру (поле пароля Wi-Fi) —
    /// с закрытием окна она прячется.
    static KEYBOARD: Cell<bool> = const { Cell::new(false) };
}

/// Телефон: показать экранную клавиатуру для поля ввода в текущем окне
/// (уйдёт вместе с окном).
pub fn request_keyboard() {
    if ShellCtx::get().is_phone() {
        KEYBOARD.with(|k| k.set(true));
        crate::actions::spawn("synkeyboard show");
    }
}

/// Ширина карточки окна.
fn width_of(kind: &PopupKind, ctx: &ShellCtx) -> f32 {
    match kind {
        PopupKind::Launcher => ctx.cfg().launcher.width as f32,
        PopupKind::Run => 560.0,
        PopupKind::Assistant => 600.0,
        PopupKind::Calendar => 340.0,
        PopupKind::Volume => 320.0,
        PopupKind::Network => 340.0,
        PopupKind::Battery => 300.0,
        PopupKind::WifiConnect { .. } => 380.0,
        // Меню завершения работы — по центру экрана: пять круглых кнопок в ряд.
        PopupKind::Power => 680.0,
        PopupKind::Notifications => ctx.cfg().notifications.width as f32 + 20.0,
        PopupKind::WindowMenu(_) => 240.0,
        PopupKind::GlobalMenu { .. } => 300.0,
        PopupKind::TrayMenu(_) => 280.0,
        PopupKind::TrayOverflow => 260.0,
        PopupKind::TaskOverflow(_) => 320.0,
        PopupKind::Stack { panel, index, .. } => crate::launchers::stack_width(ctx, *panel, *index),
        PopupKind::ItemMenu { .. } | PopupKind::AppMenu { .. } | PopupKind::PanelMenu(_) | PopupKind::DesktopMenu | PopupKind::HomeAppMenu(_) => 280.0,
        PopupKind::AddItem(_) => 480.0,
        PopupKind::EditItem { .. } => 480.0,
        PopupKind::Link => 380.0,
        PopupKind::Courier => 380.0,
        PopupKind::Record => 340.0,
        PopupKind::Clipboard => 460.0,
        PopupKind::InputMode => 320.0,
        PopupKind::DeskAdd(_) => 480.0,
        PopupKind::DeskEdit(_) => 440.0,
        PopupKind::DeskItem(_) | PopupKind::DeskFile(_) => 280.0,
        PopupKind::LinkPair(_) => 360.0,
        PopupKind::LocationAsk(_) | PopupKind::AccessAsk(_) => 400.0,
        PopupKind::ScreenAsk(_) => 440.0,
    }
}

/// Стек-веер: без карточки, значки «висят» над доком.
fn is_fan(kind: &PopupKind, ctx: &ShellCtx) -> bool {
    let PopupKind::Stack { panel, index, .. } = kind else { return false };
    let cfg = ctx.cfg();
    let Some(p) = cfg.panels.get(*panel) else { return false };
    p.applets.get(*index).is_some_and(|a| crate::launchers::stack_view_kind(a, p.edge) == "fan")
}

pub fn install(ctx: ShellCtx) {
    // Телефон: поле ввода в окне оболочки получило фокус (касание поиска
    // «Пуска») — экранная клавиатура; уйдёт вместе с окном.
    syngui_layer::set_virtual_keyboard_handler(|_, show| {
        if show && ShellCtx::get().popup.get_untracked().is_some() {
            request_keyboard();
        }
    });
    // Вывод сменил размер при открытом окне (поворот телефона 90°/270° ↔ normal): ширина листа, места
    // и сетка «Пуска» посчитаны по прежнему размеру — окно открывается заново под новый.
    create_effect(move || {
        let _ = syngui_layer::outputs().get();
        let Some((output, size)) = BUILT_FOR.with(|b| b.borrow().clone()) else { return };
        if crate::manager::output_size(output.as_deref()) == size {
            return;
        }
        let Some(p) = ctx.popup.get_untracked() else { return };
        CURRENT.with(|c| c.borrow_mut().take());
        ctx.popup.set_always(Some(p));
    });
    create_effect(move || {
        let p = ctx.popup.get();
        let same = CURRENT.with(|c| *c.borrow() == p);
        if same {
            return;
        }
        // Телефон: клавиатура, вызванная полем окна (поиск «Пуска», пароль
        // Wi-Fi), уходит вместе с окном. Сама при открытии не показывается.
        let was_keyboard = KEYBOARD.with(|k| k.replace(false));
        if ctx.is_phone() && was_keyboard {
            crate::actions::spawn("synkeyboard hide");
        }
        CURRENT.with(|c| *c.borrow_mut() = p.clone());
        KEY_HANDLER.with(|k| k.borrow_mut().take());
        let prev_open = OPEN.with(|o| o.take());
        if let Some(id) = SURFACE.with(|s| s.take()) {
            // Закрытие «в никуда» — с анимацией ухода, поверхность закроется
            // по её концу; смена окна на другое — сразу: новому нужен
            // монопольный ввод.
            match prev_open {
                Some(open) if p.is_none() && crate::anim::on(&ctx) => open.set(false),
                _ => syngui_layer::close_surface(id),
            }
        }
        let Some(p) = p else {
            BUILT_FOR.with(|b| b.borrow_mut().take());
            return;
        };
        let output = p.anchor.output.clone().or_else(|| crate::manager::focused_output(&ctx));
        BUILT_FOR.with(|b| *b.borrow_mut() = Some((output.clone(), crate::manager::output_size(output.as_deref()))));
        let fullscreen_launcher = matches!(p.kind, PopupKind::Launcher) && ctx.cfg().launcher.style == "fullscreen";
        let my_id: Arc<Mutex<Option<SurfaceId>>> = Arc::new(Mutex::new(None));
        let hook_id = my_id.clone();
        let open = use_signal(true);
        let hooks = SurfaceHooks {
            on_key: Some(Box::new(move |k: &KeyInfo| {
                // Сначала окно: Escape может закрыть его вложенный слой (меню значка,
                // открытую группу «Пуска»), и только иначе закрывает само окно.
                if KEY_HANDLER.with(|h| h.borrow_mut().as_mut().map(|f| f(k)).unwrap_or(false)) {
                    return true;
                }
                if k.pressed && k.key == Key::Escape {
                    ShellCtx::get().close_popup();
                    return true;
                }
                false
            })),
            on_closed: Some(Box::new(move || {
                // Поверхность, доигравшую уход, композитор закрывает уже
                // после того, как открылось следующее окно — его не трогаем.
                if SURFACE.with(|s| s.get()) == *hook_id.lock().unwrap() {
                    SURFACE.with(|s| s.set(None));
                    OPEN.with(|o| o.take());
                    ShellCtx::get().close_popup();
                }
            })),
            ..Default::default()
        };
        let spec = SurfaceSpec {
            namespace: if matches!(p.kind, PopupKind::Launcher | PopupKind::Run) {
                "syndesktop-launcher".into()
            } else {
                "syndesktop-popup".into()
            },
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            size: (0, 0),
            margin: [0; 4],
            // Телефон: учитывать зоны панелей и экранной клавиатуры — «Пуск» с
            // поиском встаёт над клавиатурой, а не под неё.
            exclusive_zone: if ctx.is_phone() { 0 } else { -1 },
            keyboard: KeyboardInteractivity::Exclusive,
            output: output.clone(),
            auto_size: false,
            clear_color: [0.0; 4],
        };
        let sid = my_id.clone();
        let id = syngui_layer::create_surface_with(spec, hooks, move || {
            let ctx = ShellCtx::get();
            if fullscreen_launcher {
                return Box::new(crate::launcher::fullscreen(ctx, open, sid));
            }
            let out_size = crate::manager::output_size(output.as_deref());
            Box::new(frame(&p, width_of(&p.kind, &ctx), out_size, is_fan(&p.kind, &ctx), open, sid))
        });
        *my_id.lock().unwrap() = Some(id);
        // Файлы, поднесённые к окну, — его виджетам (карточки устройств).
        syngui_layer::route_drops_to_widgets(id);
        SURFACE.with(|s| s.set(Some(id)));
        OPEN.with(|o| o.set(Some(open)));
    });
}

/// Подложка (клик — закрыть) + карточка у якоря. Карточка вырастает из
/// края панели и уходит обратно (`Presence` по сигналу `open`); когда уход
/// доиграл, поверхность `sid` закрывается.
fn frame(p: &Popup, width: f32, out: (f32, f32), fan: bool, open: RwSignal<bool>, sid: Arc<Mutex<Option<SurfaceId>>>) -> impl Widget {
    let output_name = p.anchor.output.clone();
    // Клик мимо окна закрывает его; по другому пункту строки глобального
    // меню — открывает его меню (как в строке меню программы).
    // Меню завершения работы затемняет всю оболочку (окна, панели) — плавно
    // проявляющейся подложкой; остальные окна — прозрачной.
    let power = matches!(p.kind, PopupKind::Power);
    let backdrop_body: Box<dyn Widget> = if power {
        let dur = crate::anim::ms(&ShellCtx::get(), 260);
        Box::new(
            syngui::widgets::Presence::signal(open, || Box::new(DecoratedBox::new().class("power-scrim")) as Box<dyn Widget>)
                .enter(syngui::widgets::Motion::fade())
                .exit(syngui::widgets::Motion::fade())
                .duration_ms(dur)
                .exit_duration_ms(dur * 3 / 5)
                .initial(dur > 0),
        )
    } else {
        Box::new(DecoratedBox::new().class("popup-backdrop"))
    };
    let backdrop = InputArea::new(backdrop_body).on_press(|_, p, _| {
        if !crate::applets::window::switch_menu_at(p) {
            ShellCtx::get().close_popup();
        }
    });
    let hover_close = matches!(p.kind, PopupKind::Stack { hover: true, .. });
    let leave_timer: std::sync::Arc<std::sync::Mutex<Option<u64>>> = Default::default();
    if hover_close {
        // Открыто наведением: закрыть, если указатель так и не дошёл до окна.
        arm_leave(&leave_timer, 1400);
    }
    let attached = p.anchor.attached && p.anchor.rect.is_some() && !fan && !matches!(p.kind, PopupKind::Power);
    let edge_class = match p.anchor.edge {
        Edge::Top => "popup-flow-top",
        Edge::Bottom => "popup-flow-bottom",
        Edge::Left => "popup-flow-left",
        Edge::Right => "popup-flow-right",
    };
    // Окно апплета панели — цветом панели (у плавающей тоже), примыкающее —
    // ещё и перетекает в неё.
    let on_panel = p.anchor.on_panel && !fan;
    let card_class = if fan {
        "popup-card popup-card-fan".to_string()
    } else if attached {
        format!("popup-card popup-panel {edge_class}")
    } else if on_panel {
        "popup-card popup-panel".to_string()
    } else {
        "popup-card".to_string()
    };
    let ctx = ShellCtx::get();
    let kind = p.kind.clone();
    let (ow0, _) = out;
    let is_sheet = ctx.is_phone() && !p.kind.is_context_menu() && !centered_on_phone(&p.kind) && !power;
    // Телефон: окно по центру экрана (часы) — во всю ширину, как лист.
    let full = is_sheet || (ctx.is_phone() && centered_on_phone(&p.kind));
    // Телефон горизонтально: листы (кроме меню запуска) не во всю ширину — кнопки и
    // ползунки на 900 px растягивались; и почти во всю высоту — иначе низ не помещался.
    let wide = crate::manager::is_landscape(&ctx);
    let wide_cap = if wide && !matches!(p.kind, PopupKind::Launcher) { SHEET_WIDE_MAX } else { f32::MAX };
    // На узком экране карточка не шире вывода.
    let width = if full {
        (ow0 - 2.0 * GAP).min(wide_cap)
    } else if power && ctx.is_phone() {
        // Телефон: столбец широких кнопок, как меню кнопки питания Android.
        (ow0 - 6.0 * GAP).clamp(240.0, 420.0)
    } else {
        width.min((ow0 - 2.0 * GAP).max(120.0))
    };
    let card_class = if is_sheet {
        "popup-card popup-sheet".to_string()
    } else if power {
        "popup-card power-card".to_string()
    } else {
        card_class
    };
    let presence_edge = if is_sheet {
        Some(Edge::Bottom)
    } else if full || power {
        None
    } else {
        p.anchor.rect.map(|_| p.anchor.edge)
    };
    // Меню запуска на рабочем столе само задаёт ширину (уголок меняет её живьём).
    let launcher_desk = matches!(p.kind, PopupKind::Launcher) && !ctx.is_phone();
    // Окно апплета панели — то же «стекло», что панель: под карточкой тот же
    // фрагмент обоев в координатах экрана (`Positioned::fixed`, карточка
    // обрезает его по своим скруглениям), поверх — фон панели. Иначе
    // полупрозрачная панель над обоями и такая же карточка над тёмным окном
    // выглядят разного цвета и перетекания нет.
    let glass = on_panel && !is_sheet && !power;
    // Панель со своей непрозрачностью красится поверх темы — карточка тем же цветом.
    let panel_bg = glass.then_some(p.anchor.panel_opacity).flatten();
    let glass_out = p.anchor.output.clone().unwrap_or_default();
    let (ow0, oh0) = out;
    let card = crate::anim::popup_presence(&ctx, open, presence_edge, attached, move || {
        let leave_timer = leave_timer.clone();
        let body = content(&kind, ShellCtx::get());
        let mut card = if glass {
            let mut tint = DecoratedBox::new().class("popup-panel-glass");
            let mut flow_override = None;
            if let Some(o) = panel_bg {
                let c = ShellCtx::get().config.get().appearance.palette().bg.with_alpha(o);
                let col = syngui::core::Color::from_srgb(c.r, c.g, c.b, c.a as f32 / 255.0);
                tint = tint.style("background-color", col);
                flow_override = Some(col);
            }
            let wall = syngui::widgets::containers::Positioned::new(
                syngui::widgets::Stack::new()
                    .fit(syngui::widgets::StackFit::Expand)
                    .child(crate::manager::wallpaper_view(glass_out.clone(), use_signal(0u64), None))
                    .child(tint),
            )
            .fixed()
            .at(0.0, 0.0)
            .dimensions(ow0, oh0);
            let body = DecoratedBox::new().child(body).class("popup-panel-body");
            let mut box_card = DecoratedBox::new().child(syngui::widgets::Stack::new().child(wall).child(body)).class(&card_class).clip(true);
            if let Some(col) = flow_override {
                if attached {
                    box_card = box_card.style("flow-color", col);
                }
            }
            box_card
        } else {
            DecoratedBox::new().child(body).class(&card_class)
        };
        if !launcher_desk {
            card = card.style("width", StyleValue::px(width));
        }
        if is_sheet && wide {
            card = card.style("max-height", StyleValue::px(oh0 - 16.0));
        }
        Box::new(
            InputArea::new(card)
            .absorb()
            .on_hover(move |inside| {
                if !hover_close {
                    return;
                }
                if inside {
                    if let Some(t) = leave_timer.lock().unwrap().take() {
                        syngui_layer::cancel_timer(t);
                    }
                } else {
                    arm_leave(&leave_timer, 450);
                }
            }),
        )
    })
    .on_exit_complete(move || {
        if let Some(id) = *sid.lock().unwrap() {
            syngui_layer::close_surface(id);
        }
    });
    // Примыкающая карточка ложится вплотную к панели, остальные — с зазором.
    let gap = if attached { 0.0 } else { GAP };
    let (ow, oh) = out;
    // Телефон: окна (громкость, сеть, «Добавить»…) — нижним листом во всю
    // ширину; контекстные меню — у пальца.
    let sheet = is_sheet;
    let rect = if (ctx.is_phone() && centered_on_phone(&p.kind)) || power { None } else { p.anchor.rect };
    let placed: Box<dyn Widget> = if let (PopupKind::DeskEdit(index), false) = (&p.kind, ctx.is_phone()) {
        // Настройки виджета — сбоку от него (стол виден и меняется сразу), окно
        // перетаскивается за заголовок.
        if !ctx.popup_xy_set.get_untracked() {
            let est_h = (oh * 0.85).min(760.0);
            let (x, y) = match crate::desk::widget_rect(&ctx, *index) {
                Some([wx, wy, ww, _]) if wx + ww + GAP + width <= ow - GAP => (wx + ww + GAP, wy),
                Some([wx, wy, _, _]) if wx - GAP - width >= GAP => (wx - GAP - width, wy),
                _ => ((ow - width) / 2.0, (oh - est_h) / 2.0),
            };
            ctx.popup_xy.set(syngui::core::Point::new(x.clamp(GAP, (ow - width - GAP).max(GAP)), y.clamp(GAP, (oh - est_h - GAP).max(GAP))));
            ctx.popup_xy_set.set(true);
        }
        // Колонка вокруг карточки: Positioned отдаёт ребёнку всё место, а карточка — своей высоты.
        let card = Column::new().cross_axis_alignment(CrossAxisAlignment::Start).child(card);
        Box::new(Stack::new().fit(StackFit::Expand).child(syngui::widgets::containers::Positioned::new(card).offset_signal(ctx.popup_xy)))
    } else if sheet {
        Box::new(
            Column::new()
                .main_axis_alignment(MainAxisAlignment::End)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(card)
                .class("popup-sheet-place"),
        )
    } else { match rect {
        None => Box::new(
            Column::new()
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(card)
                .class("popup-center"),
        ),
        Some([x, y, w, h]) => {
            let clamp_x = |cx: f32| cx.clamp(GAP, (ow - width - GAP).max(GAP));
            // Точка (контекстное меню) в нижней части экрана — меню
            // раскрывается вверх от неё, иначе ушло бы за край.
            let edge = if w <= 0.0 && h <= 0.0 && p.anchor.edge == Edge::Top && y > oh * 0.55 { Edge::Bottom } else { p.anchor.edge };
            match edge {
                Edge::Bottom | Edge::Top => {
                    // Точка (меню окна) — от неё вправо, кнопка — по центру над ней;
                    // меню запуска — как задано в `[launcher] align`.
                    let left = if w <= 0.0 {
                        clamp_x(x)
                    } else if let Some((a, len)) = launcher_desk.then(|| launcher_span(&ctx, output_name.as_deref(), [x, y, w, h], false)).flatten() {
                        clamp_x(align_in(&ctx, a, len, width))
                    } else {
                        clamp_x(x + w / 2.0 - width / 2.0)
                    };
                    let row = Row::new().child(card).style("padding-left", StyleValue::px(left));
                    let col = if edge == Edge::Bottom {
                        Column::new()
                            .main_axis_alignment(MainAxisAlignment::End)
                            .child(row)
                            .style("padding-bottom", StyleValue::px((oh - y + gap).max(gap)))
                    } else {
                        Column::new()
                            .main_axis_alignment(MainAxisAlignment::Start)
                            .child(row)
                            .style("padding-top", StyleValue::px(y + h + gap))
                    };
                    Box::new(col.class("popup-place"))
                }
                Edge::Left | Edge::Right => {
                    let menu_h = ctx.cfg().launcher.height as f32;
                    let y = match launcher_desk.then(|| launcher_span(&ctx, output_name.as_deref(), [x, y, w, h], true)).flatten() {
                        Some((a, len)) => align_in(&ctx, a, len, menu_h),
                        None => y,
                    };
                    let top = y.clamp(GAP, (oh - 200.0).max(GAP));
                    let col = Column::new().child(card).style("padding-top", StyleValue::px(top));
                    let row = if p.anchor.edge == Edge::Left {
                        Row::new().main_axis_alignment(MainAxisAlignment::Start).child(col).style("padding-left", StyleValue::px(x + w + gap))
                    } else {
                        Row::new()
                            .main_axis_alignment(MainAxisAlignment::End)
                            .child(col)
                            .style("padding-right", StyleValue::px((ow - x + gap).max(gap)))
                    };
                    Box::new(row.class("popup-place"))
                }
            }
        }
    } };
    Stack::new().fit(StackFit::Expand).child(backdrop).child(placed)
}

/// Отрезок, вдоль которого ставится меню запуска: кнопка (`icon`) или полоса
/// панели (`center`, `start`, `end`) — начало и длина по оси панели.
fn launcher_span(ctx: &ShellCtx, output: Option<&str>, rect: [f32; 4], vertical: bool) -> Option<(f32, f32)> {
    let align = ctx.cfg().launcher.align.clone();
    let r = if align == "icon" || align.is_empty() { rect } else { crate::panel::span_at(output, rect).unwrap_or(rect) };
    Some(if vertical { (r[1], r[3]) } else { (r[0], r[2]) })
}

/// Начало меню размера `size` на отрезке (`a`, `len`) по `[launcher] align`.
fn align_in(ctx: &ShellCtx, a: f32, len: f32, size: f32) -> f32 {
    match ctx.cfg().launcher.align.as_str() {
        "start" => a,
        "end" => a + len - size,
        _ => a + len / 2.0 - size / 2.0,
    }
}

/// Телефон: окно по центру экрана, а не нижним листом (календарь часов).
fn centered_on_phone(kind: &PopupKind) -> bool {
    matches!(kind, PopupKind::Calendar)
}

/// Закрыть окно через `ms`, если указатель не вернётся.
fn arm_leave(timer: &std::sync::Arc<std::sync::Mutex<Option<u64>>>, ms: u64) {
    if let Some(t) = timer.lock().unwrap().take() {
        syngui_layer::cancel_timer(t);
    }
    let t = syngui_layer::add_timer(std::time::Duration::from_millis(ms), || {
        let ctx = ShellCtx::get();
        if ctx.popup.get_untracked().is_some_and(|p| matches!(p.kind, PopupKind::Stack { hover: true, .. })) {
            ctx.close_popup();
        }
        None
    });
    *timer.lock().unwrap() = Some(t);
}

fn content(kind: &PopupKind, ctx: ShellCtx) -> Box<dyn Widget> {
    let w = content_inner(kind, ctx);
    if !(ctx.is_phone() && matches!(kind, PopupKind::Launcher)) {
        return w;
    }
    // Телефон: меню открывают смахиванием вверх со стола — закрывают вниз.
    // Список, прокрученный не к началу, тянется сам: жест наружу отдаёт
    // только упёршаяся в край прокрутка.
    Box::new(
        syngui::GestureDetector::new()
            .pan_axis(syngui::widgets::PanAxis::Vertical)
            .on_swipe(|dir, _| {
                if dir == syngui::widgets::SwipeDirection::Down {
                    ShellCtx::get().close_popup();
                }
            })
            .child(w),
    )
}

fn content_inner(kind: &PopupKind, ctx: ShellCtx) -> Box<dyn Widget> {
    match kind {
        PopupKind::Launcher if ctx.cfg().launcher.style == "win11" => crate::start_menu::view(ctx),
        PopupKind::Launcher => Box::new(crate::launcher::menu(ctx)),
        PopupKind::Run => Box::new(crate::launcher::run_prompt(ctx)),
        PopupKind::Assistant => Box::new(crate::assistant::view(ctx)),
        PopupKind::Calendar => Box::new(calendar(ctx)),
        PopupKind::Volume => Box::new(volume(ctx)),
        PopupKind::Network => Box::new(crate::netmenu::view(ctx)),
        PopupKind::Link => Box::new(crate::link::view(ctx)),
        PopupKind::Courier => Box::new(crate::courier::view(ctx)),
        PopupKind::Record => Box::new(crate::record::view(ctx)),
        PopupKind::Clipboard => Box::new(crate::clipboard::view(ctx)),
        PopupKind::InputMode => Box::new(crate::input_mode::view(ctx)),
        PopupKind::LinkPair(id) => Box::new(crate::link::pair_view(ctx, id.clone())),
        PopupKind::LocationAsk(id) => Box::new(crate::location::ask_view(ctx, *id)),
        PopupKind::AccessAsk(id) => Box::new(crate::access::ask_view(ctx, *id)),
        PopupKind::ScreenAsk(id) => Box::new(crate::access::screen_view(ctx, *id)),
        PopupKind::WifiConnect { ssid } => Box::new(crate::netmenu::connect_view(ctx, ssid.clone())),
        PopupKind::Battery => Box::new(battery(ctx)),
        PopupKind::Power => Box::new(power()),
        PopupKind::Notifications => Box::new(crate::notifications::center(ctx)),
        PopupKind::WindowMenu(id) => Box::new(window_menu(ctx, *id)),
        PopupKind::TrayMenu(key) => Box::new(crate::tray::menu_view(ctx, key.clone())),
        PopupKind::GlobalMenu { id, .. } => Box::new(crate::applets::window::menu_view(*id)),
        PopupKind::TrayOverflow => Box::new(crate::tray::overflow_view(ctx)),
        PopupKind::TaskOverflow(ids) => Box::new(crate::applets::taskbar::overflow_view(ids.clone())),
        PopupKind::Stack { panel, index, .. } => crate::launchers::stack_view(ctx, *panel, *index),
        PopupKind::ItemMenu { panel, index } => Box::new(crate::edit::item_menu(ctx, *panel, *index)),
        PopupKind::AppMenu { panel, app } => Box::new(crate::edit::app_menu(ctx, *panel, app)),
        PopupKind::PanelMenu(panel) => Box::new(crate::edit::panel_menu(ctx, *panel)),
        PopupKind::AddItem(panel) => Box::new(crate::edit::add_view(ctx, *panel)),
        PopupKind::EditItem { panel, index } => crate::edit::edit_view(ctx, *panel, *index),
        PopupKind::DesktopMenu => Box::new(crate::edit::desktop_menu(ctx)),
        PopupKind::HomeAppMenu(app) => Box::new(crate::edit::home_app_menu(ctx, app)),
        PopupKind::DeskAdd(page) => Box::new(crate::desk::forms::add_view(ctx, *page)),
        PopupKind::DeskEdit(index) => crate::desk::forms::edit_view(ctx, *index),
        PopupKind::DeskItem(index) => Box::new(crate::desk::forms::item_menu(ctx, *index)),
        PopupKind::DeskFile(path) => Box::new(crate::desk::forms::file_menu(ctx, path)),
    }
}

/// Строка меню: значок + подпись, клик — действие и закрытие окна.
pub fn menu_item(glyph: &str, label: impl Into<String>, f: impl Fn() + Send + Sync + 'static) -> impl Widget {
    InputArea::new(
        DecoratedBox::new()
            .child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(icon(glyph).class("menu-icon"))
                    .child(Text::new(label.into()).class("menu-label")),
            )
            .class("menu-item"),
    )
    .pointer()
    .on_click(move |b, _, _| {
        if b == MouseButton::Left {
            f();
            ShellCtx::get().close_popup();
        }
    })
}

fn title(text: impl Into<String>) -> impl Widget {
    Text::new(text.into()).class("popup-title")
}

fn calendar(ctx: ShellCtx) -> impl Widget {
    let now = ctx.now.get_untracked();
    let (y, m, d) = crate::clock::ymd(now);
    Column::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(move || {
            let now = ctx.now.get();
            Column::new()
                .gap(0.0)
                .child(Text::new(crate::clock::format(now, "%H:%M:%S")).class("cal-time"))
                .child(Text::new(crate::clock::format(now, "%A, %e %B %Y")).class("cal-date"))
        })
        .child(Calendar::new().selected(Date::new(y, m, d)).show_week_numbers(true).fill_width(ctx.is_phone()).class("cal"))
        .child(crate::datetime::quick(ctx))
}

fn volume(ctx: ShellCtx) -> impl Widget {
    crate::system::start(ctx);
    Column::new()
        .gap(10.0)
        .child(title(t!("Звук")))
        .child(move || {
            let v = ctx.volume.get();
            let (pct, muted, mic, mic_pct) =
                v.as_ref().map(|v| (v.percent, v.muted, v.mic_muted, v.mic_percent)).unwrap_or((0, true, true, 0));
            Column::new()
                .gap(10.0)
                .child(
                    Row::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            InputArea::new(boxed("round-btn", icon(if muted { mi::VOLUME_OFF } else { mi::VOLUME_UP })))
                                .pointer()
                                .on_click(|_, _, _| crate::system::toggle_mute(ShellCtx::get(), false)),
                        )
                        .child(
                            Slider::new()
                                .range(0.0, ShellCtx::get().config.get().sound.max_volume() as f32)
                                .step(1.0)
                                .value(pct as f32)
                                .on_change(|v| crate::system::change_volume(ShellCtx::get(), 0, Some(v.round() as u32)))
                                .class("grow"),
                        )
                        .child(Text::new(format!("{pct}%")).class("popup-value")),
                )
                .child(
                    Row::new()
                        .gap(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(
                            InputArea::new(boxed("round-btn", icon(if mic { mi::MIC_OFF } else { mi::MIC })))
                                .pointer()
                                .on_click(|_, _, _| crate::system::toggle_mute(ShellCtx::get(), true)),
                        )
                        .child(
                            Slider::new()
                                .range(0.0, 100.0f32.max(mic_pct as f32))
                                .step(1.0)
                                .value(mic_pct as f32)
                                .on_change(|v| crate::system::set_mic(ShellCtx::get(), v.round() as u32))
                                .class("grow"),
                        )
                        .child(Text::new(format!("{mic_pct}%")).class("popup-value")),
                )
        })
        .child(menu_item(mi::SETTINGS, t!("Параметры звука…"), || {
            if crate::actions::which("pavucontrol") {
                crate::actions::spawn("pavucontrol");
            } else {
                crate::actions::spawn("synsettings audio");
            }
        }))
}

fn battery(ctx: ShellCtx) -> impl Widget {
    Column::new().gap(8.0).child(title(t!("Питание"))).child(move || {
        let Some(b) = ctx.battery.get() else {
            return Column::new().child(Text::new(t!("Батарея не найдена")).class("popup-text"));
        };
        let state = if b.charging {
            t!("Заряжается")
        } else if b.full {
            t!("Заряжена")
        } else {
            t!("Разряжается")
        };
        let time = b.minutes.map(|m| format!(" — {}:{:02}", m / 60, m % 60)).unwrap_or_default();
        Column::new()
            .gap(8.0)
            .child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(icon(crate::applets::battery_glyph(&b)).class("popup-big-icon"))
                    .child(Text::new(format!("{}% · {state}{time}", b.percent)).class("popup-text")),
            )
            .child(crate::ui::meter(b.percent))
    })
}

/// Завершение работы — по центру экрана над затемнённой оболочкой. Компьютер:
/// круглые кнопки в ряд; телефон: столбец широких кнопок, как меню кнопки
/// питания Android. «Выключить» — красным акцентом.
fn power() -> impl Widget {
    let phone = ShellCtx::get().is_phone();
    let item = move |glyph: &'static str, label: &'static str, action: Action, kind: &'static str| {
        let body: Box<dyn Widget> = if phone {
            Box::new(
                Row::new()
                    .gap(16.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().child(icon(glyph).class("power-icon")).class(&format!("power-circle {kind}")))
                    .child(Text::new(syngui::i18n::t(label)).class("power-label")),
            )
        } else {
            Box::new(
                Column::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().child(icon(glyph).class("power-icon")).class(&format!("power-circle {kind}")))
                    .child(Text::new(syngui::i18n::t(label)).max_lines(1).class("power-label")),
            )
        };
        InputArea::new(DecoratedBox::new().child(body).class(if phone { "power-tile power-row" } else { "power-tile" }))
            .pointer()
            .on_click(move |b, _, _| {
                if b == MouseButton::Left {
                    ShellCtx::get().close_popup();
                    crate::actions::run(action.clone());
                }
            })
    };
    let mut items = vec![
        (mi::LOCK, n_!("Блокировать"), Action::Shell("lock".into()), "power-normal"),
        (mi::LOGOUT, n_!("Выйти"), Action::Quit, "power-normal"),
        (mi::SLEEP, n_!("Сон"), Action::Suspend, "power-normal"),
        (mi::RESTART, n_!("Перезагрузка"), Action::Reboot, "power-accent"),
    ];
    // Двойная загрузка (synmobile): на всех устройствах и в любой раскладке — та же проверка, что у экрана входа
    if synshell_common::dualboot::android_boot_available() {
        items.push((mi::ANDROID, n_!("Перезагрузить в Android"), Action::RebootAndroid, "power-accent"));
    }
    items.push((mi::POWER, n_!("Выключить"), Action::PowerOff, "power-danger"));
    let user = std::env::var("USER").unwrap_or_default();
    let head = Column::new()
        .gap(4.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Text::new(t!("Завершение работы")).class("power-title"))
        .child(Text::new(match (phone, user.is_empty()) {
            (true, _) => user.clone(),
            (false, true) => t!("Esc — отмена"),
            (false, false) => t!("{user} · Esc — отмена", user = user),
        }).class("power-sub"));
    let mut col = Column::new().gap(if phone { 8.0 } else { 22.0 }).cross_axis_alignment(CrossAxisAlignment::Stretch).child(head);
    if phone {
        // Самое частое — внизу, под большим пальцем: «Выключить» первым сверху, как в Android.
        for (g, l, a, k) in items.into_iter().rev() {
            col = col.child(item(g, l, a, k));
        }
    } else {
        let mut row = Row::new().gap(14.0).main_axis_alignment(MainAxisAlignment::Center);
        for (g, l, a, k) in items {
            row = row.child(item(g, l, a, k));
        }
        col = col.child(row);
    }
    // Пакет «Игровой режим» (syngame-shell) необязательный: без него ссылки нет — композитор переключил бы в режим
    // без оболочки. С ним — в любой раскладке (телефон, планшет, компьютер), как и остальные пункты.
    if ShellCtx::get().config.get().gameshell.installed() {
        col = col.child(
            Row::new().main_axis_alignment(MainAxisAlignment::Center).child(
                InputArea::new(
                    DecoratedBox::new()
                        .child(
                            Row::new()
                                .gap(8.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .child(icon(crate::input_mode::GAMEPAD).class("power-link-icon"))
                                .child(Text::new(t!("Игровой режим")).class("power-link")),
                        )
                        .class("power-link-btn"),
                )
                .pointer()
                .on_click(|b, _, _| {
                    if b == MouseButton::Left {
                        ShellCtx::get().close_popup();
                        crate::actions::run(Action::FormFactor(synshell_common::action::FormFactorTarget::Game));
                    }
                }),
            ),
        );
    }
    col
}

fn window_menu(ctx: ShellCtx, id: u64) -> impl Widget {
    let w = ctx.windows.get_untracked().into_iter().find(|w| w.id == id).unwrap_or_default();
    let op = move |o: WindowOp| move || crate::actions::window_op(id, o);
    let mut col = Column::new()
        .gap(2.0).cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(Text::new(if w.title.is_empty() { w.app_id.clone() } else { w.title.clone() }).max_lines(1).class("popup-title"))
        .child(menu_item(mi::MINIMIZE, if w.minimized { t!("Восстановить") } else { t!("Свернуть") }, op(WindowOp::ToggleMinimize)))
        .child(menu_item(mi::MAXIMIZE, if w.maximized { t!("Восстановить размер") } else { t!("Развернуть") }, op(WindowOp::ToggleMaximize)))
        .child(menu_item(mi::FULLSCREEN, if w.fullscreen { t!("Выйти из полноэкранного") } else { t!("На весь экран") }, op(WindowOp::ToggleFullscreen)))
        .child(menu_item(mi::FLOAT, if w.floating { t!("Встроить в мозаику") } else { t!("Плавающее") }, op(WindowOp::ToggleFloating)))
        .child(menu_item(mi::ARROW_UP, if w.always_on_top { t!("✓ Поверх всех") } else { t!("Поверх всех") }, op(WindowOp::ToggleAlwaysOnTop)))
        .child(menu_item(mi::PUSH_PIN, if w.sticky { t!("✓ На всех столах") } else { t!("На всех столах") }, op(WindowOp::ToggleSticky)));
    let wss = ctx.workspaces.get_untracked();
    for ws in wss.iter().filter(|ws| ws.index != w.workspace) {
        let idx = ws.index;
        col = col.child(menu_item(mi::LAYERS, t!("На стол «{name}»", name = ws.name), move || {
            crate::actions::window_op(id, WindowOp::MoveToWorkspace(idx))
        }));
    }
    let _ = WorkspaceTarget::Next;
    col.child(DecoratedBox::new().class("menu-sep"))
        .child(menu_item(mi::CLOSE, if w.close_forced { t!("Закрыть принудительно") } else { t!("Закрыть") }, op(WindowOp::Close)))
        .child(menu_item(crate::desk::KILL, t!("Убить (SIGKILL)"), op(WindowOp::Kill)))
}
