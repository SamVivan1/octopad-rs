# Pad protocol

The pad is the authority on its own state: it owns the button debounce, the
timings, the host slot, the device name and the standalone action table. The
app asks, listens and writes; it never assumes.

Everything below is verified against `octopad.ino` and the two Python
transports (`windows-app/serial_listener.py`, `windows-app/ble_bridge.py`).

## Two transports, one line protocol

```
USB CDC  ── Serial @ 115200, 8N1, newline framed
BLE      ── custom GATT service, newline framed notifications
```

Both carry the same ASCII lines in both directions, so a line is handled by the
same code whichever link delivered it.

### Framing

- Lines end with `\n`; `\r` is stripped, blank lines are ignored.
- UTF-8 decode with `errors = "ignore"` — the firmware may split a multi-byte
  character across packets.
- The firmware accepts lines up to 200 bytes; an oversized line is dropped
  whole rather than corrupting the next one. Do not rely on longer lines.
- Commands are case-sensitive prefixes (`WHO`, `TIMING:`, …); reply keywords are
  compared case-insensitively by the app.

### USB

| Fact | Value |
|------|-------|
| Port filter | Espressif vendor ID `0x303A` |
| Baud rate | 115200 |
| Identify | open with a 0.3 s timeout, `reset_input_buffer()`, write `WHO\n`, read until `HELLO:OCTOPAD:…` or 2 s pass |
| Probe attempts | 3 misses on the same port and it is left alone until it disappears |
| Remembered pad | the port's USB serial number is stored in `pad_usb_serial` |

Other ESP32-C3 boards share the vendor ID. **Never** write to or flash a port
that has not answered `WHO` with an `OCTOPAD` hello.

### Bluetooth

| Role | UUID | Properties |
|------|------|------------|
| Service | `6f63746f-7061-4430-8001-000000000001` | advertised |
| `TX` (pad → host) | `6f63746f-7061-4430-8001-000000000002` | notify + read |
| `RX` (host → pad) | `6f63746f-7061-4430-8001-000000000003` | write, write-without-response accepted |
| OTA control | `6f63746f-7061-4430-8001-000000000004` | M5 |
| OTA data | `6f63746f-7061-4430-8001-000000000005` | M5 |

The names are the trap: firmware `TX` is the pad's **output**, firmware `RX` is
the host's output. The legacy Nordic UART fallback is the opposite pair —
`6e400001` service, `6e400003` notify, `6e400002` write — and old firmware only
speaks that one.

Discovery identifies the pad by the service UUID in the advertisement; a scan
that returns no UUIDs falls back to a name match. On connect:

1. read `TX` once and split it into lines (cached output from before the
   connection);
2. subscribe to `TX` notifications;
3. write `TIMING:<debounce>,<click>,<hold>` (ignored by firmware too old to know
   it);
4. write `INFO` to learn the host slot.

Reconnect delay starts at 3 s and doubles to a 15 s ceiling.

### Framing over Bluetooth

The firmware answers USB with `Serial.println` but Bluetooth with a bare
`bleSend`, so a `TX` notification carries a complete reply **without** a
trailing newline. Treat one notification as one line: strip trailing `\x00`
from a GATT read and split on `\n` only when the payload contains one (a peer
that does delimit, or sends several replies at once). Do not wait for a
newline that never comes, and do not join fragments across notifications —
the firmware sets the whole value and calls `notify()` once per reply. This
relies on the negotiated MTU carrying a whole reply (Windows negotiates 517 on
the test machines; `INFO` is under 200 bytes).

### Both links at once

The pad replies on **both** transports (`respond()` writes to serial and BLE),
so a command sent over USB is also heard over Bluetooth. Presses may arrive on
both links too. It is the app's job to arbitrate (see `link.md` / `LinkManager`)
and to drop the duplicates.

