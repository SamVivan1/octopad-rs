//! The standalone action table copied to the pad, so the buttons keep working
//! when the application is closed.
//!
//! The pad stores one keymap per host (two hosts) with the Desktop and HA
//! layers inside it. A trigger slot is packed into one line:
//!
//! `ACT2:<host>,<mode>,<button>,<trigger>,<type>,<modifiers>,<key>,<text-hex>`
//!
//! Host 0-1, mode 0=Desktop 1=HA, button 0-7, trigger 0=single 1=double
//! 2=hold. Firmware 2.8+ also accepts the legacy `ACT:<mode>,...` form.

use serde_json::Value;

use crate::config::{Action, Config, MODE_COUNT, PINOUT, Trigger};

pub const FIRMWARE_TEXT_MAX: usize = 64;
pub const HOST_SLOT_COUNT: u8 = 2;
pub const HOST_SWITCH_NEXT: u8 = 0xFF;

pub const ACTION_NONE: u8 = 0;
pub const ACTION_TEXT: u8 = 1;
pub const ACTION_SHORTCUT: u8 = 2;
pub const ACTION_VOLUME_UP: u8 = 3;
pub const ACTION_VOLUME_DOWN: u8 = 4;
pub const ACTION_VOLUME_MUTE: u8 = 5;
pub const ACTION_SCREENSHOT: u8 = 6;
pub const ACTION_LOCK: u8 = 7;
pub const ACTION_TERMINAL: u8 = 8;
pub const ACTION_APP_ONLY: u8 = 9;
pub const ACTION_HOME_ASSISTANT: u8 = 10;
pub const ACTION_MEDIA_PLAY: u8 = 11;
pub const ACTION_MEDIA_NEXT: u8 = 12;
pub const ACTION_MEDIA_PREV: u8 = 13;
pub const ACTION_HOST_SWITCH: u8 = 14;
pub const ACTION_SCREENSHOT_WIN: u8 = 15;
pub const ACTION_TERMINAL_WIN: u8 = 16;

/// USB HID modifier bits (they match the report byte).
pub const MODIFIERS: [(&str, u8); 4] = [
    ("ctrl", 0x01),
    ("shift", 0x02),
    ("alt", 0x04),
    ("super", 0x08),
];

/// USB HID keyboard usage page codes, keyed by the editor's key names.
pub const NAMED_KEYS: [(&str, u8); 14] = [
    ("ENTER", 0x28),
    ("ESC", 0x29),
    ("BACKSPACE", 0x2A),
    ("TAB", 0x2B),
    ("SPACE", 0x2C),
    ("UP", 0x52),
    ("DOWN", 0x51),
    ("LEFT", 0x50),
    ("RIGHT", 0x4F),
    ("HOME", 0x4A),
    ("END", 0x4D),
    ("PAGE_UP", 0x4B),
    ("PAGE_DOWN", 0x4E),
    ("DELETE", 0x4C),
];

/// HID usage code for a key name from the editor.
pub fn keycode(key: &str) -> Option<u8> {
    let name = key.trim().to_ascii_uppercase();
    let bytes = name.as_bytes();
    if bytes.len() == 1 {
        let ch = bytes[0];
        if ch.is_ascii_uppercase() {
            return Some(0x04 + ch - b'A');
        }
        if (b'1'..=b'9').contains(&ch) {
            return Some(0x1E + ch - b'1');
        }
        if ch == b'0' {
            return Some(0x27);
        }
    }
    if let Some(number) = name
        .strip_prefix('F')
        .and_then(|rest| rest.parse::<u8>().ok())
    {
        if (1..=12).contains(&number) {
            return Some(0x3A + number - 1);
        }
        if (13..=24).contains(&number) {
            return Some(0x68 + number - 13);
        }
    }
    NAMED_KEYS
        .iter()
        .find(|(named, _)| *named == name)
        .map(|(_, code)| *code)
}

fn preset_code(preset_id: &str) -> u8 {
    match preset_id {
        "volume_up_5" => ACTION_VOLUME_UP,
        "volume_down_5" => ACTION_VOLUME_DOWN,
        "volume_toggle_mute" => ACTION_VOLUME_MUTE,
        // The firmware's plain screenshot/terminal actions are Linux
        // shortcuts; Windows uses its own HID actions.
        "screenshot_interactive" => ACTION_SCREENSHOT_WIN,
        "lock_screen" => ACTION_LOCK,
        "open_terminal" => ACTION_TERMINAL_WIN,
        "media_play_pause" => ACTION_MEDIA_PLAY,
        "media_next" => ACTION_MEDIA_NEXT,
        "media_prev" => ACTION_MEDIA_PREV,
        _ => ACTION_APP_ONLY,
    }
}

fn media_code(media_key: &str) -> u8 {
    match media_key.to_ascii_uppercase().as_str() {
        "MUTE" => ACTION_VOLUME_MUTE,
        "VOL_UP" => ACTION_VOLUME_UP,
        "VOL_DOWN" => ACTION_VOLUME_DOWN,
        "PLAY_PAUSE" => ACTION_MEDIA_PLAY,
        "NEXT_TRACK" => ACTION_MEDIA_NEXT,
        "PREV_TRACK" => ACTION_MEDIA_PREV,
        _ => ACTION_APP_ONLY,
    }
}

