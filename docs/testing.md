# Testing

The rule of this rewrite: **anything that is a rule is a unit test, anything
that is a wire is a hardware check.** Most of the app is rules, so most of the
app is tested on any machine, with no pad plugged in.

```sh
cargo test                                   # everything
cargo test -p octopad-core                   # rules only
cargo test -p octopad-core link::            # one module
cargo test -p octopad-core -- --nocapture     # keep stdout
cargo clippy --all-targets -- -D warnings
cargo fmt --all
```

## What is covered today (M0)

64 tests and 2 doctests, all in `crates/octopad-core`:

| Module | What the tests pin down |
|--------|-------------------------|
| `config` | factory layout, normalisation of malformed values, migration from older schemas, key order in the written JSON, legacy `{…}` vs list trigger slots, dirty signature ignoring mode/preset/host, presets |
| `storage` | missing file → defaults, corrupt file → defaults + reported problem, round-trip on disk, atomic write, preset slugs |
| `protocol` | every parser (`[DESKTOP] Button 3 -> DOUBLE`, `HELLO`, `INFO`, `HOST:OK`), the command builders, and rejection of garbage |
| `firmware` | ACT2 field packing, keycode table, action-type mapping, sync payload shape |
| `link` | policy arbitration and the 300 ms duplicate window, with a fake clock |
| `core` | the worker: every implemented command, dirty/save behaviour, preset application, host slot, unsupported commands answering `Event::Unsupported` |
| `semver` | parsing, ordering, prereleases, dev builds |

The app crate has no tests: it owns no rules. If a page needs logic, the logic
belongs in the core, with a test.

## How to write a core test

Hermetic by construction:

- **Never touch `%APPDATA%`.** Build a core with
  `CoreOptions::at(tempdir)`; `storage` tests use a unique directory under
  `std::env::temp_dir()`.
- **Wait on the snapshot, not on the event stream.** `Core::start` builds the
  first snapshot synchronously; for later commands use a poll helper:

  ```rust
  fn wait_for(core: &Core, mut predicate: impl FnMut(&Snapshot) -> bool) -> Arc<Snapshot> {
      let deadline = std::time::Instant::now() + Duration::from_secs(3);
      loop {
          let snapshot = core.snapshot();
          if predicate(&snapshot) { return snapshot; }
          assert!(std::time::Instant::now() < deadline, "timed out");
          std::thread::sleep(Duration::from_millis(2));
      }
  }
  ```

  Subscribing inside a test races the publish that may already have happened.
- **Time is injected, not slept.** `LinkManager::with_clock` takes a closure;
  tests advance it instead of waiting 300 ms.
- **No pad, no port, no network.** A test that would need one is not a unit
  test; it goes in the hardware checklist below.

A bug fix starts with a failing test. If the bug cannot be reached without
hardware, say so in the commit and add the manual step.

## Hardware checklist

Run before tagging anything that touches transports (M1), actions (M2) or
OTA (M5). One app at a time: close the Python app before opening this one, or
they will fight over `COMx`.

### USB

- [x] Pad plugged in, app started → port found, `HELLO` seen, "USB" pill green.
- [x] Device name and firmware version appear in Settings. *(verified in the snapshot and the Settings page builds; not looked at on screen)*
- [x] Unplug the cable → pill goes grey within a second; plug it back → reconnects
      and re-identifies.
- [ ] Another ESP32-C3 board on the machine is not probed, written to or flashed.
- [x] `pad_usb_serial` in `%APPDATA%\OctoPad` matches the pad's USB serial.

### Bluetooth

- [x] Pad on another host slot / app closed → this host still finds it and
      subscribes to notifications.
- [x] A press on the pad is received over BLE.
- [x] The pad's cached lines are read on connect (no missing hello).
- [x] Disconnect from the OS → app reconnects within ~3–15 s. *(M1-10: link dropped by moving the pad to host 1 and back; reconnected in 4.6 s; a real OS toggle was not tried)*
- [x] `TIMING:…` and `INFO` are written on every connect.
- [ ] Cable out, Bluetooth only → Settings, Pad and Settings, Updates show the pad's
      firmware version, and the `INFO` reply appears in the Console (the
      firmware sends BLE replies with no trailing newline).

### Both links

- [x] Cable in, Bluetooth connected, press once → the action runs **once**,
      not twice. *(the pad sends a press on one link only; the dedupe itself is a unit test)*
- [x] Policy `wired`: BLE presses ignored while the cable is up.
- [ ] Policy `bluetooth`: cable presses ignored while BLE is up.
- [ ] Pull the cable during a press → the press still completes (or is clearly
      reported), no half state.

### Pad state

- [x] Change a timing → `TIMING:OK` in the console, value survives a replug.
- [x] Rename the device → `NAME:OK`, name survives a replug, BLE advertising
      updates. *(name survives a port reconnect; BLE advertising name not checked)*
- [x] `HOST:2` → `HOST:OK:2`, the pad switches, Settings shows host 2. *(snapshot shows host 2; not looked at on screen)*
- [ ] Sync the action table → pad works with the app closed, every trigger kind.
- [ ] Interrupt a sync (unplug mid-way) → pad still has its previous table.

### Actions (M2)

- [ ] Each of the 13 action kinds does the same thing as the Python app.
- [ ] Shortcut with every modifier combination; text with non-ASCII characters.
- [ ] A chained action runs in order, with `delay` honoured.
- [ ] A refused action (e.g. HA unconfigured) reports a failure, not silence.

### Home Assistant

- [ ] Windows Credential Manager stores the HA token when saving credentials; `ha_config.json` contains `"token": ""` and `"tokenStorage": "keyring"`.
- [ ] Linux with GNOME Keyring / Secret Service stores the HA token and migrates a legacy plain-text `ha_config.json` on startup.
- [ ] Without a running Secret Service daemon, saving falls back to plain-text `ha_config.json` (mode `0600`) and shows a warning toast.
- [ ] Live entity states update on key cards within 15 seconds and shortly after triggering an HA action.

### Updates (M5)

- [ ] Feed signature verified; a tampered manifest is refused.
- [ ] App update installs and the new version reports itself.
- [ ] Linux `.deb` copy: the password dialog appears, the new version starts by
      itself; dismissing the dialog says so and the app keeps running.
- [ ] OTA over USB flashes the pad; pad re-identifies afterwards.
- [ ] OTA over BLE flashes the pad; a dropped link is reported clearly.
- [ ] Pad already on the newest firmware, cable out → Settings, Updates says
      "up to date", with no badge and no toast.

## Fixtures

Anything read from the Python app lives under `crates/octopad-core/tests/`
once there is more than one. Today the compatibility tests build their JSON
inline, which makes the expected shape visible in the test.

A real `config.json` captured from the Python app is the best end-to-end
compatibility check. Strip any machine-specific data before committing it.
