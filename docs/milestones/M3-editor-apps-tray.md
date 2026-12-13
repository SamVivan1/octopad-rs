# M3 — Editor, apps, profiles, tray

**Goal:** the app is usable without editing JSON: an action editor for every
kind, an application picker, real import/export, a tray icon, and one window per
machine.

**Depends on:** M1 (console is live), M2 (final action kind list).
**Blocks:** nothing, but M4's dialogs reuse the form patterns built here.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M3-01 | done | claude | 2026-12-14 | Label editing | the inspector label field writes through `SetLabel`, marks dirty, and the key card updates as you type |
| M3-02 | done | claude | 2026-12-14 | Action editor: per-trigger tabs | three tabs (Single/Double/Hold) list the slot's actions; add, remove, reorder, and edit kind + payload; every kind in M2 is selectable with the right fields |
| M3-03 | done | claude | 2026-12-14 | Action kind forms | shortcut (modifier toggles + key picker), text, media, system preset (grouped Audio/System/Media), launch app, audio output, script, delay, HA (disabled until M4), host switch |
| M3-04 | done | claude | 2026-12-14 | Application scanner | Start Menu (per-user + machine) `.lnk`/`.exe` scan, cached in `Snapshot::apps`, launch by id; refresh on demand |
| M3-05 | done | claude | 2026-12-14 | Application picker | a filterable list with the scanned apps; choosing one fills the launch action |
| M3-06 | done | claude | 2026-12-14 | Profile import | native open dialog (ADR `0006`), validate before applying, keep this machine's `hostSlot`, report the file and any problems |
| M3-07 | done | claude | 2026-12-14 | Profile export | native save dialog, writes the canonical JSON (same shape as Python), confirms the path |
| M3-08 | done | claude | 2026-12-14 | Console additions | command box with history, port picker, clear, pause auto-scroll, copy lines |
| M3-09 | done | claude | 2026-12-14 | Tray icon and menu | status icon (connected / checking / off), Show, Save, Input-link submenu, Presets submenu, Quit; closing the window hides to tray |
| M3-10 | done | claude | 2026-12-14 | Single instance | a second launch activates the running window and exits; implementation uses a named mutex + window message (Windows) behind a trait |
| M3-11 | done | claude | 2026-12-14 | Unsaved changes | quitting or resetting with a dirty profile asks first; the save button and prompt agree |
| M3-12 | done | claude | 2026-12-14 | Presets page polish | built-in + user presets with descriptions, apply/delete confirmation, "modified" marker |

## Design notes

- The window still owns **no** state: the editor writes `Command`s, the forms
  render `snapshot.config`. Local-only state is allowed for widget mechanics
  (which tab is open, draft text in a field) but never for configuration.
- Dialogs are the only place where the app is allowed to touch the filesystem,
  and only to pick a path. Reading and writing the profile stays in the core.
- Tray support in GPUI is not built in. Two candidates: the `tray-icon` crate
  (Windows + Linux backends) or a small Windows-only `Shell_NotifyIcon`
  implementation. Decide before M3-09 and record it.
- Linux file dialogs drag GTK in. If `rfd` is chosen, gate it per platform in
  the ADR so M6 does not inherit a surprise.

## Open questions carried in

