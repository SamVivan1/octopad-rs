//! Core tests: profiles.

use super::common::*;
use crate::config::Config;
use crate::core::*;

#[test]
fn importing_a_profile_keeps_the_local_host_slot() {
    let (core, _dir) = start("import");
    core.send(Command::SetHostSlot { slot: 1 });
    wait_for(&core, |snapshot| snapshot.config.host_slot == 1);

    let profile = serde_json::json!({
        "schemaVersion": 3,
        "hostSlot": 0,
        "modes": [
            {"id": "desktop", "name": "Desktop Mode", "ledState": true, "buttons": [
                {"index": 0, "pin": 20, "label": "Imported", "single": {"type": "text", "text": "hi"},
                 "double": {"type": "none"}, "hold": {"type": "none"}}
            ]},
            {"id": "ha", "name": "Home Assistant Mode", "ledState": false, "buttons": []}
        ]
    });
    core.send(Command::ImportProfile {
        text: profile.to_string(),
    });
    let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "Imported");
    assert_eq!(snapshot.config.host_slot, 1);
    assert!(snapshot.dirty);
}

#[test]
fn importing_a_profile_file_applies_it_and_keeps_the_host_slot() {
    let (core, dir) = start("import-file");
    core.send(Command::SetHostSlot { slot: 1 });
    wait_for(&core, |snapshot| snapshot.config.host_slot == 1);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("friend.json");
    let profile = serde_json::json!({
        "schemaVersion": 3,
        "hostSlot": 0,
        "modes": [
            {"id": "desktop", "name": "Desktop Mode", "ledState": true, "buttons": [
                {"index": 0, "pin": 20, "label": "FromFile", "single": {"type": "text", "text": "hi"},
                 "double": {"type": "none"}, "hold": {"type": "none"}}
            ]},
            {"id": "ha", "name": "Home Assistant Mode", "ledState": false, "buttons": []}
        ]
    });
    std::fs::write(&path, profile.to_string()).unwrap();
    core.send(Command::ImportProfileFile { path });
    let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "FromFile");
    assert_eq!(snapshot.config.host_slot, 1);
}

#[test]
fn an_exported_profile_imports_back_identically() {
    let (core, dir) = start("export-file");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    std::fs::create_dir_all(&dir).unwrap();
    core.send(Command::SetLabel {
        text: "Round".into(),
    });
    wait_for(&core, |snapshot| snapshot.active_button.label == "Round");
    let path = dir.join("out.json");
    core.send(Command::ExportProfileFile { path: path.clone() });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !path.exists() {
        assert!(std::time::Instant::now() < deadline, "export never written");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let config = Config::from_value(&value).expect("exported file is a profile");
    assert_eq!(config.to_value(), core.snapshot().config.to_value());
}

#[test]
fn a_bad_profile_file_changes_nothing() {
    let (core, dir) = start("import-bad");
    // B1 belongs to the pad and cannot be edited.
    core.send(Command::SelectButton { index: 1 });
    let before = core.snapshot().active_button.label.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let garbage = dir.join("garbage.json");
    std::fs::write(&garbage, "not json").unwrap();
    core.send(Command::ImportProfileFile { path: garbage });
    core.send(Command::ImportProfileFile {
        path: dir.join("missing.json"),
    });
    core.send(Command::SetLabel {
        text: "Marker".into(),
    });
    let snapshot = wait_for(&core, |snapshot| snapshot.active_button.label == "Marker");
    assert_ne!(before, "Marker");
    assert_eq!(snapshot.config.modes.len(), 2);
}
