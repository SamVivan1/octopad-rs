//! The entity list: which domains are controllable, how a state becomes an
//! entity, and the on-disk cache shared with the Python app.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::config::Credentials;
use super::http::{Http, HttpError, Method, Request};
use crate::snapshot::HaEntity;
use crate::storage::{self, CorePaths};

/// Timeouts of `get_entities`: 5 s in the background, 8 s when asked.
pub const TIMEOUT_BACKGROUND: Duration = Duration::from_secs(5);
pub const TIMEOUT_FORCED: Duration = Duration::from_secs(8);

/// Services offered per domain; a domain not listed is not controllable.
pub const INTERACTIVE_SERVICES: &[(&str, &[&str])] = &[
    ("light", &["toggle", "turn_on", "turn_off"]),
    ("switch", &["toggle", "turn_on", "turn_off"]),
    ("group", &["toggle", "turn_on", "turn_off"]),
    ("input_boolean", &["toggle", "turn_on", "turn_off"]),
    ("fan", &["toggle", "turn_on", "turn_off", "set_percentage"]),
    (
        "cover",
        &[
            "toggle",
            "open_cover",
            "close_cover",
            "stop_cover",
            "set_cover_position",
        ],
    ),
    (
        "climate",
        &["toggle", "set_temperature", "set_hvac_mode", "set_fan_mode"],
    ),
    (
        "humidifier",
        &["toggle", "turn_on", "turn_off", "set_humidity"],
    ),
    ("water_heater", &["turn_on", "turn_off", "set_temperature"]),
    ("lock", &["lock", "unlock"]),
    (
        "vacuum",
        &[
            "start",
            "pause",
            "stop",
            "return_to_base",
            "locate",
            "toggle",
        ],
    ),
    (
        "media_player",
        &[
            "play_pause",
            "media_play",
            "media_pause",
            "media_next_track",
            "media_previous_track",
            "volume_up",
            "volume_down",
            "volume_mute",
            "volume_set",
            "toggle",
            "turn_on",
            "turn_off",
        ],
    ),
    ("remote", &["toggle", "turn_on", "turn_off", "send_command"]),
    ("scene", &["turn_on"]),
    ("script", &["turn_on"]),
    ("automation", &["trigger", "turn_on", "turn_off"]),
    ("button", &["press"]),
    ("input_button", &["press"]),
    ("timer", &["start", "pause", "cancel"]),
    ("number", &["set_value"]),
    ("input_number", &["set_value"]),
    ("select", &["select_option"]),
    ("input_select", &["select_option"]),
    ("text", &["set_value"]),
    ("siren", &["turn_on", "turn_off", "toggle"]),
    (
        "alarm_control_panel",
        &["disarm", "arm_home", "arm_away", "arm_night"],
    ),
    ("update", &["install"]),
    ("tts", &["speak"]),
];

const DEFAULT_SERVICE_OVERRIDES: &[(&str, &str)] = &[
    ("automation", "trigger"),
    ("button", "press"),
    ("input_button", "press"),
    ("scene", "turn_on"),
    ("script", "turn_on"),
    ("media_player", "play_pause"),
    ("cover", "toggle"),
    ("lock", "lock"),
    ("vacuum", "start"),
    ("timer", "start"),
    ("update", "install"),
    ("alarm_control_panel", "disarm"),
];

pub fn services_for(domain: &str) -> Option<&'static [&'static str]> {
    INTERACTIVE_SERVICES
        .iter()
        .find(|(name, _)| *name == domain)
        .map(|(_, services)| *services)
}

fn default_service(domain: &str, services: &[&str]) -> String {
    if let Some((_, service)) = DEFAULT_SERVICE_OVERRIDES
        .iter()
        .find(|(name, _)| *name == domain)
    {
        return (*service).to_string();
    }
    if services.contains(&"toggle") {
        "toggle".into()
    } else {
        services.first().copied().unwrap_or_default().to_string()
    }
}

fn domain_of(entity_id: &str) -> &str {
    entity_id
        .split_once('.')
        .map_or("unknown", |(domain, _)| domain)
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_string)
}

/// Visual tone for an entity's live state indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HaTone {
    Active,
    Inactive,
    Unavailable,
}

/// Colour tone corresponding to the entity's current state.
pub fn tone(entity: &HaEntity) -> HaTone {
    let Some(state) = entity.state.as_deref() else {
        return HaTone::Unavailable;
    };
    let lower = state.to_ascii_lowercase();
    if lower == "unavailable" || lower == "unknown" {
        return HaTone::Unavailable;
    }
    if lower.starts_with("armed")
        || matches!(
            lower.as_str(),
            "on" | "open"
                | "opening"
                | "playing"
                | "unlocked"
                | "heat"
                | "cool"
                | "heat_cool"
                | "auto"
                | "dry"
                | "fan_only"
                | "cleaning"
                | "active"
                | "home"
        )
    {
        HaTone::Active
    } else {
        HaTone::Inactive
    }
}

