//! Пресеты: строка выбора (встроенные и свои, «изменён» — вернуть или сохранить), окно со списком
//! (применить, переименовать, удалить) и диалоги названия.

use syngui::prelude::*;

use super::controls as c;
use super::{boxed, icon_button, W};
use crate::config::{Group, Preset, BUILTINS};
use crate::icons;
use crate::state::{Dialog, St};

pub fn group_name(g: Group) -> String {
    match g {
        Group::Own => t!("Встроенные"),
        Group::VanThieu => t!("van-thieu · профили игр (RTX 5090)"),
        Group::Community => t!("Сообщество"),
    }
}

fn group_icon(g: Group) -> &'static str {
    match g {
        Group::Own => icons::BRAND,
        Group::VanThieu => icons::GAME,
        Group::Community => icons::PEOPLE,
    }
}

pub fn builtin_name(id: &str) -> String {
    match id {
        "standard" => t!("Стандартный"),
        "natural" => t!("Естественный"),
        "cinematic" => t!("Кинематографичный"),
        "soft" => t!("Мягкий"),
        "two-pass" => t!("Два прохода"),
        "vt-natural" => t!("Естественный 310.9"),
        "vt-marvel" => t!("Кино ×3 · Marvel Rivals"),
        "vt-archeage" => t!("Кино ×3, 150% · ArcheAge"),
        "vt-aion" => t!("Кино ×3, 150% · Aion 2"),
        "c-cinema-1" => t!("Кино, один проход"),
        "c-cinema-2" => t!("Кино ×2 вполсилы"),
        "c-enhancer" => t!("Visual Enhancer"),
        "c-restrained" => t!("Сдержанный (ReShade)"),
        _ => id.to_string(),
    }
}

pub fn builtin_hint(id: &str) -> String {
    match id {
        "standard" => t!("Значения по умолчанию: один проход, обычный стиль"),
        "natural" => t!("Бережнее к лицам и коже — и для видео"),
        "cinematic" => t!("С плёночным тоном"),
        "soft" => t!("Слабее правка модели и локальная структура"),
        "two-pass" => t!("Второй проход вполсилы доводит детали; время модели вдвое больше"),
        "vt-natural" => t!("Проверенный van-thieu: исходная модель, один проход, сила 0,5, структура 1,4, тон 1,2, без автомаски"),
        "vt-marvel" => t!("Профиль игры van-thieu (RTX 5090): «Кинематографичный», 3 прохода, сила 0,4, структура 1,8, резкость 1 — втрое дороже"),
        "vt-archeage" => t!("Профиль игры van-thieu (RTX 5090): как Marvel Rivals, но модель в 150% разрешения — очень тяжёлый"),
        "vt-aion" => t!("Профиль игры van-thieu (RTX 5090): как ArcheAge, цвет модели сильнее (1,5)"),
        "c-cinema-1" => t!("Из обсуждений: «Кинематографичный», один проход, остальное по умолчанию"),
        "c-cinema-2" => t!("Из обсуждений: «Кинематографичный», два прохода, сила, структура и тон по 0,6"),
        "c-enhancer" => t!("Экспорт Visual Enhancer: сила 1,05, тон 0,85, структура 0,9, без автомаски"),
        "c-restrained" => t!("Руководство ReShade «не перебарщивать»: сила 0,3, структура 0,2, тон 0,5"),
        _ => String::new(),
    }
}

