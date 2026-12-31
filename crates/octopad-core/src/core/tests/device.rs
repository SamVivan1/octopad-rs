//! Core tests: device.

use super::common::*;
use crate::command::TimingField;
use crate::config::InputLinkPolicy;
use crate::core::*;
use crate::snapshot::DeviceState;

#[test]
fn hello_and_info_fill_the_device_state() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
    assert_eq!(state.device.name.as_deref(), Some("Desk"));
    state.on_line(
        TransportLink::Wired,
        "INFO:name=Desk,mode=DESKTOP,link=BLE,host=2,hosts=2,proto=2,app=0,version=2.9.0".into(),
    );
    assert_eq!(state.device.firmware_version.as_deref(), Some("2.9.0"));
    assert_eq!(state.device.active_host, Some(2));
    assert_eq!(state.device.protocol_version, Some(2));
    assert_eq!(state.device.app_attached, Some(false));

    let events = state.on_line(TransportLink::Wired, "HOST:OK:1".into());
    assert_eq!(state.device.active_host, Some(1));
    assert!(
        events.iter().any(
            |e| matches!(e, Event::Toast { message, .. } if message == "The pad is now on Host 1")
        ),
        "the pad's reply is shown: {events:?}"
    );
    state.on_line(TransportLink::Wired, "NAME:OK:Studio".into());
    assert_eq!(state.device.name.as_deref(), Some("Studio"));
}

#[test]
fn a_foreign_hello_is_rejected_and_changes_nothing() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
    let events = state.on_line(TransportLink::Wired, "HELLO:OTHERBOARD:Evil:v9".into());
    assert_eq!(state.device.name.as_deref(), Some("Desk"));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Console { line, .. } if line.starts_with("[REJECTED]")))
    );
}

#[test]
fn identity_is_forgotten_when_every_link_is_gone() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "HELLO:OCTOPAD:Desk:v2.9.0".into());
    state.forget_device_if_unplugged();
    assert_eq!(state.device, DeviceState::default());
}

#[test]
fn connecting_over_usb_pushes_timing_link_then_info() {
    let wire: Wire = Arc::default();
    let mut state = state();
    state.serial_io = Some(SerialManager::new(
        Box::new(RecordingSource(wire.clone())),
        std::env::temp_dir().join("octopad-wire-first"),
    ));
    state.poll_serial(Instant::now());
    assert_eq!(
        *wire.lock().unwrap(),
        ["TIMING:25,250,450", "LINK:AUTO", "INFO"]
    );
}

#[test]
fn switch_host_rename_and_raw_commands_reach_the_pad() {
    let (mut state, wire) = connected_state();
    let events = state.apply(Command::SwitchHost { slot: 1 });
    assert!(events.iter().any(|e| matches!(e,
        Event::Console { direction: Direction::Out, line } if line == "[TX-USB] HOST:2")));
    state.apply(Command::RenameDevice {
        name: "  Studio ".into(),
    });
    state.apply(Command::SendCommand { line: "WHO".into() });
    assert_eq!(*wire.lock().unwrap(), ["HOST:2", "NAME:Studio", "WHO"]);

    assert!(
        failed(&state.apply(Command::RenameDevice {
            name: "x".repeat(25)
        }))
        .is_some()
    );
    assert!(
        failed(&state.apply(Command::SendCommand {
            line: "a\nb".into()
        }))
        .is_some()
    );
    assert_eq!(wire.lock().unwrap().len(), 3, "bad input is never written");
}

#[test]
fn timing_is_written_to_the_pad_and_range_checked() {
    let (mut state, wire) = connected_state();
    state.apply(Command::SetTiming {
        field: TimingField::DebounceMs,
        value: 30,
    });
    assert_eq!(*wire.lock().unwrap(), ["TIMING:30,250,450"]);
    assert_eq!(state.config.debounce_ms, 30);

    let events = state.apply(Command::SetTiming {
        field: TimingField::HoldTimeoutMs,
        value: 5000,
    });
    assert!(failed(&events).is_some_and(|m| m.contains("100-3000")));
    assert_eq!(state.config.hold_timeout_ms, 450);
    assert_eq!(wire.lock().unwrap().len(), 1);
}

#[test]
fn commands_without_a_pad_fail_honestly() {
    let mut state = state();
    let events = state.apply(Command::SwitchHost { slot: 0 });
    assert_eq!(failed(&events), Some("No pad connected"));
}

