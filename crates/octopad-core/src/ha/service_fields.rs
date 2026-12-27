//! Structured service-data catalogue for Home Assistant service calls.
//!
//! Action payloads store these parameters inside the `data` JSON object, which
//! `ha::client::call_service` merges with `entity_id`.

use serde_json::{Map, Value, json};

use crate::config::Action;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldType {
    Integer { min: i64, max: i64 },
    Number { min: f64, max: f64 },
    Text,
    Rgb,
    Bool,
    Choice(&'static [&'static str]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServiceField {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldType,
    pub required: bool,
}

const LIGHT_FIELDS: &[ServiceField] = &[
    ServiceField {
        key: "brightness_pct",
        label: "Brightness (%)",
        kind: FieldType::Integer { min: 0, max: 100 },
        required: false,
    },
    ServiceField {
        key: "color_temp_kelvin",
        label: "Colour temperature (K)",
        kind: FieldType::Integer {
            min: 1000,
            max: 12000,
        },
        required: false,
    },
    ServiceField {
        key: "rgb_color",
        label: "Colour (R,G,B)",
        kind: FieldType::Rgb,
        required: false,
    },
    ServiceField {
        key: "transition",
        label: "Transition (s)",
        kind: FieldType::Number {
            min: 0.0,
            max: 300.0,
        },
        required: false,
    },
];

const FAN_SET_PERCENTAGE: &[ServiceField] = &[ServiceField {
    key: "percentage",
    label: "Percentage (%)",
    kind: FieldType::Integer { min: 0, max: 100 },
    required: true,
}];

const FAN_TURN_ON: &[ServiceField] = &[ServiceField {
    key: "percentage",
    label: "Percentage (%)",
    kind: FieldType::Integer { min: 0, max: 100 },
    required: false,
}];

const COVER_POSITION: &[ServiceField] = &[ServiceField {
    key: "position",
    label: "Position (%)",
    kind: FieldType::Integer { min: 0, max: 100 },
    required: true,
}];

const CLIMATE_TEMPERATURE: &[ServiceField] = &[ServiceField {
    key: "temperature",
    label: "Temperature",
    kind: FieldType::Number {
        min: -50.0,
        max: 100.0,
    },
    required: true,
}];

const HVAC_MODES: &[&str] = &[
    "off",
    "heat",
    "cool",
    "heat_cool",
    "auto",
    "dry",
    "fan_only",
];

const CLIMATE_HVAC_MODE: &[ServiceField] = &[ServiceField {
    key: "hvac_mode",
    label: "HVAC mode",
    kind: FieldType::Choice(HVAC_MODES),
    required: true,
}];

const CLIMATE_FAN_MODE: &[ServiceField] = &[ServiceField {
    key: "fan_mode",
    label: "Fan mode",
    kind: FieldType::Text,
    required: true,
}];

const HUMIDIFIER_HUMIDITY: &[ServiceField] = &[ServiceField {
    key: "humidity",
    label: "Humidity (%)",
    kind: FieldType::Integer { min: 0, max: 100 },
    required: true,
}];

const WATER_HEATER_TEMPERATURE: &[ServiceField] = &[ServiceField {
    key: "temperature",
    label: "Temperature",
    kind: FieldType::Number {
        min: -50.0,
        max: 150.0,
    },
    required: true,
}];

const MEDIA_VOLUME_SET: &[ServiceField] = &[ServiceField {
    key: "volume_level",
    label: "Volume (0 to 1)",
    kind: FieldType::Number { min: 0.0, max: 1.0 },
    required: true,
}];

const MEDIA_VOLUME_MUTE: &[ServiceField] = &[ServiceField {
    key: "is_volume_muted",
    label: "Muted",
    kind: FieldType::Bool,
    required: true,
}];

const NUMBER_VALUE: &[ServiceField] = &[ServiceField {
    key: "value",
    label: "Value",
    kind: FieldType::Number {
        min: f64::MIN,
        max: f64::MAX,
    },
    required: true,
}];

const TEXT_VALUE: &[ServiceField] = &[ServiceField {
    key: "value",
    label: "Value",
    kind: FieldType::Text,
    required: true,
}];

const SELECT_OPTION: &[ServiceField] = &[ServiceField {
    key: "option",
    label: "Option",
    kind: FieldType::Text,
    required: true,
}];

const REMOTE_COMMAND: &[ServiceField] = &[ServiceField {
    key: "command",
    label: "Command",
    kind: FieldType::Text,
    required: true,
}];

const TTS_SPEAK: &[ServiceField] = &[
    ServiceField {
        key: "message",
        label: "Message",
        kind: FieldType::Text,
        required: true,
    },
    ServiceField {
        key: "media_player_entity_id",
        label: "Media player entity id",
        kind: FieldType::Text,
        required: true,
    },
    ServiceField {
        key: "language",
        label: "Language",
        kind: FieldType::Text,
        required: false,
    },
];

const ALARM_CODE: &[ServiceField] = &[ServiceField {
    key: "code",
    label: "Code",
    kind: FieldType::Text,
    required: false,
}];

/// Structured parameter definitions for a Home Assistant domain + service pair.
pub fn fields_for(domain: &str, service: &str) -> &'static [ServiceField] {
    match (domain, service) {
        ("light", "turn_on") | ("light", "toggle") => LIGHT_FIELDS,
        ("fan", "set_percentage") => FAN_SET_PERCENTAGE,
        ("fan", "turn_on") => FAN_TURN_ON,
        ("cover", "set_cover_position") => COVER_POSITION,
        ("climate", "set_temperature") => CLIMATE_TEMPERATURE,
        ("climate", "set_hvac_mode") => CLIMATE_HVAC_MODE,
        ("climate", "set_fan_mode") => CLIMATE_FAN_MODE,
        ("humidifier", "set_humidity") => HUMIDIFIER_HUMIDITY,
        ("water_heater", "set_temperature") => WATER_HEATER_TEMPERATURE,
        ("media_player", "volume_set") => MEDIA_VOLUME_SET,
        ("media_player", "volume_mute") => MEDIA_VOLUME_MUTE,
        ("number", "set_value") | ("input_number", "set_value") => NUMBER_VALUE,
        ("text", "set_value") => TEXT_VALUE,
        ("select", "select_option") | ("input_select", "select_option") => SELECT_OPTION,
        ("remote", "send_command") => REMOTE_COMMAND,
        ("tts", "speak") => TTS_SPEAK,
        ("alarm_control_panel", "disarm")
        | ("alarm_control_panel", "arm_home")
        | ("alarm_control_panel", "arm_away")
        | ("alarm_control_panel", "arm_night") => ALARM_CODE,
        _ => &[],
    }
}

