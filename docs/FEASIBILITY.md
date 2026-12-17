# Feasibility Findings

This document records only verified integration findings and clearly marks what is still untested. Evidence is sanitized or synthetic; no private prompts, paths, tokens, or conversation content are stored here.

## Test environment (development baseline)

| Component | Observed version |
|---|---|
| OS | Windows 11 Pro (10.0.26300) |
| Claude Desktop (MSIX package `Claude`) | 19.28495.1.0 |
| Claude Code runtime bundled with Claude Desktop | 2.1.347 |
| Claude Code CLI used for controlled probes | 2.1.332 |
| Rust | 1.100.1 |
| Flutter | 3.47.4 (stable) |
| Gitleaks | 8.30.1 (Windows x64, checksum-verified install script) |
| Local inference gateway | loopback HTTP (`127.0.0.1`), provider-agnostic endpoint |

Other deployments will have different versions. Version-aware behavior and compatibility diagnostics are required in later steps.

## Capability matrix

| Capability | Status | Notes |
|---|---|---|
| Project-scoped hook configuration in a synthetic project | VERIFIED | `.claude/settings.json` hooks fired without touching global settings. |
| `SessionStart` / `UserPromptSubmit` / `PreToolUse` / `PostToolUse` / `Stop` / `SessionEnd` events | VERIFIED | Payload field sets recorded in Steps 1–2. |
| `PostToolUseFailure`, `StopFailure`, `TaskCompleted`, `SubagentStart`, `SubagentStop` payloads | NOT_TESTED | Registered in demo hooks; not yet exercised. |
| `PermissionRequest` event fires for a permission-requiring Bash command | VERIFIED | File-writing Bash triggered it; auto-approved `echo` did not. Input keys: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `effort`, `hook_event_name`, `tool_name`, `tool_input`, `permission_suggestions`; no `tool_use_id`. |
| `PermissionRequest` allow decision | VERIFIED | Blocking `crc-hook` returned exact allow JSON; real Claude Code executed the command. |
| `PermissionRequest` deny decision with message | VERIFIED | Blocking `crc-hook` returned deny JSON with explanation; command did not execute, file absent, message reached Claude. |
| Blocking permission loop through backend + paired remote API | VERIFIED_WITH_LIMITATIONS | Real Claude Code print-mode sessions paused while `crc-hook` waited; a device paired via local challenge + authenticated remote completion approved/rejected via the remote listener; outcomes matched. Verified with CLI 2.1.332; interactive Desktop UI session not yet exercised. |
| Fallback on backend unavailable / timeout / expiry / unexpected response | VERIFIED_WITH_LIMITATIONS | Relay integration tests cover connection refused, HTTP 204, non-decision JSON, invalid decision, interactive-disabled mode; backend tests cover expiry returning 204 and 410 on late approval. Interactive Desktop local-prompt fallback not directly observed. |
| Permission duplicate, cross-session, expired rejection | VERIFIED | Automated tests: duplicate respond 409; wrong session 403; expired 410; interaction remains unresolved. |
| Persistent permission updates (`updatedPermissions`) | NOT_IMPLEMENTED | Deliberately omitted; approval returns only `decision.behavior: "allow"`. |
| `PermissionRequest` protocol in bundled Desktop runtime | VERIFIED_WITH_LIMITATIONS | Protocol strings present in 2.1.347 runtime; behavioral test was CLI 2.1.332. |
| Hooks active in Claude Desktop's bundled Code runtime | VERIFIED_WITH_LIMITATIONS | A `SessionStart` hook fired in the desktop Code session running the investigation. Full hook event coverage inside an independent Desktop UI session with project hooks is NOT_TESTED (temporarily wiring hooks into this repository's own `.claude/settings.json` was blocked by the agent safety harness as self-modification and was not pursued). |
| `AskUserQuestion` answering via `PreToolUse` `updatedInput.answers` | NOT_TESTED | Documented in official hooks reference; runtime strings present; interactive Desktop probe pending. |
| `ExitPlanMode` plan approval via `updatedInput` | NOT_TESTED | Documented; runtime strings present; interactive Desktop probe pending. |
| Transcript storage layout and JSONL structure | VERIFIED | Synthetic transcripts under `~/.claude/projects/<encoded-cwd>/<session-id>.jsonl`; conversation rows are `user`/`assistant` with `message.content` blocks; multiple non-conversation row types must be filtered. |
| Transcript reader (incremental, partial-write, rotation, dedup) | NOT_IMPLEMENTED | Reader arrives with persistence/conversation work in later steps. |
| Device pairing and authentication | VERIFIED | Automated tests + live probe: loopback-only challenge creation, single-use code, expiry, invalid device name, Bearer + HttpOnly cookie auth, 401 on unauthenticated remote APIs, self/local revocation, hook ingest absent remotely. State is in memory (no persistence yet). |
| Device revocation closes active SSE stream | VERIFIED | Automated test confirms remote SSE stream terminates promptly after revocation. |
| Remote prompt submission into an existing Desktop session | VERIFIED_WITH_LIMITATIONS | Rust `crc-uia` helper verified against live Claude Desktop 19.28495.1.0: verified active session title/project, set composer through UIA `ValuePattern` on the `tiptap ProseMirror` edit, invoked the Send button, verified composer cleared; assistant response observed in the session transcript. Backend invocation through `CommandPromptSubmitter` also produced `SUBMITTED` and the expected transcript response. Limitations below. |
| Target mismatch refusal and draft preservation | VERIFIED | `crc-uia` refused wrong session title, wrong project folder, and a non-empty local composer draft without modifying or sending it. |
| Remote prompt confirmed via `UserPromptSubmit` hook | VERIFIED_WITH_LIMITATIONS | Automated tests cover SENDING/SUBMITTED → CONFIRMED, race during SENDING, idempotency, failure, uncertain, confirmation timeout. Live combined Desktop session + project hooks was not exercised (Desktop test session had no hooks). |
| Non-active session selection for prompt submission | NOT_IMPLEMENTED | `crc-uia` only submits to the *currently active* Claude Desktop Code session and fails closed otherwise. Sidebar hyperlinks are accessible via UIA and could be automated in a later step after mapping session identity reliably. |
| Session ↔ hook `session_id` correlation in Claude Desktop UI | NOT_VERIFIED | Backend stores session IDs from hooks; the existing UI exposes titles/project/folder, not session IDs. Step 3 matches title + project only for the active session. Reliable correlation requires transcript/metadata mapping in a later step. |
| UIA behavior when Desktop is minimized / backgrounded / behind another app | NOT_TESTED | `crc-uia` refuses when the window/composer reports offscreen; minimized behavior not exercised. |
| Locked-screen behavior (E2E-026) | NOT_TESTED | Must be investigated before promising unattended operation; never bypass Windows lock screen. |
| Remote permission approve/reject from Android app | NOT_IMPLEMENTED | Verified through the web dashboard/API with a simulated paired device; Flutter app is a later step. |
| SQLite persistence and restart recovery | VERIFIED | Step 4 tests: sessions/events/devices/pairing codes/prompts/interactions/audit/dedupe survive restart; pending interactions expire, active prompts become `DELIVERY_UNCERTAIN`, active sessions become `DISCONNECTED`, sequence continues. |
| Durable event cursors (SSE + WebSocket) | VERIFIED | Automated test generates 505 events (> 500-event ring) and resumes 505 events from SQLite over both WebSocket and SSE; WebSocket auth/resume/ping/revocation tested. |
| Pairing rate limiting | VERIFIED | Per-IP and global failed-attempt limits return 429 with `Retry-After`; different IPs remain allowed; audit records `pairing.rate_limited`. |
| Hook idempotency dedupe | VERIFIED | Duplicate payloads with `prompt_id`/`tool_use_id` are ignored (including after restart); events without strong identifiers are never deduped. |
| OpenAPI contract | VERIFIED | `docs/openapi.yaml` parsed and checked against the implemented operation list, security schemes, path parameters, and schemas by `openapi_contract.rs`. |
| Flutter Android app static analysis and tests | VERIFIED | Flutter 3.47.4: `flutter analyze` clean; 38 tests pass covering models/URL/high-risk detection, deep-link parsing, API client/error mapping, controller pairing/reconnect/revocation/dedupe/prompts/drafts/multi-workstation/notification sync, widget flows (pairing, dashboard, permissions, questions, session retries, session notification sheet, settings/send test, deep-link navigation, offline banner), and syntax highlighting. Uses fake HTTP/realtime/storage only. |
| Android release build and signing | VERIFIED_WITH_LIMITATIONS | Release APK rebuilt for Step 6 with local keystore outside repo (`mobile/build/app/outputs/flutter-apk/app-release.apk`, 54.2 MB, v0.1.0, minSdk 24); `apksigner` verified APK Signature Scheme v2. Live on-device install/launch/pairing not tested because no authorized Android device was attached during build. |
| Android app against real backend/phone over Tailscale | NOT_TESTED | Requires physical installation/pairing; automated tests use fake backend. `scripts/build-android.ps1 -Install` supports ADB installation when a device is connected. |
| Notification provider, outbox, reminders, quiet hours, privacy-safe content | VERIFIED_WITH_LIMITATIONS | Step 6 tests (6 integration + unit) + live local probe: backend sent privacy-safe permission/turn/test notifications over authenticated HTTP to self-hosted ntfy v2.38.4; received JSON carried title/message/priority/tags/click/actions; outbox marked `SENT`; unauthenticated topic access rejected (403). No prompt/command/response text in payloads. |
| Android background/screen-off notification delivery over Tailscale | NOT_TESTED | Requires a physical Android device with an ntfy-compatible client, private network, and screen-off timing. App-side notification settings sync, test send, per-session prefs, and deep-link parsing/navigation are covered by fake-backend tests; manifest intent filter added. Offline workstation cannot send alerts. |

