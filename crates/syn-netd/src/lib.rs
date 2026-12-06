use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub mod airdrop;
pub mod vpn;

pub use airdrop::{
    AirDropConfig, AirDropDirection, AirDropIncoming, AirDropPeer, AirDropStatus, AirDropTransfer,
    AirDropTransferState,
};
pub use vpn::{
    bypass_iface_mark, domain_matches, normalize_target, parse_target, root_domain, ParsedTarget,
    RouteRule, VpnConfig, VpnMode, VpnRule, VpnTunnel,
};

pub const SOCKET: &str = "/run/synnetd.sock";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Primary,
    Both,
}

#[derive(Clone, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum AppPolicy {
    Primary,
    Both,
    Iface(String),
    Block,
}

impl AppPolicy {
    pub fn id(&self) -> String {
        match self {
            AppPolicy::Primary => "primary".into(),
            AppPolicy::Both => "both".into(),
            AppPolicy::Iface(i) => format!("iface:{i}"),
            AppPolicy::Block => "block".into(),
        }
    }

    pub fn from_id(s: &str) -> Option<AppPolicy> {
        match s {
            "primary" => Some(AppPolicy::Primary),
            "both" => Some(AppPolicy::Both),
            "block" => Some(AppPolicy::Block),
            _ => s.strip_prefix("iface:").filter(|i| valid_iface(i)).map(|i| AppPolicy::Iface(i.to_string())),
        }
    }

    pub fn cgroup_name(&self) -> String {
        match self {
            AppPolicy::Primary => "synnet-primary".into(),
            AppPolicy::Both => "synnet-both".into(),
            AppPolicy::Iface(i) => format!("synnet-if-{i}"),
            AppPolicy::Block => "synnet-block".into(),
        }
    }

    pub fn from_cgroup_name(s: &str) -> Option<AppPolicy> {
        match s.strip_prefix("synnet-")? {
            "primary" => Some(AppPolicy::Primary),
            "both" => Some(AppPolicy::Both),
            "block" => Some(AppPolicy::Block),
            x => x.strip_prefix("if-").filter(|i| valid_iface(i)).map(|i| AppPolicy::Iface(i.to_string())),
        }
    }
}

pub fn valid_iface(s: &str) -> bool {
    !s.is_empty() && s.len() <= 15 && s.bytes().all(|b| b.is_ascii_graphic() && b != b'/' && b != b':')
}

pub fn iface_mark(iface: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in iface.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    0x5360_0000 | (h & 0x000f_ffff)
}

impl Serialize for AppPolicy {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.id())
    }
}

impl<'de> Deserialize<'de> for AppPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        AppPolicy::from_id(&s).ok_or_else(|| serde::de::Error::custom(format!("неизвестный выбор «{s}»")))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub mode: Mode,
    pub primary: String,
    pub apps: BTreeMap<String, AppPolicy>,
    pub vpn: VpnConfig,
    pub usb_dhcp: bool,
    pub usb_devices: BTreeMap<String, UsbDecision>,
    pub traffic: TrafficConfig,
    pub limits: BTreeMap<String, Limit>,
    pub uplink_limits: BTreeMap<String, Limit>,
    pub airdrop: AirDropConfig,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Limit {
    pub down_kbps: u32,
    pub up_kbps: u32,
}

