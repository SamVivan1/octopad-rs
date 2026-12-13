# M2 — Actions

**Goal:** pressing a key does the same thing as in the Windows Python app — all
13 action kinds, the same refusals, the same messages.

**Depends on:** M1 (presses and command writes). **Blocks:** M3's action editor
(the list of kinds must be final) and part of M4 (HA actions dispatch through
the same executor).

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M2-01 | done | claude | 2026-12-14 | Action executor and dispatcher | `execute_action` mirrors `platform_actions.py`: `mode_toggle`, `host_switch`, `delay`, `shortcut`, `text`, `media`, `audio_output`, `launch_app`, `system_action`, `bash_script`, `ha_webhook`, `home_assistant`/`ha_service`; unknown kinds return a failure naming the kind |
| M2-02 | done | claude | 2026-12-14 | Shortcut and text injection | `SendInput` with modifiers, extended-key flags, Unicode (surrogate pairs, non-ASCII), and the Python VK table; unit-test the mapping, hardware-test the typing |
| M2-03 | done | claude | 2026-12-14 | Media keys and speaker volume | media play/pause/next/prev; volume ±5 %; output mute toggle via Core Audio; verified against the same machine as the Python app |
| M2-04 | done | claude | 2026-12-14 | Microphone mute | capture-endpoint mute toggle through Core Audio; same result as `mic_toggle_mute` in the Python app |
| M2-05 | done | claude | 2026-12-14 | System actions | lock, open terminal, area screenshot; Windows-specific HID codes 15/16 used for the pad's standalone table |
| M2-06 | done | claude | 2026-12-14 | Launch an application | launch by `.lnk`/`.exe` path and by name via the shell; a failed launch reports why |
| M2-07 | done | claude | 2026-12-14 | Audio output selection | list output devices and switch the default (policy-config COM); `audio_output` action uses the stored id, falls back to the default |
| M2-08 | done | claude | 2026-12-14 | Scripts, delay and sequences | `bash_script` dispatched in the background; `delay` clamped 0–600 s; a trigger's action list runs in order and stops reporting after the first failure |
| M2-09 | done | claude | 2026-12-14 | Mode toggle and host switch from a press | `mode_toggle` explains the firmware owns the layer; `host_switch` sends `HOST:<n>`/`HOST:NEXT` and reports the pad's reply |
| M2-10 | done | claude | 2026-12-14 | Press end-to-end | a real press runs exactly one sequence on exactly one link, with a console line per step, and a failure banner when a step fails |

## Design notes

### Platform seam

The executor is a trait so M6 can implement Linux without touching dispatch:

```rust
pub trait SystemActions: Send {
    fn shortcut(&mut self, mods: &[String], key: &str) -> ActionResult;
    fn text(&mut self, text: &str) -> ActionResult;
    fn media(&mut self, key: &str) -> ActionResult;
    fn volume(&mut self, delta: f32) -> ActionResult;
    fn toggle_mute(&mut self) -> ActionResult;
    fn toggle_mic(&mut self) -> ActionResult;
    fn lock_screen(&mut self) -> ActionResult;
    fn open_terminal(&mut self) -> ActionResult;
    fn screenshot(&mut self) -> ActionResult;
    fn launch(&mut self, target: &str) -> ActionResult;
    fn switch_output(&mut self, device_id: &str) -> ActionResult;
    fn outputs(&mut self) -> Vec<AudioOutput>;
    fn script(&mut self, script: &str) -> ActionResult;
}
```

`ActionResult { ok: bool, message: String }`. Dispatch, sequences and messages
are platform-neutral and fully testable; only the trait implementation needs
Windows.

### New dependencies (decide in `docs/decisions/0006`)

- `windows` crate for `SendInput`, Core Audio and `IPolicyConfig` (feature-gated
  to Windows targets).
- Nothing async: actions run on the worker thread; a script is spawned, not
  awaited.

### Sequence semantics (match Python)

- Actions within a trigger run in order; a `delay` blocks the worker briefly —
  acceptable because presses only arrive from the pad.
- The first failing action is reported; later actions still run (Python's
  `_run_actions` behaviour) unless the sequence says otherwise.
