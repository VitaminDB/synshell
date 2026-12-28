//! Панель «Фильтры»: всё, что меняет картинку ролика нейросетями, — карточками в порядке обработки
//! (сейчас — «Улучшение · DLSS 5»), сравнение с исходным кадром (черту можно тянуть по кадру) и
//! нагрузка: сколько из времени кадра ролика уходит на фильтры.

use syngui::prelude::*;
use syngui::buttons::Segment;
use syngui::widgets::*;
use syngui::containers::Positioned;

use crate::dlss::Status;
use crate::settings::Settings;
use crate::ui::{icons, St};

type W = Box<dyn Widget>;

/// Клавиша сравнения с исходным кадром.
pub const COMPARE_KEY: Key = Key::B;

/// Стили модели DLSS 5 (`set_style`).
fn styles() -> Vec<String> {
    vec![t!("Обычный").into(), t!("Естественный").into(), t!("Кино").into()]
}

/// Качество DLSS 5 — точность оптического потока (быстро, баланс, качество). Модель всегда в один
/// проход: второй вдвое дороже и картинку заметно не улучшает.
const QUALITY: [u32; 3] = [0, 1, 2];

fn quality_index(mvec: u32) -> usize {
    QUALITY.iter().position(|q| *q == mvec).unwrap_or(1)
}

/// Кнопка в шапке: светится, пока включён хоть один фильтр.
pub fn button(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let on = st.settings.with(|s| s.dlss || s.sr || s.rife);
        vec![Box::new(
            ToolButton::new(icons::TUNE)
                .tooltip(t!("Фильтры: DLSS 5 и нейросети"))
                .on_click(move || st.filters_open.set(true))
                .class(if on { "vp-btn flt-btn-on" } else { "vp-btn" }),
        )]
    }))
}

/// Изменить настройки плеера, касающиеся фильтров, и применить к открытому ролику.
fn set(st: St, f: impl FnOnce(&mut Settings)) {
    crate::player::update(st, f);
    crate::dlss::apply(st);
}

/// Сменилась сила DLSS 5: в фильтр сразу, без перестройки плеера.
fn set_live(st: St, f: impl FnOnce(&mut Settings)) {
    crate::player::update(st, f);
    crate::dlss::set_opts(st);
    redraw_paused(st);
}

/// На паузе кадр не меняется сам — показать его заново через фильтр.
fn redraw_paused(st: St) {
    let Some(p) = st.playing.get_untracked() else { return };
    let Ok(mut p) = p.player.lock() else { return };
    if p.is_paused() {
        let pos = p.position_sec();
        let _ = p.seek(pos);
    }
}

/// B — сравнение вкл/выкл.
pub fn on_key(st: St, key: Key, mods: Modifiers) -> bool {
    if key != COMPARE_KEY || mods.ctrl || mods.alt || mods.meta {
        return false;
    }
    if !st.settings.with_untracked(|s| s.any_filter()) {
        return false;
    }
    let on = !st.settings.with_untracked(|s| s.compare);
    crate::player::update(st, |s| s.compare = on);
    st.filters_rev.update(|r| *r += 1);
    true
}

pub fn panel(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        if !st.filters_open.get() {
            return vec![];
        }
        st.filters_rev.get();
        let close = move || st.filters_open.set(false);
        let body = Column::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(load_card(st))
            .child(compare_card(st))
            .child(dlss_card(st))
            .child(sr_card(st))
            .child(rife_card(st))
            .class("set-body");
        let panel = Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(t!("Фильтры")).class("set-title"))
                    .child(DecoratedBox::new().class("grow"))
                    .child(ToolButton::new(icons::CLOSE).tooltip(t!("Закрыть")).on_click(close).class("set-close"))
                    .class("set-head"),
            )
            .child(ScrollView::new().vertical().child(body).class("grow"))
            .class("set-panel flt-panel");
        // затемнение лёгкое: картинку с фильтрами видно, пока их настраиваешь
        vec![Box::new(
            Stack::new()
                .fit(StackFit::Expand)
                .child(GestureDetector::new().on_click(close).child(DecoratedBox::new().class("sub-scrim")))
                .child(
                    Row::new()
                        .main_axis_alignment(MainAxisAlignment::End)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .class(crate::chrome::panel_place(st))
                        .child(GestureDetector::new().on_click(|| {}).child(panel)),
                ),
        )]
    }))
}

