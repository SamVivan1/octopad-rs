//! Which transport may run actions: USB serial or Bluetooth.
//!
//! Both links can be connected at the same time (the pad keeps advertising
//! over BLE while the cable is plugged in). Without arbitration one physical
//! press would execute its action twice, so every event goes through this
//! manager: only the active link may execute, and an identical event seen
//! again inside the dedupe window is ignored.
//!
//! The policy is deliberately usable from any UI: the core owns the manager
//! and the app only sends [`crate::Command::SetInputLink`].

use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::config::InputLinkPolicy;
use crate::protocol::{ButtonEvent, TransportLink};

pub const DEDUPE_WINDOW: f64 = 0.3;

/// Where the current time comes from; tests inject a fake clock.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

pub struct LinkManager {
    inner: Mutex<Inner>,
    clock: Clock,
    dedupe_window: f64,
}

struct Inner {
    policy: InputLinkPolicy,
    wired: bool,
    bluetooth: bool,
    last_signature: Option<Signature>,
    last_time: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Signature {
    mode: crate::config::ModeId,
    index: u8,
    trigger: crate::config::Trigger,
}

/// Read-only view of the manager for the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStatus {
    pub policy: InputLinkPolicy,
    pub wired_connected: bool,
    pub bluetooth_connected: bool,
    /// `None` when nothing is usable, so the UI can say "no link".
    pub active: Option<TransportLink>,
}

impl LinkManager {
    /// A manager driven by the monotonic system clock.
    pub fn new(policy: InputLinkPolicy, dedupe_window_s: f64) -> Self {
        let start = Instant::now();
        Self::with_clock(
            policy,
            dedupe_window_s,
            Arc::new(move || start.elapsed().as_secs_f64()),
        )
    }

    pub fn with_clock(policy: InputLinkPolicy, dedupe_window_s: f64, clock: Clock) -> Self {
        Self {
            inner: Mutex::new(Inner {
                policy,
                wired: false,
                bluetooth: false,
                last_signature: None,
                last_time: 0.0,
            }),
            clock,
            dedupe_window: dedupe_window_s.max(0.0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn policy(&self) -> InputLinkPolicy {
        self.lock().policy
    }

    /// Apply a policy; unknown text was already normalised to `auto`.
    pub fn set_policy(&self, policy: InputLinkPolicy) -> InputLinkPolicy {
        let mut inner = self.lock();
        inner.policy = policy;
        inner.policy
    }

    /// Record a transport state; true only when it actually changed.
    pub fn set_connected(&self, link: TransportLink, connected: bool) -> bool {
        let mut inner = self.lock();
        let slot = match link {
            TransportLink::Wired => &mut inner.wired,
            TransportLink::Bluetooth => &mut inner.bluetooth,
        };
        let changed = *slot != connected;
        *slot = connected;
        changed
    }

    /// The link that may execute actions, or `None` when nothing is usable.
    pub fn active_link(&self) -> Option<TransportLink> {
        self.lock().active_link()
    }

    pub fn status(&self) -> LinkStatus {
        let inner = self.lock();
        LinkStatus {
            policy: inner.policy,
            wired_connected: inner.wired,
            bluetooth_connected: inner.bluetooth,
            active: inner.active_link(),
        }
    }

    /// True when this event from this link should execute exactly once.
    pub fn allows(&self, link: TransportLink, event: &ButtonEvent) -> bool {
        let mut inner = self.lock();
        if Some(link) != inner.active_link() {
            return false;
        }
        let signature = Signature {
            mode: event.mode,
            index: event.index,
            trigger: event.trigger,
        };
        let now = (self.clock)();
        if inner.last_signature == Some(signature) && (now - inner.last_time) < self.dedupe_window {
            return false;
        }
        inner.last_signature = Some(signature);
        inner.last_time = now;
        true
    }
}

impl Inner {
    fn active_link(&self) -> Option<TransportLink> {
        match self.policy {
            InputLinkPolicy::Wired => self.wired.then_some(TransportLink::Wired),
            InputLinkPolicy::Bluetooth => self.bluetooth.then_some(TransportLink::Bluetooth),
            InputLinkPolicy::Auto => {
                if self.wired {
                    Some(TransportLink::Wired)
                } else if self.bluetooth {
                    Some(TransportLink::Bluetooth)
                } else {
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ModeId, Trigger};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Millisecond-resolution fake clock, like the Python `FakeClock`.
    fn fake_clock() -> (Clock, Arc<AtomicU64>) {
        let millis = Arc::new(AtomicU64::new(1_000_000));
        let handle = millis.clone();
        let clock: Clock = Arc::new(move || handle.load(Ordering::SeqCst) as f64 / 1000.0);
        (clock, millis)
    }

    fn advance(millis: &AtomicU64, seconds: f64) {
        millis.fetch_add((seconds * 1000.0) as u64, Ordering::SeqCst);
    }

    fn manager(policy: InputLinkPolicy, millis: &Arc<AtomicU64>, clock: Clock) -> LinkManager {
        let _ = millis;
        LinkManager::with_clock(policy, DEDUPE_WINDOW, clock)
    }

    fn event(index: u8, trigger: Trigger) -> ButtonEvent {
        ButtonEvent {
            mode: ModeId::Desktop,
            index,
            trigger,
        }
    }

    #[test]
    fn auto_prefers_wired_when_both_links_connect() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Bluetooth, true);
        manager.set_connected(TransportLink::Wired, true);

        assert_eq!(manager.active_link(), Some(TransportLink::Wired));
        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        assert!(!manager.allows(TransportLink::Bluetooth, &event(1, Trigger::Single)));
    }

    #[test]
    fn auto_falls_back_to_bluetooth_when_the_cable_is_unplugged() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);
        manager.set_connected(TransportLink::Bluetooth, true);
        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));

        manager.set_connected(TransportLink::Wired, false);

        assert_eq!(manager.active_link(), Some(TransportLink::Bluetooth));
        assert!(manager.allows(TransportLink::Bluetooth, &event(2, Trigger::Single)));
    }

