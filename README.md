# Claude Remote Control

Monitor and control Claude Code sessions running in the official Claude Desktop app on Windows from an Android phone, over a private network.

> **Status: Step 6 complete (notifications).** The repository contains the SQLite-persisted Rust backend (pairing/auth, remote permission approval, prompt submission via `crc-uia`, audit, rate limiting, OpenAPI, resumable SSE/WebSocket, self-hosted ntfy notification provider with outbox/retries/quiet hours/reminders/privacy-safe content/deep links) and a Flutter Android app with pairing, dashboard, approvals, question UI, session view, prompt delivery/drafts, notification settings sync/test delivery, deep links, secure credential storage, and a signed release APK build. Step 6 was additionally verified on a physical Android 17 phone over Tailscale, including background and screen-off ntfy notifications with deep-link tap-through. Installer/startup, transcript reader/Desktop hardening, and release automation are planned in later steps. See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md), [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md), [docs/ANDROID.md](docs/ANDROID.md), and [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).

This is an independent open-source project. It is not affiliated with, endorsed by, or supported by Anthropic.

## What works now (Step 6)

```text
Claude Code hooks ──► crc-hook ──► local-only ingest ──► crc-backend ──► SSE / REST
                       (blocking PermissionRequest wait)      │
                                                              ├──► paired device dashboard (phone/PC)
                                                              └──► crc-uia (Windows UI Automation)
                                                                     └──► active Claude Desktop session
```

- **Device pairing and auth:** pairing challenges are generated only on the loopback listener, are single-use and short-lived, and complete on the remote listener with a device name. Devices receive a bearer token plus an HttpOnly `SameSite=Strict` cookie; only a SHA-256 token hash is stored server-side. Devices can be listed and revoked locally (or self-revoked); revocation invalidates tokens and closes active SSE streams.
- **Remote permission approval:** `PermissionRequest` hooks block on the backend while a pending interaction waits. The dashboard shows tool name, command/input, permission suggestions, session, interaction ID, and expiry. Approve once returns the exact `decision.behavior: "allow"` hook JSON; reject returns `deny` with an optional explanation. Duplicate, expired, and cross-session responses are rejected. Backend loss, timeout, expiry, or unexpected responses make `crc-hook` exit silently so Claude Code falls back to its normal local prompt — it never auto-approves. Persistent permission changes are not offered.
- **Remote prompt submission:** paired devices can submit prompts to a tracked session with delivery states (`QUEUED`, `SENDING`, `SUBMITTED`, `CONFIRMED`, `FAILED`, `DELIVERY_UNCERTAIN`), `client_request_id` idempotency, and no automatic resend on uncertain delivery. `crc-uia` verifies the active Claude Desktop session's title and project against the target, refuses to overwrite a non-empty local draft, sets the composer through UI Automation `ValuePattern`, invokes the Send button, and verifies the composer cleared. Confirmation arrives through the `UserPromptSubmit` hook; missing confirmation becomes `DELIVERY_UNCERTAIN`.
- **Live dashboard:** responsive dark/light web UI used by both the local workstation and paired remote devices (pairing screen, pending permission cards, session cards with prompt composer/drafts, prompt states, pairing-code panel with device revocation, live event feed).
- **Persistence and recovery:** SQLite via SQLx with embedded migrations. Devices, pairing challenges, sessions, events, interactions, prompts, audit entries, and hook dedupe keys survive restart. On startup: pending interactions become `EXPIRED`, unsettled prompts become `DELIVERY_UNCERTAIN` (never auto-resent), and active sessions become `DISCONNECTED` until new hook activity; recovery events and audit entries are written.
- **Configuration and operations:** defaults < TOML config file (`--config` / `CRC_CONFIG_PATH` / OS config dir) < environment overrides; OS-convention data/log directories (`%LOCALAPPDATA%\claude-remote-control\{data,logs}` on Windows); daily rolling tracing logs; graceful shutdown; configurable event retention pruning; `/api/v1/health` reports database status and uptime.
- **Event cursors:** SSE (`/api/v1/events`) and WebSocket (`/api/v1/ws`) resume with `?since=<seq>` / `Last-Event-ID` from durable SQLite history beyond the in-memory ring; WebSocket supports ping/pong and closes on device revocation.
- **Security/ops controls:** pairing attempts are rate limited per IP and globally (429 + `Retry-After`); audit log records pairing, device, interaction, and prompt actions (`GET /api/v1/audit`); hook payload dedupe using strong identifiers (`prompt_id`/`tool_use_id`) is persisted; session state transitions are checked against an explicit graph.
- **Notifications (Step 6):** self-hosted ntfy provider abstraction (Bearer token or Basic auth; private/authenticated topics) with persisted outbox, retries, and restart resumption. Triggers include permission requests (with optional urgent reminders), interaction expiry, completed turns/tasks, and failed/disconnected sessions. Privacy-safe text is the default (no prompts, responses, tool input, commands, or project paths); quiet hours suppress non-urgent alerts while urgent permission reminders can bypass; per-session mute/reminders preferences sync from the app. Notifications link to `claude-remote-control://session/<id>?interaction=<id>`, which carries no authority. Configure via `ntfy_url` + `ntfy_topic` and verify with Settings → Send test. See [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md).

## Android app (Step 5)

See [docs/ANDROID.md](docs/ANDROID.md) for features, requirements (Android 7.0+), signing, installation, and limitations.

```powershell
pwsh -File scripts/setup-android-signing.ps1   # one-time local keystore outside the repo
pwsh -File scripts/build-android.ps1            # analyze, test, build release APK
pwsh -File scripts/build-android.ps1 -Install   # + adb install -r when a device is connected
```

