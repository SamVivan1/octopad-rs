//! Core tests: setting up actions.

use super::common::*;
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
