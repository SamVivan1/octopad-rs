//! Launchable applications found in the Start Menu, for the action editor's
//! picker. Same rules as the Python app: `.lnk` and `.exe` files under the
//! per-user and machine-wide `Programs` folders, one entry per name (first
//! folder wins), sorted without regard to case. The entry id is the file path,
//! which is exactly what the `launch_app` action stores and launches.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::snapshot::AppEntry;

/// The Start Menu folders that exist on this machine.
pub fn start_menu_dirs() -> Vec<PathBuf> {
    ["APPDATA", "PROGRAMDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|base| {
            PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
        })
        .filter(|dir| dir.is_dir())
        .collect()
}

pub fn scan(dirs: &[PathBuf]) -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        walk(dir, &mut |path| {
            let is_app = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("exe")
                });
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                return;
            };
            if is_app && seen.insert(name.to_lowercase()) {
                apps.push(AppEntry {
                    name: name.to_string(),
                    id: path.to_string_lossy().into_owned(),
                });
            }
        });
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Depth-first, files of a folder in name order so the "first wins" rule is
/// the same on every run.
fn walk(dir: &Path, visit: &mut dyn FnMut(&Path)) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, visit);
        } else {
            visit(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (PathBuf, PathBuf, PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("octopad-apps-{stamp}"));
        let user = root.join("user");
        let machine = root.join("machine");
        for dir in [&user, &machine, &user.join("Games")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        (root, user, machine)
    }

    fn touch(path: PathBuf) {
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn finds_shortcuts_and_programs_recursively_and_skips_the_rest() {
        let (root, user, _) = tree();
        touch(user.join("Notepad.lnk"));
        touch(user.join("Games").join("Chess.EXE"));
        touch(user.join("readme.txt"));
        touch(user.join("Help.url"));
        let apps = scan(std::slice::from_ref(&user));
        let names: Vec<_> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Chess", "Notepad"]);
        assert!(apps[1].id.ends_with("Notepad.lnk"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn one_entry_per_name_first_folder_wins_and_sorting_ignores_case() {
        let (root, user, machine) = tree();
        touch(user.join("zip.lnk"));
        touch(machine.join("ZIP.lnk"));
        touch(machine.join("Alpha.lnk"));
        touch(user.join("beta.lnk"));
        let apps = scan(&[user.clone(), machine.clone()]);
        let names: Vec<_> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "zip"]);
        assert!(
            apps[2].id.starts_with(user.to_string_lossy().as_ref()),
            "the user's copy won"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_folders_give_an_empty_list() {
        assert!(scan(&[PathBuf::from("Z:\\definitely\\not\\here")]).is_empty());
        assert!(scan(&[]).is_empty());
    }

    #[test]
    #[ignore = "reads this machine's Start Menu"]
    fn scans_this_machines_start_menu() {
        let apps = scan(&start_menu_dirs());
        println!(
            "{} apps, first: {:?}",
            apps.len(),
            apps.iter().take(3).collect::<Vec<_>>()
        );
        assert!(!apps.is_empty());
        assert!(
            apps.windows(2)
                .all(|w| w[0].name.to_lowercase() <= w[1].name.to_lowercase())
        );
    }
}
