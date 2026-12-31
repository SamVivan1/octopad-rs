//! Where the shared data lives on disk.
//!
//! The Rust application deliberately uses the same folder as the Python ones
//! (`%APPDATA%\OctoPad`), so a user can move between them without losing
//! settings, presets or the remembered pad serial number.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::{Config, normalize_value};
use crate::error::CoreError;

#[derive(Clone, Debug)]
pub struct CorePaths {
    /// `%APPDATA%\OctoPad` on Windows, `~/.config/octopad` elsewhere.
    pub data_dir: PathBuf,
}

impl CorePaths {
    /// The shared application data folder.
    pub fn shared() -> Self {
        Self {
            data_dir: crate::platform::data_dir(),
        }
    }

    /// A data folder of your own, used by tests and portable installs.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: dir.into(),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }

    pub fn preset_dir(&self) -> PathBuf {
        self.data_dir.join("presets")
    }

    pub fn pad_id_file(&self) -> PathBuf {
        self.data_dir.join("pad_usb_serial")
    }

    pub fn pad_ble_addr_file(&self) -> PathBuf {
        self.data_dir.join("pad_ble_addr")
    }

    pub fn ha_config_file(&self) -> PathBuf {
        self.data_dir.join("ha_config.json")
    }

    pub fn ha_entities_file(&self) -> PathBuf {
        self.data_dir.join("ha_entities_cache.json")
    }

    /// Window preferences that are not part of the shared configuration.
    pub fn ui_file(&self) -> PathBuf {
        self.data_dir.join("ui.json")
    }

    pub fn update_state_file(&self) -> PathBuf {
        self.data_dir.join("update.json")
    }
}

/// The saved light/dark choice; anything unreadable means "follow the system".
pub fn load_theme(paths: &CorePaths) -> crate::snapshot::ThemePref {
    std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("theme")?
                .as_str()
                .map(crate::snapshot::ThemePref::parse)
        })
        .unwrap_or_default()
}

pub fn save_theme(paths: &CorePaths, theme: crate::snapshot::ThemePref) -> Result<(), CoreError> {
    save_ui_value(paths, "theme", serde_json::json!(theme.as_str()))
}

/// Whether the editor's layer tab follows the pad; on unless the user turned
/// it off.
pub fn load_follow_pad(paths: &CorePaths) -> bool {
    std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("followPad")?.as_bool())
        .unwrap_or(true)
}

pub fn save_follow_pad(paths: &CorePaths, follow: bool) -> Result<(), CoreError> {
    save_ui_value(paths, "followPad", serde_json::json!(follow))
}

/// Whether the user dismissed the first-run welcome card in `ui.json`.
pub fn load_welcome_dismissed(paths: &CorePaths) -> bool {
    std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("welcomeDismissed")?.as_bool())
        .unwrap_or(false)
}

pub fn save_welcome_dismissed(paths: &CorePaths, dismissed: bool) -> Result<(), CoreError> {
    save_ui_value(paths, "welcomeDismissed", serde_json::json!(dismissed))
}

/// Machine-local monitor auto-switch settings from `ui.json`.
pub fn load_monitor_auto_switch(paths: &CorePaths) -> crate::snapshot::MonitorAutoSwitch {
    std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("monitorAutoSwitch").cloned())
        .and_then(|raw| serde_json::from_value(raw).ok())
        .unwrap_or_default()
}

pub fn save_monitor_auto_switch(
    paths: &CorePaths,
    config: &crate::snapshot::MonitorAutoSwitch,
) -> Result<(), CoreError> {
    let value = serde_json::to_value(config).map_err(|error| CoreError::Io {
        path: paths.ui_file(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, error),
    })?;
    save_ui_value(paths, "monitorAutoSwitch", value)
}

/// Machine-local on-screen HUD settings from `ui.json`.
pub fn load_hud_settings(paths: &CorePaths) -> crate::snapshot::HudSettings {
    std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("hud").cloned())
        .and_then(|raw| serde_json::from_value::<crate::snapshot::HudSettings>(raw).ok())
        .map(crate::snapshot::HudSettings::normalized)
        .unwrap_or_default()
}

