# 0008 — How `espflash` is driven for USB OTA

**Status:** open — decide in M5 before M5-04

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

_Not decided._ Record it here, with the measured binary-size/dependency impact,
before M5-04.
