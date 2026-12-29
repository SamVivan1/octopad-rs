//! Button configuration: schema, defaults, presets and normalisation.
//!
//! The on-disk shape is shared with the Python applications
//! (`%APPDATA%\OctoPad\config.json`, schema v3), so this module deliberately
//! mirrors their lenient loading rules: unknown fields are preserved, missing
//! fields fall back to the built-in defaults, and older profiles are migrated
//! in memory.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

/// Schema version of the stored configuration (independent of the app version).
pub const CURRENT_SCHEMA_VERSION: u32 = 3;

/// Physical pinout for buttons B1..B8 (same as `octopad.ino`).
pub const PINOUT: [u8; 8] = [20, 9, 2, 1, 21, 10, 3, 0];

pub const BUTTON_COUNT: usize = 8;

/// Button B1 controls the pad itself and is not user-programmable: the
/// firmware owns what it does, the app only reports it.
pub const RESERVED_BUTTON: usize = 0;

/// What B1 does, per trigger: `(trigger label, what happens)`.
pub const RESERVED_BUTTON_ACTIONS: [(&str, &str); 3] = [
    (
        "Single click",
        "Switch between the Desktop and Home Assistant layers",
    ),
    (
        "Double click",
        "Show the host: the LED blinks once for Host 1, twice for Host 2",
    ),
    ("Hold", "Switch to the next host"),
];
pub const MODE_COUNT: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InputLinkPolicy {
    #[default]
    Auto,
    Wired,
    Bluetooth,
}

impl InputLinkPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Wired => "wired",
            Self::Bluetooth => "bluetooth",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "wired" => Self::Wired,
            "bluetooth" => Self::Bluetooth,
            _ => Self::Auto,
        }
    }
}

impl std::fmt::Display for InputLinkPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Deserialize leniently: an unknown value means "auto", never an error.
impl<'de> Deserialize<'de> for InputLinkPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Single,
    Double,
    Hold,
}

impl Trigger {
    pub const ALL: [Trigger; 3] = [Trigger::Single, Trigger::Double, Trigger::Hold];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Double => "double",
            Self::Hold => "hold",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::Double => "Double",
            Self::Hold => "Hold",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Single => 0,
            Self::Double => 1,
            Self::Hold => 2,
        }
    }
}

/// The two keymap layers stored in the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModeId {
    Desktop,
    Ha,
}

impl ModeId {
    pub const ALL: [ModeId; 2] = [ModeId::Desktop, ModeId::Ha];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Ha => "ha",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::Ha => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Desktop Mode",
            Self::Ha => "Home Assistant Mode",
        }
    }
}

/// One action. `type` is kept as a string so a profile written by a newer
/// build survives a round trip unchanged; everything else is preserved verbatim
/// in `fields`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl Action {
    pub fn none() -> Self {
        Self {
            kind: "none".into(),
            fields: Map::new(),
        }
    }

    pub fn new(kind: &str) -> Self {
        Self {
            kind: kind.into(),
            fields: Map::new(),
        }
    }

    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.fields.insert(key.into(), value.into());
        self
    }

    pub fn is_none(&self) -> bool {
        self.kind.is_empty() || self.kind == "none"
    }

    pub fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }

    pub fn str_field(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn u64_field(&self, key: &str) -> Option<u64> {
        self.fields.get(key).and_then(Value::as_u64)
    }

    pub fn f64_field(&self, key: &str) -> Option<f64> {
        self.fields.get(key).and_then(Value::as_f64)
    }

    /// Array-of-strings field, e.g. a shortcut's `modifiers`.
    pub fn strings_field(&self, key: &str) -> Vec<String> {
        self.fields
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn array_field(&self, key: &str) -> Vec<Value> {
        self.fields
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// The types accepted by [`default_action`].
    pub const KINDS: [(&'static str, &'static str); 18] = [
        ("none", "None / Off"),
        ("shortcut", "Keyboard Shortcut"),
        ("text", "Text / Auto String"),
        ("clipboard_paste", "Paste Text (Clipboard)"),
        ("media", "Media Control"),
        ("audio_output", "Audio Output (Switch)"),
        ("monitor_input", "Monitor Input (DDC/CI)"),
        ("monitor_brightness", "Monitor Brightness / Contrast"),
        ("launch_app", "Launch Application"),
        ("open_url", "Open URL / Deep Link"),
        ("system_action", "System Action (Preset)"),
        ("bash_script", "Script / Command"),
        ("home_assistant", "Home Assistant (Native)"),
        ("ha_webhook", "HA Webhook"),
        ("http_request", "HTTP Request"),
        ("delay", "Delay / Wait"),
        ("mode_toggle", "Toggle Mode (Layer)"),
        ("host_switch", "Switch Host"),
    ];

    pub fn label_for_kind(kind: &str) -> &'static str {
        Self::KINDS
            .iter()
            .find(|(id, _)| *id == kind)
            .map(|(_, label)| *label)
            .unwrap_or("Unknown")
    }
}

/// A trigger slot holds either the legacy single action object or the list
/// written by the editor once it has been touched. Keeping both shapes means a
/// profile round-trips byte-for-byte until the user edits it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TriggerSlot {
    One(Box<Action>),
    Many(Vec<Action>),
}

impl Default for TriggerSlot {
    fn default() -> Self {
        Self::One(Box::new(Action::none()))
    }
}

impl TriggerSlot {
    pub fn actions(&self) -> Vec<Action> {
        match self {
            Self::One(action) => vec![(**action).clone()],
            Self::Many(actions) => actions.clone(),
        }
    }

    pub fn as_slice(&self) -> &[Action] {
        match self {
            Self::One(action) => std::slice::from_ref(action.as_ref()),
            Self::Many(actions) => actions,
        }
    }

