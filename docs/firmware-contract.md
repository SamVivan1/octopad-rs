# Firmware as its own repository: the contract

**Status:** the split and the signed feed are done (`octopad-firmware`, key
`fw-2027`). The `padtype` capability is implemented in firmware 2.10.0 (not
released until tested on a locked session) and in the Rust app; the Python app
never sends `CAPS`, so it behaves as before. The protocol text in
`octopad-firmware/docs/protocol.md` is authoritative where it differs from this
draft (INFO lists use `|`, and `capson=` shows the active grant).

## Why

Today the firmware (`octopad.ino`, `ota.cpp`, the version headers, the public
key) lives in the Python repository, and this repository only imitates its
protocol from [`protocol.md`](protocol.md). That has three costs:

- a protocol change has to be made in three places and nothing proves they
  still agree;
- a firmware release is tied to the Python app's release;
- a bad firmware release can leave a pad unusable, so it deserves a release
  process of its own.

## Target layout

```
octopad-firmware   source, protocol spec, test vectors, signed releases
octopad            Python app (Windows + Linux)   -> consumes firmware releases
octopad-rs         Rust app                        -> consumes firmware releases
```

`octopad-firmware` holds:

| Path | Content |
|------|---------|
| `octopad.ino`, `ota.*` | the sketch, moved with its git history (`git filter-repo`) |
| `firmware_version.h`, `ota_version.h` | versions, bumped only by the release script |
| `firmware_public_key.h` | public half of the firmware key |
| `docs/protocol.md` | **the** pad protocol. The copies in the two apps become links |
| `vectors/` | transcripts: lines sent, lines expected, per feature (see below) |
| `scripts/` | `build_firmware.sh`, `set_version.py`, signing and manifest scripts, moved from the Python repo |
| `.github/workflows/` | build, test vectors against a simulator, signed release on a tag |

## Versions and compatibility

Three numbers, kept apart:

| Number | Where the pad reports it | Meaning |
|--------|--------------------------|---------|
| firmware version (`2.9.2`) | `HELLO`, `INFO version=` | the release |
| protocol (`proto=2`) | `INFO proto=` | the line grammar. Bumped only when an existing line changes meaning |
| capabilities (`caps=`) | `INFO caps=` (new) | optional features, named, additive |

Rules:

1. Adding a command, an `INFO` field or a capability never bumps `proto`.
2. An app must ignore `INFO` fields and event suffixes it does not know. (Both
   apps already parse by prefix; this makes it a rule.)
3. A feature that changes who executes a press is **never** switched on by the
   firmware alone: the app opts in (below). That is what keeps an old Python
   app working with a new firmware, and a new app with an old firmware.
4. `min_app` in the firmware manifest already exists; the updater refuses to
   offer a firmware the running app is too old for.

## Capability handshake

`INFO` gains one field, a comma-separated list, empty when the firmware has
none:

```
INFO:name=SamVivanPad,mode=DESKTOP,link=AUTO,...,version=2.10.0,caps=padtype
```

An app that understands a capability turns it on explicitly, per connection:

```
host -> pad   CAPS:padtype            ask for the listed capabilities
pad  -> host  CAPS:OK:padtype         the ones it granted (may be fewer)
pad  -> host  CAPS:ERR                unknown form
```

The grant lasts until the link drops or the pad reboots. An app that never
sends `CAPS:` gets exactly today's behaviour.

### `padtype`: the pad types keyboard actions itself

Problem it solves: on a locked Windows session the app cannot type (the secure
desktop ignores `SendInput`), so a "type my password" key does nothing. The
pad already has a keyboard (BLE HID) and a stored action table, but it only
uses them when no app is attached.

With `padtype` granted:

- For a press whose stored action is `text` (type 1) or `shortcut` (type 2),
  and while the pad's HID link to the host is up (`hid=1`), the pad types it
  itself and reports the press with a marker:

  ```
  [DESKTOP] Button 1 -> HOLD (PAD)
  ```

- The app treats `(PAD)` as "already done": it runs no action for that press.
  Presses without the marker run in the app as today. A button with a sequence
  of actions is type 9 (app only) in the table, so it never carries the marker.
