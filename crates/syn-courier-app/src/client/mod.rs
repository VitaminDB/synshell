use std::time::Duration;

use syn_courier::relay::net::{connect_and_auth, read_frame, write_frame};
use syn_courier::relay::now_ms;
use syn_courier::{PeerInfo, PeerRole, RelayFrame};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum ClientCmd {
    Connect {
        addr: String,
        token: String,
        device_id: String,
        device_name: String,
    },
    Disconnect,
    SendPing,
    SendEcho(String),
    SendToHost(String),
}

#[derive(Debug, Clone)]
pub enum ClientEvent {
    Connecting(String),
    Connected {
        server_version: u32,
        uptime_s: u64,
        peers: Vec<PeerInfo>,
    },
    Disconnected(String),
    Peers(Vec<PeerInfo>),
    Pong {
        seq: u64,
        rtt_ms: u64,
        uptime_s: u64,
        peers: Vec<PeerInfo>,
    },
    Echo {
        id: u64,
        from: String,
        text: String,
    },
    FromPeer {
        from: String,
        text: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
struct ConnParams {
    addr: String,
    token: String,
    device_id: String,
    device_name: String,
}

pub fn spawn_worker(
    mut cmd_rx: mpsc::UnboundedReceiver<ClientCmd>,
    on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
) {
    syngui::async_runtime::spawn(async move {
        let mut active: Option<ConnParams> = None;
        let mut backoff_s = 2u64;
        let mut seq = 1u64;
        let mut echo_id = 1u64;

        loop {
            let Some(params) = active.clone() else {
                match cmd_rx.recv().await {
                    Some(ClientCmd::Connect {
                        addr,
                        token,
                        device_id,
                        device_name,
                    }) => {
                        active = Some(ConnParams {
                            addr,
                            token,
                            device_id,
                            device_name,
                        });
                        backoff_s = 2;
                    }
                    Some(ClientCmd::Disconnect) => {}
                    Some(_) => {
                        on_event(ClientEvent::Error("Сначала подключитесь к серверу".into()));
                    }
                    None => break,
                }
                continue;
            };

            on_event(ClientEvent::Connecting(params.addr.clone()));
            let hs = match connect_and_auth(
                &params.addr,
                &params.token,
                PeerRole::Client,
                &params.device_id,
                &params.device_name,
                Duration::from_secs(8),
            )
            .await
            {
                Ok(h) => h,
                Err(e) => {
                    on_event(ClientEvent::Disconnected(format!("{e:#}")));
                    let sleep = tokio::time::sleep(Duration::from_secs(backoff_s));
                    backoff_s = (backoff_s * 2).min(15);
                    tokio::pin!(sleep);
                    tokio::select! {
                        _ = &mut sleep => {}
                        cmd = cmd_rx.recv() => match cmd {
                            Some(ClientCmd::Disconnect) => {
                                active = None;
                            }
                            Some(ClientCmd::Connect { addr, token, device_id, device_name }) => {
                                active = Some(ConnParams { addr, token, device_id, device_name });
                                backoff_s = 2;
                            }
                            None => break,
                            _ => {}
                        }
                    }
                    continue;
                }
            };

            backoff_s = 2;
            on_event(ClientEvent::Connected {
                server_version: hs.server_version,
                uptime_s: hs.uptime_s,
                peers: hs.peers,
            });

            let (mut reader, mut writer) = hs.stream.into_split();
            let init_seq = seq;
            seq += 1;
            let _ = write_frame(
                &mut writer,
                &RelayFrame::Ping {
                    seq: init_seq,
                    ts_ms: now_ms(),
                },
            )
            .await;

            let mut ticker = tokio::time::interval(Duration::from_secs(15));
            ticker.tick().await;

            let disconnect_reason: String = loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let s = seq;
                        seq += 1;
                        if let Err(e) = write_frame(&mut writer, &RelayFrame::Ping { seq: s, ts_ms: now_ms() }).await {
                            break format!("ошибка отправки ping: {e}");
                        }
                    }
                    frame = read_frame(&mut reader) => {
                        match frame {
                            Ok(Some(RelayFrame::Pong { seq, ts_ms, uptime_s, peers, .. })) => {
                                let rtt_ms = now_ms().saturating_sub(ts_ms);
                                on_event(ClientEvent::Pong { seq, rtt_ms, uptime_s, peers });
                            }
                            Ok(Some(RelayFrame::Peers { peers })) => {
                                on_event(ClientEvent::Peers(peers));
                            }
                            Ok(Some(RelayFrame::Echo { id, from, text })) => {
                                on_event(ClientEvent::Echo { id, from, text });
                            }
                            Ok(Some(RelayFrame::Forward { from, payload, .. })) => {
                                let text = payload
                                    .get("text")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                                    .unwrap_or_else(|| payload.to_string());
                                on_event(ClientEvent::FromPeer { from, text });
                            }
                            Ok(Some(RelayFrame::Error { message })) => {
                                on_event(ClientEvent::Error(message));
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => break "сервер закрыл соединение".into(),
                            Err(e) => break format!("обрыв связи: {e}"),
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(ClientCmd::Disconnect) => {
                                active = None;
                                break "отключено пользователем".into();
                            }
                            Some(ClientCmd::Connect { addr, token, device_id, device_name }) => {
                                active = Some(ConnParams { addr, token, device_id, device_name });
                                backoff_s = 2;
                                break "переподключение".into();
                            }
                            Some(ClientCmd::SendPing) => {
                                let s = seq;
                                seq += 1;
                                if let Err(e) = write_frame(&mut writer, &RelayFrame::Ping { seq: s, ts_ms: now_ms() }).await {
                                    break format!("ошибка отправки ping: {e}");
                                }
                            }
                            Some(ClientCmd::SendEcho(text)) => {
                                let id = echo_id;
                                echo_id += 1;
                                let frame = RelayFrame::Echo {
                                    id,
                                    text,
                                    from: params.device_id.clone(),
                                };
                                if let Err(e) = write_frame(&mut writer, &frame).await {
                                    break format!("ошибка отправки echo: {e}");
                                }
                            }
                            Some(ClientCmd::SendToHost(text)) => {
                                let frame = RelayFrame::Forward {
                                    to: "host".into(),
                                    from: params.device_id.clone(),
                                    payload: serde_json::json!({
                                        "kind": "ping_text",
                                        "text": text,
                                        "at_ms": now_ms(),
                                    }),
                                };
                                if let Err(e) = write_frame(&mut writer, &frame).await {
                                    break format!("ошибка отправки на ПК: {e}");
                                }
                            }
                            None => return,
                        }
                    }
                }
            };

            on_event(ClientEvent::Disconnected(disconnect_reason));
        }
    });
}
