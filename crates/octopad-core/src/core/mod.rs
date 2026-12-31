//! The engine: one worker thread owns the state, the UI owns a snapshot.
//!
//! ```no_run
//! use octopad_core::{Command, Core, CoreOptions};
//!
//! let core = Core::start(CoreOptions::default());
//! let updates = core.subscribe();
//! core.send(Command::SelectButton { index: 2 });
//! for update in updates.iter().take(1) {
//!     println!("{update:?}");
//! }
//! ```

mod device_io;
mod handlers;
mod state;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};

use crate::actions::SystemActions;
use crate::actions::runner::{ActionRunner, Job};
use crate::command::Command;
use crate::config::{ModeId, Trigger};
use crate::error::CoreError;
use crate::event::{Direction, Event};
use crate::link::LinkManager;
use crate::protocol::{ButtonEvent, TransportLink};
use crate::snapshot::Snapshot;
use crate::storage::{self, CorePaths};
use crate::transport::ble::BleHandle;
use crate::transport::manager::{SerialManager, SystemPorts};

use state::AppState;

/// One message from the core to a subscribed interface.
#[derive(Clone)]
pub enum Update {
    /// The whole state changed; render this instead of the previous one.
    Snapshot(Arc<Snapshot>),
    /// Something happened once (console line, toast, failure).
    Event(Event),
}

impl std::fmt::Debug for Update {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Snapshot(snapshot) => write!(f, "Update::Snapshot(v{})", snapshot.version),
            Self::Event(event) => write!(f, "Update::Event({event:?})"),
        }
    }
}

/// How often the worker looks at the transports when no command arrives.
const TICK: Duration = Duration::from_millis(20);

type Subscribers = Arc<Mutex<Vec<Sender<Update>>>>;

#[derive(Clone, Debug)]
pub struct CoreOptions {
    pub paths: Option<CorePaths>,
    pub app_version: Option<String>,
    /// Talk to real serial ports. Tests turn this off.
    pub hardware: bool,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            paths: None,
            app_version: None,
            hardware: true,
        }
    }
}

impl CoreOptions {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            paths: Some(CorePaths::at(dir)),
            app_version: None,
            hardware: false,
        }
    }
}

pub struct Core {
    command_tx: Sender<Command>,
    snapshot: Arc<Mutex<Arc<Snapshot>>>,
    subscribers: Subscribers,
    links: Arc<LinkManager>,
    worker: Option<JoinHandle<()>>,
}

impl Core {
    pub fn start(options: CoreOptions) -> Self {
        let paths = options.paths.unwrap_or_else(CorePaths::shared);
        let app_version = options
            .app_version
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());

        let loaded = storage::load_config(&paths);
        let initial_events: Vec<Event> = loaded
            .problems
            .iter()
            .map(|problem| Event::failed(problem.clone()))
            .collect();

        let mut state = AppState::new(paths, loaded.config, app_version);
        if options.hardware {
            state.serial_io = Some(SerialManager::new(
                Box::new(SystemPorts::default()),
                state.paths.pad_id_file(),
            ));
            state.refresh_ble_initial();
            match BleHandle::spawn(
                state.ble_initial.clone(),
                state.paths.pad_id_file(),
                state.paths.pad_ble_addr_file(),
            ) {
                Ok(handle) => {
                    *state
                        .update_rt
                        .ble_slot()
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                        Some(handle.ota_sender());
                    state.ble_io = Some(handle);
                }
                Err(error) => state.ble.detail = Some(format!("bluetooth unavailable: {error}")),
            }
        }
        let links = state.links.clone();
        let initial = Arc::new(state.snapshot());
        let snapshot = Arc::new(Mutex::new(initial.clone()));
        let subscribers: Subscribers = Arc::new(Mutex::new(Vec::new()));
        let (command_tx, command_rx) = unbounded();
        if options.hardware {
            let platform = crate::platform::create();
            state.ha_rt.enable_network();
            state.ha_rt.start();
            state.update_rt.set_commands(command_tx.clone());
            state.update_rt.enable_network();
            state.update_rt.start();
            state.jobs = start_action_runner(platform.system, &state, &command_tx, &subscribers);
            state.outputs_source = platform.outputs;
            state.audio_outputs = (state.outputs_source)();
            state.apps_source = platform.apps;
            state.apps = (state.apps_source)();
            state.monitors_source = platform.monitors;
            state.start_monitor_refresh();
        }

