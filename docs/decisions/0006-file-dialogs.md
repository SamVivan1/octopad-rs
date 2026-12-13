# 0006 — File dialogs for import/export

**Status:** open — decide in M3 before M3-06

## Context

Importing and exporting a profile needs a native "open" and "save" dialog. GPUI
has no file dialog. The Python app uses `QFileDialog`.

## Options

| Option | Pros | Cons |
|--------|------|------|
| `rfd` | one API, native dialogs, async and blocking modes | pulls GTK/XDG portal dependencies on Linux; extra build surface |
| `tinyfiledialogs` | tiny, C library, native on Windows | appearance is dated; Linux still needs a backend |
| Hand-rolled Windows dialog | no new crates, full control | Windows-only; M6 inherits a second implementation |
| Path text field in the app | no dependency at all | not a native experience; typo-prone |

## Criteria

1. Windows looks native (the primary platform).
2. Linux is not a build hazard for M6.
3. The app crate, not the core, owns the dialog; the core only validates and
   reads/writes the chosen path.
4. Cancelling is distinguishable from failing.

## Decision

_Not decided._ Record the choice here, add the dependency note, and update
[`../plan.md`](../plan.md)'s open questions when it is made.
