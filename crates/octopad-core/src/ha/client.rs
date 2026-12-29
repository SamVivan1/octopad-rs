//! The calls Home Assistant understands. Messages match `home_assistant.py`.

use std::time::Duration;

use super::config::Credentials;
use super::http::{Http, HttpError, Method, Request};
use crate::actions::ActionResult;

/// `check_connection` allows 3 s in total (the Python read timeout).
pub const TIMEOUT_TEST: Duration = Duration::from_secs(3);
/// A service call allows 5 s.
pub const TIMEOUT_SERVICE: Duration = Duration::from_secs(5);
/// A webhook allows 4 s, as in `platform_actions.py`.
pub const TIMEOUT_WEBHOOK: Duration = Duration::from_secs(4);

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
        headers: &[],
        body: None,
        https_only: false,
        user_agent: None,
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

/// `POST /api/services/<domain>/<service>`. `data` must be an object to be
/// forwarded; `entity_id` is added when not empty.
pub fn call_service(
    http: &dyn Http,
    creds: Option<&Credentials>,
    domain: &str,
    service: &str,
    entity_id: &str,
    data: &serde_json::Value,
) -> ActionResult {
    let Some(creds) = creds.filter(|c| c.is_configured()) else {
        return ActionResult::fail("Home Assistant not configured");
    };
    let mut payload = data.as_object().cloned().unwrap_or_default();
    if !entity_id.is_empty() {
        payload.insert("entity_id".into(), entity_id.into());
    }
    let url = format!("{}/api/services/{domain}/{service}", creds.url);
    let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
    let reply = http.send(Request {
        method: Method::Post,
        url: &url,
        bearer: Some(&creds.token),
        headers: &[],
        body: Some(body),
        https_only: false,
        user_agent: None,
        timeout: TIMEOUT_SERVICE,
    });
    match reply {
        Ok(response) if response.status == 200 => {
            ActionResult::ok(format!("Service {domain}.{service} executed successfully"))
        }
        Ok(response) => {
            let head = &response.body[..response.body.len().min(100)];
            ActionResult::fail(format!(
                "HTTP {}: {}",
                response.status,
                String::from_utf8_lossy(head)
            ))
        }
        Err(error) => ActionResult::fail(format!("Connection error: {error}")),
    }
}

/// `POST` the payload to a webhook URL (no token: the URL is the secret).
pub fn send_webhook(http: &dyn Http, url: &str, payload: &serde_json::Value) -> ActionResult {
    let empty = match payload {
        serde_json::Value::Null => true,
        serde_json::Value::Object(map) => map.is_empty(),
        serde_json::Value::Array(list) => list.is_empty(),
        serde_json::Value::String(text) => text.is_empty(),
        _ => false,
    };
    let body = if empty {
        b"{}".to_vec()
    } else {
        serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec())
    };
    let reply = http.send(Request {
        method: Method::Post,
        url,
        bearer: None,
        headers: &[],
        body: Some(body),
        https_only: false,
        user_agent: None,
        timeout: TIMEOUT_WEBHOOK,
    });
    match reply {
        Ok(response) if (200..300).contains(&response.status) => ActionResult::ok(format!(
            "Webhook sent to Home Assistant (HTTP {})",
            response.status
        )),
        Ok(response) => ActionResult::fail(format!(
            "Action execution error: HTTP Error {}: {}",
            response.status,
            reason(response.status)
        )),
        Err(HttpError::Timeout) => {
            ActionResult::fail("Action execution error: <urlopen error timed out>")
        }
        Err(error) => {
            ActionResult::fail(format!("Action execution error: <urlopen error {error}>"))
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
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

    #[test]
    fn a_service_call_posts_entity_and_data_and_reports_success() {
        let http = FakeHttp::default();
        http.reply(200, "[]");
        let result = call_service(
            &http,
            Some(&creds()),
            "light",
            "turn_on",
            "light.kitchen",
            &serde_json::json!({"brightness": 120}),
        );
        assert_eq!(
            result,
            ActionResult::ok("Service light.turn_on executed successfully")
        );
        let seen = &http.seen()[0];
        assert_eq!(seen.method, Method::Post);
        assert_eq!(seen.url, "http://ha.local:8123/api/services/light/turn_on");
        assert!(seen.had_bearer);
        assert_eq!(seen.timeout, TIMEOUT_SERVICE);
        let sent: serde_json::Value = serde_json::from_str(seen.body.as_ref().unwrap()).unwrap();
        assert_eq!(
            sent,
            serde_json::json!({"brightness": 120, "entity_id": "light.kitchen"})
        );
    }

    #[test]
    fn a_service_call_without_an_entity_sends_only_the_data() {
        let http = FakeHttp::default();
        http.reply(200, "[]");
        call_service(
            &http,
            Some(&creds()),
            "scene",
            "turn_on",
            "",
            &serde_json::Value::Null,
        );
        assert_eq!(http.seen()[0].body.as_deref(), Some("{}"));
    }

    #[test]
    fn service_failures_use_the_python_messages() {
        let http = FakeHttp::default();
        http.reply(404, "x".repeat(150).as_str())
            .fail(HttpError::Timeout)
            .fail(HttpError::Other("refused".into()));
        let call = |http: &FakeHttp| {
            call_service(
                http,
                Some(&creds()),
                "light",
                "toggle",
                "light.a",
                &serde_json::json!({}),
            )
        };
        let first = call(&http);
        assert!(!first.ok);
        assert_eq!(first.message, format!("HTTP 404: {}", "x".repeat(100)));
        assert_eq!(call(&http).message, "Connection error: timed out");
        assert_eq!(call(&http).message, "Connection error: refused");
        let none = call_service(&http, None, "a", "b", "", &serde_json::json!({}));
        assert_eq!(none, ActionResult::fail("Home Assistant not configured"));
    }

    #[test]
    fn a_webhook_posts_the_payload_without_a_token() {
        let http = FakeHttp::default();
        http.reply(200, "").reply(204, "");
        let url = "http://ha.local:8123/api/webhook/abc";
        let sent = send_webhook(&http, url, &serde_json::json!({"a": 1}));
        assert_eq!(
            sent,
            ActionResult::ok("Webhook sent to Home Assistant (HTTP 200)")
        );
        send_webhook(&http, url, &serde_json::json!({}));
        let seen = http.seen();
        assert_eq!(seen[0].body.as_deref(), Some(r#"{"a":1}"#));
        assert!(!seen[0].had_bearer);
        assert_eq!(seen[0].timeout, TIMEOUT_WEBHOOK);
        assert_eq!(
            seen[1].body.as_deref(),
            Some("{}"),
            "an empty payload sends {{}}"
        );
    }

    #[test]
    fn webhook_failures_name_the_cause() {
        let http = FakeHttp::default();
        http.reply(404, "").fail(HttpError::Timeout);
        let url = "http://x/api/webhook/a";
        assert_eq!(
            send_webhook(&http, url, &serde_json::json!({})).message,
            "Action execution error: HTTP Error 404: Not Found"
        );
        assert_eq!(
            send_webhook(&http, url, &serde_json::json!({})).message,
            "Action execution error: <urlopen error timed out>"
        );
    }
}