/// Convert user input text into a JSON value for `field`, or `Ok(None)` when
/// blank (meaning remove the key from `data`).
pub fn encode(field: &ServiceField, text: &str) -> Result<Option<Value>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match field.kind {
        FieldType::Integer { min, max } => {
            let parsed = trimmed
                .parse::<f64>()
                .map_err(|_| format!("Use a whole number from {min} to {max}"))?;
            if !parsed.is_finite() || parsed.fract() != 0.0 {
                return Err(format!("Use a whole number from {min} to {max}"));
            }
            let int_val = parsed as i64;
            if int_val < min || int_val > max {
                return Err(format!("Use a whole number from {min} to {max}"));
            }
            Ok(Some(json!(int_val)))
        }
        FieldType::Number { min, max } => {
            let parsed = trimmed
                .parse::<f64>()
                .map_err(|_| format_number_range(min, max))?;
            if !parsed.is_finite() || parsed < min || parsed > max {
                return Err(format_number_range(min, max));
            }
            if parsed.fract() == 0.0 && parsed >= i64::MIN as f64 && parsed <= i64::MAX as f64 {
                Ok(Some(json!(parsed as i64)))
            } else {
                Ok(Some(json!(parsed)))
            }
        }
        FieldType::Rgb => {
            let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
            if parts.len() != 3 {
                return Err("Use three numbers from 0 to 255, e.g. 255,120,40".into());
            }
            let mut rgb = Vec::with_capacity(3);
            for part in parts {
                let n = part
                    .parse::<u16>()
                    .map_err(|_| "Use three numbers from 0 to 255, e.g. 255,120,40".to_string())?;
                if n > 255 {
                    return Err("Use three numbers from 0 to 255, e.g. 255,120,40".into());
                }
                rgb.push(json!(n));
            }
            Ok(Some(Value::Array(rgb)))
        }
        FieldType::Bool => match trimmed.to_ascii_lowercase().as_str() {
            "true" => Ok(Some(json!(true))),
            "false" => Ok(Some(json!(false))),
            _ => Err("Use true or false".into()),
        },
        FieldType::Choice(choices) => {
            if choices.contains(&trimmed) {
                Ok(Some(json!(trimmed)))
            } else {
                Err(format!("Choose one of: {}", choices.join(", ")))
            }
        }
        FieldType::Text => Ok(Some(json!(text))),
    }
}

