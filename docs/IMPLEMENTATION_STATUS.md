# Implementation Status

Current step: **Step 6 — Notifications: complete, awaiting review.**

## Completed

### Steps 1–4

- **Step 1:** Rust event pipeline demo (`crc-hook` → `crc-backend` → SSE dashboard).
- **Step 2:** Feasibility probes (PermissionRequest allow/deny, transcript JSONL schema, UIA RawView), Gitleaks/privacy security foundation, repository Git hooks, community docs, CI/security workflows, ADRs 0001–0002.
- **Step 3:** Pairing/auth, blocking permission interactions, prompt pipeline with hook confirmation, `crc-uia` UI Automation helper, dashboard UI, live CLI/Desktop verification.
- **Step 4:** SQLite persistence + migration runner + crash recovery, config/OS dirs/tracing/graceful shutdown, audit log, pairing rate limiting, persisted hook dedupe, state transition checks, durable SSE backlog, WebSocket `/api/v1/ws`, OpenAPI contract, docs.

### Step 5 — Android application (Flutter)

- **Mobile project** (`mobile/`): Flutter 3.47.4 / Dart 3.13.3, application id `io.clauderemotecontrol.claude_remote_control`, minSdk 24, release v0.1.0.
- **Architecture:** `AppController` (ChangeNotifier) + `AppScope`; `ApiClient` REST/error mapping; `WebSocketRealtimeClient` snapshot/event/ping/pong/revoked with cursor resume and backoff; `SecureCredentialStore` (`flutter_secure_storage`) per-workstation tokens; `PreferencesStore` (`shared_preferences`) for workstations list/active profile, drafts, theme, notification preferences; multi-workstation profiles keyed by normalized URL with switch/remove + server revocation.
- **Screens:** pairing/onboarding; dashboard (connection banner, stats, pending callout, filter chips, session cards); approvals list; permission detail (full command/JSON/suggestions/expiry/reject explanation/high-risk confirm/busy guard); question form (single/multi/custom/free-text); session view (latest exchange Markdown + `re_highlight` syntax-highlighted code blocks, prompt delivery history with state badges, failed retry/uncertain resend confirmation, expandable activity events, multiline composer + per-session drafts); settings (diagnostics, paired devices + revoke, workstation profiles, unpair, theme System/Light/Dark, notification privacy/quiet-hours preferences, about).
- **Tests/tooling:** `flutter analyze` clean; `scripts/setup-android-signing.ps1`, `scripts/build-android.ps1`; CI `mobile` job (pinned `subosito/flutter-action` v2.24.0, analyze, test, debug APK build).

### Step 6 — Notifications

- **Backend engine** (`crates/backend/src/notifications.rs`, `migrations/0002_notifications.sql`): `NotificationProvider` trait with `NtfyProvider` (self-hosted ntfy `POST {url}/{topic}` JSON: title, message, priority 1–5, tags, click, actions; Bearer token preferred or HTTP Basic; URL/topic stripped from transport errors and never persisted) and `NoopNotificationProvider`.
- **Outbox and delivery:** persisted `notification_outbox` with unique `dedupe_key`, statuses `PENDING`/`SENT`/`FAILED`/`SUPPRESSED`, reasons (`provider_not_configured`, `disabled`, `session_muted`, `reminders_disabled`, `quiet_hours`), attempt counter/error, retries with exponential backoff (`notification_max_attempts` 1–10, `notification_retry_base_ms`), failed-delivery audit (`notification.failed`), and startup resumption of pending rows. Settings (`app_settings`) and per-session prefs (`session_notification_prefs`) persist in SQLite and reload on startup.
- **Triggers:** permission requested (high, click/action deep link to session + interaction, reminder timer), permission reminder (urgent while pending; cancelled on resolve/expire/mute), interaction expired (default), assistant turn completed (default, notes background tasks/crons), task completed (default), session failed (high), session disconnected (high). Recovery emits expired/disconnected notifications.
- **Privacy defaults:** privacy-safe text on by default (no prompts, assistant responses, tool input, commands, paths); project name off by default; optional explicit settings are persisted and editable via API/mobile. Quiet hours use local-time minutes, may wrap midnight; urgent permission reminders bypass quiet hours by default. Reminder delay `0` disables reminders.
- **APIs + contract:** `GET /api/v1/notifications?limit=1..200`, `GET/PUT /api/v1/notifications/settings`, `POST /api/v1/notifications/test` (409 unconfigured, 502 provider failure), `PUT /api/v1/sessions/{id}/notifications`; available on local and authenticated remote routers; OpenAPI schemas/operations + contract tests updated.
- **Config:** TOML/env for `notifications_enabled`, `ntfy_url`/`ntfy_topic`/`ntfy_token`/`ntfy_username`/`ntfy_password`, reminder delay, quiet hours, privacy-safe/project/urgent-bypass defaults, retry policy; templates, `.env.example`, and config/docs updated; validation errors for unknown keys, invalid minutes, attempt bounds, mismatched URL/topic, invalid topic/scheme/credentials in URL.
- **Mobile:** `ServerNotificationSettings`, `SessionNotificationPrefs`, notification API client methods; `AppController` syncs preferences to backend (PUT), loads provider status/settings/per-session prefs, sends test notification, surfaces `notificationSyncError`; Settings shows provider status, enabled state, Send test, sync error banner; session screen notification sheet (mute, reminders); deep links `claude-remote-control://session/<id>?interaction=<id>` parsed via `app_links` (`DeepLinkService`), Android manifest VIEW/BROWSABLE intent filter, navigation to session and pending permission screen, deep link carries no authority.
- **Tests:** 54 Rust tests (11 backend unit incl. notification validation/quiet hours/deep links + 1 automation + 6 hook flow + 3 OpenAPI contract + 12 Step 3 + 5 Step 4 + 6 Step 6 integration + 3 crc-hook unit + 7 crc-hook relay); 38 Flutter tests (models/URL/high-risk, deep-link parser, API client, controller incl. notification sync/test/unconfigured provider, widget flows incl. session notification sheet, settings send test, deep-link navigation).
- **Live verification:** temporary self-hosted ntfy v2.38.4 on loopback with `deny-all` auth and one synthetic private topic; unauthenticated GET/POST 403; backend configured via env reported `provider: "ntfy", provider_configured: true`; synthetic hook payloads + test endpoint produced ntfy messages with privacy-safe text, priority/tags, and deep links (interaction link on permission, plain session link on completion); outbox records `SENT`; temp processes/dirs removed.
- **Release build:** signed release APK rebuilt: `mobile/build/app/outputs/flutter-apk/app-release.apk`, 54.2 MB, SHA-256 `95B22FFCDCB4AB19F5F8C9344B997C93DD2AF05CA8E239286491B1F7903218D6`, `apksigner` APK Signature Scheme v2 verified.
- **Docs:** `docs/NOTIFICATIONS.md`, ADR 0005, API/configuration/architecture/threat model/Android/feasibility/security/README/changelog/AGENTS/plan updated.

