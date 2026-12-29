//! Linux implementation of [`SystemActions`], ported from
//! `linux-app/system_actions.py` and `app_scanner.py`: the same tools in the
//! same order of preference, the same messages.

pub mod apps;
pub mod monitor;
pub mod proc;

use std::path::PathBuf;

use crate::actions::{ActionResult, AudioOutput, MonitorInfo, SystemActions};
use proc::{Output, Runner, SystemRunner};

const MODIFIER_ORDER: [&str; 4] = ["ctrl", "alt", "shift", "super"];
const TERMINALS: [&str; 6] = [
    "gnome-terminal",
    "x-terminal-emulator",
    "alacritty",
    "kitty",
    "konsole",
    "xfce4-terminal",
];

const INJECTOR_HELP: &str = "Keyboard simulation requires one of: `wtype` (Wayland, sudo apt install wtype), `ydotool` (recommended on GNOME Wayland: sudo apt install ydotool then run the daemon `sudo ydotoold` or `systemctl --user start ydotool`), or `xdotool` (X11).";

/// The key names the pad's editor stores, as X11 key names.
fn x_key(key: &str) -> String {
    match key {
        "ENTER" => "Return",
        "ESC" => "Escape",
        "BACKSPACE" => "BackSpace",
        "TAB" => "Tab",
        "SPACE" => "space",
        "UP" => "Up",
        "DOWN" => "Down",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "HOME" => "Home",
        "END" => "End",
        "PAGE_UP" => "Page_Up",
        "PAGE_DOWN" => "Page_Down",
        "DELETE" => "Delete",
        other if other.chars().count() == 1 => return other.to_lowercase(),
        other => other,
    }
    .to_string()
}

fn evdev_modifier(name: &str) -> Option<u32> {
    Some(match name {
        "ctrl" => 29,
        "alt" => 56,
        "shift" => 42,
        "super" => 125,
        _ => return None,
    })
}

/// Linux input-event code of a key name, for `ydotool`.
fn evdev_key(name: &str) -> Option<u32> {
    let lower = name.to_lowercase();
    let named = match lower.as_str() {
        "return" => 28,
        "escape" => 1,
        "backspace" => 14,
        "tab" => 15,
        "space" => 57,
        "up" => 103,
        "down" => 108,
        "left" => 105,
        "right" => 106,
        "home" => 102,
        "end" => 107,
        "page_up" => 104,
        "page_down" => 109,
        "delete" => 111,
        "xf86audioplay" => 207,
        "xf86audionext" => 163,
        "xf86audioprev" => 165,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&number)
    {
        return Some(58 + number);
    }
    let mut chars = lower.chars();
    match (chars.next(), chars.next()) {
        // The Python port computed `letter - 'a' + 30`, which is only right
        // for A..L; the evdev codes follow the QWERTY rows.
        (Some(c @ 'a'..='z'), None) => {
            let row = |letters: &str, first: u32| letters.find(c).map(|i| first + i as u32);
            row("qwertyuiop", 16)
                .or_else(|| row("asdfghjkl", 30))
                .or_else(|| row("zxcvbnm", 44))
        }
        (Some('0'), None) => Some(11),
        (Some(c @ '1'..='9'), None) => Some(c as u32 - 48 + 1),
        _ => None,
    }
}

/// `ydotool key` arguments: press every key, then release in reverse.
fn ydotool_combo(modifiers: &[&str], key: &str) -> Vec<String> {
    let mut codes: Vec<u32> = modifiers.iter().filter_map(|m| evdev_modifier(m)).collect();
    match evdev_key(key) {
        Some(code) => codes.push(code),
        None if codes.is_empty() => return Vec::new(),
        None => {}
    }
    let mut args: Vec<String> = codes.iter().map(|c| format!("{c}:1")).collect();
    args.extend(codes.iter().rev().map(|c| format!("{c}:0")));
    args
}