/// Строка «Пресет»: список, признак правок и действия.
pub fn row(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        syngui::i18n::subscribe();
        let list = st.profiles.get();
        let cur = st.preset.get();
        let modified = st.modified.get();
        let mut dd = Dropdown::new().width(230.0).max_height(400.0).placeholder(t!("Свои настройки"));
        for b in BUILTINS {
            dd = dd.item(DropdownItem::new(Preset::Builtin(b.id).key(), builtin_name(b.id)).icon(group_icon(b.group)));
        }
        for n in &list {
            dd = dd.item(DropdownItem::new(Preset::User(n.clone()).key(), n.clone()).icon(icons::BOOKMARK));
        }
        let dd = dd.selected(cur.key()).on_change(move |v: &str| st.apply_preset(Preset::parse(v)));
        let mut tools = Row::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center).child(dd);
        if modified {
            tools = tools.child(icon_button(icons::UNDO, t!("Отменить правки — как в пресете"), "tb-btn", move || st.revert_preset()));
            if let Preset::User(n) = &cur {
                tools = tools.child(icon_button(icons::SAVE, t!("Сохранить правки в «{n}»", n = n), "tb-btn", move || st.overwrite_preset()));
            }
        }
        tools = tools
            .child(icon_button(icons::BOOKMARK_ADD, t!("Сохранить как новый пресет…"), "tb-btn", move || st.dialog.set(Dialog::SavePreset)))
            .child(icon_button(icons::LIST, t!("Все пресеты…"), "tb-btn", move || st.dialog.set(Dialog::Presets)));
        let hint = match (&cur, modified) {
            (Preset::None, _) => t!("Настройки не из пресета — сохраните их, чтобы вернуться к ним потом"),
            (_, true) => t!("Изменён: правки ещё не сохранены в пресет"),
            (Preset::Builtin(id), false) => builtin_hint(id),
            (Preset::User(_), false) => t!("Свой пресет"),
        };
        let label = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(Text::new(t!("Пресет")).class("row-label"));
        let label = if modified { label.child(DecoratedBox::new().class("chip warn").child(Text::new(t!("изменён")).class("chip-text"))) } else { label };
        let left = Column::new().gap(2.0).class("row-text").child(label).child(Text::new(hint).max_lines(3).class("row-hint"));
        vec![boxed(Row::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).class("setting-row").child(left).child(tools))]
    }))
}

/// Карточка «Пресет» для «Главного» — первой, без заголовка группы.
pub fn group(st: St) -> W {
    c::card(vec![row(st)])
}

/// Окно со всеми пресетами.
pub fn manager(st: St) -> W {
    let list = Reactive::new(move || -> Vec<W> {
        syngui::i18n::subscribe();
        let users = st.profiles.get();
        let cur = st.preset.get();
        let modified = st.modified.get();
        // свои — первыми: ими управляют (переименовать, удалить), встроенные только применяют
        let mut col = Column::new().gap(14.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
        col = col.child(Text::new(t!("Свои")).class("group-title"));
        if users.is_empty() {
            col = col.child(c::card(vec![boxed(DecoratedBox::new().class("setting-row").child(Text::new(t!("Своих пресетов пока нет. Настройте картинку и проходы, затем «Сохранить текущие…»")).max_lines(3).class("row-hint")))]));
        } else {
            let own: Vec<W> = users.iter().map(|n| item(st, Preset::User(n.clone()), n.clone(), String::new(), &cur, modified)).collect();
            col = col.child(c::card(own));
        }
        for g in [Group::Own, Group::VanThieu, Group::Community] {
            let list: Vec<W> = BUILTINS.iter().filter(|b| b.group == g).map(|b| item(st, Preset::Builtin(b.id), builtin_name(b.id), builtin_hint(b.id), &cur, modified)).collect();
            col = col.child(Text::new(group_name(g)).class("group-title")).child(c::card(list));
        }
        vec![boxed(ScrollView::new().vertical().class("preset-scroll").child(col))]
    });
    let dir = crate::paths::profiles_dir().display().to_string();
    let dir = match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && dir.starts_with(&h) => format!("~{}", &dir[h.len()..]),
        _ => dir,
    };
    boxed(
        Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(t!("Пресеты")).class("card-title"))
            .child(Text::new(t!("Готовые не меняются: наши, профили игр форка van-thieu и значения из обсуждений сообщества — подбирайте на глаз. Свои — наборы настроек в {p}; включение, клавиша и сравнение в них не входят.", p = dir)).max_lines(4).class("hint"))
            .child(list)
            .child(
                Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Button::new(t!("Сохранить текущие…")).icon(icons::BOOKMARK_ADD).class("btn").on_click(move || st.dialog.set(Dialog::SavePreset)))
                    .child(icon_button(icons::FOLDER, t!("Открыть каталог"), "tb-btn", move || crate::state::open_path(&crate::paths::profiles_dir())))
                    .child(DecoratedBox::new().class("grow"))
                    .child(Button::new(t!("Закрыть")).class("btn primary").on_click(move || st.dialog.set(Dialog::None))),
            ),
    )
}

