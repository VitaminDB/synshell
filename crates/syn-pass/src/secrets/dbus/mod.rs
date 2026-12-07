use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str, Type, Value};
use zbus::{interface, ObjectServer};

use crate::secrets::crypto::{negotiate_dh, SessionCipher};
use crate::secrets::store::SecretStore;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SecretStruct {
    pub session: OwnedObjectPath,
    pub parameters: Vec<u8>,
    pub value: Vec<u8>,
    pub content_type: String,
}

pub const BUS_NAME: &str = "org.freedesktop.secrets";
pub const SERVICE_PATH: &str = "/org/freedesktop/secrets";

pub struct SecretState {
    pub store: Mutex<SecretStore>,
    pub sessions: Mutex<HashMap<String, SessionCipher>>,
    next_session: AtomicU64,
}

impl SecretState {
    pub fn new(store: SecretStore) -> Arc<Self> {
        Arc::new(Self {
            store: Mutex::new(store),
            sessions: Mutex::new(HashMap::new()),
            next_session: AtomicU64::new(1),
        })
    }

    fn alloc_session(&self, cipher: SessionCipher) -> OwnedObjectPath {
        let id = self.next_session.fetch_add(1, Ordering::Relaxed);
        let path = format!("/org/freedesktop/secrets/session/s{id}");
        self.sessions.lock().unwrap().insert(path.clone(), cipher);
        OwnedObjectPath::try_from(path).unwrap()
    }

    fn cipher(&self, session: &OwnedObjectPath) -> zbus::fdo::Result<SessionCipher> {
        self.sessions
            .lock()
            .unwrap()
            .get(session.as_str())
            .cloned()
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("unknown session: {}", session.as_str())))
    }
}

fn root_path() -> OwnedObjectPath {
    OwnedObjectPath::try_from("/").unwrap()
}

pub fn collection_path(col_id: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("/org/freedesktop/secrets/collection/{col_id}")).unwrap()
}

pub fn alias_path(alias: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("/org/freedesktop/secrets/aliases/{alias}")).unwrap()
}

pub fn item_path(col_id: &str, item_id: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("/org/freedesktop/secrets/collection/{col_id}/{item_id}")).unwrap()
}

fn parse_item_path(p: &OwnedObjectPath) -> Option<(String, String)> {
    let rest = p.as_str().strip_prefix("/org/freedesktop/secrets/collection/")?;
    let (col, item) = rest.split_once('/')?;
    if col.is_empty() || item.is_empty() || item.contains('/') {
        return None;
    }
    Some((col.to_string(), item.to_string()))
}

fn parse_collection_path(p: &OwnedObjectPath) -> Option<String> {
    let rest = p.as_str().strip_prefix("/org/freedesktop/secrets/collection/")?;
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    Some(rest.to_string())
}

fn extract_str(props: &HashMap<String, Value<'_>>, key: &str) -> Option<String> {
    let v = props.get(key)?;
    match v {
        Value::Str(s) => Some(s.to_string()),
        _ => String::try_from(v.try_clone().ok()?).ok(),
    }
}

fn extract_attrs(props: &HashMap<String, Value<'_>>, key: &str) -> HashMap<String, String> {
    let Some(v) = props.get(key) else {
        return HashMap::new();
    };
    if let Value::Dict(d) = v {
        let mut out = HashMap::new();
        for (k, val) in d.iter() {
            if let (Value::Str(ks), Value::Str(vs)) = (k, val) {
                out.insert(ks.to_string(), vs.to_string());
            }
        }
        return out;
    }
    HashMap::new()
}

fn extract_bytes(v: &Value<'_>) -> Option<Vec<u8>> {
    match v {
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for el in arr.iter() {
                if let Value::U8(b) = el {
                    out.push(*b);
                } else {
                    return None;
                }
            }
            Some(out)
        }
        _ => None,
    }
}

pub struct ServiceIface {
    pub state: Arc<SecretState>,
}

