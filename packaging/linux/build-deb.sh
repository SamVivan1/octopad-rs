#!/usr/bin/env bash
# Build dist/octopad_<version>_<arch>.deb from target/release/octopad.
# Needs dpkg-deb (Debian, Ubuntu, WSL). Run after `cargo build --release -p octopad-app`.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

version="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="octopad-app"))')"
arch="$(dpkg --print-architecture)"
bin="${CARGO_TARGET_DIR:-$root/target}/release/octopad"
[ -x "$bin" ] || { echo "build the release binary first: $bin" >&2; exit 1; }

stage="$(mktemp -d)/octopad_${version}_${arch}"
install -D -m 0755 "$bin" "$stage/usr/bin/octopad"
# Compatibility symlink for 0.1.x installs and existing shortcuts.
ln -s octopad "$stage/usr/bin/octopad-app"
install -D -m 0644 packaging/linux/octopad.desktop "$stage/usr/share/applications/octopad.desktop"
install -D -m 0644 packaging/linux/octopad.svg "$stage/usr/share/icons/hicolor/scalable/apps/octopad.svg"
install -D -m 0644 crates/octopad-app/assets/octopad-128.png "$stage/usr/share/icons/hicolor/128x128/apps/octopad.png"
# The pad is an Espressif USB device: let the logged-in user open it without
# joining the dialout group.
install -d "$stage/usr/lib/udev/rules.d"
cat > "$stage/usr/lib/udev/rules.d/70-octopad.rules" <<'RULE'
SUBSYSTEM=="tty", ATTRS{idVendor}=="303a", TAG+="uaccess"
RULE

install -d "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: octopad
Version: ${version}
Section: utils
Priority: optional
Architecture: ${arch}
Depends: libc6, libxkbcommon-x11-0, libwayland-client0, libfontconfig1, libgtk-3-0, libayatana-appindicator3-1, libvulkan1 | libgl1
Recommends: bluez, pkexec
Maintainer: SamVivan and the OctoPad contributors <https://github.com/SamVivan1/octopad-rs>
Homepage: https://github.com/SamVivan1/octopad-rs
Description: Configure and run the OctoPad macropad
 Native app for the 8-key OctoPad: button actions, Home Assistant, pad
 firmware updates. Settings are shared with the Python app in ~/.config/octopad.
CONTROL
cat > "$stage/DEBIAN/postinst" <<'POST'
#!/bin/sh
set -e
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --subsystem-match=tty 2>/dev/null || true
gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
update-desktop-database /usr/share/applications 2>/dev/null || true
POST
chmod 0755 "$stage/DEBIAN/postinst"

mkdir -p dist
dpkg-deb --build --root-owner-group "$stage" "dist/octopad_${version}_${arch}.deb"
dpkg-deb --info "dist/octopad_${version}_${arch}.deb" | head -12
