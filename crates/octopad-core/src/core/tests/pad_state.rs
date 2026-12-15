//! Core tests: what the window learns from the pad's own words (layer, presses).

use super::common::*;
use crate::config::InputLinkPolicy;
use crate::core::*;

fn wired() -> AppState {
    let state = state();
    state.links.set_connected(TransportLink::Wired, true);
    state
}

fn seq(state: &AppState) -> u64 {
    state.snapshot().last_press.map_or(0, |press| press.seq)
}

#[test]
fn every_accepted_press_moves_last_press_and_a_refused_one_does_not() {
    let mut state = wired();
    assert_eq!(state.snapshot().last_press, None);

    state.on_line(TransportLink::Wired, "[HA] Button 4 -> HOLD".into());
    let press = state.snapshot().last_press.expect("a press");
    assert_eq!(
        (press.seq, press.mode, press.index, press.trigger),
        (1, ModeId::Ha, 3, Trigger::Hold)
    );

    // The identical press again within the window is a duplicate.
    state.on_line(TransportLink::Wired, "[HA] Button 4 -> HOLD".into());
    assert_eq!(seq(&state), 1);

    // Another key is a new press, and a closed link hears nothing.
    state.on_line(TransportLink::Wired, "[HA] Button 5 -> SINGLE".into());
    assert_eq!(seq(&state), 2);
    state.on_line(TransportLink::Bluetooth, "[HA] Button 6 -> SINGLE".into());
    assert_eq!(seq(&state), 2);
}

#[test]
fn a_press_seen_on_both_links_flashes_once() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);
    state.links.set_connected(TransportLink::Bluetooth, true);
    state.links.set_policy(InputLinkPolicy::Auto);
    let line = "[DESKTOP] Button 3 -> SINGLE";
    state.on_line(TransportLink::Wired, line.into());
    state.on_line(TransportLink::Bluetooth, line.into());
    assert_eq!(seq(&state), 1);
}

#[test]
fn the_pads_layer_is_learned_from_mode_lines_info_and_press_prefixes() {
    let mut state = wired();
    assert_eq!(state.snapshot().device.pad_mode, None);

    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    assert_eq!(state.snapshot().device.pad_mode, Some(ModeId::Ha));
    state.on_line(TransportLink::Wired, "MODE: DESKTOP".into());
    assert_eq!(state.snapshot().device.pad_mode, Some(ModeId::Desktop));

    state.on_line(TransportLink::Wired, "MODE:ERR".into());
    assert_eq!(
        state.snapshot().device.pad_mode,
        Some(ModeId::Desktop),
        "a refusal says nothing about the layer"
    );

    state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=HA,host=1,app=1,version=2.10.0".into(),
    );
    assert_eq!(state.snapshot().device.pad_mode, Some(ModeId::Ha));

    state.on_line(TransportLink::Wired, "[DESKTOP] Button 2 -> SINGLE".into());
    assert_eq!(state.snapshot().device.pad_mode, Some(ModeId::Desktop));
}

#[test]
fn the_pads_layer_is_forgotten_when_it_is_unplugged() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    assert!(state.snapshot().device.pad_mode.is_some());
    state.forget_device_if_unplugged();
    assert_eq!(state.snapshot().device.pad_mode, None);
}

#[test]
fn the_layer_tab_follows_the_pad_while_follow_is_on() {
    let mut state = state();
    assert!(state.snapshot().follow_pad, "on unless switched off");
    assert_eq!(state.snapshot().mode_index, 0);

    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    let snapshot = state.snapshot();
    assert_eq!(snapshot.mode_index, 1);
    assert_eq!(snapshot.config.active_mode_index, 1);
    assert!(
        !snapshot.dirty,
        "the layer alone never makes a profile dirty"
    );

    state.on_line(TransportLink::Wired, "MODE: DESKTOP".into());
    assert_eq!(state.snapshot().mode_index, 0);
}

#[test]
fn the_layer_tab_stays_put_when_follow_is_off() {
    let mut state = state();
    state.apply(Command::SetFollowPad { follow: false });
    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    let snapshot = state.snapshot();
    assert_eq!(snapshot.device.pad_mode, Some(ModeId::Ha));
    assert_eq!(snapshot.mode_index, 0);
}

