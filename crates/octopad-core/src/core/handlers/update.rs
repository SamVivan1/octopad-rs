//! App and firmware updates.
use crate::command::Command;
use crate::core::state::AppState;
use crate::event::Event;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::CheckUpdates => state.update_rt.check(),
        Command::InstallAppUpdate => state.update_rt.install_app(),
        Command::CancelUpdate => state.update_rt.cancel(),
        Command::InstallFirmware => events.push(Event::Unsupported {
            command: "installFirmware - the pad update lands in M5-04 and M5-05".into(),
        }),
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
