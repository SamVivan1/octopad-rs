//! Running the desktop's own tools. Everything the Linux platform does goes
//! through [`Runner`], so tests never start a process.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(6);

/// What a finished tool said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub ok: bool,
    pub stdout: String,
    /// On failure: the first line of stderr (else stdout), else `<tool> exit N`.
    pub detail: String,
}

pub trait Runner: Send {
    /// Is `program` on `PATH`?
    fn has(&self, program: &str) -> bool;
    /// Run to completion (6 s limit). `Err` when it cannot start or hangs.
    fn run(&self, argv: &[&str]) -> Result<Output, String>;
    /// Write `input` to `argv`'s stdin with stdout/stderr redirected to null
    /// so clipboard daemons (`wl-copy`, `xclip`) do not hang on inherited pipes.
    fn run_stdin_detached(&self, argv: &[&str], input: &str) -> Result<(), String>;
    /// Start and forget, in its own session so closing OctoPad does not kill it.
    fn spawn(&self, argv: &[&str]) -> Result<(), String>;
    /// `bash -c script`, detached.
    fn shell(&self, script: &str) -> Result<(), String>;
}

pub struct SystemRunner;

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

fn detach(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

/// Wait for a child on a helper thread so it never becomes a zombie.
fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

impl Runner for SystemRunner {
    fn has(&self, program: &str) -> bool {
        on_path(program).is_some()
    }

    fn run(&self, argv: &[&str]) -> Result<Output, String> {
        let (program, args) = argv.split_first().ok_or("no command")?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => format!("{program} not found"),
                _ => error.to_string(),
            })?;
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(_) => break,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program} timed out"));
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let detail = if out.status.success() {
            String::new()
        } else {
            let text = if stderr.trim().is_empty() {
                &stdout
            } else {
                &stderr
            };
            text.trim()
                .lines()
                .next()
                .map(str::to_string)
                .unwrap_or_else(|| format!("{program} exit {}", out.status.code().unwrap_or(-1)))
        };
        Ok(Output {
            ok: out.status.success(),
            stdout,
            detail,
        })
    }

    fn run_stdin_detached(&self, argv: &[&str], input: &str) -> Result<(), String> {
        use std::io::Write;
        let (program, args) = argv.split_first().ok_or("no command")?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => format!("{program} not found"),
                _ => error.to_string(),
            })?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(input.as_bytes())
                .map_err(|error| error.to_string())?;
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(status) if status.success() => return Ok(()),
                Some(status) => {
                    return Err(format!("{program} exit {}", status.code().unwrap_or(-1)));
                }
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program} timed out"));
                }
                None => std::thread::sleep(Duration::from_millis(15)),
            }
        }
    }

    fn spawn(&self, argv: &[&str]) -> Result<(), String> {
        let (program, args) = argv.split_first().ok_or("no command")?;
        let mut command = Command::new(program);
        command.args(args);
        detach(&mut command);
        command.spawn().map(reap).map_err(|e| e.to_string())
    }

    fn shell(&self, script: &str) -> Result<(), String> {
        let mut command = Command::new("/bin/bash");
        command.arg("-c").arg(script);
        detach(&mut command);
        command.spawn().map(reap).map_err(|e| e.to_string())
    }
}