#[interface(name = "org.freedesktop.Secret.Service")]
impl ServiceIface {
    async fn open_session(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        algorithm: &str,
        input: Value<'_>,
    ) -> zbus::fdo::Result<(OwnedValue, OwnedObjectPath)> {
        let (cipher, output) = match algorithm {
            "plain" => (SessionCipher::Plain, OwnedValue::from(Str::from(""))),
            "dh-ietf1024-sha256-aes128-cbc-pkcs7" => {
                let bytes = extract_bytes(&input)
                    .ok_or_else(|| zbus::fdo::Error::InvalidArgs("expected byte array for DH input".into()))?;
                let (c, pub_bytes) = negotiate_dh(&bytes)
                    .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
                let val = OwnedValue::try_from(Value::from(pub_bytes))
                    .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
                (c, val)
            }
            other => {
                return Err(zbus::fdo::Error::NotSupported(format!("unsupported algorithm: {other}")));
            }
        };
        let path = self.state.alloc_session(cipher);
        let iface = SessionIface { state: self.state.clone(), path: path.as_str().to_string() };
        let _ = server.at(path.as_str(), iface).await;
        Ok((output, path))
    }

    async fn create_collection(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        properties: HashMap<String, Value<'_>>,
        alias: &str,
    ) -> zbus::fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let label = extract_str(&properties, "org.freedesktop.Secret.Collection.Label").unwrap_or_default();
        let col_id = self
            .state
            .store
            .lock()
            .unwrap()
            .create_collection(&label, alias)
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let path = collection_path(&col_id);
        let _ = server
            .at(path.as_str(), CollectionIface { state: self.state.clone(), col_id: col_id.clone(), alias: None })
            .await;
        if !alias.is_empty() {
            let ap = alias_path(alias);
            let _ = server
                .at(ap.as_str(), CollectionIface { state: self.state.clone(), col_id, alias: Some(alias.to_string()) })
                .await;
        }
        Ok((path, root_path()))
    }

    async fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> zbus::fdo::Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)> {
        let store = self.state.store.lock().unwrap();
        let unlocked = store
            .search_all(&attributes)
            .into_iter()
            .map(|(c, i)| item_path(&c, &i))
            .collect();
        Ok((unlocked, Vec::new()))
    }

    async fn unlock(
        &self,
        objects: Vec<OwnedObjectPath>,
    ) -> zbus::fdo::Result<(Vec<OwnedObjectPath>, OwnedObjectPath)> {
        Ok((objects, root_path()))
    }

    async fn lock(
        &self,
        _objects: Vec<OwnedObjectPath>,
    ) -> zbus::fdo::Result<(Vec<OwnedObjectPath>, OwnedObjectPath)> {
        Ok((Vec::new(), root_path()))
    }

    async fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
    ) -> zbus::fdo::Result<HashMap<OwnedObjectPath, SecretStruct>> {
        let cipher = self.state.cipher(&session)?;
        let store = self.state.store.lock().unwrap();
        let mut out = HashMap::new();
        for p in items {
            let Some((col_id, item_id)) = parse_item_path(&p) else { continue };
            let Some(col) = store.collection(&col_id) else { continue };
            let Some(it) = col.items.iter().find(|i| i.id == item_id) else { continue };
            let (parameters, value) = cipher
                .encrypt(&it.secret)
                .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            out.insert(
                p,
                SecretStruct {
                    session: session.clone(),
                    parameters,
                    value,
                    content_type: it.content_type.clone(),
                },
            );
        }
        Ok(out)
    }

    async fn read_alias(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        let store = self.state.store.lock().unwrap();
        Ok(match store.resolve_alias(name) {
            Some(id) => collection_path(id),
            None => root_path(),
        })
    }

    async fn set_alias(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        name: &str,
        collection: OwnedObjectPath,
    ) -> zbus::fdo::Result<()> {
        let col_id = parse_collection_path(&collection);
        self.state
            .store
            .lock()
            .unwrap()
            .set_alias(name, col_id.as_deref())
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let ap = alias_path(name);
        if let Some(id) = col_id {
            let _ = server
                .at(ap.as_str(), CollectionIface { state: self.state.clone(), col_id: id, alias: Some(name.to_string()) })
                .await;
        } else {
            let _ = server.remove::<CollectionIface, _>(ap.as_str()).await;
        }
        Ok(())
    }

    #[zbus(property)]
    async fn collections(&self) -> Vec<OwnedObjectPath> {
        self.state
            .store
            .lock()
            .unwrap()
            .collections
            .iter()
            .map(|c| collection_path(&c.id))
            .collect()
    }
}

pub struct SessionIface {
    pub state: Arc<SecretState>,
    pub path: String,
}

