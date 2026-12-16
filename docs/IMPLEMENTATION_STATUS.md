# Implementation Status

Current step: **Step 3 — Minimal end-to-end remote interaction slice: complete, awaiting review.**

## Completed

### Step 1 — Live event pipeline demo

- Rust workspace with `crc-backend` (lib + bin) and `crc-hook`; in-memory session registry; loopback-only hook ingestion; read-only REST/SSE dashboard; synthetic demo runner; initial tests.

### Step 2 — Feasibility gates and public repository foundation

- Gitleaks config + pinned checksum-verified installer; local-environment privacy scan; Conventional Commits validator; repository-owned Git hooks; tooling self-tests; threat model; ADRs 0001/0002; CONTRIBUTING, CODE_OF_CONDUCT, SECURITY, CHANGELOG; GitHub templates, Dependabot, CI/security workflows.
- Feasibility probes: `PermissionRequest` allow/deny, transcript schema, UIA RawView accessibility tree, hook protocol research.

### Step 3 — Minimal end-to-end remote interaction slice

- Backend refactored into modules (`model`, `state`, `hooks`, `interactions`, `auth`, `prompts`, `automation`, `api`).
- **Pairing/auth:** local-only `POST /api/v1/pairing/challenges` (single-use 8-char code, expiry, caps); remote `POST /api/v1/pair/complete` with device name validation, token (SHA-256 hash stored), HttpOnly SameSite=Strict cookie + bearer token; protected remote routes via auth middleware; device listing/revocation (self or local admin) with SSE stream termination on revocation; auth status endpoint.
- **Permission interactions:** blocking `PermissionRequest` hook relay with expiry/fallback; backend interaction state with per-interaction wait channels, expiry ticker, lazy expiry, binding to session + interaction ID; approve/reject API and events; exact hook decisions (allow without updatedPermissions; deny with message/default message); dashboard approval cards with countdown, explanation box, in-flight disabling.
- **Prompt submission:** `POST/GET` prompt APIs with delivery states, validation, `client_request_id` idempotency, asynchronous `CommandPromptSubmitter` invoking `crc-uia`, hook-based confirmation, confirmation timeout -> `DELIVERY_UNCERTAIN`; `crc-uia` Rust Windows UI Automation helper (`submit-prompt`, `inspect`) with active session title/project verification, draft protection, `ValuePattern` set/readback, unambiguous Send `InvokePattern`, composer-clear verification.
- **Dashboard:** pairing screen for remote devices; local pairing code generation + device revocation; pending permissions panel; session cards with composer, localStorage drafts, prompt status list; events feed; auth-aware SSE reconnect/401 handling.
- `scripts/demo.ps1` updated to Step 3: starts backend, prints pairing code, creates synthetic project hooks, runs a real Claude permission session; interactive approve/reject from dashboard/phone or `-AutoDecision approve|reject` through authenticated remote API.
- Tests: existing 3 unit + 6 hook_flow tests; 12 Step 3 backend tests; 1 automation adapter test; 3 hook unit + 7 hook relay integration tests. Total 32 Rust tests.
- Live verification:
  - Real Claude Code CLI 2.1.332 session blocked on `PermissionRequest`; paired remote API approved (file created, command ran) and rejected with explanation (file absent, message delivered).
  - `crc-uia` against live Claude Desktop 19.28495.1.0 (bundled Code 2.1.347): inspect works; prompt submission returned `submitted`, assistant response verified in transcript; wrong title/project refused; non-empty local draft refused and preserved.
  - Backend prompt API invoked `crc-uia`: status `SENDING -> SUBMITTED`, expected assistant response in Desktop transcript; duplicate `client_request_id` deduplicated.
- Docs updated: README, FEASIBILITY, THREAT_MODEL, ADR 0003, implementation plan/status, CHANGELOG, SECURITY, .env.example.

## Verified commands

- `cargo fmt --all --check` — pass.
- `cargo clippy --workspace --all-targets -- -D warnings` — pass.
- `cargo test --workspace` — 32 tests pass.
- `pwsh -File scripts/test-tooling.ps1` — 15 checks pass.
- `pwsh -File scripts/security-check.ps1 -All -History` — pass.
- `pwsh -File scripts/demo.ps1 -AutoDecision approve` / `reject` — pass.

## Known limitations

- All state is in memory (devices, pairing challenges, sessions, interactions, prompts). Backend restart loses pairings/pending state; hooks fall back to local prompts.
- No pairing-attempt rate limiting yet; cookie is not `Secure` because the demo uses HTTP over Tailscale.
- Prompt submission works only for the active/foreground Claude Desktop Code session and matches title + project folder (no reliable session-ID ↔ UI mapping yet; non-active session selection not implemented; minimized/locked behavior untested).
- Combined live test of Desktop session with project hooks confirming a `crc-uia`-submitted prompt was not run; the pieces were verified separately (CLI hooks + remote permission loop; Desktop UIA + backend `CommandPromptSubmitter`; hook confirmation via automated tests).
- `AskUserQuestion` and `ExitPlanMode` response protocols remain documented/runtime-string verified, not empirically exercised in an interactive Desktop session.
- Web dashboard is interim; Flutter Android app with secure credential storage is Step 5.
- Transcript reader, SQLite persistence, OpenAPI, WebSocket cursor stream, notifications, installer, doctor, release artifacts are pending later steps.
- Two test sessions ("CRC desktop demo" and an earlier UIA probe session) were created in the local Claude Desktop sidebar during live verification and left for user removal.

## Next step priorities (Step 4)

1. SQLite persistence (SQLx migrations) for devices, pairing challenges, sessions, events, interactions, prompts, audit log; recovery after restart.
2. Explicit persisted state machine/idempotent event processing and bounded queues.
3. OpenAPI specification and WebSocket stream with resume cursors; API contract tests.
4. Pairing rate limiting; configuration file + OS-convention data/config/log directories.
