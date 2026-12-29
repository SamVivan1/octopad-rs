//! Everything a user interface may ask the core to do.
//!
//! The enum is the whole contract: a UI never touches the configuration, the
//! transports or the filesystem directly. Adding a framework (or another
//! language over FFI) means translating these commands and rendering
//! [`crate::Snapshot`], nothing else.

use serde::{Deserialize, Serialize};

use crate::config::{Action, Button, InputLinkPolicy, Trigger};
use crate::protocol::TransportLink;

/// How a firmware image reaches the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FirmwareTransport {
    Ble,
    Usb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimingField {
    DebounceMs,
    ClickTimeoutMs,
    HoldTimeoutMs,
}

impl TimingField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DebounceMs => "debounceMs",
            Self::ClickTimeoutMs => "clickTimeoutMs",
            Self::HoldTimeoutMs => "holdTimeoutMs",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
pub enum Command {
    // ---- editing ---------------------------------------------------------
    SetMode {
        index: u8,
    },
    SelectButton {
        index: u8,
    },
    SetLabel {
        text: String,
    },
    SetAction {
        trigger: Trigger,
        index: usize,
        action: Action,
    },
    AddAction {
        trigger: Trigger,
        #[serde(default)]
        action: Option<Action>,
    },
    RemoveAction {
        trigger: Trigger,
        index: usize,
    },
    MoveAction {
        trigger: Trigger,
        index: usize,
        delta: i32,
    },
    /// Exchange what two keys of the shown layer do.
    SwapButtons {
        a: u8,
        b: u8,
    },
    /// Give a key of the shown layer the name and actions of `button`.
    PasteButton {
        index: u8,
        button: Box<Button>,
    },
    /// Empty a key of the shown layer.
    ClearButton {
        index: u8,
    },
    /// Take back the last change to the buttons.
    Undo,
    /// Run one action of the selected button now, saved or not.
    TestAction {
        trigger: Trigger,
        index: usize,
    },
    SetTiming {
        field: TimingField,
        value: u32,
    },
    Save,
    ResetToDefault,

    // ---- presets and profiles -------------------------------------------
    ApplyBuiltInPreset {
        id: String,
    },
    SavePreset {
        name: String,
        #[serde(default)]
        overwrite: bool,
    },
    ApplyUserPreset {
        name: String,
    },
    DeleteUserPreset {
        name: String,
    },
    ImportProfile {
        /// Raw JSON text as picked by the user.
        text: String,
    },
    /// Read, validate and apply a profile file chosen in the window's open
    /// dialog. The core does the reading so the window never touches files.
    ImportProfileFile {
        path: std::path::PathBuf,
    },
    ExportProfile,
    /// Write the current profile to a file chosen in the window's save dialog.
    ExportProfileFile {
        path: std::path::PathBuf,
    },

    // ---- links and device ------------------------------------------------
    SetInputLink {
        policy: InputLinkPolicy,
    },
    /// Remember whether the window is dark, light or follows the system.
    SetTheme {
        theme: crate::snapshot::ThemePref,
    },
    /// Make the editor's layer tab follow the layer the pad is on.
    SetFollowPad {
        follow: bool,
    },
    /// Remember whether the first-run welcome card was dismissed in `ui.json`.
    SetWelcomeDismissed {
        dismissed: bool,
    },
    /// While on, a press on the pad selects its key and runs nothing. The
    /// window turns it off when it loses sight of the user.
    SetPickMode {
        on: bool,
    },
    SetLinkConnected {
        link: TransportLink,
        connected: bool,
    },
    SetHostSlot {
        slot: u8,
    },
    SwitchHost {
        slot: u8,
    },
    SendCommand {
        /// The exact line to write, e.g. `WHO` or `TIMING:25,250,450`.
        line: String,
    },
    RenameDevice {
        name: String,
    },
    ReleaseUsb,
    ReconnectUsb,
    /// Pin scanning to one port, or `None` for any. The port is still asked
    /// `WHO` before it is used.
    SelectUsbPort {
        name: Option<String>,
    },
    SyncFirmwareActions,

    // ---- Home Assistant --------------------------------------------------
    SetHaCredentials {
        url: String,
        token: String,
    },
    TestHaConnection,
    ReloadEntities {
        force: bool,
    },
    CallHaService {
        action: Action,
    },

    // ---- applications ----------------------------------------------------
    RescanApps,
    /// Re-read the sound devices for the `audio_output` chooser.
    RefreshAudioOutputs,

    // ---- monitors --------------------------------------------------------
    /// Scan DDC/CI-capable monitors in the background.
    RefreshMonitors,
    /// Switch a monitor input immediately from Settings.
    TestMonitorInput {
        monitor_id: Option<String>,
        code: u8,
        #[serde(default)]
        label: Option<String>,
    },
    /// Save machine-local auto-switch settings in `ui.json`.
    SetMonitorAutoSwitch {
        config: crate::snapshot::MonitorAutoSwitch,
    },

