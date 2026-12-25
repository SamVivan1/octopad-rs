//! Shared DDC/CI monitor helpers: VCP `0x60` (Input Source) labels, parsing
//! and cycling. Pure logic with no I/O so both Linux (`ddcutil`) and Windows
//! (`dxva2`) share identical rules and unit tests.

use serde_json::Value;

use crate::actions::MonitorInputOption;

/// MCCS Virtual Control Panel feature code for Input Source Select.
pub const VCP_INPUT_SOURCE: u8 = 0x60;

/// Common MCCS VCP `0x60` codes shown when a monitor does not advertise its
/// own capabilities list.
pub const COMMON_INPUTS: [(u8, &str); 5] = [
    (0x0f, "DisplayPort-1"),
    (0x10, "DisplayPort-2"),
    (0x11, "HDMI-1"),
    (0x12, "HDMI-2"),
    (0x1b, "USB-C"),
];

/// Human-readable name for a standard MCCS VCP `0x60` input code.
pub fn standard_input_label(code: u8) -> String {
    match code {
        0x01 => "VGA-1".into(),
        0x02 => "VGA-2".into(),
        0x03 => "DVI-1".into(),
        0x04 => "DVI-2".into(),
        0x0f => "DisplayPort-1".into(),
        0x10 => "DisplayPort-2".into(),
        0x11 => "HDMI-1".into(),
        0x12 => "HDMI-2".into(),
        0x13 => "HDMI-3".into(),
        0x14 => "HDMI-4".into(),
        0x19 => "USB-C / DP-Alt".into(),
        0x1b => "USB-C".into(),
        other => format!("Input 0x{other:02X}"),
    }
}

/// Format a VCP code as lowercase `0xNN` for CLI tools such as `ddcutil`.
pub fn format_vcp_code(code: u8) -> String {
    format!("0x{code:02x}")
}

/// Parse a VCP code from JSON: a byte number or a hex/decimal string.
pub fn parse_vcp_code(value: &Value) -> Option<u8> {
    match value {
        Value::Number(n) => n
            .as_u64()
            .and_then(|v| (v <= u8::MAX as u64).then_some(v as u8)),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Some(hex) = trimmed
                .strip_prefix("0x")
                .or_else(|| trimmed.strip_prefix("0X"))
            {
                u8::from_str_radix(hex, 16).ok()
            } else if trimmed
                .bytes()
                .any(|b| matches!(b, b'a'..=b'f' | b'A'..=b'F'))
            {
                u8::from_str_radix(trimmed, 16).ok()
            } else {
                trimmed.parse::<u8>().ok()
            }
        }
        _ => None,
    }
}

/// Parse VCP `0x60` values from a raw MCCS capabilities string returned by
/// Windows `CapabilitiesRequestAndCapabilitiesReply`, e.g.
/// `"...vcp(02 04 60(0F 11 12) 62)..."`.
pub fn parse_mccs_vcp60(capabilities: &str) -> Vec<MonitorInputOption> {
    let lower = capabilities.to_ascii_lowercase();
    let Some(start) = lower.find("vcp(") else {
        return Vec::new();
    };
    let bytes = capabilities.as_bytes();
    let body_start = start + 4;
    let mut depth = 1usize;
    let mut i = body_start;
    let mut inner: Option<&str> = None;

    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            b if depth == 1 && b.is_ascii_hexdigit() => {
                let tok_start = i;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let token = &capabilities[tok_start..i];
                // Skip whitespace between the feature code and optional `(...)`.
                let mut ws = i;
                while ws < bytes.len() && bytes[ws].is_ascii_whitespace() {
                    ws += 1;
                }
                if token.eq_ignore_ascii_case("60") && ws < bytes.len() && bytes[ws] == b'(' {
                    let val_start = ws + 1;
                    let mut val_end = val_start;
                    while val_end < bytes.len() && bytes[val_end] != b')' {
                        val_end += 1;
                    }
                    if val_end < bytes.len() {
                        inner = Some(&capabilities[val_start..val_end]);
                        break;
                    }
                    return Vec::new();
                }
            }
            _ => i += 1,
        }
    }

    let Some(values) = inner else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for token in values.split_ascii_whitespace() {
        let Ok(code) = u8::from_str_radix(token, 16) else {
            continue;
        };
        if !seen.contains(&code) {
            seen.push(code);
            out.push(MonitorInputOption {
                code,
                label: standard_input_label(code),
            });
        }
    }
    out
}

