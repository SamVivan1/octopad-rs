//! Core tests: config.

use super::common::*;
use crate::config::{self};
use crate::core::*;

#[test]
fn selecting_a_button_updates_the_inspector() {
    let (core, _dir) = start("select");
    core.send(Command::SelectButton { index: 3 });
    let snapshot = wait_for(&core, |snapshot| snapshot.selected_button == 3);
    assert_eq!(snapshot.selected_button, 3);
    assert_eq!(snapshot.active_button.index, 3);
    assert_eq!(snapshot.active_button.label, "Mute Mic");
}

#[test]
fn editing_a_label_marks_the_profile_dirty_and_saving_clears_it() {
    let (core, _dir) = start("dirty");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::SetLabel {
        text: "My Key".into(),
    });
    let snapshot = wait_for(&core, |snapshot| snapshot.dirty);
    assert_eq!(snapshot.active_button.label, "My Key");

    core.send(Command::Save);
    let snapshot = wait_for(&core, |snapshot| !snapshot.dirty);
    assert!(!snapshot.dirty);
}

#[test]
fn saving_writes_the_file_the_python_app_reads() {
    let (core, dir) = start("persist");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::SetLabel {
        text: "Persisted".into(),
    });
    core.send(Command::Save);
    wait_for(&core, |snapshot| {
        snapshot.active_button.label == "Persisted" && !snapshot.dirty
    });

    let stored = std::fs::read_to_string(dir.join("config.json")).expect("config file");
    assert!(stored.contains("\"label\": \"Persisted\""));
}

#[test]
fn action_editing_uses_lists_and_never_leaves_a_slot_empty() {
    let (core, _dir) = start("actions");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::AddAction {
        trigger: Trigger::Double,
        action: Some(config::default_action("media")),
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.active_button.actions(Trigger::Double).len() == 2
    });
    assert_eq!(snapshot.active_button.actions(Trigger::Double).len(), 2);

    core.send(Command::RemoveAction {
        trigger: Trigger::Double,
        index: 0,
    });
    core.send(Command::RemoveAction {
        trigger: Trigger::Double,
        index: 0,
    });
    let snapshot = wait_for(&core, |snapshot| {
        let actions = snapshot.active_button.actions(Trigger::Double);
        actions.len() == 1 && actions[0].is_none()
    });
    let actions = snapshot.active_button.actions(Trigger::Double);
    assert_eq!(actions.len(), 1);
    assert!(actions[0].is_none());
}

#[test]
fn moving_actions_swaps_neighbours_and_ignores_the_edges() {
    let (core, _dir) = start("move");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::SetAction {
        trigger: Trigger::Single,
        index: 0,
        action: config::default_action("media"),
    });
    core.send(Command::AddAction {
        trigger: Trigger::Single,
        action: Some(config::default_action("text")),
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.active_button.actions(Trigger::Single).len() == 2
    });
    assert!(snapshot.active_button.actions(Trigger::Single)[0].is("media"));

    core.send(Command::MoveAction {
        trigger: Trigger::Single,
        index: 0,
        delta: 1,
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.active_button.actions(Trigger::Single)[0].is("text")
    });
    assert!(snapshot.active_button.actions(Trigger::Single)[0].is("text"));

    core.send(Command::MoveAction {
        trigger: Trigger::Single,
        index: 1,
        delta: -1,
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.active_button.actions(Trigger::Single)[0].is("media")
    });
    assert!(snapshot.active_button.actions(Trigger::Single)[0].is("media"));

    // Moving the first action "up" is a no-op, exactly like the Python app.
    core.send(Command::MoveAction {
        trigger: Trigger::Single,
        index: 0,
        delta: -1,
    });
    let updates = core.subscribe();
    core.send(Command::Save);
    let _ = updates.recv_timeout(std::time::Duration::from_millis(200));
    assert!(core.snapshot().active_button.actions(Trigger::Single)[0].is("media"));
}

#[test]
fn host_slot_is_persisted_separately_from_the_profile() {
    let (core, dir) = start("host-slot");
    core.send(Command::SetHostSlot { slot: 1 });
    wait_for(&core, |snapshot| snapshot.config.host_slot == 1);
    let stored = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(stored.contains("\"hostSlot\": 1"));
}

#[test]
fn an_unnamed_key_is_renamed_after_its_action_and_a_named_one_is_not() {
    let mut state = state();
    state.apply(Command::SelectButton { index: 3 });
    let launch = octopad_core_action("launch_app", "appName", "Blender 5.3");
    state.apply(Command::SetAction {
        trigger: Trigger::Single,
        index: 0,
        action: launch,
    });
    assert_eq!(state.snapshot().active_button.label, "Blender 5.3");

    state.apply(Command::SetLabel {
        text: "My 3D".into(),
    });
    let other = octopad_core_action("launch_app", "appName", "Bambu Studio");
    state.apply(Command::SetAction {
        trigger: Trigger::Single,
        index: 0,
        action: other,
    });
    assert_eq!(state.snapshot().active_button.label, "My 3D");
}

fn octopad_core_action(kind: &str, field: &str, value: &str) -> crate::Action {
    crate::Action::new(kind).with(field, serde_json::json!(value))
}
