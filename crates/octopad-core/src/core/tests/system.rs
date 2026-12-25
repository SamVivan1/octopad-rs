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

#[test]
fn monitor_refresh_runs_in_the_background_and_updates_snapshot() {
    use crate::actions::{MonitorInfo, MonitorInputOption};
    let mut state = state();
    state.monitors_source = Arc::new(|| {
        vec![MonitorInfo {
            id: "GBT:GS27FA".into(),
            name: "GBT GS27FA".into(),
            current_input: Some(0x12),
            inputs: vec![
                MonitorInputOption {
                    code: 0x0f,
                    label: "DisplayPort-1".into(),
                },
                MonitorInputOption {
                    code: 0x12,
                    label: "HDMI-2".into(),
                },
            ],
        }]
    });
    state.apply(Command::RefreshMonitors);
    assert!(state.snapshot().monitors_loading);

    let deadline = Instant::now() + Duration::from_secs(2);
    while !state.poll_monitors() {
        assert!(Instant::now() < deadline, "monitor scan timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    let snap = state.snapshot();
    assert!(!snap.monitors_loading);
    assert_eq!(snap.monitors.len(), 1);
    assert_eq!(snap.monitors[0].id, "GBT:GS27FA");
}

#[test]
fn monitor_auto_switch_persists_without_dirtying_profile() {
    use crate::snapshot::{MonitorAutoSwitch, MonitorAutoTrigger};
    let mut state = state();
    let cfg = MonitorAutoSwitch {
        enabled: true,
        trigger: MonitorAutoTrigger::OnUsbDisconnect,
        monitor_id: Some("GBT:GS27FA".into()),
        target_input: Some(0x0f),
        target_label: Some("DisplayPort-1".into()),
    };
    state.apply(Command::SetMonitorAutoSwitch {
        config: cfg.clone(),
    });
    assert!(!state.snapshot().dirty);
    assert_eq!(state.snapshot().monitor_auto_switch, cfg);
    assert_eq!(crate::storage::load_monitor_auto_switch(&state.paths), cfg);
}

#[test]
fn monitor_auto_switch_guards_prevent_spurious_triggers() {
    use crate::snapshot::{MonitorAutoSwitch, MonitorAutoTrigger};
    let mut state = state();
    let t0 = Instant::now();
    state.started_at = t0;
    state.monitor_auto_switch = MonitorAutoSwitch {
        enabled: true,
        trigger: MonitorAutoTrigger::OnUsbDisconnect,
        monitor_id: Some("GBT:GS27FA".into()),
        target_input: Some(0x0f),
        target_label: Some("DisplayPort-1".into()),
    };

    // Not connected long enough yet: must not fire.
    state.usb_connected_at = Some(t0);
    assert!(
        state
            .maybe_auto_switch_monitor(
                MonitorAutoTrigger::OnUsbDisconnect,
                t0 + Duration::from_secs(1)
            )
            .is_empty()
    );
    assert!(state.pending_jobs.is_empty());

    // Connected >= 3s: fires once and marks cooldown.
    let events = state.maybe_auto_switch_monitor(
        MonitorAutoTrigger::OnUsbDisconnect,
        t0 + Duration::from_secs(4),
    );
    assert_eq!(events.len(), 1);
    assert_eq!(state.pending_jobs.len(), 1);
    assert_eq!(
        state.pending_jobs[0].actions[0].fields.get("skipIfCurrent"),
        Some(&serde_json::json!(true))
    );

    // Within cooldown: must not fire again.
    assert!(
        state
            .maybe_auto_switch_monitor(
                MonitorAutoTrigger::OnUsbDisconnect,
                t0 + Duration::from_secs(5)
            )
            .is_empty()
    );

    // After cooldown: fires again.
    assert_eq!(
        state
            .maybe_auto_switch_monitor(
                MonitorAutoTrigger::OnUsbDisconnect,
                t0 + Duration::from_secs(8)
            )
            .len(),
        1
    );

    // OnUsbConnect respects startup grace period.
    state.monitor_auto_switch.trigger = MonitorAutoTrigger::OnUsbConnect;
    state.last_auto_switch_at = None;
    assert!(
        state
            .maybe_auto_switch_monitor(
                MonitorAutoTrigger::OnUsbConnect,
                t0 + Duration::from_secs(2)
            )
            .is_empty()
    );
    assert_eq!(
        state
            .maybe_auto_switch_monitor(
                MonitorAutoTrigger::OnUsbConnect,
                t0 + Duration::from_secs(6)
            )
            .len(),
        1
    );
}
