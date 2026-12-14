//! USB flashing: the recovery path, and the only one for firmware without OTA
//! (ADR 0008). The external `esptool` is driven with exactly the arguments the
//! Python updater uses (`octopad_update/usb.py`), so both write the same bytes.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::transport::serial::{ESPRESSIF_VID, PortInfo};

const TIMEOUT: Duration = Duration::from_secs(300);
/// A blank `otadata` partition (8 KiB of 0xFF), written at `0xe000`: after a
/// wireless update the pad boots the second slot and would ignore a new image
/// in the first one.
const OTADATA_SIZE: usize = 0x2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbError(pub String);

impl std::fmt::Display for UsbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsbError {}

/// What a finished flasher process left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub success: bool,
    /// stderr, else stdout.
    pub output: String,
}

/// Runs the flasher; a fake in tests.
pub trait Flasher: Send + Sync {
    /// `Err` when the process could not run or timed out.
    fn run(&self, argv: &[String]) -> Result<Outcome, String>;
}

/// Spawns the real process, with a time limit and no console window.
pub struct ProcessFlasher;

impl Flasher for ProcessFlasher {
    fn run(&self, argv: &[String]) -> Result<Outcome, String> {
        let (program, args) = argv.split_first().ok_or("no flasher command")?;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(_) => break,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timed out".into());
                }
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let (stderr, stdout) = (text(&output.stderr), text(&output.stdout));
        Ok(Outcome {
            success: output.status.success(),
            output: if stderr.is_empty() { stdout } else { stderr },
        })
    }
}

