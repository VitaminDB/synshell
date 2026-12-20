use syn_courier::Config;
use syngui::prelude::*;

use crate::pages::courier::{change, Sigs};
use crate::ui::*;

pub fn local_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let l = s.cfg.get().local;
        let models = s.local_models.get();
        let dd = {
            let mut dd = Dropdown::new().width(300.0);
            let def_label = match &models {
                Some(m) if !m.default_title.is_empty() => {
                    t!("По умолчанию ({m})", m = m.default_title.clone())
                }
                Some(_) => t!("По умолчанию (synaptixd)"),
                None => t!("Загружаю список моделей…"),
            };
            dd = dd.item(DropdownItem::new("", def_label));
            let mut has_sel = l.model.is_empty();
            if let Some(m) = &models {
                for (id, title) in &m.list {
                    if id == &l.model {
                        has_sel = true;
                    }
                    dd = dd.item(DropdownItem::new(id.clone(), title.clone()));
                }
            }
            if !has_sel {
                dd = dd.item(DropdownItem::new(l.model.clone(), l.model.clone()));
            }
            dd.selected(l.model.clone()).on_change(move |v: &str| {
                let v = v.to_string();
                change(s, |c| c.local.model = v);
            })
        };
        let cwd = use_signal(l.cwd.clone());
        let mut rows: Vec<W> = vec![row_inline(
            t!("Включить локального агента"),
            t!("Чаты синхронизированы с «Ассистентом» (synaptixd)"),
            Toggle::with_state(l.enabled).on_change(move |v| change(s, |c| c.local.enabled = v)),
        )];
        if l.enabled {
            rows.push(row(
                t!("Модель по умолчанию"),
                t!("Языковая модель synaptixd; можно менять отдельно для каждого чата из Telegram"),
                dd,
            ));
            rows.push(row(
                t!("Рабочая папка"),
                t!("Папка по умолчанию для новых локальных чатов"),
                Row::new()
                    .gap(6.0)
                    .child(
                        TextField::new()
                            .text(l.cwd.clone())
                            .on_change(move |t| cwd.set(t.trim().to_string()))
                            .class("grow"),
                    )
                    .child(button(&t!("Сохранить"), move || {
                        let d = cwd.get_untracked();
                        change(s, |c| c.local.cwd = if d.is_empty() { "~".into() } else { d });
                    })),
            ));
            rows.push(row(
                t!("Разрешения"),
                t!("В режиме «Без вопросов» команды и правки выполняются сразу"),
                {
                    let mut dd = Dropdown::new().width(260.0);
                    for (v, lbl) in [
                        ("bypassPermissions", t!("Без вопросов (сразу)")),
                        ("default", t!("Только безопасные")),
                    ] {
                        dd = dd.item(DropdownItem::new(v, lbl));
                    }
                    let sel = if l.permission_mode == "bypassPermissions" {
                        "bypassPermissions"
                    } else {
                        "default"
                    };
                    dd.selected(sel.to_string()).on_change(move |v: &str| {
                        let v = v.to_string();
                        change(s, |c| c.local.permission_mode = v);
                    })
                },
            ));
        }
        vec![group(&t!("Локальный агент (synaptixd)"), rows)]
    }))
}

pub fn agy_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let a = s.cfg.get().agy;
        let models = s.agy_models.get();
        let dd = {
            let mut dd = Dropdown::new().width(300.0);
            dd = dd.item(DropdownItem::new("", t!("По умолчанию (agy)")));
            let mut has_sel = a.model.is_empty();
            if let Some(list) = &models {
                for (id, title) in list {
                    if id == &a.model {
                        has_sel = true;
                    }
                    dd = dd.item(DropdownItem::new(id.clone(), title.clone()));
                }
            }
            if !has_sel {
                dd = dd.item(DropdownItem::new(a.model.clone(), a.model.clone()));
            }
            dd.selected(a.model.clone()).on_change(move |v: &str| {
                let v = v.to_string();
                change(s, |c| c.agy.model = v);
            })
        };
        let eff_dd = {
            let mut dd = Dropdown::new().width(200.0);
            for (v, lbl) in [
                ("", "По умолчанию"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "XHigh"),
                ("max", "Max"),
            ] {
                dd = dd.item(DropdownItem::new(v, lbl));
            }
            dd.selected(a.effort.clone()).on_change(move |v: &str| {
                let v = v.to_string();
                change(s, |c| c.agy.effort = v);
            })
        };
        let cwd = use_signal(a.cwd.clone());
        let mut rows: Vec<W> = vec![row_inline(
            t!("Включить Antigravity (agy)"),
            t!("Беседы синхронизированы с agy; скрытых процессов нет"),
            Toggle::with_state(a.enabled).on_change(move |v| change(s, |c| c.agy.enabled = v)),
        )];
        if a.enabled {
            rows.push(row(
                t!("Модель по умолчанию"),
                t!("Список моделей из agy models; переключается также из Telegram"),
                dd,
            ));
            rows.push(row(
                t!("Уровень рассуждений (effort)"),
                t!("Глубина обдумывания для новых ходов AGY"),
                eff_dd,
            ));
            rows.push(row(
                t!("Рабочая папка"),
                t!("Папка по умолчанию для новых бесед AGY"),
                Row::new()
                    .gap(6.0)
                    .child(
                        TextField::new()
                            .text(a.cwd.clone())
                            .on_change(move |t| cwd.set(t.trim().to_string()))
                            .class("grow"),
                    )
                    .child(button(&t!("Сохранить"), move || {
                        let d = cwd.get_untracked();
                        change(s, |c| c.agy.cwd = if d.is_empty() { "~".into() } else { d });
                    })),
            ));
            rows.push(row(
                t!("Разрешения"),
                t!("Режим подтверждения действий инструментов в agy"),
                {
                    let mut dd = Dropdown::new().width(260.0);
                    for (v, lbl) in [
                        ("bypassPermissions", t!("Без вопросов (bypass)")),
                        ("auto", t!("Авто (auto)")),
                        ("accept-edits", t!("Правки без вопросов")),
                        ("plan", t!("Только план")),
                    ] {
                        dd = dd.item(DropdownItem::new(v, lbl));
                    }
                    dd.selected(a.permission_mode.clone()).on_change(move |v: &str| {
                        let v = v.to_string();
                        change(s, |c| c.agy.permission_mode = v);
                    })
                },
            ));
        }
        vec![group(&t!("Antigravity (agy)"), rows)]
    }))
}

