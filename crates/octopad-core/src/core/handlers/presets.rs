//! Built-in and user presets.

use crate::command::Command;
use crate::config::{self, Config, normalize_value};
use crate::event::{Event, HudKind, Level};
use crate::storage::{self};

use crate::core::state::AppState;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::ApplyBuiltInPreset { id } => {
            let value = config::apply_builtin_preset(&id);
            if let Some(config) = Config::from_value(&value) {
                let display = config::BUILT_IN_PRESETS
                    .iter()
                    .find(|(preset_id, _, _)| *preset_id == id)
                    .map(|(_, name, _)| *name)
                    .unwrap_or(id.as_str())
                    .to_string();
                state.replace_config(config, "built-in preset");
                state.active_preset = None;
                events.push(Event::toast(
                    Level::Info,
                    "Built-in preset applied - save to keep it",
                ));
                events.push(Event::hud(
                    HudKind::Preset,
                    "Preset",
                    display,
                    Some(crate::core::mode_id(state.mode_index)),
                ));
            }
        }
        Command::SavePreset { name, overwrite } => {
            let preset_name = if name.trim().is_empty() && overwrite {
                state.active_preset.clone()
            } else {
                Some(storage::preset_slug(&name))
            };
            let Some(preset_name) = preset_name else {
                events.push(Event::failed("A preset needs a name"));
                return events;
            };
            let mut snapshot = state.config.to_value();
            if let Some(object) = snapshot.as_object_mut() {
                object.remove("activePreset");
                object.remove("hostSlot");
            }
            match storage::save_preset(&state.paths, &preset_name, &snapshot) {
                Ok(()) => {
                    *state.preset_cache.borrow_mut() = None;
                    state.active_preset = Some(preset_name.clone());
                    state.config.active_preset = Some(preset_name);
                    if let Err(error) = storage::save_config(&state.paths, &state.config) {
                        events.push(Event::failed(error.to_string()));
                    }
                    state.mark_saved();
                    state.user_presets = storage::list_presets(&state.paths);
                    events.push(Event::toast(Level::Success, "Preset saved"));
                }
                Err(error) => events.push(Event::failed(error.to_string())),
            }
        }
        Command::ApplyUserPreset { name } => match storage::load_preset(&state.paths, &name) {
            Some(value) => {
                let mut value = normalize_value(value);
                if let Some(object) = value.as_object_mut() {
                    object.insert("activePreset".into(), serde_json::json!(name));
                }
                if let Some(config) = Config::from_value(&value) {
                    state.replace_config(config, "user preset");
                    state.active_preset = Some(name.clone());
                    state.config.active_preset = Some(name.clone());
                    events.push(Event::toast(Level::Info, "Preset loaded - save to keep it"));
                    events.push(Event::hud(
                        HudKind::Preset,
                        "Preset",
                        name,
                        Some(crate::core::mode_id(state.mode_index)),
                    ));
                }
            }
            None => events.push(Event::failed(format!("Preset '{name}' not found"))),
        },
        Command::DeleteUserPreset { name } => {
            if storage::delete_preset(&state.paths, &name) {
                *state.preset_cache.borrow_mut() = None;
                state.user_presets = storage::list_presets(&state.paths);
                if state.active_preset.as_deref() == Some(name.as_str()) {
                    state.active_preset = None;
                    state.config.active_preset = None;
                    let _ = storage::save_config(&state.paths, &state.config);
                    state.mark_saved();
                }
                events.push(Event::toast(Level::Info, "Preset deleted"));
            } else {
                events.push(Event::failed(format!("Preset '{name}' not found")));
            }
        }
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
