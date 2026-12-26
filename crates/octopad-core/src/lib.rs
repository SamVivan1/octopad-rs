//! OctoPad core: device protocol, configuration and action engine.
//!
//! The crate knows nothing about windows, widgets or event loops. A user
//! interface owns a [`Core`], sends [`Command`]s and renders [`Snapshot`]s:
//!
//! ```no_run
//! use octopad_core::{Command, Core, CoreOptions, Update};
//!
//! let core = Core::start(CoreOptions::default());
//! let updates = core.subscribe();
//! core.send(Command::SelectButton { index: 1 });
//!
//! for update in updates.iter() {
//!     match update {
//!         Update::Snapshot(state) => println!("button {:#?}", state.active_button),
//!         Update::Event(event) => println!("{event:?}"),
//!     }
//! }
//! ```
//!
//! Because [`Command`], [`Snapshot`] and [`Event`] are plain `serde` types, the
//! same core can later drive a different toolkit or another language over FFI
//! without changing any of the logic.

pub mod actions;
pub mod apps;
pub mod command;
pub mod config;
pub mod core;
pub mod error;
pub mod event;
pub mod firmware;
pub mod ha;
pub mod link;
pub mod platform;
pub mod protocol;
pub mod semver;
pub mod snapshot;
pub mod storage;
pub mod transport;
pub mod update;

pub use actions::{MonitorInfo, MonitorInputOption};
pub use command::{Command, FirmwareTransport, TimingField};
pub use config::{Action, Button, Config, InputLinkPolicy, Mode, ModeId, Trigger, TriggerSlot};
pub use core::{Core, CoreOptions, Update};
pub use error::{CoreError, Problem};
pub use event::{Direction, Event, HudKind, Level};
pub use link::{LinkManager, LinkStatus};
pub use protocol::{ButtonEvent, Hello, TransportLink};
pub use snapshot::{
    HudPosition, HudSettings, MonitorAutoSwitch, MonitorAutoTrigger, PadPress, Snapshot, ThemePref,
};
pub use storage::CorePaths;

/// The core API version, for an interface that needs to negotiate.
pub const API_VERSION: u32 = 1;
