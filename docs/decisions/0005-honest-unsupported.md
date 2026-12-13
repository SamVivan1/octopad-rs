# 0005 — Unimplemented commands answer `Event::Unsupported`

**Status:** accepted (M0)

## Context

Milestones mean the window grows faster than the core. A button that exists but
does nothing is indistinguishable from a bug, and users (and agents) waste time
debugging a feature that was never wired.

## Decision

Every `Command` has an implementation. If the current build cannot serve it, the
worker emits:

```rust
Event::Unsupported { command: "InstallFirmware" }
```

and writes a console line naming the milestone that owns the behaviour. The
window shows a message instead of pretending.

## Consequences

- The parity checklist can be tested by pressing buttons, not just by reading
  code.
- Adding a command to the enum forces a decision now: implement, or answer
  `Unsupported` deliberately.
- The app's UI can ship ahead of the core without lying about it.

## Alternatives rejected

- **Only expose commands that are implemented.** The enum would churn on every
  milestone PR and the UI would need conditional plumbing for each page.
- **Silent no-op.** Indistinguishable from a bug; trains users to distrust the
  app.
