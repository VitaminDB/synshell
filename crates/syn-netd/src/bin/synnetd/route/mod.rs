pub mod dest;

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::process::Command;

use serde_json::Value;
use syn_netd::{
    bypass_iface_mark, iface_mark, AppPolicy, Config, Mode, Uplink, VpnMode, VpnRule, VpnTunnel,
};

pub const PRIO_FIRST: u32 = 10000;
pub const PRIO_LAST: u32 = 10299;
pub const T_DST: u32 = 1989;
pub const T_MULTI: u32 = 1990;
pub const T_PRI: u32 = 1991;
pub const T_VPN: u32 = 1992;
pub const T_IF_BASE: u32 = 2000;

pub const MARK_BOTH: u32 = 0x5359_0001;
pub const MARK_PRIMARY: u32 = 0x5359_0002;
pub const MARK_BLOCK: u32 = 0x5359_0003;
pub const MARK_VPN: u32 = 0x5359_0004;
pub const MARK_VPN_ONLY: u32 = 0x5359_0005;
pub const MARK_BYPASS_SYS: u32 = 0x5359_0010;
pub const MARK_BYPASS_PRI: u32 = 0x5359_0011;
pub const MARK_BYPASS_BOTH: u32 = 0x5359_0012;

pub const USB_METRIC: u32 = 4000;

