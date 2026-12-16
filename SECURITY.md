# Security Policy

Claude Remote Control is a privileged remote-control system for Claude Code sessions running in Claude Desktop. It can indirectly trigger code execution on a workstation, so security reports are taken seriously.

## Supported versions

The project is in pre-release development. Security fixes are applied to the latest `main` branch and to the most recent tagged release once releases begin. Older pre-release snapshots are not supported.

## Reporting a vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Use GitHub's private vulnerability reporting on the repository (Security tab → Report a vulnerability) once enabled. If private reporting is unavailable, contact the maintainer privately through the repository's maintainer profile and request a secure channel before sending details.

Please include:

- Affected version/commit and component (backend, hooks, mobile, installer, scripts).
- Environment (Windows version, Claude Desktop version, network setup) without real credentials, tokens, or private hostnames.
- Reproduction steps or a proof of concept using synthetic data.
- Impact assessment and any suggested mitigation.

Do not include live API keys, tokens, private keys, personal email addresses, private IP addresses, or real conversation transcripts. Rotate any credential that may have been exposed before reporting.

## What to expect

- Acknowledgment within a reasonable best-effort timeframe for a volunteer project.
- Triage, validation, and coordination on a fix and disclosure timeline.
- Credit in the advisory if desired.

## Known security limitations (current pre-release state)

- The Step 1 demo backend has **no authentication** on its read-only dashboard/API. It is intended only for loopback and a private Tailscale network, and must not be exposed to the public internet or via port forwarding/Tailscale Funnel. Device pairing and authentication are planned before remote control features ship.
- The demo listens on a Tailscale address for convenience; anyone on the same tailnet can read the dashboard until authentication is added.
- Hook ingestion is restricted to the loopback listener plus a loopback peer check. Authenticated local IPC (restricted named pipe) is planned before production use.
- Claude Desktop UI automation, remote prompt submission, and remote permission resolution are not implemented yet. Feasibility findings and limitations are tracked in [docs/FEASIBILITY.md](docs/FEASIBILITY.md).
- Persistent permission changes must be disabled by default and require separate authorization. Remote approvals must never be automatic fallbacks on timeout or backend failure.
- Notifications (when added) carry no authority: a notification URL or action alone must never authorize command execution.

## Security design and threat model

- [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) — assets, trust boundaries, threats, and mitigations.
- [docs/decisions/](docs/decisions/) — architectural decisions affecting security.

## Repository security controls

- Gitleaks secret scanning with repository rules in `.gitleaks.toml` (default rules + private IP, user path, personal email, Tailscale hostname detection).
- Local-environment privacy scan in `scripts/security-check.ps1` that detects values from the developer machine without storing them.
- Repository-owned Git hooks (`scripts/install-git-hooks.ps1`) for pre-commit, commit-msg, and pre-push checks.
- GitHub Actions CI/security workflows.
- Dependency auditing (`cargo audit`) and license checks in CI (expanded in later steps).
- No real environment data, conversation transcripts, or credentials are accepted in commits, fixtures, issues, or pull requests.
