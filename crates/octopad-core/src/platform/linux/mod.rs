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

    fn launch(&mut self, target: &str) -> ActionResult {
        if target.is_empty() {
            return ActionResult::fail("Target desktop ID or path is empty");
        }
        let path = apps::locate(target, &self.app_dirs);
        let basename = std::path::Path::new(target)
            .file_name()
            .map_or_else(|| target.to_string(), |n| n.to_string_lossy().into_owned());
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
            if let Some(desktop) = std::fs::read(path)
                .ok()
                .and_then(|bytes| apps::parse(&String::from_utf8_lossy(&bytes)))
            {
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

    fn script(&mut self, script: &str) -> ActionResult {
        match self.runner.shell(script) {
            Ok(()) => ActionResult::ok("Bash script dispatched in background"),
            Err(error) => ActionResult::fail(format!("Action execution error: {error}")),
        }
    }
}

#[cfg(test)]
mod tests;
