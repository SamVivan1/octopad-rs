#!/usr/bin/env bash
# Install OctoPad for the current user: no root needed.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor/scalable/apps"

mkdir -p "$bin" "$apps" "$icons"
install -m 0755 "$here/octopad-app" "$bin/octopad-app"
install -m 0644 "$here/octopad.svg" "$icons/octopad.svg"
sed "s|^Exec=.*|Exec=$bin/octopad-app|" "$here/octopad.desktop" > "$apps/octopad.desktop"
# Start with the desktop session, hidden in the tray (the Python installer does too).
autostart="$HOME/.config/autostart"
mkdir -p "$autostart"
sed -e "s|^Exec=.*|Exec=$bin/octopad-app --hidden|" "$here/octopad.desktop" > "$autostart/octopad.desktop"
update-desktop-database "$apps" 2>/dev/null || true
gtk-update-icon-cache -q -t -f "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
echo "Installed to $bin/octopad-app"
echo "Settings are shared with the Python app in ~/.config/octopad"
