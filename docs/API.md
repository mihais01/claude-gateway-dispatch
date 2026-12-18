# API Guide (v1)

The machine-readable contract is [docs/openapi.yaml](openapi.yaml), enforced by `crates/backend/tests/openapi_contract.rs`.

## Listeners and authentication

- **Local listener** (default `127.0.0.1:8787`, configuration requires a loopback IP:port): local dashboard and brand assets, local admin APIs, pairing challenge creation (`POST /api/v1/pairing/challenges`), and hook ingestion (`POST /api/v1/hooks/ingest`). Hook ingest also requires a loopback peer address. Local calls do not need device credentials.
- **Remote listener** (private interface, e.g. Tailscale address; `bind_remote` must be a specific address, not `0.0.0.0`/`[::]`): public `GET /`, dashboard brand assets (`/favicon.ico`, `/favicon.svg`, `/apple-touch-icon.png`, `/icons/icon-192.png`, `/icons/icon-512.png`, `/icons/icon-maskable-512.png`, `/manifest.webmanifest`), `GET /api/v1/health`, `POST /api/v1/pair/complete`. Every other `/api/v1/*` endpoint requires a paired device credential:
  - `Authorization: Bearer <token>` (token returned once by pairing), or
  - `crc_device_token=<token>` HttpOnly `SameSite=Strict` cookie (set by pairing; used by the web dashboard, EventSource, and browser WebSocket).
- Unauthenticated remote API calls return `401 {"error":"unauthorized"}`.
- Hook ingestion and pairing challenge creation are not routed on the remote listener.
- Browser requests carrying an `Origin` header are accepted only when the origin's authority matches the `Host` header; cross-origin requests return `403 {"error":"forbidden_origin"}`. Native clients (no `Origin`) are unaffected.

## Pairing flow

1. Locally create a challenge: `POST /api/v1/pairing/challenges` -> `{ "code": "ABCD-EFGH", "expires_at": ..., "ttl_ms": 300000 }`. Codes are single-use, 8 characters from a 32-symbol alphabet, loopback-only creation.
2. On the remote listener: `POST /api/v1/pair/complete` with `{ "code", "device_name" }`.
3. Success returns `{ "device_id", "device_name", "token_type": "Bearer", "token" }` and sets the cookie. Only the SHA-256 token hash is stored.
4. Failed attempts are rate limited per IP and globally; excess attempts return `429` with `Retry-After`.
5. Revoke with `DELETE /api/v1/devices/{id}` (local admin any device; remote device self only). Revocation removes the token, broadcasts a revocation, and terminates that device's active SSE/WebSocket streams.

## Brand assets

Both listeners serve the embedded official icon files (no auth on the remote listener; same-origin middleware still applies when `Origin` is present):

- `GET /favicon.ico` (`image/x-icon`, multi-size 16/32/48)
- `GET /favicon.svg` (`image/svg+xml`, static vector, no scripts)
- `GET /apple-touch-icon.png` (`image/png`, 180×180)
- `GET /icons/icon-192.png`, `GET /icons/icon-512.png`, `GET /icons/icon-maskable-512.png` (`image/png`)
- `GET /manifest.webmanifest` (`application/manifest+json`, standalone display)

All return `X-Content-Type-Options: nosniff` and `Cache-Control: public, max-age=86400`. Assets are compiled into the backend binary from `assets/branding/`; they are not part of `/api/v1` or `docs/openapi.yaml`.

## Error format

Errors are JSON objects: `{ "error": "machine_code", "message": "human readable" }` with appropriate HTTP status (400, 401, 403, 404, 409, 410, 429, 500, 503).

## Sessions and events