    pub fn from_actions(actions: Vec<Action>) -> Self {
        Self::Many(actions)
    }

    pub fn first(&self) -> Option<&Action> {
        self.as_slice().first()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Button {
    #[serde(default)]
    pub index: u8,
    #[serde(default)]
    pub pin: u8,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub single: TriggerSlot,
    #[serde(default)]
    pub double: TriggerSlot,
    #[serde(default)]
    pub hold: TriggerSlot,
}

impl Button {
    pub fn slot(&self, trigger: Trigger) -> &TriggerSlot {
        match trigger {
            Trigger::Single => &self.single,
            Trigger::Double => &self.double,
            Trigger::Hold => &self.hold,
        }
    }

    pub fn slot_mut(&mut self, trigger: Trigger) -> &mut TriggerSlot {
        match trigger {
            Trigger::Single => &mut self.single,
            Trigger::Double => &mut self.double,
            Trigger::Hold => &mut self.hold,
        }
    }

    pub fn actions(&self, trigger: Trigger) -> Vec<Action> {
        self.slot(trigger).actions()
    }

    /// Take over what another key does and is called, not where it is wired.
    pub fn take_from(&mut self, other: &Button) {
        *self = Button {
            index: self.index,
            pin: self.pin,
            ..other.clone()
        };
    }

    /// True when no trigger is bound to a real action.
    pub fn is_empty(&self) -> bool {
        Trigger::ALL
            .iter()
            .all(|trigger| self.slot(*trigger).as_slice().iter().all(Action::is_none))
    }

    /// The first real action, in single / double / hold order.
    ///
    /// The key cards use it for their one-line summary: a button with several
    /// actions is described by the one a plain press runs.
    pub fn first_action(&self) -> Option<Action> {
        Trigger::ALL
            .iter()
            .flat_map(|trigger| self.actions(*trigger))
            .find(|action| !action.is_none())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "ledState", default)]
    pub led_state: bool,
    #[serde(default)]
    pub buttons: Vec<Button>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub schema_version: u32,
    pub device: String,
    pub input_link: InputLinkPolicy,
    pub host_slot: u8,
    pub debounce_ms: u32,
    pub click_timeout_ms: u32,
    pub hold_timeout_ms: u32,
    pub active_mode_index: u8,
    pub modes: Vec<Mode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_preset: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self::from_value(&default_value()).unwrap_or(Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            device: "OctoPad".into(),
            input_link: InputLinkPolicy::Auto,
            host_slot: 0,
            debounce_ms: 25,
            click_timeout_ms: 250,
            hold_timeout_ms: 450,
            active_mode_index: 0,
            modes: Vec::new(),
            active_preset: None,
        })
    }
}

impl Config {
    pub fn from_value(value: &Value) -> Option<Self> {
        serde_json::from_value(value.clone()).ok()
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn button(&self, mode: usize, index: usize) -> Option<&Button> {
        self.modes.get(mode)?.buttons.get(index)
    }

    pub fn button_mut(&mut self, mode: usize, index: usize) -> Option<&mut Button> {
        self.modes.get_mut(mode)?.buttons.get_mut(index)
    }

    pub fn mode(&self, mode: usize) -> Option<&Mode> {
        self.modes.get(mode)
    }

    /// Look a button up by the mode id the firmware reports.
    pub fn button_in_mode(&self, mode: ModeId, index: usize) -> Option<&Button> {
        self.modes
            .iter()
            .find(|candidate| candidate.id == mode.as_str())
            .or_else(|| self.modes.get(mode.index()))?
            .buttons
            .get(index)
    }

    pub fn timings(&self) -> (u32, u32, u32) {
        (
            self.debounce_ms,
            self.click_timeout_ms,
            self.hold_timeout_ms,
        )
    }

    /// Which keymap on the pad this machine owns (0 or 1).
    pub fn host_slot(&self) -> u8 {
        if self.host_slot > 0 { 1 } else { 0 }
    }

    /// Compare for "unsaved changes": the three machine-local fields do not
    /// count as edits, exactly like the Python state module.
    pub fn signature_eq(&self, other: &Self) -> bool {
        let mut left = self.clone();
        let mut right = other.clone();
        right.active_mode_index = left.active_mode_index;
        right.host_slot = left.host_slot;
        left.active_preset = None;
        right.active_preset = None;
        left.input_link = right.input_link;
        left == right
    }
}

/// Default action for a type, with nothing filled in: an action must not do
/// something the user never chose. See [`Action::is_ready`].
pub fn default_action(kind: &str) -> Action {
    match kind {
        "shortcut" => Action::new("shortcut")
            .with("modifiers", json!([]))
            .with("key", json!("")),
        "text" => Action::new("text").with("text", json!("")),
        "clipboard_paste" => Action::new("clipboard_paste")
            .with("text", json!(""))
            .with("restoreClipboard", json!(true))
            .with("pressEnter", json!(false))
            .with("pasteShortcut", json!("ctrl_v")),
        "media" => Action::new("media").with("mediaKey", json!("")),
        "audio_output" => Action::new("audio_output").with("sinks", json!([])),
        "monitor_input" => Action::new("monitor_input")
            .with("monitor", json!(""))
            .with("inputs", json!([])),
        "monitor_brightness" => Action::new("monitor_brightness")
            .with("monitor", json!(""))
            .with("feature", json!("brightness"))
            .with("mode", json!("")),
        "launch_app" => Action::new("launch_app")
            .with("desktopId", json!(""))
            .with("appName", json!(""))
            .with("focusIfRunning", json!(true)),
        "open_url" => Action::new("open_url").with("url", json!("")),
        "system_action" => Action::new("system_action")
            .with("presetId", json!(""))
            .with("presetName", json!("")),
        "bash_script" => Action::new("bash_script").with("script", json!("")),
        "home_assistant" => Action::new("home_assistant")
            .with("domain", json!(""))
            .with("service", json!(""))
            .with("entityId", json!(""))
            .with("friendlyName", json!("")),
        "ha_webhook" => Action::new("ha_webhook").with("url", json!("")),
        "http_request" => Action::new("http_request")
            .with("method", json!("POST"))
            .with("url", json!(""))
            .with("bodyFormat", json!("json"))
            .with("body", json!(""))
            .with("headers", json!([]))
            .with("timeoutSecs", json!(10)),
        "delay" => Action::new("delay").with("seconds", json!(0.5)),
        "mode_toggle" => Action::new("mode_toggle"),
        "host_switch" => Action::new("host_switch").with("host", json!("next")),
        _ => Action::none(),
    }
}

fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

impl Action {
    /// False while the action misses something it cannot run without.
    pub fn is_ready(&self) -> bool {
        let has = |key: &str| !self.str_field(key).trim().is_empty();
        match self.kind.as_str() {
            "shortcut" => has("key"),
            "text" => !self.str_field("text").is_empty(),
            "clipboard_paste" => !self.str_field("text").is_empty(),
            "media" => has("mediaKey"),
            "audio_output" => !self.array_field("sinks").is_empty(),
            "monitor_input" => !self.array_field("inputs").is_empty(),
            "monitor_brightness" => match self.str_field("mode") {
                "step" => self
                    .fields
                    .get("delta")
                    .and_then(|v| match v {
                        Value::Number(n) => n.as_i64(),
                        Value::String(s) => s.trim().trim_end_matches('%').trim().parse().ok(),
                        _ => None,
                    })
                    .is_some_and(|d| d != 0 && (-100..=100).contains(&d)),
                "set" => self
                    .fields
                    .get("value")
                    .and_then(|v| match v {
                        Value::Number(n) => n.as_i64(),
                        Value::String(s) => s.trim().trim_end_matches('%').trim().parse().ok(),
                        _ => None,
                    })
                    .is_some_and(|v| (0..=100).contains(&v)),
                "cycle" => {
                    crate::platform::monitor::parse_percent_presets(self.fields.get("presets"))
                        .len()
                        >= 2
                }
                _ => false,
            },
            "launch_app" => has("desktopId") || has("path"),
            "open_url" => has("url"),
            "system_action" => has("presetId"),
            "bash_script" => has("script"),
            "home_assistant" => {
                (has("entityId") || has("entity_id") || has("domain"))
                    && (has("service") || !self.fields.contains_key("service"))
            }
            "ha_webhook" => has("url"),
            "http_request" => has("url"),
            _ => true,
        }
    }

