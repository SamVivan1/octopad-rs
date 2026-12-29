//! Windows implementation of [`SystemActions`]: `SendInput`, Core Audio,
//! `IPolicyConfig`, the shell and `cmd.exe`.

mod focus;
mod monitor;

use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY,
};

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, IMMDevice};
use windows::Win32::Media::Audio::{
    EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::STGM_READ;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, IUnknown, Interface, PCWSTR, w};

use crate::actions::{ActionResult, AudioOutput, MonitorInfo, SystemActions};
use crate::platform::keys::{self, KeyEvent};
use crate::platform::{mute_message, volume_message, volume_target};

pub fn list_monitors() -> Vec<MonitorInfo> {
    monitor::list_monitors()
}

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

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
/// `SetDefaultEndpoint` is the 11th `IPolicyConfig` method: IUnknown's 3 + 10.
const SET_DEFAULT_ENDPOINT: usize = 13;

type SetDefaultEndpointFn = unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, i32) -> i32;

/// `IPolicyConfig` is undocumented and not in the `windows` crate, so it is
/// called through its vtable, as the Python app does.
fn set_default_output(device_id: &str) -> Result<(), String> {
    // SAFETY: the vtable layout is that of IPolicyConfig (Windows 7+); the
    // wide string outlives each call and the interface pointer is owned.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let unknown: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
            .map_err(|err| format!("Cannot access the Windows audio policy service ({err})"))?;
        let mut raw = std::ptr::null_mut();
        unknown
            .query(&IID_POLICY_CONFIG, &mut raw)
            .ok()
            .map_err(|err| format!("Cannot access the Windows audio policy service ({err})"))?;
        let owner = IUnknown::from_raw(raw);
        let vtable = *(raw as *const *const usize);
        let set: SetDefaultEndpointFn = std::mem::transmute(*vtable.add(SET_DEFAULT_ENDPOINT));
        let id = HSTRING::from(device_id);
        let mut failure = None;
        for role in 0..3 {
            // eConsole, eMultimedia, eCommunications
            let hr = set(raw, PCWSTR(id.as_ptr()), role);
            if hr < 0 && failure.is_none() {
                failure = Some(hr);
            }
        }
        drop(owner);
        match failure {
            None => Ok(()),
            Some(hr) => Err(format!("Audio output switch failed (0x{:08X})", hr as u32)),
        }
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: GetId returns a CoTaskMem string we free after copying.
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(id.as_ptr() as _));
        text
    }
}

fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: property store and value are owned by this scope.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let text = value.to_string();
        (!text.is_empty()).then_some(text)
    }
}

/// Active render devices, default flagged.
fn list_outputs() -> Option<Vec<AudioOutput>> {
    // SAFETY: plain COM enumeration.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|device| device_id(&device));
        let devices = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .ok()?;
        let mut outputs = Vec::new();
        for index in 0..devices.GetCount().ok()? {
            let Ok(device) = devices.Item(index) else {
                continue;
            };
            let Some(id) = device_id(&device) else {
                continue;
            };
            let name = friendly_name(&device).unwrap_or_else(|| id.clone());
            outputs.push(AudioOutput {
                is_default: default_id.as_deref() == Some(id.as_str()),
                id,
                name,
            });
        }
        Some(outputs)
    }
}

pub struct WindowsSystem;

