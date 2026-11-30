mod ble;
mod session;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use owly_radio::injection::{Injection, Settings, hostapd};
use owly_radio::probe;
use owly_radio::quirks::Quirks;
use owly_radio::radio::{Backend, Link};
use owly_radio::rundir::RunDir;
use owly_radio::sys::System;
use syn_netd::{
    AirDropConfig, AirDropDirection, AirDropPeer, AirDropStatus, AirDropTransfer,
    AirDropTransferState,
};
use tokio::sync::{mpsc, oneshot};

use session::{SharedState, browse_peers, first_regular_user, resolve_device_name, run_receiver_loop, send_files};

const RUN_DIR: &str = "/run/synnetd-airdrop";

fn make_settings(station: Option<String>) -> Settings {
    Settings {
        station,
        allow_untested: false,
        reconnect_after: Some(true),
        country: None,
        channels: None,
        aggregation: None,
        tx_rate: None,
        tx_amsdu: false,
        hostapd: hostapd(),
        quirks: Quirks::load(std::path::Path::new("/etc/synnetd/airdrop-drivers.toml"))
            .unwrap_or_else(|_| Quirks::parse("").unwrap()),
        run_dir: RunDir::new(PathBuf::from(RUN_DIR)),
    }
}

enum Cmd {
    Apply {
        cfg: AirDropConfig,
        uid: u32,
        gid: u32,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Browse {
        seconds: u32,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Send {
        peer_id: String,
        paths: Vec<PathBuf>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    StopSession {
        reply: oneshot::Sender<()>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

pub struct AirDropManager {
    shared: Arc<Mutex<SharedState>>,
    tx: mpsc::UnboundedSender<Cmd>,
}

impl AirDropManager {
    pub fn start(initial: AirDropConfig) -> Self {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (_, def_uid, def_gid) = first_regular_user().unwrap_or((PathBuf::from("/tmp"), 0, 0));
        let shared = Arc::new(Mutex::new(SharedState {
            config: initial.clone(),
            owner_uid: def_uid,
            owner_gid: def_gid,
            radio_up: false,
            station: String::new(),
            mode: String::new(),
            channel: 0,
            error: None,
            pending: HashMap::new(),
            peers: Vec::new(),
            transfers: Vec::new(),
            browsing: false,
            next_id: 0,
        }));
        let (tx, rx) = mpsc::unbounded_channel();
        let sh = shared.clone();
        let _ = std::thread::Builder::new().name("airdrop-rt".into()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(actor_loop(sh, rx));
        });
        let mgr = Self { shared, tx };
        mgr.refresh_probe();
        if initial.enabled && initial.discoverable {
            let _ = mgr.apply_config(initial, def_uid, def_gid);
        }
        mgr
    }

    fn refresh_probe(&self) {
        let station_cfg = {
            let s = self.shared.lock().unwrap();
            let st = s.config.station.trim().to_string();
            (!st.is_empty()).then_some(st)
        };
        let settings = make_settings(station_cfg);
        let caps = probe::capabilities(&System, &settings);
        let mut s = self.shared.lock().unwrap();
        s.station = caps.station.unwrap_or_default();
        s.mode = caps.mode.map(|m| format!("{m:?}").to_lowercase()).unwrap_or_default();
        s.channel = caps.channel.unwrap_or(0) as u32;
    }

    pub fn status(&self) -> AirDropStatus {
        let s = self.shared.lock().unwrap();
        AirDropStatus {
            config: s.config.clone(),
            radio_up: s.radio_up,
            station: s.station.clone(),
            mode: s.mode.clone(),
            channel: s.channel,
            error: s.error.clone(),
            pending: s.pending.values().map(|p| p.info.clone()).collect(),
            peers: s.peers.clone(),
            transfers: s.transfers.clone(),
            browsing: s.browsing,
        }
    }

    pub fn apply_config(&self, cfg: AirDropConfig, uid: u32, gid: u32) -> Result<AirDropStatus, String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Apply { cfg, uid, gid, reply })
            .map_err(|_| "airdrop runtime остановлен".to_string())?;
        let res = rx.blocking_recv().map_err(|_| "нет ответа от airdrop".to_string())?;
        res?;
        Ok(self.status())
    }

    pub fn set_discoverable(&self, discoverable: bool, uid: u32, gid: u32) -> Result<AirDropStatus, String> {
        let mut cfg = self.shared.lock().unwrap().config.clone();
        if discoverable && !cfg.enabled {
            cfg.enabled = true;
        }
        cfg.discoverable = discoverable;
        self.apply_config(cfg, uid, gid)
    }

    pub fn respond(&self, id: u64, accept: bool, save_dir: Option<String>, uid: u32, gid: u32) -> Result<AirDropStatus, String> {
        let mut s = self.shared.lock().unwrap();
        if uid >= 1000 {
            s.owner_uid = uid;
            s.owner_gid = gid;
        }
        if let Some(dir) = save_dir.filter(|d| !d.trim().is_empty()) {
            s.config.save_dir = dir;
        }
        if let Some(p) = s.pending.remove(&id) {
            let _ = p.tx.send(accept);
        }
        drop(s);
        Ok(self.status())
    }

    pub fn browse(&self, seconds: u32) -> Result<AirDropStatus, String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Browse { seconds, reply })
            .map_err(|_| "airdrop runtime остановлен".to_string())?;
        let res = rx.blocking_recv().map_err(|_| "нет ответа от airdrop".to_string())?;
        res?;
        Ok(self.status())
    }

