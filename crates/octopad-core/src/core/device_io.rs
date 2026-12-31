//! Everything that talks to the pad: lines in, lines out, presses, action-table sync.

use super::info_console;
use crate::event::{Direction, Event, HudKind, Level};
use crate::protocol::{ButtonEvent, TransportLink};
use crate::snapshot::{DeviceState, TransportState};
use crate::transport::ble::BleEvent;
use crate::transport::manager::SerialEvent;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often the background poll asks the pad for `INFO`.
const INFO_POLL_EVERY: Duration = Duration::from_secs(3);
/// How long after a poll an `INFO` line is its answer and stays out of the console.
const INFO_ANSWER_WINDOW: Duration = Duration::from_secs(1);

use super::state::{ActionSync, AppState, SAVE_TIMEOUT, SYNC_GAP};

impl AppState {
    pub(super) fn poll_ble(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let Some(handle) = self.ble_io.as_ref() else {
            return events;
        };
        let pending: Vec<BleEvent> = std::iter::from_fn(|| handle.try_event()).collect();
        let mut sync_link = false;
        for event in pending {
            match event {
                BleEvent::Connected { name, address } => {
                    self.ble = TransportState {
                        connected: true,
                        detail: Some(format!("{name} [{address}]")),
                    };
                    self.links.set_connected(TransportLink::Bluetooth, true);
                    sync_link = true;
                    events.push(info_console(format!(
                        "[BLE] Connected to {name} [{address}]"
                    )));
                }
                BleEvent::Disconnected { reason } => {
                    self.ble = TransportState {
                        connected: false,
                        detail: Some(reason.clone()),
                    };
                    self.links.set_connected(TransportLink::Bluetooth, false);
                    self.forget_device_if_unplugged();
                    events.push(info_console(format!("[BLE] {reason}")));
                }
                BleEvent::Line(line) => {
                    events.extend(self.on_line(TransportLink::Bluetooth, line));
                }
                BleEvent::Sent(line) => {
                    events.push(Event::console(Direction::Out, format!("[TX-BLE] {line}")));
                }
                BleEvent::Backlog(line) => {
                    // The cached TX value is the pad's greeting from before we
                    // subscribed. Only its identity is safe to use; a cached
                    // press must never run.
                    if let Some(hello) = crate::protocol::parse_hello(&line) {
                        self.learn_hello(hello);
                    }
                    events.push(info_console(format!("[BLE cache] {line}")));
                }
            }
        }
        if sync_link {
            // Tell the pad which transport should carry presses, or it keeps
            // whatever an earlier session stored and the host ignores them.
            let line = crate::protocol::link_command(self.links.policy());
            events.extend(self.send_line(line).ok());
        }
        events
    }

    /// The identity line is the one thing a cached BLE line may teach us.
    fn learn_hello(&mut self, hello: crate::protocol::Hello) {
        self.device.name = Some(hello.name);
        self.device.firmware_version = Some(hello.version).filter(|v| !v.is_empty());
    }

