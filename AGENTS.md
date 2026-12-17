# AGENTS.md

Repository-level instructions for AI coding agents and contributors working on Claude Remote Control.

## Project

Independent open-source remote control for Claude Code sessions in Claude Desktop on Windows, with an Android companion. This repository is public; everything committed is permanently visible.

## Structure

- `crates/backend/` — Rust backend (Axum, Tokio, SQLx SQLite). Modules: `model`, `state`, `store`, `titles`, `conversation`, `attachments`, `config`, `hooks`, `interactions`, `auth`, `prompts`, `automation`, `notifications`, `api`; migrations in `migrations/`, dashboard asset in `src/dashboard.html`. Local router has hook ingest/pairing/device admin; remote router requires device auth. OpenAPI contract in `docs/openapi.yaml` is enforced by `tests/openapi_contract.rs`.
- `crates/claude-hooks/` — `crc-hook` binary: forwards hook JSON to local backend; blocks on `PermissionRequest` and exact `PreToolUse` `AskUserQuestion`/`ExitPlanMode` waits and prints strictly validated hook JSON, otherwise exits silently for local fallback.
- `crates/windows-automation/` — `crc-uia` binary: transcript-metadata session mapping, `self-check`/`inspect`/`resolve-session`/`select-session`/`submit-prompt` (unique process/window/main-document scoping, version/selector checks, locked/minimized refusal, named-mutex serialization, draft protection, Send invocation).
- `assets/branding/` — official app icon master (SVG/PNG) and web favicon/PWA/manifest assets embedded by the backend and exported to Android launcher resources.
- `mobile/` — Flutter Android app (`lib/models`, `services`, `controllers`, `screens`, `widgets`, `utils`; `test/` with fakes/widget tests). Tokens in `flutter_secure_storage`; preferences/drafts in `shared_preferences`. Android signing material lives outside Git (`mobile/android/key.properties` ignored).
- `scripts/` — PowerShell 7 development/demo/security scripts.
- `.githooks/` — repository-owned hooks enabled by `scripts/install-git-hooks.ps1` (`core.hooksPath`).
- `config/` — default and example TOML templates (never real secrets/addresses).
- `deny.toml` — cargo-deny 0.22.3 dependency license/advisory/ban/source policy; see `docs/DEPENDENCIES.md`.
- `docs/` — feasibility, plan, status, threat model, decisions, API/OpenAPI, architecture, configuration, notifications, dependencies. Keep synchronized with implementation.
- `tests/fixtures/`, `tests/integration/`, `tests/e2e/` — synthetic fixtures and tests (added in later steps).

## Commands

```powershell
pwsh -File scripts/install-git-hooks.ps1   # one-time: hooks + pinned gitleaks
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo deny check advisories bans licenses sources
cargo audit
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
pwsh -File scripts/demo.ps1                # permission demo; -AutoDecision approve|reject for smoke
cd mobile && flutter analyze && flutter test && cd ..
pwsh -File scripts/build-android.ps1       # release APK; requires local signing setup
```

Configuration precedence: defaults < TOML file (`--config`, `CRC_CONFIG_PATH`, OS config dir) < env overrides. See `docs/CONFIGURATION.md`. Tests use in-memory `new_state*` helpers; persistent behavior uses `open_persistent_state` with a temp SQLite file (see `tests/step4.rs`).

## Rules

- Never commit secrets, tokens, private keys, personal paths, private IP addresses, Tailscale hostnames, real workstation names, personal email addresses, real Claude transcripts, prompts, or logs. Use synthetic values and placeholders.
- Do not modify the user's global Claude Desktop configuration or inference gateway for tests. Demo/test hooks belong in project-scoped settings under a temp/synthetic directory.
- Hook ingestion must stay local-only (loopback / authenticated local IPC). Never expose it on the network-facing listener.
- Non-blocking hooks must never block Claude Code on backend availability. Interactive hooks must never auto-approve as a failure fallback.
- Keep changes surgical; do not add speculative abstractions or dependencies. Document significant deviations from the preferred stack.
- Use Conventional Commits (`type(scope): summary`). Do not add AI attribution trailers.
- Every behavior change needs a test or recorded verification evidence. Do not document unimplemented functionality as operational.
