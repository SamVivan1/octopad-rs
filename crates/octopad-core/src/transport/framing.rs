//! Newline framing shared by every byte-stream transport.

use std::collections::VecDeque;

/// The firmware drops host lines longer than this.
pub const MAX_LINE_BYTES: usize = 200;
/// A pad that never sends `\n` must not grow the buffer without bound.
const MAX_PENDING_BYTES: usize = 4096;

#[derive(Default)]
pub struct LineFramer {
    pending: Vec<u8>,
    ready: VecDeque<String>,
}

impl LineFramer {
    pub fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                let text = String::from_utf8_lossy(&self.pending);
                let line = text.trim_end_matches('\r').trim();
                if !line.is_empty() {
                    self.ready.push_back(line.to_string());
                }
                self.pending.clear();
            } else if self.pending.len() < MAX_PENDING_BYTES {
                self.pending.push(byte);
            }
        }
    }

    pub fn pop(&mut self) -> Option<String> {
        self.ready.pop_front()
    }
}

/// Encode a host line, or `None` when the firmware would drop it.
pub fn encode_line(line: &str) -> Option<Vec<u8>> {
    let line = line.trim();
    if line.is_empty() || line.len() > MAX_LINE_BYTES || line.contains(['\n', '\r']) {
        return None;
    }
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\n');
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(framer: &mut LineFramer) -> Vec<String> {
        std::iter::from_fn(|| framer.pop()).collect()
    }

    #[test]
    fn splits_on_newline_and_strips_cr() {
        let mut f = LineFramer::default();
        f.push(b"HELLO:OCTOPAD:A:v1\r\nINFO:x\n");
        assert_eq!(drain(&mut f), ["HELLO:OCTOPAD:A:v1", "INFO:x"]);
    }

    #[test]
    fn line_split_across_reads_is_joined() {
        let mut f = LineFramer::default();
        f.push(b"[DESKTOP] Bu");
        assert!(f.pop().is_none());
        f.push(b"tton 1 -> SINGLE\n");
        assert_eq!(drain(&mut f), ["[DESKTOP] Button 1 -> SINGLE"]);
    }

    #[test]
    fn invalid_utf8_is_lossy_and_blank_lines_vanish() {
        let mut f = LineFramer::default();
        f.push(b"a\xffb\n\r\n\n");
        assert_eq!(drain(&mut f), ["a\u{fffd}b"]);
    }

    #[test]
    fn runaway_line_is_capped() {
        let mut f = LineFramer::default();
        f.push(&vec![b'x'; 10_000]);
        f.push(b"\n");
        assert_eq!(drain(&mut f)[0].len(), MAX_PENDING_BYTES);
    }

    #[test]
    fn host_lines_obey_the_firmware_limit() {
        assert_eq!(encode_line(" WHO "), Some(b"WHO\n".to_vec()));
        assert!(encode_line(&"a".repeat(MAX_LINE_BYTES)).is_some());
        assert!(encode_line(&"a".repeat(MAX_LINE_BYTES + 1)).is_none());
        assert!(encode_line("A\nB").is_none());
        assert!(encode_line("  ").is_none());
    }
}