## Verified commands

- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (54 tests) — pass.
- Flutter: `flutter analyze` — no issues; `flutter test` — 38 tests pass.
- Android: `scripts/build-android.ps1 -SkipTests` built signed APK; `apksigner verify` v2 true.
- Repository: `scripts/test-tooling.ps1` (15 checks) — OK; `scripts/security-check.ps1 -All -History` (133 publishable files + commit identities, 16 commits) — OK/no leaks; `cargo audit` (270 dependencies) — clean; `scripts/install-git-hooks.ps1` pre-commit staged scans — OK.
- Live ntfy probe: local temporary authenticated ntfy + backend; privacy-safe payloads and `SENT` outbox confirmed.

## Known limitations

- **Android background/screen-off notification delivery over Tailscale is NOT_TESTED** on a physical device (no authorized Android device attached; `adb devices` empty). The app does not embed a background push receiver: background alerts require an ntfy-compatible Android client (or UnifiedPush distributor + ntfy) subscribed to the same private authenticated topic. Live deep-link click-through from an ntfy notification has not been exercised on-device; parsing/navigation and the manifest intent filter are covered by tests. An offline/powered-off workstation cannot send any notification.
- Android release APK was built and signature-verified locally, but live on-device installation, launch, and real-Tailscale pairing were not executed. UI/state was verified with 38 automated tests using a fake HTTP backend/realtime transport. Use `scripts/build-android.ps1 -Install` (or `adb install -r`) once a device is connected.
- Full transcript history is not yet shown in the session view: the backend exposes latest exchange, prompts, and live events; incremental transcript reader endpoint is pending. Question submission depends on pending backend `AskUserQuestion` interaction support. Interrupt/close-session controls are hidden (no backend operation yet).
- Android manifest permits cleartext HTTP/WS for the Tailscale/WireGuard private-network model; optional HTTPS/WSS is future work.
- Backend limitations unchanged: loopback HTTP hook ingest (named pipe pending); SQLite/logs unencrypted at rest (including notification outbox/settings); rate-limit counters reset on restart; prompt submission active-session-only with title/project match; interactive Desktop hook validation/minimized/locked probes pending; notification delivery depends on an additional self-hosted ntfy service and its availability/credentials; quiet-hours evaluation uses workstation local time; ntfy client delivery/battery behavior depends on the chosen Android client.
- CI workflows (Rust, Flutter) still have not run on GitHub; Android CI debug build relies on hosted Flutter/Android SDK setup.
- Test sessions created during Step 3 live verification (`CRC desktop demo` and an earlier UIA probe session) remain in the local Claude Desktop sidebar for user removal.

## Next step priorities (Step 7)

1. Reliable session-ID ↔ Claude Desktop session mapping and non-active session selection; UI Automation version-aware self-checks, serialized operations, locked/minimized probes.
2. Interactive Desktop hook validation (`AskUserQuestion`, `ExitPlanMode`, permission round trips with project hooks).
3. Threat-model review, dependency/license policy (`cargo deny`), adversarial tests, permission-flow review.
