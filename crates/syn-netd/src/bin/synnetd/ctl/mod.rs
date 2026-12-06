use std::io::Write;

use syn_netd::{normalize_target, AppPolicy, RouteRule, UsbChoice, UsbDecision, VpnMode, VpnRule};

pub fn ctl(args: &[String]) -> anyhow::Result<()> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if a.first() == Some(&"status") {
        let st = syn_netd::status()?;
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    match a.as_slice() {
        ["traffic"] => {
            println!("{}", serde_json::to_string_pretty(&syn_netd::traffic()?)?);
            return Ok(());
        }
        ["conns", rest @ ..] => {
            let mut q = syn_netd::ConnQuery { limit: 50, ..Default::default() };
            if let Some(app) = rest.first().filter(|a| **a != "-") {
                q.app = Some(app.to_string());
            }
            if let Some(t) = rest.get(1) {
                q.text = t.to_string();
            }
            let mut out = std::io::stdout().lock();
            for c in syn_netd::connections(q)? {
                if writeln!(out, "{}", serde_json::to_string(&c)?).is_err() {
                    break;
                }
            }
            return Ok(());
        }
        ["usage", from, to] => {
            println!("{}", serde_json::to_string_pretty(&syn_netd::usage(from, to)?)?);
            return Ok(());
        }
        ["traffic-clear"] => {
            syn_netd::clear_traffic()?;
            return Ok(());
        }
        _ => {}
    }
    let mut c = syn_netd::status()?.config;
    match a.as_slice() {
        ["mode", "primary"] => c.mode = syn_netd::Mode::Primary,
        ["mode", "both"] => c.mode = syn_netd::Mode::Both,
        ["primary", "auto"] => c.primary.clear(),
        ["primary", iface] => c.primary = iface.to_string(),
        ["app", name, "system"] => {
            c.apps.remove(*name);
        }
        ["app", name, p] => {
            let p = AppPolicy::from_id(p).ok_or_else(|| anyhow::anyhow!("выбор: primary, both, iface:<канал>, block или system"))?;
            if p == AppPolicy::Block {
                c.vpn.apps.remove(*name);
            }
            c.apps.insert(name.to_string(), p);
        }
        ["vpn", "mode", "all"] => c.vpn.mode = VpnMode::All,
        ["vpn", "mode", "selected"] => c.vpn.mode = VpnMode::Selected,
        ["vpn", "uplink", "auto"] => c.vpn.uplink.clear(),
        ["vpn", "uplink", iface] => c.vpn.uplink = iface.to_string(),
        ["vpn", "app", name, "system"] => {
            c.vpn.apps.remove(*name);
        }
        ["vpn", "app", name, r] => {
            let rule = VpnRule::from_id(r).ok_or_else(|| anyhow::anyhow!("выбор VPN для программы: vpn, vpn_only, bypass или system"))?;
            if c.apps.get(*name) == Some(&AppPolicy::Block) {
                c.apps.remove(*name);
            }
            c.vpn.apps.insert(name.to_string(), rule);
        }
        ["vpn", "route", target, "off" | "system" | "remove"] => {
            if let Some(k) = normalize_target(target) {
                c.vpn.routes.remove(&k);
            }
            c.vpn.routes.remove(*target);
        }
        ["vpn", "route", target, r] => {
            let key = normalize_target(target).ok_or_else(|| anyhow::anyhow!("укажите домен, IP-адрес или подсеть"))?;
            let rule = RouteRule::from_id(r).ok_or_else(|| anyhow::anyhow!("правило: vpn, direct, primary, both, iface:<канал>, block или off"))?;
            c.vpn.routes.insert(key, rule);
        }
        ["usb", key, choice] => {
            let name = syn_netd::status()?.usb_modems.into_iter().find(|m| m.key == *key).map(|m| m.name).unwrap_or_default();
            match *choice {
                "modem" => {
                    c.usb_devices.insert(key.to_string(), UsbDecision { choice: UsbChoice::Modem, name });
                }
                "no" => {
                    c.usb_devices.insert(key.to_string(), UsbDecision { choice: UsbChoice::No, name });
                }
                "ask" => {
                    c.usb_devices.remove(*key);
                }
                _ => anyhow::bail!("выбор: modem, no или ask"),
            }
        }
        ["usb-dhcp", "on"] => c.usb_dhcp = true,
        ["usb-dhcp", "off"] => c.usb_dhcp = false,
        ["traffic", "on"] => c.traffic.enabled = true,
        ["traffic", "off"] => c.traffic.enabled = false,
        ["traffic-log-mb", n] => c.traffic.log_mb = n.parse()?,
        ["traffic-days", n] => c.traffic.days = n.parse()?,
        _ => anyhow::bail!(
            "synnetd                                      — служба (root)\n\
             synnetd status                               — состояние (JSON)\n\
             synnetd mode primary|both                    — основной канал или все сразу\n\
             synnetd primary <iface>|auto                 — основной канал\n\
             synnetd app <имя> primary|both|iface:<канал>|block|system — канал для программы\n\
             synnetd vpn mode all|selected                — весь трафик через VPN или только выбранные\n\
             synnetd vpn uplink <iface>|auto              — физический канал для самого VPN\n\
             synnetd vpn app <имя> vpn|vpn_only|bypass|system — VPN для программы\n\
             synnetd vpn route <цель> vpn|direct|primary|both|iface:<канал>|block|off — маршрут узла/IP\n\
             synnetd usb <ключ> modem|no|ask              — телефон по USB\n\
             synnetd usb-dhcp on|off                      — поднимать USB-модемы самой службой\n\
             synnetd traffic                              — трафик программ сейчас и за сегодня (JSON)\n\
             synnetd conns [программа|-] [текст]          — последние соединения из журнала\n\
             synnetd usage ГГГГ-ММ-ДД ГГГГ-ММ-ДД          — архив расхода по дням\n\
             synnetd traffic on|off                       — учёт трафика\n\
             synnetd traffic-log-mb N                     — предел журнала соединений, МБ\n\
             synnetd traffic-days N                       — сколько дней хранить архив\n\
             synnetd traffic-clear                        — очистить журнал и архив"
        ),
    }
    let st = syn_netd::set_config(c)?;
    println!("{}", serde_json::to_string_pretty(&st)?);
    Ok(())
}
