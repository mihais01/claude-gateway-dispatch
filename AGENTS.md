# AGENTS.md

Repository-level instructions for AI coding agents and contributors working on Claude Remote Control.

## Project

Independent open-source remote control for Claude Code sessions in Claude Desktop on Windows, with an Android companion. This repository is public; everything committed is permanently visible.

## Structure

- `crates/backend/` — Rust backend (Axum, Tokio; SQLite/SQLx in later steps). Library in `src/lib.rs`, binary in `src/main.rs`, dashboard asset in `src/dashboard.html`.
- `crates/claude-hooks/` — `crc-hook` binary: reads Claude Code hook JSON from stdin and forwards it to the local backend.
- `scripts/` — PowerShell 7 development/demo/security scripts.
- `.githooks/` — repository-owned hooks enabled by `scripts/install-git-hooks.ps1` (`core.hooksPath`).
- `docs/` — feasibility, plan, status, threat model, decisions. Keep synchronized with implementation.
- `tests/fixtures/`, `tests/integration/`, `tests/e2e/` — synthetic fixtures and tests (added in later steps).

## Commands

```powershell
pwsh -File scripts/install-git-hooks.ps1   # one-time: hooks + pinned gitleaks
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
pwsh -File scripts/demo.ps1
```

## Rules

- Never commit secrets, tokens, private keys, personal paths, private IP addresses, Tailscale hostnames, real workstation names, personal email addresses, real Claude transcripts, prompts, or logs. Use synthetic values and placeholders.
- Do not modify the user's global Claude Desktop configuration or inference gateway for tests. Demo/test hooks belong in project-scoped settings under a temp/synthetic directory.
- Hook ingestion must stay local-only (loopback / authenticated local IPC). Never expose it on the network-facing listener.
- Non-blocking hooks must never block Claude Code on backend availability. Interactive hooks must never auto-approve as a failure fallback.
- Keep changes surgical; do not add speculative abstractions or dependencies. Document significant deviations from the preferred stack.
- Use Conventional Commits (`type(scope): summary`). Do not add AI attribution trailers.
- Every behavior change needs a test or recorded verification evidence. Do not document unimplemented functionality as operational.