    #[test]
    fn manual_wired_ignores_bluetooth_events() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Wired, &millis, clock);
        manager.set_connected(TransportLink::Bluetooth, true);
        manager.set_connected(TransportLink::Wired, true);

        assert!(!manager.allows(TransportLink::Bluetooth, &event(1, Trigger::Single)));
        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
    }

    #[test]
    fn manual_bluetooth_ignores_wired_events() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Bluetooth, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);
        manager.set_connected(TransportLink::Bluetooth, true);

        assert!(!manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        assert!(manager.allows(TransportLink::Bluetooth, &event(1, Trigger::Single)));
    }

    #[test]
    fn manual_bluetooth_stays_active_when_the_cable_is_plugged() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Bluetooth, &millis, clock);
        manager.set_connected(TransportLink::Bluetooth, true);

        manager.set_connected(TransportLink::Wired, true);

        assert_eq!(manager.active_link(), Some(TransportLink::Bluetooth));
    }

    #[test]
    fn no_link_active_blocks_everything() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);

        assert_eq!(manager.active_link(), None);
        assert!(!manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        assert!(!manager.allows(TransportLink::Bluetooth, &event(1, Trigger::Single)));
    }

    #[test]
    fn the_same_event_from_both_links_executes_once() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);
        manager.set_connected(TransportLink::Bluetooth, true);

        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        advance(&millis, 0.05);
        assert!(!manager.allows(TransportLink::Bluetooth, &event(1, Trigger::Single)));
    }

    #[test]
    fn the_same_event_after_the_window_executes_again() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);

        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        advance(&millis, 0.4);
        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
    }

    #[test]
    fn a_different_button_inside_the_window_executes() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);

        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        advance(&millis, 0.05);
        assert!(manager.allows(TransportLink::Wired, &event(2, Trigger::Single)));
    }

    #[test]
    fn a_different_trigger_inside_the_window_executes() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);

        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Single)));
        advance(&millis, 0.05);
        assert!(manager.allows(TransportLink::Wired, &event(1, Trigger::Double)));
    }

    #[test]
    fn set_policy_takes_effect_immediately() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);
        manager.set_connected(TransportLink::Wired, true);
        manager.set_connected(TransportLink::Bluetooth, true);
        assert_eq!(manager.active_link(), Some(TransportLink::Wired));

        manager.set_policy(InputLinkPolicy::Bluetooth);

        assert_eq!(manager.active_link(), Some(TransportLink::Bluetooth));
        assert!(manager.allows(TransportLink::Bluetooth, &event(3, Trigger::Single)));
        assert!(!manager.allows(TransportLink::Wired, &event(4, Trigger::Single)));
    }

    #[test]
    fn set_connected_reports_only_real_changes() {
        let (clock, millis) = fake_clock();
        let manager = manager(InputLinkPolicy::Auto, &millis, clock);

        assert!(manager.set_connected(TransportLink::Wired, true));
        assert!(!manager.set_connected(TransportLink::Wired, true));
        assert!(manager.set_connected(TransportLink::Wired, false));
    }
}
