//! Linux DDC/CI monitor switching via `ddcutil`.
//!
//! All CLI calls go through [`super::proc::Runner`], so parsing, caching and
//! retry logic are unit-tested without hardware.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::actions::{ActionResult, MonitorInfo, MonitorInputOption};
use crate::platform::monitor::{
    MonitorFeature, MonitorVcpMode, VcpContinuous, clamp_step_percent, format_vcp_code,
    next_preset_percent, standard_input_label,
};

use super::proc::{Output, Runner};

/// Shared `monitor_id -> /dev/i2c-N` cache warmed by `list_monitors` and
/// reused by `get_input` / `set_input` so switching skips `ddcutil detect`.
pub type BusCache = Arc<Mutex<HashMap<String, u8>>>;

const MISSING_DDCUTIL: &str = "Monitor switching on Linux requires `ddcutil` (`sudo apt install ddcutil`) and membership in the `i2c` group.";
const NO_MONITOR: &str = "No DDC/CI monitor detected. Enable DDC/CI in your monitor OSD and check `i2c` group permissions.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedMonitor {
    pub id: String,
    pub name: String,
    pub bus: u8,
    pub connector: Option<String>,
}

/// Parse `ddcutil detect --brief` output, skipping invalid displays (such as
/// internal laptop eDP panels).
pub fn parse_detect(stdout: &str) -> Vec<DetectedMonitor> {
    let mut blocks: Vec<(bool, Vec<&str>)> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            let valid = trimmed.starts_with("Display ");
            blocks.push((valid, Vec::new()));
        } else if let Some((_, lines)) = blocks.last_mut() {
            lines.push(trimmed);
        }
    }

    let mut found = Vec::new();
    let mut seen_ids: HashMap<String, usize> = HashMap::new();
    for (valid, lines) in blocks {
        if !valid {
            continue;
        }
        let mut bus: Option<u8> = None;
        let mut connector: Option<String> = None;
        let mut monitor_raw: Option<&str> = None;
        for line in lines {
            if let Some(rest) = line.strip_prefix("I2C bus:") {
                let path = rest.trim();
                bus = path
                    .rsplit("/dev/i2c-")
                    .next()
                    .and_then(|n| n.trim().parse::<u8>().ok());
            } else if let Some(rest) = line.strip_prefix("DRM connector:") {
                let text = rest.trim();
                if !text.is_empty() {
                    connector = Some(text.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("Monitor:") {
                monitor_raw = Some(rest.trim());
            }
        }
        let Some(bus) = bus else {
            continue;
        };
        let parts: Vec<&str> = monitor_raw
            .unwrap_or_default()
            .split(':')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        let base_id = if parts.is_empty() {
            format!("bus-{bus}")
        } else {
            parts.join(":")
        };
        let count = seen_ids.entry(base_id.clone()).or_insert(0);
        *count += 1;
        let id = if *count > 1 {
            format!("{base_id}#bus-{bus}")
        } else {
            base_id
        };
        let name = if parts.is_empty() {
            format!("Display (i2c-{bus})")
        } else {
            parts.join(" ")
        };
        found.push(DetectedMonitor {
            id,
            name,
            bus,
            connector,
        });
    }
    found
}

/// Parse VCP `0x60` values from `ddcutil capabilities` output.
pub fn parse_capabilities_60(stdout: &str) -> Vec<MonitorInputOption> {
    let mut in_60 = false;
    let mut in_values = false;
    let mut seen = Vec::new();
    let mut out = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !in_60 {
            if lower.starts_with("feature: 60") {
                in_60 = true;
            }
            continue;
        }
        if lower.starts_with("feature:") {
            break;
        }
        if !in_values {
            if lower.starts_with("values:") {
                in_values = true;
                continue;
            }
            if !trimmed.is_empty() {
                break;
            }
            continue;
        }
        let Some((hex, label)) = trimmed.split_once(':') else {
            break;
        };
        let Ok(code) = u8::from_str_radix(hex.trim(), 16) else {
            break;
        };
        if !seen.contains(&code) {
            seen.push(code);
            let label = label.trim();
            out.push(MonitorInputOption {
                code,
                label: if label.is_empty() {
                    standard_input_label(code)
                } else {
                    label.to_string()
                },
            });
        }
    }
    out
}

/// Parse VCP `0x60` current input code from `ddcutil getvcp 60` output.
pub fn parse_getvcp_60(stdout: &str) -> Option<u8> {
    let lower = stdout.to_ascii_lowercase();
    if let Some(pos) = lower.find("sl=0x") {
        let rest = &lower[pos + 5..];
        let hex: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_hexdigit())
            .collect();
        if !hex.is_empty() {
            return u8::from_str_radix(&hex, 16).ok();
        }
    }
    if let Some(pos) = lower.find("current value =") {
        let rest = lower[pos + "current value =".len()..].trim_start();
        let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<u8>().ok();
        }
    }
    None
}

