# Implementation Status

Current step: **Step 7 — Windows integration hardening and security hardening: complete, awaiting review.**

## Completed

### Steps 1–4

- **Step 1:** Rust event pipeline demo (`crc-hook` → `crc-backend` → SSE dashboard).
- **Step 2:** Feasibility probes (PermissionRequest allow/deny, transcript JSONL schema, UIA RawView), Gitleaks/privacy security foundation, repository Git hooks, community docs, CI/security workflows, ADRs 0001–0002.
- **Step 3:** Pairing/auth, blocking permission interactions, prompt pipeline with hook confirmation, `crc-uia` UI Automation helper, dashboard UI, live CLI/Desktop verification.
- **Step 4:** SQLite persistence + migration runner + crash recovery, config/OS dirs/tracing/graceful shutdown, audit log, pairing rate limiting, persisted hook dedupe, state transition checks, durable SSE backlog, WebSocket `/api/v1/ws`, OpenAPI contract, docs.

### Steps 5–6

- **Step 5:** Flutter Android app (`mobile/`) with pairing, dashboard, approvals, question UI, session view/prompt states, drafts, settings, secure storage, multi-workstation profiles, signed release APK and CI job.
- **Step 6:** Self-hosted ntfy notification provider + persisted outbox/retries/quiet hours/reminders/privacy-safe content/settings/APIs; Flutter notification sync/test/per-session prefs/deep links; verified on physical OnePlus Open (Android 17) over Tailscale including background and screen-off delivery/click-through.

### Step 7 — Windows integration and security hardening

- **UIA/Desktop session hardening** (`crates/windows-automation/src/main.rs`, `crates/backend/src/automation.rs`, `prompts.rs`):
  - Session title resolution from `<session-id>/custom-title.json` or session-filtered transcript `custom-title` rows; hook-derived title is fallback only for an already-active session and is rejected for non-active selection.
  - Unique Claude Desktop process (`claude.exe` under WindowsApps/Claude-3p paths) and window requirement; main-app document scoped by `RootWebArea` + `<title> - Claude Code`; unique header/folder/composer/Send controls; header/document title agreement; embedded-browser `Send` excluded.
  - Non-active sidebar lookup/selection (`resolve-session`, `select-session`, `submit-prompt --select`) with project-section tracking, collapsed-project expansion, unique title match, post-selection verification, revalidation before write and before Send, and draft protection. Worktree sessions are mapped to Claude Desktop's main-repository project label using `.git` worktree metadata + main repo origin name; live read-only probe confirmed worktree sessions resolve uniquely under Desktop's `dotfiles` project.
  - Fail-closed read errors, locked workstation (`OpenInputDesktop` must be `Default`), minimized/hidden window refusal (`IsIconic`, offscreen checks), version-aware supported selector set (`19.28495.1.0`) with `self-check`/`inspect` diagnostics, named Windows mutex for mutating commands + backend `tokio::sync::Mutex`, `--transcript-path` forwarding and refresh on hooks.
  - Backend adapter rejects nonzero-exit `"submitted"` output, returns `uncertain`/kills timed-out child, and rechecks closed/disconnected sessions before submit.
- **Interactive questions/plans:** `crc-hook` intercepts `PreToolUse` only for exact `AskUserQuestion`/`ExitPlanMode`; backend creates `question`/`plan` interactions (`WAITING_FOR_USER_INPUT`/`WAITING_FOR_PLAN_APPROVAL`), returns exact PreToolUse JSON (`permissionDecision: allow` + `updatedInput` echo/answers, or `deny` + reason), validates exact question keys and string/string-array answers (normalized `", "`, bounded), rejects incompatible actions/answers/messages, never emits `updatedPermissions`, cancels pending interactions on `UserPromptSubmit`/`Stop`/`StopFailure`/`SessionEnd`, and falls back to local flow on expiry/invalid hook payload. `crc-hook` strictly validates all interactive responses (rejecting extra fields/escalating fields, malformed question updates, non-string reasons) and hardens chunked-response parsing.
- **Security fixes from permission-flow/adversarial review:**
  - Device revocation persists deletion before broadcast (500 on failure), update-only `last_seen` prevents resurrection after concurrent revoke, eviction failures fail pairing, revocation audited, and revoked tokens stay invalid after restart.
  - Pairing completions serialized by an attempt lock (atomic burst rate limiting), zero-config limits handled independently, consumed-code delete failure fails closed.
  - Config enforces loopback `bind_local` and rejects wildcard `bind_remote`; same-origin middleware rejects browser requests whose `Origin` authority differs from `Host` on both listeners; native/no-Origin clients unaffected.
  - Hook ingest caps/validates fields (`session_id` 128, `hook_event_name` 64, `cwd`/`transcript_path` 4096, `tool_name` 128 strict identifier); privacy-safe notifications sanitize untrusted tool names; notification retry backoff is exponential.
  - Prompt confirmation persisted across restart; CONFIRMED no longer downgrades to `DELIVERY_UNCERTAIN` on recovery.