    /// A one-line description of what the action does, for key cards and rows.
    /// Typed text is never shown: it is often a password.
    pub fn summary(&self) -> String {
        match self.kind.as_str() {
            "none" | "" => "Nothing".into(),
            "launch_app" if !self.is_ready() => "Pick an app".into(),
            "home_assistant" if !self.is_ready() => "Pick an entity".into(),
            _ if !self.is_ready() => "Not set up yet".into(),
            "shortcut" => {
                let mut parts = self.strings_field("modifiers");
                parts.push(self.str_field("key").to_string());
                parts
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .map(|part| title_case(&part))
                    .collect::<Vec<_>>()
                    .join(" + ")
            }
            "text" => format!(
                "Types {} characters",
                self.str_field("text").chars().count()
            ),
            "clipboard_paste" => {
                let text = self.str_field("text");
                if text.contains('\n') {
                    let lines = text.lines().count().max(1);
                    format!("Pastes {lines} lines")
                } else {
                    format!("Pastes {} characters", text.chars().count())
                }
            }
            "media" => self.str_field("mediaKey").replace('_', " "),
            "audio_output" => format!("{} sinks", self.array_field("sinks").len()),
            "monitor_brightness" => {
                let feature =
                    crate::platform::monitor::MonitorFeature::parse(self.str_field("feature"));
                let suffix = if self.str_field("monitor").eq_ignore_ascii_case("all") {
                    " (All)"
                } else {
                    ""
                };
                match self.str_field("mode") {
                    "step" => {
                        let delta = self
                            .fields
                            .get("delta")
                            .and_then(|v| match v {
                                Value::Number(n) => n.as_i64(),
                                Value::String(s) => {
                                    s.trim().trim_end_matches('%').trim().parse().ok()
                                }
                                _ => None,
                            })
                            .unwrap_or(0);
                        let sign = if delta >= 0 { "+" } else { "" };
                        format!("{} {sign}{delta}%{suffix}", feature.label())
                    }
                    "set" => {
                        let value = self
                            .fields
                            .get("value")
                            .and_then(|v| match v {
                                Value::Number(n) => n.as_i64(),
                                Value::String(s) => {
                                    s.trim().trim_end_matches('%').trim().parse().ok()
                                }
                                _ => None,
                            })
                            .unwrap_or(0)
                            .clamp(0, 100);
                        format!("{} {value}%{suffix}", feature.label())
                    }
                    "cycle" => {
                        let presets = crate::platform::monitor::parse_percent_presets(
                            self.fields.get("presets"),
                        );
                        match presets.len() {
                            0 => "Not set up yet".into(),
                            1 => format!("{} {}%{suffix}", feature.label(), presets[0]),
                            2 => format!(
                                "{} {}% ↔ {}%{suffix}",
                                feature.label(),
                                presets[0],
                                presets[1]
                            ),
                            n => format!("{} {n} levels{suffix}", feature.label()),
                        }
                    }
                    _ => "Not set up yet".into(),
                }
            }
            "open_url" => crate::actions::url::summarize_url(self.str_field("url")),
            "http_request" => {
                let method = match self.str_field("method").trim() {
                    "" => "POST".to_string(),
                    m => m.to_ascii_uppercase(),
                };
                format!(
                    "{method} {}",
                    crate::actions::url::summarize_url(self.str_field("url"))
                )
            }
            "monitor_input" => {
                let labels: Vec<String> = self
                    .array_field("inputs")
                    .into_iter()
                    .filter_map(|item| {
                        let obj = item.as_object()?;
                        let code = crate::platform::monitor::parse_vcp_code(obj.get("code")?)?;
                        let label = obj
                            .get("label")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map_or_else(
                                || crate::platform::monitor::standard_input_label(code),
                                ToOwned::to_owned,
                            );
                        Some(label)
                    })
                    .collect();
                match labels.len() {
                    0 => "Not set up yet".into(),
                    1 => labels[0].clone(),
                    2 => format!("{} ↔ {}", labels[0], labels[1]),
                    n => format!("{n} inputs"),
                }
            }
            "launch_app" => match self.str_field("appName") {
                "" => match self.str_field("desktopId") {
                    "" => self.str_field("path").into(),
                    path => path.into(),
                },
                name => name.into(),
            },
            "system_action" => match self.str_field("presetName") {
                "" => self.str_field("presetId").into(),
                name => name.into(),
            },
            "bash_script" => self.str_field("script").chars().take(32).collect(),
            "home_assistant" => {
                match (self.str_field("friendlyName"), self.str_field("entityId")) {
                    ("", "") => {
                        format!("{}.{}", self.str_field("domain"), self.str_field("service"))
                    }
                    ("", entity) => entity.into(),
                    (name, _) => name.into(),
                }
            }
            "ha_webhook" => self.str_field("url").to_string(),
            "delay" => format!("{} s", self.f64_field("seconds").unwrap_or(0.0)),
            "mode_toggle" => "Switch Desktop / HA".into(),
            "host_switch" => format!("Host: {}", self.str_field("host")),
            other => Action::label_for_kind(other).to_string(),
        }
    }

