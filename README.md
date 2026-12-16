# Claude Remote Control

Monitor and control Claude Code sessions running in the official Claude Desktop app on Windows from an Android phone, over a private network.

> **Status: Step 1 demo.** The repository currently contains a working read-only event pipeline (Claude Code hooks → Rust backend → live web dashboard). Remote prompt submission, remote permission/question resolution, persistence, authentication, the Android app, installer, and notifications are planned in later steps. See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).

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
- There is **no authentication yet**; do not port-forward or expose the port beyond loopback/Tailscale. Authentication and device pairing arrive in a later step.

## Repository layout

```text
crates/backend/         Rust backend (demo: in-memory state + SSE dashboard)
crates/claude-hooks/    crc-hook: fast hook payload relay
scripts/demo.ps1        One-command Step 1 demo
docs/                   Feasibility notes, implementation plan, status
```

## Development

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

## Roadmap

See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for the step-by-step plan and [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md) for current state.

## License

MIT. See [LICENSE](LICENSE).