        let worker_snapshot = snapshot.clone();
        let worker_subscribers = subscribers.clone();
        let worker = std::thread::Builder::new()
            .name("octopad-core".into())
            .spawn(move || {
                // The initial snapshot is available through `Core::snapshot`;
                // subscribers only need what happens next.
                for event in initial_events {
                    broadcast(&worker_subscribers, Update::Event(event));
                }
                loop {
                    let command = match command_rx.recv_timeout(TICK) {
                        Ok(command) => command,
                        Err(RecvTimeoutError::Timeout) => {
                            let now = Instant::now();
                            let mut events = state.poll_serial(now);
                            let (ha_events, ha_changed) = state.poll_ha(now);
                            events.extend(ha_events);
                            let (update_events, update_changed) = state.poll_updates(now);
                            events.extend(update_events);
                            let monitors_changed = state.poll_monitors();
                            if !events.is_empty()
                                || ha_changed
                                || update_changed
                                || monitors_changed
                            {
                                for event in events.drain(..) {
                                    broadcast(&worker_subscribers, Update::Event(event));
                                }
                                for event in state.flush_jobs() {
                                    broadcast(&worker_subscribers, Update::Event(event));
                                }
                                publish(&state, &worker_snapshot, &worker_subscribers);
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let quit = matches!(command, Command::Quit);
                    let events = state.apply(command);
                    for event in events {
                        let is_quit = matches!(event, Event::Quit);
                        broadcast(&worker_subscribers, Update::Event(event));
                        if is_quit {
                            publish(&state, &worker_snapshot, &worker_subscribers);
                            return;
                        }
                    }
                    for event in state.flush_jobs() {
                        broadcast(&worker_subscribers, Update::Event(event));
                    }
                    publish(&state, &worker_snapshot, &worker_subscribers);
                    if quit {
                        return;
                    }
                }
            })
            .expect("the core worker thread must start");

        Self {
            command_tx,
            snapshot,
            subscribers,
            links,
            worker: Some(worker),
        }
    }

    /// Send a command; false only when the worker is gone.
    pub fn send(&self, command: Command) -> bool {
        self.command_tx.send(command).is_ok()
    }

    /// The current state. Cheap: the snapshot is shared, never copied.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// A receiver for every future snapshot and event.
    pub fn subscribe(&self) -> Receiver<Update> {
        let (tx, rx) = unbounded();
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(tx);
        rx
    }

    /// The link arbitration shared with the transports.
    pub fn links(&self) -> Arc<LinkManager> {
        self.links.clone()
    }

    /// True when this press may run (right link, not a duplicate).
    pub fn allows(&self, link: TransportLink, event: &ButtonEvent) -> bool {
        self.links.allows(link, event)
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.command_tx.send(Command::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The thread that runs a press's actions; its answers go to the subscribers.
fn start_action_runner(
    system: Box<dyn SystemActions>,
    state: &AppState,
    commands: &Sender<Command>,
    subscribers: &Subscribers,
) -> Option<Sender<Job>> {
    use crate::actions::pad::ChannelPad;

    let report_to = subscribers.clone();
    let live_ha = state.ha_rt.live();
    let http = live_ha.http.clone();
    let runner = ActionRunner::spawn(
        system,
        Box::new(ChannelPad::new(
            commands.clone(),
            state.pad_connected.clone(),
        )),
        Box::new(live_ha),
        http,
        Arc::new(move |event| broadcast(&report_to, Update::Event(event))),
    )
    .ok()?;
    runner.sender()
}

fn broadcast(subscribers: &Subscribers, update: Update) {
    let mut list = subscribers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|sender| sender.send(update.clone()).is_ok());
}

fn publish(state: &AppState, shared: &Arc<Mutex<Arc<Snapshot>>>, subscribers: &Subscribers) {
    let mut guard = shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.refresh_flags();
    let next = state.snapshot();
    let mut compared = next.clone();
    compared.version = guard.version;
    if compared == **guard {
        return;
    }
    let next = Arc::new(Snapshot {
        version: guard.version + 1,
        ..next
    });
    *guard = next.clone();
    drop(guard);
    broadcast(subscribers, Update::Snapshot(next));
}

pub fn as_error(result: Result<(), CoreError>) -> Vec<Event> {
    match result {
        Ok(()) => Vec::new(),
        Err(error) => vec![Event::failed(error.to_string())],
    }
}

pub fn info_console(line: impl Into<String>) -> Event {
    Event::console(Direction::Info, line)
}

impl Default for Core {
    fn default() -> Self {
        Self::start(CoreOptions::default())
    }
}

/// Mode id helpers used by the action dispatcher.
pub fn mode_id(index: u8) -> ModeId {
    if index == 0 {
        ModeId::Desktop
    } else {
        ModeId::Ha
    }
}

pub fn trigger_label(trigger: Trigger) -> &'static str {
    trigger.label()
}
