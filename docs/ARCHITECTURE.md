# Architecture (Step 4)

Claude Remote Control is a self-hosted bridge between Claude Code running inside the official Claude Desktop app and a paired remote client (interim web dashboard, later Flutter Android app) over a private network.

```text
Windows workstation (interactive user session)
┌──────────────────────────────────────────────────────────────────────┐
│ Claude Code (Desktop bundled runtime)                                │
│   hooks ──► crc-hook ──► loopback HTTP ──► crc-backend local listener│
│   transcript files (read-only, future reader)                        │
│                                                                      │
│ crc-backend                                                          │
│   main (config, tracing, graceful shutdown)                          │
│   ├─ hooks        event normalisation, dedupe, state transitions     │
│   ├─ interactions pending permissions, waiters, expiry               │
│   ├─ auth         pairing, hashed device tokens, rate limit          │
│   ├─ prompts      delivery state machine, hook confirmation          │
│   ├─ automation   CommandPromptSubmitter ──► crc-uia (UIA)           │
│   ├─ api          REST, SSE, WebSocket, health, audit                │
│   ├─ store        SQLite (SQLx) migrations, persistence              │
│   └─ config       TOML + env + OS directories                        │
│                                                                      │
│ remote listener (Tailscale) — authenticated device APIs/dashboard    │
└──────────────────────────────────────────────────────────────────────┘
                              │ private network
                      paired phone / browser
```

## Module boundaries

| Module | Responsibility |
|---|---|
| `model.rs` | Serializable domain types, session state transition graph, prompt/interaction enums. |
| `state.rs` | In-memory runtime state + SQLite write-through, dedupe cache, audit ring, crash recovery, event publishing, retention/prune helpers. |
| `store.rs` | SQLx SQLite pool, embedded migrations, queries and row mapping. |
| `hooks.rs` | Local-only hook ingestion, payload validation, idempotency keys, state updates, permission wait integration, prompt confirmation. |
| `interactions.rs` | Pending permission lifecycle: register, waiters, expiry, resolve/respond validation, hook response builders, audit. |
| `auth.rs` | Pairing challenges, pairing completion, Bearer/cookie auth middleware, rate limiting, device administration, revocation + audit. |
| `prompts.rs` | Prompt API, idempotency, delivery state machine, submitter trait, hook confirmation, timeout-to-uncertain. |
| `automation.rs` | External command submitter protocol (`crc-uia`), bounded execution/parsing. |
| `api.rs` | REST read APIs, health/database check, SSE/WebSocket streams with resumable cursors, audit listing. |
| `config.rs` | Defaults, TOML parsing (`deny_unknown_fields`), env overrides, OS directory resolution. |
| `main.rs` | Startup order, tracing (stdout + daily files), listeners, tickers, graceful shutdown, pool close. |
| `crates/claude-hooks` | Native hook relay: fast non-blocking forwarding; blocking `PermissionRequest` decision relay with fail-safe local fallback. |
| `crates/windows-automation` | `crc-uia` UIA helper: active-session verification, draft protection, composer `ValuePattern`, `Send` invoke, `inspect`. |

## Event model and cursors

- Every domain event has a monotonically increasing `seq` assigned under the inner state lock, appended to a 500-entry ring, persisted to `events`, and broadcast to subscribers.
- Clients consume SSE (`/api/v1/events`) or WebSocket (`/api/v1/ws`) with cursor recovery (`?since`/`Last-Event-ID`). Backlog reads come from SQLite (up to 10,000 events) so events older than the ring remain recoverable after disconnect/restart.
- Duplicate hook payloads carrying `prompt_id` or `tool_use_id` are suppressed through an in-memory + SQLite dedupe table (10-minute TTL). Events without strong identifiers (e.g. `Notification`) are never deduped.
- Session state changes are checked against `SessionState::can_transition_to`; unexpected transitions are logged and still applied to avoid losing hook facts.

## Interaction and prompt flows

See ADR 0001 (hook interaction protocol), ADR 0002 (UIA/transcripts), ADR 0003 (pairing, interaction binding, prompt delivery).

- **Permission:** hook → `POST /hooks/ingest?wait=1` → backend creates `Interaction`, persists it, emits `PermissionRequested`, waits on a `watch` channel until response/expiry → exact allow/deny JSON or 204 fallback. Remote decision is bound to interaction ID + session ID + pending status + unexpired deadline.
- **Prompt:** `POST /sessions/{id}/prompts` → persisted `QUEUED` → async task `SENDING` → `CommandPromptSubmitter` invokes `crc-uia` with prompt on stdin → `SUBMITTED` → `UserPromptSubmit` hook matches text and sets `CONFIRMED`; timeout or adapter uncertainty sets `DELIVERY_UNCERTAIN`. Idempotency via `(session_id, client_request_id)` unique index.

## Persistence and recovery

- SQLite WAL with embedded migration SQL (`crates/backend/migrations/0001_initial.sql`) applied through a `schema_migrations` runner.
- Runtime maps remain the fast path; mutations are written through to SQLite. Failures are logged; security-critical remote mutations (pairing, interaction resolution, prompt create/revoke) return 500 and revert in-memory state where possible.
- On startup, state is rehydrated; pending interactions expire, in-flight prompts become uncertain, active sessions become disconnected, and recovery events/audit entries are written. Sequence numbers continue from `MAX(events.seq)`.

## Trust boundaries and deployment

- Local listener is loopback trust, intended for hooks and local administration. Hook ingest additionally verifies a loopback peer address.
- Remote listener requires a paired device credential; hook ingest and pairing-challenge creation are not exposed there. Keep it bound to a private interface (Tailscale); no port forwarding or Funnel.
- `crc-uia` runs in the interactive user session; backend and helper communicate via args/stdin/stdout with bounded timeout. UIA fails closed on mismatch, drafts, or missing controls.
- Installer/startup registration, Android app, notifications, and production hardening are later steps.
