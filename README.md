<p align="center">
  <img src="packaging/linux/octopad.svg" width="120" alt="OctoPad icon">
</p>

<h1 align="center">OctoPad</h1>

<h3 align="center">The desktop companion for the OctoPad 8-key macropad.</h3>

<p align="center">
  Configure every key, watch your presses light up on screen, run actions on your
  computer and control Home Assistant, all from one native app.
</p>

<p align="center">
  <a href="https://github.com/SamVivan1/octopad-rs/releases/latest"><img src="https://img.shields.io/github/v/release/SamVivan1/octopad-rs?label=latest%20release" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Microcontroller-ESP32--C3-red.svg?logo=espressif" alt="ESP32-C3">
  <img src="https://img.shields.io/badge/Connectivity-BLE%20HID%20%7C%20USB--Serial-blue.svg" alt="BLE and USB Serial">
  <img src="https://img.shields.io/badge/Built%20with-Rust-orange.svg?logo=rust" alt="Built with Rust">
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20(preview)-0078D6.svg" alt="Windows and Linux (preview)">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="MIT License"></a>
</p>

<p align="center">
  <a href="https://github.com/SamVivan1/octopad-rs/releases/latest"><b>Download</b></a> ·
  <a href="#quick-start"><b>Quick start</b></a> ·
  <a href="#hardware"><b>Hardware</b></a> ·
  <a href="#default-keymap"><b>Keymap</b></a> ·
  <a href="#device-protocol"><b>Protocol</b></a> ·
  <a href="#troubleshooting"><b>Troubleshooting</b></a> ·
  <a href="#build-from-source"><b>Build</b></a>
</p>

---

## Demo

<p align="center">
  <a href="docs/media/octopad-demo.mp4">
    <img src="docs/media/octopad-demo-poster.jpg" alt="OctoPad demo video: the pad, its keymap, the two layers, Home Assistant, standalone mode and updates (82 s, click to play)" width="860">
  </a>
</p>

<p align="center">
  <sub>82 s walkthrough: hardware, 24 action slots, default keymap, two layers, Home Assistant, press path, profiles, standalone mode, signed updates. <a href="docs/media/octopad-demo.mp4">Play the video</a> (2560x1440, 28 MB).</sub>
</p>

---

## Why OctoPad

