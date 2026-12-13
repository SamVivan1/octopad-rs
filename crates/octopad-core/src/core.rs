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

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, unbounded};

use crate::command::{Command, TimingField};
use crate::config::{self, Action, Config, ModeId, Trigger, TriggerSlot, normalize_value};
use crate::error::CoreError;
use crate::event::{Direction, Event, Level};
use crate::link::LinkManager;
use crate::protocol::{ButtonEvent, TransportLink};
use crate::snapshot::{DeviceState, HaState, Snapshot, TransportState, UpdateState};
use crate::storage::{self, CorePaths};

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

type Subscribers = Arc<Mutex<Vec<Sender<Update>>>>;

#[derive(Clone, Debug, Default)]
pub struct CoreOptions {
    pub paths: Option<CorePaths>,
    pub app_version: Option<String>,
}

impl CoreOptions {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            paths: Some(CorePaths::at(dir)),
            app_version: None,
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
        let links = state.links.clone();
        let initial = Arc::new(state.snapshot());
        let snapshot = Arc::new(Mutex::new(initial.clone()));
        let subscribers: Subscribers = Arc::new(Mutex::new(Vec::new()));
        let (command_tx, command_rx) = unbounded();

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
                    let Ok(command) = command_rx.recv() else {
                        break;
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
}

impl AppState {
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
        }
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
            user_presets: self.user_presets.clone(),
            links: self.links.status(),
            serial: self.serial.clone(),
            ble: self.ble.clone(),
            device: self.device.clone(),
            pad_synced: self.pad_synced,
            apps: Vec::new(),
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
                match field {
                    TimingField::DebounceMs => self.config.debounce_ms = value,
                    TimingField::ClickTimeoutMs => self.config.click_timeout_ms = value,
                    TimingField::HoldTimeoutMs => self.config.hold_timeout_ms = value,
                }
                self.refresh_dirty();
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
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(value) => {
                        let normalized = normalize_value(value);
                        match Config::from_value(&normalized) {
                            Some(config) => {
                                self.replace_config(config, "import");
                                self.active_preset = None;
                                events.push(Event::toast(
                                    Level::Info,
                                    "Profile imported - save to keep it",
                                ));
                            }
                            None => {
                                events.push(Event::failed("That file is not an OctoPad profile"))
                            }
                        }
                    }
                    Err(error) => events.push(Event::failed(format!("Invalid JSON: {error}"))),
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
                if self.serial.connected || self.ble.connected {
                    events.push(Event::Unsupported {
                        command: format!("switchHost({slot}) - transport lands in M1"),
                    });
                } else {
                    events.push(Event::failed("No pad connected"));
                }
            }
            Command::SendCommand { line } => {
                if self.serial.connected || self.ble.connected {
                    events.push(Event::Unsupported {
                        command: format!("sendCommand({line}) - transport lands in M1"),
                    });
                } else {
                    events.push(Event::failed("No pad connected"));
                }
            }
            Command::RenameDevice { name } => {
                if crate::protocol::name_command(&name).is_none() {
                    events.push(Event::failed("A device name needs 1-24 characters"));
                } else if self.serial.connected || self.ble.connected {
                    events.push(Event::Unsupported {
                        command: "renameDevice - transport lands in M1".into(),
                    });
                } else {
                    events.push(Event::failed("No pad connected"));
                }
            }
            Command::ReleaseUsb => {
                self.serial = TransportState::default();
                self.links.set_connected(TransportLink::Wired, false);
                events.push(Event::toast(Level::Info, "USB port released"));
            }
            Command::ReconnectUsb => {
                events.push(Event::toast(Level::Info, "Looking for the pad over USB"));
            }
            Command::SyncFirmwareActions => {
                if self.serial.connected {
                    events.push(Event::Unsupported {
                        command: "syncFirmwareActions - transport lands in M1".into(),
                    });
                } else {
                    self.pad_synced = Some(false);
                    events.push(Event::failed("Connect the pad over USB to sync actions"));
                }
            }
            Command::SetHaCredentials { .. }
            | Command::TestHaConnection
            | Command::ReloadEntities { .. }
            | Command::CallHaService { .. } => events.push(Event::Unsupported {
                command: "home assistant - lands in M4".into(),
            }),
            Command::RescanApps => events.push(Event::Unsupported {
                command: "rescanApps - lands in M3".into(),
            }),
            Command::CheckUpdates
            | Command::InstallAppUpdate
            | Command::InstallFirmware
            | Command::CancelUpdate => events.push(Event::Unsupported {
                command: "updates - land in M5".into(),
            }),
            Command::Quit => events.push(Event::Quit),
        }
        self.refresh_dirty();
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
}
