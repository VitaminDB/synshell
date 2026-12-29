use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use syn_courier::relay::net::{read_frame, verify_proof, write_frame};
use syn_courier::relay::{now_ms, random_hex, RELAY_PROTOCOL_VERSION};
use syn_courier::{PeerInfo, PeerRole, RelayFrame};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use crate::RelayConfig;

struct PeerEntry {
    info: PeerInfo,
    tx: mpsc::UnboundedSender<RelayFrame>,
}

struct RelayState {
    token: String,
    max_peers: usize,
    started: Instant,
    peers: RwLock<HashMap<String, PeerEntry>>,
}

impl RelayState {
    fn uptime_s(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    fn peer_list(&self) -> Vec<PeerInfo> {
        let mut list: Vec<PeerInfo> = self
            .peers
            .read()
            .unwrap()
            .values()
            .map(|p| p.info.clone())
            .collect();
        list.sort_by(|a, b| a.connected_ms.cmp(&b.connected_ms).then(a.id.cmp(&b.id)));
        list
    }

    fn broadcast_peers(&self) {
        let frame = RelayFrame::Peers {
            peers: self.peer_list(),
        };
        let peers = self.peers.read().unwrap();
        for p in peers.values() {
            let _ = p.tx.send(frame.clone());
        }
    }

    fn register(&self, info: PeerInfo, tx: mpsc::UnboundedSender<RelayFrame>) -> Result<()> {
        let mut peers = self.peers.write().unwrap();
        if !peers.contains_key(&info.id) && peers.len() >= self.max_peers {
            anyhow::bail!("достигнут предел подключений ({})", self.max_peers);
        }
        peers.insert(info.id.clone(), PeerEntry { info, tx });
        drop(peers);
        self.broadcast_peers();
        Ok(())
    }

    fn unregister(&self, id: &str) {
        let removed = self.peers.write().unwrap().remove(id).is_some();
        if removed {
            self.broadcast_peers();
        }
    }

    fn route_forward(&self, from_id: &str, to: &str, payload: serde_json::Value) -> Result<usize> {
        let peers = self.peers.read().unwrap();
        let frame = RelayFrame::Forward {
            to: to.to_string(),
            from: from_id.to_string(),
            payload,
        };
        let mut sent = 0usize;
        if to.is_empty() || to == "host" {
            for p in peers.values() {
                if p.info.role == PeerRole::Host && p.info.id != from_id {
                    if p.tx.send(frame.clone()).is_ok() {
                        sent += 1;
                    }
                }
            }
        } else if to == "clients" {
            for p in peers.values() {
                if p.info.role == PeerRole::Client && p.info.id != from_id {
                    if p.tx.send(frame.clone()).is_ok() {
                        sent += 1;
                    }
                }
            }
        } else if let Some(target) = peers.get(to) {
            if target.tx.send(frame).is_ok() {
                sent += 1;
            }
        }
        Ok(sent)
    }
}

pub async fn serve(cfg: RelayConfig) -> Result<()> {
    let listener = TcpListener::bind(&cfg.listen)
        .await
        .with_context(|| format!("bind {}", cfg.listen))?;
    tracing::info!("syncourier-relay слушает {}", cfg.listen);

    let state = Arc::new(RelayState {
        token: cfg.token,
        max_peers: cfg.max_peers.max(2),
        started: Instant::now(),
        peers: RwLock::new(HashMap::new()),
    });

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, addr) = accepted?;
                let st = state.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_conn(st, stream, addr).await {
                        tracing::debug!("{addr}: соединение завершено: {e:#}");
                    }
                });
            }
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("получен сигнал остановки");
                break;
            }
        }
    }
    Ok(())
}

async fn handle_conn(state: Arc<RelayState>, mut stream: TcpStream, addr: SocketAddr) -> Result<()> {
    let _ = stream.set_nodelay(true);
    let nonce = random_hex(32);
    let auth_timeout = Duration::from_secs(10);

    tokio::time::timeout(
        auth_timeout,
        write_frame(
            &mut stream,
            &RelayFrame::Challenge {
                nonce: nonce.clone(),
                version: RELAY_PROTOCOL_VERSION,
            },
        ),
    )
    .await
    .context("таймаут отправки challenge")??;

    let first = tokio::time::timeout(auth_timeout, read_frame(&mut stream))
        .await
        .context("таймаут ожидания auth")??
        .context("соединение закрыто до auth")?;

    let (role, device_id, name, proof) = match first {
        RelayFrame::Auth {
            role,
            device_id,
            name,
            proof,
        } => (role, device_id, name, proof),
        _ => {
            let _ = write_frame(
                &mut stream,
                &RelayFrame::AuthErr {
                    reason: "ожидался фрейм auth".into(),
                },
            )
            .await;
            return Ok(());
        }
    };

    let device_id = device_id.trim().to_string();
    let name = if name.trim().is_empty() {
        device_id.clone()
    } else {
        name.trim().to_string()
    };

    if device_id.is_empty() || !verify_proof(&state.token, &nonce, role, &device_id, &proof) {
        tracing::warn!("{addr}: неуспешная авторизация ({device_id})");
        let _ = write_frame(
            &mut stream,
            &RelayFrame::AuthErr {
                reason: "неверный токен".into(),
            },
        )
        .await;
        return Ok(());
    }

    let info = PeerInfo {
        id: device_id.clone(),
        role,
        name: name.clone(),
        addr: addr.ip().to_string(),
        connected_ms: now_ms(),
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<RelayFrame>();
    if let Err(e) = state.register(info.clone(), tx.clone()) {
        let _ = write_frame(
            &mut stream,
            &RelayFrame::AuthErr {
                reason: e.to_string(),
            },
        )
        .await;
        return Ok(());
    }

    tracing::info!(
        "подключён пир {} ({}, {}) с {}",
        info.id,
        info.role.as_str(),
        info.name,
        addr
    );

    let ok_frame = RelayFrame::AuthOk {
        server_version: RELAY_PROTOCOL_VERSION,
        uptime_s: state.uptime_s(),
        peers: state.peer_list(),
    };
    if let Err(e) = write_frame(&mut stream, &ok_frame).await {
        state.unregister(&device_id);
        return Err(e);
    }

    let (mut reader, mut writer) = stream.into_split();
    let writer_task = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if write_frame(&mut writer, &frame).await.is_err() {
                break;
            }
        }
    });

    let read_res: Result<()> = loop {
        match read_frame(&mut reader).await {
            Ok(Some(frame)) => match frame {
                RelayFrame::Ping { seq, ts_ms } => {
                    let _ = tx.send(RelayFrame::Pong {
                        seq,
                        ts_ms,
                        server_ms: now_ms(),
                        uptime_s: state.uptime_s(),
                        peers: state.peer_list(),
                    });
                }
                RelayFrame::Echo { id, text, .. } => {
                    let _ = tx.send(RelayFrame::Echo {
                        id,
                        text,
                        from: "relay".into(),
                    });
                }
                RelayFrame::Forward { to, payload, .. } => {
                    let delivered = state.route_forward(&device_id, &to, payload)?;
                    if delivered == 0 {
                        let _ = tx.send(RelayFrame::Error {
                            message: format!("адресат не в сети: {}", if to.is_empty() { "host" } else { &to }),
                        });
                    }
                }
                _ => {}
            },
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };

    writer_task.abort();
    state.unregister(&device_id);
    tracing::info!("отключён пир {} ({})", info.id, info.name);
    read_res
}