fn item(st: St, p: Preset, title: String, hint: String, cur: &Preset, modified: bool) -> W {
    let on = *cur == p;
    let own = matches!(p, Preset::User(_));
    let mut left = Column::new().gap(2.0).class("row-text").child(
        Row::new()
            .gap(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(super::icon(if own { icons::BOOKMARK } else { icons::LOCK }).class("ic small-ic"))
            .child(Text::new(title).max_lines(1).elide(Elide::End).class(if on { "row-label strong" } else { "row-label" })),
    );
    if !hint.is_empty() {
        left = left.child(Text::new(hint).max_lines(2).class("row-hint"));
    }
    let mut tools = Row::new().gap(2.0).cross_axis_alignment(CrossAxisAlignment::Center);
    tools = if on {
        let mut r = Row::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Center).child(super::icon(icons::CHECK).class("ic ok-ic")).child(Text::new(if modified { t!("Выбран, изменён") } else { t!("Выбран") }).class("hint"));
        if modified {
            r = r.child(icon_button(icons::UNDO, t!("Отменить правки — как в пресете"), "tb-btn", move || st.revert_preset()));
        }
        tools.child(r)
    } else {
        let p2 = p.clone();
        tools.child(Button::new(t!("Применить")).class("btn ghost").on_click(move || st.apply_preset(p2.clone())))
    };
    if let Preset::User(n) = p {
        let n2 = n.clone();
        tools = tools
            .child(icon_button(icons::EDIT, t!("Переименовать"), "tb-btn", move || st.dialog.set(Dialog::RenamePreset(n.clone()))))
            .child(icon_button(icons::DELETE, t!("Удалить"), "tb-btn", move || st.dialog.set(Dialog::DeletePreset(n2.clone()))));
    }
    boxed(Row::new().gap(12.0).cross_axis_alignment(CrossAxisAlignment::Center).class("setting-row").child(left).child(tools))
}

/// Диалог названия: сохранить новый или переименовать `old`.
pub fn name_dialog(st: St, old: Option<String>) -> W {
    let start = old.clone().unwrap_or_else(|| match st.preset.get_untracked() {
        Preset::User(n) => n,
        _ => String::new(),
    });
    let name = use_signal(start.clone());
    let old2 = old.clone();
    let submit = move |t: &str| match &old2 {
        Some(o) => st.rename_preset(o, t),
        None => st.save_preset(t),
    };
    let submit2 = submit.clone();
    let back_to_list = old.is_some();
    let back = move || st.dialog.set(if back_to_list { Dialog::Presets } else { Dialog::None });
    let renaming = st.dialog.get_untracked() != Dialog::SavePreset;
    let users = st.profiles.get_untracked();
    let warn = Reactive::new(move || -> Vec<W> {
        let n = name.get();
        let n = n.trim();
        if !renaming && !n.is_empty() && users.iter().any(|u| u == n) {
            return vec![boxed(Text::new(t!("Пресет «{n}» уже есть — он будет перезаписан", n = n)).max_lines(2).class("hint warn-text"))];
        }
        vec![]
    });
    boxed(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(if renaming { t!("Переименовать пресет") } else { t!("Сохранить как пресет") }).class("card-title"))
            .child(
                TextField::new()
                    .text(start)
                    .placeholder(t!("Название"))
                    .autofocus(true)
                    .on_change(move |t| name.set(t.to_string()))
                    .on_submit(move |t| submit(t))
                    .on_escape(back)
                    .class("field"),
            )
            .child(warn)
            .child(
                Row::new()
                    .gap(8.0)
                    .main_axis_alignment(MainAxisAlignment::End)
                    .child(Button::new(t!("Отмена")).class("btn flat").on_click(back))
                    .child(Button::new(if renaming { t!("Переименовать") } else { t!("Сохранить") }).class("btn primary").on_click(move || submit2(&name.get_untracked()))),
            ),
    )
}

pub fn delete_dialog(st: St, n: String) -> W {
    let n2 = n.clone();
    boxed(
        Column::new()
            .gap(14.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(t!("Удалить пресет «{n}»?", n = n)).class("card-title"))
            .child(Text::new(t!("Файл пресета удалится; нынешние настройки останутся как есть.")).max_lines(3).class("hint"))
            .child(
                Row::new()
                    .gap(8.0)
                    .main_axis_alignment(MainAxisAlignment::End)
                    .child(Button::new(t!("Отмена")).class("btn flat").on_click(move || st.dialog.set(Dialog::Presets)))
                    .child(Button::new(t!("Удалить")).icon(icons::DELETE).class("btn danger").on_click(move || st.delete_preset(&n2))),
            ),
    )
}
