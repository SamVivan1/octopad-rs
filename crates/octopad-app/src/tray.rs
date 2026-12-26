//! The tray icon and its menu (ADR 0007).
//!
//! Like the window it holds no configuration: the menu is rebuilt from
//! `Snapshot` when something it shows changes, and a click becomes a
//! [`TrayAction`] that the window turns into a `Command`.

use octopad_core::config::{BUILT_IN_PRESETS, InputLinkPolicy};
use octopad_core::snapshot::HaState;
use octopad_core::{Command, Snapshot};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What the icon colour says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Connected,
    Checking,
    Off,
}

pub fn health(snapshot: &Snapshot) -> Health {
    if snapshot.serial.connected || snapshot.ble.connected {
        Health::Connected
    } else if snapshot.usb_released {
        Health::Off
    } else {
        Health::Checking
    }
}

/// What the Home Assistant pill and the tray line say; same meaning as the
/// Python app: green connected, amber checking, red disconnected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HaHealth {
    NotConfigured,
    Checking,
    Connected,
    Disconnected,
}

pub fn ha_label(ha: &HaState) -> (HaHealth, &'static str) {
    if !ha.configured {
        (HaHealth::NotConfigured, "HA: not set up")
    } else if ha.connected {
        (HaHealth::Connected, "HA: Connected")
    } else if ha.checking {
        (HaHealth::Checking, "HA: checking...")
    } else {
        (HaHealth::Disconnected, "HA: disconnected")
    }
}

/// What a click in the tray asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub enum TrayAction {
    Show,
    ToggleCheatSheet,
    Quit,
    Send(Command),
}

/// Everything the menu shows; the menu is rebuilt only when this changes.
#[derive(Clone, Debug, PartialEq)]
struct MenuState {
    health: Health,
    policy: InputLinkPolicy,
    presets: Vec<String>,
    dirty: bool,
    usb_released: bool,
    usb_connected: bool,
    ha: HaHealth,
}

impl MenuState {
    fn of(snapshot: &Snapshot) -> Self {
        Self {
            health: health(snapshot),
            policy: snapshot.links.policy,
            presets: snapshot.user_presets.clone(),
            dirty: snapshot.dirty,
            usb_released: snapshot.usb_released,
            usb_connected: snapshot.serial.connected,
            ha: ha_label(&snapshot.ha).0,
        }
    }
}

pub struct Tray {
    icon: TrayIcon,
    shown: MenuState,
}

impl Tray {
    /// `None` when the system refuses a tray icon; the caller then keeps the
    /// window closable for real.
    pub fn new(snapshot: &Snapshot) -> Option<Self> {
        // tray-icon draws through GTK on Linux, which must be initialised on
        // this thread first (ADR 0014). No display: no tray, like any refusal.
        #[cfg(target_os = "linux")]
        if !crate::shell::init_gtk() {
            tracing::warn!("no tray icon: GTK did not start");
            return None;
        }
        let state = MenuState::of(snapshot);
        let menu = build_menu(&state);
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip(state.health))
            .with_icon(glyph(state.health))
            .build()
            .map_err(|error| tracing::warn!("no tray icon: {error}"))
            .ok()?;
        Some(Self { icon, shown: state })
    }

    /// Bring colour, tooltip and menu in line with the snapshot.
    pub fn sync(&mut self, snapshot: &Snapshot) {
        let state = MenuState::of(snapshot);
        if state == self.shown {
            return;
        }
        if state.health != self.shown.health {
            let _ = self.icon.set_icon(Some(glyph(state.health)));
            let _ = self.icon.set_tooltip(Some(tooltip(state.health)));
        }
        self.icon.set_menu(Some(Box::new(build_menu(&state))));
        self.shown = state;
    }

    /// Clicks since the last call.
    pub fn poll(&self) -> Vec<TrayAction> {
        // GPUI runs no GTK main loop, so the menu is serviced from here.
        #[cfg(target_os = "linux")]
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        let mut actions = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(action) = action_for(&event.id.0) {
                actions.push(action);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick { .. } => actions.push(TrayAction::Show),
                _ => {}
            }
        }
        actions
    }
}

fn tooltip(health: Health) -> &'static str {
    match health {
        Health::Connected => "OctoPad - connected",
        Health::Checking => "OctoPad - looking for the pad",
        Health::Off => "OctoPad - USB released",
    }
}

/// The pad's own mark in the status colour: green connected, amber checking,
/// red off, as in the Python app's tray. The pixels are rendered from
/// `assets/tray-*.svg` ahead of time (see `assets/README.md`).
fn glyph(health: Health) -> Icon {
    const SIZE: u32 = 64;
    let rgba: &[u8] = match health {
        Health::Connected => include_bytes!("../assets/tray-connected.rgba"),
        Health::Checking => include_bytes!("../assets/tray-checking.rgba"),
        Health::Off => include_bytes!("../assets/tray-off.rgba"),
    };
    Icon::from_rgba(rgba.to_vec(), SIZE, SIZE).expect("64x64 RGBA is a valid icon")
}

fn policy_id(policy: InputLinkPolicy) -> String {
    format!("link:{}", policy.as_str())
}