fn update_cache(cache: &BusCache, detected: &[DetectedMonitor]) {
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.clear();
    for monitor in detected {
        guard.insert(monitor.id.clone(), monitor.bus);
    }
}

fn cached_bus(cache: &BusCache, monitor_id: Option<&str>) -> Option<u8> {
    let guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match monitor_id {
        Some(id) => guard.get(id).copied(),
        None => guard.values().copied().min(),
    }
}

fn detect<R: Runner>(runner: &R, cache: &BusCache) -> Vec<DetectedMonitor> {
    let Ok(Output {
        ok: true, stdout, ..
    }) = runner.run(&["ddcutil", "detect", "--brief"])
    else {
        return Vec::new();
    };
    let detected = parse_detect(&stdout);
    update_cache(cache, &detected);
    detected
}

fn resolve_bus<R: Runner>(
    runner: &R,
    cache: &BusCache,
    monitor_id: Option<&str>,
) -> Option<(u8, bool)> {
    if let Some(bus) = cached_bus(cache, monitor_id) {
        return Some((bus, true));
    }
    let detected = detect(runner, cache);
    let bus = match monitor_id {
        Some(id) => detected.iter().find(|m| m.id == id).map(|m| m.bus),
        None => detected.iter().map(|m| m.bus).min(),
    }?;
    Some((bus, false))
}

fn read_input_on_bus<R: Runner>(runner: &R, bus: u8) -> Option<u8> {
    let bus_arg = bus.to_string();
    let out = runner
        .run(&[
            "ddcutil",
            "--bus",
            &bus_arg,
            "--sleep-multiplier",
            "0.1",
            "getvcp",
            "60",
        ])
        .ok()?;
    out.ok.then(|| parse_getvcp_60(&out.stdout)).flatten()
}

pub fn list_monitors<R: Runner>(runner: &R, cache: &BusCache) -> Vec<MonitorInfo> {
    if !runner.has("ddcutil") {
        return Vec::new();
    }
    detect(runner, cache)
        .into_iter()
        .map(|monitor| {
            let bus_arg = monitor.bus.to_string();
            let inputs = runner
                .run(&[
                    "ddcutil",
                    "--bus",
                    &bus_arg,
                    "--sleep-multiplier",
                    "0.1",
                    "capabilities",
                ])
                .ok()
                .filter(|out| out.ok)
                .map(|out| parse_capabilities_60(&out.stdout))
                .unwrap_or_default();
            let current_input = read_input_on_bus(runner, monitor.bus);
            MonitorInfo {
                id: monitor.id,
                name: monitor.name,
                current_input,
                inputs,
            }
        })
        .collect()
}

pub fn get_input<R: Runner>(runner: &R, cache: &BusCache, monitor_id: Option<&str>) -> Option<u8> {
    if !runner.has("ddcutil") {
        return None;
    }
    let (bus, from_cache) = resolve_bus(runner, cache, monitor_id)?;
    if let Some(current) = read_input_on_bus(runner, bus) {
        return Some(current);
    }
    if !from_cache {
        return None;
    }
    // Cached bus may be stale after replugging; re-detect once.
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    let (fresh_bus, _) = resolve_bus(runner, cache, monitor_id)?;
    if fresh_bus == bus {
        return None;
    }
    read_input_on_bus(runner, fresh_bus)
}

fn run_setvcp<R: Runner>(runner: &R, bus: u8, code: u8) -> Result<Output, String> {
    let bus_arg = bus.to_string();
    let code_arg = format_vcp_code(code);
    runner.run(&[
        "ddcutil",
        "--bus",
        &bus_arg,
        "--noverify",
        "--sleep-multiplier",
        "0.1",
        "setvcp",
        "60",
        &code_arg,
    ])
}

