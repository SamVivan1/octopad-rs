//! App and firmware updates (answered honestly until M5).

use crate::command::Command;
use crate::event::Event;

use crate::core::state::AppState;

pub(in crate::core) fn handle(_state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::CheckUpdates
        | Command::InstallAppUpdate
        | Command::InstallFirmware
        | Command::CancelUpdate => events.push(Event::Unsupported {
            command: "updates - land in M5".into(),
        }),
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