- Messages are user-facing and match the Python wording closely enough that the
  docs do not conflict.

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
| 2026-12-14 | M2-01 | — | `actions::Executor` dispatches all 13 kinds like `execute_action`; `SystemActions` (OS), `PadControl` (pad) and `HomeAssistant` (M4) are traits, so dispatch is tested without Windows; `UnsupportedPlatform` and `HomeAssistantNotReady` fail by saying so. Corrections to the plan: `audio_output` cycles the action's `sinks` list from the current default (Python behaviour), not one stored id; the `windows`-crate ADR will be 0011 (0006 is file dialogs). 13 unit tests
| 2026-12-14 | M2-02 | — | `platform/keys.rs` maps key names to VK codes and builds event sequences (modifiers down/up reversed, extended-key flag, `\n`→Enter, `\t`→Tab, UTF-16 surrogate pairs); `platform/win.rs` `WindowsSystem` sends them in one `SendInput` call and reports a short send (e.g. elevated window). Hardware tests (ignored) use a low-level hook that swallows injected keys: shortcut order, Unicode + surrogates + Enter, media key all verified. ADR 0011. Other `SystemActions` still fail with "not available" until M2-03+ |
| 2026-12-14 | M2-03 | — | Media keys came with M2-02. Speaker volume ±5 % (clamped, "Volume N%") and mute toggle ("Speaker muted/unmuted") use Core Audio `IAudioEndpointVolume` on the default render device; if Core Audio is unusable they fall back to the VOL/MUTE media keys like Python. Hardware test (ignored) changed volume and mute on this machine and restored both. Extra `windows` features: Com, Variant, Media_Audio(+Endpoints) |
| 2026-12-14 | M2-04 | — | `toggle_mic` mutes/unmutes the default capture endpoint ("Microphone muted/unmuted"); no input device → "Microphone control requires a default input device". Hardware test (ignored) toggled this machine's mic twice and restored it |
| 2026-12-14 | M2-05 | — | `lock_screen` (`LockWorkStation`), `open_terminal` (Windows Terminal if `wt.exe` is on PATH, else `cmd`), `screenshot` (`explorer.exe ms-screenclip:`), same messages as Python. Not run live: locking the session and popping windows were left to the M2-10 end-to-end check; they compile and clippy clean. HID codes 15/16 for the pad's standalone table were already in the M1 sync mapping |
| 2026-12-14 | M2-06 | — | `launch` opens an existing `.lnk`/`.exe`/file with `ShellExecuteW`, else looks the name up on `PATH` (with or without `.exe`); failures say why ("Could not find or launch application: x", "Failed to launch x: shell error n"). Lookup by scanned-app name needs the M3 app scanner. Hardware test opened and closed Notepad. Feature `Win32_UI_Shell` added |
| 2026-12-14 | M2-07 | — | `outputs()` lists active render devices (id, friendly name, default flag) through `IMMDeviceEnumerator`; `switch_output` sets the default for all three roles through `IPolicyConfig`, called via its vtable (undocumented, not in the `windows` crate; same approach as Python). Unlike Python, an HRESULT failure is reported ("Audio output switch failed (0x80070490)" for an unknown id) instead of "switched". Hardware test (ignored) listed this machine's outputs and re-selected the current default; no audible change. Feature `Win32_Devices_FunctionDiscovery` added
| 2026-12-14 | M2-08 | — | `bash_script` runs `cmd /C <text>` untouched (`raw_arg`, so quotes survive) with no console window, reaped on a background thread, answers "Script dispatched in background" at once; tested with a real script writing a file. `delay` clamp was done in M2-01. `Executor::run_sequence` runs a trigger's list in order, skips `none`, reports each step as it finishes and stops after the first failure (2 tests). Running a sequence off the worker thread (a 600 s delay must not freeze the core) is wired in M2-10. `WindowsSystem` now implements every `SystemActions` method
| 2026-12-14 | M2-09 | — | `mode_toggle` explains the firmware owns the layer (M2-01). `host_switch` now has `actions::pad::ChannelPad`: the sequence thread asks the worker to write (`Command::SwitchHost` / `SendCommand HOST:NEXT`) instead of touching the links, and fails with "Pad is not connected" when no link is up. The pad's answer is reported by the core: `HOST:OK:n` → console line plus toast "The pad is now on Host n", `HOST:ERR` → failure banner (already). 3 tests + 1 extended. The worker must keep the `connected` flag current: wired in M2-10. Not tried on the real pad: `HOST:NEXT` would move it off the Windows slot
| 2026-12-14 | M2-10 | — | Press → action path wired. `actions::runner::ActionRunner` (thread `octopad-actions`, one job at a time) runs a press's saved actions off the worker: console line `[ACTION] Button 3 / hold: <message>` per step, a failure banner `Button 3 / hold: shortcut failed: …` and the rest of the sequence skipped. The core queues a `Job` from the **saved** config for exactly the presses that pass link arbitration (duplicates, inactive link and unbound buttons queue nothing; a missing runner raises a banner). The worker keeps `pad_connected` current for `ChannelPad`. 8 unit tests; live check `hardware_press_runs_one_sequence` (ignored) still to be run with a real press
| 2026-12-14 | M2-10 | — | Live check passed on the real pad: one press → one `[PRESS]` line, then two `[ACTION] Button 5 / single: Waited 0s.` lines, no failure banner. Found: `[ACTION]` lines could print before `[PRESS]` because the runner started before the step's events were broadcast → jobs are now held in `pending_jobs` and flushed after the broadcast. Reminder: with the cable up, policy `auto` and the pad on `link=BLE`, presses are ignored (correct, same as Python); the live test sets policy `bluetooth`. M2 closed; carried to later milestones: live check of lock screen / terminal / screenshot / `HOST:NEXT`, and Home Assistant actions (M4) |
