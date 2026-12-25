//! Running an action. Dispatch and messages are platform-neutral and mirror
//! `execute_action` in the Python app's `platform_actions.py`; only
//! [`SystemActions`] needs an operating system.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Action;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
}

impl ActionResult {
    pub fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
        }
    }

    pub fn fail(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
        }
    }
}

/// One audio output device, for the `audio_output` action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// One DDC/CI VCP `0x60` (Input Source) option reported by a monitor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInputOption {
    pub code: u8,
    pub label: String,
}

/// One DDC/CI-capable monitor discovered on this machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub current_input: Option<u8>,
    pub inputs: Vec<MonitorInputOption>,
}

/// What an operating system must be able to do.
pub trait SystemActions: Send {
    fn shortcut(&mut self, modifiers: &[String], key: &str) -> ActionResult;
    fn text(&mut self, text: &str) -> ActionResult;
    /// `PLAY_PAUSE`, `NEXT_TRACK`, `PREV_TRACK`.
    fn media(&mut self, key: &str) -> ActionResult;
    /// Change the speaker volume by `delta` (1.0 = 100 %).
    fn volume(&mut self, delta: f32) -> ActionResult;
    fn toggle_mute(&mut self) -> ActionResult;
    fn toggle_mic(&mut self) -> ActionResult;
    fn lock_screen(&mut self) -> ActionResult;
    fn open_terminal(&mut self) -> ActionResult;
    fn screenshot(&mut self) -> ActionResult;
    fn launch(&mut self, target: &str) -> ActionResult;
    fn switch_output(&mut self, device_id: &str) -> ActionResult;
    fn outputs(&mut self) -> Vec<AudioOutput>;
    fn monitors(&mut self) -> Vec<MonitorInfo>;
    fn monitor_input(&mut self, monitor_id: Option<&str>) -> Option<u8>;
    fn set_monitor_input(&mut self, monitor_id: Option<&str>, code: u8) -> ActionResult;
    /// Run a script in the background; never waits for it.
    fn script(&mut self, script: &str) -> ActionResult;
}

/// What an action can ask of the pad.
pub trait PadControl {
    fn send_command(&mut self, line: &str) -> bool;
    /// `slot` is 0-based; the wire value is `slot + 1`.
    fn switch_host(&mut self, slot: u8) -> bool;
}

/// Home Assistant, reached from `ha_webhook` and `home_assistant` actions.
pub trait HomeAssistant {
    fn webhook(&mut self, url: &str, payload: &serde_json::Value) -> ActionResult;
    fn call_service(
        &mut self,
        domain: &str,
        service: &str,
        entity_id: &str,
        data: &serde_json::Value,
    ) -> ActionResult;
}

/// Longest `delay` action the executor accepts.
pub const MAX_DELAY_SECONDS: f64 = 600.0;

pub struct Executor<'a> {
    pub system: &'a mut dyn SystemActions,
    pub pad: &'a mut dyn PadControl,
    pub home_assistant: &'a mut dyn HomeAssistant,
    pub sleep: &'a dyn Fn(Duration),
}

