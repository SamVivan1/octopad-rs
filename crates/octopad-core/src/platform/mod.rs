//! Operating-system implementations of [`crate::actions::SystemActions`].

pub mod keys;

pub mod fallback;

#[cfg(windows)]
pub mod windows;

use crate::actions::{AudioOutput, SystemActions};
use crate::snapshot::AppEntry;

/// Everything the engine needs from the operating system, built in one place so
/// the core never names a platform.
pub struct PlatformBundle {
    /// Runs the system actions (keys, audio, lock, launch, ...).
    pub system: Box<dyn SystemActions>,
    /// Lists the audio output devices; called on the worker thread.
    pub outputs: Box<dyn Fn() -> Vec<AudioOutput> + Send>,
    /// Lists the installed applications; called on the worker thread.
    pub apps: Box<dyn Fn() -> Vec<AppEntry> + Send>,
}

/// The implementation for the platform this binary was built for.
pub fn create() -> PlatformBundle {
    #[cfg(windows)]
    {
        PlatformBundle {
            system: Box::new(windows::WindowsSystem::new()),
            outputs: Box::new(|| windows::WindowsSystem::new().outputs()),
            apps: Box::new(|| crate::apps::scan(&crate::apps::start_menu_dirs())),
        }
    }
    #[cfg(not(windows))]
    {
        PlatformBundle {
            system: Box::new(fallback::UnsupportedPlatform),
            outputs: Box::new(Vec::new),
            apps: Box::new(Vec::new),
        }
    }
}

/// New speaker volume after `delta`, clamped to 0..=1.
pub fn volume_target(current: f32, delta: f32) -> f32 {
    (current + delta).clamp(0.0, 1.0)
}

pub fn volume_message(level: f32) -> String {
    format!("Volume {}%", (level * 100.0).round() as i32)
}

pub fn mute_message(was_muted: bool, what: &str) -> String {
    format!("{what} {}", if was_muted { "unmuted" } else { "muted" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_clamps_and_reports_whole_percent() {
        assert_eq!(volume_target(0.98, 0.05), 1.0);
        assert_eq!(volume_target(0.02, -0.05), 0.0);
        assert!((volume_target(0.5, 0.05) - 0.55).abs() < 1e-6);
        assert_eq!(volume_message(0.55), "Volume 55%");
        assert_eq!(volume_message(1.0), "Volume 100%");
    }

    #[test]
    fn mute_messages_name_the_new_state() {
        assert_eq!(mute_message(false, "Speaker"), "Speaker muted");
        assert_eq!(mute_message(true, "Speaker"), "Speaker unmuted");
    }
}
