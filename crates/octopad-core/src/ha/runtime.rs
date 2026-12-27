//! Home Assistant as the worker sees it: credentials, status and entities, with
//! every network call on a short-lived thread so a slow server never stalls
//! presses ([ADR 0012](../../../../docs/decisions/0012-ureq-http.md)).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::client::{self, Check};
use super::config::{self, Credentials, TokenStorage, TokenStore};
use super::entities;
use super::http::Http;
use super::live::{LiveHomeAssistant, SharedCredentials};
use crate::error::CoreError;
use crate::event::{Event, Level};
use crate::snapshot::{HaEntity, HaState};
use crate::storage::CorePaths;

/// The header pill is refreshed this often while a server is configured.
pub const PING_EVERY: Duration = Duration::from_secs(30);
/// Entity states are refreshed this often while connected.
pub const STATE_EVERY: Duration = Duration::from_secs(15);
/// After a successful service call, wait this long before refreshing states.
pub const AFTER_CALL: Duration = Duration::from_millis(800);
/// After a failed background scan, wait this long before trying again
/// (`SCAN_RETRY_DELAY` in the Python app).
pub const SCAN_RETRY: Duration = Duration::from_secs(30);

enum Outcome {
    Checked {
        generation: u64,
        check: Check,
    },
    Entities {
        generation: u64,
        forced: bool,
        result: Result<Vec<HaEntity>, String>,
    },
}

pub struct HaRuntime {
    http: Arc<dyn Http>,
    paths: CorePaths,
    store: Arc<dyn TokenStore>,
    token_storage: Option<TokenStorage>,
    credentials: SharedCredentials,
    /// False in tests and headless runs: nothing is sent unless a test injects
    /// a fake server.
    network: bool,
    generation: u64,
    tx: Sender<Outcome>,
    rx: Receiver<Outcome>,
    state: HaState,
    /// The user pressed "Test": say the result out loud.
    announce_check: bool,
    check_inflight: bool,
    scan_inflight: bool,
    last_check: Option<Instant>,
    last_scan: Option<Instant>,
    refresh_at: Option<Instant>,
    refresh_flag: Arc<AtomicBool>,
    last_scan_failed: Option<Instant>,
    changed: bool,
}

impl HaRuntime {
    pub fn new(
        paths: CorePaths,
        http: Arc<dyn Http>,
        network: bool,
        store: Arc<dyn TokenStore>,
    ) -> Self {
        let (tx, rx) = unbounded();
        let loaded = config::load(&paths, store.as_ref());
        let (creds, token_storage) = match loaded {
            Some((creds, storage)) => (Some(creds), Some(storage)),
            None => (None, None),
        };
        let mut state = HaState {
            entity_source: "empty".into(),
            token_storage: token_storage.map_or("", TokenStorage::as_str).into(),
            ..HaState::default()
        };
        if let Some(creds) = &creds {
            state.configured = true;
            state.url = Some(creds.url.clone());
            state.message = "Not checked yet".into();
            state.entities = entities::load_cache(&paths, &creds.url);
        } else {
            state.message = "Home Assistant not configured".into();
        }
        let mut runtime = Self {
            http,
            paths,
            store,
            token_storage,
            credentials: Arc::new(RwLock::new(creds)),
            network,
            generation: 0,
            tx,
            rx,
            state,
            announce_check: false,
            check_inflight: false,
            scan_inflight: false,
            last_check: None,
            last_scan: None,
            refresh_at: None,
            refresh_flag: Arc::new(AtomicBool::new(false)),
            last_scan_failed: None,
            changed: false,
        };
        runtime.sync_entity_fields("cache");
        runtime
    }

    pub fn state(&self) -> &HaState {
        &self.state
    }

    /// The executor's view of Home Assistant; shares the credentials and refresh flag.
    pub fn live(&self) -> LiveHomeAssistant {
        LiveHomeAssistant {
            http: self.http.clone(),
            credentials: self.credentials.clone(),
            refresh: self.refresh_flag.clone(),
        }
    }

    /// Becomes true when `poll` changed what a snapshot shows; reading resets it.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Allow network calls (the real application).
    pub fn enable_network(&mut self) {
        self.network = true;
    }