pub fn ip(args: &[&str]) -> Result<String, String> {
    let out = Command::new("ip").args(args).env("LC_ALL", "C").output().map_err(|e| format!("ip: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("ip {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn ip_json(args: &[&str]) -> Vec<Value> {
    let mut a = vec!["-j"];
    a.extend_from_slice(args);
    ip(&a).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gw {
    pub iface: String,
    pub ifindex: u32,
    pub via: Option<String>,
    pub metric: u32,
}

impl Gw {
    pub fn nexthop(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(g) = &self.via {
            v.push("via".into());
            v.push(g.clone());
        }
        v.push("dev".into());
        v.push(self.iface.clone());
        v
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fam {
    V4,
    V6,
}

impl Fam {
    pub fn flag(self) -> &'static str {
        match self {
            Fam::V4 => "-4",
            Fam::V6 => "-6",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub v4: Vec<Gw>,
    pub v6: Vec<Gw>,
    pub addrs4: BTreeMap<String, Vec<(String, u8)>>,
    pub addrs6: BTreeMap<String, Vec<(String, u8)>>,
    pub vpn: Option<String>,
    pub vpn_kind: String,
    pub vpn_v4: Option<Gw>,
    pub vpn_v6: Option<Gw>,
    pub wg_fwmarks: BTreeSet<u32>,
    pub vpn_dns4: BTreeSet<String>,
    pub vpn_dns6: BTreeSet<String>,
    pub main_def1: bool,
}

fn is_dummy_or_killswitch(name: &str, kind: &str) -> bool {
    kind == "dummy"
        || ["ipv6leakintrf", "pvpnksintrf", "pvpnrouteintrf"].iter().any(|p| name.starts_with(p))
}

pub fn is_vpn(name: &str, kind: &str) -> bool {
    if is_dummy_or_killswitch(name, kind) {
        return false;
    }
    matches!(kind, "wireguard" | "tun" | "tap" | "ipip" | "gre" | "sit" | "vti" | "xfrm")
        || ["wg", "tun", "tap", "tailscale", "zt", "nordlynx", "proton", "mullvad"].iter().any(|p| name.starts_with(p))
}

pub fn kind_of(iface: &str) -> String {
    let base = format!("/sys/class/net/{iface}");
    if std::path::Path::new(&format!("{base}/wireless")).exists() || std::path::Path::new(&format!("{base}/phy80211")).exists() {
        return "wifi".into();
    }
    if ["rmnet", "wwan", "ccmni", "rmnet_data", "qmimux"].iter().any(|p| iface.starts_with(p)) {
        return "mobile".into();
    }
    let driver = std::fs::read_link(format!("{base}/device/driver")).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    if matches!(driver.as_str(), "cdc_mbim" | "qmi_wwan" | "cdc_mbim_ntb") {
        return "mobile".into();
    }
    let dev = std::fs::canonicalize(format!("{base}/device")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if crate::dhcp::USB_MODEM_DRIVERS.contains(&driver.as_str()) || dev.contains("/usb") {
        return "usb".into();
    }
    if !dev.is_empty() {
        return "ethernet".into();
    }
    "other".into()
}

fn read_ifindex(dev: &str) -> u32 {
    std::fs::read_to_string(format!("/sys/class/net/{dev}/ifindex"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn gws(fam: Fam, ignore: &BTreeSet<String>) -> Vec<Gw> {
    let mut out: Vec<Gw> = Vec::new();
    for r in ip_json(&[fam.flag(), "route", "show", "table", "main", "default"]) {
        let Some(dev) = r.get("dev").and_then(Value::as_str) else { continue };
        if ignore.contains(dev) || dev == "lo" || is_dummy_or_killswitch(dev, "") {
            continue;
        }
        let ifindex = read_ifindex(dev);
        if ifindex == 0 {
            continue;
        }
        let gw = Gw {
            iface: dev.to_string(),
            ifindex,
            via: r.get("gateway").and_then(Value::as_str).map(str::to_string),
            metric: r.get("metric").and_then(Value::as_u64).unwrap_or(0) as u32,
        };
        match out.iter_mut().find(|g| g.iface == gw.iface) {
            Some(g) if g.metric > gw.metric => *g = gw,
            Some(_) => {}
            None => out.push(gw),
        }
    }
    out.sort_by(|a, b| a.metric.cmp(&b.metric).then(a.iface.cmp(&b.iface)));
    out
}

fn addrs(fam: Fam) -> BTreeMap<String, Vec<(String, u8)>> {
    let mut m: BTreeMap<String, Vec<(String, u8)>> = BTreeMap::new();
    for l in ip_json(&[fam.flag(), "addr", "show"]) {
        let Some(name) = l.get("ifname").and_then(Value::as_str) else { continue };
        for a in l.get("addr_info").and_then(Value::as_array).cloned().unwrap_or_default() {
            if a.get("scope").and_then(Value::as_str) != Some("global") {
                continue;
            }
            if a.get("tentative").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let (Some(local), Some(pl)) = (a.get("local").and_then(Value::as_str), a.get("prefixlen").and_then(Value::as_u64)) else { continue };
            m.entry(name.to_string()).or_default().push((local.to_string(), pl as u8));
        }
    }
    m
}

fn is_our_table(r: &Value) -> bool {
    let tbl = r
        .get("table")
        .and_then(|t| t.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| t.as_u64().map(|x| x as u32)));
    tbl.is_some_and(|t| t == T_DST || t == T_MULTI || t == T_PRI || t == T_VPN || (T_IF_BASE..T_IF_BASE + 1000).contains(&t))
}

fn parse_mark(s: &str) -> Option<u32> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<u32>().ok()
    }
}

fn read_vpn_dns(ifindex: u32) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut v4 = BTreeSet::new();
    let mut v6 = BTreeSet::new();
    if ifindex == 0 {
        return (v4, v6);
    }
    if let Ok(text) = std::fs::read_to_string(format!("/run/systemd/resolve/netif/{ifindex}")) {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("SERVERS=") {
                for tok in rest.split_whitespace() {
                    let ip_part = tok.split(['#', '%']).next().unwrap_or(tok);
                    if let Ok(addr) = ip_part.parse::<IpAddr>() {
                        if addr.is_ipv4() {
                            v4.insert(addr.to_string());
                        } else {
                            v6.insert(addr.to_string());
                        }
                    }
                }
            }
        }
    }
    (v4, v6)
}

pub fn read() -> Snapshot {
    let mut vpn_ifaces: BTreeMap<String, String> = BTreeMap::new();
    let mut ignore = BTreeSet::new();
    for l in ip_json(&["-d", "link", "show"]) {
        let Some(name) = l.get("ifname").and_then(Value::as_str) else { continue };
        let kind = l.pointer("/linkinfo/info_kind").and_then(Value::as_str).unwrap_or("");
        if is_dummy_or_killswitch(name, kind) {
            ignore.insert(name.to_string());
        } else if is_vpn(name, kind) {
            ignore.insert(name.to_string());
            vpn_ifaces.insert(name.to_string(), if kind.is_empty() { "vpn".into() } else { kind.to_string() });
        }
    }

    let mut vpn: Option<String> = None;
    let mut vpn_v4: Option<Gw> = None;
    let mut vpn_v6: Option<Gw> = None;
    let mut main_def1 = false;

    for fam in [Fam::V4, Fam::V6] {
        for r in ip_json(&[fam.flag(), "route", "show", "table", "all"]) {
            if is_our_table(&r) {
                continue;
            }
            let dst = r.get("dst").and_then(Value::as_str).unwrap_or("");
            let is_def1 = matches!(dst, "0.0.0.0/1" | "128.0.0.0/1" | "::/1" | "8000::/1");
            if dst != "default" && !is_def1 {
                continue;
            }
            let Some(dev) = r.get("dev").and_then(Value::as_str) else { continue };
            if !vpn_ifaces.contains_key(dev) {
                continue;
            }
            if is_def1 && r.get("table").is_none() {
                main_def1 = true;
            }
            if vpn.is_none() {
                vpn = Some(dev.to_string());
            }
            if vpn.as_deref() == Some(dev) {
                let gw = Gw {
                    iface: dev.to_string(),
                    ifindex: read_ifindex(dev),
                    via: r.get("gateway").and_then(Value::as_str).map(str::to_string),
                    metric: r.get("metric").and_then(Value::as_u64).unwrap_or(0) as u32,
                };
                let slot = if fam == Fam::V4 { &mut vpn_v4 } else { &mut vpn_v6 };
                if slot.is_none() {
                    *slot = Some(gw);
                }
            }
        }
    }

    let mut wg_fwmarks = BTreeSet::new();
    for fam in [Fam::V4, Fam::V6] {
        for r in ip_json(&[fam.flag(), "rule", "show"]) {
            let prio = r.get("priority").and_then(Value::as_u64).unwrap_or(0) as u32;
            if (PRIO_FIRST..=PRIO_LAST).contains(&prio) {
                continue;
            }
            if r.get("not").is_some() {
                if let Some(m) = r.get("fwmark").and_then(Value::as_str).and_then(parse_mark) {
                    if m != 0 {
                        wg_fwmarks.insert(m);
                    }
                }
            }
        }
    }

    let vpn_kind = vpn.as_ref().and_then(|v| vpn_ifaces.get(v)).cloned().unwrap_or_default();
    let vpn_idx = vpn_v4.as_ref().or(vpn_v6.as_ref()).map(|g| g.ifindex).unwrap_or(0);
    let (vpn_dns4, vpn_dns6) = read_vpn_dns(vpn_idx);

    Snapshot {
        v4: gws(Fam::V4, &ignore),
        v6: gws(Fam::V6, &ignore),
        addrs4: addrs(Fam::V4),
        addrs6: addrs(Fam::V6),
        vpn,
        vpn_kind,
        vpn_v4,
        vpn_v6,
        wg_fwmarks,
        vpn_dns4,
        vpn_dns6,
        main_def1,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub cmds: Vec<Vec<String>>,
    pub primary: Option<String>,
    pub note: Option<String>,
    pub block: Vec<Vec<String>>,
}

impl Plan {
    pub fn active(&self) -> bool {
        !self.cmds.is_empty()
    }
}

fn primary_of<'a>(gws: &'a [Gw], cfg: &Config) -> Option<&'a Gw> {
    gws.iter().find(|g| !cfg.primary.is_empty() && g.iface == cfg.primary).or_else(|| gws.first())
}

pub fn primary_name(snap: &Snapshot, cfg: &Config) -> Option<String> {
    primary_of(&snap.v4, cfg).or_else(|| primary_of(&snap.v6, cfg)).map(|g| g.iface.clone())
}

pub fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[allow(clippy::too_many_arguments)]
fn plan_family(
    fam: Fam,
    snap: &Snapshot,
    gws: &[Gw],
    others: &[Gw],
    addrs: &BTreeMap<String, Vec<(String, u8)>>,
    vpn_gw: Option<&Gw>,
    vpn_dns: &BTreeSet<String>,
    cfg: &Config,
    primary: Option<&str>,
    domain_ips: &dyn Fn(&str) -> Vec<IpAddr>,
    out: &mut Vec<Vec<String>>,
) {
    let vpn_on = snap.vpn.is_some();
    let pri = gws.iter().find(|g| Some(g.iface.as_str()) == primary);
    let mut chosen: BTreeSet<&str> = BTreeSet::new();
    let mut bypass_chosen: BTreeSet<&str> = BTreeSet::new();
    for (app, p) in &cfg.apps {
        if let AppPolicy::Iface(i) = p {
            if cfg.vpn.apps.get(app) == Some(&VpnRule::Bypass) {
                bypass_chosen.insert(i.as_str());
            } else {
                chosen.insert(i.as_str());
            }
        }
    }
    let closed = |i: &str| !gws.iter().any(|g| g.iface == i) && others.iter().any(|g| g.iface == i);
    let multi_incomplete = gws.len() == 1 && others.len() >= 2;
    let has_both = cfg.mode == Mode::Both
        || cfg.apps.values().any(|p| *p == AppPolicy::Both)
        || cfg.vpn.apps.values().any(|r| *r == VpnRule::Bypass);

    let dest_map = dest::collect_family(fam, cfg, domain_ips);
    let mut dest_cmds = Vec::new();
    for (pfx, r) in &dest_map {
        if let Some(cmd) = dest::build_cmd(
            fam,
            pfx,
            r,
            gws,
            others,
            pri,
            vpn_gw,
            snap.vpn.as_deref(),
            vpn_on,
            multi_incomplete,
            cfg.mode,
        ) {
            dest_cmds.push(cmd);
        }
    }

    let need_multiwan = !(gws.is_empty()
        || (gws.len() == 1
            && pri.is_some()
            && !chosen.iter().chain(bypass_chosen.iter()).any(|i| closed(i))
            && !(multi_incomplete && has_both)));

    if !vpn_on && dest_cmds.is_empty() && !need_multiwan {
        return;
    }
    if gws.is_empty() && vpn_gw.is_none() && dest_cmds.is_empty() {
        return;
    }

    let f = fam.flag();

    for g in gws {
        let t = (T_IF_BASE + g.ifindex).to_string();
        let mut c = s(&[f, "route", "replace", "default"]);
        c.extend(g.nexthop());
        c.extend(s(&["table", &t]));
        out.push(c);
    }

    let mut c = s(&[f, "route", "replace"]);
    match pri {
        Some(p) => {
            c.push("default".into());
            c.extend(p.nexthop());
        }
        None => c.extend(s(&["unreachable", "default"])),
    }
    c.extend(s(&["table", &T_PRI.to_string()]));
    out.push(c);

    let mut c = s(&[f, "route", "replace"]);
    if multi_incomplete || gws.is_empty() {
        c.extend(s(&["unreachable", "default", "table", &T_MULTI.to_string()]));
    } else if let [g] = gws {
        c.push("default".into());
        c.extend(g.nexthop());
        c.extend(s(&["table", &T_MULTI.to_string()]));
    } else {
        c.extend(s(&["default", "table", &T_MULTI.to_string()]));
        for g in gws {
            c.push("nexthop".into());
            c.extend(g.nexthop());
            c.extend(s(&["weight", "1"]));
        }
    }
    out.push(c);

    if vpn_on {
        let mut c = s(&[f, "route", "replace"]);
        match vpn_gw {
            Some(vg) => {
                c.push("default".into());
                c.extend(vg.nexthop());
            }
            None => c.extend(s(&["unreachable", "default"])),
        }
        c.extend(s(&["table", &T_VPN.to_string()]));
        out.push(c);
    }

    let has_dest = !dest_cmds.is_empty();
    out.extend(dest_cmds);

    let sup = if snap.main_def1 { "1" } else { "0" };
    out.push(s(&[f, "rule", "add", "pref", &PRIO_FIRST.to_string(), "lookup", "main", "suppress_prefixlength", sup]));

    if vpn_on {
        let vpn_wan_tbl = if !cfg.vpn.uplink.is_empty() {
            gws.iter().find(|g| g.iface == cfg.vpn.uplink).map(|g| T_IF_BASE + g.ifindex).unwrap_or(T_PRI)
        } else {
            T_PRI
        };
        for wm in &snap.wg_fwmarks {
            out.push(s(&[f, "rule", "add", "pref", "10002", "fwmark", &format!("{wm:#x}"), "lookup", &vpn_wan_tbl.to_string()]));
        }
        if vpn_gw.is_some() {
            for dns_ip in vpn_dns {
                out.push(s(&[f, "rule", "add", "pref", "10002", "to", dns_ip, "lookup", &T_VPN.to_string()]));
            }
        }
    }

    if has_dest {
        out.push(s(&[f, "rule", "add", "pref", "10003", "lookup", &T_DST.to_string()]));
    }

    if vpn_on {
        out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &format!("{MARK_VPN:#x}"), "lookup", &T_VPN.to_string()]));
        out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &format!("{MARK_VPN_ONLY:#x}"), "lookup", &T_VPN.to_string()]));
    }

    let sys_wan = if cfg.mode == Mode::Both { T_MULTI } else { T_PRI };
    let has_bypass = cfg.vpn.apps.values().any(|r| *r == VpnRule::Bypass);
    if vpn_on || has_bypass {
        out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &format!("{MARK_BYPASS_SYS:#x}"), "lookup", &sys_wan.to_string()]));
        out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &format!("{MARK_BYPASS_PRI:#x}"), "lookup", &T_PRI.to_string()]));
        out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &format!("{MARK_BYPASS_BOTH:#x}"), "lookup", &T_MULTI.to_string()]));
        for i in &bypass_chosen {
            let bm = format!("{:#x}", bypass_iface_mark(i));
            if let Some(g) = gws.iter().find(|g| g.iface == *i) {
                out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &bm, "lookup", &(T_IF_BASE + g.ifindex).to_string()]));
            } else if closed(i) {
                out.push(s(&[f, "rule", "add", "pref", "10003", "fwmark", &bm, "unreachable"]));
            } else {
                out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &bm, "lookup", &T_PRI.to_string()]));
            }
        }
    }

    let force_all_vpn = vpn_on && cfg.vpn.mode == VpnMode::All;

    if !force_all_vpn {
        for i in &chosen {
            let m = format!("{:#x}", iface_mark(i));
            if vpn_on && snap.vpn.as_deref() == Some(*i) {
                out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &m, "lookup", &T_VPN.to_string()]));
            } else if let Some(g) = gws.iter().find(|g| g.iface == *i) {
                out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &m, "lookup", &(T_IF_BASE + g.ifindex).to_string()]));
            } else if closed(i) {
                out.push(s(&[f, "rule", "add", "pref", "10003", "fwmark", &m, "unreachable"]));
            } else {
                out.push(s(&[f, "rule", "add", "pref", "10100", "fwmark", &m, "lookup", &T_PRI.to_string()]));
            }
        }
    } else {
        for i in &chosen {
            if snap.vpn.as_deref() == Some(*i) {
                let m = format!("{:#x}", iface_mark(i));
                out.push(s(&[f, "rule", "add", "pref", "10004", "fwmark", &m, "lookup", &T_VPN.to_string()]));
            }
        }
    }

    if force_all_vpn {
        if vpn_gw.is_none() {
            out.push(s(&[f, "rule", "add", "pref", "10005", "lookup", &T_VPN.to_string()]));
        }
    } else {
        if pri.is_none() {
            let t = T_PRI.to_string();
            let both = format!("{MARK_BOTH:#x}");
            let prim = format!("{MARK_PRIMARY:#x}");
            out.push(if cfg.mode == Mode::Primary {
                s(&[f, "rule", "add", "pref", "10005", "not", "fwmark", &both, "lookup", &t])
            } else {
                s(&[f, "rule", "add", "pref", "10005", "fwmark", &prim, "lookup", &t])
            });
        }
        if multi_incomplete && has_both {
            let t = T_MULTI.to_string();
            let both = format!("{MARK_BOTH:#x}");
            let prim = format!("{MARK_PRIMARY:#x}");
            out.push(if cfg.mode == Mode::Primary {
                s(&[f, "rule", "add", "pref", "10006", "fwmark", &both, "lookup", &t])
            } else {
                s(&[f, "rule", "add", "pref", "10006", "not", "fwmark", &prim, "lookup", &t])
            });
        }
    }

    if !force_all_vpn {
        for g in gws {
            let t = (T_IF_BASE + g.ifindex).to_string();
            for (a, _) in addrs.get(&g.iface).map(Vec::as_slice).unwrap_or(&[]) {
                out.push(s(&[f, "rule", "add", "pref", "10010", "from", a, "lookup", &t]));
            }
        }
    }
    if let Some(vg) = vpn_gw {
        for (a, _) in addrs.get(&vg.iface).map(Vec::as_slice).unwrap_or(&[]) {
            out.push(s(&[f, "rule", "add", "pref", "10010", "from", a, "lookup", &T_VPN.to_string()]));
        }
    }

    if !force_all_vpn {
        out.push(s(&[f, "rule", "add", "pref", "10100", "fwmark", &format!("{MARK_PRIMARY:#x}"), "lookup", &T_PRI.to_string()]));
        out.push(s(&[f, "rule", "add", "pref", "10110", "fwmark", &format!("{MARK_BOTH:#x}"), "lookup", &T_MULTI.to_string()]));
    }

    let rest = if force_all_vpn { T_VPN } else { sys_wan };
    out.push(s(&[f, "rule", "add", "pref", "10200", "lookup", &rest.to_string()]));
}

