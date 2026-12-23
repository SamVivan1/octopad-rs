# Parity checklist

What the Rust app has to match in the Windows Python app
(`windows-app/`), and where it stands.

Status: **done** = ported and covered by a test or visible in the window ·
**partial** = the model works but part of the surface is missing ·
**planned** = not started.

## Configuration and editing

| Behaviour | Status | Where |
|-----------|--------|-------|
| Read schema v3 `config.json`, fill defaults | done | `config::normalize_value`, `storage::load_config` |
| Migrate older schema versions | done | `config::migrate` |
| Write the canonical shape, same key order | done | `Config::to_value`, `storage::save_config` |
| Leftover actions keep their fields | done | `Action::fields` |
| Legacy single action vs list per trigger | done | `TriggerSlot::{One,Many}` |
| Dirty flag ignores mode, preset and host slot | done | `Config::signature_eq` |
| Factory layout and labels | done | `config::default_config` |
| Built-in presets (3) | done | `config::BUILT_IN_PRESETS` |
| Save / apply / delete user presets (slugged) | done | `storage`, `Command::*Preset`; confirmations and modified marker (M3-12) |
| Import / export a profile | done | native open and save dialogs (M3-06, M3-07); exported JSON is the same shape the Python app reads |
| Edit a label | done | label field in the inspector sends `SetLabel` |
| Add / remove / reorder actions | done | `AddAction`, `RemoveAction`, `MoveAction` + tests |
| Edit an action's kind and payload | done | action editor with kind menu and forms per trigger; not compared field by field with the Python editor |
| Timing fields | done | `Command::SetTiming`, Settings page |
| Host slot is machine-local | done | `Command::SetHostSlot` + tests |
| Choose input link policy | done | `Command::SetInputLink` + tests |

## Window

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Follows Windows light/dark | done | `window.appearance()` → `Theme::change` |
| Five pages: Buttons, Console, Profiles, Settings, Updates | done | `pages.rs` |
| Two modes (Desktop / Home Assistant) | done | mode switch above the key grid |
| Eight key cards with trigger dots | done | `key_card` |
| Inspector with three trigger sections | done | `inspector`, `trigger_section` |
| Save button reflects the dirty flag | done | header |
| Status pills: USB, Bluetooth, input link | done | `pills` |
| Console scrollback | done | command box with history, port picker, clear, pause, copy (M3-08) |
| Collapsible sidebar | done | menu button |
| Toast / failure banner | done | `message_bar` |
| Tray icon and menu | done | `tray.rs`, ADR 0007 (M3-09) |
| Single-instance activation | done | `single.rs` (M3-10) |

## Device links

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Port discovery and hot plug | partial | candidate filter + miss rule tested (M1-01); hot plug and release verified on a real pad (M1-03); physical unplug and replug verified on a real pad (M8-07) |
| Pad identification before talking to it | done | `WHO`/`HELLO` gate (M1-01), foreign `HELLO` rejected, name/version/host/proto/app from `INFO` (M1-05); verified on a real pad |
| BLE via Nordic UART | partial | connect, notify, write verified on a real pad (M1-04); presses and command replies wired in M1-06/07 |
| Remembered pad serial | done | `remember_pad` writes `pad_usb_serial` on identification (M1-03); BLE-only `+2` mapping not ported yet |
| Link arbitration and duplicate suppression | done | `LinkManager` + ported tests; wired to real presses and verified on a pad (M1-06) |
| Release / reconnect USB | done | `ReleaseUsb`/`ReconnectUsb`/`Quit` close or reopen the port; verified on a real pad (M1-03) |
| Presses from the pad update mode/LED state | done (no pad check) | M2 |
| A pad press lights its key; the pad's layer shows and the layer tab follows it | done (no pad check) | M8-14 |
| Switch host over the link | done | `SwitchHost` writes `HOST:n`, `HOST:OK` updates the snapshot (M1-07) |
| Rename the device over the link | done | `RenameDevice` writes `NAME:`, `NAME:OK` updates the snapshot (M1-07) |
| Sync the action table to the pad | done | paced `ACTCLR` + 48 `ACT2` + `ACTSAVE`, waits for `ACTSAVED`, aborts on `ACT:ERR` (M1-08) |

## Actions (what a press does)

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Keyboard shortcut / text injection | done (no pad check) | M2 |
| Media keys | done (no pad check) | M2 |
| Speaker volume and mute, mic mute | done (no pad check) | M2 |
| System actions (lock, terminal, screenshot) | done (no pad check) | M2 |
| Launch an application | done (no pad check) | M2 |
| Audio output selection | done (no pad check) | M2 |
| Bash / PowerShell script | done (no pad check) | M2 |
| Delay and chained actions | done (no pad check) | M2 |
| Mode toggle, host switch | done (no pad check) | M2 |
| Home Assistant entity / service / webhook | done | entity picker, service chips and webhook URL field in the action editor (M4-07); run by `LiveHomeAssistant` (M4-08) |
| Action table on the pad (standalone keys) | partial | encoding and payload ported; transport in M1 |

## Home Assistant

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Store URL and token | done | `ha_config.json` with the Python keys, owner-only on Unix, token never in a snapshot (M4-02, M4-06) |
| Test connection and report status | done | Python messages; header pill and tray line (green connected, amber checking, red disconnected), refreshed every 30 s (M4-01, M4-09) |
| Entity list, cached and refreshed | done | `ha_entities_cache.json` shared with the Python app; refreshed at startup and on demand (M4-03) |
| Call a service / fire a webhook | done | 5 s and 4 s timeouts, Python messages (M4-04, M4-05) |

## Applications

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Scan installed applications | done (no pad check) | M3 |
| Pick an app for a launch action | done (no pad check) | M3 |

## Updates

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Signed feed and manifest verification | done | same feed, key and refusals as Python (M5-01) |
| App update download and install | done | checksummed download, silent Inno install, app quits (M5-03); on Debian/Ubuntu the `.deb` through `pkexec apt-get`, not yet run on a real desktop (M8-27); portable replace not ported |
| Firmware OTA over USB (esptool) | done | run on a real pad: same-version recovery flash with esptool 5.7.0 (M8-09) |
| Firmware OTA over BLE | done | run on a real pad, 2.9.0 to 2.9.2 over Bluetooth (M8-09); chunk cap 512, not Python's 514 |
| Version comparison, dev builds | done | `semver` + ported tests |

## Platform

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Windows first | done | current target |
| Linux | partial | builds, tests and starts under WSL2; actions, audio, apps, tray, single instance and packaging written (M6); BLE, USB and every action unchecked on a real desktop with a pad |
| Shared `%APPDATA%\OctoPad` data | done | `CorePaths::shared` |
| Never touch the other app's files while it runs | by design | README documents it |

## Rows added by M8

| Behaviour | Status | Where |
|-----------|--------|-------|
| App update never installs the Python installer | done | `rust-*` asset key (M8-01) |
| Save as preset, rename the pad, switch host, About, Ctrl+S, `--hidden`, expiring messages | done | M8-02 to M8-06; not inspected visually |
| Same pad and firmware work with both apps | todo | M8-07, M8-09 need a pad |
