# Implementation Plan

The project is delivered in reviewable steps. Each step ends with a runnable demo or verification evidence, and work pauses for review before the next step.

## Step 1 — Live event pipeline demo (done)

Deliverables:

- `crc-hook`: fast, non-blocking hook payload relay (stdin JSON → loopback HTTP).
- `crc-backend` demo: in-memory session registry, hook ingestion restricted to loopback, REST read endpoints, SSE event stream, read-only dashboard.
- `scripts/demo.ps1`: one-command synthetic demo with two concurrent real Claude Code print-mode sessions and phone-accessible dashboard over Tailscale.
- Unit + integration tests for hook flow, session state, SSE snapshot, ingest isolation.

Verification:

- Real hook events observed from Claude Code 2.1.332.
- `cargo test --workspace` passes (3 unit + 6 integration tests).
- `cargo clippy --workspace --all-targets -- -D warnings` clean.
- Dashboard reachable on loopback and Tailscale address; remote listener rejects hook ingestion (404).
- Desktop and phone-width screenshots checked (kept outside repository).

Intentionally deferred: persistence, authentication, blocking interactions, prompt injection, Desktop UI automation, Android app, notifications, installer.

## Step 2 — Feasibility gates and public repository foundation (done)

- Phase 0 foundation: Gitleaks config + pinned checksum-verified installer, local-environment privacy scan, Conventional Commit validator, repository-owned Git hooks, tooling self-tests, community docs, threat model, ADRs, GitHub templates/Dependabot/CI/security workflows.
- Feasibility probes:
  - `PermissionRequest` allow/deny protocol and payload schema verified empirically (CLI 2.1.332).
  - Official hooks reference reviewed; Desktop runtime 2.1.347 protocol strings confirmed.
  - Synthetic transcript JSONL schema characterized.
  - Claude Desktop UI Automation RawView exposes Chromium accessibility tree; ControlView too shallow. Session list/composer selector mapping still pending.
- Updated `docs/FEASIBILITY.md`, ADR 0001, ADR 0002, initial `docs/THREAT_MODEL.md`.

Still open feasibility gates (tracked in Step 3): interactive Desktop hook round trips (`PermissionRequest`, `AskUserQuestion`, `ExitPlanMode`), Desktop session ↔ hook `session_id` correlation, composer/session-list UIA selectors, minimized/locked-screen behavior.

## Step 3 — Minimal end-to-end remote interaction slice

- Verify interactive Claude Desktop hook round trips and map session list + composer via UIA RawView.
- Blocking permission hook with pending interaction stored in backend and resolved from the dashboard (approve/reject), validated against session + interaction ID + expiration, with no-auto-approve fallback.
- Remote prompt submission into a verified existing session with delivery state tracking.
- Minimal device pairing/authentication for the remote listener.

Demo/check: approve/reject a harmless tool request from the phone and send a prompt from the phone into a live Desktop session, with verified execution.

## Step 4 — Production backend

- SQLite persistence (SQLx migrations, events, interactions, devices, prompt history), explicit state machine, idempotent event processing, recovery after restart, audit log, configurable config/data/log locations, OpenAPI specification, WebSocket stream with cursors.

## Step 5 — Android application (Flutter)

- Dashboard, session conversation view, permission and question interfaces, prompt composer with drafts/history, settings, pairing flow, secure credential storage, dark/light themes, release APK signing.

## Step 6 — Notifications

- Provider abstraction with self-hosted ntfy, priorities, dedup, quiet hours, reminders, privacy-safe default content, deep links, screen-off delivery validation over Tailscale.

## Step 7 — Windows integration hardening and security hardening

- UI Automation adapter with version-aware selectors, serialized operations, target revalidation, draft protection, fallback input injection policy.
- Threat model, dependency audit/license checks, adversarial tests, permission-flow review.

## Step 8 — Installation, CI/CD and open-source release

- Windows installer/updater/uninstaller, startup registration, doctor/diagnostic export.
- GitHub Actions (CI, security, release, docs), dependency notices, release artifacts + checksums, complete user/contributor documentation, clean-machine and real-environment E2E validation, public publication when repository ownership access is available.
