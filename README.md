# OctoPad (Rust)

The OctoPad desktop app, rewritten in Rust: a backend that owns every rule and a
window that only draws. It talks to the same ESP32-C3 pad over USB and Bluetooth
as the Python apps and reads the same `%APPDATA%\OctoPad` folder, so switching
between the two keeps profiles, presets and pairings.

```
crates/
  octopad-core/   device protocol, configuration, links, actions  (no UI)
  octopad-app/    GPUI window: header, sidebar, five pages         (no rules)
docs/
  plan.md               where the project is going, milestone by milestone
  milestones/           task tables with IDs, status and acceptance criteria
  architecture.md       how the split works and why
  protocol.md           the exact pad protocol over USB and Bluetooth
  testing.md            what is tested, what needs hardware, checklists
  parity-checklist.md   feature-by-feature status against the Python app
  decisions/            ADRs for the choices that are expensive to reverse
AGENTS.md               commands, invariants and the task workflow
```

## Status

Milestone M0 is in place: the whole editing model is ported and tested against
the Python behaviour (64 core tests), and the window renders it.

| Milestone | Scope | State |
|-----------|-------|-------|
| M0 | core (config, protocol, links, presets, storage) + window shell | done |
| M1 | USB serial and BLE transports, live pad state, firmware sync | done |
| M2 | action execution: keyboard, media, audio, launch app, scripts | done |
| M3 | action editor, app discovery, profile import/export, tray | done |
| M4 | Home Assistant (entities, services, webhooks) | done |
| M5 | updates: signed feed, app update, OTA over USB and BLE | done (OTA unverified on hardware) |
| M6 | Linux: transports, actions, tray, packaging | open (no hardware check) |
| M8 | Python parity and firmware compatibility | open (hardware rows todo) |
| M7 | modular core: `core/` split, one platform seam, shell seam (before M6) | done |

Task-level progress lives in [`docs/milestones/`](docs/milestones/); the
user-facing truth is [`docs/parity-checklist.md`](docs/parity-checklist.md).

Commands that belong to a later milestone answer with an `Unsupported` event
instead of failing silently, so the window never claims work it did not do.

## Build and run

Requires Rust 1.90+ with the MSVC toolchain and the Visual Studio C++ build
tools that GPUI needs.

```sh
cargo test            # 64 core tests, no hardware required
cargo run -p octopad-app
```

## Where data lives

`%APPDATA%\OctoPad` — shared with the Python builds:

| File | Meaning |
|------|---------|
| `config.json` | schema v3 profile: two modes, eight buttons, timings |
| `presets/*.json` | saved presets, named by a slug |
| `ha_config.json` | Home Assistant URL, token and entity cache |
| `pad_usb_serial` | the pad serial this machine remembers |
| `update.json` | update bookkeeping |

Both apps may read this folder, but only one should write at a time while the
other is running; save from the app you are using.

## Rules for the code

- `octopad-core` must not depend on a UI crate. If the window needs something,
  it goes into `Snapshot`, `Command` or `Event`.
- Rendering is a pure function of the snapshot; no page keeps a second copy of
  the configuration.
- Anything that touches the pad, the disk or a Windows API belongs in the core.
