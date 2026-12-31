//! The full state a user interface renders.
//!
//! A snapshot is cheap to clone (it is handed out behind an `Arc`), immutable,
//! and serialisable, so the same shape can drive a Rust window, a JSON-RPC
//! bridge, or a test that asserts what the user would see.

use serde::{Deserialize, Serialize};

use crate::actions::{AudioOutput, MonitorInfo};
use crate::config::{Button, Config, ModeId, Trigger};
use crate::link::LinkStatus;

/// Which USB event triggers automatic monitor switching when the pad sits on
/// a USB switcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorAutoTrigger {
    /// Switch away when the pad leaves this computer (works on all monitors
    /// because the active video host sends DDC/CI).
    #[default]
    OnUsbDisconnect,
    /// Pull the monitor here when the pad arrives on this computer (requires
    /// a monitor that accepts DDC/CI on inactive inputs).
    OnUsbConnect,
}

/// Machine-local settings for switching a monitor automatically with a USB
/// switcher. Stored in `ui.json`, never in the shared `config.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorAutoSwitch {
    pub enabled: bool,
    #[serde(default)]
    pub trigger: MonitorAutoTrigger,
    #[serde(default)]
    pub monitor_id: Option<String>,
    #[serde(default)]
    pub target_input: Option<u8>,
    #[serde(default)]
    pub target_label: Option<String>,
}

/// Corner or edge where the on-screen HUD sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    #[default]
    BottomRight,
}

impl HudPosition {
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::TopCenter => "top_center",
            Self::TopRight => "top_right",
            Self::BottomLeft => "bottom_left",
            Self::BottomCenter => "bottom_center",
            Self::BottomRight => "bottom_right",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top Left",
            Self::TopCenter => "Top Center",
            Self::TopRight => "Top Right",
            Self::BottomLeft => "Bottom Left",
            Self::BottomCenter => "Bottom Center",
            Self::BottomRight => "Bottom Right",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_osd_duration_ms() -> u32 {
    1800
}

fn default_cheat_sheet_duration_ms() -> u32 {
    3000
}

/// Machine-local on-screen HUD preferences. Stored in `ui.json`, never in the
/// shared `config.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HudSettings {
    #[serde(default = "default_true")]
    pub osd_enabled: bool,
    #[serde(default = "default_true")]
    pub cheat_sheet_on_layer_switch: bool,
    #[serde(default)]
    pub position: HudPosition,
    #[serde(default = "default_osd_duration_ms")]
    pub osd_duration_ms: u32,
    #[serde(default = "default_cheat_sheet_duration_ms")]
    pub cheat_sheet_duration_ms: u32,
}

impl Default for HudSettings {
    fn default() -> Self {
        Self {
            osd_enabled: true,
            cheat_sheet_on_layer_switch: true,
            position: HudPosition::BottomRight,
            osd_duration_ms: default_osd_duration_ms(),
            cheat_sheet_duration_ms: default_cheat_sheet_duration_ms(),
        }
    }
}

impl HudSettings {
    /// Clamp durations to safe bounds.
    pub fn normalized(mut self) -> Self {
        self.osd_duration_ms = self.osd_duration_ms.clamp(500, 10_000);
        self.cheat_sheet_duration_ms = self.cheat_sheet_duration_ms.clamp(1000, 15_000);
        self
    }
}

/// How the window picks light or dark. A preference only: the colours belong
/// to the window, the core just remembers the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    Dark,
    Light,
    /// Follow the operating system.
    #[default]
    System,
}

impl ThemePref {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::System,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportState {
    pub connected: bool,
    /// Port name, BLE device name or the reason it is not connected.
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceState {
    pub name: Option<String>,
    pub firmware_version: Option<String>,
    /// Host the pad reports it is on (1-based), when known.
    pub active_host: Option<u8>,
    /// Protocol revision from `INFO` (`proto=`).
    pub protocol_version: Option<u8>,
    /// True while the pad hears the application on some link (`app=1`);
    /// false means it is running its own action table.
    pub app_attached: Option<bool>,
    /// `[debounce, click, hold]` in ms, as the pad confirmed them (`TIMING:OK`).
    pub timing: Option<[u32; 3]>,
    /// The layer the pad is on, learned from `INFO`, `MODE:` lines and the
    /// prefix of every press. `None` until the pad has said.
    pub pad_mode: Option<ModeId>,
    /// True while BLE pairing mode is open on the pad (`pair=1` / `PAIR:ON`).
    #[serde(default)]
    pub pairing: Option<bool>,
}

/// The latest physical press that passed link arbitration. `seq` grows by one
/// per press, so a window can tell two presses of the same key apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadPress {
    pub seq: u64,
    pub mode: ModeId,
    /// Zero-based button index.
    pub index: u8,
    pub trigger: Trigger,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HaState {
    pub configured: bool,
    pub connected: bool,
    /// True from saving credentials (or startup) until the first answer.
    pub checking: bool,
    pub message: String,
    /// The saved URL; the token is never part of a snapshot.
    pub url: Option<String>,
    /// "live", "cache" or "empty".
    pub entity_source: String,
    pub entity_count: u32,
    /// Controllable entities, sorted by domain then friendly name.
    pub entities: Vec<HaEntity>,
    /// Where the token is stored: "keyring", "file", or "" when not configured.
    pub token_storage: String,
}

impl HaState {
    pub fn entity(&self, id: &str) -> Option<&HaEntity> {
        self.entities.iter().find(|entity| entity.entity_id == id)
    }
}

/// One Home Assistant entity the action editor can offer. Field names are the
/// ones `ha_entities_cache.json` uses, so both apps share the cache file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HaEntity {
    pub entity_id: String,
    pub domain: String,
    pub friendly_name: String,
    pub state: Option<String>,
    pub icon: Option<String>,
    pub services: Vec<String>,
    pub default_service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    /// "idle", "dev", "checking", "available", "downloading", "installing", "done", "error".
    pub phase: String,
    pub message: String,
    pub progress: f32,
    pub app_version: Option<String>,
    pub firmware_version: Option<String>,
    pub notes_url: Option<String>,
}

impl UpdateState {
    /// The sentence that tells the user an update waits, or `None` when none does.
    pub fn headline(&self) -> Option<String> {
        if self.phase != "available" {
            return None;
        }
        let what = match (&self.app_version, &self.firmware_version) {
            (Some(app), Some(fw)) => format!("app {app} and pad firmware {fw}"),
            (Some(app), None) => format!("app {app}"),
            (None, Some(fw)) => format!("pad firmware {fw}"),
            (None, None) => "an update".into(),
        };
        Some(format!(
            "Update available: {what}. Open Settings, Updates to install."
        ))
    }