## Step 3 empirical evidence (sanitized)

### End-to-end permission loop (real Claude Code CLI 2.1.332 + hooks + backend + remote auth)

- Synthetic project outside the repository with project-scoped hooks pointing at `crc-hook.exe`; backend started with local loopback listener and authenticated Tailscale listener; temporary device paired using a loopback-created challenge completed on the remote listener.
- Claude session asked to create a file with Bash; `PermissionRequest` hook blocked while the backend held a pending interaction.
- Remote authenticated `POST /api/v1/interactions/{id}/respond` with `approve` and matching `session_id`: hook returned allow JSON, Claude executed the command, file existed, output completed.
- Same flow with `reject` + explanation: file absent; Claude reported the Bash call rejected with the supplied message and did not retry with another tool.
- Backend session pending interaction cleared; `InteractionResolved` event recorded; session ended normally.

### `crc-uia` on live Claude Desktop 19.28495.1.0 (bundled Code 2.1.347)

- `crc-uia inspect` returned active session title, folder, and composer state (`composer_empty=true`, value length 1 placeholder).
- `crc-uia submit-prompt` with matching title/project and a harmless prompt on stdin returned `{"status":"submitted",...}`; the assistant response (`uia-probe-ok` / `crc-uia-rust-ok`) appeared in the transcript; composer cleared to placeholder.
- Wrong session title and wrong project folder both returned `status: "failed"` without submitting.
- With a synthetic "unsent local draft" placed in the composer via UIA, `crc-uia` returned `status: "failed"` ("refusing to overwrite") and left the draft intact; the draft was then cleared by the investigator.
- Backend `POST /api/v1/sessions/{id}/prompts` invoking `crc-uia` through `CommandPromptSubmitter` returned prompt state `SENDING → SUBMITTED`; the expected assistant response appeared in the Desktop transcript. Because that test Desktop session had no hooks configured, no `UserPromptSubmit` hook confirmation arrived; timeout-to-`DELIVERY_UNCERTAIN` is covered by automated tests.

