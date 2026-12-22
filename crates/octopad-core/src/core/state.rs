//! The worker-owned state and the rules that change it.

use super::handlers;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use crate::actions::runner::Job;
use crate::command::Command;
use crate::config::{Action, Config, normalize_value};
use crate::event::{Event, Level};
use crate::ha::http::UreqHttp;
use crate::ha::runtime::HaRuntime;
use crate::link::LinkManager;
use crate::protocol::ButtonEvent;
use crate::snapshot::{DeviceState, Snapshot, TransportState};
use crate::storage::{self, CorePaths};
use crate::transport::ble::BleHandle;
use crate::transport::manager::SerialManager;
use crate::update::runtime::{SilentInstaller, UpdateRuntime};

/// Gap between lines of an action-table sync (the pad's CDC buffer is small).
pub(super) const SYNC_GAP: Duration = Duration::from_millis(8);
/// How long `ACTSAVE` may wait for `ACTSAVED` before the sync is reported failed.
pub(super) const SAVE_TIMEOUT: Duration = Duration::from_secs(5);

/// A staged-table upload in progress (ACTCLR, ACT2 x96, ACTSAVE).
pub(super) struct ActionSync {
    pub(super) lines: VecDeque<String>,
    pub(super) total: usize,
    pub(super) next_due: Instant,
    pub(super) save_deadline: Option<Instant>,
}

