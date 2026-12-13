//! Byte-level links to the pad. The worker only sees lines.

pub mod ble;
pub mod framing;
pub mod manager;
pub mod serial;

#[cfg(test)]
pub mod fake;

use std::time::Duration;

/// A line-oriented link (USB serial or BLE).
pub trait Link: Send {
    fn write_line(&mut self, line: &str) -> Result<(), TransportError>;
    /// Blocking read with timeout; `None` means "nothing yet".
    fn next_line(&mut self, timeout: Duration) -> Result<Option<String>, TransportError>;
    fn is_open(&self) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("link is closed")]
    Closed,
    #[error("{0}")]
    Io(String),
}