- **Dependency policy/CI:** `deny.toml` for cargo-deny 0.22.3 (permissive license allow-list, CDLA exception for `webpki-roots`, rustls-only bans on openssl/native-tls, crates.io-only sources, unmaintained/vulnerability checks); Security workflow cargo-deny job pinned to 0.22.3; Rust CI `--locked`; `docs/DEPENDENCIES.md`.
- **Tests:** 81 Rust tests (13 backend unit, 4 automation, 6 hook_flow, 3 OpenAPI contract, 12 Step 3, 5 Step 4, 6 Step 6, 10 Step 7, 5 crc-hook unit, 8 crc-hook relay, 9 crc-uia unit); 40 Flutter tests (38 prior + 2 theme token tests).
- **Live read-only verification (Claude Desktop 19.28495.1.0):** `crc-uia self-check` returned `status: ok`, version `19.28495.1.0`, `compatibility: supported`, locked/minimized false, all selectors present. `inspect` returned active title/folder and empty composer. `resolve-session` for the repo session matched `title_source: custom-title`, `active_matches: true`, unique sidebar match; for `CRC desktop demo` returned `active_matches: false`, `project_found: true`, unique sidebar match. No clicks/typing/session switching/minimize/lock were performed on the active user Desktop.
- **Headless hook-protocol verification:** bundled Claude Code 2.1.347 runtime and CLI 2.1.332 with a temporary synthetic project + fake loopback API confirmed question/plan response shapes, updatedInput echo requirements, answers string/array normalization, plan approval returning to default mode, and PreToolUse `updatedPermissions` being ignored. Interactive Desktop dialog validation remains NOT_TESTED.
- **Mobile theme polish:** `mobile/lib/theme.dart` now implements Claude Desktop 19.28495.1.0 CDS light/dark tokens (light `#ffffff` canvas, `#fafafa` sidebar, `#191919` primary, exact ink/border/role colors; dark `#191919` canvas, `#1f1f1f` sidebar/cards, `#303030` popover/composer, `#252525` bubbles, `#efefef` primary, exact ink/border/role colors). Verified on OnePlus Open Android 17 with real dark and light screenshots of dashboard and settings (sampled `#191919`/`#1f1f1f` and `#ffffff`/`#fafafa`); added 2 Flutter theme token tests.
- **Release build:** signed release APK rebuilt with the theme: `mobile/build/app/outputs/flutter-apk/app-release.apk`, 54.2 MB, SHA-256 `2B048925A35DDCFD2D59227AB5776F645F221E2AE26F805901EA63B7E859D62D`, `apksigner` v2 verified; installed and screenshot-verified on OnePlus Open.
- **Docs:** ADR 0006, `docs/DEPENDENCIES.md`, ADR 0001/0002 statuses, API/OpenAPI, architecture, configuration, threat model, feasibility, Android, security, README, changelog, AGENTS, plan updated.

## Verified commands

- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (79 tests) — pass.
- Flutter: `flutter analyze` — no issues; `flutter test` — 40 tests pass.
- Dependency policy: `cargo deny check advisories bans licenses sources` (0.22.3) — pass; `cargo audit` — clean.
- UIA live read-only: `crc-uia self-check`, `crc-uia inspect`, `crc-uia resolve-session` against Desktop 19.28495.1.0 — pass for active and non-active unique mapping.
- Repository: `scripts/test-tooling.ps1` (15 checks) — OK; `scripts/security-check.ps1 -All -History` — OK/no leaks; `cargo audit` (270 dependencies) — clean; Git hooks staged scans — OK.

## Known limitations

- **Interactive Claude Desktop dialog validation is NOT_TESTED:** `AskUserQuestion`/`ExitPlanMode` response shapes were verified headlessly against the bundled Claude Code 2.1.347 runtime and CLI 2.1.332, but the user's active Desktop session was not driven. Live testing requires a coordinated session or dedicated test profile/VM with project-scoped hooks. Extended 2.1.347 question fields (`kind: text|number`, ranges, etc.) are not modeled by mobile; plan approvals render in the generic permission detail view (raw JSON).
- **Live non-active session switch, minimized/background, and locked-screen probes are NOT_TESTED:** logic is unit-tested and `resolve-session` read-only mapping passed live, but selecting a non-active session, minimizing/locking the workstation were not executed against the user's active Desktop. Never bypass Windows security boundaries.
- **Residual security hardening items:** event publish/snapshot ordering race under concurrent hooks, hard notification outbox row cap and rate limit on the notification test endpoint, CSRF token beyond same-origin checks, named-pipe hook transport, pairing rate-limit counters still reset on restart, and request body-size limits beyond Axum defaults.
- Backend limitations unchanged: loopback HTTP hook ingest; SQLite/logs unencrypted at rest; prompt submission active-session/unique-mapping only with title+folder metadata (no UI session ID); quiet-hours uses workstation local time; interactive Desktop hook/locked/minimized probes pending; notifications require an ntfy-compatible client and online workstation.
- Android: live on-device checks were performed in Step 6 on one OnePlus Open (Android 17); other devices/OEMs, UnifiedPush, and long-duration battery behavior untested. The release app remains installed on that phone at the pairing screen; temporary ntfy client was uninstalled.
- CI workflows (Rust, Flutter, cargo-deny) still have not run on GitHub; the headless hook probe used an isolated temporary project but touched local `~/.claude.json` metadata (CLI startup/plugin usage), not repository files. No global Claude Desktop configuration or inference gateway was modified.
- Test sessions created during Step 3 live verification (`CRC desktop demo` and earlier probe sessions) remain in the local Claude Desktop sidebar for user removal.

## Next step priorities (Step 8)

1. Windows installer/updater/uninstaller, startup/registration, hook installation/merge/rollback with explicit **global (all sessions) vs project/session-only** scope choice, backup/preserve existing settings, scoped uninstall, doctor/diagnostic export (redacted).
2. Interactive Desktop + locked/minimized/non-active-switch validation on a dedicated test profile/VM; transcript reader endpoint/UI history; event-ordering/outbox-cap/CSRF follow-ups.
3. Release automation: GitHub Actions release/docs/Android expansion, SBOM/third-party notices (incl. Flutter/Dart + SQLite), signed artifacts/checksums, clean-machine E2E, public publication when repository ownership access is available.
