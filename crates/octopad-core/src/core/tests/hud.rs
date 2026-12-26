//! Core tests: on-screen HUD settings and events.

use super::common::*;
use crate::config::Action;
use crate::core::*;
use crate::event::HudKind;
use crate::snapshot::{HudPosition, HudSettings};

fn huds(events: &[Event]) -> Vec<&Event> {
    events
        .iter()
        .filter(|e| matches!(e, Event::Hud { .. }))
        .collect()
}

#[test]
fn set_hud_settings_persists_in_ui_json_and_updates_snapshot() {
    let (core, dir) = start("hud-cmd");
    let settings = HudSettings {
        osd_enabled: false,
        cheat_sheet_on_layer_switch: false,
        position: HudPosition::TopLeft,
        osd_duration_ms: 200,
        cheat_sheet_duration_ms: 50_000,
    };
    core.send(Command::SetHudSettings { settings });
    let snap = wait_for(&core, |s| !s.hud.osd_enabled);
    assert!(!snap.hud.cheat_sheet_on_layer_switch);
    assert_eq!(snap.hud.position, HudPosition::TopLeft);
    assert_eq!(snap.hud.osd_duration_ms, 500);
    assert_eq!(snap.hud.cheat_sheet_duration_ms, 15_000);
    assert_eq!(storage::load_hud_settings(&CorePaths::at(dir)), snap.hud);
}

#[test]
fn layer_hud_fires_only_when_layer_changes_after_initial_report() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);

    let first = state.on_line(
        TransportLink::Wired,
        "INFO:name=Pad,mode=DESKTOP,host=1,app=1,version=2.10.1".into(),
    );
    assert!(
        huds(&first).is_empty(),
        "initial INFO must not trigger a layer-switch HUD"
    );

    let same = state.on_line(TransportLink::Wired, "MODE: DESKTOP".into());
    assert!(huds(&same).is_empty());

    let changed = state.on_line(TransportLink::Wired, "MODE: HOME ASSISTANT".into());
    assert_eq!(
        huds(&changed),
        vec![&Event::hud(
            HudKind::Layer,
            "Layer",
            "Home Assistant Mode",
            Some(ModeId::Ha)
        )]
    );

    let from_press = state.on_line(TransportLink::Wired, "[DESKTOP] Button 2 -> SINGLE".into());
    assert!(huds(&from_press).contains(&&Event::hud(
        HudKind::Layer,
        "Layer",
        "Desktop Mode",
        Some(ModeId::Desktop)
    )));
}

#[test]
fn host_switch_emits_host_hud_event() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);
    let events = state.on_line(TransportLink::Wired, "HOST:OK:2".into());
    assert_eq!(
        huds(&events),
        vec![&Event::hud(
            HudKind::Host,
            "Host 2",
            "Active host switched",
            None
        )]
    );
}

#[test]
fn applying_builtin_and_user_presets_emits_preset_hud_events() {
    let mut state = state();
    let builtin = state.apply(Command::ApplyBuiltInPreset {
        id: "media_streaming".into(),
    });
    assert!(
        huds(&builtin)
            .iter()
            .any(|e| matches!(e, Event::Hud { kind: HudKind::Preset, title, .. } if title == "Preset"))
    );

    let saved = state.apply(Command::SavePreset {
        name: "Work".into(),
        overwrite: false,
    });
    assert!(failed(&saved).is_none());

    let loaded = state.apply(Command::ApplyUserPreset {
        name: "work".into(),
    });
    assert_eq!(
        huds(&loaded),
        vec![&Event::hud(
            HudKind::Preset,
            "Preset",
            "work",
            Some(mode_id(state.mode_index))
        )]
    );
}

#[test]
fn pad_typed_press_emits_hud_without_leaking_raw_text() {
    let mut state = state();
    state.links.set_connected(TransportLink::Wired, true);
    state.saved_config.button_mut(0, 2).unwrap().label = "Secret key".into();
    bind(
        &mut state,
        0,
        2,
        Trigger::Single,
        vec![Action::new("text").with("text", "hunter2-password")],
    );

    let events = state.on_line(
        TransportLink::Wired,
        "[DESKTOP] Button 3 -> SINGLE (PAD)".into(),
    );
    assert_eq!(
        huds(&events),
        vec![&Event::hud_with_action(
            HudKind::Action,
            "B3",
            "Secret key",
            Some(ModeId::Desktop),
            Some("text".into()),
        )]
    );
    assert!(
        !format!("{events:?}").contains("hunter2-password"),
        "raw typed text must never appear in HUD events"
    );

    // Unnamed key falls back to "Text typed".
    state.saved_config.button_mut(0, 3).unwrap().label = "   ".into();
    bind(
        &mut state,
        0,
        3,
        Trigger::Single,
        vec![Action::new("text").with("text", "another-secret")],
    );
    let events = state.on_line(
        TransportLink::Wired,
        "[DESKTOP] Button 4 -> SINGLE (PAD)".into(),
    );
    assert_eq!(
        huds(&events),
        vec![&Event::hud_with_action(
            HudKind::Action,
            "B4",
            "Text typed",
            Some(ModeId::Desktop),
            Some("text".into()),
        )]
    );
}