If the app is not heard from for 8 s, the pad considers it gone (`app=0` in
`INFO`) and replays its own action table instead of forwarding presses. Only
`PING` refreshes that timer — `TIMING` and `INFO` do not — so a long-idle app
that wants presses must send `PING` at least every 8 s.

## Commands (host → pad)

| Line | Reply | Notes |
|------|-------|-------|
| `WHO` | `HELLO:OCTOPAD:<name>:v<version>` | the identification probe |
| `VERSION` | `VERSION:OCTOPAD:<version>` | firmware version without the name |
| `INFO` | `INFO:name=…,mode=DESKTOP\|HA,link=…,host=1…2,hosts=2,proto=2,app=0\|1,hid=0\|1,actions=<n>,debounce=<ms>,click=<ms>,hold=<ms>,version=…` | full state, one line |
| `HELP` | `HELP:WHO,NAME,…` | supported command list |
| `NAME:<text>` | `NAME:OK:<text>` / `NAME:ERR:length` | 1–24 characters, persisted in NVS |
| `TIMING:<d>,<c>,<h>` | `TIMING:OK:<d>,<c>,<h>` / `TIMING:ERR` | d 0–200, c 50–2000, h 100–3000 ms, persisted |
| `MODE:DESKTOP` \| `MODE:HA` \| `MODE:HOME ASSISTANT` \| `MODE:HOME_ASSISTANT` | `MODE: DESKTOP` / `MODE: HOME ASSISTANT` / `MODE:ERR` | persisted |
| `LINK:AUTO` \| `LINK:USB` \| `LINK:WIRED` \| `LINK:BLE` \| `LINK:BLUETOOTH` | `LINK:OK:<name>` / `LINK:ERR` | which link the pad listens to |
| `HOST:<1..2>` \| `HOST:NEXT` | `HOST:OK:<n>` / `HOST:ERR` | only a bonded machine may switch to its slot; an empty slot waits for pairing |
| `ACT2:<host>,<mode>,<button>,<trigger>,<type>,<mods>,<key>,<hex>` | nothing on success, `ACT:ERR` on failure | stage one standalone action |
| `ACT:<mode>,<button>,<trigger>,<type>,<mods>,<key>,<hex>` | nothing / `ACT:ERR` | legacy form, current host implied (firmware 2.8+) |
| `ACTCLR` | nothing | clear the whole staging table |
| `ACTCLR:<host>` | nothing / `ACTCLR:ERR` | clear one host's staging |
| `ACTSAVE` | `ACTSAVED` | commit staging to NVS |
| `PING` | **no reply** | refreshes the pad's 8 s app-presence timer |
| `FORGET` | `FORGET:OK` | drop BLE bonds (pairing again needed) |
| `SAVE` | `SAVED` | persist current settings |
| `RESET` | `RESET:OK` | factory timings, link and mode (bonds are kept) |
| `RESTART` | `REBOOTING` | reboots; the link drops |

Notes:

- `TIMING` is authoritative on the pad. The app writes it after every connect and
  after every Settings change; changing only local state is a bug.
- `HOST:NEXT` wraps 1 → 2 → 1. Slot values in lines are 1-based; the config and
  the action table are 0-based.
- `ACT2` with more than 64 bytes of text hex is rejected (`ACT:ERR`); the app
  truncates to the firmware limit before sending.

## Events (pad → host)

| Line | Meaning |
|------|---------|
| `[DESKTOP] Button <n> -> SINGLE` | press on the Desktop layer, 1-based button |
| `[HA] Button <n> -> DOUBLE` | press on the Home Assistant layer |
| `… -> HOLD` | long press |
| `HELLO:OCTOPAD:<name>:v<version>` | identification; also sent on boot/connect |
| `INFO:…` | state snapshot |
| `HOST:OK:<n>` | host switch confirmed |
| `ACT:ERR`, `HOST:ERR`, `TIMING:ERR`, `MODE:ERR`, `LINK:ERR`, `ERR:UNKNOWN` | refusals |

