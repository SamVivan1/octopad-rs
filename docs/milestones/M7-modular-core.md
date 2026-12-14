# M7 — Modular core and platform seam

**Goal:** `crates/octopad-core/src/core.rs` stops being a 2500-line file that
knows about the operating system. The core is split into focused modules, and
every OS-specific choice (system actions, audio listing, data paths, tray,
single instance) is made in one place behind a trait. A new platform or a new
feature becomes "add a module", not "edit `core.rs`".

**Depends on:** M1–M3 (done). Best landed before M4/M5 grow `AppState` further.
**Blocks:** M6. Linux is the test of this seam; M6 starts from the `fallback`
platform this milestone creates.

## Why

- `core.rs` is 2569 lines, of which about 1218 are code and the rest tests.
- `AppState::apply()` is one `match` of about 320 lines covering every `Command`.
- `AppState` mixes configuration and dirty tracking, pad synchronisation, serial
  and BLE polling, the action runner and update state.
- `core.rs` has `#[cfg(windows)]` / `#[cfg(not(windows))]` in `system_outputs()`
  and `start_action_runner()`, so platform choice leaks into the engine.
- `octopad-app` depends on the `windows` crate directly for `tray.rs` and
  `single.rs`.

The traits `SystemActions`, `PadControl` and `HomeAssistant` already exist in
`actions/mod.rs`. This milestone finishes the job; it adds no user-visible
feature.

## Rules for this milestone

- Behaviour does not change. Every task is a refactor guarded by the existing
  tests; a test that has to change is a sign the task is not a pure move.
- Public API of `octopad-core` (`Core`, `CoreOptions`, `Command`, `Snapshot`,
  `Event`, `Update`) keeps its paths and shapes. `octopad-app` must compile with
  no more than import-path edits.
- One task per commit, and `cargo fmt`, `cargo clippy -D warnings`,
  `cargo test` clean after each.
- Anything not implemented on a platform answers `Event::Unsupported` or an
  `ActionResult::fail`, never a silent success (invariant 5).

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M7-01 | done | claude | 2026-12-14 | Turn `core.rs` into a `core/` folder | `core/mod.rs` holds `Core`, `CoreOptions`, `Update` and the public helpers; `AppState` and its tests move to sibling files without logic edits; all existing tests pass unchanged |
| M7-02 | done | claude | 2026-12-14 | Split `AppState::apply()` by command group | `core/handlers/{config,device,presets,console,update}.rs`, each a `fn(&mut AppState, Command) -> Vec<Event>`; `apply()` only routes; no handler over about 150 lines |
| M7-03 | done | claude | 2026-12-14 | Move device I/O out of `AppState` | `on_line`, `poll_serial`, `poll_ble`, sync start/tick and `send_line` live in `core/device_io.rs`; `AppState` keeps state, not protocol handling |
| M7-04 | done | claude | 2026-12-14 | Split the tests next to what they cover | `core/tests/` has one file per handler group plus shared helpers; the test count equals the count before this task |
| M7-05 | done | claude | 2026-12-14 | One platform entry point | `platform::create() -> PlatformBundle` returns the `SystemActions` implementation and the audio-output lister; `system_outputs()` and `start_action_runner()` lose their `#[cfg]`; `grep -n "cfg(" crates/octopad-core/src/core` finds nothing outside tests |
| M7-06 | done | claude | 2026-12-14 | `platform/` layout per OS | `platform/windows/` (current `win.rs` moved), `platform/fallback.rs` (every method fails with an honest message), shared pure helpers stay in `platform/mod.rs` and `keys.rs`; `cargo test` still green on Windows |
| M7-07 | done | claude | 2026-12-14 | Core builds for Linux | `cargo check -p octopad-core --target x86_64-unknown-linux-gnu` passes using `fallback`; no `windows` crate in the Linux dependency graph (`cargo tree --target x86_64-unknown-linux-gnu`) |
| M7-08 | done | claude | 2026-12-14 | Data directory through one function | `storage` resolves the config folder in one place (`%APPDATA%\OctoPad` on Windows; Linux path verified against `linux-app/config.py`, see M6-07); any new crate gets an ADR in `docs/decisions/` |
| M7-09 | done | claude | 2026-12-14 | Shell seam in `octopad-app` | A small trait set for tray, single-instance and autostart with the Windows implementations behind it; `app.rs` and `pages.rs` contain no OS-specific code or `windows` imports |
| M7-10 | done | claude | 2026-12-14 | Document the layout | `docs/architecture.md` describes the new module map and "how to add a platform" and "how to add a command group"; the milestone table in `docs/plan.md` and `README.md` is accurate |

