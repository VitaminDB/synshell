use std::cell::Cell;
use std::path::PathBuf;

use syn_netd::{
    AirDropConfig, AirDropDirection, AirDropStatus, AirDropTransferState, airdrop as net_airdrop,
};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;

use crate::state;
use crate::ui::*;

const PAGE: &str = "airdrop";

type Res = Option<std::result::Result<AirDropStatus, String>>;

#[derive(Clone, Copy)]
struct Sigs {
    st: RwSignal<Res>,
    busy: RwSignal<bool>,
    name_draft: RwSignal<String>,
}

thread_local! {
    static SIGS: Cell<Option<Sigs>> = const { Cell::new(None) };
}

fn sigs() -> Sigs {
    SIGS.with(|c| match c.get() {
        Some(s) => s,
        None => {
            let s = Sigs {
                st: use_signal(None),
                busy: use_signal(false),
                name_draft: use_signal(String::new()),
            };
            c.set(Some(s));
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                run_on_main_thread(move || {
                    if state::ctx().page.get_untracked() == PAGE {
                        reload(s);
                    }
                });
            });
            s
        }
    })
}

fn err_text(e: std::io::Error) -> String {
    if !syn_netd::installed() {
        t!("Служба synnetd не установлена (пакет synshell-core).")
    } else if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) {
        t!("Служба synnetd не запущена.")
    } else {
        e.to_string()
    }
}

fn reload(s: Sigs) {
    std::thread::spawn(move || {
        let r = net_airdrop::status().map_err(err_text);
        run_on_main_thread(move || {
            if let Ok(st) = &r {
                if s.name_draft.get_untracked().is_empty() && !st.config.device_name.is_empty() {
                    s.name_draft.set(st.config.device_name.clone());
                }
            }
            if s.st.get_untracked() != Some(r.clone()) {
                s.st.set(Some(r));
            }
        });
    });
}

fn apply_cfg(s: Sigs, cfg: AirDropConfig) {
    if s.busy.get_untracked() {
        return;
    }
    s.busy.set(true);
    std::thread::spawn(move || {
        let r = net_airdrop::set_config(cfg).map_err(|e| e.to_string());
        run_on_main_thread(move || {
            s.busy.set(false);
            match r {
                Ok(st) => s.st.set(Some(Ok(st))),
                Err(e) => {
                    state::ctx().toast.set(e);
                    reload(s);
                }
            }
        });
    });
}

