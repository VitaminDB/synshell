use std::sync::Arc;
use std::time::{Duration, Instant};

use syn_courier::SessionKey;

use crate::hub::Hub;

pub struct DraftStreamer {
    hub: Arc<Hub>,
    thread_id: Option<i64>,
    draft_id: i64,
    enabled: bool,
    draft_ok: bool,
    last_sent: Instant,
    last_typing: Instant,
    step: Option<String>,
    partial: String,
}

impl DraftStreamer {
    pub fn new(hub: Arc<Hub>, thread_id: Option<i64>) -> Self {
        let enabled = hub.config().telegram.stream_drafts;
        let draft_id = ((crate::hub::now_ms() % 2_000_000_000) as i64).max(1);
        let past = Instant::now() - Duration::from_secs(10);
        Self {
            hub,
            thread_id,
            draft_id,
            enabled,
            draft_ok: true,
            last_sent: past,
            last_typing: past,
            step: None,
            partial: String::new(),
        }
    }

    pub async fn on_step(&mut self, step: &str) {
        self.step = Some(step.to_string());
        self.flush(false).await;
    }

    pub async fn on_delta(&mut self, chunk: &str) {
        self.partial.push_str(chunk);
        self.flush(false).await;
    }

    async fn flush(&mut self, force: bool) {
        if self.hub.tg.owner_pub().is_none() {
            return;
        }
        let now = Instant::now();
        if !self.enabled || !self.draft_ok {
            if now.duration_since(self.last_typing) >= Duration::from_secs(4) {
                self.last_typing = now;
                let _ = self.hub.tg.send_typing(self.thread_id).await;
            }
            return;
        }
        if !force && now.duration_since(self.last_sent) < Duration::from_millis(350) {
            return;
        }
        self.last_sent = now;
        let preview = self.render_preview();
        if preview.is_empty() {
            return;
        }
        if let Err(e) = self.hub.tg.send_draft(self.thread_id, self.draft_id, &preview).await {
            tracing::debug!("Telegram sendMessageDraft отключён для этого хода: {e:#}");
            self.draft_ok = false;
            let _ = self.hub.tg.send_typing(self.thread_id).await;
        }
    }

    fn render_preview(&self) -> String {
        let mut out = String::new();
        if let Some(st) = &self.step {
            out.push_str(&format!("⚙️ {st}\n\n"));
        }
        let trimmed = self.partial.trim();
        if trimmed.is_empty() && out.is_empty() {
            return "Думаю…".into();
        }
        let max_len = 3800usize.saturating_sub(out.chars().count());
        let tail: String = if trimmed.chars().count() > max_len {
            let skip = trimmed.chars().count() - max_len;
            format!("…{}", trimmed.chars().skip(skip).collect::<String>())
        } else {
            trimmed.to_string()
        };
        out.push_str(&tail);
        out
    }

    pub async fn send_final(&self, key: &SessionKey, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let chunks = crate::hub::split_chunks(text, crate::hub::CHUNK);
        let last_idx = chunks.len().saturating_sub(1);
        for (i, part) in chunks.iter().enumerate() {
            let markup = if i == last_idx {
                Some(crate::tg::ui::reply_actions_markup(&self.hub, key))
            } else {
                None
            };
            let _ = self.hub.tg.send_markdown_markup(self.thread_id, part, markup).await;
        }
    }
}