The app pairs with the workstation URL and single-use pairing code, stores device tokens in Android Keystore-backed secure storage, resumes WebSocket cursors after reconnect, keeps approvals/drafts during outages, shows prompt delivery states (`QUEUED`…`CONFIRMED`/`FAILED`/`DELIVERY_UNCERTAIN`), syncs notification preferences, sends a test notification, and handles deep links into sessions and pending permissions. Push alerts are delivered through a self-hosted ntfy server to an ntfy-compatible receiving client; background and screen-off delivery plus notification tap-through were verified on a OnePlus Open (Android 17) with the official ntfy Android client (see [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md)).

## Demo (Windows, PowerShell 7)

```powershell
pwsh -File scripts/demo.ps1
```

The script builds the workspace, starts `crc-backend` on loopback and Tailscale, creates a synthetic project under `%TEMP%\crc-demo\crc-permission-demo` with project-scoped hooks, prints a single-use pairing code, and runs a harmless Claude Code session that requests permission to run a Bash command.

- Open the dashboard on the PC (`http://127.0.0.1:8787/`) or pair your phone at the printed Tailscale URL with the printed code.
- Approve or reject the pending permission from the dashboard. Approving creates `permission-demo.txt`; rejecting leaves it absent and reports the rejection message to Claude.
- For an automated smoke run: `pwsh -File scripts/demo.ps1 -AutoDecision approve` or `reject`.
- Use `-LoopbackOnly` or `-SkipClaude` as needed.

Stop the backend with the command the script prints.

### Remote prompt submission demo

Prompt submission requires a Claude Desktop Code session that (a) is the active/foreground session, and (b) is tracked by the backend through project hooks. In Step 3 hook installation is project-scoped/manual (the installer arrives in a later step). For example, configure hooks for a project you open in Claude Desktop, start a session there, then submit a prompt from the paired dashboard or API:

```powershell
# with the backend running and paired token in $env:CRC_TOKEN
Invoke-RestMethod -Method Post -Uri 'http://127.0.0.1:8787/api/v1/sessions/<session-id>/prompts' `
  -ContentType 'application/json' `
  -Body (@{ prompt = 'Reply with exactly: remote-ok. Do not use tools.'; client_request_id = 'demo-1' } | ConvertTo-Json)
```

`crc-uia inspect` prints the active Claude Desktop session title, project folder, and composer state for diagnostics.

See [docs/API.md](docs/API.md) and [docs/openapi.yaml](docs/openapi.yaml) for the REST/SSE/WebSocket contract, and [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for config keys, environment variables, and OS directory layout. Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Security boundary

- **Local listener** (`127.0.0.1`): hook ingestion (loopback peer checked), local dashboard/API, pairing challenge creation, device administration. No remote network exposure.
- **Remote listener** (Tailscale address, authenticated): public dashboard shell, `/api/v1/health`, `/api/v1/pair/complete`; every session, interaction, prompt, notification, device, and SSE/WS endpoint requires a valid device bearer token or cookie. Hook ingestion is not exposed.
- **Notification provider (ntfy):** only privacy-safe metadata is sent by default; provider credentials never leave the workstation config/env; notification links/actions carry no authority and cannot approve, reject, or submit prompts. Use an authenticated private ntfy topic over HTTPS or your private network; never expose the ntfy topic publicly without auth.
- State is persisted in a local SQLite database under the OS data directory (unencrypted at rest; protect via OS account/permissions) and logs under the OS log directory. Do not port-forward or expose the remote listener beyond loopback/Tailscale. See [SECURITY.md](SECURITY.md) and [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md).

## Verified protocol findings

- `PermissionRequest` allow/deny responses verified against Claude Code; Step 3 additionally verified the full blocking loop: a real Claude Code session paused on `crc-hook`, was approved/rejected through the authenticated remote API, and executed or skipped the command accordingly.
- Windows UI Automation `RawView` exposes Claude Desktop's Chromium/Electron accessibility tree with semantic roles/names. `crc-uia` was verified against a live Claude Desktop session: it submitted a prompt into the active session, the assistant response appeared in the transcript, wrong-title/wrong-project targets were refused, and a non-empty local composer draft was preserved and refused.
- Question answering (`AskUserQuestion`) and plan approval (`ExitPlanMode`) remain documented-protocol/runtime-string verified but not yet empirically exercised in an interactive Desktop session.
- Details, versions, and unknowns: [docs/FEASIBILITY.md](docs/FEASIBILITY.md) and [docs/decisions/](docs/decisions/).

## Repository layout

```text
crates/backend/             Rust backend: hooks, interactions, auth/pairing, prompts, SQLite store, config, SSE/WS, dashboard
crates/claude-hooks/        crc-hook: fast hook relay + blocking PermissionRequest decision relay
crates/windows-automation/  crc-uia: Windows UI Automation submit/inspect helper
mobile/                     Flutter Android application, tests, Android build/signing config
scripts/                    Demo, Android build/signing, security/privacy checks, hooks installer, Gitleaks installer, tooling tests
.githooks/                  Repository-owned pre-commit, commit-msg, pre-push hooks
config/                     Default and example TOML configuration templates
docs/                       Feasibility, plan, status, threat model, decisions, API, architecture, config
.github/                    CI/security workflows, issue and PR templates, Dependabot
```

## Development

```powershell
pwsh -File scripts/install-git-hooks.ps1
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
cd mobile; flutter pub get; flutter analyze; flutter test; cd ..
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines and [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for the roadmap.

## License

MIT. See [LICENSE](LICENSE).
