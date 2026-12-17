# Configuration

Configuration precedence for the backend is:

```text
compiled defaults  <  TOML config file  <  environment variables  <  CLI arguments (--config path selection)
```

Reference templates: [config/default.toml](../config/default.toml) and [config/example.toml](../config/example.toml). Never commit a filled-in config containing real addresses, paths, or secrets; `.gitignore` excludes `/config/local.toml`.

## Locations (OS conventions)

| Item | Windows default | Fallback (non-Windows/XDG) |
|---|---|---|
| Config dir | `%APPDATA%\claude-remote-control` | `$XDG_CONFIG_HOME/claude-remote-control` or `~/.config/claude-remote-control` |
| Data dir | `%LOCALAPPDATA%\claude-remote-control\data` | `$XDG_DATA_HOME/claude-remote-control` or `~/.local/share/claude-remote-control` |
| Log dir | `%LOCALAPPDATA%\claude-remote-control\logs` | `$XDG_STATE_HOME/claude-remote-control/logs` or `~/.local/state/claude-remote-control/logs` |
| Database | `<data dir>\claude-remote-control.sqlite3` | `<data dir>/claude-remote-control.sqlite3` |
| Uploads dir | `<data dir>\uploads` | `<data dir>/uploads` |
| Log file | `<log dir>\crc-backend.YYYY-MM-DD.log` (daily rolling) | same |

The backend creates data/log directories as needed. Config file lookup order: `--config <path>`, then `CRC_CONFIG_PATH`, then `<config dir>/config.toml` if it exists. Unknown keys in the TOML file are rejected.

The uploads directory is derived from `data_dir` (`<data_dir>/uploads`; no separate TOML key) and is created on first upload. Phone attachments are stored there as UUID-named blobs plus sidecar JSON metadata, sanitized filenames, 25 MiB per file, up to 5 attachment IDs per prompt, and a 7-day TTL removed by the periodic retention cleanup. Stored uploads are plaintext; do not point `data_dir` at a shared or untrusted location.

## TOML keys

| Key | Default | Meaning |
|---|---|---|
| `bind_local` | `127.0.0.1:8787` | Local listener address (dashboard, hooks, pairing challenges, local admin). Must be a loopback IP:port (`127.0.0.0/8` or `::1`); non-loopback/hostname values are rejected at startup. |
| `bind_remote` | unset | Optional private-interface listener (e.g. Tailscale address). Must be a specific IP:port (wildcard `0.0.0.0`/`[::]` rejected). Requires device auth. Never bind a public interface. |
| `data_dir` | OS data dir | Directory for the database and runtime data. |
| `log_dir` | OS log dir | Directory for rolling log files. |
| `database_path` | `<data_dir>/claude-remote-control.sqlite3` | SQLite file path; relative values resolve against `data_dir`. |
| `log_level` | `info` | Tracing filter (e.g. `info`, `debug`, `crc_backend=debug`). |
| `uia_command` | sibling `crc-uia(.exe)` | Path to the Windows UI Automation helper used for prompt submission. |
| `interaction_ttl_ms` | `120000` | Permission interaction lifetime before expiry/local fallback. |
| `pairing_ttl_ms` | `300000` | Pairing code lifetime. |
| `prompt_confirm_timeout_ms` | `15000` | Time to wait for `UserPromptSubmit` confirmation before `DELIVERY_UNCERTAIN`. |
| `automation_submit_timeout_ms` | `20000` | Timeout for invoking the UI Automation helper. |
| `event_retention_days` | `30` | Events older than this are pruned (startup and every 6 hours). `0` disables event pruning. |
| `pairing_rate_limit_attempts` | `10` | Failed pairing completions allowed per IP per window; `0` disables per-IP limit. |
| `pairing_rate_limit_window_ms` | `300000` | Rolling failure window for rate limiting. |
| `pairing_global_rate_limit_attempts` | `100` | Global failed pairing attempts per window across IPs. |
| `notifications_enabled` | `true` | Default enabled state for notification delivery (also persisted/updated via API). Provider must be configured separately. |
| `ntfy_url` | unset | Base URL of a self-hosted ntfy server (`http://` or `https://`); must include host and no embedded credentials. Required together with `ntfy_topic`. |
| `ntfy_topic` | unset | ntfy topic name, 1–64 characters of letters, digits, `_`, or `-`. Use a private/authenticated topic. |
| `ntfy_token` | unset | Optional ntfy access token (Bearer auth, preferred). Keep in env or an untracked local config. |
| `ntfy_username` / `ntfy_password` | unset | Optional HTTP Basic credentials when no token is set. Never commit real values. |
| `notification_reminder_ms` | `60000` | Delay before an urgent reminder for an unresolved permission request; `0` disables reminders (max `3600000`). |
| `notification_quiet_hours_enabled` | `false` | Default quiet-hours state (also persisted/updated via API). |
| `notification_quiet_hours_start_minutes` | `1320` | Quiet hours start, minutes since local midnight (`0..1439`). |
| `notification_quiet_hours_end_minutes` | `420` | Quiet hours end, minutes since local midnight (`0..1439`). Window may wrap midnight. |
| `notification_privacy_safe_content` | `true` | Default privacy-safe content (no prompts, responses, tool input, commands). |
| `notification_include_project_name` | `false` | Default for including project names in notification text. |
| `notification_quiet_hours_bypass_urgent` | `true` | Default for allowing urgent permission reminders during quiet hours. |
| `notification_max_attempts` | `3` | Delivery attempts before an outbox row becomes `FAILED` (`1..10`). |
| `notification_retry_base_ms` | `1000` | Base delay for exponential delivery retry backoff (capped at 10 s per wait). |

## Environment overrides

