# Threat Model

- **Status:** Updated after Step 6 (notifications); expanded during Phase 7 security hardening.
- **Scope:** Windows backend, Claude Code hook relay, Claude Desktop integration (`crc-uia`), mobile app, notifications, private networking, installer/updater.

Claude Remote Control is a privileged remote-control system that can indirectly cause code execution on a workstation through existing Claude Code sessions. It must mirror Claude Code's permissions rather than bypass them.

## Assets

- Workstation code execution capability through Claude Code/Claude Desktop.
- Claude session content: prompts, responses, tool inputs/results, transcripts, files.
- Device credentials and pairing material.
- Workstation identity and private network addresses/reachability.
- Notification topics/channels and their privacy (summary content).
- Local configuration, databases, logs, and backups.
- Integrity of the user's Claude Desktop installation, existing sessions, settings, and inference gateway configuration.
- Unsent local prompt drafts in Claude Desktop.

## Trust boundaries

1. **Claude Desktop / Claude Code runtime → hook relay:** hook payloads are untrusted input.
2. **Hook relay → backend:** loopback HTTP with loopback peer check (Step 3); authenticated local IPC (restricted named pipe) is planned before production hardening.
3. **Backend → phone (remote listener):** private network (recommended Tailscale). Step 3 adds device pairing, bearer/cookie auth, authorization, revocation, and SSE termination on revocation. No public port forwarding, no Tailscale Funnel.
4. **Backend → Windows UI Automation (`crc-uia`) → Claude Desktop:** privileged local interaction in the interactive user session. Step 3 verifies active session title/project, refuses drafts, uses UIA `ValuePattern`/`InvokePattern`, bounds invocation time, and fails closed.
5. **Backend → notification provider (ntfy):** notification content is privacy-sensitive and may leave the workstation; notifications carry no authority.
6. **Claude output / transcripts / mobile input → backend/UI:** all untrusted data; must not be interpreted as commands or rendered unsanitized.
7. **Developer environment → public repository:** commits, issues, PRs, fixtures, logs, artifacts must not leak secrets or machine-specific data.

## Threats and controls

