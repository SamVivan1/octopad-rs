//! Windows DDC/CI monitor switching via native Win32 `dxva2` APIs.

use std::collections::HashMap;

use windows::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DestroyPhysicalMonitors, GetCapabilitiesStringLength,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR, SetVCPFeature,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::core::BOOL;

use crate::actions::{ActionResult, MonitorInfo, MonitorInputOption};
use crate::platform::monitor::{VCP_INPUT_SOURCE, parse_mccs_vcp60, standard_input_label};

/// RAII owner for `PHYSICAL_MONITOR` handles returned by `dxva2`.
struct PhysicalMonitors(Vec<PHYSICAL_MONITOR>);

impl Drop for PhysicalMonitors {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            // SAFETY: every handle in `self.0` was populated by
            // `GetPhysicalMonitorsFromHMONITOR` and is destroyed once.
            unsafe {
                let _ = DestroyPhysicalMonitors(&self.0);
            }
        }
    }
}

unsafe extern "system" fn collect_hmonitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` points to the `Vec<HMONITOR>` owned by `enumerate_hmonitors`.
    unsafe {
        let list = &mut *(data.0 as *mut Vec<HMONITOR>);
        list.push(monitor);
    }
    BOOL(1)
}

fn enumerate_hmonitors() -> Vec<HMONITOR> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: `monitors` outlives the synchronous enumeration callback.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_hmonitor),
            LPARAM(&mut monitors as *mut Vec<HMONITOR> as isize),
        );
    }
    monitors
}

fn decode_description(raw: &[u16; 128]) -> String {
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..len]).trim().to_string()
}

fn read_capabilities(handle: HANDLE) -> Vec<MonitorInputOption> {
    let mut length: u32 = 0;
    // SAFETY: `handle` is a live physical monitor handle.
    let ok = unsafe { GetCapabilitiesStringLength(handle, &mut length) };
    if ok == 0 || length == 0 || length > 65_536 {
        return Vec::new();
    }
    let mut buf = vec![0u8; length as usize];
    let ok = unsafe { CapabilitiesRequestAndCapabilitiesReply(handle, &mut buf) };
    if ok == 0 {
        return Vec::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let text = String::from_utf8_lossy(&buf[..end]);
    parse_mccs_vcp60(&text)
}

fn read_current_input(handle: HANDLE) -> Option<u8> {
    let mut current: u32 = 0;
    // SAFETY: `handle` is a live physical monitor handle.
    let ok = unsafe {
        GetVCPFeatureAndVCPFeatureReply(handle, VCP_INPUT_SOURCE, None, &mut current, None)
    };
    (ok != 0).then_some((current & 0xff) as u8)
}

fn with_physical_monitors(mut visit: impl FnMut(&str, HANDLE) -> bool) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for hmonitor in enumerate_hmonitors() {
        let mut count: u32 = 0;
        // SAFETY: `hmonitor` came from `EnumDisplayMonitors`.
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) }.is_err()
            || count == 0
        {
            continue;
        }
        let mut list = PhysicalMonitors(vec![PHYSICAL_MONITOR::default(); count as usize]);
        if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut list.0) }.is_err() {
            continue;
        }
        for physical in &list.0 {
            // `PHYSICAL_MONITOR` is packed(1), so copy before borrowing.
            let raw_desc = physical.szPhysicalMonitorDescription;
            let desc = decode_description(&raw_desc);
            let base_id = if desc.is_empty() {
                "monitor".to_string()
            } else {
                desc.clone()
            };
            let n = seen.entry(base_id.clone()).or_insert(0);
            *n += 1;
            let id = if *n > 1 {
                format!("{base_id}#{n}")
            } else {
                base_id
            };
            if !visit(&id, physical.hPhysicalMonitor) {
                return;
            }
        }
    }
}

fn matches_monitor(id: &str, wanted: Option<&str>) -> bool {
    match wanted {
        None => true,
        Some(target) => id == target,
    }
}

pub fn list_monitors() -> Vec<MonitorInfo> {
    let mut out = Vec::new();
    with_physical_monitors(|id, handle| {
        let inputs = read_capabilities(handle);
        let current_input = read_current_input(handle);
        // Skip panels that expose neither VCP 0x60 nor capabilities (e.g. laptop eDP).
        if inputs.is_empty() && current_input.is_none() {
            return true;
        }
        let name = id
            .split('#')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        out.push(MonitorInfo {
            id: id.to_string(),
            name,
            current_input,
            inputs,
        });
        true
    });
    out
}

pub fn get_input(monitor_id: Option<&str>) -> Option<u8> {
    let mut result = None;
    with_physical_monitors(|id, handle| {
        if !matches_monitor(id, monitor_id) {
            return true;
        }
        if let Some(current) = read_current_input(handle) {
            result = Some(current);
            return false;
        }
        monitor_id.is_none()
    });
    result
}

pub fn set_input(monitor_id: Option<&str>, code: u8) -> ActionResult {
    let label = standard_input_label(code);
    let mut outcome: Option<ActionResult> = None;
    with_physical_monitors(|id, handle| {
        if !matches_monitor(id, monitor_id) {
            return true;
        }
        // SAFETY: `handle` is a live physical monitor handle.
        let ok = unsafe { SetVCPFeature(handle, VCP_INPUT_SOURCE, u32::from(code)) };
        if ok != 0 {
            outcome = Some(ActionResult::ok(format!(
                "Monitor input switched to {label} (0x{code:02X})"
            )));
            return false;
        }
        if monitor_id.is_some() {
            outcome = Some(ActionResult::fail(format!(
                "Monitor '{id}' refused DDC/CI input switch to {label} (0x{code:02X})"
            )));
            return false;
        }
        outcome = Some(ActionResult::fail(format!(
            "Failed to switch monitor input to {label} (0x{code:02X}); check that DDC/CI is enabled"
        )));
        true
    });
    outcome.unwrap_or_else(|| {
        ActionResult::fail(
            "No DDC/CI monitor detected. Enable DDC/CI in your monitor OSD and try again.",
        )
    })
}
