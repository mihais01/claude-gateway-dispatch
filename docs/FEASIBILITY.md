# Feasibility Findings

This document records only verified integration findings and clearly marks what is still untested. Evidence is sanitized or synthetic; no private prompts, paths, tokens, or conversation content are stored here.

## Test environment (development baseline)

| Component | Observed version |
|---|---|
| OS | Windows 11 Pro (10.0.26300) |
| Claude Desktop (MSIX package `Claude`) | 19.28495.1.0 |
| Claude Code runtime bundled with Claude Desktop | 2.1.347 |
| Claude Code CLI used for controlled probes | 2.1.332 |
| Rust | 1.100.1 |
| Flutter | 3.47.4 (stable) |
| Gitleaks | 8.30.1 (Windows x64, checksum-verified install script) |
| Local inference gateway | loopback HTTP (`127.0.0.1`), provider-agnostic endpoint |

Other deployments will have different versions. Version-aware behavior and compatibility diagnostics are required in later steps.

## Capability matrix

| Capability | Status | Notes |
|---|---|---|
| Project-scoped hook configuration in a synthetic project | VERIFIED | `.claude/settings.json` hooks fired without touching global settings. |
| `SessionStart` hook event | VERIFIED | Fired on startup in print-mode CLI. Payload fields: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `source`. |
| `UserPromptSubmit` hook event | VERIFIED | Payload adds `prompt_id`, `permission_mode`, `prompt`. |
| `PreToolUse` hook event | VERIFIED | Payload adds `tool_name`, `tool_input`, `tool_use_id`. |
| `PostToolUse` hook event | VERIFIED | Payload adds `tool_response`, `duration_ms` alongside tool fields. |
| `PostToolUseFailure` hook event | NOT_TESTED | Event registered; not yet exercised. |
| `Stop` hook event | VERIFIED | Payload includes `last_assistant_message`, `stop_hook_active`, `background_tasks`, `session_crons`. |
| `StopFailure` hook event | NOT_TESTED | Event registered; not yet exercised. |
| `SessionEnd` hook event | VERIFIED | Payload includes `reason`. |
| `PermissionRequest` event fires for a permission-requiring Bash command | VERIFIED | File-writing Bash command triggered it; a plain `echo` was auto-approved and did not trigger it. Observed input keys: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `effort`, `hook_event_name`, `tool_name`, `tool_input`, `permission_suggestions`. No `tool_use_id`. |
| `PermissionRequest` remote allow decision | VERIFIED | Returning `hookSpecificOutput.hookEventName="PermissionRequest"`, `decision.behavior="allow"` (exit 0) allowed a synthetic file-write command to execute. |
| `PermissionRequest` remote deny decision with message | VERIFIED | Returning `decision.behavior="deny"`, `message` prevented file creation and delivered the message to Claude, which did not retry with another tool. |
| `PermissionRequest` protocol present in Desktop bundled runtime | VERIFIED_WITH_LIMITATIONS | Binary string search found `PermissionRequest`, `hookSpecificOutput`, `updatedInput`, `updatedPermissions`, `permissionDecision`, `AskUserQuestion`, `ExitPlanMode` in the 2.1.347 runtime. This is presence evidence, not behavioral proof inside the Desktop UI. |
| `PermissionRequest` inside an interactive Claude Desktop session | NOT_TESTED | Must be verified in Step 3 before remote approvals ship. |
| Interactive hooks block until decision and preserve local prompt on fallback | NOT_TESTED | Protocol documented; requires Desktop interactive test. |
| Hooks active in Claude Desktop's bundled Code runtime | VERIFIED_WITH_LIMITATIONS | A `SessionStart` hook fired in the desktop Code session running this investigation. Full hook event coverage inside an independent Desktop UI session is NOT_TESTED. |
| `AskUserQuestion` answering via `PreToolUse` `updatedInput.answers` | NOT_TESTED | Protocol documented in official hooks reference; runtime strings present. Print-mode CLI probe could not expose the tool without a permission host, so no empirical confirmation yet. |
| `ExitPlanMode` plan approval via `PermissionRequest`/`PreToolUse` `updatedInput` | NOT_TESTED | Protocol documented in official hooks reference; runtime strings present; empirical Desktop probe pending. |
| `Notification` permission prompts | VERIFIED_WITH_LIMITATIONS | Documented to fire ~6 s after an unanswered prompt; unsuitable as the primary immediate permission signal. Event registered in demo, not yet exercised. |
| Official hooks documentation (events, matchers, timeouts, schemas) | VERIFIED | Retrieved from https://code.claude.com/docs/en/hooks (events include `PermissionRequest`, `Notification`, `Stop`, `StopFailure`, `TaskCreated`, `TaskCompleted`, `SubagentStart`, `SubagentStop`, `SessionEnd`, plus newer events; command hook default timeout 600 s; `SessionEnd` 1.5 s budget; Desktop/IDE/print-mode notes). |
| Transcript storage layout and JSONL structure | VERIFIED | Synthetic transcripts under `~/.claude/projects/<encoded-cwd>/<session-id>.jsonl`; conversation rows are `user`/`assistant` with `message.content` blocks (`text`, `thinking`, `tool_use`, `tool_result`, `toolUseResult`); many non-conversation row types must be filtered. See ADR 0002. |
| Transcript reading (incremental, partial-write, rotation, dedup) | NOT_TESTED | Format verified; reader not implemented yet. |
| Remote prompt submission into an existing Desktop session | NOT_TESTED | Primary risk area; requires UI Automation composer/session selector mapping and tests. |
| Windows UI Automation access to Claude Desktop | VERIFIED_WITH_LIMITATIONS | Read-only probe via `System.Windows.Automation`. ControlView exposes only 18 nodes; RawView exposes Chromium accessibility tree (WebView documents, ARIA names/roles, buttons/list items/combo boxes, some generated AutomationIds). Probe window was showing settings; session list and composer not yet mapped. |
| UIA behavior when Desktop is minimized / backgrounded / behind another app | NOT_TESTED | Deferred to Step 3/5 probes. |
| Locked-screen behavior (E2E-026) | NOT_TESTED | Must be investigated before promising unattended operation; never bypass Windows lock screen. |
| Remote permission approve/reject end-to-end from phone | NOT_TESTED | Depends on Step 3 backend interaction state + Desktop verification. |
| Remote question / plan-approval answering end-to-end | NOT_TESTED | Depends on interactive Desktop verification. |

