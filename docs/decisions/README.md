# Decisions

One file per decision that is expensive to reverse. Format: context, decision,
consequences, alternatives rejected.

| ADR | Decision | Status |
|-----|----------|--------|
| [0001](0001-core-ui-split.md) | Core/window split with commands, snapshots and events | accepted |
| [0002](0002-gpui-kit.md) | GPUI with `gpui-kit` as the UI stack | accepted |
| [0003](0003-shared-config.md) | Share `%APPDATA%\OctoPad` with the Python apps | accepted |
| [0004](0004-synchronous-core.md) | One synchronous worker thread, no async runtime in the core | accepted |
| [0005](0005-honest-unsupported.md) | Unimplemented commands answer `Event::Unsupported` | accepted |
| [0006](0006-file-dialogs.md) | File dialogs for import/export | **open** — decide in M3 |
| [0007](0007-tray.md) | Tray implementation | **open** — decide in M3 |
| [0008](0008-firmware-flashing.md) | How the flasher is driven for USB OTA | accepted |
| [0009](0009-serialport.md) | `serialport` for USB serial | accepted |
| [0010](0010-ble-stack.md) | `btleplug` + a private `tokio` runtime for Bluetooth LE | accepted |
| [0011](0011-windows-crate.md) | `windows` crate for OS actions (SendInput, Core Audio, shell) | accepted |
| [0012](0012-ureq-http.md) | `ureq` for Home Assistant HTTP | accepted |
| [0013](0013-ring-and-base64.md) | `ring` and `base64` for the signed update feed | accepted |
| [0014](0014-gtk-for-the-linux-tray.md) | `gtk` for the Linux tray | accepted |
| [0015](0015-winresource-for-the-exe-icon.md) | `winresource` for the Windows executable icon | accepted |
| [0016](0016-keyring.md) | `keyring` for Home Assistant token storage | accepted |

A dependency that does not appear in an ADR needs one before it is merged.