### Security and auth verification

- Automated tests cover: 401 on all unauthenticated remote session/interaction/prompt/SSE endpoints; remote hook ingest returns 404; loopback-only pairing challenge creation; invalid/expired/single-use codes; invalid device name; Bearer and cookie auth; device list hides token hashes; cross-device revoke forbidden; self-revoke clears cookie and invalidates token; local revoke invalidates other device; SSE stream closes on revocation.
- Interaction tests: duplicate approval 409; wrong session 403; expired 410; expired waiter gets 204 with empty body; approve-with-message 400; invalid action 400.
- Prompt tests: validation errors, closed-session conflict, idempotent retry, failure, uncertain, confirmation during SENDING, timeout to `DELIVERY_UNCERTAIN`, unauthorized remote submission.

### Automation adapter protocol tests

`crates/backend/tests/automation.rs` exercises `CommandPromptSubmitter` against synthetic Windows command shims for submitted, uncertain, failed, unknown-status, non-JSON stderr failure, silent-success, and missing-executable outcomes.

## Step 4 backend verification (sanitized)

- SQLite persistence/recovery: integration test restarts a persistent state on the same database file; token auth, pairing challenge completion, audit log, and dedupe keys survive; pending interaction expires and becomes unapprovable; SENDING prompt becomes `DELIVERY_UNCERTAIN`.
- Durable resume: 505 Notification hook events persisted; WebSocket `?since=0` and SSE `?since=0` snapshots both returned 505 backlog events (exceeding the 500-event in-memory ring).
- Live demo smoke with persistent backend (`scripts/demo.ps1 -AutoDecision approve`): DB and log files written under isolated `%TEMP%\crc-demo`; `/api/v1/health` reported `"database":"ok"`; real permission session approved via authenticated remote API.

