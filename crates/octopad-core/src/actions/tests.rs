use std::cell::RefCell;

use serde_json::json;

use super::*;

#[derive(Default)]
struct Fake {
    calls: Vec<String>,
    default_output: String,
    fail_switch: bool,
    current_input: Option<u8>,
}

impl Fake {
    fn rec(&mut self, text: impl Into<String>) -> ActionResult {
        let text = text.into();
        self.calls.push(text.clone());
        ActionResult::ok(text)
    }
}

impl SystemActions for Fake {
    fn shortcut(&mut self, modifiers: &[String], key: &str) -> ActionResult {
        self.rec(format!("shortcut {}+{key}", modifiers.join("+")))
    }
    fn text(&mut self, text: &str) -> ActionResult {
        self.rec(format!("text {text}"))
    }
    fn media(&mut self, key: &str) -> ActionResult {
        self.rec(format!("media {key}"))
    }
    fn volume(&mut self, delta: f32) -> ActionResult {
        self.rec(format!("volume {delta:+.2}"))
    }
    fn toggle_mute(&mut self) -> ActionResult {
        self.rec("mute")
    }
    fn toggle_mic(&mut self) -> ActionResult {
        self.rec("mic")
    }
    fn lock_screen(&mut self) -> ActionResult {
        self.rec("lock")
    }
    fn open_terminal(&mut self) -> ActionResult {
        self.rec("terminal")
    }
    fn screenshot(&mut self) -> ActionResult {
        self.rec("screenshot")
    }
    fn launch(&mut self, target: &str, _app_name: &str, focus_if_running: bool) -> ActionResult {
        self.rec(format!("launch {target} focus={focus_if_running}"))
    }
    fn open_url(&mut self, url: &str) -> ActionResult {
        self.rec(format!("url {url}"))
    }
    fn paste_text(
        &mut self,
        text: &str,
        restore_clipboard: bool,
        press_enter: bool,
        ctrl_shift_v: bool,
    ) -> ActionResult {
        self.calls.push(format!(
            "paste len={} restore={restore_clipboard} enter={press_enter} shift={ctrl_shift_v}",
            text.chars().count()
        ));
        ActionResult::ok("Text pasted")
    }
    fn switch_output(&mut self, id: &str) -> ActionResult {
        if self.fail_switch {
            return ActionResult::fail("device gone");
        }
        self.rec(format!("output {id}"))
    }
    fn outputs(&mut self) -> Vec<AudioOutput> {
        vec![AudioOutput {
            id: self.default_output.clone(),
            name: "x".into(),
            is_default: true,
        }]
    }
    fn monitors(&mut self) -> Vec<MonitorInfo> {
        Vec::new()
    }
    fn monitor_input(&mut self, _: Option<&str>) -> Option<u8> {
        self.current_input
    }
    fn set_monitor_input(&mut self, monitor_id: Option<&str>, code: u8) -> ActionResult {
        if self.fail_switch {
            return ActionResult::fail("ddc failed");
        }
        self.current_input = Some(code);
        self.rec(format!(
            "monitor {} 0x{code:02x}",
            monitor_id.unwrap_or("auto")
        ))
    }
    fn adjust_monitor_vcp(
        &mut self,
        monitor_id: Option<&str>,
        all_monitors: bool,
        feature: MonitorFeature,
        mode: &MonitorVcpMode,
    ) -> ActionResult {
        let target = if all_monitors {
            "all"
        } else {
            monitor_id.unwrap_or("auto")
        };
        self.rec(format!("vcp {target} {:?} {mode:?}", feature))
    }
    fn script(&mut self, script: &str) -> ActionResult {
        self.rec(format!("script {script}"))
    }
}

#[derive(Default)]
struct Pad {
    sent: Vec<String>,
    switched: Vec<u8>,
    connected: bool,
}

impl PadControl for Pad {
    fn send_command(&mut self, line: &str) -> bool {
        self.sent.push(line.into());
        self.connected
    }
    fn switch_host(&mut self, slot: u8) -> bool {
        self.switched.push(slot);
        self.connected
    }
}

fn run(action: Action, system: &mut Fake, pad: &mut Pad) -> (ActionResult, Vec<Duration>) {
    let slept = RefCell::new(Vec::new());
    let sleep = |d: Duration| slept.borrow_mut().push(d);
    let result = Executor {
        system,
        pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &crate::ha::http::NoHttp,
        sleep: &sleep,
    }
    .execute(&action);
    (result, slept.into_inner())
}

