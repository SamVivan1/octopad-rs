use std::collections::HashMap;
use std::sync::Mutex;

use super::*;

/// Records what ran and answers from a script; tools not in `installed` are
/// missing.
struct Fake {
    installed: Vec<&'static str>,
    answers: HashMap<String, Result<Output, String>>,
    ran: Mutex<Vec<String>>,
    spawned: Mutex<Vec<String>>,
    shelled: Mutex<Vec<String>>,
}

fn ok(stdout: &str) -> Result<Output, String> {
    Ok(Output {
        ok: true,
        stdout: stdout.into(),
        detail: String::new(),
    })
}

impl Fake {
    fn with(installed: &[&'static str]) -> Self {
        Self {
            installed: installed.to_vec(),
            answers: HashMap::new(),
            ran: Mutex::default(),
            spawned: Mutex::default(),
            shelled: Mutex::default(),
        }
    }

    fn answer(mut self, command: &str, reply: Result<Output, String>) -> Self {
        self.answers.insert(command.into(), reply);
        self
    }
}

impl Runner for &Fake {
    fn has(&self, program: &str) -> bool {
        self.installed.contains(&program)
    }

    fn run(&self, argv: &[&str]) -> Result<Output, String> {
        let line = argv.join(" ");
        self.ran.lock().unwrap().push(line.clone());
        self.answers.get(&line).cloned().unwrap_or_else(|| ok(""))
    }

    fn run_stdin_detached(&self, argv: &[&str], input: &str) -> Result<(), String> {
        self.ran
            .lock()
            .unwrap()
            .push(format!("{} << {}", argv.join(" "), input));
        Ok(())
    }

    fn spawn(&self, argv: &[&str]) -> Result<(), String> {
        self.spawned.lock().unwrap().push(argv.join(" "));
        Ok(())
    }