- `GET /api/v1/sessions` -> `{ sessions: [Session], cursor }`.
- `GET /api/v1/sessions/{id}` -> `{ session }`.
- `GET /api/v1/sessions/{id}/conversation?limit=1..100&before=<cursor>|after=<cursor>` -> `ConversationPage { session_id, available, items, has_more, before_cursor, after_cursor }`. Read-only bounded transcript reader for the Desktop-like conversation view; `before` and `after` are mutually exclusive (default/max 50/100 items). Items are `user_message` / `assistant_message` (text, thinking, image, document, and tool_use blocks) / `tool_result` (linked by `tool_use_id`); thinking text is included (bounded, signatures never emitted). Embedded transcript images and text/PDF document content are returned as normalized `image`/`document` blocks or tool-result `media` refs with opaque `media_id` values; raw base64/text payloads are never included in the page. Non-conversation and sidechain/foreign-session rows are omitted; text/tool payloads are bounded with `truncated` flags. PDF attachment rows with only an external `filePath` and no embedded base64 are metadata-only (`media_id: null`). Unknown session -> `404`; missing/invalid/non-regular transcript -> `200` with `available:false`; malformed cursor -> `400 invalid_cursor`; rotated/truncated transcript -> `409 cursor_stale`. Transcript paths are never exposed. The mobile conversation view bundles a turn's thinking blocks, sequenced tool calls, shell/script inputs and outputs into one expandable activity card by default (setting persisted locally; can be disabled to show thinking cards and tool cards separately), and renders transcript/prompt images inline plus document tiles.
- `GET /api/v1/sessions/{id}/media/{media_id}` -> raw bytes for an embedded transcript image or text/PDF document content referenced by a conversation block or tool-result media ref. The opaque id binds transcript line range, line hash, field path, and session id; tampered, stale, sidechain, foreign-session, or oversized (>10 MiB decoded) ids return `404 media_not_found`. Only sniffed PNG/JPEG/GIF/WebP raster images are served inline as `image/*`; all other types are served as `application/octet-stream` with `Content-Disposition: attachment`. Responses include `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox`, `Cache-Control: private, no-store`, a sanitized `Content-Disposition`, and `X-Attachment-Name`.
- `POST /api/v1/sessions/{id}/attachments?filename=<name>` -> `201 { "attachment": AttachmentInfo }`. Raw binary request body of any content type (PNG/JPEG/GIF/WebP/PDF/text sniffed; other binary stored as `application/octet-stream`), max 25 MiB, filename reduced to a sanitized basename (control/bidi stripped, 120 chars). Requires paired auth on the remote listener and a tracked, non-closed session: unknown session -> `404 session_not_found`; closed/disconnected -> `409 session_closed`; empty -> `400 invalid_attachment`; oversized -> `413 attachment_too_large`. Stored under `<data_dir>/uploads` with sidecar metadata and a 7-day TTL (expired files cleaned up periodically).
- `GET /api/v1/sessions/{id}/attachments/{attachment_id}` -> stored attachment bytes, session-scoped. Safe raster images are inline `image/*`; all other media types are `application/octet-stream` attachments. Same `nosniff`, CSP sandbox, `no-store`, sanitized disposition, and `X-Attachment-Name` headers as media. Wrong session, expired, tampered sidecar, or missing -> `404 attachment_not_found`.
- `Session.title` mirrors the Claude Desktop session name: the backend resolves `<transcript_parent>/<session-id>/custom-title.json` (`customTitle`), then the last `custom-title` row matching `sessionId` in the transcript tail (bounded read), and uses the project name / first-prompt preview only when metadata is unavailable. Titles are whitespace-collapsed, control/bidi-stripped, and capped at 500 characters. Resolution requires a local absolute transcript path (UNC/device/relative paths are rejected), ignores symlink/reparse metadata or transcript targets, uses an mtime/size cache, and refreshes on hook ingest plus a non-bursting 3-second background sync. Changes persist via targeted updates, emit `SessionTitleUpdated` (summary `Session name updated`), and update/persist pending interaction `session_title` snapshots.
- `GET /api/v1/interactions?status=all|pending|resolved` -> newest 100 interactions.
- `GET /api/v1/interactions/{id}`.
- `GET /api/v1/audit?limit=1..500` -> newest audit entries.

### Event resumability (SSE and WebSocket)

Events have a monotonically increasing `seq` persisted in SQLite. Clients reconnect using `?since=<lastSeq>` or the `Last-Event-ID` header. The server returns backlog events with `seq > since` from durable storage (up to 10,000 per resume), falling back to the in-memory ring when persistence is unavailable. A fresh connection with no `since` receives the last 50 events.

**SSE** `GET /api/v1/events`:

