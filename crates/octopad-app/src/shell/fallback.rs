//! Hiding the window where the system cannot do it: Wayland has no request to
//! hide a window, and a minimised one stays in the dock. The caller closes the
//! window instead and opens a new one later (ADR 0007).

/// `false`: this window cannot be hidden, close it instead.
pub fn hide(_window: &gpui_kit::Window) -> bool {
    false
}

/// Nothing to undo: a hidden window does not exist here.
pub fn show(_window: &gpui_kit::Window) {}
