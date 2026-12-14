//! Core tests: presses.

use super::common::*;
use crate::config::Action;
use crate::config::InputLinkPolicy;
use crate::core::*;

#[test]
fn a_press_on_the_inactive_link_is_refused() {
    let (_core, _dir) = start("refuse");
    let manager = crate::link::LinkManager::new(InputLinkPolicy::Auto, 0.3);
    manager.set_connected(TransportLink::Wired, true);
    manager.set_connected(TransportLink::Bluetooth, true);
    let event = ButtonEvent {
        mode: ModeId::Desktop,
        index: 0,
        trigger: Trigger::Single,
    };
    assert!(manager.allows(TransportLink::Wired, &event));
    assert!(!manager.allows(TransportLink::Bluetooth, &event));
}

#[test]
fn a_press_runs_once_even_when_both_links_report_it() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);
    state.links.set_connected(TransportLink::Bluetooth, true);
    state.links.set_policy(InputLinkPolicy::Auto);
    let line = "[DESKTOP] Button 3 -> DOUBLE (LED Feedback Processed)";

    let first = state.on_line(TransportLink::Wired, line.into());
    assert_eq!(presses(&first), 1);
    assert!(first.iter().any(|e| matches!(e,
        Event::Console { line, .. } if line == "[PRESS] Desktop Mode button 3 Double via USB")));

    let echo = state.on_line(TransportLink::Bluetooth, line.into());
    assert_eq!(presses(&echo), 0);
    assert!(echo.iter().any(|e| matches!(e,
        Event::Console { line, .. } if line.starts_with("[IGNORED]"))));
}

#[test]
fn the_same_press_on_the_active_link_twice_in_a_row_is_a_duplicate() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);
    let line = "[HA] Button 1 -> HOLD";
    assert_eq!(
        presses(&state.on_line(TransportLink::Wired, line.into())),
        1
    );
    let again = state.on_line(TransportLink::Wired, line.into());
    assert_eq!(presses(&again), 0);
    assert!(again.iter().any(|e| matches!(e,
        Event::Console { line, .. } if line.ends_with("duplicate"))));
}

#[test]
fn a_bound_press_queues_its_saved_actions_once() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    state.links.set_connected(TransportLink::Wired, true);
    bind(
        &mut state,
        0,
        2,
        Trigger::Double,
        vec![
            Action::new("text").with("text", "hi"),
            Action::none(),
            Action::new("delay"),
        ],
    );
    let line = "[DESKTOP] Button 3 -> DOUBLE";
    state.on_line(TransportLink::Wired, line.into());
    assert!(
        jobs.try_recv().is_err(),
        "nothing is sent before the events go out"
    );
    state.flush_jobs();
    let job = jobs.try_recv().expect("a job");
    assert_eq!(job.label, "Button 3 / double");
    assert_eq!(job.actions.len(), 2, "none slots are not queued");
    state.on_line(TransportLink::Wired, line.into());
    state.flush_jobs();
    assert!(jobs.try_recv().is_err(), "the duplicate queued nothing");
}

#[test]
fn unbound_ignored_and_other_mode_presses_queue_nothing() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    state.links.set_connected(TransportLink::Wired, true);
    for button in 0..8 {
        for trigger in Trigger::ALL {
            bind(&mut state, 0, button, trigger, vec![Action::none()]);
        }
    }
    bind(
        &mut state,
        1,
        0,
        Trigger::Single,
        vec![Action::new("delay")],
    );
    for line in ["[DESKTOP] Button 2 -> SINGLE", "[DESKTOP] Button 8 -> HOLD"] {
        state.on_line(TransportLink::Wired, line.into());
    }
    state.flush_jobs();
    assert!(jobs.try_recv().is_err(), "desktop buttons are unbound");
    state.on_line(TransportLink::Bluetooth, "[HA] Button 1 -> SINGLE".into());
    state.flush_jobs();
    assert!(jobs.try_recv().is_err(), "not the active link");
    state.on_line(TransportLink::Wired, "[HA] Button 1 -> SINGLE".into());
    state.flush_jobs();
    assert_eq!(
        jobs.try_recv().expect("the HA binding").label,
        "Button 1 / single"
    );
}

#[test]
fn a_press_whose_runner_is_gone_says_so() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    drop(jobs);
    state.links.set_connected(TransportLink::Wired, true);
    bind(
        &mut state,
        0,
        0,
        Trigger::Single,
        vec![Action::new("delay")],
    );
    state.on_line(TransportLink::Wired, "[DESKTOP] Button 1 -> SINGLE".into());
    let events = state.flush_jobs();
    assert!(failed(&events).is_some_and(|m| m.contains("action runner")));
}

#[test]
fn a_press_with_no_link_up_is_ignored() {
    let mut state = state();
    let events = state.on_line(
        TransportLink::Bluetooth,
        "[DESKTOP] Button 1 -> SINGLE".into(),
    );
    assert_eq!(presses(&events), 0);
}

#[test]
fn a_press_the_pad_typed_itself_is_shown_but_never_run_again() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    state.links.set_connected(TransportLink::Wired, true);
    bind(
        &mut state,
        0,
        0,
        Trigger::Hold,
        vec![Action::new("text").with("text", "hunter2")],
    );
    let events = state.on_line(
        TransportLink::Wired,
        "[DESKTOP] Button 1 -> HOLD (PAD)".into(),
    );
    assert_eq!(presses(&events), 1, "the window still sees the press");
    assert!(events.iter().any(|e| matches!(e,
        Event::Console { line, .. } if line.ends_with("(typed by the pad)"))));
    state.flush_jobs();
    assert!(jobs.try_recv().is_err(), "typing it again would type twice");
}

#[test]
fn b1_is_the_pads_own_control_and_ignores_stored_actions() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    state.links.set_connected(TransportLink::Wired, true);
    // An older profile stored a password on B1 hold: it must never run.
    bind(
        &mut state,
        0,
        0,
        Trigger::Hold,
        vec![Action::new("text").with("text", "secret")],
    );
    state.on_line(TransportLink::Wired, "[DESKTOP] Button 1 -> HOLD".into());
    state.flush_jobs();
    assert!(jobs.try_recv().is_err());
    // A single click still toggles the layer.
    state.on_line(TransportLink::Wired, "[DESKTOP] Button 1 -> SINGLE".into());
    state.flush_jobs();
    let job = jobs.try_recv().expect("the layer toggle");
    assert_eq!(job.actions[0].kind, "mode_toggle");
}

#[test]
fn b1_cannot_be_edited_and_is_never_written_to_the_pad() {
    let (core, _dir) = start("b1-locked");
    core.send(Command::SelectButton { index: 0 });
    core.send(Command::SetLabel {
        text: "Mine".into(),
    });
    core.send(Command::SetAction {
        trigger: Trigger::Hold,
        index: 0,
        action: Action::new("text").with("text", "x"),
    });
    let snap = wait_for(&core, |s| s.selected_button == 0);
    assert_ne!(snap.active_button.label, "Mine");
    assert!(!snap.dirty, "a refused edit changes nothing");
    let lines = crate::firmware::sync_payload(&snap.config);
    assert!(
        lines
            .iter()
            .filter(|l| l.starts_with("ACT2:0,0,0,") || l.starts_with("ACT2:0,1,0,"))
            .all(|l| l.contains(",0,0,0,"))
    );
}
