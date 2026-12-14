# 0015 — `winresource` for the Windows executable icon

**Status:** accepted

## Context

The installed app showed the default executable icon in the taskbar, the title
bar and Explorer. GPUI draws the window icon from the executable's own icon
resource (id 1) and there is no runtime API to change it, so the icon has to be
linked into the `.exe`.

## Decision

Build dependency `winresource` (Windows targets only) compiles
`crates/octopad-app/assets/octopad.ico` into the executable from `build.rs`.
The `.ico` is generated from the SVG and committed (see
`crates/octopad-app/assets/README.md`), so no SVG renderer is needed to build.

## Consequences

- Building for Windows needs the Windows SDK resource compiler (`rc.exe`),
  which the GitHub Windows runner and Visual Studio installs already have.
- Nothing is added to the Linux build; there the icon is the SVG that the
  `.deb` and the archive install under `hicolor`.
