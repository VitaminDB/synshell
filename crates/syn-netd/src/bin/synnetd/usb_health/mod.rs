use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

const SAMPLE_WINDOW: Duration = Duration::from_secs(2);
const ERR_THRESHOLD: u64 = 50;
const COOLDOWN: Duration = Duration::from_secs(15);
const REBIND_PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
struct Sample {
    ifindex: u32,
    rx_packets: u64,
    rx_errors: u64,
    at: Instant,
}

#[derive(Default)]
pub struct UsbHealth {
    samples: HashMap<String, Sample>,
    last_reset: HashMap<String, Instant>,
}

fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn read_stats(iface: &str) -> Option<(u32, u64, u64)> {
    let base = format!("/sys/class/net/{iface}");
    let ifindex = read_u64(format!("{base}/ifindex"))? as u32;
    let rx_packets = read_u64(format!("{base}/statistics/rx_packets"))?;
    let rx_errors = read_u64(format!("{base}/statistics/rx_errors"))?;
    Some((ifindex, rx_packets, rx_errors))
}

fn usb_bus_id(iface: &str) -> Option<String> {
    let p = std::fs::canonicalize(format!("/sys/class/net/{iface}/device")).ok()?;
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn is_stalled(prev: Sample, ifindex: u32, rx_packets: u64, rx_errors: u64, now: Instant) -> Option<u64> {
    if prev.ifindex != ifindex || now.duration_since(prev.at) < SAMPLE_WINDOW {
        return None;
    }
    let d_pkts = rx_packets.saturating_sub(prev.rx_packets);
    let d_errs = rx_errors.saturating_sub(prev.rx_errors);
    if d_pkts == 0 && d_errs >= ERR_THRESHOLD {
        Some(d_errs)
    } else {
        None
    }
}

fn rebind_driver(iface: String, driver: String, bus_id: String) {
    let unbind = format!("/sys/bus/usb/drivers/{driver}/unbind");
    let bind = format!("/sys/bus/usb/drivers/{driver}/bind");
    if let Err(e) = std::fs::write(&unbind, &bus_id) {
        tracing::warn!("{iface}: не удалось отвязать {driver} ({bus_id}): {e}");
        return;
    }
    std::thread::sleep(REBIND_PAUSE);
    if let Err(e) = std::fs::write(&bind, &bus_id) {
        tracing::warn!("{iface}: не удалось привязать {driver} ({bus_id}): {e}");
    }
}

impl UsbHealth {
    pub fn tick(&mut self, modems: &[syn_netd::UsbModem]) {
        let now = Instant::now();
        let active: Vec<&str> = modems.iter().map(|m| m.iface.as_str()).collect();
        self.samples.retain(|k, _| active.contains(&k.as_str()));

        for m in modems {
            if m.choice == Some(syn_netd::UsbChoice::No) {
                continue;
            }
            let Some((ifindex, rx_packets, rx_errors)) = read_stats(&m.iface) else {
                continue;
            };
            if let Some(&prev) = self.samples.get(&m.iface) {
                if prev.ifindex != ifindex {
                    self.samples.insert(m.iface.clone(), Sample { ifindex, rx_packets, rx_errors, at: now });
                    continue;
                }
                if now.duration_since(prev.at) < SAMPLE_WINDOW {
                    continue;
                }
                if let Some(d_errs) = is_stalled(prev, ifindex, rx_packets, rx_errors, now) {
                    let ready = self.last_reset.get(&m.key).is_none_or(|t| now.duration_since(*t) >= COOLDOWN);
                    if ready {
                        if let Some(bus_id) = usb_bus_id(&m.iface) {
                            tracing::warn!(
                                "{}: завис приём USB-модема ({}, +{} rx_errors при 0 rx_packets) — переподключаю драйвер {}",
                                m.iface,
                                m.driver,
                                d_errs,
                                bus_id
                            );
                            self.last_reset.insert(m.key.clone(), now);
                            self.samples.remove(&m.iface);
                            let iface = m.iface.clone();
                            let driver = m.driver.clone();
                            let _ = std::thread::Builder::new()
                                .name("usb-rebind".into())
                                .spawn(move || rebind_driver(iface, driver, bus_id));
                            continue;
                        }
                    }
                }
            }
            self.samples.insert(m.iface.clone(), Sample { ifindex, rx_packets, rx_errors, at: now });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rx_error_storm_with_zero_packets() {
        let t0 = Instant::now();
        let prev = Sample { ifindex: 7, rx_packets: 253, rx_errors: 100, at: t0 };
        assert_eq!(is_stalled(prev, 7, 253, 800, t0 + Duration::from_secs(2)), Some(700));
        assert_eq!(is_stalled(prev, 7, 253, 800, t0 + Duration::from_secs(1)), None);
        assert_eq!(is_stalled(prev, 7, 254, 800, t0 + Duration::from_secs(2)), None);
        assert_eq!(is_stalled(prev, 7, 253, 120, t0 + Duration::from_secs(2)), None);
        assert_eq!(is_stalled(prev, 8, 253, 800, t0 + Duration::from_secs(2)), None);
    }
}