- If `hid=0` (no keyboard link to that host) the pad does not type and sends
  the press unmarked, so the app executes it. Nothing is lost, it may just
  fail on a locked screen as today.
- The marker is on both links, like every event, so the app's existing
  de-duplication window still drops the second copy.

The action table is the source of truth, so the app must keep it synced
(`ACTCLR` / `ACT2` / `ACTSAVE`, already implemented in both apps). A key whose
action is not in the table is simply an unmarked press.

### Consequences to accept

- The table holds the typed text in flash, hex encoded and **not encrypted**
  (64 bytes per slot). Anyone with the pad in hand and a flash dump can read a
  stored password. This already holds today for any `text` action synced to
  the pad; `padtype` makes it more attractive to put a password there. The
  apps should say so next to the action, and the docs must too.
- Text longer than 64 bytes or non-ASCII is refused by the firmware (5 LED
  blinks). The apps should warn at edit time instead of at press time.

## Release and update feed

Today one signed `latest.json` (key `app-2026`) carries the app installers and
the firmware entry (`version`, `min_app`, `key_id`, `signature`, image URL).
The firmware image is signed with `fw-2026` over `version + "\n" + image`.

Proposed split:

1. `octopad-firmware` publishes its own release: `octopad-<version>.bin`,
   `firmware.json` (same fields as today's firmware entry) and a signature of
   `firmware.json`, all signed with the firmware key. The private key moves to
   that repository's `release` environment; only the firmware repository can
   sign firmware.
2. Each app pins the firmware **public** key (the Python app already has it in
   `octopad_update/keys.py`; this repository gets it in
   `octopad-core/src/update`) and fetches the firmware feed
   `https://github.com/<owner>/octopad-firmware/releases/latest/download/firmware.json`.
3. The app feeds (`latest.json`) stop carrying firmware once both apps read the
   firmware feed. During migration the Python feed keeps its firmware entry so
   installed Python apps keep updating.
4. Key rotation keeps the procedure already written in the Python
   `docs/RELEASING.md` (ship a firmware that embeds the new key, signed with
   the old one).

## Contract tests

`vectors/` is the shared definition of "correct". Each file is a short
transcript, for example:

```
# padtype_grant.vec
> CAPS:padtype
< CAPS:OK:padtype
> ACT2:0,0,0,2,1,0,0,70617373   (button 1 hold types "pass")
# on a hold of button 1:
< [DESKTOP] Button 1 -> HOLD (PAD)
```

- The firmware repository runs them against a host-side simulator of the
  command handler (or the real board in the hardware checklist).
- The Python and Rust repositories download the vectors of the firmware
  release they pin and replay them against their own parsers and action
  engines in CI. A protocol change that breaks one app fails that app's CI
  before the firmware is released.

## Migration plan

Steps 1 and 3 to 5 touch the Python repository and need its owner's approval,
which has been given. Step 2 creates a repository. Nothing is merged without a
passing hardware checklist.

1. Review this document. Agree the names (`octopad-firmware`) and the key
   custody.
2. Create `octopad-firmware`: import `octopad.ino`, `ota.*`, headers and the
   firmware scripts with history; move `docs/protocol.md`; add CI that builds
   the same `.bin` as today and a release workflow. Release `2.9.2` unchanged
   as the first release from the new repository, as proof the pipeline
   reproduces today's image.
3. Python repository: remove the firmware sources, read the firmware feed, keep
   a pinned copy of the vectors.
4. Rust repository: implement the firmware feed (`firmware` is `null` in its
   feed today), pin the vectors, replace `docs/protocol.md` with a link.
5. Implement `CAPS:` and `padtype` in the firmware, then in both apps, behind
   the handshake. Test on the lock screen with a real pad.

## Open questions

- Repository owner and name, and whether the firmware repository is public from
  the start (the OTA keys stay private either way).
- Whether the web flasher (ESP Web Tools on GitHub Pages) is wanted for users
  without either app.
- Whether `padtype` should also cover the single-key media and volume types
  (they are HID consumer reports and have the same lock-screen limit).