fn card(icon: &'static str, title: &str, toggle: Option<W>, rows: Vec<W>) -> W {
    let mut head = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(Icon::new(icon).class("set-sec-icon"))
        .child(Text::new(title).class("set-sec-title grow"));
    if let Some(t) = toggle {
        head = head.child(t);
    }
    let mut c = Column::new().gap(10.0).cross_axis_alignment(CrossAxisAlignment::Stretch).child(head);
    for r in rows {
        c = c.child(r);
    }
    Box::new(DecoratedBox::new().child(c).class("set-card"))
}

fn hint(text: &str) -> W {
    Box::new(Text::new(text).max_lines(5).class("set-hint"))
}

fn label(text: &str) -> W {
    Box::new(Text::new(text).class("set-row-title"))
}

fn ms(v: f32) -> String {
    syngui::i18n::decimal(&format!("{v:.1}"))
}

/// Нагрузка: время фильтров против времени кадра ролика.
fn load_card(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let (text, frac, warn) = match st.dlss.get() {
            Status::Off if st.sr.get() == crate::neural::Status::Off && st.rife.get() == crate::interp::Status::Off => (t!("Фильтры выключены — кадры идут как есть.").to_string(), None, false),
            Status::Off => (String::new(), None, false),
            Status::Starting => (t!("Готовлю модели…").to_string(), None, false),
            Status::Active { total_ms, budget_ms, cut, .. } if budget_ms > 0.0 => {
                let mut t = t!("Обработка кадра: {a} мс из {b} мс.", a = ms(total_ms), b = ms(budget_ms)).to_string();
                if let Some(n) = cut {
                    t.push(' ');
                    t.push_str(&t!("Чтобы успевать, DLSS 5 работает в 1 проход вместо {n}.", n = n));
                }
                (t, Some(total_ms / budget_ms), cut.is_some())
            }
            Status::Active { total_ms, .. } => (t!("Обработка кадра: {a} мс.", a = ms(total_ms)).to_string(), None, false),
            Status::Slow { total_ms, budget_ms } => (
                t!("Не успеваем: {a} мс при кадре {b} мс. Кадры идут как есть, повтор — после перемотки.", a = ms(total_ms), b = ms(budget_ms)).to_string(),
                Some(1.0),
                true,
            ),
            Status::Bypass(e) => (crate::dlss::reason(&e), None, true),
        };
        let (text, frac, warn) = match st.sr.get() {
            crate::neural::Status::Active { ms: sr_ms, budget_ms, .. } if budget_ms > 0.0 => {
                let dl = match st.dlss.get() {
                    Status::Active { total_ms, .. } => total_ms,
                    _ => 0.0,
                };
                let total = dl + sr_ms;
                let t = if dl > 0.0 {
                    t!("Обработка кадра: {a} мс из {b} мс (DLSS 5 — {d}, увеличение — {s}).", a = ms(total), b = ms(budget_ms), d = ms(dl), s = ms(sr_ms)).to_string()
                } else {
                    t!("Обработка кадра: {a} мс из {b} мс.", a = ms(sr_ms), b = ms(budget_ms)).to_string()
                };
                (t, Some(total / budget_ms), warn || total > budget_ms * 0.9)
            }
            crate::neural::Status::Slow { ms: m, budget_ms, .. } if matches!(st.dlss.get(), Status::Off) => {
                (t!("Увеличение не успевает: {a} мс при кадре {b} мс.", a = ms(m), b = ms(budget_ms)).to_string(), Some(1.0), true)
            }
            crate::neural::Status::Loading if matches!(st.dlss.get(), Status::Off) => (t!("Готовлю модели…").to_string(), None, false),
            // увеличение включено, но не работает: причина — здесь, наверху, а не только под списком моделей
            crate::neural::Status::NoVram if matches!(st.dlss.get(), Status::Off) => {
                (t!("Не хватает видеопамяти — её заняли другие программы. Закройте их или выберите модель полегче.").to_string(), None, true)
            }
            crate::neural::Status::Failed(e) if matches!(st.dlss.get(), Status::Off) => (e, None, true),
            _ => (text, frac, warn),
        };
        // плавность считается на исходный кадр отдельно (её время входит в тот же бюджет)
        let (text, frac, warn) = match st.rife.get() {
            crate::interp::Status::Active { ms: rm, budget_ms, fps } if budget_ms > 0.0 => {
                let used = frac.map(|f| f * budget_ms).unwrap_or(0.0) + rm;
                let line = t!("Плавность: {f} кадров/с, {a} мс на исходный кадр.", f = format!("{fps:.0}"), a = ms(rm)).to_string();
                let t = if text.is_empty() { line } else { format!("{text} {line}") };
                (t, Some(used / budget_ms), warn || used > budget_ms * 0.9)
            }
            crate::interp::Status::Slow { ms: rm, budget_ms } => {
                let line = t!("Плавность не успевает: {a} мс при кадре {b} мс.", a = ms(rm), b = ms(budget_ms)).to_string();
                (if text.is_empty() { line } else { format!("{text} {line}") }, Some(1.0), true)
            }
            _ => (text, frac, warn),
        };
        let mut rows: Vec<W> = Vec::new();
        if let Some(f) = frac {
            rows.push(Box::new(ProgressBar::new().value(f.clamp(0.0, 1.0)).class(if warn { "flt-load flt-load-warn" } else { "flt-load" })));
        }
        if !text.is_empty() {
            rows.push(Box::new(Text::new(text).max_lines(4).class(if warn { "set-hint flt-warn" } else { "set-hint" })));
        }
        vec![card(icons::SPEED, &t!("Нагрузка"), None, rows)]
    }))
}