```text
event: snapshot
data: {"type":"snapshot","sessions":[...],"events":[...],"interactions":[...],"cursor":42,"auth":{...}}

event: event
id: 43
data: {"seq":43,"ts_ms":...,"session_id":"...","kind":"ToolExecutionStarted","summary":"..."}
```

Lagged subscribers receive `event: resync`; device revocation ends the stream.

**WebSocket** `GET /api/v1/ws`:

```json
{"type":"snapshot","sessions":[],"events":[],"interactions":[],"cursor":42,"auth":{"device_id":"...","device_name":"Phone","local":false}}
{"type":"event","event":{"seq":43,"ts_ms":0,"session_id":"...","kind":"...","summary":"..."}}
{"type":"ping"}
{"type":"pong"}
{"type":"revoked"}
```

The server sends `{"type":"ping"}` every 15 seconds and replies `{"type":"pong"}` to client `{"type":"ping"}`. On revocation it sends `{"type":"revoked"}` and closes.

## Interactions (permissions, questions, plan approval)

Hook path (local only): `POST /api/v1/hooks/ingest?wait=1` blocks until the interaction is resolved, expires, or the session advances/stops/ends. Interactive hooks:

- `PermissionRequest` -> interaction kind `permission`. `PermissionRequest` hooks for `AskUserQuestion` or `ExitPlanMode` are ignored with `204` because those tools are handled by the exact `PreToolUse` path; this avoids duplicate raw-JSON permission interactions.
- `PreToolUse` with `tool_name` `AskUserQuestion` (valid `questions` array) -> interaction kind `question`, session state `WAITING_FOR_USER_INPUT`.
- `PreToolUse` with `tool_name` `ExitPlanMode` -> interaction kind `plan`, session state `WAITING_FOR_PLAN_APPROVAL`.

If resolved, the response body is the exact hook JSON for that event; if expired/cancelled, the response is `204` with no body so Claude Code falls back to its local flow. Duplicate hook payloads carrying `prompt_id`/`tool_use_id` return `{"ok":true,"duplicate":true,"seq":...}` without reapplying state. Hook field validation rejects oversized or control-character `session_id` (>128), `hook_event_name` (>64), `cwd`/`transcript_path` (>4096), non-local-absolute `transcript_path` (for example UNC, device, or relative paths), and non-identifier `tool_name` (>128 or chars outside `[A-Za-z0-9_.:-]`) with `400`.

Remote decision: `POST /api/v1/interactions/{id}/respond`

```json
{"action": "approve", "session_id": "<session-id>"}
{"action": "reject", "session_id": "<session-id>", "message": "Not on this branch"}
{"action": "revise", "session_id": "<session-id>", "message": "Add archive verification"}
{"action": "answer", "session_id": "<session-id>", "answers": {"Which framework?": "React", "Pick features": "Tests, Docs"}}
```

- Permission interactions: `approve` returns only `decision.behavior: "allow"` (no `updatedInput`, no `updatedPermissions`); `reject` returns `deny` with the optional message. `message` is forbidden on approve; `answers` is forbidden.
- Question interactions: only `action: "answer"` with `answers` is accepted. Keys must exactly match the stored `questions[].question` values; values are non-empty strings (or string arrays, normalized by joining with `", "`), up to 50 questions / 4000 characters per answer. The hook response is `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":{...original tool_input fields unchanged, "answers": {...}}}}`.
- Plan interactions: `approve` returns `PreToolUse` `permissionDecision: "allow"` with `updatedInput` echoing the original `tool_input`; `reject` returns `permissionDecision: "deny"` with `permissionDecisionReason` (message or default). `revise` is plan-only, requires non-empty `message`, resolves as rejected, and returns `deny` with that feedback as `permissionDecisionReason` so Claude can revise the plan. `updatedPermissions` is never added.
- Wrong session -> `403`; non-pending duplicate -> `409`; expired -> `410`. Incompatible action/message/answers for the interaction kind -> `400`.
- Expiry is enforced by waiter timeout, request checks, list/get, and a background ticker. Pending interactions are expired when `UserPromptSubmit`/`Stop`/`StopFailure`/`SessionEnd` advances or ends the session, so late approval returns `410` and the waiting hook gets `204`.
- If the backend restarts, persisted pending interactions become `EXPIRED` with an `interaction.expired_on_recovery` audit entry (the original hook connection is gone).