impl Executor<'_> {
    pub fn execute(&mut self, action: &Action) -> ActionResult {
        match action.kind.as_str() {
            "mode_toggle" => {
                ActionResult::ok("Mode layer is controlled by the macropad firmware (LED)")
            }
            "host_switch" => self.host_switch(action),
            "delay" => self.delay(action),
            "shortcut" => self
                .system
                .shortcut(&action.strings_field("modifiers"), action.str_field("key")),
            "text" => {
                let text = action.str_field("text");
                if text.is_empty() {
                    ActionResult::fail("Empty text")
                } else {
                    self.system.text(text)
                }
            }
            "media" => match action.str_field("mediaKey") {
                "MUTE" => self.system.toggle_mute(),
                "VOL_UP" => self.system.volume(0.05),
                "VOL_DOWN" => self.system.volume(-0.05),
                key => self.system.media(key),
            },
            "audio_output" => self.audio_output(action),
            "monitor_input" => self.monitor_input(action),
            "launch_app" => {
                let target = match action.str_field("desktopId") {
                    "" => action.str_field("path"),
                    id => id,
                };
                if target.is_empty() {
                    ActionResult::fail("Target path or application is empty")
                } else {
                    self.system.launch(target)
                }
            }
            "system_action" => self.system_preset(action.str_field("presetId")),
            "bash_script" => {
                let script = action.str_field("script").trim();
                if script.is_empty() {
                    ActionResult::fail("Script content is empty")
                } else {
                    self.system.script(script)
                }
            }
            "ha_webhook" => {
                let url = action.str_field("url").trim();
                if url.is_empty() {
                    return ActionResult::fail("Home Assistant Webhook URL is empty");
                }
                let payload = action
                    .fields
                    .get("payload")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                self.home_assistant.webhook(url, &payload)
            }
            "home_assistant" | "ha_service" => self.home_assistant_service(action),
            other => ActionResult::fail(format!("Unknown action type: {other}")),
        }
    }

    fn host_switch(&mut self, action: &Action) -> ActionResult {
        let target = action.fields.get("host");
        let wants_next = match target {
            None => true,
            Some(value) => value
                .as_str()
                .is_some_and(|text| text.eq_ignore_ascii_case("next")),
        };
        if wants_next {
            return if self.pad.send_command("HOST:NEXT") {
                ActionResult::ok("Switched the pad to the next host")
            } else {
                ActionResult::fail("Pad is not connected")
            };
        }
        let slot = target.and_then(|value| match value {
            serde_json::Value::Number(n) => n.as_i64(),
            serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        });
        match slot {
            Some(slot) if (0..=255).contains(&slot) => {
                if self.pad.switch_host(slot as u8) {
                    ActionResult::ok(format!("Switched the pad to Host {}", slot + 1))
                } else {
                    ActionResult::fail("Pad is not connected")
                }
            }
            _ => ActionResult::fail("Invalid host target"),
        }
    }

    fn delay(&mut self, action: &Action) -> ActionResult {
        let seconds = match action.fields.get("seconds") {
            None => 0.5,
            Some(value) => match value {
                serde_json::Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                serde_json::Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
                _ => f64::NAN,
            },
        };
        if !seconds.is_finite() {
            return ActionResult::fail("Delay needs a valid duration.");
        }
        let seconds = seconds.clamp(0.0, MAX_DELAY_SECONDS);
        (self.sleep)(Duration::from_secs_f64(seconds));
        ActionResult::ok(format!("Waited {seconds}s."))
    }

    /// Cycles through the configured `sinks`, starting after the current default.
    fn audio_output(&mut self, action: &Action) -> ActionResult {
        let sinks: Vec<&serde_json::Map<String, serde_json::Value>> = action
            .fields
            .get("sinks")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_object)
                    .filter(|sink| {
                        sink.get("name")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|name| !name.is_empty())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let name_of = |sink: &serde_json::Map<String, serde_json::Value>| {
            sink.get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if sinks.is_empty() {
            return ActionResult::fail("No audio output selected");
        }
        let current = self
            .system
            .outputs()
            .into_iter()
            .find(|output| output.is_default)
            .map(|output| output.id)
            .unwrap_or_default();
        let position = sinks.iter().position(|sink| name_of(sink) == current);
        let next = position.map_or(0, |at| (at + 1) % sinks.len());
        let target = name_of(sinks[next]);
        let result = self.system.switch_output(&target);
        if !result.ok {
            return result;
        }
        let label = sinks[next]
            .get("description")
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map_or_else(|| target.clone(), ToOwned::to_owned);
        ActionResult::ok(format!("Audio output: {label}"))
    }

    /// Switches a monitor's DDC/CI input source (VCP `0x60`): one entry sets
    /// it directly; two or more cycle past the current input.
    fn monitor_input(&mut self, action: &Action) -> ActionResult {
        use crate::platform::monitor::{next_input_in_cycle, parse_vcp_code, standard_input_label};

        let monitor = action.str_field("monitor").trim();
        let monitor_id =
            (!monitor.is_empty() && !monitor.eq_ignore_ascii_case("auto")).then_some(monitor);
        let inputs: Vec<(u8, String)> = action
            .fields
            .get("inputs")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let obj = item.as_object()?;
                        let code = parse_vcp_code(obj.get("code")?)?;
                        let label = obj
                            .get("label")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                            .map_or_else(|| standard_input_label(code), ToOwned::to_owned);
                        Some((code, label))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if inputs.is_empty() {
            return ActionResult::fail("No monitor input selected");
        }
        let skip_if_current = action
            .fields
            .get("skipIfCurrent")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if inputs.len() == 1 {
            let (code, label) = &inputs[0];
            if skip_if_current && self.system.monitor_input(monitor_id) == Some(*code) {
                return ActionResult::ok(format!("Monitor already on {label} (0x{code:02X})"));
            }
            return self.system.set_monitor_input(monitor_id, *code);
        }
        let current = self.system.monitor_input(monitor_id);
        let Some((code, label)) = next_input_in_cycle(&inputs, current) else {
            return ActionResult::fail("No monitor input selected");
        };
        let result = self.system.set_monitor_input(monitor_id, code);
        if result.ok {
            ActionResult::ok(format!("Monitor input: {label} (0x{code:02X})"))
        } else {
            result
        }
    }

    fn system_preset(&mut self, preset: &str) -> ActionResult {
        match preset {
            "mic_toggle_mute" => self.system.toggle_mic(),
            "volume_toggle_mute" => self.system.toggle_mute(),
            "volume_up_5" => self.system.volume(0.05),
            "volume_down_5" => self.system.volume(-0.05),
            "lock_screen" => self.system.lock_screen(),
            "open_terminal" => self.system.open_terminal(),
            "screenshot_interactive" => self.system.screenshot(),
            "media_play_pause" => self.system.media("PLAY_PAUSE"),
            "media_next" => self.system.media("NEXT_TRACK"),
            "media_prev" => self.system.media("PREV_TRACK"),
            "" => ActionResult::fail("Unknown preset: None"),
            other => ActionResult::fail(format!("Unknown preset: {other}")),
        }
    }

    fn home_assistant_service(&mut self, action: &Action) -> ActionResult {
        let entity_id = match action.str_field("entityId") {
            "" => action.str_field("entity_id"),
            id => id,
        };
        let mut domain = action.str_field("domain");
        if domain.is_empty()
            && let Some((prefix, _)) = entity_id.split_once('.')
        {
            domain = prefix;
        }
        let service = match action.fields.get("service") {
            None => "toggle",
            Some(value) => value.as_str().unwrap_or(""),
        };
        if domain.is_empty() || service.is_empty() {
            return ActionResult::fail("Home Assistant domain or service not set");
        }
        let data = action
            .fields
            .get("data")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        self.home_assistant
            .call_service(domain, service, entity_id, &data)
    }
}

