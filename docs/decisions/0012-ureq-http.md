# 0012 — `ureq` for Home Assistant HTTP
**Status:** accepted (M4-01)

## Context

M4 needs blocking HTTP(S) calls to Home Assistant (`/api/`, `/api/states`,
`/api/services/...`) and to webhook URLs, with short per-call timeouts like the
Python app's `urllib` calls. Home Assistant is often reached over plain HTTP on a
LAN, and sometimes over HTTPS.

## Decision

Use `ureq` 3 with `default-features = false` and the features `rustls` and
`platform-verifier`:

- blocking I/O, so no async runtime enters the core
  ([ADR 0004](0004-synchronous-core.md));
- TLS through `rustls`, certificates checked against the operating system's
  trust store, so a user's own CA installed in Windows works as it does for the
  Python app;
- no gzip, cookies, JSON or proxy features: bodies are built and parsed with
  `serde_json`, which is already a dependency.

All HTTP goes through the `ha::http::Http` trait; `ureq` appears in one file and
tests use a fake.

## Consequences

- A slow Home Assistant blocks only the thread that made the call: connection
  tests and entity reloads run on short-lived threads, and the action runner has
  its own thread, so the worker never waits on the network.
- `rustls` brings `ring`, which needs a C compiler on Linux (present on any
  development box that already builds `btleplug`).

## Alternatives rejected

- **`reqwest`.** Pulls `tokio` and `hyper` in against ADR 0004.
- **`minreq` / hand-written HTTP.** No dependable HTTPS story for HA behind a
  reverse proxy.
- **`curl` subprocess.** The Python app moved away from it on purpose; it also
  puts the token on a command line.