impl WindowsSystem {
    pub fn new() -> Self {
        Self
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
    fn launch(&mut self, target: &str, app_name: &str, focus_if_running: bool) -> ActionResult {
        if focus_if_running && let Some(focused) = focus::focus_existing_window(target, app_name) {
            return ActionResult::ok(format!("Focused {focused}"));
        }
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
    fn open_url(&mut self, url: &str) -> ActionResult {
        let label = crate::actions::url::summarize_url(url);
        // SAFETY: valid NUL-terminated wide strings for the call's duration.
        let code = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(url),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if code.0 as isize > 32 {
            ActionResult::ok(format!("Opened {label}"))
        } else {
            ActionResult::fail(format!(
                "Failed to open {label}: shell error {}",
                code.0 as isize
            ))
        }
    }
    fn paste_text(
        &mut self,
        text: &str,
        restore_clipboard: bool,
        press_enter: bool,
        ctrl_shift_v: bool,
    ) -> ActionResult {
        let previous = if restore_clipboard {
            read_clipboard_text()
        } else {
            None
        };
        if let Err(err) = write_clipboard_text(text) {
            return ActionResult::fail(format!("Clipboard copy failed: {err}"));
        }
        let mods: Vec<String> = if ctrl_shift_v {
            vec!["ctrl".into(), "shift".into()]
        } else {
            vec!["ctrl".into()]
        };
        let paste_res = self.shortcut(&mods, "v");
        if !paste_res.ok {
            if let Some(prev) = previous {
                let _ = write_clipboard_text(&prev);
            }
            return paste_res;
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
        if press_enter {
            let _ = self.shortcut(&[], "ENTER");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if let Some(prev) = previous {
            let _ = write_clipboard_text(&prev);
        }
        ActionResult::ok("Text pasted")
    }
    fn switch_output(&mut self, device_id: &str) -> ActionResult {
        if device_id.is_empty() {
            return ActionResult::fail("No audio output id provided");
        }
        match set_default_output(device_id) {
            Ok(()) => ActionResult::ok("Default audio output switched"),
            Err(message) => ActionResult::fail(message),
        }
    }
    fn outputs(&mut self) -> Vec<AudioOutput> {
        list_outputs().unwrap_or_default()
    }
    fn monitors(&mut self) -> Vec<MonitorInfo> {
        monitor::list_monitors()
    }
    fn monitor_input(&mut self, monitor_id: Option<&str>) -> Option<u8> {
        monitor::get_input(monitor_id)
    }
    fn set_monitor_input(&mut self, monitor_id: Option<&str>, code: u8) -> ActionResult {
        monitor::set_input(monitor_id, code)
    }
    fn adjust_monitor_vcp(
        &mut self,
        monitor_id: Option<&str>,
        all_monitors: bool,
        feature: crate::platform::monitor::MonitorFeature,
        mode: &crate::platform::monitor::MonitorVcpMode,
    ) -> ActionResult {
        monitor::adjust_vcp(monitor_id, all_monitors, feature, mode)
    }
    fn script(&mut self, script: &str) -> ActionResult {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // `raw_arg` hands the text to cmd.exe untouched, so quotes inside the
        // script keep their meaning (Python used `shell=True`).
        match Command::new("cmd")
            .arg("/C")
            .raw_arg(script)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            Ok(mut child) => {
                // Reap the child without blocking the caller.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                ActionResult::ok("Script dispatched in background")
            }
            Err(err) => ActionResult::fail(format!("Action execution error: {err}")),
        }
    }
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: constructed only after `OpenClipboard` succeeded.
        unsafe {
            let _ = windows::Win32::System::DataExchange::CloseClipboard();
        }
    }
}

fn open_clipboard() -> Result<ClipboardGuard, String> {
    use windows::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..5 {
        // SAFETY: null owner opens clipboard for the current task.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Ok(ClipboardGuard);
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    Err("Clipboard is busy".into())
}

fn read_clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::GetClipboardData;
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;

    let _guard = open_clipboard().ok()?;
    // SAFETY: clipboard is open and guarded; handle is owned by the system.
    unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(hglobal);
        Some(text)
    }
}

fn write_clipboard_text(text: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;

    let _guard = open_clipboard()?;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    // SAFETY: allocates movable global memory, copies NUL-terminated UTF-16,
    // hands ownership to the clipboard on success or frees it on failure.
    unsafe {
        EmptyClipboard().map_err(|e| e.to_string())?;
        let mem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| e.to_string())?;
        let dst = GlobalLock(mem) as *mut u16;
        if dst.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err("Failed to lock clipboard buffer".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
            return Err("Failed to write clipboard data".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod script_tests {
    use super::*;

    #[test]
    fn a_script_runs_in_the_background_with_its_quotes_intact() {
        let out = std::env::temp_dir().join(format!("octopad-script-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let script = format!("echo \"two words\" > \"{}\"", out.display());
        let result = WindowsSystem::new().script(&script);
        assert_eq!(result, ActionResult::ok("Script dispatched in background"));
        let mut text = String::new();
        for _ in 0..50 {
            if let Ok(read) = std::fs::read_to_string(&out) {
                text = read;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(&out);
        assert!(text.contains("\"two words\""), "got {text:?}");
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn a_missing_target_is_refused_by_name() {
        let result = WindowsSystem::new().launch("definitely-not-an-app-xyz", "", false);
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
        let result =
            WindowsSystem::new().launch("C:\\Windows\\System32\\notepad.exe", "Notepad", false);
        assert_eq!(result, ActionResult::ok("Launched notepad.exe"));
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = Command::new("taskkill")
            .args(["/IM", "notepad.exe"])
            .output();
    }
}

#[cfg(test)]
mod output_hardware {
    use super::*;

    #[test]
    #[ignore = "enumerates audio devices; re-selects the current default (no audible change)"]
    fn lists_outputs_and_reselects_the_default() {
        let mut system = WindowsSystem::new();
        let outputs = system.outputs();
        println!("{outputs:#?}");
        let default = outputs
            .iter()
            .find(|o| o.is_default)
            .expect("a default output");
        assert!(
            outputs
                .iter()
                .all(|o| !o.id.is_empty() && !o.name.is_empty())
        );
        let result = system.switch_output(&default.id);
        assert!(result.ok, "{result:?}");
        let after = system.outputs();
        assert_eq!(after.iter().find(|o| o.is_default).unwrap().id, default.id);
        let bad = system.switch_output("{0.0.0.00000000}.{does-not-exist}");
        println!("bad id -> {bad:?}");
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
