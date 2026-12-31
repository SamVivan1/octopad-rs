//! The text protocol spoken over USB serial and Bluetooth LE.
//!
//! Every line is ASCII, newline terminated. The pad announces itself with
//! `HELLO:OCTOPAD:<name>:v<version>`, reports presses as
//! `[DESKTOP] Button 3 -> DOUBLE` and answers `HOST:OK:<n>` when asked to
//! switch hosts. The application writes short commands back (`WHO`, `INFO`,
//! `PING`, `NAME:...`, `TIMING:...`, `HOST:...`, `ACT2:...`).

use serde::{Deserialize, Serialize};

use crate::config::{Config, InputLinkPolicy, ModeId, Trigger};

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

/// The fields of an `INFO:` reply that the application cares about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub version: String,
    /// The layer the pad is on (`mode=DESKTOP|HA`).
    pub mode: Option<ModeId>,
    /// 1-based host slot.
    pub host: Option<u8>,
    pub proto: Option<u8>,
    /// Whether the pad currently hears an application on any link (`app=1`).
    pub app: Option<bool>,
    /// `[debounce, click, hold]` in ms.
    pub timing: Option<[u32; 3]>,
    /// Capabilities offered by the firmware (`caps=`, `|` separated).
    pub caps: Vec<String>,
    /// Capabilities switched on for this connection (`capson=`).
    pub caps_on: Vec<String>,
    /// Whether BLE pairing mode is currently open (`pair=1`).
    pub pair: Option<bool>,
}

/// Parse `INFO:name=Pad,mode=DESKTOP,link=BLE,host=2,hosts=2,proto=2,app=1,…`.
///
/// The name is free text and may contain commas, so it runs up to `,mode=`.
pub fn parse_info(line: &str) -> Option<Info> {
    let line = line.trim();
    let body = line.get(..5).filter(|p| p.eq_ignore_ascii_case("INFO:"))?;
    let body = &line[body.len()..];
    let rest = body.strip_prefix("name=")?;
    let (name, rest) = match rest.find(",mode=") {
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => rest.split_once(',').unwrap_or((rest, "")),
    };

    let mut info = Info {
        name: name.trim().to_string(),
        ..Info::default()
    };
    let mut timing: [Option<u32>; 3] = [None; 3];
    for pair in rest.split(',') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "mode" => info.mode = parse_mode_name(value),
            "host" => info.host = value.parse().ok(),
            "proto" => info.proto = value.parse().ok(),
            "app" => info.app = Some(value == "1"),
            "debounce" => timing[0] = value.parse().ok(),
            "click" => timing[1] = value.parse().ok(),
            "hold" => timing[2] = value.parse().ok(),
            "version" => info.version = value.trim_start_matches(['v', 'V']).to_string(),
            "caps" => info.caps = split_caps(value),
            "capson" => info.caps_on = split_caps(value),
            "pair" => info.pair = Some(value == "1"),
            _ => {}
        }
    }
    Some(info)
}

/// `DESKTOP`, `HA`, `HOME ASSISTANT` or `HOME_ASSISTANT` (any case).
fn parse_mode_name(value: &str) -> Option<ModeId> {
    match value.trim().to_ascii_uppercase().as_str() {
        "DESKTOP" => Some(ModeId::Desktop),
        "HA" | "HOME ASSISTANT" | "HOME_ASSISTANT" => Some(ModeId::Ha),
        _ => None,
    }
}

/// The layer the pad announces after a switch: `MODE: DESKTOP` or
/// `MODE: HOME ASSISTANT`. `MODE:ERR` and other lines give `None`.
pub fn parse_mode_line(line: &str) -> Option<ModeId> {
    let line = line.trim();
    let head = line.get(..5).filter(|p| p.eq_ignore_ascii_case("MODE:"))?;
    parse_mode_name(&line[head.len()..])
}

