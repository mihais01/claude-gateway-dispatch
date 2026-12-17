# Android Application

Flutter companion app for Claude Remote Control. It connects to the Windows backend over a private network (Tailscale recommended), pairs as a device, and lets you monitor sessions, resolve permission requests, and submit prompts from the phone.

## Requirements

- Android 7.0 (API 24) or newer.
- Backend running with the remote listener bound to a private interface (for example the workstation's Tailscale address). Never expose the backend to the public internet.
- Tailscale (or an equivalent private network) reachable from the phone.

The app uses HTTP/WebSocket on the private network. Android's cleartext traffic permission is enabled because Tailscale/WireGuard provides transport encryption; do not use this build over untrusted networks without a VPN. No Firebase or external push provider is used.

## Features

- **First-run pairing:** enter the workstation URL, the single-use pairing code created locally on the workstation, and a device name. The device token is stored using `flutter_secure_storage` (Android Keystore-backed); non-sensitive preferences and drafts use `shared_preferences`.
- **Dashboard:** connection banner (Live / Connecting / Reconnecting / Offline), session counts, pending-approval callout, filter chips (All / Running / Waiting / Completed / Failed), recent sessions sorted by activity with state badges, project/title/directory, current tool, last prompt/response preview.
- **Approvals:** ordered pending permission cards with command preview and expiry countdown. Detail screen shows project/session, tool, summary, full command/input, original request JSON, permission suggestions, expiry, optional rejection explanation, and `Approve once` / `Reject`. High-risk command patterns require an explicit confirmation dialog. Buttons disable while a response is in flight; the backend enforces duplicate/expired/cross-session rejection. Nothing is auto-approved on disconnect.
- **Question interface:** renders single-choice, multi-select, and free-text/custom answers from the documented `AskUserQuestion` structure (`question`, `header`, `options`, `multiSelect`) and submits `action: "answer"` with `answers`; the backend now resolves `PreToolUse` question interactions and returns the exact hook update. Extended 2.1.347 question fields (`kind: text|number`, ranges, etc.) are not yet modeled. Live interactive Desktop question dialogs remain to be validated.
- **Session view:** session metadata, pending permission banner, latest prompt and assistant response (Markdown with code-block syntax highlighting), prompt history with delivery states (`QUEUED`, `SENDING`, `SUBMITTED`, `CONFIRMED`, `FAILED`, `DELIVERY_UNCERTAIN`), retry for failed prompts and explicitly confirmed resend for uncertain prompts, live activity events with expandable JSON details, and a multiline composer with per-session drafts.
- **Claude Desktop theme:** light and dark palettes mirror Claude Desktop CDS tokens — light: `#ffffff` canvas, `#fafafa` navigation sidebar, `#ffffff` cards/popovers, `#191919` primary fill, `rgba(0,0,0,.9/.6)` ink, `rgba(0,0,0,.08)` hairline; dark: `#191919` canvas, `#1f1f1f` sidebar/cards, `#303030` popovers/composer, `#252525` bubbles, `#efefef` primary fill, `rgba(255,255,255,.93/.57)` ink, `rgba(255,255,255,.04)` hairline; blue accent, clay brand, red/green/yellow semantic roles and neutral selected fills match Desktop. Verified on a OnePlus Open with real dark and light screenshots of dashboard and settings.
- **Settings:** workstation details and connection diagnostics (WebSocket state, resume cursor, backend health/database/version/uptime), paired-device list with revocation, multiple workstation profiles (pair/switch/remove with server-side revocation), unpair this phone, appearance (System/Light/Dark), notification preferences synced to the workstation (privacy-safe summaries default on, project name default off, quiet hours, permission reminder delay), provider status (`none`/`ntfy`, configured/enabled) with a **Send test** button, and about/license information. Preferences are stored locally and PUT to `GET/PUT /api/v1/notifications/settings`; sync failures are shown as a banner without discarding local values.
- **Session notifications and deep links:** session screen app bar opens per-session notification settings (mute, permission reminders). The app registers the `claude-remote-control://session/<id>?interaction=<id>` deep-link scheme (`app_links`) and navigates to the session and, when present and pending, the permission screen. A deep link carries no authority: the app must still be paired/authenticated and uses current server state.
- **Offline/reconnect behavior:** WebSocket stream with cursor resume (`?since=<seq>`), exponential reconnect backoff, 15–20 s ping heartbeat, local state retained while offline, drafts preserved, and automatic sign-out to the pairing screen on 401 or device revocation.
- **Multiple workstations:** profiles are keyed by normalized workstation URL with independent secure-storage tokens and an active-profile selection; switching or removing reconnects/revokes appropriately.

## Building

Prerequisites for contributors: Flutter 3.47.x stable and Android SDK platform/build tools (JDK 17+).

```powershell
# From the repository root
pwsh -File scripts/setup-android-signing.ps1   # once per machine; generates a keystore outside the repo
pwsh -File scripts/build-android.ps1            # analyze + test + release APK (SHA-256 printed)
pwsh -File scripts/build-android.ps1 -Install   # same, then adb install -r when a device is connected
pwsh -File scripts/build-android.ps1 -DebugBuild -SkipTests
```

Manual commands:

```powershell
cd mobile
flutter pub get
flutter analyze
flutter test
flutter build apk --release
```

APK output: `mobile/build/app/outputs/flutter-apk/app-release.apk`.

### Signing

- Release signing is configured by `mobile/android/key.properties` (gitignored) or environment variables `CRC_ANDROID_KEYSTORE`, `CRC_ANDROID_KEYSTORE_PASSWORD`, `CRC_ANDROID_KEY_ALIAS`, `CRC_ANDROID_KEY_PASSWORD`.
- `scripts/setup-android-signing.ps1` creates a 3072-bit RSA key in `%LOCALAPPDATA%\claude-remote-control\android-signing\crc-release.jks` outside the repository and writes `key.properties` with random passwords; secrets are never printed or committed.
- Without signing configuration the build falls back to Flutter debug signing for local development; do not distribute debug-signed builds as official releases.
- **APK updates require the same signing key and a higher `versionCode` in `pubspec.yaml`.** Back up the keystore and passwords; losing them prevents updates to existing installs.

### Installing without development tools

Copy `app-release.apk` to the phone and open it (allow installation from the file manager/browser when prompted), or use ADB when an authorized device is connected:

```powershell
adb install -r mobile/build/app/outputs/flutter-apk/app-release.apk
```

## Testing

- `flutter analyze` — clean.
- `flutter test` — 40 tests: models/URL/high-risk detection, deep-link parsing/validation, Claude Desktop light/dark theme tokens, API client and error mapping, controller pairing/reconnect/revocation/dedupe/prompt/draft/multi-workstation/notification sync/test-delivery state, widget flows for pairing, dashboard, permissions (including high-risk confirmation and busy guard), questions, session retries, session notification sheet, settings (including send test), deep-link navigation, offline banner, and syntax highlighting.
- Tests use a fake HTTP backend, fake realtime transport, in-memory credential/preferences stores, and synthetic payloads; no real device or workstation is required.

### Physical device verification (Step 6)

Verified on a OnePlus Open (`CPH2551`, Android 17 / API 37) connected via ADB and Tailscale against a temporary authenticated ntfy v2.38.4 server and persistent backend:

- Installed the signed release APK, paired with a single-use code, and observed live WebSocket session updates and pending counts.
- Settings showed `Delivery provider: ntfy` / `Notifications enabled`; `Send test` delivered a parsed notification; privacy-safe, include-project-name, and quiet-hours toggles synced to the backend.
- Per-session notification sheet toggled mute/reminders; muted turn was recorded `SUPPRESSED session_muted`; disabled reminders were recorded `SUPPRESSED reminders_disabled`.
- Deep links opened pending permissions from background and after force-stop cold start. Tapping notifications in the shade after the app was backgrounded, and after the screen was off, opened the pending permission screen through the official ntfy client.
- Approve once resolved interactions and returned exact allow decision JSON to a blocking hook; Reject with explanation persisted `decision_message`; prompt submission showed `FAILED` + `Retry` because no matching Desktop session existed; Unpair revoked the token and returned to pairing.

## Known limitations (Step 7)

- Full transcript history is not yet shown: the backend exposes session summaries, recent live events, and prompts, but the incremental transcript reader endpoint is a later step. The session screen shows the latest exchange plus live event timeline.
- Question submissions work against backend `PreToolUse` question interactions (backend/relay tested and headless-runtime verified); interactive Desktop dialog validation is pending, extended 2.1.347 question schema fields are not modeled, and `ExitPlanMode` plan approvals currently render in the generic permission detail view (raw JSON) rather than a dedicated plan viewer.
- Interrupt and close-session controls are not shown because the backend does not expose those operations yet.
- **Background push delivery is not built into the app:** the backend publishes to a self-hosted ntfy server; receiving alerts while the app is backgrounded or the screen is off requires an ntfy-compatible Android client subscribed to the same authenticated private topic (or a UnifiedPush distributor + ntfy). In-app WebSocket connection is foreground-only. Background and screen-off delivery over Tailscale (including tap-through to the pending permission screen) was verified on a OnePlus Open (CPH2551, Android 17) with the official ntfy Android client v1.25.2, notification permission, and battery-optimization exemption; the app was backgrounded/screen off and notifications appeared in the shade and on the lock screen. Other Android versions, OEM battery policies, and UnifiedPush distributors were not tested; an offline workstation cannot emit alerts.
- Deep-link handling (`claude-remote-control://session/...`) is verified by unit/widget tests, the Android manifest intent filter, `am start` background/cold-start launches, and live notification tap-through from the ntfy client (including while the screen was off).
- Android UI was verified with widget/unit tests, a signed release build, and live installation/pairing on one physical device over Tailscale; other devices are untested.
