//! Firmware upload over the pad's OTA GATT service, ported from
//! `octopad_update/ota.py`. The protocol is generic over [`OtaLink`] so the
//! Bluetooth session and the tests share one implementation.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// `OTA control` characteristic (`…0004`); `OTA data` is `…0005`.
pub const OTA_CTRL_UUID: &str = "6f63746f-7061-4430-8001-000000000004";
pub const OTA_DATA_UUID: &str = "6f63746f-7061-4430-8001-000000000005";
const END_TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OtaError {
    /// The pad answered with an error code (`SIZE`, `SIG`, `TIMEOUT`, ...).
    Refused(String),
    Cancelled,
    /// The pad did not finish committing in time.
    Timeout,
    /// The Bluetooth link failed while writing or before the first answer.
    Link(String),
    /// Anything else, already worded for the user.
    Failed(String),
}

impl std::fmt::Display for OtaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(code) => write!(f, "the pad refused the update ({code})"),
            Self::Cancelled => f.write_str("Update cancelled"),
            Self::Timeout => f.write_str("the pad refused the update (TIMEOUT)"),
            Self::Link(text) => write!(f, "the Bluetooth link failed: {text}"),
            Self::Failed(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for OtaError {}

/// The three operations the protocol needs from a connection.
#[allow(async_fn_in_trait)]
pub trait OtaLink {
    async fn write_control(&mut self, text: &str) -> Result<(), String>;
    async fn read_control(&mut self) -> Result<String, String>;
    async fn write_data(&mut self, bytes: &[u8]) -> Result<(), String>;
    async fn sleep(&mut self, time: Duration);
}

pub fn begin_command(
    version: &str,
    size: u64,
    sha256: &str,
    key_id: &str,
    signature: &[u8],
) -> String {
    format!(
        "BEGIN {size} {sha256} {version} {key_id} {}",
        STANDARD.encode(signature)
    )
}

/// Bytes per data write for a link with `mtu`: 20 to 512. The Python app caps
/// at 514, but one attribute value cannot be longer than 512 bytes: on a link
/// that negotiated 517 the pad answers ATT "invalid length" (0x0D) to a
/// 514-byte write, seen on a real pad (M8-09).
pub fn chunk_size(mtu: u64) -> usize {
    (mtu.saturating_sub(3)).clamp(20, 512) as usize
}

fn parse_status(text: &str) -> (&str, Option<u64>) {
    let (head, tail) = text.split_once(':').unwrap_or((text, ""));
    let number = (!tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
        .then(|| tail.parse().ok())
        .flatten();
    (head, number)
}

/// The code of an error status, or the status itself.
fn code(status: &str) -> String {
    match status.split_once(':') {
        Some(("ERR", tail)) => tail.to_string(),
        _ => status.to_string(),
    }
}

fn link(text: String) -> OtaError {
    OtaError::Link(text)
}

async fn await_commit<L: OtaLink>(pad: &mut L) -> Result<(), OtaError> {
    let deadline = Instant::now() + END_TIMEOUT;
    loop {
        let status = match pad.read_control().await {
            Ok(status) => status,
            // The pad restarts right after committing. The caller confirms the
            // result by the version the pad reports next.
            Err(_) => return Ok(()),
        };
        if status == "OK" {
            return Ok(());
        }
        if status.starts_with("ERR:") || status == "ABORTED" {
            return Err(OtaError::Refused(code(&status)));
        }
        if Instant::now() >= deadline {
            return Err(OtaError::Timeout);
        }
        pad.sleep(POLL).await;
    }
}

async fn transfer<L: OtaLink>(
    pad: &mut L,
    mtu: u64,
    begin: &str,
    size: u64,
    path: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), OtaError> {
    pad.write_control(begin).await.map_err(link)?;
    let status = pad.read_control().await.map_err(link)?;
    if status != "READY" {
        return Err(OtaError::Refused(code(&status)));
    }
    let mut file = File::open(path).map_err(|e| link(e.to_string()))?;
    let chunk = chunk_size(mtu);
    let mut block = vec![0u8; chunk];
    let mut sent = 0u64;
    while sent < size {
        if cancel.load(Ordering::Relaxed) {
            return Err(OtaError::Cancelled);
        }
        let want = chunk.min((size - sent) as usize);
        let read = file
            .read(&mut block[..want])
            .map_err(|e| link(e.to_string()))?;
        if read == 0 {
            return Err(OtaError::Refused("SIZE".into()));
        }
        pad.write_data(&block[..read]).await.map_err(link)?;
        sent += read as u64;
        on_progress(sent, size);
    }
    pad.write_control("END").await.map_err(link)?;
    await_commit(pad).await
}

/// Upload `path` (`size` bytes) to the pad. Any failure after `BEGIN` sends
/// `ABORT`; if the link is gone the pad times out on its own.
#[allow(clippy::too_many_arguments)]
pub async fn upload<L: OtaLink>(
    pad: &mut L,
    version: &str,
    size: u64,
    sha256: &str,
    key_id: &str,
    signature: &[u8],
    path: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), OtaError> {
    pad.write_control("MTU").await.map_err(link)?;
    let answer = pad.read_control().await.map_err(link)?;
    let mtu = match parse_status(&answer) {
        ("MTU", Some(mtu)) => mtu,
        _ => return Err(OtaError::Refused("MTU".into())),
    };
    let begin = begin_command(version, size, sha256, key_id, signature);
    let result = transfer(pad, mtu, &begin, size, path, on_progress, cancel).await;
    if result.is_err() {
        let _ = pad.write_control("ABORT").await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Fake {
        replies: VecDeque<Result<String, String>>,
        control: Vec<String>,
        data: Vec<Vec<u8>>,
        fail_data_after: Option<usize>,
    }

    impl OtaLink for Fake {
        async fn write_control(&mut self, text: &str) -> Result<(), String> {
            self.control.push(text.to_string());
            Ok(())
        }
        async fn read_control(&mut self) -> Result<String, String> {
            self.replies
                .pop_front()
                .unwrap_or(Err("link closed".into()))
        }
        async fn write_data(&mut self, bytes: &[u8]) -> Result<(), String> {
            if self.fail_data_after == Some(self.data.len()) {
                return Err("link lost".into());
            }
            self.data.push(bytes.to_vec());
            Ok(())
        }
        async fn sleep(&mut self, _: Duration) {}
    }

    fn pad(replies: &[&str]) -> Fake {
        Fake {
            replies: replies.iter().map(|r| Ok(r.to_string())).collect(),
            ..Fake::default()
        }
    }

    fn run(
        pad: &mut Fake,
        image: &[u8],
        cancel: &AtomicBool,
    ) -> (Result<(), OtaError>, Vec<(u64, u64)>) {
        let dir = crate::update::download::fresh_dir().unwrap();
        let path = dir.join("fw.bin");
        std::fs::write(&path, image).unwrap();
        let mut seen = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(upload(
            pad,
            "0.9.0",
            image.len() as u64,
            "ab",
            "fw-1",
            &[0, 1, 2],
            &path,
            &mut |d, t| seen.push((d, t)),
            cancel,
        ));
        let _ = std::fs::remove_dir_all(dir);
        (result, seen)
    }

    #[test]
    fn chunk_size_follows_the_mtu_within_limits() {
        assert_eq!(chunk_size(23), 20);
        assert_eq!(chunk_size(100), 97);
        assert_eq!(chunk_size(1000), 512);
        assert_eq!(chunk_size(0), 20);
    }

    #[test]
    fn begin_carries_every_field_in_order() {
        assert_eq!(
            begin_command("0.9.0", 10, "ab", "fw-1", &[0, 1, 2]),
            "BEGIN 10 ab 0.9.0 fw-1 AAEC"
        );
    }

    #[test]
    fn a_clean_upload_sends_the_image_in_mtu_sized_pieces() {
        let image: Vec<u8> = (0..100).collect();
        let mut fake = pad(&["MTU:43", "READY", "OK"]);
        let (result, seen) = run(&mut fake, &image, &AtomicBool::new(false));
        result.unwrap();
        assert_eq!(fake.control, ["MTU", "BEGIN 100 ab 0.9.0 fw-1 AAEC", "END"]);
        assert_eq!(
            fake.data.iter().map(Vec::len).collect::<Vec<_>>(),
            [40, 40, 20]
        );
        assert_eq!(fake.data.concat(), image);
        assert_eq!(seen.last(), Some(&(100, 100)));
    }

    #[test]
    fn the_pad_dropping_off_after_end_counts_as_a_commit() {
        let mut fake = pad(&["MTU:43", "READY"]);
        let (result, _) = run(&mut fake, &[1, 2, 3], &AtomicBool::new(false));
        result.unwrap();
    }

    #[test]
    fn a_refusal_surfaces_its_code_and_aborts() {
        let mut fake = pad(&["MTU:43", "ERR:SIG"]);
        let (result, _) = run(&mut fake, &[1, 2, 3], &AtomicBool::new(false));
        assert_eq!(result, Err(OtaError::Refused("SIG".into())));
        assert_eq!(
            result.unwrap_err().to_string(),
            "the pad refused the update (SIG)"
        );
        assert_eq!(fake.control.last().map(String::as_str), Some("ABORT"));
        assert!(fake.data.is_empty());
    }

    #[test]
    fn an_error_while_committing_is_reported() {
        let mut fake = pad(&["MTU:43", "READY", "BUSY", "ERR:FLASH"]);
        let (result, _) = run(&mut fake, &[1], &AtomicBool::new(false));
        assert_eq!(result, Err(OtaError::Refused("FLASH".into())));
    }

    #[test]
    fn a_bad_mtu_answer_stops_before_begin() {
        let mut fake = pad(&["HELLO"]);
        let (result, _) = run(&mut fake, &[1], &AtomicBool::new(false));
        assert_eq!(result, Err(OtaError::Refused("MTU".into())));
        assert_eq!(fake.control, ["MTU"], "nothing begun, nothing to abort");
    }

    #[test]
    fn cancelling_aborts_the_transfer() {
        let mut fake = pad(&["MTU:43", "READY"]);
        let (result, _) = run(&mut fake, &[1; 100], &AtomicBool::new(true));
        assert_eq!(result, Err(OtaError::Cancelled));
        assert_eq!(fake.control.last().map(String::as_str), Some("ABORT"));
        assert!(fake.data.is_empty());
    }

    #[test]
    fn a_link_lost_mid_transfer_is_reported_and_aborted() {
        let mut fake = pad(&["MTU:43", "READY"]);
        fake.fail_data_after = Some(1);
        let (result, _) = run(&mut fake, &[1; 100], &AtomicBool::new(false));
        assert_eq!(result, Err(OtaError::Link("link lost".into())));
        assert_eq!(fake.control.last().map(String::as_str), Some("ABORT"));
    }

    #[test]
    fn a_short_file_is_a_size_error() {
        let dir = crate::update::download::fresh_dir().unwrap();
        let path = dir.join("fw.bin");
        std::fs::write(&path, [1, 2]).unwrap();
        let mut fake = pad(&["MTU:43", "READY"]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let result = runtime.block_on(upload(
            &mut fake,
            "0.9.0",
            10,
            "ab",
            "k",
            &[],
            &path,
            &mut |_, _| {},
            &AtomicBool::new(false),
        ));
        assert_eq!(result, Err(OtaError::Refused("SIZE".into())));
        let _ = std::fs::remove_dir_all(dir);
    }
}
