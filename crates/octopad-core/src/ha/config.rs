//! Home Assistant credentials: `ha_config.json` in the shared data folder.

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

    #[test]
    fn debug_never_shows_the_token() {
        let text = format!("{:?}", Credentials::new("http://x", "secret-token"));
        assert!(!text.contains("secret-token"), "{text}");
    }
}
