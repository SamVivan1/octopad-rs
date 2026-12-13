//! Windows: `SendInput` for shortcuts, text and media keys. The other actions
//! land in later M2 tasks and fail by saying so until then.

use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY,
};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::keys::{self, KeyEvent};
use super::{mute_message, volume_message, volume_target};
use crate::actions::{ActionResult, AudioOutput, SystemActions, UnsupportedPlatform};

/// Endpoint volume of the default speakers; `None` when Core Audio is unusable.
fn endpoint_volume(flow: EDataFlow) -> Option<IAudioEndpointVolume> {
    // SAFETY: plain COM calls; initialisation is idempotent per thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

fn speaker_volume() -> Option<IAudioEndpointVolume> {
    endpoint_volume(eRender)
}

/// `name` (also tried with `.exe`) in a `PATH` directory.
fn find_on_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', '/']) {
        return None;
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).find_map(|dir| {
        [name.to_string(), format!("{name}.exe")]
            .iter()
            .map(|file| dir.join(file))
            .find(|candidate| candidate.is_file())
    })
}

fn on_path(exe: &str) -> bool {
    find_on_path(exe).is_some()
}

pub struct WindowsSystem {
    rest: UnsupportedPlatform,
}

impl WindowsSystem {
    pub fn new() -> Self {
        Self {
            rest: UnsupportedPlatform,
        }
    }
}

impl Default for WindowsSystem {
    fn default() -> Self {
        Self::new()
    }
}

