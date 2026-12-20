mod api;
mod state;
mod views;

use syngui::prelude::*;
use syngui::GestureDetector;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

use state::{St, Tab};

pub type W = Box<dyn Widget>;

pub fn boxed(w: impl Widget + 'static) -> W {
    Box::new(w)
}

pub mod ic {
    pub const ADD: &str = "\u{E145}";
    pub const STOP: &str = "\u{E047}";
    pub const DESKTOP: &str = "\u{E30C}";
    pub const SEND: &str = "\u{E163}";
    pub const CLOSE: &str = "\u{E5CD}";
    pub const CHAT: &str = "\u{E0B7}";
    pub const REFRESH: &str = "\u{E5D5}";
    pub const LIST: &str = "\u{E8EF}";
    pub const BAR_CHART: &str = "\u{E26B}";
    pub const BACK: &str = "\u{E5C4}";
    pub const OPEN: &str = "\u{E89E}";
    pub const DELETE: &str = "\u{E872}";
}

fn toast(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let t = st.toast.get();
        if t.is_empty() {
            return vec![];
        }
        vec![boxed(
            DecoratedBox::new()
                .class("toast")
                .child(Text::new(t).class("toast-t")),
        )]
    }))
}

fn nav_bar(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let cur = st.tab.get();
        let item = |tab: Tab, glyph: &'static str, label: &'static str| -> W {
            let on = cur == tab;
            boxed(
                GestureDetector::new()
                    .on_click(move || {
                        api::haptic_select();
                        st.tab.set(tab);
                        match tab {
                            Tab::Sessions => st.refresh_state(),
                            Tab::Chat => st.refresh_history(),
                            Tab::Usage => {
                                st.refresh_usage(false);
                                if st.models.get_untracked().is_none() {
                                    st.refresh_models();
                                }
                            }
                            Tab::System => st.refresh_state(),
                        }
                    })
                    .child(
                        DecoratedBox::new()
                            .class(if on { "nav-item on grow" } else { "nav-item grow" })
                            .child(
                                Column::new()
                                    .gap(2.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center)
                                    .child(Icon::new(glyph).class("nav-ic"))
                                    .child(Text::new(label).class("nav-t")),
                            ),
                    ),
            )
        };
        vec![boxed(
            DecoratedBox::new().class("nav-bar").child(
                Row::new()
                    .gap(4.0)
                    .child(item(Tab::Sessions, ic::LIST, "Сессии"))
                    .child(item(Tab::Chat, ic::CHAT, "Чат"))
                    .child(item(Tab::Usage, ic::BAR_CHART, "Usage"))
                    .child(item(Tab::System, ic::DESKTOP, "ПК")),
            ),
        )]
    }))
}

fn active_body(st: St) -> W {
    boxed(Reactive::new(move || -> Vec<W> {
        let content = match st.tab.get() {
            Tab::Sessions => views::sessions::view(st),
            Tab::Chat => views::chat::view(st),
            Tab::Usage => views::usage::view(st),
            Tab::System => views::system::view(st),
        };
        vec![boxed(Column::new().gap(10.0).class("page").child(content))]
    }))
}

fn root(st: St) -> W {
    boxed(
        DecoratedBox::new().class("root").child(
            Column::new()
                .child(ScrollView::new().vertical().child(active_body(st)).class("grow"))
                .child(toast(st))
                .child(views::chat::composer(st))
                .child(nav_bar(st)),
        ),
    )
}

fn theme_mss() -> String {
    let c = api::theme();
    format!(
        ":root {{ --bg: {}; --card: {}; --fg: {}; --muted: {}; --accent: {}; --accent-fg: {}; --link: {}; --danger: {}; }}\n{}",
        c.bg,
        c.card,
        c.fg,
        c.muted,
        c.accent,
        c.accent_fg,
        c.link,
        c.danger,
        include_str!("../styles/panel.mss")
    )
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen(start))]
pub fn run_app() {
    #[cfg(target_arch = "wasm32")]
    console_error_panic_hook::set_once();
    api::telegram_ready();
    let mss = theme_mss();
    let theme = use_signal(mss.clone());
    App::new()
        .title("Пульт Курьера")
        .app_id("syn-courier-panel")
        .with_font_url("fonts/NotoSans-Regular.ttf")
        .with_icon_font(syngui::text::icon_fonts::material::FONT_DATA)
        .with_styles_str(&mss)
        .with_dynamic_theme(theme)
        .run(move |_ctx| {
            let st = St::new();
            st.refresh_state();
            st.refresh_usage(false);
            st.refresh_models();
            let tick = use_signal(0u64);
            api::every_ms(1500, move || {
                let n = tick.get_untracked() + 1;
                tick.set(n);
                let tab = st.tab.get_untracked();
                if tab == Tab::Chat {
                    st.refresh_history();
                }
                if n % 2 == 0 {
                    st.refresh_state();
                }
            });
            api::on_theme_changed(move || theme.set(theme_mss()));
            root(st)
        });
}

#[cfg(test)]
mod tests {
    use crate::state::{ModelCatalog, State, UsageReport};

    #[test]
    fn deserialize_panel_payloads() {
        let s: State = serde_json::from_str(
            r#"{"sessions":[{"engine":"agy","id":"1","title":"T","cwd":"~","state":"idle"}],"channels":[],"bot_username":"b","topics_enabled":true}"#,
        )
        .unwrap();
        assert_eq!(s.sessions.len(), 1);
        assert!(s.topics_enabled);
        let u: UsageReport = serde_json::from_str(
            r#"{"fetched_ms":1,"agy":[{"group":"Gemini","label":"5h","used_pct":7.0,"remaining_pct":93.0}],"claude":[],"local":{"available":true}}"#,
        )
        .unwrap();
        assert_eq!(u.agy[0].remaining_pct, 93.0);
        let m: ModelCatalog = serde_json::from_str(r#"{"local":[],"agy":[],"claude":[]}"#).unwrap();
        assert!(m.for_engine("agy").is_empty());
    }
}
