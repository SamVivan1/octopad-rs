# M6 — Linux

**Goal:** the same app on Linux, with the same behaviour, packaging and checks.

**Depends on:** M1–M5 (their platform seams must hold) and
[M7](M7-modular-core.md), which creates the `platform::create()` entry point
and the `fallback` platform this milestone fills in. Linux is the test of
whether the split was done properly: if porting needs changes outside the
`platform` modules, that is a design bug to fix, not to work around.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M6-01 | todo | — | — | Linux serial transport | `serialport` works unchanged; port identification by `/dev/ttyACM*` + `WHO`, same 3-miss rule; no udev rule needed for a plain user session (document what is needed if it is) |
| M6-02 | todo | — | — | Linux BLE transport | BlueZ through `btleplug`; NUS pairing/bonding as in `linux-app/ble_bridge.py`; host slot switching behaves the same |
| M6-03 | todo | — | — | Linux actions | `SystemActions` implementation using the tools the Python app calls (`xdotool`, `wpctl`/`pactl`, `systemctl`, screenshot utility); same messages |
| M6-04 | todo | — | — | Audio on Linux | output listing and switching through PipeWire/PulseAudio; mic mute |
| M6-05 | todo | — | — | Tray on Linux | the M3 tray choice works under a modern desktop (AppIndicator); menu behaviour matches Windows |
| M6-06 | todo | — | — | Single instance on Linux | D-Bus name or lock file; second launch raises the window |
| M6-07 | todo | — | — | Config compatibility on Linux | the same `$XDG_CONFIG_HOME`/`~/.config` path the Python app uses (verify, do not assume `%APPDATA%` logic) |
| M6-08 | todo | — | — | Packaging | a runnable artifact (AppImage or archive) with the GPUI runtime dependencies documented |
| M6-09 | todo | — | — | Linux hardware checklist | USB, BLE, both-links, pad state, actions, OTA checked on Linux and signed off in the log |

## Design notes

- Verify the Linux data directory from `linux-app/config.py` before writing code;
  do not translate the Windows path by guesswork.
- The core must build for Linux with no Windows crate in the dependency graph:
  gate Windows dependencies with `[target.'cfg(windows)'.dependencies]`.
- GPUI on Linux needs a Wayland/X11 session and a GL stack; check the supported
  configurations early (M6-01 can start with a headless core + CLI harness if
  GPUI is the blocker).

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