## Session creation and archiving

These endpoints are available on both listeners behind the normal auth rules. They require the configured `crc-uia` helper (Desktop open, unlocked, visible, supported version); missing helper returns `503 automation_unavailable`, helper failures return `502`.

- `GET /api/v1/projects` -> `{ "projects": [...] }` from the unique `New session in <project>` sidebar controls.
- `POST /api/v1/sessions` with `{ "project": "...", "prompt": "...", "client_request_id": "optional" }`:
  - Creates a new Desktop session by invoking the unique `New session in <project>` button, waiting for a new empty composer in that project, submitting the first prompt, and correlating the new session from `UserPromptSubmit` hooks (prompt match on a newly tracked session id).
  - Returns `201 { "status": "created", "creation_id": "...", "session": {...} }` when correlated; `202 { "status": "pending", "creation_id": "...", "detail": "..." }` when the helper times out/uncertain or hooks do not report the session within `prompt_confirm_timeout_ms` (never auto-retried). Definite helper failures return `502 automation_failed` and release the idempotency key.
  - `client_request_id` deduplicates retries and session creation requests are serialized so concurrent calls cannot click New session twice. Hooks must be active in the project for tracking/correlation.
- `POST /api/v1/sessions/{id}/archive`: archives the session in Claude Desktop via its unique `More options for <title>` → exact `Archive` menu item, marks it `archived`, persists the flag (migration `0004_session_archived.sql`), cancels pending interactions for that session, audits `session.archived`, and emits `SessionArchived`. Archived sessions are excluded from session lists, snapshots, and direct lookup; repeated archive returns `200`. If the session is already absent from the Claude Desktop sidebar, archiving still succeeds and marks it archived locally. Other helper failures leave the session unchanged.

## Prompts

`POST /api/v1/sessions/{id}/prompts`

```json
{"prompt": "Run the tests", "client_request_id": "optional-idempotency-key", "attachment_ids": ["optional-attachment-id"]}
```

- Validates non-empty prompt <= 100,000 characters and a non-closed tracked session. When `attachment_ids` is non-empty, an empty/whitespace prompt is accepted and defaults to `Please inspect the attached file(s).`; at most 5 attachment ids per prompt (repeated ids collapse after the 5-id cap). Each id must belong to the same session and be unexpired (`404 attachment_not_found` otherwise; more than 5 -> `400 invalid_attachment`).
- Attachments are delivered by appending a manifest to the final prompt text sent to Claude Desktop:
  ```text
  Attached files (local workstation paths):
  - report.txt (text/plain; charset=utf-8, 16 bytes): C:\path\to\data\uploads\<attachment-id>
  ```
  The final text (including the manifest) is stored in `PromptRecord.prompt`, and `PromptRecord.attachments` lists the `AttachmentInfo` metadata (persisted in SQLite via `prompts.attachments_json`, migration `0003_attachments.sql`). This does not use Desktop attachment UI automation: Claude Code reads the paths with its normal file tools and permission rules. Uploads are stored plaintext and expire after 7 days.
- Same session + `client_request_id` returns the existing record with `200` and `deduplicated: true`; it never resubmits.
- New submission returns `202`; delivery runs asynchronously and reports states:
  `QUEUED -> SENDING -> SUBMITTED -> CONFIRMED`, plus `FAILED` and `DELIVERY_UNCERTAIN`.
- Confirmation comes from a matching `UserPromptSubmit` hook. No confirmation within `prompt_confirm_timeout_ms` (default 15 s) marks the prompt `DELIVERY_UNCERTAIN`; uncertain prompts are never auto-resent.
- On backend restart, any non-terminal prompt becomes `DELIVERY_UNCERTAIN` with the reason `backend restarted before delivery was confirmed`.
- `GET /api/v1/sessions/{id}/prompts` and `GET /api/v1/prompts/{id}` return status.
- Delivery to Claude Desktop uses `crc-uia` under a serialized UI lock. The helper resolves the Desktop title from `<session-id>/custom-title.json` or transcript `custom-title` rows for the target `session_id` (hook-derived titles are only a fallback for an already-active session), verifies the unique Claude Desktop process/window, main app document (`<title> - Claude Code`), session header/folder/composer, and can select a unique matching non-active sidebar session under the matching project folder before revalidating and submitting. Locked workstations, minimized/hidden windows, unsupported Desktop versions, ambiguous controls/titles, and read failures fail closed; drafts are never overwritten. Diagnostics: `crc-uia self-check`, `crc-uia inspect`, `crc-uia resolve-session`, `crc-uia select-session`. See ADR 0002/0005/0006 for constraints.

