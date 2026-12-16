# Claude Remote Control

Monitor and control Claude Code sessions running in the official Claude Desktop app on Windows from an Android phone, over a private network.

> **Status: Step 2 complete (feasibility gates + repository security foundation).** The repository currently contains the Step 1 read-only event pipeline demo (Claude Code hooks → Rust backend → live web dashboard) plus verified protocol findings, secret/privacy scanning, Git hooks, and CI workflows. Remote prompt submission, remote permission/question resolution, persistence, authentication, the Android app, installer, and notifications are planned in later steps. See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) and [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).

This is an independent open-source project. It is not affiliated with, endorsed by, or supported by Anthropic.

## Step 1 demo

The demo proves the event pipeline with real Claude Code hooks:

```text
Claude Code session (synthetic demo project)
  → crc-hook        (reads hook payload from stdin, posts to loopback)
  → crc-backend     (tracks session state in memory, streams events over SSE)
  → web dashboard   (live sessions + event feed; works on phone over Tailscale)
```

No repository files or global Claude settings are modified. The demo creates its synthetic project under `%TEMP%\crc-demo\project` with project-scoped hooks.

### Run it (Windows, PowerShell 7)

```powershell
pwsh -File scripts/demo.ps1
```

The script builds the workspace if needed, starts `crc-backend`, sets up the synthetic project, runs two small Claude Code print-mode sessions through your existing Claude environment, and leaves the backend running.

Open the dashboard:

- On the PC: `http://127.0.0.1:8787/`
- On the phone (with Tailscale connected): `http://<workstation-tailscale-ip>:8787/`

The script prints both URLs. Stop the backend with the command it prints, or:

```powershell
Stop-Process -Id (Get-Content "$env:TEMP\crc-demo\backend.pid")
```

Use `-LoopbackOnly` to skip binding the Tailscale interface, or `-SkipClaude` to only start the backend and prepare the demo project.

### Demo security boundary

- Hook ingestion (`POST /api/v1/hooks/ingest`) exists only on the loopback listener and is also checked for a loopback peer address.
- The Tailscale-facing listener exposes read-only endpoints only (dashboard, health, sessions, SSE events).
- There is **no authentication yet**; do not port-forward or expose the port beyond loopback/Tailscale. Authentication and device pairing arrive in a later step. See [SECURITY.md](SECURITY.md).

## Verified protocol findings

- Claude Code hooks (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PermissionRequest`, `Stop`, `SessionEnd`, and more) work in a synthetic project with no global Claude configuration changes.
- `PermissionRequest` allow and deny responses were verified against Claude Code 2.1.332: allow runs the tool; deny with a message blocks it and informs the model.
- Question answering (`AskUserQuestion` via `PreToolUse` `updatedInput.answers`) and plan approval (`ExitPlanMode`) are documented in the official hooks reference and supported by protocol strings in the bundled Desktop runtime; interactive Desktop validation is pending.
- Claude Desktop exposes a Chromium accessibility tree through UI Automation `RawView` (semantic names/roles), while `ControlView` is too shallow.
- Details, versions, and unknowns: [docs/FEASIBILITY.md](docs/FEASIBILITY.md) and [docs/decisions/](docs/decisions/).

## Repository layout

```text
crates/backend/         Rust backend (demo: in-memory state + SSE dashboard)
crates/claude-hooks/    crc-hook: fast hook payload relay
scripts/                Demo, security/privacy checks, hooks installer, Gitleaks installer
.githooks/              Repository-owned pre-commit, commit-msg, pre-push hooks
docs/                   Feasibility, plan, status, threat model, decisions
.github/                CI/security workflows, issue and PR templates, Dependabot
```

## Development

```powershell
pwsh -File scripts/install-git-hooks.ps1
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines, hooks behavior, and synthetic fixture rules.

## Roadmap

See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for the step-by-step plan and [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md) for current state.

## License

MIT. See [LICENSE](LICENSE).