#[test]
fn replies_update_the_snapshot_and_refusals_surface() {
    let mut state = state();
    state.on_line(TransportLink::Wired, "TIMING:OK:30,250,450".into());
    assert_eq!(state.device.timing, Some([30, 250, 450]));
    let events = state.on_line(TransportLink::Wired, "HOST:ERR".into());
    assert!(failed(&events).is_some_and(|m| m.contains("HOST:ERR")));
}

#[test]
fn changing_the_input_link_policy_tells_the_pad() {
    let (mut state, wire) = connected_state();
    let before = wire.lock().unwrap().len();
    state.apply(Command::SetInputLink {
        policy: InputLinkPolicy::Bluetooth,
    });
    assert_eq!(wire.lock().unwrap()[before..], ["LINK:BLE"]);
}

#[test]
fn changing_the_input_link_does_not_save_other_edits() {
    let (mut state, _wire) = connected_state();
    state.apply(Command::SelectButton { index: 3 });
    state.apply(Command::SetLabel {
        text: "Not saved yet".into(),
    });
    state.apply(Command::SetInputLink {
        policy: InputLinkPolicy::Bluetooth,
    });

    let stored = crate::storage::load_config(&state.paths).config;
    assert_eq!(stored.input_link, InputLinkPolicy::Bluetooth);
    assert_ne!(stored.modes[0].buttons[3].label, "Not saved yet");
    assert!(state.snapshot().dirty, "the label edit is still unsaved");
}

#[test]
fn the_theme_choice_is_remembered() {
    use crate::snapshot::ThemePref;
    let (mut state, _wire) = connected_state();
    assert_eq!(state.snapshot().theme, ThemePref::System);
    state.apply(Command::SetTheme {
        theme: ThemePref::Dark,
    });
    assert_eq!(state.snapshot().theme, ThemePref::Dark);
    assert_eq!(
        crate::storage::load_theme(&state.paths),
        ThemePref::Dark,
        "the choice must survive a restart"
    );
}

#[test]
fn the_app_opts_in_to_padtype_only_when_offered_and_not_yet_on() {
    let (mut state, wire) = connected_state();
    let before = wire.lock().unwrap().len();
    // Older firmware lists no capabilities: nothing is sent.
    state.on_line(
        TransportLink::Wired,
        "INFO:name=P,mode=DESKTOP,host=1,proto=2,version=2.9.3".into(),
    );
    assert_eq!(wire.lock().unwrap().len(), before);
    // Offered, not on: ask for it.
    let info = "INFO:name=P,mode=DESKTOP,host=1,proto=2,version=2.10.0,caps=padtype,capson=";
    state.on_line(TransportLink::Wired, info.into());
    assert_eq!(wire.lock().unwrap().last().unwrap(), "CAPS:padtype");
    // Already on: do not ask again.
    let sent = wire.lock().unwrap().len();
    state.on_line(
        TransportLink::Wired,
        "INFO:name=P,mode=DESKTOP,host=1,proto=2,version=2.10.0,caps=padtype,capson=padtype".into(),
    );
    assert_eq!(wire.lock().unwrap().len(), sent);
}

#[test]
fn the_keymap_is_copied_to_the_pad_after_connecting() {
    let (mut state, wire) = connected_state();
    pump(&mut state, Instant::now(), 4000);
    let sent = wire.lock().unwrap().clone();
    assert!(
        sent.first().is_some_and(|l| l.starts_with("ACTCLR")),
        "{sent:?}"
    );
    assert!(sent.iter().any(|l| l.starts_with("ACT2:")));
    // The background `INFO` poll keeps ticking once the upload is over.
    let upload: Vec<&String> = sent.iter().filter(|l| *l != "INFO").collect();
    assert_eq!(upload.last().map(|l| l.as_str()), Some("ACTSAVE"));
}

#[test]
fn pairing_mode_lines_update_device_state() {
    let mut state = state();
    state.on_line(
        TransportLink::Wired,
        "INFO:name=Desk,mode=DESKTOP,host=1,proto=2,version=2.11.0,pair=1".into(),
    );
    assert_eq!(state.device.pairing, Some(true));

    let events = state.on_line(TransportLink::Wired, "PAIR:TIMEOUT".into());
    assert_eq!(state.device.pairing, Some(false));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Toast { message, .. } if message.contains("timed out")))
    );

    let events = state.on_line(TransportLink::Wired, "PAIR:ON:1".into());
    assert_eq!(state.device.pairing, Some(true));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Toast { message, .. } if message.contains("60 s")))
    );

    let events = state.on_line(TransportLink::Wired, "PAIR:OK:1".into());
    assert_eq!(state.device.pairing, Some(false));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Toast { message, .. } if message.contains("paired")))
    );
}
