use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const AAD: &[u8] = b"synpass-secrets/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretItem {
    pub id: String,
    pub label: String,
    pub attributes: HashMap<String, String>,
    pub secret: Vec<u8>,
    pub content_type: String,
    pub created: u64,
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretCollection {
    pub id: String,
    pub label: String,
    pub created: u64,
    pub modified: u64,
    pub items: Vec<SecretItem>,
    #[serde(skip)]
    pub transient: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Persisted {
    aliases: HashMap<String, String>,
    collections: Vec<SecretCollection>,
    next_id: u64,
}

#[derive(Serialize, Deserialize)]
struct SealedFile {
    v: u32,
    nonce: String,
    data: String,
}

pub struct SecretStore {
    dir: PathBuf,
    key: Zeroizing<[u8; 32]>,
    pub aliases: HashMap<String, String>,
    pub collections: Vec<SecretCollection>,
    next_id: u64,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("synpass")
}

fn write_atomic_0600(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn load_or_create_key(dir: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let kp = dir.join("secrets.key");
    if let Ok(raw) = std::fs::read(&kp) {
        if raw.len() == 32 {
            let mut k = Zeroizing::new([0u8; 32]);
            k.copy_from_slice(&raw);
            return Ok(k);
        }
    }
    let mut k = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(k.as_mut()).map_err(|e| anyhow!("getrandom: {e}"))?;
    write_atomic_0600(&kp, k.as_ref())?;
    Ok(k)
}

fn ensure_builtins(aliases: &mut HashMap<String, String>, collections: &mut Vec<SecretCollection>) {
    let t = now_secs();
    if !collections.iter().any(|c| c.id == "default") {
        collections.insert(
            0,
            SecretCollection {
                id: "default".into(),
                label: "Default".into(),
                created: t,
                modified: t,
                items: Vec::new(),
                transient: false,
            },
        );
    }
    if !collections.iter().any(|c| c.id == "session") {
        collections.push(SecretCollection {
            id: "session".into(),
            label: "Session".into(),
            created: t,
            modified: t,
            items: Vec::new(),
            transient: true,
        });
    }
    aliases.entry("default".into()).or_insert_with(|| "default".into());
}

fn sanitize_id(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '_' })
        .collect();
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "col".into()
    } else {
        trimmed.into()
    }
}

impl SecretStore {
    pub fn open_default() -> Result<Self> {
        Self::open_in(default_dir())
    }

