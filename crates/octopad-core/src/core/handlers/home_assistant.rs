//! Home Assistant commands (answered honestly until M4).

use crate::command::Command;
use crate::event::Event;

use crate::core::state::AppState;

pub(in crate::core) fn handle(_state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::SetHaCredentials { .. }
        | Command::TestHaConnection
        | Command::ReloadEntities { .. }
        | Command::CallHaService { .. } => events.push(Event::Unsupported {
            command: "home assistant - lands in M4".into(),
        }),
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