fn dlss_card(st: St) -> W {
    let s = st.settings.get_untracked();
    let toggle = Toggle::with_state(s.dlss).on_change(move |on| {
        set(st, |s| s.dlss = on);
        st.filters_rev.update(|r| *r += 1);
    });
    let mut rows: Vec<W> = vec![hint(&t!("Нейрорендеринг NVIDIA (RTX 50): свет, тон и детали каждого кадра. Обучен на играх — для фильмов лучше стиль «Естественный»."))];
    if s.dlss {
        let style = crate::dlss::profile_value("set_style").map(|v| v as usize).unwrap_or(1).min(2);
        rows.push(label(&t!("Стиль")));
        rows.push(Box::new(SegmentedButton::new(styles()).selected(style).on_change(move |i| {
            crate::dlss::set_profile(&[("set_style", i.min(2).to_string())], true);
            redraw_paused(st);
        })));

        let q = quality_index(crate::dlss::profile_value("set_motion_quality").unwrap_or(1.0) as u32);
        rows.push(label(&t!("Качество")));
        rows.push(Box::new(
            SegmentedButton::new(vec![Segment::new(t!("Быстро")), Segment::new(t!("Баланс")), Segment::new(t!("Максимум"))])
                .selected(q)
                .on_change(move |i| {
                    let mvec = QUALITY[i.min(2)];
                    crate::dlss::set_profile(&[("set_motion_quality", mvec.to_string())], true);
                    redraw_paused(st);
                }),
        ));
        rows.push(hint(&t!("Точность оценки движения: быстро, баланс или максимум. Проходы модели и пресеты — в окне DLSS 5; не успевает — плеер сам временно снижает проходы до одного.")));

        // DLSS Super Resolution: выкл или режим (значение NGX — индекс сегмента минус один)
        let sr_on = crate::dlss::profile_value("set_sr_enabled").unwrap_or(0.0) != 0.0;
        let sr_q = crate::dlss::profile_value("set_sr_quality").map(|v| v as usize).unwrap_or(1).min(4);
        rows.push(label(&t!("Увеличение")));
        rows.push(Box::new(
            SegmentedButton::new(vec![
                Segment::new(t!("Нет")),
                Segment::new(t!("DLAA")),
                Segment::new(t!("×1,5")),
                Segment::new(t!("×1,7")),
                Segment::new(t!("×2")),
                Segment::new(t!("×3")),
            ])
            .selected(if sr_on { sr_q + 1 } else { 0 })
            .on_change(move |i| {
                let pairs: Vec<(&str, String)> = if i == 0 {
                    vec![("set_sr_enabled", "0".into())]
                } else {
                    vec![("set_sr_enabled", "1".into()), ("set_sr_quality", (i - 1).min(4).to_string())]
                };
                crate::dlss::set_profile(&pairs, false);
                redraw_paused(st);
            }),
        ));
        rows.push(hint(&t!("DLSS Super Resolution: модель NVIDIA увеличивает кадр ролика (DLAA — только сглаживает). Нужен nvngx_dlss.dll — «Подключить» в окне DLSS 5. С «Чёткостью» не совмещайте: увеличение сложится.")));

        let strength = use_signal(s.dlss_strength.min(100));
        rows.push(Box::new(
            Row::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Text::new(t!("Сила")).class("set-row-title grow"))
                .child(Reactive::new(move || -> Vec<W> { vec![Box::new(Text::new(format!("{} %", strength.get())).class("sub-value"))] })),
        ));
        rows.push(Box::new(
            Slider::new()
                .range(0.0, 100.0)
                .step(5.0)
                .value(s.dlss_strength.min(100) as f32)
                .on_change(move |v| {
                    let v = v.round().clamp(0.0, 100.0) as u32;
                    strength.set(v);
                    set_live(st, |s| s.dlss_strength = v);
                })
                .class("sub-slider"),
        ));
        rows.push(Box::new(Reactive::new(move || -> Vec<W> {
            let text = match st.dlss.get() {
                Status::Active { total_ms, helper_ms, size, fps, .. } => t!(
                    "Работает: {w}×{h}, {ms} мс на кадр (модель и оптический поток — {hms} мс), {fps} кадр/с.",
                    w = size.0,
                    h = size.1,
                    ms = ms(total_ms),
                    hms = ms(helper_ms),
                    fps = format!("{fps:.0}")
                )
                .to_string(),
                Status::Starting => t!("Помощник DLSS 5 готовит модель…").to_string(),
                _ => return vec![],
            };
            vec![Box::new(Text::new(text).max_lines(4).class("set-hint set-dlss-state"))]
        })));
        rows.push(Box::new(Row::new().child(
            Button::new(t!("Тонкая настройка…"))
                .icon(icons::OPEN_IN_NEW)
                .on_click(|| {
                    if let Err(e) = std::process::Command::new("syn-dlss").spawn() {
                        tracing::warn!("syn-dlss: {e}");
                    }
                })
                .class("set-dlss-open"),
        )));
        rows.push(hint(&t!("У видео свой профиль DLSS 5: что меняете здесь и в окне DLSS 5, пока идёт ролик, не трогает настройки игр.")));
    }
    card(icons::DLSS, &t!("Улучшение · DLSS 5"), Some(Box::new(toggle)), rows)
}