pub struct LinuxSystem<R: Runner = SystemRunner> {
    runner: R,
    app_dirs: Vec<PathBuf>,
    bus_cache: monitor::BusCache,
}

impl LinuxSystem {
    pub fn new() -> Self {
        Self::with(SystemRunner, apps::search_dirs())
    }
}

impl Default for LinuxSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Runner> LinuxSystem<R> {
    pub fn with(runner: R, app_dirs: Vec<PathBuf>) -> Self {
        Self::with_bus_cache(runner, app_dirs, monitor::BusCache::default())
    }

    pub fn with_bus_cache(runner: R, app_dirs: Vec<PathBuf>, bus_cache: monitor::BusCache) -> Self {
        Self {
            runner,
            app_dirs,
            bus_cache,
        }
    }

    /// Run a tool; success says which command ran, like the Python `_run`.
    fn run(&self, argv: &[&str]) -> ActionResult {
        match self.runner.run(argv) {
            Ok(Output { ok: true, .. }) => {
                ActionResult::ok(argv.iter().take(3).copied().collect::<Vec<_>>().join(" "))
            }
            Ok(output) => ActionResult::fail(output.detail),
            Err(error) => ActionResult::fail(error),
        }
    }

    fn injector(&self) -> Option<&'static str> {
        ["wtype", "ydotool", "xdotool"]
            .into_iter()
            .find(|tool| self.runner.has(tool))
    }

    fn sink_tool(&self) -> Option<&'static str> {
        ["wpctl", "pactl"].into_iter().find(|t| self.runner.has(t))
    }

    fn set_default_sink(&self, name: &str) -> ActionResult {
        if !self.runner.has("pactl") {
            return ActionResult::fail("pactl is required to switch the audio output");
        }
        match self.runner.run(&["pactl", "set-default-sink", name]) {
            Ok(Output { ok: true, .. }) => {
                ActionResult::ok(format!("Default output set to {name}"))
            }
            Ok(output) => ActionResult::fail(output.detail),
            Err(error) => ActionResult::fail(error),
        }
    }

    /// Move playing streams to the new sink, best effort.
    fn move_streams(&self, name: &str) {
        let Ok(Output {
            ok: true, stdout, ..
        }) = self.runner.run(&["pactl", "list", "short", "sink-inputs"])
        else {
            return;
        };
        for line in stdout.lines() {
            let id = line.split('\t').next().unwrap_or("").trim();
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                let _ = self.runner.run(&["pactl", "move-sink-input", id, name]);
            }
        }
    }

    fn default_sink(&self) -> String {
        if self.runner.has("pactl")
            && let Ok(Output {
                ok: true, stdout, ..
            }) = self.runner.run(&["pactl", "get-default-sink"])
        {
            return stdout.trim().to_string();
        }
        if self.runner.has("wpctl")
            && let Ok(Output {
                ok: true, stdout, ..
            }) = self
                .runner
                .run(&["wpctl", "inspect", "@DEFAULT_AUDIO_SINK@"])
        {
            for line in stdout.lines().map(str::trim) {
                if line.starts_with("node.name")
                    && let Some((_, value)) = line.split_once('=')
                {
                    return value.trim().trim_matches('"').to_string();
                }
            }
        }
        String::new()
    }
}

/// `(name, description)` of every sink in `pactl list sinks`, plain-text form.
fn parse_sinks_text(text: &str) -> Vec<(String, String)> {
    let mut sinks = Vec::new();
    let (mut name, mut desc) = (String::new(), String::new());
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Name:") {
            if name.is_empty() {
                name = rest.trim().to_string();
            }
        } else if let Some(rest) = line.strip_prefix("Description:") {
            if desc.is_empty() {
                desc = rest.trim().to_string();
            }
        } else if line.is_empty() && !name.is_empty() {
            let label = if desc.is_empty() {
                name.clone()
            } else {
                desc.clone()
            };
            sinks.push((std::mem::take(&mut name), label));
            desc.clear();
        }
    }
    if !name.is_empty() {
        let label = if desc.is_empty() { name.clone() } else { desc };
        sinks.push((name, label));
    }
    sinks
}

