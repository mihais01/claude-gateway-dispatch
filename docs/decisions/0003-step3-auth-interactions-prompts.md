# ADR 0003: Step 3 pairing, interaction binding, and prompt delivery

- **Status:** Accepted (Step 3 vertical slice; persistence and Android client pending)
- **Date:** 2026-12-17
- **Decision owners:** Architecture, Backend, Security, Windows integration

## Context

Step 3 required the smallest end-to-end remote interaction slice: paired remote access, remote permission approve/reject, and remote prompt submission into an existing Claude Desktop session, while preserving Claude Code's permission semantics and failing safely.

Constraints discovered during Step 2/3:

- The hook relay and backend are separate processes; a blocking `PermissionRequest` hook needs a decision returned as exact hook JSON on stdout, or silent exit 0 for local fallback.
- EventSource in browsers cannot set an `Authorization` header, so SSE authentication needs a cookie or query mechanism.
- Windows UI Automation exposes the active Claude Desktop Code session's title, project folder (`Folder: <name>`), composer edit (`Name=Prompt`, class `tiptap ProseMirror` with `ValuePattern`), and enabled `Send` button (`InvokePattern`). Session IDs are not exposed in the UI.
- A local composer draft must never be overwritten; sending to the wrong session is worse than failing.

## Decision

### Pairing and authentication

1. Pairing challenges are generated only on the loopback listener (`POST /api/v1/pairing/challenges`): 8-character code from a 32-symbol alphabet (40 bits), default lifetime 5 minutes, single-use, capped active challenges.
2. `POST /api/v1/pair/complete` is the only unauthenticated mutating remote endpoint besides SSE/API auth itself. It validates device name (1–64 printable chars), consumes the challenge, creates a random device ID and a 256-bit-class token (`crc_` + two UUIDv4s), stores only the SHA-256 token hash, and returns the token once plus an `HttpOnly; SameSite=Strict; Path=/` cookie (no `Secure` flag because the private transport is HTTP over Tailscale; documented).
3. Remote listener routes are split: public (`/`, `/api/v1/health`, `/api/v1/pair/complete`) and protected (everything else under a `require_auth` middleware). Auth accepts `Authorization: Bearer` or the cookie and injects `AuthDevice {id, name, local}` into request extensions. Local listener uses a fixed local `AuthDevice` without auth (loopback trust boundary).
4. Device revocation removes the token hash and broadcasts a revocation event; active SSE streams for that device terminate promptly. Devices may self-revoke; local admin may revoke any; cross-device revoke is forbidden.
5. State is in memory for Step 3 (Step 4 moves it to SQLite). No brute-force rate limiting yet; 40-bit code with short TTL and single-use is the interim control.

### Permission interactions

1. `crc-hook` treats `PermissionRequest` as interactive by default (`CRC_HOOK_INTERACTIVE=0` disables). It POSTs with `?wait=1` and a read timeout of `CRC_INTERACTION_TIMEOUT_MS + 5s`.
2. Backend generates a UUID interaction ID, stores the full interaction (session, project, title, tool, input, permission suggestions, expiry), updates session pending state, emits `PermissionRequested`, and waits on a per-interaction `watch` channel until the deadline.
3. The hook only prints a response when the backend returns HTTP 200 with valid `hookSpecificOutput.hookEventName == "PermissionRequest"` and decision behavior `allow` or `deny`. Everything else (204 expiry, connection error, timeout, invalid JSON, unknown behavior) produces no stdout and exit 0 → Claude Code's normal local prompt.
4. `POST /api/v1/interactions/{id}/respond` requires `action` (`approve`/`reject`), exact `session_id`, optional reject-only `message` (trimmed, max 2000 chars). It expires overdue interactions first, rejects non-pending (409), expired (410), mismatched session (403), and missing/unknown interaction (404). Approvals return only `decision.behavior: "allow"` — no `updatedInput` or `updatedPermissions`. Rejections include the explanation or the default deny message.
5. Expiry is enforced by waiter timeout, request-time checks, list/get lazily, and a 2-second background ticker in the binary. Expired interactions clear session pending state and emit `InteractionExpired`.

### Prompt submission

1. `POST /api/v1/sessions/{id}/prompts` validates non-empty prompt ≤ 100,000 chars, session existence and non-closed state, optional `client_request_id` (≤128 printable chars). Idempotent retry with the same session + client_request_id returns the existing record (200, `deduplicated: true`) without resubmitting. New prompts return 202 and run asynchronously.
2. Status transitions: `QUEUED → SENDING → SUBMITTED → CONFIRMED`, with `FAILED` (explicit adapter error before/without send) and `DELIVERY_UNCERTAIN` (adapter reported uncertainty, timeout, or no confirmation within `CRC_PROMPT_CONFIRM_TIMEOUT_MS`). Confirmed status is terminal and is never downgraded.
3. Confirmation is driven by `UserPromptSubmit` hook payload: backend matches the newest in-flight (`SENDING`/`SUBMITTED`) prompt in that session with matching trimmed text and marks it `CONFIRMED` with `claude_prompt_id`. Events are emitted for every transition.
4. `CommandPromptSubmitter` invokes `crc-uia submit-prompt --session-id ... --project ... --session-title ...` with the prompt on stdin (never in command-line arguments), direct process execution (no shell), bounded timeout, and parses a single JSON status object (`submitted`, `uncertain`, `failed`). Missing adapter is an explicit failure.
5. `crc-uia` (Rust + `windows` crate UI Automation) only acts on the active Claude Desktop Code session:
   - finds the top-level `Claude` window and refuses if offscreen/minimized;
   - locates the session title button (`*, rename session`) and `Folder: *` button and requires normalized title and case-insensitive project folder to match the backend target;
   - refuses if the composer already contains non-whitespace text (local draft preserved);
   - writes via `IUIAutomationValuePattern::SetValue`, verifies readback, finds exactly one enabled visible `Send` button, invokes it, and waits for the composer to clear;
   - returns `submitted`, `uncertain` (Send invoked but composer did not clear), or `failed`; never selects another session as fallback; no keyboard/clipboard injection is used in Step 3.
6. Non-active session selection, session-ID ↔ UI-session correlation, and locked/minimized behavior remain explicit limitations tracked in `docs/FEASIBILITY.md`.

### Dashboard

The interim web dashboard uses the same origin for local and remote views. It checks `/api/v1/auth/status`, shows pairing when 401, stores prompt drafts in `localStorage` keyed by session ID, never renders untrusted content without HTML escaping, prevents double-submit of prompt/interaction actions in the UI, and relies on backend validation as the authority. The final Android app replaces this web UI with secure credential storage.

## Consequences

- Security-critical behavior is enforced server-side and covered by unit/integration tests; UI state is convenience only.
- In-memory state means restart loses devices and pending interactions; hooks fall back to local prompts and remote devices must re-pair until Step 4 persistence.
- Active-session-only prompt submission is intentionally conservative; broader selection requires reliable session identity mapping first.
- Remote prompt delivery to Desktop sessions with hooks configured can reach `CONFIRMED`; without hooks it becomes `DELIVERY_UNCERTAIN` rather than falsely reporting success.
