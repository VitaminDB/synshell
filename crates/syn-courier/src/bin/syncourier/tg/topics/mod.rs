use std::sync::Arc;

use syn_courier::{SessionInfo, SessionKey};

use crate::hub::Hub;

const CONTROL_COLOR: u32 = 0xFFD67E;

pub fn topic_url(bot_username: &str, thread_id: i64) -> Option<String> {
    let u = bot_username.trim().trim_start_matches('@');
    if u.is_empty() || thread_id <= 0 {
        return None;
    }
    Some(format!("https://t.me/{u}/{thread_id}"))
}

pub async fn ensure_control_topic(hub: &Arc<Hub>) -> Option<i64> {
    if !hub.config().telegram.use_topics || !hub.tg.topics_enabled() {
        return None;
    }
    if let Some(tid) = hub.agents.store.control_thread_id() {
        return Some(tid);
    }
    match hub.tg.create_topic("🎛 Центр управления", CONTROL_COLOR).await {
        Ok(tid) => {
            hub.agents.store.set_control_thread_id(Some(tid));
            let (dash, markup) = crate::tg::ui::render_dashboard(hub).await;
            if let Ok(msg_id) = hub.tg.send_html_markup(Some(tid), &dash, Some(markup)).await {
                let _ = hub.tg.pin_message(msg_id).await;
            }
            Some(tid)
        }
        Err(e) => {
            tracing::debug!("топик центра управления: {e:#}");
            None
        }
    }
}

pub async fn ensure_session_topic(hub: &Arc<Hub>, info: &SessionInfo) -> Option<i64> {
    if !hub.config().telegram.use_topics || !hub.tg.topics_enabled() {
        return None;
    }
    let key = SessionKey::new(info.engine, info.id.clone());
    if let Some(tid) = hub.agents.store.get(&key).and_then(|m| m.thread_id) {
        return Some(tid);
    }
    let topic_name: String = format!("{} {}", info.engine.badge(), info.title)
        .chars()
        .take(120)
        .collect();
    match hub.tg.create_topic(&topic_name, info.engine.topic_color()).await {
        Ok(tid) => {
            hub.agents.store.upsert(&key, |m| {
                m.thread_id = Some(tid);
                if m.title.is_empty() {
                    m.title = info.title.clone();
                }
                if m.cwd.is_empty() {
                    m.cwd = info.cwd.clone();
                }
            });
            let (head, markup) = crate::tg::ui::session_header_card(hub, info);
            if let Ok(msg_id) = hub.tg.send_html_markup(Some(tid), &head, Some(markup)).await {
                let _ = hub.tg.pin_message(msg_id).await;
            }
            Some(tid)
        }
        Err(e) => {
            tracing::debug!("топик сессии {}: {e:#}", info.title);
            None
        }
    }
}

pub async fn delete_session_topic(hub: &Arc<Hub>, thread_id: Option<i64>) {
    let Some(tid) = thread_id else {
        return;
    };
    if !hub.tg.topics_enabled() {
        return;
    }
    if hub.tg.delete_topic(tid).await.is_err() {
        let _ = hub.tg.close_topic(tid).await;
    }
}
