//! One-off notifications the core sends to the UI.
//!
//! State lives in [`crate::Snapshot`]; events are the things that happen once
//! (a line from the pad, a save result, an error the user must see) and must
//! not be rebuilt on every render.

use serde::{Deserialize, Serialize};

use crate::config::ModeId;
use crate::protocol::{ButtonEvent, TransportLink};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// A line the pad sent.
    In,
    /// A command the application sent.
    Out,
    /// A message produced by the application itself.
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HudKind {
    Action,
    Layer,
    Host,
    Preset,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
    /// A line for the serial console.
    Console { direction: Direction, line: String },
    /// A short message the UI shows as a toast.
    Toast { level: Level, message: String },
    /// A transient on-screen HUD notification (OSD pill or layer cheat-sheet).
    Hud {
        kind: HudKind,
        title: String,
        detail: String,
        #[serde(default)]
        mode: Option<ModeId>,
        /// Optional action kind or preset ID (e.g. `mic_toggle_mute`, `media:PLAY_PAUSE`)
        /// so the UI can pick a matching semantic icon.
        #[serde(default)]
        action: Option<String>,
    },
    /// An operation failed; the UI may show it in a dialog instead of a toast.
    Failed { message: String },
    /// A command the core recognises but this build does not serve yet.
    Unsupported { command: String },
    /// The current profile, serialised, for the UI to save wherever it likes.
    ProfileExported { text: String },
    /// A physical press that passed link arbitration and must run once.
    ButtonPressed {
        link: TransportLink,
        press: ButtonEvent,
    },
    /// The user asked to quit (tray menu, window close).
    Quit,
}

impl Event {
    pub fn toast(level: Level, message: impl Into<String>) -> Self {
        Self::Toast {
            level,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }

    pub fn console(direction: Direction, line: impl Into<String>) -> Self {
        Self::Console {
            direction,
            line: line.into(),
        }
    }

    pub fn hud(
        kind: HudKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        mode: Option<ModeId>,
    ) -> Self {
        Self::hud_with_action(kind, title, detail, mode, None)
    }

    pub fn hud_with_action(
        kind: HudKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        mode: Option<ModeId>,
        action: Option<String>,
    ) -> Self {
        Self::Hud {
            kind,
            title: title.into(),
            detail: detail.into(),
            mode,
            action,
        }
    }
}
