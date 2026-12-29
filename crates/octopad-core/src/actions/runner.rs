//! Runs a press's action list off the worker thread, so a 600 s `delay` or a
//! slow webhook never freezes the transports. One thread, one job at a time:
//! two quick presses queue instead of typing over each other.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::{Executor, HomeAssistant, PadControl, SystemActions};
use crate::config::{Action, ModeId};
use crate::event::{Direction, Event, HudKind};
use crate::ha::http::Http;

/// What one press runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// "Button 3 / hold", used in the console line of every step.
    pub label: String,
    /// Short HUD title (e.g. "B3 · Hold"). Falls back to `label` when `None`.
    pub hud_title: Option<String>,
    /// Layer associated with the job, when triggered from a pad key.
    pub mode: Option<ModeId>,
    pub actions: Vec<Action>,
}

/// Where the runner reports; the core broadcasts to its subscribers.
pub type Report = Arc<dyn Fn(Event) + Send + Sync>;

pub struct ActionRunner {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl ActionRunner {
    pub fn spawn(
        system: Box<dyn SystemActions>,
        pad: Box<dyn PadControl + Send>,
        home_assistant: Box<dyn HomeAssistant + Send>,
        http: Arc<dyn Http>,
        report: Report,
    ) -> std::io::Result<Self> {
        let (jobs, queue) = unbounded();
        let thread = std::thread::Builder::new()
            .name("octopad-actions".into())
            .spawn(move || run(queue, system, pad, home_assistant, http, report))?;
        Ok(Self {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    /// Queue a job; false when the runner has stopped.
    pub fn submit(&self, job: Job) -> bool {
        self.jobs.as_ref().is_some_and(|tx| tx.send(job).is_ok())
    }

    pub fn sender(&self) -> Option<Sender<Job>> {
        self.jobs.clone()
    }
}

impl Drop for ActionRunner {
    fn drop(&mut self) {
        // Closing the queue ends the loop after the running job; do not wait
        // for a long `delay`.
        self.jobs.take();
        self.thread.take();
    }
}

fn run(
    queue: Receiver<Job>,
    mut system: Box<dyn SystemActions>,
    mut pad: Box<dyn PadControl + Send>,
    mut home_assistant: Box<dyn HomeAssistant + Send>,
    http: Arc<dyn Http>,
    report: Report,
) {
    let sleep = |duration: Duration| std::thread::sleep(duration);
    for job in queue {
        let mut executor = Executor {
            system: system.as_mut(),
            pad: pad.as_mut(),
            home_assistant: home_assistant.as_mut(),
            http: http.as_ref(),
            sleep: &sleep,
        };
        let label = job.label.clone();
        let hud_title = job.hud_title.clone().unwrap_or_else(|| label.clone());
        let mode = job.mode;
        let active_actions: Vec<&Action> = job.actions.iter().filter(|a| !a.is_none()).collect();
        let mut step_idx = 0usize;
        executor.run_sequence(&job.actions, &mut |step| {
            let action_hint = active_actions
                .get(step_idx)
                .map(|action| match step.kind.as_str() {
                    "system_action" => {
                        let preset = action.str_field("presetId");
                        if preset.is_empty() {
                            step.kind.clone()
                        } else {
                            preset.to_string()
                        }
                    }
                    "media" => {
                        let key = action.str_field("mediaKey");
                        if key.is_empty() {
                            step.kind.clone()
                        } else {
                            format!("media:{key}")
                        }
                    }
                    _ => step.kind.clone(),
                });
            step_idx += 1;

            report(Event::console(
                Direction::Info,
                format!("[ACTION] {label}: {}", step.result.message),
            ));
            if !step.result.ok {
                report(Event::failed(format!(
                    "{label}: {} failed: {}",
                    step.kind, step.result.message
                )));
                report(Event::hud_with_action(
                    HudKind::Error,
                    hud_title.clone(),
                    format!("{} failed: {}", step.kind, step.result.message),
                    mode,
                    action_hint,
                ));
            } else if !matches!(
                step.kind.as_str(),
                "mode_toggle" | "delay" | "none" | "host_switch"
            ) {
                // Never echo typed/pasted text (e.g. passwords or snippets) in the on-screen HUD.
                let detail = if step.kind == "text" {
                    "Text typed".to_string()
                } else if step.kind == "clipboard_paste" {
                    "Text pasted".to_string()
                } else {
                    step.result.message.clone()
                };
                report(Event::hud_with_action(
                    HudKind::Action,
                    hud_title.clone(),
                    detail,
                    mode,
                    action_hint,
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use super::*;
    use crate::actions::{HomeAssistantNotReady, UnsupportedPlatform};

    struct NoPad;
    impl PadControl for NoPad {
        fn send_command(&mut self, _: &str) -> bool {
            false
        }
        fn switch_host(&mut self, _: u8) -> bool {
            false
        }
    }

    fn collect() -> (Report, Arc<Mutex<Vec<Event>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        (
            Arc::new(move |event| sink.lock().unwrap().push(event)),
            seen,
        )
    }

    fn wait_for(seen: &Arc<Mutex<Vec<Event>>>, count: usize) -> Vec<Event> {
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= count {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        seen.lock().unwrap().clone()
    }

    #[test]
    fn steps_are_reported_in_order_and_a_failure_raises_a_banner() {
        let (report, seen) = collect();
        let runner = ActionRunner::spawn(
            Box::new(UnsupportedPlatform),
            Box::new(NoPad),
            Box::new(HomeAssistantNotReady),
            Arc::new(crate::ha::http::NoHttp),
            report,
        )
        .unwrap();
        assert!(runner.submit(Job {
            label: "Button 2 / hold".into(),
            hud_title: Some("B2 ━".into()),
            mode: Some(ModeId::Desktop),
            actions: vec![
                Action::new("delay").with("seconds", 0),
                Action::new("host_switch").with("host", 1),
                Action::new("delay"),
            ],
        }));
        let events = wait_for(&seen, 4);
        assert_eq!(
            events,
            [
                Event::console(Direction::Info, "[ACTION] Button 2 / hold: Waited 0s."),
                Event::console(
                    Direction::Info,
                    "[ACTION] Button 2 / hold: Pad is not connected"
                ),
                Event::failed("Button 2 / hold: host_switch failed: Pad is not connected"),
                Event::hud_with_action(
                    HudKind::Error,
                    "B2 ━",
                    "host_switch failed: Pad is not connected",
                    Some(ModeId::Desktop),
                    Some("host_switch".into()),
                ),
            ]
        );
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            seen.lock().unwrap().len(),
            4,
            "nothing ran after the failure"
        );
    }

    #[test]
    fn hud_events_skip_internal_steps_and_redact_typed_text() {
        use crate::actions::{ActionResult, AudioOutput, MonitorInfo};

        struct FakeSys;
        impl SystemActions for FakeSys {
            fn shortcut(&mut self, _: &[String], _: &str) -> ActionResult {
                ActionResult::ok("Shortcut sent")
            }
            fn text(&mut self, text: &str) -> ActionResult {
                ActionResult::ok(format!("Typed {text}"))
            }
            fn media(&mut self, _: &str) -> ActionResult {
                ActionResult::ok("Media sent")
            }
            fn volume(&mut self, _: f32) -> ActionResult {
                ActionResult::ok("Volume 50%")
            }
            fn toggle_mute(&mut self) -> ActionResult {
                ActionResult::ok("Speaker muted")
            }
            fn toggle_mic(&mut self) -> ActionResult {
                ActionResult::ok("Microphone muted")
            }
            fn lock_screen(&mut self) -> ActionResult {
                ActionResult::ok("Locked")
            }
            fn open_terminal(&mut self) -> ActionResult {
                ActionResult::ok("Terminal")
            }
            fn screenshot(&mut self) -> ActionResult {
                ActionResult::ok("Screenshot")
            }
            fn launch(&mut self, _: &str, _: &str, _: bool) -> ActionResult {
                ActionResult::ok("Launched")
            }
            fn open_url(&mut self, _: &str) -> ActionResult {
                ActionResult::ok("Opened link")
            }
            fn paste_text(&mut self, text: &str, _: bool, _: bool, _: bool) -> ActionResult {
                ActionResult::ok(format!("Pasted {text}"))
            }
            fn switch_output(&mut self, _: &str) -> ActionResult {
                ActionResult::ok("Switched")
            }
            fn outputs(&mut self) -> Vec<AudioOutput> {
                Vec::new()
            }
            fn monitors(&mut self) -> Vec<MonitorInfo> {
                Vec::new()
            }
            fn monitor_input(&mut self, _: Option<&str>) -> Option<u8> {
                None
            }
            fn set_monitor_input(&mut self, _: Option<&str>, _: u8) -> ActionResult {
                ActionResult::ok("Monitor switched")
            }
            fn adjust_monitor_vcp(
                &mut self,
                _: Option<&str>,
                _: bool,
                _: crate::platform::monitor::MonitorFeature,
                _: &crate::platform::monitor::MonitorVcpMode,
            ) -> ActionResult {
                ActionResult::ok("Brightness: 50%")
            }
            fn script(&mut self, _: &str) -> ActionResult {
                ActionResult::ok("Script started")
            }
        }

        let (report, seen) = collect();
        let runner = ActionRunner::spawn(
            Box::new(FakeSys),
            Box::new(NoPad),
            Box::new(HomeAssistantNotReady),
            Arc::new(crate::ha::http::NoHttp),
            report,
        )
        .unwrap();
        assert!(runner.submit(Job {
            label: "Button 3 / single".into(),
            hud_title: Some("B3".into()),
            mode: Some(ModeId::Desktop),
            actions: vec![
                Action::new("delay").with("seconds", 0),
                Action::new("mode_toggle"),
                Action::new("text").with("text", "super-secret-password"),
                Action::new("clipboard_paste").with("text", "secret-clipboard-snippet"),
                Action::new("system_action").with("presetId", "mic_toggle_mute"),
            ],
        }));
        let events = wait_for(&seen, 8);
        let huds: Vec<Event> = events
            .into_iter()
            .filter(|e| matches!(e, Event::Hud { .. }))
            .collect();
        assert_eq!(
            huds,
            [
                Event::hud_with_action(
                    HudKind::Action,
                    "B3",
                    "Text typed",
                    Some(ModeId::Desktop),
                    Some("text".into()),
                ),
                Event::hud_with_action(
                    HudKind::Action,
                    "B3",
                    "Text pasted",
                    Some(ModeId::Desktop),
                    Some("clipboard_paste".into()),
                ),
                Event::hud_with_action(
                    HudKind::Action,
                    "B3",
                    "Microphone muted",
                    Some(ModeId::Desktop),
                    Some("mic_toggle_mute".into()),
                ),
            ]
        );
    }

    #[test]
    fn two_presses_run_one_after_the_other() {
        let (report, seen) = collect();
        let runner = ActionRunner::spawn(
            Box::new(UnsupportedPlatform),
            Box::new(NoPad),
            Box::new(HomeAssistantNotReady),
            Arc::new(crate::ha::http::NoHttp),
            report,
        )
        .unwrap();
        for label in ["Button 1 / single", "Button 2 / single"] {
            runner.submit(Job {
                label: label.into(),
                hud_title: None,
                mode: None,
                actions: vec![Action::new("delay").with("seconds", 0)],
            });
        }
        let lines: Vec<String> = wait_for(&seen, 2)
            .into_iter()
            .filter_map(|e| match e {
                Event::Console { line, .. } => Some(line),
                _ => None,
            })
            .collect();
        assert_eq!(
            lines,
            [
                "[ACTION] Button 1 / single: Waited 0s.",
                "[ACTION] Button 2 / single: Waited 0s."
            ]
        );
    }
}