    /// How many things can be updated (the app, the pad firmware).
    pub fn pending_count(&self) -> usize {
        if self.phase != "available" {
            return 0;
        }
        usize::from(self.app_version.is_some()) + usize::from(self.firmware_version.is_some())
    }
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            message: String::new(),
            progress: 0.0,
            app_version: None,
            firmware_version: None,
            notes_url: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEntry {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Increases every time anything below changes.
    pub version: u64,
    pub app_version: String,
    pub config: Config,
    /// 0 = Desktop, 1 = Home Assistant.
    pub mode_index: u8,
    pub selected_button: u8,
    /// The button being edited (copy of `config` at that position).
    pub active_button: Button,
    pub dirty: bool,
    /// There is a change to the buttons that [`crate::Command::Undo`] takes back.
    pub can_undo: bool,
    pub active_preset: Option<String>,
    /// The buttons differ from the stored active preset.
    pub preset_modified: bool,
    pub user_presets: Vec<String>,
    pub links: LinkStatus,
    pub serial: TransportState,
    /// Pad-capable USB ports seen right now, for the console's port picker.
    pub usb_ports: Vec<String>,
    /// The port the user pinned, or `None` for "any".
    pub usb_selected: Option<String>,
    /// The user freed the USB port (for flashing); scanning is off.
    pub usb_released: bool,
    pub ble: TransportState,
    pub device: DeviceState,
    /// `Some(true)` once the action table is on the pad.
    pub pad_synced: Option<bool>,
    pub apps: Vec<AppEntry>,
    /// Active output devices, for the `audio_output` action's chooser.
    pub audio_outputs: Vec<AudioOutput>,
    /// DDC/CI-capable monitors detected on this machine.
    pub monitors: Vec<MonitorInfo>,
    /// True while a background monitor scan is running.
    pub monitors_loading: bool,
    /// Machine-local auto-switch settings for USB switcher workflows.
    pub monitor_auto_switch: MonitorAutoSwitch,
    pub ha: HaState,
    pub updates: UpdateState,
    pub theme: ThemePref,
    /// The editor's layer tab follows the layer the pad is on.
    pub follow_pad: bool,
    /// Whether the user dismissed the first-run welcome card.
    #[serde(default)]
    pub welcome_dismissed: bool,
    /// Presses select keys instead of running them.
    pub pick_mode: bool,
    /// Machine-local on-screen HUD settings (stored in `ui.json`).
    pub hud: HudSettings,
    /// The latest physical press, for the window to flash a key.
    pub last_press: Option<PadPress>,
}

impl Default for Snapshot {
    fn default() -> Self {
        let config = Config::default();
        let active_button = config.button(0, 0).cloned().unwrap_or_default();
        Self {
            version: 0,
            app_version: String::new(),
            config,
            mode_index: 0,
            selected_button: 0,
            active_button,
            dirty: false,
            can_undo: false,
            active_preset: None,
            preset_modified: false,
            user_presets: Vec::new(),
            links: LinkStatus::default(),
            serial: TransportState::default(),
            usb_ports: Vec::new(),
            usb_selected: None,
            usb_released: false,
            ble: TransportState::default(),
            device: DeviceState::default(),
            pad_synced: None,
            apps: Vec::new(),
            audio_outputs: Vec::new(),
            monitors: Vec::new(),
            monitors_loading: false,
            monitor_auto_switch: MonitorAutoSwitch::default(),
            ha: HaState::default(),
            updates: UpdateState::default(),
            theme: ThemePref::default(),
            follow_pad: true,
            welcome_dismissed: false,
            pick_mode: false,
            hud: HudSettings::default(),
            last_press: None,
        }
    }
}

#[cfg(test)]
mod update_headline_tests {
    use super::*;

    #[test]
    fn the_headline_names_what_can_be_updated() {
        let mut state = UpdateState::default();
        assert_eq!(state.headline(), None);
        assert_eq!(state.pending_count(), 0);
        state.phase = "available".into();
        state.firmware_version = Some("2.10.0".into());
        assert_eq!(
            state.headline().as_deref(),
            Some("Update available: pad firmware 2.10.0. Open Settings, Updates to install.")
        );
        state.app_version = Some("0.2.0".into());
        assert!(
            state
                .headline()
                .unwrap()
                .contains("app 0.2.0 and pad firmware 2.10.0")
        );
        assert_eq!(state.pending_count(), 2);
        state.phase = "downloading".into();
        assert_eq!(
            state.headline(),
            None,
            "only while it waits to be installed"
        );
    }
}
