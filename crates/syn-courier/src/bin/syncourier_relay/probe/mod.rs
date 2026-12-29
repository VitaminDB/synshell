use std::time::Duration;

use anyhow::Result;
use syn_courier::relay::net::{connect_and_auth, read_frame, write_frame};
use syn_courier::relay::{now_ms, random_hex};
use syn_courier::{PeerRole, RelayFrame};

pub async fn run(
    addr: String,
    token: String,
    role: PeerRole,
    name: String,
    keep_alive: bool,
) -> Result<()> {
    let device_id = format!("{}-{}", role.as_str(), &random_hex(4));
    let hs = connect_and_auth(
        &addr,
        &token,
        role,
        &device_id,
        &name,
        Duration::from_secs(8),
    )
    .await?;
    tracing::info!(
        "авторизован как {device_id} ({}), сервер v{}, uptime {}с, пиров: {}",
        role.as_str(),
        hs.server_version,
        hs.uptime_s,
        hs.peers.len()
    );
    let mut stream = hs.stream;

    let sent_ms = now_ms();
    write_frame(
        &mut stream,
        &RelayFrame::Ping {
            seq: 1,
            ts_ms: sent_ms,
        },
    )
    .await?;

    if !keep_alive {
        while let Some(frame) = read_frame(&mut stream).await? {
            if let RelayFrame::Pong {
                seq,
                ts_ms,
                uptime_s,
                peers,
                ..
            } = frame
            {
                let rtt = now_ms().saturating_sub(ts_ms);
                println!("PONG seq={seq} rtt={rtt}ms uptime={uptime_s}s peers={}", peers.len());
                break;
            }
        }
        write_frame(
            &mut stream,
            &RelayFrame::Echo {
                id: 1,
                text: "probe-echo".into(),
                from: device_id.clone(),
            },
        )
        .await?;
        while let Some(frame) = read_frame(&mut stream).await? {
            if let RelayFrame::Echo { id, text, from } = frame {
                println!("ECHO id={id} from={from} text={text}");
                break;
            }
        }
        return Ok(());
    }

    let mut ping_seq = 2u64;
    let mut interval = tokio::time::interval(Duration::from_secs(20));
    interval.tick().await;

    loop {
        tokio::select! {
            _ = interval.tick() => {
                write_frame(&mut stream, &RelayFrame::Ping { seq: ping_seq, ts_ms: now_ms() }).await?;
                ping_seq += 1;
            }
            frame = read_frame(&mut stream) => {
                let Some(frame) = frame? else {
                    tracing::info!("сервер закрыл соединение");
                    break;
                };
                match frame {
                    RelayFrame::Pong { seq, ts_ms, .. } => {
                        let rtt = now_ms().saturating_sub(ts_ms);
                        tracing::info!("pong seq={seq} rtt={rtt}ms");
                    }
                    RelayFrame::Peers { peers } => {
                        tracing::info!("пиры онлайн: {}", peers.len());
                    }
                    RelayFrame::Forward { from, payload, .. } => {
                        tracing::info!("входящий forward от {from}: {payload}");
                        let text = payload
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("(пусто)");
                        let reply = RelayFrame::Forward {
                            to: from,
                            from: device_id.clone(),
                            payload: serde_json::json!({
                                "kind": "host_reply",
                                "host": name,
                                "text": format!("ПК ({name}) получил: {text}"),
                                "at_ms": now_ms(),
                            }),
                        };
                        write_frame(&mut stream, &reply).await?;
                    }
                    other => {
                        tracing::debug!("фрейм: {other:?}");
                    }
                }
            }
            _ = tokio::signal::ctrl_c() => {
                break;
            }
        }
    }
    Ok(())
}
