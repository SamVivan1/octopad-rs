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

use crossbeam_channel::Sender;

use crate::command::{Command, FirmwareTransport};
use crate::event::Event;
use crate::ha::http::Http;
use crate::semver;
use crate::snapshot::UpdateState;
use crate::storage::{self, CorePaths};
use crate::transport::ble::{OtaRequest, OtaSender};
use crate::transport::serial::PortInfo;

use super::download::{self, DownloadError};
use super::feed;
use super::manifest::{Asset, Manifest};
use super::ota::OtaError;
use super::usb::{self, Flasher, ProcessFlasher};

/// First automatic check after start, so the page is not stale after a restart.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(5);
/// A failed first check (no network yet right after login) is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
const RETRIES: u8 = 3;
/// How often the clock is looked at for the next automatic check.
const LOOK_EVERY: Duration = Duration::from_secs(3600);
/// How long the pad has to report the new version after a firmware update.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
/// Seconds between automatic checks.
const CHECK_INTERVAL_S: f64 = 86400.0;

/// Runs a downloaded installer. The app quits right after a successful start so
/// the installer can replace the executable.
pub trait AppInstaller: Send + Sync {
    fn install(&self, installer: &Path) -> Result<(), String>;
}

/// Windows: the Inno Setup installer, started silently. Linux: the `.deb`.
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
        #[cfg(target_os = "linux")]
        {
            super::deb::install(installer)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = installer;
            Err("this system cannot install updates automatically yet".into())
        }
    }
}

/// The Python app version whose pad behaviour this app matches. A firmware
/// image says which app it needs (`min_app`); the Rust app's own version
/// (0.1.x) says nothing about that, so the check uses this instead. Raise it
/// only after the new protocol features are ported. 2.9.3 changed only the
/// firmware signing key, so the pad behaves as 2.9.2 did. 2.10.0 added `CAPS`
/// / `padtype` and 2.10.1 made B1 the pad's own control; both are ported.
pub const PAD_PARITY_VERSION: &str = "2.10.1";

/// The key of this app's asset in the manifest: `"rust-windows"` or
/// `"rust-linux"`. The Python app owns `"windows"` and `"linux"` (its own
/// installers), so the Rust app must never pick those up: a feed without a
/// `rust-*` entry simply offers it no app update.
pub fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "rust-windows",
        "linux" => "rust-linux",
        _ => "rust-unsupported",
    }
}

#[derive(Default)]
struct Shared {
    state: UpdateState,
    manifest: Option<Manifest>,
    /// The Rust app's own feed: the only source of app updates.
    app_manifest: Option<Manifest>,
    /// Verified downloads by digest, kept for a retry.
    files: HashMap<String, PathBuf>,
    quit: bool,
    /// Firmware version the pad last reported.
    pad_version: Option<String>,
}

type Ports = Arc<dyn Fn() -> Vec<PortInfo> + Send + Sync>;

