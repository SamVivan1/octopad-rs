//! [`PadControl`] for an action sequence that runs off the worker thread: it
//! asks the worker to write, so the single owner of the links stays the worker.
//! The pad's answer (`HOST:OK:<n>`, `HOST:ERR`) comes back through the normal
//! line handling and is shown in the console and as a toast.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;

use super::PadControl;
use crate::command::Command;

pub struct ChannelPad {
    commands: Sender<Command>,
    /// Kept current by the worker: true while any link to the pad is up.
    connected: Arc<AtomicBool>,
}

impl ChannelPad {
    pub fn new(commands: Sender<Command>, connected: Arc<AtomicBool>) -> Self {
        Self {
            commands,
            connected,
        }
    }

    fn send(&self, command: Command) -> bool {
        self.connected.load(Ordering::Relaxed) && self.commands.send(command).is_ok()
    }
}

impl PadControl for ChannelPad {
    fn send_command(&mut self, line: &str) -> bool {
        self.send(Command::SendCommand { line: line.into() })
    }

    fn switch_host(&mut self, slot: u8) -> bool {
        self.send(Command::SwitchHost { slot })
    }
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::unbounded;

    use super::*;
    use crate::actions::{Executor, HomeAssistantNotReady, UnsupportedPlatform};
    use crate::config::Action;

    fn run(action: Action, connected: bool) -> (bool, String, Vec<Command>) {
        let (tx, rx) = unbounded();
        let mut pad = ChannelPad::new(tx, Arc::new(AtomicBool::new(connected)));
        let result = Executor {
            system: &mut UnsupportedPlatform,
            pad: &mut pad,
            home_assistant: &mut HomeAssistantNotReady,
            http: &crate::ha::http::NoHttp,
            sleep: &|_| {},
        }
        .execute(&action);
        (result.ok, result.message, rx.try_iter().collect())
    }

    #[test]
    fn host_switch_asks_the_worker_to_write_the_right_line() {
        let (ok, message, sent) = run(Action::new("host_switch").with("host", 1), true);
        assert!(ok);
        assert_eq!(message, "Switched the pad to Host 2");
        assert_eq!(sent, [Command::SwitchHost { slot: 1 }]);

        let (_, _, sent) = run(Action::new("host_switch").with("host", "next"), true);
        assert_eq!(
            sent,
            [Command::SendCommand {
                line: "HOST:NEXT".into()
            }]
        );
    }

    #[test]
    fn without_a_pad_nothing_is_sent_and_the_step_fails() {
        let (ok, message, sent) = run(Action::new("host_switch").with("host", 0), false);
        assert!(!ok);
        assert_eq!(message, "Pad is not connected");
        assert!(sent.is_empty());
    }

    #[test]
    fn a_closed_worker_counts_as_not_connected() {
        let (tx, rx) = unbounded();
        drop(rx);
        let mut pad = ChannelPad::new(tx, Arc::new(AtomicBool::new(true)));
        assert!(!pad.switch_host(0));
    }
}