    pub fn open_in(dir: PathBuf) -> Result<Self> {
        let key = load_or_create_key(&dir)?;
        let path = dir.join("secrets.enc");
        let mut persisted = if let Ok(raw) = std::fs::read(&path) {
            let sealed: SealedFile = serde_json::from_slice(&raw).context("parse secrets.enc")?;
            let nonce = B64.decode(&sealed.nonce).context("decode nonce")?;
            let ct = B64.decode(&sealed.data).context("decode data")?;
            let cipher = XChaCha20Poly1305::new(key.as_ref().into());
            let plain = cipher
                .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad: AAD })
                .map_err(|_| anyhow!("decrypt secrets.enc failed"))?;
            serde_json::from_slice::<Persisted>(&plain).unwrap_or_default()
        } else {
            Persisted::default()
        };
        if persisted.next_id == 0 {
            persisted.next_id = 1;
        }
        ensure_builtins(&mut persisted.aliases, &mut persisted.collections);
        let store = Self {
            dir,
            key,
            aliases: persisted.aliases,
            collections: persisted.collections,
            next_id: persisted.next_id,
        };
        if !path.exists() {
            let _ = store.save();
        }
        Ok(store)
    }

    pub fn save(&self) -> Result<()> {
        let persisted = Persisted {
            aliases: self.aliases.clone(),
            collections: self.collections.iter().filter(|c| !c.transient).cloned().collect(),
            next_id: self.next_id,
        };
        let plain = serde_json::to_vec(&persisted)?;
        let mut nonce = [0u8; 24];
        getrandom::getrandom(&mut nonce).map_err(|e| anyhow!("getrandom: {e}"))?;
        let cipher = XChaCha20Poly1305::new(self.key.as_ref().into());
        let ct = cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &plain, aad: AAD })
            .map_err(|_| anyhow!("encrypt secrets.enc failed"))?;
        let sealed = SealedFile { v: 1, nonce: B64.encode(nonce), data: B64.encode(ct) };
        let bytes = serde_json::to_vec(&sealed)?;
        write_atomic_0600(&self.dir.join("secrets.enc"), &bytes)
    }

    pub fn collection(&self, id: &str) -> Option<&SecretCollection> {
        self.collections.iter().find(|c| c.id == id)
    }

    pub fn collection_mut(&mut self, id: &str) -> Option<&mut SecretCollection> {
        self.collections.iter_mut().find(|c| c.id == id)
    }

    pub fn resolve_alias(&self, alias: &str) -> Option<&str> {
        self.aliases.get(alias).map(String::as_str).filter(|id| self.collection(id).is_some())
    }

    pub fn set_alias(&mut self, alias: &str, col_id: Option<&str>) -> Result<()> {
        match col_id {
            Some(id) => {
                self.aliases.insert(alias.to_string(), id.to_string());
            }
            None => {
                self.aliases.remove(alias);
            }
        }
        self.save()
    }

    pub fn create_collection(&mut self, label: &str, alias: &str) -> Result<String> {
        if !alias.is_empty() {
            if let Some(existing) = self.resolve_alias(alias).map(str::to_string) {
                return Ok(existing);
            }
        }
        let base = if !alias.is_empty() { sanitize_id(alias) } else { sanitize_id(label) };
        let mut id = base.clone();
        let mut n = 1u32;
        while self.collection(&id).is_some() {
            id = format!("{base}_{n}");
            n += 1;
        }
        let t = now_secs();
        self.collections.push(SecretCollection {
            id: id.clone(),
            label: if label.is_empty() { id.clone() } else { label.to_string() },
            created: t,
            modified: t,
            items: Vec::new(),
            transient: false,
        });
        if !alias.is_empty() {
            self.aliases.insert(alias.to_string(), id.clone());
        }
        self.save()?;
        Ok(id)
    }

    pub fn delete_collection(&mut self, col_id: &str) -> Result<bool> {
        let prev = self.collections.len();
        self.collections.retain(|c| c.id != col_id);
        self.aliases.retain(|_, v| v != col_id);
        if self.collections.len() != prev {
            self.save()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn create_item(
        &mut self,
        col_id: &str,
        label: String,
        attributes: HashMap<String, String>,
        secret: Vec<u8>,
        content_type: String,
        replace: bool,
    ) -> Result<String> {
        let t = now_secs();
        let ct = if content_type.is_empty() { "text/plain".into() } else { content_type };
        if replace {
            if let Some(col) = self.collection_mut(col_id) {
                if let Some(existing) = col.items.iter_mut().find(|it| it.attributes == attributes) {
                    existing.label = label;
                    existing.secret = secret;
                    existing.content_type = ct;
                    existing.modified = t;
                    let id = existing.id.clone();
                    col.modified = t;
                    self.save()?;
                    return Ok(id);
                }
            }
        }
        let id = format!("i{}", self.next_id);
        self.next_id += 1;
        let col = self.collection_mut(col_id).ok_or_else(|| anyhow!("collection not found: {col_id}"))?;
        col.items.push(SecretItem {
            id: id.clone(),
            label,
            attributes,
            secret,
            content_type: ct,
            created: t,
            modified: t,
        });
        col.modified = t;
        self.save()?;
        Ok(id)
    }

    pub fn delete_item(&mut self, col_id: &str, item_id: &str) -> Result<bool> {
        let Some(col) = self.collection_mut(col_id) else {
            return Ok(false);
        };
        let prev = col.items.len();
        col.items.retain(|i| i.id != item_id);
        if col.items.len() != prev {
            col.modified = now_secs();
            self.save()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn search_in(&self, col_id: &str, attrs: &HashMap<String, String>) -> Vec<String> {
        let Some(col) = self.collection(col_id) else {
            return Vec::new();
        };
        col.items
            .iter()
            .filter(|it| attrs.iter().all(|(k, v)| it.attributes.get(k) == Some(v)))
            .map(|it| it.id.clone())
            .collect()
    }

    pub fn search_all(&self, attrs: &HashMap<String, String>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for col in &self.collections {
            for it in &col.items {
                if attrs.iter().all(|(k, v)| it.attributes.get(k) == Some(v)) {
                    out.push((col.id.clone(), it.id.clone()));
                }
            }
        }
        out
    }

    pub fn item_count(&self) -> usize {
        self.collections.iter().map(|c| c.items.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_pem_persists_cleanly() {
        let dir = std::env::temp_dir().join(format!("synpass-secrets-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut attrs = HashMap::new();
        attrs.insert("service".into(), "ProtonVPN".into());
        attrs.insert("username".into(), "ProtonSession".into());
        let pem = b"{\"Certificate\": \"-----BEGIN CERTIFICATE-----\\nMIIB\\n-----END CERTIFICATE-----\n\"}".to_vec();
        {
            let mut st = SecretStore::open_in(dir.clone()).unwrap();
            let id = st.create_item("default", "Proton".into(), attrs.clone(), pem.clone(), "text/plain".into(), true).unwrap();
            assert!(!id.is_empty());
        }
        {
            let st = SecretStore::open_in(dir.clone()).unwrap();
            let found = st.search_in("default", &attrs);
            assert_eq!(found.len(), 1);
            let it = st.collection("default").unwrap().items.iter().find(|i| i.id == found[0]).unwrap();
            assert_eq!(it.secret, pem);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
