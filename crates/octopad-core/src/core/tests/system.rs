//! Core tests: system.

use super::common::*;
use crate::core::*;

#[test]
fn the_audio_device_list_is_refreshed_on_request() {
    use crate::actions::AudioOutput;
    let mut state = state();
    assert!(state.snapshot().audio_outputs.is_empty());
    state.outputs_source = Box::new(|| {
        vec![AudioOutput {
            id: "dev-1".into(),
            name: "Speakers".into(),
            is_default: true,
        }]
    });
    state.apply(Command::RefreshAudioOutputs);
    let outputs = state.snapshot().audio_outputs;
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].name, "Speakers");
}

#[test]
fn a_rescan_replaces_the_application_list_and_says_how_many() {
    use crate::snapshot::AppEntry;
    let mut state = state();
    assert!(state.snapshot().apps.is_empty());
    state.apps_source = Box::new(|| {
        vec![AppEntry {
            name: "Notepad".into(),
            id: "C:\\x\\Notepad.lnk".into(),
        }]
    });
    let events = state.apply(Command::RescanApps);
    assert_eq!(state.snapshot().apps.len(), 1);
    assert!(events.iter().any(|e| matches!(e,
        Event::Toast { message, .. } if message == "Found 1 applications")));
}
