//! One-off notifications the core sends to the UI.
//!
//! State lives in [`crate::Snapshot`]; events are the things that happen once
//! (a line from the pad, a save result, an error the user must see) and must
//! not be rebuilt on every render.

use serde::{Deserialize, Serialize};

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
    /// A line for the serial console.
    Console { direction: Direction, line: String },
    /// A short message the UI shows as a toast.
    Toast { level: Level, message: String },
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
}
