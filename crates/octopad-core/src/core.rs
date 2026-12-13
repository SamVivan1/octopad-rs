//! The engine: one worker thread owns the state, the UI owns a snapshot.
//!
//! ```no_run
//! use octopad_core::{Command, Core, CoreOptions};
//!
//! let core = Core::start(CoreOptions::default());
//! let updates = core.subscribe();
//! core.send(Command::SelectButton { index: 2 });
//! for update in updates.iter().take(1) {
//!     println!("{update:?}");
//! }
//! ```

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};

use crate::actions::runner::{ActionRunner, Job};
use crate::command::{Command, TimingField};
use crate::config::{self, Action, Config, ModeId, Trigger, TriggerSlot, normalize_value};
use crate::error::CoreError;
use crate::event::{Direction, Event, Level};
use crate::link::LinkManager;
use crate::protocol::{ButtonEvent, TransportLink};
use crate::snapshot::{DeviceState, HaState, Snapshot, TransportState, UpdateState};
use crate::storage::{self, CorePaths};
use crate::transport::ble::{BleEvent, BleHandle};
use crate::transport::manager::{SerialEvent, SerialManager, SystemPorts};

/// One message from the core to a subscribed interface.
#[derive(Clone)]
pub enum Update {
    /// The whole state changed; render this instead of the previous one.
    Snapshot(Arc<Snapshot>),
    /// Something happened once (console line, toast, failure).
    Event(Event),
}

impl std::fmt::Debug for Update {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Snapshot(snapshot) => write!(f, "Update::Snapshot(v{})", snapshot.version),
            Self::Event(event) => write!(f, "Update::Event({event:?})"),
        }
    }
}

/// Gap between lines of an action-table sync (the pad's CDC buffer is small).
const SYNC_GAP: Duration = Duration::from_millis(8);
/// How long `ACTSAVE` may wait for `ACTSAVED` before the sync is reported failed.
const SAVE_TIMEOUT: Duration = Duration::from_secs(5);

/// A staged-table upload in progress (ACTCLR, ACT2 x96, ACTSAVE).
struct ActionSync {
    lines: VecDeque<String>,
    total: usize,
    next_due: Instant,
    save_deadline: Option<Instant>,
}

/// How often the worker looks at the transports when no command arrives.
const TICK: Duration = Duration::from_millis(20);

type Subscribers = Arc<Mutex<Vec<Sender<Update>>>>;

#[derive(Clone, Debug)]
pub struct CoreOptions {
    pub paths: Option<CorePaths>,
    pub app_version: Option<String>,
    /// Talk to real serial ports. Tests turn this off.
    pub hardware: bool,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            paths: None,
            app_version: None,
            hardware: true,
        }
    }
}

impl CoreOptions {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            paths: Some(CorePaths::at(dir)),
            app_version: None,
            hardware: false,
        }
    }
}

pub struct Core {
    command_tx: Sender<Command>,
    snapshot: Arc<Mutex<Arc<Snapshot>>>,
    subscribers: Subscribers,
    links: Arc<LinkManager>,
    worker: Option<JoinHandle<()>>,
}

impl Core {
    pub fn start(options: CoreOptions) -> Self {
        let paths = options.paths.unwrap_or_else(CorePaths::shared);
        let app_version = options
            .app_version
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());

        let loaded = storage::load_config(&paths);
        let initial_events: Vec<Event> = loaded
            .problems
            .iter()
            .map(|problem| Event::failed(problem.clone()))
            .collect();

        let mut state = AppState::new(paths, loaded.config, app_version);
        if options.hardware {
            state.serial_io = Some(SerialManager::new(
                Box::new(SystemPorts),
                state.paths.pad_id_file(),
            ));
            state.refresh_ble_initial();
            match BleHandle::spawn(state.ble_initial.clone()) {
                Ok(handle) => state.ble_io = Some(handle),
                Err(error) => state.ble.detail = Some(format!("bluetooth unavailable: {error}")),
            }
        }
        let links = state.links.clone();
        let initial = Arc::new(state.snapshot());
        let snapshot = Arc::new(Mutex::new(initial.clone()));
        let subscribers: Subscribers = Arc::new(Mutex::new(Vec::new()));
        let (command_tx, command_rx) = unbounded();
        if options.hardware {
            state.jobs = start_action_runner(&state, &command_tx, &subscribers);
            state.outputs_source = system_outputs();
            state.audio_outputs = (state.outputs_source)();
            state.apps_source = Box::new(|| crate::apps::scan(&crate::apps::start_menu_dirs()));
            state.apps = (state.apps_source)();
        }

