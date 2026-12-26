//! Hiding the window where the system cannot do it: Wayland has no request to
//! hide a window, and a minimised one stays in the dock. The caller closes the
//! window instead and opens a new one later (ADR 0007).

/// `false`: this window cannot be hidden, close it instead.
pub fn hide(_window: &gpui_kit::Window) -> bool {
    false
}

/// Nothing to undo: a hidden window does not exist here.
pub fn show(_window: &gpui_kit::Window) {}

/// Overlay style hints are handled by the compositor on Linux.
pub fn configure_hud_window(_window: &gpui_kit::Window, _click_through: bool) {}

/// Initialize GTK once on Linux, preferring X11/XWayland so tray-icon and
/// override-redirect HUD popups work cleanly on GNOME Wayland while falling
/// back to Wayland when `DISPLAY` is absent.
#[cfg(target_os = "linux")]
pub fn init_gtk() -> bool {
    static INIT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INIT.get_or_init(|| {
        gtk::gdk::set_allowed_backends("x11,wayland");
        gtk::init().is_ok()
    })
}
