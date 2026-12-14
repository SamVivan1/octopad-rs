//! The update flow: check the feed, decide what to offer, download and install.
//!
//! Like `ha::runtime`, every network step runs on its own short-lived thread
//! and the worker only polls the result, so a slow server never delays a
//! button press. Phase names and messages follow `octopad_update/controller.py`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::event::Event;
use crate::ha::http::Http;
use crate::semver;
use crate::snapshot::UpdateState;
use crate::storage::{self, CorePaths};

use super::download::{self, DownloadError};
use super::feed;
use super::manifest::Manifest;

/// First automatic check after start, so the page is not stale after a restart.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
/// How often the clock is looked at for the next automatic check.
const LOOK_EVERY: Duration = Duration::from_secs(3600);
/// Seconds between automatic checks.
const CHECK_INTERVAL_S: f64 = 86400.0;

/// Runs a downloaded installer. The app quits right after a successful start so
/// the installer can replace the executable.
pub trait AppInstaller: Send + Sync {
    fn install(&self, installer: &Path) -> Result<(), String>;
}

/// The Inno Setup installer the Python app ships, started silently.
pub struct SilentInstaller;

impl AppInstaller for SilentInstaller {
    fn install(&self, installer: &Path) -> Result<(), String> {
        #[cfg(windows)]
        {
            std::process::Command::new(installer)
                .args([
                    "/SILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CLOSEAPPLICATIONS",
                ])
                .spawn()
                .map(|_| ())
                .map_err(|error| format!("could not start the installer: {error}"))
        }
        #[cfg(not(windows))]
        {
            let _ = installer;
            Err("this system cannot install updates automatically yet".into())
        }
    }
}

/// `"windows"`, `"linux"` or `"macos"`: the key of the app asset in the manifest.
pub fn platform_name() -> &'static str {
    std::env::consts::OS
}

#[derive(Default)]
struct Shared {
    state: UpdateState,
    manifest: Option<Manifest>,
    /// Verified downloads by digest, kept for a retry.
    files: HashMap<String, PathBuf>,
    quit: bool,
}