pub fn plan(snap: &Snapshot, cfg: &Config) -> Plan {
    plan_with_domains(snap, cfg, &|_| Vec::new())
}

pub fn plan_with_domains(snap: &Snapshot, cfg: &Config, domain_ips: &dyn Fn(&str) -> Vec<IpAddr>) -> Plan {
    let primary = primary_name(snap, cfg);
    let mut block: Vec<Vec<String>> = Vec::new();
    if cfg.apps.values().any(|p| *p == AppPolicy::Block) {
        for f in [Fam::V4, Fam::V6] {
            block.push(s(&[f.flag(), "rule", "add", "pref", "10001", "fwmark", &format!("{MARK_BLOCK:#x}"), "prohibit"]));
        }
    }
    if snap.vpn.is_none() && cfg.vpn.apps.values().any(|r| *r == VpnRule::VpnOnly) {
        for f in [Fam::V4, Fam::V6] {
            block.push(s(&[f.flag(), "rule", "add", "pref", "10001", "fwmark", &format!("{MARK_VPN_ONLY:#x}"), "prohibit"]));
        }
    }

    let mut cmds = Vec::new();
    plan_family(
        Fam::V4,
        snap,
        &snap.v4,
        &snap.v6,
        &snap.addrs4,
        snap.vpn_v4.as_ref(),
        &snap.vpn_dns4,
        cfg,
        primary.as_deref(),
        domain_ips,
        &mut cmds,
    );
    plan_family(
        Fam::V6,
        snap,
        &snap.v6,
        &snap.v4,
        &snap.addrs6,
        snap.vpn_v6.as_ref(),
        &snap.vpn_dns6,
        cfg,
        primary.as_deref(),
        domain_ips,
        &mut cmds,
    );

    let note = if cmds.is_empty() {
        Some(if snap.v4.is_empty() && snap.v6.is_empty() && snap.vpn.is_none() { "none".into() } else { "single".into() })
    } else {
        None
    };
    Plan { cmds, primary, note, block }
}

