pub mod client;
pub mod config;
pub mod state;
pub mod views;

use syngui::prelude::*;

const MSS: &str = include_str!("../styles/app.mss");

#[cfg(not(target_os = "android"))]
pub fn run_desktop() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cfg = config::AppSettings::load();
    App::new()
        .title("SynCourier")
        .app_id("kz.syn.courier")
        .size(412, 860)
        .min_size(340, 560)
        .vsync(true)
        .background(syngui::core::Color::from_hex("#0d1117"))
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .with_styles_str(MSS)
        .run(move |_| {
            let st = state::St::new(cfg.clone(), true);
            views::root(st)
        });
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: syngui::app::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("syncourier_app"),
    );
    if let Some(dir) = app.internal_data_path() {
        config::init_data_dir(dir);
    }
    let cfg = config::AppSettings::load();
    App::new()
        .title("SynCourier")
        .app_id("kz.syn.courier")
        .vsync(true)
        .gpu_backend(syngui::app::GpuBackend::Gl)
        .gpu_power(syngui::app::GpuPowerPreference::LowPower)
        .with_android_app(app)
        .edge_to_edge(true)
        .draw_under_cutout(true)
        .background(syngui::core::Color::from_hex("#0d1117"))
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .with_styles_str(MSS)
        .run(move |_| {
            let st = state::St::new(cfg.clone(), true);
            views::root(st)
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_renders_cleanly() {
        let cfg = config::AppSettings::default();
        let st = state::St::new(cfg, false);
        let mut h = syngui::testing::TestHarness::new(views::root(st));
        let engine = h.apply_mss(MSS);
        h.frame(Some(&engine), 412.0, 915.0);
        h.frame(Some(&engine), 412.0, 915.0);
        assert!(h.find_by_class("card").len() >= 4);
    }
}
