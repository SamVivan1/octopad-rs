# 0010 — `btleplug` + a private `tokio` runtime for Bluetooth LE

**Status:** accepted (M1-04)

## Context

The pad is reached over BLE as a GATT peripheral (scan, connect, notify, write).
Every cross-platform Rust BLE central crate is async.

## Decision

- `btleplug` for scanning, connecting and GATT I/O (WinRT, BlueZ, CoreBluetooth).
- `tokio` with only `rt`, `time`, `sync`, `macros`, used **inside
  `transport::ble`**: one thread (`octopad-ble`) owns a current-thread runtime.
  The worker talks to it with a `crossbeam` receiver (events) and a tokio
  unbounded sender (commands). No async type crosses the module boundary, so
  [ADR 0004](0004-synchronous-core.md) still holds for the rest of the core.
- `uuid` for the GATT UUIDs, `futures` for the notification stream.

## Consequences

- Reconnect (3 s doubling to 15 s), scanning and notifications never block the
  worker.
- The pad is identified by its advertised service UUID (`6f63746f-…0001`, or the
  Nordic UART `6e400001` fallback), or by the name `OctoPad` when the adapter hides UUIDs.
  A connected pad is not trusted before `HELLO` arrives on the console.

## Alternatives rejected

- **`bluest`.** Younger, narrower platform support.
- **Spawning a Python/bleak helper.** Defeats the point of the rewrite.
