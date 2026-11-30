use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Request, request, request_timeout};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct AirDropConfig {
    pub enabled: bool,
    pub discoverable: bool,
    pub save_dir: String,
    pub auto_accept: bool,
    pub device_name: String,
    pub station: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AirDropIncoming {
    pub id: u64,
    pub sender: String,
    pub files: Vec<String>,
    pub total_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AirDropPeer {
    pub id: String,
    pub name: String,
    pub addr: String,
    pub flags: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AirDropDirection {
    #[default]
    Incoming,
    Outgoing,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AirDropTransferState {
    #[default]
    Waiting,
    Running,
    Done,
    Declined,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AirDropTransfer {
    pub id: u64,
    pub direction: AirDropDirection,
    pub peer: String,
    pub files: Vec<String>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub state: AirDropTransferState,
    #[serde(default)]
    pub saved_paths: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AirDropStatus {
    pub config: AirDropConfig,
    pub radio_up: bool,
    pub station: String,
    pub mode: String,
    pub channel: u32,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub pending: Vec<AirDropIncoming>,
    #[serde(default)]
    pub peers: Vec<AirDropPeer>,
    #[serde(default)]
    pub transfers: Vec<AirDropTransfer>,
    pub browsing: bool,
}

pub fn default_save_dir() -> String {
    if let Ok(home) = std::env::var("HOME") {
        let p = std::path::PathBuf::from(&home).join("Downloads");
        return p.to_string_lossy().into_owned();
    }
    "/tmp".into()
}

pub fn status() -> std::io::Result<AirDropStatus> {
    request(&Request::AirDropStatus)?
        .airdrop
        .ok_or_else(|| std::io::Error::other("служба без поддержки AirDrop (обновите synnetd)"))
}

pub fn set_config(config: AirDropConfig) -> std::io::Result<AirDropStatus> {
    request_timeout(&Request::AirDropSetConfig { config }, Duration::from_secs(20))?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}

pub fn set_discoverable(discoverable: bool) -> std::io::Result<AirDropStatus> {
    request_timeout(&Request::AirDropSetDiscoverable { discoverable }, Duration::from_secs(20))?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}

pub fn respond(id: u64, accept: bool, save_dir: Option<String>) -> std::io::Result<AirDropStatus> {
    request(&Request::AirDropRespond { id, accept, save_dir })?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}

pub fn browse(seconds: u32) -> std::io::Result<AirDropStatus> {
    request_timeout(&Request::AirDropBrowse { seconds }, Duration::from_secs(20))?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}

pub fn send(peer: String, paths: Vec<String>) -> std::io::Result<AirDropStatus> {
    request_timeout(&Request::AirDropSend { peer, paths }, Duration::from_secs(20))?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}

pub fn stop_session() -> std::io::Result<AirDropStatus> {
    request_timeout(&Request::AirDropStopSession, Duration::from_secs(20))?
        .airdrop
        .ok_or_else(|| std::io::Error::other("пустой ответ AirDrop"))
}