fn parse_sinks_json(text: &str) -> Option<Vec<(String, String)>> {
    let list: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    Some(
        list.iter()
            .filter_map(|sink| {
                let name = sink.get("name")?.as_str().filter(|n| !n.is_empty())?;
                let desc = sink
                    .get("description")
                    .and_then(|d| d.as_str())
                    .filter(|d| !d.is_empty())
                    .unwrap_or(name);
                Some((name.to_string(), desc.to_string()))
            })
            .collect(),
    )
}

impl<R: Runner> SystemActions for LinuxSystem<R> {
    fn shortcut(&mut self, modifiers: &[String], key: &str) -> ActionResult {
        let Some(tool) = self.injector() else {
            return ActionResult::fail(INJECTOR_HELP);
        };
        let mods: Vec<&str> = MODIFIER_ORDER
            .into_iter()
            .filter(|m| modifiers.iter().any(|given| given == m))
            .collect();
        let xkey = x_key(key);
        if xkey.is_empty() {
            return ActionResult::fail("Target key not selected yet");
        }
        match tool {
            "wtype" => {
                let mut argv = vec!["wtype"];
                for m in &mods {
                    argv.extend(["-M", m]);
                }
                argv.extend(["-P", &xkey, "-p", &xkey]);
                for m in mods.iter().rev() {
                    argv.extend(["-m", m]);
                }
                self.run(&argv)
            }
            "ydotool" => {
                let args = ydotool_combo(&mods, &xkey);
                if args.is_empty() {
                    return ActionResult::fail(format!("Key '{key}' not recognized by ydotool"));
                }
                let mut argv = vec!["ydotool", "key"];
                argv.extend(args.iter().map(String::as_str));
                self.run(&argv)
            }
            _ => {
                let combo = mods
                    .iter()
                    .copied()
                    .chain(std::iter::once(xkey.as_str()))
                    .collect::<Vec<_>>()
                    .join("+");
                self.run(&["xdotool", "key", "--clearmodifiers", &combo])
            }
        }
    }

    fn text(&mut self, text: &str) -> ActionResult {
        match self.injector() {
            None => ActionResult::fail(INJECTOR_HELP),
            Some("wtype") => self.run(&["wtype", "--", text]),
            Some("ydotool") => self.run(&["ydotool", "type", "--", text]),
            Some(_) => self.run(&["xdotool", "type", "--clearmodifiers", "--", text]),
        }
    }

    fn media(&mut self, key: &str) -> ActionResult {
        let (command, xf86) = match key {
            "PLAY_PAUSE" => ("play-pause", "XF86AudioPlay"),
            "NEXT_TRACK" => ("next", "XF86AudioNext"),
            "PREV_TRACK" => ("previous", "XF86AudioPrev"),
            other => return ActionResult::fail(format!("Unknown media key: {other}")),
        };
        if self.runner.has("playerctl") {
            return self.run(&["playerctl", command]);
        }
        match self.injector() {
            Some("wtype") => self.run(&["wtype", "-P", xf86, "-p", xf86]),
            Some("xdotool") => self.run(&["xdotool", "key", xf86]),
            Some(_) => {
                let args = ydotool_combo(&[], xf86);
                if args.is_empty() {
                    return ActionResult::fail(format!(
                        "Media key '{key}' not recognized by ydotool"
                    ));
                }
                let mut argv = vec!["ydotool", "key"];
                argv.extend(args.iter().map(String::as_str));
                self.run(&argv)
            }
            None => ActionResult::fail(
                "The music player requires playerctl (sudo apt install playerctl).",
            ),
        }
    }