    /// The name a key gets from this action while the user has not named it.
    pub fn auto_label(&self) -> Option<String> {
        let label = match self.kind.as_str() {
            "none" | "" => return None,
            "text" => "Type Text".to_string(),
            "clipboard_paste" => "Paste Text".to_string(),
            "mode_toggle" => "Toggle Mode".to_string(),
            "host_switch" => "Switch Host".to_string(),
            "delay" => "Delay".to_string(),
            "bash_script" => "Run Script".to_string(),
            "ha_webhook" => "HA Webhook".to_string(),
            "http_request" => {
                let method = match self.str_field("method").trim() {
                    "" => "POST".to_string(),
                    m => m.to_ascii_uppercase(),
                };
                format!("HTTP {method}")
            }
            "audio_output" => "Switch Audio".to_string(),
            "monitor_input" => "Switch Monitor".to_string(),
            "monitor_brightness" => {
                if self.is_ready() {
                    self.summary()
                } else {
                    "Monitor Brightness".to_string()
                }
            }
            "open_url" => {
                if self.is_ready() {
                    format!(
                        "Open {}",
                        crate::actions::url::summarize_url(self.str_field("url"))
                    )
                } else {
                    "Open URL".to_string()
                }
            }
            "launch_app" => match self.str_field("appName") {
                "" => "Launch App".to_string(),
                name => name.to_string(),
            },
            "system_action" => match self.str_field("presetName") {
                "" => Action::label_for_kind("system_action").to_string(),
                name => name.to_string(),
            },
            "home_assistant" => {
                match (self.str_field("friendlyName"), self.str_field("entityId")) {
                    ("", "") => "Home Assistant".to_string(),
                    ("", entity) => entity.to_string(),
                    (name, _) => name.to_string(),
                }
            }
            other if !self.is_ready() => Action::label_for_kind(other).to_string(),
            _ => self.summary(),
        };
        Some(label)
    }
}

impl Button {
    /// True while the label is still one the app chose: empty, a factory name,
    /// "Button N", or what the key's current action would be called.
    pub fn label_is_automatic(&self) -> bool {
        let label = self.label.trim();
        label.is_empty()
            || DEFAULT_LABELS.contains(&label)
            || ha_key_labels().iter().any(|name| name == label)
            || label == format!("Button {}", self.index + 1)
            || self
                .first_action()
                .and_then(|action| action.auto_label())
                .is_some_and(|auto| auto == label)
    }
}

pub const DEFAULT_LABELS: [&str; 8] = [
    "Mode / Passcode",
    "Terminal",
    "Screenshot",
    "Mute Mic",
    "Vol Up",
    "Vol Down",
    "Lock Screen",
    "Macro 7",
];

pub fn ha_key_labels() -> Vec<String> {
    (1..=7).map(|i| format!("HA Key {i}")).collect()
}

fn button_value(index: usize, label: &str, single: Value, double: Value, hold: Value) -> Value {
    json!({
        "index": index,
        "pin": PINOUT[index],
        "label": label,
        "single": single,
        "double": double,
        "hold": hold,
    })
}

fn preset_action(preset_id: &str, preset_name: &str) -> Value {
    json!({"type": "system_action", "presetId": preset_id, "presetName": preset_name})
}

/// Factory configuration. HA mode intentionally has no entities.
pub fn default_value() -> Value {
    let none = json!({"type": "none"});
    let desktop_buttons = vec![
        button_value(
            0,
            DEFAULT_LABELS[0],
            json!({"type": "mode_toggle"}),
            none.clone(),
            none.clone(),
        ),
        button_value(
            1,
            DEFAULT_LABELS[1],
            preset_action("open_terminal", "Open New Terminal"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            2,
            DEFAULT_LABELS[2],
            preset_action("screenshot_interactive", "Screenshot (Area)"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            3,
            DEFAULT_LABELS[3],
            preset_action("mic_toggle_mute", "Toggle Microphone Mute"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            4,
            DEFAULT_LABELS[4],
            preset_action("volume_up_5", "Volume Up (+5%)"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            5,
            DEFAULT_LABELS[5],
            preset_action("volume_down_5", "Volume Down (-5%)"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            6,
            DEFAULT_LABELS[6],
            preset_action("lock_screen", "Lock Windows Session"),
            none.clone(),
            none.clone(),
        ),
        button_value(
            7,
            DEFAULT_LABELS[7],
            json!({"type": "shortcut", "modifiers": ["ctrl", "alt", "shift"], "key": "8"}),
            json!({"type": "shortcut", "modifiers": ["ctrl", "alt", "shift"], "key": "U"}),
            json!({"type": "host_switch", "host": "next"}),
        ),
    ];

    let mut ha_buttons = vec![button_value(
        0,
        DEFAULT_LABELS[0],
        json!({"type": "mode_toggle"}),
        none.clone(),
        none.clone(),
    )];
    for (offset, label) in ha_key_labels().iter().enumerate() {
        ha_buttons.push(button_value(
            offset + 1,
            label,
            serde_json::to_value(default_action("home_assistant")).unwrap_or(Value::Null),
            none.clone(),
            none.clone(),
        ));
    }

    json!({
        "schemaVersion": CURRENT_SCHEMA_VERSION,
        "device": "OctoPad",
        "inputLink": "auto",
        "hostSlot": 0,
        "debounceMs": 25,
        "clickTimeoutMs": 250,
        "holdTimeoutMs": 450,
        "activeModeIndex": 0,
        "modes": [
            {"id": "desktop", "name": "Desktop Mode", "ledState": true, "buttons": desktop_buttons},
            {"id": "ha", "name": "Home Assistant Mode", "ledState": false, "buttons": ha_buttons},
        ],
    })
}

pub fn default_config() -> Config {
    Config::from_value(&default_value()).expect("the built-in configuration is valid")
}

/// Normalise one trigger slot from a stored button, falling back to the
/// template's slot when the value is unusable.
fn merge_slot(merged: &mut Map<String, Value>, base: &Value, trigger: &str, template: &Value) {
    match base.get(trigger) {
        Some(Value::Array(items)) => {
            let clean: Vec<Value> = items
                .iter()
                .filter(|item| item.is_object())
                .cloned()
                .collect();
            merged.insert(
                trigger.into(),
                if clean.is_empty() {
                    json!([{"type": "none"}])
                } else {
                    Value::Array(clean)
                },
            );
        }
        Some(action @ Value::Object(_)) => {
            let usable = action
                .get("type")
                .map(|kind| !kind.is_null())
                .unwrap_or(false);
            if usable {
                merged.insert(trigger.into(), action.clone());
            } else {
                merged.insert(
                    trigger.into(),
                    template
                        .get(trigger)
                        .cloned()
                        .unwrap_or(json!({"type": "none"})),
                );
            }
        }
        _ => {
            merged.insert(
                trigger.into(),
                template
                    .get(trigger)
                    .cloned()
                    .unwrap_or(json!({"type": "none"})),
            );
        }
    }
}

fn merge_button(base: &Value, template: &Value) -> Value {
    let mut merged = template.as_object().cloned().unwrap_or_default();
    if let Some(base) = base.as_object() {
        for key in ["index", "pin", "label"] {
            if let Some(value) = base.get(key) {
                merged.insert(key.into(), value.clone());
            }
        }
    }
    for trigger in ["single", "double", "hold"] {
        merge_slot(&mut merged, base, trigger, template);
    }
    Value::Object(merged)
}

/// Upgrade a stored profile to the current schema, in memory.
pub fn migrate(data: &mut Map<String, Value>) {
    let mut version = data
        .get("schemaVersion")
        .and_then(Value::as_i64)
        .unwrap_or(0);

    if version < 1 {
        // Schema 0 = pre-versioning profiles; loading fills in the defaults.
        version = 1;
    }
    if version < 2 {
        // Schema 2 dropped the product version from the profile.
        data.remove("version");
    }
    if version < 3 {
        // Schema 3: each machine owns one of the pad's two keymaps.
        data.entry("hostSlot").or_insert(json!(0));
    }

    data.insert("schemaVersion".into(), json!(CURRENT_SCHEMA_VERSION));
    let policy = data
        .get("inputLink")
        .and_then(Value::as_str)
        .map(InputLinkPolicy::parse)
        .unwrap_or_default();
    data.insert("inputLink".into(), json!(policy.as_str()));
    let slot = data.get("hostSlot").and_then(Value::as_i64).unwrap_or(0);
    data.insert("hostSlot".into(), json!(if slot > 0 { 1 } else { 0 }));
}

/// Merge stored JSON over the defaults, following the Python loader.
pub fn normalize_value(stored: Value) -> Value {
    let mut config = default_value();
    let Some(stored) = stored.as_object() else {
        return config;
    };

    for key in [
        "schemaVersion",
        "device",
        "inputLink",
        "hostSlot",
        "debounceMs",
        "clickTimeoutMs",
        "holdTimeoutMs",
        "activeModeIndex",
        "activePreset",
    ] {
        if let Some(value) = stored.get(key) {
            config[key] = value.clone();
        }
    }

    if let Some(stored_modes) = stored.get("modes").and_then(Value::as_array)
        && stored_modes.len() >= MODE_COUNT
    {
        let modes = config["modes"]
            .as_array_mut()
            .expect("defaults contain modes");
        for (slot_index, stored_mode) in stored_modes.iter().take(MODE_COUNT).enumerate() {
            let Some(stored_mode) = stored_mode.as_object() else {
                continue;
            };
            let mode = modes[slot_index]
                .as_object_mut()
                .expect("mode is an object");
            for key in ["id", "name", "ledState"] {
                if let Some(value) = stored_mode.get(key) {
                    mode.insert(key.into(), value.clone());
                }
            }
            if let Some(stored_buttons) = stored_mode.get("buttons").and_then(Value::as_array) {
                let templates = mode["buttons"].as_array().cloned().unwrap_or_default();
                let mut buttons = Vec::with_capacity(BUTTON_COUNT);
                for (index, template) in templates.iter().enumerate().take(BUTTON_COUNT) {
                    match stored_buttons.get(index) {
                        Some(raw) if raw.is_object() => buttons.push(merge_button(raw, template)),
                        _ => buttons.push(template.clone()),
                    }
                }
                mode.insert("buttons".into(), Value::Array(buttons));
            }
        }
    }

    for key in ["debounceMs", "clickTimeoutMs", "holdTimeoutMs"] {
        if let Some(number) = config[key].as_i64() {
            config[key] = json!(number.max(0));
        } else if let Some(number) = config[key]
            .as_str()
            .and_then(|text| text.trim().parse::<i64>().ok())
        {
            config[key] = json!(number.max(0));
        }
    }

    let modes_len = config["modes"].as_array().map(Vec::len).unwrap_or(0);
    let active_ok = config["activeModeIndex"]
        .as_i64()
        .map(|index| index >= 0 && (index as usize) < modes_len)
        .unwrap_or(false);
    if !active_ok {
        config["activeModeIndex"] = json!(0);
    }

    let mut config = config.as_object().cloned().unwrap_or_default();
    migrate(&mut config);
    Value::Object(config)
}

/// Built-in presets offered by the Profiles page.
/// System-action presets: (id, name, category). The ids are shared with the
/// Linux app so a profile stays portable.
pub const SYSTEM_ACTION_PRESETS: [(&str, &str, &str); 10] = [
    ("mic_toggle_mute", "Toggle Microphone Mute", "Audio"),
    ("volume_up_5", "Volume Up (+5%)", "Audio"),
    ("volume_down_5", "Volume Down (-5%)", "Audio"),
    ("volume_toggle_mute", "Toggle Speaker Mute", "Audio"),
    ("lock_screen", "Lock Windows Session", "System"),
    ("open_terminal", "Open New Terminal", "System"),
    ("screenshot_interactive", "Screenshot (Area)", "System"),
    ("media_play_pause", "Media Play / Pause", "Media"),
    ("media_next", "Media Next Track", "Media"),
    ("media_prev", "Media Previous Track", "Media"),
];

/// Media keys the `media` action accepts.
pub const MEDIA_KEYS: [(&str, &str); 6] = [
    ("PLAY_PAUSE", "Play / Pause"),
    ("NEXT_TRACK", "Next track"),
    ("PREV_TRACK", "Previous track"),
    ("VOL_UP", "Volume up"),
    ("VOL_DOWN", "Volume down"),
    ("MUTE", "Mute"),
];

pub const BUILT_IN_PRESETS: [(&str, &str, &str); 5] = [
    (
        "default",
        "Default (Desktop and Native HA)",
        "Factory default: system buttons + empty HA slots to fill in yourself.",
    ),
    (
        "productivity",
        "Windows Productivity",
        "Terminal, screenshot, lock screen, and the VS Code launcher.",
    ),
    (
        "media",
        "Media and Streaming",
        "Play/pause, volume, and mute for music control.",
    ),
    (
        "dual_monitor",
        "Dual-Monitor & KVM",
        "Brightness day/night toggle, contrast steps, monitor input switch, and audio switcher.",
    ),
    (
        "creator_automation",
        "Creator & Automation",
        "Focus apps, quick links, clipboard snippet paste, mute mic, media control, and HTTP webhook.",
    ),
];

/// A fresh configuration for a built-in preset id.
pub fn apply_builtin_preset(id: &str) -> Value {
    let mut config = default_value();
    let buttons = config["modes"][0]["buttons"]
        .as_array_mut()
        .expect("desktop buttons");
    match id {
        "productivity" => {
            buttons[1]["label"] = json!("Terminal");
            buttons[1]["single"] = preset_action("open_terminal", "Open New Terminal");
            buttons[2]["label"] = json!("Screenshot");
            buttons[2]["single"] = preset_action("screenshot_interactive", "Screenshot (Area)");
            buttons[3]["label"] = json!("Lock Screen");
            buttons[3]["single"] = preset_action("lock_screen", "Lock Windows Session");
            buttons[4]["label"] = json!("VS Code");
            buttons[4]["single"] = json!({"type": "launch_app", "desktopId": "", "appName": "Visual Studio Code", "focusIfRunning": true});
        }
        "media" => {
            buttons[1]["label"] = json!("Play / Pause");
            buttons[1]["single"] = json!({"type": "media", "mediaKey": "PLAY_PAUSE"});
            buttons[2]["label"] = json!("Vol Down");
            buttons[2]["single"] = preset_action("volume_down_5", "Volume Down (-5%)");
            buttons[3]["label"] = json!("Vol Up");
            buttons[3]["single"] = preset_action("volume_up_5", "Volume Up (+5%)");
            buttons[4]["label"] = json!("Mute");
            buttons[4]["single"] = preset_action("volume_toggle_mute", "Toggle Speaker Mute");
        }
        "dual_monitor" => {
            buttons[1]["label"] = json!("Day / Night");
            buttons[1]["single"] = json!({
                "type": "monitor_brightness",
                "monitor": "all",
                "feature": "brightness",
                "mode": "cycle",
                "presets": [20, 80]
            });
            buttons[2]["label"] = json!("Bright -10%");
            buttons[2]["single"] = json!({
                "type": "monitor_brightness",
                "monitor": "all",
                "feature": "brightness",
                "mode": "step",
                "delta": -10
            });
            buttons[3]["label"] = json!("Bright +10%");
            buttons[3]["single"] = json!({
                "type": "monitor_brightness",
                "monitor": "all",
                "feature": "brightness",
                "mode": "step",
                "delta": 10
            });
            buttons[4]["label"] = json!("Monitor Input");
            buttons[4]["single"] = json!({
                "type": "monitor_input",
                "monitor": "",
                "inputs": []
            });
            buttons[5]["label"] = json!("Switch Audio");
            buttons[5]["single"] = json!({"type": "audio_output", "sinks": []});
            buttons[6]["label"] = json!("Contrast +10%");
            buttons[6]["single"] = json!({
                "type": "monitor_brightness",
                "monitor": "",
                "feature": "contrast",
                "mode": "step",
                "delta": 10
            });
            buttons[7]["label"] = json!("Switch Host");
            buttons[7]["single"] = json!({"type": "host_switch", "host": "next"});
        }
        "creator_automation" => {
            buttons[1]["label"] = json!("Mute Mic");
            buttons[1]["single"] = preset_action("mic_toggle_mute", "Toggle Microphone Mute");
            buttons[2]["label"] = json!("Play / Pause");
            buttons[2]["single"] = json!({"type": "media", "mediaKey": "PLAY_PAUSE"});
            buttons[3]["label"] = json!("Obsidian");
            buttons[3]["single"] = json!({"type": "open_url", "url": "obsidian://open"});
            buttons[4]["label"] = json!("VS Code");
            buttons[4]["single"] = json!({
                "type": "launch_app",
                "desktopId": "",
                "appName": "Visual Studio Code",
                "focusIfRunning": true
            });
            buttons[5]["label"] = json!("Paste Snippet");
            buttons[5]["single"] = json!({
                "type": "clipboard_paste",
                "text": "",
                "restoreClipboard": true,
                "pressEnter": false,
                "pasteShortcut": "ctrl_v"
            });
            buttons[6]["label"] = json!("HTTP Trigger");
            buttons[6]["single"] = json!({
                "type": "http_request",
                "method": "POST",
                "url": "",
                "bodyFormat": "json",
                "body": "",
                "headers": [],
                "timeoutSecs": 10
            });
            buttons[7]["label"] = json!("Day / Night");
            buttons[7]["single"] = json!({
                "type": "monitor_brightness",
                "monitor": "all",
                "feature": "brightness",
                "mode": "cycle",
                "presets": [20, 80]
            });
        }
        _ => {}
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_python_app() {
        let config = default_config();
        assert_eq!(config.schema_version, 3);
        assert_eq!(config.device, "OctoPad");
        assert_eq!(config.input_link, InputLinkPolicy::Auto);
        assert_eq!(config.host_slot, 0);
        assert_eq!(config.timings(), (25, 250, 450));
        assert_eq!(config.modes.len(), 2);
        assert_eq!(config.modes[0].id, "desktop");
        assert!(config.modes[0].led_state);
        assert_eq!(config.modes[1].id, "ha");
        assert_eq!(config.modes[0].buttons.len(), 8);
        assert_eq!(config.modes[1].buttons.len(), 8);
        assert_eq!(config.modes[0].buttons[0].pin, 20);
        assert_eq!(config.modes[0].buttons[7].pin, 0);
        assert_eq!(config.modes[0].buttons[0].label, "Mode / Passcode");
        assert!(config.modes[0].buttons[0].single.as_slice()[0].is("mode_toggle"));
        // The HA layer has empty entity slots, not built-in ones.
        let ha = &config.modes[1].buttons[1].actions(Trigger::Single)[0];
        assert!(ha.is("home_assistant"));
        assert_eq!(ha.str_field("entityId"), "");
    }

    #[test]
    fn default_json_keeps_python_key_order() {
        let value = default_value();
        let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            vec![
                "schemaVersion",
                "device",
                "inputLink",
                "hostSlot",
                "debounceMs",
                "clickTimeoutMs",
                "holdTimeoutMs",
                "activeModeIndex",
                "modes"
            ]
        );
    }

    #[test]
    fn config_round_trips_through_json() {
        let config = default_config();
        let reparsed = Config::from_value(&config.to_value()).expect("valid");
        assert_eq!(config, reparsed);
    }

    #[test]
    fn single_action_slots_stay_objects_and_lists_stay_lists() {
        let config = default_config();
        let button = &config.modes[0].buttons[1];
        assert!(matches!(button.single, TriggerSlot::One(_)));

        let mut edited = config.clone();
        edited.modes[0].buttons[1].single =
            TriggerSlot::from_actions(vec![default_action("media")]);
        let value = edited.to_value();
        assert!(value["modes"][0]["buttons"][1]["single"].is_array());
    }

    #[test]
    fn unknown_fields_survive_a_round_trip() {
        let stored = json!({
            "schemaVersion": 3,
            "modes": [
                {"buttons": [{"index": 0, "label": "X",
                    "single": {"type": "delay", "seconds": 1.5, "futureField": true}}]},
                {"buttons": []},
            ]
        });
        let config = Config::from_value(&normalize_value(stored)).expect("valid");
        let action = &config.modes[0].buttons[0].actions(Trigger::Single)[0];
        assert_eq!(action.f64_field("seconds"), Some(1.5));
        assert_eq!(action.fields.get("futureField"), Some(&json!(true)));
    }

    #[test]
    fn loader_fills_missing_buttons_from_the_defaults() {
        let stored = json!({
            "schemaVersion": 3,
            "modes": [
                {"buttons": [{"index": 0, "label": "Only one"}]},
                {"buttons": []},
            ]
        });
        let config = Config::from_value(&normalize_value(stored)).expect("valid");
        assert_eq!(config.modes[0].buttons.len(), 8);
        assert_eq!(config.modes[0].buttons[0].label, "Only one");
        assert_eq!(config.modes[0].buttons[1].label, "Terminal");
        assert_eq!(config.modes[1].buttons.len(), 8);
    }

    #[test]
    fn unknown_input_link_falls_back_to_auto() {
        let stored = json!({"inputLink": "carrier-pigeon", "modes": []});
        let config = Config::from_value(&normalize_value(stored)).expect("valid");
        assert_eq!(config.input_link, InputLinkPolicy::Auto);
    }

    #[test]
    fn migration_stamps_the_current_schema_and_host_slot() {
        let mut data = json!({"schemaVersion": 1, "version": "2.9.2"})
            .as_object()
            .cloned()
            .unwrap();
        migrate(&mut data);
        assert_eq!(data["schemaVersion"], json!(3));
        assert_eq!(data["hostSlot"], json!(0));
        assert!(data.get("version").is_none());
    }

    #[test]
    fn dirty_comparison_ignores_machine_local_fields() {
        let mut config = default_config();
        let saved = config.clone();
        config.active_mode_index = 1;
        config.host_slot = 1;
        config.active_preset = Some("mine".into());
        assert!(config.signature_eq(&saved));

        config.modes[0].buttons[0].label = "Changed".into();
        assert!(!config.signature_eq(&saved));
    }

    #[test]
    fn built_in_presets_change_the_desktop_layer_only() {
        let default = default_config();
        let media = Config::from_value(&apply_builtin_preset("media")).expect("valid");
        assert_eq!(media.modes[0].buttons[1].label, "Play / Pause");
        assert_eq!(media.modes[0].buttons[1].single.as_slice()[0].kind, "media");
        assert_eq!(media.modes[1], default.modes[1]);

        let productivity =
            Config::from_value(&apply_builtin_preset("productivity")).expect("valid");
        assert_eq!(productivity.modes[0].buttons[4].label, "VS Code");

        let dual = Config::from_value(&apply_builtin_preset("dual_monitor")).expect("valid");
        assert_eq!(dual.modes[0].buttons[1].label, "Day / Night");
        assert_eq!(
            dual.modes[0].buttons[1].single.as_slice()[0].kind,
            "monitor_brightness"
        );
        assert_eq!(dual.modes[1], default.modes[1]);

        let creator =
            Config::from_value(&apply_builtin_preset("creator_automation")).expect("valid");
        assert_eq!(creator.modes[0].buttons[3].label, "Obsidian");
        assert_eq!(
            creator.modes[0].buttons[3].single.as_slice()[0].kind,
            "open_url"
        );
        assert_eq!(
            creator.modes[0].buttons[5].single.as_slice()[0].kind,
            "clipboard_paste"
        );
        assert_eq!(
            creator.modes[0].buttons[6].single.as_slice()[0].kind,
            "http_request"
        );
        assert_eq!(default_value(), default_value());
    }

    #[test]
    fn monitor_input_action_round_trips_and_summarises() {
        let mut config = default_config();
        let action = Action::new("monitor_input")
            .with("monitor", "GBT:GS27FA")
            .with(
                "inputs",
                json!([
                    {"code": 15, "label": "DisplayPort-1"},
                    {"code": 18, "label": "HDMI-2"}
                ]),
            );
        assert!(action.is_ready());
        assert_eq!(action.summary(), "DisplayPort-1 ↔ HDMI-2");
        assert_eq!(action.auto_label().as_deref(), Some("Switch Monitor"));
        assert!(!default_action("monitor_input").is_ready());

        config.modes[0].buttons[2].single = TriggerSlot::from_actions(vec![action.clone()]);
        let round_tripped = Config::from_value(&normalize_value(config.to_value())).unwrap();
        assert_eq!(
            round_tripped.modes[0].buttons[2].single.as_slice()[0],
            action
        );
    }

    #[test]
    fn new_action_kinds_round_trip_and_summarize_safely() {
        let paste = Action::new("clipboard_paste").with("text", "line 1\nline 2 secret");
        assert!(paste.is_ready());
        assert_eq!(paste.summary(), "Pastes 2 lines");
        assert!(!paste.summary().contains("secret"));
        assert_eq!(paste.auto_label().as_deref(), Some("Paste Text"));
        assert!(!default_action("clipboard_paste").is_ready());

        let bright = Action::new("monitor_brightness")
            .with("monitor", "all")
            .with("feature", "brightness")
            .with("mode", "cycle")
            .with("presets", json!([20, 80]));
        assert!(bright.is_ready());
        assert_eq!(bright.summary(), "Brightness 20% ↔ 80% (All)");
        assert!(!default_action("monitor_brightness").is_ready());

        let step = Action::new("monitor_brightness")
            .with("feature", "contrast")
            .with("mode", "step")
            .with("delta", 10);
        assert!(step.is_ready());
        assert_eq!(step.summary(), "Contrast +10%");

        let zero_step = Action::new("monitor_brightness")
            .with("mode", "step")
            .with("delta", 0);
        assert!(!zero_step.is_ready());

        let url = Action::new("open_url").with("url", "https://github.com/org?token=xyz");
        assert!(url.is_ready());
        assert_eq!(url.summary(), "github.com");
        assert_eq!(url.auto_label().as_deref(), Some("Open github.com"));
        assert!(!default_action("open_url").is_ready());

        let http = Action::new("http_request")
            .with("method", "put")
            .with("url", "http://192.168.1.20/json/state?k=secret");
        assert!(http.is_ready());
        assert_eq!(http.summary(), "PUT 192.168.1.20");
        assert_eq!(http.auto_label().as_deref(), Some("HTTP PUT"));
        assert!(!default_action("http_request").is_ready());

        assert_eq!(
            default_action("launch_app").fields.get("focusIfRunning"),
            Some(&json!(true))
        );
    }
}
