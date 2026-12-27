# Architecture

The rewrite keeps the one rule that matters: **the window never knows how the
pad works, and the backend never knows what a window is.** Everything else
follows from that.

```
                 ┌──────────────────────────────┐
                 │          octopad-app         │
                 │  GPUI window, pages, theme   │
                 └───────▲──────────────┬───────┘
             Snapshot    │              │ Command
             + Event     │              │
                 ┌───────┴──────────────▼───────┐
                 │         octopad-core         │
                 │ config · protocol · links ·  │
                 │ storage · firmware · actions │
                 └──────────────────────────────┘
```

`octopad-app` depends on `octopad-core`; the reverse dependency would not
compile. That is the whole swappability guarantee: an FFI shim, a JSON-RPC
server, a second toolkit or a test can drive the same core without touching it.

## The runtime shape

`Core::start` loads the configuration, builds the initial state and spawns one
worker thread. From then on:

- the UI calls `core.send(Command)` — a `crossbeam-channel` send, never blocking
  on I/O;
- the worker applies the command, then publishes an `Arc<Snapshot>` (only when
  the state actually changed) and any one-off `Event`s;
- the UI holds the latest `Arc<Snapshot>` and repaints.

```rust
use octopad_core::{Command, Core, CoreOptions, Update};

let core = Core::start(CoreOptions::default());
let updates = core.subscribe();
core.send(Command::SelectButton { index: 2 });

for update in updates.iter() {
    match update {
        Update::Snapshot(snapshot) => render(snapshot),
        Update::Event(event) => handle(event),
    }
}
```

Three properties are deliberate:

- **Snapshots are immutable and shared.** Cloning is one `Arc` bump, and the
  UI can keep a snapshot for a whole frame without copying `Config`.
- **Identical states are not republished.** Publishing compares the candidate
  with the current snapshot and bumps `Snapshot::version` only on a real change,
  so a no-op command does not repaint the window.
- **State and events are separate.** Anything that can be rebuilt from the state
  (selected button, dirty flag, link pills) lives in `Snapshot`. Anything that
  happens once (a console line, a toast, a failure) is an `Event`, so it is
  never replayed by a repaint.

`Core` is `Drop`-safe: dropping it sends `Command::Quit` and joins the worker.

## The contract

| Type | Direction | Notes |
|------|-----------|-------|
| `Command` | UI → core | Tagged enum (`{"command": "setLabel", ...}`), serialisable |
| `Snapshot` | core → UI | Whole state, `serde` + `PartialEq`, cheap to clone |
| `Event` | core → UI | `Console`, `Toast`, `Failed`, `Unsupported`, `ProfileExported`, `Quit` |
| `Update` | core → UI | `Snapshot(Arc<Snapshot>)` or `Event(Event)` |

Every one of them is a plain `serde` type, which is what makes an FFI or
JSON-RPC bridge a translation layer rather than a rewrite.

A command the build does not serve yet answers with
`Event::Unsupported { command }`. That keeps the window honest: the button
exists, but pressing it says which milestone owns the behaviour.

## Configuration compatibility

The Rust app reads and writes the same `config.json` as the Python apps
(`schemaVersion: 3`), including the quirks:

- **Field order is preserved.** `serde_json` runs with `preserve_order` and
  `Config` declares fields in the Python order, so untouched profiles round-trip
  byte-identically.
- **Trigger slots keep their stored shape.** `TriggerSlot::One` is the legacy
  `{...}` object, `TriggerSlot::Many` a list. A profile that was never edited
  stays an object; editing a slot writes a list, exactly as Python does.
- **Unknown action fields survive.** `Action` keeps `type` plus a flattened map,
  so a profile written by a newer version is not stripped when saved.
- **Reading is lenient, writing is explicit.** `normalize_value` fills defaults,
  accepts single actions where lists are expected, migrates old `schemaVersion`s
  and rejects nonsense; `to_value` writes the canonical shape.
- **`signature_eq` decides "dirty".** It ignores `activeModeIndex`,
  `activePreset` and `hostSlot`, because those are per-machine view state, not
  profile content — the same rule as `state.py`.
- **The host slot is machine-local.** Importing a profile, applying a preset or
  resetting keeps this machine's `hostSlot`.
- **Monitor switching is DDC/CI (VCP `0x60`).** The `monitor_input` action
  stores a target monitor id (optional) and one or more `{code, label}` inputs
  (1 entry switches directly; 2+ cycle past the current input). Auto-switching
  when OctoPad moves across a USB switcher (`monitorAutoSwitch`) lives in the
  machine-local `ui.json`, because each computer points at the other's video
  port. Linux uses `ddcutil` with a cached `--bus`; Windows calls native Win32
  `dxva2`.
- **Deliberate difference (`ha_config.json` keyring migration).** When a system
  keyring is available, the Home Assistant token is stored in the OS keyring
  (Windows Credential Manager / Linux Secret Service) and `ha_config.json`
  writes `{"url": "...", "token": "", "tokenStorage": "keyring"}`. The older
  Python app treats an empty `token` as not configured. When no keyring is
  available, the app falls back to the plain-text `{"url", "token"}` shape.

Files live in `%APPDATA%\OctoPad` (`CorePaths::shared()`); tests use
`CoreOptions::at(tempdir)` so they never touch the user's data. Writes are
atomic (temporary file + rename) so a crash cannot leave a half-written
`config.json`.

## Module map (`octopad-core`)

