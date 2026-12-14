//! Core tests: presets.

use super::common::*;
use crate::core::*;

#[test]
fn presets_round_trip_through_the_shared_folder() {
    let (core, _dir) = start("preset");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::SetLabel {
        text: "Preset Key".into(),
    });
    core.send(Command::SavePreset {
        name: "Work Setup".into(),
        overwrite: false,
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.user_presets.contains(&"work-setup".to_string())
    });
    assert_eq!(snapshot.active_preset.as_deref(), Some("work-setup"));

    core.send(Command::SetLabel {
        text: "Other".into(),
    });
    core.send(Command::ApplyUserPreset {
        name: "work-setup".into(),
    });
    let snapshot = wait_for(&core, |snapshot| {
        snapshot.active_button.label == "Preset Key"
    });
    assert_eq!(snapshot.active_button.label, "Preset Key");
}

#[test]
fn an_edited_user_preset_is_marked_modified_until_saved_again() {
    let (core, _dir) = start("preset-modified");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    core.send(Command::SavePreset {
        name: "Work".into(),
        overwrite: false,
    });
    let snapshot = wait_for(&core, |s| s.active_preset.is_some());
    assert!(!snapshot.preset_modified);

    core.send(Command::SetLabel {
        text: "Edited".into(),
    });
    wait_for(&core, |s| {
        s.active_button.label == "Edited" && s.preset_modified
    });

    core.send(Command::SavePreset {
        name: String::new(),
        overwrite: true,
    });
    wait_for(&core, |s| {
        !s.preset_modified && s.active_button.label == "Edited"
    });
}