    /// Check the connection and refresh the entities once, at startup.
    pub fn start(&mut self) {
        if self.is_configured() && self.network {
            self.state.checking = true;
            self.changed = true;
            self.spawn_check();
            self.spawn_scan(false);
        }
    }

    fn current(&self) -> Option<Credentials> {
        self.credentials
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .filter(Credentials::is_configured)
    }

    fn is_configured(&self) -> bool {
        self.current().is_some()
    }

    fn sync_entity_fields(&mut self, source: &str) {
        self.state.entity_count = self.state.entities.len() as u32;
        self.state.entity_source = if self.state.entities.is_empty() {
            "empty".into()
        } else {
            source.into()
        };
    }

    /// Save new credentials. Cached entities of the old server are dropped.
    pub fn set_credentials(&mut self, url: &str, token: &str) -> Result<Vec<Event>, CoreError> {
        let creds = Credentials::new(url, token);
        let storage = config::save(&self.paths, self.store.as_ref(), &creds)?;
        entities::clear_cache(&self.paths);
        self.generation += 1;
        self.check_inflight = false;
        self.scan_inflight = false;
        self.last_check = None;
        self.last_scan = None;
        self.refresh_at = None;
        self.refresh_flag.store(false, Ordering::Release);
        self.last_scan_failed = None;
        self.announce_check = false;
        let configured = creds.is_configured();
        self.token_storage = configured.then_some(storage);
        self.state = HaState {
            configured,
            url: configured.then(|| creds.url.clone()),
            message: if configured {
                "Not checked yet".into()
            } else {
                "Home Assistant not configured".into()
            },
            token_storage: if configured {
                storage.as_str().into()
            } else {
                String::new()
            },
            ..HaState::default()
        };
        self.sync_entity_fields("empty");
        *self
            .credentials
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(creds.clone());
        self.changed = true;
        if configured && self.network {
            self.state.checking = true;
            self.spawn_check();
            self.spawn_scan(true);
        }
        if storage == TokenStorage::File && !creds.token.is_empty() {
            Ok(vec![Event::toast(
                Level::Warning,
                "Home Assistant settings saved. No system keyring was available, so the token is stored in ha_config.json.",
            )])
        } else {
            Ok(vec![Event::toast(
                Level::Info,
                "Home Assistant settings saved",
            )])
        }
    }

    /// "Test" button: check now and announce the result.
    pub fn test(&mut self) -> Vec<Event> {
        if !self.is_configured() {
            return vec![Event::failed("Home Assistant URL or Token not configured")];
        }
        self.announce_check = true;
        self.spawn_check();
        Vec::new()
    }

    /// "Reload entities". Without `force` a non-empty list is kept, as in the
    /// Python app; a failed scan is not retried for [`SCAN_RETRY`].
    pub fn reload(&mut self, force: bool) -> Vec<Event> {
        if !self.is_configured() {
            return vec![Event::failed("Home Assistant URL or Token not configured")];
        }
        if !force {
            let retry_blocked = self
                .last_scan_failed
                .is_some_and(|at| at.elapsed() < SCAN_RETRY);
            if !self.state.entities.is_empty() || retry_blocked {
                return Vec::new();
            }
        }
        self.spawn_scan(force);
        Vec::new()
    }

    fn spawn_check(&mut self) {
        if !self.network || self.check_inflight {
            return;
        }
        let Some(creds) = self.current() else { return };
        self.check_inflight = true;
        self.last_check = Some(Instant::now());
        let (http, tx, generation) = (self.http.clone(), self.tx.clone(), self.generation);
        std::thread::spawn(move || {
            let check = client::check_connection(http.as_ref(), Some(&creds));
            let _ = tx.send(Outcome::Checked { generation, check });
        });
    }

    fn spawn_scan(&mut self, forced: bool) {
        if !self.network || self.scan_inflight {
            return;
        }
        let Some(creds) = self.current() else { return };
        self.scan_inflight = true;
        let (http, tx, generation) = (self.http.clone(), self.tx.clone(), self.generation);
        std::thread::spawn(move || {
            let result = entities::fetch(http.as_ref(), &creds, forced);
            let _ = tx.send(Outcome::Entities {
                generation,
                forced,
                result,
            });
        });
    }

