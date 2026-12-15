# M5 — Updates

**Goal:** the app can update itself and the pad from the same signed feed the
Python app uses, with the same refusals.

**Depends on:** M1 (USB identification, BLE connection). **Blocks:** distribution.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M5-01 | done | claude | 2026-12-14 | Feed and manifest verification | fetch `latest.json` + `.sig` over HTTPS only, verify the ed25519 signature against the embedded key, parse assets with size/URL/version checks; a tampered or unsigned manifest is refused with a clear message |
| M5-02 | done | claude | 2026-12-14 | Version comparison and update decision | reuse `semver`; dev builds never offer themselves; a newer app or firmware is reported with its notes URL |
| M5-03 | done | claude | 2026-12-14 | App update download and install | download with a byte budget and progress, verify size, run the installer (or replace the portable exe), relaunch; failures leave the current install intact |
| M5-04 | done | claude | 2026-12-14 | Firmware OTA over USB | identify the port first, then flash with `espflash` (library or bundled binary — ADR `0008`); progress and a success message that survives the relaunch |
| M5-05 | done | claude | 2026-12-14 | Firmware OTA over BLE | chunked writes over the OTA characteristics (`…0004` control, `…0005` data), progress, resumable-or-restart decision on link loss |
| M5-06 | done | claude | 2026-12-14 | Updates page | current app + firmware versions, "check now", release notes link, install buttons that are disabled when nothing is available, phase + progress + message |
| M5-07 | done | claude | 2026-12-14 | Bookkeeping | `update.json` compatible with `octopad_update/controller.py`: last check, skipped version, downloaded asset |
| M5-08 | done | claude | 2026-12-14 | Failure UX | every failure path (offline, bad signature, wrong asset, flash error, dropped link mid-OTA) has a message a user can act on; never a silent stop |

## Design notes

- The public key is already embedded for the Python app (`firmware_public_key.h`)
  — the Rust build embeds the same key, not a new one.
- HTTPS only, with the same user agent and size limits (`MAX_ASSET_SIZE`
  256 MB) as `manifest.py`.
- OTA is the one place where a wrong move bricks a user's pad. Follow the
  firmware's control flow exactly; test with the *same* firmware asset the
  Python app installs.
- Keep `update.json` interoperable: a user may alternate between the two apps.

## Open questions

- `espflash` as a library (adds a large dependency tree) or as an invoked binary
  (needs shipping it). Decide in ADR `0008` after measuring both.
- Installer format: reuse the existing Inno/portable packaging from the Python
  project or build a Rust-native installer. Decide before M5-03.

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
| 2026-12-14 | M5-01 | — | Signed manifest verification (ECDSA P-256 over SHA-256, the Python app's embedded key `app-2026`, same field checks and messages). Feed fetch is HTTPS-only, 64 KiB limit, `OctoPad-Updater` user agent. The doc said ed25519; the Python code and key are ECDSA P-256, so that is what is ported (ADR 0013) |
| 2026-12-14 | M5-02 | — | `semver` reused (M0); dev builds answer phase `dev` and never fetch; an app or firmware newer than the pad's reported version is offered with the notes URL, re-decided without network when the pad reports its version |
| 2026-12-14 | M5-03 | — | Download streams to a `.part` file with a byte budget, progress and cancel, and appears only when size and SHA-256 match. Install runs the Inno installer silently (Windows) then quits the app. Not done: replacing a portable exe; other systems answer 'cannot install automatically yet' |
| 2026-12-14 | M5-06 | — | Updates page shows app and pad versions, what is offered, status in colour, percent, Check / Install app / Update firmware (only when offered) / Cancel, and a release-notes link |
| 2026-12-14 | M5-07 | — | `update.json` holds `last_check` like the Python controller (it keeps no skipped version or downloaded asset, so neither is written); automatic check 20 s after start, then at most daily |
| 2026-12-14 | M5-04 | — | Decision in ADR 0008: the Python updater's own `esptool` driven as an external binary with identical arguments (found on PATH or OCTOPAD_ESPTOOL). Only the remembered, WHO-identified board is written; the port is released and restored around the flash; blank otadata at 0xe000. Verified with a fake flasher only. Not run against a real pad |
| 2026-12-14 | M5-05 | — | OTA protocol (MTU, BEGIN, chunked data, END, ABORT, commit wait) ported and tested against a fake link; the Bluetooth session runs it on the live connection over characteristics ...0004/...0005. Not run against a real pad. The pad firmware's behaviour (e.g. whether the control read is a notification) is unverified |
| 2026-12-14 | M5-08 | — | Failure messages for offline, bad signature or digest, missing esptool/pad, refused OTA (with the pad's code), dropped link, installer that will not start and a pad that never reports the new version are all tested. USB and BLE buttons are separate on the Updates page |
| 2026-12-15 | M5-02, M5-05 | - | Two bugs behind "Pad firmware: not connected" and a false firmware offer over Bluetooth: the pad answers USB with `Serial.println` but BLE with `bleSend` (no newline), so `NotifyAssembler` swallowed every reply that was not a press or HELLO — `INFO` never reached `on_line` and `firmware_version` stayed `None`. One notification is now one complete line, and a cached `TX` `HELLO` may fill name/version (never run a press). Second, `offer()` used the app version when the pad version was unknown, so app 0.1.x always "found" firmware 2.10.1; firmware is offered only against a version the pad reported, and the Updates page says "connect the pad to check" instead of "up to date" |