fn title_state(state: &str) -> String {
    let spaced = state.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Human-readable status text for key cards, e.g. `"On · 75%"` or `"Unavailable"`.
pub fn status_text(entity: &HaEntity) -> Option<String> {
    let state = entity.state.as_deref()?;
    let lower = state.to_ascii_lowercase();
    if lower == "unavailable" || lower == "unknown" {
        return Some("Unavailable".into());
    }
    let label = title_state(state);
    match entity.detail.as_deref().filter(|d| !d.is_empty()) {
        Some(detail) => Some(format!("{label} · {detail}")),
        None => Some(label),
    }
}

fn format_temp(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value:.1}")
    }
}

fn detail(domain: &str, state: Option<&str>, attrs: Option<&Value>) -> Option<String> {
    let attr = |key: &str| attrs.and_then(|a| a.get(key));
    match domain {
        "light" if state == Some("on") => {
            let b = attr("brightness")?.as_f64()?;
            Some(format!("{}%", (b / 255.0 * 100.0).round() as i64))
        }
        "fan" => {
            let pct = attr("percentage")?.as_f64()?;
            Some(format!("{}%", pct.round() as i64))
        }
        "cover" => {
            let pos = attr("current_position")?.as_f64()?;
            Some(format!("{}%", pos.round() as i64))
        }
        "climate" | "water_heater" => {
            let current = attr("current_temperature")?.as_f64()?;
            match attr("temperature").and_then(Value::as_f64) {
                Some(target) => Some(format!(
                    "{}° → {}°",
                    format_temp(current),
                    format_temp(target)
                )),
                None => Some(format!("{}°", format_temp(current))),
            }
        }
        "humidifier" => {
            let h = attr("humidity")?.as_f64()?;
            Some(format!("{}%", h.round() as i64))
        }
        "media_player" => {
            let vol = attr("volume_level")?.as_f64()?;
            Some(format!("vol {}%", (vol * 100.0).round() as i64))
        }
        _ => None,
    }
}

/// Attach services, icon and default service; entities of a domain that cannot
/// be controlled are dropped. Input is a list of loose JSON objects (a cache
/// file or the parsed states), as in `decorate_entities`.
pub fn decorate(entities: &[Value]) -> Vec<HaEntity> {
    entities
        .iter()
        .filter_map(|entity| {
            let entity_id = entity
                .get("entity_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let domain = text(entity.get("domain"))
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| domain_of(entity_id).to_string());
            let services = services_for(&domain)?;
            Some(HaEntity {
                entity_id: entity_id.to_string(),
                friendly_name: text(entity.get("friendly_name"))
                    .unwrap_or_else(|| entity_id.to_string()),
                state: text(entity.get("state")),
                icon: text(entity.get("icon")),
                default_service: default_service(&domain, services),
                services: services.iter().map(|s| (*s).to_string()).collect(),
                domain,
                detail: text(entity.get("detail")),
            })
        })
        .collect()
}

/// `GET /api/states` body -> controllable entities sorted by domain, then
/// friendly name (case-insensitive).
pub fn parse_states(body: &[u8]) -> Result<Vec<HaEntity>, String> {
    let states: Vec<Value> = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let mut parsed: Vec<Value> = states
        .iter()
        .filter_map(|state| {
            let entity_id = state.get("entity_id").and_then(Value::as_str).unwrap_or("");
            let domain = domain_of(entity_id);
            services_for(domain)?;
            let attrs = state.get("attributes");
            let attr = |key: &str| attrs.and_then(|a| a.get(key));
            let state_str = state.get("state").and_then(Value::as_str);
            Some(serde_json::json!({
                "entity_id": entity_id,
                "domain": domain,
                "friendly_name": text(attr("friendly_name")).unwrap_or_else(|| entity_id.to_string()),
                "state": state.get("state"),
                "icon": attr("icon"),
                "detail": detail(domain, state_str, attrs),
            }))
        })
        .collect();
    parsed.sort_by_key(|entity| {
        (
            text(entity.get("domain")).unwrap_or_default(),
            text(entity.get("friendly_name"))
                .unwrap_or_default()
                .to_lowercase(),
        )
    });
    Ok(decorate(&parsed))
}

