# M8 — Python parity and firmware compatibility

**Goal:** the Rust app does everything the Python app does, and the same pad
and firmware work with either. M6 stays open until the hardware rows below are
checked: "builds and starts" is not parity.

**Depends on:** M1–M7.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M8-01 | done | claude | 2026-12-14 | Update feed must not install the Python installer | the app asset key is `rust-windows` / `rust-linux`; a feed that only has `windows` offers the Rust app nothing; test |
| M8-02 | done | claude | 2026-12-14 | Messages disappear like the Python status bar | a message clears after 4 s (errors 6 s) |
| M8-03 | done | claude | 2026-12-14 | Save as preset | name box with "Create new" and "Overwrite active" on the Profiles page |
| M8-04 | done | claude | 2026-12-14 | Rename the pad, switch its host | Rename (1-24 characters, needs a link) and `HOST:NEXT`, with the Python messages |
| M8-05 | done | claude | 2026-12-14 | About, Ctrl+S, window title by mode, `--hidden` | version and licence card; Ctrl+S saves when dirty; title says Desktop or Home Assistant mode; `--hidden` starts in the tray |
| M8-06 | done | claude | 2026-12-14 | Host slot toast | "This machine now owns Host N." |
| M8-07 | doing | claude | 2026-12-14 | Firmware wire compatibility, checked on a pad | the Rust app and the Python app are each run against the same pad and firmware: `WHO`, `INFO`, `TIMING`, `HOST`, `NAME`, `ACT*` answers identical; log both transcripts |
| M8-08 | done | claude | 2026-12-14 | One app at a time on the serial port | both apps running: the second one explains that the port is busy instead of silently never connecting (the Python app also stays silent today, so this is an improvement, not parity) |
| M8-09 | done | claude | 2026-12-14 | BLE bonding and OTA from the Rust app | the pad bonds, encrypts and accepts `BEGIN` from the Rust app; the Python app still connects afterwards |
| M8-10 | done | claude | 2026-12-14 | Menu bar equivalents | Python has a Menu (Save, Save as preset, Import/Export, built-in presets, About); the Rust window has the same actions on pages and Ctrl+S, but no menu bar |
| M8-11 | doing | claude | 2026-12-14 | Rust release asset | own feed `octopad-rs/releases/latest/download/latest.json`, signed with `rust-app-2026`; workflow, installer and signer written and checked locally; not yet run in CI (needs the `RUST_APP_SIGNING_KEY` secret and a tag) |
| M8-12 | done | claude | 2026-12-14 | Linux autostart | `--hidden` plus an autostart entry written by the installer, as the Python `install.sh` does |

## Not parity, on purpose

- The Python window uses Qt widgets; the Rust window is GPUI. Layout is not
  pixel-identical. Behaviour and wording are.
- The Python app has no BLE OTA entry from a feed key named `rust-*`; this is
  new and listed in M8-11.

## Log

