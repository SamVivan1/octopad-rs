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
| Save / apply / delete user presets (slugged) | done | `storage`, `Command::*Preset` |
| Import / export a profile | partial | core round-trips the JSON; export goes to the console until a file picker exists |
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
| Console scrollback | partial | shows what the core emits; no command box, no port picker |
| Collapsible sidebar | done | menu button |
| Toast / failure banner | done | `message_bar` |
| Tray icon and menu | planned | M3 |
| Single-instance activation | planned | M3 |

## Device links

| Behaviour | Status | Notes |
|-----------|--------|-------|
| Port discovery and hot plug | planned | M1 (`serialport`) |
| Pad identification before talking to it | planned | M1 (serial + `WHO`/`INFO`) |
| BLE via Nordic UART | planned | M1 (`btleplug`, NUS UUIDs) |
| Remembered pad serial | planned | M1 (uses `pad_usb_serial`) |
| Link arbitration and duplicate suppression | done | `LinkManager` + ported tests |
| Release / reconnect USB | partial | commands exist, transport lands in M1 |
| Presses from the pad update mode/LED state | planned | M2 |
| Switch host over the link | planned | M1 (`HOST:x`) |
| Rename the device over the link | planned | M1 (`NAME:`) |
| Sync the action table to the pad | partial | payload builder done (`firmware::sync_payload`); sending is M1 |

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
