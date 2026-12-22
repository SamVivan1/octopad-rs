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
| M6-03 | done | claude | 2026-12-14 | Linux actions | `SystemActions` implementation using the tools the Python app calls (`xdotool`, `wpctl`/`pactl`, `systemctl`, screenshot utility); same messages |
| M6-04 | done | claude | 2026-12-14 | Audio on Linux | output listing and switching through PipeWire/PulseAudio; mic mute |
| M6-05 | done | claude | 2026-12-14 | Tray on Linux | the M3 tray choice works under a modern desktop (AppIndicator); menu behaviour matches Windows |
| M6-06 | done | claude | 2026-12-14 | Single instance on Linux | D-Bus name or lock file; second launch raises the window |
| M6-07 | done | claude | 2026-12-14 | Config compatibility on Linux | the same `$XDG_CONFIG_HOME`/`~/.config` path the Python app uses (verify, do not assume `%APPDATA%` logic) |
| M6-08 | done | claude | 2026-12-14 | Packaging | a runnable artifact (AppImage or archive) with the GPUI runtime dependencies documented |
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
| 2026-12-14 | M6-03 | — | `platform/linux`: `LinuxSystem` ports linux-app/system_actions.py with its tool order (wtype, ydotool, xdotool; playerctl; wpctl then pactl; loginctl; gtk-launch, gio, direct Exec) and its messages. Verified against a fake runner and in WSL; not run on a real desktop. One deliberate fix: ydotool letter codes follow the QWERTY rows (the Python formula is only right for A to L) |
| 2026-12-14 | M6-04 | — | Output listing from `pactl -f json list sinks` with the text listing as fallback, default sink via `pactl get-default-sink` or wpctl; switching sets the default sink and moves playing streams; mic mute via wpctl, pactl or amixer. Fake-runner tests only |
| 2026-12-14 | M6-07 | — | Already covered by M7-04: the Linux data folder is ~/.config/octopad exactly as linux-app/config.py hard-codes it (XDG_CONFIG_HOME is not consulted); unit-tested |
| 2026-12-14 | M6-05 | — | Tray works through GTK on Linux (ADR 0014): `gtk::init` before the icon, pending GTK events drained from `Tray::poll`; no display means no tray and a closable window. Starts under WSL2 (X11) without a panic; the icon and menu are not checked on a real desktop |
| 2026-12-14 | M6-06 | — | Single instance on Linux: first launch listens on a Unix socket in $XDG_RUNTIME_DIR, a second connects (wakes the first) and exits; a stale socket from a crash is replaced; failure to bind never blocks the launch. Two tests; no D-Bus involved |
| 2026-12-14 | M6-01, M6-02 | — | Left `todo` on purpose. Serial (`serialport`, no libudev feature) and BLE (`btleplug` over BlueZ, already built for Linux) compile and their unit tests pass in WSL2, but WSL2 has no USB or Bluetooth: port identification by `WHO`, the 3-miss rule, NUS pairing and host-slot switching are unverified. |
| 2026-12-14 | M6-09 | — | Left `todo`: needs a Linux desktop with a pad (USB, BLE, both links, actions, OTA). Nothing here substitutes for it. |
| 2026-12-14 | M6-08 | — | `packaging/linux/build-archive.sh` built a release archive in WSL2 (octopad-0.1.0-linux-x86_64.tar.gz, 20 MB: binary, .desktop, icon, install.sh, README with the runtime package list). AppImage not done; the install script itself was not run |
| 2026-12-22 | M6-05 | — | Fixed: closing to the tray only minimised the window, so it stayed in the Ubuntu dock. The window now closes and the tray (or a second launch) opens a new one on the same app (ADR 0007). Checked in WSL2 with sway (Wayland) and openbox (X11): the window leaves the compositor's list, comes back from the tray menu and a second launch, and Quit exits. Not automated (needs a display); not checked on a real GNOME desktop |