    pub fn send(&self, peer_id: String, paths: Vec<String>) -> Result<AirDropStatus, String> {
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Send { peer_id, paths, reply })
            .map_err(|_| "airdrop runtime остановлен".to_string())?;
        let res = rx.blocking_recv().map_err(|_| "нет ответа от airdrop".to_string())?;
        res?;
        Ok(self.status())
    }

    pub fn stop_session(&self) -> AirDropStatus {
        let (reply, rx) = oneshot::channel();
        if self.tx.send(Cmd::StopSession { reply }).is_ok() {
            let _ = rx.blocking_recv();
        }
        self.status()
    }

    pub fn shutdown(&self) {
        let (reply, rx) = oneshot::channel();
        if self.tx.send(Cmd::Shutdown { reply }).is_ok() {
            let _ = rx.blocking_recv();
        }
    }
}

struct ActiveRadio {
    backend: Injection,
    link: Link,
    receiver_stop: Option<oneshot::Sender<()>>,
    temporary: bool,
}

async fn actor_loop(shared: Arc<Mutex<SharedState>>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    let mut recovery = Injection::new(Arc::new(System), make_settings(None));
    let _ = recovery.recover().await;
    drop(recovery);

    let mut active: Option<ActiveRadio> = None;

    while let Some(cmd) = rx.recv().await {
        match cmd {
            Cmd::Apply { cfg, uid, gid, reply } => {
                {
                    let mut s = shared.lock().unwrap();
                    s.config = cfg.clone();
                    if uid >= 1000 {
                        s.owner_uid = uid;
                        s.owner_gid = gid;
                    }
                    s.error = None;
                }
                let want_radio = cfg.enabled && cfg.discoverable;
                let res = if want_radio {
                    ensure_radio(&mut active, &shared, false).await
                } else {
                    teardown_radio(&mut active, &shared).await;
                    Ok(())
                };
                let _ = reply.send(res);
            }
            Cmd::Browse { seconds, reply } => {
                let enabled = shared.lock().unwrap().config.enabled;
                if !enabled {
                    let _ = reply.send(Err("AirDrop выключен в Параметрах".into()));
                    continue;
                }
                if let Err(e) = ensure_radio(&mut active, &shared, true).await {
                    let _ = reply.send(Err(e));
                    continue;
                }
                let Some(a) = active.as_ref() else {
                    let _ = reply.send(Err("радио не поднято".into()));
                    continue;
                };
                let link = a.link.clone();
                let name = resolve_device_name(&shared.lock().unwrap().config);
                shared.lock().unwrap().browsing = true;
                let res = browse_peers(&link, name, seconds).await;
                {
                    let mut s = shared.lock().unwrap();
                    s.browsing = false;
                    match &res {
                        Ok(peers) => {
                            s.peers = peers.clone();
                            s.error = None;
                        }
                        Err(e) => {
                            s.error = Some(e.to_string());
                        }
                    }
                }
                let _ = reply.send(res.map(|_| ()).map_err(|e| e.to_string()));
            }
            Cmd::Send { peer_id, paths, reply } => {
                let enabled = shared.lock().unwrap().config.enabled;
                if !enabled {
                    let _ = reply.send(Err("AirDrop выключен в Параметрах".into()));
                    continue;
                }
                if paths.is_empty() {
                    let _ = reply.send(Err("не выбраны файлы для отправки".into()));
                    continue;
                }
                let peer: Option<AirDropPeer> = {
                    let s = shared.lock().unwrap();
                    s.peers
                        .iter()
                        .find(|p| p.id == peer_id || p.name == peer_id || p.addr == peer_id)
                        .cloned()
                };
                let Some(peer) = peer else {
                    let _ = reply.send(Err("получатель не найден — повторите поиск".into()));
                    continue;
                };
                if let Err(e) = ensure_radio(&mut active, &shared, true).await {
                    let _ = reply.send(Err(e));
                    continue;
                }
                let total_bytes: u64 = paths
                    .iter()
                    .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
                    .sum();
                let file_names: Vec<String> = paths
                    .iter()
                    .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect();
                let (transfer_id, device_name) = {
                    let mut s = shared.lock().unwrap();
                    let id = s.alloc_id();
                    let name = resolve_device_name(&s.config);
                    s.push_transfer(AirDropTransfer {
                        id,
                        direction: AirDropDirection::Outgoing,
                        peer: peer.name.clone(),
                        files: file_names,
                        done_bytes: 0,
                        total_bytes,
                        state: AirDropTransferState::Waiting,
                        saved_paths: Vec::new(),
                        error: None,
                    });
                    (id, name)
                };
                let sh_send = shared.clone();
                tokio::spawn(async move {
                    send_files(peer, paths, device_name, transfer_id, sh_send).await;
                });
                let _ = reply.send(Ok(()));
            }
            Cmd::StopSession { reply } => {
                let drop_it = active.as_ref().is_some_and(|a| a.temporary);
                if drop_it {
                    teardown_radio(&mut active, &shared).await;
                }
                let _ = reply.send(());
            }
            Cmd::Shutdown { reply } => {
                teardown_radio(&mut active, &shared).await;
                let _ = reply.send(());
                break;
            }
        }
    }
}