pub fn set_input<R: Runner>(
    runner: &R,
    cache: &BusCache,
    monitor_id: Option<&str>,
    code: u8,
) -> ActionResult {
    if !runner.has("ddcutil") {
        return ActionResult::fail(MISSING_DDCUTIL);
    }
    let Some((bus, from_cache)) = resolve_bus(runner, cache, monitor_id) else {
        return ActionResult::fail(NO_MONITOR);
    };
    let label = standard_input_label(code);
    match run_setvcp(runner, bus, code) {
        Ok(out) if out.ok => {
            return ActionResult::ok(format!("Monitor input switched to {label} (0x{code:02X})"));
        }
        Err(err) if !from_cache => {
            return ActionResult::fail(format!("Failed to switch monitor input: {err}"));
        }
        Ok(out) if !from_cache => {
            return ActionResult::fail(format!("Failed to switch monitor input: {}", out.detail));
        }
        _ => {}
    }

    // Bus came from cache and failed; re-detect once and retry on the fresh bus.
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    let Some((fresh_bus, _)) = resolve_bus(runner, cache, monitor_id) else {
        return ActionResult::fail(NO_MONITOR);
    };
    match run_setvcp(runner, fresh_bus, code) {
        Ok(out) if out.ok => {
            ActionResult::ok(format!("Monitor input switched to {label} (0x{code:02X})"))
        }
        Ok(out) => ActionResult::fail(format!("Failed to switch monitor input: {}", out.detail)),
        Err(err) => ActionResult::fail(format!("Failed to switch monitor input: {err}")),
    }
}

/// Parse a continuous VCP value (`0x10` brightness, `0x12` contrast) from
/// `ddcutil getvcp` output like
/// `"VCP code 0x10 (Brightness): current value =    75, max value =   100"`.
pub fn parse_getvcp_continuous(stdout: &str) -> Option<VcpContinuous> {
    let lower = stdout.to_ascii_lowercase();
    let cur_pos = lower.find("current value =")?;
    let cur_str = lower[cur_pos + "current value =".len()..].trim_start();
    let current: u16 = cur_str
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()?;
    let max = lower
        .find("max value =")
        .and_then(|pos| {
            let max_str = lower[pos + "max value =".len()..].trim_start();
            max_str
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse::<u16>()
                .ok()
        })
        .unwrap_or(100);
    Some(VcpContinuous { current, max })
}

fn read_continuous_on_bus<R: Runner>(
    runner: &R,
    bus: u8,
    feature: MonitorFeature,
) -> Option<VcpContinuous> {
    let bus_arg = bus.to_string();
    let vcp_arg = format!("{:02x}", feature.vcp_code());
    let out = runner
        .run(&[
            "ddcutil",
            "--bus",
            &bus_arg,
            "--sleep-multiplier",
            "0.1",
            "getvcp",
            &vcp_arg,
        ])
        .ok()?;
    out.ok
        .then(|| parse_getvcp_continuous(&out.stdout))
        .flatten()
}

fn run_setvcp_continuous<R: Runner>(
    runner: &R,
    bus: u8,
    feature: MonitorFeature,
    raw: u16,
) -> Result<Output, String> {
    let bus_arg = bus.to_string();
    let vcp_arg = format!("{:02x}", feature.vcp_code());
    let val_arg = raw.to_string();
    runner.run(&[
        "ddcutil",
        "--bus",
        &bus_arg,
        "--noverify",
        "--sleep-multiplier",
        "0.1",
        "setvcp",
        &vcp_arg,
        &val_arg,
    ])
}

fn resolve_buses<R: Runner>(
    runner: &R,
    cache: &BusCache,
    monitor_id: Option<&str>,
    all_monitors: bool,
) -> (Vec<u8>, bool) {
    if all_monitors {
        let cached: Vec<u8> = {
            let guard = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut list: Vec<u8> = guard.values().copied().collect();
            list.sort_unstable();
            list
        };
        if !cached.is_empty() {
            return (cached, true);
        }
        let detected = detect(runner, cache);
        let mut buses: Vec<u8> = detected.into_iter().map(|m| m.bus).collect();
        buses.sort_unstable();
        return (buses, false);
    }
    match resolve_bus(runner, cache, monitor_id) {
        Some((bus, from_cache)) => (vec![bus], from_cache),
        None => (Vec::new(), false),
    }
}

