pub mod catalog;
pub mod qr;

use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use synshell_tr::t;
use zeroize::Zeroize;

pub use catalog::{ProtonCatalog, ProtonCity, ProtonCountry, ProtonServer};

use crate::util::which;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtonSettings {
    pub netshield: String,
    pub kill_switch: String,
    pub port_forwarding: bool,
    pub custom_dns: bool,
    pub custom_dns_ips: String,
    pub vpn_accelerator: bool,
    pub moderate_nat: bool,
    pub ipv6: bool,
    pub anonymous_crash_reports: bool,
    pub free_tier: bool,
}

impl Default for ProtonSettings {
    fn default() -> Self {
        Self {
            netshield: "off".into(),
            kill_switch: "off".into(),
            port_forwarding: false,
            custom_dns: false,
            custom_dns_ips: String::new(),
            vpn_accelerator: true,
            moderate_nat: false,
            ipv6: false,
            anonymous_crash_reports: false,
            free_tier: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtonState {
    pub installed: bool,
    pub signed_in: bool,
    pub account: Option<String>,
    pub connected: bool,
    pub iface: Option<String>,
    pub server: Option<String>,
    pub location: Option<String>,
    pub country_code: Option<String>,
    pub city: Option<String>,
    pub exit_ip: Option<String>,
    pub load: Option<u8>,
    pub protocol: Option<String>,
    pub settings: ProtonSettings,
    pub prefs: ProtonPrefs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtonPrefs {
    pub favorites: Vec<String>,
    pub recents: Vec<String>,
}

impl Default for ProtonPrefs {
    fn default() -> Self {
        Self {
            favorites: vec!["NL".into(), "DE".into(), "US".into(), "FI".into()],
            recents: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectTarget {
    Fastest,
    Country { code: String, p2p: bool },
    City { country: String, city: String, p2p: bool },
    Server(String),
    P2p,
    SecureCore,
    Tor,
    Random,
}

static LAST_STATE: Mutex<Option<ProtonState>> = Mutex::new(None);

pub const NEED_2FA: &str = "NEED_2FA";

pub fn installed() -> bool {
    which("protonvpn")
}

fn prefs_path() -> PathBuf {
    if let Some(p) = std::env::var_os("SYNSHELL_CONFIG_DIR") {
        return PathBuf::from(p).join("protonvpn.json");
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    config_dir_in(&base).join("protonvpn.json")
}

/// То же правило, что в `synshell_common::paths::config_dir`: пока настройки лежат в старом
/// `syndesktop`, каталог `synshell` не создаётся — иначе оболочка перейдёт на пустые настройки.
fn config_dir_in(base: &std::path::Path) -> PathBuf {
    let (new, old) = (base.join("synshell"), base.join("syndesktop"));
    if !new.join("config.toml").exists() && old.exists() {
        old
    } else {
        new
    }
}

pub fn load_prefs() -> ProtonPrefs {
    std::fs::read_to_string(prefs_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_prefs(p: &ProtonPrefs) {
    let path = prefs_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(p) {
        let _ = std::fs::write(path, json);
    }
}

pub fn toggle_favorite(code: &str) -> ProtonPrefs {
    let mut p = load_prefs();
    let c = code.trim().to_ascii_uppercase();
    if let Some(pos) = p.favorites.iter().position(|x| x.eq_ignore_ascii_case(&c)) {
        p.favorites.remove(pos);
    } else if !c.is_empty() {
        p.favorites.push(c);
    }
    save_prefs(&p);
    if let Some(st) = LAST_STATE.lock().unwrap().as_mut() {
        st.prefs = p.clone();
    }
    p
}

fn record_recent(code: &str) {
    let c = code.trim().to_ascii_uppercase();
    if c.len() != 2 {
        return;
    }
    let mut p = load_prefs();
    p.recents.retain(|x| !x.eq_ignore_ascii_case(&c));
    p.recents.insert(0, c);
    p.recents.truncate(6);
    save_prefs(&p);
}

fn active_proton_iface() -> Option<String> {
    for name in ["proton0", "pvpn0"] {
        if std::path::Path::new(&format!("/sys/class/net/{name}")).exists() {
            return Some(name.to_string());
        }
    }
    let rd = std::fs::read_dir("/sys/class/net").ok()?;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("proton") {
            return Some(name);
        }
    }
    None
}

struct PersistedConn {
    server_name: String,
    server_ip: Option<String>,
    protocol: Option<String>,
}

fn read_persistence() -> Option<PersistedConn> {
    let path = catalog::cache_dir().join("connection").join("connection_persistence.json");
    let text = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let srv = v.get("server")?;
    let server_name = srv.get("server_name").and_then(Value::as_str)?.to_string();
    let server_ip = srv.get("server_ip").and_then(Value::as_str).map(str::to_string);
    let protocol = v.get("protocol").and_then(Value::as_str).map(str::to_string);
    Some(PersistedConn { server_name, server_ip, protocol })
}

fn country_from_server_name(name: &str) -> Option<String> {
    let head = name.split('#').next().unwrap_or(name);
    let parts: Vec<&str> = head.split('-').collect();
    let code = match parts.as_slice() {
        [a, b] if a.len() == 2 && b.len() == 2 && !matches!(*a, "US" | "CA" | "AU" | "BR") => *b,
        [a, ..] if a.len() == 2 => *a,
        _ => return None,
    };
    Some(code.to_ascii_uppercase())
}

pub fn read_fast() -> ProtonState {
    let inst = installed();
    let prefs = load_prefs();
    if !inst {
        return ProtonState { installed: false, prefs, ..Default::default() };
    }
    let mut base = LAST_STATE.lock().unwrap().clone().unwrap_or_else(|| ProtonState {
        installed: true,
        signed_in: catalog::cache_dir().join("serverlist.json").exists(),
        ..Default::default()
    });
    base.installed = true;
    base.prefs = prefs;

    let iface = active_proton_iface();
    base.connected = iface.is_some();
    base.iface = iface;

    if base.connected {
        if let Some(p) = read_persistence() {
            let changed = base.server.as_deref() != Some(p.server_name.as_str());
            base.server = Some(p.server_name.clone());
            if p.server_ip.is_some() {
                base.exit_ip = p.server_ip;
            }
            if p.protocol.is_some() {
                base.protocol = p.protocol;
            }
            if let Some(cat) = catalog::cached_if_loaded() {
                if let Some(srv) = cat.by_server.get(&p.server_name) {
                    base.country_code = Some(srv.exit_country.clone());
                    base.city = (!srv.city.is_empty()).then(|| srv.city.clone());
                    base.load = Some(srv.load);
                    if base.exit_ip.is_none() && !srv.exit_ip.is_empty() {
                        base.exit_ip = Some(srv.exit_ip.clone());
                    }
                    let cname = catalog::country_name(&srv.exit_country);
                    base.location = Some(if srv.city.is_empty() { cname } else { format!("{}, {cname}", srv.city) });
                }
            } else if changed || base.country_code.is_none() {
                if let Some(cc) = country_from_server_name(&p.server_name) {
                    base.location = Some(catalog::country_name(&cc));
                    base.country_code = Some(cc);
                }
            }
            base.signed_in = true;
        }
    } else {
        base.server = None;
        base.location = None;
        base.country_code = None;
        base.city = None;
        base.exit_ip = None;
        base.load = None;
    }
    base
}

fn run_cli(args: &[&str]) -> Result<String, String> {
    let out = Command::new("protonvpn")
        .args(args)
        .output()
        .map_err(|e| format!("protonvpn: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() {
        let raw = if !stderr.is_empty() { stderr } else { stdout };
        return Err(clean_cli_error(&raw));
    }
    Ok(stdout)
}

fn clean_cli_error(raw: &str) -> String {
    let line = raw
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with("Try 'protonvpn"))
        .unwrap_or(raw)
        .trim();
    let clean = line
        .strip_prefix("Error: ")
        .or_else(|| line.strip_prefix("Usage: "))
        .unwrap_or(line);
    let low = clean.to_ascii_lowercase();
    if low.contains("authentication required") || low.contains("please sign in") {
        t!("Требуется вход в аккаунт Proton VPN")
    } else if low.contains("disconnect before changing kill switch") {
        t!("Отключите VPN перед переключением Kill Switch")
    } else if low.contains("not available on the free plan") || low.contains("subscription plan") {
        t!("Недоступно на бесплатном тарифе Proton VPN")
    } else {
        clean.to_string()
    }
}

fn keyrings_ready() -> bool {
    let data_dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let kr = data_dir.join("keyrings");
    std::fs::read_dir(kr)
        .ok()
        .is_some_and(|mut d| d.any(|e| e.is_ok()))
}

pub fn refresh() -> ProtonState {
    if !installed() {
        return ProtonState::default();
    }
    let _ = catalog::load();
    let mut st = read_fast();
    if !keyrings_ready() {
        *LAST_STATE.lock().unwrap() = Some(st.clone());
        return st;
    }

    if let Ok(info) = run_cli(&["info"]) {
        if let Some(acc) = info.lines().find_map(|l| l.strip_prefix("Account:")) {
            let acc = acc.trim().trim_matches('\'').trim();
            if !acc.is_empty() && acc != "None" {
                st.signed_in = true;
                st.account = Some(acc.to_string());
            } else {
                st.signed_in = false;
                st.account = None;
            }
        }
    }

    if st.signed_in {
        if let Ok(status_out) = run_cli(&["status"]) {
            parse_status_output(&status_out, &mut st);
        }
        if let Ok(cfg_out) = run_cli(&["config", "list"]) {
            st.settings = parse_config_list(&cfg_out);
        }
    }

    if st.connected {
        if let Some(p) = read_persistence() {
            if st.exit_ip.is_none() {
                st.exit_ip = p.server_ip;
            }
            if st.server.is_none() {
                st.server = Some(p.server_name);
            }
        }
        if let Some(srv_name) = st.server.clone() {
            let cat = catalog::load();
            if let Some(srv) = cat.by_server.get(&srv_name) {
                st.country_code = Some(srv.exit_country.clone());
                st.city = (!srv.city.is_empty()).then(|| srv.city.clone());
                if st.exit_ip.is_none() && !srv.exit_ip.is_empty() {
                    st.exit_ip = Some(srv.exit_ip.clone());
                }
                let cname = catalog::country_name(&srv.exit_country);
                let city_disp = cat
                    .countries
                    .iter()
                    .find(|c| c.code == srv.exit_country)
                    .and_then(|c| c.cities.iter().find(|ct| ct.name == srv.city))
                    .map(|ct| ct.display_name.clone())
                    .unwrap_or_else(|| srv.city.clone());
                st.location = Some(if city_disp.is_empty() { cname } else { format!("{city_disp}, {cname}") });
                record_recent(&srv.exit_country);
                st.prefs = load_prefs();
            } else if st.country_code.is_none() {
                st.country_code = country_from_server_name(&srv_name);
            }
        }
    }

    *LAST_STATE.lock().unwrap() = Some(st.clone());
    st
}

fn parse_status_output(out: &str, st: &mut ProtonState) {
    for line in out.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("Status:") {
            st.connected = v.trim().eq_ignore_ascii_case("Connected");
        } else if let Some(v) = l.strip_prefix("Server:") {
            let v = v.trim();
            if let Some((srv, loc)) = v.split_once(" in ") {
                st.server = Some(srv.trim().to_string());
                st.location = Some(loc.trim().to_string());
            } else {
                st.server = Some(v.to_string());
            }
        } else if let Some(v) = l.strip_prefix("Load:") {
            st.load = v.trim().trim_end_matches('%').parse::<u8>().ok();
        } else if let Some(v) = l.strip_prefix("Protocol:") {
            st.protocol = Some(v.trim().to_string());
        }
    }
    if st.connected && st.iface.is_none() {
        st.iface = active_proton_iface().or_else(|| Some("proton0".into()));
    }
}

pub fn parse_config_list(out: &str) -> ProtonSettings {
    let mut s = ProtonSettings::default();
    for line in out.lines() {
        let l = line.trim();
        let Some((k, rest)) = l.split_once(char::is_whitespace) else { continue };
        let val = rest.trim();
        if val.eq_ignore_ascii_case("Upgrade to enable") {
            s.free_tier = true;
            continue;
        }
        let on = val.starts_with("on");
        match k {
            "netshield" => s.netshield = val.to_string(),
            "kill-switch" => s.kill_switch = val.to_string(),
            "port-forwarding" => s.port_forwarding = on,
            "vpn-accelerator" => s.vpn_accelerator = on,
            "moderate-nat" => s.moderate_nat = on,
            "ipv6" => s.ipv6 = on,
            "anonymous-crash-reports" => s.anonymous_crash_reports = on,
            "custom-dns" => {
                s.custom_dns = on;
                if let Some((_, bracket)) = val.split_once('[') {
                    s.custom_dns_ips = bracket.trim_end_matches(']').trim().to_string();
                }
            }
            _ => {}
        }
    }
    s
}

pub fn catalog() -> Arc<ProtonCatalog> {
    let cat = catalog::load();
    if !cat.countries.is_empty() {
        return cat;
    }
    if installed() {
        let _ = run_cli(&["countries", "list"]);
        return catalog::load();
    }
    cat
}

pub fn connect(target: &ConnectTarget) -> Result<ProtonState, String> {
    let mut args: Vec<String> = vec!["connect".into()];
    match target {
        ConnectTarget::Fastest => {}
        ConnectTarget::Country { code, p2p } => {
            args.push("--country".into());
            args.push(code.clone());
            if *p2p {
                args.push("--p2p".into());
            }
        }
        ConnectTarget::City { city, p2p, .. } => {
            args.push("--city".into());
            args.push(city.clone());
            if *p2p {
                args.push("--p2p".into());
            }
        }
        ConnectTarget::Server(name) => {
            args.push(name.clone());
        }
        ConnectTarget::P2p => args.push("--p2p".into()),
        ConnectTarget::SecureCore => args.push("--securecore".into()),
        ConnectTarget::Tor => args.push("--tor".into()),
        ConnectTarget::Random => args.push("--random".into()),
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cli(&refs)?;
    if let ConnectTarget::Country { code, .. } | ConnectTarget::City { country: code, .. } = target {
        record_recent(code);
    }
    Ok(refresh())
}

pub fn disconnect() -> Result<ProtonState, String> {
    run_cli(&["disconnect"])?;
    Ok(refresh())
}

pub fn set_config(key: &str, value: &str, dns_ips: Option<&str>) -> Result<ProtonState, String> {
    let mut args = vec!["config", "set", key, value];
    let dns_clean;
    if let Some(ips) = dns_ips.filter(|s| !s.trim().is_empty()) {
        dns_clean = ips.replace(' ', "");
        args.push("--dns");
        args.push(&dns_clean);
    }
    run_cli(&args)?;
    Ok(refresh())
}

pub fn signout() -> Result<ProtonState, String> {
    run_cli(&["signout"])?;
    *LAST_STATE.lock().unwrap() = None;
    Ok(refresh())
}

pub fn signin(username: &str, password: &str, totp: Option<&str>) -> Result<ProtonState, String> {
    let user = username.trim();
    if user.is_empty() || password.is_empty() {
        return Err(t!("Введите имя пользователя и пароль Proton"));
    }
    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return Err(format!("openpty: {}", std::io::Error::last_os_error()));
    }

    let mut cmd = Command::new("protonvpn");
    cmd.arg("signin").arg(user).arg("--totp");
    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0);
            libc::dup2(slave_fd, 0);
            libc::dup2(slave_fd, 1);
            libc::dup2(slave_fd, 2);
            if slave_fd > 2 {
                libc::close(slave_fd);
            }
            if master_fd > 2 {
                libc::close(master_fd);
            }
            Ok(())
        });
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                libc::close(master_fd);
                libc::close(slave_fd);
            }
            return Err(format!("protonvpn: {e}"));
        }
    };
    unsafe {
        libc::close(slave_fd);
        let flags = libc::fcntl(master_fd, libc::F_GETFL);
        libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }

    let mut master = unsafe { std::fs::File::from_raw_fd(master_fd) };
    let mut pass_buf = format!("{password}\n");
    let mut totp_buf = totp.map(|c| format!("{}\n", c.trim())).unwrap_or_default();
    let mut sent_pass = false;
    let mut sent_totp = false;
    let mut transcript = String::new();
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut tmp = [0u8; 1024];

    let res = loop {
        match master.read(&mut tmp) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                transcript.push_str(&String::from_utf8_lossy(&tmp[..n]));
                let low = transcript.to_ascii_lowercase();
                if !sent_pass && low.contains("password") {
                    let _ = master.write_all(pass_buf.as_bytes());
                    let _ = master.flush();
                    sent_pass = true;
                }
                if sent_pass && !sent_totp && (low.contains("2fa token") || low.contains("two-factor")) {
                    if totp_buf.trim().is_empty() {
                        let _ = child.kill();
                        break Err(NEED_2FA.to_string());
                    }
                    let _ = master.write_all(totp_buf.as_bytes());
                    let _ = master.flush();
                    sent_totp = true;
                }
                if sent_totp && low.matches("invalid two-factor").count() >= 1 {
                    let _ = child.kill();
                    break Err(t!("Неверный код двухфакторной аутентификации (2FA)"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if let Ok(Some(_)) = child.try_wait() {
                    break Ok(());
                }
                if Instant::now() > deadline {
                    let _ = child.kill();
                    break Err(t!("Превышено время ожидания ответа сервера Proton"));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => break Ok(()),
        }
    };

    pass_buf.zeroize();
    totp_buf.zeroize();
    let status = child.wait().ok();
    if let Err(e) = res {
        return Err(e);
    }
    if status.is_some_and(|s| s.success()) || transcript.contains("Successfully signed in") {
        let _ = run_cli(&["countries", "list"]);
        return Ok(refresh());
    }
    let low = transcript.to_ascii_lowercase();
    if low.contains("authentication failed") {
        Err(t!("Неверное имя пользователя или пароль Proton VPN"))
    } else if low.contains("already signed in") {
        Ok(refresh())
    } else {
        Err(clean_cli_error(&transcript))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_table() {
        let sample = "\nCurrent configuration\nSetting                  Value\n-----------------------  ------------\nnetshield                malware-ads-trackers\nkill-switch              standard\nport-forwarding          on\ncustom-dns               on  [1.1.1.1, 8.8.8.8]\nvpn-accelerator          on\nmoderate-nat             off\nipv6                     on\nanonymous-crash-reports  off\n";
        let s = parse_config_list(sample);
        assert_eq!(s.netshield, "malware-ads-trackers");
        assert_eq!(s.kill_switch, "standard");
        assert!(s.port_forwarding);
        assert!(s.custom_dns);
        assert_eq!(s.custom_dns_ips, "1.1.1.1, 8.8.8.8");
        assert!(s.ipv6);
    }

    #[test]
    fn prefs_stay_in_legacy_config_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let (new, old) = (tmp.path().join("synshell"), tmp.path().join("syndesktop"));
        assert_eq!(config_dir_in(tmp.path()), new);
        std::fs::create_dir(&old).unwrap();
        assert_eq!(config_dir_in(tmp.path()), old);
        std::fs::create_dir(&new).unwrap();
        assert_eq!(config_dir_in(tmp.path()), old);
        std::fs::write(new.join("config.toml"), "").unwrap();
        assert_eq!(config_dir_in(tmp.path()), new);
    }

    #[test]
    fn server_country_extract() {
        assert_eq!(country_from_server_name("US-MA#99").as_deref(), Some("US"));
        assert_eq!(country_from_server_name("SE-JP#1").as_deref(), Some("JP"));
        assert_eq!(country_from_server_name("NL-FREE#12").as_deref(), Some("NL"));
    }
}