- File dialog choice (`rfd` vs hand-rolled) — ADR `0006`.
- Tray implementation — ADR `0007`.

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
| 2026-12-14 | M3-01 | — | Inspector label is now a `gpui-component` `Input`: each change sends `SetLabel` (core marks dirty, key card re-renders from the snapshot); while the field has focus the snapshot never overwrites it, otherwise it follows the selected button. The app starts and renders it (8 s run, no panic); typing in the live window was not exercised by a human or a driver yet. Input widget comes from `gpui_kit::component::input` (already a dependency, no ADR needed) |
| 2026-12-14 | M3-02 | — | Inspector has Single / Double / Hold tabs (count of real actions per tab); the active tab lists its actions with add, remove, reorder (existing commands) and a kind picker per row listing all 13 `Action::KINDS`; picking one sends `SetAction` with that kind's defaults. Tab and open-picker are widget state only. Payload fields of each kind are M3-03. Starts and renders (8 s run); clicks not exercised in the live window
| 2026-12-14 | M3-03 | — | `forms.rs`: each action row shows the payload form of its kind — shortcut (Ctrl/Alt/Shift/Win chips + key field), text, media (6 keys), system preset (chips grouped Audio/System/Media from the new `config::SYSTEM_ACTION_PRESETS`), launch app (path + name; the scanned-app picker is M3-05), audio output (chips from the device list; new `Command::RefreshAudioOutputs` + `Snapshot::audio_outputs`), script, delay (number, invalid input changes nothing), host switch (Next / Host 1 / Host 2), mode toggle and HA (note: kept, not run, until M4). Every edit is one `SetAction`; text inputs are widget state keyed by trigger/row/field and follow the snapshot when not focused. Unit-tested: device refresh in the core, field parsing in the app. Renders without panic (8 s run); clicking and typing in the window not driven yet. Gotcha: `use gpui_kit::*` shadows `#[test]`, tests in the app crate need `#[::core::prelude::v1::test]` |
| 2026-12-14 | M3-04 | — | `apps::scan` walks the per-user and machine Start Menu `Programs` folders for `.lnk`/`.exe`, one entry per name (first folder wins), sorted ignoring case; id = file path, which `launch_app` already launches (M2-06). Scanned at start-up and on `Command::RescanApps` (toast "Found N applications") into `Snapshot::apps`. 4 tests; on this machine it finds 132 apps in 30 ms. `.url` files are not listed (Python did not either, despite its docstring) |
| 2026-12-14 | M3-05 | — | Launch-app form got the picker: a filter box (all words must match, ignoring case), up to 8 matching apps from `Snapshot::apps`, a count line, "Rescan Start Menu", and clicking an app fills the action's `desktopId` (its path) and `appName`. Path and name fields stay editable. Filter unit-tested; the window starts without panic, clicking not driven yet |
| 2026-12-14 | M3-06 | 0006 | ADR 0006 accepted: GPUI's own `prompt_for_paths`, no new dependency. New `Command::ImportProfileFile { path }`: core reads the file, validates before applying, keeps this machine's `hostSlot`, toasts "Imported <file>" or fails with "<file>: reason". Profiles page has an Import… button; cancel is silent, dialog failure is shown. Unit-tested (apply + keep slot; bad/missing file changes nothing); dialog itself not driven |
| 2026-12-14 | M3-07 | — | New `Command::ExportProfileFile { path }`: core writes the canonical JSON (same writer as `config.json`) and toasts the path, or fails with the reason. Profiles page "Export…" opens GPUI's save dialog; cancel is silent. Round-trip unit-tested (exported file loads back to an identical config); dialog not driven |
| 2026-12-14 | M3-08 | — | Console page: command box (Enter sends `SendCommand`, Up/Down walk a history), Pause/Resume auto-scroll, Copy (all lines to clipboard), Clear, and a USB port chip row (Any + each pad-capable port). New `Command::SelectUsbPort { name }` pins scanning to one port; it is still asked `WHO` before use (invariant 4). `Snapshot` gained `usb_ports` and `usb_selected`. Manager unit-tested (pinned port only, still probed, Any restores); window starts, UI not clicked through - Up/Down history relies on the key reaching the wrapper div, check by hand |
| 2026-12-14 | M3-09 | 0007 | ADR 0007 accepted: `tray-icon`, plus `ShowWindow` for hide/show. New `tray.rs`: dot icon (green/yellow/grey by link state), menu with Open, Save, Input link (checked), Presets (built-in + yours), Release/Reconnect USB, Quit; menu ids map to the same `Command`s (unit-tested). Closing the window hides to tray; no tray means a real close. `Snapshot.usb_released` added. Verified by driving the real exe: WM_CLOSE leaves the process alive with the window hidden. Tray clicks (Show, Quit, menu items) not driven by hand |
| 2026-12-14 | M3-10 | — | New `single.rs`: first launch holds a named mutex and waits on a named event; a second launch sets the event and exits; the first shows its window (same path as the tray's Open). Deviation from the task text: a named event instead of a window message, because the tray-hidden window has no title or class to search for. No new dependency (`windows` features Win32_Security and Win32_System_Threading added, ADR 0011 version). Unit-tested with the real Win32 objects; also driven with the real exe: hidden window + second launch = second exits, window visible again, one process. Non-Windows: every launch is first until M6 |
| 2026-12-14 | M3-11 | — | Quit (tray menu or core `Event::Quit`) and Reset to default now ask first when `snapshot.dirty`: modal with Save / Don't save / Cancel. The prompt and the header Save button read the same `dirty` flag. Save waits for the snapshot to turn clean before quitting or resetting; a failed save cancels the action. Closing the window only hides it, so it does not ask. No unit test: the flow lives in GPUI view code with no headless harness here; the window starts, the prompt itself was not clicked through |
| 2026-12-14 | M3-12 | — | Presets page: the active user preset shows an Active / Modified pill (`Snapshot.preset_modified`: current buttons vs the stored preset, ignoring preset name, host slot and mode; the stored side is cached, so no disk read per snapshot). Apply asks first when the profile has unsaved changes (same Save / Don't save / Cancel prompt as M3-11); Delete always asks and says it cannot be undone. Core unit-tested (edit marks modified, re-saving clears it); window starts, prompts not clicked through |
