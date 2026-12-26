//! Home Assistant: credentials, connection test, entity list, service calls.
//!
//! Network calls run on their own threads inside [`HaRuntime`]; this module only
//! asks for them.

use crate::actions::runner::Job;
use crate::command::Command;
use crate::core::state::AppState;
use crate::event::Event;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    match command {
        Command::SetHaCredentials { url, token } => state
            .ha_rt
            .set_credentials(&url, &token)
            .unwrap_or_else(|error| vec![Event::failed(error.to_string())]),
        Command::TestHaConnection => state.ha_rt.test(),
        Command::ReloadEntities { force } => state.ha_rt.reload(force),
        Command::CallHaService { action } => {
            // Through the action runner, like a press: the same executor, the
            // same `[ACTION]` console lines, the real result.
            state.pending_jobs.push(Job {
                label: "Home Assistant test".into(),
                hud_title: Some("Home Assistant".into()),
                mode: Some(crate::core::mode_id(state.mode_index)),
                actions: vec![action],
            });
            Vec::new()
        }
        _ => unreachable!("apply() routes only this group here"),
    }
}
