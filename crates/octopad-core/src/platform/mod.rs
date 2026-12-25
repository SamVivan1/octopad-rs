//! Operating-system implementations of [`crate::actions::SystemActions`].

pub mod keys;
pub mod monitor;

pub mod fallback;
pub mod linux;

#[cfg(windows)]
pub mod windows;

use crate::actions::{AudioOutput, MonitorInfo, SystemActions};
use crate::snapshot::AppEntry;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

/// The folder shared with the Python apps: `%APPDATA%\OctoPad` on Windows,
/// `~/.config/octopad` elsewhere (the Python Linux app hard-codes that path in
/// `linux-app/config.py`; `XDG_CONFIG_HOME` is deliberately not consulted).
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        windows_data_dir(std::env::var_os("APPDATA"), std::env::var_os("HOME"))
    }
    #[cfg(not(windows))]
    {
        unix_data_dir(std::env::var_os("HOME"))
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_data_dir(appdata: Option<OsString>, home: Option<OsString>) -> PathBuf {
    appdata
        .filter(|value| !value.is_empty())
        .or(home)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OctoPad")
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_data_dir(home: Option<OsString>) -> PathBuf {
    home.filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("octopad")
}

/// Everything the engine needs from the operating system, built in one place so
/// the core never names a platform.
pub struct PlatformBundle {
    /// Runs the system actions (keys, audio, lock, launch, ...).
    pub system: Box<dyn SystemActions>,
    /// Lists the audio output devices; called on the worker thread.
    pub outputs: Box<dyn Fn() -> Vec<AudioOutput> + Send>,
    /// Lists the installed applications; called on the worker thread.
    pub apps: Box<dyn Fn() -> Vec<AppEntry> + Send>,
    /// Lists DDC/CI-capable monitors; called on a background thread.
    pub monitors: Arc<dyn Fn() -> Vec<MonitorInfo> + Send + Sync>,
}

/// The implementation for the platform this binary was built for.
pub fn create() -> PlatformBundle {
    #[cfg(windows)]
    {
        PlatformBundle {
            system: Box::new(windows::WindowsSystem::new()),
            outputs: Box::new(|| windows::WindowsSystem::new().outputs()),
            apps: Box::new(|| crate::apps::scan(&crate::apps::start_menu_dirs())),
            monitors: Arc::new(windows::list_monitors),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let bus_cache = linux::monitor::BusCache::default();
        let system_cache = bus_cache.clone();
        PlatformBundle {
            system: Box::new(linux::LinuxSystem::with_bus_cache(
                linux::proc::SystemRunner,
                linux::apps::search_dirs(),
                system_cache,
            )),
            outputs: Box::new(|| linux::LinuxSystem::new().outputs()),
            apps: Box::new(|| linux::apps::scan(&linux::apps::search_dirs())),
            monitors: Arc::new(move || {
                linux::monitor::list_monitors(&linux::proc::SystemRunner, &bus_cache)
            }),
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        PlatformBundle {
            system: Box::new(fallback::UnsupportedPlatform),
            outputs: Box::new(Vec::new),
            apps: Box::new(Vec::new),
            monitors: Arc::new(Vec::new),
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
    fn data_dir_matches_the_python_apps() {
        assert_eq!(
            windows_data_dir(Some("C:\\Users\\a\\AppData\\Roaming".into()), None),
            PathBuf::from("C:\\Users\\a\\AppData\\Roaming").join("OctoPad")
        );
        assert_eq!(
            windows_data_dir(Some("".into()), Some("/home/a".into())),
            PathBuf::from("/home/a").join("OctoPad")
        );
        assert_eq!(
            unix_data_dir(Some("/home/a".into())),
            PathBuf::from("/home/a").join(".config").join("octopad")
        );
        assert_eq!(
            unix_data_dir(None),
            PathBuf::from(".").join(".config").join("octopad")
        );
    }

    #[test]
    fn mute_messages_name_the_new_state() {
        assert_eq!(mute_message(false, "Speaker"), "Speaker muted");
        assert_eq!(mute_message(true, "Speaker"), "Speaker unmuted");
    }
}