The event text tail (`(LED Feedback Processed)`) is decoration; parse the prefix
and ignore the rest. Trailing `\x00` bytes from a GATT read must be stripped
before parsing.

Press handling on the app side:

1. parse to `(mode, button_index, trigger)`;
2. ask `LinkManager` whether this link may run a press right now;
3. drop an identical press seen on the other link within 300 ms;
4. turn the trigger into the action list of the active profile (falling back to
   the firmware's own replay when the app is not connected).

Which layer the pad is on (`device.pad_mode`) comes from three places, newest
word wins: the `[DESKTOP]` / `[HA]` prefix of any press (firmware 2.10 toggles
on B1 *before* it writes the line, so the prefix is the new layer), a
`MODE: DESKTOP` / `MODE: HOME ASSISTANT` line, and `mode=` in `INFO`. B1 double
and hold are not forwarded to the app, and a pad that hears no app forwards
nothing, so the app also sends `INFO` every 3 s while a link is up (never
during an action upload or an update) and keeps the answer out of the console
unless it changed something.

## Standalone action table

The pad can act without the app. It stores one table per host (2), each with a
Desktop and an HA layer (2), 8 buttons, and 3 triggers (single, double, hold).

Packed line:

```
ACT2:<host 0-1>,<mode 0=Desktop 1=HA>,<button 0-7>,<trigger 0=single 1=double 2=hold>,<type>,<mods>,<key>,<text as hex>
```

`type` codes:

| Code | Meaning | Backup of action type |
|------|---------|-----------------------|
| 0 | none | — |
| 1 | text | `text` |
| 2 | shortcut | `shortcut` |
| 3 | volume up | `system_action: volume_up_5` |
| 4 | volume down | `system_action: volume_down_5` |
| 5 | volume mute | `system_action: volume_toggle_mute` |
| 6 | screenshot (Linux) | `system_action: screenshot_interactive` on Linux |
| 7 | lock screen | `system_action: lock_screen` |
| 8 | terminal (Linux) | `system_action: open_terminal` on Linux |
| 9 | app only | anything the pad cannot do alone |
| 10 | Home Assistant | `home_assistant` / `ha_webhook` |
| 11 | media play/pause | `media: PLAY_PAUSE` |
| 12 | media next | `media: NEXT_TRACK` |
| 13 | media previous | `media: PREV_TRACK` |
| 14 | host switch | `host_switch` |
| 15 | screenshot (Windows) | `system_action: screenshot_interactive` on Windows |
| 16 | terminal (Windows) | `system_action: open_terminal` on Windows |

`mods` bits: `ctrl 0x01`, `shift 0x02`, `alt 0x04`, `super 0x08`. `key` is a USB
HID usage code: `A`–`Z` = `0x04`–`0x1D`, `1`–`9` = `0x1E`–`0x26`, `0` = `0x27`,
`F1`–`F12` = `0x3A`–`0x45`, `F13`–`F24` = `0x68`–`0x73`, named keys from
`ENTER 0x28` through `DELETE 0x4C`.

Sync sequence (see `firmware::sync_payload`):

1. `ACTCLR:<this host>` — one host's staging only, so the other machine's keymap
   is never touched;
2. one `ACT2` for every slot of that host, both layers, all 8 buttons, all 3
   triggers; a slot with no action is written as type 0;
3. a single `ACTSAVE`.

The firmware only copies staging to NVS on `ACTSAVE`, so an interrupted sync
leaves the previous table in place. `ACTSAVE` answers `ACTSAVED`; the app may
wait for it, but must not resend on a slow reply.

## What the app must not do

- Write before the pad identified itself.
- Assume a command line implies success: `HOST:OK` means the pad switched, an
  `ERR:*`/`ACT:ERR` means it refused, and silence means "not answered yet".
- Send binary over the line protocol — text hex only.
- Treat a missing reply as an error and retry in a tight loop; the pad answers on
  both links and may be busy with a sync.
- Forget that `PING` never replies. Keep-alive is fire-and-forget.
