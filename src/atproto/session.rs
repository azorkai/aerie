//! Where sessions live between runs: the OS credential store, never `config.json`.
//!
//! Windows Credential Manager, macOS Keychain, Linux Secret Service (via the `keyring` crate).
//! Windows limits one credential to 2560 bytes (stored as UTF-16), and two JWTs plus metadata
//! can come close to that, so a session is split over two entries per account: the refresh
//! token with its metadata, and the access token.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};

const SERVICE: &str = "aerie";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub did: String,
    pub handle: String,
    pub access_jwt: String,
    pub refresh_jwt: String,
    /// Base URL of the account's PDS (also where XRPC calls go).
    pub pds: String,
}

/// Tokens are secrets: never print them.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("did", &self.did)
            .field("handle", &self.handle)
            .field("pds", &self.pds)
            .field("tokens", &"<redacted>")
            .finish()
    }
}

pub trait TokenStore: Send + Sync {
    fn load(&self, did: &str) -> Result<Option<Session>>;
    fn save(&self, session: &Session) -> Result<()>;
    fn clear(&self, did: &str) -> Result<()>;
}

#[derive(Serialize, Deserialize)]
struct Meta {
    did: String,
    handle: String,
    pds: String,
    refresh_jwt: String,
}

/// The OS keychain. Service `aerie`; entries `<did>` and `<did>#access`.
#[derive(Default)]
pub struct KeyringStore;

fn entry(user: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, user).map_err(|e| anyhow!("OS keychain unavailable: {e}"))
}

fn read(user: &str) -> Result<Option<String>> {
    match entry(user)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("read OS keychain: {e}")),
    }
}

fn delete(user: &str) -> Result<()> {
    match entry(user)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("delete from OS keychain: {e}")),
    }
}

impl TokenStore for KeyringStore {
    fn load(&self, did: &str) -> Result<Option<Session>> {
        let Some(text) = read(did)? else {
            return Ok(None);
        };
        let meta: Meta = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(_) => {
                // Unreadable leftovers are useless; drop them instead of failing forever.
                log::warn!("keychain entry for {did} is not an aerie session; removing it");
                self.clear(did).ok();
                return Ok(None);
            }
        };
        let access = read(&format!("{did}#access"))?.unwrap_or_default();
        Ok(Some(Session {
            did: meta.did,
            handle: meta.handle,
            access_jwt: access,
            refresh_jwt: meta.refresh_jwt,
            pds: meta.pds,
        }))
    }

    fn save(&self, s: &Session) -> Result<()> {
        let meta = Meta {
            did: s.did.clone(),
            handle: s.handle.clone(),
            pds: s.pds.clone(),
            refresh_jwt: s.refresh_jwt.clone(),
        };
        let text = serde_json::to_string(&meta).context("encode session")?;
        entry(&s.did)?
            .set_password(&text)
            .map_err(|e| anyhow!("write OS keychain: {e}"))?;
        entry(&format!("{}#access", s.did))?
            .set_password(&s.access_jwt)
            .map_err(|e| anyhow!("write OS keychain: {e}"))
    }

    fn clear(&self, did: &str) -> Result<()> {
        delete(did)?;
        delete(&format!("{did}#access"))
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(pub Mutex<HashMap<String, Session>>);

impl MemoryStore {
    pub fn get(&self, did: &str) -> Option<Session> {
        self.0.lock().ok()?.get(did).cloned()
    }

    pub fn len(&self) -> usize {
        self.0.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl TokenStore for MemoryStore {
    fn load(&self, did: &str) -> Result<Option<Session>> {
        Ok(self.get(did))
    }
    fn save(&self, session: &Session) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow!("poisoned"))?
            .insert(session.did.clone(), session.clone());
        Ok(())
    }
    fn clear(&self, did: &str) -> Result<()> {
        self.0.lock().map_err(|_| anyhow!("poisoned"))?.remove(did);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            did: "did:plc:test".into(),
            handle: "nobody.test".into(),
            access_jwt: "dummy-access".into(),
            refresh_jwt: "dummy-refresh".into(),
            pds: "https://pds.test".into(),
        }
    }

    #[test]
    fn debug_never_shows_tokens() {
        let s = format!("{:?}", session());
        assert!(!s.contains("dummy"), "{s}");
        assert!(s.contains("nobody.test"));
    }

    #[test]
    fn memory_store_roundtrip() {
        let store = MemoryStore::default();
        assert!(store.load("did:plc:test").unwrap().is_none());
        store.save(&session()).unwrap();
        assert_eq!(store.load("did:plc:test").unwrap(), Some(session()));
        store.clear("did:plc:test").unwrap();
        assert!(store.is_empty());
    }

    /// Writes, reads and deletes a dummy entry under the real service name in the OS store.
    #[test]
    #[ignore = "touches the OS credential store"]
    fn os_keychain_roundtrip() {
        let store = KeyringStore;
        let mut s = session();
        s.did = "did:plc:aerietestroundtrip".into();
        store.save(&s).unwrap();
        assert_eq!(store.load(&s.did).unwrap(), Some(s.clone()));
        store.clear(&s.did).unwrap();
        assert_eq!(store.load(&s.did).unwrap(), None);
        store.clear(&s.did).unwrap();
    }
}
