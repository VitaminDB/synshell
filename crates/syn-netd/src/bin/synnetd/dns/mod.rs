use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use syn_netd::{domain_matches, parse_target, Config, ParsedTarget, RouteRule};

const MONITOR: &str = "/run/systemd/resolve/io.systemd.Resolve.Monitor";
const CAP: usize = 32768;

type HookFn = Arc<dyn Fn(IpAddr, RouteRule) + Send + Sync>;

#[derive(Default)]
pub struct Names {
    map: HashMap<IpAddr, String>,
    order: VecDeque<IpAddr>,
    resolved_domains: HashMap<String, BTreeSet<IpAddr>>,
    cfg: Option<Arc<RwLock<Config>>>,
    hook: Option<HookFn>,
    pub live: bool,
}

impl Names {
    pub fn get(&self, ip: &IpAddr) -> Option<String> {
        self.map.get(ip).cloned()
    }

    pub fn set_routing_hook(&mut self, cfg: Arc<RwLock<Config>>, hook: HookFn) {
        self.cfg = Some(cfg);
        self.hook = Some(hook);
    }

    pub fn put(&mut self, ip: IpAddr, name: String) -> bool {
        let is_new = !self.map.contains_key(&ip);
        if self.map.insert(ip, name).is_none() {
            self.order.push_back(ip);
            while self.order.len() > CAP {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
        is_new
    }

    pub fn put_domain_ip(&mut self, domain: &str, ip: IpAddr) -> bool {
        self.resolved_domains.entry(domain.to_string()).or_default().insert(ip)
    }

    pub fn ips_for_domain(&self, domain: &str) -> BTreeSet<IpAddr> {
        let mut out = self.resolved_domains.get(domain).cloned().unwrap_or_default();
        for (ip, host) in &self.map {
            if domain_matches(domain, host) {
                out.insert(*ip);
            }
        }
        out
    }
}

fn match_domain_rule(cfg: &Config, host: &str) -> Option<(String, RouteRule)> {
    let mut best: Option<(String, RouteRule)> = None;
    for (k, rule) in &cfg.vpn.routes {
        if let Some((_, ParsedTarget::Domain(dom))) = parse_target(k) {
            if domain_matches(&dom, host) && best.as_ref().is_none_or(|(b, _)| dom.len() > b.len()) {
                best = Some((dom, rule.clone()));
            }
        }
    }
    best
}

fn parse(v: &serde_json::Value, names: &Mutex<Names>) -> (Option<HookFn>, Vec<(IpAddr, RouteRule)>) {
    let p = v.get("parameters").unwrap_or(v);
    let question = p
        .get("question")
        .and_then(|q| q.as_array())
        .and_then(|q| q.first())
        .and_then(|q| q.get("name"))
        .and_then(|n| n.as_str());
    let Some(answers) = p.get("answer").and_then(|a| a.as_array()) else { return (None, Vec::new()) };
    let mut n = names.lock().unwrap();
    let cfg_snap = n.cfg.as_ref().map(|c| c.read().unwrap().clone());
    let hook = n.hook.clone();
    let mut matched = Vec::new();
    for a in answers {
        let rr = a.get("rr").unwrap_or(a);
        let Some(addr) = rr.get("address").and_then(|x| x.as_array()) else { continue };
        let bytes: Vec<u8> = addr.iter().filter_map(|b| b.as_u64()).map(|b| b as u8).collect();
        let ip = match bytes.len() {
            4 => IpAddr::from([bytes[0], bytes[1], bytes[2], bytes[3]]),
            16 => IpAddr::from(<[u8; 16]>::try_from(bytes.as_slice()).unwrap()),
            _ => continue,
        };
        let name = question.or_else(|| rr.get("key").and_then(|k| k.get("name")).and_then(|n| n.as_str()));
        if let Some(name) = name {
            let clean = name.trim_end_matches('.').to_string();
            n.put(ip, clean.clone());
            if let Some(c) = &cfg_snap {
                if let Some((dom, rule)) = match_domain_rule(c, &clean) {
                    if n.put_domain_ip(&dom, ip) {
                        matched.push((ip, rule));
                    }
                }
            }
        }
    }
    (hook, matched)
}

pub fn resolve_configured_domains(names: &Arc<Mutex<Names>>, cfg: &Config) -> bool {
    let domains: Vec<String> = cfg
        .vpn
        .routes
        .keys()
        .filter_map(|k| match parse_target(k)? {
            (_, ParsedTarget::Domain(d)) => Some(d),
            _ => None,
        })
        .collect();
    if domains.is_empty() {
        return false;
    }
    let mut changed = false;
    for dom in domains {
        let candidates = if dom.starts_with("www.") { vec![dom.clone()] } else { vec![dom.clone(), format!("www.{dom}")] };
        for host in candidates {
            if let Ok(iter) = (host.as_str(), 443u16).to_socket_addrs() {
                let mut n = names.lock().unwrap();
                for sa in iter {
                    let ip = sa.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        n.put(ip, host.clone());
                        if n.put_domain_ip(&dom, ip) {
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    changed
}

pub fn start(names: Arc<Mutex<Names>>) {
    let _ = std::thread::Builder::new().name("dns".into()).spawn(move || loop {
        if let Ok(mut s) = UnixStream::connect(MONITOR) {
            let req = b"{\"method\":\"io.systemd.Resolve.Monitor.SubscribeQueryResults\",\"more\":true}\0";
            if s.write_all(req).is_ok() {
                names.lock().unwrap().live = true;
                let mut r = BufReader::new(s);
                let mut buf = Vec::new();
                while r.read_until(0, &mut buf).is_ok_and(|n| n > 0) {
                    if buf.last() == Some(&0) {
                        buf.pop();
                    }
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf) {
                        if v.get("error").is_some() {
                            tracing::debug!("resolved: {v}");
                            break;
                        }
                        let (hook, hits) = parse(&v, &names);
                        if let Some(h) = hook {
                            for (ip, rule) in hits {
                                h(ip, rule);
                            }
                        }
                    }
                    buf.clear();
                }
                names.lock().unwrap().live = false;
            }
        }
        std::thread::sleep(Duration::from_secs(30));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_and_domain_match() {
        let n = Mutex::new(Names::default());
        let mut c = Config::default();
        c.vpn.routes.insert("youtube.com".into(), RouteRule::Vpn);
        n.lock().unwrap().set_routing_hook(Arc::new(RwLock::new(c)), Arc::new(|_, _| {}));
        let v: serde_json::Value = serde_json::from_str(
            r#"{"parameters":{"state":"success","question":[{"class":1,"type":1,"name":"www.youtube.com"}],"answer":[{"rr":{"key":{"class":1,"type":5,"name":"www.youtube.com"},"name":"youtube-ui.l.google.com"}},{"rr":{"key":{"class":1,"type":1,"name":"youtube-ui.l.google.com"},"address":[142,250,1,2]}}]},"continues":true}"#,
        )
        .unwrap();
        let (_, hits) = parse(&v, &n);
        assert_eq!(n.lock().unwrap().get(&"142.250.1.2".parse().unwrap()).as_deref(), Some("www.youtube.com"));
        assert_eq!(hits, vec![("142.250.1.2".parse().unwrap(), RouteRule::Vpn)]);
        assert!(n.lock().unwrap().ips_for_domain("youtube.com").contains(&"142.250.1.2".parse().unwrap()));
    }
}