## Notifications

Notification endpoints are available on both listeners behind the same auth rules as other session APIs:

- `GET /api/v1/notifications?limit=1..200` -> `{ "notifications": [NotificationRecord] }`, newest first. `NotificationRecord` includes `id`, `dedupe_key`, `session_id`, `interaction_id`, `kind`, `title`, `body`, `priority` (`min`/`low`/`default`/`high`/`urgent`), `tags`, `click_url`, `status` (`PENDING`/`SENT`/`FAILED`/`SUPPRESSED`), `attempts`, `error`, `reason`, `created_at`, `updated_at`.
- `GET /api/v1/notifications/settings` -> provider status plus delivery settings:
  ```json
  {
    "provider": "ntfy",
    "provider_configured": true,
    "enabled": true,
    "settings": {
      "enabled": true,
      "privacy_safe_content": true,
      "include_project_name": false,
      "quiet_hours_enabled": false,
      "quiet_hours_start_minutes": 1320,
      "quiet_hours_end_minutes": 420,
      "quiet_hours_bypass_urgent": true,
      "permission_reminder_ms": 60000
    },
    "sessions": {"<session-id>": {"muted": false, "reminders_enabled": true}}
  }
  ```
- `PUT /api/v1/notifications/settings` accepts any subset of the settings fields. Quiet-hours minutes are `0..1439`; `permission_reminder_ms` is `0..3600000` (`0` disables permission reminders). Provider URL/topic/credentials are workstation-only configuration and cannot be set through this API.
- `POST /api/v1/notifications/test` delivers a synthetic test notification. Returns `200 { "ok": true, "notification": {...} }`, `409` when no provider is configured, or `502` when provider delivery fails.
- `PUT /api/v1/sessions/{id}/notifications` with `{"muted": bool, "reminders_enabled": bool}` stores per-session preferences; returns `{ "session": {...} }`.

Behavior:

- Triggers: `PermissionRequested` (high priority, permission-needed click link + reminder timer), permission reminder (urgent, only while the interaction is still pending), `InteractionExpired`, `AssistantTurnCompleted`, `TaskCompleted`, `SessionFailed`, `SessionDisconnected`.
- Privacy-safe defaults: notification text never contains prompts, assistant responses, tool input, commands, or project paths unless explicitly disabled via workstation settings. A permission notification reads, for example, `Claude needs permission to use Bash.` Optional project-name inclusion is off by default.
- Quiet hours suppress non-urgent notifications with reason `quiet_hours`. Urgent permission reminders bypass quiet hours when `quiet_hours_bypass_urgent` is enabled. Other suppression reasons: `provider_not_configured`, `disabled`, `session_muted`, `reminders_disabled`.
- Delivery is written to a persisted outbox before sending. Failed provider calls retry up to `notification_max_attempts` with exponential backoff (`notification_retry_base_ms`), then remain `FAILED` with an audit entry `notification.failed`. Unsent `PENDING` rows are resumed after backend restart. The ntfy provider publishes JSON (`topic`, `title`, `message`, `priority`, `tags`, optional `click`/`actions`) to the configured server root.
- Deep links use `claude-remote-control://session/<percent-encoded session id>` with optional `?interaction=<percent-encoded interaction id>`. They are navigation hints only: the Android app still requires a paired device and fetches current server state; opening a link or notification action never authorizes an approval, prompt, or command.

## Health and persistence

`GET /api/v1/health` returns:

```json
{"status":"ok","service":"claude-remote-control","version":"0.0.1","api":"v1","database":"ok","uptime_ms":12345}
```

`database` is `ok`, `disabled` (in-memory tests/library use), or `unavailable` (503 degraded). SQLite runs with WAL, `synchronous=NORMAL`, a 5-second busy timeout, and embedded migration SQL from `crates/backend/migrations/` applied through a `schema_migrations` runner.