pub fn save_hud_settings(
    paths: &CorePaths,
    settings: &crate::snapshot::HudSettings,
) -> Result<(), CoreError> {
    let value =
        serde_json::to_value(settings.clone().normalized()).map_err(|error| CoreError::Io {
            path: paths.ui_file(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        })?;
    save_ui_value(paths, "hud", value)
}

/// Set one key of `ui.json`, keeping the others.
fn save_ui_value(paths: &CorePaths, key: &str, value: serde_json::Value) -> Result<(), CoreError> {
    let mut object = std::fs::read_to_string(paths.ui_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    object[key] = value;
    let _ = std::fs::create_dir_all(&paths.data_dir);
    std::fs::write(paths.ui_file(), object.to_string()).map_err(|error| CoreError::Io {
        path: paths.ui_file(),
        source: error,
    })
}

/// Read the configuration, applying the defaults for anything missing.
///
/// A broken file is never fatal: the caller gets the factory configuration and
/// the problem is reported through [`Loaded::problems`].
pub fn load_config(paths: &CorePaths) -> Loaded {
    let path = paths.config_file();
    let mut problems = Vec::new();

    let stored = match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) => Some(value),
            Err(error) => {
                problems.push(format!("could not read {}: {error}", path.display()));
                None
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            problems.push(format!("could not read {}: {error}", path.display()));
            None
        }
    };

    let value = match stored {
        Some(serde_json::Value::Object(_)) => normalize_value(stored.unwrap()),
        Some(_) => {
            problems.push("stored config is not a JSON object; using defaults".into());
            normalize_value(serde_json::Value::Null)
        }
        None => normalize_value(serde_json::Value::Null),
    };

    Loaded {
        config: Config::from_value(&value).unwrap_or_default(),
        problems,
    }
}

pub struct Loaded {
    pub config: Config,
    pub problems: Vec<String>,
}

/// Write the configuration atomically (temporary file + rename).
pub fn save_config(paths: &CorePaths, config: &Config) -> Result<(), CoreError> {
    write_json(&paths.config_file(), &config.to_value())
}

/// Write the profile to a user-chosen file: same canonical JSON as
/// `config.json`, so the Python app reads it unchanged.
pub fn export_profile(path: &std::path::Path, config: &Config) -> Result<(), CoreError> {
    write_json(path, &config.to_value())
}

pub fn save_preset(
    paths: &CorePaths,
    name: &str,
    data: &serde_json::Value,
) -> Result<(), CoreError> {
    fs::create_dir_all(paths.preset_dir())
        .map_err(|error| CoreError::io(paths.preset_dir(), error))?;
    write_json(&preset_file(paths, name), data)
}

pub fn load_preset(paths: &CorePaths, name: &str) -> Option<serde_json::Value> {
    let text = fs::read_to_string(preset_file(paths, name)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.is_object().then_some(value)
}

pub fn delete_preset(paths: &CorePaths, name: &str) -> bool {
    fs::remove_file(preset_file(paths, name)).is_ok()
}

/// Names of the saved user presets, alphabetical.
pub fn list_presets(paths: &CorePaths) -> Vec<String> {
    let Ok(entries) = fs::read_dir(paths.preset_dir()) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().and_then(|ext| ext.to_str()) == Some("json"))
                .then(|| {
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::to_owned)
                })
                .flatten()
        })
        .collect();
    names.sort();
    names
}

pub fn preset_file(paths: &CorePaths, name: &str) -> PathBuf {
    paths
        .preset_dir()
        .join(format!("{}.json", preset_slug(name)))
}

/// Same slug rules as the Python app: lowercase, keep alphanumerics and
/// ` _-`, everything else becomes `-`, runs collapse, edges trimmed.
pub fn preset_slug(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() || ch == ' ' || ch == '_' || ch == '-' {
            cleaned.push(ch);
        } else {
            cleaned.push('-');
        }
    }

    let mut slug = String::with_capacity(cleaned.len());
    let mut in_run = false;
    for ch in cleaned.chars() {
        if ch == '-' || ch == '_' || ch == ' ' {
            if !in_run {
                slug.push('-');
                in_run = true;
            }
        } else {
            slug.push(ch);
            in_run = false;
        }
    }

    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "preset".into()
    } else {
        slug
    }
}

pub(crate) fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), CoreError> {
    write_json_with(path, value, false)
}

/// Like [`write_json`], and readable by the owner only where the platform has
/// POSIX permissions (for files that hold a token).
pub(crate) fn write_json_private(path: &Path, value: &serde_json::Value) -> Result<(), CoreError> {
    write_json_with(path, value, true)
}