fn format_number_range(min: f64, max: f64) -> String {
    if min == f64::MIN && max == f64::MAX {
        "Enter a number".into()
    } else {
        format!("Use a number from {min} to {max}")
    }
}

/// Format a stored JSON value for editing in the form input.
pub fn display(field: &ServiceField, value: &Value) -> String {
    match field.kind {
        FieldType::Integer { .. } => {
            if let Some(i) = value.as_i64() {
                i.to_string()
            } else if let Some(f) = value.as_f64() {
                if f.is_finite() && f.fract() == 0.0 {
                    (f as i64).to_string()
                } else {
                    f.to_string()
                }
            } else {
                String::new()
            }
        }
        FieldType::Number { .. } => {
            if let Some(i) = value.as_i64() {
                i.to_string()
            } else if let Some(f) = value.as_f64() {
                if f.is_finite() && f.fract() == 0.0 {
                    (f as i64).to_string()
                } else {
                    f.to_string()
                }
            } else {
                String::new()
            }
        }
        FieldType::Rgb => value
            .as_array()
            .filter(|arr| arr.len() == 3)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n.to_string()))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .filter(|s| s.split(',').count() == 3)
            .unwrap_or_default(),
        FieldType::Bool => value
            .as_bool()
            .map(|b| if b { "true" } else { "false" }.to_string())
            .unwrap_or_default(),
        FieldType::Choice(_) | FieldType::Text => value.as_str().unwrap_or_default().to_string(),
    }
}

/// Set or remove a single key inside `action.fields["data"]`.
/// Creates the `data` object when missing and removes `data` when empty.
pub fn set_data(action: &mut Action, key: &str, value: Option<Value>) {
    match value {
        Some(v) => {
            if !action.fields.get("data").is_some_and(Value::is_object) {
                action
                    .fields
                    .insert("data".into(), Value::Object(Map::new()));
            }
            if let Some(Value::Object(map)) = action.fields.get_mut("data") {
                map.insert(key.to_string(), v);
            }
        }
        None => {
            let empty = if let Some(Value::Object(map)) = action.fields.get_mut("data") {
                map.remove(key);
                map.is_empty()
            } else {
                false
            };
            if empty {
                action.fields.remove("data");
            }
        }
    }
}