        let worker_snapshot = snapshot.clone();
        let worker_subscribers = subscribers.clone();
        let worker = std::thread::Builder::new()
            .name("octopad-core".into())
            .spawn(move || {
                // The initial snapshot is available through `Core::snapshot`;
                // subscribers only need what happens next.
                for event in initial_events {
                    broadcast(&worker_subscribers, Update::Event(event));
                }
                loop {
                    let command = match command_rx.recv_timeout(TICK) {
                        Ok(command) => command,
                        Err(RecvTimeoutError::Timeout) => {
                            let mut events = state.poll_serial(Instant::now());
                            if !events.is_empty() {
                                for event in events.drain(..) {
                                    broadcast(&worker_subscribers, Update::Event(event));
                                }
                                for event in state.flush_jobs() {
                                    broadcast(&worker_subscribers, Update::Event(event));
                                }
                                publish(&state, &worker_snapshot, &worker_subscribers);
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let quit = matches!(command, Command::Quit);
                    let events = state.apply(command);
                    for event in events {
                        let is_quit = matches!(event, Event::Quit);
                        broadcast(&worker_subscribers, Update::Event(event));
                        if is_quit {
                            publish(&state, &worker_snapshot, &worker_subscribers);
                            return;
                        }
                    }
                    for event in state.flush_jobs() {
                        broadcast(&worker_subscribers, Update::Event(event));
                    }
                    publish(&state, &worker_snapshot, &worker_subscribers);
                    if quit {
                        return;
                    }
                }
            })
            .expect("the core worker thread must start");

        Self {
            command_tx,
            snapshot,
            subscribers,
            links,
            worker: Some(worker),
        }
    }

    /// Send a command; false only when the worker is gone.
    pub fn send(&self, command: Command) -> bool {
        self.command_tx.send(command).is_ok()
    }

    /// The current state. Cheap: the snapshot is shared, never copied.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// A receiver for every future snapshot and event.
    pub fn subscribe(&self) -> Receiver<Update> {
        let (tx, rx) = unbounded();
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(tx);
        rx
    }

    /// The link arbitration shared with the transports.
    pub fn links(&self) -> Arc<LinkManager> {
        self.links.clone()
    }

    /// True when this press may run (right link, not a duplicate).
    pub fn allows(&self, link: TransportLink, event: &ButtonEvent) -> bool {
        self.links.allows(link, event)
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.command_tx.send(Command::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn system_outputs() -> Box<dyn Fn() -> Vec<crate::actions::AudioOutput> + Send> {
    #[cfg(windows)]
    {
        Box::new(|| {
            use crate::actions::SystemActions;
            crate::platform::win::WindowsSystem::new().outputs()
        })
    }
    #[cfg(not(windows))]
    {
        Box::new(Vec::new)
    }
}

/// The thread that runs a press's actions; its answers go to the subscribers.
fn start_action_runner(
    state: &AppState,
    commands: &Sender<Command>,
    subscribers: &Subscribers,
) -> Option<Sender<Job>> {
    use crate::actions::pad::ChannelPad;
    use crate::actions::{HomeAssistantNotReady, SystemActions};

    #[cfg(windows)]
    let system: Box<dyn SystemActions> = Box::new(crate::platform::win::WindowsSystem::new());
    #[cfg(not(windows))]
    let system: Box<dyn SystemActions> = Box::new(crate::actions::UnsupportedPlatform);

    let report_to = subscribers.clone();
    let runner = ActionRunner::spawn(
        system,
        Box::new(ChannelPad::new(
            commands.clone(),
            state.pad_connected.clone(),
        )),
        Box::new(HomeAssistantNotReady),
        Arc::new(move |event| broadcast(&report_to, Update::Event(event))),
    )
    .ok()?;
    runner.sender()
}

fn broadcast(subscribers: &Subscribers, update: Update) {
    let mut list = subscribers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|sender| sender.send(update.clone()).is_ok());
}

fn publish(state: &AppState, shared: &Arc<Mutex<Arc<Snapshot>>>, subscribers: &Subscribers) {
    let mut guard = shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.refresh_flags();
    let next = state.snapshot();
    let mut compared = next.clone();
    compared.version = guard.version;
    if compared == **guard {
        return;
    }
    let next = Arc::new(Snapshot {
        version: guard.version + 1,
        ..next
    });
    *guard = next.clone();
    drop(guard);
    broadcast(subscribers, Update::Snapshot(next));
}

struct AppState {
    paths: CorePaths,
    app_version: String,
    config: Config,
    saved_config: Config,
    mode_index: u8,
    selected_button: u8,
    dirty: bool,
    active_preset: Option<String>,
    user_presets: Vec<String>,
    links: Arc<LinkManager>,
    serial: TransportState,
    ble: TransportState,
    device: DeviceState,
    pad_synced: Option<bool>,
    ha: HaState,
    updates: UpdateState,
    serial_io: Option<SerialManager>,
    sync: Option<ActionSync>,
    ble_io: Option<BleHandle>,
    ble_initial: Arc<Mutex<Vec<String>>>,
    /// Where a press's action list goes; the runner thread executes it.
    jobs: Option<Sender<Job>>,
    /// Jobs decided during this step; sent only after the step's events are
    /// broadcast, so `[PRESS]` always reads before its `[ACTION]` lines.
    pending_jobs: Vec<Job>,
    audio_outputs: Vec<crate::actions::AudioOutput>,
    apps: Vec<crate::snapshot::AppEntry>,
    /// Where the application list comes from; the Start Menu when hardware is on.
    apps_source: Box<dyn Fn() -> Vec<crate::snapshot::AppEntry> + Send>,
    /// Where the device list comes from; the operating system when hardware is on.
    outputs_source: Box<dyn Fn() -> Vec<crate::actions::AudioOutput> + Send>,
    /// True while any link to the pad is up; read by the action runner.
    pad_connected: Arc<AtomicBool>,
    /// The stored profile of the active user preset, read once, so "modified"
    /// does not touch the disk on every snapshot.
    preset_cache: std::cell::RefCell<Option<(String, serde_json::Value)>>,
}

/// The parts of a profile a preset stores: no preset name, host slot or mode.
fn preset_body(config: &Config) -> serde_json::Value {
    let mut value = config.to_value();
    if let Some(object) = value.as_object_mut() {
        for key in ["activePreset", "hostSlot", "activeModeIndex"] {
            object.remove(key);
        }
    }
    value
}

impl AppState {
    /// True when the buttons no longer match the active user preset.
    fn preset_modified(&self) -> bool {
        let Some(name) = self.active_preset.as_ref() else {
            return false;
        };
        let mut cache = self.preset_cache.borrow_mut();
        if cache.as_ref().is_none_or(|(cached, _)| cached != name) {
            *cache = storage::load_preset(&self.paths, name).map(|stored| {
                let body = Config::from_value(&normalize_value(stored))
                    .map(|config| preset_body(&config))
                    .unwrap_or_default();
                (name.clone(), body)
            });
        }
        cache
            .as_ref()
            .is_some_and(|(_, stored)| *stored != preset_body(&self.config))
    }

    fn new(paths: CorePaths, config: Config, app_version: String) -> Self {
        let user_presets = storage::list_presets(&paths);
        let mut active_preset = config.active_preset.clone();
        if active_preset
            .as_ref()
            .is_some_and(|name| !user_presets.contains(name))
        {
            active_preset = None;
        }
        let links = Arc::new(LinkManager::new(
            config.input_link,
            crate::link::DEDUPE_WINDOW,
        ));
        let mode_index =
            (config.active_mode_index as usize).min(config.modes.len().saturating_sub(1)) as u8;

        Self {
            paths,
            app_version,
            saved_config: config.clone(),
            config,
            mode_index,
            selected_button: 0,
            dirty: false,
            active_preset,
            user_presets,
            links,
            serial: TransportState::default(),
            ble: TransportState::default(),
            device: DeviceState::default(),
            pad_synced: None,
            ha: HaState::default(),
            updates: UpdateState::default(),
            serial_io: None,
            sync: None,
            ble_io: None,
            ble_initial: Arc::new(Mutex::new(Vec::new())),
            jobs: None,
            pending_jobs: Vec::new(),
            audio_outputs: Vec::new(),
            apps: Vec::new(),
            apps_source: Box::new(Vec::new),
            outputs_source: Box::new(Vec::new),
            pad_connected: Arc::new(AtomicBool::new(false)),
            preset_cache: std::cell::RefCell::new(None),
        }
    }

    /// Hand the decided jobs to the runner; call after broadcasting the events
    /// of the step that decided them.
    fn flush_jobs(&mut self) -> Vec<Event> {
        let jobs = std::mem::take(&mut self.pending_jobs);
        let mut events = Vec::new();
        for job in jobs {
            let queued = self.jobs.as_ref().is_some_and(|tx| tx.send(job).is_ok());
            if !queued {
                events.push(Event::failed(
                    "Actions cannot run: the action runner is not available",
                ));
            }
        }
        events
    }

    fn refresh_flags(&self) {
        self.pad_connected.store(
            self.serial.connected || self.ble.connected,
            Ordering::Relaxed,
        );
    }

    /// The saved actions bound to a press, as one job; none when it is unbound.
    fn job_for(&self, press: &ButtonEvent) -> Option<Job> {
        let button = self
            .saved_config
            .button_in_mode(press.mode, press.index as usize)?;
        let actions: Vec<Action> = button
            .actions(press.trigger)
            .into_iter()
            .filter(|action| !action.is_none())
            .collect();
        (!actions.is_empty()).then(|| Job {
            label: format!("Button {} / {}", press.index + 1, press.trigger.as_str()),
            actions,
        })
    }

    /// What the pad hears right after a Bluetooth connection.
    fn refresh_ble_initial(&self) {
        let lines = vec![crate::protocol::timing_command(&self.config), "INFO".into()];
        if let Ok(mut guard) = self.ble_initial.lock() {
            *guard = lines;
        }
    }

    fn poll_ble(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let Some(handle) = self.ble_io.as_ref() else {
            return events;
        };
        let pending: Vec<BleEvent> = std::iter::from_fn(|| handle.try_event()).collect();
        for event in pending {
            match event {
                BleEvent::Connected { name, address } => {
                    self.ble = TransportState {
                        connected: true,
                        detail: Some(format!("{name} [{address}]")),
                    };
                    self.links.set_connected(TransportLink::Bluetooth, true);
                    events.push(info_console(format!(
                        "[BLE] Connected to {name} [{address}]"
                    )));
                }
                BleEvent::Disconnected { reason } => {
                    self.ble = TransportState {
                        connected: false,
                        detail: Some(reason.clone()),
                    };
                    self.links.set_connected(TransportLink::Bluetooth, false);
                    self.forget_device_if_unplugged();
                    events.push(info_console(format!("[BLE] {reason}")));
                }
                BleEvent::Line(line) => {
                    events.extend(self.on_line(TransportLink::Bluetooth, line));
                }
                BleEvent::Sent(line) => {
                    events.push(Event::console(Direction::Out, format!("[TX-BLE] {line}")));
                }
                BleEvent::Backlog(line) => events.push(info_console(format!("[BLE cache] {line}"))),
            }
        }
        events
    }

    /// One line from the pad, on any link: show it, and learn from it.
    fn on_line(&mut self, link: TransportLink, line: String) -> Vec<Event> {
        let mut events = vec![Event::console(Direction::In, line.clone())];
        let upper = line.trim_start().to_ascii_uppercase();

        if let Some(press) = crate::protocol::parse_button_event(&line) {
            events.extend(self.on_press(link, press));
        } else if upper.starts_with("HELLO:") {
            match crate::protocol::parse_hello(&line) {
                Some(hello) => {
                    self.device.name = Some(hello.name);
                    self.device.firmware_version = Some(hello.version).filter(|v| !v.is_empty());
                }
                None => events.push(info_console(
                    "[REJECTED] that device does not identify as an OctoPad",
                )),
            }
        } else if let Some(info) = crate::protocol::parse_info(&line) {
            if !info.name.is_empty() {
                self.device.name = Some(info.name);
            }
            if !info.version.is_empty() {
                self.device.firmware_version = Some(info.version);
            }
            self.device.active_host = info.host.or(self.device.active_host);
            self.device.protocol_version = info.proto.or(self.device.protocol_version);
            self.device.app_attached = info.app.or(self.device.app_attached);
            self.device.timing = info.timing.or(self.device.timing);
        } else if let Some(timing) = crate::protocol::parse_timing_reply(&line) {
            self.device.timing = Some(timing);
        } else if upper.starts_with("ACTSAVED") {
            if self
                .sync
                .as_ref()
                .is_some_and(|s| s.save_deadline.is_some())
            {
                let total = self.sync.take().map_or(0, |s| s.total);
                self.pad_synced = Some(true);
                events.push(Event::toast(
                    Level::Success,
                    format!("Pad actions saved ({total} lines)"),
                ));
            }
        } else if crate::protocol::is_error_reply(&line) {
            if self.sync.is_some() {
                events.push(self.fail_sync(format!("the pad refused {}", line.trim())));
            } else {
                events.push(Event::failed(format!(
                    "The pad refused a command: {}",
                    line.trim()
                )));
            }
        } else if let Some(host) = line
            .trim_start()
            .get(..8)
            .filter(|p| p.eq_ignore_ascii_case("HOST:OK:"))
            .and_then(|_| crate::protocol::parse_host_line(&line))
        {
            self.device.active_host = Some(host);
            events.push(Event::toast(
                Level::Info,
                format!("The pad is now on Host {host}"),
            ));
        } else if let Some(name) = line
            .trim_start()
            .get(..8)
            .filter(|p| p.eq_ignore_ascii_case("NAME:OK:"))
            .map(|_| line.trim_start()[8..].trim().to_string())
            .filter(|name| !name.is_empty())
        {
            self.device.name = Some(name);
        }
        events
    }

    /// Write one line to the pad: the active link, else any link that is up.
    fn send_line(&mut self, line: &str) -> Result<Event, String> {
        if crate::transport::framing::encode_line(line).is_none() {
            return Err("A pad command needs 1-200 characters on one line".into());
        }
        let order: Vec<TransportLink> = match self.links.active_link() {
            Some(link) => vec![link],
            None => vec![TransportLink::Wired, TransportLink::Bluetooth],
        };
        for link in order {
            let sent = match link {
                TransportLink::Wired => self.write_usb(line),
                TransportLink::Bluetooth => {
                    self.ble.connected && self.ble_io.as_ref().is_some_and(|h| h.write_line(line))
                }
            };
            if sent {
                let tag = if link == TransportLink::Wired {
                    "USB"
                } else {
                    "BLE"
                };
                return Ok(Event::console(
                    Direction::Out,
                    format!("[TX-{tag}] {}", line.trim()),
                ));
            }
        }
        Err("No pad connected".into())
    }

    fn write_usb(&mut self, line: &str) -> bool {
        self.serial.connected
            && self
                .serial_io
                .as_mut()
                .is_some_and(|m| m.write_line(line).is_ok())
    }

    fn fail_sync(&mut self, reason: String) -> Event {
        self.sync = None;
        self.pad_synced = Some(false);
        Event::failed(format!("Action sync stopped: {reason}"))
    }

    fn start_sync(&mut self, now: Instant) -> Vec<Event> {
        if !self.serial.connected {
            self.pad_synced = Some(false);
            return vec![Event::failed("Connect the pad over USB to sync actions")];
        }
        if self.sync.is_some() {
            return vec![Event::toast(Level::Info, "Action sync already running")];
        }
        let lines: VecDeque<String> = crate::firmware::sync_payload(&self.config).into();
        let total = lines.len();
        self.pad_synced = None;
        self.sync = Some(ActionSync {
            lines,
            total,
            next_due: now,
            save_deadline: None,
        });
        vec![info_console(format!(
            "[SYNC] sending {total} lines to the pad"
        ))]
    }

    /// Send what is due; never `ACTSAVE` after a failure.
    fn tick_sync(&mut self, now: Instant, events: &mut Vec<Event>) {
        let Some(mut sync) = self.sync.take() else {
            return;
        };
        if let Some(deadline) = sync.save_deadline {
            if now >= deadline {
                events.push(self.fail_sync("the pad did not confirm ACTSAVE".into()));
            } else {
                self.sync = Some(sync);
            }
            return;
        }
        while now >= sync.next_due {
            let Some(line) = sync.lines.pop_front() else {
                break;
            };
            if !self.write_usb(&line) {
                events.push(self.fail_sync("USB write failed".into()));
                return;
            }
            events.push(Event::console(Direction::Out, format!("[TX-USB] {line}")));
            sync.next_due += SYNC_GAP;
            if line.starts_with("ACTSAVE") {
                sync.save_deadline = Some(now + SAVE_TIMEOUT);
                break;
            }
        }
        self.sync = Some(sync);
    }

    fn send_events(&mut self, line: &str) -> Vec<Event> {
        match self.send_line(line) {
            Ok(event) => vec![event],
            Err(message) => vec![Event::failed(message)],
        }
    }

    /// Decide whether a press runs: right link, not a duplicate of the same
    /// press from the other link within the dedupe window.
    fn on_press(&mut self, link: TransportLink, press: ButtonEvent) -> Vec<Event> {
        let what = format!(
            "{} button {} {} via {}",
            press.mode.label(),
            press.index + 1,
            press.trigger.label(),
            link.label()
        );
        if self.links.active_link() != Some(link) {
            return vec![info_console(format!(
                "[IGNORED] {what}: {} is not the active link",
                link.label()
            ))];
        }
        if !self.links.allows(link, &press) {
            return vec![info_console(format!("[IGNORED] {what}: duplicate"))];
        }
        let events = vec![
            info_console(format!("[PRESS] {what}")),
            Event::ButtonPressed { link, press },
        ];
        if let Some(job) = self.job_for(&press) {
            self.pending_jobs.push(job);
        }
        events
    }

    fn forget_device_if_unplugged(&mut self) {
        if !self.serial.connected && !self.ble.connected {
            self.device = DeviceState::default();
        }
    }

    fn poll_serial(&mut self, now: Instant) -> Vec<Event> {
        let mut events = self.poll_ble();
        self.tick_sync(now, &mut events);
        let Some(manager) = self.serial_io.as_mut() else {
            return events;
        };
        let polled = manager.poll(now);
        let mut ask_info = false;
        for event in polled {
            match event {
                SerialEvent::Connected { port, hello } => {
                    self.serial = TransportState {
                        connected: true,
                        detail: Some(port.name.clone()),
                    };
                    self.device.name = Some(hello.name.clone());
                    self.device.firmware_version =
                        Some(hello.version.clone()).filter(|v| !v.is_empty());
                    self.links.set_connected(TransportLink::Wired, true);
                    events.push(info_console(format!(
                        "[CONNECTED] OctoPad \"{}\" on {}",
                        hello.name, port.name
                    )));
                    ask_info = true;
                }
                SerialEvent::Disconnected { reason } => {
                    self.serial = TransportState {
                        connected: false,
                        detail: Some(reason.clone()),
                    };
                    self.links.set_connected(TransportLink::Wired, false);
                    self.forget_device_if_unplugged();
                    events.push(info_console(format!("[DISCONNECTED] {reason}")));
                    if self.sync.is_some() {
                        events.push(self.fail_sync("USB disconnected".into()));
                    }
                }
                SerialEvent::Line(line) => {
                    events.extend(self.on_line(TransportLink::Wired, line));
                }
            }
        }
        // Learn the host slot and protocol; the reply feeds `on_line`.
        if ask_info {
            let timing = crate::protocol::timing_command(&self.config);
            for line in [timing.as_str(), crate::protocol::INFO] {
                events.extend(self.send_line(line).ok());
            }
        }
        events
    }

    fn snapshot(&self) -> Snapshot {
        let active_button = self
            .config
            .button(self.mode_index as usize, self.selected_button as usize)
            .cloned()
            .unwrap_or_default();
        Snapshot {
            version: 0,
            app_version: self.app_version.clone(),
            config: self.config.clone(),
            mode_index: self.mode_index,
            selected_button: self.selected_button,
            active_button,
            dirty: self.dirty,
            active_preset: self.active_preset.clone(),
            preset_modified: self.preset_modified(),
            user_presets: self.user_presets.clone(),
            links: self.links.status(),
            serial: self.serial.clone(),
            usb_ports: self
                .serial_io
                .as_ref()
                .map(|manager| manager.available().to_vec())
                .unwrap_or_default(),
            usb_selected: self
                .serial_io
                .as_ref()
                .and_then(|manager| manager.preferred().map(str::to_owned)),
            usb_released: self
                .serial_io
                .as_ref()
                .is_some_and(|manager| manager.is_released()),
            ble: self.ble.clone(),
            device: self.device.clone(),
            pad_synced: self.pad_synced,
            apps: self.apps.clone(),
            audio_outputs: self.audio_outputs.clone(),
            ha: self.ha.clone(),
            updates: self.updates.clone(),
        }
    }

    fn button_mut(&mut self) -> Option<&mut crate::config::Button> {
        self.config
            .button_mut(self.mode_index as usize, self.selected_button as usize)
    }

    fn refresh_dirty(&mut self) {
        self.dirty = !self.config.signature_eq(&self.saved_config);
    }

    fn mark_saved(&mut self) {
        self.saved_config = self.config.clone();
        self.refresh_dirty();
    }

    /// Replace the whole profile (import, preset, reset), keeping the
    /// machine-local host slot.
    fn replace_config(&mut self, mut config: Config, source: &str) {
        config.host_slot = self.config.host_slot;
        self.config = config;
        self.refresh_dirty();
        let _ = source;
    }

    /// Validate `text` as a profile and apply it only when it is one; the
    /// returned event names `label` (the file) either way.
    fn import_text(&mut self, text: &str, label: &str) -> Event {
        let value = match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) => value,
            Err(error) => return Event::failed(format!("{label}: invalid JSON ({error})")),
        };
        match Config::from_value(&normalize_value(value)) {
            Some(config) => {
                self.replace_config(config, "import");
                self.active_preset = None;
                Event::toast(Level::Info, format!("Imported {label} - save to keep it"))
            }
            None => Event::failed(format!("{label}: not an OctoPad profile")),
        }
    }

    fn apply(&mut self, command: Command) -> Vec<Event> {
        let mut events = Vec::new();
        match command {
            Command::SetMode { index } => {
                let index = (index as usize).min(self.config.modes.len().saturating_sub(1));
                self.mode_index = index as u8;
                self.config.active_mode_index = index as u8;
            }
            Command::SelectButton { index } => {
                self.selected_button = (index as usize).min(config::BUTTON_COUNT - 1) as u8;
            }
            Command::SetLabel { text } => {
                if let Some(button) = self.button_mut() {
                    button.label = text;
                }
                self.refresh_dirty();
            }
            Command::SetAction {
                trigger,
                index,
                action,
            } => {
                if let Some(button) = self.button_mut() {
                    let mut actions = button.actions(trigger);
                    if index < actions.len() {
                        actions[index] = action;
                    } else {
                        actions.push(action);
                    }
                    *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                }
                self.refresh_dirty();
            }
            Command::AddAction { trigger, action } => {
                if let Some(button) = self.button_mut() {
                    let mut actions = button.actions(trigger);
                    actions.push(action.unwrap_or_else(|| config::default_action("none")));
                    *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                }
                self.refresh_dirty();
            }
            Command::RemoveAction { trigger, index } => {
                if let Some(button) = self.button_mut() {
                    let mut actions = button.actions(trigger);
                    if index < actions.len() {
                        actions.remove(index);
                    }
                    if actions.is_empty() {
                        actions.push(Action::none());
                    }
                    *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                }
                self.refresh_dirty();
            }
            Command::MoveAction {
                trigger,
                index,
                delta,
            } => {
                if let Some(button) = self.button_mut() {
                    let mut actions = button.actions(trigger);
                    if let Some(target) = index.checked_add_signed(delta as isize)
                        && index < actions.len()
                        && target < actions.len()
                    {
                        actions.swap(index, target);
                        *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                    }
                }
                self.refresh_dirty();
            }
            Command::SetTiming { field, value } => {
                let (label, range) = match field {
                    TimingField::DebounceMs => ("Debounce", 0..=200),
                    TimingField::ClickTimeoutMs => ("Click timeout", 50..=2000),
                    TimingField::HoldTimeoutMs => ("Hold timeout", 100..=3000),
                };
                if !range.contains(&value) {
                    events.push(Event::failed(format!(
                        "{label} must be {}-{} ms",
                        range.start(),
                        range.end()
                    )));
                } else {
                    match field {
                        TimingField::DebounceMs => self.config.debounce_ms = value,
                        TimingField::ClickTimeoutMs => self.config.click_timeout_ms = value,
                        TimingField::HoldTimeoutMs => self.config.hold_timeout_ms = value,
                    }
                    self.refresh_dirty();
                    // The pad is authoritative: write it when one is connected.
                    if self.serial.connected || self.ble.connected {
                        let line = crate::protocol::timing_command(&self.config);
                        events.extend(self.send_events(&line));
                    }
                }
            }
            Command::Save => match storage::save_config(&self.paths, &self.config) {
                Ok(()) => {
                    self.mark_saved();
                    events.push(Event::toast(Level::Success, "Configuration saved"));
                }
                Err(error) => events.push(Event::failed(error.to_string())),
            },
            Command::ResetToDefault => {
                let slot = self.config.host_slot;
                self.config = config::default_config();
                self.config.host_slot = slot;
                self.active_preset = None;
                self.mode_index = 0;
                self.refresh_dirty();
                events.push(Event::toast(Level::Info, "Factory configuration loaded"));
            }
            Command::ApplyBuiltInPreset { id } => {
                let value = config::apply_builtin_preset(&id);
                if let Some(config) = Config::from_value(&value) {
                    self.replace_config(config, "built-in preset");
                    self.active_preset = None;
                    events.push(Event::toast(
                        Level::Info,
                        "Built-in preset applied - save to keep it",
                    ));
                }
            }
            Command::SavePreset { name, overwrite } => {
                let preset_name = if name.trim().is_empty() && overwrite {
                    self.active_preset.clone()
                } else {
                    Some(storage::preset_slug(&name))
                };
                let Some(preset_name) = preset_name else {
                    events.push(Event::failed("A preset needs a name"));
                    return events;
                };
                let mut snapshot = self.config.to_value();
                if let Some(object) = snapshot.as_object_mut() {
                    object.remove("activePreset");
                    object.remove("hostSlot");
                }
                match storage::save_preset(&self.paths, &preset_name, &snapshot) {
                    Ok(()) => {
                        *self.preset_cache.borrow_mut() = None;
                        self.active_preset = Some(preset_name.clone());
                        self.config.active_preset = Some(preset_name);
                        if let Err(error) = storage::save_config(&self.paths, &self.config) {
                            events.push(Event::failed(error.to_string()));
                        }
                        self.mark_saved();
                        self.user_presets = storage::list_presets(&self.paths);
                        events.push(Event::toast(Level::Success, "Preset saved"));
                    }
                    Err(error) => events.push(Event::failed(error.to_string())),
                }
            }
            Command::ApplyUserPreset { name } => match storage::load_preset(&self.paths, &name) {
                Some(value) => {
                    let mut value = normalize_value(value);
                    if let Some(object) = value.as_object_mut() {
                        object.insert("activePreset".into(), serde_json::json!(name));
                    }
                    if let Some(config) = Config::from_value(&value) {
                        self.replace_config(config, "user preset");
                        self.active_preset = Some(name.clone());
                        self.config.active_preset = Some(name);
                        events.push(Event::toast(Level::Info, "Preset loaded - save to keep it"));
                    }
                }
                None => events.push(Event::failed(format!("Preset '{name}' not found"))),
            },
            Command::DeleteUserPreset { name } => {
                if storage::delete_preset(&self.paths, &name) {
                    *self.preset_cache.borrow_mut() = None;
                    self.user_presets = storage::list_presets(&self.paths);
                    if self.active_preset.as_deref() == Some(name.as_str()) {
                        self.active_preset = None;
                        self.config.active_preset = None;
                        let _ = storage::save_config(&self.paths, &self.config);
                        self.mark_saved();
                    }
                    events.push(Event::toast(Level::Info, "Preset deleted"));
                } else {
                    events.push(Event::failed(format!("Preset '{name}' not found")));
                }
            }
            Command::ImportProfile { text } => {
                events.push(self.import_text(&text, "Profile"));
            }
            Command::ImportProfileFile { path } => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                match std::fs::read_to_string(&path) {
                    Ok(text) => events.push(self.import_text(&text, &name)),
                    Err(error) => events.push(Event::failed(format!(
                        "Could not read {}: {error}",
                        path.display()
                    ))),
                }
            }
            Command::ExportProfileFile { path } => {
                match storage::export_profile(&path, &self.config) {
                    Ok(()) => events.push(Event::toast(
                        Level::Info,
                        format!("Exported profile to {}", path.display()),
                    )),
                    Err(error) => events.push(Event::failed(format!(
                        "Could not export to {}: {error}",
                        path.display()
                    ))),
                }
            }
            Command::ExportProfile => {
                events.push(Event::ProfileExported {
                    text: serde_json::to_string_pretty(&self.config.to_value()).unwrap_or_default(),
                });
            }
            Command::SetInputLink { policy } => {
                self.links.set_policy(policy);
                self.config.input_link = policy;
                self.saved_config.input_link = policy;
                if let Err(error) = storage::save_config(&self.paths, &self.config) {
                    events.push(Event::failed(error.to_string()));
                }
                self.refresh_dirty();
            }
            Command::SetLinkConnected { link, connected } => {
                self.links.set_connected(link, connected);
                let (slot, active) = match link {
                    TransportLink::Wired => (&mut self.serial, self.links.active_link()),
                    TransportLink::Bluetooth => (&mut self.ble, self.links.active_link()),
                };
                slot.connected = connected;
                if !connected {
                    slot.detail = None;
                }
                let _ = active;
            }
            Command::SetHostSlot { slot } => {
                let slot = u8::from(slot > 0);
                let mut stored = storage::load_config(&self.paths).config;
                stored.host_slot = slot;
                if let Err(error) = storage::save_config(&self.paths, &stored) {
                    events.push(Event::failed(error.to_string()));
                }
                self.config.host_slot = slot;
                self.saved_config.host_slot = slot;
            }
            Command::SwitchHost { slot } => {
                let line = crate::protocol::host_command(slot);
                events.extend(self.send_events(&line));
            }
            Command::SendCommand { line } => events.extend(self.send_events(&line)),
            Command::RenameDevice { name } => match crate::protocol::name_command(&name) {
                Some(line) => events.extend(self.send_events(&line)),
                None => events.push(Event::failed("A device name needs 1-24 characters")),
            },
            Command::ReleaseUsb => {
                if let Some(manager) = self.serial_io.as_mut() {
                    manager.release();
                }
                self.serial = TransportState::default();
                self.links.set_connected(TransportLink::Wired, false);
                events.push(Event::toast(Level::Info, "USB port released"));
            }
            Command::SelectUsbPort { name } => {
                if let Some(manager) = self.serial_io.as_mut() {
                    manager.select(name.clone());
                }
                self.serial = TransportState::default();
                self.links.set_connected(TransportLink::Wired, false);
                self.forget_device_if_unplugged();
                events.push(Event::toast(
                    Level::Info,
                    match name {
                        Some(name) => format!("Looking for the pad on {name}"),
                        None => "Looking for the pad on any USB port".into(),
                    },
                ));
            }
            Command::ReconnectUsb => {
                if let Some(manager) = self.serial_io.as_mut() {
                    manager.reconnect();
                }
                events.push(Event::toast(Level::Info, "Looking for the pad over USB"));
            }
            Command::SyncFirmwareActions => events.extend(self.start_sync(Instant::now())),
            Command::SetHaCredentials { .. }
            | Command::TestHaConnection
            | Command::ReloadEntities { .. }
            | Command::CallHaService { .. } => events.push(Event::Unsupported {
                command: "home assistant - lands in M4".into(),
            }),
            Command::RefreshAudioOutputs => self.audio_outputs = (self.outputs_source)(),
            Command::RescanApps => {
                self.apps = (self.apps_source)();
                events.push(Event::toast(
                    Level::Info,
                    format!("Found {} applications", self.apps.len()),
                ));
            }
            Command::CheckUpdates
            | Command::InstallAppUpdate
            | Command::InstallFirmware
            | Command::CancelUpdate => events.push(Event::Unsupported {
                command: "updates - land in M5".into(),
            }),
            Command::Quit => {
                if let Some(manager) = self.serial_io.as_mut() {
                    manager.close();
                }
                events.push(Event::Quit);
            }
        }
        self.refresh_dirty();
        self.refresh_ble_initial();
        events
    }
}

pub fn as_error(result: Result<(), CoreError>) -> Vec<Event> {
    match result {
        Ok(()) => Vec::new(),
        Err(error) => vec![Event::failed(error.to_string())],
    }
}

pub fn info_console(line: impl Into<String>) -> Event {
    Event::console(Direction::Info, line)
}

impl Default for Core {
    fn default() -> Self {
        Self::start(CoreOptions::default())
    }
}

/// Mode id helpers used by the action dispatcher.
pub fn mode_id(index: u8) -> ModeId {
    if index == 0 {
        ModeId::Desktop
    } else {
        ModeId::Ha
    }
}

pub fn trigger_label(trigger: Trigger) -> &'static str {
    trigger.label()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::InputLinkPolicy;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("octopad-core-{tag}-{stamp}"))
    }

    fn start(tag: &str) -> (Core, PathBuf) {
        let dir = dir(tag);
        let core = Core::start(CoreOptions::at(dir.clone()));
        (core, dir)
    }

    /// The initial state is built synchronously in `Core::start`.
    fn settle(core: &Core) -> Arc<Snapshot> {
        core.snapshot()
    }

    /// Poll the shared snapshot until the worker has applied the commands
    /// sent before this call. Polling (rather than a subscription) keeps the
    /// test free of subscribe/publish races.
    fn wait_for(core: &Core, mut predicate: impl FnMut(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snapshot = core.snapshot();
            if predicate(&snapshot) {
                return snapshot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the expected state"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn starts_from_the_stored_configuration() {
        let (core, _dir) = start("start");
        let snapshot = settle(&core);
        assert_eq!(snapshot.config.modes.len(), 2);
        assert_eq!(snapshot.selected_button, 0);
        assert!(!snapshot.dirty);
    }

    #[test]
    fn selecting_a_button_updates_the_inspector() {
        let (core, _dir) = start("select");
        core.send(Command::SelectButton { index: 3 });
        let snapshot = wait_for(&core, |snapshot| snapshot.selected_button == 3);
        assert_eq!(snapshot.selected_button, 3);
        assert_eq!(snapshot.active_button.index, 3);
        assert_eq!(snapshot.active_button.label, "Mute Mic");
    }

    #[test]
    fn editing_a_label_marks_the_profile_dirty_and_saving_clears_it() {
        let (core, _dir) = start("dirty");
        core.send(Command::SetLabel {
            text: "My Key".into(),
        });
        let snapshot = wait_for(&core, |snapshot| snapshot.dirty);
        assert_eq!(snapshot.active_button.label, "My Key");

        core.send(Command::Save);
        let snapshot = wait_for(&core, |snapshot| !snapshot.dirty);
        assert!(!snapshot.dirty);
    }

    #[test]
    fn saving_writes_the_file_the_python_app_reads() {
        let (core, dir) = start("persist");
        core.send(Command::SetLabel {
            text: "Persisted".into(),
        });
        core.send(Command::Save);
        wait_for(&core, |snapshot| {
            snapshot.active_button.label == "Persisted" && !snapshot.dirty
        });

        let stored = std::fs::read_to_string(dir.join("config.json")).expect("config file");
        assert!(stored.contains("\"label\": \"Persisted\""));
    }

    #[test]
    fn action_editing_uses_lists_and_never_leaves_a_slot_empty() {
        let (core, _dir) = start("actions");
        core.send(Command::AddAction {
            trigger: Trigger::Double,
            action: Some(config::default_action("media")),
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.active_button.actions(Trigger::Double).len() == 2
        });
        assert_eq!(snapshot.active_button.actions(Trigger::Double).len(), 2);

        core.send(Command::RemoveAction {
            trigger: Trigger::Double,
            index: 0,
        });
        core.send(Command::RemoveAction {
            trigger: Trigger::Double,
            index: 0,
        });
        let snapshot = wait_for(&core, |snapshot| {
            let actions = snapshot.active_button.actions(Trigger::Double);
            actions.len() == 1 && actions[0].is_none()
        });
        let actions = snapshot.active_button.actions(Trigger::Double);
        assert_eq!(actions.len(), 1);
        assert!(actions[0].is_none());
    }

    #[test]
    fn moving_actions_swaps_neighbours_and_ignores_the_edges() {
        let (core, _dir) = start("move");
        core.send(Command::SetAction {
            trigger: Trigger::Single,
            index: 0,
            action: config::default_action("media"),
        });
        core.send(Command::AddAction {
            trigger: Trigger::Single,
            action: Some(config::default_action("text")),
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.active_button.actions(Trigger::Single).len() == 2
        });
        assert!(snapshot.active_button.actions(Trigger::Single)[0].is("media"));

        core.send(Command::MoveAction {
            trigger: Trigger::Single,
            index: 0,
            delta: 1,
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.active_button.actions(Trigger::Single)[0].is("text")
        });
        assert!(snapshot.active_button.actions(Trigger::Single)[0].is("text"));

        core.send(Command::MoveAction {
            trigger: Trigger::Single,
            index: 1,
            delta: -1,
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.active_button.actions(Trigger::Single)[0].is("media")
        });
        assert!(snapshot.active_button.actions(Trigger::Single)[0].is("media"));

        // Moving the first action "up" is a no-op, exactly like the Python app.
        core.send(Command::MoveAction {
            trigger: Trigger::Single,
            index: 0,
            delta: -1,
        });
        let updates = core.subscribe();
        core.send(Command::Save);
        let _ = updates.recv_timeout(std::time::Duration::from_millis(200));
        assert!(core.snapshot().active_button.actions(Trigger::Single)[0].is("media"));
    }

    #[test]
    fn the_input_link_policy_is_persisted_and_applied() {
        let (core, dir) = start("link");
        core.send(Command::SetInputLink {
            policy: InputLinkPolicy::Bluetooth,
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.links.policy == InputLinkPolicy::Bluetooth
        });
        assert_eq!(snapshot.config.input_link, InputLinkPolicy::Bluetooth);
        assert!(!snapshot.dirty);

        let stored = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(stored.contains("\"inputLink\": \"bluetooth\""));
    }

    #[test]
    fn connecting_both_links_activates_wired_only() {
        let (core, _dir) = start("active-link");
        core.send(Command::SetLinkConnected {
            link: TransportLink::Bluetooth,
            connected: true,
        });
        core.send(Command::SetLinkConnected {
            link: TransportLink::Wired,
            connected: true,
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.links.wired_connected && snapshot.links.bluetooth_connected
        });
        assert_eq!(snapshot.links.active, Some(TransportLink::Wired));
        assert_eq!(snapshot.links, core.snapshot().links);
    }

    #[test]
    fn presets_round_trip_through_the_shared_folder() {
        let (core, _dir) = start("preset");
        core.send(Command::SetLabel {
            text: "Preset Key".into(),
        });
        core.send(Command::SavePreset {
            name: "Work Setup".into(),
            overwrite: false,
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.user_presets.contains(&"work-setup".to_string())
        });
        assert_eq!(snapshot.active_preset.as_deref(), Some("work-setup"));

        core.send(Command::SetLabel {
            text: "Other".into(),
        });
        core.send(Command::ApplyUserPreset {
            name: "work-setup".into(),
        });
        let snapshot = wait_for(&core, |snapshot| {
            snapshot.active_button.label == "Preset Key"
        });
        assert_eq!(snapshot.active_button.label, "Preset Key");
    }

    #[test]
    fn an_edited_user_preset_is_marked_modified_until_saved_again() {
        let (core, _dir) = start("preset-modified");
        core.send(Command::SavePreset {
            name: "Work".into(),
            overwrite: false,
        });
        let snapshot = wait_for(&core, |s| s.active_preset.is_some());
        assert!(!snapshot.preset_modified);

        core.send(Command::SetLabel {
            text: "Edited".into(),
        });
        wait_for(&core, |s| {
            s.active_button.label == "Edited" && s.preset_modified
        });

        core.send(Command::SavePreset {
            name: String::new(),
            overwrite: true,
        });
        wait_for(&core, |s| {
            !s.preset_modified && s.active_button.label == "Edited"
        });
    }

    #[test]
    fn importing_a_profile_keeps_the_local_host_slot() {
        let (core, _dir) = start("import");
        core.send(Command::SetHostSlot { slot: 1 });
        wait_for(&core, |snapshot| snapshot.config.host_slot == 1);

        let profile = serde_json::json!({
            "schemaVersion": 3,
            "hostSlot": 0,
            "modes": [
                {"id": "desktop", "name": "Desktop Mode", "ledState": true, "buttons": [
                    {"index": 0, "pin": 20, "label": "Imported", "single": {"type": "text", "text": "hi"},
                     "double": {"type": "none"}, "hold": {"type": "none"}}
                ]},
                {"id": "ha", "name": "Home Assistant Mode", "ledState": false, "buttons": []}
            ]
        });
        core.send(Command::ImportProfile {
            text: profile.to_string(),
        });
        let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "Imported");
        assert_eq!(snapshot.config.host_slot, 1);
        assert!(snapshot.dirty);
    }

    #[test]
    fn importing_a_profile_file_applies_it_and_keeps_the_host_slot() {
        let (core, dir) = start("import-file");
        core.send(Command::SetHostSlot { slot: 1 });
        wait_for(&core, |snapshot| snapshot.config.host_slot == 1);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("friend.json");
        let profile = serde_json::json!({
            "schemaVersion": 3,
            "hostSlot": 0,
            "modes": [
                {"id": "desktop", "name": "Desktop Mode", "ledState": true, "buttons": [
                    {"index": 0, "pin": 20, "label": "FromFile", "single": {"type": "text", "text": "hi"},
                     "double": {"type": "none"}, "hold": {"type": "none"}}
                ]},
                {"id": "ha", "name": "Home Assistant Mode", "ledState": false, "buttons": []}
            ]
        });
        std::fs::write(&path, profile.to_string()).unwrap();
        core.send(Command::ImportProfileFile { path });
        let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "FromFile");
        assert_eq!(snapshot.config.host_slot, 1);
    }

    #[test]
    fn an_exported_profile_imports_back_identically() {
        let (core, dir) = start("export-file");
        std::fs::create_dir_all(&dir).unwrap();
        core.send(Command::SetLabel {
            text: "Round".into(),
        });
        wait_for(&core, |snapshot| snapshot.active_button.label == "Round");
        let path = dir.join("out.json");
        core.send(Command::ExportProfileFile { path: path.clone() });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !path.exists() {
            assert!(std::time::Instant::now() < deadline, "export never written");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let config = Config::from_value(&value).expect("exported file is a profile");
        assert_eq!(config.to_value(), core.snapshot().config.to_value());
    }

    #[test]
    fn a_bad_profile_file_changes_nothing() {
        let (core, dir) = start("import-bad");
        let before = core.snapshot().active_button.label.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let garbage = dir.join("garbage.json");
        std::fs::write(&garbage, "not json").unwrap();
        core.send(Command::ImportProfileFile { path: garbage });
        core.send(Command::ImportProfileFile {
            path: dir.join("missing.json"),
        });
        core.send(Command::SetLabel {
            text: "Marker".into(),
        });
        let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "Marker");
        assert_ne!(before, "Marker");
        assert_eq!(snapshot.config.modes.len(), 2);
    }

    #[test]
    fn host_slot_is_persisted_separately_from_the_profile() {
        let (core, dir) = start("host-slot");
        core.send(Command::SetHostSlot { slot: 1 });
        wait_for(&core, |snapshot| snapshot.config.host_slot == 1);
        let stored = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(stored.contains("\"hostSlot\": 1"));
    }

    #[test]
    fn a_press_on_the_inactive_link_is_refused() {
        let (_core, _dir) = start("refuse");
        let manager = crate::link::LinkManager::new(InputLinkPolicy::Auto, 0.3);
        manager.set_connected(TransportLink::Wired, true);
        manager.set_connected(TransportLink::Bluetooth, true);
        let event = ButtonEvent {
            mode: ModeId::Desktop,
            index: 0,
            trigger: Trigger::Single,
        };
        assert!(manager.allows(TransportLink::Wired, &event));
        assert!(!manager.allows(TransportLink::Bluetooth, &event));
    }

    #[test]
    fn quit_reaches_subscribers() {
        let (core, _dir) = start("quit");
        let updates = core.subscribe();
        core.send(Command::Quit);
        let mut saw_quit = false;
        while let Ok(update) = updates.recv_timeout(std::time::Duration::from_secs(2)) {
            if matches!(update, Update::Event(Event::Quit)) {
                saw_quit = true;
                break;
            }
        }
        assert!(saw_quit);
    }

    #[test]
    fn snapshots_are_numbered_but_identical_states_are_not_republished() {
        let (core, _dir) = start("version");
        let first = core.snapshot();
        core.send(Command::SelectButton { index: 4 });
        let second = wait_for(&core, |snapshot| snapshot.selected_button == 4);
        assert!(second.version > first.version);

        let updates = core.subscribe();
        core.send(Command::SelectButton { index: 4 });
        if let Ok(update) = updates.recv_timeout(std::time::Duration::from_millis(300)) {
            panic!("an unchanged state must not be republished: {update:?}");
        }
    }

    #[test]
    fn link_status_helper_tracks_the_manager() {
        let (core, _dir) = start("helper");
        core.send(Command::SetLinkConnected {
            link: TransportLink::Wired,
            connected: true,
        });
        wait_for(&core, |snapshot| snapshot.links.wired_connected);
    }

    /// Needs a pad on USB and the Python app closed.
    #[test]
    #[ignore = "needs a pad on USB"]
    fn hardware_connect_release_reconnect() {
        let mut options = CoreOptions::at(dir("hw"));
        options.hardware = true;
        let core = Core::start(options);
        let wait = |want: bool| {
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end {
                if core.snapshot().serial.connected == want {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        assert!(wait(true), "pad never connected");
        let snap = core.snapshot();
        println!("{:?} {:?}", snap.serial, snap.device);
        assert!(snap.links.wired_connected);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && core.snapshot().device.protocol_version.is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("{:?}", core.snapshot().device);
        assert!(
            core.snapshot().device.protocol_version.is_some(),
            "INFO reply never arrived"
        );
        core.send(Command::ReleaseUsb);
        assert!(wait(false), "release did not disconnect");
        core.send(Command::ReconnectUsb);
        assert!(wait(true), "reconnect failed");
    }

    /// Needs a pad in Bluetooth range, paired, and the Python app closed.
    #[test]
    #[ignore = "needs a pad over Bluetooth"]
    fn hardware_ble_connects() {
        let mut options = CoreOptions::at(dir("ble"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(40);
        while Instant::now() < end && !core.snapshot().ble.connected {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(200)) {
                println!("{event:?}");
            }
        }
        let snap = core.snapshot();
        println!("ble: {:?}", snap.ble);
        assert!(snap.ble.connected, "BLE never connected: {:?}", snap.ble);
        // Collect the replies to TIMING and INFO.
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(200)) {
                println!("{event:?}");
            }
        }
    }

    fn state() -> AppState {
        AppState::new(CorePaths::at(dir("line")), Config::default(), "test".into())
    }

    #[test]
    fn hello_and_info_fill_the_device_state() {
        let mut state = state();
        state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
        assert_eq!(state.device.name.as_deref(), Some("Desk"));
        state.on_line(
            TransportLink::Wired,
            "INFO:name=Desk,mode=DESKTOP,link=BLE,host=2,hosts=2,proto=2,app=0,version=2.9.0"
                .into(),
        );
        assert_eq!(state.device.firmware_version.as_deref(), Some("2.9.0"));
        assert_eq!(state.device.active_host, Some(2));
        assert_eq!(state.device.protocol_version, Some(2));
        assert_eq!(state.device.app_attached, Some(false));

        let events = state.on_line(TransportLink::Wired, "HOST:OK:1".into());
        assert_eq!(state.device.active_host, Some(1));
        assert!(
            events.iter().any(|e| matches!(e, Event::Toast { message, .. } if message == "The pad is now on Host 1")),
            "the pad's reply is shown: {events:?}"
        );
        state.on_line(TransportLink::Wired, "NAME:OK:Studio".into());
        assert_eq!(state.device.name.as_deref(), Some("Studio"));
    }

    #[test]
    fn a_foreign_hello_is_rejected_and_changes_nothing() {
        let mut state = state();
        state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
        let events = state.on_line(TransportLink::Wired, "HELLO:OTHERBOARD:Evil:v9".into());
        assert_eq!(state.device.name.as_deref(), Some("Desk"));
        assert!(
            events.iter().any(
                |e| matches!(e, Event::Console { line, .. } if line.starts_with("[REJECTED]"))
            )
        );
    }

    #[test]
    fn identity_is_forgotten_when_every_link_is_gone() {
        let mut state = state();
        state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
        state.forget_device_if_unplugged();
        assert_eq!(state.device, DeviceState::default());
    }

    fn presses(events: &[Event]) -> usize {
        events
            .iter()
            .filter(|e| matches!(e, Event::ButtonPressed { .. }))
            .count()
    }

    #[test]
    fn a_press_runs_once_even_when_both_links_report_it() {
        let mut state = state();
        state.links.set_connected(TransportLink::Wired, true);
        state.links.set_connected(TransportLink::Bluetooth, true);
        state.links.set_policy(InputLinkPolicy::Auto);
        let line = "[DESKTOP] Button 3 -> DOUBLE (LED Feedback Processed)";

        let first = state.on_line(TransportLink::Wired, line.into());
        assert_eq!(presses(&first), 1);
        assert!(
            first.iter().any(|e| matches!(e,
            Event::Console { line, .. } if line == "[PRESS] Desktop Mode button 3 Double via USB"))
        );

        let echo = state.on_line(TransportLink::Bluetooth, line.into());
        assert_eq!(presses(&echo), 0);
        assert!(echo.iter().any(|e| matches!(e,
            Event::Console { line, .. } if line.starts_with("[IGNORED]"))));
    }

    #[test]
    fn the_same_press_on_the_active_link_twice_in_a_row_is_a_duplicate() {
        let mut state = state();
        state.links.set_connected(TransportLink::Wired, true);
        let line = "[HA] Button 1 -> HOLD";
        assert_eq!(
            presses(&state.on_line(TransportLink::Wired, line.into())),
            1
        );
        let again = state.on_line(TransportLink::Wired, line.into());
        assert_eq!(presses(&again), 0);
        assert!(again.iter().any(|e| matches!(e,
            Event::Console { line, .. } if line.ends_with("duplicate"))));
    }

    fn jobs_channel(state: &mut AppState) -> Receiver<Job> {
        let (tx, rx) = unbounded();
        state.jobs = Some(tx);
        rx
    }

    fn bind(
        state: &mut AppState,
        mode: usize,
        button: usize,
        trigger: Trigger,
        actions: Vec<Action>,
    ) {
        let target = state.saved_config.button_mut(mode, button).expect("button");
        *target.slot_mut(trigger) = TriggerSlot::from_actions(actions);
    }

    #[test]
    fn a_bound_press_queues_its_saved_actions_once() {
        let mut state = state();
        let jobs = jobs_channel(&mut state);
        state.links.set_connected(TransportLink::Wired, true);
        bind(
            &mut state,
            0,
            2,
            Trigger::Double,
            vec![
                Action::new("text").with("text", "hi"),
                Action::none(),
                Action::new("delay"),
            ],
        );
        let line = "[DESKTOP] Button 3 -> DOUBLE";
        state.on_line(TransportLink::Wired, line.into());
        assert!(
            jobs.try_recv().is_err(),
            "nothing is sent before the events go out"
        );
        state.flush_jobs();
        let job = jobs.try_recv().expect("a job");
        assert_eq!(job.label, "Button 3 / double");
        assert_eq!(job.actions.len(), 2, "none slots are not queued");
        state.on_line(TransportLink::Wired, line.into());
        state.flush_jobs();
        assert!(jobs.try_recv().is_err(), "the duplicate queued nothing");
    }

    #[test]
    fn unbound_ignored_and_other_mode_presses_queue_nothing() {
        let mut state = state();
        let jobs = jobs_channel(&mut state);
        state.links.set_connected(TransportLink::Wired, true);
        for button in 0..8 {
            for trigger in Trigger::ALL {
                bind(&mut state, 0, button, trigger, vec![Action::none()]);
            }
        }
        bind(
            &mut state,
            1,
            0,
            Trigger::Single,
            vec![Action::new("delay")],
        );
        for line in ["[DESKTOP] Button 1 -> SINGLE", "[DESKTOP] Button 8 -> HOLD"] {
            state.on_line(TransportLink::Wired, line.into());
        }
        state.flush_jobs();
        assert!(jobs.try_recv().is_err(), "desktop buttons are unbound");
        state.on_line(TransportLink::Bluetooth, "[HA] Button 1 -> SINGLE".into());
        state.flush_jobs();
        assert!(jobs.try_recv().is_err(), "not the active link");
        state.on_line(TransportLink::Wired, "[HA] Button 1 -> SINGLE".into());
        state.flush_jobs();
        assert_eq!(
            jobs.try_recv().expect("the HA binding").label,
            "Button 1 / single"
        );
    }

    #[test]
    fn a_press_whose_runner_is_gone_says_so() {
        let mut state = state();
        let jobs = jobs_channel(&mut state);
        drop(jobs);
        state.links.set_connected(TransportLink::Wired, true);
        bind(
            &mut state,
            0,
            0,
            Trigger::Single,
            vec![Action::new("delay")],
        );
        state.on_line(TransportLink::Wired, "[DESKTOP] Button 1 -> SINGLE".into());
        let events = state.flush_jobs();
        assert!(failed(&events).is_some_and(|m| m.contains("action runner")));
    }

    #[test]
    fn the_audio_device_list_is_refreshed_on_request() {
        use crate::actions::AudioOutput;
        let mut state = state();
        assert!(state.snapshot().audio_outputs.is_empty());
        state.outputs_source = Box::new(|| {
            vec![AudioOutput {
                id: "dev-1".into(),
                name: "Speakers".into(),
                is_default: true,
            }]
        });
        state.apply(Command::RefreshAudioOutputs);
        let outputs = state.snapshot().audio_outputs;
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].name, "Speakers");
    }

    #[test]
    fn a_rescan_replaces_the_application_list_and_says_how_many() {
        use crate::snapshot::AppEntry;
        let mut state = state();
        assert!(state.snapshot().apps.is_empty());
        state.apps_source = Box::new(|| {
            vec![AppEntry {
                name: "Notepad".into(),
                id: "C:\\x\\Notepad.lnk".into(),
            }]
        });
        let events = state.apply(Command::RescanApps);
        assert_eq!(state.snapshot().apps.len(), 1);
        assert!(events.iter().any(|e| matches!(e,
            Event::Toast { message, .. } if message == "Found 1 applications")));
    }

    #[test]
    fn the_pad_flag_follows_the_links() {
        let mut state = state();
        state.refresh_flags();
        assert!(!state.pad_connected.load(Ordering::Relaxed));
        state.serial.connected = true;
        state.refresh_flags();
        assert!(state.pad_connected.load(Ordering::Relaxed));
    }

    #[test]
    fn a_press_with_no_link_up_is_ignored() {
        let mut state = state();
        let events = state.on_line(
            TransportLink::Bluetooth,
            "[DESKTOP] Button 1 -> SINGLE".into(),
        );
        assert_eq!(presses(&events), 0);
    }

    /// Press any button on the pad within 25 s. Both links are up, so this also
    /// proves a press reported twice runs once.
    #[test]
    #[ignore = "needs a pad and a human pressing a button"]
    fn hardware_press_runs_once() {
        let mut options = CoreOptions::at(dir("press"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(40);
        let mut pressed = 0;
        let mut quiet_until = None;
        while Instant::now() < end {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
                println!("{event:?}");
                if matches!(event, Event::ButtonPressed { .. }) {
                    pressed += 1;
                    quiet_until.get_or_insert(Instant::now() + Duration::from_secs(1));
                }
            }
            if quiet_until.is_some_and(|t| Instant::now() > t) {
                break;
            }
        }
        assert_eq!(pressed, 1, "expected exactly one press");
    }

    /// Press any button on the pad within 40 s. Every button is bound to a
    /// harmless `delay 0`, so the whole path runs: pad line -> link arbitration
    /// -> job -> runner thread -> console line, exactly once.
    #[test]
    #[ignore = "needs a pad and a human pressing a button"]
    fn hardware_press_runs_one_sequence() {
        let tmp = dir("e2e");
        let paths = CorePaths::at(&tmp);
        // The pad reports presses over Bluetooth only (`link=BLE`), so a cable
        // plus the Auto policy would, correctly, ignore them.
        let mut config = Config {
            input_link: InputLinkPolicy::Bluetooth,
            ..Config::default()
        };
        for mode in 0..config.modes.len() {
            for button in 0..config.modes[mode].buttons.len() {
                for trigger in Trigger::ALL {
                    let target = config.button_mut(mode, button).unwrap().slot_mut(trigger);
                    *target = TriggerSlot::from_actions(vec![
                        Action::new("delay").with("seconds", 0),
                        Action::new("delay").with("seconds", 0),
                    ]);
                }
            }
        }
        storage::save_config(&paths, &config).unwrap();
        let mut options = CoreOptions::at(&tmp);
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(40);
        let (mut pressed, mut steps, mut failures) = (0, 0, 0);
        let mut quiet_until = None;
        while Instant::now() < end {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
                println!("{event:?}");
                match &event {
                    Event::ButtonPressed { .. } => {
                        pressed += 1;
                        quiet_until.get_or_insert(Instant::now() + Duration::from_secs(2));
                    }
                    Event::Console { line, .. } if line.starts_with("[ACTION]") => steps += 1,
                    Event::Failed { .. } => failures += 1,
                    _ => {}
                }
            }
            if quiet_until.is_some_and(|t| Instant::now() > t) {
                break;
            }
        }
        assert_eq!(
            (pressed, steps, failures),
            (1, 2, 0),
            "one press, two steps, no failure"
        );
    }

    use crate::protocol::Hello;
    use crate::transport::serial::{ESPRESSIF_VID, PortInfo};
    use crate::transport::{Link, TransportError};

    type Wire = Arc<Mutex<Vec<String>>>;

    struct RecordingSource(Wire);
    struct RecordingLink(Wire);

    impl crate::transport::manager::PortSource for RecordingSource {
        fn list(&mut self) -> Vec<PortInfo> {
            vec![PortInfo {
                name: "COM9".into(),
                vid: Some(ESPRESSIF_VID),
                serial: None,
            }]
        }
        fn probe(&mut self, _: &PortInfo) -> Option<Hello> {
            Some(Hello {
                name: "Pad".into(),
                version: "2.9.0".into(),
            })
        }
        fn open(&mut self, _: &PortInfo) -> Result<Box<dyn Link>, TransportError> {
            Ok(Box::new(RecordingLink(self.0.clone())))
        }
    }

    impl Link for RecordingLink {
        fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
            self.0.lock().unwrap().push(line.to_string());
            Ok(())
        }
        fn next_line(&mut self, _: Duration) -> Result<Option<String>, TransportError> {
            Ok(None)
        }
        fn is_open(&self) -> bool {
            true
        }
    }

    /// A state with a (fake) pad on USB; returns what reaches the wire.
    fn connected_state() -> (AppState, Wire) {
        let wire: Wire = Arc::default();
        let mut state = state();
        state.serial_io = Some(SerialManager::new(
            Box::new(RecordingSource(wire.clone())),
            std::env::temp_dir().join(format!("octopad-wire-{:?}", std::thread::current().id())),
        ));
        state.poll_serial(Instant::now());
        assert!(state.serial.connected);
        wire.lock().unwrap().clear();
        (state, wire)
    }

    fn failed(events: &[Event]) -> Option<&str> {
        events.iter().find_map(|e| match e {
            Event::Failed { message } => Some(message.as_str()),
            _ => None,
        })
    }

    #[test]
    fn connecting_over_usb_pushes_timing_then_info() {
        let wire: Wire = Arc::default();
        let mut state = state();
        state.serial_io = Some(SerialManager::new(
            Box::new(RecordingSource(wire.clone())),
            std::env::temp_dir().join("octopad-wire-first"),
        ));
        state.poll_serial(Instant::now());
        assert_eq!(*wire.lock().unwrap(), ["TIMING:25,250,450", "INFO"]);
    }

    #[test]
    fn switch_host_rename_and_raw_commands_reach_the_pad() {
        let (mut state, wire) = connected_state();
        let events = state.apply(Command::SwitchHost { slot: 1 });
        assert!(events.iter().any(|e| matches!(e,
            Event::Console { direction: Direction::Out, line } if line == "[TX-USB] HOST:2")));
        state.apply(Command::RenameDevice {
            name: "  Studio ".into(),
        });
        state.apply(Command::SendCommand { line: "WHO".into() });
        assert_eq!(*wire.lock().unwrap(), ["HOST:2", "NAME:Studio", "WHO"]);

        assert!(
            failed(&state.apply(Command::RenameDevice {
                name: "x".repeat(25)
            }))
            .is_some()
        );
        assert!(
            failed(&state.apply(Command::SendCommand {
                line: "a\nb".into()
            }))
            .is_some()
        );
        assert_eq!(wire.lock().unwrap().len(), 3, "bad input is never written");
    }

    #[test]
    fn timing_is_written_to_the_pad_and_range_checked() {
        let (mut state, wire) = connected_state();
        state.apply(Command::SetTiming {
            field: TimingField::DebounceMs,
            value: 30,
        });
        assert_eq!(*wire.lock().unwrap(), ["TIMING:30,250,450"]);
        assert_eq!(state.config.debounce_ms, 30);

        let events = state.apply(Command::SetTiming {
            field: TimingField::HoldTimeoutMs,
            value: 5000,
        });
        assert!(failed(&events).is_some_and(|m| m.contains("100-3000")));
        assert_eq!(state.config.hold_timeout_ms, 450);
        assert_eq!(wire.lock().unwrap().len(), 1);
    }

    #[test]
    fn commands_without_a_pad_fail_honestly() {
        let mut state = state();
        let events = state.apply(Command::SwitchHost { slot: 0 });
        assert_eq!(failed(&events), Some("No pad connected"));
    }

    #[test]
    fn replies_update_the_snapshot_and_refusals_surface() {
        let mut state = state();
        state.on_line(TransportLink::Wired, "TIMING:OK:30,250,450".into());
        assert_eq!(state.device.timing, Some([30, 250, 450]));
        let events = state.on_line(TransportLink::Wired, "HOST:ERR".into());
        assert!(failed(&events).is_some_and(|m| m.contains("HOST:ERR")));
    }

    /// Writes values identical to what the pad already has, so nothing changes.
    #[test]
    #[ignore = "needs a pad on USB"]
    fn hardware_commands_get_replies() {
        let mut options = CoreOptions::at(dir("cmd"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end && core.snapshot().device.active_host.is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let device = core.snapshot().device.clone();
        let host = device.active_host.expect("INFO never answered");
        let name = device.name.clone().expect("no name");

        core.send(Command::SetTiming {
            field: TimingField::DebounceMs,
            value: 25,
        });
        core.send(Command::SwitchHost { slot: host - 1 });
        core.send(Command::RenameDevice { name: name.clone() });
        core.send(Command::SendCommand {
            line: "PING".into(),
        });

        let mut failures = Vec::new();
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
                println!("{event:?}");
                if let Event::Failed { message } = event {
                    failures.push(message);
                }
            }
        }
        let after = core.snapshot().device.clone();
        println!("{after:?}");
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(after.timing, Some([25, 250, 450]));
        assert_eq!(after.active_host, Some(host));
        assert_eq!(after.name.as_deref(), Some(name.as_str()));
    }

    /// Run the paced sender until it has nothing left due; returns the final time.
    fn pump(state: &mut AppState, mut now: Instant, steps: usize) -> Instant {
        for _ in 0..steps {
            state.poll_serial(now);
            now += Duration::from_millis(10);
        }
        now
    }

    #[test]
    fn sync_sends_clear_then_every_slot_then_save_once_paced() {
        let (mut state, wire) = connected_state();
        state.apply(Command::SyncFirmwareActions);
        let start = Instant::now();
        assert!(state.sync.is_some());

        // Pacing: at one instant only one line may go out.
        state.poll_serial(start);
        state.poll_serial(start);
        assert_eq!(wire.lock().unwrap().len(), 1);

        pump(&mut state, start, 400);
        let sent = wire.lock().unwrap().clone();
        assert_eq!(sent.first().map(String::as_str), Some("ACTCLR:0"));
        assert_eq!(sent.iter().filter(|l| l.starts_with("ACT2:")).count(), 48);
        assert_eq!(sent.last().map(String::as_str), Some("ACTSAVE"));
        assert_eq!(sent.iter().filter(|l| *l == "ACTSAVE").count(), 1);
        assert_eq!(state.pad_synced, None, "not saved until the pad says so");

        state.on_line(TransportLink::Wired, "ACTSAVED".into());
        assert!(state.sync.is_none());
        assert_eq!(state.pad_synced, Some(true));
    }

    #[test]
    fn a_refused_line_stops_the_sync_and_save_is_never_sent() {
        let (mut state, wire) = connected_state();
        state.apply(Command::SyncFirmwareActions);
        let start = Instant::now();
        pump(&mut state, start, 20);
        let events = state.on_line(TransportLink::Wired, "ACT:ERR".into());
        assert!(failed(&events).is_some_and(|m| m.contains("Action sync stopped")));
        assert_eq!(state.pad_synced, Some(false));

        pump(&mut state, start + Duration::from_secs(1), 400);
        assert!(!wire.lock().unwrap().iter().any(|l| l == "ACTSAVE"));
    }

    #[test]
    fn a_pad_that_never_confirms_the_save_is_reported() {
        let (mut state, _wire) = connected_state();
        state.apply(Command::SyncFirmwareActions);
        let start = Instant::now();
        let end = pump(&mut state, start, 400);
        assert!(state.sync.is_some());
        let events = state.poll_serial(end + SAVE_TIMEOUT);
        assert!(failed(&events).is_some_and(|m| m.contains("did not confirm")));
        assert_eq!(state.pad_synced, Some(false));
    }

    #[test]
    fn sync_needs_a_usb_pad() {
        let mut state = state();
        let events = state.apply(Command::SyncFirmwareActions);
        assert!(failed(&events).is_some());
        assert!(state.sync.is_none());
    }

    /// Writes the default keymap to host slot 2 (index 1) only. Never run it
    /// against slot 1 unless that is what you want.
    #[test]
    #[ignore = "writes the standalone action table of host slot 2 on a real pad"]
    fn hardware_sync_writes_slot_two_only() {
        let mut options = CoreOptions::at(dir("sync"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end && !core.snapshot().serial.connected {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(core.snapshot().serial.connected, "no pad on USB");

        core.send(Command::SetHostSlot { slot: 1 });
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end && core.snapshot().config.host_slot != 1 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            core.snapshot().config.host_slot,
            1,
            "refusing to sync another slot"
        );

        core.send(Command::SyncFirmwareActions);
        let mut acts = Vec::new();
        let mut failures = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end && core.snapshot().pad_synced != Some(true) {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Update::Event(Event::Console {
                    direction: Direction::Out,
                    line,
                })) if line.contains("ACT") => acts.push(line),
                Ok(Update::Event(Event::Failed { message })) => failures.push(message),
                _ => {}
            }
            if core.snapshot().pad_synced == Some(false) {
                break;
            }
        }
        println!(
            "{} ACT lines, first {:?}, last {:?}",
            acts.len(),
            acts.first(),
            acts.last()
        );
        println!("failures: {failures:?}");
        assert!(
            acts.iter()
                .all(|l| l.contains("ACTCLR:1") || l.contains("ACT2:1,") || l.contains("ACTSAVE"))
        );
        assert_eq!(core.snapshot().pad_synced, Some(true), "{failures:?}");
    }

    #[test]
    fn the_snapshot_shows_links_device_and_standalone_mode() {
        let (mut state, _wire) = connected_state();
        state.on_line(
            TransportLink::Wired,
            "INFO:name=Pad,mode=DESKTOP,link=BLE,host=1,hosts=2,proto=2,app=0,version=2.9.0".into(),
        );
        let snapshot = state.snapshot();
        assert!(snapshot.serial.connected);
        assert_eq!(snapshot.serial.detail.as_deref(), Some("COM9"));
        assert!(snapshot.links.wired_connected);
        assert_eq!(snapshot.links.active, Some(TransportLink::Wired));
        assert_eq!(snapshot.device.name.as_deref(), Some("Pad"));
        assert_eq!(snapshot.device.active_host, Some(1));
        assert_eq!(
            snapshot.device.app_attached,
            Some(false),
            "app=0 must be visible as standalone"
        );
    }

    /// Changes timing and name, drops the USB link, reconnects, checks that the
    /// pad kept both, then puts the originals back.
    #[test]
    #[ignore = "changes then restores timing and name on a real pad"]
    fn hardware_timing_and_name_survive_a_reconnect() {
        let mut options = CoreOptions::at(dir("persist"));
        options.hardware = true;
        let core = Core::start(options);
        let wait = |what: &str, mut ok: Box<dyn FnMut(&Snapshot) -> bool>| {
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end {
                if ok(&core.snapshot()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("timed out: {what}: {:?}", core.snapshot().device);
        };
        wait(
            "identity",
            Box::new(|s| s.device.timing.is_some() && s.device.name.is_some()),
        );
        let original = core.snapshot().device.clone();
        let name = original.name.clone().unwrap();
        let timing = original.timing.unwrap();
        println!("original: {name} {timing:?}");

        core.send(Command::SetTiming {
            field: TimingField::DebounceMs,
            value: timing[0] + 1,
        });
        core.send(Command::RenameDevice {
            name: format!("{name}-t"),
        });
        wait(
            "pad confirmed",
            Box::new({
                let want = timing[0] + 1;
                let renamed = format!("{name}-t");
                move |s| {
                    s.device.timing.is_some_and(|t| t[0] == want)
                        && s.device.name.as_deref() == Some(renamed.as_str())
                }
            }),
        );

        // "Replug": close the port, forget the identity, open it again.
        core.send(Command::ReleaseUsb);
        wait(
            "released",
            Box::new(|s| !s.serial.connected && s.device.name.is_none()),
        );
        std::thread::sleep(Duration::from_millis(500));
        core.send(Command::ReconnectUsb);
        wait(
            "kept after reconnect",
            Box::new({
                let want = timing[0] + 1;
                let renamed = format!("{name}-t");
                move |s| {
                    s.device.timing.is_some_and(|t| t[0] == want)
                        && s.device.name.as_deref() == Some(renamed.as_str())
                }
            }),
        );
        println!("survived: {:?}", core.snapshot().device);

        // Restore.
        core.send(Command::SetTiming {
            field: TimingField::DebounceMs,
            value: timing[0],
        });
        core.send(Command::RenameDevice { name: name.clone() });
        wait(
            "restored",
            Box::new({
                let name = name.clone();
                move |s| {
                    s.device.timing == Some(timing)
                        && s.device.name.as_deref() == Some(name.as_str())
                }
            }),
        );
        println!("restored: {:?}", core.snapshot().device);
    }

    /// Press a button about every 3 s for ~45 s. The policy changes every 15 s
    /// (auto, wired, bluetooth) and the report says which link delivered what.
    #[test]
    #[ignore = "needs a pad on USB + BLE and a human pressing buttons"]
    fn hardware_input_policy_phases() {
        let mut options = CoreOptions::at(dir("policy"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let end = Instant::now() + Duration::from_secs(40);
        while Instant::now() < end
            && !(core.snapshot().serial.connected && core.snapshot().ble.connected)
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        let snap = core.snapshot();
        println!(
            "links up: usb={} ble={}",
            snap.serial.connected, snap.ble.connected
        );
        assert!(
            snap.serial.connected && snap.ble.connected,
            "need both links"
        );
        println!("PRESS NOW");

        for policy in [
            InputLinkPolicy::Auto,
            InputLinkPolicy::Wired,
            InputLinkPolicy::Bluetooth,
        ] {
            core.send(Command::SetInputLink { policy });
            let (mut ran, mut ignored) = (Vec::new(), Vec::new());
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end {
                if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
                    match event {
                        Event::ButtonPressed { link, .. } => ran.push(link.label()),
                        Event::Console { line, .. } if line.starts_with("[IGNORED]") => {
                            ignored.push(line);
                        }
                        _ => {}
                    }
                }
            }
            println!("{policy:?}: ran {ran:?}, ignored {}", ignored.len());
            for line in ignored.iter().take(3) {
                println!("    {line}");
            }
        }
    }

    /// Unplug the USB cable within 60 s, then plug it back within 60 s.
    #[test]
    #[ignore = "needs a human to unplug and replug the cable"]
    fn hardware_unplug_and_replug() {
        let mut options = CoreOptions::at(dir("unplug"));
        options.hardware = true;
        let core = Core::start(options);
        let wait = |want: bool, secs: u64| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                if core.snapshot().serial.connected == want {
                    return Some(Instant::now());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            None
        };
        wait(true, 20).expect("pad not on USB");
        println!("UNPLUG THE CABLE NOW");
        let gone = wait(false, 60).expect("unplug was never noticed");
        let snap = core.snapshot();
        println!(
            "unplugged: serial={:?} wired_up={} device={:?}",
            snap.serial, snap.links.wired_connected, snap.device.name
        );
        println!("PLUG THE CABLE BACK NOW");
        let back = wait(true, 60).expect("replug was never noticed");
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end && core.snapshot().device.protocol_version.is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let snap = core.snapshot();
        println!(
            "replugged after {:.1}s: {:?} {:?}",
            back.duration_since(gone).as_secs_f32(),
            snap.serial,
            snap.device
        );
        assert!(snap.device.protocol_version.is_some(), "not re-identified");
    }

    /// Drops the BLE link by hopping the pad to host 1 and back, then times the
    /// automatic reconnect and counts the `TIMING`/`INFO` writes.
    #[test]
    #[ignore = "briefly moves the pad to host slot 1 and back"]
    fn hardware_ble_reconnects_by_itself() {
        let mut options = CoreOptions::at(dir("reconnect"));
        options.hardware = true;
        let core = Core::start(options);
        let rx = core.subscribe();
        let wait = |want: bool, secs: u64| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                if core.snapshot().ble.connected == want {
                    return Some(Instant::now());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            None
        };
        wait(true, 40).expect("BLE never connected");
        core.send(Command::SwitchHost { slot: 0 });
        wait(false, 15).expect("BLE did not drop");
        let dropped = Instant::now();
        core.send(Command::SwitchHost { slot: 1 });
        let back = wait(true, 60).expect("BLE did not reconnect");
        println!(
            "reconnected {:.1}s after the drop",
            back.duration_since(dropped).as_secs_f32()
        );
        std::thread::sleep(Duration::from_millis(1500));
        let writes: Vec<String> = rx
            .try_iter()
            .filter_map(|u| match u {
                Update::Event(Event::Console { line, .. }) if line.starts_with("[TX-BLE]") => {
                    Some(line)
                }
                _ => None,
            })
            .collect();
        println!("BLE writes seen: {writes:?}");
        assert!(writes.iter().filter(|l| l.contains("TIMING")).count() >= 2);
        assert!(writes.iter().filter(|l| l.ends_with("INFO")).count() >= 2);
    }
}
