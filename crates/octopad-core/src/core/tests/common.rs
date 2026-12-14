//! Helpers shared by the core tests.

use crate::config::{Action, Config, TriggerSlot};
use crate::core::*;
use crate::protocol::Hello;
use crate::transport::serial::{ESPRESSIF_VID, PortInfo};
use crate::transport::{Link, TransportError};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("octopad-core-{tag}-{stamp}"))
}

pub(super) fn start(tag: &str) -> (Core, PathBuf) {
    let dir = dir(tag);
    let core = Core::start(CoreOptions::at(dir.clone()));
    (core, dir)
}

/// The initial state is built synchronously in `Core::start`.
pub(super) fn settle(core: &Core) -> Arc<Snapshot> {
    core.snapshot()
}

/// Poll the shared snapshot until the worker has applied the commands
/// sent before this call. Polling (rather than a subscription) keeps the
/// test free of subscribe/publish races.
pub(super) fn wait_for(core: &Core, mut predicate: impl FnMut(&Snapshot) -> bool) -> Arc<Snapshot> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let snapshot = core.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the expected state"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

pub(super) fn state() -> AppState {
    AppState::new(CorePaths::at(dir("line")), Config::default(), "test".into())
}

pub(super) fn presses(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::ButtonPressed { .. }))
        .count()
}

pub(super) fn jobs_channel(state: &mut AppState) -> Receiver<Job> {
    let (tx, rx) = unbounded();
    state.jobs = Some(tx);
    rx
}

pub(super) fn bind(
    state: &mut AppState,
    mode: usize,
    button: usize,
    trigger: Trigger,
    actions: Vec<Action>,
) {
    let target = state.saved_config.button_mut(mode, button).expect("button");
    *target.slot_mut(trigger) = TriggerSlot::from_actions(actions);
}

pub(super) type Wire = Arc<Mutex<Vec<String>>>;

pub(super) struct RecordingSource(pub(super) Wire);

pub(super) struct RecordingLink(pub(super) Wire);

impl crate::transport::manager::PortSource for RecordingSource {
    fn list(&mut self) -> Vec<PortInfo> {
        vec![PortInfo {
            name: "COM9".into(),
            vid: Some(ESPRESSIF_VID),
            serial: None,
        }]
    }
    fn probe(&mut self, _: &PortInfo) -> Option<Hello> {
        Some(Hello {
            name: "Pad".into(),
            version: "2.9.0".into(),
        })
    }
    fn open(&mut self, _: &PortInfo) -> Result<Box<dyn Link>, TransportError> {
        Ok(Box::new(RecordingLink(self.0.clone())))
    }
}

impl Link for RecordingLink {
    fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        self.0.lock().unwrap().push(line.to_string());
        Ok(())
    }
    fn next_line(&mut self, _: Duration) -> Result<Option<String>, TransportError> {
        Ok(None)
    }
    fn is_open(&self) -> bool {
        true
    }
}

/// A state with a (fake) pad on USB; returns what reaches the wire.
pub(super) fn connected_state() -> (AppState, Wire) {
    let wire: Wire = Arc::default();
    let mut state = state();
    state.serial_io = Some(SerialManager::new(
        Box::new(RecordingSource(wire.clone())),
        std::env::temp_dir().join(format!("octopad-wire-{:?}", std::thread::current().id())),
    ));
    state.poll_serial(Instant::now());
    assert!(state.serial.connected);
    wire.lock().unwrap().clear();
    (state, wire)
}

pub(super) fn failed(events: &[Event]) -> Option<&str> {
    events.iter().find_map(|e| match e {
        Event::Failed { message } => Some(message.as_str()),
        _ => None,
    })
}

/// Run the paced sender until it has nothing left due; returns the final time.
pub(super) fn pump(state: &mut AppState, mut now: Instant, steps: usize) -> Instant {
    for _ in 0..steps {
        state.poll_serial(now);
        now += Duration::from_millis(10);
    }
    now
}
