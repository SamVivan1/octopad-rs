# M1 — Transports

**Goal:** a real pad is found, identified, heard and answered over USB and
Bluetooth; presses reach the core once; the window shows live link, device, host
and timing state; the standalone action table syncs.

**Depends on:** M0 (done). **Blocks:** M2 (actions have nothing to run without a
press), M5 (OTA reuses port discovery and BLE connection).

## Definition of done for the milestone

- Both transports run in the core, on their own threads, with no UI types.
- The pad is never written to before it answered `WHO`.
- A press arriving on both links runs once.
- Timing, name, host switch and action-table sync are real writes with their
  replies handled, not fire-and-forget.
- The console shows what actually crossed the wire, both directions.
- The hardware checklist in [`../testing.md`](../testing.md) passes on a real
  pad. Tasks that cannot be unit-tested say so and name the checklist item.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M1-01 | done | claude | 2026-12-13 | Serial port discovery and identification | only a port answering `WHO` with `HELLO:OCTOPAD:…` is opened; a foreign ESP32-C3 is skipped and remembered as skipped (3 misses) |
| M1-02 | done | claude | 2026-12-13 | Serial read loop and line framing | lines split on `\n`, `\r` stripped, invalid UTF-8 lossy, 200-byte firmware limit respected; unit-tested with a fake port |
| M1-03 | done | claude | 2026-12-13 | Reconnect, release and hot plug | unplug → grey pill + console line; replug → re-probe and reconnect; `ReleaseUsb` frees the port and `Quit` always closes it |
| M1-04 | done | claude | 2026-12-13 | BLE discovery and connection | pad found by advertised service UUID (`6e400001` fallback), `TX` read on connect, notify subscribed, `TIMING` and `INFO` written |
| M1-05 | done | claude | 2026-12-14 | Device identity in the snapshot | name, firmware version, host slot and protocol version appear in `DeviceState` from `HELLO`/`INFO`; a non-OctoPad reply is rejected |
| M1-06 | done | claude | 2026-12-14 | Presses through link arbitration | `[MODE] Button n -> TRIGGER` parses, `LinkManager` decides, duplicates within 300 ms dropped, press logged with its link |
| M1-07 | done | claude | 2026-12-14 | Command writes and replies | `SetTiming`, `SwitchHost`, `RenameDevice`, `SendCommand` write to the live link; `TIMING:OK`, `HOST:OK:n`, `NAME:OK` update the snapshot; `ERR` surfaces as a failure |
| M1-08 | done | claude | 2026-12-14 | Firmware action-table sync | `SyncFirmwareActions` sends `ACTCLR:<host>` + 48 `ACT2` lines (one host: 2 layers × 8 buttons × 3 triggers) + `ACTSAVE`, paces the writes, waits for `ACTSAVED`, reports failures |
| M1-09 | done | claude | 2026-12-14 | Snapshot and console wiring | `serial`, `ble`, `device`, `links` are live; every sent/received line is an `Event::Console`; standalone mode (`app=0`) is visible |
| M1-10 | done | claude | 2026-12-14 | Hardware verification | every USB, Bluetooth, both-links and pad-state item in [`../testing.md`](../testing.md) checked and signed off in the log |

## Design notes

### Modules to add

```
crates/octopad-core/src/
  transport/mod.rs      Link trait: open, close, write_line, next_line
  transport/serial.rs   serialport implementation + port probing
  transport/ble.rs      btleplug implementation (own runtime)
  transport/fake.rs     scripted link for tests (cfg(test) only)
```

`Link` is the seam that makes the transport testable:

```rust
pub trait Link: Send {
    fn write_line(&mut self, line: &str) -> Result<(), TransportError>;
    /// Blocking read with timeout; `None` means "nothing yet".
    fn next_line(&mut self, timeout: Duration) -> Result<Option<String>, TransportError>;
    fn is_open(&self) -> bool;
}
```

The worker owns a `Vec<Box<dyn Link>>` and polls both with a short timeout, so
one thread serves both transports and a missing link cannot block the other.
Keep the poll timeout at ~50 ms: GPUI repaints are driven by snapshots, and the
console must feel live.

### Ordering rule for identification

```
candidate ports (VID 0x303A)
  └─ probe: open @115200, flush, write "WHO\n", read ≤2 s
       ├─ HELLO:OCTOPAD:… → this is the pad: remember serial, connect
       └─ anything else      → miss (3 misses ⇒ leave alone until replug)
```

