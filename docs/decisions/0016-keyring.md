# 0016 — `keyring` for Home Assistant token storage

**Status:** accepted

## Context

Previously the Home Assistant long-lived access token was stored as plain text
in `ha_config.json` (with `0600` permissions on Unix and standard user-folder
permissions on Windows). Storing the token in the operating system's credential
store reduces exposure if the settings folder is backed up, synced, or read by
another program running without keyring access.

## Decision

Use `keyring` 3.6 with the features `windows-native`, `sync-secret-service`,
and `crypto-rust`:

- on Windows, tokens are stored in Windows Credential Manager;
- on Linux, tokens are stored through Secret Service over D-Bus (`libdbus` is
  already linked via `btleplug`, so no new system library is added);
- on other targets, `OsKeyring` returns an error instead of using `keyring` 3's
  in-memory mock store, which would silently lose the token on restart;
- when no system keyring is available (or writing fails), `ha::config` falls
  back to the legacy plain-text `{"url", "token"}` shape in `ha_config.json`
  (owner-only on Unix) and warns the user via a toast;
- when the keyring holds the token, `ha_config.json` keeps
  `{"url": "...", "token": "", "tokenStorage": "keyring"}` so the file stays
  parseable while never holding the secret;
- an existing plain-text token in `ha_config.json` is migrated into the keyring
  on load when one is available.

All access goes through the `TokenStore` trait; tests use `MemoryStore` or
`NoKeyring` via `default_store()` (`#[cfg(test)]`) and never touch the real
keyring.

## Consequences

- On Windows and Linux desktops with a Secret Service daemon (for example GNOME
  Keyring or KWallet), the token no longer sits in plain text on disk.
- After migration into the keyring, `ha_config.json` has an empty `token` field,
  so the older Python app treats Home Assistant as not configured until a token
  is saved there again.
- Headless Linux systems without a running Secret Service daemon continue to
  work via the plain-text file fallback.

## Alternatives rejected

- **Always require a keyring.** Breaks headless Linux sessions and minimal
  window managers without a Secret Service daemon.
- **Home-grown encryption with a key file next to `ha_config.json`.** Moves the
  secret rather than protecting it.
- **`async-secret-service` / `zbus`.** Pulls an async runtime into the core
  against [ADR 0004](0004-synchronous-core.md); `sync-secret-service` reuses
  the `dbus` dependency already brought in by `btleplug`.
