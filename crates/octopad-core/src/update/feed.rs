//! Fetch the signed release feed.

use std::time::Duration;

use crate::ha::http::{Http, HttpError, Method, Request};

use super::keys::app_public_keys;
use super::manifest::{self, Manifest};

pub const FEED_URL: &str =
    "https://github.com/SamVivan1/octopad/releases/latest/download/latest.json";
pub const SIGNATURE_URL: &str =
    "https://github.com/SamVivan1/octopad/releases/latest/download/latest.json.sig";
/// The Rust app's own feed: app installers only, signed with `rust-app-2026`.
pub const RUST_FEED_URL: &str =
    "https://github.com/SamVivan1/octopad-rs/releases/latest/download/latest.json";
/// Where the firmware is released (its own repository).
pub const FIRMWARE_FEED_URL: &str =
    "https://github.com/SamVivan1/octopad-firmware/releases/latest/download/firmware.json";
pub const USER_AGENT: &str = "OctoPad-Updater";
const TIMEOUT: Duration = Duration::from_secs(15);
const LIMIT: usize = 65536;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedError(pub String);

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FeedError {}

fn fetch(http: &dyn Http, url: &str) -> Result<Vec<u8>, FeedError> {
    if !url.starts_with("https://") {
        return Err(FeedError("the update feed must use HTTPS".into()));
    }
    let reach = |why: String| FeedError(format!("could not reach the update feed: {why}"));
    let reply = http
        .send(Request {
            method: Method::Get,
            url,
            bearer: None,
            headers: &[],
            body: None,
            timeout: TIMEOUT,
            https_only: true,
            user_agent: Some(USER_AGENT),
        })
        .map_err(|error| match error {
            HttpError::Timeout => reach("timed out".into()),
            HttpError::Other(text) => reach(text),
        })?;
    if reply.status != 200 {
        return Err(reach(format!("HTTP {}", reply.status)));
    }
    if reply.body.len() > LIMIT {
        return Err(FeedError("the update feed is too large".into()));
    }
    Ok(reply.body)
}

/// Download `latest.json` and its signature and verify them against `keys`.
pub fn load_with(
    http: &dyn Http,
    keys: &[(String, Vec<u8>)],
    feed_url: &str,
) -> Result<Manifest, FeedError> {
    let body = fetch(http, feed_url)?;
    let signature = fetch(http, &format!("{feed_url}.sig"))?;
    manifest::parse(&body, &signature, keys).map_err(|error| FeedError(error.0))
}

/// Download `firmware.json` and its signature and verify them against `keys`.
pub fn load_firmware_with(
    http: &dyn Http,
    keys: &[(String, Vec<u8>)],
    feed_url: &str,
) -> Result<Manifest, FeedError> {
    let body = fetch(http, feed_url)?;
    let signature = fetch(http, &format!("{feed_url}.sig"))?;
    manifest::parse_firmware(&body, &signature, keys).map_err(|error| FeedError(error.0))
}

/// The production feed with the embedded keys.
pub fn load_manifest(http: &dyn Http) -> Result<Manifest, FeedError> {
    load_with(http, &app_public_keys(), FEED_URL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ha::http::fake::FakeHttp;
    use crate::update::manifest::testing::{Signer, document};

    const URL: &str = "https://example.test/latest.json";

    #[test]
    fn the_feed_and_its_signature_are_fetched_and_verified() {
        let signer = Signer::new("app-test");
        let doc = document("app-test");
        let data = serde_json::to_vec(&doc).unwrap();
        let signature = signer.sign(&data);
        let http = FakeHttp::default();
        http.route_bytes("latest.json", 200, data);
        http.route_bytes("latest.json.sig", 200, signature);
        let manifest = load_with(&http, &[signer.public()], URL).unwrap();
        assert_eq!(manifest.version, "1.2.0");
        let seen = http.seen();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|s| s.https_only));
        assert!(seen[1].url.ends_with("latest.json.sig"));
    }

    #[test]
    fn plain_http_is_refused_without_a_request() {
        let http = FakeHttp::default();
        let error = load_with(&http, &[], "http://example.test/latest.json").unwrap_err();
        assert_eq!(error.0, "the update feed must use HTTPS");
        assert!(http.seen().is_empty());
    }

    #[test]
    fn offline_and_bad_status_have_readable_messages() {
        let http = FakeHttp::default();
        http.fail(HttpError::Other("dns error".into()));
        assert_eq!(
            load_with(&http, &[], URL).unwrap_err().0,
            "could not reach the update feed: dns error"
        );
        http.reply(404, "");
        assert_eq!(
            load_with(&http, &[], URL).unwrap_err().0,
            "could not reach the update feed: HTTP 404"
        );
        http.reply(200, &"x".repeat(LIMIT + 1));
        assert_eq!(
            load_with(&http, &[], URL).unwrap_err().0,
            "the update feed is too large"
        );
    }

    #[test]
    fn an_unsigned_feed_is_refused() {
        let signer = Signer::new("app-test");
        let data = serde_json::to_vec(&document("app-test")).unwrap();
        let http = FakeHttp::default();
        http.route_bytes("latest.json", 200, data);
        http.route_bytes("latest.json.sig", 200, vec![0; 70]);
        let error = load_with(&http, &[signer.public()], URL).unwrap_err();
        assert_eq!(error.0, "manifest signature is not valid");
    }
}
