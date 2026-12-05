//! syn-calc — «Калькулятор» synshell: обычные и инженерные вычисления, память,
//! история, ввод с клавиатуры.
//!
//!   syn-calc [--screenshot out.png [--size ШxВ] [--scale N] [--sci]]
//!
//! Android: `syngui build -t android -p syn-calc` (см. `android_main` в lib.rs).

fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "syn_calc=info".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--screenshot") {
        if let Err(e) = syncalc::screenshot(&args[1..]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    syncalc::run_desktop();
}