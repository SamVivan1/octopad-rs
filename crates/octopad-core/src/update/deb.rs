//! Install the downloaded `.deb` on Debian and Ubuntu: `apt-get` as root behind
//! the system's own password dialog (`pkexec`), then start the new version once
//! this one has quit.

use std::path::Path;
use std::process::{Command, Stdio};

/// Where the package puts the app. A copy anywhere else came from the archive.
const PACKAGED: &str = "/usr/bin/octopad";
/// Earlier releases installed the binary as `octopad-app`. Keep recognizing it
/// so in-place upgrades from 0.1.x work smoothly.
const LEGACY_PACKAGED: &str = "/usr/bin/octopad-app";

pub fn install(deb: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not find this app: {e}"))?;
    if !is_packaged(&exe) {
        return Err(
            "this copy was not installed from the .deb: get the new version from the release page"
                .into(),
        );
    }
    let output = Command::new("pkexec")
        .args(arguments(deb))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not start the installer: pkexec: {e}"))?;
    outcome(
        output.status.code(),
        &String::from_utf8_lossy(&output.stderr),
    )?;
    start_after_quit().map_err(|e| format!("installed, quit and open OctoPad to use it: {e}"))
}

/// The running file, also after dpkg replaced it: Linux then adds " (deleted)".
fn is_packaged(exe: &Path) -> bool {
    let path = exe.to_string_lossy();
    let trimmed = path.trim_end_matches(" (deleted)");
    trimmed == PACKAGED || trimmed == LEGACY_PACKAGED
}

/// What `pkexec` runs. The full path, because pkexec would search the user's
/// own `PATH`.
fn arguments(deb: &Path) -> Vec<String> {
    [
        "/usr/bin/apt-get",
        "--yes",
        // Wait for a background system update instead of failing at once.
        "--option=DPkg::Lock::Timeout=60",
        "install",
    ]
    .into_iter()
    .map(String::from)
    .chain([deb.to_string_lossy().into_owned()])
    .collect()
}

fn outcome(code: Option<i32>, stderr: &str) -> Result<(), String> {
    match code {
        Some(0) => return Ok(()),
        // pkexec: the password dialog was dismissed.
        Some(126) => return Err("the update was not authorised".into()),
        _ => {}
    }
    let lines = || stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let why = lines()
        .find_map(|line| line.strip_prefix("E: "))
        .or_else(|| lines().next_back());
    Err(match why {
        Some(why) => format!("the installer failed: {why}"),
        None => "the installer failed without a message".into(),
    })
}

/// The single-instance lock would turn an earlier start away, so wait for this
/// process to end first.
fn start_after_quit() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    Command::new("/bin/sh")
        .args([
            "-c",
            "tail --pid=\"$1\" -f /dev/null; exec \"$2\"",
            "sh",
            &std::process::id().to_string(),
            PACKAGED,
        ])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_packaged_copy_is_updated() {
        assert!(is_packaged(Path::new("/usr/bin/octopad")));
        // Linux names a running file this way once dpkg has replaced it.
        assert!(is_packaged(Path::new("/usr/bin/octopad (deleted)")));
        assert!(is_packaged(Path::new("/usr/bin/octopad-app")));
        assert!(is_packaged(Path::new("/usr/bin/octopad-app (deleted)")));
        assert!(!is_packaged(Path::new("/home/u/.local/bin/octopad")));
        assert!(!is_packaged(Path::new("/home/u/.local/bin/octopad-app")));
    }

    #[test]
    fn root_runs_only_apt_get_by_its_full_path_on_the_download() {
        let argv = arguments(Path::new("/tmp/x/octopad_0.2.0_amd64.deb"));
        assert_eq!(argv[0], "/usr/bin/apt-get");
        assert!(argv.contains(&"--yes".to_string()));
        assert_eq!(
            argv[argv.len() - 2..],
            ["install", "/tmp/x/octopad_0.2.0_amd64.deb"]
        );
    }

    #[test]
    fn a_failed_install_says_why() {
        assert_eq!(outcome(Some(0), "W: a warning"), Ok(()));
        assert_eq!(
            outcome(Some(126), ""),
            Err("the update was not authorised".into())
        );
        assert_eq!(
            outcome(Some(100), "W: old\nE: Could not get lock\nN: a note\n"),
            Err("the installer failed: Could not get lock".into())
        );
        assert_eq!(
            outcome(Some(127), "Error executing command: Not authorized\n"),
            Err("the installer failed: Error executing command: Not authorized".into())
        );
        assert_eq!(
            outcome(None, ""),
            Err("the installer failed without a message".into())
        );
    }
}