/// Pick the next input in a configured list, cycling past `current` when known.
pub fn next_input_in_cycle(inputs: &[(u8, String)], current: Option<u8>) -> Option<(u8, String)> {
    if inputs.is_empty() {
        return None;
    }
    if inputs.len() == 1 {
        return Some(inputs[0].clone());
    }
    let next = current
        .and_then(|code| inputs.iter().position(|(c, _)| *c == code))
        .map_or(0, |pos| (pos + 1) % inputs.len());
    Some(inputs[next].clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_mccs_vcp60_with_nested_groups_and_duplicates() {
        let caps = "(prot(monitor)type(lcd)model(GS27FA)cmds(01 02 03)vcp(02 04 10 12(01 02) 14(05 08 0B) 60(0f 11 12 0F) 62)mswhql(1))";
        let inputs = parse_mccs_vcp60(caps);
        assert_eq!(
            inputs,
            vec![
                MonitorInputOption {
                    code: 0x0f,
                    label: "DisplayPort-1".into(),
                },
                MonitorInputOption {
                    code: 0x11,
                    label: "HDMI-1".into(),
                },
                MonitorInputOption {
                    code: 0x12,
                    label: "HDMI-2".into(),
                },
            ]
        );
    }

    #[test]
    fn ignores_60_inside_nested_feature_values_and_malformed_caps() {
        let nested = "vcp(14(60 01) 62)";
        assert!(parse_mccs_vcp60(nested).is_empty());
        assert!(parse_mccs_vcp60("vcp(60(0f 11").is_empty());
        assert!(parse_mccs_vcp60("model(GS27FA)").is_empty());
    }

    #[test]
    fn parses_vcp_codes_from_numbers_and_strings() {
        assert_eq!(parse_vcp_code(&json!(15)), Some(0x0f));
        assert_eq!(parse_vcp_code(&json!(256)), None);
        assert_eq!(parse_vcp_code(&json!(-1)), None);
        assert_eq!(parse_vcp_code(&json!("0x0f")), Some(0x0f));
        assert_eq!(parse_vcp_code(&json!("0X12")), Some(0x12));
        assert_eq!(parse_vcp_code(&json!("0f")), Some(0x0f));
        assert_eq!(parse_vcp_code(&json!("18")), Some(18));
        assert_eq!(parse_vcp_code(&json!("")), None);
        assert_eq!(parse_vcp_code(&json!(null)), None);
    }

    #[test]
    fn standard_labels_and_formatting() {
        assert_eq!(standard_input_label(0x0f), "DisplayPort-1");
        assert_eq!(standard_input_label(0x11), "HDMI-1");
        assert_eq!(standard_input_label(0x12), "HDMI-2");
        assert_eq!(standard_input_label(0x1b), "USB-C");
        assert_eq!(standard_input_label(0x2a), "Input 0x2A");
        assert_eq!(format_vcp_code(0x0f), "0x0f");
    }

    #[test]
    fn cycles_inputs_and_wraps_around() {
        let inputs = vec![(0x0f, "DisplayPort-1".into()), (0x12, "HDMI-2".into())];
        assert_eq!(
            next_input_in_cycle(&inputs, Some(0x0f)),
            Some((0x12, "HDMI-2".into()))
        );
        assert_eq!(
            next_input_in_cycle(&inputs, Some(0x12)),
            Some((0x0f, "DisplayPort-1".into()))
        );
        assert_eq!(
            next_input_in_cycle(&inputs, None),
            Some((0x0f, "DisplayPort-1".into()))
        );
        assert_eq!(next_input_in_cycle(&[], Some(0x0f)), None);
        assert_eq!(
            next_input_in_cycle(&inputs[..1], Some(0x12)),
            Some((0x0f, "DisplayPort-1".into()))
        );
    }
}