fn exec(action: Action) -> (ActionResult, Fake) {
    let mut system = Fake::default();
    let (result, _) = run(action, &mut system, &mut Pad::default());
    (result, system)
}

#[test]
fn unknown_kinds_name_themselves() {
    let (result, system) = exec(Action::new("teleport"));
    assert_eq!(result, ActionResult::fail("Unknown action type: teleport"));
    assert!(system.calls.is_empty());
}

#[test]
fn mode_toggle_explains_the_firmware_owns_the_layer() {
    let (result, _) = exec(Action::new("mode_toggle"));
    assert!(result.ok);
    assert!(result.message.contains("firmware"));
}

#[test]
fn shortcut_and_text_pass_their_fields_through() {
    let (result, system) = exec(
        Action::new("shortcut")
            .with("modifiers", json!(["ctrl", "shift"]))
            .with("key", "T"),
    );
    assert!(result.ok);
    assert_eq!(system.calls, ["shortcut ctrl+shift+T"]);

    let (empty, system) = exec(Action::new("text").with("text", ""));
    assert_eq!(empty, ActionResult::fail("Empty text"));
    assert!(system.calls.is_empty());
    let (typed, system) = exec(Action::new("text").with("text", "héllo"));
    assert!(typed.ok);
    assert_eq!(system.calls, ["text héllo"]);
}

#[test]
fn media_keys_map_like_the_python_app() {
    for (key, call) in [
        ("MUTE", "mute"),
        ("VOL_UP", "volume +0.05"),
        ("VOL_DOWN", "volume -0.05"),
        ("PLAY_PAUSE", "media PLAY_PAUSE"),
        ("NEXT_TRACK", "media NEXT_TRACK"),
    ] {
        let (_, system) = exec(Action::new("media").with("mediaKey", key));
        assert_eq!(system.calls, [call], "{key}");
    }
}

#[test]
fn system_presets_dispatch_and_unknown_ones_are_named() {
    for (preset, call) in [
        ("mic_toggle_mute", "mic"),
        ("volume_toggle_mute", "mute"),
        ("volume_up_5", "volume +0.05"),
        ("volume_down_5", "volume -0.05"),
        ("lock_screen", "lock"),
        ("open_terminal", "terminal"),
        ("screenshot_interactive", "screenshot"),
        ("media_play_pause", "media PLAY_PAUSE"),
        ("media_next", "media NEXT_TRACK"),
        ("media_prev", "media PREV_TRACK"),
    ] {
        let (_, system) = exec(Action::new("system_action").with("presetId", preset));
        assert_eq!(system.calls, [call], "{preset}");
    }
    let (result, _) = exec(Action::new("system_action").with("presetId", "dance"));
    assert_eq!(result, ActionResult::fail("Unknown preset: dance"));
    let (result, _) = exec(Action::new("system_action"));
    assert_eq!(result, ActionResult::fail("Unknown preset: None"));
}

#[test]
fn launch_prefers_the_desktop_id_and_refuses_an_empty_target() {
    let (_, system) = exec(
        Action::new("launch_app")
            .with("desktopId", "calc.lnk")
            .with("path", "C:\\x.exe"),
    );
    assert_eq!(system.calls, ["launch calc.lnk focus=true"]);
    let (_, system) = exec(
        Action::new("launch_app")
            .with("path", "C:\\x.exe")
            .with("focusIfRunning", false),
    );
    assert_eq!(system.calls, ["launch C:\\x.exe focus=false"]);
    let (result, _) = exec(Action::new("launch_app"));
    assert_eq!(
        result,
        ActionResult::fail("Target path or application is empty")
    );
}

#[test]
fn open_url_normalizes_and_blocks_unsafe_schemes() {
    let (ok, system) = exec(Action::new("open_url").with("url", "github.com"));
    assert!(ok.ok);
    assert_eq!(system.calls, ["url https://github.com"]);

    let (ok, system) = exec(Action::new("open_url").with("url", "obsidian://open?vault=Work"));
    assert!(ok.ok);
    assert_eq!(system.calls, ["url obsidian://open?vault=Work"]);

    let (bad, system) = exec(Action::new("open_url").with("url", "file:///etc/passwd"));
    assert!(!bad.ok);
    assert!(system.calls.is_empty());
}

