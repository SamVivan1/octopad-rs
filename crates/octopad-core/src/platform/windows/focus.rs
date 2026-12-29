//! Focus-or-launch helpers on Windows.
//!
//! Resolves `.lnk` targets (including Squirrel `--processStart <app.exe>`
//! wrappers used by Discord/Slack) and prefers matching open windows on the
//! monitor where the mouse cursor currently resides. Restores minimized
//! windows before bringing them to the foreground.

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{
    HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
    STGM_READ,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR};

fn exe_stem(path_or_name: &str) -> Option<String> {
    let trimmed = path_or_name.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let name = Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(trimmed);
    let stem = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .or_else(|| name.strip_suffix(".lnk"))
        .or_else(|| name.strip_suffix(".LNK"))
        .unwrap_or(name)
        .trim();
    (!stem.is_empty()).then(|| stem.to_ascii_lowercase())
}

fn squirrel_process_start(args: &str) -> Option<String> {
    let mut parts = args.split_whitespace();
    while let Some(tok) = parts.next() {
        if tok.eq_ignore_ascii_case("--processStart")
            && let Some(exe) = parts.next()
        {
            return exe_stem(exe);
        }
    }
    None
}

/// Resolve a `.lnk` shortcut's target executable stem and optional Squirrel
/// `--processStart` app executable stem.
fn resolve_shortcut_stems(path: &Path) -> Vec<String> {
    let mut stems = Vec::new();
    // SAFETY: standard COM IShellLinkW / IPersistFile read-only resolution.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
        else {
            return stems;
        };
        let Ok(persist) = link.cast::<IPersistFile>() else {
            return stems;
        };
        let wide = HSTRING::from(path.as_os_str());
        if persist.Load(&wide, STGM_READ).is_err() {
            return stems;
        }
        let mut args_buf = [0u16; 1024];
        if link.GetArguments(&mut args_buf).is_ok() {
            let len = args_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(args_buf.len());
            let args = String::from_utf16_lossy(&args_buf[..len]);
            if let Some(squirrel) = squirrel_process_start(&args) {
                stems.push(squirrel);
            }
        }
        let mut target_buf = [0u16; 520];
        if link
            .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
            .is_ok()
        {
            let len = target_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(target_buf.len());
            let target = String::from_utf16_lossy(&target_buf[..len]);
            if let Some(stem) = exe_stem(&target)
                && !stem.eq_ignore_ascii_case("update")
                && !stems.contains(&stem)
            {
                stems.push(stem);
            }
        }
    }
    stems
}

fn process_exe_stem(pid: u32) -> Option<String> {
    // SAFETY: opens process with limited query rights and closes handle before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        exe_stem(&path)
    }
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: queries title length and reads UTF-16 characters into owned buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

struct EnumState {
    self_pid: u32,
    stems: Vec<String>,
    title_hint: Option<String>,
    cursor_monitor: Option<HMONITOR>,
    matches: Vec<(bool, HWND, String)>,
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to `EnumState` on the stack for the duration of `EnumWindows`.
    unsafe {
        let state = &mut *(lparam.0 as *mut EnumState);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == state.self_pid {
            return BOOL(1);
        }
        let title = window_title(hwnd);
        if title.trim().is_empty() {
            return BOOL(1);
        }
        let proc_match = process_exe_stem(pid).is_some_and(|stem| state.stems.contains(&stem));
        let title_match = !proc_match
            && state
                .title_hint
                .as_deref()
                .is_some_and(|hint| title.to_ascii_lowercase().contains(hint));
        if proc_match || title_match {
            let on_cursor_monitor = state.cursor_monitor.is_some_and(|cursor_mon| {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) == cursor_mon
            });
            state.matches.push((on_cursor_monitor, hwnd, title));
        }
    }
    BOOL(1)
}

fn bring_to_front(hwnd: HWND) {
    // SAFETY: standard Win32 restore + foreground activation with temporary thread input attach.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_thread = if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_thread = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != cur_thread
            && AttachThreadInput(fg_thread, cur_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(fg_thread, cur_thread, false);
        }
    }
}

/// Find an already-open window matching `target` / `app_name`, preferring one
/// on the monitor containing the mouse cursor, restore if minimized, and bring
/// it to the foreground. Returns the friendly name if a window was focused.
pub fn focus_existing_window(target: &str, app_name: &str) -> Option<String> {
    let path = Path::new(target);
    let mut stems = Vec::new();
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        && path.exists()
    {
        stems.extend(resolve_shortcut_stems(path));
    }
    if let Some(stem) = exe_stem(target)
        && !stems.contains(&stem)
    {
        stems.push(stem);
    }
    let title_hint = {
        let trimmed = app_name.trim().to_ascii_lowercase();
        (trimmed.len() >= 3).then_some(trimmed)
    };
    if stems.is_empty() && title_hint.is_none() {
        return None;
    }

    // SAFETY: queries cursor position and nearest monitor handle.
    let cursor_monitor = unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt)
            .ok()
            .map(|()| MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST))
    };

    let mut state = EnumState {
        self_pid: unsafe { GetCurrentProcessId() },
        stems,
        title_hint,
        cursor_monitor,
        matches: Vec::new(),
    };

    // SAFETY: `state` outlives the synchronous `EnumWindows` callback.
    unsafe {
        let _ = EnumWindows(
            Some(collect_window),
            LPARAM(&mut state as *mut EnumState as isize),
        );
    }

    // `EnumWindows` visits in Z-order (topmost first). Prefer a match on the
    // cursor's monitor, otherwise fall back to the topmost match overall.
    let (_, hwnd, title) = state
        .matches
        .iter()
        .find(|(on_cursor, _, _)| *on_cursor)
        .or_else(|| state.matches.first())?
        .clone();

    bring_to_front(hwnd);
    if !app_name.trim().is_empty() {
        Some(app_name.trim().to_string())
    } else {
        Some(title)
    }
}
