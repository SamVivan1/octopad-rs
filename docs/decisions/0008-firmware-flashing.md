# 0008 — How `espflash` is driven for USB OTA

**Status:** accepted (M5-04)

## Context

USB recovery flashing uses `espflash` in the Python app
(`octopad_update/usb.py` invokes it as a subprocess). The Rust app needs the same
capability, with the same safety rules: identify the board first, never flash a
foreign ESP32-C3.

## Options

| Option | Pros | Cons |
|--------|------|------|
| `espflash` as a library | no external binary, typed errors, progress callbacks | large dependency tree; version pinning becomes our problem |
| `espflash` as a bundled binary | same tool as the Python app, easy to match behaviour | must ship the binary per platform; version skew |
| System `espflash` | nothing to ship | user must install it; not a real option for a desktop app |
| Speak the serial bootloader protocol ourselves | smallest binary | re-implements a niche protocol; high brick risk |

## Criteria

1. Same flashing result as the Python updater for the same asset.
2. A failed flash leaves a device that can be flashed again.
3. No board is touched before `WHO` identifies it.
4. Progress is reportable to the Updates page.
5. Packaging stays reasonable (size, licence).

## Decision

Drive an **external flasher binary**, and use the one the Python updater
already uses: `esptool`, with the same arguments
(`--chip esp32c3 --port <port> write_flash 0xe000 <blank otadata> 0x10000
<image>`). This is the "bundled binary" option with the tool that produced the
bytes users have flashed so far, so criterion 1 holds by construction.

- `espflash` as a library is rejected: a large dependency tree for a path that
  runs rarely.
- The program is found on `PATH`, or through `OCTOPAD_ESPTOOL`. A missing tool
  is reported as "esptool is not installed"; shipping it with the installer is
  a packaging task, not a code one.
- Only the board whose USB serial number is in `pad_usb_serial` (written after
  it answered `WHO`) is ever written; the serial port is released before the
  flash and taken back afterwards, also on failure.
- A cancel counts only before esptool starts: it cannot stop halfway.

## Consequences

- No new Rust dependency.
- The flash itself is exercised only by a fake in tests; nothing in the suite
  writes to a real board.
