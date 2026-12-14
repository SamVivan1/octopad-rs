//! USB serial discovery and identification.
//!
//! Other ESP32-C3 boards share the pad's USB vendor id, so a port is only ever
//! used after it answered `WHO` with `HELLO:OCTOPAD:…` (AGENTS.md, invariant 4).

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::protocol::{Hello, parse_hello};

use std::io::{Read, Write};

use super::framing::{LineFramer, encode_line};
use super::{Link, TransportError};

/// Espressif's USB vendor id.
pub const ESPRESSIF_VID: u16 = 0x303A;
/// A port that never answers is left alone after this many probes.
pub const PROBE_ATTEMPTS: u8 = 3;
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    pub vid: Option<u16>,
    pub serial: Option<String>,
}

/// Every serial port of an Espressif USB device, sorted by name.
pub fn espressif_ports(all: &[PortInfo]) -> Vec<PortInfo> {
    let mut ports: Vec<PortInfo> = all
        .iter()
        .filter(|port| port.vid == Some(ESPRESSIF_VID))
        .cloned()
        .collect();
    ports.sort_by(|a, b| a.name.cmp(&b.name));
    ports
}

/// Ports the operating system reports right now. Errors count as "none".
pub fn list_ports() -> Vec<PortInfo> {
    let Ok(found) = serialport::available_ports() else {
        return Vec::new();
    };
    let all: Vec<PortInfo> = found
        .into_iter()
        .map(|port| match port.port_type {
            serialport::SerialPortType::UsbPort(usb) => PortInfo {
                name: port.port_name,
                vid: Some(usb.vid),
                serial: usb.serial_number,
            },
            _ => PortInfo {
                name: port.port_name,
                vid: None,
                serial: None,
            },
        })
        .collect();
    espressif_ports(&all)
}

/// Ask a freshly opened link who it is. `None` when nothing OctoPad answered
/// within `timeout`. Sends `WHO` and nothing else.
pub fn identify(link: &mut dyn Link, timeout: Duration) -> Result<Option<Hello>, TransportError> {
    link.write_line("WHO")?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(line) = link.next_line(POLL)?
            && let Some(hello) = parse_hello(&line)
        {
            return Ok(Some(hello));
        }
    }
    Ok(None)
}

pub const BAUD_RATE: u32 = 115_200;

/// An open USB serial port.
pub struct SerialLink {
    port: Box<dyn serialport::SerialPort>,
    framer: LineFramer,
    open: bool,
}

impl SerialLink {
    pub fn open(name: &str) -> Result<Self, TransportError> {
        let port = serialport::new(name, BAUD_RATE)
            .timeout(Duration::from_millis(50))
            .open()
            .map_err(|err| TransportError::Io(format!("{name}: {err}")))?;
        Ok(Self {
            port,
            framer: LineFramer::default(),
            open: true,
        })
    }

    /// Drop anything the pad sent before we started listening.
    pub fn clear_input(&mut self) {
        let _ = self.port.clear(serialport::ClearBuffer::Input);
        self.framer = LineFramer::default();
    }
}

impl Link for SerialLink {
    fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let bytes = encode_line(line)
            .ok_or_else(|| TransportError::Io("line empty or over 200 bytes".into()))?;
        self.port.write_all(&bytes).map_err(|err| self.fail(err))
    }

    fn next_line(&mut self, timeout: Duration) -> Result<Option<String>, TransportError> {
        if let Some(line) = self.framer.pop() {
            return Ok(Some(line));
        }
        if !self.open {
            return Err(TransportError::Closed);
        }
        let _ = self.port.set_timeout(timeout.max(Duration::from_millis(1)));
        let mut buf = [0u8; 256];
        match self.port.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => self.framer.push(&buf[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => {}
            Err(err) => return Err(self.fail(err)),
        }
        Ok(self.framer.pop())
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl SerialLink {
    fn fail(&mut self, err: std::io::Error) -> TransportError {
        self.open = false;
        TransportError::Io(format!("USB link lost ({err})"))
    }
}

/// Open `info`, ask `WHO`, close again. `None` for anything that is not a pad.
pub fn probe_port(info: &PortInfo) -> Option<Hello> {
    probe_port_checked(info).ok().flatten()
}

/// Like [`probe_port`], but a port that cannot be opened (another program
/// holds it) is an `Err`, not a silent port.
pub fn probe_port_checked(info: &PortInfo) -> Result<Option<Hello>, TransportError> {
    let mut link = SerialLink::open(&info.name)?;
    std::thread::sleep(Duration::from_millis(100));
    link.clear_input();
    Ok(identify(&mut link, PROBE_TIMEOUT).ok().flatten())
}

/// Decides which port to open. Remembers silent ports so they are not probed
/// again until they disappear (unplug) and come back.
#[derive(Default)]
pub struct PortPicker {
    misses: HashMap<String, u8>,
    last_connected: Option<String>,
}

impl PortPicker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Probe candidates (last good port first) and return the first pad found.
    /// `probe` opens the port, runs [`identify`] and closes it again.
    pub fn pick(
        &mut self,
        candidates: &[PortInfo],
        mut probe: impl FnMut(&PortInfo) -> Option<Hello>,
    ) -> Option<(PortInfo, Hello)> {
        self.misses
            .retain(|name, _| candidates.iter().any(|port| &port.name == name));

        let mut ordered: Vec<&PortInfo> = candidates.iter().collect();
        // Still probed: the system can hand the same name to another device.
        ordered.sort_by_key(|port| self.last_connected.as_deref() != Some(&port.name));

        for port in ordered {
            if self.misses.get(&port.name).copied().unwrap_or(0) >= PROBE_ATTEMPTS {
                continue;
            }
            if let Some(hello) = probe(port) {
                self.misses.remove(&port.name);
                self.last_connected = Some(port.name.clone());
                return Some((port.clone(), hello));
            }
            *self.misses.entry(port.name.clone()).or_insert(0) += 1;
        }
        None
    }

    /// A port that could not even be opened says nothing about the device on
    /// it: do not count the attempt, so it is tried again once it is free.
    pub fn forgive(&mut self, port: &str) {
        if let Some(count) = self.misses.get_mut(port) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.misses.remove(port);
            }
        }
    }

    pub fn misses(&self, port: &str) -> u8 {
        self.misses.get(port).copied().unwrap_or(0)
    }
}

