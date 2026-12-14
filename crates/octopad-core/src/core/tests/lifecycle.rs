//! Core tests: lifecycle.

use super::common::*;
use crate::core::*;

#[test]
fn starts_from_the_stored_configuration() {
    let (core, _dir) = start("start");
    let snapshot = settle(&core);
    assert_eq!(snapshot.config.modes.len(), 2);
    assert_eq!(snapshot.selected_button, 0);
    assert!(!snapshot.dirty);
}

#[test]
fn quit_reaches_subscribers() {
    let (core, _dir) = start("quit");
    let updates = core.subscribe();
    core.send(Command::Quit);
    let mut saw_quit = false;
    while let Ok(update) = updates.recv_timeout(std::time::Duration::from_secs(2)) {
        if matches!(update, Update::Event(Event::Quit)) {
            saw_quit = true;
            break;
        }
    }
    assert!(saw_quit);
}

#[test]
fn snapshots_are_numbered_but_identical_states_are_not_republished() {
    let (core, _dir) = start("version");
    let first = core.snapshot();
    core.send(Command::SelectButton { index: 4 });
    let second = wait_for(&core, |snapshot| snapshot.selected_button == 4);
    assert!(second.version > first.version);

    let updates = core.subscribe();
    core.send(Command::SelectButton { index: 4 });
    if let Ok(update) = updates.recv_timeout(std::time::Duration::from_millis(300)) {
        panic!("an unchanged state must not be republished: {update:?}");
    }
}

#[test]
fn the_snapshot_shows_links_device_and_standalone_mode() {
    let (mut state, _wire) = connected_state();
    state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=DESKTOP,link=BLE,host=1,hosts=2,proto=2,app=0,version=2.9.0".into(),
    );
    let snapshot = state.snapshot();
    assert!(snapshot.serial.connected);
    assert_eq!(snapshot.serial.detail.as_deref(), Some("COM9"));
    assert!(snapshot.links.wired_connected);
    assert_eq!(snapshot.links.active, Some(TransportLink::Wired));
    assert_eq!(snapshot.device.name.as_deref(), Some("Pad"));
    assert_eq!(snapshot.device.active_host, Some(1));
    assert_eq!(
        snapshot.device.app_attached,
        Some(false),
        "app=0 must be visible as standalone"
    );
}
