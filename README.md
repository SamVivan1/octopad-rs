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
  architecture.md       how the split works and why
  parity-checklist.md   feature-by-feature status against the Python app
```

## Status

Milestone M0 is in place: the whole editing model is ported and tested against
the Python behaviour (64 core tests), and the window renders it.

| Milestone | Scope | State |
|-----------|-------|-------|
| M0 | core (config, protocol, links, presets, storage) + window shell | done |
| M1 | USB serial and BLE transports, live pad state, firmware sync | next |
| M2 | action execution: keyboard, media, audio, launch app, scripts | planned |
| M3 | application discovery, profile import/export, tray | planned |
| M4 | Home Assistant (entities, services, webhooks) | planned |
| M5 | updates: signed feed, app update, OTA over USB and BLE | planned |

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
