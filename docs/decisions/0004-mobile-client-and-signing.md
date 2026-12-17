# ADR 0004: Flutter Android client architecture and signing

- **Status:** Accepted (Step 5)
- **Date:** 2026-12-17
- **Decision owners:** Mobile, Security, Architecture

## Context

The Android app must pair with one or more workstations over a private network, show live sessions and pending permissions, submit prompts with accurate delivery states, keep auth credentials secure, and remain testable without a live device or workstation.

## Decision

1. **State management:** a single `AppController extends ChangeNotifier` owns API/realtime clients, station profiles, sessions, pending interactions, prompts, events, drafts, preferences, and connection state. Widgets subscribe through an `InheritedNotifier` (`AppScope`), keeping dependencies limited to Flutter plus `http`, `web_socket_channel`, `flutter_secure_storage`, `shared_preferences`, `flutter_markdown_plus`, and `re_highlight`.
2. **Transport:** REST via `ApiClient` with bearer token and typed `ApiException`; realtime via WebSocket `/api/v1/ws` with snapshot/event/ping/pong/revoked frames and `?since=<cursor>` resume. Reconnect uses exponential backoff with heartbeat detection; manual disconnects do not trigger reconnects. On 401 or `revoked`, the app clears the active API session and shows pairing again.
3. **Secure storage split:** device tokens live only in `CredentialStore` backed by `flutter_secure_storage` keyed per workstation; workstation metadata, theme, notification preferences, and prompt drafts live in `PreferencesStore` backed by `shared_preferences`. Credentials are never placed in preferences or logs.
4. **Multi-workstation model:** profiles are keyed by normalized workstation URL; each profile has its own secure token. Switching disconnects the old realtime stream before connecting the new one. Removing a workstation attempts device revocation first and refuses to discard the local token if revocation fails due to network/auth uncertainty (404/401 are treated as already revoked).
5. **Prompt safety in UI:** drafts are saved per session; on success draft is cleared. Failed prompts can be retried; `DELIVERY_UNCERTAIN` prompts require an explicit confirmation dialog warning about duplication. Retries generate a new `client_request_id`; the backend idempotency key protects retries of the same request.
6. **Permission UI:** full-screen detail with original input/suggestions, expiry countdown, optional reject explanation, disabled state while in flight, and a confirmation dialog for destructive command patterns. No automatic approval on disconnect or timeout.
7. **Question UI:** renders the documented `AskUserQuestion` structure (single, multi-select, custom/free-text) and submits an `answer` action; it surfaces backend errors until server-side question resolution is implemented.
8. **Code highlighting:** Markdown code blocks use `flutter_markdown_plus`'s `SyntaxHighlighter` hook with `re_highlight` and a small registered language subset (bash, JSON, Dart, Rust, Python, PowerShell, JavaScript, TypeScript, YAML) using light/dark themes.
9. **Signing:** `mobile/android/key.properties` (gitignored) or `CRC_ANDROID_*` environment variables provide release signing; the keystore lives outside the repository (`%LOCALAPPDATA%\claude-remote-control\android-signing`). `scripts/setup-android-signing.ps1` generates it with random passwords; `scripts/build-android.ps1` builds/tests/signs. CI builds a debug APK without secrets.
10. **Android transport:** HTTP/WS cleartext is permitted at the Android manifest level because the recommended transport is Tailscale/WireGuard; documentation warns against untrusted networks and no public exposure.

## Consequences

- Models mirror `docs/openapi.yaml` by hand rather than generated code; the backend OpenAPI contract test guards server shape and Dart parsing tests guard client expectations. Code generation can be revisited if the API grows.
- Full transcript history is now provided by the bounded read-only `GET /api/v1/sessions/{id}/conversation` endpoint; the session screen renders a Desktop-like conversation timeline with inline prompt delivery state, while live events remain the refresh wake-up mechanism (not shown as raw activity).
- APK updates are tied to the local signing key; losing it requires uninstall/reinstall (data loss).