pub fn teardown() {
    for fam in [Fam::V4, Fam::V6] {
        let f = fam.flag();
        let prios: BTreeSet<u32> = ip_json(&[f, "rule", "show"])
            .iter()
            .filter_map(|r| r.get("priority").and_then(Value::as_u64).map(|p| p as u32))
            .filter(|p| (PRIO_FIRST..=PRIO_LAST).contains(p))
            .collect();
        for p in prios {
            for _ in 0..256 {
                if ip(&[f, "rule", "del", "pref", &p.to_string()]).is_err() {
                    break;
                }
            }
        }
        let tables: BTreeSet<u32> = ip_json(&[f, "route", "show", "table", "all"])
            .iter()
            .filter_map(|r| r.get("table").and_then(|t| t.as_str().and_then(|s| s.parse().ok()).or_else(|| t.as_u64().map(|x| x as u32))))
            .filter(|t| *t == T_DST || *t == T_MULTI || *t == T_PRI || *t == T_VPN || (T_IF_BASE..T_IF_BASE + 1000).contains(t))
            .collect();
        for t in tables {
            let _ = ip(&[f, "route", "flush", "table", &t.to_string()]);
        }
    }
}

pub fn apply(plan: &Plan) -> Vec<String> {
    teardown();
    let mut errs = Vec::new();
    if plan.active() {
        let _ = std::fs::write("/proc/sys/net/ipv4/fib_multipath_hash_policy", "1");
        let _ = std::fs::write("/proc/sys/net/ipv6/fib_multipath_hash_policy", "1");
    }
    for c in plan.block.iter().chain(plan.cmds.iter()) {
        let a: Vec<&str> = c.iter().map(String::as_str).collect();
        if let Err(e) = ip(&a) {
            errs.push(e);
        }
    }
    errs
}

