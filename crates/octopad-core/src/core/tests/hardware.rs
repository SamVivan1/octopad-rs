//! Core tests: hardware.

use super::common::*;
use crate::command::TimingField;
use crate::config::InputLinkPolicy;
use crate::config::{Action, Config, TriggerSlot};
use crate::core::*;

/// Needs a pad on USB and the Python app closed.
#[test]
#[ignore = "needs a pad on USB"]
fn hardware_connect_release_reconnect() {
    let mut options = CoreOptions::at(dir("hw"));
    options.hardware = true;
    let core = Core::start(options);
    let wait = |want: bool| {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if core.snapshot().serial.connected == want {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };
    assert!(wait(true), "pad never connected");
    let snap = core.snapshot();
    println!("{:?} {:?}", snap.serial, snap.device);
    assert!(snap.links.wired_connected);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && core.snapshot().device.protocol_version.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("{:?}", core.snapshot().device);
    assert!(
        core.snapshot().device.protocol_version.is_some(),
        "INFO reply never arrived"
    );
    core.send(Command::ReleaseUsb);
    assert!(wait(false), "release did not disconnect");
    core.send(Command::ReconnectUsb);
    assert!(wait(true), "reconnect failed");
}

/// Needs a pad in Bluetooth range, paired, and the Python app closed.
#[test]
#[ignore = "needs a pad over Bluetooth"]
fn hardware_ble_connects() {
    let mut options = CoreOptions::at(dir("ble"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end && !core.snapshot().ble.connected {
        if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(200)) {
            println!("{event:?}");
        }
    }
    let snap = core.snapshot();
    println!("ble: {:?}", snap.ble);
    assert!(snap.ble.connected, "BLE never connected: {:?}", snap.ble);
    // Collect the replies to TIMING and INFO.
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(200)) {
            println!("{event:?}");
        }
    }
}

/// Press any button on the pad within 25 s. Both links are up, so this also
/// proves a press reported twice runs once.
#[test]
#[ignore = "needs a pad and a human pressing a button"]
fn hardware_press_runs_once() {
    let mut options = CoreOptions::at(dir("press"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(40);
    let mut pressed = 0;
    let mut quiet_until = None;
    while Instant::now() < end {
        if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
            println!("{event:?}");
            if matches!(event, Event::ButtonPressed { .. }) {
                pressed += 1;
                quiet_until.get_or_insert(Instant::now() + Duration::from_secs(1));
            }
        }
        if quiet_until.is_some_and(|t| Instant::now() > t) {
            break;
        }
    }
    assert_eq!(pressed, 1, "expected exactly one press");
}

/// Press any button on the pad within 40 s. Every button is bound to a
/// harmless `delay 0`, so the whole path runs: pad line -> link arbitration
/// -> job -> runner thread -> console line, exactly once.
#[test]
#[ignore = "needs a pad and a human pressing a button"]
fn hardware_press_runs_one_sequence() {
    let tmp = dir("e2e");
    let paths = CorePaths::at(&tmp);
    // The pad reports presses over Bluetooth only (`link=BLE`), so a cable
    // plus the Auto policy would, correctly, ignore them.
    let mut config = Config {
        input_link: InputLinkPolicy::Bluetooth,
        ..Config::default()
    };
    for mode in 0..config.modes.len() {
        for button in 0..config.modes[mode].buttons.len() {
            for trigger in Trigger::ALL {
                let target = config.button_mut(mode, button).unwrap().slot_mut(trigger);
                *target = TriggerSlot::from_actions(vec![
                    Action::new("delay").with("seconds", 0),
                    Action::new("delay").with("seconds", 0),
                ]);
            }
        }
    }
    storage::save_config(&paths, &config).unwrap();
    let mut options = CoreOptions::at(&tmp);
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(40);
    let (mut pressed, mut steps, mut failures) = (0, 0, 0);
    let mut quiet_until = None;
    while Instant::now() < end {
        if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
            println!("{event:?}");
            match &event {
                Event::ButtonPressed { .. } => {
                    pressed += 1;
                    quiet_until.get_or_insert(Instant::now() + Duration::from_secs(2));
                }
                Event::Console { line, .. } if line.starts_with("[ACTION]") => steps += 1,
                Event::Failed { .. } => failures += 1,
                _ => {}
            }
        }
        if quiet_until.is_some_and(|t| Instant::now() > t) {
            break;
        }
    }
    assert_eq!(
        (pressed, steps, failures),
        (1, 2, 0),
        "one press, two steps, no failure"
    );
}

