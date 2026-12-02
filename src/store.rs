//! Locally saved state: the account list (no secrets) and a few settings, one small JSON file.
//!
//! Location: the OS config dir (`%APPDATA%\aerie\config.json`, `~/.config/aerie/config.json`,
//! `~/Library/Application Support/aerie/config.json`). Override with `AERIE_CONFIG_DIR`.
//! Tokens are **not** stored here: they live in the OS credential store.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountEntry {
    pub did: String,
    pub handle: String,
    pub pds: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Posts with an adult/graphic label are folded behind a button unless this is on.
    pub show_sensitive: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            show_sensitive: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub accounts: Vec<AccountEntry>,
    /// DID of the account to open on start.
    pub active: Option<String>,
    pub settings: Settings,
}

impl Config {
    /// Adds the account or updates its handle / server, and makes it the active one.
    pub fn upsert_account(&mut self, entry: AccountEntry) {
        self.active = Some(entry.did.clone());
        match self.accounts.iter_mut().find(|a| a.did == entry.did) {
            Some(a) => *a = entry,
            None => self.accounts.push(entry),
        }
    }

    /// Removes an account; the active one falls back to the first remaining account.
    pub fn remove_account(&mut self, did: &str) {
        self.accounts.retain(|a| a.did != did);
        if self.active.as_deref() == Some(did) {
            self.active = self.accounts.first().map(|a| a.did.clone());
        }
    }

    pub fn account(&self, did: &str) -> Option<&AccountEntry> {
        self.accounts.iter().find(|a| a.did == did)
    }

    pub fn active_account(&self) -> Option<&AccountEntry> {
        let did = self.active.as_deref()?;
        self.account(did).or_else(|| self.accounts.first())
    }
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("AERIE_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    directories::ProjectDirs::from("", "", "aerie").map(|d| d.config_dir().to_path_buf())
}

pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.json"))
}

/// Reads the config; a missing or unreadable file gives the defaults (and is logged).
pub fn load_from(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            log::warn!(
                "config {} is not valid ({e}); using defaults",
                path.display()
            );
            Config::default()
        }),
        Err(_) => Config::default(),
    }
}

/// Atomic write: temp file, then rename.
pub fn save_to(path: &Path, cfg: &Config) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cfg)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(did: &str, handle: &str) -> AccountEntry {
        AccountEntry {
            did: did.into(),
            handle: handle.into(),
            pds: "https://pds.test".into(),
        }
    }

    #[test]
    fn upsert_activates_and_updates_in_place() {
        let mut c = Config::default();
        c.upsert_account(entry("did:a", "a.test"));
        c.upsert_account(entry("did:b", "b.test"));
        assert_eq!(c.active.as_deref(), Some("did:b"));
        c.upsert_account(entry("did:a", "renamed.test"));
        assert_eq!(c.accounts.len(), 2);
        assert_eq!(c.account("did:a").unwrap().handle, "renamed.test");
        assert_eq!(c.active.as_deref(), Some("did:a"));
    }

    #[test]
    fn removing_the_active_account_falls_back() {
        let mut c = Config::default();
        c.upsert_account(entry("did:a", "a.test"));
        c.upsert_account(entry("did:b", "b.test"));
        c.remove_account("did:b");
        assert_eq!(c.active.as_deref(), Some("did:a"));
        c.remove_account("did:a");
        assert_eq!(c.active, None);
        assert!(c.active_account().is_none());
    }

    #[test]
    fn roundtrip_and_tolerance() {
        let dir = std::env::temp_dir().join(format!("aerie-store-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config::default();
        c.upsert_account(entry("did:a", "a.test"));
        c.settings.theme = ThemeChoice::Dark;
        save_to(&path, &c).unwrap();
        assert_eq!(load_from(&path), c);
        // Corrupt file: defaults, no panic.
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_from(&path), Config::default());
        // Unknown and missing fields are fine.
        std::fs::write(&path, r#"{"future": 1, "settings": {"theme": "light"}}"#).unwrap();
        assert_eq!(load_from(&path).settings.theme, ThemeChoice::Light);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_never_contains_tokens() {
        let mut c = Config::default();
        c.upsert_account(entry("did:a", "a.test"));
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("jwt") && !json.contains("password") && !json.contains("token"));
    }
}