fn build_menu(state: &MenuState) -> Menu {
    let menu = Menu::new();
    let _ = menu.append(&MenuItem::with_id("show", "Open OctoPad", true, None));
    let _ = menu.append(&MenuItem::with_id(
        "cheatsheet",
        "Show cheat sheet",
        true,
        None,
    ));
    let _ = menu.append(&MenuItem::with_id(
        "save",
        if state.dirty { "Save changes" } else { "Save" },
        true,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());

    let links = Submenu::new("Input link", true);
    for (policy, label) in [
        (InputLinkPolicy::Auto, "Automatic"),
        (InputLinkPolicy::Wired, "USB only"),
        (InputLinkPolicy::Bluetooth, "Bluetooth only"),
    ] {
        let _ = links.append(&CheckMenuItem::with_id(
            policy_id(policy),
            label,
            true,
            state.policy == policy,
            None,
        ));
    }
    let _ = menu.append(&links);

    let presets = Submenu::new("Presets", true);
    for (id, name, _) in BUILT_IN_PRESETS {
        let _ = presets.append(&MenuItem::with_id(
            format!("builtin:{id}"),
            name,
            true,
            None,
        ));
    }
    if !state.presets.is_empty() {
        let _ = presets.append(&PredefinedMenuItem::separator());
        for name in &state.presets {
            let _ = presets.append(&MenuItem::with_id(format!("user:{name}"), name, true, None));
        }
    }
    let _ = menu.append(&presets);
    let _ = menu.append(&PredefinedMenuItem::separator());

    if state.usb_released {
        let _ = menu.append(&MenuItem::with_id("reconnect", "Reconnect USB", true, None));
    } else {
        let _ = menu.append(&MenuItem::with_id(
            "release",
            if state.usb_connected {
                "Release USB (for flashing)"
            } else {
                "USB not connected"
            },
            state.usb_connected,
            None,
        ));
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    if state.ha != HaHealth::NotConfigured {
        let label = match state.ha {
            HaHealth::Connected => "Home Assistant: connected",
            HaHealth::Checking => "Home Assistant: checking...",
            _ => "Home Assistant: disconnected",
        };
        let _ = menu.append(&MenuItem::with_id("ha-status", label, false, None));
        let _ = menu.append(&MenuItem::with_id(
            "ha-test",
            "Test Home Assistant",
            true,
            None,
        ));
        let _ = menu.append(&PredefinedMenuItem::separator());
    }
    let _ = menu.append(&MenuItem::with_id("quit", "Quit", true, None));
    menu
}

/// Menu item id to action. Unknown ids are ignored.
pub fn action_for(id: &str) -> Option<TrayAction> {
    Some(match id {
        "show" => TrayAction::Show,
        "cheatsheet" => TrayAction::ToggleCheatSheet,
        "quit" => TrayAction::Quit,
        "save" => TrayAction::Send(Command::Save),
        "release" => TrayAction::Send(Command::ReleaseUsb),
        "reconnect" => TrayAction::Send(Command::ReconnectUsb),
        "ha-test" => TrayAction::Send(Command::TestHaConnection),
        _ => {
            if let Some(policy) = id.strip_prefix("link:") {
                let policy = match policy {
                    "auto" => InputLinkPolicy::Auto,
                    "wired" => InputLinkPolicy::Wired,
                    "bluetooth" => InputLinkPolicy::Bluetooth,
                    _ => return None,
                };
                TrayAction::Send(Command::SetInputLink { policy })
            } else if let Some(id) = id.strip_prefix("builtin:") {
                TrayAction::Send(Command::ApplyBuiltInPreset { id: id.into() })
            } else {
                let name = id.strip_prefix("user:")?;
                TrayAction::Send(Command::ApplyUserPreset { name: name.into() })
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_map_to_the_commands_the_window_would_send() {
        assert_eq!(action_for("show"), Some(TrayAction::Show));
        assert_eq!(
            action_for("cheatsheet"),
            Some(TrayAction::ToggleCheatSheet)
        );
        assert_eq!(action_for("quit"), Some(TrayAction::Quit));
        assert_eq!(action_for("save"), Some(TrayAction::Send(Command::Save)));
        assert_eq!(
            action_for("link:wired"),
            Some(TrayAction::Send(Command::SetInputLink {
                policy: InputLinkPolicy::Wired
            }))
        );
        assert_eq!(
            action_for("user:My: Preset"),
            Some(TrayAction::Send(Command::ApplyUserPreset {
                name: "My: Preset".into()
            }))
        );
        assert_eq!(action_for("link:bogus"), None);
        assert_eq!(action_for("nope"), None);
    }

    #[test]
    fn the_home_assistant_pill_keeps_the_python_meaning() {
        let mut ha = HaState::default();
        assert_eq!(ha_label(&ha), (HaHealth::NotConfigured, "HA: not set up"));
        ha.configured = true;
        ha.checking = true;
        assert_eq!(ha_label(&ha), (HaHealth::Checking, "HA: checking..."));
        ha.checking = false;
        assert_eq!(ha_label(&ha), (HaHealth::Disconnected, "HA: disconnected"));
        ha.connected = true;
        assert_eq!(ha_label(&ha), (HaHealth::Connected, "HA: Connected"));
        assert_eq!(
            action_for("ha-test"),
            Some(TrayAction::Send(Command::TestHaConnection))
        );
    }

    #[test]
    fn health_follows_the_links_and_the_release_flag() {
        let mut snapshot = Snapshot::default();
        assert_eq!(health(&snapshot), Health::Checking);
        snapshot.usb_released = true;
        assert_eq!(health(&snapshot), Health::Off);
        snapshot.ble.connected = true;
        assert_eq!(health(&snapshot), Health::Connected);
    }
}
