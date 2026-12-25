# Working on OctoPad

This file is for anyone — human or agent — changing this repository. Read it
before the first edit, then read the milestone you are working on in
[`docs/milestones/`](docs/milestones/) and the rules in
[`docs/architecture.md`](docs/architecture.md).

## What this repository is

A ground-up Rust rewrite of the OctoPad desktop app with a hard split:

- `crates/octopad-core` — every rule: configuration, protocol, links, storage,
  actions, updates. No UI crate may ever appear in its `Cargo.toml`.
- `crates/octopad-app` — a GPUI window. It renders `Snapshot` and sends
  `Command`. It may not read files, talk to the pad or duplicate state.

The Python apps in `C:\Users\binta\Projects\octopad` are the reference
implementation and **must not be modified from this repository**. Read them,
port them, leave them alone.

## The loop

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -p octopad-app
```

All three must pass before a task is called done. `cargo test` needs no
hardware; anything needing a pad is listed in
[`docs/testing.md`](docs/testing.md).

## Where work comes from

Each milestone has a task table with stable IDs (`M1-01`, `M2-03`, …).

1. Pick the lowest-numbered `todo` task in the current milestone.
2. Set it to `doing` (with your handle and the date) before starting.
3. Do it, including the test named in "Done when".
4. Set it to `done`, update [`docs/parity-checklist.md`](docs/parity-checklist.md) if the
   status column changed, and add a line to the milestone's log.
5. Commit with the task ID in the subject: `feat(m1-03): identify the pad before
   opening the port`.

If a task turns out to be wrong, change the task first (in its own commit) and
say why in the log. A plan that lies is worse than no plan.

## Definition of done

- The behaviour matches the Python app, or the difference is written down in
  `docs/architecture.md`.
- A test fails before the change and passes after it, or the task explains why
  it cannot be tested without hardware.
- `cargo fmt`, `cargo clippy -D warnings` and `cargo test` are clean.
- The parity checklist and the milestone log reflect reality.
- No new dependency without a note in `docs/decisions/`.
- Whenever a user-facing feature, action kind, setting, CLI flag, config file, or release flow changes, update the matching page in `../octopad-web/src/docs/content/` and `changelog.md`, then run `npm run docs:sync && npm run docs:check && npm test && npm run build` in `../octopad-web`.

## Invariants (breaking these breaks the rewrite)

1. **No UI types in the core.** If the window needs data, it goes into
   `Snapshot`; if it needs to act, into `Command`; if it needs to be told, into
   `Event`.
2. **The window owns no second copy of the configuration.** It renders
   `snapshot.config`; edits are commands.
3. **The shared folder is the contract.** `%APPDATA%\OctoPad\config.json` is
   read and written by both the Python and Rust apps: same schema version,
   same key order, same trigger-slot shapes, unknown action fields preserved.
   See [`docs/architecture.md`](docs/architecture.md#configuration-compatibility).
4. **The pad always identifies itself first.** Never flash, write or "just
   probe" a board that has not answered `WHO` with `HELLO:OCTOPAD:…`; other
   ESP32-C3 boards share the same USB vendor ID.
5. **Commands are honest.** A feature that is not implemented yet answers with
   `Event::Unsupported { command }` — never a silent no-op, never a fake
   success.

## Facts that are easy to get wrong

- **BLE directions.** Firmware `TX` = `6f63746f-…-0002` = notify = pad → host.
  Firmware `RX` = `…-0003` = write = host → pad. The *legacy* NUS fallback is
  the opposite pair (`6e400003` notify, `6e400002` write). Full table in
  [`docs/protocol.md`](docs/protocol.md).
- **USB identity.** Filter ports by vendor `0x303A` (Espressif) *and* confirm
  with `WHO`. The remembered pad serial is `pad_usb_serial` in the data folder;
  over BLE the addresses relate to the USB serial by a `+2` on the last octet.
- **Config order.** Do not reorder `Config` fields or rename serde attributes
  without checking the Python writer; the file must round-trip unchanged.
- **Dirty rules.** `activeModeIndex`, `activePreset` and `hostSlot` are excluded
  from the dirty comparison (`Config::signature_eq`).
- **Timings are authoritative on the pad.** Changing them writes `TIMING:…` and
  the firmware persists them; a UI that only changes local state is a bug.

## Commits

Short, imperative, English. Task ID in the subject when the commit closes a
task. One logical change per commit; docs that describe the change go in the
same commit.

## This repository has no release process yet

There is no signed feed, installer or version bump step here. Do **not** invent
one. The parent repository's release rules apply to `C:\Users\binta\Projects\octopad`
only.
