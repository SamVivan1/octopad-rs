//! The calls Home Assistant understands. Messages match `home_assistant.py`.

use std::time::Duration;

use super::config::Credentials;
use super::http::{Http, HttpError, Method, Request};

/// `check_connection` allows 3 s in total (the Python read timeout).
pub const TIMEOUT_TEST: Duration = Duration::from_secs(3);

/// Result of `GET /api/`: connected or not, and what to tell the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub ok: bool,
    pub message: String,
}

pub fn check_connection(http: &dyn Http, creds: Option<&Credentials>) -> Check {
    let Some(creds) = creds.filter(|c| c.is_configured()) else {
        return Check {
            ok: false,
            message: "Home Assistant URL or Token not configured".into(),
        };
    };
    let url = format!("{}/api/", creds.url);
    let reply = http.send(Request {
        method: Method::Get,
        url: &url,
        bearer: Some(&creds.token),
        body: None,
        timeout: TIMEOUT_TEST,
    });
    let (ok, message) = match reply {
        Ok(response) if response.status == 200 => (true, "Connected to Home Assistant".to_string()),
        Ok(response) if response.status == 401 => (
            false,
            "Authentication failed (401 Unauthorized) \u{2014} check the token".to_string(),
        ),
        Ok(response) => (
            false,
            format!("Server responded with HTTP {}", response.status),
        ),
        Err(HttpError::Timeout) => (
            false,
            format!("Connection timeout to {} (check the LAN)", creds.url),
        ),
        Err(error) => (false, format!("Failed to reach Home Assistant: {error}")),
    };
    Check { ok, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ha::http::fake::FakeHttp;

    fn creds() -> Credentials {
        Credentials::new("http://ha.local:8123/", "tok")
    }

    #[test]
    fn a_200_means_connected_and_sends_the_token_to_api() {
        let http = FakeHttp::default();
        http.reply(200, r#"{"message":"API running."}"#);
        let check = check_connection(&http, Some(&creds()));
        assert_eq!(
            check,
            Check {
                ok: true,
                message: "Connected to Home Assistant".into()
            }
        );
        let seen = http.seen();
        assert_eq!(seen[0].url, "http://ha.local:8123/api/");
        assert!(seen[0].had_bearer);
        assert_eq!(seen[0].timeout, TIMEOUT_TEST);
    }

    #[test]
    fn failures_are_classified_with_the_python_messages() {
        let http = FakeHttp::default();
        http.reply(401, "")
            .reply(500, "")
            .fail(HttpError::Timeout)
            .fail(HttpError::Other("connection refused".into()));
        let messages: Vec<String> = (0..4)
            .map(|_| check_connection(&http, Some(&creds())).message)
            .collect();
        assert_eq!(
            messages,
            [
                "Authentication failed (401 Unauthorized) \u{2014} check the token",
                "Server responded with HTTP 500",
                "Connection timeout to http://ha.local:8123 (check the LAN)",
                "Failed to reach Home Assistant: connection refused",
            ]
        );
    }

    #[test]
    fn nothing_is_sent_without_credentials() {
        let http = FakeHttp::default();
        let check = check_connection(&http, None);
        assert!(!check.ok);
        assert_eq!(check.message, "Home Assistant URL or Token not configured");
        assert!(http.seen().is_empty());
    }
}
