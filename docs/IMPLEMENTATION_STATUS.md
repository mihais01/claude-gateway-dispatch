# Implementation Status

Current step: **Step 2 — Feasibility gates and public repository foundation: complete, awaiting review.**

## Completed

### Step 1 — Live event pipeline demo

- Rust workspace with `crc-backend` (lib + bin) and `crc-hook`.
- Demo backend: in-memory session registry; hook ingestion on loopback only; read-only REST endpoints; SSE snapshot + live stream; responsive read-only dashboard.
- Hook relay: minimal dependencies, 400 ms timeout, always exits 0, never writes to stdout.
- `scripts/demo.ps1`: builds, starts backend (loopback + Tailscale bind), creates synthetic project outside the repository, runs two concurrent real Claude Code sessions, prints dashboard URLs.
- Tests: 3 unit + 6 integration tests passing; Clippy clean with `-D warnings`; `cargo fmt --check` clean.

### Step 2 — Feasibility gates and public repository foundation

- Repository security foundation:
  - `.gitleaks.toml`: default Gitleaks rules extended with repository rules for private/Tailscale IPv4, Windows user profile paths, Unix home paths, personal emails, and Tailscale MagicDNS hostnames.
  - `scripts/install-gitleaks.ps1`: pinned Gitleaks 8.30.1 download with SHA-256 verification and isolated extraction.
  - `scripts/security-check.ps1`: Gitleaks staged/working-tree/history scans plus a runtime local-environment privacy scan (profile path, username, computer name, personal Git emails, local/Tailscale IPs and hostname) that never stores or prints matched values; commit identity policy check.
  - `scripts/check-commit-msg.ps1`: Conventional Commits validator.
  - `scripts/install-git-hooks.ps1` + `.githooks/{pre-commit,commit-msg,pre-push}`: repo-owned hooks enabled via `core.hooksPath`.
  - `scripts/test-tooling.ps1`: 9 commit-message cases + 6 seeded-secret detection cases (synthetic secrets assembled at runtime), all passing.
  - `.gitattributes`, `.editorconfig`, `.env.example`.
- Community and repository docs: `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `CHANGELOG.md`, `docs/THREAT_MODEL.md` (initial), ADRs 0001 (hook interaction protocol) and 0002 (UI Automation + transcripts).
- GitHub configuration: `ci.yml` (Rust fmt/clippy/test, Conventional Commit validation, tooling/security checks), `security.yml` (history secret scan + `cargo audit`), Dependabot config, issue templates, PR template. Third-party Actions pinned to commit SHA.
- Feasibility probes:
  - `PermissionRequest` allow/deny behavior and input schema verified empirically in Claude Code CLI 2.1.332.
  - Official hooks reference reviewed; Desktop runtime 2.1.347 contains the interaction protocol strings.
  - Synthetic transcript JSONL schema characterized (user/assistant/tool rows vs non-conversation row types).
  - Claude Desktop UI Automation probed: RawView exposes Chromium accessibility tree with semantic roles/names; ControlView too shallow. Settings view observed; composer/session list selectors not yet mapped.
  - Updated `docs/FEASIBILITY.md` with statuses and evidence.
- LICENSE copyright holder changed to project contributors; repository privacy scan passes working tree and history.

## Verified commands (Step 2)

- `cargo fmt --all --check` — pass.
- `cargo clippy --workspace --all-targets -- -D warnings` — pass.
- `cargo test --workspace` — 9 tests pass.
- `pwsh -File scripts/test-tooling.ps1` — 15 checks pass.
- `pwsh -File scripts/security-check.ps1 -All -History` — pass after fix.
- Seeded synthetic secret scan — detects default + custom rules (see tooling self-tests).

## Known limitations

- Step 1 demo backend state is in memory only; no authentication or pairing; remote listener read-only and intended for loopback/Tailscale only.
- Dashboard is an interim web view; the Flutter Android app is a later step.
- `PermissionRequest` was verified in print-mode CLI, not yet inside an interactive Claude Desktop UI session.
- `AskUserQuestion` and `ExitPlanMode` response protocols are documented + runtime-string verified, not yet empirically exercised.
- UI Automation selector mapping for session list and prompt composer is not done; minimized/background/locked-screen behavior untested.
- Transcript reader, remote prompt submission, remote permission/question resolution, persistence, notifications, installer, and mobile app are not implemented.
- CI workflows are written but have not run on GitHub yet (repository not pushed/published); Actions SHAs and Gitleaks install script were validated locally.
- `cargo audit` job is not yet verified in CI; local `cargo audit` should be run in Step 3/7 (cargo-audit is installed locally).

## Next step priorities (Step 3)

1. Map Claude Desktop session list and prompt composer via UIA RawView in an interactive main view; determine hook `session_id` ↔ Desktop session correlation.
2. Verify interactive Desktop `PermissionRequest`, `AskUserQuestion`, and `ExitPlanMode` hook round trips.
3. Implement minimal end-to-end slice: blocking permission hook + backend pending interaction + dashboard approve/reject with session/request binding and expiry; remote prompt submission with delivery confirmation; minimal pairing/auth.
4. Add tests for interaction expiry, duplicate/cross-session rejection, and no-auto-approve fallback.
