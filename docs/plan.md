# Plan

The goal is full end-to-end parity with the Windows Python app, then Linux, with
a core that any UI can drive. This file is the map; the milestone files are the
work.

## Principles

- **Parity first.** The Python apps are the specification. A behaviour that is
  not ported yet is marked, never imitated.
- **The core is the product.** If a feature only exists in the window, it does
  not exist.
- **Small, verifiable steps.** Every task names what proves it is done. No task
  is "wire up everything".
- **Honest state.** `Snapshot` says what the app knows; `Unsupported` says what
  it does not. Neither lies.

## Milestones

| ID | Milestone | Goal | Exit criteria |
|----|-----------|------|---------------|
| M0 | Editing core + window shell | The app can edit, save and show a profile without a pad | 64 core tests green, window opens, parity checklist records the stubs |
| M1 | Transports | A real pad is found, identified and heard on USB and Bluetooth; commands reach it | A press on either link runs once; device name, firmware, host and link state are live; action table syncs |
| M2 | Actions | A press does something on Windows | All 13 action kinds execute with the same rules as `platform_actions.py` |
| M3 | Apps, editor, profiles, tray | The app is usable without editing JSON | Action editor, app picker, import/export, tray, single instance |
| M4 | Home Assistant | Buttons can drive HA | Config, connection status, entities, services and webhooks work |
| M5 | Updates | The app can update itself and the pad | Signed feed, app update, firmware OTA over USB and BLE |
| M6 | Linux | Same app on Linux | Transports, actions, tray and packaging verified on Linux |
| M7 | Modular core | `core.rs` split, one platform seam, core builds for Linux | Handlers in modules, no `cfg` in the engine, `fallback` platform, Linux `cargo check` passes; prerequisite of M6 |

Files: [`milestones/M1-transports.md`](milestones/M1-transports.md),
[`M2-actions.md`](milestones/M2-actions.md),
[`M3-editor-apps-tray.md`](milestones/M3-editor-apps-tray.md),
[`M4-home-assistant.md`](milestones/M4-home-assistant.md),
[`M5-updates.md`](milestones/M5-updates.md),
[`M6-linux.md`](milestones/M6-linux.md),
[`M7-modular-core.md`](milestones/M7-modular-core.md).

## Ordering and dependencies

```
M0 ──► M1 ──┬─► M2 ──┐
            │          ├─► M5
            └─► M3 ────┤
                 ▲     │
                 └─ M4 ┘
M1 ──► M7 ─────────────► M6
```
- M7 is a refactor with no user-visible change. It is numbered last but should
  land before M6, and preferably before M4 and M5 add more to `AppState`.

- M1 before M2: actions are worthless until presses arrive.
- M3's action editor needs M2's kind list to be final; the app picker needs M3's
  scanner, so the editor and scanner are one milestone.
- M4 only needs a link, not actions: an HA action can be executed straight from
  the M2 dispatcher once the client exists.
- M5's firmware path reuses M1's port identification and BLE connection.
- M6 assumes M1–M5 are platform-neutral; anything Windows-specific must sit
  behind a trait from the day it is written.

## How work is tracked

1. **Milestone files are the source of truth for tasks.** Each task has an ID, a
   scope, the files it touches and a "done when" line.
2. **Status lives in the task table**: `todo`, `doing`, `done`, `blocked`, plus
   the owner (a name or `agent`) and the date it changed. Never delete a task —
   mark it `dropped` and say why in the log.
3. **Every milestone file ends with a log**: date, task, commit, one line on
   what changed. Newest last.
4. **The parity checklist is the user-facing truth**, not the plan: it says what
   a user of the app can do today.
5. **`docs/architecture.md` is the truth about design.** If a task needs a new
   rule, the rule is written there first.

## Current state

- M0: done. `cargo test` → 64 core tests, clippy clean, window opens.
- M1: done. `cargo test` → 104 tests plus 10 hardware tests (`--ignored`), clippy
  clean; verified on a real pad over USB and BLE. Eight hardware checklist items
  are carried forward, listed in the milestone.
- M2: done. 137 tests plus 18 hardware tests; all kinds dispatch, Windows implementation complete, a real press runs once. HA actions refuse until M4.
- M3: **next**.

## Risks

| Risk | Effect | Mitigation |
|------|--------|------------|
| BLE direction and UUID confusion | writes never reach the pad, or notifications are missed | the table in `protocol.md`, and M1-10 against the real pad |
| Windows serial port ownership | the Python app and the Rust app fight over `COMx` | document "one app at a time" and release the port on quit/interrupt |
| Firmware answers slowly (`ACT2` x50) | half-written action tables | staging on the pad + `ACTSAVE`; never clear without saving |
| GPUI API churn | the window breaks on upgrade | UI code stays in `octopad-app`; core tests never touch GPUI |
| Config drift with Python | users lose settings | round-trip test against a real `config.json` fixture; unknown fields preserved |

## Open questions

Each is tracked as an ADR so the answer lands where the next reader looks.

1. **File dialogs** for import/export — [`decisions/0006`](decisions/0006-file-dialogs.md), decided: GPUI's own dialogs.
2. **Tray** support in GPUI — [`decisions/0007`](decisions/0007-tray.md), decided: `tray-icon`.
3. **HTTP client** for HA and updates — undecided; record before M4. The
   candidates are `ureq` (blocking, small) and `reqwest`; the update path may
   reuse whichever is chosen.
4. **OTA**: drive `espflash` as a library or ship its binary —
   [`decisions/0008`](decisions/0008-firmware-flashing.md), decide in M5.
5. **Distribution**: MSI/portable exe? Not decided; out of scope until M5.
