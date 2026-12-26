//! Lists and system controls provided by the operating system: audio outputs,
//! installed apps and DDC/CI monitors.

use crate::actions::runner::Job;
use crate::command::Command;
use crate::config::Action;
use crate::event::{Event, Level};
use crate::platform::monitor::standard_input_label;
use crate::storage;

use crate::core::state::AppState;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::RefreshAudioOutputs => state.audio_outputs = (state.outputs_source)(),
        Command::RescanApps => {
            state.apps = (state.apps_source)();
            events.push(Event::toast(
                Level::Info,
                format!("Found {} applications", state.apps.len()),
            ));
        }
        Command::RefreshMonitors => state.start_monitor_refresh(),
        Command::TestMonitorInput {
            monitor_id,
            code,
            label,
        } => {
            let label = label
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| standard_input_label(code));
            let action = Action::new("monitor_input")
                .with("monitor", serde_json::json!(monitor_id.unwrap_or_default()))
                .with(
                    "inputs",
                    serde_json::json!([{ "code": code, "label": label }]),
                );
            state.pending_jobs.push(Job {
                label: "Test monitor input".into(),
                hud_title: Some("Monitor".into()),
                mode: None,
                actions: vec![action],
            });
            events.push(Event::toast(
                Level::Info,
                format!("Switching monitor to {label}…"),
            ));
        }
        Command::SetMonitorAutoSwitch { config } => {
            if let Err(error) = storage::save_monitor_auto_switch(&state.paths, &config) {
                events.push(Event::failed(error.to_string()));
            }
            state.monitor_auto_switch = config;
        }
        Command::SetHudSettings { settings } => {
            let settings = settings.normalized();
            if let Err(error) = storage::save_hud_settings(&state.paths, &settings) {
                events.push(Event::failed(error.to_string()));
            }
            state.hud = settings;
        }
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