    fn volume(&mut self, delta: f32) -> ActionResult {
        let percent = (delta * 100.0).round() as i32;
        let sign = if percent >= 0 { '+' } else { '-' };
        let magnitude = percent.abs();
        match self.sink_tool() {
            Some("wpctl") => {
                let step = format!("{magnitude}%{sign}");
                let result = self.run(&["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", &step]);
                if result.ok {
                    ActionResult::ok(format!("Volume {sign}{magnitude}% via wpctl"))
                } else {
                    result
                }
            }
            Some(_) => {
                let step = format!("{sign}{magnitude}%");
                let result = self.run(&["pactl", "set-sink-volume", "@DEFAULT_SINK@", &step]);
                if result.ok {
                    ActionResult::ok(format!("Volume {sign}{magnitude}% via pactl"))
                } else {
                    result
                }
            }
            None => ActionResult::fail("Volume requires wpctl or pactl (pipewire/pulseaudio)."),
        }
    }

    fn toggle_mute(&mut self) -> ActionResult {
        match self.sink_tool() {
            Some("wpctl") => {
                let r = self.run(&["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
                if r.ok {
                    ActionResult::ok("Toggled speaker mute via wpctl")
                } else {
                    r
                }
            }
            Some(_) => {
                let r = self.run(&["pactl", "set-sink-mute", "@DEFAULT_SINK@", "toggle"]);
                if r.ok {
                    ActionResult::ok("Toggled speaker mute via pactl")
                } else {
                    r
                }
            }
            None => ActionResult::fail("Mute requires wpctl or pactl (pipewire/pulseaudio)."),
        }
    }

    fn toggle_mic(&mut self) -> ActionResult {
        let (argv, via): (Vec<&str>, &str) = match self.sink_tool() {
            Some("wpctl") => (
                vec!["wpctl", "set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"],
                "wpctl",
            ),
            Some(_) => (
                vec!["pactl", "set-source-mute", "@DEFAULT_SOURCE@", "toggle"],
                "pactl",
            ),
            None => (vec!["amixer", "set", "Capture", "toggle"], "amixer"),
        };
        let result = self.run(&argv);
        if result.ok {
            ActionResult::ok(format!("Toggled mic mute via {via}"))
        } else {
            result
        }
    }

    fn lock_screen(&mut self) -> ActionResult {
        if self.runner.has("loginctl") {
            let r = self.run(&["loginctl", "lock-session"]);
            return if r.ok {
                ActionResult::ok("Locked screen via loginctl")
            } else {
                r
            };
        }
        if self.runner.has("xdg-screensaver") {
            let r = self.run(&["xdg-screensaver", "lock"]);
            return if r.ok {
                ActionResult::ok("Locked screen via xdg-screensaver")
            } else {
                r
            };
        }
        ActionResult::fail("Locking the screen requires loginctl or xdg-screensaver")
    }

    fn open_terminal(&mut self) -> ActionResult {
        for terminal in TERMINALS {
            if self.runner.has(terminal) {
                return match self.runner.spawn(&[terminal]) {
                    Ok(()) => ActionResult::ok(format!("Opened terminal: {terminal}")),
                    Err(error) => ActionResult::fail(format!("Action execution error: {error}")),
                };
            }
        }
        ActionResult::fail("No terminal emulator found")
    }

    fn screenshot(&mut self) -> ActionResult {
        let (argv, done): (Vec<&str>, &str) = if self.runner.has("gnome-screenshot") {
            (
                vec!["gnome-screenshot", "-a"],
                "Triggered interactive screenshot",
            )
        } else {
            (
                vec![
                    "notify-send",
                    "OctoPad",
                    "Use PrintScreen to take a screenshot",
                ],
                "Screenshot requested",
            )
        };
        match self.runner.spawn(&argv) {
            Ok(()) => ActionResult::ok(done),
            Err(error) => ActionResult::fail(format!("Action execution error: {error}")),
        }
    }

    fn launch(&mut self, target: &str, app_name: &str, focus_if_running: bool) -> ActionResult {
        if target.is_empty() {
            return ActionResult::fail("Target desktop ID or path is empty");
        }
        let path = apps::locate(target, &self.app_dirs);
        let parsed_desktop = path.as_ref().and_then(|p| {
            std::fs::read(p)
                .ok()
                .and_then(|bytes| apps::parse(&String::from_utf8_lossy(&bytes)))
        });
        let basename = std::path::Path::new(target)
            .file_name()
            .map_or_else(|| target.to_string(), |n| n.to_string_lossy().into_owned());
        let display_name = if !app_name.trim().is_empty() {
            app_name.trim().to_string()
        } else if let Some(desktop) = &parsed_desktop {
            desktop.name.clone()
        } else {
            basename
                .strip_suffix(".desktop")
                .unwrap_or(&basename)
                .to_string()
        };

        if focus_if_running {
            let tokens = focus_tokens(&basename, app_name, parsed_desktop.as_ref());
            if !tokens.is_empty() && self.try_focus_window(&tokens) {
                return ActionResult::ok(format!("Focused {display_name}"));
            }
        }

        if self.runner.has("gtk-launch") {
            let name = basename.strip_suffix(".desktop").unwrap_or(&basename);
            if self.runner.spawn(&["gtk-launch", name]).is_ok() {
                return ActionResult::ok(format!("Launched via gtk-launch: {name}"));
            }
        }
        if let Some(path) = &path {
            let shown = path.to_string_lossy();
            if self.runner.has("gio") && self.runner.spawn(&["gio", "launch", &shown]).is_ok() {
                return ActionResult::ok(format!("Launched via gio launch: {shown}"));
            }
            if let Some(desktop) = parsed_desktop {
                return match self.runner.shell(&desktop.exec) {
                    Ok(()) => ActionResult::ok(format!(
                        "Launched via direct shell exec: {}",
                        desktop.exec
                    )),
                    Err(error) => ActionResult::fail(format!("Direct exec failed: {error}")),
                };
            }
        }
        ActionResult::fail(format!("Could not find or launch application: {target}"))
    }

    fn open_url(&mut self, url: &str) -> ActionResult {
        let label = crate::actions::url::summarize_url(url);
        if self.runner.has("xdg-open") {
            return match self.runner.spawn(&["xdg-open", url]) {
                Ok(()) => ActionResult::ok(format!("Opened {label}")),
                Err(error) => ActionResult::fail(format!("Failed to open URL: {error}")),
            };
        }
        if self.runner.has("gio") {
            return match self.runner.spawn(&["gio", "open", url]) {
                Ok(()) => ActionResult::ok(format!("Opened {label}")),
                Err(error) => ActionResult::fail(format!("Failed to open URL: {error}")),
            };
        }
        ActionResult::fail("Opening URLs on Linux requires `xdg-open` or `gio`")
    }

    fn paste_text(
        &mut self,
        text: &str,
        restore_clipboard: bool,
        press_enter: bool,
        ctrl_shift_v: bool,
    ) -> ActionResult {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let (copy_cmd, paste_cmd): (&[&str], Option<&[&str]>) = if is_wayland
            && self.runner.has("wl-copy")
        {
            (
                &["wl-copy"],
                self.runner
                    .has("wl-paste")
                    .then_some(&["wl-paste", "--no-newline"][..]),
            )
        } else if self.runner.has("xclip") {
            (
                &["xclip", "-selection", "clipboard", "-in"],
                Some(&["xclip", "-selection", "clipboard", "-o"][..]),
            )
        } else if self.runner.has("xsel") {
            (
                &["xsel", "--clipboard", "--input"],
                Some(&["xsel", "--clipboard", "--output"][..]),
            )
        } else if self.runner.has("wl-copy") {
            (
                &["wl-copy"],
                self.runner
                    .has("wl-paste")
                    .then_some(&["wl-paste", "--no-newline"][..]),
            )
        } else {
            return ActionResult::fail(
                "Clipboard paste on Linux requires `wl-clipboard` (Wayland), `xclip`, or `xsel` (X11).",
            );
        };

        if self.injector().is_none() {
            return ActionResult::fail(INJECTOR_HELP);
        }

        let previous = if restore_clipboard {
            paste_cmd
                .and_then(|cmd| self.runner.run(cmd).ok())
                .filter(|out| out.ok)
                .map(|out| out.stdout)
        } else {
            None
        };

        if let Err(err) = self.runner.run_stdin_detached(copy_cmd, text) {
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
                let _ = self.runner.run_stdin_detached(copy_cmd, &prev);
            }
            return paste_res;
        }

        std::thread::sleep(std::time::Duration::from_millis(150));

        if press_enter {
            let _ = self.shortcut(&[], "ENTER");
            std::thread::sleep(std::time::Duration::from_millis(40));
        }

        if let Some(prev) = previous {
            let _ = self.runner.run_stdin_detached(copy_cmd, &prev);
        }

        ActionResult::ok("Text pasted")
    }

    fn switch_output(&mut self, device_id: &str) -> ActionResult {
        if device_id.is_empty() {
            return ActionResult::fail("No audio output id provided");
        }
        let result = self.set_default_sink(device_id);
        if result.ok {
            self.move_streams(device_id);
        }
        result
    }

    fn outputs(&mut self) -> Vec<AudioOutput> {
        if !self.runner.has("pactl") {
            return Vec::new();
        }
        let json = match self.runner.run(&["pactl", "-f", "json", "list", "sinks"]) {
            Ok(Output {
                ok: true, stdout, ..
            }) if !stdout.trim().is_empty() => parse_sinks_json(&stdout),
            _ => None,
        };
        let sinks = json.unwrap_or_else(|| match self.runner.run(&["pactl", "list", "sinks"]) {
            Ok(Output {
                ok: true, stdout, ..
            }) => parse_sinks_text(&stdout),
            _ => Vec::new(),
        });
        let current = self.default_sink();
        sinks
            .into_iter()
            .map(|(id, name)| AudioOutput {
                is_default: id == current,
                id,
                name,
            })
            .collect()
    }

    fn monitors(&mut self) -> Vec<MonitorInfo> {
        monitor::list_monitors(&self.runner, &self.bus_cache)
    }

    fn monitor_input(&mut self, monitor_id: Option<&str>) -> Option<u8> {
        monitor::get_input(&self.runner, &self.bus_cache, monitor_id)
    }

    fn set_monitor_input(&mut self, monitor_id: Option<&str>, code: u8) -> ActionResult {
        monitor::set_input(&self.runner, &self.bus_cache, monitor_id, code)
    }

    fn adjust_monitor_vcp(
        &mut self,
        monitor_id: Option<&str>,
        all_monitors: bool,
        feature: crate::platform::monitor::MonitorFeature,
        mode: &crate::platform::monitor::MonitorVcpMode,
    ) -> ActionResult {
        monitor::adjust_vcp(
            &self.runner,
            &self.bus_cache,
            monitor_id,
            all_monitors,
            feature,
            mode,
        )
    }

    fn script(&mut self, script: &str) -> ActionResult {
        match self.runner.shell(script) {
            Ok(()) => ActionResult::ok("Bash script dispatched in background"),
            Err(error) => ActionResult::fail(format!("Action execution error: {error}")),
        }
    }
}

fn focus_tokens(basename: &str, app_name: &str, desktop: Option<&apps::Desktop>) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut push = |raw: &str| {
        let t = raw.trim().to_ascii_lowercase();
        if t.len() >= 2 && !tokens.contains(&t) {
            tokens.push(t);
        }
    };
    if let Some(desktop) = desktop {
        if let Some(wm) = &desktop.wm_class {
            push(wm);
        }
        // Extract binary name from Exec line, skipping wrapper commands like `env`/`flatpak`.
        for part in desktop.exec.split_whitespace() {
            if part.contains('=') || part.starts_with('-') {
                continue;
            }
            let bin = std::path::Path::new(part)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(part);
            if matches!(bin, "env" | "flatpak" | "snap" | "run" | "sh" | "bash") {
                continue;
            }
            push(bin);
            break;
        }
    }
    let stem = basename.strip_suffix(".desktop").unwrap_or(basename);
    let stem = stem.rsplit('.').next().unwrap_or(stem);
    push(stem);
    if !app_name.trim().is_empty() {
        push(app_name);
    }
    tokens
}

