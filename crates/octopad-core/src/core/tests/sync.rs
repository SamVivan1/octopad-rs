//! Core tests: sync.

use super::common::*;
use crate::core::state::SAVE_TIMEOUT;
use crate::core::*;

#[test]
fn sync_sends_clear_then_every_slot_then_save_once_paced() {
    let (mut state, wire) = connected_state();
    state.apply(Command::SyncFirmwareActions);
    let start = Instant::now();
    assert!(state.sync.is_some());

    // Pacing: at one instant only one line may go out.
    state.poll_serial(start);
    state.poll_serial(start);
    assert_eq!(wire.lock().unwrap().len(), 1);

    pump(&mut state, start, 400);
    let sent = wire.lock().unwrap().clone();
    assert_eq!(sent.first().map(String::as_str), Some("ACTCLR:0"));
    assert_eq!(sent.iter().filter(|l| l.starts_with("ACT2:")).count(), 48);
    assert_eq!(sent.last().map(String::as_str), Some("ACTSAVE"));
    assert_eq!(sent.iter().filter(|l| *l == "ACTSAVE").count(), 1);
    assert_eq!(state.pad_synced, None, "not saved until the pad says so");

    state.on_line(TransportLink::Wired, "ACTSAVED".into());
    assert!(state.sync.is_none());
    assert_eq!(state.pad_synced, Some(true));
}

#[test]
fn a_refused_line_stops_the_sync_and_save_is_never_sent() {
    let (mut state, wire) = connected_state();
    state.apply(Command::SyncFirmwareActions);
    let start = Instant::now();
    pump(&mut state, start, 20);
    let events = state.on_line(TransportLink::Wired, "ACT:ERR".into());
    assert!(failed(&events).is_some_and(|m| m.contains("Action sync stopped")));
    assert_eq!(state.pad_synced, Some(false));

    pump(&mut state, start + Duration::from_secs(1), 400);
    assert!(!wire.lock().unwrap().iter().any(|l| l == "ACTSAVE"));
}

#[test]
fn a_pad_that_never_confirms_the_save_is_reported() {
    let (mut state, _wire) = connected_state();
    state.apply(Command::SyncFirmwareActions);
    let start = Instant::now();
    let end = pump(&mut state, start, 400);
    assert!(state.sync.is_some());
    let events = state.poll_serial(end + SAVE_TIMEOUT);
    assert!(failed(&events).is_some_and(|m| m.contains("did not confirm")));
    assert_eq!(state.pad_synced, Some(false));
}

#[test]
fn sync_needs_a_usb_pad() {
    let mut state = state();
    let events = state.apply(Command::SyncFirmwareActions);
    assert!(failed(&events).is_some());
    assert!(state.sync.is_none());
}
