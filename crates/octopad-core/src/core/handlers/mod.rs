//! One module per group of [`Command`](crate::command::Command)s; `AppState::apply` routes to them.

pub(in crate::core) mod config;
pub(in crate::core) mod console;
pub(in crate::core) mod device;
pub(in crate::core) mod home_assistant;
pub(in crate::core) mod presets;
pub(in crate::core) mod system;
pub(in crate::core) mod update;