fn apply_continuous_to_bus<R: Runner>(
    runner: &R,
    bus: u8,
    feature: MonitorFeature,
    mode: &MonitorVcpMode,
    shared_cycle_target: Option<u8>,
) -> Result<u8, String> {
    let (current, max) = match (mode, shared_cycle_target) {
        (MonitorVcpMode::Set(_), _) | (MonitorVcpMode::Cycle(_), Some(_)) => {
            let info = read_continuous_on_bus(runner, bus, feature);
            (
                info.map(VcpContinuous::percent),
                info.map_or(100, |v| v.max),
            )
        }
        _ => {
            let Some(info) = read_continuous_on_bus(runner, bus, feature) else {
                return Err("Could not read current monitor level".into());
            };
            (Some(info.percent()), info.max)
        }
    };
    let target_pct = match mode {
        MonitorVcpMode::Step(delta) => clamp_step_percent(current.unwrap_or(50), *delta),
        MonitorVcpMode::Set(value) => (*value).min(100),
        MonitorVcpMode::Cycle(presets) => match shared_cycle_target {
            Some(pct) => pct,
            None => next_preset_percent(presets, current).unwrap_or(50),
        },
    };
    let raw = VcpContinuous::raw_for_percent(target_pct, max);
    match run_setvcp_continuous(runner, bus, feature, raw) {
        Ok(out) if out.ok => Ok(target_pct),
        Ok(out) => Err(out.detail),
        Err(err) => Err(err),
    }
}