impl Limit {
    pub fn is_none(&self) -> bool {
        self.down_kbps == 0 && self.up_kbps == 0
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: Mode::Primary,
            primary: String::new(),
            apps: BTreeMap::new(),
            vpn: VpnConfig::default(),
            usb_dhcp: true,
            usb_devices: BTreeMap::new(),
            traffic: TrafficConfig::default(),
            limits: BTreeMap::new(),
            uplink_limits: BTreeMap::new(),
            airdrop: AirDropConfig::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TrafficConfig {
    pub enabled: bool,
    pub log_mb: u32,
    pub days: u32,
    pub hostnames: bool,
    pub notify_new: bool,
}

impl Default for TrafficConfig {
    fn default() -> Self {
        TrafficConfig { enabled: true, log_mb: 64, days: 400, hostnames: true, notify_new: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct NewApp {
    pub app: String,
    pub uid: u32,
    #[serde(default)]
    pub comm: String,
    pub at: u64,
    #[serde(default)]
    pub remote: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Uplink {
    pub iface: String,
    pub kind: String,
    pub ipv4: Option<String>,
    pub gateway4: Option<String>,
    pub ipv6: bool,
    pub metric: u32,
    pub primary: bool,
    pub dhcp_by_synnetd: bool,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[serde(rename_all = "snake_case")]
pub enum UsbChoice {
    Modem,
    No,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UsbDecision {
    pub choice: UsbChoice,
    #[serde(default)]
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct UsbModem {
    pub key: String,
    pub iface: String,
    pub name: String,
    pub driver: String,
    pub choice: Option<UsbChoice>,
    pub managed_elsewhere: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AppRunning {
    pub app: String,
    pub policy: String,
    pub processes: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub config: Config,
    pub uplinks: Vec<Uplink>,
    #[serde(default)]
    pub vpn: Option<VpnTunnel>,
    pub active: bool,
    pub note: Option<String>,
    pub running: Vec<AppRunning>,
    pub can_edit: bool,
    #[serde(default)]
    pub usb_modems: Vec<UsbModem>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    SetConfig { config: Config },
    Traffic,
    Connections { query: ConnQuery },
    Usage { from: String, to: String },
    ClearTraffic,
    AirDropStatus,
    AirDropSetConfig { config: AirDropConfig },
    AirDropSetDiscoverable { discoverable: bool },
    AirDropRespond { id: u64, accept: bool, save_dir: Option<String> },
    AirDropBrowse { seconds: u32 },
    AirDropSend { peer: String, paths: Vec<String> },
    AirDropStopSession,
}

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Response {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic: Option<Traffic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connections: Option<Vec<Conn>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Vec<DayUsage>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub airdrop: Option<AirDropStatus>,
}

pub const APP_SYSTEM: &str = "";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AppTraffic {
    pub app: String,
    #[serde(default)]
    pub comm: String,
    pub uid: u32,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_today: u64,
    pub tx_today: u64,
    pub active: u32,
    #[serde(default)]
    pub conns_today: u32,
    #[serde(default)]
    pub ifaces: Vec<(String, u64, u64)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Traffic {
    pub enabled: bool,
    #[serde(default)]
    pub error: Option<String>,
    pub apps: Vec<AppTraffic>,
    #[serde(default)]
    pub log_bytes: u64,
    #[serde(default)]
    pub log_limit: u64,
    #[serde(default)]
    pub log_since: Option<u64>,
    #[serde(default)]
    pub dns: bool,
    #[serde(default)]
    pub all_users: bool,
    #[serde(default)]
    pub new_apps: Vec<NewApp>,
    #[serde(default)]
    pub notify_new: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Conn {
    #[serde(rename = "t")]
    pub start: u64,
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    #[serde(rename = "a")]
    pub app: String,
    #[serde(rename = "c", default)]
    pub comm: String,
    #[serde(rename = "p", default)]
    pub pid: i32,
    #[serde(rename = "u", default)]
    pub uid: u32,
    #[serde(rename = "pr")]
    pub proto: String,
    #[serde(rename = "r")]
    pub remote: String,
    #[serde(rename = "po", default)]
    pub port: u16,
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(rename = "i", default)]
    pub iface: String,
    #[serde(default)]
    pub rx: u64,
    #[serde(default)]
    pub tx: u64,
    #[serde(rename = "in", default, skip_serializing_if = "std::ops::Not::not")]
    pub incoming: bool,
    #[serde(rename = "m", default, skip_serializing_if = "is_zero")]
    pub more: u32,
    #[serde(rename = "x", default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ConnQuery {
    pub app: Option<String>,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub text: String,
    pub active_only: bool,
    pub limit: u32,
}

impl Default for ConnQuery {
    fn default() -> Self {
        ConnQuery { app: None, from: None, to: None, text: String::new(), active_only: false, limit: 2000 }
    }
}

impl Conn {
    pub fn matches(&self, q: &ConnQuery) -> bool {
        if q.app.as_ref().is_some_and(|a| *a != self.app) {
            return false;
        }
        if q.active_only && self.end.is_some() {
            return false;
        }
        if q.from.is_some_and(|f| self.end.unwrap_or(u64::MAX) < f) || q.to.is_some_and(|t| self.start > t) {
            return false;
        }
        let text = q.text.trim().to_lowercase();
        if !text.is_empty() {
            let hay = format!(
                "{} {} {} {} {} {} {}",
                self.remote,
                self.port,
                self.host.as_deref().unwrap_or(""),
                self.comm,
                self.iface,
                self.app,
                self.also.join(" ")
            )
            .to_lowercase();
            if !text.split_whitespace().all(|w| hay.contains(w)) {
                return false;
            }
        }
        true
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct UsageRow {
    pub app: String,
    pub uid: u32,
    pub iface: String,
    pub rx: u64,
    pub tx: u64,
    #[serde(default)]
    pub hours: Vec<u64>,
    #[serde(default)]
    pub conns: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DayUsage {
    pub day: String,
    pub rows: Vec<UsageRow>,
}

pub fn installed() -> bool {
    Path::new("/usr/bin/synnetd").exists() || Path::new("/usr/lib/systemd/system/synnetd.service").exists()
}

pub fn request(req: &Request) -> std::io::Result<Response> {
    request_timeout(req, Duration::from_secs(5))
}

pub fn request_timeout(req: &Request, timeout: Duration) -> std::io::Result<Response> {
    let path = std::env::var("SYNNETD_SOCKET").unwrap_or_else(|_| SOCKET.to_string());
    let mut s = UnixStream::connect(path)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    s.write_all(line.as_bytes())?;
    let mut out = String::new();
    BufReader::new(s).read_line(&mut out)?;
    let r: Response = serde_json::from_str(&out)?;
    if !r.ok {
        return Err(std::io::Error::other(r.error.unwrap_or_default()));
    }
    Ok(r)
}

pub fn status() -> std::io::Result<Status> {
    request(&Request::Status)?.status.ok_or_else(|| std::io::Error::other("пустой ответ"))
}

pub fn set_config(config: Config) -> std::io::Result<Status> {
    request(&Request::SetConfig { config })?.status.ok_or_else(|| std::io::Error::other("пустой ответ"))
}

pub fn traffic() -> std::io::Result<Traffic> {
    request(&Request::Traffic)?.traffic.ok_or_else(|| std::io::Error::other("служба без учёта трафика (обновите synnetd)"))
}

pub fn connections(query: ConnQuery) -> std::io::Result<Vec<Conn>> {
    request(&Request::Connections { query })?.connections.ok_or_else(|| std::io::Error::other("служба без учёта трафика (обновите synnetd)"))
}

pub fn usage(from: &str, to: &str) -> std::io::Result<Vec<DayUsage>> {
    request(&Request::Usage { from: from.into(), to: to.into() })?.usage.ok_or_else(|| std::io::Error::other("служба без учёта трафика (обновите synnetd)"))
}

pub fn set_app_policy(app: &str, policy: Option<AppPolicy>) -> std::io::Result<Status> {
    let mut c = status()?.config;
    match policy {
        Some(p) => {
            if p == AppPolicy::Block {
                c.vpn.apps.remove(app);
            }
            c.apps.insert(app.to_string(), p);
        }
        None => {
            c.apps.remove(app);
        }
    }
    set_config(c)
}

pub fn set_vpn_mode(mode: VpnMode) -> std::io::Result<Status> {
    let mut c = status()?.config;
    c.vpn.mode = mode;
    set_config(c)
}

pub fn set_vpn_uplink(iface: &str) -> std::io::Result<Status> {
    let mut c = status()?.config;
    c.vpn.uplink = iface.to_string();
    set_config(c)
}

pub fn set_app_vpn(app: &str, rule: Option<VpnRule>) -> std::io::Result<Status> {
    let mut c = status()?.config;
    match rule {
        Some(r) => {
            if c.apps.get(app) == Some(&AppPolicy::Block) {
                c.apps.remove(app);
            }
            c.vpn.apps.insert(app.to_string(), r);
        }
        None => {
            c.vpn.apps.remove(app);
        }
    }
    set_config(c)
}

pub fn set_route_rule(target: &str, rule: Option<RouteRule>) -> std::io::Result<Status> {
    let key = normalize_target(target).ok_or_else(|| std::io::Error::other("укажите домен, IP-адрес или подсеть"))?;
    let mut c = status()?.config;
    match rule {
        Some(r) => {
            c.vpn.routes.insert(key, r);
        }
        None => {
            c.vpn.routes.remove(&key);
            c.vpn.routes.remove(target.trim());
        }
    }
    set_config(c)
}

pub fn set_uplink_limit(iface: &str, limit: Limit) -> std::io::Result<Status> {
    let mut c = status()?.config;
    if limit.is_none() {
        c.uplink_limits.remove(iface);
    } else {
        c.uplink_limits.insert(iface.to_string(), limit);
    }
    set_config(c)
}

pub fn set_app_limit(app: &str, limit: Limit) -> std::io::Result<Status> {
    let mut c = status()?.config;
    if limit.is_none() {
        c.limits.remove(app);
    } else {
        c.limits.insert(app.to_string(), limit);
    }
    set_config(c)
}

pub fn clear_traffic() -> std::io::Result<()> {
    request(&Request::ClearTraffic).map(|_| ())
}

pub fn set_usb_choice(key: &str, name: &str, choice: Option<UsbChoice>) -> std::io::Result<Status> {
    let mut c = status()?.config;
    match choice {
        Some(choice) => {
            c.usb_devices.insert(key.to_string(), UsbDecision { choice, name: name.to_string() });
        }
        None => {
            c.usb_devices.remove(key);
        }
    }
    set_config(c)
}

pub fn program_matches(rule: &str, exe: &str, comm: &str, argv: &[String]) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    if rule.contains('/') {
        return rule == exe || argv.first().is_some_and(|a| a == rule) || argv.get(1).is_some_and(|a| a == rule);
    }
    if rule == base(exe) || rule == comm || (comm.len() == 15 && rule.starts_with(comm)) {
        return true;
    }
    if argv.first().is_some_and(|a| base(a) == rule) {
        return true;
    }
    let interp = ["python", "python3", "perl", "ruby", "node", "java", "bash", "sh", "mono", "dotnet"];
    if interp.iter().any(|i| base(exe).starts_with(i)) {
        if let Some(script) = argv.iter().skip(1).find(|a| !a.starts_with('-')) {
            return base(script) == rule;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn matches() {
        assert!(program_matches("qbittorrent", "/usr/bin/qbittorrent", "qbittorrent", &v(&["qbittorrent"])));
        assert!(program_matches("/usr/bin/qbittorrent", "/usr/bin/qbittorrent", "qbittorrent", &[]));
        assert!(program_matches("deluge", "/usr/bin/python3.13", "deluge", &v(&["/usr/bin/python3", "/usr/bin/deluge"])));
        assert!(program_matches("deluge-gtk", "/usr/bin/python3.13", "python3", &v(&["/usr/bin/python3", "-s", "/usr/bin/deluge-gtk"])));
        assert!(program_matches("transmission-gtk", "/usr/bin/transmission-gtk", "transmission-gt", &[]));
        assert!(!program_matches("firefox", "/usr/bin/qbittorrent", "qbittorrent", &v(&["qbittorrent"])));
        assert!(!program_matches("", "/usr/bin/x", "x", &[]));
    }

    #[test]
    fn policies() {
        for p in [AppPolicy::Primary, AppPolicy::Both, AppPolicy::Iface("wlan0".into()), AppPolicy::Block] {
            assert_eq!(AppPolicy::from_id(&p.id()), Some(p.clone()));
            assert_eq!(AppPolicy::from_cgroup_name(&p.cgroup_name()), Some(p));
        }
        assert_eq!(AppPolicy::from_id("iface:"), None);
        assert_eq!(AppPolicy::from_id("iface:a/b"), None);
        assert_eq!(AppPolicy::from_cgroup_name("synnet-weird"), None);
        assert_eq!(iface_mark("wlan0"), iface_mark("wlan0"));
        assert_ne!(iface_mark("wlan0"), iface_mark("enp128s20f0u1"));
        assert_ne!(iface_mark("wlan0"), bypass_iface_mark("wlan0"));
        assert_eq!(iface_mark("usb0") & 0xfff0_0000, 0x5360_0000);
        assert_eq!(bypass_iface_mark("usb0") & 0xfff0_0000, 0x5370_0000);
    }

    #[test]
    fn config_roundtrip() {
        let mut c = Config::default();
        c.mode = Mode::Both;
        c.apps.insert("qbittorrent".into(), AppPolicy::Both);
        c.apps.insert("firefox".into(), AppPolicy::Iface("enp128s20f0u1".into()));
        c.vpn.mode = VpnMode::Selected;
        c.vpn.apps.insert("telegram-desktop".into(), VpnRule::Vpn);
        c.vpn.routes.insert("youtube.com".into(), RouteRule::Vpn);
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains(r#""firefox":"iface:enp128s20f0u1""#), "{j}");
        assert_eq!(serde_json::from_str::<Config>(&j).unwrap(), c);
        assert_eq!(serde_json::from_str::<Config>("{}").unwrap(), Config::default());
    }
}
