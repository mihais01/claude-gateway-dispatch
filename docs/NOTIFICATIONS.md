# Notifications

Claude Remote Control sends notifications for permission requests, unresolved-permission reminders, interaction expiry, completed assistant turns/tasks, and failed or disconnected sessions. Delivery uses a **self-hosted ntfy server** over an authenticated private topic; no Firebase or external push account is used.

## Privacy and security model

- **Privacy-safe by default.** Notification text never includes prompts, assistant responses, tool input, commands, file paths, or project names unless you explicitly change settings. A permission notification looks like `Permission needed` / `Claude needs permission to use Bash.`
- **Notification links carry no authority.** Deep links have the form `claude-remote-control://session/<session-id>?interaction=<interaction-id>`. They only open the Android app to a session (and pending permission screen where applicable). The app must still be paired and authenticated, and it reads current server state. Notification actions cannot approve, reject, answer, or submit a prompt.
- **Credentials stay on the workstation.** `ntfy_token` (preferred) or `ntfy_username`/`ntfy_password` are read from config/env only, never returned by the API, and never persisted in SQLite. Use a private/authenticated topic; do not use a public topic without auth.
- **Transport:** the backend posts JSON to the `ntfy_url` server root with `topic`, `title`, `message`, `priority`, `tags`, and optional `click`/`actions` (ntfy's JSON publish format). Use HTTPS (with a valid certificate) or a private-network address reachable from the workstation. Errors strip the URL/topic before logging/persisting.
- **Local outbox:** notification metadata and delivery status are stored in SQLite (`notification_outbox`). SQLite is not encrypted at rest in this pre-release build.

## Configure ntfy and the workstation

1. Run a self-hosted ntfy server on loopback, a private network, or behind an authenticating reverse proxy over HTTPS. Disable anonymous access (for example `auth-default-access: deny-all`) and grant the workstation user publish (write) access to a dedicated topic. Grant the phone's ntfy client read access (or use a separate subscriber credential).
2. Configure the backend with a topic and token/password. Keep real values out of Git:

```toml
# %APPDATA%\claude-remote-control\config.toml (or --config <path>, or environment)
ntfy_url = "https://ntfy.example.invalid"
ntfy_topic = "crc-example-topic"
# Prefer a token; alternatively ntfy_username + ntfy_password.
# ntfy_token = "<token>"
```

Or via environment variables (see [.env.example](../.env.example)): `CRC_NTFY_URL`, `CRC_NTFY_TOPIC`, `CRC_NTFY_TOKEN` (or `CRC_NTFY_USERNAME`/`CRC_NTFY_PASSWORD`), plus optional defaults such as `CRC_NOTIFICATION_REMINDER_MS`, `CRC_NOTIFICATION_QUIET_HOURS_ENABLED`, `CRC_NOTIFICATION_QUIET_START_MINUTES`, `CRC_NOTIFICATION_QUIET_END_MINUTES`, `CRC_NOTIFICATION_PRIVACY_SAFE_CONTENT`, `CRC_NOTIFICATION_INCLUDE_PROJECT_NAME`, `CRC_NOTIFICATION_BYPASS_URGENT`, `CRC_NOTIFICATION_MAX_ATTEMPTS`, `CRC_NOTIFICATION_RETRY_BASE_MS`. URL and topic must be configured together; topic names are 1–64 characters of letters, digits, `_`, or `-`.

3. Start the backend. `GET /api/v1/notifications/settings` (after pairing) reports `provider` (`"ntfy"` or `"none"`), `provider_configured`, effective `enabled`, settings, and per-session preferences. With no URL/topic configured, notifications are recorded as `SUPPRESSED` with reason `provider_not_configured`.
4. In the Android app **Settings → Notifications**, configure preferences and press **Send test**. A successful test returns `200` and records a `SENT` outbox entry; `409` means no provider is configured; `502` means the provider POST failed.

## Delivery behavior

- **Triggers:** `permission_required` (high, with click/action link to the interaction), permission reminder (urgent, after `notification_reminder_ms` while still pending), `interaction_expired` (default), `turn_completed` (default), `task_completed` (default), `session_failed` (high), `session_disconnected` (high).
- **Deduplication:** every candidate has a unique `dedupe_key`; duplicates do not produce a second notification.
- **Suppression reasons:** `provider_not_configured`, `disabled`, `session_muted`, `reminders_disabled`, `quiet_hours`. Quiet hours suppress non-urgent notifications instead of delaying them. Urgent reminders bypass quiet hours when `quiet_hours_bypass_urgent` is enabled.
- **Reminders:** permission reminders are scheduled per pending interaction and cancelled on resolve, expiry, or session mute. Setting `permission_reminder_ms` to `0` disables them (valid range `0..3600000`, default `60000`).
- **Retries:** failed provider calls retry up to `notification_max_attempts` (`1..10`, default `3`) with backoff based on `notification_retry_base_ms`, then become `FAILED` and write a `notification.failed` audit entry. `PENDING` rows are resumed after backend restart.
- **Per-session prefs:** `PUT /api/v1/sessions/{id}/notifications` (`muted`, `reminders_enabled`) and the session screen's notification sheet toggle session mute and reminders.
- **Outbox inspection:** `GET /api/v1/notifications?limit=1..200` returns recent records with status, attempts, error, and reason.

## Receiving notifications on Android

The app itself maintains a foreground WebSocket while open. For alerts while the app is backgrounded or the screen is off, install the official ntfy Android client (`io.heckel.ntfy`, open source, from F-Droid, Google Play, or the `binwiederhier/ntfy-android` GitHub releases) and subscribe it to the same private authenticated topic.

Setup used and verified against a self-hosted ntfy server:

1. Install the ntfy client and allow notifications when prompted.
2. Accept the battery-optimization exemption when prompted (or enable it in Android settings) so the client's foreground subscription service keeps running with the screen off. Battery impact depends on the client; the Claude Remote Control app itself does not run a background socket service.
3. In the ntfy client open **Settings → Manage users → Add new user:** enter the service URL (for example `http://<private-host>:2586`), username, and password (the workstation's ntfy subscriber credentials).
4. On the Subscribed topics screen tap **+**, enter the topic name, enable **Use another server**, enter the same service URL, and subscribe. The topic detail screen should show `<host>:<port>/<topic>`.
5. Tap a notification to open its `click` deep link, which launches the paired Claude Remote Control app at the session and pending permission. The manifest declares the `claude-remote-control` scheme/host/session intent filter.

The backend must publish to the ntfy server root with `topic` in the JSON body (the provider does this); posting JSON to `/{topic}` makes ntfy treat the body as plain text, so title, priority, tags, and click/actions are lost.

**Validation status:** verified on a OnePlus Open (`CPH2551`, Android 17 / API 37) over Tailscale with a temporary ntfy v2.38.4 server and the official ntfy Android client v1.25.2 (F-Droid release, temporary install, then uninstalled):

- App backgrounded: permission and urgent-reminder notifications appeared in the Android shade with expected title/body/priority channel and action; tapping opened the pending permission screen.
- Screen off (`mWakefulness=Asleep`): the ntfy foreground service stayed alive, both notifications were posted while asleep, visible on the lock screen, and tapping after unlock opened the pending permission screen.
- Notification text remained privacy-safe; outbox showed `SENT`. Temporary services, credentials, and client were removed.
- Still untested: other Android versions/OEM battery policies, UnifiedPush distributors, provider outage against a real server (covered by automated retry tests), and long-duration battery behavior. Because the backend is the notification producer, a powered-off or offline workstation cannot detect or notify about anything; an independent monitor on another always-on device would be needed for that case (not implemented).

## Operations and troubleshooting

- `Send test` fails with 409: set `ntfy_url` and `ntfy_topic` on the workstation and restart the backend.
- Outbox shows `FAILED`: inspect the `error` (HTTP status/body preview or transport failure). Verify topic permissions and credentials; errors intentionally omit the configured URL/topic.
- No notification during quiet hours: expected for non-urgent kinds; check `GET /api/v1/notifications` for `SUPPRESSED` with reason `quiet_hours`.
- No permission reminder: confirm `permission_reminder_ms > 0`, the interaction is still pending, and the session is not muted.
- Changing notification content settings does not alter already-sent messages; they apply to new notifications.
