# M4 — Home Assistant

**Goal:** buttons can drive Home Assistant: credentials, connection status, the
entity list (cached), service calls and webhooks — same behaviour as
`windows-app/home_assistant.py`.

**Depends on:** M1 (status must be live), M2 (dispatch). **Blocks:** nothing.

## Tasks

| ID | Status | Owner | Updated | Task | Done when |
|----|--------|-------|---------|------|-----------|
| M4-01 | done | claude | 2026-12-14 | HA client core | blocking HTTP client behind the existing worker; `GET /api/` tests a connection; errors classified (auth, unreachable, timeout) with the Python messages |
| M4-02 | done | claude | 2026-12-14 | Credentials storage | read/write `ha_config.json` with the same keys and owner-only permissions on Unix; never log the token |
| M4-03 | done | claude | 2026-12-14 | Entity list and cache | fetch `/api/states`, decorate with domain/friendly name/services/icon/default service, cache to disk with a timestamp, refresh on demand and at startup |
| M4-04 | done | claude | 2026-12-14 | Service calls | `POST /api/services/<domain>/<service>` with entity and data; domain inferred from the entity id when absent |
| M4-05 | done | claude | 2026-12-14 | Webhooks | `POST` the configured URL with the JSON payload; 4 s timeout as in Python |
| M4-06 | done | claude | 2026-12-14 | Settings: Home Assistant group | URL + token fields, Test button, status row, entity count, "reload entities" |
| M4-07 | done | claude | 2026-12-14 | Entity picker for actions | filter by domain/name in the action editor; choosing one fills domain, service and entity |
| M4-08 | done | claude | 2026-12-14 | Dispatch integration | `home_assistant`/`ha_service`/`ha_webhook` run through M2's executor with real results and messages |
| M4-09 | done | claude | 2026-12-14 | Status in the header | HA pill green/amber/red with the same meaning as the Python app, and the tray menu entry |

## Design notes

- The Python client uses `urllib` with a 4 s timeout. Match the timeouts; they
  are part of the perceived behaviour.
- Token handling: keep it in `ha_config.json` only; never in `config.json`, never
  in the console, never in a panic message.
- Entity cache shape must stay compatible (`{saved_at, url, entities: [...]}`) so
  the Python app can keep using the same file when the user switches back.
- No async runtime: HTTP calls block the worker. A slow HA must not freeze the
  window, because the window never waits on the core — but it does delay
  presses; note this and consider a bounded timeout budget.

## Log

| Date | Task | Commit | What changed |
|------|------|--------|--------------|
| 2026-12-13 | — | — | Milestone written, no code started |
| 2026-12-14 | M4-01 | — | `ha::http` (the only file that names `ureq`, ADR 0012, fake server for tests) and `ha::client::check_connection` with the Python messages: connected, 401, other HTTP status, timeout, unreachable. 3 s limit as the Python read timeout |
| 2026-12-14 | M4-02 | — | `ha::config`: `Credentials` (token redacted in `Debug`), `load`/`save` of `ha_config.json` with the Python keys `url`/`token`, written atomically and 0600 on Unix (checked on Linux in WSL) |
| 2026-12-14 | M4-03 | — | `ha::entities`: the Python domain/service table, decoration, `parse_states` (filter, sort by domain then lower-cased friendly name), `fetch` (5 s background, 8 s forced), disk cache `ha_entities_cache.json` with `{saved_at, url, entities}` ignored when written for another URL. `HaEntity` and `HaState.url/entities` added to the snapshot. Refresh at startup and on demand is wired in M4-08 |
| 2026-12-14 | M4-04 | — | `ha::client::call_service`: `POST /api/services/<domain>/<service>`, entity id merged into the data, 5 s, Python messages (`Service d.s executed successfully`, `HTTP n: <first 100 bytes>`, `Connection error: ...`). Domain inference from the entity id already lives in the M2 executor and is covered again by a test through the executor |
| 2026-12-14 | M4-05 | — | `ha::client::send_webhook`: JSON payload (`{}` when empty), no token, 4 s, `Webhook sent to Home Assistant (HTTP n)`; failures read like the Python app (`Action execution error: HTTP Error 404: Not Found`, `<urlopen error timed out>`). `ha::live::LiveHomeAssistant` implements the M2 `HomeAssistant` trait over both |
| 2026-12-14 | M4-08 | — | `ha::runtime::HaRuntime` owns credentials, status and entities; every network call runs on its own thread and the worker only polls the results, so a slow server never delays presses. The runner executes `home_assistant`/`ha_service`/`ha_webhook` through `LiveHomeAssistant` (real results and messages). Commands `SetHaCredentials`, `TestHaConnection`, `ReloadEntities`, `CallHaService` are real (the last goes through the runner like a press). Status refreshes every 30 s; entities load at startup (cache shown first). Token never appears in a snapshot (tested). The `Unsupported` answer for these commands is gone |
| 2026-12-14 | M4-06 | — | Settings has a Home Assistant card: status pill and message, URL box, masked token box (its placeholder says a token is saved; it is never read back), Save and test, Test connection, entity count with source and Reload entities. Built and smoke-run (the window starts), not inspected by eye |
| 2026-12-14 | M4-07 | — | The `home_assistant` form lists entities with a search box and domain chips; picking one fills entityId, domain, friendlyName and the domain's default service, and offers that entity's services as chips; manual entity/service fields stay for an unreachable server. `ha_webhook` gets its URL field. `filter_entities` is tested |
| 2026-12-14 | M4-09 | — | Header pill `HA: Connected` / `HA: checking...` / `HA: disconnected` (green, amber, red; grey `not set up`) from `HaState` (new `checking` flag); tray menu shows the status and a `Test Home Assistant` item when configured. M4 is complete |
