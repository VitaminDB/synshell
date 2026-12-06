use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::valid_iface;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VpnMode {
    #[default]
    All,
    Selected,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum VpnRule {
    Vpn,
    VpnOnly,
    Bypass,
}

impl VpnRule {
    pub fn id(self) -> &'static str {
        match self {
            VpnRule::Vpn => "vpn",
            VpnRule::VpnOnly => "vpn_only",
            VpnRule::Bypass => "bypass",
        }
    }

    pub fn from_id(s: &str) -> Option<VpnRule> {
        match s {
            "vpn" => Some(VpnRule::Vpn),
            "vpn_only" => Some(VpnRule::VpnOnly),
            "bypass" | "direct" | "no_vpn" => Some(VpnRule::Bypass),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum RouteRule {
    Vpn,
    Direct,
    Primary,
    Both,
    Iface(String),
    Block,
}

impl RouteRule {
    pub fn id(&self) -> String {
        match self {
            RouteRule::Vpn => "vpn".into(),
            RouteRule::Direct => "direct".into(),
            RouteRule::Primary => "primary".into(),
            RouteRule::Both => "both".into(),
            RouteRule::Iface(i) => format!("iface:{i}"),
            RouteRule::Block => "block".into(),
        }
    }

    pub fn from_id(s: &str) -> Option<RouteRule> {
        match s {
            "vpn" => Some(RouteRule::Vpn),
            "direct" | "bypass" | "no_vpn" => Some(RouteRule::Direct),
            "primary" => Some(RouteRule::Primary),
            "both" => Some(RouteRule::Both),
            "block" => Some(RouteRule::Block),
            _ => s.strip_prefix("iface:").filter(|i| valid_iface(i)).map(|i| RouteRule::Iface(i.to_string())),
        }
    }
}

impl Serialize for RouteRule {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.id())
    }
}

impl<'de> Deserialize<'de> for RouteRule {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        RouteRule::from_id(&s).ok_or_else(|| serde::de::Error::custom(format!("неизвестное правило «{s}»")))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct VpnConfig {
    pub mode: VpnMode,
    pub uplink: String,
    pub apps: BTreeMap<String, VpnRule>,
    pub routes: BTreeMap<String, RouteRule>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct VpnTunnel {
    pub iface: String,
    pub kind: String,
    pub ipv4: Option<String>,
    pub ipv6: bool,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

pub fn bypass_iface_mark(iface: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in iface.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    0x5370_0000 | (h & 0x000f_ffff)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ParsedTarget {
    Prefix(IpAddr, u8),
    Domain(String),
}

pub fn parse_target(raw: &str) -> Option<(String, ParsedTarget)> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
        s = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    }
    if let Some(inner) = s.strip_prefix('[') {
        if let Some((ip_part, _)) = inner.split_once(']') {
            if let Ok(ip) = ip_part.parse::<IpAddr>() {
                let bits = if ip.is_ipv4() { 32 } else { 128 };
                return Some((ip.to_string(), ParsedTarget::Prefix(ip, bits)));
            }
        }
    }
    if let Some((addr_s, plen_s)) = s.split_once('/') {
        let ip = addr_s.trim().parse::<IpAddr>().ok()?;
        let plen = plen_s.trim().parse::<u8>().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        if plen > max {
            return None;
        }
        let canon = if plen == max { ip.to_string() } else { format!("{ip}/{plen}") };
        return Some((canon, ParsedTarget::Prefix(ip, plen)));
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        let bits = if ip.is_ipv4() { 32 } else { 128 };
        return Some((ip.to_string(), ParsedTarget::Prefix(ip, bits)));
    }
    if s.matches(':').count() == 1 {
        if let Some((host_part, port_part)) = s.rsplit_once(':') {
            if port_part.bytes().all(|b| b.is_ascii_digit()) {
                s = host_part;
            }
        }
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        let bits = if ip.is_ipv4() { 32 } else { 128 };
        return Some((ip.to_string(), ParsedTarget::Prefix(ip, bits)));
    }
    let d = s.trim_start_matches("*.").trim_matches('.').to_ascii_lowercase();
    if d.is_empty() || d.len() > 253 || !d.contains('.') {
        return None;
    }
    let valid = d.split('.').all(|lbl| {
        !lbl.is_empty()
            && lbl.len() <= 63
            && !lbl.starts_with('-')
            && !lbl.ends_with('-')
            && lbl.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    });
    valid.then_some((d.clone(), ParsedTarget::Domain(d)))
}

pub fn normalize_target(raw: &str) -> Option<String> {
    parse_target(raw).map(|(k, _)| k)
}

pub fn domain_matches(rule_domain: &str, host: &str) -> bool {
    let r = rule_domain.trim_start_matches("*.").trim_end_matches('.').to_ascii_lowercase();
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if r.is_empty() || h.is_empty() {
        return false;
    }
    if h == r {
        return true;
    }
    h.len() > r.len()
        && h.ends_with(&r)
        && h.as_bytes().get(h.len() - r.len() - 1) == Some(&b'.')
}

pub fn root_domain(host: &str) -> String {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = h.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return h;
    }
    let two_part_tld = matches!(
        (parts[parts.len() - 2], parts[parts.len() - 1]),
        ("co" | "com" | "org" | "net" | "gov" | "ac" | "edu", uk) if uk.len() == 2
    );
    let take = if two_part_tld && parts.len() >= 3 { 3 } else { 2 };
    parts[parts.len() - take..].join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_normalization() {
        assert_eq!(normalize_target("https://www.YouTube.com/watch?v=1"), Some("www.youtube.com".into()));
        assert_eq!(normalize_target("*.claude.ai."), Some("claude.ai".into()));
        assert_eq!(normalize_target("79.127.160.216:443"), Some("79.127.160.216".into()));
        assert_eq!(normalize_target("[2606:4700::1]:443"), Some("2606:4700::1".into()));
        assert_eq!(normalize_target("104.16.0.0/12"), Some("104.16.0.0/12".into()));
        assert_eq!(normalize_target("1.2.3.4/32"), Some("1.2.3.4".into()));
        assert_eq!(normalize_target("bad target"), None);
    }

    #[test]
    fn domain_match_checks() {
        assert!(domain_matches("youtube.com", "youtube.com"));
        assert!(domain_matches("youtube.com", "www.youtube.com."));
        assert!(domain_matches("youtube.com", "rr1.sn-123.youtube.com"));
        assert!(!domain_matches("youtube.com", "notyoutube.com"));
        assert_eq!(root_domain("rr1.sn-abc.googlevideo.com"), "googlevideo.com");
        assert_eq!(root_domain("bbc.co.uk"), "bbc.co.uk");
    }

    #[test]
    fn route_rule_serde() {
        for r in [
            RouteRule::Vpn,
            RouteRule::Direct,
            RouteRule::Primary,
            RouteRule::Both,
            RouteRule::Iface("wlan0".into()),
            RouteRule::Block,
        ] {
            let j = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<RouteRule>(&j).unwrap(), r);
        }
    }
}