/// Ask Home Assistant for its entities.
pub fn fetch(http: &dyn Http, creds: &Credentials, forced: bool) -> Result<Vec<HaEntity>, String> {
    let url = format!("{}/api/states", creds.url);
    let response = http
        .send(Request {
            method: Method::Get,
            url: &url,
            bearer: Some(&creds.token),
            headers: &[],
            body: None,
            https_only: false,
            user_agent: None,
            timeout: if forced {
                TIMEOUT_FORCED
            } else {
                TIMEOUT_BACKGROUND
            },
        })
        .map_err(|error| match error {
            HttpError::Timeout => "timed out".to_string(),
            other => other.to_string(),
        })?;
    if response.status != 200 {
        return Err(format!("HTTP {}", response.status));
    }
    parse_states(&response.body)
}

/// The cached entities, if the cache was written for this URL.
pub fn load_cache(paths: &CorePaths, url: &str) -> Vec<HaEntity> {
    let Ok(text) = std::fs::read_to_string(paths.ha_entities_file()) else {
        return Vec::new();
    };
    let Ok(cache) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    if let Some(cached_url) = cache.get("url").and_then(Value::as_str)
        && !cached_url.is_empty()
        && cached_url != url.trim_end_matches('/')
    {
        return Vec::new();
    }
    let loose: Vec<Value> = cache
        .get("entities")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|e| e.is_object()).cloned().collect())
        .unwrap_or_default();
    decorate(&loose)
}

/// `{saved_at, url, entities}`, the shape the Python app reads.
pub fn save_cache(paths: &CorePaths, url: &str, entities: &[HaEntity]) {
    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let value = serde_json::json!({
        "saved_at": saved_at,
        "url": url.trim_end_matches('/'),
        "entities": entities,
    });
    // A cache that cannot be written only costs a refetch.
    let _ = storage::write_json(&paths.ha_entities_file(), &value);
}

