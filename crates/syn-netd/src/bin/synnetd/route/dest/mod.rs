use std::collections::BTreeMap;
use std::net::IpAddr;

use syn_netd::{parse_target, Config, Mode, ParsedTarget, RouteRule};

use super::{ip, s, Fam, Gw, Snapshot, T_DST};

pub fn collect_family(
    fam: Fam,
    cfg: &Config,
    domain_ips: &dyn Fn(&str) -> Vec<IpAddr>,
) -> BTreeMap<String, RouteRule> {
    let mut out = BTreeMap::new();
    let want_v4 = fam == Fam::V4;
    for (raw, rule) in &cfg.vpn.routes {
        let Some((_, parsed)) = parse_target(raw) else { continue };
        match parsed {
            ParsedTarget::Prefix(addr, plen) => {
                if addr.is_ipv4() != want_v4 {
                    continue;
                }
                let max = if want_v4 { 32 } else { 128 };
                let pfx = if plen == max { addr.to_string() } else { format!("{addr}/{plen}") };
                out.insert(pfx, rule.clone());
            }
            ParsedTarget::Domain(dom) => {
                for addr in domain_ips(&dom) {
                    if addr.is_ipv4() == want_v4 && !addr.is_loopback() && !addr.is_unspecified() {
                        out.entry(addr.to_string()).or_insert_with(|| rule.clone());
                    }
                }
            }
        }
    }
    out
}

pub fn build_cmd(
    fam: Fam,
    prefix: &str,
    rule: &RouteRule,
    gws: &[Gw],
    others: &[Gw],
    pri: Option<&Gw>,
    vpn_gw: Option<&Gw>,
    vpn_iface: Option<&str>,
    vpn_on: bool,
    multi_incomplete: bool,
    mode: Mode,
) -> Option<Vec<String>> {
    let f = fam.flag();
    let tbl = T_DST.to_string();
    let closed = |i: &str| !gws.iter().any(|g| g.iface == i) && others.iter().any(|g| g.iface == i);
    let single = |g: &Gw| {
        let mut c = s(&[f, "route", "replace", prefix]);
        c.extend(g.nexthop());
        c.extend(s(&["table", &tbl]));
        c
    };
    let unreach = || s(&[f, "route", "replace", "unreachable", prefix, "table", &tbl]);
    let multi = || {
        if multi_incomplete || gws.is_empty() {
            unreach()
        } else if let [g] = gws {
            single(g)
        } else {
            let mut c = s(&[f, "route", "replace", prefix, "table", &tbl]);
            for g in gws {
                c.push("nexthop".into());
                c.extend(g.nexthop());
                c.extend(s(&["weight", "1"]));
            }
            c
        }
    };
    match rule {
        RouteRule::Block => Some(s(&[f, "route", "replace", "prohibit", prefix, "table", &tbl])),
        RouteRule::Vpn => match (vpn_gw, vpn_on) {
            (Some(vg), _) => Some(single(vg)),
            (None, true) => Some(unreach()),
            (None, false) => None,
        },
        RouteRule::Direct => {
            if mode == Mode::Both {
                Some(multi())
            } else {
                Some(pri.map(single).unwrap_or_else(unreach))
            }
        }
        RouteRule::Primary => Some(pri.map(single).unwrap_or_else(unreach)),
        RouteRule::Both => Some(multi()),
        RouteRule::Iface(i) => {
            if vpn_on && vpn_iface == Some(i.as_str()) {
                return Some(vpn_gw.map(single).unwrap_or_else(unreach));
            }
            if let Some(g) = gws.iter().find(|g| g.iface == *i) {
                Some(single(g))
            } else if closed(i) {
                Some(unreach())
            } else {
                Some(pri.map(single).unwrap_or_else(unreach))
            }
        }
    }
}

pub fn apply_live_ip(addr: IpAddr, rule: &RouteRule, snap: &Snapshot, cfg: &Config) {
    let fam = if addr.is_ipv4() { Fam::V4 } else { Fam::V6 };
    let (gws, others, vpn_gw) = match fam {
        Fam::V4 => (&snap.v4[..], &snap.v6[..], snap.vpn_v4.as_ref()),
        Fam::V6 => (&snap.v6[..], &snap.v4[..], snap.vpn_v6.as_ref()),
    };
    let primary = super::primary_name(snap, cfg);
    let pri = gws.iter().find(|g| Some(g.iface.as_str()) == primary.as_deref());
    let multi_incomplete = gws.len() == 1 && others.len() >= 2;
    if let Some(cmd) = build_cmd(
        fam,
        &addr.to_string(),
        rule,
        gws,
        others,
        pri,
        vpn_gw,
        snap.vpn.as_deref(),
        snap.vpn.is_some(),
        multi_incomplete,
        cfg.mode,
    ) {
        let a: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let _ = ip(&a);
    }
}