/// «Чёткость»: увеличение разрешения нейросетью synaptix (модели в папке vfx библиотеки).
fn sr_card(st: St) -> W {
    use crate::neural::Status as Sr;
    let s = st.settings.get_untracked();
    let toggle = Toggle::with_state(s.sr).on_change(move |on| {
        crate::player::update(st, |s| s.sr = on);
        crate::neural::apply(st);
        st.filters_rev.update(|r| *r += 1);
    });
    let mut rows: Vec<W> = vec![hint(&t!("Нейросеть дорисовывает детали маленьким роликам: 480p становится чётким на большом экране. Свои ядра synaptix на видеокарте NVIDIA."))];
    if s.sr {
        let list = crate::neural::models();
        if list.is_empty() {
            rows.push(hint(&t!("Модели не установлены: положите файлы .syn в папку vfx библиотеки нейросетей.")));
        } else {
            let h = st.info.get_untracked().map(|i| i.height).unwrap_or(0);
            let auto = s.sr_model.is_empty() || !list.iter().any(|m| m.id == s.sr_model);
            let cur = crate::neural::pick(&s.sr_model, h, s.sr_anime).map(|m| m.id).unwrap_or_default();
            rows.push(label(&t!("Модель")));
            let auto_sub = match crate::neural::pick("", h, s.sr_anime) {
                Some(m) if h > 0 => t!("Под размер ролика: сейчас {m}", m = m.title()).to_string(),
                _ => t!("Под размер ролика: до 540p — ×4, до 1080p — ×2").to_string(),
            };
            let mut entries: Vec<(String, String, String, bool)> = vec![(String::new(), t!("Авто").to_string(), auto_sub, auto)];
            for m in &list {
                entries.push((m.id.clone(), m.title(), model_hint(m), !auto && m.id == cur));
            }
            for (id, title, sub, active) in entries {
                rows.push(Box::new(
                    GestureDetector::new()
                        .on_click(move || {
                            let id = id.clone();
                            crate::player::update(st, |s| s.sr_model = id);
                            crate::neural::apply(st);
                            st.filters_rev.update(|r| *r += 1);
                        })
                        .cursor(syngui::CursorIcon::Pointer)
                        .child(
                            DecoratedBox::new()
                                .child(
                                    Row::new()
                                        .gap(12.0)
                                        .cross_axis_alignment(CrossAxisAlignment::Center)
                                        .child(Icon::new(if active { icons::RADIO_ON } else { icons::RADIO_OFF }).class("track-radio"))
                                        .child(Column::new().gap(2.0).child(Text::new(title).class("set-row-title")).child(Text::new(sub).max_lines(2).class("set-hint")).class("grow")),
                                )
                                .class(if active { "track-row track-row-active" } else { "track-row" }),
                        ),
                ));
            }
        }
        if !list.is_empty() {
            rows.push(Box::new(
                Row::new()
                    .gap(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        Column::new()
                            .gap(2.0)
                            .child(Text::new(t!("Аниме")).class("set-row-title"))
                            .child(Text::new(t!("«Авто» берёт модели для рисованной анимации: чёткие линии, ровные заливки")).max_lines(3).class("set-hint"))
                            .class("grow"),
                    )
                    .child(Toggle::with_state(s.sr_anime).on_change(move |on| {
                        crate::player::update(st, |s| s.sr_anime = on);
                        crate::neural::apply(st);
                        st.filters_rev.update(|r| *r += 1);
                    })),
            ));
        }
        rows.push(Box::new(Reactive::new(move || -> Vec<W> {
            let (text, warn) = match st.sr.get() {
                Sr::Off => return vec![],
                Sr::Loading => (t!("Готовлю модель…").to_string(), false),
                Sr::Active { ms: m, from, to, .. } => (t!("Работает: {a}×{b} → {c}×{d}, {ms} мс на кадр.", a = from.0, b = from.1, c = to.0, d = to.1, ms = ms(m)).to_string(), false),
                Sr::Slow { ms: m, budget_ms, fps } => (t!("Не успевает: {a} мс при кадре {b} мс — показываю {f} кадр/с. Для плавности выберите модель полегче.", a = ms(m), b = ms(budget_ms), f = ms(fps)).to_string(), true),
                Sr::NoVram => {
                    let held = crate::vram::synaptixd_bytes();
                    let text = match held {
                        Some(b) => t!("Не хватает видеопамяти: нейросети synaptixd держат {gb} ГБ. Освободить? Они загрузятся снова, когда понадобятся.", gb = crate::vram::gib_text(b)).to_string(),
                        None => t!("Не хватает видеопамяти — её заняли другие программы. Закройте их или выберите модель полегче.").to_string(),
                    };
                    let mut out: Vec<W> = vec![Box::new(Text::new(text).max_lines(5).class("set-hint flt-warn"))];
                    if held.is_some() {
                        out.push(Box::new(Row::new().child(Button::new(t!("Освободить видеопамять")).icon(icons::MEMORY).on_click(move || {
                            st.sr.set(Sr::Loading);
                            crate::vram::free_for_filters(move |r| match r {
                                Ok(()) => crate::neural::retry(st),
                                Err(e) => st.sr.set(Sr::Failed(t!("synaptixd не выгрузил модели: {e}", e = e).into())),
                            });
                        }))));
                    }
                    return out;
                }
                Sr::Failed(e) => (e, true),
            };
            vec![Box::new(Text::new(text).max_lines(4).class(if warn { "set-hint flt-warn" } else { "set-hint set-dlss-state" }))]
        })));
    }
    card(icons::SR, &t!("Чёткость · увеличение"), Some(Box::new(toggle)), rows)
}