fn split_caps(value: &str) -> Vec<String> {
    value
        .split('|')
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The capability that makes the pad type keyboard actions itself.
pub const CAP_PADTYPE: &str = "padtype";

/// `CAPS:padtype`: switch the capability on for this connection.
pub fn caps_command(name: &str) -> String {
    format!("CAPS:{name}")
}

/// Whether the pad already typed this press itself (`… -> HOLD (PAD)`), so the
/// app must not run it again.
pub fn is_pad_typed(line: &str) -> bool {
    line.to_ascii_uppercase().contains("(PAD)")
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

/// `TIMING:OK:<debounce>,<click>,<hold>` -> the values the pad now uses.
pub fn parse_timing_reply(line: &str) -> Option<[u32; 3]> {
    let line = line.trim();
    let head = line
        .get(..10)
        .filter(|p| p.eq_ignore_ascii_case("TIMING:OK:"))?;
    let mut values = line[head.len()..]
        .split(',')
        .map(|v| v.trim().parse::<u32>());
    let reply = [
        values.next()?.ok()?,
        values.next()?.ok()?,
        values.next()?.ok()?,
    ];
    values.next().is_none().then_some(reply)
}

/// True for a refusal: `TIMING:ERR`, `HOST:ERR`, `NAME:ERR:length`, `ACT:ERR`,
/// `ERR:UNKNOWN`, ...
pub fn is_error_reply(line: &str) -> bool {
    let upper = line.trim().to_ascii_uppercase();
    upper.starts_with("ERR:")
        || [
            "TIMING", "HOST", "PAIR", "NAME", "MODE", "LINK", "ACT", "ACTCLR", "ACTSAVE",
        ]
        .iter()
        .any(|key| upper.starts_with(&format!("{key}:ERR")))
}

/// The firmware command that mirrors an input-link policy. The pad sends
/// button events only to the transport its policy names when both carry the
/// app, so it must agree with the host or presses are ignored.
pub fn link_command(policy: InputLinkPolicy) -> &'static str {
    match policy {
        InputLinkPolicy::Auto => "LINK:AUTO",
        InputLinkPolicy::Wired => "LINK:USB",
        InputLinkPolicy::Bluetooth => "LINK:BLE",
    }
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
pub const PAIR: &str = "PAIR";
pub const PAIR_CANCEL: &str = "PAIR:CANCEL";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_command_mirrors_the_policy() {
        assert_eq!(link_command(InputLinkPolicy::Auto), "LINK:AUTO");
        assert_eq!(link_command(InputLinkPolicy::Wired), "LINK:USB");
        assert_eq!(link_command(InputLinkPolicy::Bluetooth), "LINK:BLE");
    }

    #[test]
    fn timing_replies_and_refusals() {
        assert_eq!(
            parse_timing_reply("TIMING:OK:25,250,450"),
            Some([25, 250, 450])
        );
        assert_eq!(parse_timing_reply("TIMING:OK:25,250"), None);
        assert_eq!(parse_timing_reply("TIMING:ERR"), None);
        for line in [
            "TIMING:ERR",
            "HOST:ERR",
            "NAME:ERR:length",
            "ACT:ERR",
            "ERR:UNKNOWN",
        ] {
            assert!(is_error_reply(line), "{line}");
        }
        for line in [
            "TIMING:OK:1,2,3",
            "HOST:OK:2",
            "NAME:OK:x",
            "[DESKTOP] Button 1 -> SINGLE",
        ] {
            assert!(!is_error_reply(line), "{line}");
        }
    }

    #[test]
    fn parses_the_real_info_line() {
        let info = parse_info(
            "INFO:name=SamVivanPad,mode=DESKTOP,link=BLE,host=2,hosts=2,proto=2,app=1,hid=1,actions=0,debounce=25,click=250,hold=450,version=2.9.0",
        )
        .unwrap();
        assert_eq!(info.name, "SamVivanPad");
        assert_eq!(info.version, "2.9.0");
        assert_eq!(
            (info.host, info.proto, info.app),
            (Some(2), Some(2), Some(true))
        );
    }

    #[test]
    fn info_name_may_contain_commas_and_foreign_lines_are_not_info() {
        let info = parse_info("INFO:name=A,B pad,mode=HA,host=1,app=0,version=v2.8.0").unwrap();
        assert_eq!(info.name, "A,B pad");
        assert_eq!(info.host, Some(1));
        assert_eq!(info.app, Some(false));
        assert_eq!(info.version, "2.8.0");
        assert_eq!(parse_info("HELLO:OCTOPAD:x:v1"), None);
        assert_eq!(parse_info("INFO:something else"), None);
    }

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

#[cfg(test)]
mod caps_tests {
    use super::*;

    #[test]
    fn info_lists_offered_and_active_capabilities() {
        let info = parse_info(
            "INFO:name=P,mode=DESKTOP,host=1,version=2.10.0,caps=padtype|Future,capson=",
        )
        .unwrap();
        assert_eq!(info.caps, ["padtype", "future"]);
        assert!(info.caps_on.is_empty());
        let old = parse_info("INFO:name=P,mode=DESKTOP,host=1,version=2.9.3").unwrap();
        assert!(old.caps.is_empty());
    }

    #[test]
    fn info_reports_pairing_mode_when_present() {
        let on = parse_info(
            "INFO:name=P,mode=DESKTOP,host=1,version=2.11.0,caps=padtype,capson=,pair=1",
        )
        .unwrap();
        assert_eq!(on.pair, Some(true));
        let off = parse_info(
            "INFO:name=P,mode=DESKTOP,host=1,version=2.11.0,caps=padtype,capson=,pair=0",
        )
        .unwrap();
        assert_eq!(off.pair, Some(false));
        let old = parse_info("INFO:name=P,mode=DESKTOP,host=1,version=2.10.1").unwrap();
        assert_eq!(old.pair, None);
    }

    #[test]
    fn only_the_pad_marker_means_already_typed() {
        assert!(is_pad_typed("[DESKTOP] Button 1 -> HOLD (PAD)"));
        assert!(!is_pad_typed(
            "[DESKTOP] Button 1 -> HOLD (LED Feedback Processed)"
        ));
        assert_eq!(caps_command(CAP_PADTYPE), "CAPS:padtype");
    }
}