    /// One line from the pad, on any link: show it, and learn from it.
    pub(super) fn on_line(&mut self, link: TransportLink, line: String) -> Vec<Event> {
        let upper = line.trim_start().to_ascii_uppercase();
        let polled = upper.starts_with("INFO:")
            && self
                .silent_info_until
                .is_some_and(|until| Instant::now() < until);
        let mut events = Vec::new();
        if !polled {
            events.push(Event::console(Direction::In, line.clone()));
        }

        if let Some(press) = crate::protocol::parse_button_event(&line) {
            let pad_typed = crate::protocol::is_pad_typed(&line);
            // The prefix is the layer the pad was on when the key went down,
            // so it is the freshest word on the layer, whoever hears the press.
            if self.note_pad_mode(press.mode) {
                events.push(Event::hud(
                    HudKind::Layer,
                    "Layer",
                    press.mode.label(),
                    Some(press.mode),
                ));
            }
            events.extend(self.on_press(link, press, pad_typed));
        } else if let Some(mode) = crate::protocol::parse_mode_line(&line) {
            if self.note_pad_mode(mode) {
                events.push(Event::hud(
                    HudKind::Layer,
                    "Layer",
                    mode.label(),
                    Some(mode),
                ));
            }
        } else if upper.starts_with("HELLO:") {
            match crate::protocol::parse_hello(&line) {
                Some(hello) => self.learn_hello(hello),
                None => events.push(info_console(
                    "[REJECTED] that device does not identify as an OctoPad",
                )),
            }
        } else if let Some(info) = crate::protocol::parse_info(&line) {
            let before = (self.device.clone(), self.mode_index);
            if !info.name.is_empty() {
                self.device.name = Some(info.name);
            }
            if !info.version.is_empty() {
                self.device.firmware_version = Some(info.version);
            }
            if let Some(mode) = info.mode
                && self.note_pad_mode(mode)
            {
                events.push(Event::hud(
                    HudKind::Layer,
                    "Layer",
                    mode.label(),
                    Some(mode),
                ));
            }
            self.device.active_host = info.host.or(self.device.active_host);
            self.device.protocol_version = info.proto.or(self.device.protocol_version);
            self.device.app_attached = info.app.or(self.device.app_attached);
            self.device.timing = info.timing.or(self.device.timing);
            self.device.pairing = info.pair.or(self.device.pairing);
            // Opt in to the pad typing keyboard actions itself (it works on a
            // locked session, where the app's synthetic input is ignored).
            let offered = info.caps.iter().any(|c| c == crate::protocol::CAP_PADTYPE);
            let on = info
                .caps_on
                .iter()
                .any(|c| c == crate::protocol::CAP_PADTYPE);
            self.padtype_offered = offered;
            if offered && !on && !self.pick_mode {
                events.extend(
                    self.send_line(&crate::protocol::caps_command(crate::protocol::CAP_PADTYPE))
                        .ok(),
                );
            }
            // A quiet poll answer is shown only when it taught us something;
            // the line also tells the worker to publish a new snapshot.
            if polled && before != (self.device.clone(), self.mode_index) {
                events.insert(0, Event::console(Direction::In, line.clone()));
            }
        } else if let Some(timing) = crate::protocol::parse_timing_reply(&line) {
            self.device.timing = Some(timing);
        } else if upper.starts_with("ACTSAVED") {
            if self
                .sync
                .as_ref()
                .is_some_and(|s| s.save_deadline.is_some())
            {
                let total = self.sync.take().map_or(0, |s| s.total);
                self.pad_synced = Some(true);
                events.push(Event::toast(
                    Level::Success,
                    format!("Pad actions saved ({total} lines)"),
                ));
            }
        } else if crate::protocol::is_error_reply(&line) {
            if self.sync.is_some() {
                events.push(self.fail_sync(format!("the pad refused {}", line.trim())));
            } else {
                events.push(Event::failed(format!(
                    "The pad refused a command: {}",
                    line.trim()
                )));
            }
        } else if let Some(host) = line
            .trim_start()
            .get(..8)
            .filter(|p| p.eq_ignore_ascii_case("HOST:OK:"))
            .and_then(|_| crate::protocol::parse_host_line(&line))
        {
            self.device.active_host = Some(host);
            events.push(Event::toast(
                Level::Info,
                format!("The pad is now on Host {host}"),
            ));
            events.push(Event::hud(
                HudKind::Host,
                format!("Host {host}"),
                "Active host switched",
                self.device.pad_mode,
            ));
            // Each host has its own keymap on the pad.
            events.extend(self.auto_sync(Instant::now()));
        } else if upper.starts_with("PAIR:ON") {
            self.device.pairing = Some(true);
            events.push(Event::toast(
                Level::Info,
                "Bluetooth pairing mode active (60 s)",
            ));
        } else if upper.starts_with("PAIR:OK") {
            self.device.pairing = Some(false);
            events.push(Event::toast(Level::Success, "Bluetooth device paired"));
        } else if upper.starts_with("PAIR:CANCELLED") {
            self.device.pairing = Some(false);
            events.push(Event::toast(Level::Info, "Bluetooth pairing cancelled"));
        } else if upper.starts_with("PAIR:TIMEOUT") {
            self.device.pairing = Some(false);
            events.push(Event::toast(Level::Info, "Bluetooth pairing timed out"));
        } else if upper.starts_with("PAIR:OFF") {
            self.device.pairing = Some(false);
            events.push(Event::toast(Level::Info, "Bluetooth pairing mode is off"));
        } else if let Some(name) = line
            .trim_start()
            .get(..8)
            .filter(|p| p.eq_ignore_ascii_case("NAME:OK:"))
            .map(|_| line.trim_start()[8..].trim().to_string())
            .filter(|name| !name.is_empty())
        {
            self.device.name = Some(name);
        }
        events
    }

    /// Write one line to the pad: the active link, else any link that is up.
    pub(super) fn send_line(&mut self, line: &str) -> Result<Event, String> {
        if crate::transport::framing::encode_line(line).is_none() {
            return Err("A pad command needs 1-200 characters on one line".into());
        }
        let order: Vec<TransportLink> = match self.links.active_link() {
            Some(link) => vec![link],
            None => vec![TransportLink::Wired, TransportLink::Bluetooth],
        };
        for link in order {
            let sent = match link {
                TransportLink::Wired => self.write_usb(line),
                TransportLink::Bluetooth => {
                    self.ble.connected && self.ble_io.as_ref().is_some_and(|h| h.write_line(line))
                }
            };
            if sent {
                let tag = if link == TransportLink::Wired {
                    "USB"
                } else {
                    "BLE"
                };
                return Ok(Event::console(
                    Direction::Out,
                    format!("[TX-{tag}] {}", line.trim()),
                ));
            }
        }
        Err("No pad connected".into())
    }

