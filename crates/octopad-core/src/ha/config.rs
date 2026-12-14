//! Home Assistant credentials: `ha_config.json` in the shared data folder.
//!
//! Same two keys the Python app writes (`url`, `token`). The token lives in this
//! file only: not in `config.json`, never in a log line.

use crate::error::CoreError;
use crate::storage::{self, CorePaths};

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

/// The stored credentials; `None` when the file is missing, unreadable or
/// lacks a URL or a token (the Python app treats all of those as "not set").
pub fn load(paths: &CorePaths) -> Option<Credentials> {
    let text = std::fs::read_to_string(paths.ha_config_file()).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let field = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or("");
    let creds = Credentials::new(field("url"), field("token"));
    creds.is_configured().then_some(creds)
}

/// Write `{"url", "token"}` (owner-only on Unix).
pub fn save(paths: &CorePaths, creds: &Credentials) -> Result<(), CoreError> {
    let value = serde_json::json!({ "url": creds.url, "token": creds.token });
    storage::write_json_private(&paths.ha_config_file(), &value)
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
        assert_eq!(load(&paths), None);
        save(&paths, &Credentials::new("http://ha.local:8123/", " tok ")).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.ha_config_file()).unwrap())
                .unwrap();
        assert_eq!(
            raw,
            serde_json::json!({"url": "http://ha.local:8123", "token": "tok"})
        );
        assert_eq!(
            load(&paths),
            Some(Credentials::new("http://ha.local:8123", "tok"))
        );
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn a_file_without_a_token_or_with_junk_is_not_configured() {
        let paths = CorePaths::at(dir("junk"));
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.ha_config_file(), r#"{"url":"http://x"}"#).unwrap();
        assert_eq!(load(&paths), None);
        std::fs::write(paths.ha_config_file(), "not json").unwrap();
        assert_eq!(load(&paths), None);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let paths = CorePaths::at(dir("perm"));
        save(&paths, &Credentials::new("http://x", "tok")).unwrap();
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
