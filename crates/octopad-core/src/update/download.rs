//! Download a release asset and keep it only if size and SHA-256 match.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ring::digest::{Context, SHA256};

use crate::ha::http::{Http, HttpError, Method, Request};

use super::feed::USER_AGENT;

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("download cancelled"),
            Self::Failed(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for DownloadError {}

fn failed(text: impl Into<String>) -> DownloadError {
    DownloadError::Failed(text.into())
}

/// The file name an asset URL ends in, safe to join onto a folder.
fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    let last = last.rsplit('\\').next().unwrap_or("");
    match last {
        "" | "." | ".." => "update.bin".into(),
        name => name.into(),
    }
}

/// A new private folder under the system temp directory.
pub fn fresh_dir() -> std::io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("octopad-update-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetch `url` into `dest_dir`, calling `on_progress(done, total)` as bytes
/// arrive. The file appears under its final name only once the size and digest
/// match; otherwise nothing is left behind.
pub fn download_verified(
    http: &dyn Http,
    url: &str,
    sha256: &str,
    size: u64,
    dest_dir: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf, DownloadError> {
    if !url.starts_with("https://") {
        return Err(failed("downloads must use HTTPS"));
    }
    fs::create_dir_all(dest_dir).map_err(|e| failed(format!("download failed: {e}")))?;
    let path = dest_dir.join(file_name(url));
    let part = path.with_extension(format!(
        "{}part",
        path.extension()
            .map(|e| format!("{}.", e.to_string_lossy()))
            .unwrap_or_default()
    ));
    let result = stream(http, url, sha256, size, &part, on_progress, cancel).and_then(|()| {
        fs::rename(&part, &path).map_err(|e| failed(format!("download failed: {e}")))
    });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| path)
}

fn stream(
    http: &dyn Http,
    url: &str,
    sha256: &str,
    size: u64,
    part: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    let mut file = File::create(part).map_err(|e| failed(format!("download failed: {e}")))?;
    let mut digest = Context::new(&SHA256);
    let mut done = 0u64;
    let mut cancelled = false;
    let mut oversized = false;
    let status = http
        .download(
            Request {
                method: Method::Get,
                url,
                bearer: None,
                headers: &[],
                body: None,
                timeout: TIMEOUT,
                https_only: true,
                user_agent: Some(USER_AGENT),
            },
            &mut |block| {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    return Err("cancelled".into());
                }
                done += block.len() as u64;
                if done > size {
                    oversized = true;
                    return Err("too large".into());
                }
                digest.update(block);
                file.write_all(block).map_err(|e| e.to_string())?;
                on_progress(done, size);
                Ok(())
            },
        )
        .map_err(|error| {
            if cancelled {
                DownloadError::Cancelled
            } else if oversized {
                failed("the download is larger than expected")
            } else {
                failed(match error {
                    HttpError::Timeout => "download failed: timed out".to_string(),
                    HttpError::Other(text) => format!("download failed: {text}"),
                })
            }
        })?;
    if status != 200 {
        return Err(failed(format!("download failed: HTTP {status}")));
    }
    if done != size {
        return Err(failed("the download ended early"));
    }
    file.flush()
        .map_err(|e| failed(format!("download failed: {e}")))?;
    if hex(digest.finish().as_ref()) != sha256 {
        return Err(failed("checksum mismatch, the download was discarded"));
    }
    Ok(())
}

/// SHA-256 of a file, or an empty string if it cannot be read.
pub fn sha256_of(path: &Path) -> String {
    use std::io::Read;
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let mut digest = Context::new(&SHA256);
    let mut block = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut block) {
            Ok(0) => return hex(digest.finish().as_ref()),
            Ok(n) => digest.update(&block[..n]),
            Err(_) => return String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ha::http::fake::FakeHttp;

    const URL: &str = "https://example.test/dl/OctoPad-1.2.0.exe";

    fn digest_of(bytes: &[u8]) -> String {
        hex(ring::digest::digest(&SHA256, bytes).as_ref())
    }

    fn run(
        http: &FakeHttp,
        url: &str,
        bytes: &[u8],
        size: u64,
        cancel: &AtomicBool,
    ) -> (Result<PathBuf, DownloadError>, Vec<(u64, u64)>, PathBuf) {
        let dir = fresh_dir().unwrap();
        let mut seen = Vec::new();
        let result = download_verified(
            http,
            url,
            &digest_of(bytes),
            size,
            &dir,
            &mut |d, t| seen.push((d, t)),
            cancel,
        );
        (result, seen, dir)
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_matching_download_is_kept_and_reports_progress() {
        let bytes = b"installer bytes, long enough for several pieces";
        let http = FakeHttp::default();
        http.reply(200, std::str::from_utf8(bytes).unwrap());
        let (result, seen, dir) = run(
            &http,
            URL,
            bytes,
            bytes.len() as u64,
            &AtomicBool::new(false),
        );
        let path = result.unwrap();
        assert_eq!(path.file_name().unwrap(), "OctoPad-1.2.0.exe");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(seen.last(), Some(&(bytes.len() as u64, bytes.len() as u64)));
        assert!(seen.len() > 1);
        assert_eq!(leftovers(&dir), ["OctoPad-1.2.0.exe"]);
        assert_eq!(sha256_of(&path), digest_of(bytes));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_digest_leaves_nothing() {
        let http = FakeHttp::default();
        http.reply(200, "abcdef");
        let (result, _, dir) = run(&http, URL, b"other", 6, &AtomicBool::new(false));
        assert_eq!(
            result.unwrap_err(),
            failed("checksum mismatch, the download was discarded")
        );
        assert!(leftovers(&dir).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn short_and_oversized_bodies_are_refused() {
        let http = FakeHttp::default();
        http.reply(200, "abc");
        let (result, _, dir) = run(&http, URL, b"abc", 10, &AtomicBool::new(false));
        assert_eq!(result.unwrap_err(), failed("the download ended early"));
        assert!(leftovers(&dir).is_empty());
        http.reply(200, "abcdefgh");
        let (result, _, _) = run(&http, URL, b"abcdefgh", 4, &AtomicBool::new(false));
        assert_eq!(
            result.unwrap_err(),
            failed("the download is larger than expected")
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancelling_stops_the_transfer_and_cleans_up() {
        let http = FakeHttp::default();
        http.reply(200, "abcdefghijklmnop");
        let (result, seen, dir) = run(&http, URL, b"abcdefghijklmnop", 16, &AtomicBool::new(true));
        assert_eq!(result.unwrap_err(), DownloadError::Cancelled);
        assert!(seen.is_empty());
        assert!(leftovers(&dir).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn plain_http_and_bad_status_are_refused() {
        let http = FakeHttp::default();
        let (result, _, dir) = run(
            &http,
            "http://example.test/a.exe",
            b"x",
            1,
            &AtomicBool::new(false),
        );
        assert_eq!(result.unwrap_err(), failed("downloads must use HTTPS"));
        assert!(http.seen().is_empty());
        http.reply(404, "x");
        let (result, _, _) = run(&http, URL, b"x", 1, &AtomicBool::new(false));
        assert_eq!(result.unwrap_err(), failed("download failed: HTTP 404"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_file_name_cannot_escape_the_folder() {
        assert_eq!(file_name("https://h/a/b.exe?x=1"), "b.exe");
        assert_eq!(file_name("https://h/a/"), "update.bin");
        assert_eq!(file_name("https://h/a/..\\..\\evil.exe"), "evil.exe");
        assert_eq!(file_name("https://h/.."), "update.bin");
    }
}
