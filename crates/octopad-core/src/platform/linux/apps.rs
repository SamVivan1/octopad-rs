//! Installed applications from the XDG `.desktop` files, like
//! `linux-app/app_scanner.py`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::snapshot::AppEntry;

/// The folders the Python scanner reads, in the same order (first wins).
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    dirs.extend(
        [
            "/var/lib/flatpak/exports/share/applications",
            "/var/lib/snapd/desktop/applications",
            "/usr/share/applications",
        ]
        .map(PathBuf::from),
    );
    dirs
}

/// The fields of a visible application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
    pub name: String,
    /// `Exec` without the `%f`-style placeholders.
    pub exec: String,
    /// Optional `StartupWMClass` used for window matching when focusing.
    pub wm_class: Option<String>,
}

/// Parse a `.desktop` file; `None` for anything that is not a visible app.
pub fn parse(text: &str) -> Option<Desktop> {
    let mut in_entry = false;
    let (mut kind, mut no_display, mut name, mut exec, mut wm_class) =
        (None, false, None, None, None);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.contains('[') {
            continue; // Name[de]: only the default locale
        }
        match key {
            "Type" if kind.is_none() => kind = Some(value.to_string()),
            "NoDisplay" => no_display = value.eq_ignore_ascii_case("true"),
            "Name" if name.is_none() => name = Some(value.to_string()),
            "Exec" if exec.is_none() => exec = Some(value.to_string()),
            "StartupWMClass" if wm_class.is_none() && !value.is_empty() => {
                wm_class = Some(value.to_string());
            }
            _ => {}
        }
    }
    if kind.as_deref() != Some("Application") || no_display {
        return None;
    }
    let (name, exec) = (
        name.filter(|n| !n.is_empty())?,
        exec.filter(|e| !e.is_empty())?,
    );
    let mut clean = exec;
    for field in [
        "%f", "%F", "%u", "%U", "%d", "%D", "%n", "%N", "%i", "%c", "%k", "%v", "%m",
    ] {
        clean = clean.replace(field, "").trim().to_string();
    }
    Some(Desktop {
        name,
        exec: clean,
        wm_class,
    })
}

/// Every visible application under `dirs`, sorted by name; a file name seen in
/// an earlier folder hides the same name in a later one.
pub fn scan(dirs: &[PathBuf]) -> Vec<AppEntry> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if let Some(desktop) = parse(&String::from_utf8_lossy(&bytes)) {
                apps.push(AppEntry {
                    name: desktop.name,
                    id,
                });
            }
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// The `.desktop` file a launch target names: an existing path, else a file of
/// that name in one of `dirs`.
pub fn locate(target: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if Path::new(target).exists() {
        return Some(PathBuf::from(target));
    }
    dirs.iter()
        .map(|dir| dir.join(target))
        .find(|candidate| candidate.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "# comment\n[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\nExec=nautilus --new-window %U\nIcon=x\n[Desktop Action new]\nName=Other\nExec=other\n";

    #[test]
    fn a_visible_app_is_parsed_with_its_default_name_and_clean_exec() {
        let app = parse(GOOD).unwrap();
        assert_eq!(app.name, "Files");
        assert_eq!(app.exec, "nautilus --new-window");
        assert_eq!(app.wm_class, None);

        let with_class =
            "[Desktop Entry]\nType=Application\nName=Code\nExec=code %F\nStartupWMClass=Code\n";
        assert_eq!(parse(with_class).unwrap().wm_class.as_deref(), Some("Code"));
    }

    #[test]
    fn helpers_and_incomplete_entries_are_dropped() {
        assert!(parse("[Desktop Entry]\nType=Link\nName=A\nExec=a").is_none());
        assert!(
            parse("[Desktop Entry]\nType=Application\nNoDisplay=true\nName=A\nExec=a").is_none()
        );
        assert!(parse("[Desktop Entry]\nType=Application\nName=A").is_none());
        assert!(parse("[Desktop Entry]\nType=Application\nExec=a").is_none());
        assert!(parse("Type=Application\nName=A\nExec=a").is_none());
    }

    #[test]
    fn scan_sorts_by_name_and_the_first_folder_wins() {
        let root = crate::update::download::fresh_dir().unwrap();
        let (first, second) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let entry =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n");
        std::fs::write(first.join("zed.desktop"), entry("Zed")).unwrap();
        std::fs::write(first.join("same.desktop"), entry("Mine")).unwrap();
        std::fs::write(second.join("same.desktop"), entry("Theirs")).unwrap();
        std::fs::write(second.join("alpha.desktop"), entry("alpha")).unwrap();
        std::fs::write(second.join("notes.txt"), "x").unwrap();
        let apps = scan(&[first.clone(), second.clone(), root.join("missing")]);
        let names: Vec<_> = apps
            .iter()
            .map(|a| (a.name.as_str(), a.id.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("alpha", "alpha.desktop"),
                ("Mine", "same.desktop"),
                ("Zed", "zed.desktop")
            ]
        );
        assert_eq!(
            locate("zed.desktop", &[second.clone(), first.clone()]),
            Some(first.join("zed.desktop"))
        );
        assert_eq!(locate("nope.desktop", &[first]), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
