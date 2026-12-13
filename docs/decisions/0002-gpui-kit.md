# 0002 — GPUI with `gpui-kit` as the UI stack

**Status:** accepted (M0)

## Context

The window is a desktop tool with a sidebar, a grid of cards, forms and a
console. It must follow the Windows light/dark setting, feel native, and be
replaceable later.

## Decision

- UI: [`gpui`](https://crates.io/crates/gpui) (Zed's GPU-accelerated toolkit).
- Components: [`gpui-kit`](https://crates.io/crates/gpui-kit) `0.13`, which
  re-exports GPUI plus a small component set (`h_flex`, `v_flex`, …) and the
  `gpui_component_assets` needed for basic widgets.

`gpui-kit` re-exports GPUI as `gpui_kit::*`. The app crate therefore does **not**
list `gpui` as a direct dependency: two `gpui` crates in one dependency graph
produce two incompatible sets of `Rgba`, `Hsla` and `Div` types, and 140+
type-mismatch errors.

## Consequences

- Near-native rendering and animation, no webview, no Electron.
- GPUI's API is pre-1.0 and does change. All UI code is confined to
  `octopad-app`, and the core's tests never touch GPUI, so upgrades are a
  contained chore.
- Some conveniences are missing (no `FluentBuilder::when`, no tray, no file
  dialogs), so small helpers live in the app crate:
  - `WhenExt::when` — conditional builder steps;
  - `theme.rs` — a palette that follows `window.appearance()`;
  - `overflow_y_scroll` needs an explicit `.id(...)` because it is a
    `StatefulInteractiveElement` method.
- `gpui-kit` probes for a demo font on startup and logs a warning when it is
  absent. It is harmless and not our asset.

## Alternatives rejected

- **egui.** Mature, simple, but immediate-mode and visually "tool-like"; harder
  to reach the native feel the app wants.
- **Tauri / webview.** Two languages and an IPC layer for a small tool; also
  drags a browser engine into a background utility.
- **Iced.** Good fit conceptually, but the widget design system needed rework and
  the ecosystem is thinner for desktop-app chrome.
