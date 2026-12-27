//! Home Assistant credentials: `ha_config.json` in the shared data folder,
//! with the token kept in the OS keyring when one is available.
//!
//! When the keyring holds the token, `ha_config.json` stores
//! `{"url", "token": "", "tokenStorage": "keyring"}`. When no system keyring is
//! reachable, it falls back to the legacy plain-text shape `{"url", "token"}`
//! (owner-only on Unix). The token is never in `config.json`, snapshots or logs.

use std::sync::{Arc, Mutex};

use crate::error::CoreError;
use crate::storage::{self, CorePaths};

/// Keyring service and account name for the Home Assistant token.
#[cfg(any(windows, target_os = "linux"))]
const KEYRING_SERVICE: &str = "OctoPad";
#[cfg(any(windows, target_os = "linux"))]
const KEYRING_USER: &str = "home-assistant-token";

/// Where the Home Assistant access token is actually stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenStorage {
    Keyring,
    File,
}

impl TokenStorage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::File => "file",
        }
    }
}

/// Abstract secret store so tests never touch the OS keyring.
pub trait TokenStore: Send + Sync {
    fn get(&self) -> Result<Option<String>, String>;
    fn set(&self, token: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// Real OS keyring backend (Windows Credential Manager / Linux Secret Service).
#[derive(Default)]
pub struct OsKeyring;

#[cfg(any(windows, target_os = "linux"))]
impl OsKeyring {
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| e.to_string())
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl TokenStore for OsKeyring {
    fn get(&self) -> Result<Option<String>, String> {
        match Self::entry()?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn set(&self, token: &str) -> Result<(), String> {
        Self::entry()?
            .set_password(token)
            .map_err(|e| e.to_string())
    }

    fn delete(&self) -> Result<(), String> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl TokenStore for OsKeyring {
    fn get(&self) -> Result<Option<String>, String> {
        Err("no system keyring".into())
    }

    fn set(&self, _token: &str) -> Result<(), String> {
        Err("no system keyring".into())
    }

    fn delete(&self) -> Result<(), String> {
        Err("no system keyring".into())
    }
}

/// In-memory token store for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<String>>);

impl MemoryStore {
    pub fn with(token: &str) -> Self {
        Self(Mutex::new(Some(token.to_string())))
    }

    pub fn peek(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl TokenStore for MemoryStore {
    fn get(&self) -> Result<Option<String>, String> {
        Ok(self.peek())
    }

    fn set(&self, token: &str) -> Result<(), String> {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(token.to_string());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        Ok(())
    }
}

/// Secret store that always fails, simulating a system without a keyring.
#[derive(Default)]
pub struct NoKeyring;

impl TokenStore for NoKeyring {
    fn get(&self) -> Result<Option<String>, String> {
        Err("no system keyring".into())
    }

    fn set(&self, _token: &str) -> Result<(), String> {
        Err("no system keyring".into())
    }

    fn delete(&self) -> Result<(), String> {
        Err("no system keyring".into())
    }
}

/// Default token store: in-memory under tests, OS keyring otherwise.
pub fn default_store() -> Arc<dyn TokenStore> {
    #[cfg(test)]
    {
        Arc::new(MemoryStore::default())
    }
    #[cfg(not(test))]
    {
        Arc::new(OsKeyring)
    }
}

/// URL and long-lived access token. The token is never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub url: String,
    pub token: String,
}

impl Credentials {
    /// Trim both fields and drop a trailing slash from the URL, as the Python
    /// app does when saving.
    pub fn new(url: &str, token: &str) -> Self {
        Self {
            url: url.trim().trim_end_matches('/').to_string(),
            token: token.trim().to_string(),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.url.is_empty() && !self.token.is_empty()
    }
}

fn write_keyring_shape(paths: &CorePaths, url: &str) -> Result<(), CoreError> {
    let value = serde_json::json!({
        "url": url,
        "token": "",
        "tokenStorage": "keyring",
    });
    storage::write_json_private(&paths.ha_config_file(), &value)
}

fn write_plain_shape(paths: &CorePaths, url: &str, token: &str) -> Result<(), CoreError> {
    let value = serde_json::json!({ "url": url, "token": token });
    storage::write_json_private(&paths.ha_config_file(), &value)
}

/// The stored credentials and where the token lives; `None` when the file is
/// missing, unreadable, or lacks a URL or a token.
///
/// If a plain-text token is found in `ha_config.json`, we try to migrate it
/// into `store` and rewrite the file without the token.
pub fn load(paths: &CorePaths, store: &dyn TokenStore) -> Option<(Credentials, TokenStorage)> {
    let text = std::fs::read_to_string(paths.ha_config_file()).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let field = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or("");
    let url = field("url").trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return None;
    }

    let file_token = field("token").trim().to_string();
    if !file_token.is_empty() {
        let creds = Credentials::new(&url, &file_token);
        if store.set(&creds.token).is_ok() {
            if let Err(err) = write_keyring_shape(paths, &creds.url) {
                tracing::warn!("Could not rewrite ha_config.json after keyring migration: {err}");
            }
            return Some((creds, TokenStorage::Keyring));
        }
        return Some((creds, TokenStorage::File));
    }

    if field("tokenStorage") == "keyring" {
        return match store.get() {
            Ok(Some(token)) => {
                let creds = Credentials::new(&url, &token);
                creds
                    .is_configured()
                    .then_some((creds, TokenStorage::Keyring))
            }
            Ok(None) => {
                tracing::warn!("ha_config.json references keyring token, but no entry was found");
                None
            }
            Err(err) => {
                tracing::warn!("Could not read Home Assistant token from keyring: {err}");
                None
            }
        };
    }

    None
}

/// Persist credentials, preferring `store` and falling back to `ha_config.json`
/// (owner-only on Unix).
pub fn save(
    paths: &CorePaths,
    store: &dyn TokenStore,
    creds: &Credentials,
) -> Result<TokenStorage, CoreError> {
    if creds.token.is_empty() {
        let _ = store.delete();
        write_plain_shape(paths, &creds.url, "")?;
        return Ok(TokenStorage::File);
    }
    if store.set(&creds.token).is_ok() {
        write_keyring_shape(paths, &creds.url)?;
        Ok(TokenStorage::Keyring)
    } else {
        write_plain_shape(paths, &creds.url, &creds.token)?;
        Ok(TokenStorage::File)
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_trims_and_drops_the_trailing_slash() {
        let creds = Credentials::new("  http://ha.local:8123/ ", " abc \n");
        assert_eq!(creds.url, "http://ha.local:8123");
        assert_eq!(creds.token, "abc");
        assert!(creds.is_configured());
        assert!(!Credentials::new("http://x", "  ").is_configured());
    }

    fn dir(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("octopad-ha-{tag}-{stamp}"))
    }

    #[test]
    fn credentials_round_trip_with_the_python_keys() {
        let paths = CorePaths::at(dir("creds"));
        let store = NoKeyring;
        assert_eq!(load(&paths, &store), None);
        let where_saved = save(
            &paths,
            &store,
            &Credentials::new("http://ha.local:8123/", " tok "),
        )
        .unwrap();
        assert_eq!(where_saved, TokenStorage::File);
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.ha_config_file()).unwrap())
                .unwrap();
        assert_eq!(
            raw,
            serde_json::json!({"url": "http://ha.local:8123", "token": "tok"})
        );
        assert_eq!(
            load(&paths, &store),
            Some((
                Credentials::new("http://ha.local:8123", "tok"),
                TokenStorage::File
            ))
        );
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn keyring_round_trip_keeps_the_token_out_of_the_file() {
        let paths = CorePaths::at(dir("keyring"));
        let store = MemoryStore::default();
        let where_saved = save(
            &paths,
            &store,
            &Credentials::new("http://ha.local:8123/", " secret-tok "),
        )
        .unwrap();
        assert_eq!(where_saved, TokenStorage::Keyring);
        let raw_text = std::fs::read_to_string(paths.ha_config_file()).unwrap();
        assert!(!raw_text.contains("secret-tok"));
        let raw: serde_json::Value = serde_json::from_str(&raw_text).unwrap();
        assert_eq!(
            raw,
            serde_json::json!({
                "url": "http://ha.local:8123",
                "token": "",
                "tokenStorage": "keyring"
            })
        );
        assert_eq!(store.peek().as_deref(), Some("secret-tok"));
        assert_eq!(
            load(&paths, &store),
            Some((
                Credentials::new("http://ha.local:8123", "secret-tok"),
                TokenStorage::Keyring
            ))
        );
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn plain_file_migrates_into_the_keyring_on_load() {
        let paths = CorePaths::at(dir("migrate"));
        let store = MemoryStore::default();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(
            paths.ha_config_file(),
            r#"{"url":"http://ha.local:8123/","token":"legacy-tok"}"#,
        )
        .unwrap();
        let loaded = load(&paths, &store);
        assert_eq!(
            loaded,
            Some((
                Credentials::new("http://ha.local:8123", "legacy-tok"),
                TokenStorage::Keyring
            ))
        );
        assert_eq!(store.peek().as_deref(), Some("legacy-tok"));
        let raw_text = std::fs::read_to_string(paths.ha_config_file()).unwrap();
        assert!(!raw_text.contains("legacy-tok"));
        let raw: serde_json::Value = serde_json::from_str(&raw_text).unwrap();
        assert_eq!(raw["tokenStorage"], "keyring");
        assert_eq!(raw["token"], "");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn saving_an_empty_token_deletes_the_keyring_entry() {
        let paths = CorePaths::at(dir("delete"));
        let store = MemoryStore::with("old-tok");
        let where_saved = save(
            &paths,
            &store,
            &Credentials::new("http://ha.local:8123", ""),
        )
        .unwrap();
        assert_eq!(where_saved, TokenStorage::File);
        assert_eq!(store.peek(), None);
        assert_eq!(load(&paths, &store), None);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn keyring_marker_with_empty_store_loads_as_none() {
        let paths = CorePaths::at(dir("missing-entry"));
        let store = MemoryStore::default();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(
            paths.ha_config_file(),
            r#"{"url":"http://ha.local:8123","token":"","tokenStorage":"keyring"}"#,
        )
        .unwrap();
        assert_eq!(load(&paths, &store), None);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn a_file_without_a_token_or_with_junk_is_not_configured() {
        let paths = CorePaths::at(dir("junk"));
        let store = MemoryStore::default();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.ha_config_file(), r#"{"url":"http://x"}"#).unwrap();
        assert_eq!(load(&paths, &store), None);
        std::fs::write(paths.ha_config_file(), "not json").unwrap();
        assert_eq!(load(&paths, &store), None);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let paths = CorePaths::at(dir("perm"));
        save(&paths, &NoKeyring, &Credentials::new("http://x", "tok")).unwrap();
        let mode = std::fs::metadata(paths.ha_config_file())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn debug_never_shows_the_token() {
        let text = format!("{:?}", Credentials::new("http://x", "secret-token"));
        assert!(!text.contains("secret-token"), "{text}");
    }
}
