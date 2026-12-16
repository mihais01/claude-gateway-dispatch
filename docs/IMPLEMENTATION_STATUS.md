# Implementation Status

Current step: **Step 1 — Live event pipeline demo: complete, awaiting review.**

## Completed

- Rust workspace with `crc-backend` (lib + bin) and `crc-hook`.
- Demo backend: in-memory session registry; hook ingestion on loopback only; read-only REST endpoints; SSE snapshot + live stream; responsive read-only dashboard.
- Hook relay: zero heavy dependencies, 400 ms timeout, always exits 0, never writes to stdout.
- `scripts/demo.ps1`: builds, starts backend (loopback + Tailscale bind), creates synthetic project outside the repository, runs two concurrent real Claude Code sessions, prints dashboard URLs.
- Tests: 3 unit tests + 6 integration tests passing; Clippy clean with `-D warnings`; `cargo fmt --check` clean.
- Initial feasibility findings recorded in `docs/FEASIBILITY.md`.

## Known demo limitations

- State is in memory only; backend restart clears sessions and events.
- No authentication or pairing; remote listener is read-only and intended for loopback/Tailscale only.
- Dashboard is an interim web view; the Flutter Android app is a later step.
- Hook payloads for `PermissionRequest`, `Notification`, failures, and subagents were registered but not exercised in the probe.
- Demo Claude sessions run through `claude -p`; independent real Claude Desktop UI session coverage is a Step 2 feasibility gate.
- Transcript access, prompt submission, and UI Automation are not implemented yet.

## Next step priorities (Step 2)

1. Set up secret scanning and repository-owned git hooks; add AGENTS.md and contribution/security docs.
2. Probe real Claude Desktop session hooks, interactive permission/question protocols, and transcript format.
3. Investigate Windows UI Automation for Desktop session discovery and prompt submission; test minimized/locked cases.
4. Update `docs/FEASIBILITY.md` and record decisions in `docs/decisions/`.