/// Подпись модели: для чего и насколько тяжёлая.
fn model_hint(m: &crate::neural::Model) -> String {
    match (m.arch.as_str(), m.rank) {
        ("nanovsr", 0) => t!("Видео, самая лёгкая: для слабых карт").into(),
        ("nanovsr", 1) => t!("Видео, баланс скорости и качества").into(),
        ("nanovsr", 2) => t!("Видео, качественнее, нужна мощная карта").into(),
        ("nanovsr", _) => t!("Видео, максимум качества, только для маленьких роликов").into(),
        ("span", 0) => t!("Живое видео до 1080p: убирает артефакты сжатия H.264/H.265, зерно сохраняет (jcj83429, Apache-2.0)").into(),
        ("span", _) => t!("Фото и сжатие JPEG, мягче (Phhofm, CC BY 4.0)").into(),
        ("realplksr", 0) => t!("Реальные съёмки, максимум деталей. Очень тяжёлая: в реальном времени — только маленькие ролики на мощной карте (Phhofm, Apache-2.0)").into(),
        ("realplksr", _) => t!("Оцифровки VHS и старые записи. Очень тяжёлая (starinspace, CC BY-SA 4.0)").into(),
        ("compact", 0) => t!("Аниме, самая лёгкая — 1080p в реальном времени (AnimeJaNai, CC BY-NC-SA 4.0)").into(),
        ("compact", 1) => t!("Аниме, баланс скорости и чёткости (AnimeJaNai, CC BY-NC-SA 4.0)").into(),
        ("compact", 2) => t!("Аниме, максимум чёткости, нужна мощная карта (AnimeJaNai, CC BY-NC-SA 4.0)").into(),
        ("compact", _) => t!("Аниме до 540p, ×4 (Real-ESRGAN, BSD-3)").into(),
        _ => String::new(),
    }
}