fn write_json_with(path: &Path, value: &serde_json::Value, private: bool) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| CoreError::io(parent.to_path_buf(), error))?;
    }
    let text =
        serde_json::to_string_pretty(value).map_err(|error| CoreError::Json(error.to_string()))?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text).map_err(|error| CoreError::io(temporary.clone(), error))?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = private;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Windows refuses to replace in some situations; fall back to a
            // remove + rename, which is still atomic enough for one writer.
            let _ = fs::remove_file(path);
            fs::rename(&temporary, path).map_err(|error| CoreError::io(path.to_path_buf(), error))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "octopad-core-test-{tag}-{}",
            std::process::id() as u64
                ^ std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn missing_config_means_factory_defaults() {
        let paths = CorePaths::at(temp_dir("missing"));
        let loaded = load_config(&paths);
        assert!(loaded.problems.is_empty());
        assert_eq!(loaded.config, crate::config::default_config());
    }

    #[test]
    fn broken_config_falls_back_and_reports_the_problem() {
        let dir = temp_dir("broken");
        let paths = CorePaths::at(&dir);
        fs::write(paths.config_file(), "{not json").unwrap();
        let loaded = load_config(&paths);
        assert_eq!(loaded.problems.len(), 1);
        assert_eq!(loaded.config, crate::config::default_config());
    }

    #[test]
    fn config_round_trips_on_disk() {
        let paths = CorePaths::at(temp_dir("roundtrip"));
        let mut config = crate::config::default_config();
        config.modes[0].buttons[0].label = "Saved".into();
        config.active_preset = Some("desk".into());
        save_config(&paths, &config).expect("save");

        let loaded = load_config(&paths);
        assert_eq!(loaded.config.modes[0].buttons[0].label, "Saved");
        assert_eq!(loaded.config.active_preset.as_deref(), Some("desk"));
        // Pretty-printed, like the Python writer.
        let text = fs::read_to_string(paths.config_file()).unwrap();
        assert!(text.contains("\n  \"schemaVersion\""));
    }

    #[test]
    fn presets_are_slugged_and_listed() {
        let paths = CorePaths::at(temp_dir("presets"));
        assert_eq!(preset_slug("My Preset!"), "my-preset");
        assert_eq!(preset_slug("  "), "preset");
        assert_eq!(preset_slug("a__b"), "a-b");

        save_preset(&paths, "Work Setup", &serde_json::json!({"ok": true})).expect("save");
        assert_eq!(list_presets(&paths), vec!["work-setup".to_string()]);
        assert!(load_preset(&paths, "Work Setup").is_some());
        assert!(delete_preset(&paths, "Work Setup"));
        assert!(!delete_preset(&paths, "Work Setup"));
        assert!(list_presets(&paths).is_empty());
    }

    #[test]
    fn monitor_auto_switch_round_trips_in_ui_json() {
        use crate::snapshot::{MonitorAutoSwitch, MonitorAutoTrigger};

        let paths = CorePaths::at(temp_dir("monitor-auto"));
        assert_eq!(
            load_monitor_auto_switch(&paths),
            MonitorAutoSwitch::default()
        );
        let config = MonitorAutoSwitch {
            enabled: true,
            trigger: MonitorAutoTrigger::OnUsbDisconnect,
            monitor_id: Some("GBT:GS27FA".into()),
            target_input: Some(0x0f),
            target_label: Some("DisplayPort-1".into()),
        };
        save_monitor_auto_switch(&paths, &config).expect("save");
        assert_eq!(load_monitor_auto_switch(&paths), config);
        assert!(
            !paths.config_file().exists(),
            "machine-local setting must not touch config.json"
        );
    }

    #[test]
    fn hud_settings_round_trip_and_clamp_in_ui_json() {
        use crate::snapshot::{HudPosition, HudSettings};

        let paths = CorePaths::at(temp_dir("hud-settings"));
        assert_eq!(load_hud_settings(&paths), HudSettings::default());
        let raw = HudSettings {
            osd_enabled: false,
            cheat_sheet_on_layer_switch: true,
            position: HudPosition::TopCenter,
            osd_duration_ms: 50,
            cheat_sheet_duration_ms: 99_999,
        };
        save_hud_settings(&paths, &raw).expect("save");
        let loaded = load_hud_settings(&paths);
        assert!(!loaded.osd_enabled);
        assert!(loaded.cheat_sheet_on_layer_switch);
        assert_eq!(loaded.position, HudPosition::TopCenter);
        assert_eq!(loaded.osd_duration_ms, 500);
        assert_eq!(loaded.cheat_sheet_duration_ms, 15_000);
        assert!(
            !paths.config_file().exists(),
            "machine-local HUD setting must not touch config.json"
        );
    }
}
