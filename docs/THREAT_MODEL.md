# Threat Model (Initial)

- **Status:** Initial model from Step 2. Expanded during Phase 7 security hardening.
- **Scope:** Windows backend, Claude Code hook relay, Claude Desktop integration, mobile app, notifications, private networking, installer/updater.

Claude Remote Control is a privileged remote-control system that can indirectly cause code execution on a workstation through existing Claude Code sessions. It must mirror Claude Code's permissions rather than bypass them.

## Assets

- Workstation code execution capability through Claude Code/Claude Desktop.
- Claude session content: prompts, responses, tool inputs/results, transcripts, files.
- Device credentials and pairing material.
- Workstation identity and private network addresses/reachability.
- Notification topics/channels and their privacy (summary content).
- Local configuration, databases, logs, and backups.
- Integrity of the user's Claude Desktop installation, existing sessions, settings, and inference gateway configuration.

## Trust boundaries

1. **Claude Desktop / Claude Code runtime → hook relay:** hook payloads are untrusted input. Hook config is project-scoped during development and user-level when installed.
2. **Hook relay → backend:** local IPC only. Current demo uses loopback HTTP with a loopback peer check; production requires an authenticated, access-restricted local transport (Windows named pipe with restricted ACL / per-user token).
3. **Backend → phone (remote listener):** private network (recommended Tailscale). No public port forwarding, no Tailscale Funnel. Current demo remote listener is read-only and unauthenticated; production requires device pairing, per-device credentials, authorization checks, replay protection, and revocation.
4. **Backend → Windows UI Automation / Claude Desktop:** privileged local interaction in the interactive user session. Requires serialization, target revalidation, draft preservation, and fail-safe behavior.
5. **Backend → notification provider (ntfy):** notification content is privacy-sensitive and may leave the workstation; notifications carry no authority.
6. **Claude output / transcripts / mobile input → backend/UI:** all untrusted data; must not be interpreted as commands or rendered unsanitized.
7. **Developer environment → public repository:** commits, issues, PRs, fixtures, logs, artifacts must not leak secrets or machine-specific data.

## Threats and current/planned controls

| Threat | Impact | Controls now (Step 2) | Planned controls |
|---|---|---|---|
| Unauthorized remote dashboard/API access | Session data disclosure; future command execution | Demo remote listener is read-only; loopback ingest; documentation warnings; no port forwarding/Funnel | Device pairing with short-lived single-use challenge, per-device auth, authorization checks, revocation, authentication tests |
| Forged or replayed hook events | Spoofed state/permissions | Loopback-only ingest listener plus loopback peer check; remote listener has no ingest route | Authenticated local IPC; per-session binding; replay protection for interaction responses |
| Cross-session prompt/approval | Wrong session executes action | Session IDs from hook payloads are never derived from titles/paths; test coverage for concurrent same-repo sessions | Target revalidation via UI Automation + session binding; cross-session approval tests |
| Duplicate or stale permission approval | Unintended execution or confusion | Pending interactions identified with backend-assigned IDs; deny-by-default fallback | Single-use interaction state machine with expiry, request ID, session/state validation, idempotency tests |
| Automatic approval fallback | Security bypass | Hooks are non-blocking fail-open only for monitoring; interactive hooks must fail back to local prompt | Enforce and test no auto-allow on timeout/backend loss/expiry |
| Permission rule bypass | Elevated execution | Design mirrors Claude Code permission rules; deny rules remain enforced by Claude Code | Verify updatedPermissions disabled by default; security review of response builders |
| Prompt injection via Claude/transcript content | Misleading UI or actions | Treat all content as data; no shell execution API | Sanitized Markdown rendering, no HTML/JS injection, mobile-side escaping, tests |
| Local draft overwrite / UI interference | Data loss | Not implemented yet | Serialized UI lock, draft detection, target verification, user-configurable injection only as fallback |
| Windows lock-screen / protected desktop misuse | Security boundary violation | Not implemented; documented as untested | Probe and document; never bypass Windows security boundaries |
| Backend crash or hook delay affects Claude Desktop | Deniability/usability | `crc-hook` 400 ms timeout, always exits 0 for non-blocking hooks, never writes stdout | Bounded timeouts, process isolation tests, failure recovery tests |
| Secrets/machine-specific data in repository | Credential exposure, privacy loss | `.gitignore`, `.gitleaks.toml` default + custom rules, local-environment privacy scan, hooks, CI, pinned tools, identity policy | Pre-release history scan, release artifact inspection, dependency/license checks, SBOM |
| Malicious/compromised dependency or tool | Supply-chain compromise | Minimal dependencies, lockfile committed, pinned GitHub Actions, checksum-verified Gitleaks install, `cargo audit` in CI | `cargo deny` license/advisory policy, Dependabot, release provenance/SBOM |
| Notification content leakage or spoofed action | Privacy/authorization | Not implemented yet | Provider abstraction, privacy-safe default content, no authority in URLs/actions, authenticated ntfy topics/credentials |
| Malicious/updated Claude Desktop version breaking selectors | Wrong control action | N/A | Version-aware self-check, disable affected controls, diagnostics |
| DoS via large transcripts/payloads/logs | Resource exhaustion | Bounded in-memory event ring (500 demo), 5 MB scanner cap | Bounded queues, pagination, retention limits, size limits, backpressure |

## Assumptions

- The workstation runs a supported Windows version with Claude Desktop installed by the user.
- Tailscale (or another equivalent private network) is configured by the user; the backend does not configure public exposure.
- Claude Desktop's own permission rules, managed policy, and security mechanisms remain authoritative and are never disabled by this project.
- The phone is a paired, user-controlled device; a device on the same private network is not trusted until paired.
- Local hook payloads are generated by Claude Code hooks configured by the user/installer, but their contents are still validated.

## Open items

- Complete interactive Desktop validation of permission/question/plan hooks and UI Automation selectors.
- Implement authenticated local IPC and device pairing before any remote mutation endpoints.
- Add automated security tests for interaction expiry, duplicate responses, replay, and cross-session rejection.
- Conduct dependency audit/license review and adversarial review before release.
