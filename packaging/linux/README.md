# OctoPad on Linux

## Install

```sh
tar xzf octopad-<version>-linux-x86_64.tar.gz
cd octopad-<version>-linux-x86_64
./install.sh
```

The app keeps its data in `~/.config/octopad`, the same folder the Python app
uses, so both can be used on one profile.

## Runtime packages

| Needed for | Debian / Ubuntu package |
|------------|-------------------------|
| the window (X11 or Wayland) | `libxkbcommon-x11-0`, `libwayland-client0`, `libvulkan1` (or a Mesa GL driver), `libfontconfig1` |
| the tray icon | `libgtk-3-0`, `libayatana-appindicator3-1` (GNOME also needs the *AppIndicator* extension) |
| Bluetooth | `bluez` (the `bluetooth` service running) |
| USB pad | nothing extra on most systems; add yourself to the `dialout` group if `/dev/ttyACM0` is not writable |
| keyboard and text actions | one of `wtype` (Wayland), `ydotool` (GNOME Wayland, needs `ydotoold`), `xdotool` (X11) |
| volume, mute, output switching | `wpctl` (PipeWire) or `pactl` (PulseAudio) |
| media keys | `playerctl` |
| lock, terminal, screenshot | `loginctl`, a terminal emulator, `gnome-screenshot` |
| USB firmware recovery | `esptool` (`pip install --user esptool`) |

An action whose tool is missing answers with what to install; nothing fails
silently.

## Building from source

```sh
sudo apt install build-essential pkg-config libdbus-1-dev libgtk-3-dev \
  libayatana-appindicator3-dev libxdo-dev libxkbcommon-x11-dev libwayland-dev \
  libvulkan-dev libfontconfig-dev libssl-dev cmake clang
packaging/linux/build-archive.sh
```

## Status

Built and started under WSL2 (X11); the tray, Bluetooth, USB and every action
are not yet checked on a real desktop with a pad. See
`docs/milestones/M6-linux.md`.