    fn identity_changed(old: &[HaEntity], new: &[HaEntity]) -> bool {
        if old.len() != new.len() {
            return true;
        }
        old.iter()
            .zip(new.iter())
            .any(|(a, b)| a.entity_id != b.entity_id || a.friendly_name != b.friendly_name)
    }

    /// Apply finished network calls, ping now and then, and refresh entity states.
    /// Returns the toasts the user is owed.
    pub fn poll(&mut self, now: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        while let Ok(outcome) = self.rx.try_recv() {
            match outcome {
                Outcome::Checked { generation, check } => {
                    if generation != self.generation {
                        continue;
                    }
                    self.check_inflight = false;
                    self.last_check = Some(now);
                    if self.state.connected != check.ok
                        || self.state.message != check.message
                        || self.state.checking
                    {
                        self.state.checking = false;
                        self.state.connected = check.ok;
                        self.state.message = check.message.clone();
                        self.changed = true;
                    }
                    if std::mem::take(&mut self.announce_check) {
                        let level = if check.ok {
                            Level::Success
                        } else {
                            Level::Error
                        };
                        events.push(Event::toast(level, check.message));
                    }
                }
                Outcome::Entities {
                    generation,
                    forced,
                    result,
                } => {
                    if generation != self.generation {
                        continue;
                    }
                    self.scan_inflight = false;
                    self.last_scan = Some(now);
                    match result {
                        Ok(list) => {
                            self.last_scan_failed = None;
                            let should_save_cache = forced
                                || self.state.entity_source != "live"
                                || Self::identity_changed(&self.state.entities, &list);
                            if should_save_cache && let Some(creds) = self.current() {
                                entities::save_cache(&self.paths, &creds.url, &list);
                            }
                            let count = list.len();
                            let list_changed = list != self.state.entities;
                            let source_changed = self.state.entity_source
                                != if list.is_empty() { "empty" } else { "live" };
                            self.state.entities = list;
                            self.sync_entity_fields("live");
                            if list_changed || source_changed {
                                self.changed = true;
                            }
                            if forced {
                                events.push(Event::toast(
                                    Level::Info,
                                    format!("Loaded {count} Home Assistant entities"),
                                ));
                            }
                        }
                        Err(reason) => {
                            self.last_scan_failed = Some(now);
                            if forced {
                                events.push(Event::toast(
                                    Level::Warning,
                                    format!("Could not refresh entities: {reason}"),
                                ));
                            }
                        }
                    }
                }
            }
        }
        if self.refresh_flag.swap(false, Ordering::AcqRel) {
            self.refresh_at = Some(now + AFTER_CALL);
        }
        if self.network && self.is_configured() && self.state.connected && !self.scan_inflight {
            let due_after_call = self.refresh_at.is_some_and(|at| now >= at);
            let due_periodic = self
                .last_scan
                .is_some_and(|at| now.saturating_duration_since(at) >= STATE_EVERY);
            if due_after_call || due_periodic {
                self.refresh_at = None;
                self.spawn_scan(false);
            }
        }
        if self.is_configured()
            && self
                .last_check
                .is_none_or(|at| now.duration_since(at) >= PING_EVERY)
        {
            self.spawn_check();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::HomeAssistant;
    use crate::ha::config::{MemoryStore, NoKeyring};
    use crate::ha::http::HttpError;
    use crate::ha::http::fake::FakeHttp;

    fn dir(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("octopad-ha-rt-{tag}-{stamp}"))
    }

    const STATES: &str = r#"[{"entity_id":"light.a","state":"on","attributes":{"friendly_name":"A"}},
                             {"entity_id":"switch.b","state":"off","attributes":{}}]"#;

    /// Poll until `done` or two seconds pass.
    fn pump(runtime: &mut HaRuntime, mut done: impl FnMut(&HaRuntime) -> bool) -> Vec<Event> {
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done(runtime) && Instant::now() < deadline {
            events.extend(runtime.poll(Instant::now()));
            std::thread::sleep(Duration::from_millis(2));
        }
        events
    }

    fn runtime(tag: &str, http: &Arc<FakeHttp>) -> HaRuntime {
        HaRuntime::new(
            CorePaths::at(dir(tag)),
            http.clone(),
            true,
            Arc::new(MemoryStore::default()),
        )
    }