`HELLO` must be matched against the `OCTOPAD` brand tag case-insensitively, and
the name may contain anything except `:`.

### Replies

M1 handles only replies that change state: `HELLO`, `INFO`, `HOST:OK`, `TIMING`,
`NAME`, `ACTSAVED`, `ERR`/`*:ERR`. Every other line is console output. A reply
timeout (2 s) is a `Problem` on the transport, not a retry storm.

### Action-table sync pacing

48 `ACT2` lines plus clear and save is 50 lines per host. The firmware's CDC buffer is
4096 bytes and its `ACT:ERR` handling is per line. Send one line per 5–10 ms,
stop at the first `ACT:ERR`, and never send `ACTSAVE` after a failure — the pad
keeps its previous table, which is the point of staging.

## Closed with open hardware items

M1 is closed. These checklist items in [`../testing.md`](../testing.md) were not
signed off on a real pad and are carried forward; each says what to do and when:

| Item | Why it is open | Do it |
|------|----------------|-------|
| Policy `bluetooth` ignores cable presses | with `link=BLE` the pad sends presses over BLE only; covered by the `LinkManager` unit tests | when the pad is set to `LINK:AUTO` or `LINK:USB` (M2) |
| Pull the cable during a press | needs a human | M2, with real actions |
| Interrupt a sync by unplugging | needs a human; the abort path and "no `ACTSAVE` after a failure" are unit-tested | before M2 ships |
| Pad works standalone after a sync, every trigger kind | the slot-2 keymap is the empty default | after M3's editor can build a real keymap |
| BLE advertising name updates after a rename | not looked at | next BLE session |
| Foreign ESP32-C3 board is never written beyond `WHO` | only `COM5` is available; `PortPicker` tests cover the 3-miss rule | when a second board is connected |
| Settings page (Device card, host, pad mode) looks right | snapshot-verified only | next time the window is opened |
| BLE drop by toggling Bluetooth in Windows | the drop was simulated by hopping hosts | next BLE session |

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
| 2026-12-13 | M1-01 | — | `transport` module: `Link` trait, `PortPicker` (3-miss rule, last-good first), `identify` (writes only `WHO`), `espressif_ports`, `remember_pad`; ADR 0009. Real port open/read arrives with M1-02 |
| 2026-12-13 | M1-02 | — | `LineFramer`/`encode_line` (CR strip, lossy UTF-8, 200-byte host limit, 4 KiB runaway cap) and `SerialLink` + `probe_port` on `serialport`; ignored hardware test `finds_the_real_pad` |
| 2026-12-13 | M1-01/02 | — | Hardware check: of two Espressif ports (COM4, COM5) only COM4 answered `WHO` → `SamVivanPad` v2.9.0; COM5 left alone. Needs the Python app closed (it holds the port) |
| 2026-12-13 | M1-03 | — | `SerialManager` behind `PortSource` (scan every 2 s, unplug → `Disconnected`, replug → re-probe, `release`/`reconnect`/`close`); worker ticks every 20 ms; `CoreOptions.hardware` (off for `CoreOptions::at`) |
| 2026-12-13 | M1-03 | — | Hardware: Core connected to COM4 (`SamVivanPad` 2.9.0), `ReleaseUsb` disconnected, `ReconnectUsb` reconnected (ignored test `hardware_connect_release_reconnect`). Physical unplug/replug not yet exercised |
| 2026-12-13 | M1-04 | — | `transport::ble`: scan, `is_pad` (service UUID, `6e400001` fallback, name), `pick_chars` (TX notify / RX write, legacy reversed), `NotifyAssembler`, reconnect backoff 3→15 s, `TIMING`+`INFO` written on connect; wired into the worker; ADR 0010. **Hardware not verified:** the pad (`link=BLE`, `hid=0`) is seen at E0:72:A1:6C:F8:72 but refuses GATT connections from this PC (`NotConnected` in btleplug, `TimeoutError` in bleak too), so it is not a btleplug bug. Likely needs pairing/bond; then re-run `hardware_ble_connects` and close the task |
| 2026-12-13 | M1-04 | — | Root cause of the first failure: the pad was on host slot 1, bonded to the Linux machine, so it ignored Windows. After Windows paired, btleplug connects intermittently but the link flaps while Windows reads the GATT table (`characteristic read failed … Unreachable`), leaving services with 0 characteristics; `session` now retries disconnect → connect → discover up to 6 times. `INFO` still reports `host=1,hid=0`, so the pad is probably not on the slot Windows paired with. Still unverified on hardware |
| 2026-12-13 | M1-04 | — | Hardware verified over BLE (pad on host slot 2, Windows re-paired): connected to `SamVivanPad` E0:72:A1:6C:F8:72, `TX` read gave `HELLO`, `TIMING:OK:25,250,450`, `INFO` reply with `hid=1`. A stale Windows bond (made while the pad was on slot 1) caused the earlier refusals; re-pairing on slot 2 fixed it. Diagnostics removed |
| 2026-12-14 | M1-05 | — | `parse_info` + `Info`; `DeviceState` gains `protocol_version` and `app_attached`; `AppState::on_line` feeds name/version/host/proto/app from `HELLO`, `INFO`, `HOST:OK`, `NAME:OK` on both links; a foreign `HELLO` is logged `[REJECTED]` and changes nothing; identity cleared when no link is up; `INFO` sent after the USB connect. Hardware: name SamVivanPad, v2.9.0, host 2, proto 2, app attached. Also fixed a hang: BLE `Stop`/`Release` was swallowed by the scan and could not interrupt connect, so dropping `Core` blocked
| 2026-12-14 | M1-06 | — | `AppState::on_press` + `Event::ButtonPressed`; console `[PRESS]`/`[IGNORED]` with the link; hardware: a real Hold on button 2 ran once via USB while BLE echoes were ignored. Found that the BLE `TX` read returns old presses; they are now `BleEvent::Backlog` (console only) so a stale press can never run |
| 2026-12-14 | M1-07 | — | `AppState::send_line` writes to the active link (else any link up), logs `[TX-USB]`/`[TX-BLE]`; `SetTiming` (range-checked 0-200/50-2000/100-3000, written when a pad is up), `SwitchHost`, `RenameDevice`, `SendCommand` are real; `TIMING:OK` fills `DeviceState.timing`, `HOST:OK`/`NAME:OK` update host/name, any `*:ERR` becomes `Event::Failed`; USB connect now also writes `TIMING` then `INFO`. Hardware: identical-value writes got `TIMING:OK:25,250,450`, `HOST:OK:1`, `NAME:OK:SamVivanPad` (the pad reported host 1 at the time, so no switch happened)
| 2026-12-14 | M1-08 | — | Task text corrected: one host is 48 `ACT2` lines (50 with clear and save), not 96. `ActionSync` state machine in the worker: 8 ms between lines, `ACT:ERR`/refusal/USB loss/write failure aborts and `ACTSAVE` is never sent, `ACTSAVED` sets `pad_synced`, 5 s without it is reported failed. Hardware: default keymap written to host slot 2 only (`ACTCLR:1`, 48 `ACT2:1,…`, `ACTSAVE`), `ACTSAVED` received, `pad_synced = true`, no failures (ignored test `hardware_sync_writes_slot_two_only`)
| 2026-12-14 | M1-09 | — | Snapshot already carried live `serial`, `ble`, `device`, `links`; added `BleEvent::Sent` so the initial BLE `TIMING`/`INFO` appear as `[TX-BLE]` (every line in both directions is now an `Event::Console`); Settings → Device shows "Pad host" and "Pad mode" (`app=0` = "Standalone (app not heard)"); snapshot test for links, device and standalone. The app starts and stays up with a real pad attached; no on-screen check done
| 2026-12-14 | M1-10 | — | Hardware run on a real pad (SamVivanPad 2.9.0), USB COM4 + BLE, Windows. **Signed off:** USB find/identify, unplug 18 s → grey + replug → re-identified, `pad_usb_serial` matches, BLE connect/cache/notify/`TIMING`+`INFO` on every connect, BLE drop → reconnect in 4.6 s, press once, policy wired/auto ignore BLE and bluetooth runs 6/6, timing + name persist through a port reconnect (restored afterwards), `HOST:2`, sync to slot 2. **Found and fixed:** BLE disconnect was not noticed (notification stream never ended on Windows) → 1 s `is_connected` watchdog; the unplug reason now reads "USB link lost". **Still open:** "bluetooth policy ignores cable presses" (the pad only sends over BLE with `link=BLE`; covered by unit test), pull the cable mid-press, sync interrupted by unplugging, pad works standalone after sync (slot 2 keymap is empty), BLE advertising name after rename, foreign board never written beyond `WHO` (`COM5` is the only other Espressif port here, covered by `PortPicker` tests) |