- **Three triggers per key.** Each of the 8 keys can run a different action on a single click, a double click and a long press: 24 slots in total.
- **Two layers.** Desktop Mode for daily shortcuts and system control, Home Assistant Mode for smart home actions. One click on B1 switches between them.
- **Live feedback.** Press a key on the pad and its key lights up in the app. The app also follows the layer the pad is on.
- **Works without the app.** On Windows, actions synced to the pad keep running after you close the app, over Bluetooth (see [Standalone mode](#standalone-mode)).
- **Two computers, one pad.** Pair a Linux PC and a Windows PC, and switch between them from the pad. Each computer keeps its own keymap.
- **Home Assistant built in.** Call services and webhooks directly from the app. No scripts and no local server.
- **Signed updates.** Update the app from inside the app, and update the pad's firmware over USB or Bluetooth.
- **Compatible with the earlier Python app.** It reads the same settings folder and talks to the pad with the same protocol.

The pad has no battery. It runs from its USB cable, and its keyboard link uses Bluetooth LE.

<p align="center">
  <img src="docs/images/keymap.svg" width="720" alt="OctoPad default keymap: eight keys with GPIO pins and Desktop Mode actions">
</p>

---

## Contents

- [Hardware](#hardware)
- [Quick start](#quick-start)
- [Default keymap](#default-keymap)
- [Actions](#actions)
- [Standalone mode](#standalone-mode)
- [Two computers](#two-computers)
- [Input link](#input-link)
- [Home Assistant](#home-assistant)
- [Profiles and presets](#profiles-and-presets)
- [Install](#install)
- [Updating](#updating)
- [Configuration](#configuration)
- [Device protocol](#device-protocol)
- [Troubleshooting](#troubleshooting)
- [Build from source](#build-from-source)
- [How the code is organised](#how-the-code-is-organised)
- [Status](#status)
- [Contributing and license](#contributing-and-license)

---

## Hardware

OctoPad runs on an **ESP32-C3 SuperMini** with 8 active-LOW switches (internal pull-ups) and one status LED.

| Component | GPIO | Default function | Notes |
| :--- | :---: | :--- | :--- |
| Status LED | `GPIO 4` | Mode indicator and feedback blinks | ON = Desktop Mode, OFF = Home Assistant Mode |
| **B1** (system key) | `GPIO 20` | Toggle layer | Hold: switch host (fixed; the app does not edit B1) |
| **B2** | `GPIO 9` | Open terminal | `open_terminal` |
| **B3** | `GPIO 2` | Screenshot (area) | `screenshot_interactive` |
| **B4** | `GPIO 1` | Toggle mic mute | `mic_toggle_mute`, needs the desktop app |
| **B5** | `GPIO 21` | Volume up (+5%) | `volume_up_5` |
| **B6** | `GPIO 10` | Volume down (-5%) | `volume_down_5` |
| **B7** | `GPIO 3` | Lock session | `lock_screen` |
| **B8** | `GPIO 0` | Macro | Ctrl+Alt+Shift + 8 / U / J (1x / 2x / hold) |

**Timing engine** (defaults, adjustable in the app):

| Parameter | Value | Purpose |
| :--- | :---: | :--- |
| Debounce | 25 ms | Filters switch bounce |
| Click timeout | 250 ms | Maximum gap between taps for a double click |
| Hold timeout | 450 ms | Press length that counts as a long press |

The app sends these values to the pad every time it connects or saves, so the pad always
uses the numbers shown in **Settings**.

---

## Quick start

1. **Flash the firmware.** Download the latest `.bin` from the
   [octopad-firmware releases](https://github.com/SamVivan1/octopad-firmware/releases), or build it
   yourself. The firmware repository's README explains the build steps.
2. **Install the app** for your system (see [Install](#install)).
3. **Connect.** Plug the pad into USB. It needs the cable to power on, even when it types over
   Bluetooth. The app finds the pad by its identity handshake, not by its name.
4. **Pair over Bluetooth (optional).** In your OS Bluetooth settings, select **OctoPad** and
   connect. The pad advertises as a keyboard.
5. **Sync.** Edit keys in the app and save. With the cable connected, the keymap is saved to the
   pad, so it works in standalone mode too (see [Standalone mode](#standalone-mode)).

---

## Default keymap

The default profile uses system actions for B2–B7. Only B8 ships with keyboard shortcuts. Every
slot can be changed in the app.

### Desktop Mode (status LED on)

| Key | Single click | Double click | Hold |
| :---: | :--- | :---: | :---: |
| **B1** | Switch to Home Assistant Mode | — | Switch host |
| **B2** | Open terminal | — | — |
| **B3** | Screenshot (area) | — | — |
| **B4** | Toggle mic mute ¹ | — | — |
| **B5** | Volume up (+5%) | — | — |
| **B6** | Volume down (-5%) | — | — |
| **B7** | Lock session | — | — |
| **B8** | `Ctrl+Alt+Shift+8` | `Ctrl+Alt+Shift+U` | `Ctrl+Alt+Shift+J` |

### Home Assistant Mode (status LED off)

| Key | Single click | Double click | Hold |
| :---: | :--- | :---: | :---: |
| **B1** | Switch to Desktop Mode | — | — |
| **B2–B8** | Home Assistant key 1–7 (pick an entity) | — | — |

¹ Mic mute needs the desktop app. Terminal, screenshot, volume and lock also work in standalone mode.

---

## Actions

Every trigger (single click, double click, hold) can run one or more actions, in order, with
optional delays.

| Action | What it does |
| --- | --- |
| Keyboard shortcut | Sends a modifier + key combination |
| Text | Types a text string |
| Media keys | Play/pause, next, previous and similar keys |
| Volume and mute | Speaker volume up/down/mute, step size 5% |
| Mic mute | Toggles the microphone mute |
| System actions | Lock the session, open a terminal, take a screenshot |
| Launch application | Starts an app you pick from the installed applications list |
| Audio output | Switches the default audio output device |
| Script | Runs a Bash or PowerShell script |
| Delay and chain | Waits, or runs several actions in sequence |
| Mode toggle | Switches between Desktop Mode and Home Assistant Mode |
| Switch host | Moves to the next computer, or to Host 1 or Host 2 |
| Home Assistant | Calls a service on an entity, or fires a webhook (see [Home Assistant](#home-assistant)) |

The action editor is available for each key and each trigger in the **Buttons** page.

---

## Standalone mode

The pad has its own Bluetooth keyboard. When the app is closed, it keeps running the actions
you synced to it.

1. Flash firmware **2.8.0 or newer**.
2. Connect the pad with the USB cable and sync the actions from the app. Saving the profile or
   reconnecting the cable also syncs.
3. Pair the pad once from your OS Bluetooth settings. It appears as **OctoPad** (or the name you
   gave it).
4. Close the app. After about 8 seconds, the pad switches to standalone mode on its own.

| Action | Works without the app? |
| --- | :---: |
| Keyboard shortcuts, volume and media keys, system actions | ✅ |
| Text (ASCII, up to 64 characters) | ✅ |
| Home Assistant, launch application, multi-step sequences | ❌ |
| Text over 64 characters, non-ASCII text | ❌ |

The pad shows a warning on its LED when an action cannot run without the app. The exact pattern is in
the firmware documentation. Standalone mode is verified on Windows; the Linux path is not yet tested.

Notes:
- Standalone typing uses the **US keyboard layout**.
- The action table syncs over **USB**, because BLE writes are too small for the whole table.
  Sync again after you change the keymap.
- The most reliable setup is **USB for the app, Bluetooth for the keyboard**.
- To flash firmware while the app is open, release the USB port from the tray menu, flash the
  board, then reconnect. Bluetooth stays connected.

---

## Two computers

The pad stores two complete keymaps, one per computer. The app on each computer writes only its
own keymap, so editing a key on Linux never changes the Windows keymap.

1. Pair the pad with the first computer. In the app, confirm that this computer's keymap is
   **Host 1**.
2. Hold **B1** on the pad. It switches to Host 2 and opens a pairing window.
3. Pair the pad with the second computer. In its app, set this computer's keymap to **Host 2**,
   then sync.
4. From then on, hold **B1** (or use the host switch in the app) to move between computers. The
   inactive computer stays paired with its Bluetooth on, but has no live link until you switch
   back.
5. Run `FORGET` in the console to drop the Bluetooth bonds. Pair the pad again afterwards.

Any other key can run **Switch host** from the action editor (target: *Next host*, *Host 1* or
*Host 2*). B1 itself is not editable in the app. While a slot is empty, the pad accepts any computer. Once a computer has
paired, only that computer can connect to the slot.

---

## Input link

Choose how the pad sends key events, in the app's connection settings:

- **Auto:** the USB cable wins. Bluetooth takes over when the cable is unplugged.
- **Wired:** USB only.
- **Bluetooth:** Bluetooth only.

Only the active link runs actions, so a key never fires twice when both links are connected.

---

## Home Assistant

Actions of type **Home Assistant** call your Home Assistant instance directly from the app.
No scripts, no `curl` and no local HTTP server.

1. Open the **HA** status pill in the header. It shows green when connected, amber while checking
   and red when disconnected. It refreshes every 30 seconds.
2. Enter your Home Assistant URL and a **Long-Lived Access Token** (Home Assistant → Profile →
   Security → Long-Lived Access Tokens).
3. Test the connection and save. The app scans your controllable entities.
4. In the action editor, pick an entity and a service (`toggle`, `turn_on`, `trigger`,
   `press`, …), then run it to test.
5. Webhooks are supported too: paste the webhook URL into the action.

The token is stored in `ha_config.json` as plain text. Anyone who can read your settings folder can read it.
On Linux the file is limited to your user; on Windows it is not. The token is never shown in the window. Entity lists are cached
in `ha_entities_cache.json`, so they stay visible when Home Assistant is offline. Service calls
time out after 5 seconds, and webhooks after 4 seconds.

---

## Profiles and presets

- **Save** your configuration at any time. The Save button shows when you have unsaved changes.
- **Save as preset** stores the current layout under a name you choose.
- **Three built-in presets** are included as starting points.
- **Import and export** profiles as JSON files, using the native file dialogs. The exported file
  has the same format the earlier Python app reads.

The host slot is local to each computer and is not exported.

---

## Install

Download the latest release from the
[releases page](https://github.com/SamVivan1/octopad-rs/releases/latest).

| Platform | File | How |
| --- | --- | --- |
| Windows | `OctoPad-Setup-<version>.exe` | Run the installer. Installed copies update themselves. |
| Debian / Ubuntu | `octopad_<version>_amd64.deb` | `sudo apt install ./octopad_<version>_amd64.deb`. Installed copies update themselves and ask for your password. |
| Other Linux | `octopad-<version>-linux-x86_64.tar.gz` | Unpack it and run `install.sh`. |

Verify your download with the `SHA256SUMS.txt` file in the same release:

```sh
sha256sum -c SHA256SUMS.txt
```

On Linux, your user needs access to the USB serial port. Add your user to the `dialout` group,
then log out and back in:

```sh
sudo usermod -a -G dialout $USER
```

Start the app with `--hidden` to keep it in the tray. On Linux, the installer adds an autostart
entry that does this.

---

## Updating

- **The app** checks a signed feed and offers new versions in its **Updates** page. Installs from the
  Windows installer and the `.deb` update themselves; the Linux archive is updated by hand. Downloads are checksummed before they are installed.
- **The pad's firmware** updates from the same page, over USB (esptool) or over Bluetooth. An
  over-the-air update over Bluetooth has been tested on hardware from firmware 2.9.0 to 2.9.2.
- Pads on firmware **2.8.0 or older** update over USB first, then over Bluetooth afterwards.
  Standalone mode needs firmware **2.8.0 or newer**.

---

## Configuration

Your settings live in one folder:

| Platform | Folder |
| --- | --- |
| Windows | `%APPDATA%\OctoPad` |
| Linux | `~/.config/octopad` |

| File | Contents |
| --- | --- |
| `config.json` | Your profile: two modes, eight keys, timings |
| `presets/*.json` | Saved presets |
| `ha_config.json` | Home Assistant URL, token and entity cache settings |
| `ha_entities_cache.json` | Cached Home Assistant entities |
| `pad_usb_serial` | The serial number of the pad this computer remembers |
| `update.json` | Update bookkeeping |

The same folder works with the earlier Python app, so both can read your settings. Run one app at
a time while you change settings, so the two do not overwrite each other's changes.

**Renaming the pad:** change its name in the app. The name is stored on the pad and survives
reflashing the firmware. Names can be 1 to 24 characters.

---

## Device protocol

The app and the pad talk over USB serial and over Bluetooth. The pad identifies itself with a
project-specific Bluetooth service and a handshake:

- Service: `6f63746f-7061-4430-8001-000000000001`
- Pad → computer (notify): `…-000000000002`
- Computer → pad (write): `…-000000000003`
- Identity line: `HELLO:OCTOPAD:<device-name>:v<version>`

The app recognises a pad by this handshake, not by its name. Your own ESP32-C3 board works if it
implements the same protocol. Other ESP32-C3 boards share the same USB vendor ID, so the app never
writes to a board that has not answered `WHO` with the `HELLO:OCTOPAD:` line.

Commands (USB serial and Bluetooth):

| Command | Reply | Effect |
| --- | --- | --- |
| `WHO` / `VERSION` | `HELLO:…` / `VERSION:…` | Print the identity line |
| `HELP` | `HELP:…` | List the commands |
| `NAME:<text>` | `NAME:OK:<text>` | Rename and save the pad |
| `TIMING:<d>,<c>,<h>` | `TIMING:OK:…` | Set debounce, click and hold timeouts (ms) |
| `MODE:DESKTOP\|HA` | `MODE:…` | Switch layer and save |
| `LINK:AUTO\|USB\|BLE` | `LINK:OK:…` | Choose the transport that sends key events |
| `HOST:<1\|2\|NEXT>` | `HOST:OK:<n>` | Switch keymap and host (drops the live link only) |
| `ACT2:<host>,<m>,<b>,<t>,<type>,<mods>,<key>,<hex>` | — | Stage one action on a host slot |
| `ACTCLR[:<host>]` | — | Clear the staged table (one host, or both without a suffix) |
| `ACTSAVE` | `ACTSAVED` | Save the staged table to flash |
| `FORGET` | `FORGET:OK` | Delete all bonds and both host slots, reopen pairing |
| `PING` | — | Mark the app as present (standalone mode switch) |
| `SAVE` | `SAVED` | Save name, mode, link, host and timings |
| `INFO` | `INFO:…` | Show name, mode, link, host, protocol, action count and timings |
| `RESET` | `RESET:OK` | Restore default timings, Auto link and Desktop Mode |
| `RESTART` | `REBOOTING` | Reboot the ESP32 |

The full protocol, with the exact message formats, is in
[`docs/protocol.md`](docs/protocol.md). 
---

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| The app does not find the pad over USB | On Linux, add your user to `dialout`. For a self-built board, enable **USB CDC On Boot**. Unplug and replug the cable. |
| Keys fire twice | Both links are active. Set the input link to *Auto*, or to the link you want. |
| Standalone mode does not type | The LED blinks five times. The action needs the app (Home Assistant, launch application, sequences), or the text is too long or not ASCII. |
| Bluetooth does not reconnect after pairing | Run `FORGET`, then pair the pad again. If it still fails, update the firmware over USB. |
| Flashing fails while the app is open | Release the USB port from the tray menu, flash the board, then reconnect. |
| A key press does not light up in the app | Presses reach the app only while it is connected to the pad. With the app closed, the pad runs its keys in standalone mode. |

---

## Build from source

Requires **Rust 1.90 or newer** (edition 2024).

- **Windows:** the MSVC toolchain and the Visual Studio C++ build tools that the GPUI window uses.
- **Linux:** the runtime and build libraries listed in
  [`packaging/linux/README.md`](packaging/linux/README.md).

```sh
cargo test                 # the core test suite, no hardware needed
cargo run -p octopad-app   # start the app
```

Before a change is done, these three commands must pass:

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests that need a real pad are marked `#[ignore]`. [`docs/testing.md`](docs/testing.md) lists
them and the hardware checklists.

**Packaging:**

- Windows installer: [`packaging/windows/octopad.iss`](packaging/windows/octopad.iss) (Inno Setup).
- Debian package: [`packaging/linux/build-deb.sh`](packaging/linux/build-deb.sh).
- Linux archive: [`packaging/linux/build-archive.sh`](packaging/linux/build-archive.sh).

---

## How the code is organised

The project has a hard split between the rules and the window:

```
crates/
  octopad-core/   device protocol, configuration, links, storage, actions, updates
                  (no UI crate)
  octopad-app/    GPUI window: header, sidebar and three pages (no rules)
docs/
  architecture.md       how the split works, and why
  protocol.md           the pad protocol over USB and Bluetooth
  testing.md            what is tested, and what needs hardware
  parity-checklist.md   feature-by-feature status
  milestones/           task tables with IDs, status and acceptance criteria
  decisions/            decision records for expensive-to-reverse choices
packaging/              Windows installer, Linux archive and Debian package
```

- The core owns every rule. The window receives a `Snapshot` and sends `Command`s. It never reads
  files, talks to the pad or keeps its own copy of the configuration.
- Platform code (Windows, Linux) sits behind one seam in the core. Adding a platform means
  implementing that seam, not changing the rules.

---

## Status

| Area | State |
| --- | --- |
| Configuration, profiles, presets, storage | Done |
| USB and Bluetooth links, pad identification, live state | Working on Windows with a real pad. Some rows are still partial (see the checklist). |
| Actions, audio, applications, scripts | Working on Windows. Not yet checked on a pad for every action. |
| Home Assistant | Working on Windows |
| Tray, single instance, autostart | Working on Windows |
| App updates and firmware updates over USB and Bluetooth | App updates work. Firmware over Bluetooth verified from 2.9.0 to 2.9.2. |
| Linux | Builds and runs under WSL2. Packaging is written. Not yet checked on a Linux desktop with a pad. |
| Parity with the earlier Python app | Open: the same pad running both apps, and some partial rows. See the checklist. |

Feature-by-feature status is in [`docs/parity-checklist.md`](docs/parity-checklist.md).

---

## Support and security

- **Bugs and feature requests:** open an issue on the
  [issue tracker](https://github.com/SamVivan1/octopad-rs/issues).
- **Security problems:** do not open a public issue. Contact the maintainer privately through
  GitHub first.

## Contributing and license

Contributions are welcome. Read [`AGENTS.md`](AGENTS.md) before your first change: it describes the
workflow, the rules that keep the core and the window apart, and the definition of done. Work is
tracked as tasks in [`docs/milestones/`](docs/milestones/).

Released under the [MIT License](LICENSE).
