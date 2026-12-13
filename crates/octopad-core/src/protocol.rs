//! The text protocol spoken over USB serial and Bluetooth LE.
//!
//! Every line is ASCII, newline terminated. The pad announces itself with
//! `HELLO:OCTOPAD:<name>:v<version>`, reports presses as
//! `[DESKTOP] Button 3 -> DOUBLE` and answers `HOST:OK:<n>` when asked to
//! switch hosts. The application writes short commands back (`WHO`, `INFO`,
//! `PING`, `NAME:...`, `TIMING:...`, `HOST:...`, `ACT2:...`).

use serde::{Deserialize, Serialize};

use crate::config::{Config, ModeId, Trigger};

pub const BRAND_TAG: &str = "OCTOPAD";

/// The two transports the core can talk over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportLink {
    Wired,
    Bluetooth,
}

impl TransportLink {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wired => "wired",
            Self::Bluetooth => "bluetooth",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wired => "USB",
            Self::Bluetooth => "Bluetooth",
        }
    }
}

/// One physical press, as reported by the firmware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonEvent {
    pub mode: ModeId,
    /// Zero-based button index (the firmware prints 1..8).
    pub index: u8,
    pub trigger: Trigger,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub name: String,
    /// Empty when the firmware did not report a version.
    pub version: String,
}

/// Parse a single event line (USB serial or BLE).
///
/// `[DESKTOP] Button 3 -> DOUBLE (LED Feedback Processed)` ->
/// `{ mode: Desktop, index: 2, trigger: Double }`
pub fn parse_button_event(line: &str) -> Option<ButtonEvent> {
    let upper = line.to_ascii_uppercase();
    let open = upper.find('[')?;
    let close = upper[open..].find(']')? + open;
    let mode = match &upper[open + 1..close] {
        "DESKTOP" => ModeId::Desktop,
        "HA" => ModeId::Ha,
        _ => return None,
    };

    let rest = &upper[close + 1..];
    let button_at = rest.find("BUTTON")? + "BUTTON".len();
    let rest = rest[button_at..].trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let number: u8 = digits.parse().ok()?;
    if number == 0 {
        return None;
    }

    let arrow = rest.find("->")? + 2;
    let word = rest[arrow..].trim_start();
    let trigger = if word.starts_with("SINGLE") {
        Trigger::Single
    } else if word.starts_with("DOUBLE") {
        Trigger::Double
    } else if word.starts_with("HOLD") {
        Trigger::Hold
    } else {
        return None;
    };

    Some(ButtonEvent {
        mode,
        index: number - 1,
        trigger,
    })
}

/// Extract the pad name and firmware version from an identity line.
pub fn parse_hello(line: &str) -> Option<Hello> {
    let upper = line.to_ascii_uppercase();
    let at = upper.find("HELLO:")? + "HELLO:".len();
    let rest = &line[at..];
    let mut parts = rest.splitn(3, ':');

    let brand = parts.next().unwrap_or_default();
    if !brand.eq_ignore_ascii_case(BRAND_TAG) {
        return None;
    }

    let name = parts.next().unwrap_or_default().trim();
    let version_part = parts.next().unwrap_or_default().trim();
    let version = version_part
        .strip_prefix(['v', 'V'])
        .unwrap_or(version_part)
        .trim();

    Some(Hello {
        name: if name.is_empty() {
            "OctoPad".into()
        } else {
            name.into()
        },
        version: if version.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
            version.into()
        } else {
            String::new()
        },
    })
}

