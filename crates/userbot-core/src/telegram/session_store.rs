use std::fmt;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use base64::Engine as _;
use grammers_session::SessionData;
use grammers_session::types::{DcOption, PeerInfo, UpdatesState};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6, ToSocketAddrs};

use crate::error::CoreError;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct SessionBlob(Vec<u8>);

impl fmt::Debug for SessionBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SessionBlob")
            .field(&format_args!("[redacted; {} octets]", self.0.len()))
            .finish()
    }
}

impl SessionBlob {
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn from_session_data(data: &SessionData) -> Result<Self, CoreError> {
        let stored = StoredSession {
            home_dc: data.home_dc,
            dc_options: data.dc_options.values().cloned().collect(),
            peer_infos: data.peer_infos.values().cloned().collect(),
            updates_state: data.updates_state.clone(),
        };
        serde_json::to_vec(&stored)
            .map(Self)
            .map_err(|err| CoreError::Serialization(err.to_string()))
    }

    pub fn to_session_data(&self) -> Result<SessionData, CoreError> {
        let stored: StoredSession = serde_json::from_slice(&self.0)
            .map_err(|err| CoreError::Serialization(err.to_string()))?;
        let mut data = SessionData {
            home_dc: stored.home_dc,
            ..Default::default()
        };
        data.dc_options = stored
            .dc_options
            .into_iter()
            .map(|option| (option.id, option))
            .collect();
        data.peer_infos = stored
            .peer_infos
            .into_iter()
            .map(|peer| (peer.id(), peer))
            .collect();
        data.updates_state = stored.updates_state;
        Ok(data)
    }
}

#[derive(Serialize, Deserialize)]
struct StoredSession {
    home_dc: i32,
    dc_options: Vec<DcOption>,
    peer_infos: Vec<PeerInfo>,
    updates_state: UpdatesState,
}

/// Persistance de session injectée par l'hôte (fichier en CLI, Keystore/Keychain en mobile).
#[async_trait]
pub trait SessionStore: Send + Sync + 'static {
    async fn load(&self) -> Result<Option<SessionBlob>, CoreError>;
    async fn save(&self, blob: &SessionBlob) -> Result<(), CoreError>;
    async fn clear(&self) -> Result<(), CoreError>;
}

/// Stockage fichier pour le CLI/POC (permissions 0600 sur Unix).
///
/// Un verrou exclusif (`<fichier>.lock`) est pris au premier accès et conservé tant que le
/// store vit : Telegram ne délivre les updates qu'à une seule connexion par clé de session,
/// donc deux processus partageant le même fichier de session casseraient l'écoute du premier.
pub struct FileSessionStore {
    path: PathBuf,
    lock: std::sync::Mutex<Option<std::fs::File>>,
}

impl FileSessionStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: std::sync::Mutex::new(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lock_path(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(".lock");
        PathBuf::from(name)
    }

    fn acquire_lock(&self) -> Result<(), CoreError> {
        let mut guard = self
            .lock
            .lock()
            .map_err(|_| CoreError::SessionStore("verrou de session empoisonné".to_owned()))?;
        if guard.is_some() {
            return Ok(());
        }
        let lock_path = self.lock_path();
        if let Some(parent) = lock_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;
        match file.try_lock() {
            Ok(()) => {
                *guard = Some(file);
                Ok(())
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                Err(CoreError::SessionLocked(self.path.display().to_string()))
            }
            Err(std::fs::TryLockError::Error(err)) => Err(err.into()),
        }
    }
}

