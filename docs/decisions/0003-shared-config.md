# 0003 — Share `%APPDATA%\OctoPad` with the Python apps

**Status:** accepted (M0)

## Context

Users already have profiles, presets, Home Assistant credentials and pairings.
A rewrite that starts from an empty state is a rewrite nobody switches to.

## Decision

The Rust app reads and writes the **same** files as the Python apps:

```
%APPDATA%\OctoPad\
  config.json      schemaVersion 3 profile
  presets\*.json   saved presets, slugged names
  ha_config.json   URL + long-lived token
  pad_usb_serial   remembered pad
  update.json      update bookkeeping
```

Compatibility is a tested property, not an intention:

- identical JSON key order (`serde_json` with `preserve_order`, fields declared
  in the Python order);
- legacy single-action objects stay objects, edited slots become lists;
- unknown action fields are preserved through the flattened `Action::fields`;
- `activeModeIndex`, `activePreset` and `hostSlot` are excluded from the dirty
  comparison, matching `state.py`;
- writes are atomic (temp file + rename).

Only one app writes at a time. Both may read; the README and the UI should not
pretend otherwise.

## Consequences

- Users can try the rewrite and go back without losing anything.
- Every config change must be checked against the Python writer. The
  round-trip test is the guard rail.
- A future schema v4 has to be designed in both codebases or the shared folder
  must be forked deliberately, with a documented migration.

## Alternatives rejected

- **A separate data folder** (`%APPDATA%\OctoPad-RS`). Cleaner in theory, but it
  splits the user's profiles and presets in two, and "which app has my keys?"
  is a worse problem than compatibility work.
- **Import once, then own the data.** Creates two divergent copies the moment
  the user edits something in the other app.
