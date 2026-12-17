# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Step 6 physical-device verification: OnePlus Open (Android 17) over Tailscale with temporary authenticated ntfy 2.38.4 + official ntfy Android client 1.25.2 confirmed live pairing/session, settings sync, background and screen-off notification delivery to shade/lock screen, notification click-through deep links to pending permissions, blocking-hook approve JSON, reject with explanation, and unpair.
- Step 6 notifications: provider abstraction with self-hosted ntfy (Bearer/Basic auth, HTTP POST JSON with priority/tags/click/actions, transport errors stripped of URL/topic) and no-op provider; notification engine for permission requests/reminders, interaction expiry, completed turns/tasks, session failures/disconnects; deduped persisted outbox (`notification_outbox`, `app_settings`, `session_notification_prefs` migration) with retries and restart resumption; privacy-safe default content; quiet hours with urgent bypass; per-session mute/reminder preferences; `claude-remote-control://session/<id>?interaction=<id>` deep links; notification APIs (`GET /notifications`, `GET/PUT /notifications/settings`, `POST /notifications/test`, `PUT /sessions/{id}/notifications`) and OpenAPI schemas; configuration/env for ntfy and notification defaults; Android notification settings sync, provider status/test send, session notification sheet, and deep-link navigation; `docs/NOTIFICATIONS.md` and ADR 0005.
- Step 5 Flutter Android application (`mobile/`): secure-storage pairing with single-use codes, multi-workstation profiles, WebSocket cursor resume/reconnect/heartbeat, dashboard with filters/stats/pending approvals, permission detail with rejection explanation/high-risk confirmation/expiry/busy guard, question form (single/multi/custom), session view with Markdown + syntax-highlighted code blocks, prompt delivery states with failed retry and uncertain resend confirmation, per-session drafts, activity events, settings (diagnostics, device revocation, appearance, local notification privacy/quiet-hours preferences), offline banner; 32 Flutter tests; Android signing/build scripts, release APK build, and Flutter CI job.
- Step 4 production backend foundations: SQLite persistence via SQLx with embedded migrations and crash recovery; config file (TOML) + environment + OS directory resolution; tracing logs; graceful shutdown; audit log and `/api/v1/audit`; pairing rate limiting per IP/global; persisted hook dedupe; explicit session state transition graph; OpenAPI 3.0 spec (`docs/openapi.yaml`) and contract tests; resumable SSE backlog from SQLite; WebSocket `/api/v1/ws` with snapshot/event/ping/revoked frames and resume cursors; API, configuration, and architecture docs; config templates; health database status; Step 4 tests and demo isolation.
- Step 3 vertical slice: device pairing and authentication (loopback-only single-use challenges, bearer + HttpOnly cookie, hashed device tokens, revocation closing SSE), blocking remote `PermissionRequest` approval/rejection with expiry/session binding and no-auto-approve fallback, prompt submission pipeline with delivery states, idempotency and hook confirmation, `crc-uia` Windows UI Automation helper (active-session verification, draft protection, Send invocation), updated dashboard with pairing/permission/composer UI, Step 3 demo script, and ADR 0003.
- Step 1 demo: `crc-hook` relay, in-memory `crc-backend` with SSE live dashboard, loopback-only hook ingest, synthetic demo runner, unit and integration tests.
- Step 2 feasibility findings: verified `PermissionRequest` allow/deny protocol, transcript JSONL schema, Claude Desktop UI Automation accessibility tree observations, and official hook/interaction protocol research.
- Repository security foundation: Gitleaks configuration and pinned installer, local-environment privacy scan, Conventional Commits validator, repository-owned Git hooks, tooling self-tests, community docs, GitHub issue/PR templates, Dependabot configuration, and CI/security workflows.
- Architecture decision records for hook interaction protocol and Windows UI Automation access.
- Initial threat model.

### Changed

- ntfy provider publishes JSON to the server root with `topic` in the body (ntfy's JSON publish format) instead of posting JSON to `/{topic}`, which ntfy stored as plain text and lost title/priority/tags/click/actions. OpenAPI/architecture/notification docs and provider contract test updated.
- Upgraded backend persistence dependencies to SQLx 0.9.1 with patched libsqlite3-sys 0.39.1, replaced unmaintained YAML dev dependency, and switched migration execution to an embedded `schema_migrations` runner to keep `cargo audit` clean.
- LICENSE copyright holder changed to "Claude Remote Control contributors" to avoid publishing a personal user name.
- README expanded with development setup, security boundary, and roadmap links.

## [0.0.1] - 2026-12-16

- Initial repository setup and Step 1 demo (see Unreleased entries for details).