| Threat | Impact | Controls now | Planned controls |
|---|---|---|---|
| Unauthorized remote dashboard/API access | Session data disclosure; command execution via approvals/prompts | Remote session/interaction/prompt/device/audit/SSE/WS APIs require paired device token (Bearer or HttpOnly cookie); unauthenticated = 401; hook ingest absent from remote listener; pairing challenge loopback-only, single-use, expiring; devices/pairing persisted in SQLite (token hashes only) | TLS guidance/options; authentication tests in Android app; encrypted storage option |
| Stolen/leaked device token | Impersonation | 256-bit-class random token; only SHA-256 hash stored; HttpOnly SameSite=Strict cookie; device revocation invalidates token and terminates active SSE; cross-device revocation forbidden | OS-backed credential storage (Android), key rotation, audit log, optional short-lived tokens |
| Pairing code guessing or replay | Device registration | 40-bit code, single-use removal under lock, short TTL, max active challenges, loopback-only creation, challenge removed on expiry; failed pairing attempts rate limited per IP and globally (429 + Retry-After, audit); challenges persisted | Persist rate-limit counters across restart; longer codes/QR for production |
| Forged or replayed hook events | Spoofed state/permissions | Loopback-only ingest listener + loopback peer check; remote listener has no ingest route; interaction IDs generated server-side | Authenticated local IPC; per-session binding; replay protection for interaction responses |
| Cross-session prompt/approval | Wrong session executes action | Interaction respond requires matching `session_id` (403) and exact interaction ID; prompts are addressed by session ID; `crc-uia` refuses unless active Desktop title AND project match target and fails closed; prompt idempotency unique index `(session_id, client_request_id)` | Reliable session-ID ↔ Desktop session mapping; non-active session selection with revalidation |
| Duplicate or stale permission approval | Unintended execution or confusion | Interactions pending-only, single-use resolution under lock, duplicate → 409, expired → 410, expiry clears pending; UI disables in-flight buttons | Persisted state machine across restarts, audit trail |
| Automatic approval fallback | Security bypass | `crc-hook` prints a decision only for valid HTTP 200 allow/deny JSON; timeout/204/backend loss/invalid response exits 0 without stdout (local prompt); backend expiry returns 204; approve never adds updatedPermissions | Tests expanded for Desktop interactive fallback; monitoring/metrics |
| Permission rule bypass | Elevated execution | Approval returns only `decision.behavior: "allow"`; no updatedInput/updatedPermissions; Claude Code deny rules remain authoritative | Review response builders; security tests for persistent permissions option if ever added |
| Prompt injection via Claude/transcript content | Misleading UI or actions | Dashboard escapes all dynamic HTML; JSON rendered as text; no command execution API; prompts are user-authored data | Sanitized Markdown rendering in Android app, CSP, security tests |
| Local draft overwrite / UI interference | Data loss | `crc-uia` refuses if composer has any non-whitespace draft; verifies readback; verifies exactly one enabled visible Send button; restores empty composer on pre-send failure; refuses offscreen window | Serialized UI lock across operations, foreground/minimized/locked tests, optional injection only if semantic UIA insufficient |
| Prompt delivery duplication or loss | Duplicate execution/confusion | `client_request_id` idempotency; explicit states incl. FAILED and DELIVERY_UNCERTAIN; uncertain/confirmed prompts never auto-resent; confirmation via UserPromptSubmit hook; timeout marks uncertain | Persistence of prompts/idempotency keys; transcript fallback; Android UI states |
| Windows lock-screen / protected desktop misuse | Security boundary violation | `crc-uia` refuses offscreen composer; documented NOT_TESTED | Probe locked/minimized behavior; never bypass Windows security boundaries |
| Backend crash or hook delay affects Claude Desktop | Deniability/usability | Non-blocking hooks 400 ms; interactive hooks bounded timeout + expiry fallback; backend timeout ticker; startup recovery expires pending interactions, marks in-flight prompts `DELIVERY_UNCERTAIN` (no auto-resend), reconnects sessions as `DISCONNECTED`; WAL persistence; audit of recovery actions | Stress tests, process isolation tests, authenticated local IPC |
| Secrets/machine-specific data in repository | Credential exposure, privacy loss | `.gitignore`, `.gitleaks.toml` default + custom rules, local-environment privacy scan, hooks, CI, pinned tools, identity policy | Pre-release history scan, release artifact inspection, dependency/license checks, SBOM |
| Malicious/compromised dependency or tool | Supply-chain compromise | Minimal dependencies, lockfile committed, pinned GitHub Actions, checksum-verified Gitleaks install, `cargo audit` in CI | `cargo deny` license/advisory policy, Dependabot, release provenance/SBOM |
| Notification content leakage or spoofed action | Privacy/authorization | Self-hosted ntfy provider behind trait; privacy-safe default text (no prompts/responses/tool input/commands/paths), project name off by default; optional content is opt-in via settings; ntfy token/password held only in workstation config/env, never API/persisted; transport errors strip URL/topic; outbox bounded and failed delivery audited; deep links/actions carry no authority and still require paired auth/current state; tests cover default privacy and deep-link encoding; physical-device test verified privacy-safe background/screen-off delivery and click-through | Test additional Android versions/OEMs and UnifiedPush; keep notification actions navigation-only |
| Malicious/updated Claude Desktop version breaking selectors | Wrong control action | `crc-uia` fails closed when expected title/folder/composer/Send controls missing or ambiguous | Version-aware self-check, disable affected controls, diagnostics |
| DoS via large transcripts/payloads/logs | Resource exhaustion | Bounded events ring, bounded interactions (1000), bounded devices (50), bounded challenges (20), prompt length limit 100k, bounded HTTP response in hook, configurable event retention pruning, hook dedupe cache cap, rate-limited pairing, bounded resume backlog | Request body size limits, backpressure, log rotation size caps |
| Audit evasion / missing history | Harder incident response | Persisted `audit_log` for pairing/device/interaction/prompt/recovery actions exposed via authenticated `/api/v1/audit`; no secrets or prompt text in audit details | Tamper-evident logging, log backup/retention policy, audit review tests |
| Local database/log disclosure | Private session data exposure | Data/logs stored under per-user OS directories; token hashes only; config rejects unknown keys; public repo templates contain placeholders only | Encryption at rest, ACL verification, diagnostic export redaction |
| Mobile credential theft / insecure storage | Impersonation, remote approvals | Android tokens stored only in Keystore-backed `flutter_secure_storage`; preferences/drafts separate; tokens never logged; 401/revocation returns app to pairing; device revocation available in settings | Biometric app lock (optional), certificate pinning for future HTTPS, root/tamper detection |
| Mobile offline/uncertain state misuse | Duplicate prompts, stale approvals | No auto-approve on disconnect; pending interactions stay visible only while backend lists them; duplicate submit guards server+client; uncertain resend requires explicit confirmation dialog; drafts kept locally | Persist/queue offline actions with clear reconciliation UX (not implemented) |
| Cleartext mobile transport | Local network interception | Recommended Tailscale/WireGuard private transport; Android cleartext permitted only for that model; docs warn not to expose backend publicly | Optional HTTPS/WSS with certificate settings |
| Android signing key leakage | Malicious update distribution | Keystore and key.properties kept outside Git; random passwords never printed; scripts refuse to overwrite; debug signing fallback only for local builds and flagged | CI secrets for official release signing, release artifact verification, SBOM/provenance |

## Assumptions

- The workstation runs a supported Windows version with Claude Desktop installed by the user.
- Tailscale (or another equivalent private network) is configured by the user; the backend does not configure public exposure.
- Claude Desktop's own permission rules, managed policy, and security mechanisms remain authoritative and are never disabled by this project.
- The phone is a paired, user-controlled device; a device on the same private network is not trusted until paired.
- Local hook payloads are generated by Claude Code hooks configured by the user/installer, but their contents are still validated.

## Open items

- Replace loopback HTTP ingest with authenticated local IPC (restricted named pipe).
- Encrypt or ACL-verify the local SQLite database and logs; add size-based log rotation caps.
- Persist pairing rate-limit counters across restart; add request body size limits.
- Complete interactive Desktop validation of permission/question/plan hooks and UI Automation lifecycle states.
- Test notification background/screen-off delivery on additional Android versions/OEMs and with a UnifiedPush distributor; validate long-duration battery behavior.
- Add Android secure credential storage tests; conduct dependency audit/license policy (`cargo deny`) and adversarial review before release.