#[test]
fn turning_follow_on_catches_up_at_once() {
    let mut state = state();
    state.apply(Command::SetFollowPad { follow: false });
    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    assert_eq!(state.snapshot().mode_index, 0);
    state.apply(Command::SetFollowPad { follow: true });
    assert_eq!(state.snapshot().mode_index, 1);
}

#[test]
fn picking_another_tab_stops_following_so_the_edit_is_not_undone() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "MODE: DESKTOP".into());
    state.apply(Command::SetMode { index: 1 });
    let snapshot = state.snapshot();
    assert_eq!(snapshot.mode_index, 1);
    assert!(!snapshot.follow_pad);

    state.on_line(TransportLink::Wired, "[DESKTOP] Button 2 -> SINGLE".into());
    assert_eq!(state.snapshot().mode_index, 1, "the edit stays on HA");
}

#[test]
fn picking_the_pads_own_tab_keeps_following() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    state.apply(Command::SetMode { index: 1 });
    assert!(state.snapshot().follow_pad);
}

#[test]
fn with_no_pad_a_tab_click_does_not_turn_follow_off() {
    let mut state = state();
    state.apply(Command::SetMode { index: 1 });
    assert!(state.snapshot().follow_pad);
}

#[test]
fn follow_is_remembered_next_to_the_theme() {
    let (core, dir) = start("follow-saved");
    core.send(Command::SetTheme {
        theme: crate::snapshot::ThemePref::Dark,
    });
    core.send(Command::SetFollowPad { follow: false });
    wait_for(&core, |s| !s.follow_pad);
    drop(core);

    let paths = CorePaths::at(dir);
    assert!(!crate::storage::load_follow_pad(&paths));
    assert_eq!(
        crate::storage::load_theme(&paths),
        crate::snapshot::ThemePref::Dark,
        "saving one preference keeps the other"
    );
}

#[test]
fn the_background_poll_asks_for_info_on_a_timer_and_stays_off_the_console() {
    let (mut state, wire) = connected_state();
    state.sync = None;
    let start = Instant::now();

    state.poll_serial(start);
    assert!(wire.lock().unwrap().is_empty(), "connecting asked already");

    state.poll_serial(start + Duration::from_secs(1));
    assert!(wire.lock().unwrap().is_empty(), "not before 3 s");
    state.poll_serial(start + Duration::from_secs(4));
    assert_eq!(wire.lock().unwrap().as_slice(), ["INFO"]);
    state.poll_serial(start + Duration::from_secs(5));
    assert_eq!(wire.lock().unwrap().len(), 1, "once per period");
    state.poll_serial(start + Duration::from_secs(8));
    assert_eq!(wire.lock().unwrap().len(), 2);

    // Its answer teaches the window but does not fill the console...
    state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=DESKTOP,host=1,app=1,version=2.10.0".into(),
    );
    let same = state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=DESKTOP,host=1,app=1,version=2.10.0".into(),
    );
    assert!(!same.iter().any(|e| matches!(
        e,
        Event::Console {
            direction: Direction::In,
            ..
        }
    )));
    // ...unless it changed something, so the worker publishes the news.
    state.silent_info_until = Some(Instant::now() + Duration::from_secs(1));
    let moved = state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=HA,host=1,app=1,version=2.10.0".into(),
    );
    assert!(moved.iter().any(|e| matches!(
        e,
        Event::Console {
            direction: Direction::In,
            ..
        }
    )));
    assert_eq!(state.snapshot().device.pad_mode, Some(ModeId::Ha));
}

#[test]
fn an_info_the_user_asked_for_is_still_shown() {
    let mut state = state();
    let events = state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=DESKTOP,host=1,app=1,version=2.10.0".into(),
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Console {
            direction: Direction::In,
            ..
        }
    )));
}

#[test]
fn the_poll_stays_quiet_with_no_pad_and_during_an_action_upload() {
    let mut state = state();
    state.poll_pad_info(Instant::now());
    assert!(state.last_info_poll.is_none(), "no pad, no poll");

    let (mut state, wire) = connected_state();
    state.start_sync(Instant::now());
    assert!(state.sync.is_some());
    wire.lock().unwrap().clear();
    state.poll_pad_info(Instant::now() + Duration::from_secs(10));
    state.poll_pad_info(Instant::now() + Duration::from_secs(20));
    assert!(
        !wire.lock().unwrap().iter().any(|line| line == "INFO"),
        "the upload owns the wire"
    );
}
