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
| Log file | `<log dir>\crc-backend.YYYY-MM-DD.log` (daily rolling) | same |

The backend creates data/log directories as needed. Config file lookup order: `--config <path>`, then `CRC_CONFIG_PATH`, then `<config dir>/config.toml` if it exists. Unknown keys in the TOML file are rejected.

## TOML keys

| Key | Default | Meaning |
|---|---|---|
| `bind_local` | `127.0.0.1:8787` | Local listener address (dashboard, hooks, pairing challenges, local admin). Keep loopback. |
| `bind_remote` | unset | Optional private-interface listener (e.g. Tailscale address). Requires device auth. Never bind a public interface. |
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

Hook relay (`crc-hook`) environment: `CRC_BACKEND_URL` (default `http://127.0.0.1:8787`), `CRC_HOOK_INTERACTIVE=0` to disable blocking permission waits, `CRC_INTERACTION_TIMEOUT_MS` (must exceed backend `interaction_ttl_ms` for clean expiry responses), `CRC_HOOK_DEBUG=1`.

## Database and retention

- SQLite schema is created by embedded migration SQL in `crates/backend/migrations/` applied through a `schema_migrations` table (no compile-time macros).
- Tables: `schema_migrations`, `devices`, `pairing_challenges`, `sessions`, `events`, `interactions`, `prompts`, `audit_log`, `hook_dedupe`.
- Journal mode WAL, `synchronous=NORMAL`, `busy_timeout=5s`, up to 5 connections.
- Recovery on startup:
  - pending interactions -> `EXPIRED` (audit `interaction.expired_on_recovery`);
  - non-terminal prompts (`QUEUED`/`SENDING`/`SUBMITTED`) -> `DELIVERY_UNCERTAIN` (audit `prompt.delivery_uncertain_on_recovery`); never auto-resent;
  - active sessions (`STARTING`/`RUNNING`/`WAITING_*`) -> `DISCONNECTED` (audit `session.disconnected_on_recovery`) until new hook activity.
- Expired pairing challenges are removed on startup and when new challenges are created. Hook dedupe keys older than 10 minutes are pruned.

## Secrets

No secrets belong in config templates or environment files in the repository. Device tokens are randomly generated during pairing and only their SHA-256 hashes are stored in SQLite. `.env` is gitignored; use `.env.example` only as a template for local development overrides.