| Module | Responsibility |
|--------|----------------|
| `config` | schema v3 types, defaults, normalisation, migration, built-in presets |
| `protocol` | pad line parsers (`BTN:`, `HELLO`, `HOST:`), command builders (`TIMING:`, `HOST:`, `NAME:`) |
| `link` | arbitration: which input link is allowed to run a press, duplicate suppression |
| `firmware` | the pad's standalone action table (ACT2 encoding, HID keycodes, sync payload) |
| `semver` | version parsing/comparison for updates, including dev builds |
| `storage` | shared paths, atomic save, preset slugs, lenient load with reported problems |
| `command` / `snapshot` / `event` | the UI contract |
| `core` | the worker thread; see "The `core` folder" below |
| `platform` | everything operating-system specific: `create()` (system actions, audio and app listers), `data_dir()`, `windows/`, `fallback.rs` |
| `error` | `CoreError`, `Problem` |

## The `core` folder

| File | Responsibility |
|------|----------------|
| `core/mod.rs` | public API: `Core`, `CoreOptions`, `Update`, the worker loop, `broadcast`/`publish` |
| `core/state.rs` | `AppState`: configuration, dirty tracking, snapshot building, the `apply()` router |
| `core/device_io.rs` | everything that talks to the pad: lines in and out, presses, serial and BLE polling, action-table sync |
| `core/handlers/*.rs` | one `handle(state, command)` per group of `Command`s: `config`, `presets`, `device`, `console`, `system`, `home_assistant`, `update` |
| `core/tests/*.rs` | tests per area; shared fakes and helpers in `common.rs` |

`core` contains no `#[cfg]` outside tests: operating-system choices are made in
`platform::create()` and `platform::data_dir()`.

### How to add a command group

1. Add the variants to `Command` (and `Event` if the UI must be told something).
2. Add `core/handlers/<group>.rs` with `pub(in crate::core) fn handle(state: &mut AppState, command: Command) -> Vec<Event>`
   and declare it in `core/handlers/mod.rs`.
3. List the new variants in the `match` of `AppState::apply` (the compiler
   rejects a variant that no group handles).
4. Add tests in `core/tests/<group>.rs`. A feature that is not implemented yet
   answers `Event::Unsupported`, as `handlers/home_assistant.rs` does.

### How to add a platform

1. Add `platform/<os>/mod.rs` implementing `SystemActions` (any method that
   cannot work answers `ActionResult::fail` with an honest message).
2. Add a `#[cfg(<os>)]` branch to `platform::create()` (system actions, audio
   output lister, application lister) and to `platform::data_dir()`.
3. Gate the OS crates with `[target.'cfg(<os>)'.dependencies]` in
   `crates/octopad-core/Cargo.toml`; `cargo tree --target <triple> -i windows`
   must find nothing on other targets.
4. In `octopad-app`, add `shell/<os>.rs` next to `shell/windows.rs` and
   `shell/fallback.rs` (single instance and showing/hiding the window).
   `app.rs` and `pages.rs` must stay free of OS code.

## Input links

The pad can be heard over USB and Bluetooth at the same time, and a press may
arrive on both. `LinkManager` implements the Python rule set:

- the policy is `auto`, `wired` or `bluetooth`;
- `auto` prefers a connected cable and falls back to Bluetooth; a manual choice
  is honoured even when the other link is up;
- the first press runs, an identical press on the other link within
  `DEDUPE_WINDOW` (300 ms) is dropped, and the same press is allowed again after
  that window.

This is pure logic with no I/O, which is why the ported test set from
`tests/test_link_manager.py` runs without hardware.

## Deliberate differences from the Python app

- **BLE characteristics are addressed by direction, not by nickname.** The
  firmware calls its notify characteristic `TX` (`…0002`, pad → host) and its
  write characteristic `RX` (`…0003`, host → pad); the legacy Nordic UART
  fallback exposes the standard NUS pair instead (`6e400003` notify,
  `6e400002` write). Both Python apps already do this, so the Rust transports
  must as well — the names are the trap, not the UUIDs.
- **BLE lines are framed by notification.** The firmware's BLE replies carry no
  trailing newline (`bleSend` vs `Serial.println`), so the Rust transport treats
  one `TX` notification as one complete line. The Python app accumulates bytes
  and matches a regex of known prefixes; the Rust version has no state to get
  stuck in. A notification that does contain `\n` is still split.
- **The pad's version is never guessed.** An offer is made only against the
  version the pad actually reported. The Python updater falls back to the app's
  own version; that silently works while the app is 2.x and breaks for the
  Rust app's 0.1.x, where firmware 2.10.1 always looked newer. An unknown pad
  version means "connect the pad to check", not "update available".
- **The core is synchronous.** One worker thread, blocking channels, no async
  runtime yet. Transports in M1 add threads; if a transport needs async, it
  gets its own runtime inside its module, not in the UI.
- **Tray.** Closing the window hides it to the tray (ADR 0007); Quit from the
  tray menu or the core really exits. Without a tray icon the window closes
  for real. On Linux the window is closed and opened again on the same
  `OctoPadApp`, because Wayland cannot hide one.

## Where the next work goes

| Milestone | Touches |
|-----------|---------|
| M1 | new `serial`/`ble` modules in the core, `SetLinkConnected` becomes real, `Snapshot::device` fills in |
| M2 | `actions` module in the core (Windows API calls behind a trait so Linux can implement its own) |
| M3 | `apps` scanner, import/export via file picker in the app, tray via GPUI |
| M4 | `home_assistant` client, `HaState` becomes real |
| M5 | `update` module: signed feed, download, OTA over USB/BLE |
| M6 | Linux implementations behind `platform/` and `octopad-app/src/shell/` (the seam was built in M7) |
| M7 | refactor only: `core/` split, `platform::create()`, `shell/` |

The UI only has to grow controls; none of these milestones should need a change
to how the window gets its state.
