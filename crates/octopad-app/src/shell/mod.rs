//! The seam between the window and the operating system: single instance and
//! showing or hiding the window. `app.rs` and `pages.rs` only use this module.

#[cfg(not(windows))]
mod fallback;
pub mod single;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use fallback::init_gtk;
#[cfg(not(windows))]
pub use fallback::{configure_hud_window, hide, show};
#[cfg(windows)]
pub use windows::{configure_hud_window, hide, show};