pub fn claude_group(s: Sigs) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let c = s.cfg.get().claude;
        let cwd = use_signal(c.cwd.clone());
        let model = use_signal(c.model.clone());
        let config_dir = use_signal(c.config_dir.clone());
        let eff_dd = {
            let mut dd = Dropdown::new().width(200.0);
            for (v, lbl) in [
                ("", "По умолчанию"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("max", "Max"),
            ] {
                dd = dd.item(DropdownItem::new(v, lbl));
            }
            dd.selected(c.effort.clone()).on_change(move |v: &str| {
                let v = v.to_string();
                change(s, |cfg| cfg.claude.effort = v);
            })
        };
        let mut rows: Vec<W> = vec![row_inline(
            t!("Включить Claude Code"),
            t!("Явные сессии без скрытого фонового процесса courier"),
            Toggle::with_state(c.enabled).on_change(move |v| change(s, |cfg| cfg.claude.enabled = v)),
        )];
        if c.enabled {
            rows.extend(vec![
                row(
                    t!("Модель по умолчанию"),
                    t!("opus, sonnet, haiku или полное имя; пусто — как в Claude Code"),
                    TextField::new()
                        .text(c.model.clone())
                        .placeholder("opus")
                        .on_change(move |t| model.set(t.trim().to_string()))
                        .class("grow"),
                ),
                row(
                    t!("Уровень рассуждений (effort)"),
                    t!("Глубина обдумывания для ходов Claude Code"),
                    eff_dd,
                ),
                row(
                    t!("Рабочая папка"),
                    t!("Папка по умолчанию для новых сессий Claude Code"),
                    TextField::new()
                        .text(c.cwd.clone())
                        .on_change(move |t| cwd.set(t.trim().to_string()))
                        .class("grow"),
                ),
                row(
                    t!("Каталог настроек Claude"),
                    t!("CLAUDE_CONFIG_DIR: профиль учётной записи; пусто — ~/.claude"),
                    TextField::new()
                        .text(c.config_dir.clone())
                        .placeholder("~/.claude")
                        .on_change(move |t| config_dir.set(t.trim().to_string()))
                        .class("grow"),
                ),
                row(
                    t!("Разрешения"),
                    t!("Режим выполнения инструментов при запуске ходов из Курьера"),
                    {
                        let mut dd = Dropdown::new().width(260.0);
                        for (v, lbl) in [
                            ("bypassPermissions", t!("Без вопросов (bypass)")),
                            ("acceptEdits", t!("Правки без вопросов")),
                            ("default", t!("Спрашивать")),
                        ] {
                            dd = dd.item(DropdownItem::new(v, lbl));
                        }
                        dd.selected(c.permission_mode.clone()).on_change(move |v: &str| {
                            let v = v.to_string();
                            change(s, |cfg| cfg.claude.permission_mode = v);
                        })
                    },
                ),
                boxed(
                    Row::new()
                        .gap(8.0)
                        .class("setting-row")
                        .child(DecoratedBox::new().class("grow"))
                        .child(primary_button(&t!("Сохранить"), move || {
                            let (d, m, cd) = (
                                cwd.get_untracked(),
                                model.get_untracked(),
                                config_dir.get_untracked(),
                            );
                            change(s, |cfg: &mut Config| {
                                cfg.claude.cwd = if d.is_empty() { "~".into() } else { d };
                                cfg.claude.model = m;
                                cfg.claude.config_dir = cd;
                            });
                        })),
                ),
            ]);
        }
        vec![group(&t!("Claude Code"), rows)]
    }))
}