fn to_input(event: KeyEvent) -> INPUT {
    let (vk, scan, flags) = match event {
        KeyEvent::Vk { vk, up, extended } => {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (vk, 0, flags)
        }
        KeyEvent::Unit { unit, up } => {
            let mut flags = KEYEVENTF_UNICODE;
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            (0, unit, flags)
        }
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Inject the events in one call so other input cannot interleave.
pub fn send(events: &[KeyEvent]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    let inputs: Vec<INPUT> = events.iter().copied().map(to_input).collect();
    // SAFETY: `inputs` is a valid slice of fully initialised INPUT structs and
    // the size passed is that of one INPUT.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) } as usize;
    if sent == inputs.len() {
        Ok(())
    } else {
        Err(format!(
            "Windows accepted {sent} of {} key events (a window running as administrator may be blocking input)",
            inputs.len()
        ))
    }
}

fn result(sent: Result<(), String>, ok_message: String) -> ActionResult {
    match sent {
        Ok(()) => ActionResult::ok(ok_message),
        Err(message) => ActionResult::fail(message),
    }
}

impl SystemActions for WindowsSystem {
    fn shortcut(&mut self, modifiers: &[String], key: &str) -> ActionResult {
        match keys::shortcut_events(modifiers, key) {
            Ok(events) => result(send(&events), "Shortcut sent".into()),
            Err(message) => ActionResult::fail(message),
        }
    }

    fn text(&mut self, text: &str) -> ActionResult {
        result(send(&keys::text_events(text)), "Text typed".into())
    }

    fn media(&mut self, key: &str) -> ActionResult {
        match keys::media_events(key) {
            Some(events) => result(send(&events), format!("Media key {key} sent")),
            None => ActionResult::fail(format!("Unknown media key: {key}")),
        }
    }

    fn volume(&mut self, delta: f32) -> ActionResult {
        let Some(endpoint) = speaker_volume() else {
            return self.media(if delta > 0.0 { "VOL_UP" } else { "VOL_DOWN" });
        };
        // SAFETY: `endpoint` is a live COM interface.
        unsafe {
            let current = match endpoint.GetMasterVolumeLevelScalar() {
                Ok(level) => level,
                Err(err) => return ActionResult::fail(format!("Volume change failed: {err}")),
            };
            let target = volume_target(current, delta);
            match endpoint.SetMasterVolumeLevelScalar(target, std::ptr::null()) {
                Ok(()) => ActionResult::ok(volume_message(target)),
                Err(err) => ActionResult::fail(format!("Volume change failed: {err}")),
            }
        }
    }
    fn toggle_mute(&mut self) -> ActionResult {
        let Some(endpoint) = speaker_volume() else {
            return self.media("MUTE");
        };
        // SAFETY: `endpoint` is a live COM interface.
        unsafe {
            let muted = match endpoint.GetMute() {
                Ok(flag) => flag.as_bool(),
                Err(err) => return ActionResult::fail(format!("Mute toggle failed: {err}")),
            };
            match endpoint.SetMute(!muted, std::ptr::null()) {
                Ok(()) => ActionResult::ok(mute_message(muted, "Speaker")),
                Err(err) => ActionResult::fail(format!("Mute toggle failed: {err}")),
            }
        }
    }
    fn toggle_mic(&mut self) -> ActionResult {
        let Some(endpoint) = endpoint_volume(eCapture) else {
            return ActionResult::fail("Microphone control requires a default input device");
        };
        // SAFETY: `endpoint` is a live COM interface.
        unsafe {
            let muted = match endpoint.GetMute() {
                Ok(flag) => flag.as_bool(),
                Err(err) => return ActionResult::fail(format!("Microphone mute failed: {err}")),
            };
            match endpoint.SetMute(!muted, std::ptr::null()) {
                Ok(()) => ActionResult::ok(mute_message(muted, "Microphone")),
                Err(err) => ActionResult::fail(format!("Microphone mute failed: {err}")),
            }
        }
    }
    fn lock_screen(&mut self) -> ActionResult {
        // SAFETY: no arguments; locks the interactive session.
        match unsafe { LockWorkStation() } {
            Ok(()) => ActionResult::ok("Locked the Windows session"),
            Err(err) => ActionResult::fail(format!("Failed to lock the session: {err}")),
        }
    }
    fn open_terminal(&mut self) -> ActionResult {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        if on_path("wt.exe")
            && Command::new("wt.exe")
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .is_ok()
        {
            return ActionResult::ok("Opened Windows Terminal");
        }
        match Command::new("cmd").args(["/c", "start", "cmd"]).spawn() {
            Ok(_) => ActionResult::ok("Opened Command Prompt"),
            Err(err) => ActionResult::fail(format!("Failed to open a terminal: {err}")),
        }
    }
    fn screenshot(&mut self) -> ActionResult {
        match Command::new("explorer.exe").arg("ms-screenclip:").spawn() {
            Ok(_) => ActionResult::ok("Snipping Tool opened"),
            Err(err) => ActionResult::fail(format!("Failed to open the screenshot tool: {err}")),
        }
    }
    fn launch(&mut self, target: &str) -> ActionResult {
        let path = if Path::new(target).exists() {
            PathBuf::from(target)
        } else if let Some(found) = find_on_path(target) {
            found
        } else {
            return ActionResult::fail(format!("Could not find or launch application: {target}"));
        };
        let name = path
            .file_name()
            .map_or_else(|| target.to_string(), |n| n.to_string_lossy().into_owned());
        // SAFETY: valid NUL-terminated wide strings for the call's duration.
        let code = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(path.as_os_str()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute returns a value > 32 on success.
        if code.0 as isize > 32 {
            ActionResult::ok(format!("Launched {name}"))
        } else {
            ActionResult::fail(format!(
                "Failed to launch {name}: shell error {}",
                code.0 as isize
            ))
        }
    }
    fn switch_output(&mut self, device_id: &str) -> ActionResult {
        self.rest.switch_output(device_id)
    }
    fn outputs(&mut self) -> Vec<AudioOutput> {
        self.rest.outputs()
    }
    fn script(&mut self, script: &str) -> ActionResult {
        self.rest.script(script)
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn a_missing_target_is_refused_by_name() {
        let result = WindowsSystem::new().launch("definitely-not-an-app-xyz");
        assert_eq!(
            result,
            ActionResult::fail("Could not find or launch application: definitely-not-an-app-xyz")
        );
    }

    #[test]
    fn path_lookup_finds_system_tools_with_or_without_extension() {
        assert!(find_on_path("cmd").is_some());
        assert!(find_on_path("cmd.exe").is_some());
        assert!(
            find_on_path("C:\\Windows\\cmd.exe").is_none(),
            "paths are not names"
        );
        assert!(find_on_path("").is_none());
    }

    #[test]
    #[ignore = "opens a real window (Notepad) and closes it again"]
    fn launches_a_real_program() {
        let result = WindowsSystem::new().launch("C:\\Windows\\System32\\notepad.exe");
        assert_eq!(result, ActionResult::ok("Launched notepad.exe"));
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = Command::new("taskkill")
            .args(["/IM", "notepad.exe"])
            .output();
    }
}

#[cfg(test)]
mod audio_hardware {
    use super::*;

    #[test]
    #[ignore = "changes the real speaker volume and mute, then restores them"]
    fn volume_and_mute_round_trip() {
        let endpoint = speaker_volume().expect("default speakers");
        // SAFETY: live COM interface.
        let (level, muted) = unsafe {
            (
                endpoint.GetMasterVolumeLevelScalar().unwrap(),
                endpoint.GetMute().unwrap().as_bool(),
            )
        };
        let mut system = WindowsSystem::new();
        let delta = if level > 0.5 { -0.05 } else { 0.05 };
        let result = system.volume(delta);
        assert!(result.ok, "{result:?}");
        let after = unsafe { endpoint.GetMasterVolumeLevelScalar().unwrap() };
        assert!(
            (after - volume_target(level, delta)).abs() < 0.02,
            "{level} -> {after}"
        );
        let first = system.toggle_mute();
        assert!(
            first.ok && first.message == mute_message(muted, "Speaker"),
            "{first:?}"
        );
        assert!(system.toggle_mute().ok);
        unsafe {
            endpoint
                .SetMasterVolumeLevelScalar(level, std::ptr::null())
                .unwrap();
            endpoint.SetMute(muted, std::ptr::null()).unwrap();
        }
    }
}

#[cfg(test)]
mod mic_hardware {
    use super::*;

    #[test]
    #[ignore = "toggles the real microphone mute twice"]
    fn mic_mute_toggles_and_restores() {
        let endpoint = endpoint_volume(eCapture).expect("default microphone");
        // SAFETY: live COM interface.
        let before = unsafe { endpoint.GetMute().unwrap().as_bool() };
        let mut system = WindowsSystem::new();
        let first = system.toggle_mic();
        assert!(
            first.ok && first.message == mute_message(before, "Microphone"),
            "{first:?}"
        );
        assert_eq!(unsafe { endpoint.GetMute().unwrap().as_bool() }, !before);
        assert!(system.toggle_mic().ok);
        assert_eq!(unsafe { endpoint.GetMute().unwrap().as_bool() }, before);
    }
}

#[cfg(test)]
mod hardware {
    //! Watches what really reaches the keyboard stack with a low-level hook, and
    //! swallows injected events so nothing is typed into any window.

    use std::sync::Mutex;
    use std::time::Duration;

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, KBDLLHOOKSTRUCT, MSG, PostThreadMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
    };

    use super::*;

    /// (vkCode, scanCode, is_key_up)
    static SEEN: Mutex<Vec<(u32, u32, bool)>> = Mutex::new(Vec::new());
    const LLKHF_INJECTED: u32 = 0x10;

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: for WH_KEYBOARD_LL, lparam points at a KBDLLHOOKSTRUCT.
            let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            if info.flags.0 & LLKHF_INJECTED != 0 {
                let up = matches!(wparam.0 as u32, 0x101 | 0x105);
                SEEN.lock().unwrap().push((info.vkCode, info.scanCode, up));
                return LRESULT(1); // swallow: never reaches an application
            }
        }
        // SAFETY: forwarding the unchanged hook arguments.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Run `act` with the hook installed; returns what was injected.
    fn observe(act: impl FnOnce()) -> Vec<(u32, u32, bool)> {
        SEEN.lock().unwrap().clear();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let watcher = std::thread::spawn(move || {
            // SAFETY: standard hook install + message loop on this thread.
            unsafe {
                let module = GetModuleHandleW(None).unwrap();
                let handle =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(module.into()), 0).unwrap();
                ready_tx.send(GetCurrentThreadId()).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
                let _ = UnhookWindowsHookEx(handle);
            }
        });
        let thread_id = ready_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        act();
        std::thread::sleep(Duration::from_millis(300));
        // SAFETY: posting WM_QUIT to the watcher's own message queue.
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        watcher.join().unwrap();
        SEEN.lock().unwrap().clone()
    }

    fn norm(vk: u32) -> u32 {
        match vk {
            0xA0 | 0xA1 => 0x10,
            0xA2 | 0xA3 => 0x11,
            0xA4 | 0xA5 => 0x12,
            other => other,
        }
    }

    #[test]
    #[ignore = "injects (and swallows) real keyboard events"]
    fn shortcut_reaches_the_keyboard_stack_in_order() {
        let seen = observe(|| {
            let result = WindowsSystem::new().shortcut(&["ctrl".into(), "shift".into()], "t");
            assert!(result.ok, "{result:?}");
        });
        let got: Vec<(u32, bool)> = seen.iter().map(|&(vk, _, up)| (norm(vk), up)).collect();
        assert_eq!(
            got,
            [
                (0x11, false),
                (0x10, false),
                (0x54, false),
                (0x54, true),
                (0x10, true),
                (0x11, true)
            ]
        );
    }

    #[test]
    #[ignore = "injects (and swallows) real keyboard events"]
    fn text_is_typed_as_unicode_packets_with_surrogate_pairs() {
        let seen = observe(|| {
            let result = WindowsSystem::new().text("aé\u{1F600}\n");
            assert!(result.ok, "{result:?}");
        });
        // VK_PACKET (0xE7) carries the UTF-16 unit in the scan code.
        let units: Vec<u32> = seen
            .iter()
            .filter(|(vk, _, up)| *vk == 0xE7 && !*up)
            .map(|&(_, scan, _)| scan)
            .collect();
        assert_eq!(units, [0x61, 0xE9, 0xD83D, 0xDE00]);
        assert!(
            seen.iter().any(|&(vk, _, up)| vk == 0x0D && !up),
            "Enter went through"
        );
    }

    #[test]
    #[ignore = "injects (and swallows) real keyboard events"]
    fn media_keys_reach_the_stack() {
        let seen = observe(|| {
            assert!(WindowsSystem::new().media("NEXT_TRACK").ok);
        });
        assert_eq!(
            seen.iter().map(|&(vk, _, up)| (vk, up)).collect::<Vec<_>>(),
            [(0xB0, false), (0xB0, true)]
        );
    }
}
