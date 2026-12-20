use crate::tg::{html, ui};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use syn_courier::ChannelState;

use crate::hub::Hub;

const ID: &str = "telegram";
const API: &str = "https://api.telegram.org";
const DOWNLOAD_MAX: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Stored {
    token: String,
    owner: Option<i64>,
    owner_name: String,
    bot: String,
}

fn store_path() -> std::path::PathBuf {
    syn_courier::data_dir().join("telegram.json")
}

fn load() -> Stored {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(s: &Stored) {
    use std::os::unix::fs::PermissionsExt;
    let p = store_path();
    if std::fs::write(&p, serde_json::to_string(s).unwrap_or_default()).is_ok() {
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
}

fn pair_code() -> String {
    use std::io::Read;
    let mut b = [0u8; 9];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect::<String>()[..12].to_string()
}

pub struct Telegram {
    http: reqwest::Client,
    st: Mutex<Stored>,
    code: Mutex<String>,
    epoch: AtomicU64,
    topics_enabled: AtomicBool,
    pub cb: ui::CallbackReg,
}

impl Default for Telegram {
    fn default() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(70))
                .build()
                .unwrap_or_default(),
            st: Mutex::new(load()),
            code: Mutex::new(String::new()),
            epoch: AtomicU64::new(0),
            topics_enabled: AtomicBool::new(false),
            cb: ui::CallbackReg::default(),
        }
    }
}

#[derive(Deserialize)]
struct ApiResp<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
}

impl Telegram {
    fn token(&self) -> String {
        self.st.lock().unwrap().token.clone()
    }

    fn owner(&self) -> Option<i64> {
        self.st.lock().unwrap().owner
    }

    pub fn token_pub(&self) -> String {
        self.token()
    }

    pub fn owner_pub(&self) -> Option<i64> {
        self.owner()
    }

    pub fn bot_username(&self) -> String {
        self.st.lock().unwrap().bot.clone()
    }

    pub fn topics_enabled(&self) -> bool {
        self.topics_enabled.load(Ordering::Relaxed)
    }

    pub async fn refresh_bot_info(&self) -> bool {
        if self.token().is_empty() {
            return false;
        }
        let Ok(me) = self.call::<Value>("getMe", json!({})).await else {
            return self.topics_enabled();
        };
        let has_topics = me
            .get("has_topics_enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(u) = me.get("username").and_then(|v| v.as_str()) {
            let mut st = self.st.lock().unwrap();
            if st.bot != u {
                st.bot = u.to_string();
                save(&st);
            }
        }
        self.topics_enabled.store(has_topics, Ordering::Relaxed);
        has_topics
    }

    pub async fn set_menu_button(&self, url: &str) -> anyhow::Result<()> {
        let btn = json!({ "type": "web_app", "text": "Пульт", "web_app": { "url": url } });
        let _ = self
            .call::<Value>("setChatMenuButton", json!({ "menu_button": btn }))
            .await;
        let owner = self.owner().context("бот не привязан")?;
        self.call::<Value>(
            "setChatMenuButton",
            json!({
                "chat_id": owner,
                "menu_button": btn
            }),
        )
        .await?;
        Ok(())
    }

    pub async fn call<T: for<'de> Deserialize<'de>>(&self, method: &str, body: Value) -> anyhow::Result<T> {
        let url = format!("{API}/bot{}/{method}", self.token());
        let r: ApiResp<T> = self.http.post(&url).json(&body).send().await?.json().await?;
        if !r.ok {
            anyhow::bail!("{}", r.description.unwrap_or_else(|| "ошибка Telegram".into()));
        }
        r.result.context("пустой ответ Telegram")
    }

    pub async fn set_token(&self, hub: Arc<Hub>, token: &str) -> anyhow::Result<()> {
        let token = token.trim().to_string();
        anyhow::ensure!(token.contains(':'), "это не похоже на токен бота (вида 123456:ABC…)");
        let url = format!("{API}/bot{token}/getMe");
        let r: ApiResp<Value> = self.http.get(&url).send().await?.json().await?;
        anyhow::ensure!(r.ok, "Telegram не принял токен: {}", r.description.unwrap_or_default());
        let bot = r
            .result
            .as_ref()
            .and_then(|v| v.get("username")?.as_str().map(str::to_string))
            .unwrap_or_default();
        let topics = r
            .result
            .as_ref()
            .and_then(|v| v.get("has_topics_enabled")?.as_bool())
            .unwrap_or(false);
        self.topics_enabled.store(topics, Ordering::Relaxed);
        {
            let mut st = self.st.lock().unwrap();
            if st.token != token {
                st.owner = None;
                st.owner_name.clear();
            }
            st.token = token;
            st.bot = bot;
            save(&st);
        }
        self.stop();
        self.start(hub).await;
        Ok(())
    }