/// «Плавность»: промежуточные кадры RIFE.
fn rife_card(st: St) -> W {
    use crate::interp::Status as Rf;
    let s = st.settings.get_untracked();
    let toggle = Toggle::with_state(s.rife).on_change(move |on| {
        // RIFE и «плавность» без нейросетей — одна ступень цепочки: включили одно — другое выключается
        crate::player::update(st, |s| {
            s.rife = on;
            if on {
                s.smooth = false;
            }
        });
        crate::smooth::apply(st);
        crate::interp::apply(st);
        st.filters_rev.update(|r| *r += 1);
    });
    let mut rows: Vec<W> = vec![hint(&t!("Нейросеть RIFE дорисовывает кадры между соседними: 24 кадра в секунду становятся 48 или 60, движение — плавным. На склейках сцен кадры не дорисовываются."))];
    if s.rife {
        let list = crate::interp::models();
        if list.is_empty() {
            rows.push(hint(&t!("Модели RIFE не установлены: положите rife-*.syn в папку vfx библиотеки нейросетей.")));
        } else {
            rows.push(label(&t!("Частота")));
            let modes = vec![t!("Вдвое").to_string(), t!("60 кадров/с").to_string()];
            let cur = crate::interp::MODES.iter().position(|(k, _)| *k == s.rife_mode).unwrap_or(0);
            rows.push(Box::new(SegmentedButton::new(modes).selected(cur).on_change(move |i| {
                let m = crate::interp::MODES[i.min(1)].0.to_string();
                crate::player::update(st, |s| s.rife_mode = m);
                crate::interp::apply(st);
            })));
            let cur_id = crate::interp::pick(&s.rife_model).map(|m| m.id).unwrap_or_default();
            if list.len() > 1 {
                rows.push(label(&t!("Модель")));
                let titles: Vec<String> = list.iter().map(|m| m.title()).collect();
                let ids: Vec<String> = list.iter().map(|m| m.id.clone()).collect();
                let sel = ids.iter().position(|i| *i == cur_id).unwrap_or(0);
                rows.push(Box::new(SegmentedButton::new(titles).selected(sel).on_change(move |i| {
                    let id = ids[i.min(ids.len() - 1)].clone();
                    crate::player::update(st, |s| s.rife_model = id);
                    crate::interp::apply(st);
                })));
                rows.push(hint(&t!("4.25 — основная; lite — быстрее, для 4K и слабых карт; 4.26 — новее, чуть иначе на быстром движении (hzwer, MIT).")));
            }
        }
        rows.push(Box::new(Reactive::new(move || -> Vec<W> {
            let (text, warn) = match st.rife.get() {
                Rf::Off => return vec![],
                Rf::Loading => (t!("Готовлю модель…").to_string(), false),
                Rf::Active { ms: m, budget_ms, fps } => (t!("Работает: {f} кадров/с на выходе, {a} мс из {b} мс на исходный кадр.", f = format!("{fps:.0}"), a = ms(m), b = ms(budget_ms)).to_string(), false),
                Rf::Slow { ms: m, budget_ms } => (t!("Не успевает: {a} мс при кадре {b} мс — кадры как есть до перемотки. Попробуйте lite или выключите увеличение.", a = ms(m), b = ms(budget_ms)).to_string(), true),
                Rf::NoVram => (t!("Не хватает видеопамяти — освободите её в карточке «Чёткость» или закройте программы на видеокарте.").to_string(), true),
                Rf::Failed(e) => (e, true),
            };
            vec![Box::new(Text::new(text).max_lines(4).class(if warn { "set-hint flt-warn" } else { "set-hint set-dlss-state" }))]
        })));
    }
    card(icons::SMOOTH, &t!("Плавность · RIFE"), Some(Box::new(toggle)), rows)
}