#[test]
fn clipboard_paste_forwards_flags_and_redacts_result() {
    let (res, system) = exec(
        Action::new("clipboard_paste")
            .with("text", "hello\nworld")
            .with("restoreClipboard", false)
            .with("pressEnter", true)
            .with("pasteShortcut", "ctrl_shift_v"),
    );
    assert_eq!(res, ActionResult::ok("Text pasted"));
    assert_eq!(
        system.calls,
        ["paste len=11 restore=false enter=true shift=true"]
    );

    let (empty, _) = exec(Action::new("clipboard_paste"));
    assert!(!empty.ok);
}

#[test]
fn monitor_brightness_dispatches_all_modes_and_validates() {
    let (res, system) = exec(
        Action::new("monitor_brightness")
            .with("monitor", "all")
            .with("feature", "contrast")
            .with("mode", "step")
            .with("delta", -10),
    );
    assert!(res.ok);
    assert_eq!(system.calls, ["vcp all Contrast Step(-10)"]);

    let (res, system) = exec(
        Action::new("monitor_brightness")
            .with("mode", "set")
            .with("value", 75),
    );
    assert!(res.ok);
    assert_eq!(system.calls, ["vcp auto Brightness Set(75)"]);

    let (res, system) = exec(
        Action::new("monitor_brightness")
            .with("mode", "cycle")
            .with("presets", json!([20, 80])),
    );
    assert!(res.ok);
    assert_eq!(system.calls, ["vcp auto Brightness Cycle([20, 80])"]);

    assert!(
        !exec(
            Action::new("monitor_brightness")
                .with("mode", "step")
                .with("delta", 0)
        )
        .0
        .ok
    );
    assert!(
        !exec(
            Action::new("monitor_brightness")
                .with("mode", "set")
                .with("value", 120)
        )
        .0
        .ok
    );
    assert!(
        !exec(
            Action::new("monitor_brightness")
                .with("mode", "cycle")
                .with("presets", json!([20]))
        )
        .0
        .ok
    );
}

#[test]
fn http_request_sends_method_headers_body_and_redacts_errors() {
    use crate::ha::http::fake::FakeHttp;

    let http = FakeHttp::default();
    http.reply(201, "{\"ok\":true}")
        .reply(500, "secret server stack")
        .fail(HttpError::Timeout)
        .fail(HttpError::Other("secret-token-in-error".into()));

    let mut system = Fake::default();
    let mut pad = Pad::default();
    let sleep = |_: Duration| {};

    let action = Action::new("http_request")
        .with("method", "PUT")
        .with("url", "http://192.168.1.50/json/state?key=secret")
        .with("bodyFormat", "json")
        .with("body", r#"{"on":true}"#)
        .with(
            "headers",
            json!([{"key": "X-API-Key", "value": "topsecret"}]),
        )
        .with("timeoutSecs", 5);

    let r1 = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &http,
        sleep: &sleep,
    }
    .execute(&action);
    assert_eq!(r1, ActionResult::ok("Request OK (201)"));
    let seen = &http.seen()[0];
    assert_eq!(seen.method, Method::Put);
    assert_eq!(seen.timeout, Duration::from_secs(5));
    assert_eq!(seen.body.as_deref(), Some(r#"{"on":true}"#));
    assert!(
        seen.headers
            .contains(&("X-API-Key".into(), "topsecret".into()))
    );
    assert!(
        seen.headers
            .contains(&("Content-Type".into(), "application/json".into()))
    );

    let r2 = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &http,
        sleep: &sleep,
    }
    .execute(&action);
    assert_eq!(r2, ActionResult::fail("Server returned HTTP 500"));

    let r3 = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &http,
        sleep: &sleep,
    }
    .execute(&action);
    assert_eq!(r3, ActionResult::fail("Request timed out (5s)"));

    let r4 = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &http,
        sleep: &sleep,
    }
    .execute(&action);
    assert_eq!(r4, ActionResult::fail("Could not reach 192.168.1.50"));

    // Invalid JSON body rejected before hitting HTTP.
    let bad_json = Action::new("http_request")
        .with("method", "POST")
        .with("url", "https://example.com/hook")
        .with("bodyFormat", "json")
        .with("body", "{not json");
    let r5 = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &http,
        sleep: &sleep,
    }
    .execute(&bad_json);
    assert!(!r5.ok && r5.message.contains("Invalid JSON"));
}

#[test]
fn scripts_are_trimmed_and_empty_ones_refused() {
    let (_, system) = exec(Action::new("bash_script").with("script", "  echo hi \n"));
    assert_eq!(system.calls, ["script echo hi"]);
    let (result, _) = exec(Action::new("bash_script").with("script", "   "));
    assert_eq!(result, ActionResult::fail("Script content is empty"));
}

