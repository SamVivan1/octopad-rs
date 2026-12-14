//! Fallbacks until the Linux shell lands (M6): every launch is "first" and the
//! window is minimised instead of hidden.

use std::sync::mpsc::channel;

use super::single::{Guard, Role};

pub struct Held;

/// Every launch is "first".
pub fn acquire(_name: &str) -> Role {
    let (_sender, wake) = channel();
    Role::First {
        guard: Guard(Held),
        wake,
    }
}

pub fn set_visible(window: &gpui_kit::Window, visible: bool) {
    if !visible {
        window.minimize_window();
    }
}