pub(super) struct AppState {
    pub(super) paths: CorePaths,
    pub(super) app_version: String,
    pub(super) config: Config,
    pub(super) saved_config: Config,
    pub(super) mode_index: u8,
    pub(super) selected_button: u8,
    pub(super) dirty: bool,
    pub(super) undo: Vec<UndoStep>,
    /// What the newest undo step is about, while more of the same joins it.
    pub(super) undo_group: Option<String>,
    pub(super) active_preset: Option<String>,
    pub(super) user_presets: Vec<String>,
    pub(super) links: Arc<LinkManager>,
    pub(super) serial: TransportState,
    pub(super) ble: TransportState,
    pub(super) device: DeviceState,
    pub(super) pad_synced: Option<bool>,
    pub(super) ha_rt: HaRuntime,
    pub(super) update_rt: UpdateRuntime,
    pub(super) serial_io: Option<SerialManager>,
    pub(super) sync: Option<ActionSync>,
    pub(super) ble_io: Option<BleHandle>,
    pub(super) ble_initial: Arc<Mutex<Vec<String>>>,
    pub(super) theme: crate::snapshot::ThemePref,
    /// The layer tab follows the layer the pad is on.
    pub(super) follow_pad: bool,
    pub(super) pick_mode: bool,
    /// The pad can type text and shortcuts itself (`caps=padtype`).
    pub(super) padtype_offered: bool,
    /// The latest accepted press and how many there have been.
    pub(super) last_press: Option<crate::snapshot::PadPress>,
    /// When `INFO` was last asked for by the background poll.
    pub(super) last_info_poll: Option<Instant>,
    /// An `INFO` line before this is the answer to the poll: keep it out of
    /// the console.
    pub(super) silent_info_until: Option<Instant>,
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

/// How many edits can be taken back.
const UNDO_LIMIT: usize = 50;

/// The buttons as they were before an edit, and where the edit was made.
pub(super) struct UndoStep {
    modes: Vec<crate::config::Mode>,
    mode_index: u8,
    selected_button: u8,
}

/// Edits to the same thing in a row (typing) are one undo step. `None`: this
/// command always is a step of its own.
fn undo_group(command: &Command) -> Option<String> {
    match command {
        Command::SetLabel { .. } => Some("label".into()),
        Command::SetAction {
            trigger,
            index,
            action,
        } => Some(format!("{}:{index}:{}", trigger.as_str(), action.kind)),
        _ => None,
    }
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

        let ha_rt = HaRuntime::new(paths.clone(), Arc::new(UreqHttp), false);
        let update_rt = UpdateRuntime::new(
            paths.clone(),
            Arc::new(UreqHttp),
            Arc::new(SilentInstaller),
            app_version.clone(),
        );

        let theme = storage::load_theme(&paths);
        let follow_pad = storage::load_follow_pad(&paths);
        Self {
            paths,
            app_version,
            saved_config: config.clone(),
            config,
            mode_index,
            selected_button: 0,
            dirty: false,
            undo: Vec::new(),
            undo_group: None,
            active_preset,
            user_presets,
            links,
            serial: TransportState::default(),
            ble: TransportState::default(),
            device: DeviceState::default(),
            pad_synced: None,
            ha_rt,
            update_rt,
            serial_io: None,
            sync: None,
            ble_io: None,
            ble_initial: Arc::new(Mutex::new(Vec::new())),
            theme,
            follow_pad,
            pick_mode: false,
            padtype_offered: false,
            last_press: None,
            last_info_poll: None,
            silent_info_until: None,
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

    /// Finished Home Assistant calls; true in `changed` when a snapshot differs.
    /// The pad told us which layer it is on. Remember it, and move the layer
    /// tab along while the user wants that.
    pub(super) fn note_pad_mode(&mut self, mode: crate::config::ModeId) {
        self.device.pad_mode = Some(mode);
        self.follow_pad_mode();
    }

    /// Put the layer tab on the pad's layer when following.
    pub(super) fn follow_pad_mode(&mut self) {
        let Some(mode) = self.device.pad_mode.filter(|_| self.follow_pad) else {
            return;
        };
        let index = mode.index().min(self.config.modes.len().saturating_sub(1));
        self.mode_index = index as u8;
        self.config.active_mode_index = index as u8;
    }

    pub(super) fn poll_ha(&mut self, now: Instant) -> (Vec<Event>, bool) {
        let events = self.ha_rt.poll(now);
        (events, self.ha_rt.take_changed())
    }

    /// Update checks and installs; true in `changed` when the snapshot differs.
    pub(super) fn poll_updates(&mut self, now: Instant) -> (Vec<Event>, bool) {
        self.update_rt
            .set_pad_version(self.device.firmware_version.clone());
        let events = self.update_rt.poll(now);
        (events, self.update_rt.take_changed())
    }

    pub(super) fn refresh_flags(&self) {
        self.pad_connected.store(
            self.serial.connected || self.ble.connected,
            Ordering::Relaxed,
        );
    }

    /// The saved actions bound to a press, as one job; none when it is unbound.
    pub(super) fn job_for(&self, press: &ButtonEvent) -> Option<Job> {
        // B1 is the pad's own control: a click toggles the layer, nothing else
        // runs, whatever an older profile has stored for it.
        if press.index as usize == crate::config::RESERVED_BUTTON {
            return (press.trigger == crate::config::Trigger::Single).then(|| Job {
                label: "Button 1 / single".into(),
                actions: vec![Action::new("mode_toggle")],
            });
        }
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
        let lines = vec![
            crate::protocol::timing_command(&self.config),
            crate::protocol::link_command(self.links.policy()).into(),
            "INFO".into(),
        ];
        if let Ok(mut guard) = self.ble_initial.lock() {
            *guard = lines;
        }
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
            can_undo: !self.undo.is_empty(),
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
            ha: self.ha_rt.state().clone(),
            updates: self.update_rt.state(),
            theme: self.theme,
            follow_pad: self.follow_pad,
            pick_mode: self.pick_mode,
            last_press: self.last_press,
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
        self.forget_undo();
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

    /// The steps belong to the profile that was just replaced.
    pub(super) fn forget_undo(&mut self) {
        self.undo.clear();
        self.undo_group = None;
    }

    /// Take back the newest step. Only the buttons: timings are already on the
    /// pad, and links and host slots are not edits.
    pub(super) fn undo(&mut self) {
        let Some(step) = self.undo.pop() else {
            return;
        };
        self.config.modes = step.modes;
        self.mode_index = step.mode_index;
        self.config.active_mode_index = step.mode_index;
        self.selected_button = step.selected_button;
        self.undo_group = None;
    }

    pub(super) fn apply(&mut self, command: Command) -> Vec<Event> {
        if !command.edits_buttons() {
            // Selecting, saving and the rest end a run of typing.
            self.undo_group = None;
            return self.dispatch(command);
        }
        let group = undo_group(&command);
        let before = UndoStep {
            modes: self.config.modes.clone(),
            mode_index: self.mode_index,
            selected_button: self.selected_button,
        };
        let events = self.dispatch(command);
        if self.config.modes != before.modes {
            if group.is_none() || self.undo_group != group {
                self.undo.push(before);
                if self.undo.len() > UNDO_LIMIT {
                    self.undo.remove(0);
                }
            }
            self.undo_group = group;
        }
        events
    }

    fn dispatch(&mut self, command: Command) -> Vec<Event> {
        let events = match command {
            Command::SetMode { .. }
            | Command::SelectButton { .. }
            | Command::SetLabel { .. }
            | Command::SetAction { .. }
            | Command::AddAction { .. }
            | Command::RemoveAction { .. }
            | Command::MoveAction { .. }
            | Command::SwapButtons { .. }
            | Command::PasteButton { .. }
            | Command::ClearButton { .. }
            | Command::Undo
            | Command::TestAction { .. }
            | Command::SetTiming { .. }
            | Command::Save
            | Command::ResetToDefault
            | Command::ImportProfile { .. }
            | Command::ImportProfileFile { .. }
            | Command::ExportProfileFile { .. }
            | Command::ExportProfile
            | Command::SetInputLink { .. }
            | Command::SetTheme { .. }
            | Command::SetFollowPad { .. } => handlers::config::handle(self, command),
            Command::ApplyBuiltInPreset { .. }
            | Command::SavePreset { .. }
            | Command::ApplyUserPreset { .. }
            | Command::DeleteUserPreset { .. } => handlers::presets::handle(self, command),
            Command::SetPickMode { .. }
            | Command::SetLinkConnected { .. }
            | Command::SetHostSlot { .. }
            | Command::SwitchHost { .. }
            | Command::RenameDevice { .. }
            | Command::ReleaseUsb
            | Command::SelectUsbPort { .. }
            | Command::ReconnectUsb
            | Command::SyncFirmwareActions
            | Command::Quit => handlers::device::handle(self, command),
            Command::SendCommand { .. } => handlers::console::handle(self, command),
            Command::RefreshAudioOutputs | Command::RescanApps => {
                handlers::system::handle(self, command)
            }
            Command::SetHaCredentials { .. }
            | Command::TestHaConnection
            | Command::ReloadEntities { .. }
            | Command::CallHaService { .. } => handlers::home_assistant::handle(self, command),
            Command::CheckUpdates
            | Command::InstallAppUpdate
            | Command::InstallFirmware { .. }
            | Command::CancelUpdate => handlers::update::handle(self, command),
        };
        self.refresh_dirty();
        self.refresh_ble_initial();
        events
    }
}
