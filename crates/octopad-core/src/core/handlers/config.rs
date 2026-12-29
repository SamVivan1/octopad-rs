//! Editing the profile: buttons, actions, timings, save, reset, import and export.

use crate::actions::runner::Job;
use crate::command::{Command, TimingField};
use crate::config::{self, Action, TriggerSlot};
use crate::event::{Event, Level};
use crate::storage::{self};

use crate::core::state::AppState;

/// Seconds between "Try it" and the keys of a text or shortcut action.
const TEST_TYPING_DELAY: u32 = 3;

pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event> {
    let mut events = Vec::new();
    if command.touches(config::RESERVED_BUTTON as u8, state.selected_button) {
        events.push(Event::failed(
            "Button B1 controls the pad (layer, host) and cannot be changed",
        ));
        return events;
    }
    match command {
        Command::SetMode { index } => {
            let index = (index as usize).min(state.config.modes.len().saturating_sub(1));
            // Picking a tab other than the pad's layer means "let me edit
            // that one": stop following so the next press does not undo it.
            if state.follow_pad
                && state
                    .device
                    .pad_mode
                    .is_some_and(|mode| mode.index() != index)
            {
                state.follow_pad = false;
                if let Err(error) = storage::save_follow_pad(&state.paths, false) {
                    events.push(Event::failed(error.to_string()));
                }
            }
            state.mode_index = index as u8;
            state.config.active_mode_index = index as u8;
        }
        Command::SelectButton { index } => {
            state.selected_button = (index as usize).min(config::BUTTON_COUNT - 1) as u8;
        }
        Command::SetLabel { text } => {
            if let Some(button) = state.button_mut() {
                button.label = text;
            }
            state.refresh_dirty();
        }
        Command::SetAction {
            trigger,
            index,
            action,
        } => {
            if let Some(button) = state.button_mut() {
                // A key the user never named follows what it does.
                let automatic = button.label_is_automatic();
                let mut actions = button.actions(trigger);
                if index < actions.len() {
                    actions[index] = action;
                } else {
                    actions.push(action);
                }
                *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                if automatic && let Some(label) = button.first_action().and_then(|a| a.auto_label())
                {
                    button.label = label;
                }
            }
            state.refresh_dirty();
        }
        Command::AddAction { trigger, action } => {
            if let Some(button) = state.button_mut() {
                let mut actions = button.actions(trigger);
                actions.push(action.unwrap_or_else(|| config::default_action("none")));
                *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
            }
            state.refresh_dirty();
        }
        Command::RemoveAction { trigger, index } => {
            if let Some(button) = state.button_mut() {
                let mut actions = button.actions(trigger);
                if index < actions.len() {
                    actions.remove(index);
                }
                if actions.is_empty() {
                    actions.push(Action::none());
                }
                *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
            }
            state.refresh_dirty();
        }
        Command::MoveAction {
            trigger,
            index,
            delta,
        } => {
            if let Some(button) = state.button_mut() {
                let mut actions = button.actions(trigger);
                if let Some(target) = index.checked_add_signed(delta as isize)
                    && index < actions.len()
                    && target < actions.len()
                {
                    actions.swap(index, target);
                    *button.slot_mut(trigger) = TriggerSlot::from_actions(actions);
                }
            }
            state.refresh_dirty();
        }
        Command::SwapButtons { a, b } => {
            let mode = state.mode_index as usize;
            let pair = (
                state.config.button(mode, a as usize).cloned(),
                state.config.button(mode, b as usize).cloned(),
            );
            if let (Some(first), Some(second)) = pair {
                for (index, other) in [(a, &second), (b, &first)] {
                    if let Some(button) = state.config.button_mut(mode, index as usize) {
                        button.take_from(other);
                    }
                }
                state.selected_button = b;
            }
        }
        Command::PasteButton { index, button } => {
            state.selected_button = (index as usize).min(config::BUTTON_COUNT - 1) as u8;
            if let Some(target) = state.button_mut() {
                target.take_from(&button);
            }
        }
        Command::ClearButton { index } => {
            state.selected_button = (index as usize).min(config::BUTTON_COUNT - 1) as u8;
            if let Some(target) = state.button_mut() {
                target.take_from(&config::Button::default());
            }
        }
        Command::Undo => state.undo(),
        Command::TestAction { trigger, index } => {
            let action = state
                .button_mut()
                .and_then(|button| button.actions(trigger).get(index).cloned())
                .unwrap_or_else(Action::none);
            if action.is_none() || !action.is_ready() {
                events.push(Event::failed("This action is not set up yet"));
                return events;
            }
            let mut actions = Vec::new();
            // Keys go to the window in front, and right now that is ours.
            if action.is("text") || action.is("shortcut") {
                actions.push(Action::new("delay").with("seconds", TEST_TYPING_DELAY));
                events.push(Event::toast(
                    Level::Info,
                    format!(
                        "Click the window that should get the keys: they come in \
                         {TEST_TYPING_DELAY} seconds"
                    ),
                ));
            }
            actions.push(action);
            state.pending_jobs.push(Job {
                label: "Test".into(),
                hud_title: Some("Test".into()),
                mode: Some(crate::core::mode_id(state.mode_index)),
                actions,
            });
        }
        Command::SetTiming { field, value } => {
            let (label, range) = match field {
                TimingField::DebounceMs => ("Debounce", 0..=200),
                TimingField::ClickTimeoutMs => ("Click timeout", 50..=2000),
                TimingField::HoldTimeoutMs => ("Hold timeout", 100..=3000),
            };
            if !range.contains(&value) {
                events.push(Event::failed(format!(
                    "{label} must be {}-{} ms",
                    range.start(),
                    range.end()
                )));
            } else {
                match field {
                    TimingField::DebounceMs => state.config.debounce_ms = value,
                    TimingField::ClickTimeoutMs => state.config.click_timeout_ms = value,
                    TimingField::HoldTimeoutMs => state.config.hold_timeout_ms = value,
                }
                state.refresh_dirty();
                // The pad is authoritative: write it when one is connected.
                if state.serial.connected || state.ble.connected {
                    let line = crate::protocol::timing_command(&state.config);
                    events.extend(state.send_events(&line));
                }
            }
        }
        Command::Save => match storage::save_config(&state.paths, &state.config) {
            Ok(()) => {
                state.mark_saved();
                events.push(Event::toast(Level::Success, "Configuration saved"));
                // The pad types from its own copy of the keymap.
                events.extend(state.auto_sync(std::time::Instant::now()));
            }
            Err(error) => events.push(Event::failed(error.to_string())),
        },
        Command::ResetToDefault => {
            let slot = state.config.host_slot;
            state.config = config::default_config();
            state.config.host_slot = slot;
            state.active_preset = None;
            state.mode_index = 0;
            state.forget_undo();
            state.refresh_dirty();
            events.push(Event::toast(Level::Info, "Factory configuration loaded"));
        }
        Command::ImportProfile { text } => {
            events.push(state.import_text(&text, "Profile"));
        }
        Command::ImportProfileFile { path } => {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            match std::fs::read_to_string(&path) {
                Ok(text) => events.push(state.import_text(&text, &name)),
                Err(error) => events.push(Event::failed(format!(
                    "Could not read {}: {error}",
                    path.display()
                ))),
            }
        }
        Command::ExportProfileFile { path } => {
            match storage::export_profile(&path, &state.config) {
                Ok(()) => events.push(Event::toast(
                    Level::Info,
                    format!("Exported profile to {}", path.display()),
                )),
                Err(error) => events.push(Event::failed(format!(
                    "Could not export to {}: {error}",
                    path.display()
                ))),
            }
        }
        Command::ExportProfile => {
            events.push(Event::ProfileExported {
                text: serde_json::to_string_pretty(&state.config.to_value()).unwrap_or_default(),
            });
        }
        Command::SetInputLink { policy } => {
            state.links.set_policy(policy);
            state.config.input_link = policy;
            state.saved_config.input_link = policy;
            // Only the policy is saved: other edits wait for Save.
            let mut stored = storage::load_config(&state.paths).config;
            stored.input_link = policy;
            if let Err(error) = storage::save_config(&state.paths, &stored) {
                events.push(Event::failed(error.to_string()));
            }
            state.refresh_dirty();
            state.refresh_ble_initial();
            events.extend(state.send_line(crate::protocol::link_command(policy)).ok());
        }
        Command::SetTheme { theme } => {
            state.theme = theme;
            if let Err(error) = storage::save_theme(&state.paths, theme) {
                events.push(Event::failed(error.to_string()));
            }
        }
        Command::SetFollowPad { follow } => {
            state.follow_pad = follow;
            if let Err(error) = storage::save_follow_pad(&state.paths, follow) {
                events.push(Event::failed(error.to_string()));
            }
            state.follow_pad_mode();
        }
        Command::SetWelcomeDismissed { dismissed } => {
            state.welcome_dismissed = dismissed;
            if let Err(error) = storage::save_welcome_dismissed(&state.paths, dismissed) {
                events.push(Event::failed(error.to_string()));
            }
        }
        _ => unreachable!("apply() routes only this group here"),
    }
    events
}