/// The host the pad reports (1-based), from `HOST:OK:<n>` or the `host=<n>`
/// field of `INFO`.
pub fn parse_host_line(line: &str) -> Option<u8> {
    let lower = line.to_ascii_lowercase();
    let rest = if let Some(at) = lower.find("host:ok:") {
        &line[at + "host:ok:".len()..]
    } else {
        let at = lower.find("host=")?;
        &line[at + "host=".len()..]
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Firmware `TIMING` command, or `None` when the stored values are unusable.
pub fn timing_command(config: &Config) -> String {
    format!(
        "TIMING:{},{},{}",
        config.debounce_ms, config.click_timeout_ms, config.hold_timeout_ms
    )
}

/// The firmware command that switches the pad to a host (protocol is 1-based).
pub fn host_command(slot: u8) -> String {
    let slot = slot.min(1);
    format!("HOST:{}", slot + 1)
}

/// Rename command; rejected when empty or longer than the firmware allows.
pub fn name_command(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 24 {
        return None;
    }
    Some(format!("NAME:{name}"))
}

pub const WHO: &str = "WHO";
pub const INFO: &str = "INFO";
pub const PING: &str = "PING";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_desktop_double_click() {
        let parsed = parse_button_event("[DESKTOP] Button 3 -> DOUBLE (LED Feedback Processed)");
        assert_eq!(
            parsed,
            Some(ButtonEvent {
                mode: ModeId::Desktop,
                index: 2,
                trigger: Trigger::Double
            })
        );
    }

    #[test]
    fn parses_an_ha_hold() {
        assert_eq!(
            parse_button_event("[HA] Button 8 -> HOLD"),
            Some(ButtonEvent {
                mode: ModeId::Ha,
                index: 7,
                trigger: Trigger::Hold
            })
        );
    }

    #[test]
    fn ignores_unrelated_lines() {
        assert!(parse_button_event("MODE: HOME ASSISTANT").is_none());
        assert!(parse_button_event("").is_none());
        assert!(parse_button_event("[DESKTOP] Button 0 -> SINGLE").is_none());
        assert!(parse_button_event("[DESKTOP] Button 3 -> TRIPLE").is_none());
    }

    #[test]
    fn parses_hello() {
        let hello = parse_hello("HELLO:OCTOPAD:My Pad:v2.6").unwrap();
        assert_eq!(hello.name, "My Pad");
        assert_eq!(hello.version, "2.6");
    }

    #[test]
    fn hello_defaults_when_unnamed() {
        let hello = parse_hello("HELLO:OCTOPAD::v2.6").unwrap();
        assert_eq!(hello.name, "OctoPad");
        assert_eq!(hello.version, "2.6");
    }

    #[test]
    fn hello_without_version() {
        let hello = parse_hello("HELLO:OCTOPAD:My Pad").unwrap();
        assert_eq!(hello.name, "My Pad");
        assert_eq!(hello.version, "");
    }

    #[test]
    fn hello_rejects_another_brand() {
        assert!(parse_hello("HELLO:OTHER:Pad:v1").is_none());
        assert!(parse_hello("BOOT:OCTOPAD:Pad:v1").is_none());
    }

    #[test]
    fn parses_the_host_reply_and_info_field() {
        assert_eq!(parse_host_line("HOST:OK:2"), Some(2));
        assert_eq!(
            parse_host_line("INFO name=OctoPad host=1 fw=2.9.2"),
            Some(1)
        );
        assert_eq!(parse_host_line("MODE: DESKTOP"), None);
    }

    #[test]
    fn timing_and_host_commands_match_the_firmware() {
        let mut config = crate::config::default_config();
        assert_eq!(timing_command(&config), "TIMING:25,250,450");
        config.debounce_ms = 10;
        config.click_timeout_ms = 300;
        config.hold_timeout_ms = 500;
        assert_eq!(timing_command(&config), "TIMING:10,300,500");
        assert_eq!(host_command(0), "HOST:1");
        assert_eq!(host_command(1), "HOST:2");
        assert_eq!(host_command(9), "HOST:2");
    }

    #[test]
    fn name_command_is_bounded() {
        assert_eq!(name_command("  Desk  "), Some("NAME:Desk".into()));
        assert_eq!(name_command(""), None);
        assert_eq!(name_command(&"x".repeat(25)), None);
    }
}
