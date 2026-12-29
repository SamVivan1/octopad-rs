//! URL and app deep-link validation and safe summarization.
//!
//! Pure logic shared by `config`, `actions`, `platform`, and the UI so key
//! cards, HUD pills, and console logs never expose query tokens or launch
//! dangerous schemes.

/// Schemes explicitly rejected by `open_url` so imported profiles cannot turn
/// a URL button into arbitrary local file or command execution.
const BLOCKED_SCHEMES: [&str; 10] = [
    "file",
    "javascript",
    "data",
    "vbscript",
    "cmd",
    "powershell",
    "pwsh",
    "ms-msdt",
    "search-ms",
    "shell",
];

fn is_valid_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn looks_like_windows_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn split_scheme(raw: &str) -> Option<(&str, &str)> {
    let colon = raw.find(':')?;
    let before = &raw[..colon];
    if before.contains(['/', '?', '#']) {
        return None;
    }
    Some((before, &raw[colon + 1..]))
}

/// Normalize and validate a URL or app deep link.
///
/// Bare web hostnames like `github.com` or `calendar.google.com/calendar` get
/// `https://` prepended. Control characters, local paths, and unsafe schemes
/// are rejected with a user-facing reason.
pub fn normalize_and_validate_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a URL or deep link".into());
    }
    if trimmed.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Err("URL must be a single line without control characters".into());
    }

    if let Some((scheme_raw, _rest)) = split_scheme(trimmed) {
        if looks_like_windows_drive(trimmed) {
            return Err("Local file paths are not allowed; use Launch App instead".into());
        }
        let scheme = scheme_raw.to_ascii_lowercase();
        if !is_valid_scheme(&scheme) {
            return Err(format!("Invalid URL scheme: {scheme_raw}"));
        }
        if BLOCKED_SCHEMES.contains(&scheme.as_str()) {
            return Err(format!("Scheme '{scheme}:' is blocked for safety"));
        }
        return Ok(trimmed.to_string());
    }

    if trimmed.starts_with('/') || trimmed.starts_with('~') || trimmed.contains('\\') {
        return Err("Local file paths are not allowed; use Launch App instead".into());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("URL cannot contain spaces".into());
    }
    Ok(format!("https://{trimmed}"))
}

/// Validate an HTTP/HTTPS URL strictly (used by `http_request`).
pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an HTTP or HTTPS URL".into());
    }
    if trimmed.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Err("URL must be a single line without control characters".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("HTTP Request URL must start with http:// or https://".into());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("URL cannot contain spaces".into());
    }
    Ok(trimmed.to_string())
}

/// Strip query string and fragment so secrets never appear in logs or UI.
pub fn redact_url_query(raw: &str) -> String {
    let trimmed = raw.trim();
    let end = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    trimmed[..end].to_string()
}

/// Friendly, secret-safe label for key cards, auto-labels, and the HUD.
pub fn summarize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Not set up yet".into();
    }
    let no_query = redact_url_query(trimmed);
    if let Some((scheme_raw, rest)) = split_scheme(&no_query) {
        if looks_like_windows_drive(&no_query) {
            return "Invalid path".into();
        }
        let scheme = scheme_raw.to_ascii_lowercase();
        if matches!(scheme.as_str(), "http" | "https") {
            let after_slashes = rest.strip_prefix("//").unwrap_or(rest);
            let authority = after_slashes.split('/').next().unwrap_or_default();
            // Strip optional userinfo (`user:pass@host`).
            let host = authority.rsplit('@').next().unwrap_or(authority).trim();
            return if host.is_empty() {
                format!("{scheme} link")
            } else {
                host.to_string()
            };
        }
        return match scheme.as_str() {
            "obsidian" => "Obsidian link".into(),
            "vscode" | "vscode-insiders" => "VS Code link".into(),
            "notion" => "Notion link".into(),
            "spotify" => "Spotify link".into(),
            "discord" => "Discord link".into(),
            "slack" => "Slack link".into(),
            "steam" => "Steam link".into(),
            "mailto" => "Email link".into(),
            "ms-settings" => "Windows Settings".into(),
            other => format!("{other}:// link"),
        };
    }

    let host = no_query.split('/').next().unwrap_or(&no_query).trim();
    if host.is_empty() {
        "URL".into()
    } else {
        host.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bare_domains_and_allows_deep_links() {
        assert_eq!(
            normalize_and_validate_url("github.com"),
            Ok("https://github.com".into())
        );
        assert_eq!(
            normalize_and_validate_url("  https://calendar.google.com/calendar?tok=secret  "),
            Ok("https://calendar.google.com/calendar?tok=secret".into())
        );
        assert_eq!(
            normalize_and_validate_url("obsidian://open?vault=Work"),
            Ok("obsidian://open?vault=Work".into())
        );
        assert_eq!(
            normalize_and_validate_url("vscode://file/home/me/app"),
            Ok("vscode://file/home/me/app".into())
        );
        assert_eq!(
            normalize_and_validate_url("spotify:track:123"),
            Ok("spotify:track:123".into())
        );
        assert_eq!(
            normalize_and_validate_url("mailto:hi@example.com"),
            Ok("mailto:hi@example.com".into())
        );
        assert_eq!(
            normalize_and_validate_url("ms-settings:display"),
            Ok("ms-settings:display".into())
        );
    }

    #[test]
    fn blocks_dangerous_schemes_paths_and_control_chars() {
        for bad in [
            "",
            "   ",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>",
            "vbscript:msgbox(1)",
            "cmd://whoami",
            "powershell://run",
            "pwsh://run",
            "ms-msdt:/id",
            "search-ms:query=foo",
            "shell:startup",
            "/usr/bin/ls",
            "~/secret",
            "C:\\Windows\\System32\\cmd.exe",
            "https://example.com\nX-Injected: 1",
            "https://example.com\0",
        ] {
            assert!(
                normalize_and_validate_url(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn summarizes_without_leaking_queries_or_userinfo() {
        assert_eq!(
            summarize_url("https://user:pass@github.com/org/repo?token=xyz#frag"),
            "github.com"
        );
        assert_eq!(
            summarize_url("http://192.168.1.50:8080/json/state?k=secret"),
            "192.168.1.50:8080"
        );
        assert_eq!(
            summarize_url("obsidian://open?vault=SecretVault"),
            "Obsidian link"
        );
        assert_eq!(summarize_url("vscode://file/a/b"), "VS Code link");
        assert_eq!(summarize_url("notion://page/123"), "Notion link");
        assert_eq!(summarize_url("spotify:album:abc"), "Spotify link");
        assert_eq!(summarize_url("customapp://foo/bar"), "customapp:// link");
        assert_eq!(summarize_url("docs.rs/tokio"), "docs.rs");
        assert_eq!(
            redact_url_query("https://example.com/hook?key=abc#top"),
            "https://example.com/hook"
        );
    }

    #[test]
    fn validates_http_urls() {
        assert!(validate_http_url("https://discord.com/api/webhooks/1/2").is_ok());
        assert!(validate_http_url("http://192.168.1.20/json/state").is_ok());
        assert!(validate_http_url("ftp://example.com").is_err());
        assert!(validate_http_url("example.com").is_err());
        assert!(validate_http_url("http://bad url").is_err());
    }
}