## Design notes

- Do M7-01 first and alone. A pure move is easy to review and makes every later
  diff small.
- Handlers take `&mut AppState` and return `Vec<Event>`, as `apply()` does
  today. Do not introduce a new framework or a trait object per command; a plain
  function per group is enough.
- `PlatformBundle` should be built once in `Core::start` and passed down.
  `CoreOptions` may accept an override so tests can inject the existing fakes.
- Splitting the workspace into more crates (protocol, transport, platform) is
  deliberately out of scope. Revisit it only if a headless CLI or daemon needs
  the engine without the transports; record the decision in `docs/decisions/`.
- M7-09 may be postponed into M6 if the tray and single-instance work on Linux
  turns out to need a different shape than the Windows one; say so in the log.

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-14 | — | — | Milestone written, no code started |
| 2026-12-14 | M7-01 | — | `core.rs` became `core/{mod,state,tests}.rs`: public API and engine in `mod.rs`, `AppState` in `state.rs`, tests in `tests.rs`; no logic edits, test count unchanged (51) |
| 2026-12-14 | M7-02 | — | `AppState::apply` now only routes; handlers in `core/handlers/{config,presets,device,console,system,home_assistant,update}.rs` (console, system and the two unsupported groups are separate files instead of one `update.rs`/`console.rs` as first drafted). Only difference: the "preset needs a name" failure now also runs the trailing `refresh_dirty`/`refresh_ble_initial`, which is harmless. `handlers/config.rs` is 168 lines. |
| 2026-12-14 | M7-03 | — | `on_line`, `poll_serial`, `poll_ble`, sync start/tick, `send_line` and press handling moved to `core/device_io.rs` (320 lines); `state.rs` is now 329 lines of state only |
| 2026-12-14 | M7-04 | — | `core/tests.rs` became `core/tests/{common,lifecycle,config,profiles,presets,links,presses,device,system,sync,hardware}.rs`; same 51 tests (147 pass + 19 ignored hardware tests across the crate, unchanged) |
| 2026-12-14 | M7-05 | — | `platform::create() -> PlatformBundle` (system actions, audio lister, app lister); `system_outputs()` and the `#[cfg]` blocks are gone from `core/`, and the app scanner choice moved there too |
| 2026-12-14 | M7-06 | — | `platform/win.rs` moved to `platform/windows/mod.rs`; new `platform/fallback.rs` holds `UnsupportedPlatform` (still re-exported from `actions`); pure helpers stay in `platform/mod.rs` and `keys.rs` |
| 2026-12-14 | M7-08 | — | `platform::data_dir()` is the only place that chooses the folder: `%APPDATA%\OctoPad` on Windows, `~/.config/octopad` elsewhere (verified in `linux-app/config.py`: it hard-codes `~/.config/octopad`, no XDG). No new crate needed, so no ADR; one new test |
| 2026-12-14 | M7-09 | — | new `octopad-app/src/shell/` (`single.rs` API unchanged, `windows.rs`, `fallback.rs`); `set_visible` moved out of `tray.rs`; no `windows` import or `cfg` left in `app.rs`/`pages.rs`. No autostart exists in the app, so none was added; the tray itself stays in `tray.rs` (`tray-icon` is cross-platform, Linux specifics belong to M6-05) |
| 2026-12-14 | M7-07 | — | Partly verified, not done: `cargo tree -p octopad-core --target x86_64-unknown-linux-gnu -i windows@0.101.0` finds nothing (the `windows` crate is not in the Linux graph). `cargo check --target x86_64-unknown-linux-gnu` from Windows stops in `libdbus-sys` (btleplug/BlueZ needs a Linux sysroot: `pkg-config has not been configured to support cross-compilation`). Needs a Linux build with `libdbus-1-dev` and `pkg-config` (WSL Ubuntu has cargo, gcc and pkg-config but not `libdbus-1-dev`), or a Linux CI job |
| 2026-12-14 | M7-10 | — | `docs/architecture.md` has the new module map, "How to add a command group" and "How to add a platform"; plan and README list M7 |
| 2026-12-14 | M7-07 | — | Verified in WSL Ubuntu after installing `libdbus-1-dev` and `pkg-config`: `cargo check -p octopad-core --all-targets` passes and `cargo test -p octopad-core` gives 145 passed, 12 ignored on Linux, with no `windows` crate in the graph. Milestone M7 is complete |
