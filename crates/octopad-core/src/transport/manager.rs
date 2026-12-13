//! Keeps one USB link alive: scan, identify, read, notice unplugging.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::protocol::Hello;

use super::serial::{PortInfo, PortPicker, SerialLink, list_ports, probe_port, remember_pad};
use super::{Link, TransportError};

/// How often a missing pad is looked for.
pub const SCAN_INTERVAL: Duration = Duration::from_secs(2);
const READ_SLICE: Duration = Duration::from_millis(20);
const MAX_LINES_PER_POLL: usize = 32;

/// Where ports come from. The real one talks to the operating system.
pub trait PortSource: Send {
    fn list(&mut self) -> Vec<PortInfo>;
    fn probe(&mut self, port: &PortInfo) -> Option<Hello>;
    fn open(&mut self, port: &PortInfo) -> Result<Box<dyn Link>, TransportError>;
}

pub struct SystemPorts;

impl PortSource for SystemPorts {
    fn list(&mut self) -> Vec<PortInfo> {
        list_ports()
    }

    fn probe(&mut self, port: &PortInfo) -> Option<Hello> {
        probe_port(port)
    }

    fn open(&mut self, port: &PortInfo) -> Result<Box<dyn Link>, TransportError> {
        let mut link = SerialLink::open(&port.name)?;
        link.clear_input();
        Ok(Box::new(link))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SerialEvent {
    Connected { port: PortInfo, hello: Hello },
    Disconnected { reason: String },
    Line(String),
}

pub struct SerialManager {
    source: Box<dyn PortSource>,
    picker: PortPicker,
    link: Option<Box<dyn Link>>,
    port: Option<PortInfo>,
    released: bool,
    next_scan: Option<Instant>,
    id_file: PathBuf,
    /// Only this port is tried when set. It is still asked `WHO` first.
    preferred: Option<String>,
    /// Pad-capable ports seen at the last look.
    available: Vec<String>,
    next_refresh: Option<Instant>,
}

impl SerialManager {
    pub fn new(source: Box<dyn PortSource>, id_file: PathBuf) -> Self {
        Self {
            source,
            picker: PortPicker::new(),
            link: None,
            port: None,
            released: false,
            next_scan: None,
            id_file,
            preferred: None,
            available: Vec::new(),
            next_refresh: None,
        }
    }

    /// Ports seen at the last look, sorted by name.
    pub fn available(&self) -> &[String] {
        &self.available
    }

    /// True after [`Self::release`] until [`Self::reconnect`].
    pub fn is_released(&self) -> bool {
        self.released
    }

    pub fn preferred(&self) -> Option<&str> {
        self.preferred.as_deref()
    }

    /// Restrict scanning to one port (`None` = any). Drops the current link
    /// and looks again at the next poll; the port must still answer `WHO`.
    pub fn select(&mut self, name: Option<String>) {
        self.close();
        self.preferred = name;
        self.reconnect();
    }

    pub fn is_connected(&self) -> bool {
        self.link.is_some()
    }

    pub fn port(&self) -> Option<&PortInfo> {
        self.port.as_ref()
    }

    /// Free the port and stay away from it until [`Self::reconnect`].
    pub fn release(&mut self) {
        self.close();
        self.released = true;
    }

    /// Scan again at the next poll, forgetting earlier misses.
    pub fn reconnect(&mut self) {
        self.released = false;
        self.picker = PortPicker::new();
        self.next_scan = None;
    }

    /// Always closes the port.
    pub fn close(&mut self) {
        self.link = None;
        self.port = None;
    }

    pub fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        match self.link.as_mut() {
            Some(link) => link.write_line(line),
            None => Err(TransportError::Closed),
        }
    }

    pub fn poll(&mut self, now: Instant) -> Vec<SerialEvent> {
        let mut events = Vec::new();
        if self.link.is_some() && self.next_refresh.is_none_or(|due| now >= due) {
            self.next_refresh = Some(now + SCAN_INTERVAL);
            self.available = self.source.list().into_iter().map(|p| p.name).collect();
        }
        if self.link.is_none() {
            if !self.released && self.next_scan.is_none_or(|due| now >= due) {
                self.next_scan = Some(now + SCAN_INTERVAL);
                self.scan(&mut events);
            }
            return events;
        }
        self.read(&mut events);
        events
    }

    fn scan(&mut self, events: &mut Vec<SerialEvent>) {
        let mut candidates = self.source.list();
        self.available = candidates.iter().map(|port| port.name.clone()).collect();
        if let Some(name) = &self.preferred {
            candidates.retain(|port| &port.name == name);
        }
        let source = &mut self.source;
        let Some((port, hello)) = self.picker.pick(&candidates, |p| source.probe(p)) else {
            return;
        };
        match self.source.open(&port) {
            Ok(link) => {
                let _ = remember_pad(&port, &self.id_file);
                self.link = Some(link);
                self.port = Some(port.clone());
                events.push(SerialEvent::Connected { port, hello });
            }
            Err(error) => events.push(SerialEvent::Disconnected {
                reason: error.to_string(),
            }),
        }
    }

    fn read(&mut self, events: &mut Vec<SerialEvent>) {
        for round in 0..MAX_LINES_PER_POLL {
            let slice = if round == 0 {
                READ_SLICE
            } else {
                Duration::from_millis(1)
            };
            let Some(link) = self.link.as_mut() else {
                return;
            };
            match link.next_line(slice) {
                Ok(Some(line)) => events.push(SerialEvent::Line(line)),
                Ok(None) if link.is_open() => return,
                Ok(None) => {
                    self.lost(TransportError::Closed, events);
                    return;
                }
                Err(error) => {
                    self.lost(error, events);
                    return;
                }
            }
        }
    }

    fn lost(&mut self, error: TransportError, events: &mut Vec<SerialEvent>) {
        self.close();
        events.push(SerialEvent::Disconnected {
            reason: error.to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::serial::ESPRESSIF_VID;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct World {
        ports: Vec<PortInfo>,
        pad_on: Option<String>,
        lines: VecDeque<String>,
        broken: bool,
        open_links: usize,
        probes: Vec<String>,
    }

    type Shared = Arc<Mutex<World>>;

    struct Source(Shared);
    struct WorldLink(Shared);

    impl PortSource for Source {
        fn list(&mut self) -> Vec<PortInfo> {
            self.0.lock().unwrap().ports.clone()
        }
        fn probe(&mut self, port: &PortInfo) -> Option<Hello> {
            let mut world = self.0.lock().unwrap();
            world.probes.push(port.name.clone());
            (world.pad_on.as_deref() == Some(&port.name)).then(|| Hello {
                name: "Pad".into(),
                version: "2.9.0".into(),
            })
        }
        fn open(&mut self, _: &PortInfo) -> Result<Box<dyn Link>, TransportError> {
            let mut world = self.0.lock().unwrap();
            world.open_links += 1;
            world.broken = false;
            Ok(Box::new(WorldLink(self.0.clone())))
        }
    }

    impl Link for WorldLink {
        fn write_line(&mut self, _: &str) -> Result<(), TransportError> {
            Ok(())
        }
        fn next_line(&mut self, _: Duration) -> Result<Option<String>, TransportError> {
            let mut world = self.0.lock().unwrap();
            if world.broken {
                return Err(TransportError::Io("device removed".into()));
            }
            Ok(world.lines.pop_front())
        }
        fn is_open(&self) -> bool {
            true
        }
    }

    impl Drop for WorldLink {
        fn drop(&mut self) {
            self.0.lock().unwrap().open_links -= 1;
        }
    }

    fn port(name: &str) -> PortInfo {
        PortInfo {
            name: name.into(),
            vid: Some(ESPRESSIF_VID),
            serial: Some(format!("SN-{name}")),
        }
    }

    fn setup() -> (SerialManager, Shared, Instant, PathBuf) {
        let world: Shared = Arc::default();
        {
            let mut w = world.lock().unwrap();
            w.ports = vec![port("COM4"), port("COM5")];
            w.pad_on = Some("COM4".into());
        }
        let file = std::env::temp_dir().join(format!(
            "octopad-mgr-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let manager = SerialManager::new(Box::new(Source(world.clone())), file.clone());
        (manager, world, Instant::now(), file)
    }

    #[test]
    fn connects_to_the_pad_and_remembers_its_serial() {
        let (mut manager, _world, now, file) = setup();
        let events = manager.poll(now);
        assert!(
            matches!(&events[..], [SerialEvent::Connected { port, .. }] if port.name == "COM4")
        );
        assert!(manager.is_connected());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "SN-COM4");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_pinned_port_is_the_only_one_tried_and_still_probed() {
        let (mut manager, world, mut now, file) = setup();
        manager.poll(now);
        assert_eq!(manager.available(), ["COM4", "COM5"]);

        manager.select(Some("COM5".into()));
        assert!(!manager.is_connected());
        world.lock().unwrap().probes.clear();
        assert!(manager.poll(now).is_empty(), "COM5 is not a pad");
        assert_eq!(world.lock().unwrap().probes, ["COM5"]);

        manager.select(None);
        now += SCAN_INTERVAL;
        let events = manager.poll(now);
        assert!(
            matches!(&events[..], [SerialEvent::Connected { port, .. }] if port.name == "COM4")
        );
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn lines_pass_through_in_order() {
        let (mut manager, world, now, file) = setup();
        manager.poll(now);
        world.lock().unwrap().lines.extend(["a".into(), "b".into()]);
        assert_eq!(
            manager.poll(now),
            [SerialEvent::Line("a".into()), SerialEvent::Line("b".into())]
        );
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn unplug_reports_once_and_replug_reconnects() {
        let (mut manager, world, mut now, file) = setup();
        manager.poll(now);
        world.lock().unwrap().broken = true;
        let events = manager.poll(now);
        assert!(matches!(&events[..], [SerialEvent::Disconnected { .. }]));
        assert!(!manager.is_connected());
        assert_eq!(world.lock().unwrap().open_links, 0, "port is closed");

        now += SCAN_INTERVAL;
        world.lock().unwrap().ports.clear();
        assert!(manager.poll(now).is_empty());
        now += SCAN_INTERVAL;
        world.lock().unwrap().ports = vec![port("COM4")];
        let events = manager.poll(now);
        assert!(matches!(&events[..], [SerialEvent::Connected { .. }]));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn scanning_is_rate_limited() {
        let (mut manager, world, now, file) = setup();
        world.lock().unwrap().pad_on = None;
        manager.poll(now);
        let after_first = world.lock().unwrap().probes.len();
        manager.poll(now + Duration::from_millis(500));
        assert_eq!(world.lock().unwrap().probes.len(), after_first);
        manager.poll(now + SCAN_INTERVAL);
        assert!(world.lock().unwrap().probes.len() > after_first);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn release_frees_the_port_and_stays_away_until_reconnect() {
        let (mut manager, world, mut now, file) = setup();
        manager.poll(now);
        manager.release();
        assert_eq!(world.lock().unwrap().open_links, 0);
        now += SCAN_INTERVAL * 3;
        assert!(manager.poll(now).is_empty());
        assert!(!manager.is_connected());

        manager.reconnect();
        let events = manager.poll(now);
        assert!(matches!(&events[..], [SerialEvent::Connected { .. }]));
        manager.close();
        assert_eq!(world.lock().unwrap().open_links, 0, "Quit always closes");
        let _ = std::fs::remove_file(file);
    }
}