    pub(super) fn write_usb(&mut self, line: &str) -> bool {
        self.serial.connected
            && self
                .serial_io
                .as_mut()
                .is_some_and(|m| m.write_line(line).is_ok())
    }

    pub(super) fn fail_sync(&mut self, reason: String) -> Event {
        self.sync = None;
        self.pad_synced = Some(false);
        Event::failed(format!("Action sync stopped: {reason}"))
    }

    /// Copy the action table to the pad when a USB link is up and no copy is
    /// already running. Quiet otherwise: this is automatic, not a click.
    pub(super) fn auto_sync(&mut self, now: Instant) -> Vec<Event> {
        if self.serial.connected && self.sync.is_none() {
            self.start_sync(now)
        } else {
            Vec::new()
        }
    }

    pub(super) fn start_sync(&mut self, now: Instant) -> Vec<Event> {
        if !self.serial.connected {
            self.pad_synced = Some(false);
            return vec![Event::failed("Connect the pad over USB to sync actions")];
        }
        if self.sync.is_some() {
            return vec![Event::toast(Level::Info, "Action sync already running")];
        }
        let lines: VecDeque<String> = crate::firmware::sync_payload(&self.config).into();
        let total = lines.len();
        self.pad_synced = None;
        self.sync = Some(ActionSync {
            lines,
            total,
            next_due: now,
            save_deadline: None,
        });
        vec![info_console(format!(
            "[SYNC] sending {total} lines to the pad"
        ))]
    }

    /// Send what is due; never `ACTSAVE` after a failure.
    pub(super) fn tick_sync(&mut self, now: Instant, events: &mut Vec<Event>) {
        let Some(mut sync) = self.sync.take() else {
            return;
        };
        if let Some(deadline) = sync.save_deadline {
            if now >= deadline {
                events.push(self.fail_sync("the pad did not confirm ACTSAVE".into()));
            } else {
                self.sync = Some(sync);
            }
            return;
        }
        while now >= sync.next_due {
            let Some(line) = sync.lines.pop_front() else {
                break;
            };
            if !self.write_usb(&line) {
                events.push(self.fail_sync("USB write failed".into()));
                return;
            }
            events.push(Event::console(Direction::Out, format!("[TX-USB] {line}")));
            sync.next_due += SYNC_GAP;
            if line.starts_with("ACTSAVE") {
                sync.save_deadline = Some(now + SAVE_TIMEOUT);
                break;
            }
        }
        self.sync = Some(sync);
    }

    pub(super) fn send_events(&mut self, line: &str) -> Vec<Event> {
        match self.send_line(line) {
            Ok(event) => vec![event],
            Err(message) => vec![Event::failed(message)],
        }
    }

    /// Decide whether a press runs: right link, not a duplicate of the same
    /// press from the other link within the dedupe window.
    pub(super) fn on_press(
        &mut self,
        link: TransportLink,
        press: ButtonEvent,
        pad_typed: bool,
    ) -> Vec<Event> {
        let what = format!(
            "{} button {} {} via {}",
            press.mode.label(),
            press.index + 1,
            press.trigger.label(),
            link.label()
        );
        if self.links.active_link() != Some(link) {
            return vec![info_console(format!(
                "[IGNORED] {what}: {} is not the active link",
                link.label()
            ))];
        }
        if !self.links.allows(link, &press) {
            return vec![info_console(format!("[IGNORED] {what}: duplicate"))];
        }
        self.last_press = Some(crate::snapshot::PadPress {
            seq: self.last_press.map_or(1, |last| last.seq + 1),
            mode: press.mode,
            index: press.index,
            trigger: press.trigger,
        });
        let mut events = vec![
            info_console(format!(
                "[PRESS] {what}{}",
                if pad_typed {
                    " (typed by the pad)"
                } else if self.pick_mode {
                    " (selected, not run)"
                } else {
                    ""
                }
            )),
            Event::ButtonPressed { link, press },
        ];
        if self.pick_mode {
            // The user is pointing at a key, on whichever layer it is.
            let mode = press.mode.index() as u8;
            self.mode_index = mode;
            self.config.active_mode_index = mode;
            self.selected_button = press.index;
            self.undo_group = None;
            return events;
        }
        if pad_typed {
            // The pad already did it; running it here would type twice.
            // Still emit a safe HUD event without leaking raw typed text.
            if press.index as usize != crate::config::RESERVED_BUTTON
                && let Some(button) = self
                    .saved_config
                    .button_in_mode(press.mode, press.index as usize)
            {
                let first = button
                    .actions(press.trigger)
                    .into_iter()
                    .find(|action| !action.is_none());
                let action_hint = first.as_ref().map(|a| a.kind.clone());
                let detail = match first {
                    Some(action) if action.is("text") => {
                        let label = button.label.trim();
                        if label.is_empty() {
                            "Text typed".to_string()
                        } else {
                            label.to_string()
                        }
                    }
                    Some(action) => action.summary(),
                    None => button.label.trim().to_string(),
                };
                if !detail.is_empty() {
                    let key_hint = crate::core::state::hud_key_hint(press.index, press.trigger);
                    events.push(Event::hud_with_action(
                        HudKind::Action,
                        key_hint,
                        detail,
                        Some(press.mode),
                        action_hint,
                    ));
                }
            }
            return events;
        }
        if let Some(job) = self.job_for(&press) {
            self.pending_jobs.push(job);
        }
        events
    }