/// Pack one action into `(type, modifiers, key, text-hex)` for the pad.
pub fn encode_action(action: &Value) -> (u8, u8, u8, String) {
    let Some(action) = action.as_object() else {
        return (ACTION_NONE, 0, 0, String::new());
    };
    let kind = action.get("type").and_then(Value::as_str).unwrap_or("none");
    let text = |key: &str| action.get(key).and_then(Value::as_str).unwrap_or_default();

    match kind {
        "none" | "mode_toggle" => (ACTION_NONE, 0, 0, String::new()),
        "host_switch" => {
            let target = action
                .get("host")
                .and_then(|value| {
                    value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                })
                .map(|value| value as u8)
                .unwrap_or(HOST_SWITCH_NEXT);
            let target = if target < HOST_SLOT_COUNT {
                target
            } else {
                HOST_SWITCH_NEXT
            };
            (ACTION_HOST_SWITCH, 0, target, String::new())
        }
        "text" => {
            let text = text("text");
            if text.is_empty() {
                return (ACTION_NONE, 0, 0, String::new());
            }
            if text.chars().count() > FIRMWARE_TEXT_MAX || !text.is_ascii() {
                // Too long or non-ASCII: only the application can type it.
                return (ACTION_APP_ONLY, 0, 0, String::new());
            }
            (ACTION_TEXT, 0, 0, hex_encode(text))
        }
        "shortcut" => {
            let Some(code) = keycode(text("key")) else {
                return (ACTION_APP_ONLY, 0, 0, String::new());
            };
            let modifiers = action
                .get("modifiers")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .fold(0u8, |bits, name| {
                            let name = name.to_ascii_lowercase();
                            bits | MODIFIERS
                                .iter()
                                .find(|(known, _)| *known == name)
                                .map(|(_, bit)| *bit)
                                .unwrap_or(0)
                        })
                })
                .unwrap_or(0);
            (ACTION_SHORTCUT, modifiers, code, String::new())
        }
        "system_action" => (preset_code(text("presetId")), 0, 0, String::new()),
        "media" => (media_code(text("mediaKey")), 0, 0, String::new()),
        "home_assistant" => (ACTION_HOME_ASSISTANT, 0, 0, String::new()),
        // launch_app, scripts, delays and sequences need the application.
        _ => (ACTION_APP_ONLY, 0, 0, String::new()),
    }
}

/// Why the pad cannot run this trigger by itself, or `None` when it can (or
/// when there is nothing to run). Follows what [`action_line`] stores.
pub fn needs_app(actions: &[Action]) -> Option<&'static str> {
    if !actions.iter().any(|a| !a.is_none() && a.is_ready()) {
        return None;
    }
    if actions.len() > 1 {
        return Some("The pad alone can run one action, not a list");
    }
    let raw = serde_json::to_value(&actions[0]).unwrap_or_default();
    matches!(
        encode_action(&raw).0,
        ACTION_APP_ONLY | ACTION_HOME_ASSISTANT
    )
    .then_some("The pad alone cannot do this")
}