pub struct UpdateRuntime {
    paths: CorePaths,
    http: Arc<dyn Http>,
    installer: Arc<dyn AppInstaller>,
    keys: Vec<(String, Vec<u8>)>,
    feed_url: String,
    current_version: String,
    platform: &'static str,
    network: bool,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    pad_version: Option<String>,
    started: Option<Instant>,
    first_done: bool,
    last_look: Option<Instant>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn newer(candidate: &str, current: &str) -> bool {
    // An unknown current version counts as older, like the Python controller.
    semver::is_newer(candidate, current).unwrap_or(true)
}

fn older(candidate: &str, current: &str) -> bool {
    matches!(
        semver::compare(candidate, current),
        Ok(std::cmp::Ordering::Less)
    )
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Everything a worker thread needs, cloned out of the runtime.
#[derive(Clone)]
struct Job {
    paths: CorePaths,
    http: Arc<dyn Http>,
    installer: Arc<dyn AppInstaller>,
    keys: Vec<(String, Vec<u8>)>,
    feed_url: String,
    current_version: String,
    platform: &'static str,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    pad_version: Option<String>,
}

impl Job {
    fn emit(&self, phase: &str, message: &str, progress: f32) {
        let mut shared = lock(&self.shared);
        shared.state.phase = phase.into();
        shared.state.message = message.into();
        shared.state.progress = progress;
        self.changed.store(true, Ordering::SeqCst);
    }

    /// Work out what to offer from the manifest and the versions in hand.
    fn offer(&self) {
        let mut shared = lock(&self.shared);
        let Some(manifest) = shared.manifest.clone() else {
            return;
        };
        let app = newer(&manifest.version, &self.current_version).then(|| manifest.version.clone());
        let pad = self
            .pad_version
            .clone()
            .unwrap_or_else(|| self.current_version.clone());
        let firmware = manifest
            .firmware
            .as_ref()
            .filter(|fw| newer(&fw.version, &pad))
            .map(|fw| fw.version.clone());
        let available = app.is_some() || firmware.is_some();
        shared.state.app_version = app;
        shared.state.firmware_version = firmware;
        shared.state.notes_url = Some(manifest.notes_url.clone());
        shared.state.phase = if available { "available" } else { "idle" }.into();
        shared.state.message = if available {
            "An update is available"
        } else {
            "OctoPad is up to date"
        }
        .into();
        shared.state.progress = 0.0;
        self.changed.store(true, Ordering::SeqCst);
    }

    fn check(&self) {
        self.emit("checking", "Checking for updates", 0.0);
        match feed::load_with(&*self.http, &self.keys, &self.feed_url) {
            Ok(manifest) => {
                lock(&self.shared).manifest = Some(manifest);
                let stamp = json!({ "last_check": now_unix() });
                // Failing to record only means we check again sooner.
                let _ = storage::write_json(&self.paths.update_state_file(), &stamp);
                self.offer();
            }
            Err(error) => self.emit("error", &error.0, 0.0),
        }
    }

    fn install_app(&self) {
        let (manifest, cached) = {
            let shared = lock(&self.shared);
            (shared.manifest.clone(), shared.files.clone())
        };
        let Some(manifest) = manifest else {
            return self.emit("error", "no app update can be installed from here", 0.0);
        };
        let asset = manifest.app.get(self.platform);
        let (Some(asset), true) = (asset, newer(&manifest.version, &self.current_version)) else {
            return self.emit("error", "there is no newer app for this computer", 0.0);
        };
        let path = match cached
            .get(&asset.sha256)
            .filter(|p| download::sha256_of(p) == asset.sha256)
        {
            Some(path) => path.clone(),
            None => match self.fetch(asset) {
                Ok(path) => path,
                Err(DownloadError::Cancelled) => {
                    return self.emit("idle", "Update cancelled", 0.0);
                }
                Err(error) => return self.emit("error", &error.to_string(), 0.0),
            },
        };
        lock(&self.shared)
            .files
            .insert(asset.sha256.clone(), path.clone());
        self.emit("installing", "Installing", 0.5);
        match self.installer.install(&path) {
            Ok(()) => {
                self.emit("done", "Installed, restarting", 1.0);
                lock(&self.shared).quit = true;
            }
            Err(message) => self.emit("error", &message, 0.0),
        }
    }

    fn fetch(&self, asset: &super::manifest::Asset) -> Result<PathBuf, DownloadError> {
        let dir = download::fresh_dir()
            .map_err(|e| DownloadError::Failed(format!("download failed: {e}")))?;
        let mut last = -1i32;
        let result = download::download_verified(
            &*self.http,
            &asset.url,
            &asset.sha256,
            asset.size,
            &dir,
            &mut |done, total| {
                // The download is the first half of the bar; one emit per percent.
                let percent = (done * 50).checked_div(total).unwrap_or(0) as i32;
                if percent != last {
                    last = percent;
                    self.emit("downloading", "Downloading", percent as f32 / 100.0);
                }
            },
            &self.cancel,
        );
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }
}

impl UpdateRuntime {
    pub fn new(
        paths: CorePaths,
        http: Arc<dyn Http>,
        installer: Arc<dyn AppInstaller>,
        current_version: String,
    ) -> Self {
        Self {
            paths,
            http,
            installer,
            keys: super::keys::app_public_keys(),
            feed_url: feed::FEED_URL.into(),
            current_version,
            platform: platform_name(),
            network: false,
            shared: Arc::new(Mutex::new(Shared::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            changed: Arc::new(AtomicBool::new(false)),
            pad_version: None,
            started: None,
            first_done: false,
            last_look: None,
        }
    }

    /// Tests point the runtime at their own key, feed and platform.
    #[cfg(test)]
    pub fn with_feed(
        mut self,
        keys: Vec<(String, Vec<u8>)>,
        url: &str,
        platform: &'static str,
    ) -> Self {
        self.keys = keys;
        self.feed_url = url.into();
        self.platform = platform;
        self
    }

    /// Hardware mode only: tests and the headless core never touch the network.
    pub fn enable_network(&mut self) {
        self.network = true;
    }

    pub fn start(&mut self) {
        self.started = Some(Instant::now());
    }

    pub fn state(&self) -> UpdateState {
        lock(&self.shared).state.clone()
    }

    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }

    fn job(&self) -> Job {
        Job {
            paths: self.paths.clone(),
            http: self.http.clone(),
            installer: self.installer.clone(),
            keys: self.keys.clone(),
            feed_url: self.feed_url.clone(),
            current_version: self.current_version.clone(),
            platform: self.platform,
            shared: self.shared.clone(),
            cancel: self.cancel.clone(),
            busy: self.busy.clone(),
            changed: self.changed.clone(),
            pad_version: self.pad_version.clone(),
        }
    }

    /// Run `work` on a thread unless one is already running (double clicks and
    /// the scheduled check land here too).
    fn spawn(&self, work: impl FnOnce(&Job) + Send + 'static) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.cancel.store(false, Ordering::SeqCst);
        let job = self.job();
        let spawned = std::thread::Builder::new()
            .name("octopad-update".into())
            .spawn(move || {
                work(&job);
                job.busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
    }

    pub fn check(&mut self) {
        match semver::is_dev(&self.current_version) {
            Ok(false) => {}
            _ => {
                let job = self.job();
                job.emit("dev", "Development builds do not check for updates", 0.0);
                return;
            }
        }
        self.spawn(|job| job.check());
    }

    pub fn install_app(&mut self) {
        self.spawn(|job| job.install_app());
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// The pad connected or reported its firmware version: re-decide what to
    /// offer, without touching the network.
    pub fn set_pad_version(&mut self, version: Option<String>) {
        if self.pad_version == version {
            return;
        }
        self.pad_version = version;
        let phase = lock(&self.shared).state.phase.clone();
        if matches!(phase.as_str(), "idle" | "available") {
            self.job().offer();
        }
    }

    /// Whether `version` of the pad firmware is older than what the feed carries.
    pub fn firmware_is_older_than_feed(&self, version: &str) -> bool {
        lock(&self.shared)
            .manifest
            .as_ref()
            .and_then(|m| m.firmware.as_ref())
            .is_some_and(|fw| older(version, &fw.version))
    }

    /// Called from the worker loop: schedule automatic checks and report an
    /// install that asked the app to quit.
    pub fn poll(&mut self, now: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        if self.network
            && let Some(started) = self.started
        {
            if !self.first_done && now.duration_since(started) >= FIRST_CHECK_AFTER {
                self.first_done = true;
                self.last_look = Some(now);
                self.check();
            } else if self.first_done
                && self
                    .last_look
                    .is_none_or(|t| now.duration_since(t) >= LOOK_EVERY)
            {
                self.last_look = Some(now);
                if now_unix() - self.last_check() >= CHECK_INTERVAL_S {
                    self.check();
                }
            }
        }
        let mut shared = lock(&self.shared);
        if std::mem::take(&mut shared.quit) {
            events.push(Event::Quit);
        }
        events
    }

    fn last_check(&self) -> f64 {
        std::fs::read_to_string(self.paths.update_state_file())
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|doc| doc.get("last_check").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ha::http::HttpError;
    use crate::ha::http::fake::FakeHttp;
    use crate::update::manifest::testing::{DIGEST, Signer, document};

    const FEED: &str = "https://example.test/latest.json";
    const BYTES: &str = "installer-bytes";

    struct Recorder(Mutex<Vec<PathBuf>>, bool);

    impl AppInstaller for Recorder {
        fn install(&self, installer: &Path) -> Result<(), String> {
            self.0.lock().unwrap().push(installer.to_path_buf());
            if self.1 {
                Err("could not start the installer: denied".into())
            } else {
                Ok(())
            }
        }
    }

    fn digest(bytes: &str) -> String {
        ring::digest::digest(&ring::digest::SHA256, bytes.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    struct Rig {
        rt: UpdateRuntime,
        http: Arc<FakeHttp>,
        installer: Arc<Recorder>,
        root: PathBuf,
    }

    /// A signed feed whose app is `version`, with firmware 0.9.0 and the
    /// installer digest matching `BYTES` unless `bad_digest`.
    fn rig(current: &str, version: &str, bad_digest: bool, deny_install: bool) -> Rig {
        let signer = Signer::new("app-test");
        let mut doc = document("app-test");
        doc["version"] = serde_json::json!(version);
        doc["app"]["windows"]["size"] = serde_json::json!(BYTES.len());
        doc["app"]["windows"]["sha256"] = serde_json::json!(if bad_digest {
            DIGEST.to_string()
        } else {
            digest(BYTES)
        });
        let data = serde_json::to_vec(&doc).unwrap();
        let http = Arc::new(FakeHttp::default());
        http.route_bytes("latest.json", 200, data.clone());
        http.route_bytes("latest.json.sig", 200, signer.sign(&data));
        http.route("OctoPad.exe", 200, BYTES);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("octopad-upd-rt-{stamp}"));
        let installer = Arc::new(Recorder(Mutex::new(Vec::new()), deny_install));
        let rt = UpdateRuntime::new(
            CorePaths::at(root.clone()),
            http.clone(),
            installer.clone(),
            current.into(),
        )
        .with_feed(vec![signer.public()], FEED, "windows");
        Rig {
            rt,
            http,
            installer,
            root,
        }
    }

    fn settle(rt: &mut UpdateRuntime, phases: &[&str]) -> Vec<Event> {
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            events.extend(rt.poll(Instant::now()));
            if phases.contains(&rt.state().phase.as_str()) && !rt.busy.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        events
    }

    #[test]
    fn a_newer_app_is_offered_and_the_check_is_recorded() {
        let mut r = rig("1.0.0", "1.2.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["available", "error"]);
        let state = r.rt.state();
        assert_eq!(state.phase, "available");
        assert_eq!(state.app_version.as_deref(), Some("1.2.0"));
        assert_eq!(
            state.firmware_version, None,
            "no pad version yet, current 1.0.0 > 0.9.0"
        );
        assert_eq!(
            state.notes_url.as_deref(),
            Some("https://example.test/notes")
        );
        let saved = std::fs::read_to_string(r.root.join("update.json")).unwrap();
        assert!(saved.contains("last_check"));
        assert!(r.rt.take_changed());
    }

    #[test]
    fn an_up_to_date_app_says_so() {
        let mut r = rig("1.2.0", "1.2.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["idle", "error"]);
        let state = r.rt.state();
        assert_eq!(
            (state.phase.as_str(), state.message.as_str()),
            ("idle", "OctoPad is up to date")
        );
        assert_eq!(state.app_version, None);
    }

    #[test]
    fn development_builds_do_not_check() {
        let mut r = rig("1.2.0+dev", "9.9.9", false, false);
        r.rt.check();
        assert_eq!(r.rt.state().phase, "dev");
        assert!(r.http.seen().is_empty());
    }

    #[test]
    fn offline_is_an_error_a_user_can_read() {
        let mut r = rig("1.0.0", "1.2.0", false, false);
        let http = Arc::new(FakeHttp::default());
        http.fail(HttpError::Other("dns error".into()));
        r.rt.http = http;
        r.rt.check();
        settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "could not reach the update feed: dns error"
        );
    }

    #[test]
    fn firmware_is_offered_only_when_newer_than_the_pad() {
        let mut r = rig("1.2.0", "1.2.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["idle"]);
        r.rt.set_pad_version(Some("0.8.0".into()));
        let state = r.rt.state();
        assert_eq!(state.phase, "available");
        assert_eq!(state.firmware_version.as_deref(), Some("0.9.0"));
        r.rt.set_pad_version(Some("0.9.0".into()));
        let state = r.rt.state();
        assert_eq!(
            (state.phase.as_str(), state.firmware_version),
            ("idle", None)
        );
    }

    #[test]
    fn installing_downloads_verifies_runs_the_installer_and_quits() {
        let mut r = rig("1.0.0", "1.2.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["available"]);
        r.rt.install_app();
        let events = settle(&mut r.rt, &["done", "error"]);
        assert_eq!(r.rt.state().phase, "done");
        assert!(events.contains(&Event::Quit));
        let ran = r.installer.0.lock().unwrap().clone();
        assert_eq!(ran.len(), 1);
        assert_eq!(std::fs::read_to_string(&ran[0]).unwrap(), BYTES);
        let _ = std::fs::remove_dir_all(ran[0].parent().unwrap());
    }

    #[test]
    fn a_bad_checksum_never_reaches_the_installer() {
        let mut r = rig("1.0.0", "1.2.0", true, false);
        r.rt.check();
        settle(&mut r.rt, &["available"]);
        r.rt.install_app();
        settle(&mut r.rt, &["error"]);
        let state = r.rt.state();
        assert_eq!(state.phase, "error");
        assert_eq!(
            state.message,
            "checksum mismatch, the download was discarded"
        );
        assert!(r.installer.0.lock().unwrap().is_empty());
    }

    #[test]
    fn an_installer_that_cannot_start_is_reported_and_the_app_keeps_running() {
        let mut r = rig("1.0.0", "1.2.0", false, true);
        r.rt.check();
        settle(&mut r.rt, &["available"]);
        r.rt.install_app();
        let events = settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "could not start the installer: denied"
        );
        assert!(!events.contains(&Event::Quit));
    }

    #[test]
    fn nothing_to_install_is_a_clear_error() {
        let mut r = rig("1.2.0", "1.2.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["idle"]);
        r.rt.install_app();
        settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "there is no newer app for this computer"
        );
    }
}
