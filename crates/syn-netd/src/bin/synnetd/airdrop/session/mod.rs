use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::net::SocketAddrV6;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owly_airdrop::driver::mdns::Mdns;
use owly_airdrop::driver::receiver::{Options, Receiver, ReceiverEvent};
use owly_airdrop::driver::sender::{Event as SendEvent, Payload, Sender};
use owly_airdrop::driver::tls::Identity;
use owly_airdrop::proto::mdns::{self, BrowseEvent, RECEIVER_FLAGS, SUPPORTS_DVZIP, Service};
use owly_airdrop::proto::messages::Offer;
use owly_airdrop::proto::receiver::Config as ReceiverConfig;
use owly_airdrop::proto::sender::{self, Outcome};
use owly_radio::radio::{Announce, Link};
use syn_netd::{
    AirDropConfig, AirDropDirection, AirDropIncoming, AirDropPeer, AirDropTransfer,
    AirDropTransferState,
};
use tokio::sync::oneshot;

const AIRDROP_PORT: u16 = 8770;
const RECEIVE_PORT: u16 = 8771;
const IDENTITY_DIR: &str = "/var/lib/synnetd/airdrop";

pub struct PendingAnswer {
    pub tx: oneshot::Sender<bool>,
    pub info: AirDropIncoming,
}

pub struct SharedState {
    pub config: AirDropConfig,
    pub owner_uid: u32,
    pub owner_gid: u32,
    pub radio_up: bool,
    pub station: String,
    pub mode: String,
    pub channel: u32,
    pub error: Option<String>,
    pub pending: HashMap<u64, PendingAnswer>,
    pub peers: Vec<AirDropPeer>,
    pub transfers: Vec<AirDropTransfer>,
    pub browsing: bool,
    pub next_id: u64,
}

impl SharedState {
    pub fn alloc_id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        self.next_id
    }

    pub fn push_transfer(&mut self, t: AirDropTransfer) {
        self.transfers.insert(0, t);
        if self.transfers.len() > 20 {
            self.transfers.truncate(20);
        }
    }

    pub fn update_transfer(&mut self, id: u64, f: impl FnOnce(&mut AirDropTransfer)) {
        if let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) {
            f(t);
        }
    }
}

pub fn random_service_id() -> std::io::Result<String> {
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(mdns::service_id(bytes))
}

pub fn resolve_device_name(cfg: &AirDropConfig) -> String {
    if !cfg.device_name.trim().is_empty() {
        return cfg.device_name.trim().to_string();
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "SynShell".into())
}

pub fn resolve_save_dir(cfg: &AirDropConfig, uid: u32) -> PathBuf {
    if !cfg.save_dir.trim().is_empty() {
        return PathBuf::from(cfg.save_dir.trim());
    }
    if let Some(home) = user_home(uid) {
        return home.join("Downloads");
    }
    if let Some((home, _, _)) = first_regular_user() {
        return home.join("Downloads");
    }
    PathBuf::from("/tmp")
}

pub fn user_home(uid: u32) -> Option<PathBuf> {
    if uid == 0 {
        return None;
    }
    let content = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in content.lines() {
        let cols: Vec<&str> = line.split(':').collect();
        if cols.len() >= 6 && cols[2].parse::<u32>().ok() == Some(uid) {
            return Some(PathBuf::from(cols[5]));
        }
    }
    None
}

pub fn first_regular_user() -> Option<(PathBuf, u32, u32)> {
    let content = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in content.lines() {
        let cols: Vec<&str> = line.split(':').collect();
        if cols.len() >= 6 {
            let uid = cols[2].parse::<u32>().ok()?;
            let gid = cols[3].parse::<u32>().ok()?;
            if (1000..60000).contains(&uid) && Path::new(cols[5]).is_dir() {
                return Some((PathBuf::from(cols[5]), uid, gid));
            }
        }
    }
    None
}

pub fn chown_recursive(path: &Path, uid: u32, gid: u32) {
    if uid == 0 {
        return;
    }
    if let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) {
        unsafe {
            libc::chown(cpath.as_ptr(), uid, gid);
        }
    }
    if path.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                chown_recursive(&entry.path(), uid, gid);
            }
        }
    }
}

fn burst(announce: Option<Announce>) -> Option<mdns::Burst> {
    let a = announce?;
    Some(mdns::Burst {
        count: a.count,
        interval: a.interval,
        pause: a.pause,
    })
}

