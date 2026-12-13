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
| Edit a label | partial | `Command::SetLabel` works; the window has no text field yet |
| Add / remove / reorder actions | done | `AddAction`, `RemoveAction`, `MoveAction` + tests |
| Edit an action's kind and payload | planned | needs the action editor UI (tabs per trigger) |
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
| Port discovery and hot plug | partial | candidate filter + miss rule tested (M1-01); hot plug and release verified on a real pad (M1-03); physical unplug still on the checklist |
| Pad identification before talking to it | done | `WHO`/`HELLO` gate (M1-01), foreign `HELLO` rejected, name/version/host/proto/app from `INFO` (M1-05); verified on a real pad |
| BLE via Nordic UART | partial | connect, notify, write verified on a real pad (M1-04); presses and command replies wired in M1-06/07 |
| Remembered pad serial | done | `remember_pad` writes `pad_usb_serial` on identification (M1-03); BLE-only `+2` mapping not ported yet |
| Link arbitration and duplicate suppression | done | `LinkManager` + ported tests; wired to real presses and verified on a pad (M1-06) |
| Release / reconnect USB | done | `ReleaseUsb`/`ReconnectUsb`/`Quit` close or reopen the port; verified on a real pad (M1-03) |
| Presses from the pad update mode/LED state | planned | M2 |
| Switch host over the link | done | `SwitchHost` writes `HOST:n`, `HOST:OK` updates the snapshot (M1-07) |
| Rename the device over the link | done | `RenameDevice` writes `NAME:`, `NAME:OK` updates the snapshot (M1-07) |
| Sync the action table to the pad | done | paced `ACTCLR` + 48 `ACT2` + `ACTSAVE`, waits for `ACTSAVED`, aborts on `ACT:ERR` (M1-08) |

## Actions (what a press does)

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Keyboard shortcut / text injection | planned | M2 |
| Media keys | planned | M2 |
| Speaker volume and mute, mic mute | planned | M2 |
| System actions (lock, terminal, screenshot) | planned | M2 |
| Launch an application | planned | M2 |
| Audio output selection | planned | M2 |
| Bash / PowerShell script | planned | M2 |
| Delay and chained actions | planned | M2 |
| Mode toggle, host switch | planned | M2 |
| Home Assistant entity / service / webhook | planned | M4 |
| Action table on the pad (standalone keys) | partial | encoding and payload ported; transport in M1 |

## Home Assistant

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Store URL and token | planned | M4 (`ha_config.json`) |
| Test connection and report status | planned | M4 |
| Entity list, cached and refreshed | planned | M4 |
| Call a service / fire a webhook | planned | M4 |

## Applications

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Scan installed applications | planned | M3 |
| Pick an app for a launch action | planned | M3 |

## Updates

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Signed feed and manifest verification | planned | M5 (same feed as Python) |
| App update download and install | planned | M5 |
| Firmware OTA over USB (espflash) | planned | M5 |
| Firmware OTA over BLE | planned | M5 |
| Version comparison, dev builds | done | `semver` + ported tests |

## Platform

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Windows first | done | current target |
| Linux later | planned | core is platform-neutral so far; transports and actions need Linux implementations |
| Shared `%APPDATA%\OctoPad` data | done | `CorePaths::shared` |
| Never touch the other app's files while it runs | by design | README documents it |
