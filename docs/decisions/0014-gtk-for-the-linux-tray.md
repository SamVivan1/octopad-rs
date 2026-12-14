# 0014 — `gtk` for the Linux tray

**Status:** accepted (M6-05)

## Context

`tray-icon` (ADR 0007) draws the Linux tray icon and menu through GTK and
requires the application to initialise GTK and run its event loop. GPUI has
its own loop and never does either, so on Linux the icon would not appear and
menu clicks would never be delivered.

## Decision

Depend directly on `gtk` 0.19, on Linux only (the version `tray-icon` already
pulls in, so nothing new is compiled). `Tray::new` calls `gtk::init()` and
returns `None` when it fails (no display), which keeps the window closable for
real. `Tray::poll`, already called on a timer by the window, drains pending GTK
events.

## Consequences

- Building on Linux needs the GTK 3 and AppIndicator development packages
  (`libgtk-3-dev`, `libayatana-appindicator3-dev`, `libxdo-dev`); this is listed
  in the packaging notes of M6-08.
- Menu latency is the poll interval, which is fine for a menu.
- Untested on a real desktop session: only that it builds and starts.
