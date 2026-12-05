//! Калькулятор synshell: обычные и инженерные вычисления, память, история,
//! ввод с клавиатуры.
//!
//! * `engine` — разбор выражения и вычисление (чистое ядро, без UI);
//! * `history` — файл истории вычислений;
//! * `ui` — экран: дисплей, память, история, раскладки, клавиатура.

pub mod engine;
pub mod history;
pub mod ui;

use syngui::prelude::*;

/// Переводы: исходные строки русские (`t!`), каталоги — `i18n/<язык>.lang`.
pub fn init_i18n() {
    synshell_common::i18n::init(&synshell_common::catalogs!("../i18n"));
}

pub const WINDOW_W: u32 = 380;
pub const WINDOW_H: u32 = 680;

fn build_st() -> ui::St {
    init_i18n();
    ui::St::new(history::load())
}

pub fn run_desktop() {
    let (cfg, _) = synshell_common::Config::load();
    let mss = theme(&cfg);
    let st = build_st();
    App::new()
        .title(t!("Калькулятор"))
        .app_id("syn-calc")
        .size(WINDOW_W, WINDOW_H)
        .min_size(330, 560)
        .frameless()
        .transparent(true)
        .background(syngui::core::Color::from_srgb(0, 0, 0, 0.0))
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .with_live_styles(synshell_common::live::styles(mss.clone(), theme))
        .with_window_state(st.window)
        .run(move |_| ui::root(st));
}

fn theme(cfg: &synshell_common::Config) -> String {
    synshell_common::style::AppStyle::new(cfg, "syn-calc")
        .font_selector("Text, Button")
        .csd()
        .base(include_str!("../styles/syn-calc.mss"))
        .build()
}

/// Снимок окна на демо-состоянии (`syn-calc --screenshot out.png [--size ШxВ] [--scale N]`).
#[cfg(not(target_os = "android"))]
pub fn screenshot(args: &[String]) -> std::result::Result<(), String> {
    let mut it = args.iter();
    let out = it.next().cloned().ok_or("--screenshot ФАЙЛ.png")?;
    let mut size = (WINDOW_W, WINDOW_H);
    let mut scale = 2.0f64;
    let mut sci = false;
    let mut hist = false;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--size" => {
                if let Some((w, h)) = it.next().and_then(|s| s.split_once('x')) {
                    size = (w.parse().unwrap_or(size.0), h.parse().unwrap_or(size.1));
                }
            }
            "--scale" => scale = it.next().and_then(|s| s.parse().ok()).unwrap_or(scale),
            "--sci" => sci = true,
            "--hist" => hist = true,
            _ => {}
        }
    }
    init_i18n();
    let demo_hist = if hist {
        vec![
            history::Entry { expr: "1234.5+12×8−3.5".into(), result: crate::engine::format(1327.0), value: 1327.0 },
            history::Entry { expr: "sin(30)×8".into(), result: crate::engine::format(4.0), value: 4.0 },
            history::Entry { expr: "2^10".into(), result: crate::engine::format(1024.0), value: 1024.0 },
        ]
    } else {
        Vec::new()
    };
    let st = ui::St::new(demo_hist);
    st.expr.set(if sci { "sin(30)×8+2^10".to_string() } else { "1234.5+12×8−3.5".to_string() });
    if sci {
        st.mode.set(ui::Mode::Scientific);
    }
    if hist {
        st.hist_open.set(true);
    }
    let (cfg, _) = synshell_common::Config::load();
    let mss = theme(&cfg);
    let r = syngui::shot::render_png(|| ui::root(st), &mss, size, scale, &out).map_err(|e| e.to_string())?;
    println!("{out}: {}x{}", r.0, r.1);
    Ok(())
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: syngui::app::AndroidApp) {
    use android_logger::Config;
    use log::LevelFilter;

    android_logger::init_once(Config::default().with_max_level(LevelFilter::Info).with_tag("syn_calc"));
    // История — во внутренней папке приложения (HOME на Android нет).
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("XDG_STATE_HOME", dir);
    }
    let st = build_st();
    App::new()
        .title(t!("Калькулятор"))
        .vsync(true)
        .gpu_backend(GpuBackend::Gl)
        .gpu_power(GpuPowerPreference::LowPower)
        .with_android_app(app)
        .edge_to_edge(true)
        .background(syngui::core::Color::from_hex("#17171a"))
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .run(move |_| ui::root(st));
}