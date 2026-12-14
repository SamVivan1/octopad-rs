//! Lists the operating system provides: audio outputs and installed apps.

use crate::command::Command;
use crate::event::{Event, Level};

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
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
