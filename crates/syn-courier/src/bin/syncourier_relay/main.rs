mod probe;
mod server;

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use syn_courier::relay::{random_hex, DEFAULT_RELAY_PORT};
use syn_courier::PeerRole;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RelayConfig {
    pub listen: String,
    pub token: String,
    pub max_peers: usize,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            listen: format!("0.0.0.0:{DEFAULT_RELAY_PORT}"),
            token: String::new(),
            max_peers: 32,
        }
    }
}

fn load_config(path: &PathBuf) -> Result<RelayConfig> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("чтение конфига {}", path.display()))?;
    let cfg: RelayConfig =
        toml::from_str(&text).with_context(|| format!("разбор TOML {}", path.display()))?;
    Ok(cfg)
}

fn print_help() {
    println!(
        "syncourier-relay [serve] [--config PATH] [--listen ADDR] [--token TOKEN]\n\
         syncourier-relay gen-token\n\
         syncourier-relay probe --addr HOST:PORT --token TOKEN [--role client|host] [--name NAME] [--serve]"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help" || a == "help") {
        print_help();
        return;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let res = match args.first().map(String::as_str) {
        Some("gen-token") => {
            println!("{}", random_hex(32));
            Ok(())
        }
        Some("probe") => run_probe(&args[1..]),
        Some("serve") => run_serve(&args[1..]),
        _ => run_serve(&args),
    };

    if let Err(e) = res {
        eprintln!("ошибка: {e:#}");
        std::process::exit(1);
    }
}

fn run_serve(args: &[String]) -> Result<()> {
    let mut cfg_path: Option<PathBuf> = None;
    let mut listen_override: Option<String> = None;
    let mut token_override: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" | "-c" => {
                cfg_path = Some(PathBuf::from(
                    it.next().context("--config требует путь")?,
                ));
            }
            "--listen" | "-l" => {
                listen_override = Some(it.next().context("--listen требует адрес")?.clone());
            }
            "--token" | "-t" => {
                token_override = Some(it.next().context("--token требует значение")?.clone());
            }
            other => bail!("неизвестный аргумент: {other}"),
        }
    }

    let mut cfg = match cfg_path {
        Some(p) => load_config(&p)?,
        None => {
            let def = PathBuf::from("/etc/syncourier-relay/relay.toml");
            if def.is_file() {
                load_config(&def)?
            } else {
                RelayConfig::default()
            }
        }
    };
    if let Some(l) = listen_override {
        cfg.listen = l;
    }
    if let Some(t) = token_override {
        cfg.token = t;
    }
    if cfg.token.trim().is_empty() {
        bail!("не задан token (укажите в relay.toml или через --token)");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(server::serve(cfg))
}

fn run_probe(args: &[String]) -> Result<()> {
    let mut addr = format!("127.0.0.1:{DEFAULT_RELAY_PORT}");
    let mut token = String::new();
    let mut role = PeerRole::Client;
    let mut name = String::from("probe");
    let mut keep_alive = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--addr" | "-a" => addr = it.next().context("--addr требует адрес")?.clone(),
            "--token" | "-t" => token = it.next().context("--token требует значение")?.clone(),
            "--role" | "-r" => {
                let raw = it.next().context("--role требует client|host")?;
                role = PeerRole::parse(raw).context("роль должна быть client или host")?;
            }
            "--name" | "-n" => name = it.next().context("--name требует имя")?.clone(),
            "--serve" => keep_alive = true,
            other => bail!("неизвестный аргумент probe: {other}"),
        }
    }
    if token.trim().is_empty() {
        bail!("probe требует --token");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(probe::run(addr, token, role, name, keep_alive))
}