    pub fn stop(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub async fn start(&self, hub: Arc<Hub>) {
        let st = self.st.lock().unwrap().clone();
        if st.token.is_empty() {
            hub.set_channel(ID, |c| {
                c.state = ChannelState::Unlinked;
                c.qr = None;
                c.account = None;
            });
            return;
        }
        let me = hub.clone();
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        if st.owner.is_none() {
            let code = pair_code();
            *self.code.lock().unwrap() = code.clone();
            let link = format!("https://t.me/{}?start={code}", st.bot);
            hub.set_channel(ID, |c| {
                c.state = ChannelState::Linking;
                c.qr = Some(link);
                c.account = Some(format!("@{}", st.bot));
                c.error = None;
            });
        } else {
            hub.set_channel(ID, |c| {
                c.state = ChannelState::Online;
                c.qr = None;
                c.account = Some(format!("@{}", st.bot));
                c.error = None;
            });
        }
        let _ = self.refresh_bot_info().await;
        let _ = self
            .call::<Value>(
                "setMyCommands",
                json!({
                    "commands": [
                        { "command": "panel", "description": "Центр управления" },
                        { "command": "sessions", "description": "Все сессии (Claude · AGY · Local)" },
                        { "command": "new", "description": "Новая сессия" },
                        { "command": "usage", "description": "Лимиты AGY, Claude и VRAM" },
                        { "command": "models", "description": "Переключение моделей" },
                        { "command": "stop", "description": "Остановить текущий ход" },
                        { "command": "status", "description": "Состояние каналов" },
                        { "command": "help", "description": "Справка" },
                    ]
                }),
            )
            .await;
        if st.owner.is_some() {
            let boot = hub.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let url = crate::panel::URL.lock().unwrap().clone();
                if let Some(url) = url {
                    let _ = boot.tg.set_menu_button(&url).await;
                }
                if boot.tg.topics_enabled() {
                    let _ = crate::tg::topics::ensure_control_topic(&boot).await;
                }
            });
        }
        tokio::spawn(async move { me.tg.poll(me.clone(), epoch).await });
    }

    async fn poll(&self, hub: Arc<Hub>, epoch: u64) {
        let mut offset: i64 = 0;
        let mut first = true;
        tracing::info!("Telegram: опрос бота");
        while self.epoch.load(Ordering::SeqCst) == epoch {
            let r: anyhow::Result<Vec<Value>> = self
                .call(
                    "getUpdates",
                    json!({
                        "offset": offset,
                        "timeout": 50,
                        "allowed_updates": ["message", "callback_query"]
                    }),
                )
                .await;
            if self.epoch.load(Ordering::SeqCst) != epoch {
                break;
            }
            match r {
                Ok(updates) => {
                    for u in updates {
                        offset = offset.max(u.get("update_id").and_then(|x| x.as_i64()).unwrap_or(0) + 1);
                        if let Some(cb) = u.get("callback_query") {
                            self.handle_callback(&hub, cb).await;
                            continue;
                        }
                        let date = u.pointer("/message/date").and_then(|d| d.as_u64()).unwrap_or(0) * 1000;
                        if first && date + 10 * 60 * 1000 < crate::hub::now_ms() {
                            continue;
                        }
                        if let Some(m) = u.get("message") {
                            self.handle_message(&hub, m).await;
                        }
                    }
                    first = false;
                    if self.owner().is_some() && hub.channel_state(ID) != ChannelState::Online {
                        hub.set_channel(ID, |c| {
                            c.state = ChannelState::Online;
                            c.error = None;
                        });
                        let _ = self.refresh_bot_info().await;
                    }
                }
                Err(e) => {
                    tracing::warn!("Telegram: {e:#}");
                    let msg = format!("{e:#}");
                    if msg.contains("Unauthorized") || msg.contains("Not Found") {
                        hub.set_channel(ID, |c| {
                            c.state = ChannelState::Error;
                            c.error = Some("Telegram не принимает токен бота — укажите новый в Параметрах".into());
                        });
                        return;
                    }
                    hub.set_channel(ID, |c| c.error = Some(msg));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    async fn handle_callback(&self, hub: &Arc<Hub>, cb: &Value) {
        let from_id = cb.pointer("/from/id").and_then(|x| x.as_i64()).unwrap_or(0);
        if self.owner() != Some(from_id) {
            return;
        }
        let cb_id = str_of(cb, "id");
        let data = str_of(cb, "data");
        let msg_id = cb.pointer("/message/message_id").and_then(|x| x.as_i64());
        let thread_id = cb.pointer("/message/message_thread_id").and_then(|x| x.as_i64());
        hub.set_last_channel(ID);
        ui::handle_callback(hub, &cb_id, msg_id, thread_id, &data).await;
    }

    async fn handle_message(&self, hub: &Arc<Hub>, m: &Value) {
        let chat = m.pointer("/chat/id").and_then(|c| c.as_i64()).unwrap_or(0);
        let thread_id = m.get("message_thread_id").and_then(|x| x.as_i64());
        let text = m.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
        let name = m
            .pointer("/from/username")
            .and_then(|u| u.as_str())
            .map(|u| format!("@{u}"))
            .or_else(|| m.pointer("/from/first_name").and_then(|u| u.as_str()).map(str::to_string))
            .unwrap_or_default();
        match self.owner() {
            None => {
                let code = self.code.lock().unwrap().clone();
                let given = text.strip_prefix("/start").map(str::trim).unwrap_or("");
                if !code.is_empty() && given == code {
                    {
                        let mut st = self.st.lock().unwrap();
                        st.owner = Some(chat);
                        st.owner_name = name.clone();
                        save(&st);
                    }
                    tracing::info!("Telegram: бот привязан ({name})");
                    hub.set_channel(ID, |c| {
                        c.state = ChannelState::Online;
                        c.qr = None;
                    });
                    hub.set_last_channel(ID);
                    let (dash, markup) = ui::render_dashboard(hub).await;
                    let _ = self.send_html_markup(None, &format!("✅ Курьер подключён.\n\n{dash}"), Some(markup)).await;
                }
                return;
            }
            Some(owner) if owner != chat => return,
            Some(_) => {}
        }
        hub.set_last_channel(ID);
        if !text.is_empty() {
            if text == "/start" || text.starts_with("/start ") {
                hub.incoming_in(ID, "/panel".into(), thread_id);
                return;
            }
            let text = strip_bot_mention(&text);
            hub.incoming_in(ID, text, thread_id);
            return;
        }
        let caption = m.get("caption").and_then(|t| t.as_str()).unwrap_or("").to_string();
        let file: Option<(String, String, &str, bool, u64)> = if let Some(v) = m.get("voice") {
            Some((str_of(v, "file_id"), "голосовое.ogg".into(), "голосовое", true, u64_of(v, "file_size")))
        } else if let Some(p) = m.get("photo").and_then(|p| p.as_array()).and_then(|a| a.last()) {
            Some((str_of(p, "file_id"), "фото.jpg".into(), "фото", false, u64_of(p, "file_size")))
        } else if let Some(d) = m.get("document") {
            let n = d.get("file_name").and_then(|x| x.as_str()).unwrap_or("документ").to_string();
            Some((str_of(d, "file_id"), n, "документ", false, u64_of(d, "file_size")))
        } else if let Some(v) = m.get("video") {
            Some((str_of(v, "file_id"), "видео.mp4".into(), "видео", false, u64_of(v, "file_size")))
        } else if let Some(a) = m.get("audio") {
            let n = a.get("file_name").and_then(|x| x.as_str()).unwrap_or("аудио.mp3").to_string();
            Some((str_of(a, "file_id"), n, "аудио", false, u64_of(a, "file_size")))
        } else if let Some(v) = m.get("video_note") {
            Some((str_of(v, "file_id"), "кружок.mp4".into(), "видеосообщение", false, u64_of(v, "file_size")))
        } else {
            None
        };
        let Some((id, name, what, voice, size)) = file else {
            return;
        };
        if size > DOWNLOAD_MAX {
            let _ = self
                .send_text_in(thread_id, &format!("⚠️ {what} больше 20 МБ — Telegram не отдаёт ботам такие файлы."))
                .await;
            return;
        }
        match self.download(&id).await {
            Ok(bytes) => crate::media::deliver(hub, ID, thread_id, &bytes, &name, &caption, what, voice).await,
            Err(e) => {
                let _ = self
                    .send_text_in(thread_id, &format!("⚠️ Не скачал {what}: {e:#}"))
                    .await;
            }
        }
    }

    async fn download(&self, file_id: &str) -> anyhow::Result<Vec<u8>> {
        let f: Value = self.call("getFile", json!({ "file_id": file_id })).await?;
        let path = f.get("file_path").and_then(|p| p.as_str()).context("нет пути файла")?;
        let url = format!("{API}/file/bot{}/{path}", self.token());
        let r = self.http.get(&url).send().await?;
        anyhow::ensure!(r.status().is_success(), "HTTP {}", r.status());
        Ok(r.bytes().await?.to_vec())
    }

    pub async fn create_topic(&self, name: &str, icon_color: u32) -> anyhow::Result<i64> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let r: Value = self
            .call(
                "createForumTopic",
                json!({ "chat_id": chat, "name": name, "icon_color": icon_color }),
            )
            .await?;
        r.get("message_thread_id")
            .and_then(|x| x.as_i64())
            .context("нет message_thread_id")
    }

    pub async fn close_topic(&self, thread_id: i64) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let _: Value = self
            .call("closeForumTopic", json!({ "chat_id": chat, "message_thread_id": thread_id }))
            .await?;
        Ok(())
    }

    pub async fn delete_topic(&self, thread_id: i64) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let _: Value = self
            .call("deleteForumTopic", json!({ "chat_id": chat, "message_thread_id": thread_id }))
            .await?;
        Ok(())
    }

    pub async fn pin_message(&self, message_id: i64) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let _: Value = self
            .call(
                "pinChatMessage",
                json!({ "chat_id": chat, "message_id": message_id, "disable_notification": true }),
            )
            .await?;
        Ok(())
    }

    pub async fn answer_callback(&self, cb_id: &str, text: &str) -> anyhow::Result<()> {
        let mut body = json!({ "callback_query_id": cb_id });
        if !text.is_empty() {
            body["text"] = json!(text);
        }
        let _: Value = self.call("answerCallbackQuery", body).await?;
        Ok(())
    }

    pub async fn send_typing(&self, thread_id: Option<i64>) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let mut body = json!({ "chat_id": chat, "action": "typing" });
        if let Some(tid) = thread_id {
            body["message_thread_id"] = json!(tid);
        }
        let _: Value = self.call("sendChatAction", body).await?;
        Ok(())
    }

    pub async fn send_draft(&self, thread_id: Option<i64>, draft_id: i64, text: &str) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let mut body = json!({
            "chat_id": chat,
            "draft_id": draft_id,
            "text": text,
        });
        if let Some(tid) = thread_id {
            body["message_thread_id"] = json!(tid);
        }
        let _: Value = self.call("sendMessageDraft", body).await?;
        Ok(())
    }

    pub async fn send_html_markup(
        &self,
        thread_id: Option<i64>,
        html_text: &str,
        markup: Option<Value>,
    ) -> anyhow::Result<i64> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let mut body = json!({
            "chat_id": chat,
            "text": html_text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        if let Some(tid) = thread_id {
            body["message_thread_id"] = json!(tid);
        }
        if let Some(m) = &markup {
            body["reply_markup"] = m.clone();
        }
        let r = self.call::<Value>("sendMessage", body).await;
        let v = match r {
            Ok(v) => v,
            Err(_) => {
                let mut fb = json!({ "chat_id": chat, "text": html_text });
                if let Some(tid) = thread_id {
                    fb["message_thread_id"] = json!(tid);
                }
                if let Some(m) = markup {
                    fb["reply_markup"] = m;
                }
                self.call::<Value>("sendMessage", fb).await?
            }
        };
        Ok(v.get("message_id").and_then(|x| x.as_i64()).unwrap_or(0))
    }

    pub async fn send_markdown_markup(
        &self,
        thread_id: Option<i64>,
        text: &str,
        markup: Option<Value>,
    ) -> anyhow::Result<i64> {
        let html_text = html::to_html(text);
        self.send_html_markup(thread_id, &html_text, markup).await
    }

    pub async fn edit_html_markup(
        &self,
        message_id: i64,
        html_text: &str,
        markup: Option<Value>,
    ) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let mut body = json!({
            "chat_id": chat,
            "message_id": message_id,
            "text": html_text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        if let Some(m) = markup {
            body["reply_markup"] = m;
        }
        let _: Value = self.call("editMessageText", body).await?;
        Ok(())
    }

    pub async fn send_text_in(&self, thread_id: Option<i64>, text: &str) -> anyhow::Result<()> {
        let _ = self.send_markdown_markup(thread_id, text, None).await?;
        Ok(())
    }

    pub async fn send_file(
        &self,
        path: &std::path::Path,
        caption: &str,
        voice: bool,
        as_file: bool,
    ) -> anyhow::Result<()> {
        let chat = self.owner().context("бот Telegram не привязан")?;
        let data = tokio::fs::read(path)
            .await
            .with_context(|| path.display().to_string())?;
        anyhow::ensure!(
            data.len() <= 50 * 1024 * 1024,
            "файл больше 50 МБ — предел Telegram для ботов"
        );
        let mime = crate::media::mime_for(path);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "файл".into());
        let (method, field) = if voice {
            ("sendVoice", "voice")
        } else if as_file {
            ("sendDocument", "document")
        } else if mime.starts_with("image/") && mime != "image/gif" {
            ("sendPhoto", "photo")
        } else if mime.starts_with("video/") {
            ("sendVideo", "video")
        } else if mime.starts_with("audio/") {
            ("sendAudio", "audio")
        } else {
            ("sendDocument", "document")
        };
        let r = self
            .upload(chat, method, field, data.clone(), &name, mime, caption)
            .await;
        match r {
            Err(e) if method != "sendDocument" && method != "sendVoice" => {
                tracing::info!("Telegram: {method} не прошёл ({e:#}) — отправляю документом");
                self.upload(chat, "sendDocument", "document", data, &name, mime, caption)
                    .await
            }
            r => r,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload(
        &self,
        chat: i64,
        method: &str,
        field: &str,
        data: Vec<u8>,
        name: &str,
        mime: &str,
        caption: &str,
    ) -> anyhow::Result<()> {
        let part = reqwest::multipart::Part::bytes(data)
            .file_name(name.to_string())
            .mime_str(mime.split(';').next().unwrap_or("application/octet-stream"))?;
        let mut form = reqwest::multipart::Form::new()
            .text("chat_id", chat.to_string())
            .part(field.to_string(), part);
        if !caption.trim().is_empty() {
            form = form.text("caption", caption.trim().to_string());
        }
        let url = format!("{API}/bot{}/{method}", self.token());
        let r: ApiResp<Value> = self.http.post(&url).multipart(form).send().await?.json().await?;
        anyhow::ensure!(
            r.ok,
            "{}",
            r.description.unwrap_or_else(|| "Telegram не принял файл".into())
        );
        Ok(())
    }

    pub async fn unlink(&self, hub: &Arc<Hub>) {
        self.stop();
        *self.st.lock().unwrap() = Stored::default();
        self.topics_enabled.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_file(store_path());
        hub.set_channel(ID, |c| {
            c.state = ChannelState::Unlinked;
            c.qr = None;
            c.account = None;
            c.error = None;
        });
        tracing::info!("Telegram отвязан");
    }
}

fn str_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn u64_of(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(0)
}

pub fn strip_bot_mention(text: &str) -> String {
    if let Some(rest) = text.strip_prefix('/') {
        let (cmd, tail) = rest
            .split_once(char::is_whitespace)
            .map(|(c, t)| (c, Some(t)))
            .unwrap_or((rest, None));
        if let Some((c, _)) = cmd.split_once('@') {
            return match tail {
                Some(t) => format!("/{c} {t}"),
                None => format!("/{c}"),
            };
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn mention() {
        assert_eq!(super::strip_bot_mention("/usage@my_bot"), "/usage");
        assert_eq!(super::strip_bot_mention("/use@my_bot hex"), "/use hex");
        assert_eq!(super::strip_bot_mention("обычный текст"), "обычный текст");
        assert_eq!(super::pair_code().len(), 12);
    }
}
