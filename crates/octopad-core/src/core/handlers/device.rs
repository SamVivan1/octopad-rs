//! The pad: links, host slot, USB port choice, firmware sync, shutdown.

use crate::command::Command;
use crate::event::{Event, Level};
use crate::protocol::TransportLink;
use crate::snapshot::TransportState;
use crate::storage::{self};
use std::time::Instant;

use crate::core::state::AppState;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    match command {
        Command::SetPickMode { on } => {
            state.pick_mode = on;
            // The pad types text and shortcuts on its own while it may.
            if state.padtype_offered {
                let wanted = if on { "" } else { crate::protocol::CAP_PADTYPE };
                // No pad to tell: it asks for nothing when it comes back.
                events.extend(state.send_line(&crate::protocol::caps_command(wanted)).ok());
            }
        }
        Command::SetLinkConnected { link, connected } => {
            state.links.set_connected(link, connected);
            let (slot, active) = match link {
                TransportLink::Wired => (&mut state.serial, state.links.active_link()),
                TransportLink::Bluetooth => (&mut state.ble, state.links.active_link()),
            };
            slot.connected = connected;
            if !connected {
                slot.detail = None;
            }
            let _ = active;
        }
        Command::SetHostSlot { slot } => {
            let slot = u8::from(slot > 0);
            let mut stored = storage::load_config(&state.paths).config;
            stored.host_slot = slot;
            if let Err(error) = storage::save_config(&state.paths, &stored) {
                events.push(Event::failed(error.to_string()));
            } else {
                events.push(Event::toast(
                    Level::Success,
                    format!("This machine now owns Host {}.", slot + 1),
                ));
            }
            state.config.host_slot = slot;
            state.saved_config.host_slot = slot;
        }
        Command::SwitchHost { slot } => {
            let line = crate::protocol::host_command(slot);
            events.extend(state.send_events(&line));
        }
        Command::RenameDevice { name } => match crate::protocol::name_command(&name) {
            Some(line) => events.extend(state.send_events(&line)),
            None => events.push(Event::failed("A device name needs 1-24 characters")),
        },
        Command::ReleaseUsb => {
            if let Some(manager) = state.serial_io.as_mut() {
                manager.release();
            }
            state.serial = TransportState::default();
            state.usb_connected_at = None;
            state.links.set_connected(TransportLink::Wired, false);
            events.push(Event::toast(Level::Info, "USB port released"));
        }
        Command::SelectUsbPort { name } => {
            if let Some(manager) = state.serial_io.as_mut() {
                manager.select(name.clone());
            }
            state.serial = TransportState::default();
            state.usb_connected_at = None;
            state.links.set_connected(TransportLink::Wired, false);
            state.forget_device_if_unplugged();
            events.push(Event::toast(
                Level::Info,
                match name {
                    Some(name) => format!("Looking for the pad on {name}"),
                    None => "Looking for the pad on any USB port".into(),
                },
            ));
        }
        Command::ReconnectUsb => {
            if let Some(manager) = state.serial_io.as_mut() {
                manager.reconnect();
            }
            events.push(Event::toast(Level::Info, "Looking for the pad over USB"));
        }
        Command::SyncFirmwareActions => events.extend(state.start_sync(Instant::now())),
        Command::Quit => {
            state.usb_connected_at = None;
            if let Some(manager) = state.serial_io.as_mut() {
                manager.close();
            }
            events.push(Event::Quit);
        }
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