pub fn adjust_vcp<R: Runner>(
    runner: &R,
    cache: &BusCache,
    monitor_id: Option<&str>,
    all_monitors: bool,
    feature: MonitorFeature,
    mode: &MonitorVcpMode,
) -> ActionResult {
    if !runner.has("ddcutil") {
        return ActionResult::fail(MISSING_DDCUTIL);
    }
    let (buses, from_cache) = resolve_buses(runner, cache, monitor_id, all_monitors);
    if buses.is_empty() {
        return ActionResult::fail(NO_MONITOR);
    }

    let attempt = |buses: &[u8]| -> (usize, Option<u8>, Option<String>) {
        let shared_cycle_target = match mode {
            MonitorVcpMode::Cycle(presets) if buses.len() > 1 => {
                let first_pct =
                    read_continuous_on_bus(runner, buses[0], feature).map(VcpContinuous::percent);
                next_preset_percent(presets, first_pct)
            }
            _ => None,
        };
        let mut ok_count = 0usize;
        let mut last_pct = None;
        let mut last_err = None;
        for &bus in buses {
            match apply_continuous_to_bus(runner, bus, feature, mode, shared_cycle_target) {
                Ok(pct) => {
                    ok_count += 1;
                    last_pct = Some(pct);
                }
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }
        (ok_count, last_pct, last_err)
    };

    let (ok_count, last_pct, last_err) = attempt(&buses);
    if ok_count > 0 {
        let pct = last_pct.unwrap_or(0);
        return if all_monitors && ok_count > 1 {
            ActionResult::ok(format!("{}: {pct}% ({ok_count} monitors)", feature.label()))
        } else {
            ActionResult::ok(format!("{}: {pct}%", feature.label()))
        };
    }

    if from_cache {
        cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let (fresh_buses, _) = resolve_buses(runner, cache, monitor_id, all_monitors);
        if !fresh_buses.is_empty() {
            let (ok_count, last_pct, last_err) = attempt(&fresh_buses);
            if ok_count > 0 {
                let pct = last_pct.unwrap_or(0);
                return if all_monitors && ok_count > 1 {
                    ActionResult::ok(format!("{}: {pct}% ({ok_count} monitors)", feature.label()))
                } else {
                    ActionResult::ok(format!("{}: {pct}%", feature.label()))
                };
            }
            return ActionResult::fail(format!(
                "Failed to adjust {}: {}",
                feature.label().to_ascii_lowercase(),
                last_err.unwrap_or_else(|| "unknown error".into())
            ));
        }
    }

    ActionResult::fail(format!(
        "Failed to adjust {}: {}",
        feature.label().to_ascii_lowercase(),
        last_err.unwrap_or_else(|| "unknown error".into())
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    const SAMPLE_DETECT: &str = "\
Invalid display
   I2C bus:          /dev/i2c-4
   DRM connector:    card1-eDP-1
   drm_connector_id: 401
   Monitor:          AUO::

Display 1
   I2C bus:          /dev/i2c-5
   DRM connector:    card1-HDMI-A-1
   drm_connector_id: 410
   Monitor:          GBT:GS27FA:

Invalid display
   I2C bus:          /dev/i2c-12
   DRM connector:    card1-eDP-1
   drm_connector_id: 0
   Monitor:          AUO::
";

    const SAMPLE_CAPS: &str = "\
Model: GBT
MCCS version: 2.2
   Feature: 60 (Input Source)
      Values:
         11: HDMI-1
         12: HDMI-2
         0f: DisplayPort-1
   Feature: 62 (Audio speaker volume)
";

    struct FakeRunner {
        installed: bool,
        answers: HashMap<String, Result<Output, String>>,
        ran: Mutex<Vec<String>>,
    }

    impl FakeRunner {
        fn new(installed: bool) -> Self {
            Self {
                installed,
                answers: HashMap::new(),
                ran: Mutex::default(),
            }
        }

        fn answer(mut self, line: &str, reply: Result<Output, String>) -> Self {
            self.answers.insert(line.into(), reply);
            self
        }

        fn ran(&self) -> Vec<String> {
            self.ran.lock().unwrap().clone()
        }
    }

    fn ok(stdout: &str) -> Result<Output, String> {
        Ok(Output {
            ok: true,
            stdout: stdout.into(),
            detail: String::new(),
        })
    }

    fn fail(detail: &str) -> Result<Output, String> {
        Ok(Output {
            ok: false,
            stdout: String::new(),
            detail: detail.into(),
        })
    }

    impl Runner for &FakeRunner {
        fn has(&self, program: &str) -> bool {
            self.installed && program == "ddcutil"
        }

        fn run(&self, argv: &[&str]) -> Result<Output, String> {
            let line = argv.join(" ");
            self.ran.lock().unwrap().push(line.clone());
            self.answers.get(&line).cloned().unwrap_or_else(|| ok(""))
        }

        fn run_stdin_detached(&self, argv: &[&str], _input: &str) -> Result<(), String> {
            self.ran.lock().unwrap().push(argv.join(" "));
            Ok(())
        }

        fn spawn(&self, _: &[&str]) -> Result<(), String> {
            Ok(())
        }

        fn shell(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn parses_gigabyte_gs27fa_detect_capabilities_and_getvcp() {
        let detected = parse_detect(SAMPLE_DETECT);
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].id, "GBT:GS27FA");
        assert_eq!(detected[0].name, "GBT GS27FA");
        assert_eq!(detected[0].bus, 5);
        assert_eq!(detected[0].connector.as_deref(), Some("card1-HDMI-A-1"));

        let inputs = parse_capabilities_60(SAMPLE_CAPS);
        assert_eq!(
            inputs,
            vec![
                MonitorInputOption {
                    code: 0x11,
                    label: "HDMI-1".into(),
                },
                MonitorInputOption {
                    code: 0x12,
                    label: "HDMI-2".into(),
                },
                MonitorInputOption {
                    code: 0x0f,
                    label: "DisplayPort-1".into(),
                },
            ]
        );

        assert_eq!(
            parse_getvcp_60("VCP code 0x60 (Input Source                  ): HDMI-2 (sl=0x12)"),
            Some(0x12)
        );
        assert_eq!(
            parse_getvcp_60("VCP code 0x60: current value = 15, max value = 18"),
            Some(15)
        );
    }

    #[test]
    fn list_monitors_populates_bus_cache_and_subsequent_switch_skips_detect() {
        let runner = FakeRunner::new(true)
            .answer("ddcutil detect --brief", ok(SAMPLE_DETECT))
            .answer(
                "ddcutil --bus 5 --sleep-multiplier 0.1 capabilities",
                ok(SAMPLE_CAPS),
            )
            .answer(
                "ddcutil --bus 5 --sleep-multiplier 0.1 getvcp 60",
                ok("VCP code 0x60 (Input Source): HDMI-2 (sl=0x12)"),
            );
        let cache = BusCache::default();
        let monitors = list_monitors(&&runner, &cache);
        assert_eq!(monitors.len(), 1);
        assert_eq!(monitors[0].id, "GBT:GS27FA");
        assert_eq!(monitors[0].current_input, Some(0x12));
        assert_eq!(monitors[0].inputs.len(), 3);

        let before = runner.ran().len();
        let result = set_input(&&runner, &cache, Some("GBT:GS27FA"), 0x0f);
        assert!(result.ok);
        assert_eq!(
            &runner.ran()[before..],
            ["ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 60 0x0f"]
        );
    }

    #[test]
    fn stale_cached_bus_redetects_and_retries_once() {
        let moved_detect = SAMPLE_DETECT.replace("/dev/i2c-5", "/dev/i2c-7");
        let runner = FakeRunner::new(true)
            .answer("ddcutil detect --brief", ok(&moved_detect))
            .answer(
                "ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 60 0x0f",
                fail("Display not found on bus 5"),
            )
            .answer(
                "ddcutil --bus 7 --noverify --sleep-multiplier 0.1 setvcp 60 0x0f",
                ok(""),
            );
        let cache = BusCache::default();
        cache.lock().unwrap().insert("GBT:GS27FA".into(), 5);

        let result = set_input(&&runner, &cache, Some("GBT:GS27FA"), 0x0f);
        assert!(result.ok, "{result:?}");
        assert_eq!(
            runner.ran(),
            [
                "ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 60 0x0f",
                "ddcutil detect --brief",
                "ddcutil --bus 7 --noverify --sleep-multiplier 0.1 setvcp 60 0x0f",
            ]
        );
    }

    #[test]
    fn missing_ddcutil_fails_honestly() {
        let runner = FakeRunner::new(false);
        let cache = BusCache::default();
        let result = set_input(&&runner, &cache, None, 0x0f);
        assert!(!result.ok);
        assert!(result.message.contains("ddcutil"));
        assert!(list_monitors(&&runner, &cache).is_empty());
    }

    #[test]
    fn adjust_vcp_supports_step_set_cycle_and_non_100_max() {
        assert_eq!(
            parse_getvcp_continuous(
                "VCP code 0x10 (Brightness                    ): current value =    50, max value =   200"
            ),
            Some(VcpContinuous {
                current: 50,
                max: 200
            })
        );

        let runner = FakeRunner::new(true)
            .answer("ddcutil detect --brief", ok(SAMPLE_DETECT))
            .answer(
                "ddcutil --bus 5 --sleep-multiplier 0.1 getvcp 10",
                ok("VCP code 0x10 (Brightness): current value = 100, max value = 200"),
            )
            .answer(
                "ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 10 120",
                ok(""),
            );
        let cache = BusCache::default();
        // Step +10% on 50% (100/200) -> 60% (120/200)
        let res = adjust_vcp(
            &&runner,
            &cache,
            None,
            false,
            MonitorFeature::Brightness,
            &MonitorVcpMode::Step(10),
        );
        assert_eq!(res, ActionResult::ok("Brightness: 60%"));

        // Set 80% -> 160/200
        let res = adjust_vcp(
            &&runner,
            &cache,
            Some("GBT:GS27FA"),
            false,
            MonitorFeature::Brightness,
            &MonitorVcpMode::Set(80),
        );
        assert_eq!(res, ActionResult::ok("Brightness: 80%"));

        // Cycle [20, 50, 80] when current is 50% -> 80%
        let res = adjust_vcp(
            &&runner,
            &cache,
            Some("GBT:GS27FA"),
            false,
            MonitorFeature::Brightness,
            &MonitorVcpMode::Cycle(vec![20, 50, 80]),
        );
        assert_eq!(res, ActionResult::ok("Brightness: 80%"));
        assert!(runner.ran().contains(
            &"ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 10 160".to_string()
        ));
    }

    #[test]
    fn adjust_vcp_all_monitors_syncs_cycle_and_retries_stale_cache() {
        let two_detect = "\
Display 1
   I2C bus:          /dev/i2c-5
   Monitor:          MON:A:

Display 2
   I2C bus:          /dev/i2c-6
   Monitor:          MON:B:
";
        let runner = FakeRunner::new(true)
            .answer("ddcutil detect --brief", ok(two_detect))
            .answer(
                "ddcutil --bus 5 --sleep-multiplier 0.1 getvcp 10",
                ok("VCP code 0x10: current value = 20, max value = 100"),
            )
            .answer(
                "ddcutil --bus 6 --sleep-multiplier 0.1 getvcp 10",
                ok("VCP code 0x10: current value = 75, max value = 100"),
            );
        let cache = BusCache::default();
        let res = adjust_vcp(
            &&runner,
            &cache,
            None,
            true,
            MonitorFeature::Brightness,
            &MonitorVcpMode::Cycle(vec![20, 80]),
        );
        assert_eq!(res, ActionResult::ok("Brightness: 80% (2 monitors)"));
        let ran = runner.ran();
        assert!(
            ran.contains(&"ddcutil --bus 5 --noverify --sleep-multiplier 0.1 setvcp 10 80".into())
        );
        assert!(
            ran.contains(&"ddcutil --bus 6 --noverify --sleep-multiplier 0.1 setvcp 10 80".into())
        );
    }
}