pub async fn run_receiver_loop(
    link: Link,
    shared: Arc<Mutex<SharedState>>,
    mut stop_rx: oneshot::Receiver<()>,
) {
    let (name, dir, uid, gid) = {
        let s = shared.lock().unwrap();
        let (uid, gid) = if s.owner_uid >= 1000 {
            (s.owner_uid, s.owner_gid)
        } else if let Some((_, u, g)) = first_regular_user() {
            (u, g)
        } else {
            (0, 0)
        };
        (resolve_device_name(&s.config), resolve_save_dir(&s.config, uid), uid, gid)
    };
    let _ = std::fs::create_dir_all(&dir);
    chown_recursive(&dir, uid, gid);

    let identity = match Identity::load_or_generate(Path::new(IDENTITY_DIR)) {
        Ok(id) => id,
        Err(e) => {
            shared.lock().unwrap().error = Some(format!("TLS: {e}"));
            return;
        }
    };
    let mut rcfg = ReceiverConfig::new(name.clone());
    rcfg.model_name = "Linux".into();
    let addr = SocketAddrV6::new(link.addr, RECEIVE_PORT, 0, link.index);
    let (receiver, mut events) = match Receiver::bind(addr, &identity, Options::new(rcfg, dir.clone())).await {
        Ok(v) => v,
        Err(e) => {
            shared.lock().unwrap().error = Some(format!("AirDrop bind: {e}"));
            return;
        }
    };
    let server_task = tokio::spawn(receiver.run());

    let service_id = match random_service_id() {
        Ok(id) => id,
        Err(e) => {
            shared.lock().unwrap().error = Some(format!("mDNS id: {e}"));
            server_task.abort();
            return;
        }
    };
    let service = Service {
        instance: service_id.clone(),
        host: format!("synshell-{service_id}"),
        port: RECEIVE_PORT,
        addr: link.addr,
        flags: RECEIVER_FLAGS | SUPPORTS_DVZIP,
    };
    let _reg = match Mdns::new(link.index).with_burst(burst(link.announce)).register(service).await {
        Ok(r) => Some(r),
        Err(e) => {
            tracing::warn!("airdrop mDNS register: {e}");
            None
        }
    };

    let mut active_sender: Option<(u64, String, Vec<String>, u64)> = None;

    loop {
        let ev = tokio::select! {
            _ = &mut stop_rx => break,
            ev = events.recv() => match ev {
                Some(e) => e,
                None => break,
            }
        };
        match ev {
            ReceiverEvent::Discovered { .. } => {}
            ReceiverEvent::Request(request) => {
                let sender_name = request.ask.sender_computer_name.clone();
                let (files, total_bytes) = match &request.ask.offer {
                    Offer::Files(fs) => {
                        let names = fs.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
                        let total = fs.iter().filter_map(|f| f.size).sum::<u64>();
                        (names, total)
                    }
                    Offer::Urls(us) => (us.clone(), 0),
                };
                let (auto_accept, req_id) = {
                    let mut s = shared.lock().unwrap();
                    let id = s.alloc_id();
                    (s.config.auto_accept, id)
                };
                active_sender = Some((req_id, sender_name.clone(), files.clone(), total_bytes));
                if auto_accept {
                    {
                        let mut s = shared.lock().unwrap();
                        s.push_transfer(AirDropTransfer {
                            id: req_id,
                            direction: AirDropDirection::Incoming,
                            peer: sender_name,
                            files,
                            done_bytes: 0,
                            total_bytes,
                            state: AirDropTransferState::Running,
                            saved_paths: Vec::new(),
                            error: None,
                        });
                    }
                    request.accept();
                    continue;
                }
                let (tx, rx) = oneshot::channel();
                {
                    let mut s = shared.lock().unwrap();
                    s.pending.insert(
                        req_id,
                        PendingAnswer {
                            tx,
                            info: AirDropIncoming {
                                id: req_id,
                                sender: sender_name.clone(),
                                files: files.clone(),
                                total_bytes,
                            },
                        },
                    );
                }
                let shared_wait = shared.clone();
                tokio::spawn(async move {
                    let decision = tokio::time::timeout(Duration::from_secs(45), rx).await;
                    shared_wait.lock().unwrap().pending.remove(&req_id);
                    match decision {
                        Ok(Ok(true)) => {
                            shared_wait.lock().unwrap().push_transfer(AirDropTransfer {
                                id: req_id,
                                direction: AirDropDirection::Incoming,
                                peer: sender_name,
                                files,
                                done_bytes: 0,
                                total_bytes,
                                state: AirDropTransferState::Running,
                                saved_paths: Vec::new(),
                                error: None,
                            });
                            request.accept();
                        }
                        _ => {
                            request.decline();
                        }
                    }
                });
            }
            ReceiverEvent::Withdrawn { .. } => {
                if let Some((id, _, _, _)) = active_sender.take() {
                    let mut s = shared.lock().unwrap();
                    s.pending.remove(&id);
                    s.update_transfer(id, |t| t.state = AirDropTransferState::Declined);
                }
            }
            ReceiverEvent::Urls { urls, .. } => {
                if let Some((id, _, _, _)) = active_sender.take() {
                    let mut s = shared.lock().unwrap();
                    s.update_transfer(id, |t| {
                        t.state = AirDropTransferState::Done;
                        t.saved_paths = urls;
                    });
                }
            }
            ReceiverEvent::Received { paths, .. } => {
                for p in &paths {
                    chown_recursive(p, uid, gid);
                }
                let saved: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                if let Some((id, _, _, total)) = active_sender.take() {
                    let mut s = shared.lock().unwrap();
                    s.update_transfer(id, |t| {
                        t.state = AirDropTransferState::Done;
                        t.done_bytes = total;
                        t.saved_paths = saved;
                    });
                }
            }
            ReceiverEvent::Failed { reason, .. } => {
                if let Some((id, _, _, _)) = active_sender.take() {
                    let mut s = shared.lock().unwrap();
                    s.update_transfer(id, |t| {
                        t.state = AirDropTransferState::Failed;
                        t.error = Some(reason);
                    });
                }
            }
        }
    }
    server_task.abort();
}

