# M5 — Updates

**Goal:** the app can update itself and the pad from the same signed feed the
Python app uses, with the same refusals.

**Depends on:** M1 (USB identification, BLE connection). **Blocks:** distribution.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M5-01 | todo | — | — | Feed and manifest verification | fetch `latest.json` + `.sig` over HTTPS only, verify the ed25519 signature against the embedded key, parse assets with size/URL/version checks; a tampered or unsigned manifest is refused with a clear message |
| M5-02 | todo | — | — | Version comparison and update decision | reuse `semver`; dev builds never offer themselves; a newer app or firmware is reported with its notes URL |
| M5-03 | todo | — | — | App update download and install | download with a byte budget and progress, verify size, run the installer (or replace the portable exe), relaunch; failures leave the current install intact |
| M5-04 | todo | — | — | Firmware OTA over USB | identify the port first, then flash with `espflash` (library or bundled binary — ADR `0008`); progress and a success message that survives the relaunch |
| M5-05 | todo | — | — | Firmware OTA over BLE | chunked writes over the OTA characteristics (`…0004` control, `…0005` data), progress, resumable-or-restart decision on link loss |
| M5-06 | todo | — | — | Updates page | current app + firmware versions, "check now", release notes link, install buttons that are disabled when nothing is available, phase + progress + message |
| M5-07 | todo | — | — | Bookkeeping | `update.json` compatible with `octopad_update/controller.py`: last check, skipped version, downloaded asset |
| M5-08 | todo | — | — | Failure UX | every failure path (offline, bad signature, wrong asset, flash error, dropped link mid-OTA) has a message a user can act on; never a silent stop |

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