    // ---- HUD -------------------------------------------------------------
    /// Save machine-local on-screen HUD settings in `ui.json`.
    SetHudSettings {
        settings: crate::snapshot::HudSettings,
    },

    // ---- updates ---------------------------------------------------------
    CheckUpdates,
    InstallAppUpdate,
    /// Update the pad: over Bluetooth, or over USB (also the recovery path).
    InstallFirmware {
        transport: FirmwareTransport,
    },
    CancelUpdate,

    // ---- lifecycle -------------------------------------------------------
    Quit,
}

impl Command {
    /// Whether this changes the buttons as an edit that can be taken back.
    pub fn edits_buttons(&self) -> bool {
        matches!(
            self,
            Self::SetLabel { .. }
                | Self::SetAction { .. }
                | Self::AddAction { .. }
                | Self::RemoveAction { .. }
                | Self::MoveAction { .. }
                | Self::SwapButtons { .. }
                | Self::PasteButton { .. }
                | Self::ClearButton { .. }
        )
    }

    /// Whether this edits the key `index`; most edits are of the selected one.
    pub(crate) fn touches(&self, index: u8, selected: u8) -> bool {
        match self {
            Self::SwapButtons { a, b } => *a == index || *b == index,
            Self::PasteButton { index: at, .. } | Self::ClearButton { index: at } => *at == index,
            _ => self.edits_buttons() && selected == index,
        }
    }

    /// A stable name for logging, without the payload.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SetMode { .. } => "setMode",
            Self::SelectButton { .. } => "selectButton",
            Self::SetLabel { .. } => "setLabel",
            Self::SetAction { .. } => "setAction",
            Self::AddAction { .. } => "addAction",
            Self::RemoveAction { .. } => "removeAction",
            Self::MoveAction { .. } => "moveAction",
            Self::SwapButtons { .. } => "swapButtons",
            Self::PasteButton { .. } => "pasteButton",
            Self::ClearButton { .. } => "clearButton",
            Self::Undo => "undo",
            Self::TestAction { .. } => "testAction",
            Self::SetTiming { .. } => "setTiming",
            Self::Save => "save",
            Self::ResetToDefault => "resetToDefault",
            Self::ApplyBuiltInPreset { .. } => "applyBuiltInPreset",
            Self::SavePreset { .. } => "savePreset",
            Self::ApplyUserPreset { .. } => "applyUserPreset",
            Self::DeleteUserPreset { .. } => "deleteUserPreset",
            Self::ImportProfile { .. } => "importProfile",
            Self::ImportProfileFile { .. } => "importProfileFile",
            Self::ExportProfile => "exportProfile",
            Self::ExportProfileFile { .. } => "exportProfileFile",
            Self::SetInputLink { .. } => "setInputLink",
            Self::SetTheme { .. } => "setTheme",
            Self::SetFollowPad { .. } => "setFollowPad",
            Self::SetWelcomeDismissed { .. } => "setWelcomeDismissed",
            Self::SetPickMode { .. } => "setPickMode",
            Self::SetLinkConnected { .. } => "setLinkConnected",
            Self::SetHostSlot { .. } => "setHostSlot",
            Self::SwitchHost { .. } => "switchHost",
            Self::SendCommand { .. } => "sendCommand",
            Self::RenameDevice { .. } => "renameDevice",
            Self::ReleaseUsb => "releaseUsb",
            Self::ReconnectUsb => "reconnectUsb",
            Self::SelectUsbPort { .. } => "selectUsbPort",
            Self::SyncFirmwareActions => "syncFirmwareActions",
            Self::SetHaCredentials { .. } => "setHaCredentials",
            Self::TestHaConnection => "testHaConnection",
            Self::ReloadEntities { .. } => "reloadEntities",
            Self::CallHaService { .. } => "callHaService",
            Self::RescanApps => "rescanApps",
            Self::RefreshAudioOutputs => "refreshAudioOutputs",
            Self::RefreshMonitors => "refreshMonitors",
            Self::TestMonitorInput { .. } => "testMonitorInput",
            Self::SetMonitorAutoSwitch { .. } => "setMonitorAutoSwitch",
            Self::SetHudSettings { .. } => "setHudSettings",
            Self::CheckUpdates => "checkUpdates",
            Self::InstallAppUpdate => "installAppUpdate",
            Self::InstallFirmware { .. } => "installFirmware",
            Self::CancelUpdate => "cancelUpdate",
            Self::Quit => "quit",
        }
    }
}
