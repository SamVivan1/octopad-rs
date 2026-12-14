//! Core tests: links.

use super::common::*;
use crate::config::InputLinkPolicy;
use crate::core::*;
use std::sync::atomic::Ordering;

#[test]
fn the_input_link_policy_is_persisted_and_applied() {
    let (core, dir) = start("link");
    core.send(Command::SetInputLink {
        policy: InputLinkPolicy::Bluetooth,
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.links.policy == InputLinkPolicy::Bluetooth
    });
    assert_eq!(snapshot.config.input_link, InputLinkPolicy::Bluetooth);
    assert!(!snapshot.dirty);

    let stored = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(stored.contains("\"inputLink\": \"bluetooth\""));
}

#[test]
fn connecting_both_links_activates_wired_only() {
    let (core, _dir) = start("active-link");
    core.send(Command::SetLinkConnected {
        link: TransportLink::Bluetooth,
        connected: true,
    });
    core.send(Command::SetLinkConnected {
        link: TransportLink::Wired,
        connected: true,
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.links.wired_connected && snapshot.links.bluetooth_connected
    });
    assert_eq!(snapshot.links.active, Some(TransportLink::Wired));
    assert_eq!(snapshot.links, core.snapshot().links);
}

#[test]
fn link_status_helper_tracks_the_manager() {
    let (core, _dir) = start("helper");
    core.send(Command::SetLinkConnected {
        link: TransportLink::Wired,
        connected: true,
    });
    wait_for(&core, |snapshot| snapshot.links.wired_connected);
}

#[test]
fn the_pad_flag_follows_the_links() {
    let mut state = state();
    state.refresh_flags();
    assert!(!state.pad_connected.load(Ordering::Relaxed));
    state.serial.connected = true;
    state.refresh_flags();
    assert!(state.pad_connected.load(Ordering::Relaxed));
}