pub struct UpdateRuntime {
    paths: CorePaths,
    http: Arc<dyn Http>,
    installer: Arc<dyn AppInstaller>,
    keys: Vec<(String, Vec<u8>)>,
    feed_url: String,
    /// The firmware feed: its firmware entry replaces the one in `feed_url`.
    firmware_keys: Vec<(String, Vec<u8>)>,
    firmware_feed_url: Option<String>,
    app_keys: Vec<(String, Vec<u8>)>,
    app_feed_url: String,
    current_version: String,
    /// The version `min_app` is checked against ([`PAD_PARITY_VERSION`]).
    parity_version: String,
    platform: &'static str,
    network: bool,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    commands: Option<Sender<Command>>,
    ble: Arc<Mutex<Option<OtaSender>>>,
    flasher: Arc<dyn Flasher>,
    ports: Ports,
    esptool: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    confirm_timeout: Duration,
    started: Option<Instant>,
    first_done: bool,
    /// The next retry of a failed first check, and how many are left.
    retry_at: Option<Instant>,
    retries_left: u8,
    /// What the last "update available" toast was about, so it is said once.
    announced: Option<(Option<String>, Option<String>)>,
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
    /// The firmware feed: its firmware entry replaces the one in `feed_url`.
    firmware_keys: Vec<(String, Vec<u8>)>,
    firmware_feed_url: Option<String>,
    app_keys: Vec<(String, Vec<u8>)>,
    app_feed_url: String,
    current_version: String,
    /// The version `min_app` is checked against ([`PAD_PARITY_VERSION`]).
    parity_version: String,
    platform: &'static str,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    commands: Option<Sender<Command>>,
    ble: Arc<Mutex<Option<OtaSender>>>,
    flasher: Arc<dyn Flasher>,
    ports: Ports,
    esptool: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    confirm_timeout: Duration,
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
        // App updates come only from the Rust feed; the Python feed's app
        // version belongs to the Python installers.
        let app_manifest = shared.app_manifest.clone();
        let app = app_manifest
            .as_ref()
            .filter(|m| {
                m.app.contains_key(self.platform) && newer(&m.version, &self.current_version)
            })
            .map(|m| m.version.clone());
        let pad = shared.pad_version.as_ref();
        let firmware = pad.and_then(|pad| {
            manifest
                .firmware
                .as_ref()
                .filter(|fw| newer(&fw.version, pad))
                .map(|fw| fw.version.clone())
        });
        let available = app.is_some() || firmware.is_some();
        shared.state.app_version = app.clone();
        shared.state.firmware_version = firmware;
        shared.state.notes_url = Some(match (&app, &app_manifest) {
            (Some(_), Some(m)) => m.notes_url.clone(),
            _ => manifest.notes_url.clone(),
        });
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
            Ok(mut manifest) => {
                // A missing or unreadable firmware feed only means no firmware
                // is offered.
                if let Some(url) = &self.firmware_feed_url {
                    manifest.firmware =
                        feed::load_firmware_with(&*self.http, &self.firmware_keys, url)
                            .ok()
                            .and_then(|fw| fw.firmware);
                }
                // A missing or unreadable Rust feed (nothing released yet, no
                // network for that host) only means no app update.
                let app_manifest = if self.app_feed_url == self.feed_url {
                    Some(manifest.clone())
                } else {
                    feed::load_with(&*self.http, &self.app_keys, &self.app_feed_url).ok()
                };
                let mut shared = lock(&self.shared);
                shared.manifest = Some(manifest);
                shared.app_manifest = app_manifest;
                drop(shared);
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
            (shared.app_manifest.clone(), shared.files.clone())
        };
        let Some(manifest) = manifest else {
            return self.emit("error", "no app update can be installed from here", 0.0);
        };
        let asset = manifest.app.get(self.platform);
        let (Some(asset), true) = (asset, newer(&manifest.version, &self.current_version)) else {
            return self.emit("error", "there is no newer app for this computer", 0.0);
        };
        let path = match self.fetch_cached(asset, &cached, 0.5) {
            Ok(path) => path,
            Err(DownloadError::Cancelled) => return self.emit("idle", "Update cancelled", 0.0),
            Err(error) => return self.emit("error", &error.to_string(), 0.0),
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

    /// A verified copy of `asset`: the one kept from an earlier try, or a new
    /// download whose progress fills the bar up to `end`.
    fn fetch_cached(
        &self,
        asset: &Asset,
        cached: &HashMap<String, PathBuf>,
        end: f32,
    ) -> Result<PathBuf, DownloadError> {
        if let Some(path) = cached
            .get(&asset.sha256)
            .filter(|p| download::sha256_of(p) == asset.sha256)
        {
            return Ok(path.clone());
        }
        let path = self.fetch(asset, end)?;
        lock(&self.shared)
            .files
            .insert(asset.sha256.clone(), path.clone());
        Ok(path)
    }

    fn fetch(&self, asset: &Asset, end: f32) -> Result<PathBuf, DownloadError> {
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
                let percent = ((done as f32 / total.max(1) as f32) * end * 100.0) as i32;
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

impl Job {
    fn fail(&self, message: &str) {
        self.emit("error", message, 0.0);
    }

    /// Hand the pad's serial port to the flasher and take it back.
    fn hold_usb(&self, hold: bool) {
        let Some(commands) = &self.commands else {
            return;
        };
        let _ = commands.send(if hold {
            Command::ReleaseUsb
        } else {
            Command::ReconnectUsb
        });
        if hold && !cfg!(test) {
            // Let the worker close the port before esptool opens it.
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    fn install_firmware(&self, transport: FirmwareTransport) {
        let (manifest, cached, pad) = {
            let shared = lock(&self.shared);
            (
                shared.manifest.clone(),
                shared.files.clone(),
                shared.pad_version.clone(),
            )
        };
        let Some(asset) = manifest.and_then(|m| m.firmware) else {
            return self.fail("no firmware update is available");
        };
        if newer(&asset.min_app, &self.parity_version) {
            return self.fail(&format!("update the app to {} first", asset.min_app));
        }
        match transport {
            FirmwareTransport::Ble => match &pad {
                None => return self.fail("the pad has not reported its firmware version yet"),
                Some(pad) if !newer(&asset.version, pad) => {
                    return self.fail("the pad is already up to date");
                }
                Some(_) => {}
            },
            // USB is also the recovery path, so the same version may be rewritten.
            FirmwareTransport::Usb => {
                if pad.as_deref().is_some_and(|pad| older(&asset.version, pad)) {
                    return self.fail("the pad has newer firmware than this release");
                }
            }
        }
        let path = match self.fetch_cached(&asset.asset, &cached, 0.3) {
            Ok(path) => path,
            Err(DownloadError::Cancelled) => return self.emit("idle", "Update cancelled", 0.0),
            Err(error) => return self.fail(&error.to_string()),
        };
        self.emit("installing", "Updating the pad, keep it powered", 0.3);
        let sent = match transport {
            FirmwareTransport::Ble => self.send_over_ble(&asset, &path),
            FirmwareTransport::Usb => self.send_over_usb(&path),
        };
        match sent {
            Ok(()) => {}
            Err(OtaError::Cancelled) => return self.emit("idle", "Update cancelled", 0.0),
            Err(error) => return self.fail(&error.to_string()),
        }
        self.emit("installing", "Waiting for the pad to restart", 1.0);
        let deadline = Instant::now() + self.confirm_timeout;
        while lock(&self.shared).pad_version.as_deref() != Some(asset.version.as_str()) {
            if Instant::now() >= deadline {
                return self.fail("the pad did not report the new version");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        lock(&self.shared).state.firmware_version = None;
        self.emit("done", &format!("Pad updated to {}", asset.version), 1.0);
    }

    fn send_over_ble(
        &self,
        asset: &super::manifest::FirmwareAsset,
        path: &Path,
    ) -> Result<(), OtaError> {
        let sender = self
            .ble
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(sender) = sender else {
            return Err(OtaError::Failed(
                "connect the pad over Bluetooth first".into(),
            ));
        };
        let (done, answer) = std::sync::mpsc::channel();
        let job = self.clone();
        let mut last = -1i32;
        let started = sender.start(OtaRequest {
            version: asset.version.clone(),
            size: asset.asset.size,
            sha256: asset.asset.sha256.clone(),
            key_id: asset.key_id.clone(),
            signature: asset.signature.clone(),
            path: path.to_path_buf(),
            progress: Box::new(move |sent, total| {
                // The upload fills the rest of the bar, from 30 % to 100 %.
                let percent = (30 + sent * 70 / total.max(1)) as i32;
                if percent != last {
                    last = percent;
                    job.emit(
                        "installing",
                        "Updating the pad, keep it powered",
                        percent as f32 / 100.0,
                    );
                }
            }),
            cancel: self.cancel.clone(),
            done,
        });
        if !started {
            return Err(OtaError::Failed("Bluetooth is not running".into()));
        }
        answer
            .recv()
            .unwrap_or_else(|_| Err(OtaError::Link("the Bluetooth link stopped".into())))
    }

    fn send_over_usb(&self, path: &Path) -> Result<(), OtaError> {
        let fail = |text: &str| OtaError::Failed(text.to_string());
        let Some(esptool) = (self.esptool)() else {
            return Err(fail("esptool is not installed"));
        };
        let Some(port) = usb::pad_port(&self.paths.pad_id_file(), &(self.ports)()) else {
            return Err(fail(
                "connect the pad with a USB cable (USB recovery only writes to a pad this computer has identified before)",
            ));
        };
        let job = self.clone();
        usb::flash(
            &*self.flasher,
            &esptool,
            &port,
            path,
            &|hold| job.hold_usb(hold),
            &mut |fraction| {
                job.emit(
                    "installing",
                    "Updating the pad, keep it powered",
                    0.3 + 0.7 * fraction,
                );
            },
            &self.cancel,
        )
        .map_err(|error| {
            if self.cancel.load(Ordering::Relaxed) {
                OtaError::Cancelled
            } else {
                OtaError::Failed(error.0)
            }
        })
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
            // The Rust feed carries the installers; firmware comes from its
            // own repository's feed.
            keys: super::keys::rust_app_public_keys(),
            feed_url: feed::RUST_FEED_URL.into(),
            firmware_keys: super::keys::firmware_public_keys(),
            firmware_feed_url: Some(feed::FIRMWARE_FEED_URL.into()),
            app_keys: super::keys::rust_app_public_keys(),
            app_feed_url: feed::RUST_FEED_URL.into(),
            current_version,
            parity_version: PAD_PARITY_VERSION.into(),
            platform: platform_name(),
            network: false,
            shared: Arc::new(Mutex::new(Shared::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            changed: Arc::new(AtomicBool::new(false)),
            commands: None,
            ble: Arc::new(Mutex::new(None)),
            flasher: Arc::new(ProcessFlasher),
            ports: Arc::new(crate::transport::serial::list_ports),
            esptool: Arc::new(usb::find_esptool),
            confirm_timeout: CONFIRM_TIMEOUT,
            started: None,
            first_done: false,
            retry_at: None,
            retries_left: RETRIES,
            announced: None,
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
        // Fixtures carry their firmware in the one feed.
        self.firmware_feed_url = None;
        // One fixture feed stands for both.
        self.app_keys = self.keys.clone();
        self.app_feed_url = self.feed_url.clone();
        self.platform = platform;
        // Fixtures use their own version numbers for both sides.
        self.parity_version = self.current_version.clone();
        self
    }

    /// Tests give the app feed its own key and address.
    #[cfg(test)]
    /// Fixtures: read firmware from a separate feed.
    pub fn with_firmware_feed(mut self, keys: Vec<(String, Vec<u8>)>, url: &str) -> Self {
        self.firmware_keys = keys;
        self.firmware_feed_url = Some(url.into());
        self
    }

    pub fn with_app_feed(mut self, keys: Vec<(String, Vec<u8>)>, url: &str) -> Self {
        self.app_keys = keys;
        self.app_feed_url = url.into();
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

    /// A check, download or install is running; the pad link is not ours to
    /// chatter on.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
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
            firmware_keys: self.firmware_keys.clone(),
            firmware_feed_url: self.firmware_feed_url.clone(),
            app_keys: self.app_keys.clone(),
            app_feed_url: self.app_feed_url.clone(),
            current_version: self.current_version.clone(),
            parity_version: self.parity_version.clone(),
            platform: self.platform,
            shared: self.shared.clone(),
            cancel: self.cancel.clone(),
            busy: self.busy.clone(),
            changed: self.changed.clone(),
            commands: self.commands.clone(),
            ble: self.ble.clone(),
            flasher: self.flasher.clone(),
            ports: self.ports.clone(),
            esptool: self.esptool.clone(),
            confirm_timeout: self.confirm_timeout,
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

    /// The command channel the worker listens on; the flasher uses it to free
    /// the pad's serial port.
    pub fn set_commands(&mut self, commands: Sender<Command>) {
        self.commands = Some(commands);
    }

    /// Where the Bluetooth thread parks its upload handle.
    pub fn ble_slot(&self) -> Arc<Mutex<Option<OtaSender>>> {
        self.ble.clone()
    }

    pub fn install_firmware(&mut self, transport: FirmwareTransport) {
        self.spawn(move |job| job.install_firmware(transport));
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
        let phase = {
            let mut shared = lock(&self.shared);
            if shared.pad_version == version {
                return;
            }
            shared.pad_version = version;
            shared.state.phase.clone()
        };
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
                self.retry_at = Some(now + RETRY_AFTER);
            } else if let Some(at) = self.retry_at.filter(|at| now >= *at) {
                // Still not reached: try again a few times, then wait for the
                // regular schedule. A reached feed (any phase but "error")
                // ends the retries.
                let phase = self.state().phase;
                if phase == "error" && self.retries_left > 0 {
                    self.retries_left -= 1;
                    self.retry_at = Some(at + RETRY_AFTER);
                    self.last_look = Some(now);
                    self.check();
                } else if phase != "checking" {
                    self.retry_at = None;
                }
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
        let state = self.state();
        if let Some(text) = state.headline() {
            let offered = (state.app_version.clone(), state.firmware_version.clone());
            if self.announced.as_ref() != Some(&offered) {
                events.push(Event::toast(crate::event::Level::Info, text));
                self.announced = Some(offered);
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
    #[test]
    fn app_updates_come_only_from_the_rust_feed() {
        let python = Signer::new("app-test");
        let rust = Signer::new("rust-test");
        let mut py_doc = document("app-test");
        py_doc["version"] = serde_json::json!("9.0.0");
        let py_bytes = serde_json::to_vec(&py_doc).unwrap();
        let mut rs_doc = document("rust-test");
        rs_doc["version"] = serde_json::json!("0.2.0");
        rs_doc["firmware"] = serde_json::Value::Null;
        let app = rs_doc["app"]["windows"].clone();
        rs_doc["app"] = serde_json::json!({ "rust-windows": app });
        let rs_bytes = serde_json::to_vec(&rs_doc).unwrap();

        let build = |with_rust_feed: bool| {
            let http = Arc::new(FakeHttp::default());
            http.route_bytes("py/latest.json", 200, py_bytes.clone());
            http.route_bytes("py/latest.json.sig", 200, python.sign(&py_bytes));
            if with_rust_feed {
                http.route_bytes("rs/latest.json", 200, rs_bytes.clone());
                http.route_bytes("rs/latest.json.sig", 200, rust.sign(&rs_bytes));
            }
            let root = std::env::temp_dir().join(format!(
                "octopad-upd-two-{}-{with_rust_feed}",
                std::process::id()
            ));
            let mut rt = UpdateRuntime::new(
                CorePaths::at(root),
                http,
                Arc::new(Recorder(Mutex::new(Vec::new()), false)),
                "0.1.0".into(),
            )
            .with_feed(
                vec![python.public()],
                "https://example.test/py/latest.json",
                "rust-windows",
            )
            .with_app_feed(vec![rust.public()], "https://example.test/rs/latest.json");
            // This test is about which feed may update the app, not about the
            // pad: give the pad an old firmware so the feed's entry is offered.
            rt.set_pad_version(Some("0.1.0".into()));
            rt
        };

        // The Python feed offers app 9.0.0 for "windows" and firmware; neither
        // makes the Rust app update itself.
        let mut rt = build(false);
        rt.check();
        settle(&mut rt, &["available"]);
        assert_eq!(rt.state().app_version, None);
        assert!(rt.state().firmware_version.is_some());

        let mut rt = build(true);
        rt.check();
        settle(&mut rt, &["available"]);
        assert_eq!(rt.state().app_version.as_deref(), Some("0.2.0"));

        // A feed signed with the Python key is not trusted for the app.
        let mut rt =
            build(true).with_app_feed(vec![python.public()], "https://example.test/rs/latest.json");
        rt.check();
        settle(&mut rt, &["available"]);
        assert_eq!(rt.state().app_version, None);
    }

    #[test]
    fn the_rust_app_never_takes_the_python_installer() {
        assert!(platform_name().starts_with("rust-"));
    }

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
        doc["firmware"]["size"] = serde_json::json!(BYTES.len());
        doc["firmware"]["sha256"] = serde_json::json!(digest(BYTES));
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
        http.route("fw.bin", 200, BYTES);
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
            "no pad version reported yet, so no firmware is offered"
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
    fn firmware_is_not_offered_until_the_pad_reports_a_version() {
        // The app version says nothing about the pad: a feed carrying a newer
        // firmware must not look like an update for a pad never heard from.
        // 0.1.x vs 2.10.1 is the case the installed app hit.
        let mut r = rig("0.1.0", "0.1.0", false, false);
        r.rt.check();
        settle(&mut r.rt, &["idle", "available"]);
        let state = r.rt.state();
        assert_eq!(
            (state.phase.as_str(), state.firmware_version.as_deref()),
            ("idle", None),
            "{}",
            state.message
        );
        assert!(state.headline().is_none(), "no toast without a pad version");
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

    use crate::transport::ble::fake_ota_sender;
    use crate::update::usb::Outcome;

    struct FakeFlasher(Mutex<Vec<Vec<String>>>);

    impl Flasher for FakeFlasher {
        fn run(&self, argv: &[String]) -> Result<Outcome, String> {
            self.0.lock().unwrap().push(argv.to_vec());
            Ok(Outcome {
                success: true,
                output: String::new(),
            })
        }
    }

    /// A rig whose feed is checked, with the pad reporting `pad`.
    fn ready(current: &str, pad: Option<&str>) -> Rig {
        let mut r = rig(current, current, false, false);
        r.rt.confirm_timeout = Duration::from_secs(2);
        r.rt.check();
        settle(&mut r.rt, &["idle", "available"]);
        r.rt.set_pad_version(pad.map(str::to_string));
        r
    }

    fn pad_reports(rt: &UpdateRuntime, version: &str) {
        lock(&rt.shared).pad_version = Some(version.into());
    }

    #[test]
    fn a_ble_update_uploads_then_waits_for_the_new_version() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        *r.rt.ble.lock().unwrap() = Some(fake_ota_sender(Ok(())));
        r.rt.install_firmware(FirmwareTransport::Ble);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(r.rt.state().phase, "installing");
        pad_reports(&r.rt, "0.9.0");
        settle(&mut r.rt, &["done", "error"]);
        let state = r.rt.state();
        assert_eq!(
            (state.phase.as_str(), state.message.as_str()),
            ("done", "Pad updated to 0.9.0")
        );
        assert_eq!(state.firmware_version, None);
    }

    #[test]
    fn a_pad_that_never_reports_the_new_version_is_an_error() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        r.rt.confirm_timeout = Duration::from_millis(300);
        *r.rt.ble.lock().unwrap() = Some(fake_ota_sender(Ok(())));
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "the pad did not report the new version"
        );
    }

    #[test]
    fn a_pad_refusal_is_shown_with_its_code() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        *r.rt.ble.lock().unwrap() = Some(fake_ota_sender(Err(OtaError::Refused("SIG".into()))));
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["error"]);
        assert_eq!(r.rt.state().message, "the pad refused the update (SIG)");
    }

    #[test]
    fn cancelling_an_upload_returns_to_idle() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        *r.rt.ble.lock().unwrap() = Some(fake_ota_sender(Err(OtaError::Cancelled)));
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["idle"]);
        assert_eq!(r.rt.state().message, "Update cancelled");
    }

    #[test]
    fn firmware_rules_are_checked_before_anything_is_downloaded() {
        let mut r = ready("1.2.0", None);
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "the pad has not reported its firmware version yet"
        );
        pad_reports(&r.rt, "0.9.0");
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["error"]);
        assert_eq!(r.rt.state().message, "the pad is already up to date");
        pad_reports(&r.rt, "1.0.0");
        r.rt.install_firmware(FirmwareTransport::Usb);
        settle(&mut r.rt, &["error"]);
        assert_eq!(
            r.rt.state().message,
            "the pad has newer firmware than this release"
        );
        let mut old_app = ready("0.5.0", Some("0.8.0"));
        old_app.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut old_app.rt, &["error"]);
        assert_eq!(old_app.rt.state().message, "update the app to 1.0.0 first");
        assert!(r.http.seen().iter().all(|s| !s.url.ends_with("fw.bin")));
    }

    #[test]
    fn ble_without_a_connection_says_so() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        r.rt.install_firmware(FirmwareTransport::Ble);
        settle(&mut r.rt, &["error"]);
        assert_eq!(r.rt.state().message, "connect the pad over Bluetooth first");
    }

    #[test]
    fn a_usb_flash_frees_the_port_writes_and_gives_it_back() {
        let mut r = ready("1.2.0", Some("0.9.0"));
        let flasher = Arc::new(FakeFlasher(Mutex::default()));
        r.rt.flasher = flasher.clone();
        r.rt.esptool = Arc::new(|| Some(PathBuf::from("esptool")));
        r.rt.ports = Arc::new(|| {
            vec![PortInfo {
                name: "COM4".into(),
                vid: Some(crate::transport::serial::ESPRESSIF_VID),
                serial: Some("AA:BB".into()),
            }]
        });
        std::fs::create_dir_all(&r.root).unwrap();
        std::fs::write(r.root.join("pad_usb_serial"), "AA:BB").unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        r.rt.set_commands(tx);
        r.rt.install_firmware(FirmwareTransport::Usb);
        std::thread::sleep(Duration::from_millis(400));
        pad_reports(&r.rt, "0.9.0");
        settle(&mut r.rt, &["done", "error"]);
        assert_eq!(r.rt.state().phase, "done", "{}", r.rt.state().message);
        let argv = flasher.0.lock().unwrap()[0].clone();
        assert_eq!(argv[4], "COM4");
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [Command::ReleaseUsb, Command::ReconnectUsb]
        );
    }

    #[test]
    fn usb_recovery_needs_a_known_pad_and_the_tool() {
        let mut r = ready("1.2.0", Some("0.8.0"));
        r.rt.esptool = Arc::new(|| None);
        r.rt.install_firmware(FirmwareTransport::Usb);
        settle(&mut r.rt, &["error"]);
        assert_eq!(r.rt.state().message, "esptool is not installed");
        r.rt.esptool = Arc::new(|| Some(PathBuf::from("esptool")));
        r.rt.ports = Arc::new(Vec::new);
        r.rt.install_firmware(FirmwareTransport::Usb);
        settle(&mut r.rt, &["error"]);
        assert!(
            r.rt.state()
                .message
                .contains("connect the pad with a USB cable")
        );
    }
}
