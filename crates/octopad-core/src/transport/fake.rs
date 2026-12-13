//! Scripted link for tests.

use std::collections::VecDeque;
use std::time::Duration;

use super::{Link, TransportError};

#[derive(Default)]
pub struct FakeLink {
    pub written: Vec<String>,
    pub replies: VecDeque<String>,
}

impl FakeLink {
    pub fn replying(lines: &[&str]) -> Self {
        Self {
            written: Vec::new(),
            replies: lines.iter().map(|line| (*line).to_string()).collect(),
        }
    }
}

impl Link for FakeLink {
    fn write_line(&mut self, line: &str) -> Result<(), TransportError> {
        self.written.push(line.to_string());
        Ok(())
    }

    fn next_line(&mut self, _timeout: Duration) -> Result<Option<String>, TransportError> {
        Ok(self.replies.pop_front())
    }

    fn is_open(&self) -> bool {
        true
    }
}