#[interface(name = "org.freedesktop.Secret.Session")]
impl SessionIface {
    async fn close(&self, #[zbus(object_server)] server: &ObjectServer) -> zbus::fdo::Result<()> {
        self.state.sessions.lock().unwrap().remove(&self.path);
        let _ = server.remove::<SessionIface, _>(self.path.as_str()).await;
        Ok(())
    }
}

pub struct CollectionIface {
    pub state: Arc<SecretState>,
    pub col_id: String,
    pub alias: Option<String>,
}

impl CollectionIface {
    fn effective_id(&self, store: &SecretStore) -> String {
        if let Some(a) = &self.alias {
            if let Some(id) = store.resolve_alias(a) {
                return id.to_string();
            }
        }
        self.col_id.clone()
    }
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl CollectionIface {
    async fn delete(&self, #[zbus(object_server)] server: &ObjectServer) -> zbus::fdo::Result<OwnedObjectPath> {
        let (col_id, item_ids) = {
            let mut store = self.state.store.lock().unwrap();
            let col_id = self.effective_id(&store);
            let ids: Vec<String> = store
                .collection(&col_id)
                .map(|c| c.items.iter().map(|i| i.id.clone()).collect())
                .unwrap_or_default();
            let _ = store.delete_collection(&col_id);
            (col_id, ids)
        };
        for id in item_ids {
            let _ = server.remove::<ItemIface, _>(item_path(&col_id, &id).as_str()).await;
        }
        let _ = server.remove::<CollectionIface, _>(collection_path(&col_id).as_str()).await;
        Ok(root_path())
    }

    async fn search_items(&self, attributes: HashMap<String, String>) -> zbus::fdo::Result<Vec<OwnedObjectPath>> {
        let store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        Ok(store
            .search_in(&col_id, &attributes)
            .into_iter()
            .map(|id| item_path(&col_id, &id))
            .collect())
    }

    async fn create_item(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        properties: HashMap<String, Value<'_>>,
        secret: SecretStruct,
        replace: bool,
    ) -> zbus::fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let cipher = self.state.cipher(&secret.session)?;
        let plain = cipher
            .decrypt(&secret.parameters, &secret.value)
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let label = extract_str(&properties, "org.freedesktop.Secret.Item.Label").unwrap_or_default();
        let attrs = extract_attrs(&properties, "org.freedesktop.Secret.Item.Attributes");
        let (col_id, item_id) = {
            let mut store = self.state.store.lock().unwrap();
            let col_id = self.effective_id(&store);
            let item_id = store
                .create_item(&col_id, label, attrs, plain, secret.content_type, replace)
                .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            (col_id, item_id)
        };
        let path = item_path(&col_id, &item_id);
        let _ = server
            .at(path.as_str(), ItemIface { state: self.state.clone(), col_id, item_id })
            .await;
        Ok((path, root_path()))
    }

    #[zbus(property)]
    async fn items(&self) -> Vec<OwnedObjectPath> {
        let store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        store
            .collection(&col_id)
            .map(|c| c.items.iter().map(|i| item_path(&col_id, &i.id)).collect())
            .unwrap_or_default()
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        let store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        store.collection(&col_id).map(|c| c.label.clone()).unwrap_or_default()
    }

    #[zbus(property)]
    async fn set_label(&self, value: String) -> zbus::fdo::Result<()> {
        let mut store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        if let Some(c) = store.collection_mut(&col_id) {
            c.label = value;
            let _ = store.save();
        }
        Ok(())
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        let store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        store.collection(&col_id).map(|c| c.created).unwrap_or(0)
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        let store = self.state.store.lock().unwrap();
        let col_id = self.effective_id(&store);
        store.collection(&col_id).map(|c| c.modified).unwrap_or(0)
    }
}

pub struct ItemIface {
    pub state: Arc<SecretState>,
    pub col_id: String,
    pub item_id: String,
}

#[interface(name = "org.freedesktop.Secret.Item")]
impl ItemIface {
    async fn delete(&self, #[zbus(object_server)] server: &ObjectServer) -> zbus::fdo::Result<OwnedObjectPath> {
        let _ = self.state.store.lock().unwrap().delete_item(&self.col_id, &self.item_id);
        let _ = server.remove::<ItemIface, _>(item_path(&self.col_id, &self.item_id).as_str()).await;
        Ok(root_path())
    }

