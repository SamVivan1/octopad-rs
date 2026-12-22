//! Core tests: setting up actions.

use super::common::*;
use crate::TimingField;
use crate::config::{self, Action};
use crate::core::*;

#[test]
fn a_newly_chosen_action_does_nothing_until_it_is_set_up() {
    // Kinds whose choice says everything there is to say.
    let complete = ["delay", "mode_toggle", "host_switch"];
    for (kind, _) in Action::KINDS.iter().filter(|(kind, _)| *kind != "none") {
        let action = config::default_action(kind);
        assert_eq!(action.kind, *kind);
        assert_eq!(action.is_ready(), complete.contains(kind), "{kind}");
    }
    let mut state = state();
    state.apply(Command::SelectButton { index: 1 });
    state.apply(Command::SetAction {
        trigger: Trigger::Single,
        index: 0,
        action: config::default_action("bash_script"),
    });
    let action = state.snapshot().active_button.actions(Trigger::Single)[0].clone();
    assert_eq!(action.str_field("script"), "", "no sample command to run");
    assert_eq!(action.summary(), "Not set up yet");
}

#[test]
fn an_action_is_ready_once_its_one_required_field_is_there() {
    let ready = |kind: &str, field: &str, value: serde_json::Value| {
        Action::new(kind).with(field, value).is_ready()
    };
    assert!(ready("shortcut", "key", "A".into()));
    assert!(!ready("shortcut", "modifiers", serde_json::json!(["ctrl"])));
    assert!(ready("launch_app", "path", "C:\\a.exe".into()));
    assert!(!ready("bash_script", "script", "  ".into()));
    assert!(!ready("audio_output", "sinks", serde_json::json!([])));
    // The service defaults to toggle, as in the executor.
    assert!(ready("home_assistant", "entityId", "light.a".into()));
    // A kind from a newer build is not ours to judge.
    assert!(Action::new("from_the_future").is_ready());
}

fn single(state: &AppState) -> Vec<Action> {
    state.snapshot().active_button.actions(Trigger::Single)
}

fn text(value: &str) -> Action {
    Action::new("text").with("text", value)
}

fn set(state: &mut AppState, action: Action) {
    state.apply(Command::SetAction {
        trigger: Trigger::Single,
        index: 0,
        action,
    });
}

#[test]
fn undo_takes_back_one_edit_at_a_time_and_goes_to_where_it_was() {
    let mut state = state();
    assert!(!state.snapshot().can_undo);
    state.apply(Command::SelectButton { index: 1 });
    let before = single(&state);
    // Typing in one field is one step, however many letters.
    for typed in ["h", "he", "hey"] {
        set(&mut state, text(typed));
    }
    state.apply(Command::RemoveAction {
        trigger: Trigger::Single,
        index: 0,
    });
    assert!(single(&state)[0].is_none());

    state.apply(Command::SelectButton { index: 5 });
    state.apply(Command::Undo);
    let snapshot = state.snapshot();
    assert_eq!(snapshot.selected_button, 1, "show what changed");
    assert_eq!(single(&state)[0].str_field("text"), "hey");
    state.apply(Command::Undo);
    assert_eq!(single(&state), before);
    assert!(!state.snapshot().can_undo);
    assert!(!state.snapshot().dirty);
}

#[test]
fn undo_leaves_timings_alone_and_forgets_a_replaced_profile() {
    let mut state = state();
    state.apply(Command::SelectButton { index: 1 });
    set(&mut state, text("a"));
    state.apply(Command::SetTiming {
        field: TimingField::DebounceMs,
        value: 40,
    });
    state.apply(Command::Undo);
    // The pad already has the timing: taking it back here would hide that.
    assert_eq!(state.snapshot().config.debounce_ms, 40);

    set(&mut state, text("b"));
    state.apply(Command::ResetToDefault);
    assert!(!state.snapshot().can_undo);
}

#[test]
fn an_edit_that_changes_nothing_is_not_an_undo_step() {
    let mut state = state();
    state.apply(Command::SelectButton { index: 1 });
    state.apply(Command::MoveAction {
        trigger: Trigger::Single,
        index: 0,
        delta: -1,
    });
    assert!(!state.snapshot().can_undo);
}

#[test]
fn trying_an_action_runs_the_unsaved_one_once() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    state.apply(Command::SelectButton { index: 1 });
    set(&mut state, Action::new("media").with("mediaKey", "MUTE"));
    let try_it = Command::TestAction {
        trigger: Trigger::Single,
        index: 0,
    };
    state.apply(try_it.clone());
    state.flush_jobs();
    let job = jobs.try_recv().expect("a job");
    assert_eq!(job.actions.len(), 1);
    assert_eq!(job.actions[0].str_field("mediaKey"), "MUTE");

    // Keys go to the window in front, which is ours: leave time to change it.
    set(&mut state, text("hi"));
    state.apply(try_it.clone());
    state.flush_jobs();
    let job = jobs.try_recv().expect("a job");
    assert_eq!(job.actions[0].kind, "delay");
    assert_eq!(job.actions[1].str_field("text"), "hi");

    set(&mut state, config::default_action("text"));
    let events = state.apply(try_it);
    assert!(failed(&events).is_some_and(|m| m.contains("not set up")));
    state.flush_jobs();
    assert!(jobs.try_recv().is_err());
}