/// The first `esptool` on `PATH` (or named by `OCTOPAD_ESPTOOL`).
pub fn find_esptool() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("OCTOPAD_ESPTOOL") {
        let path = PathBuf::from(custom);
        return path.is_file().then_some(path);
    }
    let names: &[&str] = if cfg!(windows) {
        &["esptool.exe", "esptool.cmd", "esptool.py"]
    } else {
        &["esptool", "esptool.py"]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Serial port of the remembered pad, even one that no longer answers, else
/// `None`. Only that board is ever written: other ESP32-C3 boards look
/// identical to esptool.
pub fn pad_port(id_file: &Path, ports: &[PortInfo]) -> Option<String> {
    let remembered = std::fs::read_to_string(id_file).ok()?;
    let remembered = remembered.trim();
    if remembered.is_empty() {
        return None;
    }
    ports
        .iter()
        .find(|p| p.vid == Some(ESPRESSIF_VID) && p.serial.as_deref() == Some(remembered))
        .map(|p| p.name.clone())
}

/// The esptool arguments after the program name.
pub fn write_args(port: &str, otadata: &Path, image: &Path) -> Vec<String> {
    [
        "--chip",
        "esp32c3",
        "--port",
        port,
        "write_flash",
        "0xe000",
        &otadata.to_string_lossy(),
        "0x10000",
        &image.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Write `image` to the first app slot and boot from it. `release(true)` must
/// free the pad's serial port before the flash and `release(false)` take it
/// back afterwards, also when the flash fails.
pub fn flash(
    flasher: &dyn Flasher,
    esptool: &Path,
    port: &str,
    image: &Path,
    release: &dyn Fn(bool),
    on_progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), UsbError> {
    if cancel.load(Ordering::Relaxed) {
        // esptool cannot stop halfway, so a cancel only counts before it starts.
        return Err(UsbError("flashing was cancelled".into()));
    }
    on_progress(0.0);
    let folder = super::download::fresh_dir()
        .map_err(|e| UsbError(format!("could not run esptool: {e}")))?;
    let blank = folder.join("otadata.bin");
    let written = std::fs::write(&blank, vec![0xFFu8; OTADATA_SIZE]);
    let result = match written {
        Err(e) => Err(UsbError(format!("could not run esptool: {e}"))),
        Ok(()) => {
            release(true);
            let mut argv = vec![esptool.to_string_lossy().into_owned()];
            argv.extend(write_args(port, &blank, image));
            let ran = flasher.run(&argv);
            release(false);
            match ran {
                Err(e) => Err(UsbError(format!("could not run esptool: {e}"))),
                Ok(outcome) if !outcome.success => {
                    let tail: String = {
                        let chars: Vec<char> = outcome.output.chars().collect();
                        chars[chars.len().saturating_sub(400)..].iter().collect()
                    };
                    Err(UsbError(format!("flashing failed: {tail}")))
                }
                Ok(_) => Ok(()),
            }
        }
    };
    let _ = std::fs::remove_dir_all(&folder);
    if result.is_ok() {
        on_progress(1.0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;

    struct Fake {
        outcome: Result<Outcome, String>,
        argv: Mutex<Vec<String>>,
        otadata: Mutex<Vec<u8>>,
    }

    impl Fake {
        fn new(outcome: Result<Outcome, String>) -> Self {
            Self {
                outcome,
                argv: Mutex::default(),
                otadata: Mutex::default(),
            }
        }
    }

    impl Flasher for Fake {
        fn run(&self, argv: &[String]) -> Result<Outcome, String> {
            *self.argv.lock().unwrap() = argv.to_vec();
            // argv[7] is the otadata file, which must exist while esptool runs.
            *self.otadata.lock().unwrap() = std::fs::read(&argv[7]).unwrap_or_default();
            self.outcome.clone()
        }
    }

    fn port(name: &str, vid: u16, serial: &str) -> PortInfo {
        PortInfo {
            name: name.into(),
            vid: Some(vid),
            serial: Some(serial.into()),
        }
    }

    #[test]
    fn only_the_remembered_espressif_board_is_a_target() {
        let dir = crate::update::download::fresh_dir().unwrap();
        let file = dir.join("pad_usb_serial");
        let ports = [
            port("COM3", ESPRESSIF_VID, "AA:BB"),
            port("COM4", ESPRESSIF_VID, "CC:DD"),
            port("COM5", 0x1234, "CC:DD"),
        ];
        assert_eq!(pad_port(&file, &ports), None, "nothing remembered");
        std::fs::write(&file, "CC:DD\n").unwrap();
        assert_eq!(pad_port(&file, &ports), Some("COM4".into()));
        std::fs::write(&file, "ZZ").unwrap();
        assert_eq!(pad_port(&file, &ports), None, "unknown board");
        std::fs::write(&file, "  ").unwrap();
        assert_eq!(pad_port(&file, &ports), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn flash_with(fake: &Fake, cancel: bool) -> (Result<(), UsbError>, Vec<bool>, Vec<f32>) {
        let held = RefCell::new(Vec::new());
        let mut progress = Vec::new();
        let result = flash(
            fake,
            Path::new("esptool"),
            "COM4",
            Path::new("fw.bin"),
            &|hold| held.borrow_mut().push(hold),
            &mut |p| progress.push(p),
            &AtomicBool::new(cancel),
        );
        (result, held.into_inner(), progress)
    }

    #[test]
    fn the_command_matches_the_python_updater() {
        let fake = Fake::new(Ok(Outcome {
            success: true,
            output: String::new(),
        }));
        let (result, held, progress) = flash_with(&fake, false);
        result.unwrap();
        let argv = fake.argv.lock().unwrap().clone();
        assert_eq!(argv[0], "esptool");
        assert_eq!(
            [&argv[1], &argv[2], &argv[3], &argv[4], &argv[5], &argv[6]],
            [
                "--chip",
                "esp32c3",
                "--port",
                "COM4",
                "write_flash",
                "0xe000"
            ]
        );
        assert_eq!((argv[8].as_str(), argv[9].as_str()), ("0x10000", "fw.bin"));
        assert_eq!(fake.otadata.lock().unwrap().len(), 0x2000);
        assert!(fake.otadata.lock().unwrap().iter().all(|b| *b == 0xFF));
        assert_eq!(held, [true, false]);
        assert_eq!(progress, [0.0, 1.0]);
    }

    #[test]
    fn a_failed_flash_still_gives_the_port_back_and_shows_the_tail() {
        let long = format!("{}boom", "x".repeat(1000));
        let fake = Fake::new(Ok(Outcome {
            success: false,
            output: long,
        }));
        let (result, held, progress) = flash_with(&fake, false);
        let text = result.unwrap_err().0;
        assert!(text.starts_with("flashing failed: ") && text.ends_with("boom"));
        assert_eq!(text.len(), "flashing failed: ".len() + 400);
        assert_eq!(held, [true, false]);
        assert_eq!(progress, [0.0]);
    }

    #[test]
    fn a_missing_or_hung_tool_is_reported() {
        let fake = Fake::new(Err("timed out".into()));
        let (result, held, _) = flash_with(&fake, false);
        assert_eq!(result.unwrap_err().0, "could not run esptool: timed out");
        assert_eq!(held, [true, false]);
    }

    #[test]
    fn cancelling_before_the_start_touches_nothing() {
        let fake = Fake::new(Ok(Outcome {
            success: true,
            output: String::new(),
        }));
        let (result, held, _) = flash_with(&fake, true);
        assert_eq!(result.unwrap_err().0, "flashing was cancelled");
        assert!(held.is_empty() && fake.argv.lock().unwrap().is_empty());
    }
}