/// Pretty JSON representation of `action.fields["data"]`, or empty string.
pub fn data_text(action: &Action) -> String {
    match action.fields.get("data") {
        Some(Value::Object(map)) if !map.is_empty() => {
            serde_json::to_string_pretty(&Value::Object(map.clone())).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Parse the raw JSON editor text into an optional object map.
pub fn parse_data_text(text: &str) -> Result<Option<Map<String, Value>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed: Value = serde_json::from_str(trimmed)
        .map_err(|_| r#"Enter a JSON object, e.g. {"brightness_pct": 40}"#.to_string())?;
    match parsed {
        Value::Object(map) => Ok(Some(map)),
        _ => Err(r#"Enter a JSON object, e.g. {"brightness_pct": 40}"#.into()),
    }
}

/// Labels of required fields that are currently absent or empty in `data`.
pub fn missing_required(action: &Action, domain: &str, service: &str) -> Vec<&'static str> {
    let data = action.fields.get("data").and_then(Value::as_object);
    fields_for(domain, service)
        .iter()
        .filter(|field| field.required)
        .filter(|field| match data.and_then(|map| map.get(field.key)) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.trim().is_empty(),
            _ => false,
        })
        .map(|field| field.label)
        .collect()
}

/// Resolve the action's domain from `domain` or from the prefix of `entityId` / `entity_id`.
pub fn action_domain(action: &Action) -> String {
    let explicit = action.str_field("domain");
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    let entity_id = match action.str_field("entityId") {
        "" => action.str_field("entity_id"),
        id => id,
    };
    entity_id
        .split_once('.')
        .map_or_else(String::new, |(prefix, _)| prefix.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_display_round_trip() {
        let light = fields_for("light", "turn_on");
        let brightness = &light[0];
        let val = encode(brightness, "75").unwrap().unwrap();
        assert_eq!(val, json!(75));
        assert_eq!(display(brightness, &val), "75");
        assert_eq!(display(brightness, &json!(75.0)), "75");
        assert!(encode(brightness, "101").is_err());
        assert!(encode(brightness, "12.5").is_err());
        assert_eq!(encode(brightness, "   ").unwrap(), None);

        let rgb = &light[2];
        let val = encode(rgb, "255, 120, 40").unwrap().unwrap();
        assert_eq!(val, json!([255, 120, 40]));
        assert_eq!(display(rgb, &val), "255,120,40");
        assert!(encode(rgb, "255,300,0").is_err());
        assert!(encode(rgb, "1,2").is_err());

        let transition = &light[3];
        let val = encode(transition, "1.5").unwrap().unwrap();
        assert_eq!(val, json!(1.5));
        assert_eq!(display(transition, &val), "1.5");
        assert!(encode(transition, "301").is_err());

        let mute = &fields_for("media_player", "volume_mute")[0];
        assert_eq!(encode(mute, "true").unwrap(), Some(json!(true)));
        assert_eq!(display(mute, &json!(true)), "true");
        assert_eq!(display(mute, &json!(false)), "false");
        assert!(encode(mute, "yes").is_err());

        let hvac = &fields_for("climate", "set_hvac_mode")[0];
        assert_eq!(encode(hvac, "cool").unwrap(), Some(json!("cool")));
        assert_eq!(display(hvac, &json!("cool")), "cool");
        assert!(encode(hvac, "turbo").is_err());
    }

    #[test]
    fn set_data_creates_updates_and_cleans_up_empty_object() {
        let mut action = Action::new("home_assistant");
        assert_eq!(data_text(&action), "");
        set_data(&mut action, "brightness_pct", Some(json!(50)));
        assert_eq!(action.fields["data"], json!({"brightness_pct": 50}));
        assert!(data_text(&action).contains("50"));
        set_data(&mut action, "brightness_pct", None);
        assert!(!action.fields.contains_key("data"));
        assert_eq!(data_text(&action), "");
    }

    #[test]
    fn parse_data_text_accepts_only_objects_or_blank() {
        assert_eq!(parse_data_text("").unwrap(), None);
        assert_eq!(parse_data_text("  \n ").unwrap(), None);
        let map = parse_data_text(r#"{"brightness_pct": 40}"#)
            .unwrap()
            .unwrap();
        assert_eq!(map["brightness_pct"], json!(40));
        assert!(parse_data_text("[1, 2]").is_err());
        assert!(parse_data_text("not json").is_err());
    }

    #[test]
    fn missing_required_and_action_domain() {
        let mut action = Action::new("home_assistant").with("entityId", json!("tts.google"));
        assert_eq!(action_domain(&action), "tts");
        assert_eq!(
            missing_required(&action, "tts", "speak"),
            vec!["Message", "Media player entity id"]
        );
        set_data(&mut action, "message", Some(json!("Dinner is ready")));
        assert_eq!(
            missing_required(&action, "tts", "speak"),
            vec!["Media player entity id"]
        );
        set_data(
            &mut action,
            "media_player_entity_id",
            Some(json!("media_player.kitchen")),
        );
        assert!(missing_required(&action, "tts", "speak").is_empty());

        let with_domain = Action::new("home_assistant")
            .with("domain", json!("light"))
            .with("entityId", json!("switch.something"));
        assert_eq!(action_domain(&with_domain), "light");
    }

    #[test]
    fn catalogue_covers_required_services() {
        assert!(!fields_for("light", "turn_on").is_empty());
        assert!(!fields_for("light", "toggle").is_empty());
        assert!(fields_for("fan", "set_percentage")[0].required);
        assert!(!fields_for("fan", "turn_on")[0].required);
        assert!(fields_for("cover", "set_cover_position")[0].required);
        assert!(fields_for("climate", "set_temperature")[0].required);
        assert!(fields_for("climate", "set_hvac_mode")[0].required);
        assert!(fields_for("climate", "set_fan_mode")[0].required);
        assert!(fields_for("humidifier", "set_humidity")[0].required);
        assert!(fields_for("water_heater", "set_temperature")[0].required);
        assert!(fields_for("media_player", "volume_set")[0].required);
        assert!(fields_for("media_player", "volume_mute")[0].required);
        assert!(fields_for("number", "set_value")[0].required);
        assert!(fields_for("input_number", "set_value")[0].required);
        assert!(fields_for("text", "set_value")[0].required);
        assert!(fields_for("select", "select_option")[0].required);
        assert!(fields_for("input_select", "select_option")[0].required);
        assert!(fields_for("remote", "send_command")[0].required);
        assert_eq!(fields_for("tts", "speak").len(), 3);
        assert!(!fields_for("alarm_control_panel", "disarm")[0].required);
        assert!(fields_for("switch", "toggle").is_empty());
    }
}
