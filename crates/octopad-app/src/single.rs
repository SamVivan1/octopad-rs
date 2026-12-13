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
pub struct Guard(#[allow(dead_code)] imp::Held);

pub const NAME: &str = "OctoPad-SingleInstance";

pub fn acquire(name: &str) -> Role {
    imp::acquire(name)
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::channel;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
    };
    use windows::core::HSTRING;

    use super::{Guard, Role};

    pub struct Held {
        mutex: HANDLE,
        event: HANDLE,
    }

    // SAFETY: kernel handles are process-wide and safe to use from any thread.
    unsafe impl Send for Held {}

    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: both handles were created by us and are closed once.
            unsafe {
                let _ = CloseHandle(self.event);
                let _ = CloseHandle(self.mutex);
            }
        }
    }

    struct WaitHandle(HANDLE);
    // SAFETY: as above; the waiting thread only waits on the handle.
    unsafe impl Send for WaitHandle {}

    pub fn acquire(name: &str) -> Role {
        let mutex_name = HSTRING::from(format!("Local\\{name}-lock"));
        let event_name = HSTRING::from(format!("Local\\{name}-show"));
        // SAFETY: plain Win32 calls with valid, NUL-terminated names; the last
        // error is read straight after the call that set it.
        unsafe {
            let Ok(mutex) = CreateMutexW(None, false, &mutex_name) else {
                // Cannot tell: run rather than refuse to start.
                return solo();
            };
            let already = GetLastError() == ERROR_ALREADY_EXISTS;
            let Ok(event) = CreateEventW(None, false, false, &event_name) else {
                let _ = CloseHandle(mutex);
                return solo();
            };
            if already {
                let _ = SetEvent(event);
                let _ = CloseHandle(event);
                let _ = CloseHandle(mutex);
                return Role::Second;
            }
            let (sender, wake) = channel();
            let waiting = WaitHandle(event);
            std::thread::spawn(move || {
                let waiting = waiting;
                // Ends with the process; the handle outlives it by design.
                while WaitForSingleObject(waiting.0, INFINITE) == WAIT_OBJECT_0 {
                    if sender.send(()).is_err() {
                        break;
                    }
                }
            });
            Role::First {
                guard: Guard(Held { mutex, event }),
                wake,
            }
        }
    }

    fn solo() -> Role {
        let (_sender, wake) = channel();
        Role::First {
            guard: Guard(Held {
                mutex: HANDLE::default(),
                event: HANDLE::default(),
            }),
            wake,
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::sync::mpsc::channel;

    use super::{Guard, Role};

    pub struct Held;

    /// Single instance on Linux arrives with M6; every launch is "first".
    pub fn acquire(_name: &str) -> Role {
        let (_sender, wake) = channel();
        Role::First {
            guard: Guard(Held),
            wake,
        }
    }
}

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
