//! The worker-owned state and the rules that change it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use super::info_console;
use crate::actions::runner::Job;
use crate::command::{Command, TimingField};
use crate::config::{self, Action, Config, TriggerSlot, normalize_value};
use crate::event::{Direction, Event, Level};
use crate::link::LinkManager;
use crate::protocol::{ButtonEvent, TransportLink};
use crate::snapshot::{DeviceState, HaState, Snapshot, TransportState, UpdateState};
use crate::storage::{self, CorePaths};
use crate::transport::ble::{BleEvent, BleHandle};
use crate::transport::manager::{SerialEvent, SerialManager};

/// Gap between lines of an action-table sync (the pad's CDC buffer is small).
pub(super) const SYNC_GAP: Duration = Duration::from_millis(8);
/// How long `ACTSAVE` may wait for `ACTSAVED` before the sync is reported failed.
pub(super) const SAVE_TIMEOUT: Duration = Duration::from_secs(5);

/// A staged-table upload in progress (ACTCLR, ACT2 x96, ACTSAVE).
pub(super) struct ActionSync {
    lines: VecDeque<String>,
    total: usize,
    next_due: Instant,
    save_deadline: Option<Instant>,
}

pub(super) struct AppState {
    pub(super) paths: CorePaths,
    pub(super) app_version: String,
    pub(super) config: Config,
    pub(super) saved_config: Config,
    pub(super) mode_index: u8,
    pub(super) selected_button: u8,
    pub(super) dirty: bool,
    pub(super) active_preset: Option<String>,
    pub(super) user_presets: Vec<String>,
    pub(super) links: Arc<LinkManager>,
    pub(super) serial: TransportState,
    pub(super) ble: TransportState,
    pub(super) device: DeviceState,
    pub(super) pad_synced: Option<bool>,
    pub(super) ha: HaState,
    pub(super) updates: UpdateState,
    pub(super) serial_io: Option<SerialManager>,
    pub(super) sync: Option<ActionSync>,
    pub(super) ble_io: Option<BleHandle>,
    pub(super) ble_initial: Arc<Mutex<Vec<String>>>,
    /// Where a press's action list goes; the runner thread executes it.
    pub(super) jobs: Option<Sender<Job>>,
    /// Jobs decided during this step; sent only after the step's events are
    /// broadcast, so `[PRESS]` always reads before its `[ACTION]` lines.
    pub(super) pending_jobs: Vec<Job>,
    pub(super) audio_outputs: Vec<crate::actions::AudioOutput>,
    pub(super) apps: Vec<crate::snapshot::AppEntry>,
    /// Where the application list comes from; the Start Menu when hardware is on.
    pub(super) apps_source: Box<dyn Fn() -> Vec<crate::snapshot::AppEntry> + Send>,
    /// Where the device list comes from; the operating system when hardware is on.
    pub(super) outputs_source: Box<dyn Fn() -> Vec<crate::actions::AudioOutput> + Send>,
    /// True while any link to the pad is up; read by the action runner.
    pub(super) pad_connected: Arc<AtomicBool>,
    /// The stored profile of the active user preset, read once, so "modified"
    /// does not touch the disk on every snapshot.
    pub(super) preset_cache: std::cell::RefCell<Option<(String, serde_json::Value)>>,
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
    pub(super) fn preset_modified(&self) -> bool {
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

    pub(super) fn new(paths: CorePaths, config: Config, app_version: String) -> Self {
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
    pub(super) fn flush_jobs(&mut self) -> Vec<Event> {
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

    pub(super) fn refresh_flags(&self) {
        self.pad_connected.store(
            self.serial.connected || self.ble.connected,
            Ordering::Relaxed,
        );
    }

    /// The saved actions bound to a press, as one job; none when it is unbound.
    pub(super) fn job_for(&self, press: &ButtonEvent) -> Option<Job> {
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
    pub(super) fn refresh_ble_initial(&self) {
        let lines = vec![crate::protocol::timing_command(&self.config), "INFO".into()];
        if let Ok(mut guard) = self.ble_initial.lock() {
            *guard = lines;
        }
    }

    pub(super) fn poll_ble(&mut self) -> Vec<Event> {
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
    pub(super) fn on_line(&mut self, link: TransportLink, line: String) -> Vec<Event> {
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
    pub(super) fn send_line(&mut self, line: &str) -> Result<Event, String> {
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

    pub(super) fn write_usb(&mut self, line: &str) -> bool {
        self.serial.connected
            && self
                .serial_io
                .as_mut()
                .is_some_and(|m| m.write_line(line).is_ok())
    }

    pub(super) fn fail_sync(&mut self, reason: String) -> Event {
        self.sync = None;
        self.pad_synced = Some(false);
        Event::failed(format!("Action sync stopped: {reason}"))
    }

    pub(super) fn start_sync(&mut self, now: Instant) -> Vec<Event> {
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
    pub(super) fn tick_sync(&mut self, now: Instant, events: &mut Vec<Event>) {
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

    pub(super) fn send_events(&mut self, line: &str) -> Vec<Event> {
        match self.send_line(line) {
            Ok(event) => vec![event],
            Err(message) => vec![Event::failed(message)],
        }
    }

    /// Decide whether a press runs: right link, not a duplicate of the same
    /// press from the other link within the dedupe window.
    pub(super) fn on_press(&mut self, link: TransportLink, press: ButtonEvent) -> Vec<Event> {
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

    pub(super) fn forget_device_if_unplugged(&mut self) {
        if !self.serial.connected && !self.ble.connected {
            self.device = DeviceState::default();
        }
    }

    pub(super) fn poll_serial(&mut self, now: Instant) -> Vec<Event> {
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

    pub(super) fn snapshot(&self) -> Snapshot {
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

    pub(super) fn button_mut(&mut self) -> Option<&mut crate::config::Button> {
        self.config
            .button_mut(self.mode_index as usize, self.selected_button as usize)
    }

    pub(super) fn refresh_dirty(&mut self) {
        self.dirty = !self.config.signature_eq(&self.saved_config);
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved_config = self.config.clone();
        self.refresh_dirty();
    }

    /// Replace the whole profile (import, preset, reset), keeping the
    /// machine-local host slot.
    pub(super) fn replace_config(&mut self, mut config: Config, source: &str) {
        config.host_slot = self.config.host_slot;
        self.config = config;
        self.refresh_dirty();
        let _ = source;
    }

    /// Validate `text` as a profile and apply it only when it is one; the
    /// returned event names `label` (the file) either way.
    pub(super) fn import_text(&mut self, text: &str, label: &str) -> Event {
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

    pub(super) fn apply(&mut self, command: Command) -> Vec<Event> {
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
