use serde::{Deserialize, Serialize};

pub const RELAY_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_RELAY_PORT: u16 = 51050;
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRole {
    Host,
    Client,
}

impl PeerRole {
    pub fn as_str(self) -> &'static str {
        match self {
            PeerRole::Host => "host",
            PeerRole::Client => "client",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "host" | "pc" | "server" => Some(PeerRole::Host),
            "client" | "app" | "phone" | "mobile" => Some(PeerRole::Client),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub role: PeerRole,
    pub name: String,
    #[serde(default)]
    pub addr: String,
    #[serde(default)]
    pub connected_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum RelayFrame {
    Challenge {
        nonce: String,
        version: u32,
    },
    Auth {
        role: PeerRole,
        device_id: String,
        name: String,
        proof: String,
    },
    AuthOk {
        server_version: u32,
        uptime_s: u64,
        peers: Vec<PeerInfo>,
    },
    AuthErr {
        reason: String,
    },
    Ping {
        seq: u64,
        ts_ms: u64,
    },
    Pong {
        seq: u64,
        ts_ms: u64,
        server_ms: u64,
        uptime_s: u64,
        peers: Vec<PeerInfo>,
    },
    Echo {
        id: u64,
        text: String,
        #[serde(default)]
        from: String,
    },
    Peers {
        peers: Vec<PeerInfo>,
    },
    Forward {
        #[serde(default)]
        to: String,
        #[serde(default)]
        from: String,
        payload: serde_json::Value,
    },
    Error {
        message: String,
    },
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read;
            f.read_exact(&mut buf)
        })
        .is_ok();
    if !filled {
        let mut seed = now_ms() ^ ((std::process::id() as u64) << 32);
        for b in &mut buf {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (seed >> 33) as u8;
        }
    }
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(feature = "relay-proto")]
pub mod net {
    use std::time::Duration;

    use anyhow::{bail, Context, Result};
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::{PeerInfo, PeerRole, RelayFrame, MAX_FRAME_LEN, RELAY_PROTOCOL_VERSION};

    pub fn compute_proof(token: &str, nonce: &str, role: PeerRole, device_id: &str) -> String {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(token.as_bytes()).expect("HMAC");
        let msg = format!("{nonce}:{}:{device_id}", role.as_str());
        mac.update(msg.as_bytes());
        let bytes = mac.finalize().into_bytes();
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    pub fn verify_proof(
        token: &str,
        nonce: &str,
        role: PeerRole,
        device_id: &str,
        proof: &str,
    ) -> bool {
        if token.is_empty() || proof.len() != 64 {
            return false;
        }
        let expected = compute_proof(token, nonce, role, device_id);
        let a = expected.as_bytes();
        let b = proof.to_ascii_lowercase();
        let b = b.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for i in 0..a.len() {
            diff |= a[i] ^ b[i];
        }
        diff == 0
    }

    pub async fn write_frame<W: AsyncWriteExt + Unpin>(w: &mut W, frame: &RelayFrame) -> Result<()> {
        let payload = serde_json::to_vec(frame)?;
        if payload.len() > MAX_FRAME_LEN {
            bail!("размер фрейма превышает предел: {}", payload.len());
        }
        let len = (payload.len() as u32).to_be_bytes();
        w.write_all(&len).await?;
        w.write_all(&payload).await?;
        w.flush().await?;
        Ok(())
    }

    pub async fn read_frame<R: AsyncReadExt + Unpin>(r: &mut R) -> Result<Option<RelayFrame>> {
        let mut len_buf = [0u8; 4];
        match r.read_exact(&mut len_buf).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        if len == 0 || len > MAX_FRAME_LEN {
            bail!("недопустимая длина фрейма: {len}");
        }
        let mut buf = vec![0u8; len];
        r.read_exact(&mut buf).await?;
        let frame = serde_json::from_slice(&buf).context("разбор JSON фрейма реле")?;
        Ok(Some(frame))
    }

    pub struct HandshakeResult {
        pub stream: TcpStream,
        pub server_version: u32,
        pub uptime_s: u64,
        pub peers: Vec<PeerInfo>,
    }

    pub async fn connect_and_auth(
        addr: &str,
        token: &str,
        role: PeerRole,
        device_id: &str,
        name: &str,
        timeout: Duration,
    ) -> Result<HandshakeResult> {
        let mut stream = tokio::time::timeout(timeout, TcpStream::connect(addr))
            .await
            .context("таймаут TCP-подключения к реле")?
            .with_context(|| format!("TCP-подключение к {addr}"))?;
        let _ = stream.set_nodelay(true);

        let challenge = tokio::time::timeout(timeout, read_frame(&mut stream))
            .await
            .context("таймаут ожидания challenge")??
            .context("сервер закрыл соединение до challenge")?;

        let (nonce, version) = match challenge {
            RelayFrame::Challenge { nonce, version } => (nonce, version),
            other => bail!("ожидался Challenge, получено: {other:?}"),
        };
        if version != RELAY_PROTOCOL_VERSION {
            bail!("несовместимая версия протокола сервера: {version}");
        }

        let proof = compute_proof(token, &nonce, role, device_id);
        let auth = RelayFrame::Auth {
            role,
            device_id: device_id.to_string(),
            name: name.to_string(),
            proof,
        };
        tokio::time::timeout(timeout, write_frame(&mut stream, &auth))
            .await
            .context("таймаут отправки Auth")??;

        let reply = tokio::time::timeout(timeout, read_frame(&mut stream))
            .await
            .context("таймаут ответа Auth")??
            .context("сервер закрыл соединение после Auth")?;

        match reply {
            RelayFrame::AuthOk {
                server_version,
                uptime_s,
                peers,
            } => Ok(HandshakeResult {
                stream,
                server_version,
                uptime_s,
                peers,
            }),
            RelayFrame::AuthErr { reason } => bail!("отказ авторизации: {reason}"),
            other => bail!("ожидался AuthOk, получено: {other:?}"),
        }
    }
}

#[cfg(all(test, feature = "relay-proto"))]
mod tests {
    use super::*;
    use net::{compute_proof, verify_proof};

    #[test]
    fn proof_validation() {
        let token = "secret-token-123";
        let nonce = "aabbccdd";
        let proof = compute_proof(token, nonce, PeerRole::Client, "dev-1");
        assert!(verify_proof(token, nonce, PeerRole::Client, "dev-1", &proof));
        assert!(!verify_proof("wrong", nonce, PeerRole::Client, "dev-1", &proof));
        assert!(!verify_proof(token, "other", PeerRole::Client, "dev-1", &proof));
        assert!(!verify_proof(token, nonce, PeerRole::Host, "dev-1", &proof));
        assert!(!verify_proof(token, nonce, PeerRole::Client, "dev-2", &proof));
    }

    #[test]
    fn frame_roundtrip() {
        let frame = RelayFrame::Forward {
            to: "host-1".into(),
            from: "phone-1".into(),
            payload: serde_json::json!({"kind": "echo", "text": "привет"}),
        };
        let raw = serde_json::to_string(&frame).unwrap();
        let parsed: RelayFrame = serde_json::from_str(&raw).unwrap();
        assert_eq!(frame, parsed);
    }
}