#[test]
fn in_pick_mode_a_press_selects_its_key_and_runs_nothing() {
    let (mut state, wire) = connected_state();
    let jobs = jobs_channel(&mut state);
    state.links.set_connected(TransportLink::Wired, true);
    state.on_line(
        TransportLink::Wired,
        "INFO:name=P,mode=DESKTOP,host=1,proto=2,version=2.10.1,caps=padtype,capson=padtype".into(),
    );
    bind(&mut state, 1, 4, Trigger::Hold, vec![Action::new("delay")]);

    state.apply(Command::SetPickMode { on: true });
    // The pad must not type its text and shortcuts either.
    assert_eq!(wire.lock().unwrap().last().unwrap(), "CAPS:");
    let info = "INFO:name=P,mode=DESKTOP,host=1,proto=2,version=2.10.1,caps=padtype,capson=";
    let sent = wire.lock().unwrap().len();
    state.on_line(TransportLink::Wired, info.into());
    assert_eq!(wire.lock().unwrap().len(), sent, "not asked for again yet");

    state.on_line(TransportLink::Wired, "[HA] Button 5 -> HOLD".into());
    state.flush_jobs();
    assert!(jobs.try_recv().is_err());
    let snapshot = state.snapshot();
    assert_eq!((snapshot.mode_index, snapshot.selected_button), (1, 4));
    assert!(snapshot.pick_mode);

    state.apply(Command::SetPickMode { on: false });
    assert_eq!(wire.lock().unwrap().last().unwrap(), "CAPS:padtype");
    state.on_line(TransportLink::Wired, "[HA] Button 5 -> SINGLE".into());
    state.on_line(TransportLink::Wired, "[HA] Button 5 -> HOLD".into());
    state.flush_jobs();
    assert!(jobs.try_recv().is_ok(), "presses run again");
}

#[test]
fn pick_mode_sends_nothing_to_a_pad_without_capabilities() {
    let (mut state, wire) = connected_state();
    let sent = wire.lock().unwrap().len();
    state.apply(Command::SetPickMode { on: true });
    state.apply(Command::SetPickMode { on: false });
    assert_eq!(wire.lock().unwrap().len(), sent);
}

#[test]
fn keys_can_be_swapped_pasted_and_cleared_but_keep_their_place() {
    let mut state = state();
    let key = |state: &AppState, index: usize| state.snapshot().config.button(0, index).cloned();
    let (two, six) = (key(&state, 1).unwrap(), key(&state, 5).unwrap());

    state.apply(Command::SwapButtons { a: 1, b: 5 });
    let moved = key(&state, 5).unwrap();
    assert_eq!((&moved.label, &moved.single), (&two.label, &two.single));
    assert_eq!((moved.index, moved.pin), (six.index, six.pin), "wiring");
    assert_eq!(key(&state, 1).unwrap().label, six.label);
    assert_eq!(state.snapshot().selected_button, 5, "follow the moved key");
    state.apply(Command::Undo);
    assert_eq!(key(&state, 1).unwrap(), two);

    // From one layer to the other.
    state.apply(Command::SetMode { index: 1 });
    state.apply(Command::PasteButton {
        index: 3,
        button: Box::new(two.clone()),
    });
    let snapshot = state.snapshot();
    assert_eq!(snapshot.active_button.label, two.label);
    assert_eq!(snapshot.active_button.index, 3);

    state.apply(Command::ClearButton { index: 3 });
    let cleared = state.snapshot().active_button;
    assert!(cleared.is_empty() && cleared.label_is_automatic());
}

#[test]
fn b1_takes_no_part_in_swapping_pasting_or_clearing() {
    let mut state = state();
    let before = state.snapshot().config;
    let copy = Box::new(before.button(0, 1).cloned().unwrap());
    for command in [
        Command::SwapButtons { a: 0, b: 2 },
        Command::SwapButtons { a: 2, b: 0 },
        Command::PasteButton {
            index: 0,
            button: copy,
        },
        Command::ClearButton { index: 0 },
    ] {
        assert!(failed(&state.apply(command)).is_some());
    }
    assert_eq!(state.snapshot().config, before);
    // Off the pad: refused quietly, never a crash.
    state.apply(Command::SwapButtons { a: 2, b: 99 });
    assert_eq!(state.snapshot().config, before);
}
