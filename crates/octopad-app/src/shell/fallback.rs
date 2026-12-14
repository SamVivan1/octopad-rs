//! Showing and hiding the window where no native shell code exists: hiding
//! minimises it, since there is no portable "hide to the tray" in GPUI.

pub fn set_visible(window: &gpui_kit::Window, visible: bool) {
    if !visible {
        window.minimize_window();
    }
}