fn format_bytes(b: u64) -> String {
    if b >= 1024 * 1024 * 1024 {
        format!("{:.1} ГБ", b as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024 * 1024 {
        format!("{:.1} МБ", b as f64 / (1024.0 * 1024.0))
    } else if b >= 1024 {
        format!("{:.0} КБ", b as f64 / 1024.0)
    } else {
        format!("{b} Б")
    }
}

pub fn airdrop() -> W {
    let s = sigs();
    reload(s);
    let body = Reactive::new(move || -> Vec<W> {
        let busy = s.busy.get();
        match s.st.get() {
            None => vec![note(t!("Подключение к службе synnetd…"))],
            Some(Err(e)) => vec![note(e)],
            Some(Ok(st)) => build_body(s, st, busy),
        }
    });
    page(
        t!("AirDrop"),
        t!("Прямой обмен файлами с iPhone, iPad и Mac по Wi-Fi (AWDL) через службу synnetd"),
        vec![boxed(body)],
    )
}

fn build_body(s: Sigs, st: AirDropStatus, busy: bool) -> Vec<W> {
    let mut out: Vec<W> = Vec::new();
    let cfg = st.config.clone();

    let mut main_rows: Vec<W> = Vec::new();
    {
        let cfg_t = cfg.clone();
        let sw = Toggle::with_state(cfg.enabled)
            .disabled(busy)
            .on_change(move |on| {
                let mut next = cfg_t.clone();
                next.enabled = on;
                if !on {
                    next.discoverable = false;
                }
                apply_cfg(s, next);
            });
        main_rows.push(row_inline(
            t!("Включить AirDrop"),
            t!("Разрешает приём и отправку файлов через AirDrop в системе и Проводнике"),
            sw,
        ));
    }

    if cfg.enabled {
        let cfg_d = cfg.clone();
        let mode_hint = if st.mode == "exclusive" {
            t!("Устройства Apple увидят этот компьютер в режиме «Для всех». На этом адаптере Wi-Fi временно отключается на время обнаружения и возвращается после выключения.")
        } else {
            t!("Устройства Apple увидят этот компьютер в режиме «Для всех» для отправки файлов.")
        };
        let sw_d = Toggle::with_state(cfg.discoverable)
            .disabled(busy)
            .on_change(move |on| {
                let mut next = cfg_d.clone();
                next.discoverable = on;
                apply_cfg(s, next);
            });
        main_rows.push(row_inline(t!("Обнаружение (приём файлов)"), mode_hint, sw_d));

        let cfg_a = cfg.clone();
        let sw_a = Toggle::with_state(cfg.auto_accept)
            .disabled(busy)
            .on_change(move |on| {
                let mut next = cfg_a.clone();
                next.auto_accept = on;
                apply_cfg(s, next);
            });
        main_rows.push(row_inline(
            t!("Принимать файлы без подтверждения"),
            t!("Если выключено — при каждом входящем файле появится уведомление с кнопками «Принять» и «Отклонить»"),
            sw_a,
        ));
    }
    out.push(group(t!("Основные"), main_rows));

    let default_dir = net_airdrop::default_save_dir();
    let shown_dir = if cfg.save_dir.trim().is_empty() {
        t!("{dir} (по умолчанию)", dir = home_short(&PathBuf::from(&default_dir)))
    } else {
        home_short(&PathBuf::from(&cfg.save_dir))
    };

    let cfg_pick = cfg.clone();
    let start_dir = if cfg.save_dir.trim().is_empty() {
        PathBuf::from(&default_dir)
    } else {
        PathBuf::from(&cfg.save_dir)
    };
    let pick_btn = button(t!("Выбрать…"), move || {
        let cfg_p = cfg_pick.clone();
        let start = start_dir.clone();
        std::thread::spawn(move || {
            if let Ok(Some(dir)) = syn_system::portal_files::pick(&t!("Папка для файлов AirDrop"), true, &start, &[]) {
                let mut next = cfg_p;
                next.save_dir = dir.to_string_lossy().into_owned();
                run_on_main_thread(move || apply_cfg(s, next));
            }
        });
    });

    let mut dir_controls = Row::new().gap(8.0).cross_axis_alignment(CrossAxisAlignment::Center).child(pick_btn);
    if !cfg.save_dir.trim().is_empty() {
        let cfg_reset = cfg.clone();
        dir_controls = dir_controls.child(button(t!("По умолчанию"), move || {
            let mut next = cfg_reset.clone();
            next.save_dir.clear();
            apply_cfg(s, next);
        }));
    }

    let cfg_name = cfg.clone();
    let name_input = TextField::with_text(s.name_draft.get())
        .placeholder(t!("Имя компьютера по умолчанию"))
        .width(220.0)
        .on_change(move |v| s.name_draft.set(v.to_string()))
        .on_submit(move |v| {
            let mut next = cfg_name.clone();
            next.device_name = v.trim().to_string();
            apply_cfg(s, next);
        });
    let cfg_save_name = cfg.clone();
    let name_box = Row::new()
        .gap(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(name_input)
        .child(button(t!("Сохранить"), move || {
            let mut next = cfg_save_name.clone();
            next.device_name = s.name_draft.get_untracked().trim().to_string();
            apply_cfg(s, next);
        }));

    out.push(group(
        t!("Сохранение и имя"),
        vec![
            row_inline(t!("Папка сохранения"), shown_dir, dir_controls),
            row_inline(t!("Имя устройства"), t!("Как этот компьютер отображается на iPhone и Mac"), name_box),
        ],
    ));

    let status_text = if busy {
        t!("Применение настроек…")
    } else if st.radio_up {
        t!("Активно · {st} ({mode}, канал {ch})", st = st.station, mode = st.mode, ch = st.channel)
    } else if !st.station.is_empty() {
        t!("Готово · адаптер {st} ({mode}, канал {ch})", st = st.station, mode = st.mode, ch = st.channel)
    } else {
        t!("Wi-Fi адаптер не найден")
    };
    let mut info_rows = vec![row_inline(t!("Состояние радио"), status_text, Text::new(""))];
    if let Some(err) = &st.error {
        info_rows.push(note(t!("Ошибка: {e}", e = err)));
    }
    out.push(group(t!("Состояние"), info_rows));

    if !st.pending.is_empty() {
        let mut p_rows = Vec::new();
        for p in st.pending {
            let files_str = if p.files.is_empty() { t!("Файлы") } else { p.files.join(", ") };
            let hint = if p.total_bytes > 0 {
                format!("{files_str} · {}", format_bytes(p.total_bytes))
            } else {
                files_str
            };
            let id_ok = p.id;
            let id_no = p.id;
            let btns = Row::new()
                .gap(8.0)
                .child(primary_button(t!("Принять"), move || {
                    std::thread::spawn(move || {
                        let _ = net_airdrop::respond(id_ok, true, None);
                        run_on_main_thread(move || reload(s));
                    });
                }))
                .child(button(t!("Отклонить"), move || {
                    std::thread::spawn(move || {
                        let _ = net_airdrop::respond(id_no, false, None);
                        run_on_main_thread(move || reload(s));
                    });
                }));
            p_rows.push(row_inline(t!("От {name}", name = p.sender), hint, btns));
        }
        out.push(group(t!("Входящие запросы"), p_rows));
    }

    if !st.transfers.is_empty() {
        let mut t_rows = Vec::new();
        for tr in st.transfers.into_iter().take(6) {
            let dir_lbl = match tr.direction {
                AirDropDirection::Incoming => t!("От {p}", p = tr.peer),
                AirDropDirection::Outgoing => t!("На {p}", p = tr.peer),
            };
            let state_lbl = match tr.state {
                AirDropTransferState::Waiting => t!("Ожидание ответа…"),
                AirDropTransferState::Running => {
                    if tr.total_bytes > 0 {
                        let pct = (tr.done_bytes as f64 / tr.total_bytes as f64 * 100.0).min(100.0).round() as u32;
                        t!("Передача {pct}%", pct = pct)
                    } else {
                        t!("Передача…")
                    }
                }
                AirDropTransferState::Done => t!("Готово"),
                AirDropTransferState::Declined => t!("Отклонено"),
                AirDropTransferState::Failed => tr.error.unwrap_or_else(|| t!("Ошибка")),
            };
            let files = tr.files.join(", ");
            t_rows.push(row_inline(dir_lbl, files, Text::new(state_lbl)));
        }
        out.push(group(t!("Недавние передачи"), t_rows));
    }

    out
}