pub async fn browse_peers(
    link: &Link,
    device_name: String,
    seconds: u32,
) -> std::io::Result<Vec<AirDropPeer>> {
    let _adv = super::ble::start_wake_advert().await;
    let sender = Sender::new(sender::Config::new(device_name, random_service_id()?))?;
    let limit = Duration::from_secs(seconds.clamp(2, 20) as u64);
    let deadline = tokio::time::Instant::now() + limit;
    let found: Arc<Mutex<HashMap<String, AirDropPeer>>> = Arc::new(Mutex::new(HashMap::new()));

    let found_peers = found.clone();
    let peers_rx = link.peers.clone();
    let index = link.index;
    let peer_task = async {
        let mut answered = HashSet::new();
        while tokio::time::Instant::now() < deadline {
            let macs: Vec<_> = peers_rx.borrow().iter().map(|p| p.mac).collect();
            for mac in macs {
                if answered.contains(&mac) {
                    continue;
                }
                let addr = SocketAddrV6::new(mac.link_local(), AIRDROP_PORT, 0, index);
                let wait = deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .min(Duration::from_secs(3));
                if let Ok(Ok(Some(rec))) = tokio::time::timeout(wait, sender.discover(addr)).await {
                    answered.insert(mac);
                    let id = mac.to_string();
                    found_peers.lock().unwrap().insert(
                        addr.to_string(),
                        AirDropPeer {
                            id,
                            name: rec.computer_name,
                            addr: addr.to_string(),
                            flags: RECEIVER_FLAGS | SUPPORTS_DVZIP,
                        },
                    );
                }
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    };

    let found_mdns = found.clone();
    let mdns_task = async {
        let Ok(mut browse) = Mdns::new(index).browse().await else {
            return;
        };
        while tokio::time::Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(ev)) = tokio::time::timeout(rem, browse.events.recv()).await else {
                break;
            };
            if let BrowseEvent::Found(svc) = ev {
                let addr = SocketAddrV6::new(svc.addr, svc.port, 0, index);
                let wait = deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .min(Duration::from_secs(3));
                if let Ok(Ok(Some(rec))) = tokio::time::timeout(wait, sender.discover(addr)).await {
                    found_mdns.lock().unwrap().insert(
                        addr.to_string(),
                        AirDropPeer {
                            id: svc.instance,
                            name: rec.computer_name,
                            addr: addr.to_string(),
                            flags: svc.flags,
                        },
                    );
                }
            }
        }
    };

    tokio::join!(peer_task, mdns_task);
    let mut list: Vec<AirDropPeer> = found.lock().unwrap().values().cloned().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

pub async fn send_files(
    peer: AirDropPeer,
    paths: Vec<PathBuf>,
    device_name: String,
    transfer_id: u64,
    shared: Arc<Mutex<SharedState>>,
) {
    let _adv = super::ble::start_wake_advert().await;
    let addr: SocketAddrV6 = match peer.addr.parse() {
        Ok(a) => a,
        Err(e) => {
            shared.lock().unwrap().update_transfer(transfer_id, |t| {
                t.state = AirDropTransferState::Failed;
                t.error = Some(format!("адрес: {e}"));
            });
            return;
        }
    };
    let sender = match random_service_id().and_then(|id| Sender::new(sender::Config::new(device_name, id))) {
        Ok(s) => s,
        Err(e) => {
            shared.lock().unwrap().update_transfer(transfer_id, |t| {
                t.state = AirDropTransferState::Failed;
                t.error = Some(e.to_string());
            });
            return;
        }
    };
    let payload = Payload::Files(paths);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sh_prog = shared.clone();
    let prog_task = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match ev {
                SendEvent::Accepted => {
                    sh_prog.lock().unwrap().update_transfer(transfer_id, |t| {
                        t.state = AirDropTransferState::Running;
                    });
                }
                SendEvent::Progress(p) => {
                    sh_prog.lock().unwrap().update_transfer(transfer_id, |t| {
                        t.state = AirDropTransferState::Running;
                        t.done_bytes = p.sent;
                        t.total_bytes = p.total;
                    });
                }
            }
        }
    });

    let res = sender.send(addr, &payload, peer.flags, Some(tx)).await;
    let _ = prog_task.await;
    let mut s = shared.lock().unwrap();
    s.update_transfer(transfer_id, |t| match res {
        Ok(Outcome::Delivered) => {
            t.state = AirDropTransferState::Done;
            t.done_bytes = t.total_bytes;
        }
        Ok(Outcome::Declined) => {
            t.state = AirDropTransferState::Declined;
        }
        Ok(Outcome::Failed(reason)) => {
            t.state = AirDropTransferState::Failed;
            t.error = Some(reason);
        }
        Err(e) => {
            t.state = AirDropTransferState::Failed;
            t.error = Some(e.to_string());
        }
    });
}
