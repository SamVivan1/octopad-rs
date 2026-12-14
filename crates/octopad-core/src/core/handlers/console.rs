//! Raw lines typed into the console.

use crate::command::Command;
use crate::event::Event;

use crate::core::state::AppState;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::SendCommand { line } => events.extend(state.send_events(&line)),
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
