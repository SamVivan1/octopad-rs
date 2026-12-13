# 0001 — Core/window split with commands, snapshots and events

**Status:** accepted (M0)

## Context

The goal is a Rust app whose UI can be replaced later without rewriting the
behaviour. The Python app grew a Qt-free `state.py`, but the UI still imports
modules with side effects and reads global state.

## Decision

Two crates with a one-way dependency:

- `octopad-core` owns every rule and every I/O call. It exposes
  `Core::start`, `Core::send(Command)` and `Core::subscribe() ->
  Receiver<Update>`.
- `octopad-app` depends on it, renders `Arc<Snapshot>` and sends `Command`.

`Update` is `Snapshot(Arc<Snapshot>)` or `Event(Event)`. All three contract types
are plain `serde` types so an FFI shim or a JSON-RPC server can expose the core
to another toolkit.

## Consequences

- The core is testable without a display or a window, and the window cannot
  duplicate configuration state without fighting the snapshot.
- Every new feature pays a small tax: data must be designed as state, an event,
  or a command. In practice this has made the feature list clearer.
- Repaints are driven by state changes, not by widget callbacks; a no-op command
  produces no repaint because publishing dedupes on equality.

## Alternatives rejected

- **One crate with modules.** Cheaper on day one, but nothing prevents a
  `use gpui::*` leaking into the logic, which is the exact failure mode being
  designed out.
- **Immediate-mode state sharing (Rc<RefCell<Config>>).** Fast to write, but it
  makes the config reachable from any thread and from the UI, and it cannot be
  serialised for an FFI bridge.
- **Actor with async runtime.** Unnecessary now: the core has one owner thread
  and blocking I/O; see [0004](0004-synchronous-core.md).
