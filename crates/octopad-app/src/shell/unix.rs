//! Single instance on Linux and other Unix systems: a socket in the user's
//! runtime folder. The first launch listens on it; a second launch connects,
//! which tells the first to show its window, and exits. A socket left behind by
//! a crash refuses the connection and is replaced.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use super::single::{Guard, Role, WakeKind};

/// Owns the socket file; removes it on drop.
pub struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `$XDG_RUNTIME_DIR` (private to the user), else the temp folder.
fn socket_path(name: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    let file = if dir == std::env::temp_dir() {
        format!("{name}-{user}.sock")
    } else {
        format!("{name}.sock")
    };
    dir.join(file)
}

fn first(path: &Path, listener: UnixListener) -> Role {
    let (sender, wake) = channel();
    std::thread::Builder::new()
        .name("octopad-single".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                let mut buf = [0u8; 32];
                let n = stream.read(&mut buf).unwrap_or(0);
                let msg = std::str::from_utf8(&buf[..n]).unwrap_or("").trim();
                let kind = if msg == "cheatsheet" {
                    WakeKind::ToggleCheatSheet
                } else {
                    WakeKind::Show
                };
                if sender.send(kind).is_err() {
                    return;
                }
            }
        })
        .ok();
    Role::First {
        guard: Guard(Held(path.to_path_buf())),
        wake,
    }
}

pub fn acquire(name: &str, request: WakeKind) -> Role {
    acquire_at(&socket_path(name), request)
}

fn acquire_at(path: &Path, request: WakeKind) -> Role {
    let payload: &[u8] = match request {
        WakeKind::Show => b"show",
        WakeKind::ToggleCheatSheet => b"cheatsheet",
    };
    for _ in 0..2 {
        match UnixListener::bind(path) {
            Ok(listener) => return first(path, listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                if let Ok(mut stream) = UnixStream::connect(path) {
                    let _ = stream.write_all(payload);
                    return Role::Second;
                }
                // Nobody answers: a stale file from a crashed run.
                let _ = std::fs::remove_file(path);
            }
            // No socket possible (read-only folder, odd filesystem): do not
            // refuse to start, just lose the single-instance check.
            Err(_) => break,
        }
    }
    let (_sender, wake) = channel();
    Role::First {
        guard: Guard(Held(PathBuf::new())),
        wake,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("octopad-test-{tag}-{}.sock", std::process::id()))
    }

    #[test]
    fn a_second_launch_wakes_the_first_and_is_told_to_exit() {
        let socket = path("wake");
        let Role::First { guard, wake } = acquire_at(&socket, WakeKind::Show) else {
            panic!("the first launch must be first");
        };
        assert!(wake.try_recv().is_err());
        assert!(matches!(acquire_at(&socket, WakeKind::Show), Role::Second));
        assert_eq!(
            wake.recv_timeout(Duration::from_secs(2)).expect("woken"),
            WakeKind::Show
        );
        drop(guard);
        assert!(!socket.exists(), "the socket goes with the first instance");
    }

    #[test]
    fn a_second_launch_can_toggle_the_cheat_sheet() {
        let socket = path("cheatsheet");
        let Role::First { guard, wake } = acquire_at(&socket, WakeKind::Show) else {
            panic!("the first launch must be first");
        };
        assert!(matches!(
            acquire_at(&socket, WakeKind::ToggleCheatSheet),
            Role::Second
        ));
        assert_eq!(
            wake.recv_timeout(Duration::from_secs(2)).expect("woken"),
            WakeKind::ToggleCheatSheet
        );
        drop(guard);
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let socket = path("stale");
        // Bind and leak the file without a listener behind it.
        drop(UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let Role::First { guard, .. } = acquire_at(&socket, WakeKind::Show) else {
            panic!("a dead socket must not block the launch");
        };
        drop(guard);
    }
}