#[test]
fn delay_is_clamped_and_validated() {
    let mut system = Fake::default();
    let mut pad = Pad::default();
    let (result, slept) = run(
        Action::new("delay").with("seconds", 5000),
        &mut system,
        &mut pad,
    );
    assert_eq!(slept, [Duration::from_secs(600)]);
    assert_eq!(result, ActionResult::ok("Waited 600s."));

    let (_, slept) = run(Action::new("delay"), &mut system, &mut pad);
    assert_eq!(
        slept,
        [Duration::from_millis(500)],
        "default is half a second"
    );
    let (_, slept) = run(
        Action::new("delay").with("seconds", -3),
        &mut system,
        &mut pad,
    );
    assert_eq!(slept, [Duration::ZERO]);
    let (result, slept) = run(
        Action::new("delay").with("seconds", "soon"),
        &mut system,
        &mut pad,
    );
    assert_eq!(result, ActionResult::fail("Delay needs a valid duration."));
    assert!(slept.is_empty());
}

#[test]
fn host_switch_targets() {
    let mut system = Fake::default();
    let mut pad = Pad {
        connected: true,
        ..Pad::default()
    };
    let (next, _) = run(Action::new("host_switch"), &mut system, &mut pad);
    assert_eq!(next, ActionResult::ok("Switched the pad to the next host"));
    assert_eq!(pad.sent, ["HOST:NEXT"]);

    let (two, _) = run(
        Action::new("host_switch").with("host", 1),
        &mut system,
        &mut pad,
    );
    assert_eq!(two, ActionResult::ok("Switched the pad to Host 2"));
    assert_eq!(pad.switched, [1]);
    run(
        Action::new("host_switch").with("host", "0"),
        &mut system,
        &mut pad,
    );
    assert_eq!(pad.switched, [1, 0]);

    let (bad, _) = run(
        Action::new("host_switch").with("host", "left"),
        &mut system,
        &mut pad,
    );
    assert_eq!(bad, ActionResult::fail("Invalid host target"));

    pad.connected = false;
    let (down, _) = run(
        Action::new("host_switch").with("host", 1),
        &mut system,
        &mut pad,
    );
    assert_eq!(down, ActionResult::fail("Pad is not connected"));
}

#[test]
fn audio_output_cycles_to_the_sink_after_the_current_default() {
    let sinks = json!([
        {"name": "dev-a", "description": "Speakers"},
        {"name": "dev-b", "description": "Headphones"},
        {"name": "", "description": "ignored"},
    ]);
    let mut system = Fake {
        default_output: "dev-a".into(),
        ..Fake::default()
    };
    let (result, _) = run(
        Action::new("audio_output").with("sinks", sinks.clone()),
        &mut system,
        &mut Pad::default(),
    );
    assert_eq!(result, ActionResult::ok("Audio output: Headphones"));
    assert_eq!(system.calls, ["output dev-b"]);

    system.default_output = "dev-b".into();
    system.calls.clear();
    run(
        Action::new("audio_output").with("sinks", sinks.clone()),
        &mut system,
        &mut Pad::default(),
    );
    assert_eq!(system.calls, ["output dev-a"], "wraps around");

    system.default_output = "somewhere-else".into();
    system.calls.clear();
    run(
        Action::new("audio_output").with("sinks", sinks.clone()),
        &mut system,
        &mut Pad::default(),
    );
    assert_eq!(
        system.calls,
        ["output dev-a"],
        "unknown default starts at the first"
    );

    system.fail_switch = true;
    let (failed, _) = run(
        Action::new("audio_output").with("sinks", sinks),
        &mut system,
        &mut Pad::default(),
    );
    assert_eq!(failed, ActionResult::fail("device gone"));

    let (none, _) = exec(Action::new("audio_output"));
    assert_eq!(none, ActionResult::fail("No audio output selected"));
}

#[test]
fn home_assistant_actions_refuse_honestly_until_m4() {
    let (result, _) = exec(Action::new("ha_webhook").with("url", "http://x/hook"));
    assert!(!result.ok && result.message.contains("M4"));
    let (empty, _) = exec(Action::new("ha_webhook"));
    assert_eq!(
        empty,
        ActionResult::fail("Home Assistant Webhook URL is empty")
    );
    let (unset, _) = exec(Action::new("home_assistant").with("service", ""));
    assert_eq!(
        unset,
        ActionResult::fail("Home Assistant domain or service not set")
    );
}