    #[test]
    fn saving_credentials_checks_and_loads_the_entities() {
        let http = Arc::new(FakeHttp::default());
        http.route("/api/", 200, "{}")
            .route("/api/states", 200, STATES);
        let mut rt = runtime("save", &http);
        assert!(!rt.state().configured);
        let events = rt.set_credentials("http://ha:8123/", " tok ").unwrap();
        assert_eq!(
            events,
            [Event::toast(Level::Info, "Home Assistant settings saved")]
        );
        assert_eq!(rt.state().url.as_deref(), Some("http://ha:8123"));
        assert_eq!(rt.state().token_storage, "keyring");
        pump(&mut rt, |r| {
            r.state().connected && r.state().entity_count == 2
        });
        let state = rt.state();
        assert!(state.connected);
        assert_eq!(state.message, "Connected to Home Assistant");
        assert_eq!(state.entity_source, "live");
        assert!(rt.take_changed());
        assert!(!rt.take_changed(), "reading the flag resets it");
        assert!(rt.paths.ha_entities_file().exists(), "the list is cached");
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn falling_back_to_file_warns_the_user() {
        let http = Arc::new(FakeHttp::default());
        let mut rt = HaRuntime::new(
            CorePaths::at(dir("fallback")),
            http,
            false,
            Arc::new(NoKeyring),
        );
        let events = rt.set_credentials("http://ha:8123", "tok").unwrap();
        assert_eq!(
            events,
            [Event::toast(
                Level::Warning,
                "Home Assistant settings saved. No system keyring was available, so the token is stored in ha_config.json."
            )]
        );
        assert_eq!(rt.state().token_storage, "file");
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn the_test_button_announces_the_result_once() {
        let http = Arc::new(FakeHttp::default());
        http.reply(401, "");
        let mut rt = runtime("test", &http);
        assert_eq!(
            rt.test(),
            [Event::failed("Home Assistant URL or Token not configured")]
        );
        // Configure without network noise, then test.
        rt.network = false;
        rt.set_credentials("http://ha:8123", "bad").unwrap();
        rt.network = true;
        let events = {
            assert!(rt.test().is_empty());
            pump(&mut rt, |r| !r.check_inflight)
        };
        assert_eq!(
            events,
            [Event::toast(
                Level::Error,
                "Authentication failed (401 Unauthorized) \u{2014} check the token"
            )]
        );
        assert!(!rt.state().connected);
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn a_stale_answer_after_new_credentials_is_ignored() {
        let http = Arc::new(FakeHttp::default());
        let mut rt = runtime("stale", &http);
        rt.network = false;
        rt.set_credentials("http://old:8123", "t").unwrap();
        let old_generation = rt.generation;
        rt.set_credentials("http://new:8123", "t").unwrap();
        rt.tx
            .send(Outcome::Checked {
                generation: old_generation,
                check: Check {
                    ok: true,
                    message: "Connected to Home Assistant".into(),
                },
            })
            .unwrap();
        rt.poll(Instant::now());
        assert!(!rt.state().connected);
        assert_eq!(rt.state().url.as_deref(), Some("http://new:8123"));
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn a_failed_forced_reload_keeps_the_cached_list_and_says_so() {
        let http = Arc::new(FakeHttp::default());
        let paths = CorePaths::at(dir("cache"));
        let store = Arc::new(MemoryStore::default());
        config::save(
            &paths,
            store.as_ref(),
            &Credentials::new("http://ha:8123", "tok"),
        )
        .unwrap();
        entities::save_cache(
            &paths,
            "http://ha:8123",
            &entities::parse_states(STATES.as_bytes()).unwrap(),
        );
        http.route_fail("/api/states", HttpError::Timeout)
            .route("/api/", 200, "{}");
        let mut rt = HaRuntime::new(paths, http.clone(), true, store);
        assert_eq!(rt.state().entity_count, 2, "the cache is shown at once");
        assert_eq!(rt.state().entity_source, "cache");
        assert!(rt.reload(true).is_empty());
        let events = pump(&mut rt, |r| !r.scan_inflight);
        assert_eq!(
            events,
            [Event::toast(
                Level::Warning,
                "Could not refresh entities: timed out"
            )]
        );
        assert_eq!(rt.state().entity_count, 2);
        assert_eq!(rt.state().entity_source, "cache");
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn a_plain_reload_does_nothing_while_a_list_is_known() {
        let http = Arc::new(FakeHttp::default());
        let paths = CorePaths::at(dir("plain"));
        let store = Arc::new(MemoryStore::default());
        config::save(
            &paths,
            store.as_ref(),
            &Credentials::new("http://ha:8123", "tok"),
        )
        .unwrap();
        entities::save_cache(
            &paths,
            "http://ha:8123",
            &entities::parse_states(STATES.as_bytes()).unwrap(),
        );
        let mut rt = HaRuntime::new(paths, http.clone(), true, store);
        assert!(rt.reload(false).is_empty());
        assert!(!rt.scan_inflight);
        assert!(http.seen().is_empty());
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn the_status_is_refreshed_every_thirty_seconds() {
        let http = Arc::new(FakeHttp::default());
        http.reply(200, "{}").reply(500, "");
        let mut rt = runtime("ping", &http);
        rt.network = false;
        rt.set_credentials("http://ha:8123", "tok").unwrap();
        rt.network = true;
        let start = Instant::now();
        rt.poll(start); // first poll starts a check (never checked)
        pump(&mut rt, |r| r.state().connected);
        assert!(rt.state().connected);
        rt.poll(Instant::now() + Duration::from_secs(5));
        assert!(!rt.check_inflight, "too early for another ping");
        rt.poll(Instant::now() + PING_EVERY + Duration::from_secs(1));
        pump(&mut rt, |r| !r.state().connected);
        assert_eq!(rt.state().message, "Server responded with HTTP 500");
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn service_call_triggers_a_state_refresh_after_delay() {
        let http = Arc::new(FakeHttp::default());
        http.route("/api/services/light/toggle", 200, "[]")
            .route("/api/states", 200, STATES);
        let mut rt = runtime("after-call", &http);
        rt.network = false;
        rt.set_credentials("http://ha:8123", "tok").unwrap();
        rt.state.connected = true;
        rt.last_check = Some(Instant::now());
        rt.network = true;

        let mut live = rt.live();
        assert!(
            live.call_service("light", "toggle", "light.a", &serde_json::json!({}))
                .ok
        );

        let now = Instant::now();
        rt.poll(now);
        assert!(
            !rt.scan_inflight,
            "should wait AFTER_CALL before refreshing"
        );
        rt.poll(now + AFTER_CALL);
        assert!(
            rt.scan_inflight,
            "should spawn a scan once AFTER_CALL passes"
        );
        let events = pump(&mut rt, |r| !r.scan_inflight);
        assert!(events.is_empty(), "quiet refresh never toasts");
        assert_eq!(rt.state().entity_count, 2);
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn connected_runtime_refreshes_states_every_fifteen_seconds() {
        let http = Arc::new(FakeHttp::default());
        http.route("/api/states", 200, STATES);
        let mut rt = runtime("state-every", &http);
        rt.network = false;
        rt.set_credentials("http://ha:8123", "tok").unwrap();
        let now = Instant::now();
        rt.state.connected = true;
        rt.last_check = Some(now);
        rt.last_scan = Some(now);
        rt.network = true;

        rt.poll(now + Duration::from_secs(5));
        assert!(!rt.scan_inflight, "too early for periodic refresh");
        rt.poll(now + STATE_EVERY);
        assert!(rt.scan_inflight, "periodic refresh should start");
        pump(&mut rt, |r| !r.scan_inflight);
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }

    #[test]
    fn disconnected_runtime_skips_state_refresh() {
        let http = Arc::new(FakeHttp::default());
        let mut rt = runtime("disconnected", &http);
        rt.network = false;
        rt.set_credentials("http://ha:8123", "tok").unwrap();
        let now = Instant::now();
        rt.state.connected = false;
        rt.last_check = Some(now);
        rt.last_scan = Some(now);
        rt.refresh_flag.store(true, Ordering::Release);
        rt.network = true;

        rt.poll(now + STATE_EVERY + Duration::from_secs(5));
        assert!(!rt.scan_inflight);
        let _ = std::fs::remove_dir_all(&rt.paths.data_dir);
    }
}