    fn shell(&self, script: &str) -> Result<(), String> {
        self.shelled.lock().unwrap().push(script.into());
        Ok(())
    }
}

fn system(fake: &Fake) -> LinuxSystem<&Fake> {
    LinuxSystem::with(fake, Vec::new())
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn shortcuts_use_the_first_injector_found() {
    let wtype = Fake::with(&["wtype", "xdotool"]);
    let r = system(&wtype).shortcut(&strings(&["shift", "ctrl"]), "ENTER");
    assert!(r.ok);
    assert_eq!(
        wtype.ran.lock().unwrap()[0],
        "wtype -M ctrl -M shift -P Return -p Return -m shift -m ctrl"
    );
    let x = Fake::with(&["xdotool"]);
    system(&x).shortcut(&strings(&["alt"]), "A");
    assert_eq!(
        x.ran.lock().unwrap()[0],
        "xdotool key --clearmodifiers alt+a"
    );
    let y = Fake::with(&["ydotool"]);
    system(&y).shortcut(&strings(&["ctrl"]), "C");
    assert_eq!(y.ran.lock().unwrap()[0], "ydotool key 29:1 46:1 46:0 29:0");
}

#[test]
fn ydotool_knows_function_digit_and_media_keys() {
    assert_eq!(evdev_key("F5"), Some(63));
    assert_eq!(evdev_key("0"), Some(11));
    assert_eq!(evdev_key("1"), Some(2));
    assert_eq!(evdev_key("z"), Some(44));
    assert_eq!(evdev_key("q"), Some(16));
    assert_eq!(evdev_key("m"), Some(50));
    assert_eq!(evdev_key("XF86AudioPlay"), Some(207));
    assert_eq!(evdev_key("F25"), None);
    let y = Fake::with(&["ydotool"]);
    let r = system(&y).shortcut(&[], "NOPE");
    assert!(!r.ok);
    assert_eq!(r.message, "Key 'NOPE' not recognized by ydotool");
}

#[test]
fn no_injector_says_what_to_install() {
    let none = Fake::with(&[]);
    let r = system(&none).text("hi");
    assert!(!r.ok && r.message.contains("wtype") && r.message.contains("xdotool"));
    assert!(!system(&none).shortcut(&[], "A").ok);
}

#[test]
fn typing_text_uses_the_matching_command() {
    let f = Fake::with(&["xdotool"]);
    system(&f).text("héllo");
    assert_eq!(
        f.ran.lock().unwrap()[0],
        "xdotool type --clearmodifiers -- héllo"
    );
}

#[test]
fn a_failing_tool_reports_its_first_line() {
    let f = Fake::with(&["xdotool"]).answer(
        "xdotool key --clearmodifiers a",
        Ok(Output {
            ok: false,
            stdout: String::new(),
            detail: "Can't open display".into(),
        }),
    );
    let r = system(&f).shortcut(&[], "A");
    assert_eq!((r.ok, r.message.as_str()), (false, "Can't open display"));
}

#[test]
fn media_prefers_playerctl_then_the_injector() {
    let p = Fake::with(&["playerctl", "xdotool"]);
    assert!(system(&p).media("NEXT_TRACK").ok);
    assert_eq!(p.ran.lock().unwrap()[0], "playerctl next");
    let x = Fake::with(&["xdotool"]);
    system(&x).media("PLAY_PAUSE");
    assert_eq!(x.ran.lock().unwrap()[0], "xdotool key XF86AudioPlay");
    let none = Fake::with(&[]);
    assert!(
        system(&none)
            .media("PREV_TRACK")
            .message
            .contains("playerctl")
    );
    assert!(!system(&none).media("BOGUS").ok);
}

#[test]
fn volume_and_mute_use_wpctl_before_pactl() {
    let w = Fake::with(&["wpctl", "pactl"]);
    let mut s = system(&w);
    assert_eq!(s.volume(0.05).message, "Volume +5% via wpctl");
    assert_eq!(s.volume(-0.05).message, "Volume -5% via wpctl");
    assert_eq!(s.toggle_mute().message, "Toggled speaker mute via wpctl");
    assert_eq!(s.toggle_mic().message, "Toggled mic mute via wpctl");
    let ran = w.ran.lock().unwrap().clone();
    assert_eq!(ran[0], "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%+");
    assert_eq!(ran[1], "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-");
    assert_eq!(ran[3], "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle");
    let p = Fake::with(&["pactl"]);
    let mut s = system(&p);
    s.volume(0.05);
    s.toggle_mute();
    s.toggle_mic();
    assert_eq!(
        *p.ran.lock().unwrap(),
        [
            "pactl set-sink-volume @DEFAULT_SINK@ +5%",
            "pactl set-sink-mute @DEFAULT_SINK@ toggle",
            "pactl set-source-mute @DEFAULT_SOURCE@ toggle"
        ]
    );
    let none = Fake::with(&[]);
    assert!(!system(&none).volume(0.05).ok);
    assert!(system(&none).toggle_mic().ok, "amixer is the last resort");
    assert_eq!(none.ran.lock().unwrap()[0], "amixer set Capture toggle");
}

#[test]
fn lock_open_terminal_and_screenshot() {
    let f = Fake::with(&["loginctl", "kitty", "gnome-screenshot"]);
    let mut s = system(&f);
    assert_eq!(s.lock_screen().message, "Locked screen via loginctl");
    assert_eq!(s.open_terminal().message, "Opened terminal: kitty");
    assert_eq!(s.screenshot().message, "Triggered interactive screenshot");
    assert_eq!(*f.spawned.lock().unwrap(), ["kitty", "gnome-screenshot -a"]);
    let x = Fake::with(&["xdg-screensaver"]);
    assert_eq!(
        system(&x).lock_screen().message,
        "Locked screen via xdg-screensaver"
    );
    let none = Fake::with(&[]);
    assert!(!system(&none).lock_screen().ok);
    assert!(!system(&none).open_terminal().ok);
    assert_eq!(system(&none).screenshot().message, "Screenshot requested");
}

#[test]
fn launching_tries_gtk_launch_then_gio_then_the_exec_line() {
    let dir = crate::update::download::fresh_dir().unwrap();
    let file = dir.join("files.desktop");
    std::fs::write(
        &file,
        "[Desktop Entry]\nType=Application\nName=F\nExec=nautilus %U\n",
    )
    .unwrap();
    let gtk = Fake::with(&["gtk-launch", "gio"]);
    let mut s = LinuxSystem::with(&gtk, vec![dir.clone()]);
    assert_eq!(
        s.launch("files.desktop", "Files", false).message,
        "Launched via gtk-launch: files"
    );
    assert_eq!(*gtk.spawned.lock().unwrap(), ["gtk-launch files"]);
    let gio = Fake::with(&["gio"]);
    let r = LinuxSystem::with(&gio, vec![dir.clone()]).launch("files.desktop", "Files", false);
    assert!(r.message.starts_with("Launched via gio launch: "));
    let plain = Fake::with(&[]);
    let r = LinuxSystem::with(&plain, vec![dir.clone()]).launch("files.desktop", "Files", false);
    assert_eq!(r.message, "Launched via direct shell exec: nautilus");
    assert_eq!(*plain.shelled.lock().unwrap(), ["nautilus"]);
    let r =
        LinuxSystem::with(&plain, vec![dir.clone()]).launch("missing.desktop", "Missing", false);
    assert_eq!(
        r.message,
        "Could not find or launch application: missing.desktop"
    );
    assert!(!system(&plain).launch("", "", false).ok);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn scripts_run_detached() {
    let f = Fake::with(&[]);
    let r = system(&f).script("echo hi");
    assert_eq!(r.message, "Bash script dispatched in background");
    assert_eq!(*f.shelled.lock().unwrap(), ["echo hi"]);
}

const JSON: &str = r#"[{"name":"alsa_output.a","description":"Speakers"},
                       {"name":"alsa_output.b"},{"description":"nameless"}]"#;

#[test]
fn outputs_come_from_pactl_json_with_the_default_marked() {
    let f = Fake::with(&["pactl"])
        .answer("pactl -f json list sinks", ok(JSON))
        .answer("pactl get-default-sink", ok("alsa_output.b\n"));
    let outputs = system(&f).outputs();
    assert_eq!(
        outputs,
        [
            AudioOutput {
                id: "alsa_output.a".into(),
                name: "Speakers".into(),
                is_default: false
            },
            AudioOutput {
                id: "alsa_output.b".into(),
                name: "alsa_output.b".into(),
                is_default: true
            },
        ]
    );
}

#[test]
fn outputs_fall_back_to_the_text_listing() {
    let text = "Sink #1\n\tName: one\n\tDescription: First\n\nSink #2\n\tName: two\n";
    let f = Fake::with(&["pactl"])
        .answer("pactl -f json list sinks", ok(""))
        .answer("pactl list sinks", ok(text));
    let outputs = system(&f).outputs();
    assert_eq!(
        outputs
            .iter()
            .map(|o| (o.id.as_str(), o.name.as_str()))
            .collect::<Vec<_>>(),
        [("one", "First"), ("two", "two")]
    );
    assert!(system(&Fake::with(&[])).outputs().is_empty());
}

#[test]
fn switching_the_output_moves_the_playing_streams() {
    let f =
        Fake::with(&["pactl"]).answer("pactl list short sink-inputs", ok("12\t1\tx\n\n7\t1\ty\n"));
    let r = system(&f).switch_output("sink.b");
    assert_eq!(r.message, "Default output set to sink.b");
    assert_eq!(
        *f.ran.lock().unwrap(),
        [
            "pactl set-default-sink sink.b",
            "pactl list short sink-inputs",
            "pactl move-sink-input 12 sink.b",
            "pactl move-sink-input 7 sink.b"
        ]
    );
    assert!(!system(&Fake::with(&[])).switch_output("x").ok);
    assert!(!system(&f).switch_output("").ok);
}

#[test]
fn open_url_uses_xdg_open_or_gio_and_redacts_query() {
    let xdg = Fake::with(&["xdg-open"]);
    let r = system(&xdg).open_url("https://github.com/org?token=secret");
    assert_eq!(r, ActionResult::ok("Opened github.com"));
    assert_eq!(
        *xdg.ran.lock().unwrap(),
        Vec::<String>::new(),
        "uses spawn, not run"
    );
    assert_eq!(
        *xdg.spawned.lock().unwrap(),
        ["xdg-open https://github.com/org?token=secret"]
    );

    let gio = Fake::with(&["gio"]);
    let r = system(&gio).open_url("obsidian://open?vault=Work");
    assert_eq!(r, ActionResult::ok("Opened Obsidian link"));

    let none = Fake::with(&[]);
    assert!(!system(&none).open_url("https://example.com").ok);
}

#[test]
fn paste_text_copies_pastes_optionally_enters_and_restores() {
    let x =
        Fake::with(&["xclip", "xdotool"]).answer("xclip -selection clipboard -o", ok("old clip"));
    let r = system(&x).paste_text("hello\nworld", true, true, true);
    assert_eq!(r, ActionResult::ok("Text pasted"));
    let ran = x.ran.lock().unwrap().clone();
    assert_eq!(ran[0], "xclip -selection clipboard -o");
    assert_eq!(ran[1], "xclip -selection clipboard -in << hello\nworld");
    assert_eq!(ran[2], "xdotool key --clearmodifiers ctrl+shift+v");
    assert_eq!(ran[3], "xdotool key --clearmodifiers Return");
    assert_eq!(ran[4], "xclip -selection clipboard -in << old clip");

    let missing = Fake::with(&["xdotool"]);
    assert!(!system(&missing).paste_text("hi", true, false, false).ok);
}

#[test]
fn launch_focuses_window_nearest_cursor_before_spawning() {
    let wmctrl_list = "\
0x01000001 0 0    0    1920 1080 code.Code host Left VS Code
0x02000002 0 1920 0    1920 1080 code.Code host Right VS Code
";
    let f = Fake::with(&["wmctrl", "xdotool", "gtk-launch"])
        .answer("wmctrl -lxG", ok(wmctrl_list))
        .answer("xdotool getmouselocation --shell", ok("X=2500\nY=400\n"));
    let r = system(&f).launch("code.desktop", "VS Code", true);
    assert_eq!(r, ActionResult::ok("Focused VS Code"));
    assert!(
        f.ran
            .lock()
            .unwrap()
            .contains(&"wmctrl -i -a 0x02000002".to_string())
    );
    assert!(f.spawned.lock().unwrap().is_empty());

    // focus_if_running=false always launches new window.
    let f2 =
        Fake::with(&["wmctrl", "xdotool", "gtk-launch"]).answer("wmctrl -lxG", ok(wmctrl_list));
    let r2 = system(&f2).launch("code.desktop", "VS Code", false);
    assert!(r2.ok && r2.message.contains("gtk-launch"));
    assert_eq!(*f2.spawned.lock().unwrap(), ["gtk-launch code"]);
}