| Variable | Overrides |
|---|---|
| `CRC_CONFIG_PATH` | Config file path |
| `CRC_BIND_LOCAL` | `bind_local` |
| `CRC_BIND_REMOTE` | `bind_remote` (empty disables remote listener) |
| `CRC_DATA_DIR` | `data_dir` |
| `CRC_LOG_DIR` | `log_dir` |
| `CRC_DATABASE_PATH` | `database_path` |
| `CRC_LOG_LEVEL` | `log_level` |
| `CRC_UIA_COMMAND` | `uia_command` |
| `CRC_INTERACTION_TTL_MS` | `interaction_ttl_ms` |
| `CRC_PAIRING_TTL_MS` | `pairing_ttl_ms` |
| `CRC_PROMPT_CONFIRM_TIMEOUT_MS` | `prompt_confirm_timeout_ms` |
| `CRC_PROMPT_SUBMIT_TIMEOUT_MS` | `automation_submit_timeout_ms` |
| `CRC_EVENT_RETENTION_DAYS` | `event_retention_days` |
| `CRC_PAIRING_RATE_LIMIT_ATTEMPTS` | `pairing_rate_limit_attempts` |
| `CRC_PAIRING_RATE_LIMIT_WINDOW_MS` | `pairing_rate_limit_window_ms` |
| `CRC_PAIRING_GLOBAL_RATE_LIMIT_ATTEMPTS` | `pairing_global_rate_limit_attempts` |
| `CRC_NOTIFICATIONS_ENABLED` | `notifications_enabled` |
| `CRC_NTFY_URL` | `ntfy_url` |
| `CRC_NTFY_TOPIC` | `ntfy_topic` |
| `CRC_NTFY_TOKEN` | `ntfy_token` |
| `CRC_NTFY_USERNAME` | `ntfy_username` |
| `CRC_NTFY_PASSWORD` | `ntfy_password` |
| `CRC_NOTIFICATION_REMINDER_MS` | `notification_reminder_ms` |
| `CRC_NOTIFICATION_QUIET_HOURS_ENABLED` | `notification_quiet_hours_enabled` |
| `CRC_NOTIFICATION_QUIET_START_MINUTES` | `notification_quiet_hours_start_minutes` |
| `CRC_NOTIFICATION_QUIET_END_MINUTES` | `notification_quiet_hours_end_minutes` |
| `CRC_NOTIFICATION_PRIVACY_SAFE_CONTENT` | `notification_privacy_safe_content` |
| `CRC_NOTIFICATION_INCLUDE_PROJECT_NAME` | `notification_include_project_name` |
| `CRC_NOTIFICATION_BYPASS_URGENT` | `notification_quiet_hours_bypass_urgent` |
| `CRC_NOTIFICATION_MAX_ATTEMPTS` | `notification_max_attempts` |
| `CRC_NOTIFICATION_RETRY_BASE_MS` | `notification_retry_base_ms` |

Hook relay (`crc-hook`) environment: `CRC_BACKEND_URL` (default `http://127.0.0.1:8787`), `CRC_HOOK_INTERACTIVE=0` to disable blocking permission/question/plan waits, `CRC_INTERACTION_TIMEOUT_MS` (must exceed backend `interaction_ttl_ms` for clean expiry responses), `CRC_HOOK_DEBUG=1`.

Browser requests carrying an `Origin` header must match the request `Host` on both listeners (cross-origin returns `403 forbidden_origin`); native/mobile/curl clients without `Origin` are unaffected. Dependency policy (`cargo deny`) is documented in [DEPENDENCIES.md](DEPENDENCIES.md).

## Database and retention

- SQLite schema is created by embedded migration SQL in `crates/backend/migrations/` applied through a `schema_migrations` table (no compile-time macros).
- Tables: `schema_migrations`, `devices`, `pairing_challenges`, `sessions`, `events`, `interactions`, `prompts`, `audit_log`, `hook_dedupe`, `app_settings`, `session_notification_prefs`, `notification_outbox` (migrations `0001_initial.sql`/`0002_notifications.sql`); `prompts.attachments_json` stores per-prompt attachment metadata (migration `0003_attachments.sql`).
- Journal mode WAL, `synchronous=NORMAL`, `busy_timeout=5s`, up to 5 connections.
- Recovery on startup:
  - pending interactions -> `EXPIRED` (audit `interaction.expired_on_recovery`);
  - non-terminal prompts (`QUEUED`/`SENDING`/`SUBMITTED`) -> `DELIVERY_UNCERTAIN` (audit `prompt.delivery_uncertain_on_recovery`); never auto-resent;
  - active sessions (`STARTING`/`RUNNING`/`WAITING_*`) -> `DISCONNECTED` (audit `session.disconnected_on_recovery`) until new hook activity;
  - persisted notification settings and per-session preferences are reloaded; unsent `PENDING` outbox rows are resumed (bounded attempts per row); recovery events may enqueue `interaction_expired`/`session_disconnected` notifications.
- Expired pairing challenges are removed on startup and when new challenges are created. Hook dedupe keys older than 10 minutes and old notification outbox rows (bounded retention) are pruned. Expired upload blobs/sidecars older than the 7-day TTL are removed by the periodic retention loop (and can be cleaned with `cleanup_expired_attachments` in tests/library use).

## Secrets

No secrets belong in config templates or environment files in the repository. Device tokens are randomly generated during pairing and only their SHA-256 hashes are stored in SQLite. `.env` is gitignored; use `.env.example` only as a template for local development overrides. ntfy tokens/passwords are read from the config file or environment only, are never returned by the API, and are not persisted in SQLite; use a private/authenticated ntfy topic and prefer `ntfy_token` over basic auth. Notification transport errors strip the ntfy URL/topic before being stored in outbox errors or logs.