pub fn clear_cache(paths: &CorePaths) {
    let _ = std::fs::remove_file(paths.ha_entities_file());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ha::http::fake::FakeHttp;

    const STATES: &str = r#"[
        {"entity_id":"light.kitchen","state":"on","attributes":{"friendly_name":"Kitchen","icon":"mdi:lamp"}},
        {"entity_id":"sensor.temp","state":"21","attributes":{"friendly_name":"Temp"}},
        {"entity_id":"light.attic","state":"off","attributes":{}},
        {"entity_id":"script.movie","state":"off","attributes":{"friendly_name":"movie night"}},
        {"entity_id":"cover.garage","state":"closed","attributes":{"friendly_name":"Garage"}}
    ]"#;

    fn dir(tag: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("octopad-ha-ent-{tag}-{stamp}"))
    }

    #[test]
    fn states_are_filtered_sorted_and_decorated() {
        let list = parse_states(STATES.as_bytes()).unwrap();
        let ids: Vec<&str> = list.iter().map(|e| e.entity_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "cover.garage",
                "light.kitchen",
                "light.attic",
                "script.movie"
            ],
            "sensors are dropped; sorted by domain then lower-cased friendly name (the id stands in when there is none)"
        );
        let attic = &list[2];
        assert_eq!(attic.friendly_name, "light.attic", "falls back to the id");
        assert_eq!(attic.default_service, "toggle");
        assert_eq!(attic.services, ["toggle", "turn_on", "turn_off"]);
        assert_eq!(list[0].default_service, "toggle");
        assert_eq!(list[3].default_service, "turn_on");
        assert_eq!(list[1].icon.as_deref(), Some("mdi:lamp"));
    }

    #[test]
    fn default_services_follow_the_python_table() {
        for (domain, expected) in [
            ("lock", "lock"),
            ("button", "press"),
            ("media_player", "play_pause"),
            ("number", "set_value"),
            ("fan", "toggle"),
            ("alarm_control_panel", "disarm"),
        ] {
            let services = services_for(domain).unwrap();
            assert_eq!(default_service(domain, services), expected, "{domain}");
        }
        assert!(services_for("sensor").is_none());
    }

    #[test]
    fn fetch_uses_the_states_endpoint_and_the_timeouts() {
        let http = FakeHttp::default();
        http.reply(200, STATES).reply(200, STATES).reply(401, "");
        let creds = Credentials::new("http://ha:8123/", "tok");
        assert_eq!(fetch(&http, &creds, false).unwrap().len(), 4);
        assert_eq!(fetch(&http, &creds, true).unwrap().len(), 4);
        assert_eq!(fetch(&http, &creds, true), Err("HTTP 401".to_string()));
        let seen = http.seen();
        assert_eq!(seen[0].url, "http://ha:8123/api/states");
        assert_eq!(seen[0].timeout, TIMEOUT_BACKGROUND);
        assert_eq!(seen[1].timeout, TIMEOUT_FORCED);
    }

    #[test]
    fn the_cache_has_the_python_shape_and_follows_the_url() {
        let paths = CorePaths::at(dir("cache"));
        let list = parse_states(STATES.as_bytes()).unwrap();
        save_cache(&paths, "http://ha:8123/", &list);
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(paths.ha_entities_file()).unwrap())
                .unwrap();
        assert!(raw["saved_at"].as_u64().unwrap() > 0);
        assert_eq!(raw["url"], "http://ha:8123");
        assert_eq!(raw["entities"][0]["entity_id"], "cover.garage");
        assert_eq!(raw["entities"][0]["default_service"], "toggle");

        assert_eq!(load_cache(&paths, "http://ha:8123"), list);
        assert!(
            load_cache(&paths, "http://other:8123").is_empty(),
            "a cache for another server is ignored"
        );
        clear_cache(&paths);
        assert!(load_cache(&paths, "http://ha:8123").is_empty());
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn bad_bodies_are_errors_not_panics() {
        assert!(parse_states(b"not json").is_err());
        assert!(parse_states(b"{}").is_err());
    }

    #[test]
    fn live_state_detail_tone_and_status_text() {
        let body = r#"[
            {"entity_id":"light.desk","state":"on","attributes":{"friendly_name":"Desk","brightness":128}},
            {"entity_id":"light.hall","state":"off","attributes":{"friendly_name":"Hall","brightness":128}},
            {"entity_id":"climate.room","state":"heat","attributes":{"friendly_name":"Room","current_temperature":21.5,"temperature":23}},
            {"entity_id":"cover.blind","state":"open","attributes":{"friendly_name":"Blind","current_position":65}},
            {"entity_id":"fan.ceiling","state":"on","attributes":{"friendly_name":"Fan","percentage":50}},
            {"entity_id":"humidifier.bed","state":"on","attributes":{"friendly_name":"Humidifier","humidity":45}},
            {"entity_id":"media_player.tv","state":"playing","attributes":{"friendly_name":"TV","volume_level":0.3}},
            {"entity_id":"alarm_control_panel.home","state":"armed_away","attributes":{"friendly_name":"Alarm"}},
            {"entity_id":"switch.dead","state":"unavailable","attributes":{"friendly_name":"Dead"}}
        ]"#;
        let list = parse_states(body.as_bytes()).unwrap();
        let find = |id: &str| list.iter().find(|e| e.entity_id == id).unwrap();

        assert_eq!(find("light.desk").detail.as_deref(), Some("50%"));
        assert_eq!(status_text(find("light.desk")).as_deref(), Some("On · 50%"));
        assert_eq!(tone(find("light.desk")), HaTone::Active);

        assert_eq!(find("light.hall").detail, None);
        assert_eq!(status_text(find("light.hall")).as_deref(), Some("Off"));
        assert_eq!(tone(find("light.hall")), HaTone::Inactive);

        assert_eq!(find("climate.room").detail.as_deref(), Some("21.5° → 23°"));
        assert_eq!(
            status_text(find("climate.room")).as_deref(),
            Some("Heat · 21.5° → 23°")
        );
        assert_eq!(tone(find("climate.room")), HaTone::Active);

        assert_eq!(find("cover.blind").detail.as_deref(), Some("65%"));
        assert_eq!(
            status_text(find("cover.blind")).as_deref(),
            Some("Open · 65%")
        );
        assert_eq!(tone(find("cover.blind")), HaTone::Active);

        assert_eq!(find("fan.ceiling").detail.as_deref(), Some("50%"));
        assert_eq!(find("humidifier.bed").detail.as_deref(), Some("45%"));
        assert_eq!(find("media_player.tv").detail.as_deref(), Some("vol 30%"));

        assert_eq!(tone(find("alarm_control_panel.home")), HaTone::Active);
        assert_eq!(
            status_text(find("alarm_control_panel.home")).as_deref(),
            Some("Armed away")
        );

        assert_eq!(tone(find("switch.dead")), HaTone::Unavailable);
        assert_eq!(
            status_text(find("switch.dead")).as_deref(),
            Some("Unavailable")
        );

        let paths = CorePaths::at(dir("cache-detail"));
        save_cache(&paths, "http://ha:8123", &list);
        let reloaded = load_cache(&paths, "http://ha:8123");
        let desk = reloaded
            .iter()
            .find(|e| e.entity_id == "light.desk")
            .unwrap();
        assert_eq!(desk.detail.as_deref(), Some("50%"));
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
