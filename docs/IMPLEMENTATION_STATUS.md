# Implementation Status

Current step: **Step 4 — Production backend foundations: complete, awaiting review.**

## Completed

### Step 1 — Live event pipeline demo

- Rust workspace with `crc-backend` and `crc-hook`; in-memory event pipeline, loopback-only hook ingestion, SSE dashboard, synthetic demo runner, initial tests.

### Step 2 — Feasibility gates and public repository foundation

- Gitleaks config + pinned checksum-verified installer; local-environment privacy scan; Conventional Commits validator; repository-owned Git hooks; tooling self-tests; threat model; ADRs 0001/0002; community docs; GitHub templates, Dependabot, CI/security workflows.
- Feasibility probes: `PermissionRequest` allow/deny, transcript schema, UIA RawView accessibility tree, hook protocol research.

### Step 3 — Minimal end-to-end remote interaction slice

- Pairing/auth (single-use loopback challenges, hashed bearer token + HttpOnly cookie, revocation closing SSE), blocking permission interactions with expiry/session/request binding and no-auto-approve fallback, prompt pipeline with delivery states/idempotency/hook confirmation, `crc-uia` Windows UI Automation helper, dashboard pairing/permission/composer UI, Step 3 demo.
- Live verified: real Claude CLI permission approve/reject via paired remote API; `crc-uia` prompt submission into live Claude Desktop session with transcript verification and draft/wrong-target refusals.

### Step 4 — Production backend foundations

- **Persistence:** `crates/backend/src/store.rs` SQLite via SQLx 0.9 / libsqlite3-sys 0.39, embedded migration `migrations/0001_initial.sql` (devices, pairing_challenges, sessions, events, interactions, prompts, audit_log, hook_dedupe) with a `schema_migrations` runner, WAL + `synchronous=NORMAL` + busy timeout. Write-through from runtime state; startup rehydration and crash recovery:
  - pending interactions → `EXPIRED` (+ event/audit);
  - non-terminal prompts → `DELIVERY_UNCERTAIN` (never auto-resent);
  - active sessions → `DISCONNECTED` until new hook activity;
  - sequence continues from `MAX(events.seq)`.
- **Configuration/ops:** `config.rs` precedence defaults < TOML file (`--config`, `CRC_CONFIG_PATH`, OS config dir) < env overrides with unknown-key rejection; OS-convention config/data/log directories; `config/default.toml` and `config/example.toml`; tracing stdout + daily rolling log file; graceful shutdown with pool close; 2 s interaction expiry ticker; 6 h retention cleanup (`event_retention_days`); health endpoint reports database status/uptime.
- **Security/audit:** pairing rate limiting per IP and global with 429 + `Retry-After`; audit log persisted + `GET /api/v1/audit` covering pairing/device/interaction/prompt/recovery actions; hook idempotency dedupe (strong identifiers only) persisted in SQLite; explicit `SessionState::can_transition_to` graph used in hooks/recovery; persistence-failure handling for critical responses (revert in-memory interaction on save failure).
- **Streaming:** durable resume backlog from SQLite for SSE and new WebSocket `/api/v1/ws` (snapshot/event/ping/pong/revoked frames, resume via `?since`/`Last-Event-ID`, revocation closes socket).
- **Contract/docs:** `docs/openapi.yaml` (OpenAPI 3.0.3) + `crates/backend/tests/openapi_contract.rs`; `docs/API.md`, `docs/CONFIGURATION.md`, `docs/ARCHITECTURE.md`; README/AGENTS/status/plan/threat model/security/changelog/env updates.
- **Demo:** `scripts/demo.ps1` isolates `CRC_DATA_DIR`/`CRC_LOG_DIR` under `%TEMP%\crc-demo`; persistent backend smoke run approved a real permission session successfully.
- **Tests added:** `crates/backend/tests/step4.rs` (persistence/recovery across restart incl. device token, pairing code, dedupe, audit; dedupe/state graph; rate limit per-IP and global; WebSocket auth/snapshot/events/resume/ping/revocation; 505-event durable backlog over WebSocket and SSE), `openapi_contract.rs` (3 tests), config unit tests, shipped config template parse test.

## Verified commands

- `cargo fmt --all --check` — pass.
- `cargo clippy --workspace --all-targets -- -D warnings` — pass.
- `cargo test --workspace` — 44 tests pass (7 lib unit/config, 1 automation, 6 hook_flow, 3 openapi_contract, 12 step3, 5 step4, 3 crc-hook unit, 7 hook relay).
- `pwsh -File scripts/test-tooling.ps1` — 15 checks pass.
- `pwsh -File scripts/security-check.ps1 -All -History` — pass (re-run after commit).
- `cargo audit` — pass (0 vulnerabilities/warnings; SQLx 0.9.1, libsqlite3-sys 0.39.1, yaml-rust2 for contract tests).
- `pwsh -File scripts/demo.ps1 -AutoDecision approve` — pass with SQLite data/log dirs, health `database: ok`.

## Known limitations

- Hook ingestion still uses loopback HTTP with a loopback peer check; authenticated local IPC (restricted Windows named pipe) is planned before production hardening.
- SQLite is not encrypted at rest; protection relies on OS account/profile file permissions. Device token hashes and prompt text are stored in the database.
- Pairing rate-limit counters and hook dedupe in-memory cache are per-process; dedupe keys are persisted, but rate-limit failure counters reset on restart.
- Prompt submission only targets the active/foreground Claude Desktop Code session with title + project match (no session-ID ↔ UI mapping or non-active selection); minimized/locked behavior untested.
- `AskUserQuestion` / `ExitPlanMode` response protocols remain documented/runtime-string verified, not empirically exercised in an interactive Desktop session.
- Web dashboard remains interim; Flutter Android app with secure credential storage is Step 5.
- Notifications, installer/startup, doctor/diagnostic export, release automation, OpenAPI-generated mobile models are later steps.
- Test sessions created during Step 3 live verification (`CRC desktop demo` and an earlier UIA probe session) remain in the local Claude Desktop sidebar for user removal.

## Next step priorities (Step 5)

1. Flutter Android application: dashboard, session view, permission/question interfaces, prompt composer, settings, pairing flow, secure credential storage, dark/light themes.
2. Client connectivity to REST + WebSocket/SSE cursors with reconnect/resume; notification deep-link groundwork.
3. Release APK build/signing configuration outside Git; widget/unit tests with mocked API.
