use syn_courier::PeerInfo;
use syngui::prelude::*;
use tokio::sync::mpsc;

use crate::client::{spawn_worker, ClientCmd, ClientEvent};
use crate::config::AppSettings;

const LOG_LIMIT: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub kind: LogKind,
    pub tag: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Ok,
    Err,
}

#[derive(Clone, Copy)]
pub struct St {
    pub conn: RwSignal<ConnState>,
    pub status_text: RwSignal<String>,
    pub server_version: RwSignal<u32>,
    pub uptime_s: RwSignal<u64>,
    pub rtt_ms: RwSignal<Option<u64>>,
    pub peers: RwSignal<Vec<PeerInfo>>,
    pub logs: RwSignal<Vec<LogEntry>>,
    pub server_addr: RwSignal<String>,
    pub token: RwSignal<String>,
    pub device_id: RwSignal<String>,
    pub device_name: RwSignal<String>,
    pub settings_open: RwSignal<bool>,
    pub draft: RwSignal<String>,
    pub draft_gen: RwSignal<u64>,
    cmd_tx: RwSignal<Option<mpsc::UnboundedSender<ClientCmd>>>,
}

impl St {
    pub fn new(cfg: AppSettings, start_worker: bool) -> Self {
        let has_token = !cfg.token.trim().is_empty();
        let (tx_opt, rx_opt) = if start_worker {
            let (tx, rx) = mpsc::unbounded_channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let st = Self {
            conn: use_signal(ConnState::Disconnected),
            status_text: use_signal(if has_token {
                "Подключаюсь…".into()
            } else {
                "Введите токен сервера".into()
            }),
            server_version: use_signal(0),
            uptime_s: use_signal(0),
            rtt_ms: use_signal(None),
            peers: use_signal(Vec::new()),
            logs: use_signal(Vec::new()),
            server_addr: use_signal(cfg.server_addr.clone()),
            token: use_signal(cfg.token.clone()),
            device_id: use_signal(cfg.device_id.clone()),
            device_name: use_signal(cfg.device_name.clone()),
            settings_open: use_signal(!has_token),
            draft: use_signal(String::new()),
            draft_gen: use_signal(0),
            cmd_tx: use_signal(tx_opt),
        };

        if let Some(rx) = rx_opt {
            spawn_worker(rx, move |ev| {
                syngui::async_runtime::run_on_main_thread(move || st.apply_event(ev));
            });
            if has_token {
                st.connect();
            }
        }
        st
    }

    fn push_log(self, kind: LogKind, tag: &str, text: String) {
        self.logs.update(|list| {
            list.push(LogEntry {
                kind,
                tag: tag.to_string(),
                text,
            });
            if list.len() > LOG_LIMIT {
                let drop_n = list.len() - LOG_LIMIT;
                list.drain(..drop_n);
            }
        });
    }

    fn apply_event(self, ev: ClientEvent) {
        match ev {
            ClientEvent::Connecting(addr) => {
                self.conn.set(ConnState::Connecting);
                self.status_text.set(format!("Подключение к {addr}…"));
                self.push_log(LogKind::Info, "NET", format!("Подключение к {addr}"));
            }
            ClientEvent::Connected {
                server_version,
                uptime_s,
                peers,
            } => {
                self.conn.set(ConnState::Connected);
                self.server_version.set(server_version);
                self.uptime_s.set(uptime_s);
                self.peers.set(peers);
                self.settings_open.set(false);
                self.status_text.set("Связь установлена".into());
                self.push_log(
                    LogKind::Ok,
                    "AUTH",
                    format!("Авторизован на реле v{server_version} (uptime {uptime_s}с)"),
                );
            }
            ClientEvent::Disconnected(reason) => {
                self.conn.set(ConnState::Disconnected);
                self.rtt_ms.set(None);
                self.peers.set(Vec::new());
                self.status_text.set(reason.clone());
                self.push_log(LogKind::Err, "OFF", reason);
            }
            ClientEvent::Peers(peers) => {
                let n = peers.len();
                self.peers.set(peers);
                self.push_log(LogKind::Info, "PEERS", format!("Узлов в сети: {n}"));
            }
            ClientEvent::Pong {
                seq,
                rtt_ms,
                uptime_s,
                peers,
            } => {
                self.rtt_ms.set(Some(rtt_ms));
                self.uptime_s.set(uptime_s);
                self.peers.set(peers);
                self.push_log(LogKind::Ok, "PONG", format!("#{seq} RTT {rtt_ms} мс"));
            }
            ClientEvent::Echo { id, from, text } => {
                self.push_log(LogKind::Ok, "ECHO", format!("#{id} от {from}: {text}"));
            }
            ClientEvent::FromPeer { from, text } => {
                self.push_log(LogKind::Ok, "HOST", format!("{from}: {text}"));
            }
            ClientEvent::Error(msg) => {
                self.push_log(LogKind::Err, "ERR", msg);
            }
        }
    }

    pub fn connect(self) {
        let cfg = AppSettings {
            server_addr: self.server_addr.get_untracked().trim().to_string(),
            token: self.token.get_untracked().trim().to_string(),
            device_id: self.device_id.get_untracked().trim().to_string(),
            device_name: self.device_name.get_untracked().trim().to_string(),
        };
        if cfg.server_addr.is_empty() {
            self.push_log(LogKind::Err, "CFG", "Укажите адрес сервера".into());
            return;
        }
        if cfg.token.is_empty() {
            self.push_log(LogKind::Err, "CFG", "Укажите токен".into());
            return;
        }
        if let Err(e) = cfg.save() {
            self.push_log(LogKind::Err, "CFG", format!("Сохранение настроек: {e}"));
        }
        if let Some(tx) = self.cmd_tx.get_untracked() {
            let _ = tx.send(ClientCmd::Connect {
                addr: cfg.server_addr,
                token: cfg.token,
                device_id: cfg.device_id,
                device_name: cfg.device_name,
            });
        }
    }

    pub fn disconnect(self) {
        if let Some(tx) = self.cmd_tx.get_untracked() {
            let _ = tx.send(ClientCmd::Disconnect);
        }
    }

    pub fn ping(self) {
        if let Some(tx) = self.cmd_tx.get_untracked() {
            self.push_log(LogKind::Info, "PING", "Отправлен запрос RTT".into());
            let _ = tx.send(ClientCmd::SendPing);
        }
    }

    pub fn send_echo(self) {
        let mut text = self.draft.get_untracked().trim().to_string();
        if text.is_empty() {
            text = "Привет от SynCourier".into();
        } else {
            self.draft.set(String::new());
            self.draft_gen.update(|g| *g += 1);
        }
        if let Some(tx) = self.cmd_tx.get_untracked() {
            self.push_log(LogKind::Info, "→VPS", text.clone());
            let _ = tx.send(ClientCmd::SendEcho(text));
        }
    }

    pub fn send_to_host(self) {
        let mut text = self.draft.get_untracked().trim().to_string();
        if text.is_empty() {
            text = "Проверка связи телефон → VPS → ПК".into();
        } else {
            self.draft.set(String::new());
            self.draft_gen.update(|g| *g += 1);
        }
        if let Some(tx) = self.cmd_tx.get_untracked() {
            self.push_log(LogKind::Info, "→ПК", text.clone());
            let _ = tx.send(ClientCmd::SendToHost(text));
        }
    }
}