fn cursor_pos_from_xdotool(stdout: &str) -> Option<(i32, i32)> {
    let (mut x, mut y) = (None, None);
    for line in stdout.lines() {
        if let Some(v) = line.strip_prefix("X=") {
            x = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("Y=") {
            y = v.trim().parse().ok();
        }
    }
    Some((x?, y?))
}

fn pick_best_wmctrl_window(
    stdout: &str,
    tokens: &[String],
    cursor: Option<(i32, i32)>,
) -> Option<String> {
    let mut candidates: Vec<(String, i32, i32, i32, i32)> = Vec::new();
    for line in stdout.lines() {
        // Format: <wid> <desktop> <x> <y> <w> <h> <wm_class> <host> <title...>
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 8 {
            continue;
        }
        let wid = parts[0];
        let x = parts[2].parse::<i32>().unwrap_or(0);
        let y = parts[3].parse::<i32>().unwrap_or(0);
        let w = parts[4].parse::<i32>().unwrap_or(0);
        let h = parts[5].parse::<i32>().unwrap_or(0);
        let wm_class = parts[6].to_ascii_lowercase();
        let title = parts[8..].join(" ").to_ascii_lowercase();
        let matched = tokens
            .iter()
            .any(|t| wm_class.contains(t.as_str()) || title.contains(t.as_str()));
        if matched {
            candidates.push((wid.to_string(), x, y, w, h));
        }
    }
    if candidates.is_empty() {
        return None;
    }
    if let Some((cx, cy)) = cursor {
        // Prefer a window containing the cursor, else closest center to the cursor.
        if let Some((wid, _, _, _, _)) = candidates
            .iter()
            .find(|(_, x, y, w, h)| cx >= *x && cx <= x + w && cy >= *y && cy <= y + h)
        {
            return Some(wid.clone());
        }
        return candidates
            .into_iter()
            .min_by_key(|(_, x, y, w, h)| {
                let dx = i64::from(x + w / 2 - cx);
                let dy = i64::from(y + h / 2 - cy);
                dx * dx + dy * dy
            })
            .map(|(wid, _, _, _, _)| wid);
    }
    Some(candidates.remove(0).0)
}

impl<R: Runner> LinuxSystem<R> {
    fn try_focus_window(&self, tokens: &[String]) -> bool {
        // 1. wmctrl (X11 / XWayland): geometry-aware cursor preference.
        if self.runner.has("wmctrl")
            && let Ok(Output {
                ok: true, stdout, ..
            }) = self.runner.run(&["wmctrl", "-lxG"])
        {
            let cursor = if self.runner.has("xdotool") {
                self.runner
                    .run(&["xdotool", "getmouselocation", "--shell"])
                    .ok()
                    .filter(|o| o.ok)
                    .and_then(|o| cursor_pos_from_xdotool(&o.stdout))
            } else {
                None
            };
            if let Some(wid) = pick_best_wmctrl_window(&stdout, tokens, cursor)
                && self
                    .runner
                    .run(&["wmctrl", "-i", "-a", &wid])
                    .is_ok_and(|o| o.ok)
            {
                return true;
            }
        }

        // 2. xdotool (X11 fallback).
        if self.runner.has("xdotool") {
            for token in tokens {
                if let Ok(Output {
                    ok: true, stdout, ..
                }) = self
                    .runner
                    .run(&["xdotool", "search", "--onlyvisible", "--class", token])
                    && let Some(wid) = stdout.lines().map(str::trim).find(|l| !l.is_empty())
                    && self
                        .runner
                        .run(&["xdotool", "windowactivate", wid])
                        .is_ok_and(|o| o.ok)
                {
                    return true;
                }
            }
        }

        // 3. kdotool (KDE Plasma Wayland).
        if self.runner.has("kdotool") {
            for token in tokens {
                if let Ok(Output {
                    ok: true, stdout, ..
                }) = self.runner.run(&["kdotool", "search", "--class", token])
                    && let Some(wid) = stdout.lines().map(str::trim).find(|l| !l.is_empty())
                    && self
                        .runner
                        .run(&["kdotool", "windowactivate", wid])
                        .is_ok_and(|o| o.ok)
                {
                    return true;
                }
            }
        }

        // 4. Hyprland (hyprctl): prefers window on the cursor's monitor.
        if self.runner.has("hyprctl")
            && let Ok(Output {
                ok: true, stdout, ..
            }) = self.runner.run(&["hyprctl", "clients", "-j"])
            && let Ok(clients) = serde_json::from_str::<Vec<serde_json::Value>>(&stdout)
        {
            let active_mon = self
                .runner
                .run(&["hyprctl", "activeworkspace", "-j"])
                .ok()
                .filter(|o| o.ok)
                .and_then(|o| serde_json::from_str::<serde_json::Value>(&o.stdout).ok())
                .and_then(|v| v.get("monitorID").and_then(serde_json::Value::as_i64));
            let mut matched: Vec<(bool, String)> = Vec::new();
            for client in &clients {
                let class = client
                    .get("class")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let title = client
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let addr = client
                    .get("address")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if addr.is_empty() {
                    continue;
                }
                if tokens
                    .iter()
                    .any(|t| class.contains(t.as_str()) || title.contains(t.as_str()))
                {
                    let mon_id = client.get("monitor").and_then(serde_json::Value::as_i64);
                    matched.push((
                        active_mon.is_some() && mon_id == active_mon,
                        addr.to_string(),
                    ));
                }
            }
            if let Some((_, addr)) = matched
                .iter()
                .find(|(same_mon, _)| *same_mon)
                .or_else(|| matched.first())
            {
                let arg = format!("address:{addr}");
                if self
                    .runner
                    .run(&["hyprctl", "dispatch", "focuswindow", &arg])
                    .is_ok_and(|o| o.ok)
                {
                    return true;
                }
            }
        }

        // 5. Sway (swaymsg).
        if self.runner.has("swaymsg")
            && let Ok(Output {
                ok: true, stdout, ..
            }) = self.runner.run(&["swaymsg", "-t", "get_tree"])
            && let Ok(tree) = serde_json::from_str::<serde_json::Value>(&stdout)
            && let Some(con_id) = find_sway_con_id(&tree, tokens)
        {
            let criteria = format!("[con_id={con_id}] focus");
            if self.runner.run(&["swaymsg", &criteria]).is_ok_and(|o| o.ok) {
                return true;
            }
        }

        false
    }
}

fn find_sway_con_id(node: &serde_json::Value, tokens: &[String]) -> Option<i64> {
    let app_id = node
        .get("app_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let wm_class = node
        .get("window_properties")
        .and_then(|wp| wp.get("class"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = node
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if let Some(id) = node.get("id").and_then(serde_json::Value::as_i64)
        && (!app_id.is_empty() || !wm_class.is_empty())
        && tokens.iter().any(|t| {
            app_id.contains(t.as_str())
                || wm_class.contains(t.as_str())
                || name.contains(t.as_str())
        })
    {
        return Some(id);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(serde_json::Value::as_array) {
            for child in children {
                if let Some(found) = find_sway_con_id(child, tokens) {
                    return Some(found);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
