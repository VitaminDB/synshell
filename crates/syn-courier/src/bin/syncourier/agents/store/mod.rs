use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use syn_courier::{AgentKind, SessionKey};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionMeta {
    pub engine: AgentKind,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    #[serde(default)]
    pub created_by_courier: bool,
    #[serde(default)]
    pub last_used_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreData {
    #[serde(default)]
    sessions: HashMap<String, SessionMeta>,
    #[serde(default)]
    active_session: Option<String>,
    #[serde(default)]
    control_thread_id: Option<i64>,
    #[serde(default)]
    control_pin_msg_id: Option<i64>,
}

pub struct SessionStore {
    path: PathBuf,
    data: Mutex<StoreData>,
}

impl SessionStore {
    pub fn open() -> Self {
        Self::at(syn_courier::data_dir().join("sessions.json"))
    }

    pub fn at(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    fn save_locked(&self, data: &StoreData) {
        if let Some(p) = self.path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec_pretty(data) {
            if std::fs::write(&tmp, bytes).is_ok() {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn get(&self, key: &SessionKey) -> Option<SessionMeta> {
        self.data.lock().unwrap().sessions.get(&key.encode()).cloned()
    }

    pub fn all(&self) -> Vec<SessionMeta> {
        self.data.lock().unwrap().sessions.values().cloned().collect()
    }

    pub fn upsert(&self, key: &SessionKey, f: impl FnOnce(&mut SessionMeta)) -> SessionMeta {
        let mut d = self.data.lock().unwrap();
        let encoded = key.encode();
        let entry = d.sessions.entry(encoded).or_insert_with(|| SessionMeta {
            engine: key.engine,
            id: key.id.clone(),
            ..Default::default()
        });
        f(entry);
        let out = entry.clone();
        self.save_locked(&d);
        out
    }

    pub fn remove(&self, key: &SessionKey) -> Option<SessionMeta> {
        let mut d = self.data.lock().unwrap();
        let encoded = key.encode();
        let removed = d.sessions.remove(&encoded);
        if d.active_session.as_deref() == Some(encoded.as_str()) {
            d.active_session = None;
        }
        self.save_locked(&d);
        removed
    }

    pub fn rebind_id(&self, engine: AgentKind, old_id: &str, new_id: &str) -> Option<SessionMeta> {
        if old_id == new_id {
            return self.get(&SessionKey::new(engine, new_id));
        }
        let mut d = self.data.lock().unwrap();
        let old_key = SessionKey::new(engine, old_id).encode();
        let new_key = SessionKey::new(engine, new_id).encode();
        let mut meta = d.sessions.remove(&old_key)?;
        meta.id = new_id.to_string();
        if d.active_session.as_deref() == Some(old_key.as_str()) {
            d.active_session = Some(new_key.clone());
        }
        d.sessions.insert(new_key, meta.clone());
        self.save_locked(&d);
        Some(meta)
    }

    pub fn find_by_thread(&self, thread_id: i64) -> Option<SessionMeta> {
        self.data
            .lock()
            .unwrap()
            .sessions
            .values()
            .find(|m| m.thread_id == Some(thread_id))
            .cloned()
    }

    pub fn active_session(&self) -> Option<SessionKey> {
        self.data
            .lock()
            .unwrap()
            .active_session
            .as_deref()
            .and_then(SessionKey::parse)
    }

    pub fn set_active_session(&self, key: Option<&SessionKey>) {
        let mut d = self.data.lock().unwrap();
        d.active_session = key.map(SessionKey::encode);
        self.save_locked(&d);
    }

    pub fn control_thread_id(&self) -> Option<i64> {
        self.data.lock().unwrap().control_thread_id
    }

    pub fn set_control_thread_id(&self, id: Option<i64>) {
        let mut d = self.data.lock().unwrap();
        d.control_thread_id = id;
        self.save_locked(&d);
    }
}
