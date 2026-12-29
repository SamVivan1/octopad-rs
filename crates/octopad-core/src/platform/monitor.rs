//! Shared DDC/CI monitor helpers: VCP `0x60` (Input Source) labels, parsing
//! and cycling. Pure logic with no I/O so both Linux (`ddcutil`) and Windows
//! (`dxva2`) share identical rules and unit tests.

use serde_json::Value;

use crate::actions::MonitorInputOption;

/// MCCS Virtual Control Panel feature code for Input Source Select.
pub const VCP_INPUT_SOURCE: u8 = 0x60;
/// MCCS Virtual Control Panel feature code for Luminance / Brightness.
pub const VCP_BRIGHTNESS: u8 = 0x10;
/// MCCS Virtual Control Panel feature code for Contrast.
pub const VCP_CONTRAST: u8 = 0x12;

/// Continuous DDC/CI feature adjustable via `monitor_brightness`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonitorFeature {
    #[default]
    Brightness,
    Contrast,
}

impl MonitorFeature {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
        }
    }

    pub fn vcp_code(self) -> u8 {
        match self {
            Self::Brightness => VCP_BRIGHTNESS,
            Self::Contrast => VCP_CONTRAST,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Brightness => "Brightness",
            Self::Contrast => "Contrast",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "contrast" => Self::Contrast,
            _ => Self::Brightness,
        }
    }
}

/// Current and maximum raw values reported by a monitor for a continuous VCP
/// feature (`0x10` brightness, `0x12` contrast).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcpContinuous {
    pub current: u16,
    pub max: u16,
}

impl VcpContinuous {
    /// Normalize `current / max` to `0..=100%` with rounding.
    pub fn percent(self) -> u8 {
        if self.max == 0 {
            return self.current.min(100) as u8;
        }
        let scaled =
            (u32::from(self.current) * 100 + u32::from(self.max) / 2) / u32::from(self.max);
        scaled.min(100) as u8
    }

    /// Convert a `0..=100%` value back to the monitor's raw `0..=max` range.
    pub fn raw_for_percent(percent: u8, max: u16) -> u16 {
        let clamped = u32::from(percent.min(100));
        if max == 0 {
            return clamped as u16;
        }
        let raw = (clamped * u32::from(max) + 50) / 100;
        raw.min(u32::from(max)) as u16
    }
}

/// Adjustment mode for `monitor_brightness`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitorVcpMode {
    Step(i32),
    Set(u8),
    Cycle(Vec<u8>),
}

/// Apply a relative percentage delta and clamp safely to `0..=100`.
pub fn clamp_step_percent(current_pct: u8, delta: i32) -> u8 {
    (i32::from(current_pct.min(100)) + delta).clamp(0, 100) as u8
}

/// Pick the next preset percentage in a cycle list, matching `current_pct`
/// within a `<= 2%` tolerance to absorb rounding on non-100-max monitors.
pub fn next_preset_percent(presets: &[u8], current_pct: Option<u8>) -> Option<u8> {
    if presets.is_empty() {
        return None;
    }
    let first = presets[0].min(100);
    if presets.len() == 1 {
        return Some(first);
    }
    let next_idx = current_pct
        .and_then(|current| {
            let current = current.min(100);
            presets
                .iter()
                .position(|&preset| preset.min(100).abs_diff(current) <= 2)
        })
        .map_or(0, |pos| (pos + 1) % presets.len());
    Some(presets[next_idx].min(100))
}

/// Parse a JSON array of percentage presets (numbers or numeric strings),
/// clamping each entry to `0..=100`.
pub fn parse_percent_presets(action_val: Option<&Value>) -> Vec<u8> {
    let Some(items) = action_val.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::Number(n) => n.as_i64().map(|v| v.clamp(0, 100) as u8).or_else(|| {
                n.as_f64()
                    .filter(|f| f.is_finite())
                    .map(|f| f.round().clamp(0.0, 100.0) as u8)
            }),
            Value::String(s) => s
                .trim()
                .trim_end_matches('%')
                .trim()
                .parse::<i64>()
                .ok()
                .map(|v| v.clamp(0, 100) as u8),
            _ => None,
        })
        .collect()
}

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

    #[test]
    fn continuous_vcp_scales_percent_and_raw_ranges() {
        assert_eq!(
            VcpContinuous {
                current: 50,
                max: 100
            }
            .percent(),
            50
        );
        assert_eq!(
            VcpContinuous {
                current: 100,
                max: 200
            }
            .percent(),
            50
        );
        assert_eq!(
            VcpContinuous {
                current: 64,
                max: 255
            }
            .percent(),
            25
        );
        assert_eq!(
            VcpContinuous {
                current: 150,
                max: 100
            }
            .percent(),
            100
        );
        assert_eq!(
            VcpContinuous {
                current: 42,
                max: 0
            }
            .percent(),
            42
        );
        assert_eq!(VcpContinuous::raw_for_percent(50, 200), 100);
        assert_eq!(VcpContinuous::raw_for_percent(25, 255), 64);
        assert_eq!(VcpContinuous::raw_for_percent(120, 60), 60);
        assert_eq!(VcpContinuous::raw_for_percent(75, 0), 75);
    }

    #[test]
    fn monitor_feature_step_and_preset_cycling() {
        assert_eq!(MonitorFeature::parse("contrast"), MonitorFeature::Contrast);
        assert_eq!(
            MonitorFeature::parse("BRIGHTNESS"),
            MonitorFeature::Brightness
        );
        assert_eq!(MonitorFeature::parse("other"), MonitorFeature::Brightness);
        assert_eq!(MonitorFeature::Brightness.vcp_code(), 0x10);
        assert_eq!(MonitorFeature::Contrast.vcp_code(), 0x12);

        assert_eq!(clamp_step_percent(95, 10), 100);
        assert_eq!(clamp_step_percent(5, -10), 0);
        assert_eq!(clamp_step_percent(40, 15), 55);

        assert_eq!(next_preset_percent(&[], Some(20)), None);
        assert_eq!(next_preset_percent(&[50], Some(20)), Some(50));
        // Rounding tolerance <= 2%
        assert_eq!(next_preset_percent(&[20, 80], Some(22)), Some(80));
        assert_eq!(next_preset_percent(&[20, 80], Some(79)), Some(20));
        assert_eq!(next_preset_percent(&[20, 80], Some(50)), Some(20));
        assert_eq!(next_preset_percent(&[15, 50, 90], None), Some(15));

        assert_eq!(
            parse_percent_presets(Some(&json!([20, "80%", -5, 150, "bad"]))),
            vec![20, 80, 0, 100]
        );
        assert!(parse_percent_presets(None).is_empty());
    }
}
