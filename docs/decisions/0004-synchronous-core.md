# 0004 — One synchronous worker thread, no async runtime in the core

**Status:** accepted (M0), to be revisited for transports if needed

## Context

The core must own configuration, disk, and later the pad link, Home Assistant
and updates. The UI must never block on any of it.

## Decision

`Core::start` loads the configuration, builds the first snapshot, spawns one
`std::thread`, and returns. The thread owns all state and blocks on a
`crossbeam-channel` receiver:

```
UI thread ──Command──► worker ──Snapshot/Event──► UI thread
                         │
                         └─ blocking I/O: serial, disk, HTTP
```

Transports that need their own scheduling (BLE, which is `async`) get their own
runtime **inside their module** and hand lines to the worker through a channel.
The UI gets no runtime at all.

## Consequences

- Simple ordering: commands apply one at a time, so there are no locks around
  the configuration and no reentrancy.
- A blocking call (a slow HA request, a flash) delays presses; acceptable for a
  tool whose inputs are a human pressing a key, and visible in the console.
- Actions that take seconds (delay, scripts) must not block the worker forever.
  Long work is spawned, not awaited, or given a bounded timeout.
- If M1 shows that two transports plus OTA really need async coordination, the
  decision to add `tokio` will be recorded here rather than assumed.

## Alternatives rejected

- **Async core (`tokio` everywhere).** More machinery than a single-owner state
  machine needs, and it would push `async` into the UI crate's subscription loop.
- **No worker thread (UI owns everything).** The first slow disk or serial read
  freezes the window.
- **One thread per feature.** Shared mutable state comes back, along with
  ordering bugs between the link and the config.
