# Brand assets

Sources are the SVGs (`octopad.svg` and `tray-*.svg`). The binary files are
generated from them using Inkscape (for accurate SVG rendering) and ImageMagick
(for `.ico` and raw `.rgba` packing), and committed so building needs no SVG
renderer:

```sh
tmp="$(mktemp -d)"
for s in 256 128 64 48 32 24 16; do
  inkscape octopad.svg -w "$s" -h "$s" -o "$tmp/octopad-$s.png"
done
cp "$tmp/octopad-128.png" octopad-128.png
magick "$tmp/octopad-256.png" "$tmp/octopad-128.png" "$tmp/octopad-64.png" \
       "$tmp/octopad-48.png" "$tmp/octopad-32.png" "$tmp/octopad-24.png" \
       "$tmp/octopad-16.png" octopad.ico
for st in connected checking off; do
  inkscape "tray-$st.svg" -w 64 -h 64 -o "$tmp/tray-$st.png"
  magick "$tmp/tray-$st.png" -depth 8 "rgba:tray-$st.rgba"
done
rm -rf "$tmp"
```

- `tray-*.rgba`: 64x64 raw RGBA (16,384 bytes each), green (connected), amber (checking), red (off).
- `octopad.ico`: embedded in the Windows executable (resource id 1), used by
  the taskbar, the window and the installer.
- `octopad-128.png`: the mark shown in the title bar, HUD cheat sheet, and Linux `128x128` hicolor icon.
