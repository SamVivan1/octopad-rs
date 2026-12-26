#!/usr/bin/env bash
# Build a release archive: octopad-<version>-linux-x86_64.tar.gz containing the
# binary, the desktop entry, the icon and install.sh. Run from any folder.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

cargo build --release --locked -p octopad-app
version="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="octopad-app"))')"
arch="$(uname -m)"
name="octopad-${version}-linux-${arch}"
stage="$(mktemp -d)/${name}"

mkdir -p "$stage"
install -m 0755 "${CARGO_TARGET_DIR:-$root/target}/release/octopad" "$stage/octopad"
install -m 0644 packaging/linux/octopad.desktop "$stage/octopad.desktop"
install -m 0644 packaging/linux/octopad.svg "$stage/octopad.svg"
install -m 0755 packaging/linux/install.sh "$stage/install.sh"
install -m 0644 packaging/linux/README.md "$stage/README.md"

mkdir -p dist
tar -C "$(dirname "$stage")" -czf "dist/${name}.tar.gz" "$name"
sha256sum "dist/${name}.tar.gz" | tee "dist/${name}.tar.gz.sha256"
