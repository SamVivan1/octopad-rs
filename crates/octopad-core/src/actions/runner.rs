//! Runs a press's action list off the worker thread, so a 600 s `delay` or a
//! slow webhook never freezes the transports. One thread, one job at a time:
//! two quick presses queue instead of typing over each other.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::{Executor, HomeAssistant, PadControl, SystemActions};
use crate::config::Action;
use crate::event::{Direction, Event};

/// What one press runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// "Button 3 / hold", used in the console line of every step.
    pub label: String,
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
        report: Report,
    ) -> std::io::Result<Self> {
        let (jobs, queue) = unbounded();
        let thread = std::thread::Builder::new()
            .name("octopad-actions".into())
            .spawn(move || run(queue, system, pad, home_assistant, report))?;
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
    report: Report,
) {
    let sleep = |duration: Duration| std::thread::sleep(duration);
    for job in queue {
        let mut executor = Executor {
            system: system.as_mut(),
            pad: pad.as_mut(),
            home_assistant: home_assistant.as_mut(),
            sleep: &sleep,
        };
        let label = job.label.clone();
        executor.run_sequence(&job.actions, &mut |step| {
            report(Event::console(
                Direction::Info,
                format!("[ACTION] {label}: {}", step.result.message),
            ));
            if !step.result.ok {
                report(Event::failed(format!(
                    "{label}: {} failed: {}",
                    step.kind, step.result.message
                )));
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
            report,
        )
        .unwrap();
        assert!(runner.submit(Job {
            label: "Button 2 / hold".into(),
            actions: vec![
                Action::new("delay").with("seconds", 0),
                Action::new("host_switch").with("host", 1),
                Action::new("delay"),
            ],
        }));
        let events = wait_for(&seen, 3);
        assert_eq!(
            events,
            [
                Event::console(Direction::Info, "[ACTION] Button 2 / hold: Waited 0s."),
                Event::console(
                    Direction::Info,
                    "[ACTION] Button 2 / hold: Pad is not connected"
                ),
                Event::failed("Button 2 / hold: host_switch failed: Pad is not connected"),
            ]
        );
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            seen.lock().unwrap().len(),
            3,
            "nothing ran after the failure"
        );
    }

    #[test]
    fn two_presses_run_one_after_the_other() {
        let (report, seen) = collect();
        let runner = ActionRunner::spawn(
            Box::new(UnsupportedPlatform),
            Box::new(NoPad),
            Box::new(HomeAssistantNotReady),
            report,
        )
        .unwrap();
        for label in ["Button 1 / single", "Button 2 / single"] {
            runner.submit(Job {
                label: label.into(),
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