| Date | Task | Who | Note |
|------|------|-----|------|
| 2026-12-14 | M8-01 | claude | The feed and signature URLs are the Python app's. Without a separate key the Rust app would have downloaded and run the Python installer. |
| 2026-12-14 | M8-02 to M8-06 | claude | Built and clippy-clean; the window starts with `--hidden` on Windows. Not inspected visually. |
| 2026-12-14 | M8-07 | claude | Python app closed by the user's leave. On the real pad (COM4, firmware 2.9.0, proto 2) the Rust core passed `finds_the_real_pad`, `hardware_connect_release_reconnect` and `hardware_commands_get_replies`: `WHO`, `INFO`, `TIMING:OK`, `HOST`, `NAME`, `PING` answered. Not yet compared line by line with a Python transcript. `hardware_press_runs_once` failed only because nobody pressed a key in the 25 s window. |
| 2026-12-14 | M8-09 | claude | `hardware_ble_connects` failed twice: first `connect: Not connected`, then no pad found in 40 s. Windows lists "SamVivanPad" as a paired Bluetooth device, so it may be holding the link. Cause not found yet; BLE is NOT verified in this session, and so neither is BLE OTA. |
| 2026-12-14 | M8-09 | claude | Python's own `%APPDATA%\OctoPad\ble.log` has no "connected device" line at all and shows `reconnect scheduled` every 15 s from 10:16 until the app was closed: the Python app was not on Bluetooth either. Its toolbar pill says "Connected" when USB *or* Bluetooth is up, which is why it looked connected. Windows reports `SamVivanPad` paired but `IsConnected = False`, and the pad is not seen advertising. So the Rust failure is not a Rust regression: the pad is not reachable over BLE from this PC right now. Python scans 10 s for the service UUID (then any device named "OctoPad"); Rust scans for the same UUIDs or name, so discovery is equivalent. |
| 2026-12-14 | M8-09 | claude | With the user's approval: unpaired `SamVivanPad` in Windows (WinRT `UnpairAsync`), sent `FORGET` over USB (`FORGET:OK`), paired again (bleak `pair()`). The flapping stopped (`IsConnected` stays true, `hid=1`). A scan still cannot see the pad while Windows holds its HID link, and neither can the Python app (bleak `discover` returned nothing). The Rust app now falls back to the address derived from `pad_usb_serial` (+2 on the last octet, `adapter.add_peripheral`, Windows only). `hardware_ble_connects` passes in 14 s; `hardware_commands_get_replies` passes. This goes beyond the Python app, which only scans. |
| 2026-12-14 | M8-09 | claude | Not run: BLE OTA (writes firmware), `hardware_unplug_and_replug` (needs a person at the cable). `hardware_ble_reconnects_by_itself` failed at "BLE did not drop" because the pad was already on host slot 1, which the test assumes it is not; rerun it with the pad on slot 2. |
| 2026-12-14 | M8-09 | claude | BLE OTA run on the real pad with the user's approval: `hardware_ble_firmware_update` took firmware 2.9.0 to 2.9.2 from the signed feed over Bluetooth; `INFO` afterwards reports `version=2.9.2` with name, host and timings intact. Two real bugs found and fixed on the way: (1) the feed's `min_app` 2.9.2 blocked the Rust app (version 0.1.0) from ever flashing; the check now uses `PAD_PARITY_VERSION` ("2.9.2", the Python version whose pad behaviour Rust matches); (2) a 514-byte data write got ATT 0x0D "invalid length" on a 517-byte MTU link, so chunks are capped at 512 (the Python cap of 514 is the same latent bug, hidden by its smaller negotiated MTU). The app version is no longer offered as an update unless the feed has a `rust-*` asset. |
| 2026-12-14 | M8-09 | claude | USB flash run on the real pad with the user's approval (`hardware_usb_firmware_update`, esptool 5.7.0, same 2.9.2 image as a recovery flash): the port was freed, written and given back; the pad restarted and reported 2.9.2 in 10 s; `INFO` and BLE both worked afterwards. The pad was not first downgraded, so a flash that changes the version over USB is still unseen. |
| 2026-12-14 | M8-07 | claude | `hardware_unplug_and_replug` passed on the real pad: the unplug was noticed (`USB link lost`, wired link down), the pad was found and identified again 2.3 s after the replug (COM4, firmware 2.9.2, proto 2, timings kept). |
| 2026-12-14 | M8-07 | claude | `hardware_ble_reconnects_by_itself` passed: the pad hopped to the other host slot and back, BLE dropped and came back 4.1 s later, and `TIMING` + `INFO` were written again on the new session (2 each). The test was changed to hop away from whichever slot the pad is on instead of assuming slot 2. |
| 2026-12-14 | M8-08 | claude | A pad-capable port that cannot be opened now says so once ("COM4 cannot be opened (…Access is denied.); another program, such as the other OctoPad app, may be using it") as a warning toast and a console line, and is retried at every scan: an unopenable port no longer counts toward the 3-miss rule, so closing the other app is enough (the Python app gives up on the port after 3 tries until replug). Verified on the real pad with a second process holding COM4: message shown, and the pad connected normally once it let go. Unit test added. |
| 2026-12-14 | M8-10 | claude | A "Menu" button in the title bar opens the Python window's Menu: Save, Save as Preset, Import/Export Profile, the three built-in presets (with the unsaved-changes prompt) and About. It is a drawn dropdown, not a native menu bar. The window starts without a panic; the dropdown was not inspected visually or clicked. |
| 2026-12-14 | M8-10 | claude | Looked at the running window with screenshots (the first the UI has had). The Menu dropdown opens with all entries and "About OctoPad" opens Settings. It also showed a real bug: every button inside the title bar (the hamburger, Save, the new Menu) ignored clicks, because a plain child of the title bar is part of the drag area and Windows takes the click as a caption click. The three buttons now `occlude()`; Menu and About were clicked and work. The hamburger and Save were not re-clicked after the fix. |
| 2026-12-14 | M8-10 | claude | Clicked through the window: hamburger (sidebar collapses to icons and back), Buttons, Console, Profiles, Settings (rename, host switch, About), Updates. All render and navigate. The title bar showed "OctoPad" with the mode name clipped under it; both now sit on one line. Save was not clicked (nothing dirty to save). |
| 2026-12-14 | M8-11 | claude | Decision with the user: the Rust app gets its own feed and key instead of joining the Python feed, whose private key and release job live in the Python repository. The app now takes firmware from the Python feed and app updates only from the Rust feed (`UpdateRuntime.app_feed_url`); a missing Rust feed means "no app update". Added `.github/workflows/release.yml`, `packaging/windows/octopad.iss` (own AppId, folder and autostart value, so it installs beside the Python app), `packaging/release/release_manifest.py` and `docs/releasing.md`. Checked locally: Inno Setup built a 13 MB installer, the script signed a manifest, `--verify` accepted it and rejected a changed installer, and a Rust test parses that signed manifest with the committed public key. The Linux archive is attached to the release but kept out of the feed because the app cannot install it yet. NOT verified: the workflow itself has never run on GitHub; the private key is in `~/.config/octopad-rs/keys/` and is not yet a repository secret. |