## Step 2 empirical evidence (sanitized)

### PermissionRequest allow/deny probe

Synthetic project with only a `PermissionRequest` Bash hook. Prompt asked Claude to run a harmless file-creation Bash command.

- With hook returning allow JSON: command executed and the expected file existed afterwards.
- With hook returning deny JSON (`message` set): command did not execute, file was absent, and Claude's reply stated the Bash call was denied by the hook using the supplied message and that it did not try other tools.
- Observed input keys (no values recorded here): `cwd`, `effort`, `hook_event_name`, `permission_mode`, `permission_suggestions`, `prompt_id`, `session_id`, `tool_input`, `tool_name`, `transcript_path`. `tool_name=Bash`; `tool_input` keys: `command`, `description`.

### Hook event field sets observed in Step 1/2 synthetic probes

- `SessionStart`: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `source`
- `UserPromptSubmit`: previous fields + `prompt_id`, `permission_mode`, `prompt`
- `PreToolUse`: previous fields + `effort`, `tool_name`, `tool_input`, `tool_use_id`
- `PostToolUse`: previous fields + `tool_response`, `duration_ms`
- `PermissionRequest`: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `effort`, `hook_event_name`, `tool_name`, `tool_input`, `permission_suggestions`
- `Stop`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode`, `effort`, `hook_event_name`, `stop_hook_active`, `last_assistant_message`, `background_tasks`, `session_crons`
- `SessionEnd`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `hook_event_name`, `reason`

### Transcript row structure (synthetic probe)

- `user` text row: `message.role=user`, `message.content` string; row carries `cwd`, `gitBranch`, `version`, `promptId`, `uuid`, `parentUuid`, `timestamp`, `sessionId`.
- `assistant` row: `message.content` array with `text` / `thinking` / `tool_use` blocks; `tool_use` fields: `id`, `name`, `input`, `type`.
- Tool result row: `type=user`, content block `tool_result` with `tool_use_id`, `content`, `is_error`, plus top-level `toolUseResult` (e.g. `stdout`, `stderr`, `interrupted`, `isImage`, `noOutputExpected`) and `permissionDecision`.
- Non-conversation row types observed: `queue-operation`, `attachment`, `last-prompt`, `file-history-snapshot`, `atis-latch`, `api-request-shape`, `api-request-blob`, `api-request`, `system`, `cost-state`, `tools-used`. Transcript also holds large request blobs, so a reader must filter strictly and read incrementally.
- Official docs note `transcript_path` is written asynchronously and may lag; `Stop.last_assistant_message` is preferred for the final message.

### Windows UI Automation observations

- Top-level Claude Desktop window: class `Chrome_WidgetWin_1`, accessible name `Claude`, containing multiple `WebView` documents.
- `TreeWalker.ControlViewWalker` reached only 18 nodes and stopped at the web document boundary.
- `TreeWalker.RawViewWalker` reached the Chromium accessibility tree: `Document`/`RootWebArea`, `Group`, `Text`, `Button`, `ListItem`, `RadioButton`, `ComboBox`, with accessible names (e.g. navigation labels and control names) and some `AutomationId` values (`base-ui-…`). Offscreen and enabled flags are available.
- Current probe window showed application settings navigation; the Code session list, conversation transcript, and prompt composer were not mapped. Selector mapping and lifecycle-state tests are Step 3/5 gates.

## Open questions for Step 3

1. Verify `PermissionRequest`, `PreToolUse` (`AskUserQuestion`, `ExitPlanMode`) responses inside an interactive Claude Desktop session, not only print-mode CLI.
2. Map the Claude Desktop session list and prompt composer through RawView UIA; test foreground, background, minimized, and post-restart behavior.
3. Determine how a hook `session_id` maps to the corresponding Desktop UI session/tab/window; avoid relying on titles or paths alone.
4. Test what happens when Claude Desktop is locked, minimized, or a local draft already exists in the composer.
5. Confirm how remote prompt submission can be verified through hooks/transcript acknowledgement before reporting success.