## Step 5 verification notes (sanitized)

- `flutter analyze`: No issues found.
- `flutter test`: 32 tests pass; tests cover offline/reconnect behavior, 401/revoked transitions, duplicate response guards, high-risk approval confirmation, draft persistence, uncertain prompt resend confirmation, and multi-workstation switch/remove revocation.
- Signed release APK verified with `apksigner verify --print-certs`: APK Signature Scheme v2 true; keystore stored outside the repository.

## Step 6 notification verification (sanitized)

- Self-hosted ntfy (v2.38.4, Windows binary) was started on loopback with file-backed auth (`deny-all` default), one test user, and one read-write synthetic topic; unauthenticated GET/POST returned 403, authenticated publish returned 200.
- A backend test instance on loopback was configured with `ntfy_url`, `ntfy_topic`, and basic-auth credentials from environment variables only, and `GET /api/v1/notifications/settings` reported `"provider":"ntfy","provider_configured":true,"enabled":true`.
- Synthetic hook payloads (`SessionStart`, `UserPromptSubmit`, `PermissionRequest` with a synthetic secret marker in prompt/command fields, `Stop` with synthetic response text) plus `POST /api/v1/notifications/test` were ingested locally.
- An authenticated subscription to `<topic>/json` received: permission notification (`title: "Permission needed"`, `message: "Claude needs permission to use Bash."`, priority 4, tags `warning`/`lock`, click/action deep link `claude-remote-control://session/live-ntfy?interaction=...`), test notification (`priority 3`, tag `bell`), and turn-completed notification (`"Claude finished responding."`, deep link without interaction). None contained the synthetic prompt, command, or response text.
- `GET /api/v1/notifications` showed `permission_required`, `turn_completed`, and `test` records with `status: SENT`, `attempts: 1`. Test processes/directories were removed afterwards; credentials were temporary synthetic values and are not stored in the repository.
- Not tested live: Android physical-device background/screen-off delivery, ntfy Android client click-through launch, Tailscale routing for ntfy, and provider outage against a real server (covered by fake-provider integration tests for retries/audit).

## Open questions for Step 7+

1. Reliable mapping between hook `session_id` and Claude Desktop UI sessions (including non-active sessions) without relying on titles.
2. Interactive Desktop validation of `PermissionRequest`, `AskUserQuestion`, and `ExitPlanMode` hooks with project hooks installed by the future installer.
3. Behavior with minimized/background/locked workstation; never bypass lock screen.
4. Confirm delivered Desktop prompts through hooks in the same session; consider transcript fallback.
5. Validate Android background/screen-off notification delivery and deep-link click-through on a physical device over Tailscale; document battery and ntfy/UnifiedPush setup.
6. Incremental transcript reader endpoint and UI history view.
