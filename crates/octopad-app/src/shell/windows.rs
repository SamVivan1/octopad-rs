//! Win32 implementations of the shell seam: single instance, window visibility,
//! and topmost non-activating HUD overlay styles.

use std::sync::mpsc::channel;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_EVENT, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForMultipleObjects,
};
use windows::core::HSTRING;

use super::single::{Guard, Role, WakeKind};

pub struct Held {
    mutex: HANDLE,
    show_event: HANDLE,
    cheat_event: HANDLE,
}

// SAFETY: kernel handles are process-wide and safe to use from any thread.
unsafe impl Send for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: all handles were created by us and are closed once.
        unsafe {
            let _ = CloseHandle(self.cheat_event);
            let _ = CloseHandle(self.show_event);
            let _ = CloseHandle(self.mutex);
        }
    }
}

struct WaitHandles([HANDLE; 2]);
// SAFETY: as above; the waiting thread only waits on the handles.
unsafe impl Send for WaitHandles {}

pub fn acquire(name: &str, request: WakeKind) -> Role {
    let mutex_name = HSTRING::from(format!("Local\\{name}-lock"));
    let show_name = HSTRING::from(format!("Local\\{name}-show"));
    let cheat_name = HSTRING::from(format!("Local\\{name}-cheatsheet"));
    // SAFETY: plain Win32 calls with valid, NUL-terminated names; the last
    // error is read straight after the call that set it.
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, &mutex_name) else {
            // Cannot tell: run rather than refuse to start.
            return solo();
        };
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        let Ok(show_event) = CreateEventW(None, false, false, &show_name) else {
            let _ = CloseHandle(mutex);
            return solo();
        };
        let Ok(cheat_event) = CreateEventW(None, false, false, &cheat_name) else {
            let _ = CloseHandle(show_event);
            let _ = CloseHandle(mutex);
            return solo();
        };
        if already {
            let target = match request {
                WakeKind::Show => show_event,
                WakeKind::ToggleCheatSheet => cheat_event,
            };
            let _ = SetEvent(target);
            let _ = CloseHandle(cheat_event);
            let _ = CloseHandle(show_event);
            let _ = CloseHandle(mutex);
            return Role::Second;
        }
        let (sender, wake) = channel();
        let waiting = WaitHandles([show_event, cheat_event]);
        std::thread::spawn(move || {
            let waiting = waiting;
            // Ends with the process; the handles outlive it by design.
            loop {
                let signalled = WaitForMultipleObjects(&waiting.0, false, INFINITE);
                let kind = if signalled == WAIT_OBJECT_0 {
                    WakeKind::Show
                } else if signalled == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                    WakeKind::ToggleCheatSheet
                } else {
                    break;
                };
                if sender.send(kind).is_err() {
                    break;
                }
            }
        });
        Role::First {
            guard: Guard(Held {
                mutex,
                show_event,
                cheat_event,
            }),
            wake,
        }
    }
}

fn solo() -> Role {
    let (_sender, wake) = channel();
    Role::First {
        guard: Guard(Held {
            mutex: HANDLE::default(),
            show_event: HANDLE::default(),
            cheat_event: HANDLE::default(),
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

/// Mark a HUD overlay window as topmost, non-activating, hidden from the
/// taskbar/Alt-Tab switcher, and optionally click-through.
pub fn configure_hud_window(window: &gpui_kit::Window, click_through: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        // SAFETY: `hwnd` belongs to this process's own live overlay window.
        unsafe {
            let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            ex |= (WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
            if click_through {
                ex |= WS_EX_TRANSPARENT.0 as isize;
            }
            ex &= !(WS_EX_APPWINDOW.0 as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
    }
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
