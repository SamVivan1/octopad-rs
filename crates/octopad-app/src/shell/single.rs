//! One running OctoPad per user session.
//!
//! The first launch owns a named mutex and waits on a named event; a second
//! launch sets that event and exits, and the first brings its window back.
//! (An event instead of a window message: the hidden-to-tray window has no
//! title or class worth searching for, and the effect is the same.)

use std::sync::mpsc::Receiver;

/// What this process is.
pub enum Role {
    /// Keep `guard` alive for the whole run; poll `wake` for "show yourself".
    First { guard: Guard, wake: Receiver<()> },
    /// Another instance exists and has been told to show its window.
    Second,
}

/// Holds the single-instance lock until dropped.
pub struct Guard(#[allow(dead_code)] pub(super) imp::Held);

pub const NAME: &str = "OctoPad-SingleInstance";

pub fn acquire(name: &str) -> Role {
    imp::acquire(name)
}

#[cfg(not(windows))]
use super::fallback as imp;
#[cfg(windows)]
use super::windows as imp;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_second_launch_wakes_the_first_and_is_told_to_exit() {
        let name = format!("OctoPad-test-{}", std::process::id());
        let Role::First { guard, wake } = acquire(&name) else {
            panic!("the first launch must be first");
        };
        assert!(wake.try_recv().is_err(), "no wake before a second launch");
        assert!(matches!(acquire(&name), Role::Second));
        wake.recv_timeout(Duration::from_secs(2))
            .expect("first instance is woken");
        drop(guard);
    }
}