/// «До/после»: сравнение исходного кадра с результатом всех включённых фильтров.
fn compare_card(st: St) -> W {
    let s = st.settings.get_untracked();
    if !s.any_filter() {
        return Box::new(Row::new());
    }
    let toggle = Toggle::with_state(s.compare).on_change(move |on| {
        crate::player::update(st, |s| s.compare = on);
        st.filters_rev.update(|r| *r += 1);
    });
    let mut rows = vec![hint(&t!("Слева от черты — исходный кадр, справа — с фильтрами. Черту можно тянуть прямо по кадру. Клавиша B."))];
    if s.compare {
        rows.push(Box::new(
            Slider::new()
                .range(0.0, 100.0)
                .step(1.0)
                .value(s.split * 100.0)
                .on_change(move |v| {
                    let v = (v / 100.0).clamp(0.0, 1.0);
                    st.split.set(v);
                    crate::player::update(st, |s| s.split = v);
                })
                .class("sub-slider"),
        ));
    }
    card(icons::COMPARE, &t!("Сравнение до/после"), Some(Box::new(toggle)), rows)
}

/// Место черты для показа (`VideoView::compare`); `None` — сравнение выключено или сравнивать нечего.
pub fn compare_at(st: St) -> Option<f32> {
    st.settings.with_untracked(|s| s.compare && s.any_filter()).then(|| st.split.get_untracked())
}

// ─── черта сравнения поверх кадра ───────────────────────────────────────────

/// Ширина ручки черты (область захвата), px.
const HANDLE: f32 = 36.0;
/// Подписи «До» и «После»: ширина пары (две `.flt-tag-side` и просвет), просвет под черту, высота и место по высоте окна (ниже шапки).
const TAGS: f32 = 260.0;
const TAGS_GAP: f32 = 20.0;
const TAG_H: f32 = 28.0;
const TAGS_Y: f32 = 0.2;

/// Прямоугольник кадра `fw×fh` в окне `vw×vh` (вписан или заполняет): x, ширина.
fn frame_x(vw: f32, vh: f32, fw: f32, fh: f32, fill: bool) -> (f32, f32) {
    if fw <= 0.0 || fh <= 0.0 || vw <= 0.0 || vh <= 0.0 {
        return (0.0, vw);
    }
    let k = if fill { (vw / fw).max(vh / fh) } else { (vw / fw).min(vh / fh) };
    let w = fw * k;
    ((vw - w) / 2.0, w)
}