/// Remember the USB serial number of the identified pad (used by USB recovery).
pub fn remember_pad(port: &PortInfo, id_file: &Path) -> std::io::Result<()> {
    let Some(serial) = port.serial.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if let Some(dir) = id_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(id_file, serial)
}

#[cfg(test)]
mod tests {
    use super::super::fake::FakeLink;
    use super::*;

    fn port(name: &str, vid: Option<u16>) -> PortInfo {
        PortInfo {
            name: name.into(),
            vid,
            serial: Some(format!("SN-{name}")),
        }
    }

    fn pad() -> Hello {
        Hello {
            name: "Desk".into(),
            version: "1.2.3".into(),
        }
    }

    #[test]
    fn only_espressif_ports_are_candidates() {
        let all = [
            port("COM9", Some(0x0403)),
            port("COM4", Some(ESPRESSIF_VID)),
            port("COM1", None),
            port("COM3", Some(ESPRESSIF_VID)),
        ];
        let names: Vec<_> = espressif_ports(&all).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["COM3", "COM4"]);
    }

    #[test]
    fn identify_sends_who_and_accepts_hello() {
        let mut link = FakeLink::replying(&["boot noise", "HELLO:OCTOPAD:Desk:v1.2.3"]);
        let hello = identify(&mut link, Duration::from_millis(500)).unwrap();
        assert_eq!(hello, Some(pad()));
        assert_eq!(link.written, ["WHO"]);
    }

    #[test]
    fn identify_rejects_a_foreign_board() {
        let mut link = FakeLink::replying(&["HELLO:OTHERBOARD:x:v1", "ready"]);
        let hello = identify(&mut link, Duration::from_millis(250)).unwrap();
        assert_eq!(hello, None);
        assert_eq!(link.written, ["WHO"], "nothing but WHO is ever written");
    }

    #[test]
    fn foreign_port_is_skipped_after_three_misses() {
        let mut picker = PortPicker::new();
        let ports = [port("COM3", Some(ESPRESSIF_VID))];
        let mut probes = 0;
        for _ in 0..5 {
            let found = picker.pick(&ports, |_| {
                probes += 1;
                None
            });
            assert!(found.is_none());
        }
        assert_eq!(probes, usize::from(PROBE_ATTEMPTS));
        assert_eq!(picker.misses("COM3"), PROBE_ATTEMPTS);
    }

    #[test]
    fn replug_clears_the_misses() {
        let mut picker = PortPicker::new();
        let ports = [port("COM3", Some(ESPRESSIF_VID))];
        for _ in 0..3 {
            picker.pick(&ports, |_| None);
        }
        picker.pick(&[], |_| unreachable!());
        let found = picker.pick(&ports, |_| Some(pad()));
        assert_eq!(found.map(|(p, _)| p.name), Some("COM3".into()));
    }

    #[test]
    fn last_good_port_is_probed_first_and_pad_beats_foreign() {
        let mut picker = PortPicker::new();
        let ports = [
            port("COM3", Some(ESPRESSIF_VID)),
            port("COM4", Some(ESPRESSIF_VID)),
        ];
        let first = picker.pick(&ports, |p| (p.name == "COM4").then(pad));
        assert_eq!(first.unwrap().0.name, "COM4");

        let mut order = Vec::new();
        picker.pick(&ports, |p| {
            order.push(p.name.clone());
            None
        });
        assert_eq!(order, ["COM4", "COM3"]);
    }

    #[test]
    fn remembers_the_serial_of_the_identified_pad() {
        let dir = std::env::temp_dir().join(format!("octopad-pad-{}", std::process::id()));
        let file = dir.join("pad_usb_serial");
        remember_pad(&port("COM4", Some(ESPRESSIF_VID)), &file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "SN-COM4");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod hardware {
    use super::*;

    /// `cargo test -p octopad-core -- --ignored hardware --nocapture` with a pad plugged in.
    #[test]
    #[ignore = "needs a pad on USB"]
    fn finds_the_real_pad() {
        let ports = list_ports();
        println!("candidates: {ports:?}");
        let (port, hello) = PortPicker::new()
            .pick(&ports, probe_port)
            .expect("no OctoPad answered WHO");
        println!("pad on {}: {hello:?}", port.name);
    }
}
