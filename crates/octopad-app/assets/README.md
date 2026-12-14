# Brand assets

Sources are the SVGs, copied from the Python app's Linux package
(`linux-app/octopad.svg`, `linux-app/tray-icons/`). The binary files are
generated from them with ImageMagick and committed, so building needs no SVG
renderer:

```sh
for s in connected checking off; do
  magick -background none -density 600 tray-$s.svg -resize 64x64 -depth 8 rgba:tray-$s.rgba
done
magick -background none -density 600 octopad.svg -define icon:auto-resize=256,128,64,48,32,24,16 octopad.ico
magick -background none -density 600 octopad.svg -resize 128x128 octopad-128.png
```

- `tray-*.rgba`: 64x64 raw RGBA, green (connected), amber (checking), red (off).
- `octopad.ico`: embedded in the Windows executable (resource id 1), used by
  the taskbar, the window and the installer.
- `octopad-128.png`: the mark shown in the title bar.