async fn ensure_radio(
    active: &mut Option<ActiveRadio>,
    shared: &Arc<Mutex<SharedState>>,
    temporary: bool,
) -> Result<(), String> {
    if let Some(a) = active.as_mut() {
        if !temporary {
            a.temporary = false;
            if a.receiver_stop.is_none() {
                let (stop_tx, stop_rx) = oneshot::channel();
                tokio::spawn(run_receiver_loop(a.link.clone(), shared.clone(), stop_rx));
                a.receiver_stop = Some(stop_tx);
            }
        }
        return Ok(());
    }
    let station_cfg = {
        let s = shared.lock().unwrap();
        let st = s.config.station.trim().to_string();
        (!st.is_empty()).then_some(st)
    };
    let settings = make_settings(station_cfg);
    let caps = probe::capabilities(&System, &settings);
    let mut backend = Injection::new(Arc::new(System), settings);
    match backend.up().await {
        Ok(link) => {
            let receiver_stop = if !temporary {
                let (stop_tx, stop_rx) = oneshot::channel();
                tokio::spawn(run_receiver_loop(link.clone(), shared.clone(), stop_rx));
                Some(stop_tx)
            } else {
                None
            };
            {
                let mut s = shared.lock().unwrap();
                s.radio_up = true;
                s.station = caps.station.unwrap_or_default();
                s.mode = caps.mode.map(|m| format!("{m:?}").to_lowercase()).unwrap_or_default();
                s.channel = caps.channel.unwrap_or(0) as u32;
                s.error = None;
            }
            *active = Some(ActiveRadio {
                backend,
                link,
                receiver_stop,
                temporary,
            });
            Ok(())
        }
        Err(e) => {
            let msg = e.to_string();
            let mut s = shared.lock().unwrap();
            s.radio_up = false;
            s.error = Some(msg.clone());
            Err(msg)
        }
    }
}

async fn teardown_radio(active: &mut Option<ActiveRadio>, shared: &Arc<Mutex<SharedState>>) {
    if let Some(mut a) = active.take() {
        if let Some(stop) = a.receiver_stop.take() {
            let _ = stop.send(());
        }
        let _ = a.backend.down().await;
    }
    let mut s = shared.lock().unwrap();
    s.radio_up = false;
    s.browsing = false;
    s.pending.clear();
}