/// Ручка черты сравнения: узкая полоса во всю высоту там, где черта на кадре; тянется мышью и
/// пальцем. По бокам — подписи «До» и «После». Саму черту рисует показ кадра.
pub fn compare_handle(st: St) -> W {
    Box::new(Reactive::new(move || -> Vec<W> {
        let (on, fill) = st.settings.with(|s| (s.compare && s.any_filter(), s.fill));
        if !on {
            return vec![];
        }
        let (Some(info), Some(playing)) = (st.info.get(), st.playing.get()) else { return vec![] };
        let turned = playing.player.lock().is_ok_and(|p| p.meta().rotation % 180 == 90);
        let (fw, fh) = if turned { (info.height, info.width) } else { (info.width, info.height) };
        let vp = viewport_size().get();
        let (x0, w) = frame_x(vp.width, vp.height, fw as f32, fh as f32, fill);
        let split = st.split.get_untracked();
        let grip_at = move |v: f32| Point::new(x0 + v * w - HANDLE / 2.0, 0.0);
        let tags_at = move |v: f32| Point::new(x0 + v * w - TAGS / 2.0, (vp.height * TAGS_Y).round());
        let offset = use_signal(grip_at(split));
        let tags_offset = use_signal(tags_at(split));
        let start = use_signal(split);
        let grip = GestureDetector::new()
            .cursor(syngui::CursorIcon::ColResize)
            .on_pan_start(move |_| start.set(st.split.get_untracked()))
            .on_pan_update(move |p| {
                if w <= 0.0 {
                    return;
                }
                let v = (start.get_untracked() + p.total.x / w).clamp(0.0, 1.0);
                st.split.set(v);
                offset.set(grip_at(v));
                tags_offset.set(tags_at(v));
                // в настройки — по отпусканию (их смена перестроила бы ручку посреди жеста)
            })
            .on_pan_end(move |_| {
                let v = st.split.get_untracked();
                crate::player::update(st, |s| s.split = v);
            })
            .child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(
                        DecoratedBox::new()
                            .child(
                                Row::new()
                                    .main_axis_alignment(MainAxisAlignment::Center)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(icons::COMPARE).class("flt-grip-icon"))
                                    .class("flt-grip-in"),
                            )
                            .class("flt-grip"),
                    )
                    .class("flt-grip-area"),
            );
        let tag = |text: &str, side| Row::new().main_axis_alignment(side).child(DecoratedBox::new().child(Text::new(text).max_lines(1)).class("flt-tag")).class("flt-tag-side");
        let tags = Row::new()
            .gap(TAGS_GAP)
            .child(tag(&t!("До"), MainAxisAlignment::End))
            .child(tag(&t!("После"), MainAxisAlignment::Start));
        vec![Box::new(
            Stack::new()
                .fit(StackFit::Expand)
                .child(Positioned::new(tags).offset_signal(tags_offset).dimensions(TAGS, TAG_H))
                .child(Positioned::new(grip).offset_signal(offset).dimensions(HANDLE, vp.height)),
        )]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rect() {
        // 16:9 в окне 4:3 — по ширине
        assert_eq!(frame_x(1200.0, 900.0, 1920.0, 1080.0, false), (0.0, 1200.0));
        // 4:3 в окне 16:9 — поля по бокам
        let (x, w) = frame_x(1600.0, 900.0, 1440.0, 1080.0, false);
        assert_eq!((x, w), (200.0, 1200.0));
        // заполнить — шире окна
        let (x, w) = frame_x(1600.0, 900.0, 1440.0, 1080.0, true);
        assert!(x < 0.0 && w > 1600.0);
    }

    #[test]
    fn quality_nearest() {
        assert_eq!(quality_index(2), 2);
        assert_eq!(quality_index(1), 1);
        assert_eq!(quality_index(0), 0);
        assert_eq!(quality_index(7), 1);
    }
}
