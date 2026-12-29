fn main() {
    #[cfg(not(target_os = "android"))]
    syncourier_app::run_desktop();
}
