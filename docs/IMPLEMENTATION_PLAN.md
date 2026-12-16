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

## Step 2 — Feasibility gates and public repository foundation

- Complete Phase 0: secret scanning (Gitleaks config + local git hooks installer), AGENTS.md, contributing/security docs, repo privacy checks, CI skeleton.
- Probe the critical unknowns listed in `docs/FEASIBILITY.md`:
  - real Claude Desktop session hook coverage (including interactive events);
  - `PermissionRequest` blocking response protocol;
  - question / plan-approval hook support;
  - transcript format and incremental reading;
  - Windows UI Automation tree for Claude Desktop session selection and prompt submission;
  - locked-screen and minimized-window behavior.
- Update `docs/FEASIBILITY.md` with evidence and record architectural decisions.

Demo/check: live events from an independent real Claude Desktop session appear on the dashboard; feasibility matrix updated with VERIFIED / UNSUPPORTED / REQUIRES_ALTERNATIVE statuses.

## Step 3 — Minimal end-to-end remote interaction slice

- Blocking permission hook with pending interaction stored in backend and resolved from the dashboard (approve/reject), validated against session + interaction ID + expiration.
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
