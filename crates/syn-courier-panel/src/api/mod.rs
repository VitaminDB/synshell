use serde::de::DeserializeOwned;
use syngui::web::{self, telegram};

use crate::state::{HistoryResp, ModelCatalog, State, UsageReport};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["Telegram", "WebApp"], js_name = openTelegramLink, catch)]
    fn tg_open_telegram_link(url: &str) -> Result<(), JsValue>;
}

pub fn open_telegram_link(url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = tg_open_telegram_link(url);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = url;
    }
}

fn auth() -> String {
    telegram::init_data().unwrap_or_default()
}

fn error_text(code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.as_str().map(str::to_string));
    match (code, msg) {
        (401, _) => "Откройте пульт кнопкой «Пульт» в чате бота".into(),
        (_, Some(m)) => m,
        (c, None) => format!("HTTP {c}"),
    }
}

fn fetch_typed<T: DeserializeOwned + 'static>(
    method: &'static str,
    url: String,
    body: Option<String>,
    cb: impl FnOnce(Result<T, String>) + 'static,
) {
    web::spawn_local(async move {
        let a = auth();
        let r = match web::fetch_json(method, &url, &[("X-Telegram-Init-Data", &a)], body).await {
            Ok((200, text)) => serde_json::from_str::<T>(&text).map_err(|e| format!("ответ службы: {e}")),
            Ok((code, text)) => Err(error_text(code, &text)),
            Err(_) => Err("Компьютер не отвечает".into()),
        };
        cb(r);
    });
}

pub fn get_state(cb: impl FnOnce(Result<State, String>) + 'static) {
    fetch_typed("GET", "api/state".into(), None, cb);
}

pub fn get_usage(force: bool, cb: impl FnOnce(Result<UsageReport, String>) + 'static) {
    let url = if force { "api/usage?force=1" } else { "api/usage" };
    fetch_typed("GET", url.into(), None, cb);
}

pub fn get_models(cb: impl FnOnce(Result<ModelCatalog, String>) + 'static) {
    fetch_typed("GET", "api/models".into(), None, cb);
}

pub fn get_history(
    engine: &str,
    id: &str,
    cb: impl FnOnce(Result<HistoryResp, String>) + 'static,
) {
    let url = format!("api/history?engine={}&id={}&limit=40", encode_qs(engine), encode_qs(id));
    fetch_typed("GET", url, None, cb);
}

pub fn post_json<T: DeserializeOwned + 'static>(
    path: &'static str,
    body: serde_json::Value,
    cb: impl FnOnce(Result<T, String>) + 'static,
) {
    fetch_typed("POST", format!("api/{path}"), Some(body.to_string()), cb);
}

pub fn post(path: &'static str, body: serde_json::Value, cb: impl FnOnce(Result<(), String>) + 'static) {
    post_json::<serde_json::Value>(path, body, move |r| cb(r.map(|_| ())))
}

fn encode_qs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn after_ms(ms: u32, f: impl FnOnce() + 'static) {
    web::spawn_local(async move {
        web::sleep_ms(ms).await;
        f();
    });
}

pub fn every_ms(ms: u32, f: impl Fn() + 'static) {
    if !web::is_web() {
        return;
    }
    web::spawn_local(async move {
        loop {
            web::sleep_ms(ms).await;
            f();
        }
    });
}

pub fn telegram_ready() {
    telegram::ready();
    telegram::expand();
}

pub fn on_theme_changed(f: impl Fn() + 'static) {
    telegram::on_theme_changed(f);
}

pub fn haptic_tap() {
    telegram::haptic_impact("light");
}

pub fn haptic_select() {
    telegram::haptic_selection();
}

pub fn haptic_ok() {
    telegram::haptic_notification("success");
}

pub fn haptic_err() {
    telegram::haptic_notification("error");
}

pub struct Theme {
    pub bg: String,
    pub card: String,
    pub fg: String,
    pub muted: String,
    pub accent: String,
    pub accent_fg: String,
    pub link: String,
    pub danger: String,
}

pub fn theme() -> Theme {
    let dark = telegram::theme_colors().is_none() || telegram::is_dark();
    let c = telegram::theme_colors()
        .unwrap_or_default()
        .or(&telegram::ThemeColors::fallback(dark));
    let hex = |k: &str, d: &str| c.get(k).map(|v| v.to_hex()).unwrap_or_else(|| d.to_string());
    Theme {
        bg: hex("secondary_bg_color", "#0e1621"),
        card: hex("section_bg_color", &hex("bg_color", "#17212b")),
        fg: hex("text_color", "#f5f5f5"),
        muted: hex("hint_color", "#708499"),
        accent: hex("button_color", "#5288c1"),
        accent_fg: hex("button_text_color", "#ffffff"),
        link: hex("accent_text_color", &hex("link_color", "#6ab3f3")),
        danger: hex("destructive_text_color", "#ec3942"),
    }
}