/// Writes values identical to what the pad already has, so nothing changes.
#[test]
#[ignore = "needs a pad on USB"]
fn hardware_commands_get_replies() {
    let mut options = CoreOptions::at(dir("cmd"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end && core.snapshot().device.active_host.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let device = core.snapshot().device.clone();
    let host = device.active_host.expect("INFO never answered");
    let name = device.name.clone().expect("no name");

    core.send(Command::SetTiming {
        field: TimingField::DebounceMs,
        value: 25,
    });
    core.send(Command::SwitchHost { slot: host - 1 });
    core.send(Command::RenameDevice { name: name.clone() });
    core.send(Command::SendCommand {
        line: "PING".into(),
    });

    let mut failures = Vec::new();
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
            println!("{event:?}");
            if let Event::Failed { message } = event {
                failures.push(message);
            }
        }
    }
    let after = core.snapshot().device.clone();
    println!("{after:?}");
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(after.timing, Some([25, 250, 450]));
    assert_eq!(after.active_host, Some(host));
    assert_eq!(after.name.as_deref(), Some(name.as_str()));
}

/// Prints every line the core sends and receives, with the time, in the same
/// order of work as `pywire.py` (M8-07): connect, idle, `PING`, timings again.
/// Compare the output with the Python app's wire log by eye.
#[test]
#[ignore = "talks to a real pad; prints the console transcript"]
fn hardware_transcript() {
    let mut options = CoreOptions::at(dir("transcript"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let start = Instant::now();
    let mut sent = (false, false);
    while start.elapsed() < Duration::from_secs(13) {
        if let Ok(Update::Event(Event::Console { direction, line })) =
            rx.recv_timeout(Duration::from_millis(50))
        {
            println!("{:6.2} {direction:?} {line}", start.elapsed().as_secs_f32());
        }
        if !sent.0 && start.elapsed() > Duration::from_secs(9) {
            sent.0 = true;
            core.send(Command::SendCommand {
                line: "PING".into(),
            });
        }
        if !sent.1 && start.elapsed() > Duration::from_secs(10) {
            sent.1 = true;
            core.send(Command::SetTiming {
                field: TimingField::DebounceMs,
                value: 25,
            });
        }
    }
}

/// Writes the default keymap to host slot 2 (index 1) only. Never run it
/// against slot 1 unless that is what you want.
#[test]
#[ignore = "writes the standalone action table of host slot 2 on a real pad"]
fn hardware_sync_writes_slot_two_only() {
    let mut options = CoreOptions::at(dir("sync"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end && !core.snapshot().serial.connected {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(core.snapshot().serial.connected, "no pad on USB");

    core.send(Command::SetHostSlot { slot: 1 });
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && core.snapshot().config.host_slot != 1 {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        core.snapshot().config.host_slot,
        1,
        "refusing to sync another slot"
    );

    core.send(Command::SyncFirmwareActions);
    let mut acts = Vec::new();
    let mut failures = Vec::new();
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end && core.snapshot().pad_synced != Some(true) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Update::Event(Event::Console {
                direction: Direction::Out,
                line,
            })) if line.contains("ACT") => acts.push(line),
            Ok(Update::Event(Event::Failed { message })) => failures.push(message),
            _ => {}
        }
        if core.snapshot().pad_synced == Some(false) {
            break;
        }
    }
    println!(
        "{} ACT lines, first {:?}, last {:?}",
        acts.len(),
        acts.first(),
        acts.last()
    );
    println!("failures: {failures:?}");
    assert!(
        acts.iter()
            .all(|l| l.contains("ACTCLR:1") || l.contains("ACT2:1,") || l.contains("ACTSAVE"))
    );
    assert_eq!(core.snapshot().pad_synced, Some(true), "{failures:?}");
}

/// Changes timing and name, drops the USB link, reconnects, checks that the
/// pad kept both, then puts the originals back.
#[test]
#[ignore = "changes then restores timing and name on a real pad"]
fn hardware_timing_and_name_survive_a_reconnect() {
    let mut options = CoreOptions::at(dir("persist"));
    options.hardware = true;
    let core = Core::start(options);
    let wait = |what: &str, mut ok: Box<dyn FnMut(&Snapshot) -> bool>| {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if ok(&core.snapshot()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out: {what}: {:?}", core.snapshot().device);
    };
    wait(
        "identity",
        Box::new(|s| s.device.timing.is_some() && s.device.name.is_some()),
    );
    let original = core.snapshot().device.clone();
    let name = original.name.clone().unwrap();
    let timing = original.timing.unwrap();
    println!("original: {name} {timing:?}");

    core.send(Command::SetTiming {
        field: TimingField::DebounceMs,
        value: timing[0] + 1,
    });
    core.send(Command::RenameDevice {
        name: format!("{name}-t"),
    });
    wait(
        "pad confirmed",
        Box::new({
            let want = timing[0] + 1;
            let renamed = format!("{name}-t");
            move |s| {
                s.device.timing.is_some_and(|t| t[0] == want)
                    && s.device.name.as_deref() == Some(renamed.as_str())
            }
        }),
    );

    // "Replug": close the port, forget the identity, open it again.
    core.send(Command::ReleaseUsb);
    wait(
        "released",
        Box::new(|s| !s.serial.connected && s.device.name.is_none()),
    );
    std::thread::sleep(Duration::from_millis(500));
    core.send(Command::ReconnectUsb);
    wait(
        "kept after reconnect",
        Box::new({
            let want = timing[0] + 1;
            let renamed = format!("{name}-t");
            move |s| {
                s.device.timing.is_some_and(|t| t[0] == want)
                    && s.device.name.as_deref() == Some(renamed.as_str())
            }
        }),
    );
    println!("survived: {:?}", core.snapshot().device);

    // Restore.
    core.send(Command::SetTiming {
        field: TimingField::DebounceMs,
        value: timing[0],
    });
    core.send(Command::RenameDevice { name: name.clone() });
    wait(
        "restored",
        Box::new({
            let name = name.clone();
            move |s| {
                s.device.timing == Some(timing) && s.device.name.as_deref() == Some(name.as_str())
            }
        }),
    );
    println!("restored: {:?}", core.snapshot().device);
}

/// Press a button about every 3 s for ~45 s. The policy changes every 15 s
/// (auto, wired, bluetooth) and the report says which link delivered what.
#[test]
#[ignore = "needs a pad on USB + BLE and a human pressing buttons"]
fn hardware_input_policy_phases() {
    let mut options = CoreOptions::at(dir("policy"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end
        && !(core.snapshot().serial.connected && core.snapshot().ble.connected)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    let snap = core.snapshot();
    println!(
        "links up: usb={} ble={}",
        snap.serial.connected, snap.ble.connected
    );
    assert!(
        snap.serial.connected && snap.ble.connected,
        "need both links"
    );
    println!("PRESS NOW");

    for policy in [
        InputLinkPolicy::Auto,
        InputLinkPolicy::Wired,
        InputLinkPolicy::Bluetooth,
    ] {
        core.send(Command::SetInputLink { policy });
        let (mut ran, mut ignored) = (Vec::new(), Vec::new());
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if let Ok(Update::Event(event)) = rx.recv_timeout(Duration::from_millis(100)) {
                match event {
                    Event::ButtonPressed { link, .. } => ran.push(link.label()),
                    Event::Console { line, .. } if line.starts_with("[IGNORED]") => {
                        ignored.push(line);
                    }
                    _ => {}
                }
            }
        }
        println!("{policy:?}: ran {ran:?}, ignored {}", ignored.len());
        for line in ignored.iter().take(3) {
            println!("    {line}");
        }
    }
}

/// Unplug the USB cable within 60 s, then plug it back within 60 s.
#[test]
#[ignore = "needs a human to unplug and replug the cable"]
fn hardware_unplug_and_replug() {
    let mut options = CoreOptions::at(dir("unplug"));
    options.hardware = true;
    let core = Core::start(options);
    let wait = |want: bool, secs: u64| {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if core.snapshot().serial.connected == want {
                return Some(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    };
    wait(true, 20).expect("pad not on USB");
    println!("UNPLUG THE CABLE NOW");
    let gone = wait(false, 60).expect("unplug was never noticed");
    let snap = core.snapshot();
    println!(
        "unplugged: serial={:?} wired_up={} device={:?}",
        snap.serial, snap.links.wired_connected, snap.device.name
    );
    println!("PLUG THE CABLE BACK NOW");
    let back = wait(true, 60).expect("replug was never noticed");
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end && core.snapshot().device.protocol_version.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let snap = core.snapshot();
    println!(
        "replugged after {:.1}s: {:?} {:?}",
        back.duration_since(gone).as_secs_f32(),
        snap.serial,
        snap.device
    );
    assert!(snap.device.protocol_version.is_some(), "not re-identified");
}

/// Drops the BLE link by hopping the pad to host 1 and back, then times the
/// automatic reconnect and counts the `TIMING`/`INFO` writes.
#[test]
#[ignore = "briefly moves the pad to the other host slot and back"]
fn hardware_ble_reconnects_by_itself() {
    let mut options = CoreOptions::at(dir("reconnect"));
    options.hardware = true;
    let core = Core::start(options);
    let rx = core.subscribe();
    let wait = |want: bool, secs: u64| {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if core.snapshot().ble.connected == want {
                return Some(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    };
    wait(true, 40).expect("BLE never connected");
    // Hop to the other host slot and back, whichever one this PC is on.
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && core.snapshot().device.active_host.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let home = core.snapshot().device.active_host.expect("host unknown") - 1;
    core.send(Command::SwitchHost { slot: 1 - home });
    wait(false, 15).expect("BLE did not drop");
    let dropped = Instant::now();
    core.send(Command::SwitchHost { slot: home });
    let back = wait(true, 60).expect("BLE did not reconnect");
    println!(
        "reconnected {:.1}s after the drop",
        back.duration_since(dropped).as_secs_f32()
    );
    std::thread::sleep(Duration::from_millis(1500));
    let writes: Vec<String> = rx
        .try_iter()
        .filter_map(|u| match u {
            Update::Event(Event::Console { line, .. }) if line.starts_with("[TX-BLE]") => {
                Some(line)
            }
            _ => None,
        })
        .collect();
    println!("BLE writes seen: {writes:?}");
    assert!(writes.iter().filter(|l| l.contains("TIMING")).count() >= 2);
    assert!(writes.iter().filter(|l| l.ends_with("INFO")).count() >= 2);
}

/// Flashes the pad's firmware over Bluetooth from the real signed feed.
#[test]
#[ignore = "flashes real firmware over Bluetooth"]
fn hardware_ble_firmware_update() {
    let mut options = CoreOptions::at(dir("ota"));
    options.hardware = true;
    let core = Core::start(options);
    let wait_for = |what: &str, secs: u64, ready: &dyn Fn(&Snapshot) -> bool| {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if ready(&core.snapshot()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!(
            "timed out waiting for {what}: {:?}",
            core.snapshot().updates
        );
    };
    wait_for("BLE", 40, &|s| s.ble.connected);
    wait_for("the pad's version", 20, &|s| {
        s.device.firmware_version.is_some()
    });
    let before = core.snapshot().device.firmware_version.clone();
    println!("pad firmware before: {before:?}");
    core.send(Command::CheckUpdates);
    wait_for("an offer", 60, &|s| {
        s.updates.phase == "available" || s.updates.phase == "error"
    });
    let offered = core.snapshot().updates.clone();
    println!("offer: {offered:?}");
    assert!(
        offered.firmware_version.is_some(),
        "no firmware offered: {offered:?}"
    );
    core.send(Command::InstallFirmware {
        transport: crate::command::FirmwareTransport::Ble,
    });
    let end = Instant::now() + Duration::from_secs(600);
    let mut last = String::new();
    while Instant::now() < end {
        let updates = core.snapshot().updates.clone();
        let line = format!(
            "{} {:.0}% {}",
            updates.phase,
            updates.progress * 100.0,
            updates.message
        );
        if line != last {
            println!("{line}");
            last = line;
        }
        if updates.phase == "done" || updates.phase == "error" {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let after = core.snapshot();
    println!(
        "final: {:?} pad {:?}",
        after.updates, after.device.firmware_version
    );
    assert_eq!(after.updates.phase, "done", "{:?}", after.updates);
}

/// Flashes the pad's firmware over USB (esptool) from the real signed feed.
#[test]
#[ignore = "flashes real firmware over USB"]
fn hardware_usb_firmware_update() {
    let mut options = CoreOptions::at(dir("otausb"));
    options.hardware = true;
    let core = Core::start(options);
    let wait_for = |what: &str, secs: u64, ready: &dyn Fn(&Snapshot) -> bool| {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if ready(&core.snapshot()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!(
            "timed out waiting for {what}: {:?}",
            core.snapshot().updates
        );
    };
    wait_for("BLE", 40, &|s| s.ble.connected);
    wait_for("the pad's version", 20, &|s| {
        s.device.firmware_version.is_some()
    });
    let before = core.snapshot().device.firmware_version.clone();
    println!("pad firmware before: {before:?}");
    core.send(Command::CheckUpdates);
    wait_for("an offer", 60, &|s| {
        s.updates.phase != "checking" && s.updates.phase != "idle"
            || s.updates.message == "OctoPad is up to date"
    });
    let offered = core.snapshot().updates.clone();
    println!("offer: {offered:?}");
    // The pad already runs the feed's version, so nothing is "offered"; a USB
    // flash of the same version is a recovery and is allowed.
    let _ = offered;
    core.send(Command::InstallFirmware {
        transport: crate::command::FirmwareTransport::Usb,
    });
    let end = Instant::now() + Duration::from_secs(600);
    let mut last = String::new();
    while Instant::now() < end {
        let updates = core.snapshot().updates.clone();
        let line = format!(
            "{} {:.0}% {}",
            updates.phase,
            updates.progress * 100.0,
            updates.message
        );
        if line != last {
            println!("{line}");
            last = line;
        }
        if updates.phase == "done" || updates.phase == "error" {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let after = core.snapshot();
    println!(
        "final: {:?} pad {:?}",
        after.updates, after.device.firmware_version
    );
    assert_eq!(after.updates.phase, "done", "{:?}", after.updates);
}