    async fn get_secret(&self, session: OwnedObjectPath) -> zbus::fdo::Result<(SecretStruct,)> {
        let cipher = self.state.cipher(&session)?;
        let (secret, content_type) = {
            let store = self.state.store.lock().unwrap();
            let col = store
                .collection(&self.col_id)
                .ok_or_else(|| zbus::fdo::Error::Failed("collection not found".into()))?;
            let it = col
                .items
                .iter()
                .find(|i| i.id == self.item_id)
                .ok_or_else(|| zbus::fdo::Error::Failed("item not found".into()))?;
            (it.secret.clone(), it.content_type.clone())
        };
        let (parameters, value) = cipher
            .encrypt(&secret)
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok((SecretStruct { session, parameters, value, content_type },))
    }

    async fn set_secret(&self, secret: SecretStruct) -> zbus::fdo::Result<()> {
        let cipher = self.state.cipher(&secret.session)?;
        let plain = cipher
            .decrypt(&secret.parameters, &secret.value)
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let mut store = self.state.store.lock().unwrap();
        let col = store
            .collection_mut(&self.col_id)
            .ok_or_else(|| zbus::fdo::Error::Failed("collection not found".into()))?;
        let it = col
            .items
            .iter_mut()
            .find(|i| i.id == self.item_id)
            .ok_or_else(|| zbus::fdo::Error::Failed("item not found".into()))?;
        it.secret = plain;
        if !secret.content_type.is_empty() {
            it.content_type = secret.content_type;
        }
        store.save().map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn attributes(&self) -> HashMap<String, String> {
        let store = self.state.store.lock().unwrap();
        store
            .collection(&self.col_id)
            .and_then(|c| c.items.iter().find(|i| i.id == self.item_id))
            .map(|i| i.attributes.clone())
            .unwrap_or_default()
    }

    #[zbus(property)]
    async fn set_attributes(&self, value: HashMap<String, String>) -> zbus::fdo::Result<()> {
        let mut store = self.state.store.lock().unwrap();
        if let Some(c) = store.collection_mut(&self.col_id) {
            if let Some(i) = c.items.iter_mut().find(|i| i.id == self.item_id) {
                i.attributes = value;
                let _ = store.save();
            }
        }
        Ok(())
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        let store = self.state.store.lock().unwrap();
        store
            .collection(&self.col_id)
            .and_then(|c| c.items.iter().find(|i| i.id == self.item_id))
            .map(|i| i.label.clone())
            .unwrap_or_default()
    }

    #[zbus(property)]
    async fn set_label(&self, value: String) -> zbus::fdo::Result<()> {
        let mut store = self.state.store.lock().unwrap();
        if let Some(c) = store.collection_mut(&self.col_id) {
            if let Some(i) = c.items.iter_mut().find(|i| i.id == self.item_id) {
                i.label = value;
                let _ = store.save();
            }
        }
        Ok(())
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        let store = self.state.store.lock().unwrap();
        store
            .collection(&self.col_id)
            .and_then(|c| c.items.iter().find(|i| i.id == self.item_id))
            .map(|i| i.created)
            .unwrap_or(0)
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        let store = self.state.store.lock().unwrap();
        store
            .collection(&self.col_id)
            .and_then(|c| c.items.iter().find(|i| i.id == self.item_id))
            .map(|i| i.modified)
            .unwrap_or(0)
    }
}

pub async fn register_all(conn: &zbus::Connection, state: Arc<SecretState>) -> anyhow::Result<()> {
    let server = conn.object_server();
    server.at(SERVICE_PATH, ServiceIface { state: state.clone() }).await?;
    let (cols, aliases): (Vec<(String, Vec<String>)>, Vec<(String, String)>) = {
        let store = state.store.lock().unwrap();
        let cols = store
            .collections
            .iter()
            .map(|c| (c.id.clone(), c.items.iter().map(|i| i.id.clone()).collect()))
            .collect();
        let aliases = store.aliases.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        (cols, aliases)
    };
    for (col_id, items) in cols {
        server
            .at(collection_path(&col_id).as_str(), CollectionIface { state: state.clone(), col_id: col_id.clone(), alias: None })
            .await?;
        for item_id in items {
            server
                .at(item_path(&col_id, &item_id).as_str(), ItemIface { state: state.clone(), col_id: col_id.clone(), item_id })
                .await?;
        }
    }
    for (alias, col_id) in aliases {
        server
            .at(alias_path(&alias).as_str(), CollectionIface { state: state.clone(), col_id, alias: Some(alias) })
            .await?;
    }
    conn.request_name(BUS_NAME).await?;
    Ok(())
}
