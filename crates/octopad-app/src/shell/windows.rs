//! Win32 implementations of the shell seam: single instance and window visibility.

use std::sync::mpsc::channel;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows::core::HSTRING;

use super::single::{Guard, Role};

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

/// Hide the window to the tray; it stays alive and keeps its state.
pub fn hide(window: &gpui_kit::Window) -> bool {
    set_visible(window, false);
    true
}

/// Bring a hidden window back.
pub fn show(window: &gpui_kit::Window) {
    set_visible(window, true);
}

fn set_visible(window: &gpui_kit::Window, visible: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_RESTORE, ShowWindow};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        // SAFETY: `hwnd` belongs to this process's own live window; ShowWindow
        // only changes its visibility.
        unsafe {
            let _ = ShowWindow(hwnd, if visible { SW_RESTORE } else { SW_HIDE });
        }
    }
}