fn hex_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.as_bytes() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// One `ACT2:` line for a host's trigger slot (a slot may hold a sequence).
pub fn action_line(host: u8, mode: usize, button: usize, trigger: usize, raw: &Value) -> String {
    let actions: Vec<Value> = match raw {
        Value::Object(_) => vec![raw.clone()],
        Value::Array(items) => items
            .iter()
            .filter(|item| item.is_object())
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    let (kind, modifiers, code, text) = match actions.len() {
        0 => (ACTION_NONE, 0, 0, String::new()),
        1 => encode_action(&actions[0]),
        // A multi-step sequence cannot be replayed by the firmware.
        _ => (ACTION_APP_ONLY, 0, 0, String::new()),
    };
    format!("ACT2:{host},{mode},{button},{trigger},{kind},{modifiers},{code},{text}")
}

/// Full sync payload for this machine's keymap: clear, slots, commit.
pub fn sync_payload(config: &Config) -> Vec<String> {
    let host = config.host_slot();
    let mut lines = vec![format!("ACTCLR:{host}")];
    let value = config.to_value();
    let modes = value
        .get("modes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for mode_index in 0..MODE_COUNT {
        let empty = Value::Object(Default::default());
        let mode = modes.get(mode_index).unwrap_or(&empty);
        let buttons = mode
            .get("buttons")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for button_index in 0..PINOUT.len() {
            let empty_button = Value::Object(Default::default());
            let button = buttons.get(button_index).unwrap_or(&empty_button);
            for trigger in Trigger::ALL {
                // B1 belongs to the firmware; never store anything for it.
                let raw = if button_index == crate::config::RESERVED_BUTTON {
                    Value::Null
                } else {
                    button.get(trigger.as_str()).cloned().unwrap_or(Value::Null)
                };
                lines.push(action_line(
                    host,
                    mode_index,
                    button_index,
                    trigger.index(),
                    &raw,
                ));
            }
        }
    }
    lines.push("ACTSAVE".into());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keycodes_match_the_hid_usage_page() {
        assert_eq!(keycode("A"), Some(0x04));
        assert_eq!(keycode("z"), Some(0x1D));
        assert_eq!(keycode("1"), Some(0x1E));
        assert_eq!(keycode("0"), Some(0x27));
        assert_eq!(keycode("F1"), Some(0x3A));
        assert_eq!(keycode("F12"), Some(0x45));
        assert_eq!(keycode("F13"), Some(0x68));
        assert_eq!(keycode("F24"), Some(0x73));
        assert_eq!(keycode("ENTER"), Some(0x28));
        assert_eq!(keycode("PAGE_DOWN"), Some(0x4E));
        assert_eq!(keycode("nope"), None);
    }

    #[test]
    fn shortcuts_pack_modifiers_and_keycode() {
        let action = json!({"type": "shortcut", "modifiers": ["ctrl", "shift"], "key": "K"});
        assert_eq!(
            encode_action(&action),
            (ACTION_SHORTCUT, 0x03, 0x0E, String::new())
        );
    }

    #[test]
    fn text_is_hex_encoded_and_long_text_falls_back_to_the_app() {
        assert_eq!(
            encode_action(&json!({"type": "text", "text": "Hi"})),
            (ACTION_TEXT, 0, 0, "4869".into())
        );
        let long = "x".repeat(FIRMWARE_TEXT_MAX + 1);
        assert_eq!(
            encode_action(&json!({"type": "text", "text": long})).0,
            ACTION_APP_ONLY
        );
        assert_eq!(
            encode_action(&json!({"type": "text", "text": "café"})).0,
            ACTION_APP_ONLY
        );
    }

    #[test]
    fn host_switch_targets_are_bounded() {
        assert_eq!(
            encode_action(&json!({"type": "host_switch", "host": 1})).2,
            1
        );
        assert_eq!(
            encode_action(&json!({"type": "host_switch", "host": "next"})).2,
            HOST_SWITCH_NEXT
        );
        assert_eq!(
            encode_action(&json!({"type": "host_switch", "host": 9})).2,
            HOST_SWITCH_NEXT
        );
    }

    #[test]
    fn the_editor_can_tell_what_works_without_the_app() {
        let shortcut = Action::new("shortcut").with("key", "A");
        let script = Action::new("bash_script").with("script", "calc");
        let light = Action::new("home_assistant").with("entityId", "light.a");
        assert_eq!(needs_app(std::slice::from_ref(&shortcut)), None);
        assert!(needs_app(std::slice::from_ref(&script)).is_some());
        assert!(needs_app(&[light]).is_some());
        assert!(needs_app(&[shortcut.clone(), shortcut]).is_some());
        // Nothing to run yet, nothing to warn about.
        assert_eq!(needs_app(&[Action::none()]), None);
        assert_eq!(needs_app(&[Action::new("bash_script")]), None);
        // Typed by the pad only when it is plain and short enough.
        let accent = Action::new("text").with("text", "café");
        assert!(needs_app(&[accent]).is_some());
    }

    #[test]
    fn sequences_are_app_only() {
        let sequence = json!([{"type": "media"}, {"type": "delay", "seconds": 1}]);
        assert_eq!(action_line(0, 0, 0, 0, &sequence), "ACT2:0,0,0,0,9,0,0,");
    }

    #[test]
    fn sync_payload_clears_fills_and_commits() {
        let config = crate::config::default_config();
        let lines = sync_payload(&config);
        assert_eq!(lines.first().unwrap(), "ACTCLR:0");
        assert_eq!(lines.last().unwrap(), "ACTSAVE");
        // 8 buttons x 3 triggers x 2 modes + clear + save
        assert_eq!(lines.len(), 8 * 3 * 2 + 2);
        assert!(lines.contains(&"ACT2:0,0,0,0,0,0,0,".to_string()));
        // B2 single = open terminal -> Windows terminal HID action.
        assert!(lines.contains(&format!("ACT2:0,0,1,0,{ACTION_TERMINAL_WIN},0,0,")));
        // B8 single = ctrl+alt+shift+8 (modifier bits 7, HID code 37).
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with(&format!("ACT2:0,0,7,0,{ACTION_SHORTCUT},7,")))
        );
        // B8 hold = switch to the next host (B1 hold stays the firmware's own).
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with(&format!("ACT2:0,0,7,2,{ACTION_HOST_SWITCH},")))
        );
    }

    #[test]
    fn the_second_host_writes_to_its_own_keymap() {
        let mut config = crate::config::default_config();
        config.host_slot = 1;
        let lines = sync_payload(&config);
        assert_eq!(lines.first().unwrap(), "ACTCLR:1");
        assert!(
            lines
                .iter()
                .skip(1)
                .take(48)
                .all(|line| line.starts_with("ACT2:1,"))
        );
    }
}
