# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Step 4 production backend foundations: SQLite persistence via SQLx with embedded migrations and crash recovery; config file (TOML) + environment + OS directory resolution; tracing logs; graceful shutdown; audit log and `/api/v1/audit`; pairing rate limiting per IP/global; persisted hook dedupe; explicit session state transition graph; OpenAPI 3.0 spec (`docs/openapi.yaml`) and contract tests; resumable SSE backlog from SQLite; WebSocket `/api/v1/ws` with snapshot/event/ping/revoked frames and resume cursors; API, configuration, and architecture docs; config templates; health database status; Step 4 tests and demo isolation.
- Step 3 vertical slice: device pairing and authentication (loopback-only single-use challenges, bearer + HttpOnly cookie, hashed device tokens, revocation closing SSE), blocking remote `PermissionRequest` approval/rejection with expiry/session binding and no-auto-approve fallback, prompt submission pipeline with delivery states, idempotency and hook confirmation, `crc-uia` Windows UI Automation helper (active-session verification, draft protection, Send invocation), updated dashboard with pairing/permission/composer UI, Step 3 demo script, and ADR 0003.
- Step 1 demo: `crc-hook` relay, in-memory `crc-backend` with SSE live dashboard, loopback-only hook ingest, synthetic demo runner, unit and integration tests.
- Step 2 feasibility findings: verified `PermissionRequest` allow/deny protocol, transcript JSONL schema, Claude Desktop UI Automation accessibility tree observations, and official hook/interaction protocol research.
- Repository security foundation: Gitleaks configuration and pinned installer, local-environment privacy scan, Conventional Commits validator, repository-owned Git hooks, tooling self-tests, community docs, GitHub issue/PR templates, Dependabot configuration, and CI/security workflows.
- Architecture decision records for hook interaction protocol and Windows UI Automation access.
- Initial threat model.

### Changed

- Upgraded backend persistence dependencies to SQLx 0.9.1 with patched libsqlite3-sys 0.39.1, replaced unmaintained YAML dev dependency, and switched migration execution to an embedded `schema_migrations` runner to keep `cargo audit` clean.
- LICENSE copyright holder changed to "Claude Remote Control contributors" to avoid publishing a personal user name.
- README expanded with development setup, security boundary, and roadmap links.

## [0.0.1] - 2026-12-16

- Initial repository setup and Step 1 demo (see Unreleased entries for details).