#[test]
fn the_platform_stub_never_pretends() {
    let mut stub = UnsupportedPlatform;
    let result = stub.lock_screen();
    assert!(!result.ok);
    assert!(result.message.contains("not available"));
    assert!(stub.outputs().is_empty());
}

#[test]
fn a_sequence_runs_in_order_skips_none_and_stops_at_the_first_failure() {
    let mut system = Fake::default();
    let mut pad = Pad::default();
    let slept = RefCell::new(Vec::new());
    let sleep = |d: Duration| slept.borrow_mut().push(d);
    let actions = [
        Action::new("shortcut").with("key", "A"),
        Action::none(),
        Action::new("delay").with("seconds", 2),
        Action::new("teleport"),
        Action::new("text").with("text", "never"),
    ];
    let mut seen = Vec::new();
    let steps = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &crate::ha::http::NoHttp,
        sleep: &sleep,
    }
    .run_sequence(&actions, &mut |step| seen.push(step.kind.clone()));
    assert_eq!(
        seen,
        ["shortcut", "delay", "teleport"],
        "reported as each finishes"
    );
    assert_eq!(steps.len(), 3);
    assert!(steps[0].result.ok && steps[1].result.ok && !steps[2].result.ok);
    assert_eq!(
        system.calls,
        ["shortcut +A"],
        "the text after the failure never ran"
    );
    assert_eq!(slept.into_inner(), [Duration::from_secs(2)]);
}

#[test]
fn an_empty_or_all_none_sequence_does_nothing() {
    let mut system = Fake::default();
    let mut pad = Pad::default();
    let sleep = |_: Duration| {};
    let mut exec = Executor {
        system: &mut system,
        pad: &mut pad,
        home_assistant: &mut HomeAssistantNotReady,
        http: &crate::ha::http::NoHttp,
        sleep: &sleep,
    };
    assert!(exec.run_sequence(&[], &mut |_| {}).is_empty());
    assert!(
        exec.run_sequence(&[Action::none(), Action::new("none")], &mut |_| {})
            .is_empty()
    );
}

#[test]
fn monitor_input_requires_at_least_one_input() {
    let (result, _) = exec(Action::new("monitor_input").with("inputs", json!([])));
    assert_eq!(result, ActionResult::fail("No monitor input selected"));
}

#[test]
fn monitor_input_direct_and_skip_if_current() {
    let action = Action::new("monitor_input")
        .with("monitor", "GBT:GS27FA")
        .with("inputs", json!([{"code": 15, "label": "DisplayPort-1"}]));
    let (result, system) = exec(action.clone());
    assert!(result.ok);
    assert_eq!(system.calls, ["monitor GBT:GS27FA 0x0f"]);

    let mut system = Fake {
        current_input: Some(0x0f),
        ..Fake::default()
    };
    let mut pad = Pad::default();
    let skip_action = action.with("skipIfCurrent", true);
    let (result, _) = run(skip_action.clone(), &mut system, &mut pad);
    assert!(result.ok);
    assert!(system.calls.is_empty(), "must skip when already on target");
    assert!(result.message.contains("already"));

    system.current_input = Some(0x12);
    let (result, _) = run(skip_action, &mut system, &mut pad);
    assert!(result.ok);
    assert_eq!(system.calls, ["monitor GBT:GS27FA 0x0f"]);
}

#[test]
fn monitor_input_cycles_through_configured_inputs() {
    let action = Action::new("monitor_input").with(
        "inputs",
        json!([
            {"code": "0x0f", "label": "DisplayPort-1"},
            {"code": 0x12, "label": "HDMI-2"}
        ]),
    );
    let mut system = Fake {
        current_input: Some(0x0f),
        ..Fake::default()
    };
    let mut pad = Pad::default();

    let (first, _) = run(action.clone(), &mut system, &mut pad);
    assert_eq!(first, ActionResult::ok("Monitor input: HDMI-2 (0x12)"));
    assert_eq!(system.calls, ["monitor auto 0x12"]);

    let (second, _) = run(action.clone(), &mut system, &mut pad);
    assert_eq!(
        second,
        ActionResult::ok("Monitor input: DisplayPort-1 (0x0F)")
    );
    assert_eq!(system.calls, ["monitor auto 0x12", "monitor auto 0x0f"]);

    system.current_input = None;
    let (fallback, _) = run(action, &mut system, &mut pad);
    assert_eq!(
        fallback,
        ActionResult::ok("Monitor input: DisplayPort-1 (0x0F)")
    );
}