fn iface_stat(iface: &str, name: &str) -> u64 {
    std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/{name}"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

pub fn uplinks(snap: &Snapshot, plan: &Plan, ours: &dyn Fn(&str) -> bool) -> Vec<Uplink> {
    let mut out: Vec<Uplink> = Vec::new();
    for g in snap.v4.iter().chain(snap.v6.iter()) {
        if out.iter().any(|u| u.iface == g.iface) {
            continue;
        }
        let v4 = snap.v4.iter().find(|x| x.iface == g.iface);
        out.push(Uplink {
            iface: g.iface.clone(),
            kind: kind_of(&g.iface),
            ipv4: snap.addrs4.get(&g.iface).and_then(|v| v.first()).map(|(a, p)| format!("{a}/{p}")),
            gateway4: v4.and_then(|x| x.via.clone()),
            ipv6: snap.v6.iter().any(|x| x.iface == g.iface),
            metric: v4.map(|x| x.metric).unwrap_or(g.metric),
            primary: plan.primary.as_deref() == Some(g.iface.as_str()),
            dhcp_by_synnetd: ours(&g.iface),
            rx_bytes: iface_stat(&g.iface, "rx_bytes"),
            tx_bytes: iface_stat(&g.iface, "tx_bytes"),
        });
    }
    out
}

pub fn vpn_tunnel(snap: &Snapshot) -> Option<VpnTunnel> {
    let iface = snap.vpn.as_ref()?.clone();
    Some(VpnTunnel {
        ipv4: snap.addrs4.get(&iface).and_then(|v| v.first()).map(|(a, p)| format!("{a}/{p}")),
        ipv6: snap.vpn_v6.is_some(),
        rx_bytes: iface_stat(&iface, "rx_bytes"),
        tx_bytes: iface_stat(&iface, "tx_bytes"),
        kind: snap.vpn_kind.clone(),
        iface,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn_netd::RouteRule;

    fn gw(iface: &str, idx: u32, via: &str, metric: u32) -> Gw {
        Gw { iface: iface.into(), ifindex: idx, via: Some(via.into()), metric }
    }

    fn snap() -> Snapshot {
        let mut s = Snapshot {
            v4: vec![gw("wlan0", 5, "192.168.10.1", 3005), gw("usb0", 7, "192.168.42.129", 4000)],
            ..Default::default()
        };
        s.addrs4.insert("wlan0".into(), vec![("192.168.10.106".into(), 24)]);
        s.addrs4.insert("usb0".into(), vec![("192.168.42.10".into(), 24)]);
        s
    }

    fn joined(p: &Plan) -> Vec<String> {
        p.cmds.iter().map(|c| c.join(" ")).collect()
    }

    #[test]
    fn single_uplink_changes_nothing() {
        let mut s = snap();
        s.v4.pop();
        let p = plan(&s, &Config::default());
        assert!(!p.active());
        assert_eq!(p.note.as_deref(), Some("single"));
        assert_eq!(p.primary.as_deref(), Some("wlan0"));
    }

    #[test]
    fn both_mode() {
        let cfg = Config { mode: Mode::Both, ..Default::default() };
        let p = plan(&snap(), &cfg);
        let j = joined(&p);
        assert!(
            j.contains(&"-4 route replace default table 1990 nexthop via 192.168.10.1 dev wlan0 weight 1 nexthop via 192.168.42.129 dev usb0 weight 1".to_string()),
            "{j:#?}"
        );
        assert!(j.contains(&"-4 route replace default via 192.168.10.1 dev wlan0 table 1991".to_string()));
        assert!(j.contains(&"-4 rule add pref 10010 from 192.168.42.10 lookup 2007".to_string()));
        assert!(j.contains(&"-4 rule add pref 10000 lookup main suppress_prefixlength 0".to_string()));
        assert_eq!(j.last().unwrap(), "-4 rule add pref 10200 lookup 1990");
    }

    #[test]
    fn primary_choice() {
        let cfg = Config { primary: "usb0".into(), ..Default::default() };
        let p = plan(&snap(), &cfg);
        assert_eq!(p.primary.as_deref(), Some("usb0"));
        let j = joined(&p);
        assert!(j.contains(&"-4 route replace default via 192.168.42.129 dev usb0 table 1991".to_string()));
        assert_eq!(j.last().unwrap(), "-4 rule add pref 10200 lookup 1991");
        let cfg = Config { primary: "eth9".into(), ..Default::default() };
        assert_eq!(plan(&snap(), &cfg).primary.as_deref(), Some("wlan0"));
    }

    #[test]
    fn ipv6_only_on_secondary() {
        let mut s = snap();
        s.v6 = vec![Gw { iface: "usb0".into(), ifindex: 7, via: Some("fe80::1".into()), metric: 1024 }];
        s.addrs6.insert("usb0".into(), vec![("2a03::5".into(), 64)]);
        let p = plan(&s, &Config::default());
        let j = joined(&p);
        assert!(j.contains(&"-6 route replace unreachable default table 1991".to_string()), "{j:#?}");
        assert!(j.contains(&"-6 route replace unreachable default table 1990".to_string()), "{j:#?}");
        assert!(j.contains(&"-6 rule add pref 10200 lookup 1991".to_string()));
        assert!(j.contains(&"-6 rule add pref 10010 from 2a03::5 lookup 2007".to_string()));
        assert!(j.contains(&"-6 rule add pref 10005 not fwmark 0x53590001 lookup 1991".to_string()));
    }

    #[test]
    fn vpn_all_with_bypass_and_multiwan() {
        let mut s = snap();
        s.vpn = Some("proton0".into());
        s.vpn_kind = "wireguard".into();
        s.vpn_v4 = Some(Gw { iface: "proton0".into(), ifindex: 40, via: None, metric: 50 });
        s.addrs4.insert("proton0".into(), vec![("10.2.0.2".into(), 32)]);
        s.wg_fwmarks.insert(0x0ea1_3b2c);
        s.vpn_dns4.insert("10.2.0.1".into());
        s.v6 = vec![Gw { iface: "wlan0".into(), ifindex: 5, via: Some("fe80::1".into()), metric: 600 }];
        s.addrs6.insert("wlan0".into(), vec![("2a03::1".into(), 64)]);

        let mut cfg = Config::default();
        cfg.apps.insert("steam".into(), AppPolicy::Both);
        cfg.vpn.apps.insert("steam".into(), VpnRule::Bypass);
        cfg.vpn.routes.insert("185.10.20.30".into(), RouteRule::Direct);

        let p = plan(&s, &cfg);
        assert!(p.active());
        let j = joined(&p);
        assert!(j.contains(&"-4 route replace default dev proton0 table 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10002 fwmark 0xea13b2c lookup 1991".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10002 to 10.2.0.1 lookup 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 route replace 185.10.20.30 via 192.168.10.1 dev wlan0 table 1989".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10004 fwmark 0x53590012 lookup 1990".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10200 lookup 1992".to_string()), "{j:#?}");
        assert!(!j.iter().any(|r| r.contains("pref 10010 from 192.168.10.50")), "{j:#?}");
        assert!(!j.iter().any(|r| r.contains("pref 10010 from 2a03::1")), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10010 from 10.2.0.2 lookup 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-6 route replace unreachable default table 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-6 rule add pref 10005 lookup 1992".to_string()), "{j:#?}");
    }

    #[test]
    fn vpn_selected_mode_routes_only_chosen_via_vpn() {
        let mut s = snap();
        s.v4.pop();
        s.vpn = Some("proton0".into());
        s.vpn_v4 = Some(Gw { iface: "proton0".into(), ifindex: 40, via: None, metric: 50 });
        s.addrs4.insert("proton0".into(), vec![("10.2.0.2".into(), 32)]);
        s.wg_fwmarks.insert(0x0ea1_3b2c);
        s.vpn_dns4.insert("10.2.0.1".into());

        let mut cfg = Config::default();
        cfg.vpn.mode = VpnMode::Selected;
        cfg.vpn.apps.insert("firefox".into(), VpnRule::Vpn);
        cfg.vpn.routes.insert("youtube.com".into(), RouteRule::Vpn);

        let p = plan_with_domains(&s, &cfg, &|d| {
            if d == "youtube.com" { vec!["142.250.1.2".parse().unwrap()] } else { vec![] }
        });
        let j = joined(&p);
        assert!(j.contains(&"-4 rule add pref 10002 to 10.2.0.1 lookup 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 route replace 142.250.1.2 dev proton0 table 1989".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10004 fwmark 0x53590004 lookup 1992".to_string()), "{j:#?}");
        assert!(j.contains(&"-4 rule add pref 10200 lookup 1991".to_string()), "{j:#?}");
    }

    #[test]
    fn vpn_only_blocks_when_vpn_down() {
        let mut cfg = Config::default();
        cfg.vpn.apps.insert("qbittorrent".into(), VpnRule::VpnOnly);
        let p = plan(&snap(), &cfg);
        let b: Vec<String> = p.block.iter().map(|c| c.join(" ")).collect();
        assert!(b.contains(&"-4 rule add pref 10001 fwmark 0x53590005 prohibit".to_string()), "{b:#?}");
        assert!(b.contains(&"-6 rule add pref 10001 fwmark 0x53590005 prohibit".to_string()), "{b:#?}");
    }

    #[test]
    fn dummy_leak_guard_not_vpn_or_uplink() {
        assert!(is_vpn("wg0", ""));
        assert!(is_vpn("proton0", "wireguard"));
        assert!(!is_vpn("ipv6leakintrf0", "dummy"));
        assert!(!is_vpn("pvpnksintrf0", "dummy"));
        assert!(!is_vpn("wlan0", ""));
    }
}
