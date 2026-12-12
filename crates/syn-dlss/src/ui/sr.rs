//! DLSS Super Resolution: кадр приходит меньше и увеличивается моделью nvngx_dlss.dll — до или после
//! проходов DLSS 5. Модель подключается рядом с моделью DLSS 5 (вкладка «Помощник», «Настройки»).

use syngui::prelude::*;

use super::controls::{self as c, Latch::*};
use super::{boxed, icon_button, W};
use crate::icons;
use crate::state::{dll_version, header, open_path, sr_linux_model, Dialog, St, SR_DLL};
use syn_dlss::fld;
use syn_dlss::shm::{SR_STATE_FAILED, SR_STATE_NO_MODEL, SR_STATE_RUNNING};

/// Ключи группы — для «Сбросить группу».
const K_SR: &[&str] = &["set_sr_enabled", "set_sr_quality", "set_sr_order", "set_sr_preset", "set_sr_motion"];

/// Пресеты модели DLSS (значение NGX — подпись).
fn model_presets() -> Vec<(u32, String)> {
    vec![
        (0, t!("Авто — выбор модели")),
        (11, t!("K — трансформер, чётче всех")),
        (12, t!("L — трансформер, для сильного увеличения")),
        (13, t!("M — трансформер, лёгкий")),
        (10, t!("J — трансформер, первый")),
        (6, t!("F — свёрточная, для сильного увеличения")),
        (5, t!("E — свёрточная")),
    ]
}

fn modes() -> Vec<String> {
    vec![
        t!("DLAA — сглаживание без увеличения"),
        t!("Качество — ×1,5"),
        t!("Баланс — ×1,7"),
        t!("Производительность — ×2"),
        t!("Ультра — ×3"),
    ]
}

/// Группа на главной вкладке.
pub fn group(st: St) -> W {
    let h = header();
    let on = h.map(|h| h.get(fld!(sr_enabled)) != 0).unwrap_or(false);
    let toggle = Toggle::with_state(on).on_change(move |v| {
        st.write(fld!(sr_enabled), v as u32, false);
        st.rev.update(|r| *r += 1);
    });
    let mut rows = vec![c::row(
        t!("Увеличение"),
        t!("Модель DLSS SR увеличивает кадр. В видеоплеере ролик показывается в размере режима; в играх — когда игра выбрала разрешение меньше окна (полноэкранный режим Wine), со следующего её запуска"),
        toggle,
    )];
    if on {
        let cur = h.map(|h| h.get(fld!(sr_preset))).unwrap_or(0);
        let mut dd = Dropdown::new().width(240.0).max_height(360.0);
        for (v, label) in model_presets() {
            dd = dd.item(DropdownItem::new(v.to_string(), label));
        }
        let preset = dd.selected(cur.to_string()).on_change(move |v: &str| {
            if let Ok(v) = v.parse::<u32>() {
                st.write(fld!(sr_preset), v, false);
            }
        });
        rows.push(c::choice_row(st, t!("Режим"), t!("Во сколько раз увеличивать: чем больше, тем дешевле исходный кадр и мягче итог"), fld!(sr_quality), &modes(), Live));
        rows.push(c::choice_row(
            st,
            t!("Порядок"),
            t!("Где работает DLSS 5: на малом кадре до увеличения (быстрее) или на большом после него (детальнее, дороже)"),
            fld!(sr_order),
            &[t!("DLSS 5, затем SR — быстрее"), t!("SR, затем DLSS 5 — детальнее")],
            Live,
        ));
        rows.push(c::row(t!("Модель DLSS"), t!("Пресет сети внутри nvngx_dlss.dll; «Авто» — как решит модель"), preset));
        rows.push(c::bool_row(
            st,
            t!("Учитывать движение"),
            t!("Передавать SR векторы оптического потока. Без них точнее на замерах; включайте, если на быстром движении тянутся шлейфы"),
            fld!(sr_motion),
            Live,
        ));
        rows.push(state_row(st));
    }
    c::group_reset(st, t!("Super Resolution"), K_SR, rows)
}

/// Состояние SR у помощника и наличие модели.
fn state_row(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        syngui::i18n::subscribe();
        let s = st.status.get();
        let _ = st.rev.get();
        let model = st.sr_model();
        let state = header().map(|h| h.sr_state.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0);
        let text = if !model.is_file() {
            t!("Нет {f} — подключите модель", f = SR_DLL)
        } else if !s.running {
            t!("Помощник не запущен")
        } else {
            match state {
                SR_STATE_RUNNING => t!("Работает"),
                SR_STATE_NO_MODEL => t!("Помощник не нашёл {f}", f = SR_DLL),
                SR_STATE_FAILED => t!("Модель отказала — подробности в журнале помощника"),
                _ => t!("Ждёт кадр, который можно увеличить"),
            }
        };
        let button = Button::new(if model.is_file() { t!("Сменить…") } else { t!("Подключить…") })
            .icon(icons::IMPORT)
            .class(if model.is_file() { "btn ghost" } else { "btn primary" })
            .on_click(move || st.dialog.set(Dialog::Import(true)));
        vec![c::row(t!("Состояние"), text, button)]
    }))
}

/// Строка модели SR рядом с DLL DLSS 5 (вкладка «Помощник»).
pub fn model_row(st: St) -> W {
    let _ = st.rev.get();
    let model = st.sr_model();
    let video = if model.is_file() {
        t!("Видео: {f} {v}", f = SR_DLL, v = dll_version(&model).unwrap_or_default())
    } else {
        t!("Видео: нет {f}", f = SR_DLL)
    };
    let games = match sr_linux_model(&st.binaries_dir()) {
        Some(p) => t!("Игры: {f}", f = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
        None => t!("Игры: нет libnvidia-ngx-dlss.so (есть в DLSS SDK для Linux)"),
    };
    let state = format!("{video}\n{games}");
    let have = model.is_file() || sr_linux_model(&st.binaries_dir()).is_some();
    let dir = st.binaries_dir();
    let buttons = Row::new()
        .gap(8.0)
        .child(
            Button::new(if have { t!("Сменить…") } else { t!("Подключить…") })
                .icon(icons::IMPORT)
                .class("btn")
                .on_click(move || st.dialog.set(Dialog::Import(true))),
        )
        .child(icon_button(icons::FOLDER, t!("Открыть каталог"), "tb-btn", move || open_path(&dir)));
    c::row(t!("Модель Super Resolution"), state, buttons)
}
