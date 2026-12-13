# 0009 — `serialport` for USB serial

**Status:** accepted (M1-01)

## Context

M1 needs to enumerate USB serial ports (vendor id, serial number) and read and
write the pad's CDC port on Windows, macOS and Linux.

## Decision

Use the `serialport` crate with `default-features = false`. That drops the
`libudev` link dependency on Linux (enumeration falls back to sysfs), which keeps
the build free of system packages. Port enumeration returns the USB vendor id
and serial number that the pad rules need.

## Consequences

- The transport code sits behind the `Link` trait, so tests use a fake link and
  never need hardware.
- Re-check Linux enumeration in M6; if sysfs enumeration proves too thin, enable
  the `libudev` feature there.

## Alternatives rejected

- **Hand-written Win32/termios.** More code, three platforms to maintain.
- **`tokio-serial`.** Pulls an async runtime in against [ADR 0004](0004-synchronous-core.md).