    /// Ask the pad for `INFO` now and then, silently: its reply carries the
    /// layer, so a missed `MODE:` line or a press nobody forwarded (the pad
    /// forwards nothing while it cannot hear an app) cannot leave the window
    /// on the wrong layer for long. Never during an action upload or an update.
    pub(super) fn poll_pad_info(&mut self, now: Instant) {
        if !(self.serial.connected || self.ble.connected)
            || self.sync.is_some()
            || self.update_rt.is_busy()
        {
            self.last_info_poll = None;
            return;
        }
        // Connecting already asks for `INFO`; the first poll is one period on.
        let Some(last) = self.last_info_poll else {
            self.last_info_poll = Some(now);
            return;
        };
        if now.duration_since(last) >= INFO_POLL_EVERY {
            self.last_info_poll = Some(now);
            if self.send_line(crate::protocol::INFO).is_ok() {
                self.silent_info_until = Some(Instant::now() + INFO_ANSWER_WINDOW);
            }
        }
    }

    pub(super) fn forget_device_if_unplugged(&mut self) {
        if !self.serial.connected && !self.ble.connected {
            self.device = DeviceState::default();
        }
    }

    pub(super) fn poll_serial(&mut self, now: Instant) -> Vec<Event> {
        let mut events = self.poll_ble();
        self.tick_sync(now, &mut events);
        self.poll_pad_info(now);
        let Some(manager) = self.serial_io.as_mut() else {
            return events;
        };
        let polled = manager.poll(now);
        let mut ask_info = false;
        for event in polled {
            match event {
                SerialEvent::Connected { port, hello } => {
                    self.serial = TransportState {
                        connected: true,
                        detail: Some(port.name.clone()),
                    };
                    self.device.name = Some(hello.name.clone());
                    self.device.firmware_version =
                        Some(hello.version.clone()).filter(|v| !v.is_empty());
                    self.links.set_connected(TransportLink::Wired, true);
                    self.usb_connected_at = Some(now);
                    events.push(info_console(format!(
                        "[CONNECTED] OctoPad \"{}\" on {}",
                        hello.name, port.name
                    )));
                    events.extend(self.maybe_auto_switch_monitor(
                        crate::snapshot::MonitorAutoTrigger::OnUsbConnect,
                        now,
                    ));
                    ask_info = true;
                }
                SerialEvent::Disconnected { reason } => {
                    events.extend(self.maybe_auto_switch_monitor(
                        crate::snapshot::MonitorAutoTrigger::OnUsbDisconnect,
                        now,
                    ));
                    self.usb_connected_at = None;
                    self.serial = TransportState {
                        connected: false,
                        detail: Some(reason.clone()),
                    };
                    self.links.set_connected(TransportLink::Wired, false);
                    self.forget_device_if_unplugged();
                    events.push(info_console(format!("[DISCONNECTED] {reason}")));
                    if self.sync.is_some() {
                        events.push(self.fail_sync("USB disconnected".into()));
                    }
                }
                SerialEvent::Blocked { reason } => {
                    self.serial = TransportState {
                        connected: false,
                        detail: Some(reason.clone()),
                    };
                    events.push(info_console(format!("[USB] {reason}")));
                    events.push(Event::toast(Level::Warning, reason));
                }
                SerialEvent::Line(line) => {
                    events.extend(self.on_line(TransportLink::Wired, line));
                }
            }
        }
        // Learn the host slot and protocol; the reply feeds `on_line`.
        if ask_info {
            let timing = crate::protocol::timing_command(&self.config);
            let link = crate::protocol::link_command(self.links.policy());
            for line in [timing.as_str(), link, crate::protocol::INFO] {
                events.extend(self.send_line(line).ok());
            }
            // A keymap on the pad is what lets it type by itself (a locked
            // session, no app): copy it on every connect, like the Python app.
            events.extend(self.auto_sync(now));
        }
        events
    }
}
