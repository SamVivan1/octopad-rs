//! The platform for builds without a native implementation: every call fails by
//! saying so (invariant 5: never a silent no-op).

use crate::actions::{ActionResult, AudioOutput, MonitorInfo, SystemActions};

/// The platform until a real one is wired: every call fails by saying so.
pub struct UnsupportedPlatform;

impl UnsupportedPlatform {
    fn no(&self, what: &str) -> ActionResult {
        ActionResult::fail(format!("{what} is not available in this build yet"))
    }
}

impl SystemActions for UnsupportedPlatform {
    fn shortcut(&mut self, _: &[String], _: &str) -> ActionResult {
        self.no("Keyboard shortcuts")
    }
    fn text(&mut self, _: &str) -> ActionResult {
        self.no("Typing text")
    }
    fn media(&mut self, _: &str) -> ActionResult {
        self.no("Media keys")
    }
    fn volume(&mut self, _: f32) -> ActionResult {
        self.no("Volume control")
    }
    fn toggle_mute(&mut self) -> ActionResult {
        self.no("Mute")
    }
    fn toggle_mic(&mut self) -> ActionResult {
        self.no("Microphone mute")
    }
    fn lock_screen(&mut self) -> ActionResult {
        self.no("Locking the screen")
    }
    fn open_terminal(&mut self) -> ActionResult {
        self.no("Opening a terminal")
    }
    fn screenshot(&mut self) -> ActionResult {
        self.no("Screenshots")
    }
    fn launch(&mut self, _: &str, _: &str, _: bool) -> ActionResult {
        self.no("Launching applications")
    }
    fn open_url(&mut self, _: &str) -> ActionResult {
        self.no("Opening URLs")
    }
    fn paste_text(&mut self, _: &str, _: bool, _: bool, _: bool) -> ActionResult {
        self.no("Clipboard paste")
    }
    fn switch_output(&mut self, _: &str) -> ActionResult {
        self.no("Audio output switching")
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
        self.no("Monitor input switching")
    }
    fn adjust_monitor_vcp(
        &mut self,
        _: Option<&str>,
        _: bool,
        _: crate::platform::monitor::MonitorFeature,
        _: &crate::platform::monitor::MonitorVcpMode,
    ) -> ActionResult {
        self.no("Monitor brightness control")
    }
    fn script(&mut self, _: &str) -> ActionResult {
        self.no("Scripts")
    }
}