/// One step of a trigger's action list, as reported to the console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepReport {
    pub kind: String,
    pub result: ActionResult,
}

impl Executor<'_> {
    /// Run a trigger's actions in order. `none` slots are skipped; after the
    /// first failure the rest is not run (same as the Python daemon). Each
    /// executed step is passed to `report` as it finishes.
    pub fn run_sequence(
        &mut self,
        actions: &[Action],
        report: &mut dyn FnMut(&StepReport),
    ) -> Vec<StepReport> {
        let mut done = Vec::new();
        for action in actions.iter().filter(|action| !action.is_none()) {
            let step = StepReport {
                kind: action.kind.clone(),
                result: self.execute(action),
            };
            report(&step);
            let failed = !step.result.ok;
            done.push(step);
            if failed {
                break;
            }
        }
        done
    }
}

pub use crate::platform::fallback::UnsupportedPlatform;

/// Home Assistant until M4: refuses by saying so.
pub struct HomeAssistantNotReady;

impl HomeAssistant for HomeAssistantNotReady {
    fn webhook(&mut self, _: &str, _: &serde_json::Value) -> ActionResult {
        ActionResult::fail("Home Assistant actions arrive in a later milestone (M4)")
    }
    fn call_service(&mut self, _: &str, _: &str, _: &str, _: &serde_json::Value) -> ActionResult {
        ActionResult::fail("Home Assistant actions arrive in a later milestone (M4)")
    }
}

pub mod pad;
pub mod runner;

#[cfg(test)]
mod tests;