#[async_trait]
impl SessionStore for FileSessionStore {
    async fn load(&self) -> Result<Option<SessionBlob>, CoreError> {
        self.acquire_lock()?;
        match tokio::fs::read(&self.path).await {
            Ok(bytes) => Ok(Some(SessionBlob::from_bytes(bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn save(&self, blob: &SessionBlob) -> Result<(), CoreError> {
        self.acquire_lock()?;
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&self.path, blob.as_bytes()).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            tokio::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600)).await?;
        }
        Ok(())
    }

    async fn clear(&self) -> Result<(), CoreError> {
        self.acquire_lock()?;
        match tokio::fs::remove_file(&self.path).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

/// Stockage mémoire pour les tests.
#[derive(Default)]
pub struct MemorySessionStore {
    blob: std::sync::Mutex<Option<SessionBlob>>,
}

#[async_trait]
impl SessionStore for MemorySessionStore {
    async fn load(&self) -> Result<Option<SessionBlob>, CoreError> {
        self.blob
            .lock()
            .map(|guard| guard.clone())
            .map_err(|_| CoreError::SessionStore("verrou empoisonné".into()))
    }

    async fn save(&self, blob: &SessionBlob) -> Result<(), CoreError> {
        self.blob
            .lock()
            .map(|mut guard| *guard = Some(blob.clone()))
            .map_err(|_| CoreError::SessionStore("verrou empoisonné".into()))
    }

    async fn clear(&self) -> Result<(), CoreError> {
        self.blob
            .lock()
            .map(|mut guard| *guard = None)
            .map_err(|_| CoreError::SessionStore("verrou empoisonné".into()))
    }
}

fn read_u16_be(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn parse_auth_key(bytes: &[u8]) -> Result<[u8; 256], CoreError> {
    if bytes.len() != 256 {
        return Err(CoreError::InvalidSession(format!(
            "clé d'authentification de {} octets (256 attendus)",
            bytes.len()
        )));
    }
    let mut key = [0u8; 256];
    key.copy_from_slice(bytes);
    Ok(key)
}

fn resolve_ipv4(address: &str, port: u16) -> Result<Option<Ipv4Addr>, CoreError> {
    if let Ok(ip) = address.parse::<Ipv4Addr>() {
        return Ok(Some(ip));
    }
    if let Ok(ip) = address.parse::<Ipv6Addr>() {
        return Ok(ip.to_ipv4_mapped());
    }
    let resolved = (address, port)
        .to_socket_addrs()
        .map_err(|err| CoreError::InvalidSession(format!("adresse de session invalide : {err}")))?
        .collect::<Vec<_>>();
    Ok(resolved.iter().find_map(|addr| match addr {
        std::net::SocketAddr::V4(v4) => Some(*v4.ip()),
        std::net::SocketAddr::V6(_) => None,
    }))
}

fn resolve_ipv6(address: &str, port: u16) -> Result<Option<Ipv6Addr>, CoreError> {
    if let Ok(ip) = address.parse::<Ipv6Addr>() {
        return Ok(Some(ip));
    }
    let resolved = (address, port)
        .to_socket_addrs()
        .map_err(|err| CoreError::InvalidSession(format!("adresse de session invalide : {err}")))?
        .collect::<Vec<_>>();
    Ok(resolved.iter().find_map(|addr| match addr {
        std::net::SocketAddr::V6(v6) => Some(*v6.ip()),
        std::net::SocketAddr::V4(_) => None,
    }))
}

/// Importe une `SESSION_STRING` teleproto/Telethon vers `SessionData` grammers.
///
/// Format teleproto : `"1"` + base64(dc_id u8, addr_len u16be, addr, port u16be, auth_key 256).
/// Format Telethon court : `"1"` + base64(dc_id u8, ipv4 4, port u16be, auth_key 256) (263 octets).
pub fn import_teleproto_session_string(session_string: &str) -> Result<SessionData, CoreError> {
    let trimmed = session_string.trim();
    let payload = trimmed
        .strip_prefix('1')
        .ok_or_else(|| CoreError::InvalidSession("préfixe de version '1' manquant".into()))?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .map_err(|err| CoreError::InvalidSession(format!("base64 invalide : {err}")))?;

    if decoded.is_empty() {
        return Err(CoreError::InvalidSession("session vide".into()));
    }
    let dc_id = i32::from(decoded[0]);
    if !(1..=5).contains(&dc_id) {
        return Err(CoreError::InvalidSession(format!(
            "datacenter invalide : {dc_id}"
        )));
    }

    let (ipv4, ipv6, port, key_slice) = if decoded.len() == 263 {
        // Format Telethon : dc_id, ipv4, port, key.
        let ip = Ipv4Addr::new(decoded[1], decoded[2], decoded[3], decoded[4]);
        let port = read_u16_be(&decoded, 5)
            .ok_or_else(|| CoreError::InvalidSession("port tronqué".into()))?;
        (Some(ip), None, port, &decoded[7..])
    } else {
        let first_len = read_u16_be(&decoded, 1)
            .ok_or_else(|| CoreError::InvalidSession("longueur d'adresse tronquée".into()))?;
        let (address, after_address) = if first_len > 100 {
            let bytes = decoded
                .get(1..17)
                .ok_or_else(|| CoreError::InvalidSession("adresse IPv6 tronquée".into()))?;
            let ip = Ipv6Addr::from(
                <[u8; 16]>::try_from(bytes)
                    .map_err(|_| CoreError::InvalidSession("adresse IPv6 invalide".into()))?,
            );
            (SessionAddress::V6(ip), 17usize)
        } else {
            let len = usize::from(first_len);
            let bytes = decoded
                .get(3..3 + len)
                .ok_or_else(|| CoreError::InvalidSession("adresse tronquée".into()))?;
            let text = String::from_utf8(bytes.to_vec())
                .map_err(|_| CoreError::InvalidSession("adresse non UTF-8".into()))?;
            (SessionAddress::Text(text), 3 + len)
        };
        let port = read_u16_be(&decoded, after_address)
            .ok_or_else(|| CoreError::InvalidSession("port tronqué".into()))?;
        let key_offset = after_address + 2;
        let key_slice = decoded
            .get(key_offset..)
            .ok_or_else(|| CoreError::InvalidSession("clé tronquée".into()))?;

        match address {
            SessionAddress::V6(ip) => (None, Some(ip), port, key_slice),
            SessionAddress::Text(text) => {
                let v4 = resolve_ipv4(&text, port)?;
                let v6 = resolve_ipv6(&text, port)?;
                (v4, v6, port, key_slice)
            }
        }
    };

    let auth_key = parse_auth_key(key_slice)?;
    let mut data = SessionData::default();
    let known = data.dc_options.get(&dc_id).cloned();

    let ipv4_addr = match ipv4 {
        Some(ip) => SocketAddrV4::new(ip, port),
        None => known
            .as_ref()
            .map(|option| option.ipv4)
            .unwrap_or_else(|| SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)),
    };
    let ipv6_addr = match ipv6 {
        Some(ip) => SocketAddrV6::new(ip, port, 0, 0),
        None => known
            .as_ref()
            .map(|option| option.ipv6)
            .unwrap_or_else(|| SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, port, 0, 0)),
    };

    let dc_option = DcOption {
        id: dc_id,
        ipv4: ipv4_addr,
        ipv6: ipv6_addr,
        auth_key: Some(auth_key),
    };
    data.home_dc = dc_id;
    data.dc_options.insert(dc_id, dc_option);
    Ok(data)
}

enum SessionAddress {
    Text(String),
    V6(Ipv6Addr),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_native_session(dc_id: u8, addr: &[u8], port: u16, key: &[u8]) -> String {
        let mut raw = Vec::new();
        raw.push(dc_id);
        raw.extend_from_slice(&(addr.len() as u16).to_be_bytes());
        raw.extend_from_slice(addr);
        raw.extend_from_slice(&port.to_be_bytes());
        raw.extend_from_slice(key);
        format!("1{}", base64::engine::general_purpose::STANDARD.encode(raw))
    }

    #[test]
    fn import_teleproto_native_format() {
        let key: Vec<u8> = (0..256).map(|index| index as u8).collect();
        let session = encode_native_session(2, b"149.154.167.51", 443, &key);
        let data = import_teleproto_session_string(&session).unwrap();
        assert_eq!(data.home_dc, 2);
        let option = data.dc_options.get(&2).unwrap();
        assert_eq!(
            option.ipv4,
            SocketAddrV4::new(Ipv4Addr::new(149, 154, 167, 51), 443)
        );
        assert_eq!(
            option.auth_key,
            Some(<[u8; 256]>::try_from(key.as_slice()).unwrap())
        );
    }

    #[test]
    fn import_telethon_short_format() {
        let key: Vec<u8> = vec![7u8; 256];
        let mut raw = vec![4u8, 149, 154, 167, 54];
        raw.extend_from_slice(&443u16.to_be_bytes());
        raw.extend_from_slice(&key);
        let session = format!("1{}", base64::engine::general_purpose::STANDARD.encode(raw));
        let data = import_teleproto_session_string(&session).unwrap();
        assert_eq!(data.home_dc, 4);
        assert_eq!(data.dc_options.get(&4).unwrap().ipv4.port(), 443);
    }

    #[test]
    fn rejects_invalid_session() {
        assert!(import_teleproto_session_string("2abc").is_err());
        assert!(import_teleproto_session_string("1%%%").is_err());
    }

    #[test]
    fn blob_roundtrip_redacts_debug() {
        let data = SessionData::default();
        let blob = SessionBlob::from_session_data(&data).unwrap();
        let rendered = format!("{blob:?}");
        assert!(rendered.contains("redacted"));
        let restored = blob.to_session_data().unwrap();
        assert_eq!(restored.home_dc, data.home_dc);
        assert_eq!(restored.dc_options.len(), data.dc_options.len());
    }

    #[tokio::test]
    async fn file_store_locks_session_exclusively() {
        let path = std::env::temp_dir().join(format!(
            "userbot-session-lock-{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = FileSessionStore::new(&path);
        let blob = SessionBlob::from_session_data(&SessionData::default()).unwrap();
        store.save(&blob).await.unwrap();
        assert!(store.load().await.unwrap().is_some());

        let second = FileSessionStore::new(&path);
        let error = second.load().await.unwrap_err();
        assert!(matches!(error, CoreError::SessionLocked(_)));

        store.clear().await.unwrap();
        let _ = std::fs::remove_file(store.lock_path());
        let _ = std::fs::remove_file(&path);
    }
}
